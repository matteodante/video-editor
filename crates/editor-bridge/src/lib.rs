//! The engine's Node API (plan 5.4's `HostBridge` reaches it through the shell): a playback (`editor_engine::playback`)
//! as a JavaScript object, [`EnginePlayback`], whose frames are IOSurface handles Electron's `sharedTexture` imports. A
//! clip's playback is opened by the addon that composes the engine (the product's, which adds the stabilization warp;
//! `v2/droneclean/addon`) with [`EnginePlayback::open`]; a 0.1.11 project's by JavaScript itself, [`open_project`]
//! (M2: the engine's scene, at the preview's size).
//!
//! Every request answers its number, and every frame carries the number of the request that made it: the shell drops
//! (and releases) a frame of an older request still on its way, such as a play frame arriving after a seek.

use editor_core::document::Document;
use editor_core::preview::viewport_preview_render_size;
use editor_core::project::Project;
use editor_core::time::Rate;
use editor_engine::playback::{ClipSetup, Delivered, Playback, ProjectSetup, ScopeDelivered};
use editor_engine::ram_cache::RamPreviewState;
use editor_engine::scene::ClipStageProvider;
use editor_engine::schedule::{Request, Span};
use editor_gpu::color::{ColorSpaceRegistry, InputColorSpace};
use editor_gpu::device::Gpu;
use editor_gpu::scopes::{SCOPE_HEIGHT, SCOPE_WIDTH, ScopeConfig, ScopeMode};
use editor_gpu::viewport::{SharedFrame, SharedTexturePresenter, SurfaceTable as GpuSurfaceTable};
use napi::Status;
use napi::bindgen_prelude::*;
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi_derive::napi;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Instant;

/// Core metadata returned by an optional vertical stabilization inspector.
#[derive(Clone, Debug)]
pub struct SmoothingParamInfo {
    pub name: String,
    pub description: String,
    pub default_number: Option<f64>,
    pub default_bool: Option<bool>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub unit: Option<String>,
}

#[derive(Clone, Debug)]
pub struct SmoothingMethodInfo {
    pub name: String,
    pub params: Vec<SmoothingParamInfo>,
}

#[derive(Clone, Debug)]
pub struct StabilizationProbeInfo {
    pub status: String,
    pub error: Option<String>,
    pub lens_name: Option<String>,
    pub lens_profile_json: Option<String>,
    pub frame_count: i64,
    pub input_width: u32,
    pub input_height: u32,
    pub fps: f64,
}

/// Optional vertical inspector hook for discovering smoothing methods and probing clip gyro/lens metadata.
pub trait StabilizationInspector: Send + Sync {
    fn smoothing_methods(&self) -> std::result::Result<Vec<SmoothingMethodInfo>, String>;
    fn probe_clip(&self, path: &Path) -> std::result::Result<StabilizationProbeInfo, String>;
}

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

/// Registers an extensible input color space (e.g., DJI D-Log / D-Log M from `droneclean-addon`).
pub fn register_color_space(space: Arc<dyn InputColorSpace>) {
    if let Ok(mut reg) = extension_registry().write()
        && !reg.color_spaces.iter().any(|s| s.id() == space.id())
    {
        reg.color_spaces.push(space);
    }
}

/// Registers a pre-color native video clip stage provider (e.g., Gyroflow warp from `droneclean-addon`).
pub fn register_clip_stage_provider(provider: Arc<dyn ClipStageProvider>) {
    if let Ok(mut reg) = extension_registry().write() {
        reg.stage_provider = Some(provider);
    }
}

/// Registers a stabilization metadata/methods inspector (e.g., `droneclean-addon`).
pub fn register_stabilization_inspector(inspector: Arc<dyn StabilizationInspector>) {
    if let Ok(mut reg) = extension_registry().write() {
        reg.stabilization_inspector = Some(inspector);
    }
}

/// Builds a [`ColorSpaceRegistry`] containing built-in spaces plus any vertical-registered transforms.
pub fn registered_color_spaces() -> Arc<ColorSpaceRegistry> {
    let registry = ColorSpaceRegistry::with_defaults();
    if let Ok(reg) = extension_registry().read() {
        for space in &reg.color_spaces {
            registry.register(space.clone());
        }
    }
    Arc::new(registry)
}

/// Returns the registered vertical [`ClipStageProvider`], if any.
pub fn registered_stage_provider() -> Option<Arc<dyn ClipStageProvider>> {
    extension_registry()
        .read()
        .ok()
        .and_then(|reg| reg.stage_provider.clone())
}

/// A frame the GPU has finished, for the viewport.
#[napi(object)]
pub struct EngineFrame {
    /// The output frame's index in the clip.
    pub n: u32,
    /// The document's revision it was drawn at (M3; 0 for a clip).
    pub revision: u32,
    /// The tick of the play it is due at (a play at another rate or looping shows frames out of their own order).
    pub tick: u32,
    /// The number of the request that made it.
    pub request: u32,
    pub slot: u32,
    /// The slot's round: name it with the slot in `release`.
    pub generation: u32,
    /// The `IOSurfaceRef` value in native byte order (`Buffer.from` it for `importSharedTexture`).
    pub handle: Vec<u8>,
    /// When the frame's GPU work finished, in milliseconds since the clip was connected.
    pub ready_ms: f64,
    /// True when served directly from the native RAM Preview cache.
    pub from_cache: bool,
}

/// One contiguous cached `[start, end)` frame interval in the RAM Preview cache.
#[napi(object)]
pub struct RamCacheRangeJs {
    pub start: u32,
    pub end: u32,
}

/// Snapshot of the native RAM Preview cache and background render state.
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

/// What the playback shows, for the viewport.
#[napi(object)]
pub struct PlaybackInfo {
    pub frames: u32,
    pub width: u32,
    pub height: u32,
    /// The project's frame rate as a fraction (60000 / 1001).
    pub rate_num: u32,
    pub rate_den: u32,
    /// The ring's depth: frames made ahead of the clock.
    pub ring: u32,
    /// `importSharedTexture`'s `pixelFormat`.
    pub pixel_format: String,
    pub adapter: String,
    /// Cross-process `IOSurfaceID` per slot (macOS) for isolated `utilityProcess` delivery (D23, Gate A3b).
    pub surface_ids: Vec<u32>,
    /// Cross-process `IOSurfaceID` per scope slot (`1024x512` `Bgra8Unorm`, Wave 7D); empty for clip playback.
    pub scope_surface_ids: Vec<u32>,
}

/// A finished native GPU scope frame for JavaScript.
#[napi(object)]
pub struct ScopeFrame {
    pub mode: String,
    pub slot: u32,
    pub generation: u32,
    pub handle: Vec<u8>,
}

type FrameCallback = ThreadsafeFunction<EngineFrame, (), EngineFrame, Status, false>;
type ScopeCallback = ThreadsafeFunction<ScopeFrame, (), ScopeFrame, Status, false>;

/// Where delivered frames go once connected, and when the connection was made (`ready_ms` counts from it).
type Sink = Arc<Mutex<Option<(FrameCallback, Instant)>>>;
type ScopeSink = Arc<Mutex<Option<ScopeCallback>>>;

/// The engine's GPU device, with a count of the errors it raised (wgpu's uncaptured errors).
pub struct EngineDevice {
    pub gpu: Gpu,
    errors: Arc<AtomicUsize>,
}

impl EngineDevice {
    /// A device of its own (an export, a still frame).
    pub fn new() -> std::result::Result<Self, String> {
        Ok(Self::counting(Gpu::new(false)?))
    }

    /// The device projects' playbacks share (`Gpu::shared`); its uncaptured errors are counted for the playback
    /// opening now.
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

/// The name the clip's addon has always used.
pub type ClipInfo = PlaybackInfo;
/// The name the clip's addon has always used.
pub type EngineClip = EnginePlayback;

/// A playback, a clip's or a project's, for JavaScript (module documentation).
#[napi]
pub struct EnginePlayback {
    info: PlaybackInfo,
    /// The playback's GPU device while open: `close` waits on it for the closed project's last submissions, so their
    /// textures and buffers are given back then, not when JavaScript collects this object.
    device: Option<wgpu::Device>,
    /// The playback while open (`close` drops it: threads joined, decoders closed, textures freed).
    playback: Option<Playback<SharedTexturePresenter>>,
    /// A project's document as the editor pushes it (M3: a snapshot, then patches by revision); `None` for a clip.
    document: Mutex<Option<Document>>,
    sink: Sink,
    scope_sink: ScopeSink,
    errors: Arc<AtomicUsize>,
}

fn reason(e: impl std::fmt::Display) -> Error {
    Error::from_reason(e.to_string())
}

/// A media map from JavaScript as files.
fn files_of(media: Option<HashMap<String, String>>) -> HashMap<String, PathBuf> {
    media
        .unwrap_or_default()
        .into_iter()
        .map(|(id, file)| (id, PathBuf::from(file)))
        .collect()
}

/// What the playback calls with each delivered frame: the frame sent to JavaScript once it is connected.
fn deliver(sink: Sink) -> impl FnMut(Delivered<SharedFrame>) + Send + 'static {
    move |frame: Delivered<SharedFrame>| {
        if let Some((callback, connected)) = sink.lock().unwrap().as_ref() {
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

/// What the playback calls with each delivered scope frame once connected.
fn deliver_scope(sink: ScopeSink) -> impl FnMut(ScopeDelivered<SharedFrame>) + Send + 'static {
    move |scope: ScopeDelivered<SharedFrame>| {
        if let Some(callback) = sink.lock().unwrap().as_ref() {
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

/// What the engine holds open in this process: its playback threads, decoders and frame leases (M2's lifecycle: all
/// zero once every playback is closed).
#[napi(object)]
pub struct EngineCounts {
    pub threads: u32,
    pub decoders: u32,
    pub leases: u32,
}

/// Whether the playback device was lost (a driver reset): only a new process gets a new one (`Gpu::shared_lost`).
#[napi]
pub fn gpu_device_lost() -> bool {
    Gpu::shared_lost()
}

/// The engine's open threads, decoders and leases now.
#[napi]
pub fn engine_counts() -> EngineCounts {
    EngineCounts {
        threads: editor_engine::playback::live_threads() as u32,
        decoders: editor_media::decode::live_decoders() as u32,
        leases: editor_gpu::interop::live_leases() as u32,
    }
}

/// A 0.1.11 project to play (`open_project`).
#[napi(object)]
pub struct ProjectDescription {
    /// The project file's text, as 0.1.11 saves it.
    pub project: String,
    /// Each media's file, by media id.
    pub media: HashMap<String, String>,
    /// The ring's depth: frames made ahead of the clock.
    pub ring: u32,
    /// The preview's player box in CSS pixels and its device pixel ratio: the frames are drawn at the size 0.1.11's
    /// preview takes there (`editor_core::preview`), the project's items scaled; absent, at the project's own size.
    pub player_width: Option<f64>,
    pub player_height: Option<f64>,
    pub device_pixel_ratio: Option<f64>,
    /// Playback resolution scale (1.0 full, 0.5 half, 0.33 third, 0.25 quarter); defaults to 1.0.
    pub quality: Option<f64>,
    /// Optional host-managed cache directory outside project folders.
    pub cache_dir: Option<String>,
}

/// Makes the shared playback device and compiles the project shaders on a thread of their own, then returns at once:
/// the first project opens as fast as the next ones (compiling those shaders is most of an open). A project opened
/// before they are ready waits for them.
#[napi]
pub fn prewarm_playback() {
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

/// Opens a 0.1.11 project's playback (M2): its layers drawn by the engine's scene (M1's video clips, Gate C's layers;
/// what it does not draw yet refused by name, frame by frame, as `failure`). Blocks until the producer is ready.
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
    // Merge embedded project.media native disk paths with explicit host media overrides (explicit wins).
    let mut merged = project.media.clone();
    merged.extend(description.media);
    // Still pictures (.png) are read eagerly when present; missing images fall back to the preview Media Offline slate.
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
    };
    // the stabilizer's analysis starts before the device and the shaders, which it then runs beside
    setup.prewarm_stages();
    let device = EngineDevice::shared().map_err(reason)?;
    EnginePlayback::open_project_with_color_spaces(
        device,
        setup,
        registered_color_spaces(),
        description.ring,
    )
    .map_err(reason)
}

impl EnginePlayback {
    /// Opens `setup`'s project on `device` with a ring of `ring` slots (`Playback::spawn_project`).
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
        )
    }

    /// Opens `setup`'s project with a caller-supplied [`ColorSpaceRegistry`].
    pub fn open_project_with_color_spaces(
        device: EngineDevice,
        setup: ProjectSetup,
        color_spaces: Arc<ColorSpaceRegistry>,
        ring: u32,
    ) -> std::result::Result<Self, String> {
        if ring == 0 {
            return Err("the ring needs at least one slot".into());
        }
        let EngineDevice { gpu, errors } = device;
        let size = setup.render_size();
        let fps = setup.project.fps;
        // the project's rate as the fraction it stands for (59.94 as 60000 / 1001)
        let rate = if (fps * 1001.0 / 1000.0 - (fps * 1001.0 / 1000.0).round()).abs() < 1e-6
            && fps.fract() != 0.0
        {
            ((fps * 1001.0).round() as u32, 1001)
        } else {
            ((fps * 1000.0).round() as u32, 1000)
        };
        let presenter = SharedTexturePresenter::new(
            &gpu.device,
            size,
            wgpu::TextureFormat::Bgra8Unorm,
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
        let info = PlaybackInfo {
            frames,
            width: size.0,
            height: size.1,
            rate_num: rate.0,
            rate_den: rate.1,
            ring,
            pixel_format: presenter.electron_pixel_format().into(),
            adapter: gpu.adapter_name.clone(),
            surface_ids: presenter.surface_ids(),
            scope_surface_ids: scope_presenter.surface_ids(),
        };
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
            document: Mutex::new(None),
            sink,
            scope_sink,
            errors,
        })
    }

    /// Opens `setup`'s clip on `device` with a ring of `ring` slots; `rate` is the project's frame rate. Returns once
    /// the player is ready (`Playback::spawn`).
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
        let info = PlaybackInfo {
            frames: setup.frames as u32,
            width: size.0,
            height: size.1,
            rate_num: rate.num as u32,
            rate_den: rate.den as u32,
            ring,
            pixel_format: presenter.electron_pixel_format().into(),
            adapter: gpu.adapter_name.clone(),
            surface_ids: presenter.surface_ids(),
            scope_surface_ids: Vec::new(),
        };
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
            document: Mutex::new(None),
            sink,
            scope_sink,
            errors,
        })
    }

    /// The playback, unless closed.
    fn live(&self) -> Result<&Playback<SharedTexturePresenter>> {
        self.playback
            .as_ref()
            .ok_or_else(|| Error::from_reason("the playback is closed"))
    }

    fn connected(&self) -> Result<()> {
        if self.sink.lock().unwrap().is_some() {
            Ok(())
        } else {
            Err(Error::from_reason(
                "connect the clip first: frames made before have nowhere to go",
            ))
        }
    }

    /// Sends `request`, numbered `number` when the shell numbers its requests (greater than every number before), or
    /// next; answers its number.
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
    /// Where frames go: `on_frame` is called with each frame the GPU has finished. Once, before any request.
    #[napi]
    pub fn connect(&self, on_frame: FrameCallback) -> Result<()> {
        let mut sink = self.sink.lock().unwrap();
        if sink.is_some() {
            return Err(Error::from_reason("the clip is connected already"));
        }
        *sink = Some((on_frame, Instant::now()));
        Ok(())
    }

    /// Registers `on_scope` for finished native GPU scope frames (`1024x512` `Bgra8Unorm`).
    #[napi]
    pub fn connect_scopes(&self, on_scope: ScopeCallback) -> Result<()> {
        let mut sink = self.scope_sink.lock().unwrap();
        *sink = Some(on_scope);
        Ok(())
    }

    /// Enables/disables native GPU scopes and selects mode (`parade`, `vectorscope`, `waveform-*`, `histogram-*`, `quad`).
    #[napi]
    pub fn configure_scopes(&self, enabled: bool, mode: String, intensity: Option<f64>) {
        if let Some(p) = &self.playback {
            let parsed_mode = ScopeMode::from_id(&mode).unwrap_or(ScopeMode::Parade);
            p.configure_scopes(ScopeConfig {
                enabled,
                mode: parsed_mode,
                intensity: intensity.unwrap_or(1.0) as f32,
            });
        }
    }

    /// Makes frames `from, from + 1, ...` ahead of the clock, to the end of the clip or the next request. Every request
    /// takes the shell's own number (`request`, greater than every number before) or the next one, and answers it.
    #[napi]
    pub fn play(&self, from: u32, request: Option<u32>) -> Result<u32> {
        self.request(
            Request::Play {
                from: from as usize,
            },
            request,
        )
    }

    /// Plays from `from` to the out point `end` (exclusive; the end when absent) at `rate_num / rate_den` frames a tick,
    /// back to `repeat` (the in point) at the out point when given: the transport's rate, loop and in/out.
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

    /// Makes no more frames (frames delivered stay the viewport's until it releases them).
    #[napi]
    pub fn stop(&self, request: Option<u32>) -> Result<u32> {
        self.request(Request::Stop, request)
    }

    /// Makes frame `n` alone (a still: a scrub or a paused seek). Of several seeks waiting, only the last is made.
    #[napi]
    pub fn seek(&self, n: u32, request: Option<u32>) -> Result<u32> {
        self.request(Request::Seek(n as usize), request)
    }

    /// Plays the clip's pre-render at `path` (decoded and shown, not made again).
    #[napi]
    pub fn play_cached(&self, path: String, request: Option<u32>) -> Result<u32> {
        self.request(Request::Cached(PathBuf::from(path)), request)
    }

    /// Starts previously deferred native audio once the viewport begins presenting `request` at `from_frame`.
    #[napi]
    pub fn start_audio(&self, request: u32, from_frame: Option<u32>) {
        if let Some(p) = &self.playback {
            p.start_audio_for_request(u64::from(request), from_frame.map(|f| f as usize));
        }
    }

    /// Renders `[from, end)` silently into the native RAM Preview cache (After Effects-style green bar).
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

    /// Snapshot of cached frame spans and active RAM Preview progress.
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

    /// Clears all frames stored in the native RAM Preview cache.
    #[napi]
    pub fn clear_ram_cache(&self) {
        if let Some(p) = &self.playback {
            p.clear_ram_cache();
        }
    }

    /// Closes the playback (the project closed): its threads end and are joined, its decoders close, its textures and
    /// frames are given back; every request after answers that it is closed. Frames still with the shell are released
    /// into nothing.
    #[napi]
    pub fn close(&mut self) {
        self.sink.lock().unwrap().take();
        self.scope_sink.lock().unwrap().take();
        self.playback.take();
        self.document.lock().unwrap().take();
        if let Some(device) = self.device.take() {
            // wgpu frees what a finished submission used only when the device is polled: wait for the last one here,
            // so the closed project's textures and buffers are given back now, then the device goes with this handle.
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
        }
        // the closed project's last decoder surfaces went with that poll: what the driver and the heaps keep for it
        // goes now
        editor_gpu::interop::trim_after_close();
    }

    /// The editor's document whole, at `revision` (M3): the frames made after it are drawn from it. `media` names the
    /// files of media ids it adds.
    #[napi]
    pub fn document_snapshot(
        &self,
        project: String,
        revision: u32,
        media: Option<HashMap<String, String>>,
    ) -> Result<()> {
        let (document, parsed) =
            Document::snapshot(&project, u64::from(revision)).map_err(|e| reason(e.0))?;
        let mut merged = parsed.media.clone();
        if let Some(m) = media {
            merged.extend(m);
        }
        self.live()?
            .update(u64::from(revision), parsed, files_of(Some(merged)))
            .map_err(reason)?;
        *self.document.lock().unwrap() = Some(document);
        Ok(())
    }

    /// What changed in the editor's document since its last revision (`editor_core::document`'s patch), at
    /// `revision`: the frames made after it are drawn from the patched document. A patch that does not apply leaves
    /// the document as it was and answers why.
    #[napi]
    pub fn document_patch(
        &self,
        patch: String,
        revision: u32,
        media: Option<HashMap<String, String>>,
    ) -> Result<()> {
        let mut guard = self.document.lock().unwrap();
        let document = guard
            .as_mut()
            .ok_or_else(|| Error::from_reason("no document yet: send a snapshot first"))?;
        let parsed = document
            .apply(&patch, u64::from(revision))
            .map_err(|e| reason(e.0))?;
        let mut merged = parsed.media.clone();
        if let Some(m) = media {
            merged.extend(m);
        }
        self.live()?
            .update(u64::from(revision), parsed, files_of(Some(merged)))
            .map_err(reason)
    }

    /// Updates preview-only proxy files (`mediaId -> proxy mp4 path`) on the live playback without modifying originals.
    #[napi]
    pub fn set_proxies(&self, proxies: HashMap<String, String>) -> Result<()> {
        self.live()?
            .set_proxies(files_of(Some(proxies)))
            .map_err(reason)
    }

    /// Updates monitor speaker volume (`0.0..=2.0`) and mute state without stopping playback.
    #[napi]
    pub fn set_monitor_audio(&self, volume: f64, muted: bool) {
        if let Some(p) = &self.playback {
            p.set_monitor_audio(volume as f32, muted);
        }
    }

    /// Latest lock-free audio clock position and stereo VU levels.
    #[napi]
    pub fn audio_telemetry(&self) -> AudioTelemetryJs {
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
        }
    }

    /// The shell has let go of `slot` in its round `generation` (Electron's `allReferencesReleased`).
    #[napi]
    pub fn release(&self, slot: u32, generation: u32) {
        if let Some(p) = &self.playback {
            p.release(slot as usize, generation as u64);
        }
    }

    /// The shell has let go of scope `slot` in its round `generation`.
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

    /// The decoder's seeks while serving the latest request.
    #[napi(getter)]
    pub fn reseeks(&self) -> u32 {
        self.playback.as_ref().map_or(0, |p| p.reseeks() as u32)
    }

    /// The decoder's seeks since the clip was opened.
    #[napi(getter)]
    pub fn total_reseeks(&self) -> u32 {
        self.playback
            .as_ref()
            .map_or(0, |p| p.total_reseeks() as u32)
    }

    /// Releases refused so far (a slot released twice, or a stale round).
    #[napi(getter)]
    pub fn release_errors(&self) -> u32 {
        self.playback
            .as_ref()
            .map_or(0, |p| p.release_errors() as u32)
    }

    /// The first failure of the engine, if any.
    #[napi(getter)]
    pub fn failure(&self) -> Option<String> {
        self.playback.as_ref().and_then(|p| p.failure())
    }

    /// How many slots the shell holds now.
    #[napi(getter)]
    pub fn held(&self) -> u32 {
        self.playback.as_ref().map_or(0, |p| p.held() as u32)
    }

    /// The engine's GPU memory now, in megabytes (`editor_gpu::device::allocated_bytes`; 0 where the platform gives
    /// none yet).
    #[napi(getter)]
    pub fn gpu_allocated_mb(&self) -> f64 {
        self.device
            .as_ref()
            .and_then(editor_gpu::device::allocated_bytes)
            .unwrap_or(0) as f64
            / 1048576.0
    }

    /// wgpu errors so far.
    #[napi(getter)]
    pub fn gpu_errors(&self) -> u32 {
        self.errors.load(Ordering::Relaxed) as u32
    }
}

/// Main-process table of cross-process `IOSurfaceRef` handles opened once per ring (D23, Gate A3b).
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

/// Intentionally aborts the current process (isolated engine crash-recovery tests, D23).
#[napi]
pub fn native_abort() {
    std::process::abort();
}

/// Complete probed metadata returned to Electron (`HostBridge.media.probe`).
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

/// One extracted filmstrip PNG tile returned by [`extract_filmstrip_files`].
#[napi(object)]
pub struct FilmstripTileJs {
    pub timestamp: f64,
    pub width: u32,
    pub height: u32,
    pub path: String,
}

/// Result of hardware proxy generation returned by [`generate_proxy_file`].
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
    let mut jobs = proxy_jobs().lock().unwrap();
    if jobs
        .get(media_id)
        .is_some_and(|job| Arc::ptr_eq(&job.cancel, cancel))
    {
        jobs.remove(media_id);
    }
}

fn readback_row_and_size(width: u32, height: u32) -> (u32, u64) {
    let row = (width * 16).next_multiple_of(256);
    let size = u64::from(row) * u64::from(height);
    (row, size)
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

/// Probes any video, audio, or still image file on a libuv worker thread.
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

/// Extracts one PNG thumbnail to `out_path` on a libuv worker thread.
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

/// Extracts a sorted timeline filmstrip into `out_dir` on a libuv worker thread.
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
                let mut jobs = proxy_jobs().lock().unwrap();
                if let Some(job) = jobs.get_mut(&media_id)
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

/// Generates a hardware 720p H.264 preview proxy for `media_id` on a libuv worker thread.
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
        let mut jobs = proxy_jobs().lock().unwrap();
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

/// Current normalized `0.0..=1.0` proxy generation progress for `media_id` (`-1.0` if no job is active).
#[napi]
pub fn proxy_progress(media_id: String) -> f64 {
    proxy_jobs()
        .lock()
        .unwrap()
        .get(&media_id)
        .map_or(-1.0, |j| f64::from(j.progress))
}

/// Cancels an active proxy generation job for `media_id` if running.
#[napi]
pub fn cancel_proxy_generation(media_id: String) {
    if let Some(job) = proxy_jobs().lock().unwrap().get(&media_id) {
        job.cancel.store(true, Ordering::Relaxed);
    }
}

/// Real-time audio clock and stereo VU meter snapshot returned by [`EnginePlayback::audio_telemetry`].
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
}

/// Resampled waveform peaks extracted natively by `editor_media::audio::extract_waveform_peaks`.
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

/// Extracts audio waveform peak amplitudes natively on a libuv worker thread.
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

/// Decodes an audio/video file natively to 16 kHz mono `Float32Array` PCM on a libuv thread for ASR.
#[napi(js_name = "decodeAudioMono16k")]
pub fn decode_audio_mono_16k(path: String) -> AsyncTask<DecodeMono16kTask> {
    AsyncTask::new(DecodeMono16kTask { path })
}

/// Platform export capabilities advertised to the Electron UI.
#[napi(object)]
pub struct ExportCapabilitiesJs {
    pub codecs: Vec<String>,
    pub audio_codecs: Vec<String>,
    pub hardware_prores: bool,
}

/// Parameters for launching an async multi-codec export job via [`start_export`].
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
}

/// Summary of a completed export job.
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
}

/// Progress snapshot for an active or recently finished export job.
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
        ExportAudioCodec, ExportCodec, ExportHooks, ExportOptions, export_project_with_hooks,
    };

    let project = Project::parse(&req.project_json).map_err(|e| reason(e.0))?;
    let codec = ExportCodec::from_str_id(&req.codec)
        .ok_or_else(|| reason(format!("unsupported export codec: {}", req.codec)))?;
    let audio_codec = ExportAudioCodec::from_str_id(&req.audio_codec).ok_or_else(|| {
        reason(format!(
            "unsupported export audio codec: {}",
            req.audio_codec
        ))
    })?;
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
    if req.overwrite.unwrap_or(false) && out_path.exists() {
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
    };
    let job_id = format!("exp-{}", NEXT_EXPORT_ID.fetch_add(1, Ordering::Relaxed));
    let cancel = Arc::new(AtomicBool::new(false));
    let total_frames = (to - from) as u32;
    {
        let mut jobs = export_jobs().lock().unwrap();
        // Prune finished jobs beyond a small bounded history so long sessions don't accumulate state.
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
                export_project_with_hooks(
                    &dev.gpu,
                    &project,
                    media_files,
                    from..to,
                    &out_path,
                    &options,
                    &hooks,
                    &cancel,
                    |p| {
                        if let Some(job) = export_jobs().lock().unwrap().get_mut(&id_for_thread) {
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
            if let Some(job) = export_jobs().lock().unwrap().get_mut(&id_for_thread) {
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
    let jobs = export_jobs().lock().unwrap();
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
    if let Some(job) = export_jobs().lock().unwrap().get(&job_id) {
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

/// Result returned by [`render_project_frame`] after rendering one frame to PNG via the GPU engine.
#[napi(object)]
pub struct RenderFrameResultJs {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub layers: u32,
}

/// Renders one project frame natively on the GPU (including any registered vertical color spaces and pre-color clip
/// stages such as Gyroflow) and writes an 8-bit straight RGBA PNG to `out_path`.
#[napi]
pub fn render_project_frame(
    project_json: String,
    frame: u32,
    out_path: String,
    media: Option<HashMap<String, String>>,
) -> Result<RenderFrameResultJs> {
    use editor_core::project::Content;
    use editor_engine::kits::{Effects, Texts, Transitions};
    use editor_engine::scene::{FrameDrawer, VideoKit, place};
    use editor_engine::video::Videos;
    use editor_gpu::compositing::pin::PinWarper;
    use editor_gpu::compositing::{Compositor, Picture};
    use editor_gpu::interop::Importer;

    let project = Project::parse(&project_json).map_err(|e| reason(e.0))?;
    let mut merged = project.media.clone();
    if let Some(m) = media {
        merged.extend(m);
    }
    let resolved_media = files_of(Some(merged));

    let dev = EngineDevice::new().map_err(reason)?;
    let gpu = &dev.gpu;
    let importer = Importer::new(gpu).map_err(reason)?;

    let mut videos_used = HashMap::new();
    let mut pictures = HashMap::new();
    let layers_iter = project.layers().iter().chain(
        project
            .compositions
            .values()
            .flat_map(|c| c.timeline.layers()),
    );
    for layer in layers_iter {
        let (id, is_video) = match &layer.content {
            Content::Video { media_id, .. } => (media_id, true),
            Content::Image { media_id } => (media_id, false),
            _ => continue,
        };
        let file = resolved_media
            .get(id)
            .ok_or_else(|| reason(format!("the media `{id}` has no file path")))?;
        if is_video {
            videos_used.insert(id.clone(), file.clone());
        } else if !pictures.contains_key(id) {
            let (rgba, size) = editor_media::picture::read_png(file).map_err(reason)?;
            pictures.insert(
                id.clone(),
                (Picture::upload(&gpu.device, &gpu.queue, &rgba, size), size),
            );
        }
    }

    let videos = Videos::new(&gpu.device, &gpu.queue, &importer, videos_used);
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
    let frame_from_path = |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &Path, t: f64| {
        videos.frame_from_path(e, l, k, p, t)
    };
    let orig_path = |m: &str| videos.original_path(m);
    let stage_provider = registered_stage_provider();
    let format = wgpu::TextureFormat::Rgba32Float;
    let retime = editor_engine::retime::RetimePasses::new(wgpu::TextureFormat::Rgba16Float);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: Some(&frame_from_path),
        original_path: Some(&orig_path),
        resolved_path: None,
        stages: stage_provider.as_deref(),
        queue: Some(&gpu.queue),
        retime: Some(&retime),
        source_cache: None,
    };
    let picture_of = |id: &str| pictures.get(id).map(|(p, s)| (p, *s));
    let compositor = Compositor::new(&gpu.device, format);
    let pool = compositor.pool().clone();
    let effects = Effects::with_pool_and_color_spaces(
        &gpu.device,
        format,
        pool.clone(),
        registered_color_spaces(),
    )
    .map_err(reason)?;
    let effect_kit = effects.kit();
    let texts = Texts::new(&gpu.device, format);
    let text_kit = texts.kit(&gpu.queue);
    let transitions = Transitions::with_pool(&gpu.device, format, pool.clone()).map_err(reason)?;
    let transition_kit = transitions.kit();
    let pin = PinWarper::with_pool(&gpu.device, format, pool);
    let drawer = FrameDrawer {
        device: &gpu.device,
        compositor: &compositor,
        format,
        project: &project,
        pictures: &picture_of,
        place: &place,
        text: Some(&text_kit),
        lottie: None,
        transitions: Some(&transition_kit),
        effects: Some(&effect_kit),
        pin: Some(&pin),
        video: Some(&kit),
    };

    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let placed = match drawer.layers(&mut encoder, i64::from(frame)) {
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

    let (width, height) = (project.width.max(2), project.height.max(2));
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
    compositor.encode_layers(
        &gpu.device,
        &mut encoder,
        &canvas,
        project.background,
        &resolved,
    );
    let (row, size) = readback_row_and_size(width, height);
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
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(reason)?;
    let data = slice.get_mapped_range().map_err(reason)?;
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        for x in 0..width * 4 {
            let at = y as usize * row as usize + x as usize * 4;
            let v = f32::from_le_bytes(data[at..at + 4].try_into().expect("4 bytes")) * 255.0;
            pixels.push(v.round().clamp(0.0, 255.0) as u8);
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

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
        // An older cancelled job finishing must not remove the newer job's entry.
        remove_proxy_job_if_matches(&key, &cancel_old);
        assert!(proxy_jobs().lock().unwrap().contains_key(&key));

        // The owning job removes its own entry.
        remove_proxy_job_if_matches(&key, &cancel_new);
        assert!(!proxy_jobs().lock().unwrap().contains_key(&key));
    }
}
