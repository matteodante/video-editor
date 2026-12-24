#[path = "../gop_cache.rs"]
pub mod gop_cache;

mod control;
mod delivery;
mod kits;
mod maker;
mod producer;
#[cfg(test)]
mod tests;

pub use kits::{parked_project_kits, prewarm_project_kits};
pub use maker::Maker;

use self::maker::collect_stage_prewarms;
use crate::audio_out::AudioOutput;
use crate::color_kit::ColorConfigWarning;
use crate::disk_cache::DiskCacheConfig;
use crate::plan::ClipPlayback;
use crate::player::EngineError;
use crate::ram_cache::{EvictPolicy, MemoryBudget, PreviewRamCache, RamPreviewState};
use crate::render_graph::Scene3dViewOptions;
use crate::render_graph::multicam::MulticamGridLayout;
use crate::reverse_audio::{ReverseAudio, ReverseClock};
use crate::scene::{ClipStageProvider, VideoStagePrewarm};
use crate::schedule::{Request, Span};
use editor_core::audio::AudioPlan;
use editor_core::project::{Project, RenderProject};
use editor_core::time::Rate;
use editor_gpu::scopes::{ScopeConfig, ScopeMode};
use editor_gpu::stage::ClipStage;
use editor_gpu::viewport::FramePresenter;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::Instant;

pub struct ClipSetup {
    pub path: PathBuf,
    pub playback: ClipPlayback,
    pub frames: usize,
    pub stage: Option<Box<dyn ClipStage>>,
    pub raw_size: (u32, u32),
    pub source_rate: Rate,
}

pub struct ProjectSetup {
    pub project: Project,
    pub files: HashMap<String, PathBuf>,
    pub pictures: HashMap<String, (Vec<u8>, (u32, u32))>,
    pub size: Option<(u32, u32)>,
    pub stage_provider: Option<Arc<dyn ClipStageProvider>>,
    pub disk_cache: Option<DiskCacheConfig>,
}

impl ProjectSetup {
    pub fn render_size(&self) -> (u32, u32) {
        self.size
            .unwrap_or((self.project.width, self.project.height))
    }

    pub fn prewarm_stages(&self) -> Vec<VideoStagePrewarm> {
        let Some(provider) = &self.stage_provider else {
            return Vec::new();
        };
        let prewarms = collect_stage_prewarms(&self.project, &self.files, 0);
        if !prewarms.is_empty() {
            provider.prewarm_video_stages(&prewarms);
        }
        prewarms
    }
}

struct RenderProjectSetup {
    project: RenderProject,
    files: HashMap<String, PathBuf>,
    pictures: HashMap<String, (Vec<u8>, (u32, u32))>,
    size: Option<(u32, u32)>,
    stage_provider: Option<Arc<dyn ClipStageProvider>>,
    disk_cache: Option<DiskCacheConfig>,
    font_book: Option<crate::fonts::BundledFontBook>,
}

impl RenderProjectSetup {
    fn from_setup(
        setup: ProjectSetup,
        is_media_viewer: bool,
        font_book: Option<crate::fonts::BundledFontBook>,
    ) -> Self {
        let project = if is_media_viewer {
            RenderProject::from_already_expanded_media_viewer(setup.project)
        } else {
            setup.project.into_render()
        };
        Self {
            project,
            files: setup.files,
            pictures: setup.pictures,
            size: setup.size,
            stage_provider: setup.stage_provider,
            disk_cache: setup.disk_cache,
            font_book,
        }
    }

    fn render_size(&self) -> (u32, u32) {
        self.size
            .unwrap_or((self.project.width, self.project.height))
    }

    fn prewarm_stages(&self) -> Vec<VideoStagePrewarm> {
        let Some(provider) = &self.stage_provider else {
            return Vec::new();
        };
        let prewarms = collect_stage_prewarms(&self.project, &self.files, 0);
        if !prewarms.is_empty() {
            provider.prewarm_video_stages(&prewarms);
        }
        prewarms
    }
}

pub struct Delivered<D> {
    pub n: usize,
    pub revision: u64,
    pub tick: u64,
    pub request: u64,
    pub frame: D,
    pub from_cache: bool,
    pub ready: Instant,
}

pub struct ScopeDelivered<D> {
    pub mode: ScopeMode,
    pub frame: D,
}

enum Message {
    Request(u64, Request),
    Wake,
    ConfigureScopes(ScopeConfig),
    Document(u64, Box<RenderProject>, HashMap<String, PathBuf>),
    Proxies(HashMap<String, PathBuf>),
    CameraView(Scene3dViewOptions),
    MulticamView(Option<MulticamGridLayout>),
    Redraw,
}

#[derive(Default)]
struct ReverseManual {
    enabled: bool,
    frame: Option<usize>,
    idle: bool,
}

#[derive(Default)]
struct Shared {
    latest_request: AtomicU64,
    reseeks: AtomicUsize,
    total_reseeks: AtomicUsize,
    release_errors: AtomicUsize,
    delivery_dead: AtomicBool,
    stopping: AtomicBool,
    ram_readbacks_in_flight: AtomicUsize,
    failure: Mutex<Option<String>>,
    color_warning: Mutex<Option<ColorConfigWarning>>,
    reverse: Arc<ReverseClock>,
    reverse_manual: Mutex<ReverseManual>,
    reverse_manual_cv: Condvar,
}

impl Shared {
    fn fail(&self, what: String) {
        self.failure
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert(what);
    }

    fn set_color_warning(&self, warning: Option<ColorConfigWarning>) {
        *self.color_warning.lock().unwrap_or_else(|e| e.into_inner()) = warning;
    }

    fn is_stopped(&self) -> bool {
        self.delivery_dead.load(Ordering::Acquire) || self.stopping.load(Ordering::Acquire)
    }

    pub(super) fn is_superseded(&self, request: u64) -> bool {
        self.is_stopped() || self.latest_request.load(Ordering::Acquire) > request
    }
}

struct ReadbackJob {
    n: usize,
    hash: u64,
    buf: wgpu::Buffer,
    width: u32,
    height: u32,
    bytes_per_row: usize,
    evict: EvictPolicy,
}

#[derive(Default)]
struct RamPreviewTracker {
    request: u64,
    state: RamPreviewState,
    origin: usize,
    end: usize,
    cursor: usize,
}

enum Delivery {
    Video {
        n: usize,
        tick: u64,
        revision: u64,
        request: u64,
        slot: usize,
        submission: wgpu::SubmissionIndex,
        from_cache: bool,
        readback: Option<ReadbackJob>,
    },
    Scope {
        mode: ScopeMode,
        slot: usize,
        submission: wgpu::SubmissionIndex,
    },
    RamReadback {
        submission: wgpu::SubmissionIndex,
        readback: ReadbackJob,
    },
    RamPreviewComplete {
        request: u64,
    },
}

pub struct Playback<P: FramePresenter> {
    requests: Mutex<(u64, mpsc::Sender<Message>)>,
    threads: Vec<std::thread::JoinHandle<()>>,
    presenter: Arc<Mutex<P>>,
    scope_presenter: Option<Arc<Mutex<P>>>,
    shared: Arc<Shared>,
    audio: Mutex<Option<AudioOutput>>,
    monitor: Mutex<(f32, bool)>,
    audio_sync_deferred: AtomicBool,
    armed_audio: Mutex<Option<(u64, Span)>>,
    ram_cache: Option<Arc<Mutex<PreviewRamCache>>>,
    ram_state: Arc<Mutex<RamPreviewTracker>>,
    frames: AtomicUsize,
    size: (u32, u32),
    project_size: Option<(u32, u32)>,
    sink: AudioSink,
    /// The audio plan and files reverse play mixes from; `None` for a clip playback (no reverse play).
    audio_doc: Mutex<Option<AudioDoc>>,
    reverse_audio: Mutex<Option<ReverseAudio>>,
    gop_state: Option<gop_cache::SharedGopState>,
    stage_provider: Option<Arc<dyn ClipStageProvider>>,
}

type AudioDoc = (Arc<AudioPlan>, HashMap<String, PathBuf>);

#[derive(Clone, Copy)]
enum AudioSink {
    Device,
    Headless,
}

static LIVE_THREADS: AtomicUsize = AtomicUsize::new(0);

pub fn live_threads() -> usize {
    LIVE_THREADS.load(Ordering::Relaxed)
}

pub(crate) struct Running;

impl Running {
    pub(crate) fn new() -> Self {
        LIVE_THREADS.fetch_add(1, Ordering::Relaxed);
        Running
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        LIVE_THREADS.fetch_sub(1, Ordering::Relaxed);
    }
}

fn check_project_size(opened: Option<(u32, u32)>, next: (u32, u32)) -> Result<(), EngineError> {
    if let Some((opened_w, opened_h)) = opened
        && next != (opened_w, opened_h)
    {
        return Err(EngineError(format!(
            "the project's size changed from {opened_w}x{opened_h} to {}x{}: a playback is opened again for that",
            next.0, next.1
        )));
    }
    Ok(())
}

fn viewer_gop_config(
    setup: &RenderProjectSetup,
    render_size: (u32, u32),
    total_frames: usize,
    presenter_format: wgpu::TextureFormat,
    budget: MemoryBudget,
) -> Option<gop_cache::GopCacheConfig> {
    let layers = setup.project.layers();
    if setup.project.color_management.is_some() || layers.len() != 1 {
        return None;
    }
    let layer = &layers[0];
    if layer.effects.iter().any(|e| e.enabled) || layer.from != 0 {
        return None;
    }
    let editor_core::project::Content::Video {
        media_id,
        clip,
        input_color,
        look,
        stabilization,
        motion_blur,
        shadow_pieces,
        shadow_ranges,
        ..
    } = &layer.content
    else {
        return None;
    };
    if clip.timing.reversed
        || clip.timing.speed.is_some_and(|s| (s - 1.0).abs() > 1e-6)
        || clip.timing.speed_curve.is_some()
        || input_color.is_some()
        || look.is_some()
        || stabilization.is_some()
        || motion_blur.is_some()
        || !shadow_pieces.is_empty()
        || !shadow_ranges.is_empty()
    {
        return None;
    }
    let path = setup.files.get(media_id.as_str())?.clone();
    Some(gop_cache::GopCacheConfig {
        path,
        fps: setup.project.fps,
        total_frames,
        render_size,
        cache_format: gop_cache::GopCacheConfig::cache_format_for(presenter_format),
        max_bytes: budget.video_frame_cache_bytes,
        surface_cap: budget.decoder_surface_cap,
    })
}

#[cfg(test)]
mod cancel_tests {
    use super::maker::RenderOutcome;
    use super::tests::DummyPresenter;
    use super::*;
    use crate::schedule::Request;
    use editor_gpu::color::YuvToLinear;
    use editor_gpu::device::Gpu;
    use editor_gpu::interop::Importer;
    use editor_gpu::working::WorkingFormat;

    struct SeekDuringDecode<'a> {
        shared: &'a Shared,
        messages: mpsc::Sender<Message>,
        cancelled: &'a AtomicBool,
    }

    impl Maker for SeekDuringDecode<'_> {
        fn render(
            &mut self,
            _: &mut wgpu::CommandEncoder,
            _: usize,
            _: &wgpu::Texture,
        ) -> Result<(), EngineError> {
            panic!("expected an interruptible still")
        }

        fn render_cancelable(
            &mut self,
            _: &mut wgpu::CommandEncoder,
            n: usize,
            _: &wgpu::Texture,
            is_cancelled: &(dyn Fn() -> bool + Sync),
            _: bool,
        ) -> Result<RenderOutcome, EngineError> {
            assert!(!is_cancelled());
            if n == 10 {
                // Both requests must arrive before the first decode checks for
                // cancellation. This also exercises coalescing without a timer.
                for (id, frame) in [(2, 20), (3, 30)] {
                    self.messages
                        .send(Message::Request(id, Request::Seek(frame)))
                        .unwrap();
                    self.shared.latest_request.store(id, Ordering::Release);
                }
                assert!(is_cancelled());
                return Ok(RenderOutcome::Cancelled);
            }
            assert_eq!(n, 30);
            Ok(RenderOutcome::Rendered)
        }

        fn submitted(&mut self, _: &wgpu::Queue) {}
        fn abandoned(&mut self, _: &wgpu::Queue) {}
        fn cancelled(&mut self, _: &wgpu::Queue) {
            self.cancelled.store(true, Ordering::Release);
        }
        fn reseeks(&self) -> usize {
            0
        }
    }

    #[test]
    fn superseded_still_returns_the_only_slot_and_delivers_the_latest_seek() {
        let gpu = Gpu::new(false).expect("gpu");
        let presenter = Mutex::new(DummyPresenter::new(&gpu, 1));
        let shared = Shared::default();
        let cancelled = AtomicBool::new(false);
        let (messages, rx) = mpsc::channel();
        let (tx, frames) = mpsc::channel();
        let importer = Importer::new(&gpu).unwrap();
        let to_code = YuvToLinear::new(&gpu.device, WorkingFormat::Float16);
        messages
            .send(Message::Request(1, Request::Seek(10)))
            .unwrap();
        shared.latest_request.store(1, Ordering::Release);
        let mut producer = producer::Producer::new(
            &gpu,
            &importer,
            &to_code,
            Box::new(SeekDuringDecode {
                shared: &shared,
                messages,
                cancelled: &cancelled,
            }),
            (16, 16),
            100,
            &presenter,
            rx,
            tx,
            &shared,
        );
        assert!(producer.step().is_ok());
        assert!(cancelled.load(Ordering::Acquire));
        assert_eq!(presenter.lock().unwrap().held(), 0);
        assert!(frames.try_recv().is_err());
        assert!(producer.step().is_ok());
        let Delivery::Video {
            n, request, slot, ..
        } = frames.try_recv().unwrap()
        else {
            panic!("expected a video frame");
        };
        assert_eq!((request, n), (3, 30));
        presenter.lock().unwrap().cancel(slot).unwrap();
        assert_eq!(presenter.lock().unwrap().held(), 0);
        assert_eq!(*shared.failure.lock().unwrap(), None);
    }
}
