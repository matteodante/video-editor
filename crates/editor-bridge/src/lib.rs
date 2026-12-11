#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod audio_plugins;
pub mod bridge_ops;
pub mod camera_track;
pub mod captions;
pub mod interchange;
pub mod multicam;
pub mod plugins;
pub mod render_queue;
pub mod roto;
pub mod stack_guard;
pub mod tracker;
pub mod transcribe;

use bridge_ops::{
    ViewportAttachment, ViewportKey, ViewportStreamRegistry, apply_command_json,
    check_journal_recovery, discard_journal_file, fps_to_rate, merge_media_paths, redo_to_json,
    undo_to_json, validate_viewport_dimensions,
};
use editor_core::preview::viewport_preview_render_size;
use editor_core::project::{Project, RenderProject};
use editor_core::session::Session;
use editor_core::time::Rate;
pub use editor_engine::api::{
    EngineApi, SmoothingMethodInfo, SmoothingParamInfo, StabilizationInspector,
    StabilizationProbeInfo,
};
use editor_engine::playback::{ClipSetup, Delivered, Playback, ProjectSetup, ScopeDelivered};
use editor_engine::ram_cache::RamPreviewState;
use editor_engine::scene::ClipStageProvider;
use editor_engine::schedule::{Request, Span};
use editor_engine::viewer::MediaViewerSpec;
use editor_gpu::color::{ColorSpaceRegistry, InputColorSpace};
use editor_gpu::device::Gpu;
use editor_gpu::scopes::{SCOPE_HEIGHT, SCOPE_WIDTH, ScopeConfig, ScopeMode};
use editor_gpu::viewport::{
    FramePresenter, SharedFrame, SharedTexturePresenter, SurfaceTable as GpuSurfaceTable,
};
use napi::Status;
use napi::bindgen_prelude::*;
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi_derive::napi;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Instant;

#[derive(Default)]
struct ExtensionRegistry {
    color_spaces: Vec<Arc<dyn InputColorSpace>>,
    stage_provider: Option<Arc<dyn ClipStageProvider>>,
    stabilization_inspector: Option<Arc<dyn StabilizationInspector>>,
}

fn extension_registry() -> &'static RwLock<ExtensionRegistry> {
    static REG: OnceLock<RwLock<ExtensionRegistry>> = OnceLock::new();
    REG.get_or_init(|| RwLock::new(ExtensionRegistry::default()))
}

pub fn register_color_space(space: Arc<dyn InputColorSpace>) {
    if let Ok(mut reg) = extension_registry().write()
        && !reg.color_spaces.iter().any(|s| s.id() == space.id())
    {
        reg.color_spaces.push(space);
    }
}

pub fn register_clip_stage_provider(provider: Arc<dyn ClipStageProvider>) {
    if let Ok(mut reg) = extension_registry().write() {
        reg.stage_provider = Some(provider);
    }
}

pub fn register_stabilization_inspector(inspector: Arc<dyn StabilizationInspector>) {
    if let Ok(mut reg) = extension_registry().write() {
        reg.stabilization_inspector = Some(inspector);
    }
}

pub fn registered_color_spaces() -> Arc<ColorSpaceRegistry> {
    let registry = ColorSpaceRegistry::with_defaults();
    if let Ok(reg) = extension_registry().read() {
        for space in &reg.color_spaces {
            registry.register(space.clone());
        }
    }
    Arc::new(registry)
}

pub fn registered_stage_provider() -> Option<Arc<dyn ClipStageProvider>> {
    extension_registry()
        .read()
        .ok()
        .and_then(|reg| reg.stage_provider.clone())
}

pub fn registered_stabilization_inspector() -> Option<Arc<dyn StabilizationInspector>> {
    extension_registry()
        .read()
        .ok()
        .and_then(|reg| reg.stabilization_inspector.clone())
}

#[napi(object)]
pub struct EngineFrame {
    pub n: u32,
    pub revision: u32,
    pub tick: u32,
    pub request: u32,
    pub slot: u32,
    pub generation: u32,
    pub handle: Vec<u8>,
    pub ready_ms: f64,
    pub from_cache: bool,
}

#[napi(object)]
pub struct RamCacheRangeJs {
    pub start: u32,
    pub end: u32,
}

#[napi(object)]
pub struct RamCacheStatusJs {
    pub cached_ranges: Vec<RamCacheRangeJs>,
    pub cached_frames: u32,
    pub budget_bytes: f64,
    pub used_bytes: f64,
    pub active: bool,
    pub state: String,
    pub current_frame: Option<u32>,
    pub range_start: u32,
    pub range_end: u32,
    pub total_frames: u32,
    pub version: u32,
}

#[napi(object)]
pub struct PlaybackInfo {
    pub frames: u32,
    pub width: u32,
    pub height: u32,
    pub rate_num: u32,
    pub rate_den: u32,
    pub ring: u32,
    pub pixel_format: String,
    pub adapter: String,
    pub surface_ids: Vec<u32>,
    pub scope_surface_ids: Vec<u32>,
}

#[napi(object)]
pub struct ScopeFrame {
    pub mode: String,
    pub slot: u32,
    pub generation: u32,
    pub handle: Vec<u8>,
}

type FrameCallback = ThreadsafeFunction<EngineFrame, (), EngineFrame, Status, false>;
type ScopeCallback = ThreadsafeFunction<ScopeFrame, (), ScopeFrame, Status, false>;

type Sink = Arc<Mutex<Option<(FrameCallback, Instant)>>>;
type ScopeSink = Arc<Mutex<Option<ScopeCallback>>>;

pub struct EngineDevice {
    pub gpu: Gpu,
    errors: Arc<AtomicUsize>,
}

impl EngineDevice {
    pub fn new() -> std::result::Result<Self, String> {
        Ok(Self::counting(Gpu::new(false)?))
    }

    pub fn shared() -> std::result::Result<Self, String> {
        Ok(Self::counting(Gpu::shared(false)?))
    }

    fn counting(gpu: Gpu) -> Self {
        let errors = Arc::new(AtomicUsize::new(0));
        {
            let errors = errors.clone();
            gpu.device
                .on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
                    eprintln!("wgpu error: {e}");
                    errors.fetch_add(1, Ordering::Relaxed);
                }));
        }
        Self { gpu, errors }
    }
}

pub type ClipInfo = PlaybackInfo;
pub type EngineClip = EnginePlayback;

#[napi(object)]
#[derive(Clone)]
pub struct ViewportInfoJs {
    pub viewport_key: String,
    pub width: u32,
    pub height: u32,
    pub ring: u32,
    pub pixel_format: String,
    pub surface_ids: Vec<u32>,
}

#[napi(object)]
#[derive(Clone)]
pub struct JournalStatusJs {
    pub exists: bool,
    pub recoverable: bool,
    pub base_revision: u32,
    pub entry_count: u32,
    pub ignored_truncated_tail: bool,
    pub error: Option<String>,
}

#[derive(Default)]
struct ViewportSlotStore {
    registry: ViewportStreamRegistry,
    presenters: HashMap<ViewportKey, SharedTexturePresenter>,
}

impl ViewportSlotStore {
    fn clear(&mut self) {
        self.presenters.clear();
        self.registry.clear();
    }
}

struct PreviewDocumentState {
    project: Project,
    revision: u64,
}

#[napi]
pub struct EnginePlayback {
    info: PlaybackInfo,
    device: Option<wgpu::Device>,
    playback: Option<Playback<SharedTexturePresenter>>,
    api: Mutex<Option<EngineApi>>,
    preview_doc: Mutex<Option<PreviewDocumentState>>,
    viewports: Mutex<ViewportSlotStore>,
    sink: Sink,
    scope_sink: ScopeSink,
    errors: Arc<AtomicUsize>,
}

fn reason(e: impl std::fmt::Display) -> Error {
    Error::from_reason(e.to_string())
}

fn files_of(media: Option<HashMap<String, String>>) -> HashMap<String, PathBuf> {
    media
        .unwrap_or_default()
        .into_iter()
        .map(|(id, file)| (id, PathBuf::from(file)))
        .collect()
}

fn viewport_info_js(attachment: &ViewportAttachment) -> ViewportInfoJs {
    ViewportInfoJs {
        viewport_key: attachment.viewport_key.as_str().to_owned(),
        width: attachment.width,
        height: attachment.height,
        ring: attachment.ring,
        pixel_format: attachment.pixel_format.clone(),
        surface_ids: attachment.surface_ids.clone(),
    }
}

fn build_engine_api(session: Session, media_files: HashMap<String, PathBuf>) -> EngineApi {
    EngineApi::from_session(session, media_files)
        .with_color_spaces(registered_color_spaces())
        .with_stage_provider(registered_stage_provider())
        .with_stabilization_inspector(registered_stabilization_inspector())
}

fn deliver(sink: Sink) -> impl FnMut(Delivered<SharedFrame>) + Send + 'static {
    move |frame: Delivered<SharedFrame>| {
        if let Ok(guard) = sink.lock()
            && let Some((callback, connected)) = guard.as_ref()
        {
            callback.call(
                EngineFrame {
                    n: frame.n as u32,
                    revision: frame.revision as u32,
                    tick: frame.tick as u32,
                    request: frame.request as u32,
                    slot: frame.frame.slot as u32,
                    generation: frame.frame.generation as u32,
                    handle: frame.frame.handle.to_vec(),
                    ready_ms: frame
                        .ready
                        .saturating_duration_since(*connected)
                        .as_secs_f64()
                        * 1000.0,
                    from_cache: frame.from_cache,
                },
                ThreadsafeFunctionCallMode::NonBlocking,
            );
        }
    }
}

fn deliver_scope(sink: ScopeSink) -> impl FnMut(ScopeDelivered<SharedFrame>) + Send + 'static {
    move |scope: ScopeDelivered<SharedFrame>| {
        if let Ok(guard) = sink.lock()
            && let Some(callback) = guard.as_ref()
        {
            callback.call(
                ScopeFrame {
                    mode: scope.mode.id().to_owned(),
                    slot: scope.frame.slot as u32,
                    generation: scope.frame.generation as u32,
                    handle: scope.frame.handle.to_vec(),
                },
                ThreadsafeFunctionCallMode::NonBlocking,
            );
        }
    }
}

#[napi(object)]
pub struct EngineCounts {
    pub threads: u32,
    pub decoders: u32,
    pub leases: u32,
}

#[napi]
pub fn gpu_device_lost() -> bool {
    Gpu::shared_lost()
}

#[napi]
pub fn engine_counts() -> EngineCounts {
    EngineCounts {
        threads: editor_engine::playback::live_threads() as u32,
        decoders: editor_media::decode::live_decoders() as u32,
        leases: editor_gpu::interop::live_leases() as u32,
    }
}

#[derive(serde::Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum ExpressionQuery {
    Check {
        source: String,
    },
    Report {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        property: String,
        frame: f64,
    },
    EvaluateItem {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        frame: f64,
        #[serde(default)]
        properties: Vec<String>,
    },
    TemplatePackage {
        composition_id: String,
        name: String,
    },
}

fn transform_json(t: &editor_core::transforms::ResolvedTransform) -> serde_json::Value {
    serde_json::json!({
        "x": t.x,
        "y": t.y,
        "width": t.width,
        "height": t.height,
        "anchorX": t.anchor_x,
        "anchorY": t.anchor_y,
        "rotation": t.rotation,
        "opacity": t.opacity,
        "cornerRadius": t.corner_radius,
    })
}

fn diagnostic_json(d: Option<&editor_core::expression::Diagnostic>) -> serde_json::Value {
    d.map_or(serde_json::Value::Null, |d| {
        serde_json::json!({
            "message": d.message,
            "line": d.line,
            "column": d.column,
            "start": d.start,
            "end": d.end,
        })
    })
}

fn property_value_json(v: &editor_types::property::PropertyValue) -> serde_json::Value {
    use editor_types::property::PropertyValue;
    match v {
        PropertyValue::Scalar(x) => serde_json::json!(x),
        PropertyValue::Vec2(p) => serde_json::json!(p),
        PropertyValue::Vec3(p) => serde_json::json!(p),
        PropertyValue::ColorRgba(c) => serde_json::json!(c),
        PropertyValue::Bool(b) => serde_json::json!(b),
        PropertyValue::Enum(t) | PropertyValue::Text(t) => serde_json::json!(t),
        PropertyValue::Path(_) => serde_json::Value::Null,
    }
}

#[napi]
pub struct EngineSession {
    api: Mutex<Option<EngineApi>>,
}

#[napi]
impl EngineSession {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            api: Mutex::new(None),
        }
    }

    #[napi]
    pub fn open(
        &self,
        project_json: String,
        media: Option<HashMap<String, String>>,
    ) -> Result<u32> {
        stack_guard::run_with_safe_stack(move || {
            let parsed = Project::parse(&project_json).map_err(|e| reason(e.0))?;
            let media_files = merge_media_paths(&parsed, media);
            let api = EngineApi::open(&project_json, media_files)
                .map_err(reason)?
                .with_color_spaces(registered_color_spaces())
                .with_stage_provider(registered_stage_provider())
                .with_stabilization_inspector(registered_stabilization_inspector());
            let rev = api.revision() as u32;
            let mut guard = self
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            *guard = Some(api);
            Ok(rev)
        })
    }

    #[napi]
    pub fn open_with_journal(
        &self,
        project_json: String,
        journal_path: String,
        media: Option<HashMap<String, String>>,
    ) -> Result<u32> {
        stack_guard::run_with_safe_stack(move || {
            let parsed = Project::parse(&project_json).map_err(|e| reason(e.0))?;
            let media_files = merge_media_paths(&parsed, media);
            let api = EngineApi::open_with_journal(&project_json, &journal_path, media_files)
                .map_err(reason)?
                .with_color_spaces(registered_color_spaces())
                .with_stage_provider(registered_stage_provider())
                .with_stabilization_inspector(registered_stabilization_inspector());
            let rev = api.revision() as u32;
            let mut guard = self
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            *guard = Some(api);
            Ok(rev)
        })
    }

    #[napi]
    pub fn recover_journal(
        &self,
        journal_path: String,
        media: Option<HashMap<String, String>>,
    ) -> Result<u32> {
        stack_guard::run_with_safe_stack(move || {
            let api = EngineApi::recover_from_journal(&journal_path, files_of(media))
                .map_err(reason)?
                .with_color_spaces(registered_color_spaces())
                .with_stage_provider(registered_stage_provider())
                .with_stabilization_inspector(registered_stabilization_inspector());
            let rev = api.revision() as u32;
            let mut guard = self
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            *guard = Some(api);
            Ok(rev)
        })
    }

    #[napi]
    pub fn discard_journal(&self, journal_path: String) -> Result<bool> {
        discard_journal_file(Path::new(&journal_path)).map_err(reason)
    }

    #[napi]
    pub fn reset_journal(&self, journal_path: String) -> Result<bool> {
        discard_journal_file(Path::new(&journal_path)).map_err(reason)
    }

    #[napi]
    pub fn apply_command(
        &self,
        command_json: String,
        base_revision: Option<u32>,
        media: Option<HashMap<String, String>>,
    ) -> Result<String> {
        stack_guard::run_with_safe_stack(move || {
            let mut guard = self
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_mut()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            if let Some(extra) = media {
                api.extend_media_files(files_of(Some(extra)));
            }
            let (_, delta_json) =
                apply_command_json(api, &command_json, base_revision).map_err(reason)?;
            Ok(delta_json)
        })
    }

    #[napi]
    pub fn undo(&self, composition_id: Option<String>) -> Result<String> {
        stack_guard::run_with_safe_stack(move || {
            let mut guard = self
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_mut()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            let (_, delta_json) = undo_to_json(api, composition_id.as_deref()).map_err(reason)?;
            Ok(delta_json)
        })
    }

    #[napi]
    pub fn redo(&self, composition_id: Option<String>) -> Result<String> {
        stack_guard::run_with_safe_stack(move || {
            let mut guard = self
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_mut()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            let (_, delta_json) = redo_to_json(api, composition_id.as_deref()).map_err(reason)?;
            Ok(delta_json)
        })
    }

    #[napi]
    pub fn undo_depth(&self, composition_id: Option<String>) -> u32 {
        self.api
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .as_ref()
                    .map(|api| api.session().undo_depth(composition_id.as_deref()) as u32)
            })
            .unwrap_or(0)
    }

    #[napi]
    pub fn redo_depth(&self, composition_id: Option<String>) -> u32 {
        self.api
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .as_ref()
                    .map(|api| api.session().redo_depth(composition_id.as_deref()) as u32)
            })
            .unwrap_or(0)
    }

    #[napi]
    pub fn revision(&self) -> u32 {
        self.api
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|api| api.revision() as u32))
            .unwrap_or(0)
    }

    #[napi]
    pub fn project_json(&self) -> Result<String> {
        stack_guard::run_with_safe_stack(|| {
            let guard = self
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_ref()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            api.session().to_json().map_err(reason)
        })
    }

    /// Answers a question about expressions, evaluated items, or templates without changing the
    /// session (JSON in, JSON out): `{ op: "check", source }` -> a diagnostic or `null`;
    /// `{ op: "report", itemId, property, frame, compositionId? }` -> `{ pre, value, error }` or
    /// `null`; `{ op: "evaluateItem", itemId, frame, properties?, compositionId? }` ->
    /// `{ world, local, properties }` or `null`; `{ op: "templatePackage", compositionId, name }`
    /// -> the package as a JSON string.
    #[napi]
    pub fn query_expression(&self, request_json: String) -> Result<String> {
        stack_guard::run_with_safe_stack(move || {
            let request: ExpressionQuery = serde_json::from_str(&request_json)
                .map_err(|e| Error::from_reason(format!("not an expression query: {e}")))?;
            let answer = match request {
                ExpressionQuery::Check { source } => diagnostic_json(
                    editor_core::expression::Program::compile(&source)
                        .err()
                        .as_ref(),
                ),
                ExpressionQuery::Report {
                    composition_id,
                    item_id,
                    property,
                    frame,
                } => {
                    let property =
                        editor_core::property_registry::PropertyRegistry::parse_id(&property)
                            .ok_or_else(|| {
                                Error::from_reason(format!("unknown property `{property}`"))
                            })?;
                    let guard = self
                        .api
                        .lock()
                        .map_err(|_| Error::from_reason("session lock poisoned"))?;
                    let api = guard.as_ref().ok_or_else(|| {
                        Error::from_reason("no session yet: open a project first")
                    })?;
                    match api.expression_report(
                        composition_id.as_deref(),
                        &item_id,
                        &property,
                        frame,
                    ) {
                        Some(report) => serde_json::json!({
                            "pre": property_value_json(&report.pre),
                            "value": property_value_json(&report.value),
                            "error": diagnostic_json(report.error.as_ref()),
                        }),
                        None => serde_json::Value::Null,
                    }
                }
                ExpressionQuery::EvaluateItem {
                    composition_id,
                    item_id,
                    frame,
                    properties,
                } => {
                    use editor_core::graph::Items as _;
                    let guard = self
                        .api
                        .lock()
                        .map_err(|_| Error::from_reason("session lock poisoned"))?;
                    let api = guard.as_ref().ok_or_else(|| {
                        Error::from_reason("no session yet: open a project first")
                    })?;
                    let measurer = editor_engine::scene::FontMeasurer(
                        editor_engine::fonts::BundledFontBook::shared(),
                    );
                    let project = api.project();
                    let scene = match composition_id.as_deref() {
                        None => Some(
                            editor_core::compose::Scene::root(project).measured(Some(&measurer)),
                        ),
                        Some(id) => {
                            editor_core::compose::Scene::composition(project, id, Some(&measurer))
                        }
                    };
                    match scene {
                        None => serde_json::Value::Null,
                        Some(scene) => {
                            let world =
                                editor_core::graph::world(&scene, &item_id, frame, scene.fps)
                                    .map(|t| transform_json(&t));
                            let local = scene.node(&item_id).map(|node| {
                                transform_json(&editor_core::graph::local(
                                    &scene, &item_id, node, frame, scene.fps,
                                ))
                            });
                            let mut prop_values = serde_json::Map::new();
                            for raw_prop in &properties {
                                if let Some(prop_id) =
                                    editor_core::property_registry::PropertyRegistry::parse_id(
                                        raw_prop,
                                    )
                                    && let Ok(val) = editor_core::graph::property_value(
                                        &scene, &item_id, &prop_id, frame, scene.fps,
                                    )
                                {
                                    prop_values.insert(raw_prop.clone(), property_value_json(&val));
                                }
                            }
                            if world.is_none() && local.is_none() && prop_values.is_empty() {
                                serde_json::Value::Null
                            } else {
                                serde_json::json!({
                                    "world": world,
                                    "local": local,
                                    "properties": prop_values,
                                })
                            }
                        }
                    }
                }
                ExpressionQuery::TemplatePackage {
                    composition_id,
                    name,
                } => {
                    let guard = self
                        .api
                        .lock()
                        .map_err(|_| Error::from_reason("session lock poisoned"))?;
                    let api = guard.as_ref().ok_or_else(|| {
                        Error::from_reason("no session yet: open a project first")
                    })?;
                    let package = editor_core::project::io::template_package_to_json(
                        api.project(),
                        &composition_id,
                        &name,
                    )
                    .map_err(|e| reason(e.0))?;
                    serde_json::Value::String(package)
                }
            };
            serde_json::to_string(&answer).map_err(reason)
        })
    }

    #[napi]
    pub fn save_project(
        &self,
        destination: String,
        ui_metadata_json: Option<String>,
        expected_base_revision: Option<u32>,
    ) -> Result<u32> {
        stack_guard::run_with_safe_stack(move || {
            let mut guard = self
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_mut()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            let expected = expected_base_revision
                .map(u64::from)
                .or_else(|| Some(api.last_persisted_revision()));
            let rev = api
                .save_project_checked(&destination, expected, ui_metadata_json.as_deref())
                .map_err(reason)?;
            Ok(rev as u32)
        })
    }

    #[napi]
    pub fn close(&self) {
        if let Ok(mut guard) = self.api.lock() {
            guard.take();
        }
    }
}

impl Default for EngineSession {
    fn default() -> Self {
        Self::new()
    }
}

#[napi(object)]
pub struct ViewportOpenOptions {
    pub ring: u32,
    pub player_width: Option<f64>,
    pub player_height: Option<f64>,
    pub device_pixel_ratio: Option<f64>,
    pub quality: Option<f64>,
    pub cache_dir: Option<String>,
    pub composition_id: Option<String>,
    pub media: Option<HashMap<String, String>>,
    /// Show the HDR view: an extended-range (`rgbaf16`) ring that a colour-managed project with a PQ display renders
    /// PQ frames into, shown as extended sRGB.
    pub hdr: Option<bool>,
}

#[napi(object)]
pub struct ProjectDescription {
    pub project: String,
    pub media: HashMap<String, String>,
    pub ring: u32,
    pub player_width: Option<f64>,
    pub player_height: Option<f64>,
    pub device_pixel_ratio: Option<f64>,
    pub quality: Option<f64>,
    pub cache_dir: Option<String>,
    pub journal_path: Option<String>,
    /// Show the HDR view (see [`ViewportOpenOptions::hdr`]).
    pub hdr: Option<bool>,
}

#[napi]
pub fn prewarm_playback() {
    #[cfg(target_os = "macos")]
    let _ = std::thread::Builder::new()
        .name("prewarm-decoder".into())
        .spawn(|| {
            let started = Instant::now();
            match editor_media::decode::prewarm_hardware_decoder() {
                Ok(()) => eprintln!(
                    "[rust-diag] prewarm_decoder ready_ms={}",
                    started.elapsed().as_millis()
                ),
                Err(e) => eprintln!("[rust-diag] prewarm_decoder failed: {e}"),
            }
        });
    let _ = std::thread::Builder::new()
        .name("prewarm-playback".into())
        .spawn(|| {
            let started = Instant::now();
            let result = Gpu::shared(false).and_then(|gpu| {
                editor_engine::playback::prewarm_project_kits(&gpu, registered_color_spaces())
                    .map_err(|e| e.to_string())
            });
            match result {
                Ok(()) => eprintln!(
                    "[rust-diag] prewarm_playback ready_ms={}",
                    started.elapsed().as_millis()
                ),
                Err(e) => eprintln!("[rust-diag] prewarm_playback failed: {e}"),
            }
        });
}

type PictureEntry = (Vec<u8>, (u32, u32));

fn prepare_media_for_setup(
    project: &Project,
    extra_media: Option<HashMap<String, String>>,
) -> (HashMap<String, PathBuf>, HashMap<String, PictureEntry>) {
    let merged = merge_media_paths(project, extra_media);
    let mut files = HashMap::new();
    let mut pictures: HashMap<String, PictureEntry> = HashMap::new();
    for (id, file) in merged {
        if editor_media::picture::is_picture(&file) {
            if let Ok(decoded) = editor_media::picture::read_png(&file) {
                pictures.insert(id, decoded);
            }
        } else {
            files.insert(id, file);
        }
    }
    (files, pictures)
}

#[napi]
pub fn open_viewport_for_session(
    session: &EngineSession,
    opts: ViewportOpenOptions,
) -> Result<EnginePlayback> {
    if let Some(provider) = registered_stage_provider() {
        provider.set_cache_dir(opts.cache_dir.as_deref().map(PathBuf::from));
    }
    let (projected, rev, session_media) = {
        let guard = session
            .api
            .lock()
            .map_err(|_| Error::from_reason("session lock poisoned"))?;
        let api = guard
            .as_ref()
            .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
        let projected = api
            .project()
            .project_for_viewport(opts.composition_id.as_deref())
            .map_err(|e| reason(e.0))?;
        let rev = api.revision();
        let session_media: HashMap<String, String> = api
            .media_files()
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string_lossy().into_owned()))
            .collect();
        (projected, rev, session_media)
    };
    let mut combined_media = session_media;
    if let Some(extra) = opts.media {
        combined_media.extend(extra);
    }
    let size = match (opts.player_width, opts.player_height) {
        (Some(w), Some(h)) => Some(viewport_preview_render_size(
            (f64::from(projected.width), f64::from(projected.height)),
            (w, h),
            opts.device_pixel_ratio.unwrap_or(1.0),
            opts.quality.unwrap_or(1.0),
        )),
        _ => None,
    };
    let (files, pictures) = prepare_media_for_setup(&projected, Some(combined_media));
    let setup = ProjectSetup {
        project: projected.clone(),
        files,
        pictures,
        size,
        stage_provider: registered_stage_provider(),
        disk_cache: None,
    };
    setup.prewarm_stages();
    let device = EngineDevice::shared().map_err(reason)?;
    let playback = EnginePlayback::open_viewport_with_color_spaces(
        device,
        setup,
        registered_color_spaces(),
        opts.ring,
        opts.hdr.unwrap_or(false),
    )
    .map_err(reason)?;
    if rev > 1
        && let Some(p) = &playback.playback
    {
        let merged = merge_media_paths(&projected, None);
        let _ = p.update(rev, projected, merged);
    }
    Ok(playback)
}

#[napi]
pub fn open_project(description: ProjectDescription) -> Result<EnginePlayback> {
    if let Some(provider) = registered_stage_provider() {
        provider.set_cache_dir(description.cache_dir.as_deref().map(PathBuf::from));
    }
    let project = Project::parse(&description.project).map_err(|e| reason(e.0))?;
    let size = match (description.player_width, description.player_height) {
        (Some(w), Some(h)) => Some(viewport_preview_render_size(
            (f64::from(project.width), f64::from(project.height)),
            (w, h),
            description.device_pixel_ratio.unwrap_or(1.0),
            description.quality.unwrap_or(1.0),
        )),
        _ => None,
    };
    let mut merged = project.media.clone();
    merged.extend(description.media);
    let merged_strings = merged.clone();
    let mut files = HashMap::new();
    let mut pictures = HashMap::new();
    for (id, file) in merged {
        let file = PathBuf::from(file);
        if editor_media::picture::is_picture(&file) {
            if let Ok(decoded) = editor_media::picture::read_png(&file) {
                pictures.insert(id, decoded);
            }
        } else {
            files.insert(id, file);
        }
    }
    let setup = ProjectSetup {
        project,
        files,
        pictures,
        size,
        stage_provider: registered_stage_provider(),
        disk_cache: None,
    };
    setup.prewarm_stages();
    let device = EngineDevice::shared().map_err(reason)?;
    let engine_playback = EnginePlayback::open_project_with_color_spaces(
        device,
        setup,
        registered_color_spaces(),
        description.ring,
        description.hdr.unwrap_or(false),
    )
    .map_err(reason)?;
    if let Some(jpath) = description.journal_path {
        engine_playback.open_with_journal(description.project, jpath, Some(merged_strings))?;
    }
    Ok(engine_playback)
}

/// A media viewer to open: one media file on its own playback, drawn into the `source`, `trim-in` or `trim-out`
/// viewport (the host bridge's `MediaViewerSpec`, flattened). A `width` and `height` of 0 open audio-only media: the
/// viewer plays the sound and draws a cleared 2x2 picture per frame.
#[napi(object)]
pub struct MediaViewerDescription {
    pub viewport_key: String,
    pub media_id: String,
    pub path: String,
    pub frames: u32,
    pub rate_num: u32,
    pub rate_den: u32,
    pub width: u32,
    pub height: u32,
    pub has_audio: bool,
    pub render_width: u32,
    pub render_height: u32,
    pub ring: u32,
}

/// Opens a media viewer next to (and independent of) the program playback: its own presenter ring, its own small
/// memory budget, no session. The returned playback takes `connect`, `seek`, `play`, `playReverse`, `ramPreview`,
/// `startAudio`, `setMonitorAudio`, `audioTelemetry`, `release` and `close` like the program's.
#[napi]
pub fn open_media_viewer(description: MediaViewerDescription) -> Result<EnginePlayback> {
    let key = ViewportKey::parse(&description.viewport_key).map_err(reason)?;
    if !matches!(
        key,
        ViewportKey::Source | ViewportKey::TrimIn | ViewportKey::TrimOut
    ) {
        return Err(reason(format!(
            "`{}` is not a media viewer key (source, trim-in, trim-out)",
            description.viewport_key
        )));
    }
    let spec = MediaViewerSpec {
        media_id: description.media_id,
        path: PathBuf::from(description.path),
        frames: description.frames as usize,
        rate: Rate::new(
            i64::from(description.rate_num),
            i64::from(description.rate_den),
        ),
        size: (description.width, description.height),
        has_audio: description.has_audio,
        render_size: (description.render_width, description.render_height),
    };
    spec.validate().map_err(reason)?;
    let device = EngineDevice::shared().map_err(reason)?;
    EnginePlayback::open_media_viewer(
        device,
        key,
        &spec,
        registered_color_spaces(),
        description.ring,
    )
    .map_err(reason)
}

impl EnginePlayback {
    pub fn open_media_viewer(
        device: EngineDevice,
        key: ViewportKey,
        spec: &MediaViewerSpec,
        color_spaces: Arc<ColorSpaceRegistry>,
        ring: u32,
    ) -> std::result::Result<Self, String> {
        if ring == 0 {
            return Err("the ring needs at least one slot".into());
        }
        let EngineDevice { gpu, errors } = device;
        let size = spec.render_size();
        let presenter = SharedTexturePresenter::new(
            &gpu.device,
            size,
            wgpu::TextureFormat::Bgra8Unorm,
            ring as usize,
        )
        .map_err(|e| e.to_string())?;
        let pixel_format = presenter.electron_pixel_format().to_owned();
        let info = PlaybackInfo {
            frames: spec.frames as u32,
            width: size.0,
            height: size.1,
            rate_num: spec.rate.num as u32,
            rate_den: spec.rate.den as u32,
            ring,
            pixel_format: pixel_format.clone(),
            adapter: gpu.adapter_name.clone(),
            surface_ids: presenter.surface_ids(),
            scope_surface_ids: Vec::new(),
        };
        let mut viewport_store = ViewportSlotStore::default();
        viewport_store.registry.attach(ViewportAttachment {
            viewport_key: key,
            width: info.width,
            height: info.height,
            ring: info.ring,
            pixel_format,
            surface_ids: info.surface_ids.clone(),
        });
        let device = gpu.device.clone();
        let sink: Sink = Arc::default();
        let playback = EngineApi::spawn_media_viewer(
            gpu,
            spec,
            presenter,
            color_spaces,
            None,
            deliver(sink.clone()),
        )?;
        playback.set_audio_sync_deferred(true);
        Ok(Self {
            info,
            device: Some(device),
            playback: Some(playback),
            api: Mutex::new(None),
            preview_doc: Mutex::new(None),
            viewports: Mutex::new(viewport_store),
            sink,
            scope_sink: Arc::default(),
            errors,
        })
    }

    pub fn open_project(
        device: EngineDevice,
        setup: ProjectSetup,
        ring: u32,
    ) -> std::result::Result<Self, String> {
        Self::open_project_with_color_spaces(
            device,
            setup,
            Arc::new(ColorSpaceRegistry::with_defaults()),
            ring,
            false,
        )
    }

    /// `hdr` opens an extended-range (`Rgba16Float`) ring for the HDR view.
    pub fn open_project_with_color_spaces(
        device: EngineDevice,
        setup: ProjectSetup,
        color_spaces: Arc<ColorSpaceRegistry>,
        ring: u32,
        hdr: bool,
    ) -> std::result::Result<Self, String> {
        let initial_api =
            EngineApi::from_session(Session::new(setup.project.clone(), 1), setup.files.clone())
                .with_color_spaces(color_spaces.clone())
                .with_stage_provider(setup.stage_provider.clone())
                .with_stabilization_inspector(registered_stabilization_inspector());
        Self::open_playback_internal(device, setup, color_spaces, ring, hdr, Some(initial_api))
    }

    /// `hdr` opens an extended-range (`Rgba16Float`) ring for the HDR view.
    pub fn open_viewport_with_color_spaces(
        device: EngineDevice,
        setup: ProjectSetup,
        color_spaces: Arc<ColorSpaceRegistry>,
        ring: u32,
        hdr: bool,
    ) -> std::result::Result<Self, String> {
        Self::open_playback_internal(device, setup, color_spaces, ring, hdr, None)
    }

    fn open_playback_internal(
        device: EngineDevice,
        setup: ProjectSetup,
        color_spaces: Arc<ColorSpaceRegistry>,
        ring: u32,
        hdr: bool,
        initial_api: Option<EngineApi>,
    ) -> std::result::Result<Self, String> {
        if ring == 0 {
            return Err("the ring needs at least one slot".into());
        }
        let EngineDevice { gpu, errors } = device;
        let size = setup.render_size();
        let fps = setup.project.fps;
        let rate = fps_to_rate(fps);
        let presenter = SharedTexturePresenter::new(
            &gpu.device,
            size,
            if hdr {
                wgpu::TextureFormat::Rgba16Float
            } else {
                wgpu::TextureFormat::Bgra8Unorm
            },
            ring as usize,
        )
        .map_err(|e| e.to_string())?;
        let scope_presenter = SharedTexturePresenter::new(
            &gpu.device,
            (SCOPE_WIDTH, SCOPE_HEIGHT),
            wgpu::TextureFormat::Bgra8Unorm,
            2,
        )
        .map_err(|e| e.to_string())?;
        let frames = setup.project.length_in_frames().max(0) as u32;
        let pixel_format = presenter.electron_pixel_format().to_owned();
        let scope_pixel_format = scope_presenter.electron_pixel_format().to_owned();
        let info = PlaybackInfo {
            frames,
            width: size.0,
            height: size.1,
            rate_num: rate.0,
            rate_den: rate.1,
            ring,
            pixel_format: pixel_format.clone(),
            adapter: gpu.adapter_name.clone(),
            surface_ids: presenter.surface_ids(),
            scope_surface_ids: scope_presenter.surface_ids(),
        };
        let mut viewport_store = ViewportSlotStore::default();
        viewport_store.registry.attach(ViewportAttachment {
            viewport_key: ViewportKey::Program,
            width: info.width,
            height: info.height,
            ring: info.ring,
            pixel_format,
            surface_ids: info.surface_ids.clone(),
        });
        viewport_store.registry.attach(ViewportAttachment {
            viewport_key: ViewportKey::Scopes,
            width: SCOPE_WIDTH,
            height: SCOPE_HEIGHT,
            ring: 2,
            pixel_format: scope_pixel_format,
            surface_ids: info.scope_surface_ids.clone(),
        });
        let device = gpu.device.clone();
        let sink: Sink = Arc::default();
        let scope_sink: ScopeSink = Arc::default();
        let on_frame = deliver(sink.clone());
        let on_scope = deliver_scope(scope_sink.clone());
        let playback = Playback::spawn_project_with_scopes(
            gpu,
            setup,
            presenter,
            color_spaces,
            Some(scope_presenter),
            on_frame,
            on_scope,
        )
        .map_err(|e| e.to_string())?;
        playback.set_audio_sync_deferred(true);
        Ok(Self {
            info,
            device: Some(device),
            playback: Some(playback),
            api: Mutex::new(initial_api),
            preview_doc: Mutex::new(None),
            viewports: Mutex::new(viewport_store),
            sink,
            scope_sink,
            errors,
        })
    }

    pub fn open(
        device: EngineDevice,
        setup: ClipSetup,
        ring: u32,
        rate: Rate,
    ) -> std::result::Result<Self, String> {
        if ring == 0 {
            return Err("the ring needs at least one slot".into());
        }
        let EngineDevice { gpu, errors } = device;
        let size = setup
            .stage
            .as_ref()
            .map_or(setup.raw_size, |s| s.output_size(setup.raw_size));
        let presenter = SharedTexturePresenter::new(
            &gpu.device,
            size,
            wgpu::TextureFormat::Bgra8Unorm,
            ring as usize,
        )
        .map_err(|e| e.to_string())?;
        let pixel_format = presenter.electron_pixel_format().to_owned();
        let info = PlaybackInfo {
            frames: setup.frames as u32,
            width: size.0,
            height: size.1,
            rate_num: rate.num as u32,
            rate_den: rate.den as u32,
            ring,
            pixel_format: pixel_format.clone(),
            adapter: gpu.adapter_name.clone(),
            surface_ids: presenter.surface_ids(),
            scope_surface_ids: Vec::new(),
        };
        let mut viewport_store = ViewportSlotStore::default();
        viewport_store.registry.attach(ViewportAttachment {
            viewport_key: ViewportKey::Program,
            width: info.width,
            height: info.height,
            ring: info.ring,
            pixel_format,
            surface_ids: info.surface_ids.clone(),
        });
        let device = gpu.device.clone();
        let sink: Sink = Arc::default();
        let scope_sink: ScopeSink = Arc::default();
        let on_frame = deliver(sink.clone());
        let playback =
            Playback::spawn(gpu, setup, presenter, on_frame).map_err(|e| e.to_string())?;
        Ok(Self {
            info,
            device: Some(device),
            playback: Some(playback),
            api: Mutex::new(None),
            preview_doc: Mutex::new(None),
            viewports: Mutex::new(viewport_store),
            sink,
            scope_sink,
            errors,
        })
    }

    fn clear_preview_doc(&self) {
        if let Ok(mut guard) = self.preview_doc.lock() {
            *guard = None;
        }
    }

    fn close_playback_resources(&mut self) {
        if let Ok(mut guard) = self.sink.lock() {
            guard.take();
        }
        if let Ok(mut guard) = self.scope_sink.lock() {
            guard.take();
        }
        if let Ok(mut guard) = self.viewports.lock() {
            guard.clear();
        }
        self.clear_preview_doc();
        self.playback.take();
        editor_gpu::interop::poll_and_trim_after_close(self.device.take());
    }

    fn live(&self) -> Result<&Playback<SharedTexturePresenter>> {
        self.playback
            .as_ref()
            .ok_or_else(|| Error::from_reason("the playback is closed"))
    }

    fn connected(&self) -> Result<()> {
        let guard = self
            .sink
            .lock()
            .map_err(|_| Error::from_reason("sink lock poisoned"))?;
        if guard.is_some() {
            Ok(())
        } else {
            Err(Error::from_reason(
                "connect the clip first: frames made before have nowhere to go",
            ))
        }
    }

    fn sync_playback_from_api(
        &self,
        api: &EngineApi,
        extra_media: Option<HashMap<String, String>>,
    ) -> Result<()> {
        if let Some(playback) = &self.playback {
            let parsed = api.project().clone();
            let files = merge_media_paths(&parsed, extra_media);
            playback
                .update(api.revision(), parsed, files)
                .map_err(reason)?;
        }
        Ok(())
    }

    fn request(&self, request: Request, number: Option<u32>) -> Result<u32> {
        self.connected()?;
        let playback = self.live()?;
        match number {
            Some(number) => playback
                .request_numbered(request, number as u64)
                .map(|_| number),
            None => playback.request(request).map(|number| number as u32),
        }
        .map_err(reason)
    }
}

#[napi]
impl EnginePlayback {
    #[napi]
    pub fn connect(&self, on_frame: FrameCallback) -> Result<()> {
        let mut sink = self
            .sink
            .lock()
            .map_err(|_| Error::from_reason("sink lock poisoned"))?;
        if sink.is_some() {
            return Err(Error::from_reason("the clip is connected already"));
        }
        *sink = Some((on_frame, Instant::now()));
        Ok(())
    }

    #[napi]
    pub fn connect_scopes(&self, on_scope: ScopeCallback) -> Result<()> {
        let mut sink = self
            .scope_sink
            .lock()
            .map_err(|_| Error::from_reason("scope sink lock poisoned"))?;
        *sink = Some(on_scope);
        Ok(())
    }

    #[napi]
    pub fn configure_scopes(&self, enabled: bool, mode: String, intensity: Option<f64>) {
        if let Some(p) = &self.playback {
            let parsed_mode = ScopeMode::from_id(&mode).unwrap_or(ScopeMode::Parade);
            p.configure_scopes(ScopeConfig {
                enabled,
                mode: parsed_mode,
                intensity: intensity.unwrap_or(1.0) as f32,
                bt2020: false,
            });
        }
    }

    #[napi]
    pub fn play(&self, from: u32, request: Option<u32>) -> Result<u32> {
        self.request(
            Request::Play {
                from: from as usize,
            },
            request,
        )
    }

    #[napi]
    pub fn play_span(
        &self,
        from: u32,
        end: Option<u32>,
        rate_num: u32,
        rate_den: u32,
        repeat: Option<u32>,
        request: Option<u32>,
    ) -> Result<u32> {
        if rate_num == 0 || rate_den == 0 {
            return Err(Error::from_reason("a rate of zero"));
        }
        self.request(
            Request::PlaySpan(Span {
                from: from as usize,
                end: end.map(|e| e as usize),
                rate: (rate_num, rate_den),
                repeat: repeat.map(|r| r as usize),
            }),
            request,
        )
    }

    #[napi]
    pub fn stop(&self, request: Option<u32>) -> Result<u32> {
        self.request(Request::Stop, request)
    }

    #[napi]
    pub fn seek(&self, n: u32, request: Option<u32>) -> Result<u32> {
        self.request(Request::Seek(n as usize), request)
    }

    /// Plays backwards from `from` at `speed` (1, 2 or 4); the frames arrive under `request` like a play's. Any other
    /// request, or `stopReverse`, ends it; it ends by itself at frame 0.
    #[napi]
    pub fn play_reverse(&self, from: u32, speed: u32, request: Option<u32>) -> Result<u32> {
        self.request(
            Request::Reverse {
                from: from as usize,
                speed,
            },
            request,
        )
    }

    #[napi]
    pub fn stop_reverse(&self) {
        if let Some(p) = &self.playback {
            p.stop_reverse();
        }
    }

    #[napi]
    pub fn play_cached(&self, path: String, request: Option<u32>) -> Result<u32> {
        self.request(Request::Cached(PathBuf::from(path)), request)
    }

    #[napi]
    pub fn start_audio(&self, request: u32, from_frame: Option<u32>) {
        if let Some(p) = &self.playback {
            p.start_audio_for_request(u64::from(request), from_frame.map(|f| f as usize));
        }
    }

    #[napi]
    pub fn ram_preview(&self, from: u32, end: Option<u32>, request: Option<u32>) -> Result<u32> {
        self.request(
            Request::RamPreview {
                from: from as usize,
                end: end.map(|e| e as usize),
            },
            request,
        )
    }

    #[napi]
    pub fn cache_status(&self) -> RamCacheStatusJs {
        let Some(p) = &self.playback else {
            return RamCacheStatusJs {
                cached_ranges: Vec::new(),
                cached_frames: 0,
                budget_bytes: 0.0,
                used_bytes: 0.0,
                active: false,
                state: RamPreviewState::Idle.as_str().to_string(),
                current_frame: None,
                range_start: 0,
                range_end: 0,
                total_frames: 0,
                version: 0,
            };
        };
        let status = p.cache_status();
        let cached_frames = status
            .ranges
            .iter()
            .map(|(s, e)| e.saturating_sub(*s) as u32)
            .sum();
        let active = status.ram_preview_state == RamPreviewState::Caching;
        RamCacheStatusJs {
            cached_ranges: status
                .ranges
                .into_iter()
                .map(|(start, end)| RamCacheRangeJs {
                    start: start as u32,
                    end: end as u32,
                })
                .collect(),
            cached_frames,
            budget_bytes: status.max_bytes as f64,
            used_bytes: status.bytes as f64,
            active,
            state: status.ram_preview_state.as_str().to_string(),
            current_frame: if active {
                Some(status.ram_preview_cursor as u32)
            } else {
                None
            },
            range_start: status.ram_preview_origin as u32,
            range_end: status.ram_preview_end as u32,
            total_frames: status.total_frames as u32,
            version: status.version as u32,
        }
    }

    #[napi]
    pub fn clear_ram_cache(&self) {
        if let Some(p) = &self.playback {
            p.clear_ram_cache();
        }
    }

    #[napi]
    pub fn close(&mut self) {
        self.close_playback_resources();
        if let Ok(mut guard) = self.api.lock() {
            guard.take();
        }
    }

    #[napi]
    pub fn sync_from_session(
        &self,
        session: &EngineSession,
        composition_id: Option<String>,
        media: Option<HashMap<String, String>>,
    ) -> Result<()> {
        let (projected, rev, session_media) = {
            let guard = session
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_ref()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            let projected = api
                .project()
                .project_for_viewport(composition_id.as_deref())
                .map_err(|e| reason(e.0))?;
            let session_media: HashMap<String, String> = api
                .media_files()
                .iter()
                .map(|(k, v)| (k.clone(), v.to_string_lossy().into_owned()))
                .collect();
            (projected, api.revision(), session_media)
        };
        let mut combined_media = session_media;
        if let Some(extra) = media {
            combined_media.extend(extra);
        }
        self.clear_preview_doc();
        self.live()?;
        if let Some(playback) = &self.playback {
            let files = merge_media_paths(&projected, Some(combined_media));
            playback.update(rev, projected, files).map_err(reason)?;
        }
        Ok(())
    }

    #[napi]
    pub fn apply_preview_patch(
        &self,
        session: Option<&EngineSession>,
        patch: String,
        revision: u32,
        composition_id: Option<String>,
        media: Option<HashMap<String, String>>,
    ) -> Result<()> {
        let target_rev = u64::from(revision);
        let mut pguard = self
            .preview_doc
            .lock()
            .map_err(|_| Error::from_reason("preview document lock poisoned"))?;
        if pguard.is_none() {
            if let Some(sess) = session {
                let sguard = sess
                    .api
                    .lock()
                    .map_err(|_| Error::from_reason("session lock poisoned"))?;
                let api = sguard
                    .as_ref()
                    .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
                let projected = api
                    .project()
                    .project_for_viewport(composition_id.as_deref())
                    .map_err(|e| reason(e.0))?;
                *pguard = Some(PreviewDocumentState {
                    project: projected,
                    revision: 0,
                });
            } else {
                let guard = self
                    .api
                    .lock()
                    .map_err(|_| Error::from_reason("session lock poisoned"))?;
                let api = guard
                    .as_ref()
                    .ok_or_else(|| Error::from_reason("no document yet: send a snapshot first"))?;
                *pguard = Some(PreviewDocumentState {
                    project: api.project().clone(),
                    revision: 0,
                });
            }
        }
        let state = pguard
            .as_mut()
            .ok_or_else(|| Error::from_reason("no preview document initialized"))?;
        if target_rev <= state.revision {
            return Err(reason(format!(
                "a patch for revision {revision}, the preview document is at {}",
                state.revision
            )));
        }
        let next = editor_core::commands::apply_compat_json_patch_preview(&state.project, &patch)
            .map_err(reason)?;
        self.live()?;
        if let Some(playback) = &self.playback {
            let files = merge_media_paths(&next, media);
            playback
                .update(target_rev, next.clone(), files)
                .map_err(reason)?;
        }
        state.project = next;
        state.revision = target_rev;
        Ok(())
    }

    #[napi]
    pub fn clear_preview_patch(
        &self,
        session: &EngineSession,
        composition_id: Option<String>,
        media: Option<HashMap<String, String>>,
    ) -> Result<()> {
        self.sync_from_session(session, composition_id, media)
    }

    #[napi]
    pub fn document_snapshot(
        &self,
        project: String,
        revision: u32,
        media: Option<HashMap<String, String>>,
    ) -> Result<()> {
        let target_rev = u64::from(revision);
        let parsed = Project::parse(&project).map_err(|e| reason(e.0))?;
        let files = merge_media_paths(&parsed, media.clone());
        self.live()?;
        if let Some(playback) = &self.playback {
            playback
                .update(target_rev, parsed.clone(), files)
                .map_err(reason)?;
        }
        if let Ok(mut pguard) = self.preview_doc.lock() {
            *pguard = Some(PreviewDocumentState {
                project: parsed.clone(),
                revision: target_rev,
            });
        }
        let mut guard = self
            .api
            .lock()
            .map_err(|_| Error::from_reason("session lock poisoned"))?;
        if guard.is_none() {
            let media_files = merge_media_paths(&parsed, media);
            let session = Session::from_json(&project, target_rev).map_err(reason)?;
            *guard = Some(build_engine_api(session, media_files));
        }
        Ok(())
    }

    #[napi]
    pub fn document_patch(
        &self,
        patch: String,
        revision: u32,
        media: Option<HashMap<String, String>>,
    ) -> Result<()> {
        let target_rev = u64::from(revision);
        let mut pguard = self
            .preview_doc
            .lock()
            .map_err(|_| Error::from_reason("preview document lock poisoned"))?;
        if pguard.is_none() {
            let guard = self
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_ref()
                .ok_or_else(|| Error::from_reason("no document yet: send a snapshot first"))?;
            *pguard = Some(PreviewDocumentState {
                project: api.project().clone(),
                revision: 0,
            });
        }
        let state = pguard
            .as_mut()
            .ok_or_else(|| Error::from_reason("no preview document initialized"))?;
        if target_rev <= state.revision {
            return Err(reason(format!(
                "a patch for revision {revision}, the preview document is at {}",
                state.revision
            )));
        }
        let next = editor_core::commands::apply_compat_json_patch_preview(&state.project, &patch)
            .map_err(reason)?;
        self.live()?;
        if let Some(playback) = &self.playback {
            let files = merge_media_paths(&next, media);
            playback
                .update(target_rev, next.clone(), files)
                .map_err(reason)?;
        }
        state.project = next;
        state.revision = target_rev;
        Ok(())
    }

    #[napi]
    pub fn apply_command(
        &self,
        command_json: String,
        base_revision: Option<u32>,
        media: Option<HashMap<String, String>>,
    ) -> Result<String> {
        let mut guard = self
            .api
            .lock()
            .map_err(|_| Error::from_reason("session lock poisoned"))?;
        let api = guard.as_mut().ok_or_else(|| {
            Error::from_reason("no session yet: open a project or send a snapshot first")
        })?;
        let (_, delta_json) =
            apply_command_json(api, &command_json, base_revision).map_err(reason)?;
        self.clear_preview_doc();
        self.sync_playback_from_api(api, media)?;
        Ok(delta_json)
    }

    #[napi]
    pub fn undo(&self, composition_id: Option<String>) -> Result<String> {
        let mut guard = self
            .api
            .lock()
            .map_err(|_| Error::from_reason("session lock poisoned"))?;
        let api = guard.as_mut().ok_or_else(|| {
            Error::from_reason("no session yet: open a project or send a snapshot first")
        })?;
        let (_, delta_json) = undo_to_json(api, composition_id.as_deref()).map_err(reason)?;
        self.clear_preview_doc();
        self.sync_playback_from_api(api, None)?;
        Ok(delta_json)
    }

    #[napi]
    pub fn redo(&self, composition_id: Option<String>) -> Result<String> {
        let mut guard = self
            .api
            .lock()
            .map_err(|_| Error::from_reason("session lock poisoned"))?;
        let api = guard.as_mut().ok_or_else(|| {
            Error::from_reason("no session yet: open a project or send a snapshot first")
        })?;
        let (_, delta_json) = redo_to_json(api, composition_id.as_deref()).map_err(reason)?;
        self.clear_preview_doc();
        self.sync_playback_from_api(api, None)?;
        Ok(delta_json)
    }

    #[napi]
    pub fn undo_depth(&self, composition_id: Option<String>) -> u32 {
        self.api
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .as_ref()
                    .map(|api| api.session().undo_depth(composition_id.as_deref()) as u32)
            })
            .unwrap_or(0)
    }

    #[napi]
    pub fn redo_depth(&self, composition_id: Option<String>) -> u32 {
        self.api
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .as_ref()
                    .map(|api| api.session().redo_depth(composition_id.as_deref()) as u32)
            })
            .unwrap_or(0)
    }

    #[napi]
    pub fn revision(&self) -> u32 {
        self.api
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|api| api.revision() as u32))
            .unwrap_or(0)
    }

    #[napi]
    pub fn project_json(&self) -> Result<String> {
        let guard = self
            .api
            .lock()
            .map_err(|_| Error::from_reason("session lock poisoned"))?;
        let api = guard.as_ref().ok_or_else(|| {
            Error::from_reason("no session yet: open a project or send a snapshot first")
        })?;
        api.session().to_json().map_err(reason)
    }

    #[napi]
    pub fn save_project(&self, destination: String) -> Result<u32> {
        let mut guard = self
            .api
            .lock()
            .map_err(|_| Error::from_reason("session lock poisoned"))?;
        let api = guard.as_mut().ok_or_else(|| {
            Error::from_reason("no session yet: open a project or send a snapshot first")
        })?;
        api.save_project(&destination).map_err(reason)?;
        Ok(api.revision() as u32)
    }

    #[napi]
    pub fn open_with_journal(
        &self,
        project_json: String,
        journal_path: String,
        media: Option<HashMap<String, String>>,
    ) -> Result<u32> {
        let parsed = Project::parse(&project_json).map_err(|e| reason(e.0))?;
        let media_files = merge_media_paths(&parsed, media.clone());
        let api = EngineApi::open_with_journal(&project_json, &journal_path, media_files)
            .map_err(reason)?
            .with_color_spaces(registered_color_spaces())
            .with_stage_provider(registered_stage_provider())
            .with_stabilization_inspector(registered_stabilization_inspector());
        self.clear_preview_doc();
        self.sync_playback_from_api(&api, media)?;
        let rev = api.revision() as u32;
        let mut guard = self
            .api
            .lock()
            .map_err(|_| Error::from_reason("session lock poisoned"))?;
        *guard = Some(api);
        Ok(rev)
    }

    #[napi]
    pub fn recover_journal(
        &self,
        journal_path: String,
        media: Option<HashMap<String, String>>,
    ) -> Result<u32> {
        let api = EngineApi::recover_from_journal(&journal_path, files_of(media.clone()))
            .map_err(reason)?
            .with_color_spaces(registered_color_spaces())
            .with_stage_provider(registered_stage_provider())
            .with_stabilization_inspector(registered_stabilization_inspector());
        self.clear_preview_doc();
        self.sync_playback_from_api(&api, media)?;
        let rev = api.revision() as u32;
        let mut guard = self
            .api
            .lock()
            .map_err(|_| Error::from_reason("session lock poisoned"))?;
        *guard = Some(api);
        Ok(rev)
    }

    #[napi]
    pub fn discard_journal(&self, journal_path: String) -> Result<bool> {
        discard_journal_file(Path::new(&journal_path)).map_err(reason)
    }

    #[napi]
    pub fn attach_viewport(
        &self,
        viewport_key: String,
        width: u32,
        height: u32,
        ring: Option<u32>,
    ) -> Result<ViewportInfoJs> {
        let key = ViewportKey::parse(&viewport_key).map_err(reason)?;
        let (w, h, effective_ring) =
            validate_viewport_dimensions(width, height, ring).map_err(reason)?;
        let mut store = self
            .viewports
            .lock()
            .map_err(|_| Error::from_reason("viewport store lock poisoned"))?;
        if matches!(key, ViewportKey::Program | ViewportKey::Scopes)
            && let Some(existing) = store.registry.get(key)
        {
            if existing.width == w
                && existing.height == h
                && (ring.is_none() || existing.ring == effective_ring)
            {
                return Ok(viewport_info_js(existing));
            }
            return Err(reason(
                "reconfiguring active program/scopes viewport dimensions requires reopening playback",
            ));
        }
        let device = self
            .device
            .as_ref()
            .ok_or_else(|| Error::from_reason("the playback is closed"))?;
        let presenter = SharedTexturePresenter::new(
            device,
            (w, h),
            wgpu::TextureFormat::Bgra8Unorm,
            effective_ring as usize,
        )
        .map_err(reason)?;
        let attachment = ViewportAttachment {
            viewport_key: key,
            width: w,
            height: h,
            ring: effective_ring,
            pixel_format: presenter.electron_pixel_format().to_owned(),
            surface_ids: presenter.surface_ids(),
        };
        store.presenters.insert(key, presenter);
        let stored = store.registry.attach(attachment);
        Ok(viewport_info_js(&stored))
    }

    #[napi]
    pub fn detach_viewport(&self, viewport_key: String) -> Result<bool> {
        let key = ViewportKey::parse(&viewport_key).map_err(reason)?;
        let mut store = self
            .viewports
            .lock()
            .map_err(|_| Error::from_reason("viewport store lock poisoned"))?;
        store.presenters.remove(&key);
        Ok(store.registry.detach(key).is_some())
    }

    #[napi]
    pub fn viewports(&self) -> Result<Vec<ViewportInfoJs>> {
        let store = self
            .viewports
            .lock()
            .map_err(|_| Error::from_reason("viewport store lock poisoned"))?;
        Ok(store.registry.list().iter().map(viewport_info_js).collect())
    }

    #[napi]
    pub fn release_viewport(&self, viewport_key: String, slot: u32, generation: u32) -> Result<()> {
        let key = ViewportKey::parse(&viewport_key).map_err(reason)?;
        {
            let mut store = self
                .viewports
                .lock()
                .map_err(|_| Error::from_reason("viewport store lock poisoned"))?;
            if let Some(presenter) = store.presenters.get_mut(&key) {
                presenter
                    .release(slot as usize, u64::from(generation))
                    .map_err(reason)?;
                return Ok(());
            }
        }
        match key {
            ViewportKey::Program => {
                if let Some(p) = &self.playback {
                    p.release(slot as usize, u64::from(generation));
                }
            }
            ViewportKey::Scopes => {
                if let Some(p) = &self.playback {
                    p.release_scope(slot as usize, u64::from(generation));
                }
            }
            _ => {}
        }
        Ok(())
    }

    #[napi]
    pub fn set_proxies(&self, proxies: HashMap<String, String>) -> Result<()> {
        self.live()?
            .set_proxies(files_of(Some(proxies)))
            .map_err(reason)
    }

    #[napi]
    pub fn set_monitor_audio(&self, volume: f64, muted: bool) {
        if let Some(p) = &self.playback {
            p.set_monitor_audio(volume as f32, muted);
        }
    }

    /// Plays a fader (`volumeDb`) or pan move on a mixer strip before the command that commits it; the
    /// strip follows it, smoothed, until `releaseMixerLive`.
    #[napi]
    pub fn set_mixer_live(&self, strip_id: String, volume_db: Option<f64>, pan: Option<f64>) {
        if let Some(p) = &self.playback {
            p.set_mixer_live(&strip_id, volume_db, pan);
        }
    }

    #[napi]
    pub fn release_mixer_live(&self, strip_id: String) {
        if let Some(p) = &self.playback {
            p.release_mixer_live(&strip_id);
        }
    }

    #[napi]
    pub fn audio_telemetry(&self) -> AudioTelemetryJs {
        let reverse = self.playback.as_ref().is_some_and(|p| p.reverse_active());
        let t = self
            .playback
            .as_ref()
            .map(|p| p.audio_telemetry())
            .unwrap_or_default();
        AudioTelemetryJs {
            sample_position: t.sample_position as f64,
            time_seconds: t.time_seconds,
            frame: t.frame as u32,
            playing: t.playing,
            peak_l: f64::from(t.peak_l),
            peak_r: f64::from(t.peak_r),
            rms_l: f64::from(t.rms_l),
            rms_r: f64::from(t.rms_r),
            underruns: t.underruns as f64,
            headless: t.headless,
            strips: t
                .strips
                .iter()
                .map(|s| StripTelemetryJs {
                    id: s.id.clone(),
                    peak_l: f64::from(s.meter.peak_l),
                    peak_r: f64::from(s.meter.peak_r),
                    rms_l: f64::from(s.meter.rms_l),
                    rms_r: f64::from(s.meter.rms_r),
                    momentary: finite(s.meter.momentary),
                    short_term: finite(s.meter.short_term),
                    integrated: finite(s.meter.integrated),
                    volume_db: s.meter.volume_db,
                    pan: s.meter.pan,
                    gain_reduction_db: f64::from(s.meter.gain_reduction_db),
                })
                .collect(),
            loudness: LoudnessJs {
                momentary: finite(t.loudness.momentary),
                short_term: finite(t.loudness.short_term),
                integrated: finite(t.loudness.integrated),
                momentary_max: finite(t.loudness.momentary_max),
                short_term_max: finite(t.loudness.short_term_max),
                true_peak_db: finite(t.loudness.true_peak_db),
            },
            output_rate: t.output_rate,
            output_channels: u32::from(t.output_channels),
            reverse,
        }
    }

    #[napi]
    pub fn release(&self, slot: u32, generation: u32) {
        if let Some(p) = &self.playback {
            p.release(slot as usize, generation as u64);
        }
    }

    #[napi]
    pub fn release_scope(&self, slot: u32, generation: u32) {
        if let Some(p) = &self.playback {
            p.release_scope(slot as usize, generation as u64);
        }
    }

    #[napi(getter)]
    pub fn info(&self) -> PlaybackInfo {
        PlaybackInfo {
            frames: self.info.frames,
            width: self.info.width,
            height: self.info.height,
            rate_num: self.info.rate_num,
            rate_den: self.info.rate_den,
            ring: self.info.ring,
            pixel_format: self.info.pixel_format.clone(),
            adapter: self.info.adapter.clone(),
            surface_ids: self.info.surface_ids.clone(),
            scope_surface_ids: self.info.scope_surface_ids.clone(),
        }
    }

    #[napi(getter)]
    pub fn reseeks(&self) -> u32 {
        self.playback.as_ref().map_or(0, |p| p.reseeks() as u32)
    }

    #[napi(getter)]
    pub fn total_reseeks(&self) -> u32 {
        self.playback
            .as_ref()
            .map_or(0, |p| p.total_reseeks() as u32)
    }

    #[napi(getter)]
    pub fn release_errors(&self) -> u32 {
        self.playback
            .as_ref()
            .map_or(0, |p| p.release_errors() as u32)
    }

    #[napi(getter)]
    pub fn failure(&self) -> Option<String> {
        self.playback.as_ref().and_then(|p| p.failure())
    }

    #[napi(getter)]
    pub fn held(&self) -> u32 {
        self.playback.as_ref().map_or(0, |p| p.held() as u32)
    }

    #[napi(getter)]
    pub fn gpu_allocated_mb(&self) -> f64 {
        self.device
            .as_ref()
            .and_then(editor_gpu::device::allocated_bytes)
            .unwrap_or(0) as f64
            / 1048576.0
    }

    #[napi(getter)]
    pub fn gpu_errors(&self) -> u32 {
        self.errors.load(Ordering::Relaxed) as u32
    }
}

#[napi]
pub fn check_journal(journal_path: String) -> Result<JournalStatusJs> {
    let status = check_journal_recovery(Path::new(&journal_path)).map_err(reason)?;
    Ok(JournalStatusJs {
        exists: status.exists,
        recoverable: status.recoverable,
        base_revision: status.base_revision,
        entry_count: status.entry_count,
        ignored_truncated_tail: status.ignored_truncated_tail,
        error: status.error,
    })
}

#[napi]
pub fn discard_journal(journal_path: String) -> Result<bool> {
    discard_journal_file(Path::new(&journal_path)).map_err(reason)
}

#[napi]
pub struct SurfaceTable {
    inner: GpuSurfaceTable,
}

#[napi]
impl SurfaceTable {
    #[napi(constructor)]
    pub fn new(surface_ids: Vec<u32>, owner_pid: Option<u32>) -> Result<Self> {
        Ok(Self {
            inner: GpuSurfaceTable::lookup_from_pid(&surface_ids, owner_pid).map_err(reason)?,
        })
    }

    #[napi]
    pub fn handle_for(&self, slot: u32) -> Result<Buffer> {
        let bytes = self.inner.handle_for(slot as usize).map_err(reason)?;
        Ok(Buffer::from(bytes.to_vec()))
    }

    #[napi]
    pub fn clear(&mut self) {
        self.inner.clear();
    }
}

#[napi]
#[derive(Default)]
pub struct KeyedSurfaceTable {
    tables: HashMap<ViewportKey, GpuSurfaceTable>,
}

#[napi]
impl KeyedSurfaceTable {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            tables: HashMap::new(),
        }
    }

    #[napi]
    pub fn attach(
        &mut self,
        viewport_key: String,
        surface_ids: Vec<u32>,
        owner_pid: Option<u32>,
    ) -> Result<()> {
        let key = ViewportKey::parse(&viewport_key).map_err(reason)?;
        let table = GpuSurfaceTable::lookup_from_pid(&surface_ids, owner_pid).map_err(reason)?;
        if let Some(mut prev) = self.tables.insert(key, table) {
            prev.clear();
        }
        Ok(())
    }

    #[napi]
    pub fn detach(&mut self, viewport_key: String) -> Result<bool> {
        let key = ViewportKey::parse(&viewport_key).map_err(reason)?;
        if let Some(mut table) = self.tables.remove(&key) {
            table.clear();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    #[napi]
    pub fn has(&self, viewport_key: String) -> Result<bool> {
        let key = ViewportKey::parse(&viewport_key).map_err(reason)?;
        Ok(self.tables.contains_key(&key))
    }

    #[napi]
    pub fn handle_for(&self, viewport_key: String, slot: u32) -> Result<Buffer> {
        let key = ViewportKey::parse(&viewport_key).map_err(reason)?;
        let table = self
            .tables
            .get(&key)
            .ok_or_else(|| reason(format!("viewport `{viewport_key}` is not attached")))?;
        let bytes = table.handle_for(slot as usize).map_err(reason)?;
        Ok(Buffer::from(bytes.to_vec()))
    }

    #[napi]
    pub fn clear(&mut self) {
        for table in self.tables.values_mut() {
            table.clear();
        }
        self.tables.clear();
    }
}

#[napi]
pub fn native_abort() {
    std::process::abort();
}

#[napi(object)]
pub struct MediaProbeJs {
    pub media_type: String,
    pub mime_type: String,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub fps_num: u32,
    pub fps_den: u32,
    pub codec: Option<String>,
    pub bitrate: f64,
    pub bit_depth: Option<u32>,
    pub audio_codec: Option<String>,
    pub audio_codec_supported: bool,
    pub audio_sample_rate: Option<u32>,
    pub audio_channels: Option<u32>,
    pub drone_model: Option<String>,
    pub rotation_degrees: f64,
    pub is_vfr: bool,
    pub frame_rate_is_constant: bool,
    pub min_fps: f64,
    pub max_fps: f64,
    pub gop_interval: f64,
    pub keyframe_timestamps: Vec<f64>,
}

#[napi(object)]
pub struct FilmstripTileJs {
    pub timestamp: f64,
    pub width: u32,
    pub height: u32,
    pub path: String,
}

#[napi(object)]
pub struct ProxyResultJs {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub bytes: f64,
    pub codec: String,
}

struct ProxyJobState {
    cancel: Arc<AtomicBool>,
    progress: f32,
}

fn proxy_jobs() -> &'static Mutex<HashMap<String, ProxyJobState>> {
    static JOBS: OnceLock<Mutex<HashMap<String, ProxyJobState>>> = OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn remove_proxy_job_if_matches(media_id: &str, cancel: &Arc<AtomicBool>) {
    if let Ok(mut jobs) = proxy_jobs().lock()
        && jobs
            .get(media_id)
            .is_some_and(|job| Arc::ptr_eq(&job.cancel, cancel))
    {
        jobs.remove(media_id);
    }
}

pub struct ProbeMediaTask {
    path: String,
}

impl Task for ProbeMediaTask {
    type Output = MediaProbeJs;
    type JsValue = MediaProbeJs;

    fn compute(&mut self) -> Result<Self::Output> {
        let probed = editor_media::probe::probe_media(std::path::Path::new(&self.path))
            .map_err(|e| reason(e.to_string()))?;
        Ok(MediaProbeJs {
            media_type: probed.media_type,
            mime_type: probed.mime_type,
            duration: probed.duration,
            width: probed.width,
            height: probed.height,
            fps: probed.fps,
            fps_num: probed.fps_fraction.0,
            fps_den: probed.fps_fraction.1,
            codec: probed.codec,
            bitrate: probed.bitrate as f64,
            bit_depth: probed.bit_depth,
            audio_codec: probed.audio_codec,
            audio_codec_supported: probed.audio_codec_supported,
            audio_sample_rate: probed.audio_sample_rate,
            audio_channels: probed.audio_channels,
            drone_model: probed.drone_model,
            rotation_degrees: probed.rotation_degrees,
            is_vfr: probed.is_vfr,
            frame_rate_is_constant: probed.frame_rate_is_constant,
            min_fps: probed.min_fps,
            max_fps: probed.max_fps,
            gop_interval: probed.gop_interval,
            keyframe_timestamps: probed.keyframe_timestamps,
        })
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

#[napi]
pub fn probe_media_file(path: String) -> AsyncTask<ProbeMediaTask> {
    AsyncTask::new(ProbeMediaTask { path })
}

pub struct ExtractThumbnailTask {
    path: String,
    at_seconds: f64,
    width: u32,
    height: u32,
    out_path: String,
}

impl Task for ExtractThumbnailTask {
    type Output = String;
    type JsValue = String;

    fn compute(&mut self) -> Result<Self::Output> {
        let png_bytes = editor_media::thumbnail::extract_thumbnail(
            std::path::Path::new(&self.path),
            self.at_seconds,
            self.width,
            self.height,
        )
        .map_err(|e| reason(e.to_string()))?;
        let out = PathBuf::from(&self.out_path);
        if let Some(parent) = out.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| reason(e.to_string()))?;
        }
        static NEXT_THUMB_TMP_SEQ: AtomicU64 = AtomicU64::new(1);
        let seq = NEXT_THUMB_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = out.with_extension(format!("tmp-{}-{seq}.png", std::process::id()));
        if let Err(e) = std::fs::write(&tmp, &png_bytes.png) {
            let _ = std::fs::remove_file(&tmp);
            return Err(reason(e.to_string()));
        }
        if let Err(e) = std::fs::rename(&tmp, &out) {
            let _ = std::fs::remove_file(&tmp);
            return Err(reason(e.to_string()));
        }
        Ok(out.to_string_lossy().into_owned())
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

#[napi]
pub fn extract_thumbnail_file(
    path: String,
    at_seconds: f64,
    width: u32,
    height: u32,
    out_path: String,
) -> AsyncTask<ExtractThumbnailTask> {
    AsyncTask::new(ExtractThumbnailTask {
        path,
        at_seconds,
        width,
        height,
        out_path,
    })
}

pub struct ExtractFilmstripTask {
    path: String,
    timestamps: Vec<f64>,
    tile_width: u32,
    tile_height: u32,
    out_dir: String,
}

impl Task for ExtractFilmstripTask {
    type Output = Vec<FilmstripTileJs>;
    type JsValue = Vec<FilmstripTileJs>;

    fn compute(&mut self) -> Result<Self::Output> {
        let out_dir = PathBuf::from(&self.out_dir);
        let tiles = editor_media::thumbnail::extract_filmstrip(
            std::path::Path::new(&self.path),
            &self.timestamps,
            self.tile_width,
            self.tile_height,
            Some(&out_dir),
        )
        .map_err(|e| reason(e.to_string()))?;
        Ok(tiles
            .into_iter()
            .filter_map(|t| {
                let p = t.path?;
                Some(FilmstripTileJs {
                    timestamp: t.timestamp,
                    width: t.width,
                    height: t.height,
                    path: p.to_string_lossy().into_owned(),
                })
            })
            .collect())
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

#[napi]
pub fn extract_filmstrip_files(
    path: String,
    timestamps: Vec<f64>,
    tile_width: u32,
    tile_height: u32,
    out_dir: String,
) -> AsyncTask<ExtractFilmstripTask> {
    AsyncTask::new(ExtractFilmstripTask {
        path,
        timestamps,
        tile_width,
        tile_height,
        out_dir,
    })
}

pub struct GenerateProxyTask {
    media_id: String,
    source: String,
    out_path: String,
    max_width: Option<u32>,
    max_height: Option<u32>,
    bit_rate: Option<f64>,
    gop_size: Option<i32>,
    cancel: Arc<AtomicBool>,
}

impl Task for GenerateProxyTask {
    type Output = ProxyResultJs;
    type JsValue = ProxyResultJs;

    fn compute(&mut self) -> Result<Self::Output> {
        let defaults = editor_engine::proxy::ProxyOptions::default();
        let options = editor_engine::proxy::ProxyOptions {
            max_width: self.max_width.unwrap_or(defaults.max_width),
            max_height: self.max_height.unwrap_or(defaults.max_height),
            bit_rate: self
                .bit_rate
                .map(|b| b.round() as i64)
                .unwrap_or(defaults.bit_rate),
            gop_size: self.gop_size.unwrap_or(defaults.gop_size),
        };
        let media_id = self.media_id.clone();
        let res = editor_engine::proxy::generate_proxy(
            std::path::Path::new(&self.source),
            std::path::Path::new(&self.out_path),
            &options,
            &self.cancel,
            |p| {
                if let Ok(mut jobs) = proxy_jobs().lock()
                    && let Some(job) = jobs.get_mut(&media_id)
                    && Arc::ptr_eq(&job.cancel, &self.cancel)
                {
                    job.progress = p;
                }
            },
        );
        remove_proxy_job_if_matches(&self.media_id, &self.cancel);
        let summary = res.map_err(reason)?;
        Ok(ProxyResultJs {
            path: summary.path.to_string_lossy().into_owned(),
            width: summary.width,
            height: summary.height,
            frames: summary.frames.max(0) as u32,
            bytes: summary.bytes as f64,
            codec: summary.codec,
        })
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

#[napi]
pub fn generate_proxy_file(
    media_id: String,
    source: String,
    out_path: String,
    max_width: Option<u32>,
    max_height: Option<u32>,
    bit_rate: Option<f64>,
    gop_size: Option<i32>,
) -> AsyncTask<GenerateProxyTask> {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut jobs = proxy_jobs()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(prev) = jobs.get(&media_id) {
            prev.cancel.store(true, Ordering::Relaxed);
        }
        jobs.insert(
            media_id.clone(),
            ProxyJobState {
                cancel: cancel.clone(),
                progress: 0.0,
            },
        );
    }
    AsyncTask::new(GenerateProxyTask {
        media_id,
        source,
        out_path,
        max_width,
        max_height,
        bit_rate,
        gop_size,
        cancel,
    })
}

#[napi]
pub fn proxy_progress(media_id: String) -> f64 {
    proxy_jobs()
        .lock()
        .ok()
        .and_then(|jobs| jobs.get(&media_id).map(|j| f64::from(j.progress)))
        .unwrap_or(-1.0)
}

#[napi]
pub fn cancel_proxy_generation(media_id: String) {
    if let Ok(jobs) = proxy_jobs().lock()
        && let Some(job) = jobs.get(&media_id)
    {
        job.cancel.store(true, Ordering::Relaxed);
    }
}

#[napi(object)]
pub struct AudioTelemetryJs {
    pub sample_position: f64,
    pub time_seconds: f64,
    pub frame: u32,
    pub playing: bool,
    pub peak_l: f64,
    pub peak_r: f64,
    pub rms_l: f64,
    pub rms_r: f64,
    pub underruns: f64,
    pub headless: bool,
    /// The clock is a reverse play's.
    pub reverse: bool,
    /// Root tracks, then submix buses, in signal order.
    pub strips: Vec<StripTelemetryJs>,
    pub loudness: LoudnessJs,
    /// The output device's rate and channel count; 0 when headless.
    pub output_rate: u32,
    pub output_channels: u32,
}

/// A mixer strip's level after its fader and pan; loudness in LUFS, absent until measurable; the fader
/// (dB) and pan it last played at, automation and live moves included.
#[napi(object)]
pub struct StripTelemetryJs {
    pub id: String,
    pub peak_l: f64,
    pub peak_r: f64,
    pub rms_l: f64,
    pub rms_r: f64,
    pub momentary: Option<f64>,
    pub short_term: Option<f64>,
    pub integrated: Option<f64>,
    pub volume_db: f64,
    pub pan: f64,
    pub gain_reduction_db: f64,
}

/// The master's BS.1770 loudness (LUFS) and maximum true-peak (dB TP) since playback started from a
/// new position; absent until measurable.
#[napi(object)]
pub struct LoudnessJs {
    pub momentary: Option<f64>,
    pub short_term: Option<f64>,
    pub integrated: Option<f64>,
    pub momentary_max: Option<f64>,
    pub short_term_max: Option<f64>,
    pub true_peak_db: Option<f64>,
}

/// A measurement, or nothing for the `-inf` of silence or too little signal.
fn finite(v: f64) -> Option<f64> {
    v.is_finite().then_some(v)
}

#[napi(object)]
pub struct WaveformPeaksJs {
    pub peaks: Float32Array,
    pub duration: f64,
    pub samples_per_second: u32,
}

pub struct ExtractWaveformTask {
    path: String,
    samples_per_second: u32,
}

impl Task for ExtractWaveformTask {
    type Output = editor_media::audio::WaveformPeaks;
    type JsValue = WaveformPeaksJs;

    fn compute(&mut self) -> Result<Self::Output> {
        editor_media::audio::extract_waveform_peaks(
            std::path::Path::new(&self.path),
            self.samples_per_second,
        )
        .map_err(|e| reason(e.to_string()))
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(WaveformPeaksJs {
            peaks: Float32Array::new(output.peaks),
            duration: output.duration,
            samples_per_second: output.samples_per_second,
        })
    }
}

#[napi]
pub fn extract_waveform_file(
    path: String,
    samples_per_second: Option<u32>,
) -> AsyncTask<ExtractWaveformTask> {
    AsyncTask::new(ExtractWaveformTask {
        path,
        samples_per_second: samples_per_second.unwrap_or(500),
    })
}

pub struct DecodeMono16kTask {
    path: String,
}

impl Task for DecodeMono16kTask {
    type Output = Vec<f32>;
    type JsValue = Float32Array;

    fn compute(&mut self) -> Result<Self::Output> {
        editor_media::audio::decode_mono_16k(std::path::Path::new(&self.path))
            .map_err(|e| reason(e.to_string()))
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(Float32Array::new(output))
    }
}

#[napi(js_name = "decodeAudioMono16k")]
pub fn decode_audio_mono_16k(path: String) -> AsyncTask<DecodeMono16kTask> {
    AsyncTask::new(DecodeMono16kTask { path })
}

#[napi(object)]
pub struct ExportCapabilitiesJs {
    pub codecs: Vec<String>,
    pub audio_codecs: Vec<String>,
    pub hardware_prores: bool,
}

#[napi(object)]
pub struct ExportJobRequestJs {
    pub project_json: String,
    pub media_files: HashMap<String, String>,
    pub out_path: String,
    pub codec: String,
    pub audio_codec: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub bits_per_pixel: Option<f64>,
    pub bit_rate: Option<f64>,
    pub audio_bit_rate: Option<f64>,
    pub from_frame: Option<i64>,
    pub to_frame: Option<i64>,
    pub overwrite: Option<bool>,
    /// `pq` or `hlg` for a 10-bit HDR HEVC export through a colour-managed project's HDR view.
    pub hdr: Option<String>,
    /// `none`, `straight`, or `premultiplied` for alpha-capable codecs (`prores_4444`, `webm_vp9_alpha`, EXR/PNG).
    pub alpha_mode: Option<String>,
}

#[derive(Clone)]
#[napi(object)]
pub struct ExportSummaryJs {
    pub path: String,
    pub frames: u32,
    pub width: u32,
    pub height: u32,
    pub bytes: f64,
    pub audio_samples: f64,
    pub elapsed_ms: f64,
    pub codec: String,
    pub audio_codec: String,
    pub working_format: String,
}

#[napi(object)]
pub struct ExportProgressJs {
    pub job_id: String,
    pub status: String,
    pub done_frames: u32,
    pub total_frames: u32,
    pub progress: f64,
    pub fps: f64,
    pub elapsed_ms: f64,
    pub eta_ms: Option<f64>,
    pub error: Option<String>,
    pub summary: Option<ExportSummaryJs>,
}

struct ExportJobState {
    cancel: Arc<AtomicBool>,
    status: String,
    done_frames: u32,
    total_frames: u32,
    fps: f64,
    elapsed_ms: f64,
    eta_ms: Option<f64>,
    error: Option<String>,
    summary: Option<ExportSummaryJs>,
}

fn export_jobs() -> &'static Mutex<HashMap<String, ExportJobState>> {
    static EXPORT_JOBS: OnceLock<Mutex<HashMap<String, ExportJobState>>> = OnceLock::new();
    EXPORT_JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}

static NEXT_EXPORT_ID: AtomicUsize = AtomicUsize::new(1);

#[napi(object)]
pub struct ColorDisplayJs {
    pub name: String,
    pub views: Vec<String>,
}

#[napi(object)]
pub struct ColorConfigJs {
    /// The config's source as asked: a built-in's versioned `ocio://` URI or a `.ocio` file's absolute path.
    pub config: String,
    pub working_spaces: Vec<String>,
    pub displays: Vec<ColorDisplayJs>,
    /// Whether HDR viewing and PQ export can use the config (it has the `Rec.2100-PQ - Display` space and display).
    pub pq: bool,
    /// Whether HLG export can use the config (it has the `Rec.2100-HLG - Display` space and display).
    pub hlg: bool,
}

/// The built-in OpenColorIO configs, by their versioned `ocio://` URIs.
#[napi]
pub fn builtin_color_configs() -> Vec<String> {
    editor_engine::color_kit::builtin_configs()
        .into_iter()
        .map(str::to_owned)
        .collect()
}

/// What an OpenColorIO config offers a project's colour management settings.
#[napi]
pub fn describe_color_config(config: String) -> Result<ColorConfigJs> {
    let described = editor_engine::color_kit::describe_config(&config).map_err(reason)?;
    Ok(ColorConfigJs {
        config,
        working_spaces: described.working_spaces,
        displays: described
            .displays
            .into_iter()
            .map(|(name, views)| ColorDisplayJs { name, views })
            .collect(),
        pq: described.pq,
        hlg: described.hlg,
    })
}

#[napi]
pub fn export_capabilities() -> ExportCapabilitiesJs {
    let caps = editor_engine::export::capabilities();
    ExportCapabilitiesJs {
        codecs: caps.codecs.into_iter().map(str::to_string).collect(),
        audio_codecs: caps.audio_codecs.into_iter().map(str::to_string).collect(),
        hardware_prores: caps.hardware_prores,
    }
}

#[napi]
pub fn start_export(req: ExportJobRequestJs) -> Result<String> {
    use editor_engine::export::{
        ExportAudioCodec, ExportCodec, ExportHooks, ExportOptions, export_project_with_alpha_hooks,
    };

    let project = RenderProject::parse(&req.project_json).map_err(|e| reason(e.0))?;
    let codec = ExportCodec::from_str_id(&req.codec)
        .ok_or_else(|| reason(format!("unsupported export codec: {}", req.codec)))?;
    let audio_codec = ExportAudioCodec::from_str_id(&req.audio_codec).ok_or_else(|| {
        reason(format!(
            "unsupported export audio codec: {}",
            req.audio_codec
        ))
    })?;
    let alpha_mode = match req.alpha_mode.as_deref() {
        Some(raw) => editor_types::AlphaMode::parse(raw)
            .ok_or_else(|| reason(format!("unsupported export alpha mode: {raw}")))?,
        None => codec.default_alpha_mode(),
    };
    let from = req.from_frame.unwrap_or(0).max(0);
    let to = req
        .to_frame
        .unwrap_or_else(|| project.length_in_frames())
        .max(from);
    if to <= from {
        return Err(reason(format!("empty export frame range {from}..{to}")));
    }
    let size = match (req.width, req.height) {
        (Some(w), Some(h)) => Some((w, h)),
        (None, None) => None,
        _ => return Err(reason("width and height must both be set or both omitted")),
    };
    let out_path = PathBuf::from(&req.out_path);
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(reason)?;
    }
    if req.overwrite.unwrap_or(false) && !codec.is_image_sequence() && out_path.is_file() {
        std::fs::remove_file(&out_path).map_err(reason)?;
    }
    let mut merged_media = project.media.clone();
    merged_media.extend(req.media_files);
    let media_files: HashMap<String, PathBuf> = merged_media
        .into_iter()
        .map(|(k, v)| (k, PathBuf::from(v)))
        .collect();
    let hooks = ExportHooks {
        color_spaces: registered_color_spaces(),
        stage_provider: registered_stage_provider(),
        ..Default::default()
    };
    let options = ExportOptions {
        codec,
        audio_codec,
        bits_per_pixel: req.bits_per_pixel.unwrap_or(0.25),
        bit_rate: req.bit_rate.map(|v| v.round() as i64),
        audio_bit_rate: req
            .audio_bit_rate
            .map(|v| v.round() as i64)
            .unwrap_or(192_000),
        size,
        hdr: req
            .hdr
            .as_deref()
            .map(|h| {
                editor_engine::export::ExportHdr::from_str_id(h)
                    .ok_or_else(|| reason(format!("unknown HDR export `{h}`")))
            })
            .transpose()?,
    };
    let job_id = format!("exp-{}", NEXT_EXPORT_ID.fetch_add(1, Ordering::Relaxed));
    let cancel = Arc::new(AtomicBool::new(false));
    let total_frames = (to - from) as u32;
    {
        let mut jobs = export_jobs()
            .lock()
            .map_err(|_| reason("export jobs lock poisoned"))?;
        if jobs.len() >= 32 {
            let dead: Vec<String> = jobs
                .iter()
                .filter(|(_, j)| j.status != "running")
                .take(16)
                .map(|(k, _)| k.clone())
                .collect();
            for k in dead {
                jobs.remove(&k);
            }
        }
        jobs.insert(
            job_id.clone(),
            ExportJobState {
                cancel: Arc::clone(&cancel),
                status: "running".to_string(),
                done_frames: 0,
                total_frames,
                fps: 0.0,
                elapsed_ms: 0.0,
                eta_ms: None,
                error: None,
                summary: None,
            },
        );
    }

    let id_for_thread = job_id.clone();
    std::thread::Builder::new()
        .name(format!("export-{job_id}"))
        .spawn(move || {
            let run = || -> std::result::Result<editor_engine::export::ExportSummary, String> {
                let dev = EngineDevice::new()?;
                export_project_with_alpha_hooks(
                    &dev.gpu,
                    &project,
                    media_files,
                    from..to,
                    &out_path,
                    &options,
                    alpha_mode,
                    &hooks,
                    &cancel,
                    |p| {
                        if let Ok(mut jobs) = export_jobs().lock()
                            && let Some(job) = jobs.get_mut(&id_for_thread)
                        {
                            job.done_frames = p.done_frames as u32;
                            job.total_frames = p.total_frames as u32;
                            job.fps = p.fps;
                            job.elapsed_ms = p.elapsed_ms as f64;
                            job.eta_ms = p.eta_ms.map(|v| v as f64);
                        }
                    },
                )
            };
            let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
                Ok(res) => res,
                Err(payload) => {
                    let msg = payload
                        .downcast_ref::<&str>()
                        .map(|s| (*s).to_string())
                        .or_else(|| payload.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "export worker panicked".to_string());
                    Err(msg)
                }
            };
            if let Ok(mut jobs) = export_jobs().lock()
                && let Some(job) = jobs.get_mut(&id_for_thread)
            {
                match result {
                    Ok(summary) => {
                        job.status = "done".to_string();
                        job.done_frames = summary.frames as u32;
                        job.elapsed_ms = summary.elapsed_ms as f64;
                        job.eta_ms = Some(0.0);
                        job.summary = Some(ExportSummaryJs {
                            path: summary.path.to_string_lossy().into_owned(),
                            frames: summary.frames as u32,
                            width: summary.size.0,
                            height: summary.size.1,
                            bytes: summary.bytes as f64,
                            audio_samples: summary.audio_samples as f64,
                            elapsed_ms: summary.elapsed_ms as f64,
                            codec: summary.codec.as_str().to_string(),
                            audio_codec: summary.audio_codec.as_str().to_string(),
                            working_format: summary.working_format.as_str().to_string(),
                        });
                    }
                    Err(e) => {
                        job.status = if cancel.load(Ordering::Acquire) {
                            "cancelled".to_string()
                        } else {
                            "error".to_string()
                        };
                        job.error = Some(e);
                    }
                }
            }
        })
        .map_err(|e| reason(format!("spawn export thread: {e}")))?;

    Ok(job_id)
}

#[napi]
pub fn export_progress(job_id: String) -> ExportProgressJs {
    let Ok(jobs) = export_jobs().lock() else {
        return ExportProgressJs {
            job_id,
            status: "error".to_string(),
            done_frames: 0,
            total_frames: 0,
            progress: 0.0,
            fps: 0.0,
            elapsed_ms: 0.0,
            eta_ms: None,
            error: Some("export jobs lock poisoned".to_string()),
            summary: None,
        };
    };
    match jobs.get(&job_id) {
        Some(j) => {
            let progress = if j.total_frames > 0 {
                (f64::from(j.done_frames) / f64::from(j.total_frames)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            ExportProgressJs {
                job_id,
                status: j.status.clone(),
                done_frames: j.done_frames,
                total_frames: j.total_frames,
                progress,
                fps: j.fps,
                elapsed_ms: j.elapsed_ms,
                eta_ms: j.eta_ms,
                error: j.error.clone(),
                summary: j.summary.clone(),
            }
        }
        None => ExportProgressJs {
            job_id,
            status: "missing".to_string(),
            done_frames: 0,
            total_frames: 0,
            progress: 0.0,
            fps: 0.0,
            elapsed_ms: 0.0,
            eta_ms: None,
            error: Some("export job not found".to_string()),
            summary: None,
        },
    }
}

#[napi]
pub fn cancel_export(job_id: String) -> bool {
    if let Ok(jobs) = export_jobs().lock()
        && let Some(job) = jobs.get(&job_id)
    {
        job.cancel.store(true, Ordering::Release);
        true
    } else {
        false
    }
}

#[napi(object)]
pub struct SmoothingParamJs {
    pub name: String,
    pub description: String,
    pub default_number: Option<f64>,
    pub default_bool: Option<bool>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub unit: Option<String>,
}

#[napi(object)]
pub struct SmoothingMethodJs {
    pub name: String,
    pub params: Vec<SmoothingParamJs>,
}

#[napi(object)]
pub struct StabilizationProbeJs {
    pub status: String,
    pub error: Option<String>,
    pub lens_name: Option<String>,
    pub lens_profile_json: Option<String>,
    pub frame_count: i64,
    pub input_width: u32,
    pub input_height: u32,
    pub fps: f64,
}

#[napi]
pub fn stabilization_methods() -> Result<Vec<SmoothingMethodJs>> {
    let inspector = extension_registry()
        .read()
        .ok()
        .and_then(|reg| reg.stabilization_inspector.clone());
    let Some(inspector) = inspector else {
        return Ok(Vec::new());
    };
    let methods = inspector.smoothing_methods().map_err(reason)?;
    Ok(methods
        .into_iter()
        .map(|m| SmoothingMethodJs {
            name: m.name,
            params: m
                .params
                .into_iter()
                .map(|p| SmoothingParamJs {
                    name: p.name,
                    description: p.description,
                    default_number: p.default_number,
                    default_bool: p.default_bool,
                    min: p.min,
                    max: p.max,
                    unit: p.unit,
                })
                .collect(),
        })
        .collect())
}

#[napi]
pub fn probe_stabilization(path: String) -> Result<StabilizationProbeJs> {
    let inspector = extension_registry()
        .read()
        .ok()
        .and_then(|reg| reg.stabilization_inspector.clone());
    let Some(inspector) = inspector else {
        return Ok(StabilizationProbeJs {
            status: "unsupported".to_string(),
            error: Some("Stabilization is not loaded in this build".to_string()),
            lens_name: None,
            lens_profile_json: None,
            frame_count: 0,
            input_width: 0,
            input_height: 0,
            fps: 0.0,
        });
    };
    let info = inspector.probe_clip(Path::new(&path)).map_err(reason)?;
    Ok(StabilizationProbeJs {
        status: info.status,
        error: info.error,
        lens_name: info.lens_name,
        lens_profile_json: info.lens_profile_json,
        frame_count: info.frame_count,
        input_width: info.input_width,
        input_height: info.input_height,
        fps: info.fps,
    })
}

#[napi(object)]
pub struct RenderFrameResultJs {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub layers: u32,
}

#[napi]
pub fn render_project_frame(
    project_json: String,
    frame: u32,
    out_path: String,
    media: Option<HashMap<String, String>>,
) -> Result<RenderFrameResultJs> {
    use editor_core::lottie::LottieTiming;
    use editor_core::project::Content;
    use editor_engine::kits::{Effects, Texts, Transitions};
    use editor_engine::lottie::LottieKit;
    use editor_engine::scene::{FrameDrawer, VideoKit, place};
    use editor_engine::video::Videos;
    use editor_gpu::compositing::pin::PinWarper;
    use editor_gpu::compositing::{Compositor, Picture};
    use editor_gpu::interop::Importer;

    let project = RenderProject::parse(&project_json).map_err(|e| reason(e.0))?;
    let mut merged = project.media.clone();
    if let Some(m) = media {
        merged.extend(m);
    }
    let mut resolved_media = files_of(Some(merged));

    let dev = EngineDevice::new().map_err(reason)?;
    let gpu = &dev.gpu;
    let importer = Importer::new(gpu).map_err(reason)?;

    let mut videos_used = HashMap::new();
    let mut pictures = HashMap::new();
    let mut lottie_files = HashMap::new();
    let layers_iter = project.layers().iter().chain(
        project
            .compositions
            .values()
            .flat_map(|c| c.timeline.layers()),
    );
    for layer in layers_iter {
        match &layer.content {
            Content::Video { media_id, .. } => {
                let file = resolved_media
                    .get(media_id)
                    .ok_or_else(|| reason(format!("the media `{media_id}` has no file path")))?;
                videos_used.insert(media_id.clone(), file.clone());
            }
            Content::Image { media_id } => {
                if !pictures.contains_key(media_id) {
                    let file = resolved_media.get(media_id).ok_or_else(|| {
                        reason(format!("the media `{media_id}` has no file path"))
                    })?;
                    let (rgba, size) = editor_media::picture::read_png(file).map_err(reason)?;
                    pictures.insert(
                        media_id.clone(),
                        (Picture::upload(&gpu.device, &gpu.queue, &rgba, size), size),
                    );
                }
            }
            Content::Lottie { media_id, .. } => {
                let file = resolved_media
                    .get(media_id)
                    .ok_or_else(|| reason(format!("the media `{media_id}` has no file path")))?;
                lottie_files.insert(media_id.clone(), file.clone());
            }
            _ => continue,
        }
    }

    // Match working texture format to the adapter's capabilities (`Rgba16Float` when
    // `FLOAT32_FILTERABLE` is unavailable) and widen to f32 only at CPU readback.
    let working = editor_engine::kits::working_format_for(&gpu.device, project.working_format);
    let videos =
        Videos::new(&gpu.device, &gpu.queue, &importer, videos_used).with_working_format(working);
    let color =
        editor_engine::color_kit::kit_for(&gpu.device, &project, &videos).map_err(reason)?;
    editor_engine::color_kit::insert_color_config_path(&project, &mut resolved_media);
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
    let frame_from_path = |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &Path, t: f64| {
        videos.frame_from_path(e, l, k, p, t)
    };
    let orig_path = |m: &str| videos.original_path(m);
    let stage_provider = registered_stage_provider();
    let format = editor_engine::export::rgba_canvas_format(&gpu.device, working);
    let retime = editor_engine::retime::RetimePasses::new(working);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: Some(&frame_from_path),
        original_path: Some(&orig_path),
        resolved_path: None,
        stages: stage_provider.as_deref(),
        queue: Some(&gpu.queue),
        retime: Some(&retime),
    };
    let picture_of = |id: &str| pictures.get(id).map(|(p, s)| (p, *s));
    let compositor = Compositor::new(&gpu.device, format, working);
    let pool = compositor.pool().clone();
    let effects = Effects::with_pool_and_color_spaces(
        &gpu.device,
        format,
        working,
        pool.clone(),
        registered_color_spaces(),
    )
    .map_err(reason)?;
    let effect_plan = |fx: &[editor_core::effects::Effect], w: f64, h: f64, t: f64| {
        editor_engine::kits::plan_effects_for_color(color.as_ref(), fx, w, h, t)
    };
    let effect_kit = effects.kit_with_plan(&effect_plan);
    let texts = Texts::with_font_book(
        &gpu.device,
        format,
        editor_engine::fonts::BundledFontBook::shared().clone(),
    );
    let text_kit = texts.kit(&gpu.queue);
    let lotties = LottieKit::new(lottie_files);
    let lottie_frames =
        |id: &str, timing: &LottieTiming, local: i64, fps: f64, size: (u32, u32)| {
            lotties.frame(&gpu.device, &gpu.queue, id, timing, local, fps, size)
        };
    let transitions =
        Transitions::with_pool(&gpu.device, format, working, pool.clone()).map_err(reason)?;
    let transition_kit = transitions.kit();
    let scene_passes =
        editor_engine::render_graph::PersistentScenePasses::new(format, working, pool.clone());
    let pin = PinWarper::with_pool(&gpu.device, format, pool);
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project: &project,
        pictures: &picture_of,
        place: &place,
        text: Some(&text_kit),
        lottie: Some(&lottie_frames),
        transitions: Some(&transition_kit),
        effects: Some(&effect_kit),
        pin: Some(&pin),
        video: Some(&kit),
        media_paths: Some(&resolved_media),
        node_cache: None,
        color: color.as_ref(),
    };

    let (width, height) = (project.width.max(2), project.height.max(2));
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let (placed, _) = match drawer.layers_with_passes(
        &mut encoder,
        i64::from(frame),
        (project.width, project.height),
        false,
        Default::default(),
        Some(&scene_passes),
    ) {
        Ok(p) => p,
        Err(e) => {
            drop(encoder);
            videos.abandon();
            return Err(reason(format!("frame {frame}: {e}")));
        }
    };
    let resolved = match drawer.resolve(&placed) {
        Ok(r) => r,
        Err(e) => {
            drop(encoder);
            videos.abandon();
            return Err(reason(e));
        }
    };

    let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("mcp render canvas"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    drawer
        .composite_frame(
            &mut encoder,
            &canvas,
            &resolved,
            editor_engine::color_kit::OutputTarget::Sdr,
        )
        .map_err(reason)?;
    let bpp = editor_engine::export::readback_bytes_per_pixel(format);
    let row = (u64::from(width) * u64::from(bpp)).next_multiple_of(256) as u32;
    let size = u64::from(row) * u64::from(height);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("mcp render readback"),
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        canvas.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(height),
            },
        },
        canvas.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    videos.retire(&gpu.queue);

    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(reason)?;
    rx.recv().map_err(reason)?.map_err(reason)?;
    let data = slice.get_mapped_range().map_err(reason)?;
    let rgba_f32 =
        editor_engine::export::decode_rgba_readback_to_f32(format, &data, width, height, row);
    let pixels: Vec<u8> = rgba_f32
        .into_iter()
        .map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8)
        .collect();
    let layer_count = resolved.len() as u32;
    drop(data);
    buffer.unmap();

    let out = PathBuf::from(&out_path);
    editor_media::picture::write_rgba8_png(&out, width, height, &pixels).map_err(reason)?;
    Ok(RenderFrameResultJs {
        path: out_path,
        width,
        height,
        layers: layer_count,
    })
}

#[napi(object)]
pub struct CollectProjectRequestJs {
    pub project_json: String,
    pub destination_dir: String,
    pub mode: String,
    pub handle_frames: Option<u32>,
    pub media_files: Option<HashMap<String, String>>,
    pub extra_sidecars: Option<Vec<String>>,
}

#[napi(object)]
pub struct CollectManifestEntryJs {
    pub id: String,
    pub kind: String,
    pub source_path: String,
    pub relative_path: String,
    pub bytes: f64,
    pub sha256: String,
    pub trimmed: bool,
    pub handle_frames: u32,
    pub trim_start_frame: Option<i64>,
    pub trim_end_frame: Option<i64>,
    pub trim_offset_frames: i64,
}

#[napi(object)]
pub struct CollectProjectSummaryJs {
    pub destination_dir: String,
    pub project_path: String,
    pub manifest_path: String,
    pub mode: String,
    pub handle_frames: u32,
    pub total_bytes: f64,
    pub collected_count: u32,
    pub trimmed_count: u32,
    pub entries: Vec<CollectManifestEntryJs>,
}

#[napi]
pub fn collect_project_files(request: CollectProjectRequestJs) -> Result<CollectProjectSummaryJs> {
    use editor_engine::project_collect::{
        CollectAssetKind, CollectMode, CollectOptions, collect_project_files as run_collect,
    };

    let mode = match request.mode.as_str() {
        "full" => CollectMode::Full,
        "trimmed" => CollectMode::Trimmed,
        other => {
            return Err(reason(format!(
                "unknown collect mode `{other}` (expected `full` or `trimmed`)"
            )));
        }
    };
    let options = CollectOptions {
        destination_dir: PathBuf::from(request.destination_dir),
        mode,
        handle_frames: request.handle_frames.unwrap_or(24),
        extra_sidecars: request
            .extra_sidecars
            .unwrap_or_default()
            .into_iter()
            .map(PathBuf::from)
            .collect(),
    };
    let media_map = files_of(request.media_files);
    let summary = run_collect(&request.project_json, &media_map, &options).map_err(reason)?;
    let kind_str = |k: CollectAssetKind| match k {
        CollectAssetKind::Media => "media",
        CollectAssetKind::Lut => "lut",
        CollectAssetKind::Ocio => "ocio",
        CollectAssetKind::Shadow => "shadow",
        CollectAssetKind::Sidecar => "sidecar",
    };
    Ok(CollectProjectSummaryJs {
        destination_dir: summary.destination_dir,
        project_path: summary.project_path,
        manifest_path: summary.manifest_path,
        mode: match summary.mode {
            CollectMode::Full => "full".to_owned(),
            CollectMode::Trimmed => "trimmed".to_owned(),
        },
        handle_frames: summary.handle_frames,
        total_bytes: summary.total_bytes as f64,
        collected_count: summary.collected_count as u32,
        trimmed_count: summary.trimmed_count as u32,
        entries: summary
            .manifest
            .entries
            .into_iter()
            .map(|e| CollectManifestEntryJs {
                id: e.id,
                kind: kind_str(e.kind).to_owned(),
                source_path: e.source_path,
                relative_path: e.relative_path,
                bytes: e.bytes as f64,
                sha256: e.sha256,
                trimmed: e.trimmed,
                handle_frames: e.handle_frames,
                trim_start_frame: e.trim_start_frame,
                trim_end_frame: e.trim_end_frame,
                trim_offset_frames: e.trim_offset_frames,
            })
            .collect(),
    })
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct ShotColorMatchJs {
    pub slope_r: f64,
    pub slope_g: f64,
    pub slope_b: f64,
    pub offset_r: f64,
    pub offset_g: f64,
    pub offset_b: f64,
    pub power_r: f64,
    pub power_g: f64,
    pub power_b: f64,
    pub saturation: f64,
    pub lift: Vec<f64>,
    pub gamma: Vec<f64>,
    pub gain: Vec<f64>,
    pub source_luma_mean: f64,
    pub reference_luma_mean: f64,
    pub sample_count: u32,
}

#[napi]
pub fn compute_shot_color_match(
    source_rgba: Buffer,
    reference_rgba: Buffer,
) -> Result<ShotColorMatchJs> {
    if source_rgba.len() < 4 || !source_rgba.len().is_multiple_of(4) {
        return Err(Error::from_reason(
            "source_rgba must be a non-empty RGBA8 buffer",
        ));
    }
    if reference_rgba.len() < 4 || !reference_rgba.len().is_multiple_of(4) {
        return Err(Error::from_reason(
            "reference_rgba must be a non-empty RGBA8 buffer",
        ));
    }
    let result = editor_engine::color_match::compute_shot_color_match_rgba8(
        source_rgba.as_ref(),
        reference_rgba.as_ref(),
    );
    Ok(ShotColorMatchJs {
        slope_r: f64::from(result.cdl.slope[0]),
        slope_g: f64::from(result.cdl.slope[1]),
        slope_b: f64::from(result.cdl.slope[2]),
        offset_r: f64::from(result.cdl.offset[0]),
        offset_g: f64::from(result.cdl.offset[1]),
        offset_b: f64::from(result.cdl.offset[2]),
        power_r: f64::from(result.cdl.power[0]),
        power_g: f64::from(result.cdl.power[1]),
        power_b: f64::from(result.cdl.power[2]),
        saturation: f64::from(result.cdl.saturation),
        lift: result.lift.into_iter().map(f64::from).collect(),
        gamma: result.gamma.into_iter().map(f64::from).collect(),
        gain: result.gain.into_iter().map(f64::from).collect(),
        source_luma_mean: f64::from(result.source_luma_mean),
        reference_luma_mean: f64::from(result.reference_luma_mean),
        sample_count: result.sample_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridge_ops::readback_row_and_size;

    #[test]
    fn readback_row_and_size_does_not_overflow_at_16k() {
        let (row, size) = readback_row_and_size(16_384, 16_384);
        assert_eq!(row, 262_144);
        assert_eq!(size, 4_294_967_296u64);
    }

    #[test]
    fn remove_proxy_job_if_matches_only_removes_owning_generation() {
        let cancel_old = Arc::new(AtomicBool::new(false));
        let cancel_new = Arc::new(AtomicBool::new(false));
        let key = format!("test-media-{}", std::process::id());
        {
            let mut jobs = proxy_jobs().lock().unwrap();
            jobs.insert(
                key.clone(),
                ProxyJobState {
                    cancel: cancel_new.clone(),
                    progress: 0.5,
                },
            );
        }
        remove_proxy_job_if_matches(&key, &cancel_old);
        assert!(proxy_jobs().lock().unwrap().contains_key(&key));

        remove_proxy_job_if_matches(&key, &cancel_new);
        assert!(!proxy_jobs().lock().unwrap().contains_key(&key));
    }

    #[test]
    fn engine_session_runs_headless_commands_undo_save_and_recovery_without_viewport() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("editor-bridge-session-{nanos}"));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let project_path = dir.join("project.json");
        let journal_path = dir.join("session.journal.ndjson");
        let initial = r##"{
  "schemaVersion": "2.1",
  "id": "headless-proj",
  "name": "Headless Test",
  "description": "No viewport open",
  "metadata": { "width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000" },
  "timeline": {
    "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "height": 72, "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }],
    "items": [],
    "transitions": [],
    "keyframes": [],
    "compositions": []
  }
}"##;
        std::fs::write(&project_path, initial).expect("write initial");

        let session = EngineSession::new();
        let rev1 = session
            .open_with_journal(
                initial.to_owned(),
                journal_path.to_string_lossy().into_owned(),
                None,
            )
            .expect("open_with_journal");
        assert_eq!(rev1, 1);

        let delta_raw = session
            .apply_command(
                r#"{"op":"setProjectMetadata","width":1920}"#.to_owned(),
                Some(1),
                None,
            )
            .expect("apply");
        let delta: serde_json::Value = serde_json::from_str(&delta_raw).expect("delta json");
        assert_eq!(delta["revision"], 2);
        assert_eq!(session.revision(), 2);

        session.undo(None).expect("undo");
        assert_eq!(session.revision(), 3);
        session.redo(None).expect("redo");
        assert_eq!(session.revision(), 4);

        let saved_rev = session
            .save_project(project_path.to_string_lossy().into_owned(), None, None)
            .expect("save");
        assert_eq!(saved_rev, 4);
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&project_path).expect("read"))
                .expect("saved json");
        assert_eq!(saved["id"], "headless-proj");
        assert_eq!(saved["description"], "No viewport open");
        assert_eq!(saved["revision"], 4);
        assert_eq!(saved["metadata"]["width"], 1920);
        session.close();
        assert_eq!(session.revision(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
