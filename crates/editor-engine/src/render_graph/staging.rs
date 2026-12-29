use std::sync::{Arc, Mutex};

pub(super) const MAX_IDLE_STAGING_BUFFERS: usize = 4;
pub(super) const MAX_LIVE_STAGING_BUFFERS: usize = 16;
pub(super) const MAX_STAGING_POOL_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StagingPoolStats {
    pub created: usize,
    pub reused: usize,
    pub live_buffers: usize,
    pub idle_buffers: usize,
    pub live_bytes: u64,
    pub idle_bytes: u64,
}

#[derive(Default)]
struct StagingPoolInner {
    idle: Vec<wgpu::Buffer>,
    idle_bytes: u64,
    live_buffers: usize,
    live_bytes: u64,
    created: usize,
    reused: usize,
}

#[derive(Clone, Default)]
pub struct StagingBufferPool {
    inner: Arc<Mutex<StagingPoolInner>>,
}

pub struct PooledStagingBuffer {
    pool: StagingBufferPool,
    buffer: Option<wgpu::Buffer>,
    size: u64,
    reusable: bool,
}

impl PooledStagingBuffer {
    pub fn buffer(&self) -> &wgpu::Buffer {
        // Always `Some` until `Drop`.
        self.buffer.as_ref().unwrap_or_else(|| unreachable!())
    }

    /// Marks this buffer non-reusable immediately before calling `map_async`.
    /// If mapping fails, is aborted, or this handle drops before [`Self::unmap_and_recycle`],
    /// `Drop` decrements live pool accounting and destroys the buffer instead of returning a
    /// mapped or pending-map buffer to the idle pool.
    pub fn begin_map(&mut self) {
        self.reusable = false;
    }

    /// Explicitly prevents this buffer from re-entering the idle pool on `Drop`.
    pub fn mark_unusable(&mut self) {
        self.reusable = false;
    }

    /// Unmaps a currently mapped buffer and marks it eligible for idle-pool reuse on `Drop`.
    /// Must only be called after `map_async` completed with `Ok(())` and all mapped views have
    /// been dropped.
    pub fn unmap_and_recycle(mut self) {
        if let Some(buf) = self.buffer.as_ref() {
            buf.unmap();
        }
        self.reusable = true;
    }
}

impl Drop for PooledStagingBuffer {
    fn drop(&mut self) {
        if let Some(buf) = self.buffer.take() {
            self.pool.release(buf, self.size, self.reusable);
        }
    }
}

impl StagingBufferPool {
    pub fn acquire(&self, device: &wgpu::Device, needed_bytes: u64) -> Option<PooledStagingBuffer> {
        if needed_bytes == 0 || needed_bytes > MAX_STAGING_POOL_BYTES {
            return None;
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.live_buffers >= MAX_LIVE_STAGING_BUFFERS {
            return None;
        }
        // Prefer the smallest idle buffer that fits without excessive slack (<= 2x or <= 4 MiB).
        let max_reuse = needed_bytes.saturating_mul(2).max(4 * 1024 * 1024);
        let best_idx = inner
            .idle
            .iter()
            .enumerate()
            .filter(|(_, b)| b.size() >= needed_bytes && b.size() <= max_reuse)
            .min_by_key(|(_, b)| b.size())
            .map(|(idx, _)| idx);
        if let Some(idx) = best_idx {
            let buf = inner.idle.swap_remove(idx);
            let sz = buf.size();
            inner.idle_bytes = inner.idle_bytes.saturating_sub(sz);
            inner.live_bytes = inner.live_bytes.saturating_add(sz);
            inner.live_buffers += 1;
            inner.reused += 1;
            return Some(PooledStagingBuffer {
                pool: self.clone(),
                buffer: Some(buf),
                size: sz,
                reusable: true,
            });
        }
        while !inner.idle.is_empty()
            && inner
                .live_bytes
                .saturating_add(inner.idle_bytes)
                .saturating_add(needed_bytes)
                > MAX_STAGING_POOL_BYTES
        {
            let evicted = inner.idle.remove(0);
            inner.idle_bytes = inner.idle_bytes.saturating_sub(evicted.size());
        }
        if inner.live_bytes.saturating_add(needed_bytes) > MAX_STAGING_POOL_BYTES {
            return None;
        }
        inner.live_bytes = inner.live_bytes.saturating_add(needed_bytes);
        inner.live_buffers += 1;
        inner.created += 1;
        drop(inner);

        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("render-graph disk writeback"),
            size: needed_bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Some(PooledStagingBuffer {
            pool: self.clone(),
            buffer: Some(buf),
            size: needed_bytes,
            reusable: true,
        })
    }

    fn release(&self, buf: wgpu::Buffer, size: u64, reusable: bool) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.live_buffers = inner.live_buffers.saturating_sub(1);
        inner.live_bytes = inner.live_bytes.saturating_sub(size);
        if !reusable {
            drop(inner);
            drop(buf);
            return;
        }
        while inner.idle.len() >= MAX_IDLE_STAGING_BUFFERS
            || (!inner.idle.is_empty()
                && inner
                    .live_bytes
                    .saturating_add(inner.idle_bytes)
                    .saturating_add(size)
                    > MAX_STAGING_POOL_BYTES)
        {
            let evicted = inner.idle.remove(0);
            inner.idle_bytes = inner.idle_bytes.saturating_sub(evicted.size());
        }
        if inner.idle.len() < MAX_IDLE_STAGING_BUFFERS
            && inner
                .live_bytes
                .saturating_add(inner.idle_bytes)
                .saturating_add(size)
                <= MAX_STAGING_POOL_BYTES
        {
            inner.idle_bytes = inner.idle_bytes.saturating_add(size);
            inner.idle.push(buf);
        }
    }

    pub fn clear_idle(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.idle.clear();
        inner.idle_bytes = 0;
    }

    pub fn stats(&self) -> StagingPoolStats {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        StagingPoolStats {
            created: inner.created,
            reused: inner.reused,
            live_buffers: inner.live_buffers,
            idle_buffers: inner.idle.len(),
            live_bytes: inner.live_bytes,
            idle_bytes: inner.idle_bytes,
        }
    }
}
