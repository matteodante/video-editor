//! N-API bridge for crash-isolated OpenFX 1.5 plugin discovery, sandboxed Wasmtime effect
//! plugins, and After Effects ExtendScript bridge JSON import.

use editor_core::interchange::{
    AeImportReport, AeUnsupportedEffect, InterchangeFormat, InterchangeOptions, InterchangeWarning,
    WarningSeverity, import_ae_bridge_json, imported_project_to_json,
};
use editor_engine::render_graph::plugins::{
    WasmPluginPool, shared_ofx_plugin_pool, shared_wasm_plugin_pool,
};
use editor_plugins::ofx::params::{OfxParamDescriptor, OfxParamType, OfxParamValue};
use editor_plugins::{
    OfxCrashEvent, OfxGpuSupport, OfxPluginDescriptor, OfxScanReport, WasmParamDescriptor,
    WasmParamType, WasmPluginDescriptor, WasmPluginKind, WasmSandboxGuarantees, WasmSandboxLimits,
    builtin_ofx_descriptors, builtin_wasm_descriptors, probe_ofx_binary_out_of_process,
    scan_ofx_plugins, validate_wasm_plugin_bytes, validate_wasm_plugin_file,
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
}

impl Default for OfxBridgeState {
    fn default() -> Self {
        Self {
            catalog: builtin_ofx_descriptors(),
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

pub struct ScanOfxPluginsTask {
    extra_dirs: Vec<PathBuf>,
    include_defaults: bool,
    out_of_process: bool,
}

impl Task for ScanOfxPluginsTask {
    type Output = OfxScanReportJs;
    type JsValue = OfxScanReportJs;

    fn compute(&mut self) -> Result<Self::Output> {
        let report = scan_ofx_plugins(
            &self.extra_dirs,
            self.include_defaults,
            self.out_of_process,
            true,
            None,
        );
        let mut guard = ofx_host_state()
            .lock()
            .map_err(|_| reason("OpenFX host lock poisoned"))?;
        guard.catalog = report.plugins.clone();
        Ok(report.into())
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

/// Scans standard OS OpenFX 1.5 directories and optional custom directories out-of-process off the
/// JS loop, updating the cached plugin catalog.
#[napi(js_name = "scanOfxPlugins")]
pub fn scan_ofx_plugins_js(
    extra_dirs: Option<Vec<String>>,
    include_defaults: Option<bool>,
    out_of_process: Option<bool>,
) -> AsyncTask<ScanOfxPluginsTask> {
    let extra_dirs: Vec<PathBuf> = extra_dirs
        .unwrap_or_default()
        .into_iter()
        .map(PathBuf::from)
        .collect();
    AsyncTask::new(ScanOfxPluginsTask {
        extra_dirs,
        include_defaults: include_defaults.unwrap_or(true),
        out_of_process: out_of_process.unwrap_or(true),
    })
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
    let shared = shared_ofx_plugin_pool();
    let mut pool = shared
        .lock()
        .map_err(|_| reason("OpenFX plugin pool lock poisoned"))?;
    let reloaded = pool.reload_instance(&instance_id).map_err(reason)?;
    Ok(OfxReloadResultJs {
        instance_id,
        reloaded,
    })
}

/// Returns recorded OpenFX worker crash events (draining the queue when `drain` is true).
#[napi(js_name = "ofxCrashEvents")]
pub fn ofx_crash_events_js(drain: Option<bool>) -> Result<Vec<OfxCrashEventJs>> {
    let shared = shared_ofx_plugin_pool();
    let mut pool = shared
        .lock()
        .map_err(|_| reason("OpenFX plugin pool lock poisoned"))?;
    let events = if drain.unwrap_or(false) {
        pool.drain_crash_events()
    } else {
        pool.crash_events().to_vec()
    };
    Ok(events.into_iter().map(Into::into).collect())
}

// ---------------------------------------------------------------------------
// Sandboxed Wasmtime Effect & Generator Plugins + AE ExtendScript Bridge N-API
// ---------------------------------------------------------------------------

#[napi(object)]
#[derive(Clone, Debug)]
pub struct WasmParamDescriptorJs {
    pub name: String,
    pub label: String,
    pub param_type: String,
    pub default_json: Option<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    pub animatable: bool,
}

impl From<WasmParamDescriptor> for WasmParamDescriptorJs {
    fn from(p: WasmParamDescriptor) -> Self {
        let param_type = match p.param_type {
            WasmParamType::Float => "float",
            WasmParamType::Int => "int",
            WasmParamType::Bool => "bool",
            WasmParamType::Color => "color",
        };
        Self {
            name: p.name,
            label: p.label,
            param_type: param_type.to_owned(),
            default_json: serde_json::to_string(&p.default_value).ok(),
            min: p.min.map(f64::from),
            max: p.max.map(f64::from),
            step: p.step.map(f64::from),
            animatable: p.animatable,
        }
    }
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct WasmSandboxGuaranteesJs {
    pub zero_filesystem: bool,
    pub zero_network: bool,
    pub zero_imports: bool,
    pub max_memory_bytes: f64,
    pub max_fuel_per_frame: f64,
}

impl From<WasmSandboxGuarantees> for WasmSandboxGuaranteesJs {
    fn from(s: WasmSandboxGuarantees) -> Self {
        Self {
            zero_filesystem: s.zero_filesystem,
            zero_network: s.zero_network,
            zero_imports: s.zero_imports,
            max_memory_bytes: s.max_memory_bytes as f64,
            max_fuel_per_frame: s.max_fuel_per_frame as f64,
        }
    }
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct WasmPluginDescriptorJs {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub kind: String,
    pub abi_version: u32,
    pub sha256: String,
    pub byte_len: u32,
    pub sandbox: WasmSandboxGuaranteesJs,
    pub parameters: Vec<WasmParamDescriptorJs>,
    pub builtin: bool,
}

impl From<WasmPluginDescriptor> for WasmPluginDescriptorJs {
    fn from(d: WasmPluginDescriptor) -> Self {
        let kind = match d.manifest.kind {
            WasmPluginKind::Effect => "effect",
            WasmPluginKind::Generator => "generator",
        };
        Self {
            id: d.manifest.id,
            name: d.manifest.name,
            version: d.manifest.version,
            author: d.manifest.author,
            description: d.manifest.description,
            kind: kind.to_owned(),
            abi_version: d.manifest.abi_version,
            sha256: d.sha256,
            byte_len: d.byte_len.min(u32::MAX as usize) as u32,
            sandbox: d.sandbox.into(),
            parameters: d.manifest.parameters.into_iter().map(Into::into).collect(),
            builtin: d.builtin,
        }
    }
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct AeUnsupportedEffectJs {
    pub comp_name: String,
    pub layer_id: String,
    pub layer_name: String,
    pub effect_name: String,
    pub match_name: String,
}

impl From<AeUnsupportedEffect> for AeUnsupportedEffectJs {
    fn from(e: AeUnsupportedEffect) -> Self {
        Self {
            comp_name: e.comp_name,
            layer_id: e.layer_id,
            layer_name: e.layer_name,
            effect_name: e.effect_name,
            match_name: e.match_name,
        }
    }
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct AeImportWarningJs {
    pub code: String,
    pub severity: String,
    pub track_id: Option<String>,
    pub clip_id: Option<String>,
    pub message: String,
}

impl From<InterchangeWarning> for AeImportWarningJs {
    fn from(w: InterchangeWarning) -> Self {
        Self {
            code: w.code,
            severity: match w.severity {
                WarningSeverity::Info => "info".to_owned(),
                WarningSeverity::Warning => "warning".to_owned(),
            },
            track_id: w.track_id,
            clip_id: w.clip_id,
            message: w.message,
        }
    }
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct AeImportReportJs {
    pub project_name: String,
    pub ae_bridge_version: String,
    pub after_effects_version: String,
    pub compositions_imported: u32,
    pub layers_imported: u32,
    pub layers_3d: u32,
    pub null_layers: u32,
    pub text_layers: u32,
    pub shape_layers: u32,
    pub adjustment_layers: u32,
    pub masks_imported: u32,
    pub cameras_imported: u32,
    pub lights_imported: u32,
    pub keyframes_imported: u32,
    pub expressions_imported: u32,
    pub expression_controls_imported: u32,
    pub unsupported_effects: Vec<AeUnsupportedEffectJs>,
    pub warnings: Vec<AeImportWarningJs>,
}

impl From<AeImportReport> for AeImportReportJs {
    fn from(r: AeImportReport) -> Self {
        Self {
            project_name: r.project_name,
            ae_bridge_version: r.ae_bridge_version,
            after_effects_version: r.after_effects_version,
            compositions_imported: r.compositions_imported as u32,
            layers_imported: r.layers_imported as u32,
            layers_3d: r.layers_3d as u32,
            null_layers: r.null_layers as u32,
            text_layers: r.text_layers as u32,
            shape_layers: r.shape_layers as u32,
            adjustment_layers: r.adjustment_layers as u32,
            masks_imported: r.masks_imported as u32,
            cameras_imported: r.cameras_imported as u32,
            lights_imported: r.lights_imported as u32,
            keyframes_imported: r.keyframes_imported as u32,
            expressions_imported: r.expressions_imported as u32,
            expression_controls_imported: r.expression_controls_imported as u32,
            unsupported_effects: r.unsupported_effects.into_iter().map(Into::into).collect(),
            warnings: r.warnings.into_iter().map(Into::into).collect(),
        }
    }
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct AeBridgeImportResultJs {
    pub project_json: String,
    pub report: AeImportReportJs,
}

/// Validates a sandboxed `.wasm` plugin file from disk (or optional raw bytes) under strict
/// zero-import, memory-capped, and fuel-capped Wasmtime constraints. Optionally registers it in
/// the live Wasmtime plugin pool when `register` is true.
#[napi(js_name = "validateWasmPlugin")]
pub fn validate_wasm_plugin_js(
    wasm_path: String,
    register: Option<bool>,
    max_memory_bytes: Option<u32>,
    max_fuel_per_frame: Option<f64>,
) -> Result<WasmPluginDescriptorJs> {
    let mut limits = WasmSandboxLimits::default();
    if let Some(mem) = max_memory_bytes {
        limits.max_memory_bytes = mem as usize;
    }
    if let Some(fuel) = max_fuel_per_frame.filter(|f| f.is_finite() && *f > 0.0) {
        limits.max_fuel_per_frame = fuel as u64;
    }
    let path = Path::new(&wasm_path);
    let desc = if register.unwrap_or(false) {
        let bytes = std::fs::read(path).map_err(|e| reason(format!("{}: {e}", path.display())))?;
        let validated = validate_wasm_plugin_bytes(&bytes, limits, false).map_err(reason)?;
        let shared = shared_wasm_plugin_pool();
        let mut guard = shared
            .lock()
            .map_err(|_| reason("WASM plugin pool lock poisoned"))?;
        if guard.is_none() {
            *guard = WasmPluginPool::with_default_limits().ok();
        }
        if let Some(pool) = guard.as_mut() {
            pool.register_wasm_bytes(&bytes, false).map_err(reason)?
        } else {
            validated
        }
    } else {
        validate_wasm_plugin_file(path, limits).map_err(reason)?
    };
    Ok(desc.into())
}

/// Returns all registered sandboxed Wasmtime effect and generator plugins (including built-in
/// Tint & Gain effect and Animated Linear Gradient generator).
#[napi(js_name = "listWasmPlugins")]
pub fn list_wasm_plugins_js() -> Result<Vec<WasmPluginDescriptorJs>> {
    let shared = shared_wasm_plugin_pool();
    let guard = shared
        .lock()
        .map_err(|_| reason("WASM plugin pool lock poisoned"))?;
    let catalog = guard
        .as_ref()
        .map(WasmPluginPool::list_plugins)
        .unwrap_or_else(builtin_wasm_descriptors);
    Ok(catalog.into_iter().map(Into::into).collect())
}

/// Translates an After Effects ExtendScript bridge JSON string (`aeBridgeVersion: "1.0"`)
/// into a canonical `2.1` project JSON string and a structured [`AeImportReportJs`] summary.
#[napi(js_name = "importAeBridgeJson")]
pub fn import_ae_bridge_json_js(
    ae_bridge_json: String,
    project_name_override: Option<String>,
) -> Result<AeBridgeImportResultJs> {
    let opts = InterchangeOptions {
        name: project_name_override,
        ..InterchangeOptions::default()
    };
    let output = import_ae_bridge_json(&ae_bridge_json, &opts).map_err(reason)?;
    let project_json =
        imported_project_to_json(&output.imported, InterchangeFormat::AeBridge).map_err(reason)?;
    Ok(AeBridgeImportResultJs {
        project_json,
        report: output.report.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_engine::render_graph::plugins::OfxNodeRenderSpec;
    use editor_engine::render_graph::{PersistentScenePasses, PluginOfxRenderOutcome};
    use editor_gpu::pool::TexturePool;
    use editor_gpu::working::WorkingFormat;
    use std::collections::BTreeMap;

    #[test]
    fn shared_ofx_and_wasm_pools_bridge_live_passes_without_split_brain() {
        let passes = PersistentScenePasses::new(
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
            TexturePool::with_budget_bytes(16 * 1024 * 1024),
        );

        // Drain any stale events before verifying live OFX crash telemetry reaches N-API bridge.
        let _ = ofx_crash_events_js(Some(true));

        let spec = OfxNodeRenderSpec {
            instance_id: "bridge-test-layer:fx-bad".into(),
            layer_id: "bridge-test-layer".into(),
            plugin_id: "org.example.unresolvable.bundle".into(),
            plugin_name: "Broken External OFX".into(),
            bundle_path: "/nonexistent/broken-external.ofx.bundle".into(),
            bypassed: false,
            time: 0.0,
            width: 2,
            height: 1,
            parameters: BTreeMap::new(),
        };
        let input = vec![0.25_f32; 8];
        let mut output = vec![0.0_f32; 8];
        let outcome = passes
            .with_ofx(|pool| pool.apply_effect_rgba_f32(&spec, &input, &mut output))
            .expect("spawn failure must bypass cleanly");
        assert_eq!(outcome, PluginOfxRenderOutcome::CrashedAndBypassed);
        assert_eq!(output, input);

        let events = ofx_crash_events_js(Some(true)).expect("read shared crash events");
        assert!(
            events
                .iter()
                .any(|e| e.instance_id == "bridge-test-layer:fx-bad"),
            "live PersistentScenePasses OFX crash must reach ofxCrashEvents()"
        );
        passes.with_ofx(|pool| {
            pool.remove_instance("bridge-test-layer:fx-bad");
        });

        // Verify WASM plugins registered via validate_wasm_plugin_js are visible in both
        // list_wasm_plugins_js and live PersistentScenePasses::with_wasm.
        let listed = list_wasm_plugins_js().expect("list wasm plugins");
        assert!(
            listed.iter().any(|p| p.id == "org.editor.wasm.tint_gain"),
            "shared WASM pool must expose built-in plugins"
        );
        let shared_wasm_count = passes
            .with_wasm(|pool| Ok(pool.list_plugins().len()))
            .expect("with_wasm");
        assert_eq!(shared_wasm_count, listed.len());
    }
}
