use crate::bridge_ops::{
    ViewportAttachment, ViewportKey, ViewportStreamRegistry, apply_command_json,
    discard_journal_file, fps_to_rate, merge_media_paths, redo_to_json, undo_to_json,
    validate_viewport_dimensions,
};
use crate::media_tasks::{AudioTelemetryJs, LoudnessJs, StripTelemetryJs, finite};
use crate::session::EngineSession;
use crate::{
    EngineDevice, EngineFrame, PlaybackInfo, RamCacheRangeJs, RamCacheStatusJs, ScopeFrame,
    ViewportInfoJs, files_of, reason, registered_color_spaces, registered_stabilization_inspector,
    registered_stage_provider,
};
use editor_core::preview::viewport_preview_render_size;
use editor_core::project::{CameraViewPreset, CustomCameraOrbit, Project};
use editor_core::session::Session;
use editor_core::time::Rate;
use editor_engine::api::EngineApi;
use editor_engine::disk_cache::{DEFAULT_DISK_CACHE_QUOTA_BYTES, DiskCacheConfig};
use editor_engine::playback::{ClipSetup, Delivered, Playback, ProjectSetup, ScopeDelivered};
use editor_engine::ram_cache::RamPreviewState;
use editor_engine::render_graph::Scene3dViewOptions;
use editor_engine::render_graph::multicam::MulticamGridLayout;
use editor_engine::schedule::{Request, Span};
use editor_engine::viewer::MediaViewerSpec;
use editor_gpu::color::ColorSpaceRegistry;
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
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

type FrameCallback = ThreadsafeFunction<EngineFrame, (), EngineFrame, Status, false>;
type ScopeCallback = ThreadsafeFunction<ScopeFrame, (), ScopeFrame, Status, false>;

type Sink = Arc<Mutex<Option<(FrameCallback, Instant)>>>;
type ScopeSink = Arc<Mutex<Option<ScopeCallback>>>;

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
    document_generation: Mutex<u64>,
    viewports: Mutex<ViewportSlotStore>,
    sink: Sink,
    scope_sink: ScopeSink,
    errors: Arc<AtomicUsize>,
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

fn render_disk_cache(cache_dir: Option<&str>) -> Option<DiskCacheConfig> {
    let dir = cache_dir.map(str::trim).filter(|s| !s.is_empty())?;
    Some(DiskCacheConfig::with_dir(
        PathBuf::from(dir).join("render-cache"),
        DEFAULT_DISK_CACHE_QUOTA_BYTES,
    ))
}

fn prepare_media_for_setup(
    project: &Project,
    extra_media: Option<HashMap<String, String>>,
    output_size: Option<(u32, u32)>,
) -> (HashMap<String, PathBuf>, HashMap<String, PictureEntry>) {
    let merged = merge_media_paths(project, extra_media);
    let svg_targets = editor_engine::svg_targets::project_svg_target_sizes(project, output_size);
    let mut files = HashMap::new();
    let mut pictures: HashMap<String, PictureEntry> = HashMap::new();
    for (id, file) in merged {
        if editor_media::picture::is_picture(&file) {
            if let Ok(decoded) =
                editor_engine::svg_targets::read_project_picture(&svg_targets, &id, &file)
            {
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
    let (projected, session_media) = {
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
        let session_media: HashMap<String, String> = api
            .media_files()
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string_lossy().into_owned()))
            .collect();
        (projected, session_media)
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
    let (files, pictures) = prepare_media_for_setup(&projected, Some(combined_media), size);
    let setup = ProjectSetup {
        project: projected,
        files,
        pictures,
        size,
        stage_provider: registered_stage_provider(),
        disk_cache: render_disk_cache(opts.cache_dir.as_deref()),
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
    let (files, pictures) = prepare_media_for_setup(&project, Some(merged), size);
    let setup = ProjectSetup {
        project,
        files,
        pictures,
        size,
        stage_provider: registered_stage_provider(),
        disk_cache: render_disk_cache(description.cache_dir.as_deref()),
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
            project_width: Some(spec.size.0),
            project_height: Some(spec.size.1),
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
        if let Some(handle) = playback.ram_cache_handle() {
            crate::export_jobs::register_active_ram_cache(handle);
        }
        Ok(Self {
            info,
            device: Some(device),
            playback: Some(playback),
            api: Mutex::new(None),
            preview_doc: Mutex::new(None),
            document_generation: Mutex::new(0),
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
            project_width: Some(setup.project.width),
            project_height: Some(setup.project.height),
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
        if let Some(handle) = playback.ram_cache_handle() {
            crate::export_jobs::register_active_ram_cache(handle);
        }
        Ok(Self {
            info,
            device: Some(device),
            playback: Some(playback),
            api: Mutex::new(initial_api),
            preview_doc: Mutex::new(None),
            document_generation: Mutex::new(0),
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
            project_width: None,
            project_height: None,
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
            document_generation: Mutex::new(0),
            viewports: Mutex::new(viewport_store),
            sink,
            scope_sink,
            errors,
        })
    }

    pub(crate) fn clear_preview_doc(&self) {
        if let Ok(mut guard) = self.preview_doc.lock() {
            *guard = None;
        }
    }

    fn close_playback_resources(&mut self) {
        let _ = self.sink.lock().map(|mut g| g.take());
        let _ = self.scope_sink.lock().map(|mut g| g.take());
        let _ = self.viewports.lock().map(|mut g| g.clear());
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

    /// Draws the paused frame again, from the project it has now.
    pub(crate) fn redraw(&self) -> Result<()> {
        self.live()?.redraw().map_err(reason)
    }

    pub(crate) fn push_document(
        &self,
        project: Project,
        files: HashMap<String, PathBuf>,
    ) -> Result<u64> {
        let playback = self.live()?;
        let mut generation = self
            .document_generation
            .lock()
            .map_err(|_| Error::from_reason("document generation lock poisoned"))?;
        let next = generation.saturating_add(1);
        playback.update(next, project, files).map_err(reason)?;
        *generation = next;
        Ok(next)
    }

    fn sync_playback_from_api(
        &self,
        api: &EngineApi,
        extra_media: Option<HashMap<String, String>>,
    ) -> Result<()> {
        if self.playback.is_some() {
            let parsed = api.project().clone();
            let files = merge_media_paths(&parsed, extra_media);
            self.push_document(parsed, files)?;
        }
        Ok(())
    }

    fn lock_journal(&self, path: &str, flush: bool) -> Result<MutexGuard<'_, Option<EngineApi>>> {
        let mut guard = self.api.lock().map_err(|_| reason("lock poisoned"))?;
        if let Some(prev) = guard.as_mut() {
            prev.close_journal_handle_for(Path::new(path), flush);
        }
        Ok(guard)
    }

    fn open_journal(
        &self,
        proj: Option<&str>,
        path: &str,
        media: Option<HashMap<String, String>>,
    ) -> Result<u32> {
        let mut guard = self.lock_journal(path, true)?;
        let mut api = match proj {
            Some(json) => EngineApi::open_with_journal(json, path, files_of(media.clone())),
            None => EngineApi::recover_from_journal(path, files_of(media.clone())),
        }
        .map_err(reason)?
        .with_color_spaces(registered_color_spaces())
        .with_stage_provider(registered_stage_provider())
        .with_stabilization_inspector(registered_stabilization_inspector());
        api.extend_media_files(merge_media_paths(api.project(), media.clone()));
        self.clear_preview_doc();
        self.sync_playback_from_api(&api, media)?;
        let rev = api.revision() as u32;
        *guard = Some(api);
        Ok(rev)
    }

    fn request(&self, mut request: Request, number: Option<u32>) -> Result<u32> {
        self.connected()?;
        let playback = self.live()?;
        crate::bridge_ops::clamp_playback_request(&mut request, playback.frames());
        match number {
            Some(n) => playback.request_numbered(request, n as u64).map(|_| n),
            None => playback.request(request).map(|n| n as u32),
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
    /// request ends it; it ends by itself at frame 0.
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

    /// Updates the live 3D viewport camera preset, custom orbit, and wireframe overlay options.
    /// Passing `null`/omitted/empty resets to `Scene3dViewOptions::default()` (`activeCamera`).
    #[napi]
    pub fn set_camera_view(&self, options_json: Option<String>) -> Result<()> {
        let options = parse_camera_view_options(options_json.as_deref()).map_err(reason)?;
        self.live()?.set_camera_view(options).map_err(reason)
    }

    /// Enables or disables live GPU multicam grid compositing (`"2x2"` / `"3x3"`).
    /// Passing `null`/omitted/empty (or `{ enabled: false }` / `{ layout: null }`) disables multicam view.
    #[napi]
    pub fn set_multicam_view(&self, spec_json: Option<String>) -> Result<()> {
        let layout = parse_multicam_view_layout(spec_json.as_deref()).map_err(reason)?;
        self.live()?.set_multicam_view(layout).map_err(reason)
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
    pub fn stop_for_close(&mut self) {
        if let Some(p) = &mut self.playback {
            p.stop();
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
        self.show_session(session, None, composition_id.as_deref(), media)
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
        let files = merge_media_paths(&next, media);
        self.push_document(next.clone(), files)?;
        state.project = next;
        state.revision = target_rev;
        Ok(())
    }

    /// Ends a preview: the session's project again, drawn at once when paused.
    #[napi]
    pub fn clear_preview_patch(
        &self,
        session: &EngineSession,
        composition_id: Option<String>,
        media: Option<HashMap<String, String>>,
    ) -> Result<()> {
        self.show_session(session, None, composition_id.as_deref(), media)?;
        self.redraw()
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
        self.push_document(parsed.clone(), files)?;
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
        let files = merge_media_paths(&next, media);
        self.push_document(next.clone(), files)?;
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
        self.open_journal(Some(&project_json), &journal_path, media)
    }

    #[napi]
    pub fn recover_journal(
        &self,
        journal_path: String,
        media: Option<HashMap<String, String>>,
    ) -> Result<u32> {
        self.open_journal(None, &journal_path, media)
    }

    #[napi]
    pub fn discard_journal(&self, journal_path: String) -> Result<bool> {
        let _guard = self.lock_journal(&journal_path, false)?;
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
        self.info.clone()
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

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CustomCameraOrbitDto {
    #[serde(default)]
    yaw_deg: Option<f64>,
    #[serde(default)]
    pitch_deg: Option<f64>,
    #[serde(default)]
    distance: Option<f64>,
    #[serde(default)]
    target: Option<[f64; 3]>,
    #[serde(default)]
    pan_x: Option<f64>,
    #[serde(default)]
    pan_y: Option<f64>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CameraViewOptionsDto {
    #[serde(default, alias = "preset", alias = "view_preset")]
    view_preset: Option<String>,
    #[serde(default, alias = "orbit", alias = "custom_orbit")]
    custom_orbit: Option<CustomCameraOrbitDto>,
    #[serde(default, alias = "wireframe", alias = "show_camera_wireframe")]
    show_camera_wireframe: Option<bool>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct MulticamViewSpecDto {
    #[serde(default)]
    layout: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
}

fn check_finite_f64(value: f64, field: &str) -> std::result::Result<f64, String> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(format!("non-finite camera view field `{field}`"))
    }
}

fn parse_camera_view_options(
    options_json: Option<&str>,
) -> std::result::Result<Scene3dViewOptions, String> {
    let Some(raw) = options_json.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(Scene3dViewOptions::default());
    };
    if raw == "null" {
        return Ok(Scene3dViewOptions::default());
    }
    let dto: CameraViewOptionsDto =
        serde_json::from_str(raw).map_err(|e| format!("invalid camera view JSON: {e}"))?;
    camera_view_options(dto)
}

pub(crate) fn camera_view_options(
    dto: CameraViewOptionsDto,
) -> std::result::Result<Scene3dViewOptions, String> {
    let view_preset = match dto.view_preset.as_deref() {
        Some(raw_preset) if !raw_preset.trim().is_empty() => {
            CameraViewPreset::from_str_id(raw_preset.trim())
                .ok_or_else(|| format!("unknown 3D camera view preset `{raw_preset}`"))?
        }
        _ => CameraViewPreset::ActiveCamera,
    };
    let custom_orbit = match dto.custom_orbit {
        Some(orbit) => {
            let defaults = CustomCameraOrbit::default();
            let yaw_deg = check_finite_f64(orbit.yaw_deg.unwrap_or(defaults.yaw_deg), "yawDeg")?;
            let pitch_deg =
                check_finite_f64(orbit.pitch_deg.unwrap_or(defaults.pitch_deg), "pitchDeg")?;
            let distance =
                check_finite_f64(orbit.distance.unwrap_or(defaults.distance), "distance")?;
            if distance <= 0.0 {
                return Err("camera orbit `distance` must be positive".into());
            }
            let target = if let Some([x, y, z]) = orbit.target {
                [
                    check_finite_f64(x, "target[0]")?,
                    check_finite_f64(y, "target[1]")?,
                    check_finite_f64(z, "target[2]")?,
                ]
            } else {
                [
                    check_finite_f64(orbit.pan_x.unwrap_or(defaults.target[0]), "panX")?,
                    check_finite_f64(orbit.pan_y.unwrap_or(defaults.target[1]), "panY")?,
                    defaults.target[2],
                ]
            };
            Some(CustomCameraOrbit {
                yaw_deg,
                pitch_deg,
                distance,
                target,
            })
        }
        None => None,
    };
    Ok(Scene3dViewOptions {
        view_preset,
        custom_orbit,
        show_camera_wireframe: dto.show_camera_wireframe.unwrap_or(false),
    })
}

fn parse_multicam_view_layout(
    spec_json: Option<&str>,
) -> std::result::Result<Option<MulticamGridLayout>, String> {
    let Some(raw) = spec_json.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if raw == "null" {
        return Ok(None);
    }
    if let Some(layout) = MulticamGridLayout::parse(raw) {
        return Ok(Some(layout));
    }
    let val: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("invalid multicam view JSON: {e}"))?;
    match val {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(s) => {
            if s.trim().is_empty() {
                return Ok(None);
            }
            MulticamGridLayout::parse(&s)
                .map(Some)
                .ok_or_else(|| format!("unknown multicam grid layout `{s}`"))
        }
        serde_json::Value::Object(_) => {
            let dto: MulticamViewSpecDto = serde_json::from_value(val)
                .map_err(|e| format!("invalid multicam view object: {e}"))?;
            if dto.enabled == Some(false) {
                return Ok(None);
            }
            match dto.layout.as_deref().map(str::trim) {
                None | Some("") => Ok(None),
                Some(raw_layout) => MulticamGridLayout::parse(raw_layout)
                    .map(Some)
                    .ok_or_else(|| format!("unknown multicam grid layout `{raw_layout}`")),
            }
        }
        _ => Err("multicam view spec must be null, a layout string, or an object".into()),
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;

    #[test]
    fn parse_camera_view_options_handles_defaults_canonical_and_aliases() {
        let def = parse_camera_view_options(None).expect("none");
        assert_eq!(def.view_preset, CameraViewPreset::ActiveCamera);
        assert!(def.custom_orbit.is_none());
        assert!(!def.show_camera_wireframe);

        let null_reset = parse_camera_view_options(Some("null")).expect("null");
        assert_eq!(null_reset.view_preset, CameraViewPreset::ActiveCamera);

        let canonical = parse_camera_view_options(Some(
            r#"{"viewPreset":"customView1","customOrbit":{"yawDeg":45,"pitchDeg":-15,"distance":1200,"target":[10,20,30]},"showCameraWireframe":true}"#,
        ))
        .expect("canonical");
        assert_eq!(canonical.view_preset, CameraViewPreset::CustomView1);
        assert_eq!(
            canonical.custom_orbit,
            Some(CustomCameraOrbit {
                yaw_deg: 45.0,
                pitch_deg: -15.0,
                distance: 1200.0,
                target: [10.0, 20.0, 30.0],
            })
        );
        assert!(canonical.show_camera_wireframe);

        let aliased = parse_camera_view_options(Some(
            r#"{"preset":"top","orbit":{"yawDeg":12,"pitchDeg":5,"distance":900,"panX":4,"panY":-6},"wireframe":true}"#,
        ))
        .expect("aliased");
        assert_eq!(aliased.view_preset, CameraViewPreset::Top);
        assert_eq!(
            aliased.custom_orbit,
            Some(CustomCameraOrbit {
                yaw_deg: 12.0,
                pitch_deg: 5.0,
                distance: 900.0,
                target: [4.0, -6.0, 0.0],
            })
        );
        assert!(aliased.show_camera_wireframe);

        assert!(parse_camera_view_options(Some(r#"{"viewPreset":"invalidView"}"#)).is_err());
        assert!(parse_camera_view_options(Some(r#"{"customOrbit":{"distance":0}}"#)).is_err());
    }

    #[test]
    fn parse_multicam_view_layout_handles_null_strings_and_objects() {
        assert_eq!(parse_multicam_view_layout(None).expect("none"), None);
        assert_eq!(
            parse_multicam_view_layout(Some("null")).expect("null"),
            None
        );
        assert_eq!(
            parse_multicam_view_layout(Some("2x2")).expect("raw 2x2"),
            Some(MulticamGridLayout::Grid2x2)
        );
        assert_eq!(
            parse_multicam_view_layout(Some(r#""3x3""#)).expect("json 3x3"),
            Some(MulticamGridLayout::Grid3x3)
        );
        assert_eq!(
            parse_multicam_view_layout(Some(r#"{"layout":"2x2"}"#)).expect("obj 2x2"),
            Some(MulticamGridLayout::Grid2x2)
        );
        assert_eq!(
            parse_multicam_view_layout(Some(r#"{"layout":"3x3","enabled":false}"#))
                .expect("disabled"),
            None
        );
        assert_eq!(
            parse_multicam_view_layout(Some(r#"{"layout":null}"#)).expect("null layout"),
            None
        );
        assert!(parse_multicam_view_layout(Some(r#"{"layout":"4x4"}"#)).is_err());
    }

    #[test]
    fn preview_patch_and_session_sync_use_monotonic_document_generations() {
        let project_json = serde_json::json!({
            "schemaVersion": "2.1",
            "revision": 15,
            "metadata": { "width": 64, "height": 64, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "t1", "name": "V1", "order": 0, "height": 48, "visible": true, "muted": false, "solo": false, "locked": false }],
                "items": [{
                    "id": "s1",
                    "type": "shape",
                    "trackId": "t1",
                    "from": 0,
                    "durationInFrames": 30,
                    "shapeType": "rectangle",
                    "fillColor": "#ff0000",
                    "transform": { "x": 0, "y": 0, "width": 32, "height": 32, "rotation": 0, "opacity": 1 }
                }],
                "transitions": [],
                "keyframes": []
            },
            "media": {}
        })
        .to_string();

        let session = EngineSession::new();
        let opened_rev = session.open(project_json, None).expect("open session");
        assert_eq!(opened_rev, 15);

        let mut playback = open_viewport_for_session(
            &session,
            ViewportOpenOptions {
                ring: 2,
                player_width: Some(64.0),
                player_height: Some(64.0),
                device_pixel_ratio: Some(1.0),
                quality: Some(1.0),
                cache_dir: None,
                composition_id: None,
                media: None,
                hdr: Some(false),
            },
        )
        .expect("open viewport");

        let current_gen = |pb: &EnginePlayback| *pb.document_generation.lock().expect("gen lock");
        assert_eq!(current_gen(&playback), 0);

        playback
            .sync_from_session(&session, None, None)
            .expect("initial sync");
        let mut seen = vec![current_gen(&playback)];

        for patch_rev in 1..=3u32 {
            let patch = serde_json::json!({
                "ops": [{
                    "op": "upsert",
                    "in": "items",
                    "value": {
                        "id": "s1",
                        "type": "shape",
                        "trackId": "t1",
                        "from": 0,
                        "durationInFrames": 30,
                        "shapeType": "rectangle",
                        "fillColor": "#ff0000",
                        "transform": { "x": patch_rev * 10, "y": 0, "width": 32, "height": 32, "rotation": 0, "opacity": 1 }
                    }
                }]
            })
            .to_string();
            playback
                .apply_preview_patch(Some(&session), patch, patch_rev, None, None)
                .expect("preview patch during short drag");
            seen.push(current_gen(&playback));
        }

        playback
            .clear_preview_patch(&session, None, None)
            .expect("clear after short drag");
        seen.push(current_gen(&playback));

        for patch_rev in 1..=20u32 {
            let patch = serde_json::json!({
                "ops": [{
                    "op": "upsert",
                    "in": "items",
                    "value": {
                        "id": "s1",
                        "type": "shape",
                        "trackId": "t1",
                        "from": 0,
                        "durationInFrames": 30,
                        "shapeType": "rectangle",
                        "fillColor": "#00ff00",
                        "transform": { "x": patch_rev, "y": 0, "width": 32, "height": 32, "rotation": 0, "opacity": 1 }
                    }
                }]
            })
            .to_string();
            playback
                .apply_preview_patch(Some(&session), patch, patch_rev, None, None)
                .expect("preview patch exceeding session revision");
            seen.push(current_gen(&playback));
        }

        playback
            .clear_preview_patch(&session, None, None)
            .expect("clear after long drag");
        seen.push(current_gen(&playback));

        assert!(
            seen.windows(2).all(|w| w[1] > w[0]),
            "document generations must strictly increase across session sync and preview patch clears: {seen:?}"
        );
        assert_eq!(seen.len(), 26);

        playback.close();
    }

    #[test]
    fn render_disk_cache_resolves_subdirectory_and_rejects_blank() {
        assert!(render_disk_cache(None).is_none() && render_disk_cache(Some("  ")).is_none());
        let cfg = render_disk_cache(Some("/tmp/ve-cache")).expect("config");
        assert_eq!(cfg.dir, PathBuf::from("/tmp/ve-cache").join("render-cache"));
        assert_eq!(cfg.max_bytes, DEFAULT_DISK_CACHE_QUOTA_BYTES);
    }
}
