//! Host-side process supervisor for out-of-process crash-isolated OpenFX 1.5 image effects.
//!
//! Each [`OutOfProcessOfxSlot`] owns a dedicated `editor-ofx-worker` child process bound to a
//! shared-memory RGBA float32 frame channel. On any OS crash (`SIGSEGV`, `STATUS_ACCESS_VIOLATION`,
//! abort) or watchdog timeout, the slot immediately transitions to [`OfxSlotState::Crashed`],
//! bypasses the effect by copying the unmodified input frame to the output, records a structured
//! [`OfxCrashEvent`], and supports clean one-click [`OutOfProcessOfxSlot::reload`].

use crate::ofx::params::OfxParamValue;
use crate::ofx::platform::WorkerJobObject;
use crate::ofx::shm::{HostFrameChannel, encode_param_slots};
use crate::{OfxCrashEvent, OfxHostError, OfxInstanceConfig, OfxSlotState};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEFAULT_STARTUP_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_WATCHDOG_TIMEOUT: Duration = Duration::from_secs(5);

static NEXT_SHM_ID: AtomicU64 = AtomicU64::new(1);

fn worker_exe_name() -> String {
    format!("editor-ofx-worker{}", std::env::consts::EXE_SUFFIX)
}

/// Locates the `editor-ofx-worker` binary using an explicit override, `EDITOR_OFX_WORKER_BIN`,
/// packaged `resources/app/bin` (or macOS `Resources/app/bin`) fallbacks beside `current_exe()`,
/// ancestors of `current_exe()`, or `CARGO_TARGET_DIR/{debug,release}`.
pub fn resolve_ofx_worker_binary(explicit: Option<&Path>) -> Result<PathBuf, OfxHostError> {
    resolve_ofx_worker_binary_with(
        explicit,
        std::env::var_os("EDITOR_OFX_WORKER_BIN"),
        std::env::current_exe().ok().as_deref(),
        std::env::var_os("CARGO_TARGET_DIR"),
    )
}

fn resolve_ofx_worker_binary_with(
    explicit: Option<&Path>,
    env_override: Option<OsString>,
    current_exe: Option<&Path>,
    cargo_target_dir: Option<OsString>,
) -> Result<PathBuf, OfxHostError> {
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
    Err(OfxHostError::WorkerSpawn(format!(
        "could not locate `{name}` binary beside executable, in resources/app/bin, or in CARGO_TARGET_DIR"
    )))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Outcome of rendering a single frame through [`OutOfProcessOfxSlot`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfxRenderOutcome {
    /// Worker rendered the frame normally.
    Rendered,
    /// Effect was bypassed (user disabled or already crashed); output equals unmodified input.
    Bypassed,
    /// Worker crashed or timed out during this render; output equals unmodified input and a
    /// structured [`OfxCrashEvent`] was recorded.
    CrashedAndBypassed,
}

struct LiveWorker {
    child: Child,
    channel: HostFrameChannel,
    stdin_guard: Option<ChildStdin>,
    _job: Option<WorkerJobObject>,
}

impl LiveWorker {
    fn shutdown(mut self) {
        self.channel.signal_shutdown();
        drop(self.stdin_guard.take());
        let deadline = std::time::Instant::now() + Duration::from_millis(100);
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

/// Supervised out-of-process OpenFX 1.5 plugin instance.
pub struct OutOfProcessOfxSlot {
    config: OfxInstanceConfig,
    max_width: u32,
    max_height: u32,
    worker_bin: Option<PathBuf>,
    watchdog_timeout: Duration,
    live: Option<LiveWorker>,
    state: OfxSlotState,
    crash_count: u32,
    crash_events: Vec<OfxCrashEvent>,
}

impl OutOfProcessOfxSlot {
    pub fn spawn(
        config: OfxInstanceConfig,
        max_width: u32,
        max_height: u32,
        worker_bin: Option<PathBuf>,
    ) -> Result<Self, OfxHostError> {
        let mut slot = Self {
            state: if config.bypassed {
                OfxSlotState::Bypassed
            } else {
                OfxSlotState::Unloaded
            },
            config,
            max_width: max_width.max(1),
            max_height: max_height.max(1),
            worker_bin,
            watchdog_timeout: DEFAULT_WATCHDOG_TIMEOUT,
            live: None,
            crash_count: 0,
            crash_events: Vec::new(),
        };
        slot.launch_worker()?;
        Ok(slot)
    }

    pub fn set_watchdog_timeout(&mut self, timeout: Duration) {
        self.watchdog_timeout = timeout;
        if let Some(live) = self.live.as_mut() {
            live.channel.set_watchdog_timeout(timeout);
        }
    }

    pub fn config(&self) -> &OfxInstanceConfig {
        &self.config
    }

    pub fn state(&self) -> &OfxSlotState {
        &self.state
    }

    pub fn max_dimensions(&self) -> (u32, u32) {
        (self.max_width, self.max_height)
    }

    pub fn shm_bytes(&self) -> usize {
        self.live.as_ref().map_or(0, |l| l.channel.total_bytes())
    }

    pub fn set_bypassed(&mut self, bypassed: bool) {
        self.config.bypassed = bypassed;
        if !matches!(self.state, OfxSlotState::Crashed { .. }) {
            self.state = if bypassed {
                OfxSlotState::Bypassed
            } else if self.live.is_some() {
                OfxSlotState::Ready
            } else {
                OfxSlotState::Unloaded
            };
        }
    }

    pub fn set_param(&mut self, name: impl Into<String>, value: OfxParamValue) {
        self.config.parameters.insert(name.into(), value);
    }

    pub fn drain_crash_events(&mut self) -> Vec<OfxCrashEvent> {
        std::mem::take(&mut self.crash_events)
    }

    pub fn crash_events(&self) -> &[OfxCrashEvent] {
        &self.crash_events
    }

    /// Renders an RGBA `f32` frame through the isolated OpenFX worker.
    ///
    /// If the worker crashes or times out, `output` receives an exact copy of unmodified `input`,
    /// the slot enters [`OfxSlotState::Crashed`], and [`OfxRenderOutcome::CrashedAndBypassed`] is
    /// returned without propagating a panic or killing the host.
    pub fn render_rgba_f32(
        &mut self,
        time: f64,
        width: u32,
        height: u32,
        param_overrides: Option<&BTreeMap<String, OfxParamValue>>,
        input: &[f32],
        output: &mut [f32],
    ) -> Result<OfxRenderOutcome, OfxHostError> {
        self.render_rgba_f32_mode(time, width, height, param_overrides, input, output, false)
    }

    pub fn render_rgba_f32_strict(
        &mut self,
        time: f64,
        width: u32,
        height: u32,
        param_overrides: Option<&BTreeMap<String, OfxParamValue>>,
        input: &[f32],
        output: &mut [f32],
    ) -> Result<OfxRenderOutcome, OfxHostError> {
        self.render_rgba_f32_mode(time, width, height, param_overrides, input, output, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_rgba_f32_mode(
        &mut self,
        time: f64,
        width: u32,
        height: u32,
        param_overrides: Option<&BTreeMap<String, OfxParamValue>>,
        input: &[f32],
        output: &mut [f32],
        strict: bool,
    ) -> Result<OfxRenderOutcome, OfxHostError> {
        let expected = (width as usize) * (height as usize) * 4;
        if input.len() < expected || output.len() < expected {
            return Err(OfxHostError::InvalidArgument(format!(
                "RGBA float32 buffers too small for {width}x{height}"
            )));
        }
        match &self.state {
            OfxSlotState::Ready => {}
            OfxSlotState::Bypassed => {
                output[..expected].copy_from_slice(&input[..expected]);
                return Ok(OfxRenderOutcome::Bypassed);
            }
            OfxSlotState::Crashed { reason, .. } if strict => {
                return Err(OfxHostError::WorkerCrashed {
                    reason: reason.clone(),
                    exit_code: None,
                });
            }
            OfxSlotState::Unloaded if strict => {
                return Err(OfxHostError::WorkerSpawn(format!(
                    "OFX plugin `{}` is not loaded",
                    self.config.plugin_id
                )));
            }
            OfxSlotState::Crashed { .. } | OfxSlotState::Unloaded => {
                output[..expected].copy_from_slice(&input[..expected]);
                return Ok(OfxRenderOutcome::Bypassed);
            }
        }

        if width > self.max_width || height > self.max_height {
            self.max_width = self.max_width.max(width);
            self.max_height = self.max_height.max(height);
            self.reload()?;
        }

        let effective_params = match param_overrides {
            Some(ov) => {
                let mut merged = self.config.parameters.clone();
                for (k, v) in ov {
                    merged.insert(k.clone(), v.clone());
                }
                merged
            }
            None => self.config.parameters.clone(),
        };
        let encoded = encode_param_slots(&effective_params);

        let Some(live) = self.live.as_mut() else {
            if strict {
                return Err(OfxHostError::WorkerSpawn(format!(
                    "OFX plugin `{}` worker is not running",
                    self.config.plugin_id
                )));
            }
            output[..expected].copy_from_slice(&input[..expected]);
            return Ok(OfxRenderOutcome::Bypassed);
        };

        match live.channel.render_frame(
            &mut live.child,
            width,
            height,
            time,
            &encoded,
            &input[..expected],
            &mut output[..expected],
        ) {
            Ok(()) => Ok(OfxRenderOutcome::Rendered),
            Err(err) => {
                output[..expected].copy_from_slice(&input[..expected]);
                let (reason, exit_code) = match &err {
                    OfxHostError::WorkerCrashed { reason, exit_code } => {
                        (reason.clone(), *exit_code)
                    }
                    other => (other.to_string(), None),
                };
                self.handle_crash(err);
                if strict {
                    Err(OfxHostError::WorkerCrashed { reason, exit_code })
                } else {
                    Ok(OfxRenderOutcome::CrashedAndBypassed)
                }
            }
        }
    }

    /// Zero-copy shared-memory render path: caller populates the mapped shared-memory input buffer
    /// directly via `fill_input`, the worker executes `OfxImageEffectActionRender` in-place from
    /// shared input to shared output, and `consume_output` reads directly from mapped shared memory.
    pub fn render_zero_copy<FIn, FOut>(
        &mut self,
        time: f64,
        width: u32,
        height: u32,
        param_overrides: Option<&BTreeMap<String, OfxParamValue>>,
        fill_input: FIn,
        consume_output: FOut,
    ) -> Result<OfxRenderOutcome, OfxHostError>
    where
        FIn: FnOnce(&mut [f32]),
        FOut: FnOnce(&[f32]),
    {
        if !matches!(self.state, OfxSlotState::Ready) {
            return Ok(OfxRenderOutcome::Bypassed);
        }
        if width > self.max_width || height > self.max_height {
            self.max_width = self.max_width.max(width);
            self.max_height = self.max_height.max(height);
            self.reload()?;
        }

        let effective_params = match param_overrides {
            Some(ov) => {
                let mut merged = self.config.parameters.clone();
                for (k, v) in ov {
                    merged.insert(k.clone(), v.clone());
                }
                merged
            }
            None => self.config.parameters.clone(),
        };
        let encoded = encode_param_slots(&effective_params);

        let Some(live) = self.live.as_mut() else {
            return Ok(OfxRenderOutcome::Bypassed);
        };
        {
            let dst = live.channel.input_pixels_mut(width, height)?;
            fill_input(dst);
        }
        match live
            .channel
            .dispatch_render_in_place(&mut live.child, width, height, time, &encoded)
        {
            Ok(()) => {
                let out = live.channel.output_pixels(width, height)?;
                consume_output(out);
                Ok(OfxRenderOutcome::Rendered)
            }
            Err(err) => {
                self.handle_crash(err);
                Ok(OfxRenderOutcome::CrashedAndBypassed)
            }
        }
    }

    /// Tears down any crashed or stale worker and respawns a clean isolated worker, restoring all
    /// saved parameters (excluding any one-shot test crash trigger) and returning to `Ready`.
    pub fn reload(&mut self) -> Result<(), OfxHostError> {
        if let Some(live) = self.live.take() {
            live.shutdown();
        }
        self.config.parameters.remove("triggerCrash");
        self.launch_worker()
    }

    fn launch_worker(&mut self) -> Result<(), OfxHostError> {
        let worker_bin = resolve_ofx_worker_binary(self.worker_bin.as_deref())?;
        let shm_seq = NEXT_SHM_ID.fetch_add(1, Ordering::Relaxed);
        let shm_name = format!("ed_ofx_{:x}_{:x}", std::process::id(), shm_seq);
        let channel = HostFrameChannel::create(
            &shm_name,
            self.max_width,
            self.max_height,
            self.watchdog_timeout,
        )?;

        let mut cmd = Command::new(&worker_bin);
        cmd.args([
            "--shm",
            &shm_name,
            "--plugin-id",
            &self.config.plugin_id,
            "--max-width",
            &self.max_width.to_string(),
            "--max-height",
            &self.max_height.to_string(),
            "--watch-parent-stdin",
        ]);
        if !self.config.bundle_path.is_empty() {
            cmd.args(["--plugin-path", &self.config.bundle_path]);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let mut child = cmd.spawn().map_err(|e| {
            OfxHostError::WorkerSpawn(format!("failed to spawn {}: {e}", worker_bin.display()))
        })?;
        let stdin_guard = child.stdin.take();
        let job = WorkerJobObject::new_kill_on_close()
            .ok()
            .and_then(|j| j.assign(&child).ok().map(|()| j));
        if let Err(err) = channel.wait_worker_ready(&mut child, DEFAULT_STARTUP_TIMEOUT) {
            drop(stdin_guard);
            let _ = child.kill();
            let _ = child.wait();
            return Err(err);
        }

        self.live = Some(LiveWorker {
            child,
            channel,
            stdin_guard,
            _job: job,
        });
        self.state = if self.config.bypassed {
            OfxSlotState::Bypassed
        } else {
            OfxSlotState::Ready
        };
        Ok(())
    }

    fn handle_crash(&mut self, err: OfxHostError) {
        let (reason, exit_code) = match err {
            OfxHostError::WorkerCrashed { reason, exit_code } => (reason, exit_code),
            other => (other.to_string(), None),
        };
        if let Some(mut live) = self.live.take() {
            let _ = live.child.kill();
            let _ = live.child.wait();
        }
        self.crash_count = self.crash_count.saturating_add(1);
        self.state = OfxSlotState::Crashed {
            reason: reason.clone(),
            crash_count: self.crash_count,
        };
        self.crash_events.push(OfxCrashEvent {
            instance_id: self.config.instance_id.clone(),
            layer_id: self.config.layer_id.clone(),
            plugin_id: self.config.plugin_id.clone(),
            plugin_name: self.config.plugin_name.clone(),
            reason,
            crash_count: self.crash_count,
            exit_code,
            timestamp_ms: now_ms(),
        });
    }
}

impl Drop for OutOfProcessOfxSlot {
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
    fn resolve_ofx_worker_binary_finds_packaged_resources_app_bin_and_macos_helper_bundle() {
        let base = std::env::temp_dir().join(format!(
            "ed_ofx_resolve_{}_{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let name = worker_exe_name();

        let win_root = base.join("win_app");
        let win_bin = win_root
            .join("resources")
            .join("app")
            .join("bin")
            .join(&name);
        std::fs::create_dir_all(win_bin.parent().unwrap()).unwrap();
        std::fs::write(&win_bin, b"stub").unwrap();
        let win_exe = win_root.join("Video Editor.exe");
        let found_win = resolve_ofx_worker_binary_with(None, None, Some(&win_exe), None).unwrap();
        assert_eq!(found_win, win_bin);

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
            resolve_ofx_worker_binary_with(None, None, Some(&mac_helper_exe), None).unwrap();
        assert_eq!(
            std::fs::canonicalize(&found_mac).unwrap(),
            std::fs::canonicalize(&mac_bin).unwrap()
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn render_rgba_f32_strict_distinguishes_bypassed_from_crashed_and_unloaded() {
        let make_slot = |state: OfxSlotState, bypassed: bool| OutOfProcessOfxSlot {
            config: OfxInstanceConfig {
                instance_id: "fx-1".into(),
                layer_id: "layer-1".into(),
                plugin_id: "org.test.fx".into(),
                plugin_name: "Test FX".into(),
                bundle_path: String::new(),
                bypassed,
                parameters: BTreeMap::new(),
            },
            max_width: 2,
            max_height: 1,
            worker_bin: None,
            watchdog_timeout: DEFAULT_WATCHDOG_TIMEOUT,
            live: None,
            state,
            crash_count: 1,
            crash_events: Vec::new(),
        };
        let input = vec![0.2_f32; 8];
        let mut output = vec![0.0_f32; 8];

        let mut bypassed = make_slot(OfxSlotState::Bypassed, true);
        assert_eq!(
            bypassed
                .render_rgba_f32_strict(0.0, 2, 1, None, &input, &mut output)
                .unwrap(),
            OfxRenderOutcome::Bypassed
        );

        let mut crashed = make_slot(
            OfxSlotState::Crashed {
                reason: "SIGSEGV".into(),
                crash_count: 1,
            },
            false,
        );
        assert_eq!(
            crashed
                .render_rgba_f32(0.0, 2, 1, None, &input, &mut output)
                .unwrap(),
            OfxRenderOutcome::Bypassed
        );
        let err = crashed
            .render_rgba_f32_strict(0.0, 2, 1, None, &input, &mut output)
            .unwrap_err();
        assert!(err.to_string().contains("SIGSEGV"));

        let mut unloaded = make_slot(OfxSlotState::Unloaded, false);
        assert!(
            unloaded
                .render_rgba_f32_strict(0.0, 2, 1, None, &input, &mut output)
                .is_err()
        );
    }
}
