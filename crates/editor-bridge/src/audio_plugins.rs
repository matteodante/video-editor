//! N-API bridge for out-of-process audio plugin scanning, PDC graph calculation, and native
//! Win32 `HWND` / macOS Cocoa `NSView` plugin editor window coordination.

use editor_audio_host::pdc::{PdcPlan, PdcStripNode, compute_pdc};
use editor_audio_host::platform::{PluginWindowHost, PluginWindowRecord};
use editor_audio_host::scanner::{
    PluginScanReport, default_search_paths, probe_bundle_in_process, probe_bundle_out_of_process,
    scan_plugins,
};
use editor_audio_host::{
    NativeWindowHandle, PluginDescriptor, PluginFormat, PluginParamInfo, PluginWindowBounds,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

fn reason(e: impl std::fmt::Display) -> Error {
    Error::new(Status::GenericFailure, e.to_string())
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct AudioPluginParamJs {
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default_value: f64,
    pub unit: String,
    pub automatable: bool,
}

impl From<PluginParamInfo> for AudioPluginParamJs {
    fn from(p: PluginParamInfo) -> Self {
        Self {
            id: p.id,
            name: p.name,
            min: p.min,
            max: p.max,
            default_value: p.default_value,
            unit: p.unit,
            automatable: p.automatable,
        }
    }
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct AudioPluginDescriptorJs {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub format: String,
    pub path: String,
    pub category: String,
    pub has_gui: bool,
    pub initial_latency_samples: u32,
    pub parameters: Vec<AudioPluginParamJs>,
}

impl From<PluginDescriptor> for AudioPluginDescriptorJs {
    fn from(d: PluginDescriptor) -> Self {
        Self {
            id: d.id,
            name: d.name,
            vendor: d.vendor,
            version: d.version,
            format: d.format.as_str().to_owned(),
            path: d.path,
            category: d.category,
            has_gui: d.has_gui,
            initial_latency_samples: d.initial_latency_samples,
            parameters: d.parameters.into_iter().map(Into::into).collect(),
        }
    }
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct AudioPluginScanReportJs {
    pub plugins: Vec<AudioPluginDescriptorJs>,
    pub scanned_paths: Vec<String>,
    pub failed_paths: Vec<String>,
    pub elapsed_ms: f64,
}

impl From<PluginScanReport> for AudioPluginScanReportJs {
    fn from(r: PluginScanReport) -> Self {
        Self {
            plugins: r.plugins.into_iter().map(Into::into).collect(),
            scanned_paths: r.scanned_paths,
            failed_paths: r.failed_paths,
            elapsed_ms: r.elapsed_ms as f64,
        }
    }
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct PdcStripInputJs {
    pub insert_latency_samples: u32,
    pub output: Option<u32>,
    pub send_targets: Vec<u32>,
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct PdcStripPlanJs {
    pub input_arrival_samples: u32,
    pub output_latency_samples: u32,
    pub output_delay_samples: u32,
    pub send_delays_samples: Vec<u32>,
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct PdcPlanJs {
    pub strips: Vec<PdcStripPlanJs>,
    pub master_latency_samples: u32,
}

impl From<PdcPlan> for PdcPlanJs {
    fn from(plan: PdcPlan) -> Self {
        Self {
            strips: plan
                .strips
                .into_iter()
                .map(|s| PdcStripPlanJs {
                    input_arrival_samples: s.input_arrival_samples,
                    output_latency_samples: s.output_latency_samples,
                    output_delay_samples: s.output_delay_samples,
                    send_delays_samples: s.send_delays_samples,
                })
                .collect(),
            master_latency_samples: plan.master_latency_samples,
        }
    }
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct PluginWindowRecordJs {
    pub window_id: String,
    pub strip_id: String,
    pub slot_id: String,
    pub plugin_name: String,
    pub platform: String,
    pub handle: String,
    pub width: u32,
    pub height: u32,
    pub resizable: bool,
}

impl From<PluginWindowRecord> for PluginWindowRecordJs {
    fn from(rec: PluginWindowRecord) -> Self {
        let (platform, handle) = match rec.parent {
            NativeWindowHandle::Win32Hwnd(h) => ("win32Hwnd".to_owned(), h.to_string()),
            NativeWindowHandle::CocoaNsView(h) => ("cocoaNsView".to_owned(), h.to_string()),
        };
        Self {
            window_id: rec.window_id,
            strip_id: rec.strip_id,
            slot_id: rec.slot_id,
            plugin_name: rec.plugin_name,
            platform,
            handle,
            width: rec.bounds.width,
            height: rec.bounds.height,
            resizable: rec.bounds.resizable,
        }
    }
}

/// Returns standard OS directories searched for CLAP and VST3 audio plugins.
#[napi(js_name = "audioPluginDefaultSearchPaths")]
pub fn audio_plugin_default_search_paths() -> Vec<String> {
    default_search_paths()
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

pub struct ScanAudioPluginsTask {
    extra_dirs: Vec<PathBuf>,
    include_defaults: bool,
    out_of_process: bool,
}

impl Task for ScanAudioPluginsTask {
    type Output = AudioPluginScanReportJs;
    type JsValue = AudioPluginScanReportJs;

    fn compute(&mut self) -> Result<Self::Output> {
        Ok(scan_plugins(&self.extra_dirs, self.include_defaults, self.out_of_process).into())
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

/// Scans standard OS directories and optional user directories for CLAP, VST3, and macOS AU plugins off the JS loop.
#[napi(js_name = "scanAudioPlugins")]
pub fn scan_audio_plugins(
    extra_dirs: Option<Vec<String>>,
    include_defaults: Option<bool>,
    out_of_process: Option<bool>,
) -> AsyncTask<ScanAudioPluginsTask> {
    let extra_dirs: Vec<PathBuf> = extra_dirs
        .unwrap_or_default()
        .into_iter()
        .map(PathBuf::from)
        .collect();
    AsyncTask::new(ScanAudioPluginsTask {
        extra_dirs,
        include_defaults: include_defaults.unwrap_or(true),
        out_of_process: out_of_process.unwrap_or(true),
    })
}

/// Probes a single `.clap` or `.vst3` bundle, returning its exported plugin descriptors.
#[napi(js_name = "probeAudioPlugin")]
pub fn probe_audio_plugin(
    path: String,
    format: Option<String>,
    out_of_process: Option<bool>,
) -> Result<Vec<AudioPluginDescriptorJs>> {
    let fmt = match format.as_deref() {
        Some(raw) => PluginFormat::parse(raw)
            .ok_or_else(|| reason(format!("unknown audio plugin format `{raw}`")))?,
        None => match Path::new(&path)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("clap") => PluginFormat::Clap,
            Some("vst3") => PluginFormat::Vst3,
            _ => {
                return Err(reason(format!(
                    "cannot infer plugin format from `{path}` (expected .clap or .vst3)"
                )));
            }
        },
    };
    let list = if out_of_process.unwrap_or(true) {
        probe_bundle_out_of_process(fmt, Path::new(&path)).map_err(reason)?
    } else {
        probe_bundle_in_process(fmt, Path::new(&path)).map_err(reason)?
    };
    Ok(list.into_iter().map(Into::into).collect())
}

/// Computes automatic per-bus Plugin Delay Compensation delays for a topologically ordered strip DAG.
#[napi(js_name = "computeAudioPdc")]
pub fn compute_audio_pdc(strips: Vec<PdcStripInputJs>) -> PdcPlanJs {
    let nodes: Vec<PdcStripNode> = strips
        .into_iter()
        .map(|s| PdcStripNode {
            insert_latency_samples: s.insert_latency_samples,
            output: s.output.map(|o| o as usize),
            send_targets: s.send_targets.into_iter().map(|t| t as usize).collect(),
        })
        .collect();
    compute_pdc(&nodes).into()
}

fn parse_native_handle(platform: &str, handle: &str) -> Result<NativeWindowHandle> {
    let raw = handle
        .trim()
        .parse::<u64>()
        .map_err(|e| reason(format!("invalid native window handle `{handle}`: {e}")))?;
    match platform {
        "win32" | "win32Hwnd" | "hwnd" => Ok(NativeWindowHandle::Win32Hwnd(raw)),
        "darwin" | "cocoa" | "cocoaNsView" | "nsview" => Ok(NativeWindowHandle::CocoaNsView(raw)),
        other => Err(reason(format!(
            "unsupported native plugin window platform `{other}`"
        ))),
    }
}

/// Stateful coordinator for native Win32 `HWND` and macOS Cocoa `NSView` plugin editor windows.
#[napi]
pub struct AudioPluginWindowHost {
    inner: Mutex<PluginWindowHost>,
}

#[napi]
impl AudioPluginWindowHost {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(PluginWindowHost::new()),
        }
    }

    #[napi]
    #[allow(
        clippy::too_many_arguments,
        reason = "N-API flat positional JS arguments"
    )]
    pub fn open_window(
        &self,
        strip_id: String,
        slot_id: String,
        plugin_name: String,
        platform: String,
        handle: String,
        width: Option<u32>,
        height: Option<u32>,
        resizable: Option<bool>,
    ) -> Result<PluginWindowRecordJs> {
        let native = parse_native_handle(&platform, &handle)?;
        let bounds = PluginWindowBounds {
            width: width.unwrap_or(800),
            height: height.unwrap_or(520),
            resizable: resizable.unwrap_or(true),
        };
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| reason("plugin window host lock poisoned"))?;
        guard
            .open_window(&strip_id, &slot_id, &plugin_name, native, bounds)
            .map(Into::into)
            .map_err(reason)
    }

    #[napi]
    pub fn resize_window(
        &self,
        strip_id: String,
        slot_id: String,
        width: u32,
        height: u32,
    ) -> Result<PluginWindowRecordJs> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| reason("plugin window host lock poisoned"))?;
        guard
            .resize_window(&strip_id, &slot_id, width, height)
            .map(Into::into)
            .map_err(reason)
    }

    #[napi]
    pub fn close_window(&self, strip_id: String, slot_id: String) -> Result<bool> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| reason("plugin window host lock poisoned"))?;
        Ok(guard.close_window(&strip_id, &slot_id))
    }

    #[napi]
    pub fn close_all(&self) -> Result<u32> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| reason("plugin window host lock poisoned"))?;
        Ok(guard.close_all() as u32)
    }

    #[napi]
    pub fn open_count(&self) -> Result<u32> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| reason("plugin window host lock poisoned"))?;
        Ok(guard.open_count() as u32)
    }

    #[napi]
    pub fn list_windows(&self) -> Result<Vec<PluginWindowRecordJs>> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| reason("plugin window host lock poisoned"))?;
        Ok(guard.list().into_iter().map(Into::into).collect())
    }
}

impl Default for AudioPluginWindowHost {
    fn default() -> Self {
        Self::new()
    }
}
