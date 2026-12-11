//! Cache-line-aligned shared-memory stereo audio ring/block layout shared between the host
//! (`editor-engine`) and isolated plugin worker (`editor-audio-worker`).
//!
//! All raw pointer accesses live in this module behind the atomic handshake state machine so
//! higher-level IPC, worker, and host modules remain 100% safe Rust.

use crate::ffi::shm::{CrossProcessEvent, SharedMemory};
use crate::{MAX_IPC_FRAMES, PluginHostError};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub const SHM_MAGIC: u64 = 0x4544_4155_4449_4F31; // "EDAUDIO1"
pub const SHM_VERSION: u32 = 1;
pub const MAX_PARAM_CHANGES_PER_BLOCK: usize = 64;

pub const STATE_IDLE: u32 = 0;
pub const STATE_HOST_READY: u32 = 1;
pub const STATE_WORKER_DONE: u32 = 2;
pub const STATE_SHUTDOWN: u32 = 3;

pub const CMD_NOP: u32 = 0;
pub const CMD_PROCESS: u32 = 1;
pub const CMD_RESET: u32 = 2;
pub const CMD_QUERY_LATENCY: u32 = 3;
pub const CMD_TRIGGER_CRASH: u32 = 99;
pub const CMD_SHUTDOWN: u32 = 100;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ParamChangeSlot {
    pub param_id: u32,
    pub value: f32,
}

#[repr(C, align(64))]
pub struct SharedAudioBlock {
    pub magic: AtomicU64,
    pub version: AtomicU32,
    pub worker_ready: AtomicU32,
    pub state: AtomicU32,
    pub worker_sleeping: AtomicU32,
    pub host_sleeping: AtomicU32,
    pub command: AtomicU32,
    pub host_seq: AtomicU64,
    pub worker_seq: AtomicU64,
    pub latency_samples: AtomicU32,
    pub status_code: AtomicU32,
    pub frames: u32,
    pub sample_rate: u32,
    pub param_count: u32,
    pub _pad: u32,
    pub params: [ParamChangeSlot; MAX_PARAM_CHANGES_PER_BLOCK],
    pub audio_in_l: [f32; MAX_IPC_FRAMES],
    pub audio_in_r: [f32; MAX_IPC_FRAMES],
    pub audio_out_l: [f32; MAX_IPC_FRAMES],
    pub audio_out_r: [f32; MAX_IPC_FRAMES],
}

/// Owned shared-memory audio channel + cross-process wakeup events.
pub struct SharedAudioShm {
    shm: SharedMemory<SharedAudioBlock>,
    host_to_worker: CrossProcessEvent,
    worker_to_host: CrossProcessEvent,
}

impl SharedAudioShm {
    pub fn create(name: &str) -> Result<Self, PluginHostError> {
        let shm = SharedMemory::<SharedAudioBlock>::create(name)?;
        let host_to_worker = CrossProcessEvent::create(&format!("{name}_h2w"))?;
        let worker_to_host = CrossProcessEvent::create(&format!("{name}_w2h"))?;
        let block = shm.get();
        block.magic.store(SHM_MAGIC, Ordering::Release);
        block.version.store(SHM_VERSION, Ordering::Release);
        block.worker_ready.store(0, Ordering::Release);
        block.state.store(STATE_IDLE, Ordering::Release);
        block.worker_sleeping.store(0, Ordering::Release);
        block.host_sleeping.store(0, Ordering::Release);
        block.command.store(CMD_NOP, Ordering::Release);
        Ok(Self {
            shm,
            host_to_worker,
            worker_to_host,
        })
    }

    pub fn open(name: &str) -> Result<Self, PluginHostError> {
        let shm = SharedMemory::<SharedAudioBlock>::open(name)?;
        let host_to_worker = CrossProcessEvent::open(&format!("{name}_h2w"))?;
        let worker_to_host = CrossProcessEvent::open(&format!("{name}_w2h"))?;
        let block = shm.get();
        if block.magic.load(Ordering::Acquire) != SHM_MAGIC
            || block.version.load(Ordering::Acquire) != SHM_VERSION
        {
            return Err(PluginHostError::Ipc(format!(
                "shared memory `{name}` header magic/version mismatch"
            )));
        }
        Ok(Self {
            shm,
            host_to_worker,
            worker_to_host,
        })
    }

    #[inline]
    pub fn header(&self) -> &SharedAudioBlock {
        self.shm.get()
    }

    #[inline]
    pub fn host_to_worker_event(&self) -> &CrossProcessEvent {
        &self.host_to_worker
    }

    #[inline]
    pub fn worker_to_host_event(&self) -> &CrossProcessEvent {
        &self.worker_to_host
    }

    /// Host side: writes request payload while `state != STATE_HOST_READY`.
    #[inline]
    pub fn write_host_request(
        &self,
        cmd: u32,
        sample_rate: u32,
        params: &[ParamChangeSlot],
        in_l: &[f32],
        in_r: &[f32],
    ) -> usize {
        let frames = in_l.len().min(in_r.len()).min(MAX_IPC_FRAMES);
        let pcount = params.len().min(MAX_PARAM_CHANGES_PER_BLOCK);
        // SAFETY: Host owns the input payload slots whenever `state != STATE_HOST_READY`.
        unsafe {
            let b = &mut *self.shm.as_mut_ptr();
            b.frames = frames as u32;
            b.sample_rate = sample_rate;
            b.param_count = pcount as u32;
            if pcount > 0 {
                b.params[..pcount].copy_from_slice(&params[..pcount]);
            }
            if frames > 0 {
                b.audio_in_l[..frames].copy_from_slice(&in_l[..frames]);
                b.audio_in_r[..frames].copy_from_slice(&in_r[..frames]);
            }
            b.command.store(cmd, Ordering::Relaxed);
            b.host_seq.fetch_add(1, Ordering::Relaxed);
        }
        frames
    }

    /// Host side: reads processed audio after observing `state == STATE_WORKER_DONE`.
    #[inline]
    pub fn read_host_response(&self, frames: usize, out_l: &mut [f32], out_r: &mut [f32]) -> u32 {
        let n = frames.min(out_l.len()).min(out_r.len()).min(MAX_IPC_FRAMES);
        let b = self.shm.get();
        if n > 0 {
            out_l[..n].copy_from_slice(&b.audio_out_l[..n]);
            out_r[..n].copy_from_slice(&b.audio_out_r[..n]);
        }
        b.latency_samples.load(Ordering::Acquire)
    }

    /// Worker side: reads request payload after observing `state == STATE_HOST_READY`.
    #[inline]
    pub fn read_worker_request(
        &self,
        params_out: &mut [ParamChangeSlot; MAX_PARAM_CHANGES_PER_BLOCK],
        in_l_out: &mut [f32; MAX_IPC_FRAMES],
        in_r_out: &mut [f32; MAX_IPC_FRAMES],
    ) -> (u32, usize, u32, usize) {
        let b = self.shm.get();
        let cmd = b.command.load(Ordering::Acquire);
        let frames = (b.frames as usize).min(MAX_IPC_FRAMES);
        let sample_rate = b.sample_rate;
        let pcount = (b.param_count as usize).min(MAX_PARAM_CHANGES_PER_BLOCK);
        if pcount > 0 {
            params_out[..pcount].copy_from_slice(&b.params[..pcount]);
        }
        if frames > 0 {
            in_l_out[..frames].copy_from_slice(&b.audio_in_l[..frames]);
            in_r_out[..frames].copy_from_slice(&b.audio_in_r[..frames]);
        }
        (cmd, frames, sample_rate, pcount)
    }

    /// Worker side: writes processed output payload before storing `STATE_WORKER_DONE`.
    #[inline]
    pub fn write_worker_response(
        &self,
        frames: usize,
        latency_samples: u32,
        status_code: u32,
        out_l: &[f32],
        out_r: &[f32],
    ) {
        let n = frames.min(out_l.len()).min(out_r.len()).min(MAX_IPC_FRAMES);
        // SAFETY: Worker owns the output payload slots while `state == STATE_HOST_READY`.
        unsafe {
            let b = &mut *self.shm.as_mut_ptr();
            if n > 0 {
                b.audio_out_l[..n].copy_from_slice(&out_l[..n]);
                b.audio_out_r[..n].copy_from_slice(&out_r[..n]);
            }
            b.latency_samples.store(latency_samples, Ordering::Relaxed);
            b.status_code.store(status_code, Ordering::Relaxed);
            b.worker_seq.fetch_add(1, Ordering::Relaxed);
        }
    }
}
