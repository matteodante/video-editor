//! OpenFX 1.5 bundle discovery and crash-isolated out-of-process scanner.
//!
//! Scans standard OS OpenFX directories (`OFX_PLUGIN_PATH`, Windows
//! `CommonProgramFiles\OFX\Plugins`, macOS `/Library/OFX/Plugins` & `~/Library/OFX/Plugins`,
//! Linux `/usr/OFX/Plugins`) plus user-configured directories for `.ofx.bundle` packages and
//! resolves platform binaries under `Contents/{Win64,MacOS-arm64,MacOS,Linux-x86-64}/*.ofx`.

use crate::ofx::ffi::host_impl::{builtin_ofx_descriptors, inspect_ofx_binary_in_process};
use crate::ofx::host::resolve_ofx_worker_binary;
use crate::ofx::platform::WorkerJobObject;
use crate::{OfxHostError, OfxPluginDescriptor};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Default bounded timeout for a single out-of-process OpenFX plugin probe.
pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_PROBE_PIPE_BYTES: u64 = 4 * 1024 * 1024;

/// Result of scanning OpenFX 1.5 plugin directories.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfxScanReport {
    pub plugins: Vec<OfxPluginDescriptor>,
    pub scanned_paths: Vec<String>,
    pub failed_paths: Vec<String>,
    pub elapsed_ms: u64,
}

/// Returns standard OpenFX 1.5 OS plugin search paths plus any `OFX_PLUGIN_PATH` entries.
pub fn default_ofx_search_paths() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(env_paths) = std::env::var_os("OFX_PLUGIN_PATH") {
        for p in std::env::split_paths(&env_paths) {
            if !p.as_os_str().is_empty() {
                dirs.push(p);
            }
        }
    }
    #[cfg(windows)]
    {
        if let Some(common) = std::env::var_os("CommonProgramFiles") {
            dirs.push(PathBuf::from(common).join("OFX").join("Plugins"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/Library/OFX/Plugins"));
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join("Library/OFX/Plugins"));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        dirs.push(PathBuf::from("/usr/OFX/Plugins"));
    }
    dirs
}

fn platform_bundle_subdirs() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        &["Win64"]
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        &["MacOS-arm64", "MacOS", "MacOS-x86-64"]
    }
    #[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
    {
        &["MacOS", "MacOS-x86-64"]
    }
    #[cfg(all(unix, not(target_os = "macos"), target_arch = "aarch64"))]
    {
        &["Linux-aarch64", "Linux-x86-64"]
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_arch = "aarch64")))]
    {
        &["Linux-x86-64"]
    }
}

/// Resolves all `.ofx` binaries inside a single `.ofx.bundle` directory for the current platform.
pub fn resolve_bundle_binaries(bundle_dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let contents = bundle_dir.join("Contents");
    for sub in platform_bundle_subdirs() {
        let arch_dir = contents.join(sub);
        let Ok(entries) = std::fs::read_dir(&arch_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("ofx"))
            {
                found.push(p);
            }
        }
        if !found.is_empty() {
            break;
        }
    }
    found.sort();
    found
}

fn is_ofx_bundle_dir(path: &Path) -> bool {
    path.is_dir()
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().ends_with(".ofx.bundle"))
}

/// Discovers OpenFX binary files under `root` (supporting a direct `.ofx` file, a single
/// `.ofx.bundle` directory, or a directory tree of `.ofx.bundle` packages up to depth 4).
pub fn discover_ofx_binaries(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        if depth > 4 {
            return;
        }
        if is_ofx_bundle_dir(dir) {
            out.extend(resolve_bundle_binaries(dir));
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if is_ofx_bundle_dir(&path) {
                out.extend(resolve_bundle_binaries(&path));
            } else if path.is_file()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("ofx"))
            {
                out.push(path);
            } else if path.is_dir() {
                walk(&path, depth + 1, out);
            }
        }
    }

    let mut out = Vec::new();
    if root.exists() {
        if root.is_file()
            && root
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("ofx"))
        {
            out.push(root.to_path_buf());
        } else if root.is_dir() {
            walk(root, 0, &mut out);
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Probes a single `.ofx` binary in-process (intended to run strictly inside `editor-ofx-worker`).
pub fn probe_ofx_binary_in_process(path: &Path) -> Result<Vec<OfxPluginDescriptor>, OfxHostError> {
    inspect_ofx_binary_in_process(path)
}

/// Sentinel line written by `editor-ofx-worker --probe` immediately before its JSON payload so
/// third-party `.ofx` binaries printing diagnostic text to C `stdout` never corrupt parsing.
pub const PROBE_JSON_SENTINEL: &str = "__EDITOR_OFX_PROBE_JSON__";

fn drain_pipe_bounded<R: Read + Send + 'static>(
    pipe: Option<R>,
) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(r) = pipe {
            let _ = r.take(MAX_PROBE_PIPE_BYTES).read_to_end(&mut out);
        }
        out
    })
}

fn run_command_with_timeout(cmd: &mut Command, timeout: Duration) -> Result<Output, OfxHostError> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| OfxHostError::WorkerSpawn(format!("failed to run ofx scanner worker: {e}")))?;
    let job = WorkerJobObject::new_kill_on_close()
        .ok()
        .and_then(|j| j.assign(&child).ok().map(|()| j));
    let stdout_handle = drain_pipe_bounded(child.stdout.take());
    let stderr_handle = drain_pipe_bounded(child.stderr.take());
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    drop(job);
                    let _ = child.wait();
                    return Err(OfxHostError::WatchdogTimeout {
                        timeout_ms: timeout.as_millis() as u64,
                    });
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => {
                let _ = child.kill();
                drop(job);
                let _ = child.wait();
                return Err(OfxHostError::WorkerSpawn(format!(
                    "failed while waiting on ofx scanner worker: {e}"
                )));
            }
        }
    };
    drop(job);
    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// Probes a single `.ofx` binary inside a fresh isolated `editor-ofx-worker --probe <binary>`
/// subprocess with a bounded timeout so a defective, modal-dialog, or hung plugin binary can never
/// crash or block the host.
pub fn probe_ofx_binary_out_of_process(
    path: &Path,
    worker_bin: Option<&Path>,
) -> Result<Vec<OfxPluginDescriptor>, OfxHostError> {
    probe_ofx_binary_out_of_process_with_timeout(path, worker_bin, DEFAULT_PROBE_TIMEOUT)
}

/// Same as [`probe_ofx_binary_out_of_process`], with an explicit subprocess timeout.
pub fn probe_ofx_binary_out_of_process_with_timeout(
    path: &Path,
    worker_bin: Option<&Path>,
    timeout: Duration,
) -> Result<Vec<OfxPluginDescriptor>, OfxHostError> {
    let worker = resolve_ofx_worker_binary(worker_bin)?;
    let mut cmd = Command::new(&worker);
    cmd.args(["--probe", &path.to_string_lossy()]);
    let output = run_command_with_timeout(&mut cmd, timeout)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(OfxHostError::WorkerCrashed {
            reason: format!("ofx probe failed for {}: {}", path.display(), stderr.trim()),
            exit_code: output.status.code(),
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let json_slice = stdout
        .rsplit_once(PROBE_JSON_SENTINEL)
        .map_or(stdout.as_ref(), |(_, tail)| tail)
        .trim();
    serde_json::from_str::<Vec<OfxPluginDescriptor>>(json_slice).map_err(|e| {
        OfxHostError::InvalidPlugin(format!("invalid probe JSON for {}: {e}", path.display()))
    })
}

/// Scans `extra_dirs` (plus standard OS OpenFX paths when `include_defaults` is true), probing
/// each discovered `.ofx` binary either out-of-process (recommended for host) or in-process
/// (inside `editor-ofx-worker --scan`).
pub fn scan_ofx_plugins(
    extra_dirs: &[PathBuf],
    include_defaults: bool,
    out_of_process: bool,
    include_builtins: bool,
    worker_bin: Option<&Path>,
) -> OfxScanReport {
    let started = std::time::Instant::now();
    let mut dirs = Vec::new();
    if include_defaults {
        dirs.extend(default_ofx_search_paths());
    }
    dirs.extend(extra_dirs.iter().cloned());

    let mut report = OfxScanReport::default();
    if include_builtins {
        report.plugins.extend(builtin_ofx_descriptors());
    }

    let mut binaries = Vec::new();
    for dir in &dirs {
        report
            .scanned_paths
            .push(dir.to_string_lossy().into_owned());
        binaries.extend(discover_ofx_binaries(dir));
    }
    binaries.sort();
    binaries.dedup();

    for bin in binaries {
        let res = if out_of_process {
            probe_ofx_binary_out_of_process(&bin, worker_bin)
        } else {
            probe_ofx_binary_in_process(&bin)
        };
        match res {
            Ok(list) => report.plugins.extend(list),
            Err(_) => report.failed_paths.push(bin.to_string_lossy().into_owned()),
        }
    }

    report.elapsed_ms = started.elapsed().as_millis() as u64;
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ofx_scanner_subprocess_timeout_kills_and_reaps_hung_process() {
        #[cfg(windows)]
        let mut cmd = {
            let mut c = Command::new("cmd");
            c.args(["/C", "ping", "-n", "30", "127.0.0.1"]);
            c
        };
        #[cfg(not(windows))]
        let mut cmd = {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        };

        let started = Instant::now();
        let err = run_command_with_timeout(&mut cmd, Duration::from_millis(150))
            .expect_err("hung OFX probe subprocess must time out");
        let elapsed = started.elapsed();
        assert!(
            matches!(err, OfxHostError::WatchdogTimeout { .. }),
            "expected WatchdogTimeout, got {err:?}"
        );
        assert!(
            elapsed < Duration::from_secs(3),
            "timeout kill/reap took too long: {elapsed:?}"
        );
    }
}
