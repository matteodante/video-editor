//! Cross-platform CLAP, VST3, and AudioUnit plugin scanner with standard OS directories,
//! custom user paths, fast bundle discovery, and optional crash-isolated out-of-process probing.

use crate::ffi::{audiounit, clap, vst3};
use crate::host::resolve_worker_binary;
use crate::{PluginDescriptor, PluginFormat, PluginHostError};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Result of scanning system and custom plugin directories.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginScanReport {
    pub plugins: Vec<PluginDescriptor>,
    pub scanned_paths: Vec<String>,
    pub failed_paths: Vec<String>,
    pub elapsed_ms: u64,
}

/// Returns the standard OS search directories for CLAP, VST3, and AudioUnit plugins.
pub fn default_search_paths() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(windows)]
    {
        if let Some(common) = std::env::var_os("CommonProgramFiles") {
            let base = PathBuf::from(common);
            dirs.push(base.join("CLAP"));
            dirs.push(base.join("VST3"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let base = PathBuf::from(local).join("Programs").join("Common");
            dirs.push(base.join("CLAP"));
            dirs.push(base.join("VST3"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/Library/Audio/Plug-Ins/CLAP"));
        dirs.push(PathBuf::from("/Library/Audio/Plug-Ins/VST3"));
        if let Some(home) = std::env::var_os("HOME") {
            let h = PathBuf::from(home).join("Library/Audio/Plug-Ins");
            dirs.push(h.join("CLAP"));
            dirs.push(h.join("VST3"));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        dirs.push(PathBuf::from("/usr/lib/clap"));
        dirs.push(PathBuf::from("/usr/local/lib/clap"));
        dirs.push(PathBuf::from("/usr/lib/vst3"));
        dirs.push(PathBuf::from("/usr/local/lib/vst3"));
        if let Some(home) = std::env::var_os("HOME") {
            let h = PathBuf::from(home);
            dirs.push(h.join(".clap"));
            dirs.push(h.join(".vst3"));
        }
    }
    dirs
}

/// Discovers `.clap` and `.vst3` bundle paths recursively under `root` (bounded depth = 4).
pub fn discover_plugin_bundles(root: &Path) -> Vec<(PluginFormat, PathBuf)> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<(PluginFormat, PathBuf)>) {
        if depth > 4 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase);
            match ext.as_deref() {
                Some("clap") => {
                    out.push((PluginFormat::Clap, path));
                }
                Some("vst3") => {
                    out.push((PluginFormat::Vst3, path));
                }
                _ if path.is_dir() => walk(&path, depth + 1, out),
                _ => {}
            }
        }
    }

    let mut out = Vec::new();
    if root.exists() {
        let ext = root
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        match ext.as_deref() {
            Some("clap") => out.push((PluginFormat::Clap, root.to_path_buf())),
            Some("vst3") => out.push((PluginFormat::Vst3, root.to_path_buf())),
            _ if root.is_dir() => walk(root, 0, &mut out),
            _ => {}
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// Probes a single plugin bundle in-process (intended to be invoked inside `editor-audio-worker --scan`
/// or in direct unit tests).
pub fn probe_bundle_in_process(
    format: PluginFormat,
    path: &Path,
) -> Result<Vec<PluginDescriptor>, PluginHostError> {
    match format {
        PluginFormat::Clap => clap::inspect_clap_bundle(path),
        PluginFormat::Vst3 => vst3::inspect_vst3_bundle(path),
        PluginFormat::AudioUnit => Ok(audiounit::scan_system_audiounits()),
        PluginFormat::BuiltinTest => Ok(crate::worker::builtin_test_descriptors()),
    }
}

/// Probes a single plugin bundle inside an isolated `editor-audio-worker --scan` child process
/// so a defective or ABI-incompatible binary can never crash the main application.
pub fn probe_bundle_out_of_process(
    format: PluginFormat,
    path: &Path,
) -> Result<Vec<PluginDescriptor>, PluginHostError> {
    let worker = resolve_worker_binary(None)?;
    let output = Command::new(&worker)
        .args(["--scan", format.as_str(), &path.to_string_lossy()])
        .output()
        .map_err(|e| PluginHostError::WorkerSpawn(format!("failed to run scanner worker: {e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(PluginHostError::WorkerCrashed {
            reason: format!(
                "scanner probe failed for {}: {}",
                path.display(),
                stderr.trim()
            ),
            exit_code: output.status.code(),
        });
    }
    serde_json::from_slice::<Vec<PluginDescriptor>>(&output.stdout).map_err(|e| {
        PluginHostError::InvalidPlugin(format!("invalid scanner JSON for {}: {e}", path.display()))
    })
}

/// Scans `search_dirs` (or default OS directories when `include_defaults` is true) plus macOS
/// system AudioUnits, returning discovered plugin descriptors and any failed paths.
pub fn scan_plugins(
    extra_dirs: &[PathBuf],
    include_defaults: bool,
    out_of_process: bool,
) -> PluginScanReport {
    let started = std::time::Instant::now();
    let mut dirs = Vec::new();
    if include_defaults {
        dirs.extend(default_search_paths());
    }
    dirs.extend(extra_dirs.iter().cloned());

    let mut report = PluginScanReport::default();
    let mut bundles = Vec::new();
    for dir in &dirs {
        report
            .scanned_paths
            .push(dir.to_string_lossy().into_owned());
        bundles.extend(discover_plugin_bundles(dir));
    }

    for (format, bundle) in bundles {
        let res = if out_of_process {
            probe_bundle_out_of_process(format, &bundle)
        } else {
            probe_bundle_in_process(format, &bundle)
        };
        match res {
            Ok(list) => report.plugins.extend(list),
            Err(_) => report
                .failed_paths
                .push(bundle.to_string_lossy().into_owned()),
        }
    }

    if include_defaults {
        report.plugins.extend(audiounit::scan_system_audiounits());
    }

    report.elapsed_ms = started.elapsed().as_millis() as u64;
    report
}
