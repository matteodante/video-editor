//! N-API bridge for crash-isolated OpenFX 1.5 plugin discovery, typed parameter inspection,
//! one-click worker reload, and crash event reporting.

use editor_engine::render_graph::plugins::OfxPluginPool;
use editor_plugins::ofx::params::{OfxParamDescriptor, OfxParamType, OfxParamValue};
use editor_plugins::{
    OfxCrashEvent, OfxGpuSupport, OfxPluginDescriptor, OfxScanReport, builtin_ofx_descriptors,
    probe_ofx_binary_out_of_process, scan_ofx_plugins,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

fn reason(e: impl std::fmt::Display) -> Error {
    Error::new(Status::GenericFailure, e.to_string())
}

struct OfxBridgeState {
    catalog: Vec<OfxPluginDescriptor>,
    pool: OfxPluginPool,
}

impl Default for OfxBridgeState {
    fn default() -> Self {
        Self {
            catalog: builtin_ofx_descriptors(),
            pool: OfxPluginPool::with_default_limits(None),
        }
    }
}

fn ofx_host_state() -> &'static Mutex<OfxBridgeState> {
    static OFX_HOST: OnceLock<Mutex<OfxBridgeState>> = OnceLock::new();
    OFX_HOST.get_or_init(|| Mutex::new(OfxBridgeState::default()))
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct OfxGpuSupportJs {
    pub metal: bool,
    pub cuda: bool,
    pub opencl: bool,
    pub opengl: bool,
}

impl From<OfxGpuSupport> for OfxGpuSupportJs {
    fn from(g: OfxGpuSupport) -> Self {
        Self {
            metal: g.metal,
            cuda: g.cuda,
            opencl: g.opencl,
            opengl: g.opengl,
        }
    }
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct OfxParamDescriptorJs {
    pub name: String,
    pub label: String,
    pub script_name: String,
    pub hint: String,
    pub param_type: String,
    pub parent_group: Option<String>,
    pub default_json: Option<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub display_min: Option<f64>,
    pub display_max: Option<f64>,
    pub increment: Option<f64>,
    pub choices: Vec<String>,
    pub animatable: bool,
    pub secret: bool,
    pub enabled: bool,
}

fn param_type_str(t: OfxParamType) -> &'static str {
    match t {
        OfxParamType::Double => "double",
        OfxParamType::Int => "int",
        OfxParamType::Boolean => "boolean",
        OfxParamType::Rgba => "rgba",
        OfxParamType::Rgb => "rgb",
        OfxParamType::Double2D => "double2d",
        OfxParamType::Choice => "choice",
        OfxParamType::String => "string",
        OfxParamType::Group => "group",
    }
}

fn default_value_json(v: &OfxParamValue) -> Option<String> {
    serde_json::to_string(v).ok()
}

impl From<OfxParamDescriptor> for OfxParamDescriptorJs {
    fn from(p: OfxParamDescriptor) -> Self {
        Self {
            name: p.name,
            label: p.label,
            script_name: p.script_name,
            hint: p.hint,
            param_type: param_type_str(p.param_type).to_owned(),
            parent_group: p.parent_group,
            default_json: p.default_value.as_ref().and_then(default_value_json),
            min: p.min,
            max: p.max,
            display_min: p.display_min,
            display_max: p.display_max,
            increment: p.increment,
            choices: p.choices,
            animatable: p.animatable,
            secret: p.secret,
            enabled: p.enabled,
        }
    }
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct OfxPluginDescriptorJs {
    pub id: String,
    pub name: String,
    pub grouping: String,
    pub description: String,
    pub version: String,
    pub api_version: i32,
    pub bundle_path: String,
    pub supported_contexts: Vec<String>,
    pub gpu: OfxGpuSupportJs,
    pub parameters: Vec<OfxParamDescriptorJs>,
    pub builtin: bool,
}

impl From<OfxPluginDescriptor> for OfxPluginDescriptorJs {
    fn from(d: OfxPluginDescriptor) -> Self {
        Self {
            id: d.id,
            name: d.name,
            grouping: d.grouping,
            description: d.description,
            version: d.version,
            api_version: d.api_version,
            bundle_path: d.bundle_path,
            supported_contexts: d.supported_contexts,
            gpu: d.gpu.into(),
            parameters: d.parameters.into_iter().map(Into::into).collect(),
            builtin: d.builtin,
        }
    }
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct OfxScanReportJs {
    pub plugins: Vec<OfxPluginDescriptorJs>,
    pub scanned_paths: Vec<String>,
    pub failed_paths: Vec<String>,
    pub elapsed_ms: f64,
}

impl From<OfxScanReport> for OfxScanReportJs {
    fn from(r: OfxScanReport) -> Self {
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
pub struct OfxCrashEventJs {
    pub instance_id: String,
    pub layer_id: String,
    pub plugin_id: String,
    pub plugin_name: String,
    pub reason: String,
    pub crash_count: u32,
    pub exit_code: Option<i32>,
    pub timestamp_ms: f64,
}

impl From<OfxCrashEvent> for OfxCrashEventJs {
    fn from(ev: OfxCrashEvent) -> Self {
        Self {
            instance_id: ev.instance_id,
            layer_id: ev.layer_id,
            plugin_id: ev.plugin_id,
            plugin_name: ev.plugin_name,
            reason: ev.reason,
            crash_count: ev.crash_count,
            exit_code: ev.exit_code,
            timestamp_ms: ev.timestamp_ms as f64,
        }
    }
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct OfxReloadResultJs {
    pub instance_id: String,
    pub reloaded: bool,
}

/// Scans standard OS OpenFX 1.5 directories and optional custom directories out-of-process,
/// updating the cached plugin catalog.
#[napi(js_name = "scanOfxPlugins")]
pub fn scan_ofx_plugins_js(
    extra_dirs: Option<Vec<String>>,
    include_defaults: Option<bool>,
    out_of_process: Option<bool>,
) -> Result<OfxScanReportJs> {
    let dirs: Vec<PathBuf> = extra_dirs
        .unwrap_or_default()
        .into_iter()
        .map(PathBuf::from)
        .collect();
    let report = scan_ofx_plugins(
        &dirs,
        include_defaults.unwrap_or(true),
        out_of_process.unwrap_or(true),
        true,
        None,
    );
    let mut guard = ofx_host_state()
        .lock()
        .map_err(|_| reason("OpenFX host lock poisoned"))?;
    guard.catalog = report.plugins.clone();
    Ok(report.into())
}

/// Returns the most recently scanned OpenFX 1.5 plugin catalog (including built-in reference
/// effects before the first disk scan).
#[napi(js_name = "listOfxPlugins")]
pub fn list_ofx_plugins_js() -> Result<Vec<OfxPluginDescriptorJs>> {
    let guard = ofx_host_state()
        .lock()
        .map_err(|_| reason("OpenFX host lock poisoned"))?;
    Ok(guard.catalog.iter().cloned().map(Into::into).collect())
}

/// Returns typed OpenFX parameter descriptors for `plugin_id` from the scanned catalog or by
/// probing `bundle_path` out-of-process.
#[napi(js_name = "getOfxPluginParams")]
pub fn get_ofx_plugin_params_js(
    plugin_id: String,
    bundle_path: Option<String>,
) -> Result<Vec<OfxParamDescriptorJs>> {
    {
        let guard = ofx_host_state()
            .lock()
            .map_err(|_| reason("OpenFX host lock poisoned"))?;
        if let Some(found) = guard.catalog.iter().find(|p| p.id == plugin_id) {
            return Ok(found.parameters.iter().cloned().map(Into::into).collect());
        }
    }
    if let Some(path) = bundle_path.as_deref().filter(|s| !s.is_empty()) {
        let probed = probe_ofx_binary_out_of_process(Path::new(path), None).map_err(reason)?;
        if let Some(found) = probed.into_iter().find(|p| p.id == plugin_id) {
            return Ok(found.parameters.into_iter().map(Into::into).collect());
        }
    }
    Err(reason(format!("OpenFX plugin `{plugin_id}` not found")))
}

/// Reloads a crashed or active out-of-process OpenFX plugin worker instance by `instance_id`.
#[napi(js_name = "reloadOfxPlugin")]
pub fn reload_ofx_plugin_js(instance_id: String) -> Result<OfxReloadResultJs> {
    let mut guard = ofx_host_state()
        .lock()
        .map_err(|_| reason("OpenFX host lock poisoned"))?;
    let reloaded = guard.pool.reload_instance(&instance_id).map_err(reason)?;
    Ok(OfxReloadResultJs {
        instance_id,
        reloaded,
    })
}

/// Returns recorded OpenFX worker crash events (draining the queue when `drain` is true).
#[napi(js_name = "ofxCrashEvents")]
pub fn ofx_crash_events_js(drain: Option<bool>) -> Result<Vec<OfxCrashEventJs>> {
    let mut guard = ofx_host_state()
        .lock()
        .map_err(|_| reason("OpenFX host lock poisoned"))?;
    let events = if drain.unwrap_or(false) {
        guard.pool.drain_crash_events()
    } else {
        guard.pool.crash_events().to_vec()
    };
    Ok(events.into_iter().map(Into::into).collect())
}
