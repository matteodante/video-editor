//! Host-side process supervisor for out-of-process crash-isolated audio plugin slots.
//!
//! Each [`OutOfProcessPluginSlot`] spawns a dedicated `editor-audio-worker` subprocess bound to a
//! lock-free shared-memory stereo audio channel. If a plugin crashes (`SIGSEGV` / access violation /
//! abort) or exceeds the watchdog deadline, the slot immediately transitions to
//! [`PluginSlotState::Crashed`], passes audio through untouched (zero audio dropout on unaffected
//! tracks), emits a structured [`PluginCrashEvent`], and supports clean one-click [`reload`].

use crate::ffi::audio_shm::{MAX_PARAM_CHANGES_PER_BLOCK, ParamChangeSlot};
use crate::ipc::HostAudioChannel;
use crate::{
    DEFAULT_SAMPLE_RATE, MAX_IPC_FRAMES, PluginCrashEvent, PluginHostError, PluginInstanceConfig,
    PluginSlotState,
};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEFAULT_STARTUP_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_WATCHDOG_TIMEOUT: Duration = Duration::from_millis(100);

fn worker_exe_name() -> String {
    format!("editor-audio-worker{}", std::env::consts::EXE_SUFFIX)
}

/// Locates the `editor-audio-worker` binary using an explicit override, `EDITOR_AUDIO_WORKER_BIN`,
/// or directories adjacent to the current executable (including Cargo `target/<profile>/deps/..`).
pub fn resolve_worker_binary(explicit: Option<&Path>) -> Result<PathBuf, PluginHostError> {
    if let Some(path) = explicit
        && path.is_file()
    {
        return Ok(path.to_path_buf());
    }
    if let Some(env_path) = std::env::var_os("EDITOR_AUDIO_WORKER_BIN") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Ok(p);
        }
    }
    let name = worker_exe_name();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let candidates = [
            dir.join(&name),
            dir.parent()
                .map_or_else(|| dir.join(&name), |p| p.join(&name)),
            dir.join("debug").join(&name),
            dir.join("release").join(&name),
        ];
        for cand in candidates {
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }
    if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR") {
        let base = PathBuf::from(target_dir);
        for profile in ["debug", "release"] {
            let cand = base.join(profile).join(&name);
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }
    Err(PluginHostError::WorkerSpawn(format!(
        "could not locate `{name}` binary beside executable or in CARGO_TARGET_DIR"
    )))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

struct LiveWorker {
    child: Child,
    channel: HostAudioChannel,
}

impl LiveWorker {
    fn shutdown(mut self) {
        self.channel.signal_shutdown();
        let deadline = std::time::Instant::now() + Duration::from_millis(50);
        while std::time::Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Host handle owning one out-of-process plugin instance with crash isolation and reload support.
pub struct OutOfProcessPluginSlot {
    config: PluginInstanceConfig,
    sample_rate: u32,
    worker_bin: Option<PathBuf>,
    watchdog_timeout: Duration,
    live: Option<LiveWorker>,
    state: PluginSlotState,
    reported_latency_samples: u32,
    crash_count: u32,
    pending_params: Vec<ParamChangeSlot>,
    crash_events: Vec<PluginCrashEvent>,
    in_l: Vec<f32>,
    in_r: Vec<f32>,
    out_l: Vec<f32>,
    out_r: Vec<f32>,
    spawn_seq: u64,
}

impl OutOfProcessPluginSlot {
    pub fn spawn(
        config: PluginInstanceConfig,
        sample_rate: u32,
        worker_bin: Option<PathBuf>,
    ) -> Result<Self, PluginHostError> {
        let mut slot = Self {
            reported_latency_samples: config.initial_latency_samples,
            state: if config.bypassed {
                PluginSlotState::Bypassed
            } else {
                PluginSlotState::Unloaded
            },
            config,
            sample_rate: if sample_rate == 0 {
                DEFAULT_SAMPLE_RATE
            } else {
                sample_rate
            },
            worker_bin,
            watchdog_timeout: DEFAULT_WATCHDOG_TIMEOUT,
            live: None,
            crash_count: 0,
            pending_params: Vec::with_capacity(MAX_PARAM_CHANGES_PER_BLOCK),
            crash_events: Vec::new(),
            in_l: vec![0.0; MAX_IPC_FRAMES],
            in_r: vec![0.0; MAX_IPC_FRAMES],
            out_l: vec![0.0; MAX_IPC_FRAMES],
            out_r: vec![0.0; MAX_IPC_FRAMES],
            spawn_seq: 0,
        };
        slot.launch_worker()?;
        Ok(slot)
    }

    pub fn set_watchdog_timeout(&mut self, timeout: Duration) {
        self.watchdog_timeout = timeout;
    }

    pub fn config(&self) -> &PluginInstanceConfig {
        &self.config
    }

    pub fn state(&self) -> &PluginSlotState {
        &self.state
    }

    /// Active latency reported to the PDC solver (returns `0` when bypassed or crashed).
    pub fn active_latency_samples(&self) -> u32 {
        match self.state {
            PluginSlotState::Ready => self.reported_latency_samples,
            PluginSlotState::Bypassed
            | PluginSlotState::Crashed { .. }
            | PluginSlotState::Unloaded => 0,
        }
    }

    pub fn reported_latency_samples(&self) -> u32 {
        self.reported_latency_samples
    }

    pub fn set_bypassed(&mut self, bypassed: bool) {
        self.config.bypassed = bypassed;
        if !matches!(self.state, PluginSlotState::Crashed { .. }) {
            self.state = if bypassed {
                PluginSlotState::Bypassed
            } else if self.live.is_some() {
                PluginSlotState::Ready
            } else {
                PluginSlotState::Unloaded
            };
        }
    }

    pub fn set_parameter(&mut self, param_id: u32, value: f64) {
        self.config.parameters.insert(param_id, value);
        if self.pending_params.len() < MAX_PARAM_CHANGES_PER_BLOCK {
            self.pending_params.push(ParamChangeSlot {
                param_id,
                value: value as f32,
            });
        }
    }

    pub fn drain_crash_events(&mut self) -> Vec<PluginCrashEvent> {
        std::mem::take(&mut self.crash_events)
    }

    /// Processes stereo interleaved `f64` audio in place (zero heap allocations on steady state).
    /// Returns `true` if a crash occurred during this block (caller should refresh PDC).
    pub fn process_interleaved_f64(&mut self, interleaved: &mut [f64], frames: usize) -> bool {
        if frames == 0 || !matches!(self.state, PluginSlotState::Ready) {
            return false;
        }
        let mut offset = 0;
        while offset < frames {
            let chunk = (frames - offset).min(MAX_IPC_FRAMES);
            for i in 0..chunk {
                let s = (offset + i) * 2;
                self.in_l[i] = interleaved[s] as f32;
                self.in_r[i] = interleaved[s + 1] as f32;
            }
            let crashed = self.process_planar_chunk(chunk);
            if crashed {
                // Keep original dry audio untouched on crash!
                return true;
            }
            for i in 0..chunk {
                let s = (offset + i) * 2;
                interleaved[s] = f64::from(self.out_l[i]);
                interleaved[s + 1] = f64::from(self.out_r[i]);
            }
            offset += chunk;
        }
        false
    }

    /// Processes planar `f32` stereo buffers (length <= `MAX_IPC_FRAMES`) directly.
    pub fn process_planar_f32(&mut self, left: &mut [f32], right: &mut [f32]) -> bool {
        let frames = left.len().min(right.len()).min(MAX_IPC_FRAMES);
        if frames == 0 || !matches!(self.state, PluginSlotState::Ready) {
            return false;
        }
        self.in_l[..frames].copy_from_slice(&left[..frames]);
        self.in_r[..frames].copy_from_slice(&right[..frames]);
        if self.process_planar_chunk(frames) {
            return true;
        }
        left[..frames].copy_from_slice(&self.out_l[..frames]);
        right[..frames].copy_from_slice(&self.out_r[..frames]);
        false
    }

    fn process_planar_chunk(&mut self, frames: usize) -> bool {
        let Some(live) = self.live.as_mut() else {
            return false;
        };
        let res = live.channel.process_block(
            &mut live.child,
            self.sample_rate,
            &self.pending_params,
            &self.in_l[..frames],
            &self.in_r[..frames],
            &mut self.out_l[..frames],
            &mut self.out_r[..frames],
        );
        self.pending_params.clear();
        match res {
            Ok(latency) => {
                self.reported_latency_samples = latency;
                false
            }
            Err(err) => {
                self.handle_crash(err);
                true
            }
        }
    }

    pub fn reset(&mut self) {
        if let Some(live) = self.live.as_mut()
            && let Err(err) = live.channel.send_reset(&mut live.child, self.sample_rate)
        {
            self.handle_crash(err);
        }
    }

    /// Sends an explicit crash trigger to a `builtin.crasher` worker for crash-isolation tests.
    pub fn trigger_test_crash(&mut self) {
        if let Some(live) = self.live.as_mut()
            && let Err(err) = live
                .channel
                .send_trigger_crash(&mut live.child, self.sample_rate)
        {
            self.handle_crash(err);
        }
    }

    /// Tears down any crashed or stale worker and respawns a fresh isolated worker, restoring all
    /// saved parameters and returning the slot to `Ready` (or `Bypassed` if bypassed).
    pub fn reload(&mut self) -> Result<(), PluginHostError> {
        if let Some(live) = self.live.take() {
            live.shutdown();
        }
        self.launch_worker()
    }

    fn launch_worker(&mut self) -> Result<(), PluginHostError> {
        let worker_bin = resolve_worker_binary(self.worker_bin.as_deref())?;
        self.spawn_seq = self.spawn_seq.wrapping_add(1);
        let shm_name = format!(
            "ed_ap_{}_{}_{}_{}",
            std::process::id(),
            now_ms() & 0xFFFFF,
            self.spawn_seq,
            self.config
                .slot_id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .take(8)
                .collect::<String>()
        );
        let channel = HostAudioChannel::create(&shm_name, self.watchdog_timeout)?;

        let mut cmd = Command::new(&worker_bin);
        cmd.args([
            "--shm",
            &shm_name,
            "--format",
            self.config.format.as_str(),
            "--plugin-id",
            &self.config.plugin_id,
            "--plugin-path",
            &self.config.path,
            "--sample-rate",
            &self.sample_rate.to_string(),
            "--latency",
            &self.config.initial_latency_samples.to_string(),
        ]);
        if let Some(&gain) = self.config.parameters.get(&crate::worker::PARAM_GAIN) {
            cmd.args(["--gain", &gain.to_string()]);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let mut child = cmd.spawn().map_err(|e| {
            PluginHostError::WorkerSpawn(format!("failed to spawn {}: {e}", worker_bin.display()))
        })?;
        let latency = match channel.wait_worker_ready(&mut child, DEFAULT_STARTUP_TIMEOUT) {
            Ok(lat) => lat,
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err);
            }
        };

        self.reported_latency_samples = latency;
        self.live = Some(LiveWorker { child, channel });
        self.pending_params.clear();
        for (&param_id, &value) in &self.config.parameters {
            // Do not re-arm a test crash parameter automatically upon user reload.
            if param_id == crate::worker::PARAM_TRIGGER_CRASH {
                continue;
            }
            if self.pending_params.len() < MAX_PARAM_CHANGES_PER_BLOCK {
                self.pending_params.push(ParamChangeSlot {
                    param_id,
                    value: value as f32,
                });
            }
        }
        self.state = if self.config.bypassed {
            PluginSlotState::Bypassed
        } else {
            PluginSlotState::Ready
        };
        Ok(())
    }

    fn handle_crash(&mut self, err: PluginHostError) {
        let (reason, exit_code) = match err {
            PluginHostError::WorkerCrashed { reason, exit_code } => (reason, exit_code),
            other => (other.to_string(), None),
        };
        if let Some(mut live) = self.live.take() {
            let _ = live.child.kill();
            let _ = live.child.wait();
        }
        self.crash_count = self.crash_count.saturating_add(1);
        self.state = PluginSlotState::Crashed {
            reason: reason.clone(),
            crash_count: self.crash_count,
        };
        self.crash_events.push(PluginCrashEvent {
            strip_id: self.config.strip_id.clone(),
            slot_id: self.config.slot_id.clone(),
            plugin_id: self.config.plugin_id.clone(),
            plugin_name: self.config.plugin_name.clone(),
            format: self.config.format,
            reason,
            crash_count: self.crash_count,
            exit_code,
            timestamp_ms: now_ms(),
        });
    }
}

impl Drop for OutOfProcessPluginSlot {
    fn drop(&mut self) {
        if let Some(live) = self.live.take() {
            live.shutdown();
        }
    }
}
