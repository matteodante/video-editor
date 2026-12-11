//! Lock-free shared-memory stereo audio IPC channel with adaptive spin + OS event signaling
//! and watchdog supervision. Contains zero `unsafe` code.

use crate::PluginHostError;
use crate::ffi::audio_shm::{
    CMD_PROCESS, CMD_QUERY_LATENCY, CMD_RESET, CMD_SHUTDOWN, CMD_TRIGGER_CRASH,
    MAX_PARAM_CHANGES_PER_BLOCK, ParamChangeSlot, STATE_HOST_READY, STATE_IDLE, STATE_SHUTDOWN,
    STATE_WORKER_DONE, SharedAudioShm,
};
use std::process::Child;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// Short spin window before parking on the OS event (avoids kernel round-trip jitter on hot audio).
const HOST_SPIN_ITERS: u32 = 4_000;
const WORKER_SPIN_ITERS: u32 = 8_000;
const WAIT_SLICE: Duration = Duration::from_millis(2);

/// Host side of an out-of-process shared-memory audio channel.
pub struct HostAudioChannel {
    shm: SharedAudioShm,
    watchdog_timeout: Duration,
}

impl HostAudioChannel {
    pub fn create(name: &str, watchdog_timeout: Duration) -> Result<Self, PluginHostError> {
        Ok(Self {
            shm: SharedAudioShm::create(name)?,
            watchdog_timeout,
        })
    }

    /// Waits for the newly spawned worker process to attach and signal readiness, checking for
    /// early process exit so startup failures report immediately.
    pub fn wait_worker_ready(
        &self,
        child: &mut Child,
        timeout: Duration,
    ) -> Result<u32, PluginHostError> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.shm.header().worker_ready.load(Ordering::Acquire) != 0 {
                return Ok(self.shm.header().latency_samples.load(Ordering::Acquire));
            }
            if let Ok(Some(status)) = child.try_wait() {
                return Err(PluginHostError::WorkerCrashed {
                    reason: format!("worker exited before handshake ({status})"),
                    exit_code: status.code(),
                });
            }
            if Instant::now() >= deadline {
                return Err(PluginHostError::WatchdogTimeout {
                    timeout_ms: timeout.as_millis() as u64,
                });
            }
            self.shm.worker_to_host_event().wait(WAIT_SLICE);
        }
    }

    /// Sends one stereo block + optional parameter updates over shared memory and waits for
    /// completion with crash & watchdog detection. Zero heap allocations on the audio path.
    #[allow(clippy::too_many_arguments)]
    pub fn process_block(
        &self,
        child: &mut Child,
        sample_rate: u32,
        params: &[ParamChangeSlot],
        in_l: &[f32],
        in_r: &[f32],
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) -> Result<u32, PluginHostError> {
        let frames = self
            .shm
            .write_host_request(CMD_PROCESS, sample_rate, params, in_l, in_r);
        self.dispatch_and_wait(child)?;
        let latency = self.shm.read_host_response(frames, out_l, out_r);
        self.shm.header().state.store(STATE_IDLE, Ordering::Release);
        Ok(latency)
    }

    pub fn send_reset(&self, child: &mut Child, sample_rate: u32) -> Result<u32, PluginHostError> {
        let _ = self
            .shm
            .write_host_request(CMD_RESET, sample_rate, &[], &[], &[]);
        self.dispatch_and_wait(child)?;
        let latency = self.shm.header().latency_samples.load(Ordering::Acquire);
        self.shm.header().state.store(STATE_IDLE, Ordering::Release);
        Ok(latency)
    }

    pub fn query_latency(
        &self,
        child: &mut Child,
        sample_rate: u32,
    ) -> Result<u32, PluginHostError> {
        let _ = self
            .shm
            .write_host_request(CMD_QUERY_LATENCY, sample_rate, &[], &[], &[]);
        self.dispatch_and_wait(child)?;
        let latency = self.shm.header().latency_samples.load(Ordering::Acquire);
        self.shm.header().state.store(STATE_IDLE, Ordering::Release);
        Ok(latency)
    }

    pub fn send_trigger_crash(
        &self,
        child: &mut Child,
        sample_rate: u32,
    ) -> Result<(), PluginHostError> {
        let _ = self
            .shm
            .write_host_request(CMD_TRIGGER_CRASH, sample_rate, &[], &[], &[]);
        self.dispatch_and_wait(child)
    }

    pub fn signal_shutdown(&self) {
        let h = self.shm.header();
        h.command.store(CMD_SHUTDOWN, Ordering::Relaxed);
        h.state.store(STATE_SHUTDOWN, Ordering::Release);
        self.shm.host_to_worker_event().signal();
    }

    fn dispatch_and_wait(&self, child: &mut Child) -> Result<(), PluginHostError> {
        let h = self.shm.header();
        h.state.store(STATE_HOST_READY, Ordering::Release);
        if h.worker_sleeping.load(Ordering::Acquire) != 0 {
            self.shm.host_to_worker_event().signal();
        }

        // Fast adaptive spin: sub-millisecond completion with zero kernel waits when worker is hot.
        for _ in 0..HOST_SPIN_ITERS {
            if h.state.load(Ordering::Acquire) == STATE_WORKER_DONE {
                return Ok(());
            }
            std::hint::spin_loop();
        }

        // Fallback: check child exit and wait on cross-process event until watchdog deadline.
        let deadline = Instant::now() + self.watchdog_timeout;
        loop {
            if h.state.load(Ordering::Acquire) == STATE_WORKER_DONE {
                h.host_sleeping.store(0, Ordering::Release);
                return Ok(());
            }
            if let Ok(Some(status)) = child.try_wait() {
                h.host_sleeping.store(0, Ordering::Release);
                return Err(PluginHostError::WorkerCrashed {
                    reason: format!("plugin worker terminated unexpectedly ({status})"),
                    exit_code: status.code(),
                });
            }
            let now = Instant::now();
            if now >= deadline {
                h.host_sleeping.store(0, Ordering::Release);
                return Err(PluginHostError::WatchdogTimeout {
                    timeout_ms: self.watchdog_timeout.as_millis() as u64,
                });
            }
            h.host_sleeping.store(1, Ordering::Release);
            // Re-check after advertising sleep to prevent lost wakeup.
            if h.state.load(Ordering::Acquire) == STATE_WORKER_DONE {
                h.host_sleeping.store(0, Ordering::Release);
                return Ok(());
            }
            // Re-signal worker in case it entered sleep right before our state store.
            if h.worker_sleeping.load(Ordering::Acquire) != 0 {
                self.shm.host_to_worker_event().signal();
            }
            let remaining = deadline.saturating_duration_since(now);
            self.shm
                .worker_to_host_event()
                .wait(remaining.min(WAIT_SLICE));
            h.host_sleeping.store(0, Ordering::Release);
        }
    }
}

/// Worker side of an out-of-process shared-memory audio channel.
pub struct WorkerAudioChannel {
    shm: SharedAudioShm,
}

impl WorkerAudioChannel {
    pub fn open(name: &str) -> Result<Self, PluginHostError> {
        Ok(Self {
            shm: SharedAudioShm::open(name)?,
        })
    }

    pub fn mark_ready(&self, initial_latency_samples: u32) {
        let h = self.shm.header();
        h.latency_samples
            .store(initial_latency_samples, Ordering::Release);
        h.worker_ready.store(1, Ordering::Release);
        self.shm.worker_to_host_event().signal();
    }

    /// Signals clean worker loop termination when the parent host's stdin pipe reaches EOF.
    pub fn signal_parent_eof(&self) {
        let h = self.shm.header();
        h.command.store(CMD_SHUTDOWN, Ordering::Relaxed);
        h.state.store(STATE_SHUTDOWN, Ordering::Release);
        self.shm.host_to_worker_event().signal();
    }

    /// Blocks until the host submits a work command or signals shutdown.
    pub fn wait_request(
        &self,
        params_out: &mut [ParamChangeSlot; MAX_PARAM_CHANGES_PER_BLOCK],
        in_l_out: &mut [f32; crate::MAX_IPC_FRAMES],
        in_r_out: &mut [f32; crate::MAX_IPC_FRAMES],
    ) -> Option<(u32, usize, u32, usize)> {
        let h = self.shm.header();
        loop {
            for _ in 0..WORKER_SPIN_ITERS {
                let st = h.state.load(Ordering::Acquire);
                if st == STATE_HOST_READY {
                    return Some(self.shm.read_worker_request(params_out, in_l_out, in_r_out));
                }
                if st == STATE_SHUTDOWN {
                    return None;
                }
                std::hint::spin_loop();
            }

            h.worker_sleeping.store(1, Ordering::Release);
            let st = h.state.load(Ordering::Acquire);
            if st == STATE_HOST_READY {
                h.worker_sleeping.store(0, Ordering::Release);
                return Some(self.shm.read_worker_request(params_out, in_l_out, in_r_out));
            }
            if st == STATE_SHUTDOWN {
                h.worker_sleeping.store(0, Ordering::Release);
                return None;
            }
            self.shm
                .host_to_worker_event()
                .wait(Duration::from_millis(5));
            h.worker_sleeping.store(0, Ordering::Release);
        }
    }

    pub fn finish_request(
        &self,
        frames: usize,
        latency_samples: u32,
        status_code: u32,
        out_l: &[f32],
        out_r: &[f32],
    ) {
        self.shm
            .write_worker_response(frames, latency_samples, status_code, out_l, out_r);
        let h = self.shm.header();
        h.state.store(STATE_WORKER_DONE, Ordering::Release);
        if h.host_sleeping.load(Ordering::Acquire) != 0 {
            self.shm.worker_to_host_event().signal();
        }
    }
}
