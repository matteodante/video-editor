//! Host-side process supervisor for out-of-process crash-isolated OpenFX 1.5 image effects.
//!
//! Each [`OutOfProcessOfxSlot`] owns a dedicated `editor-ofx-worker` child process bound to a
//! shared-memory RGBA float32 frame channel. On any OS crash (`SIGSEGV`, `STATUS_ACCESS_VIOLATION`,
//! abort) or watchdog timeout, the slot immediately transitions to [`OfxSlotState::Crashed`],
//! bypasses the effect by copying the unmodified input frame to the output, records a structured
//! [`OfxCrashEvent`], and supports clean one-click [`OutOfProcessOfxSlot::reload`].

use crate::ofx::params::OfxParamValue;
use crate::ofx::shm::{HostFrameChannel, encode_param_slots};
use crate::{OfxCrashEvent, OfxHostError, OfxInstanceConfig, OfxSlotState};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEFAULT_STARTUP_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_WATCHDOG_TIMEOUT: Duration = Duration::from_secs(5);

fn worker_exe_name() -> String {
    format!("editor-ofx-worker{}", std::env::consts::EXE_SUFFIX)
}

/// Locates the `editor-ofx-worker` binary using an explicit override, `EDITOR_OFX_WORKER_BIN`,
/// ancestors of `current_exe()`, or `CARGO_TARGET_DIR/{debug,release}`.
pub fn resolve_ofx_worker_binary(explicit: Option<&Path>) -> Result<PathBuf, OfxHostError> {
    if let Some(path) = explicit
        && path.is_file()
    {
        return Ok(path.to_path_buf());
    }
    if let Some(env_path) = std::env::var_os("EDITOR_OFX_WORKER_BIN") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Ok(p);
        }
    }
    let name = worker_exe_name();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for ancestor in dir.ancestors().take(5) {
            for cand in [
                ancestor.join(&name),
                ancestor.join("debug").join(&name),
                ancestor.join("release").join(&name),
            ] {
                if cand.is_file() {
                    return Ok(cand);
                }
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
    Err(OfxHostError::WorkerSpawn(format!(
        "could not locate `{name}` binary beside executable or in CARGO_TARGET_DIR"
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
}

impl LiveWorker {
    fn shutdown(mut self) {
        self.channel.signal_shutdown();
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
    spawn_seq: u64,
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
            spawn_seq: 0,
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
        let expected = (width as usize) * (height as usize) * 4;
        if input.len() < expected || output.len() < expected {
            return Err(OfxHostError::InvalidArgument(format!(
                "RGBA float32 buffers too small for {width}x{height}"
            )));
        }
        if !matches!(self.state, OfxSlotState::Ready) {
            output[..expected].copy_from_slice(&input[..expected]);
            return Ok(OfxRenderOutcome::Bypassed);
        }

        // Resize shared memory channel transparently if a larger frame arrives.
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
                self.handle_crash(err);
                Ok(OfxRenderOutcome::CrashedAndBypassed)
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
        self.spawn_seq = self.spawn_seq.wrapping_add(1);
        let suffix: String = self
            .config
            .instance_id
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(6)
            .collect();
        let shm_name = format!(
            "ed_ofx_{}_{}_{}_{}",
            std::process::id(),
            now_ms() & 0xFFFF,
            self.spawn_seq,
            suffix
        );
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
        ]);
        if !self.config.bundle_path.is_empty() {
            cmd.args(["--plugin-path", &self.config.bundle_path]);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let mut child = cmd.spawn().map_err(|e| {
            OfxHostError::WorkerSpawn(format!("failed to spawn {}: {e}", worker_bin.display()))
        })?;
        if let Err(err) = channel.wait_worker_ready(&mut child, DEFAULT_STARTUP_TIMEOUT) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err);
        }

        self.live = Some(LiveWorker { child, channel });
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
