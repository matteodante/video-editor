//! Safe shared-memory 4K RGBA float32 frame IPC channel between host (`editor-engine`) and
//! isolated plugin worker (`editor-ofx-worker`). Contains zero `unsafe` code.

use crate::OfxHostError;
use crate::ofx::params::OfxParamValue;
use crate::ofx::platform::{
    CMD_RENDER, CMD_SHUTDOWN, GpuHandoffHeader, MAX_OFX_IPC_PARAMS, MAX_OFX_PARAM_NAME_LEN,
    MAX_OFX_PARAM_STR_LEN, OFX_SHM_MAGIC, OFX_SHM_VERSION, PARAM_KIND_BOOL, PARAM_KIND_CHOICE,
    PARAM_KIND_DOUBLE, PARAM_KIND_DOUBLE2D, PARAM_KIND_INT, PARAM_KIND_RGB, PARAM_KIND_RGBA,
    PARAM_KIND_STRING, RawShmFrameRegion, STATE_HOST_READY, STATE_IDLE, STATE_SHUTDOWN,
    STATE_WORKER_DONE, ShmParamSlot,
};
use std::collections::BTreeMap;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const HOST_SPIN_ITERS: u32 = 4_000;
const WORKER_SPIN_ITERS: u32 = 8_000;
const WAIT_SLICE: Duration = Duration::from_millis(2);

/// Encodes named [`OfxParamValue`]s into fixed-size shared-memory parameter slots.
pub fn encode_param_slots(params: &BTreeMap<String, OfxParamValue>) -> Vec<ShmParamSlot> {
    let mut out = Vec::with_capacity(params.len().min(MAX_OFX_IPC_PARAMS));
    for (name, val) in params.iter().take(MAX_OFX_IPC_PARAMS) {
        let mut slot = ShmParamSlot::default();
        let name_bytes = name.as_bytes();
        let nlen = name_bytes.len().min(MAX_OFX_PARAM_NAME_LEN);
        slot.name[..nlen].copy_from_slice(&name_bytes[..nlen]);
        slot.name_len = nlen as u32;
        match val {
            OfxParamValue::Double(v) => {
                slot.kind = PARAM_KIND_DOUBLE;
                slot.floats[0] = *v;
            }
            OfxParamValue::Int(v) => {
                slot.kind = PARAM_KIND_INT;
                slot.int_val = *v;
            }
            OfxParamValue::Boolean(b) => {
                slot.kind = PARAM_KIND_BOOL;
                slot.int_val = i32::from(*b);
            }
            OfxParamValue::Rgba(c) => {
                slot.kind = PARAM_KIND_RGBA;
                slot.floats = *c;
            }
            OfxParamValue::Rgb(c) => {
                slot.kind = PARAM_KIND_RGB;
                slot.floats[0] = c[0];
                slot.floats[1] = c[1];
                slot.floats[2] = c[2];
            }
            OfxParamValue::Double2D(v) => {
                slot.kind = PARAM_KIND_DOUBLE2D;
                slot.floats[0] = v[0];
                slot.floats[1] = v[1];
            }
            OfxParamValue::Choice(i) => {
                slot.kind = PARAM_KIND_CHOICE;
                slot.int_val = *i;
            }
            OfxParamValue::String(s) => {
                slot.kind = PARAM_KIND_STRING;
                let sb = s.as_bytes();
                let slen = sb.len().min(MAX_OFX_PARAM_STR_LEN);
                slot.str_val[..slen].copy_from_slice(&sb[..slen]);
                slot.str_len = slen as u32;
            }
        }
        out.push(slot);
    }
    out
}

/// Decodes shared-memory parameter slots back into typed [`OfxParamValue`]s inside the worker.
pub fn decode_param_slots(slots: &[ShmParamSlot]) -> BTreeMap<String, OfxParamValue> {
    let mut out = BTreeMap::new();
    for slot in slots {
        let nlen = (slot.name_len as usize).min(MAX_OFX_PARAM_NAME_LEN);
        if nlen == 0 {
            continue;
        }
        let name = String::from_utf8_lossy(&slot.name[..nlen]).into_owned();
        let val = match slot.kind {
            PARAM_KIND_DOUBLE => OfxParamValue::Double(slot.floats[0]),
            PARAM_KIND_INT => OfxParamValue::Int(slot.int_val),
            PARAM_KIND_BOOL => OfxParamValue::Boolean(slot.int_val != 0),
            PARAM_KIND_RGBA => OfxParamValue::Rgba(slot.floats),
            PARAM_KIND_RGB => OfxParamValue::Rgb([slot.floats[0], slot.floats[1], slot.floats[2]]),
            PARAM_KIND_DOUBLE2D => OfxParamValue::Double2D([slot.floats[0], slot.floats[1]]),
            PARAM_KIND_CHOICE => OfxParamValue::Choice(slot.int_val),
            PARAM_KIND_STRING => {
                let slen = (slot.str_len as usize).min(MAX_OFX_PARAM_STR_LEN);
                OfxParamValue::String(String::from_utf8_lossy(&slot.str_val[..slen]).into_owned())
            }
            _ => continue,
        };
        out.insert(name, val);
    }
    out
}

/// Host-side shared-memory frame channel with zero-copy pixel views and crash/watchdog detection.
pub struct HostFrameChannel {
    region: RawShmFrameRegion,
    watchdog_timeout: Duration,
}

impl HostFrameChannel {
    pub fn create(
        name: &str,
        max_width: u32,
        max_height: u32,
        watchdog_timeout: Duration,
    ) -> Result<Self, OfxHostError> {
        let region = RawShmFrameRegion::create(name, max_width, max_height)?;
        region.init_host_header();
        Ok(Self {
            region,
            watchdog_timeout,
        })
    }

    pub fn max_dimensions(&self) -> (u32, u32) {
        self.region.max_dimensions()
    }

    pub fn total_bytes(&self) -> usize {
        self.region.total_bytes()
    }

    pub fn set_watchdog_timeout(&mut self, timeout: Duration) {
        self.watchdog_timeout = timeout;
    }

    /// Waits for the newly spawned worker process to attach and signal readiness.
    pub fn wait_worker_ready(
        &self,
        child: &mut Child,
        timeout: Duration,
    ) -> Result<(), OfxHostError> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.region.header().worker_ready.load(Ordering::Acquire) != 0 {
                return Ok(());
            }
            if let Ok(Some(status)) = child.try_wait() {
                return Err(OfxHostError::WorkerCrashed {
                    reason: format!("ofx worker exited before handshake ({status})"),
                    exit_code: status.code(),
                });
            }
            if Instant::now() >= deadline {
                return Err(OfxHostError::WatchdogTimeout {
                    timeout_ms: timeout.as_millis() as u64,
                });
            }
            self.region.wait_worker_to_host(WAIT_SLICE);
        }
    }

    /// Zero-copy mutable view of the mapped input RGBA `f32` frame buffer (`width * height * 4`).
    pub fn input_pixels_mut(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<&mut [f32], OfxHostError> {
        self.validate_dimensions(width, height)?;
        let count = (width as usize) * (height as usize) * 4;
        Ok(self.region.input_slice_mut(count))
    }

    /// Zero-copy read-only view of the rendered output RGBA `f32` frame buffer.
    pub fn output_pixels(&self, width: u32, height: u32) -> Result<&[f32], OfxHostError> {
        self.validate_dimensions(width, height)?;
        let count = (width as usize) * (height as usize) * 4;
        Ok(self.region.output_slice(count))
    }

    /// Dispatches a render over the already-populated shared input buffer and waits for completion.
    /// Zero extra pixel copy on the host side.
    pub fn dispatch_render_in_place(
        &mut self,
        child: &mut Child,
        width: u32,
        height: u32,
        time: f64,
        params: &[ShmParamSlot],
    ) -> Result<(), OfxHostError> {
        self.validate_dimensions(width, height)?;
        self.region.write_host_metadata(
            CMD_RENDER,
            width,
            height,
            time,
            params,
            GpuHandoffHeader::default(),
        );
        self.dispatch_and_wait(child)?;
        let status = self.region.header().status_code.load(Ordering::Acquire);
        self.region
            .header()
            .state
            .store(STATE_IDLE, Ordering::Release);
        if status != 0 {
            return Err(OfxHostError::ActionFailed {
                action: "OfxImageEffectActionRender".into(),
                status: status as i32,
            });
        }
        Ok(())
    }

    /// Convenience helper copying `input` into shared memory, rendering in the isolated worker,
    /// and copying the output back into `output`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_frame(
        &mut self,
        child: &mut Child,
        width: u32,
        height: u32,
        time: f64,
        params: &[ShmParamSlot],
        input: &[f32],
        output: &mut [f32],
    ) -> Result<(), OfxHostError> {
        self.validate_dimensions(width, height)?;
        let count = (width as usize) * (height as usize) * 4;
        if input.len() < count || output.len() < count {
            return Err(OfxHostError::InvalidArgument(format!(
                "frame buffer too small for {width}x{height} RGBA float32"
            )));
        }
        self.region
            .input_slice_mut(count)
            .copy_from_slice(&input[..count]);
        self.dispatch_render_in_place(child, width, height, time, params)?;
        output[..count].copy_from_slice(self.region.output_slice(count));
        Ok(())
    }

    pub fn signal_shutdown(&self) {
        let h = self.region.header();
        h.command.store(CMD_SHUTDOWN, Ordering::Relaxed);
        h.state.store(STATE_SHUTDOWN, Ordering::Release);
        self.region.signal_host_to_worker();
    }

    fn validate_dimensions(&self, width: u32, height: u32) -> Result<(), OfxHostError> {
        let (max_w, max_h) = self.region.max_dimensions();
        if width == 0 || height == 0 || width > max_w || height > max_h {
            return Err(OfxHostError::InvalidArgument(format!(
                "frame dimensions {width}x{height} exceed channel capacity {max_w}x{max_h}"
            )));
        }
        Ok(())
    }

    fn dispatch_and_wait(&self, child: &mut Child) -> Result<(), OfxHostError> {
        let h = self.region.header();
        h.state.store(STATE_HOST_READY, Ordering::Release);
        if h.worker_sleeping.load(Ordering::Acquire) != 0 {
            self.region.signal_host_to_worker();
        }

        for _ in 0..HOST_SPIN_ITERS {
            if h.state.load(Ordering::Acquire) == STATE_WORKER_DONE {
                return Ok(());
            }
            std::hint::spin_loop();
        }

        let deadline = Instant::now() + self.watchdog_timeout;
        loop {
            if h.state.load(Ordering::Acquire) == STATE_WORKER_DONE {
                h.host_sleeping.store(0, Ordering::Release);
                return Ok(());
            }
            if let Ok(Some(status)) = child.try_wait() {
                h.host_sleeping.store(0, Ordering::Release);
                return Err(OfxHostError::WorkerCrashed {
                    reason: format!("ofx worker terminated unexpectedly ({status})"),
                    exit_code: status.code(),
                });
            }
            let now = Instant::now();
            if now >= deadline {
                h.host_sleeping.store(0, Ordering::Release);
                return Err(OfxHostError::WatchdogTimeout {
                    timeout_ms: self.watchdog_timeout.as_millis() as u64,
                });
            }
            h.host_sleeping.store(1, Ordering::Release);
            if h.state.load(Ordering::Acquire) == STATE_WORKER_DONE {
                h.host_sleeping.store(0, Ordering::Release);
                return Ok(());
            }
            if h.worker_sleeping.load(Ordering::Acquire) != 0 {
                self.region.signal_host_to_worker();
            }
            let remaining = deadline.saturating_duration_since(now);
            self.region.wait_worker_to_host(remaining.min(WAIT_SLICE));
            h.host_sleeping.store(0, Ordering::Release);
        }
    }
}

/// Request metadata read by the worker upon wakeup.
pub struct WorkerFrameRequest {
    pub command: u32,
    pub width: u32,
    pub height: u32,
    pub time: f64,
    pub params: BTreeMap<String, OfxParamValue>,
}

/// Worker-side shared-memory frame channel.
pub struct WorkerFrameChannel {
    region: RawShmFrameRegion,
}

impl WorkerFrameChannel {
    pub fn open(name: &str, max_width: u32, max_height: u32) -> Result<Self, OfxHostError> {
        let region = RawShmFrameRegion::open(name, max_width, max_height)?;
        let h = region.header();
        if h.magic.load(Ordering::Acquire) != OFX_SHM_MAGIC
            || h.version.load(Ordering::Acquire) != OFX_SHM_VERSION
        {
            return Err(OfxHostError::Ipc(format!(
                "shared frame channel `{name}` header magic/version mismatch"
            )));
        }
        Ok(Self { region })
    }

    pub fn mark_ready(&self) {
        let h = self.region.header();
        h.worker_ready.store(1, Ordering::Release);
        self.region.signal_worker_to_host();
    }

    /// Blocks until the host submits a frame render request or requests shutdown.
    pub fn wait_request(&self) -> Option<WorkerFrameRequest> {
        self.wait_request_with_stop(None)
    }

    /// Blocks until the host submits a frame render request, requests shutdown, or `parent_eof`
    /// becomes `true` (indicating the host process died / closed its stdin pipe).
    pub fn wait_request_with_stop(
        &self,
        parent_eof: Option<&AtomicBool>,
    ) -> Option<WorkerFrameRequest> {
        let h = self.region.header();
        loop {
            if parent_eof.is_some_and(|f| f.load(Ordering::Acquire)) {
                return None;
            }
            for _ in 0..WORKER_SPIN_ITERS {
                let st = h.state.load(Ordering::Acquire);
                if st == STATE_HOST_READY {
                    return Some(self.read_request_metadata());
                }
                if st == STATE_SHUTDOWN || parent_eof.is_some_and(|f| f.load(Ordering::Relaxed)) {
                    return None;
                }
                std::hint::spin_loop();
            }

            h.worker_sleeping.store(1, Ordering::Release);
            let st = h.state.load(Ordering::Acquire);
            if st == STATE_HOST_READY {
                h.worker_sleeping.store(0, Ordering::Release);
                return Some(self.read_request_metadata());
            }
            if st == STATE_SHUTDOWN || parent_eof.is_some_and(|f| f.load(Ordering::Acquire)) {
                h.worker_sleeping.store(0, Ordering::Release);
                return None;
            }
            self.region.wait_host_to_worker(Duration::from_millis(5));
            h.worker_sleeping.store(0, Ordering::Release);
        }
    }

    fn read_request_metadata(&self) -> WorkerFrameRequest {
        let h = self.region.header();
        let command = h.command.load(Ordering::Acquire);
        let pcount = (h.param_count as usize).min(MAX_OFX_IPC_PARAMS);
        let params = decode_param_slots(&h.params[..pcount]);
        WorkerFrameRequest {
            command,
            width: h.width,
            height: h.height,
            time: h.time,
            params,
        }
    }

    /// Zero-copy `(input, output)` float32 RGBA slices directly inside the shared memory pages.
    pub fn frame_slices_mut(&mut self, width: u32, height: u32) -> (&[f32], &mut [f32]) {
        let count = (width as usize) * (height as usize) * 4;
        self.region.worker_io_slices_mut(count)
    }

    pub fn finish_request(&self, status_code: u32) {
        let h = self.region.header();
        h.status_code.store(status_code, Ordering::Relaxed);
        h.worker_seq.fetch_add(1, Ordering::Relaxed);
        h.state.store(STATE_WORKER_DONE, Ordering::Release);
        if h.host_sleeping.load(Ordering::Acquire) != 0 {
            self.region.signal_worker_to_host();
        }
    }
}
