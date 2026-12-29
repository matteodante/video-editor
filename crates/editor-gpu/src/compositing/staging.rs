use std::sync::Mutex;

#[derive(Default)]
struct StagingInner {
    readback: Option<(u64, wgpu::Buffer)>,
    upload: Option<(u64, wgpu::Buffer)>,
    cpu_in: Vec<f32>,
    cpu_out: Vec<f32>,
    cpu_upload_raw: Vec<u8>,
    readback_hits: u64,
    readback_misses: u64,
    upload_hits: u64,
    upload_misses: u64,
}

/// Snapshot of [`PluginStagingPool`] buffer reuse counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StagingPoolStats {
    pub readback_hits: u64,
    pub readback_misses: u64,
    pub upload_hits: u64,
    pub upload_misses: u64,
}

/// Bounded per-device staging buffer pool for CPU plugin (OFX / WASM) readback & upload.
///
/// Retains at most one readback buffer (`MAP_READ | COPY_DST`), one upload buffer
/// (`COPY_SRC | COPY_DST`), and one set of reusable CPU RGBA/packed scratch buffers, avoiding
/// hundreds of megabytes of per-frame GPU buffer & OS page-fault allocations while keeping
/// memory tightly bounded to the active frame dimensions.
#[derive(Default)]
pub struct PluginStagingPool {
    inner: Mutex<StagingInner>,
}

fn prepare_vec<T: Default + Clone>(buf: &mut Vec<T>, len: usize) {
    if buf.capacity() > len.saturating_mul(2).max(4096) {
        *buf = Vec::new();
    }
    buf.resize(len, T::default());
}

impl PluginStagingPool {
    pub fn new() -> Self {
        Self::default()
    }

    /// Borrows the pooled readback buffer (`size >= needed_bytes`), creating/replacing it when
    /// absent or outside `[needed_bytes, needed_bytes * 2]`.
    ///
    /// The buffer is returned to the pool **only** when `f` returns `Ok`; on `Err` or unwind the
    /// buffer is dropped so a failed or still-mapped buffer can never poison future frames.
    pub fn try_with_readback_buffer<R, E>(
        &self,
        device: &wgpu::Device,
        needed_bytes: u64,
        f: impl FnOnce(&wgpu::Buffer) -> Result<R, E>,
    ) -> Result<R, E> {
        let cap_limit = needed_bytes.saturating_mul(2);
        let (cap, buf) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((cap, buf)) = inner.readback.take()
                && cap >= needed_bytes
                && cap <= cap_limit
            {
                inner.readback_hits = inner.readback_hits.saturating_add(1);
                (cap, buf)
            } else {
                inner.readback_misses = inner.readback_misses.saturating_add(1);
                let buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("plugin readback staging"),
                    size: needed_bytes,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                (needed_bytes, buf)
            }
        };
        let out = f(&buf)?;
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.readback = Some((cap, buf));
        Ok(out)
    }

    /// Borrows the pooled upload buffer (`COPY_SRC | COPY_DST`, `size >= needed_bytes`), creating
    /// or resizing it only when absent or outside `[needed_bytes, needed_bytes * 2]`.
    ///
    /// Single-in-flight contract: ownership is taken out of the pool while `f` runs (so concurrent
    /// callers allocate an independent buffer instead of aliasing) and returned **only** when `f`
    /// returns `Ok`. Callers must submit any `copy_buffer_to_texture` / `copy_buffer_to_buffer`
    /// referencing this buffer to the queue before returning `Ok` so subsequent `queue.write_buffer`
    /// calls are strictly ordered after the copy. On `Err` or unwind the buffer is dropped.
    pub fn try_with_upload_buffer<R, E>(
        &self,
        device: &wgpu::Device,
        needed_bytes: u64,
        f: impl FnOnce(&wgpu::Buffer) -> Result<R, E>,
    ) -> Result<R, E> {
        let cap_limit = needed_bytes.saturating_mul(2);
        let (cap, buf) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((cap, buf)) = inner.upload.take()
                && cap >= needed_bytes
                && cap <= cap_limit
            {
                inner.upload_hits = inner.upload_hits.saturating_add(1);
                (cap, buf)
            } else {
                inner.upload_misses = inner.upload_misses.saturating_add(1);
                let buf = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("plugin upload staging"),
                    size: needed_bytes,
                    usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                (needed_bytes, buf)
            }
        };
        let out = f(&buf)?;
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.upload = Some((cap, buf));
        Ok(out)
    }

    /// Borrows reusable `(in_rgba, out_rgba)` `f32` buffers sized to `len`, returning them on exit.
    pub fn with_cpu_f32_pair<R>(
        &self,
        len: usize,
        f: impl FnOnce(&mut [f32], &mut [f32]) -> R,
    ) -> R {
        let (mut cpu_in, mut cpu_out) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            (
                std::mem::take(&mut inner.cpu_in),
                std::mem::take(&mut inner.cpu_out),
            )
        };
        prepare_vec(&mut cpu_in, len);
        prepare_vec(&mut cpu_out, len);
        let out = f(&mut cpu_in, &mut cpu_out);
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.cpu_in = cpu_in;
        inner.cpu_out = cpu_out;
        out
    }

    /// Borrows a reusable packed upload byte scratch buffer sized to `len`.
    pub fn with_upload_raw<R>(&self, len: usize, f: impl FnOnce(&mut [u8]) -> R) -> R {
        let mut raw = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut inner.cpu_upload_raw)
        };
        prepare_vec(&mut raw, len);
        let out = f(&mut raw);
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.cpu_upload_raw = raw;
        out
    }

    pub fn stats(&self) -> StagingPoolStats {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        StagingPoolStats {
            readback_hits: inner.readback_hits,
            readback_misses: inner.readback_misses,
            upload_hits: inner.upload_hits,
            upload_misses: inner.upload_misses,
        }
    }

    pub fn clear(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.readback = None;
        inner.upload = None;
        inner.cpu_in = Vec::new();
        inner.cpu_out = Vec::new();
        inner.cpu_upload_raw = Vec::new();
    }
}
