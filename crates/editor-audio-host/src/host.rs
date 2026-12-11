//! Host-side process supervisor for out-of-process crash-isolated audio plugin slots.
//!
//! Each [`OutOfProcessPluginSlot`] spawns a dedicated `editor-audio-worker` subprocess bound to a
//! lock-free shared-memory stereo audio channel. If a plugin crashes (`SIGSEGV` / access violation /
//! abort) or exceeds the watchdog deadline, the slot immediately transitions to
//! [`PluginSlotState::Crashed`], passes audio through untouched (zero audio dropout on unaffected
//! tracks), emits a structured [`PluginCrashEvent`], and supports clean one-click [`reload`].

use crate::ffi::audio_shm::{MAX_PARAM_CHANGES_PER_BLOCK, ParamChangeSlot};
use crate::ffi::shm::WorkerJobObject;
use crate::ipc::HostAudioChannel;
use crate::{
    DEFAULT_SAMPLE_RATE, MAX_IPC_FRAMES, PluginCrashEvent, PluginHostError, PluginInstanceConfig,
    PluginSlotState,
};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEFAULT_STARTUP_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_WATCHDOG_TIMEOUT: Duration = Duration::from_millis(100);

static NEXT_SHM_ID: AtomicU64 = AtomicU64::new(1);

fn worker_exe_name() -> String {
    format!("editor-audio-worker{}", std::env::consts::EXE_SUFFIX)
}

/// Locates the `editor-audio-worker` binary using an explicit override, `EDITOR_AUDIO_WORKER_BIN`,
/// packaged `resources/app/bin` (or macOS `Resources/app/bin`) fallbacks beside `current_exe()`,
/// directories adjacent to the current executable (including Cargo `target/<profile>/deps/..`),
/// or `CARGO_TARGET_DIR/{debug,release}`.
pub fn resolve_worker_binary(explicit: Option<&Path>) -> Result<PathBuf, PluginHostError> {
    resolve_worker_binary_with(
        explicit,
        std::env::var_os("EDITOR_AUDIO_WORKER_BIN"),
        std::env::current_exe().ok().as_deref(),
        std::env::var_os("CARGO_TARGET_DIR"),
    )
}

fn resolve_worker_binary_with(
    explicit: Option<&Path>,
    env_override: Option<OsString>,
    current_exe: Option<&Path>,
    cargo_target_dir: Option<OsString>,
) -> Result<PathBuf, PluginHostError> {
    if let Some(path) = explicit
        && path.is_file()
    {
        return Ok(path.to_path_buf());
    }
    if let Some(env_path) = env_override {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Ok(p);
        }
    }
    let name = worker_exe_name();
    if let Some(exe) = current_exe
        && let Some(dir) = exe.parent()
    {
        for ancestor in dir.ancestors().take(6) {
            for cand in [
                ancestor.join(&name),
                ancestor
                    .join("resources")
                    .join("app")
                    .join("bin")
                    .join(&name),
                ancestor
                    .join("Resources")
                    .join("app")
                    .join("bin")
                    .join(&name),
                ancestor.join("bin").join(&name),
                ancestor.join("debug").join(&name),
                ancestor.join("release").join(&name),
            ] {
                if cand.is_file() {
                    return Ok(cand);
                }
            }
        }
    }
    if let Some(target_dir) = cargo_target_dir {
        let base = PathBuf::from(target_dir);
        for profile in ["debug", "release"] {
            let cand = base.join(profile).join(&name);
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }
    Err(PluginHostError::WorkerSpawn(format!(
        "could not locate `{name}` binary beside executable, in resources/app/bin, or in CARGO_TARGET_DIR"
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
    stdin_guard: Option<ChildStdin>,
    _job: Option<WorkerJobObject>,
}

impl LiveWorker {
    fn shutdown(mut self) {
        self.channel.signal_shutdown();
        drop(self.stdin_guard.take());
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
        let shm_seq = NEXT_SHM_ID.fetch_add(1, Ordering::Relaxed);
        let shm_name = format!("ed_ap_{:x}_{:x}", std::process::id(), shm_seq);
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
            "--watch-parent-stdin",
        ]);
        if let Some(&gain) = self.config.parameters.get(&crate::worker::PARAM_GAIN) {
            cmd.args(["--gain", &gain.to_string()]);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let mut child = cmd.spawn().map_err(|e| {
            PluginHostError::WorkerSpawn(format!("failed to spawn {}: {e}", worker_bin.display()))
        })?;
        let stdin_guard = child.stdin.take();
        let job = WorkerJobObject::new_kill_on_close()
            .ok()
            .and_then(|j| j.assign(&child).ok().map(|()| j));
        let latency = match channel.wait_worker_ready(&mut child, DEFAULT_STARTUP_TIMEOUT) {
            Ok(lat) => lat,
            Err(err) => {
                drop(stdin_guard);
                let _ = child.kill();
                let _ = child.wait();
                return Err(err);
            }
        };

        self.reported_latency_samples = latency;
        self.live = Some(LiveWorker {
            child,
            channel,
            stdin_guard,
            _job: job,
        });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_worker_binary_finds_packaged_resources_app_bin_and_macos_helper_bundle() {
        let base = std::env::temp_dir().join(format!(
            "ed_audio_resolve_{}_{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let name = worker_exe_name();

        // Windows portable / installed layout: `<AppDir>/Video Editor.exe` -> `<AppDir>/resources/app/bin/<name>`
        let win_root = base.join("win_app");
        let win_bin = win_root
            .join("resources")
            .join("app")
            .join("bin")
            .join(&name);
        std::fs::create_dir_all(win_bin.parent().unwrap()).unwrap();
        std::fs::write(&win_bin, b"stub").unwrap();
        let win_exe = win_root.join("Video Editor.exe");
        let found_win = resolve_worker_binary_with(None, None, Some(&win_exe), None).unwrap();
        assert_eq!(found_win, win_bin);

        // macOS Electron utilityProcess Helper layout:
        // `<App>.app/Contents/Frameworks/App Helper.app/Contents/MacOS/App Helper`
        // -> `<App>.app/Contents/Resources/app/bin/<name>` (4 ancestors up from MacOS)
        let mac_contents = base.join("Video Editor.app").join("Contents");
        let mac_bin = mac_contents
            .join("Resources")
            .join("app")
            .join("bin")
            .join(&name);
        std::fs::create_dir_all(mac_bin.parent().unwrap()).unwrap();
        std::fs::write(&mac_bin, b"stub").unwrap();
        let mac_helper_exe = mac_contents
            .join("Frameworks")
            .join("Video Editor Helper.app")
            .join("Contents")
            .join("MacOS")
            .join("Video Editor Helper");
        let found_mac =
            resolve_worker_binary_with(None, None, Some(&mac_helper_exe), None).unwrap();
        assert_eq!(
            std::fs::canonicalize(&found_mac).unwrap(),
            std::fs::canonicalize(&mac_bin).unwrap()
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
