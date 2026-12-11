#[path = "gop_cache.rs"]
pub mod gop_cache;

use crate::audio_out::{AudioOutput, AudioTelemetry};
use crate::color_kit::{ColorConfigWarning, ColorKit, OutputTarget, Signal};
use crate::disk_cache::DiskCacheConfig;
use crate::kits::{Effects, Texts, Transitions};
use crate::lottie::LottieKit;
use crate::lru::Lru;
use crate::plan::{ClipPlayback, FramePlan};
use crate::player::{EngineError, PICTURE, Passes, Player, PlayerOptions, texture};
use crate::ram_cache::{
    EvictPolicy, InsertOutcome, MemoryBudget, PreviewRamCache, RamCacheStatus, RamPreviewState,
    encode_bgra_to_ycbcr420,
};
use crate::render_graph::multicam::{
    MulticamAngleFrame, MulticamGridLayout, MulticamGridSpec, render_multicam_grid_into,
};
use crate::render_graph::{PersistentScenePasses, Scene3dViewOptions, TwoTierNodeCache};
use crate::reverse_audio::{ReverseAudio, ReverseClock, is_reverse_speed};
use crate::scene::{ClipStageProvider, FrameDrawer, VideoKit, VideoStagePrewarm, place};
use crate::schedule::{Action, Request, Scheduler, Span};
use crate::source::backend_for;
use crate::video::Videos;
use editor_core::audio::AudioPlan;
use editor_core::lottie::LottieTiming;
use editor_core::project::{Project, RenderProject};
use editor_core::time::Rate;
use editor_gpu::color::{ColorSpaceRegistry, Conversion, YuvToLinear};
use editor_gpu::compositing::pin::PinWarper;
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::effects::blur::VectorBlur;
use editor_gpu::effects::flow::{FlowDetail, FlowSize, OpticalFlow};
use editor_gpu::interop::Importer;
use editor_gpu::reduce::Reduce;
use editor_gpu::scopes::{ScopeConfig, ScopeMode, ScopeRenderer};
use editor_gpu::stage::ClipStage;
use editor_gpu::viewport::{Blit, FramePresenter, Presentation, Target};
use editor_gpu::working::{self, WorkingFormat};
use editor_media::ahead::FrameSource;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

const GRACE: Duration = Duration::from_millis(5);
/// How long a reverse play waits for its clock to reach the next frame before it looks at its messages again.
const REVERSE_POLL: Duration = Duration::from_millis(2);

const STILLS: usize = 4;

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
    Release(usize, u64),
    ReleaseScope(usize, u64),
    ConfigureScopes(ScopeConfig),
    Document(u64, Box<RenderProject>, HashMap<String, PathBuf>),
    Proxies(HashMap<String, PathBuf>),
    CameraView(Scene3dViewOptions),
    MulticamView(Option<MulticamGridLayout>),
}

#[derive(Default)]
struct ReverseManual {
    enabled: bool,
    frame: Option<usize>,
    idle: bool,
}

#[derive(Default)]
struct Shared {
    reseeks: AtomicUsize,
    total_reseeks: AtomicUsize,
    release_errors: AtomicUsize,
    delivery_dead: AtomicBool,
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
    shared: Arc<Shared>,
    audio: Mutex<Option<AudioOutput>>,
    monitor: Mutex<(f32, bool)>,
    audio_sync_deferred: AtomicBool,
    armed_audio: Mutex<Option<(u64, Span)>>,
    ram_cache: Option<Arc<Mutex<PreviewRamCache>>>,
    ram_state: Arc<Mutex<RamPreviewTracker>>,
    frames: AtomicUsize,
    size: (u32, u32),
    sink: AudioSink,
    /// The audio plan and files reverse play mixes from; `None` for a clip playback (no reverse play).
    audio_doc: Mutex<Option<AudioDoc>>,
    reverse_audio: Mutex<Option<ReverseAudio>>,
    gop_state: Option<gop_cache::SharedGopState>,
}

type AudioDoc = (Arc<AudioPlan>, HashMap<String, PathBuf>);

#[derive(Clone, Copy)]
enum AudioSink {
    Device,
    Headless,
}

/// The plan of a project without audio: reverse play still needs its frame rate and length for the playhead.
fn silent_plan(project: &Project) -> AudioPlan {
    AudioPlan {
        fps: project.fps,
        rate: editor_core::time::to_rate(project.fps),
        duration_in_frames: project.length_in_frames(),
        master_db: 0.0,
        bus_audio_eq: None,
        clips: Vec::new(),
        transitions: Vec::new(),
        strips: Vec::new(),
    }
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

impl<P: FramePresenter> Drop for Playback<P> {
    fn drop(&mut self) {
        let (dead, _) = mpsc::channel();
        drop(std::mem::replace(
            &mut self.requests.get_mut().unwrap_or_else(|e| e.into_inner()).1,
            dead,
        ));
        let here = std::thread::current().id();
        for thread in self.threads.drain(..) {
            if thread.thread().id() != here {
                let _ = thread.join();
            }
        }
        drop(
            self.audio
                .get_mut()
                .unwrap_or_else(|e| e.into_inner())
                .take(),
        );
        drop(
            self.reverse_audio
                .get_mut()
                .unwrap_or_else(|e| e.into_inner())
                .take(),
        );
    }
}

struct DeliveryTarget<'a, P, F, S> {
    device: &'a wgpu::Device,
    presenter: &'a Mutex<P>,
    scope_presenter: Option<&'a Mutex<P>>,
    shared: &'a Shared,
    ram_cache: Option<&'a Arc<Mutex<PreviewRamCache>>>,
    ram_state: Option<&'a Arc<Mutex<RamPreviewTracker>>>,
    readback_pool: Option<&'a Arc<Mutex<Vec<wgpu::Buffer>>>>,
    on_frame: F,
    on_scope: S,
}

fn finish_readback<P, F, S>(job: ReadbackJob, ctx: &DeliveryTarget<'_, P, F, S>) {
    let Some(cache_arc) = ctx.ram_cache else {
        return;
    };
    let slice = job.buf.slice(..);
    let (tx, rx) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let mut mapped = false;
    for _ in 0..16 {
        if ctx
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .is_err()
        {
            break;
        }
        match rx.try_recv() {
            Ok(Ok(())) => {
                mapped = true;
                break;
            }
            Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => break,
            Err(mpsc::TryRecvError::Empty) => continue,
        }
    }
    if !mapped {
        eprintln!("[rust-diag] ram_readback_map_failed n={}", job.n);
        return;
    }
    let outcome = if let Ok(view) = slice.get_mapped_range() {
        let encoded = encode_bgra_to_ycbcr420(&view, job.width, job.height, job.bytes_per_row);
        drop(view);
        job.buf.unmap();
        if let Some(pool_arc) = ctx.readback_pool
            && let Ok(mut pool) = pool_arc.lock()
            && pool.len() < 4
        {
            pool.push(job.buf);
        }
        cache_arc
            .lock()
            .ok()
            .map(|mut cache| cache.insert_encoded(job.n, job.hash, encoded, job.evict))
    } else {
        job.buf.unmap();
        None
    };
    if outcome == Some(InsertOutcome::BudgetFull)
        && !matches!(job.evict, EvictPolicy::Lru)
        && let Some(state_arc) = ctx.ram_state
    {
        let transitioned = if let Ok(mut st) = state_arc.lock()
            && st.state == RamPreviewState::Caching
        {
            st.state = RamPreviewState::Full;
            true
        } else {
            false
        };
        if transitioned && let Ok(mut cache) = cache_arc.lock() {
            cache.bump_version();
        }
    }
}

fn handle_delivery<P, F, S>(
    job: Delivery,
    ctx: &mut DeliveryTarget<'_, P, F, S>,
    poll_wait: impl Fn(&wgpu::Device, &wgpu::SubmissionIndex) -> Result<(), String>,
) -> bool
where
    P: FramePresenter,
    F: FnMut(Delivered<P::Delivery>),
    S: FnMut(ScopeDelivered<P::Delivery>),
{
    match job {
        Delivery::Video {
            n,
            tick,
            revision,
            request,
            slot,
            submission,
            from_cache,
            readback,
        } => {
            let poll_start = Instant::now();
            let poll_res = poll_wait(ctx.device, &submission);
            let poll_ms = poll_start.elapsed().as_millis();
            if let Err(ref e) = poll_res {
                eprintln!(
                    "[rust-diag] delivery_poll n={n} slot={slot} request={request} ms={poll_ms} err={e:?}"
                );
            } else if poll_ms > 100 {
                eprintln!(
                    "[rust-diag] delivery_poll n={n} slot={slot} request={request} ms={poll_ms} err=None"
                );
            }
            if let Err(e) = poll_res {
                ctx.shared
                    .fail(format!("waiting for frame {n}'s GPU work: {e}"));
                ctx.shared.delivery_dead.store(true, Ordering::Release);
                let _ = ctx
                    .presenter
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .cancel(slot);
                return false;
            }
            if let Some(rb) = readback {
                finish_readback(rb, ctx);
            }
            let ready = Instant::now();
            let delivered = ctx
                .presenter
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .deliver(ctx.device, slot, submission);
            match delivered {
                Ok(frame) => (ctx.on_frame)(Delivered {
                    n,
                    revision,
                    tick,
                    request,
                    frame,
                    from_cache,
                    ready,
                }),
                Err(e) => {
                    ctx.shared.fail(format!("delivering frame {n}: {e}"));
                    let _ = ctx
                        .presenter
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .cancel(slot);
                }
            }
            true
        }
        Delivery::Scope {
            mode,
            slot,
            submission,
        } => {
            let Some(sp) = ctx.scope_presenter else {
                return true;
            };
            if let Err(e) = poll_wait(ctx.device, &submission) {
                ctx.shared.fail(format!("waiting for scope GPU work: {e}"));
                let _ = sp.lock().unwrap_or_else(|e| e.into_inner()).cancel(slot);
                return true;
            }
            match sp
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .deliver(ctx.device, slot, submission)
            {
                Ok(frame) => (ctx.on_scope)(ScopeDelivered { mode, frame }),
                Err(_) => {
                    let _ = sp.lock().unwrap_or_else(|e| e.into_inner()).cancel(slot);
                }
            }
            true
        }
        Delivery::RamReadback {
            submission,
            readback,
        } => {
            let n = readback.n;
            let poll_start = Instant::now();
            let poll_res = poll_wait(ctx.device, &submission);
            let poll_ms = poll_start.elapsed().as_millis();
            if let Err(ref e) = poll_res {
                eprintln!(
                    "[rust-diag] delivery_poll kind=ram_readback n={n} ms={poll_ms} err={e:?}"
                );
            } else if poll_ms > 100 {
                eprintln!(
                    "[rust-diag] delivery_poll kind=ram_readback n={n} ms={poll_ms} err=None"
                );
            }
            if let Err(e) = poll_res {
                ctx.shared
                    .fail(format!("waiting for RAM preview frame {n}'s GPU work: {e}"));
                ctx.shared.delivery_dead.store(true, Ordering::Release);
                ctx.shared
                    .ram_readbacks_in_flight
                    .fetch_sub(1, Ordering::AcqRel);
                return false;
            }
            finish_readback(readback, ctx);
            ctx.shared
                .ram_readbacks_in_flight
                .fetch_sub(1, Ordering::AcqRel);
            true
        }
        Delivery::RamPreviewComplete { request } => {
            if let Some(state_arc) = ctx.ram_state {
                let transitioned = if let Ok(mut st) = state_arc.lock()
                    && st.request == request
                    && st.state == RamPreviewState::Caching
                {
                    st.state = RamPreviewState::Done;
                    true
                } else {
                    false
                };
                if transitioned
                    && let Some(cache_arc) = ctx.ram_cache
                    && let Ok(mut cache) = cache_arc.lock()
                {
                    cache.bump_version();
                }
            }
            true
        }
    }
}

fn cancel_delivery_slot<P: FramePresenter>(
    job: Delivery,
    presenter: &Mutex<P>,
    scope_presenter: Option<&Mutex<P>>,
    shared: &Shared,
) {
    match job {
        Delivery::Video { slot, .. } => {
            let _ = presenter
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .cancel(slot);
        }
        Delivery::Scope { slot, .. } => {
            if let Some(sp) = scope_presenter {
                let _ = sp.lock().unwrap_or_else(|e| e.into_inner()).cancel(slot);
            }
        }
        Delivery::RamReadback { .. } => {
            shared
                .ram_readbacks_in_flight
                .fetch_sub(1, Ordering::AcqRel);
        }
        Delivery::RamPreviewComplete { .. } => {}
    }
}

fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_else(|| "a panic".into())
}

impl<P> Playback<P>
where
    P: FramePresenter + Send + 'static,
    P::Delivery: Send + 'static,
{
    pub fn spawn(
        gpu: Gpu,
        setup: ClipSetup,
        presenter: P,
        on_frame: impl FnMut(Delivered<P::Delivery>) + Send + 'static,
    ) -> Result<Self, EngineError> {
        let size = setup
            .stage
            .as_ref()
            .map_or(setup.raw_size, |s| s.output_size(setup.raw_size));
        if presenter.size() != size {
            return Err(EngineError(format!(
                "the presenter's targets are {:?}, the clip's pictures {size:?}: a frame is drawn into its target pixel \
                 for pixel",
                presenter.size()
            )));
        }
        if setup.frames == 0 {
            return Err(EngineError("a clip of no frames".into()));
        }
        let frames = setup.frames;
        Self::start(
            gpu,
            size,
            frames,
            presenter,
            on_frame,
            move |gpu, presenter, messages, deliveries, ready, shared| {
                produce(gpu, setup, presenter, messages, deliveries, ready, shared)
            },
        )
    }

    pub fn spawn_project(
        gpu: Gpu,
        setup: ProjectSetup,
        presenter: P,
        on_frame: impl FnMut(Delivered<P::Delivery>) + Send + 'static,
    ) -> Result<Self, EngineError> {
        Self::spawn_project_with_color_spaces(
            gpu,
            setup,
            presenter,
            Arc::new(ColorSpaceRegistry::with_defaults()),
            on_frame,
        )
    }

    pub fn spawn_project_with_color_spaces(
        gpu: Gpu,
        setup: ProjectSetup,
        presenter: P,
        color_spaces: Arc<ColorSpaceRegistry>,
        on_frame: impl FnMut(Delivered<P::Delivery>) + Send + 'static,
    ) -> Result<Self, EngineError> {
        Self::spawn_project_with_scopes(gpu, setup, presenter, color_spaces, None, on_frame, |_| {})
    }

    pub fn spawn_project_with_budget(
        gpu: Gpu,
        setup: ProjectSetup,
        presenter: P,
        budget: MemoryBudget,
        on_frame: impl FnMut(Delivered<P::Delivery>) + Send + 'static,
    ) -> Result<Self, EngineError> {
        Self::spawn_project_with_budget_and_fonts(
            gpu,
            setup,
            presenter,
            Arc::new(ColorSpaceRegistry::with_defaults()),
            budget,
            None,
            on_frame,
        )
    }

    pub fn spawn_project_with_budget_and_fonts(
        gpu: Gpu,
        setup: ProjectSetup,
        presenter: P,
        color_spaces: Arc<ColorSpaceRegistry>,
        budget: MemoryBudget,
        font_book: Option<crate::fonts::BundledFontBook>,
        on_frame: impl FnMut(Delivered<P::Delivery>) + Send + 'static,
    ) -> Result<Self, EngineError> {
        Self::spawn_project_inner(
            gpu,
            setup,
            presenter,
            color_spaces,
            None,
            budget,
            AudioSink::Device,
            false,
            font_book,
            on_frame,
            |_| {},
        )
    }

    pub fn spawn_project_with_scopes(
        gpu: Gpu,
        setup: ProjectSetup,
        presenter: P,
        color_spaces: Arc<ColorSpaceRegistry>,
        scope_presenter: Option<P>,
        on_frame: impl FnMut(Delivered<P::Delivery>) + Send + 'static,
        on_scope: impl FnMut(ScopeDelivered<P::Delivery>) + Send + 'static,
    ) -> Result<Self, EngineError> {
        let budget = MemoryBudget::for_gpu(&gpu);
        Self::spawn_project_with_scopes_and_budget(
            gpu,
            setup,
            presenter,
            color_spaces,
            scope_presenter,
            budget,
            on_frame,
            on_scope,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_project_with_scopes_and_budget(
        gpu: Gpu,
        setup: ProjectSetup,
        presenter: P,
        color_spaces: Arc<ColorSpaceRegistry>,
        scope_presenter: Option<P>,
        budget: MemoryBudget,
        on_frame: impl FnMut(Delivered<P::Delivery>) + Send + 'static,
        on_scope: impl FnMut(ScopeDelivered<P::Delivery>) + Send + 'static,
    ) -> Result<Self, EngineError> {
        Self::spawn_project_inner(
            gpu,
            setup,
            presenter,
            color_spaces,
            scope_presenter,
            budget,
            AudioSink::Device,
            false,
            None,
            on_frame,
            on_scope,
        )
    }

    /// A media viewer's playback: a project with no scopes, on the viewer's own budget. A viewer of a file without
    /// audio keeps a headless clock instead of opening an output stream of silence.
    pub fn spawn_media_viewer(
        gpu: Gpu,
        setup: ProjectSetup,
        presenter: P,
        color_spaces: Arc<ColorSpaceRegistry>,
        budget: MemoryBudget,
        has_audio: bool,
        on_frame: impl FnMut(Delivered<P::Delivery>) + Send + 'static,
    ) -> Result<Self, EngineError> {
        let sink = if has_audio {
            AudioSink::Device
        } else {
            AudioSink::Headless
        };
        Self::spawn_project_inner(
            gpu,
            setup,
            presenter,
            color_spaces,
            None,
            budget,
            sink,
            true,
            None,
            on_frame,
            |_| {},
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_project_inner(
        gpu: Gpu,
        setup: ProjectSetup,
        presenter: P,
        color_spaces: Arc<ColorSpaceRegistry>,
        scope_presenter: Option<P>,
        budget: MemoryBudget,
        sink: AudioSink,
        is_media_viewer: bool,
        font_book: Option<crate::fonts::BundledFontBook>,
        on_frame: impl FnMut(Delivered<P::Delivery>) + Send + 'static,
        on_scope: impl FnMut(ScopeDelivered<P::Delivery>) + Send + 'static,
    ) -> Result<Self, EngineError> {
        // Playback draws Motion Graphics Template instances as their own compositions.
        // A media viewer's one-layer project carries no templates, so skip expansion on open.
        let setup = RenderProjectSetup::from_setup(setup, is_media_viewer, font_book);
        let size = setup.render_size();
        if presenter.size() != size {
            return Err(EngineError(format!(
                "the presenter's targets are {:?}, the frames are drawn at {size:?}: a frame is drawn into its target \
                 pixel for pixel",
                presenter.size()
            )));
        }
        let frames = setup.project.length_in_frames();
        if frames <= 0 {
            return Err(EngineError("a project of no frames".into()));
        }
        let gop_config = if is_media_viewer && budget.video_frame_cache_bytes > 0 {
            viewer_gop_config(&setup, size, frames as usize, presenter.format(), budget)
        } else {
            None
        };
        let gop_state = gop_config
            .as_ref()
            .map(|cfg| gop_cache::new_shared_state(cfg.max_bytes));
        let producer_gop = gop_config.zip(gop_state.clone());
        if let Some(provider) = &setup.stage_provider {
            let working =
                crate::kits::working_format_for(&gpu.device, setup.project.working_format);
            provider.prewarm_gpu_stages(&gpu.device, working::texture_format(working), PICTURE);
        }
        let plan = setup.project.audio().ok().map(Arc::new);
        let audio = plan.clone().map(|plan| match sink {
            AudioSink::Device => AudioOutput::spawn(plan, setup.files.clone()),
            AudioSink::Headless => AudioOutput::spawn_headless(plan, setup.files.clone()),
        });
        let audio_doc = (
            plan.unwrap_or_else(|| Arc::new(silent_plan(&setup.project))),
            setup.files.clone(),
        );
        let ram_cache = (presenter.format() == wgpu::TextureFormat::Bgra8Unorm).then(|| {
            let mut cache = PreviewRamCache::new(budget.ram_cache_bytes);
            cache.configure(
                size.0,
                size.1,
                setup.project.visual_frame_hashes(size, &setup.files),
            );
            Arc::new(Mutex::new(cache))
        });
        let mut playback = Self::start_with_scopes_and_audio(
            gpu,
            size,
            frames as usize,
            presenter,
            scope_presenter,
            audio,
            ram_cache,
            on_frame,
            on_scope,
            move |gpu,
                  presenter,
                  scope_presenter,
                  messages,
                  deliveries,
                  ready,
                  shared,
                  ram_cache,
                  ram_state,
                  readback_pool| {
                produce_project(
                    gpu,
                    setup,
                    color_spaces,
                    budget,
                    producer_gop,
                    presenter,
                    scope_presenter,
                    messages,
                    deliveries,
                    ready,
                    shared,
                    ram_cache,
                    ram_state,
                    readback_pool,
                )
            },
        )?;
        playback.sink = sink;
        playback.gop_state = gop_state;
        *playback
            .audio_doc
            .get_mut()
            .unwrap_or_else(|e| e.into_inner()) = Some(audio_doc);
        Ok(playback)
    }

    fn start(
        gpu: Gpu,
        size: (u32, u32),
        frames: usize,
        presenter: P,
        on_frame: impl FnMut(Delivered<P::Delivery>) + Send + 'static,
        produce: impl FnOnce(
            Gpu,
            &Mutex<P>,
            mpsc::Receiver<Message>,
            mpsc::Sender<Delivery>,
            mpsc::Sender<Result<(), EngineError>>,
            &Shared,
        ) + Send
        + 'static,
    ) -> Result<Self, EngineError> {
        Self::start_with_scopes_and_audio(
            gpu,
            size,
            frames,
            presenter,
            None,
            None,
            None,
            on_frame,
            |_| {},
            move |gpu,
                  presenter,
                  _scope_presenter,
                  messages,
                  deliveries,
                  ready,
                  shared,
                  _ram_cache,
                  _ram_state,
                  _readback_pool| {
                produce(gpu, presenter, messages, deliveries, ready, shared)
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn start_with_scopes_and_audio(
        gpu: Gpu,
        size: (u32, u32),
        frames: usize,
        presenter: P,
        scope_presenter: Option<P>,
        audio: Option<AudioOutput>,
        ram_cache: Option<Arc<Mutex<PreviewRamCache>>>,
        on_frame: impl FnMut(Delivered<P::Delivery>) + Send + 'static,
        on_scope: impl FnMut(ScopeDelivered<P::Delivery>) + Send + 'static,
        produce: impl FnOnce(
            Gpu,
            &Mutex<P>,
            Option<&Mutex<P>>,
            mpsc::Receiver<Message>,
            mpsc::Sender<Delivery>,
            mpsc::Sender<Result<(), EngineError>>,
            &Shared,
            Option<Arc<Mutex<PreviewRamCache>>>,
            Arc<Mutex<RamPreviewTracker>>,
            Arc<Mutex<Vec<wgpu::Buffer>>>,
        ) + Send
        + 'static,
    ) -> Result<Self, EngineError> {
        let presenter = Arc::new(Mutex::new(presenter));
        let scope_presenter = scope_presenter.map(|p| Arc::new(Mutex::new(p)));
        let shared = Arc::new(Shared::default());
        let ram_state = Arc::new(Mutex::new(RamPreviewTracker::default()));
        let readback_pool = Arc::new(Mutex::new(Vec::<wgpu::Buffer>::new()));
        let (message_tx, message_rx) = mpsc::channel();
        let (delivery_tx, delivery_rx) = mpsc::channel::<Delivery>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), EngineError>>();
        let mut threads = Vec::new();
        {
            let device = gpu.device.clone();
            let presenter = presenter.clone();
            let scope_presenter = scope_presenter.clone();
            let shared = shared.clone();
            let del_ram_cache = ram_cache.clone();
            let del_ram_state = ram_state.clone();
            let del_readback_pool = readback_pool.clone();
            let running = Running::new();
            threads.push(
                std::thread::Builder::new()
                    .name("engine delivery".into())
                    .spawn(move || {
                        let _running = running;
                        editor_media::thread::mark_playback();
                        let mut ctx = DeliveryTarget {
                            device: &device,
                            presenter: &presenter,
                            scope_presenter: scope_presenter.as_deref(),
                            shared: &shared,
                            ram_cache: del_ram_cache.as_ref(),
                            ram_state: Some(&del_ram_state),
                            readback_pool: Some(&del_readback_pool),
                            on_frame,
                            on_scope,
                        };
                        for job in &delivery_rx {
                            let keep_going = handle_delivery(job, &mut ctx, |dev, sub| {
                                dev.poll(wgpu::PollType::Wait {
                                    submission_index: Some(sub.clone()),
                                    timeout: None,
                                })
                                .map(|_| ())
                                .map_err(|e| e.to_string())
                            });
                            if !keep_going {
                                while let Ok(rem) = delivery_rx.try_recv() {
                                    cancel_delivery_slot(
                                        rem,
                                        &presenter,
                                        scope_presenter.as_deref(),
                                        &shared,
                                    );
                                }
                                break;
                            }
                        }
                    })
                    .map_err(|e| EngineError(format!("the delivery thread: {e}")))?,
            );
        }
        {
            let presenter = presenter.clone();
            let scope_presenter = scope_presenter.clone();
            let shared = shared.clone();
            let prod_ram_cache = ram_cache.clone();
            let prod_ram_state = ram_state.clone();
            let prod_readback_pool = readback_pool.clone();
            let running = Running::new();
            threads.push(
                std::thread::Builder::new()
                    .name("engine producer".into())
                    .spawn(move || {
                        let _running = running;
                        editor_media::thread::mark_playback();
                        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            produce(
                                gpu,
                                &presenter,
                                scope_presenter.as_deref(),
                                message_rx,
                                delivery_tx,
                                ready_tx,
                                &shared,
                                prod_ram_cache,
                                prod_ram_state,
                                prod_readback_pool,
                            )
                        }));
                        if let Err(panic) = run {
                            shared.fail(format!("the producer panicked: {}", panic_text(&*panic)));
                        }
                    })
                    .map_err(|e| EngineError(format!("the producer thread: {e}")))?,
            );
        }
        let failed = match ready_rx.recv() {
            Ok(Ok(())) => {
                return Ok(Self {
                    requests: Mutex::new((0, message_tx)),
                    threads,
                    presenter,
                    shared,
                    audio: Mutex::new(audio),
                    monitor: Mutex::new((1.0, false)),
                    audio_sync_deferred: AtomicBool::new(false),
                    armed_audio: Mutex::new(None),
                    ram_cache,
                    ram_state,
                    frames: AtomicUsize::new(frames),
                    size,
                    sink: AudioSink::Device,
                    audio_doc: Mutex::new(None),
                    reverse_audio: Mutex::new(None),
                    gop_state: None,
                });
            }
            Ok(Err(e)) => e,
            Err(_) => EngineError(
                shared
                    .failure
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
                    .unwrap_or_else(|| "the producer stopped while opening the clip".into()),
            ),
        };
        drop(message_tx);
        for thread in threads {
            let _ = thread.join();
        }
        Err(failed)
    }

    pub fn set_audio_sync_deferred(&self, deferred: bool) {
        self.audio_sync_deferred.store(deferred, Ordering::Release);
    }

    pub fn start_audio_for_request(&self, request: u64, from_frame: Option<usize>) {
        let mut armed = self.armed_audio.lock().unwrap_or_else(|e| e.into_inner());
        let Some((req, mut span)) = armed.take() else {
            return;
        };
        if req != request {
            if req > request {
                *armed = Some((req, span));
            }
            return;
        }
        drop(armed);
        if let Some(f) = from_frame {
            span.from = f;
        }
        if let Some(audio) = self
            .audio
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            audio.play_span(&span);
        }
    }

    pub fn cache_status(&self) -> RamCacheStatus {
        let (state, origin, end, cursor) = {
            let st = self.ram_state.lock().unwrap_or_else(|e| e.into_inner());
            (st.state, st.origin, st.end, st.cursor)
        };
        if let Some(cache_arc) = &self.ram_cache
            && let Ok(cache) = cache_arc.lock()
        {
            return RamCacheStatus {
                version: cache.version(),
                ranges: cache.cached_ranges(),
                bytes: cache.total_bytes(),
                max_bytes: cache.max_bytes(),
                total_frames: cache.total_frames(),
                ram_preview_state: state,
                ram_preview_origin: origin,
                ram_preview_end: end,
                ram_preview_cursor: cursor,
            };
        }
        RamCacheStatus {
            version: 0,
            ranges: Vec::new(),
            bytes: 0,
            max_bytes: 0,
            total_frames: self.frames(),
            ram_preview_state: state,
            ram_preview_origin: origin,
            ram_preview_end: end,
            ram_preview_cursor: cursor,
        }
    }

    pub fn ram_cache_handle(&self) -> Option<Arc<Mutex<PreviewRamCache>>> {
        self.ram_cache.clone()
    }

    pub fn clear_ram_cache(&self) {
        if let Ok(mut st) = self.ram_state.lock()
            && st.state != RamPreviewState::Caching
        {
            st.state = RamPreviewState::Idle;
        }
        if let Some(cache_arc) = &self.ram_cache
            && let Ok(mut cache) = cache_arc.lock()
        {
            cache.clear();
        }
    }

    pub fn request(&self, request: Request) -> Result<u64, EngineError> {
        self.send(request, None)
    }

    pub fn request_numbered(&self, request: Request, number: u64) -> Result<(), EngineError> {
        self.send(request, Some(number)).map(|_| ())
    }

    fn send(&self, request: Request, number: Option<u64>) -> Result<u64, EngineError> {
        let total_frames = self.frames.load(Ordering::Relaxed);
        match &request {
            Request::Play { from: n }
            | Request::PlaySpan(Span { from: n, .. })
            | Request::Seek(n)
            | Request::RamPreview { from: n, .. }
                if *n >= total_frames =>
            {
                let msg = format!("the clip has {} frames, not {}", total_frames, n + 1);
                eprintln!("[rust-diag] send_err msg={msg}");
                return Err(EngineError(msg));
            }
            Request::Cached(path) if !path.is_file() => {
                let msg = format!("no pre-render at {}", path.display());
                eprintln!("[rust-diag] send_err msg={msg}");
                return Err(EngineError(msg));
            }
            Request::Reverse { from, speed } => {
                let reason = if *from >= total_frames {
                    Some(format!(
                        "the clip has {} frames, not {}",
                        total_frames,
                        from + 1
                    ))
                } else if !is_reverse_speed(*speed) {
                    Some(format!("a reverse speed of {speed}: 1, 2 or 4"))
                } else if self
                    .audio_doc
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_none()
                {
                    Some("reverse play needs a project playback".to_string())
                } else {
                    None
                };
                if let Some(msg) = reason {
                    eprintln!("[rust-diag] send_err msg={msg}");
                    return Err(EngineError(msg));
                }
            }
            Request::RamPreview { .. } if self.ram_cache.is_none() => {
                return Err(EngineError(
                    "RAM preview is unavailable for this viewport format".into(),
                ));
            }
            _ => {}
        }
        enum AudioAction {
            Play(Span),
            Arm(Span),
            Seek(usize),
            Pause,
        }
        let deferred = self.audio_sync_deferred.load(Ordering::Acquire);
        let audio_action = match &request {
            Request::Play { from } => {
                let span = Span::from(*from);
                if deferred {
                    AudioAction::Arm(span)
                } else {
                    AudioAction::Play(span)
                }
            }
            Request::PlaySpan(span) => {
                if deferred {
                    AudioAction::Arm(span.clone())
                } else {
                    AudioAction::Play(span.clone())
                }
            }
            Request::Seek(n) => AudioAction::Seek(*n),
            Request::Stop
            | Request::Cached(_)
            | Request::RamPreview { .. }
            | Request::Reverse { .. } => AudioAction::Pause,
        };
        let ram_info = match &request {
            Request::RamPreview { from, end } => {
                Some((*from, end.unwrap_or(total_frames).min(total_frames)))
            }
            _ => None,
        };
        let mut requests = self.requests.lock().unwrap_or_else(|e| e.into_inner());
        let number = match number {
            None => requests.0 + 1,
            Some(n) if n > requests.0 => n,
            Some(n) => {
                let msg = format!(
                    "request number {n} after {}: the numbers must grow",
                    requests.0
                );
                eprintln!("[rust-diag] send_err msg={msg}");
                return Err(EngineError(msg));
            }
        };
        // The reverse clock starts before the producer hears of the request, so its first look finds it running; any
        // other request ends a reverse play first.
        let reverse = match &request {
            Request::Reverse { from, speed } => Some((*from, *speed)),
            _ => None,
        };
        match reverse {
            Some((from, speed)) => self.start_reverse(from, speed)?,
            None => self.stop_reverse(),
        }
        if requests.1.send(Message::Request(number, request)).is_err() {
            self.stop_reverse();
            eprintln!("[rust-diag] send_err msg=the producer has stopped");
            return Err(EngineError("the producer has stopped".into()));
        }
        requests.0 = number;
        drop(requests);
        if let Some((from, end)) = ram_info {
            if let Ok(mut st) = self.ram_state.lock() {
                st.request = number;
                st.state = RamPreviewState::Caching;
                st.origin = from;
                st.end = end;
                st.cursor = from;
            }
            if let Some(cache_arc) = &self.ram_cache
                && let Ok(mut cache) = cache_arc.lock()
            {
                cache.bump_version();
            }
        }
        match audio_action {
            AudioAction::Arm(span) => {
                let from = span.from;
                *self.armed_audio.lock().unwrap_or_else(|e| e.into_inner()) = Some((number, span));
                if let Some(audio) = self
                    .audio
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                {
                    audio.pause();
                    audio.seek_frame(from);
                }
            }
            AudioAction::Play(span) => {
                *self.armed_audio.lock().unwrap_or_else(|e| e.into_inner()) = None;
                if let Some(audio) = self
                    .audio
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                {
                    audio.play_span(&span);
                }
            }
            AudioAction::Seek(n) => {
                *self.armed_audio.lock().unwrap_or_else(|e| e.into_inner()) = None;
                if let Some(audio) = self
                    .audio
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                {
                    audio.seek_frame(n);
                }
            }
            AudioAction::Pause => {
                *self.armed_audio.lock().unwrap_or_else(|e| e.into_inner()) = None;
                if let Some(audio) = self
                    .audio
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                {
                    audio.pause();
                }
            }
        }
        Ok(number)
    }

    pub fn update(
        &self,
        revision: u64,
        project: Project,
        files: HashMap<String, PathBuf>,
    ) -> Result<(), EngineError> {
        let project = project.into_render();
        let len = project.length_in_frames();
        if len > 0 {
            self.frames.store(len as usize, Ordering::Relaxed);
        }
        let audio_plan = project.audio();
        let silent = audio_plan.is_err().then(|| silent_plan(&project));
        self.requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .1
            .send(Message::Document(
                revision,
                Box::new(project),
                files.clone(),
            ))
            .map_err(|_| EngineError("the playback has stopped".into()))?;
        let doc_plan = match (&audio_plan, silent) {
            (Ok(plan), _) => Arc::new(plan.clone()),
            (Err(_), Some(silent)) => Arc::new(silent),
            (Err(_), None) => Arc::new(AudioPlan {
                fps: 30.0,
                rate: Rate::new(30, 1),
                duration_in_frames: 0,
                master_db: 0.0,
                bus_audio_eq: None,
                clips: Vec::new(),
                transitions: Vec::new(),
                strips: Vec::new(),
            }),
        };
        {
            let mut doc = self.audio_doc.lock().unwrap_or_else(|e| e.into_inner());
            if doc.is_some() {
                *doc = Some((Arc::clone(&doc_plan), files.clone()));
                if let Some(reverse) = self
                    .reverse_audio
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                {
                    reverse.update(doc_plan, files.clone());
                }
            }
        }
        let mut audio_guard = self.audio.lock().unwrap_or_else(|e| e.into_inner());
        match audio_plan {
            Ok(plan) => {
                if let Some(audio) = audio_guard.as_ref() {
                    audio.update(Arc::new(plan), files);
                } else {
                    let spawned = match self.sink {
                        AudioSink::Device => AudioOutput::spawn(Arc::new(plan), files),
                        AudioSink::Headless => AudioOutput::spawn_headless(Arc::new(plan), files),
                    };
                    let (vol, muted) = *self.monitor.lock().unwrap_or_else(|e| e.into_inner());
                    spawned.set_monitor(vol, muted);
                    *audio_guard = Some(spawned);
                }
            }
            Err(_) => {
                if let Some(audio) = audio_guard.as_ref() {
                    audio.pause();
                }
            }
        }
        Ok(())
    }

    pub fn release(&self, slot: usize, generation: u64) {
        let _ = self
            .requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .1
            .send(Message::Release(slot, generation));
    }

    pub fn set_proxies(&self, proxies: HashMap<String, PathBuf>) -> Result<(), EngineError> {
        self.requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .1
            .send(Message::Proxies(proxies))
            .map_err(|_| EngineError("the playback has stopped".into()))
    }

    pub fn configure_scopes(&self, config: ScopeConfig) {
        let _ = self
            .requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .1
            .send(Message::ConfigureScopes(config));
    }

    pub fn release_scope(&self, slot: usize, generation: u64) {
        let _ = self
            .requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .1
            .send(Message::ReleaseScope(slot, generation));
    }

    pub fn set_monitor_audio(&self, volume: f32, muted: bool) {
        *self.monitor.lock().unwrap_or_else(|e| e.into_inner()) = (volume, muted);
        self.shared.reverse.set_monitor(volume, muted);
        if let Some(audio) = self
            .audio
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            audio.set_monitor(volume, muted);
        }
    }

    /// Plays a fader or pan move on a mixer strip before the command that commits it.
    pub fn set_mixer_live(&self, strip_id: &str, volume_db: Option<f64>, pan: Option<f64>) {
        if let Some(audio) = self
            .audio
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            audio.set_live(strip_id, volume_db, pan);
        }
    }

    /// Lets go of a live mixer move.
    pub fn release_mixer_live(&self, strip_id: &str) {
        if let Some(audio) = self
            .audio
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            audio.release_live(strip_id);
        }
    }

    /// The audio clock: the reverse playhead while a reverse play runs, else the forward output's.
    pub fn audio_telemetry(&self) -> AudioTelemetry {
        if self.shared.reverse.is_running() {
            let mut telemetry = self.shared.reverse.telemetry();
            let manual = self
                .shared
                .reverse_manual
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if manual.enabled
                && let Some(frame) = manual.frame
            {
                let sample =
                    crate::reverse_audio::frame_to_sample(frame, self.shared.reverse.fps());
                telemetry.frame = frame;
                telemetry.sample_position = sample;
                telemetry.time_seconds =
                    sample as f64 / f64::from(crate::audio_mixer::AUDIO_MIX_RATE);
            }
            return telemetry;
        }
        self.audio
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|audio| audio.telemetry())
            .unwrap_or_default()
    }

    /// Enables deterministic reverse frame stepping (used by tests to drive reverse playback without
    /// wall-clock timing races while still running the real reverse audio mixer).
    pub fn enable_deterministic_reverse(&self) {
        let mut manual = self
            .shared
            .reverse_manual
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        manual.enabled = true;
        manual.frame = None;
        manual.idle = true;
        self.shared.reverse_manual_cv.notify_all();
    }

    /// Advances a deterministic reverse session to `frame` (`Some(n)`), or finishes it (`None`).
    pub fn step_reverse(&self, frame: Option<usize>) {
        if frame.is_none() {
            self.shared.reverse.stop();
        }
        let mut manual = self
            .shared
            .reverse_manual
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        manual.frame = frame;
        if frame.is_some() {
            manual.idle = false;
        }
        self.shared.reverse_manual_cv.notify_all();
    }

    /// Waits until reverse playback has stopped and the producer has exited reverse mode.
    pub fn wait_reverse_stopped(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut manual = self
            .shared
            .reverse_manual
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        while self.shared.reverse.is_running() || (manual.enabled && !manual.idle) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            let (guard, _) = self
                .shared
                .reverse_manual_cv
                .wait_timeout(manual, left)
                .unwrap_or_else(|e| e.into_inner());
            manual = guard;
        }
        true
    }

    /// Updates the 3D multi-camera view preset (`ActiveCamera`, `Top`, `Front`, `CustomView1`..`3`)
    /// and wireframe/frustum overlays for live 3D playback.
    pub fn set_camera_view(&self, options: Scene3dViewOptions) -> Result<(), EngineError> {
        let requests = self.requests.lock().unwrap_or_else(|e| e.into_inner());
        requests
            .1
            .send(Message::CameraView(options))
            .map_err(|_| EngineError("the producer has stopped".into()))
    }

    /// Enables or disables live multicam grid compositing (`2x2` / `3x3`) for the multicam viewport stream.
    pub fn set_multicam_view(&self, layout: Option<MulticamGridLayout>) -> Result<(), EngineError> {
        let requests = self.requests.lock().unwrap_or_else(|e| e.into_inner());
        requests
            .1
            .send(Message::MulticamView(layout))
            .map_err(|_| EngineError("the producer has stopped".into()))
    }

    /// Snapshot of this viewer's decoded GOP cache statistics (zeros for non-viewer playbacks).
    pub fn gop_cache_stats(&self) -> gop_cache::ViewerGopStats {
        self.gop_state
            .as_ref()
            .map(gop_cache::stats_of)
            .unwrap_or_default()
    }

    pub fn frames(&self) -> usize {
        self.frames.load(Ordering::Relaxed)
    }

    /// Whether a reverse play is running (it ends at frame 0, on any other request, or on [`Playback::stop_reverse`]).
    pub fn reverse_active(&self) -> bool {
        self.shared.reverse.is_running()
    }

    fn start_reverse(&self, from: usize, speed: u32) -> Result<(), EngineError> {
        let mut reverse = self.reverse_audio.lock().unwrap_or_else(|e| e.into_inner());
        if reverse.is_none() {
            let Some((plan, files)) = self
                .audio_doc
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
            else {
                return Err(EngineError("reverse play needs a project playback".into()));
            };
            let headless = matches!(self.sink, AudioSink::Headless);
            *reverse = Some(
                ReverseAudio::spawn(Arc::clone(&self.shared.reverse), plan, files, headless)
                    .map_err(EngineError)?,
            );
        }
        {
            let mut manual = self
                .shared
                .reverse_manual
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if manual.enabled {
                manual.frame = Some(from);
                manual.idle = false;
                self.shared.reverse_manual_cv.notify_all();
            }
        }
        if let Some(reverse) = reverse.as_ref() {
            reverse.start(from, speed);
        }
        Ok(())
    }

    /// Ends a reverse play where its playhead is; the producer holds the last frame it drew.
    pub fn stop_reverse(&self) {
        if self.shared.reverse.is_running() {
            self.shared.reverse.stop();
        }
        let mut manual = self
            .shared
            .reverse_manual
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if manual.enabled {
            manual.frame = None;
            self.shared.reverse_manual_cv.notify_all();
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn held(&self) -> usize {
        self.presenter
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .held()
    }

    pub fn reseeks(&self) -> usize {
        self.shared.reseeks.load(Ordering::Relaxed)
    }

    pub fn total_reseeks(&self) -> usize {
        self.shared.total_reseeks.load(Ordering::Relaxed)
    }

    pub fn release_errors(&self) -> usize {
        self.shared.release_errors.load(Ordering::Relaxed)
    }

    pub fn failure(&self) -> Option<String> {
        self.shared
            .failure
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Structured diagnostic when the project's colour management config could not be loaded and
    /// playback fell back to unmanaged rendering (`None` when colour management is off or active).
    pub fn color_warning(&self) -> Option<ColorConfigWarning> {
        self.shared
            .color_warning
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

struct Stages {
    importer: Importer,
    to_code: YuvToLinear,
    reduce: Reduce,
    flow_raw: OpticalFlow,
    flow_staged: OpticalFlow,
    blur: VectorBlur,
    stage: Option<Box<dyn ClipStage>>,
}

impl Stages {
    fn new(
        gpu: &Gpu,
        stage: Option<Box<dyn ClipStage>>,
        raw_size: (u32, u32),
        staged_size: (u32, u32),
    ) -> Result<Self, EngineError> {
        let size = |s: (u32, u32)| FlowSize {
            width: s.0,
            height: s.1,
        };
        let device = &gpu.device;
        let half = WorkingFormat::Float16;
        let flow_staged = OpticalFlow::new(device, half, size(staged_size), FlowDetail::Normal);
        Ok(Self {
            importer: Importer::new(gpu).map_err(|e| EngineError(format!("the importer: {e}")))?,
            to_code: YuvToLinear::new(device, half),
            reduce: Reduce::new(device, PICTURE),
            flow_raw: OpticalFlow::new(device, half, size(raw_size), FlowDetail::Normal),
            blur: VectorBlur::new(device, half, size(staged_size), flow_staged.flow_size),
            flow_staged,
            stage,
        })
    }

    fn passes<'a>(&'a self, gpu: &'a Gpu) -> Passes<'a> {
        Passes {
            gpu,
            importer: &self.importer,
            to_code: &self.to_code,
            reduce: &self.reduce,
            stage: self.stage.as_deref(),
            flow_raw: &self.flow_raw,
            flow_staged: &self.flow_staged,
            blur: &self.blur,
        }
    }
}

pub trait Maker {
    fn render(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        n: usize,
        picture: &wgpu::Texture,
    ) -> Result<(), EngineError>;
    fn submitted(&mut self, queue: &wgpu::Queue);
    fn on_cache_hit(&mut self) {}
    fn abandoned(&mut self, queue: &wgpu::Queue);
    fn reseeks(&self) -> usize;
    fn update(
        &mut self,
        _revision: u64,
        _project: RenderProject,
        _files: HashMap<String, PathBuf>,
    ) -> Result<(), EngineError> {
        Err(EngineError("a clip's playback takes no document".into()))
    }
    fn set_proxies(&mut self, _proxies: HashMap<String, PathBuf>) {}
    fn set_camera_view(&mut self, _options: Scene3dViewOptions) {}
    fn set_multicam_view(&mut self, _layout: Option<MulticamGridLayout>) {}
    fn reprioritize_stage_prewarms(&mut self, _playhead: i64) {}
    fn ram_hashes(&self) -> Option<Vec<u64>> {
        None
    }
    fn revision(&self) -> u64 {
        0
    }
    /// What the pictures it renders hold, for the blit into an extended-range presenter.
    fn presentation(&self) -> Presentation {
        Presentation::Sdr
    }
}

struct ClipMaker<'a> {
    player: Player<'a>,
    plans: Vec<FramePlan>,
}

impl Maker for ClipMaker<'_> {
    fn render(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        n: usize,
        picture: &wgpu::Texture,
    ) -> Result<(), EngineError> {
        self.player
            .render(encoder, &self.plans[n], picture)
            .map(|_| ())
    }

    fn submitted(&mut self, queue: &wgpu::Queue) {
        for lease in self.player.leases() {
            lease.retire(queue);
        }
    }

    fn abandoned(&mut self, _queue: &wgpu::Queue) {
        self.player.abandon();
    }

    fn reseeks(&self) -> usize {
        self.player.reseeks
    }
}

struct ProjectMaker<'a> {
    gpu: &'a Gpu,
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    /// The kits the playback opened with, and those compiled when the project switched to the other working format.
    kits: &'a ProjectKits,
    switched: Option<Box<ProjectKits>>,
    color_spaces: Arc<ColorSpaceRegistry>,
    texture_pool_bytes: u64,
    videos: &'a Videos<'a>,
    retime: crate::retime::RetimePasses,
    node_cache: TwoTierNodeCache,
    lotties: LottieKit,
    stage_provider: Option<Arc<dyn ClipStageProvider>>,
    last_prewarms: Vec<VideoStagePrewarm>,
    last_prewarm_playhead: i64,
    project: RenderProject,
    revision: u64,
    pictures: HashMap<String, (Picture, (u32, u32))>,
    picture_paths: HashMap<String, PathBuf>,
    offline_slate: (Rc<Picture>, (u32, u32)),
    size: (u32, u32),
    /// The project's colour management, rebuilt when its settings change.
    color: Option<Arc<ColorKit>>,
    /// The last colour management settings that failed to load, so playback stays in unmanaged
    /// fallback without retrying or re-logging on every update until the settings change.
    failed_color: Option<editor_core::project::ColorManagement>,
    /// Shared playback diagnostics (receives structured colour-config fallback warnings).
    shared: Option<&'a Shared>,
    /// What a colour-managed project's frames are rendered for: PQ when the viewport shows HDR and the config has a
    /// PQ display, else the project's SDR display.
    output: OutputTarget,
    /// The viewport shows extended range (a `Rgba16Float` presenter), so a colour-managed project renders PQ for it.
    hdr_view: bool,
    /// Active 3D multi-camera view options (`ActiveCamera` by default).
    camera_view: Scene3dViewOptions,
    /// When `Some`, renders the active multicam sequence as a 2x2 or 3x3 grid via `render_multicam_grid_into`.
    multicam_layout: Option<MulticamGridLayout>,
}

impl ProjectMaker<'_> {
    /// Keeps the colour kit in step with the project's colour management: a colour-managed project decodes PQ and
    /// HLG video to its own codes where the config takes them, so the retimed frames it staged are dropped.
    ///
    /// If the configured OCIO config cannot be loaded (e.g. a missing custom `.ocio` on another machine),
    /// playback falls back cleanly to unmanaged rendering and records a structured [`ColorConfigWarning`]
    /// instead of blocking project open or frame delivery.
    fn sync_color(&mut self) -> Result<(), EngineError> {
        let wanted = self.project.color_management.as_ref();
        if self.color.as_ref().map(|k| k.settings()) == wanted
            && (wanted.is_some() || self.failed_color.is_none())
        {
            return Ok(());
        }
        if wanted.is_some() && self.failed_color.as_ref() == wanted {
            return Ok(());
        }
        let (kit, failed, warning) = match wanted {
            None => (None, None, None),
            Some(settings) => match ColorKit::new(self.device, settings) {
                Ok(kit) => (Some(Arc::new(kit)), None, None),
                Err(reason) => {
                    eprintln!(
                        "[color] falling back to unmanaged rendering for `{}`: {reason}",
                        settings.config
                    );
                    (
                        None,
                        Some(settings.clone()),
                        Some(ColorConfigWarning {
                            config: settings.config.clone(),
                            working_space: settings.working_space.clone(),
                            reason,
                        }),
                    )
                }
            },
        };
        if let Some(shared) = self.shared {
            shared.set_color_warning(warning);
        }
        let accepts = |signal| {
            kit.as_ref()
                .is_some_and(|k: &Arc<ColorKit>| k.accepts(signal))
        };
        self.videos
            .set_hdr_signals(accepts(Signal::Pq), accepts(Signal::Hlg));
        self.retime = crate::retime::RetimePasses::for_preview(self.kits().working);
        self.output = match &kit {
            Some(kit) if self.hdr_view && kit.renders(OutputTarget::Pq) => OutputTarget::Pq,
            _ => OutputTarget::Sdr,
        };
        self.color = kit;
        self.failed_color = failed;
        Ok(())
    }
}

impl Maker for ProjectMaker<'_> {
    fn render(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        n: usize,
        picture: &wgpu::Texture,
    ) -> Result<(), EngineError> {
        let kits = self.kits();
        kits.compositor.pool().advance_frame();
        if let Some(layout) = self.multicam_layout
            && self.try_render_multicam(encoder, n as i64, picture, layout, &kits.compositor)?
        {
            self.prewarm_upcoming_clips(n as i64);
            return Ok(());
        }
        let videos = self.videos;
        let frames =
            |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
        let frame_from_path =
            |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &std::path::Path, t: f64| {
                videos.frame_from_path(e, l, k, p, t)
            };
        let orig_path = |m: &str| videos.original_path(m);
        let resolved_path = |m: &str| videos.resolved_path(m);
        let kit = VideoKit {
            frames: &frames,
            frame_from_path: Some(&frame_from_path),
            original_path: Some(&orig_path),
            resolved_path: Some(&resolved_path),
            stages: self.stage_provider.as_deref(),
            queue: Some(self.queue),
            retime: Some(&self.retime),
        };
        let pictures = &self.pictures;
        let offline = (self.offline_slate.0.as_ref(), self.offline_slate.1);
        let picture_of = |id: &str| pictures.get(id).map(|(p, s)| (p, *s)).or(Some(offline));
        let color_ref = self.color.as_deref();
        let effect_plan = |fx: &[editor_core::effects::Effect], w: f64, h: f64, t: f64| {
            crate::kits::plan_effects_for_color(color_ref, fx, w, h, t)
        };
        let effects = kits.effects.kit_with_plan(&effect_plan);
        let texts = kits.texts.kit(self.queue);
        let transitions = kits.transitions.kit();
        let lotties = &self.lotties;
        let lottie_frames =
            |id: &str, timing: &LottieTiming, local: i64, fps: f64, size: (u32, u32)| {
                lotties.frame(self.device, self.queue, id, timing, local, fps, size)
            };
        let mut media_paths = self.picture_paths.clone();
        media_paths.extend(self.videos.original_files_snapshot());
        crate::color_kit::insert_color_config_path(&self.project, &mut media_paths);
        let drawer = FrameDrawer {
            device: self.device,
            queue: Some(self.queue),
            compositor: &kits.compositor,
            format: PICTURE,
            project: &self.project,
            pictures: &picture_of,
            place: &place,
            text: Some(&texts),
            lottie: Some(&lottie_frames),
            transitions: Some(&transitions),
            effects: Some(&effects),
            pin: Some(&kits.pin),
            video: Some(&kit),
            media_paths: Some(&media_paths),
            node_cache: Some(&self.node_cache),
            color: self.color.as_deref(),
        };
        let (placed, _) = drawer
            .layers_with_passes(
                encoder,
                n as i64,
                self.size,
                false,
                self.camera_view,
                Some(&kits.passes),
            )
            .map_err(EngineError)?;
        let layers = drawer.resolve(&placed).map_err(EngineError)?;
        drawer
            .composite_frame(encoder, picture, &layers, self.output)
            .map_err(EngineError)?;
        self.prewarm_upcoming_clips(n as i64);
        Ok(())
    }

    fn submitted(&mut self, queue: &wgpu::Queue) {
        self.videos.retire(queue);
        let _ = self.node_cache.flush_pending_disk_writes(self.device);
        let pool = self.kits().compositor.pool();
        pool.advance_frame();
        pool.trim_stale(2);
    }

    fn on_cache_hit(&mut self) {
        self.videos.retire(self.queue);
        let pool = self.kits().compositor.pool();
        pool.advance_frame();
        pool.trim_stale(2);
    }

    fn abandoned(&mut self, _queue: &wgpu::Queue) {
        self.node_cache.clear_vram();
        self.lotties.clear_frames();
        self.videos.abandon();
    }

    fn reseeks(&self) -> usize {
        self.videos.seeks()
    }

    fn update(
        &mut self,
        revision: u64,
        project: RenderProject,
        files: HashMap<String, PathBuf>,
    ) -> Result<(), EngineError> {
        if (project.width, project.height) != (self.project.width, self.project.height) {
            return Err(EngineError(format!(
                "the project's size changed from {}x{} to {}x{}: a playback is opened again for that",
                self.project.width, self.project.height, project.width, project.height
            )));
        }
        if project.working_format != self.project.working_format {
            self.switch_working_format(project.working_format)?;
        }

        let files_empty = files.is_empty();
        let mut video_files = HashMap::new();
        let mut seen_pictures = HashSet::new();
        for (id, file) in files {
            if editor_media::picture::is_picture(&file) {
                seen_pictures.insert(id.clone());
                if self.picture_paths.get(&id) == Some(&file) && self.pictures.contains_key(&id) {
                    continue;
                }
                if let Ok((rgba, dim)) = editor_media::picture::read_png(&file) {
                    let pic = Picture::upload(self.device, self.queue, &rgba, dim);
                    self.pictures.insert(id.clone(), (pic, dim));
                    self.picture_paths.insert(id, file);
                } else {
                    self.pictures.remove(&id);
                    self.picture_paths.remove(&id);
                }
            } else {
                self.pictures.remove(&id);
                self.picture_paths.remove(&id);
                video_files.insert(id, file);
            }
        }
        let removed: Vec<String> = self
            .picture_paths
            .keys()
            .filter(|id| {
                !seen_pictures.contains(*id) && !(files_empty && project.media.contains_key(*id))
            })
            .cloned()
            .collect();
        for id in removed {
            self.picture_paths.remove(&id);
            self.pictures.remove(&id);
        }
        self.lotties.add_files(&video_files);
        self.videos.add_files(video_files);
        if let Some(provider) = &self.stage_provider {
            let prewarms = collect_stage_prewarms(
                &project,
                &self.videos.original_files_snapshot(),
                self.last_prewarm_playhead,
            );
            if prewarms != self.last_prewarms {
                if !prewarms.is_empty() {
                    provider.prewarm_video_stages(&prewarms);
                }
                self.last_prewarms = prewarms;
            }
        }
        self.project = project;
        self.revision = revision;
        self.sync_color()
    }

    fn set_proxies(&mut self, proxies: HashMap<String, PathBuf>) {
        self.node_cache.clear_vram();
        self.videos.set_proxies(proxies);
    }

    fn set_camera_view(&mut self, options: Scene3dViewOptions) {
        self.camera_view = options;
    }

    fn set_multicam_view(&mut self, layout: Option<MulticamGridLayout>) {
        self.multicam_layout = layout;
    }

    fn reprioritize_stage_prewarms(&mut self, playhead: i64) {
        self.last_prewarm_playhead = playhead;
        let Some(provider) = &self.stage_provider else {
            return;
        };
        let prewarms = collect_stage_prewarms(
            &self.project,
            &self.videos.original_files_snapshot(),
            playhead,
        );
        if prewarms != self.last_prewarms {
            if !prewarms.is_empty() {
                provider.prewarm_video_stages(&prewarms);
            }
            self.last_prewarms = prewarms;
        }
    }

    fn ram_hashes(&self) -> Option<Vec<u64>> {
        let mut effective_media = self.picture_paths.clone();
        for (id, path) in self.videos.original_files_snapshot() {
            effective_media.insert(id, path);
        }
        for (id, path) in self.videos.proxies_snapshot() {
            effective_media.insert(id, path);
        }
        Some(
            self.project
                .visual_frame_hashes(self.size, &effective_media),
        )
    }

    fn revision(&self) -> u64 {
        self.revision
    }
    fn presentation(&self) -> Presentation {
        match (&self.color, self.output) {
            (Some(kit), OutputTarget::Pq) => Presentation::Pq {
                white_nits: kit.hdr_white_nits(),
            },
            _ => Presentation::Sdr,
        }
    }
}

impl ProjectMaker<'_> {
    fn kits(&self) -> &ProjectKits {
        self.switched.as_deref().unwrap_or(self.kits)
    }

    /// Draws the project's next frames in `requested` (or half float where the adapter cannot filter 32-bit float),
    /// compiling the other format's kits once; the playback keeps its half-float canvas either way.
    fn switch_working_format(&mut self, requested: WorkingFormat) -> Result<(), EngineError> {
        let working = crate::kits::working_format_for(self.device, requested);
        if working == self.kits().working {
            return Ok(());
        }
        self.node_cache.clear_vram();
        self.kits().passes.clear_caches();
        self.kits().compositor.pool().clear();
        if working == self.kits.working {
            self.switched = None;
        } else {
            let kits = ProjectKits::compile(self.gpu, self.color_spaces.clone(), working)?;
            kits.compositor
                .pool()
                .set_budget_bytes(self.texture_pool_bytes);
            self.switched = Some(Box::new(kits));
        }
        self.videos.set_working_format(working);
        self.retime = crate::retime::RetimePasses::for_preview(working);
        Ok(())
    }

    fn try_render_multicam(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: i64,
        picture: &wgpu::Texture,
        layout: MulticamGridLayout,
        compositor: &Compositor,
    ) -> Result<bool, EngineError> {
        let draws = self.project.timeline.draws_at(frame);
        let mut active_mc = None;
        for draw in draws {
            if let editor_core::project::Draw::Layer(layer) = draw
                && let Ok(Some(mc)) = editor_core::multicam::MulticamSequence::from_layer_metadata(
                    layer.metadata.as_ref(),
                )
            {
                active_mc = Some((layer, mc));
                break;
            }
        }
        let Some((layer, mc)) = active_mc else {
            return Ok(false);
        };
        let active_angle = mc.active_angle_at(frame);
        let effective_layout = if mc.angles.len() > layout.capacity() {
            MulticamGridLayout::for_angle_count(mc.angles.len())
        } else {
            layout
        };
        let spec = MulticamGridSpec::new(effective_layout, self.size, active_angle);
        let fps = self.project.fps.max(1.0);
        let local_frame = (frame - layer.from).max(0);
        let mut decoded: Vec<(usize, Rc<Picture>, (u32, u32))> = Vec::new();
        for (idx, angle) in mc
            .angles
            .iter()
            .take(effective_layout.capacity())
            .enumerate()
        {
            let angle_frame = (local_frame + angle.sync_offset_frames).max(0);
            let seconds = (angle_frame as f64) / fps;
            let key = format!("multicam:{}:{idx}", layer.id);
            if let Ok(Some(vf)) = self.videos.frame(encoder, &key, &angle.media_id, seconds) {
                decoded.push((idx, vf.picture, vf.size));
            } else if let Some((pic, sz)) = self.pictures.get(&angle.media_id) {
                decoded.push((idx, Rc::new(pic.clone()), *sz));
            }
        }
        let angle_frames: Vec<MulticamAngleFrame<'_>> = decoded
            .iter()
            .map(|(idx, pic, sz)| MulticamAngleFrame {
                angle_index: *idx,
                picture: pic.as_ref(),
                source_size: *sz,
            })
            .collect();
        render_multicam_grid_into(
            self.device,
            self.queue,
            encoder,
            compositor,
            picture,
            &spec,
            &angle_frames,
        );
        Ok(true)
    }

    fn prewarm_upcoming_clips(&self, frame: i64) {
        let lookahead_frames = (self.project.fps * 3.0).round().max(30.0) as i64;
        let upcoming = self
            .project
            .upcoming_video_clips(frame, lookahead_frames, 2);
        if upcoming.is_empty() {
            return;
        }
        let jobs: Vec<(String, String, f64)> = upcoming
            .into_iter()
            .map(|c| (c.layer_id, c.media_id, c.start_seconds))
            .collect();
        self.videos.prewarm_upcoming(&jobs);
    }
}

fn collect_stage_prewarms(
    project: &Project,
    files: &HashMap<String, PathBuf>,
    playhead: i64,
) -> Vec<VideoStagePrewarm> {
    let project_size = (project.width, project.height);
    project
        .stabilized_clips_from(playhead)
        .into_iter()
        .filter_map(|(media_id, source_fps, settings)| {
            let original_path = files.get(&media_id)?.clone();
            Some(VideoStagePrewarm {
                original_path,
                source_rate: editor_core::time::to_rate(source_fps),
                project_size,
                settings,
            })
        })
        .collect()
}

fn first_source(plan: &FramePlan) -> i64 {
    match plan {
        FramePlan::Frame(i) => *i,
        FramePlan::Vector { jobs, .. } => jobs[0].0,
    }
}

fn produce<P: FramePresenter>(
    gpu: Gpu,
    setup: ClipSetup,
    presenter: &Mutex<P>,
    messages: mpsc::Receiver<Message>,
    deliveries: mpsc::Sender<Delivery>,
    ready: mpsc::Sender<Result<(), EngineError>>,
    shared: &Shared,
) {
    let ClipSetup {
        path,
        playback,
        frames,
        stage,
        raw_size,
        source_rate,
    } = setup;
    let staged_size = stage.as_ref().map_or(raw_size, |s| s.output_size(raw_size));
    let stages = match Stages::new(&gpu, stage, raw_size, staged_size) {
        Ok(stages) => stages,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let opened = Producer::open(
        &gpu,
        &stages,
        Opening {
            path,
            playback,
            frames,
            raw_size,
            staged_size,
            source_rate,
        },
        presenter,
        messages,
        deliveries,
        shared,
    );
    match opened {
        Ok(producer) => {
            if ready.send(Ok(())).is_ok() {
                let _ = producer.run();
            }
        }
        Err(e) => {
            let _ = ready.send(Err(e));
        }
    }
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
    if input_color.is_some()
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

#[allow(clippy::too_many_arguments)]
fn produce_project<P: FramePresenter>(
    gpu: Gpu,
    setup: RenderProjectSetup,
    color_spaces: Arc<ColorSpaceRegistry>,
    budget: MemoryBudget,
    gop: Option<(gop_cache::GopCacheConfig, gop_cache::SharedGopState)>,
    presenter: &Mutex<P>,
    scope_presenter: Option<&Mutex<P>>,
    messages: mpsc::Receiver<Message>,
    deliveries: mpsc::Sender<Delivery>,
    ready: mpsc::Sender<Result<(), EngineError>>,
    shared: &Shared,
    ram_cache: Option<Arc<Mutex<PreviewRamCache>>>,
    ram_state: Arc<Mutex<RamPreviewTracker>>,
    readback_pool: Arc<Mutex<Vec<wgpu::Buffer>>>,
) {
    let importer = match Importer::new(&gpu) {
        Ok(importer) => importer,
        Err(e) => {
            let _ = ready.send(Err(EngineError(format!("the importer: {e}"))));
            return;
        }
    };
    let working = crate::kits::working_format_for(&gpu.device, setup.project.working_format);
    let mut kits = match ProjectKits::take(&gpu, color_spaces.clone(), working) {
        Ok(kits) => kits,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    kits.texts.set_font_book(
        setup
            .font_book
            .clone()
            .unwrap_or_else(|| crate::fonts::BundledFontBook::shared().clone()),
    );
    let presenter_format = presenter.lock().unwrap_or_else(|e| e.into_inner()).format();
    let blit = kits.take_blit(&gpu.device, presenter_format);
    let blit = serve_project(
        &gpu,
        &importer,
        &kits,
        blit,
        color_spaces,
        setup,
        budget,
        gop,
        presenter,
        scope_presenter,
        messages,
        deliveries,
        ready,
        shared,
        ram_cache,
        ram_state,
        readback_pool,
    );
    kits.return_blit(presenter_format, blit);
    kits.park();
}

struct ProjectKits {
    device: wgpu::Device,
    working: WorkingFormat,
    /// Decodes the playback's rendered-frame cache, which holds half-float display frames in either format.
    to_code: YuvToLinear,
    compositor: Compositor,
    pin: PinWarper,
    effects: Effects,
    texts: Texts,
    transitions: Transitions,
    passes: PersistentScenePasses,
    blit_bgra: Option<Blit>,
    blit_rgba: Option<Blit>,
}

/// Kit sets compiled for one device and not in use. A playback takes one instead of compiling its shaders (40 ms on an
/// M4, on the opener's thread) and parks it back when it closes. The program and each media viewer hold one while open.
struct ParkedKits {
    ready: Vec<ProjectKits>,
    /// The device a set is compiling for in the background.
    warming: Option<wgpu::Device>,
}

/// The sets kept back: one per media viewer key.
const PARKED_KIT_SETS: usize = 3;

static PARKED_KITS: Mutex<ParkedKits> = Mutex::new(ParkedKits {
    ready: Vec::new(),
    warming: None,
});
static KITS_PARKED: Condvar = Condvar::new();

fn parked_kits() -> MutexGuard<'static, ParkedKits> {
    PARKED_KITS.lock().unwrap_or_else(|e| e.into_inner())
}

impl ParkedKits {
    /// Keeps only `device`'s sets: one pool serves one device at a time.
    fn keep_for(&mut self, device: &wgpu::Device) {
        self.ready.retain(|kits| kits.device == *device);
    }

    fn park(&mut self, kits: ProjectKits) {
        self.keep_for(&kits.device);
        if self.ready.len() < PARKED_KIT_SETS {
            self.ready.push(kits);
        }
    }

    /// Starts a set compiling for `gpu` on its own thread; `warming` names the device from now on.
    fn refill(&mut self, gpu: &Gpu, color_spaces: &Arc<ColorSpaceRegistry>) {
        let (gpu, color_spaces) = (gpu.clone(), color_spaces.clone());
        self.warming = Some(gpu.device.clone());
        let spawned = std::thread::Builder::new()
            .name("kits-refill".into())
            .spawn(move || {
                let mut warming = Warming(&gpu.device, None);
                match ProjectKits::compile(&gpu, color_spaces, WorkingFormat::Float16) {
                    Ok(kits) => warming.1 = Some(kits),
                    Err(e) => eprintln!("[rust-diag] kits_refill err={e}"),
                }
            });
        if spawned.is_err() {
            self.warming = None;
        }
    }
}

/// Compiles one kit set for `gpu` and parks it, unless one is parked or compiling already.
pub fn prewarm_project_kits(
    gpu: &Gpu,
    color_spaces: Arc<ColorSpaceRegistry>,
) -> Result<(), EngineError> {
    {
        let mut pool = parked_kits();
        pool.keep_for(&gpu.device);
        if pool
            .ready
            .iter()
            .any(|kits| kits.working == WorkingFormat::Float16)
            || pool.warming.as_ref() == Some(&gpu.device)
        {
            return Ok(());
        }
        pool.warming = Some(gpu.device.clone());
    }
    let mut warming = Warming(&gpu.device, None);
    warming.1 = Some(ProjectKits::compile(
        gpu,
        color_spaces,
        WorkingFormat::Float16,
    )?);
    Ok(())
}

/// The number of kit sets parked for `gpu`'s device, and whether one is compiling for it.
pub fn parked_project_kits(gpu: &Gpu) -> (usize, bool) {
    let pool = parked_kits();
    let ready = pool
        .ready
        .iter()
        .filter(|kits| kits.device == gpu.device)
        .count();
    (ready, pool.warming.as_ref() == Some(&gpu.device))
}

struct Warming<'a>(&'a wgpu::Device, Option<ProjectKits>);

impl Drop for Warming<'_> {
    fn drop(&mut self) {
        let mut pool = parked_kits();
        if pool.warming.as_ref() == Some(self.0) {
            pool.warming = None;
            if let Some(kits) = self.1.take() {
                pool.park(kits);
            }
        }
        KITS_PARKED.notify_all();
    }
}

impl ProjectKits {
    /// A parked set drawing in `working`, waiting for one compiling for this device, or a new one. Taking the last parked
    /// set starts the next one compiling in the background, so the playback opened after this one finds it ready.
    fn take(
        gpu: &Gpu,
        color_spaces: Arc<ColorSpaceRegistry>,
        working: WorkingFormat,
    ) -> Result<Self, EngineError> {
        let mut pool = parked_kits();
        loop {
            pool.keep_for(&gpu.device);
            if let Some(index) = pool.ready.iter().position(|kits| kits.working == working) {
                let mut kits = pool.ready.swap_remove(index);
                if pool.ready.is_empty() && pool.warming.as_ref() != Some(&gpu.device) {
                    pool.refill(gpu, &color_spaces);
                }
                drop(pool);
                kits.effects.set_color_spaces(color_spaces);
                return Ok(kits);
            }
            if pool.warming.as_ref() != Some(&gpu.device) {
                break;
            }
            pool = KITS_PARKED.wait(pool).unwrap_or_else(|e| e.into_inner());
        }
        drop(pool);
        Self::compile(gpu, color_spaces, working)
    }

    fn compile(
        gpu: &Gpu,
        color_spaces: Arc<ColorSpaceRegistry>,
        working: WorkingFormat,
    ) -> Result<Self, EngineError> {
        let device = &gpu.device;
        let compositor = Compositor::new(device, PICTURE, working);
        let pool = compositor.pool().clone();
        let pin = PinWarper::with_pool(device, PICTURE, pool.clone());
        let (effects, transitions, texts) = std::thread::scope(|scope| {
            let transitions =
                scope.spawn(|| Transitions::with_pool(device, PICTURE, working, pool.clone()));
            let texts = scope.spawn(|| {
                let texts = Texts::new(device, PICTURE);
                texts.warm(device, &gpu.queue);
                texts
            });
            let effects = Effects::with_pool_and_color_spaces(
                device,
                PICTURE,
                working,
                pool.clone(),
                color_spaces,
            );
            let transitions = transitions
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            let texts = texts
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            (effects, transitions, texts)
        });
        let effects = effects.map_err(|e| EngineError(format!("0.1.11's effect shaders: {e}")))?;
        let transitions =
            transitions.map_err(|e| EngineError(format!("0.1.11's transition shaders: {e}")))?;
        Ok(Self {
            device: device.clone(),
            working,
            to_code: YuvToLinear::new(device, WorkingFormat::Float16),
            compositor,
            pin,
            effects,
            texts,
            transitions,
            passes: PersistentScenePasses::new(PICTURE, working, pool),
            blit_bgra: Some(Blit::new(device, wgpu::TextureFormat::Bgra8Unorm)),
            blit_rgba: Some(Blit::new(device, wgpu::TextureFormat::Rgba8Unorm)),
        })
    }

    fn take_blit(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) -> Blit {
        match format {
            wgpu::TextureFormat::Bgra8Unorm => self
                .blit_bgra
                .take()
                .unwrap_or_else(|| Blit::new(device, format)),
            wgpu::TextureFormat::Rgba8Unorm => self
                .blit_rgba
                .take()
                .unwrap_or_else(|| Blit::new(device, format)),
            other => Blit::new(device, other),
        }
    }

    fn return_blit(&mut self, format: wgpu::TextureFormat, blit: Blit) {
        match format {
            wgpu::TextureFormat::Bgra8Unorm => self.blit_bgra = Some(blit),
            wgpu::TextureFormat::Rgba8Unorm => self.blit_rgba = Some(blit),
            _ => {}
        }
    }

    fn park(mut self) {
        self.passes.clear_caches();
        self.compositor.pool().clear();
        self.texts.clear_cache();
        self.effects.clear_data_cache();
        parked_kits().park(self);
        KITS_PARKED.notify_all();
    }
}

#[allow(clippy::too_many_arguments)]
fn serve_project<P: FramePresenter>(
    gpu: &Gpu,
    importer: &Importer,
    kits: &ProjectKits,
    blit: Blit,
    color_spaces: Arc<ColorSpaceRegistry>,
    setup: RenderProjectSetup,
    budget: MemoryBudget,
    gop: Option<(gop_cache::GopCacheConfig, gop_cache::SharedGopState)>,
    presenter: &Mutex<P>,
    scope_presenter: Option<&Mutex<P>>,
    messages: mpsc::Receiver<Message>,
    deliveries: mpsc::Sender<Delivery>,
    ready: mpsc::Sender<Result<(), EngineError>>,
    shared: &Shared,
    ram_cache: Option<Arc<Mutex<PreviewRamCache>>>,
    ram_state: Arc<Mutex<RamPreviewTracker>>,
    readback_pool: Arc<Mutex<Vec<wgpu::Buffer>>>,
) -> Blit {
    let size = setup.render_size();
    let initial_prewarms = setup.prewarm_stages();
    let RenderProjectSetup {
        project,
        files,
        pictures,
        stage_provider,
        disk_cache,
        ..
    } = setup;
    let device = &gpu.device;
    let to_code = &kits.to_code;
    kits.compositor
        .pool()
        .set_budget_bytes(budget.texture_pool_bytes);
    let pictures: HashMap<String, (Picture, (u32, u32))> = pictures
        .into_iter()
        .map(|(id, (rgba, size))| (id, (Picture::upload(device, &gpu.queue, &rgba, size), size)))
        .collect();
    let picture_paths: HashMap<String, PathBuf> = project
        .media
        .iter()
        .filter_map(|(id, raw)| {
            let p = PathBuf::from(raw);
            (pictures.contains_key(id) && editor_media::picture::is_picture(&p))
                .then_some((id.clone(), p))
        })
        .collect();
    let offline_slate = crate::scene::offline_slate_picture(device, &gpu.queue);
    let lotties = LottieKit::new(files.clone());
    // `Videos` already has `frame_cache` (or `ViewerGopCache` for viewers) with exact `[from, until)` intervals;
    // disabling `retain_previous` prevents the unbounded `stream.before` shortcut from returning a stale frame
    // after a non-consecutive forward jump followed by a backward seek into the skipped gap (e.g. 17 -> 59 -> 30).
    let video_cache_bytes = if gop.is_some() {
        0
    } else {
        budget.video_frame_cache_bytes
    };
    let mut videos = Videos::new(device, &gpu.queue, importer, files)
        .with_offline_slate(Some(offline_slate.clone()))
        .with_preview_size(size)
        .with_max_decoders(budget.max_decoders)
        .with_frame_cache_bytes(video_cache_bytes)
        .with_retain_previous(false)
        .with_decoder_surface_cap(budget.decoder_surface_cap)
        .with_lookahead(gop.is_none())
        .with_working_format(kits.working);
    if let Some(idle_frames) = budget.idle_decoder_frames {
        videos = videos.with_idle_close(idle_frames);
    }
    let frames = project.length_in_frames() as usize;
    let node_vram_budget = (budget.texture_pool_bytes / 2).max(64 * 1024 * 1024);
    let node_cache = TwoTierNodeCache::open(node_vram_budget, disk_cache)
        .unwrap_or_else(|_| TwoTierNodeCache::with_vram_budget(node_vram_budget));
    let maker = ProjectMaker {
        gpu,
        device,
        queue: &gpu.queue,
        kits,
        switched: None,
        color_spaces,
        texture_pool_bytes: budget.texture_pool_bytes,
        videos: &videos,
        retime: crate::retime::RetimePasses::for_preview(kits.working),
        node_cache,
        lotties,
        stage_provider,
        last_prewarms: initial_prewarms,
        last_prewarm_playhead: 0,
        project,
        revision: 0,
        pictures,
        picture_paths,
        offline_slate,
        size,
        color: None,
        failed_color: None,
        shared: Some(shared),
        output: OutputTarget::Sdr,
        hdr_view: presenter.lock().unwrap_or_else(|e| e.into_inner()).format()
            == wgpu::TextureFormat::Rgba16Float,
        camera_view: Scene3dViewOptions::default(),
        multicam_layout: None,
    };
    let mut maker = maker;
    if let Err(e) = maker.sync_color() {
        let _ = ready.send(Err(e));
        return blit;
    }
    let mut producer = Producer::new_with_blit(
        gpu,
        importer,
        to_code,
        blit,
        Box::new(maker),
        size,
        frames,
        presenter,
        messages,
        deliveries,
        shared,
    );
    producer.scope_presenter = scope_presenter;
    producer.ram_cache = ram_cache;
    producer.ram_state = Some(ram_state);
    producer.readback_pool = Some(readback_pool);
    if let Some((cfg, gop_state)) = gop {
        producer.compositor = Some(&kits.compositor);
        producer.gop_cache = Some(gop_cache::ViewerGopCache::new(gpu.clone(), cfg, gop_state));
    }
    if ready.send(Ok(())).is_ok() {
        return producer.run();
    }
    producer.blit
}

struct Opening {
    path: PathBuf,
    playback: ClipPlayback,
    frames: usize,
    raw_size: (u32, u32),
    staged_size: (u32, u32),
    source_rate: Rate,
}

struct Gone;

struct Producer<'a, P> {
    gpu: &'a Gpu,
    importer: &'a Importer,
    to_code: &'a YuvToLinear,
    maker: Box<dyn Maker + 'a>,
    presenter: &'a Mutex<P>,
    scope_presenter: Option<&'a Mutex<P>>,
    scope_renderer: Option<ScopeRenderer>,
    scope_config: ScopeConfig,
    last_scope_at: Option<Instant>,
    last_scope_frame: Option<usize>,
    messages: mpsc::Receiver<Message>,
    deliveries: mpsc::Sender<Delivery>,
    shared: &'a Shared,
    scheduler: Scheduler,
    request: u64,
    reseeks_before: usize,
    blit: Blit,
    compositor: Option<&'a Compositor>,
    gop_cache: Option<gop_cache::ViewerGopCache>,
    staged_size: (u32, u32),
    picture: wgpu::Texture,
    cached_picture: wgpu::Texture,
    stills: Lru<wgpu::Texture>,
    cache: Option<FrameSource>,
    ram_cache: Option<Arc<Mutex<PreviewRamCache>>>,
    ram_state: Option<Arc<Mutex<RamPreviewTracker>>>,
    readback_pool: Option<Arc<Mutex<Vec<wgpu::Buffer>>>>,
    ram_upload_tex: Option<wgpu::Texture>,
    ram_render_tex: Option<wgpu::Texture>,
    ram_decode_scratch: Vec<u8>,
    submitted: u64,
    reverse_drawn: Option<usize>,
}

impl<'a, P: FramePresenter> Producer<'a, P> {
    #[allow(clippy::too_many_arguments)]
    fn open(
        gpu: &'a Gpu,
        stages: &'a Stages,
        o: Opening,
        presenter: &'a Mutex<P>,
        messages: mpsc::Receiver<Message>,
        deliveries: mpsc::Sender<Delivery>,
        shared: &'a Shared,
    ) -> Result<Self, EngineError> {
        let plan_error = |e| EngineError(format!("the clip's plan: {e}"));
        let plans = (0..o.frames as i64)
            .map(|n| o.playback.plan(n))
            .collect::<Result<Vec<_>, _>>()
            .map_err(plan_error)?;
        let mut positions = BTreeSet::new();
        if stages.stage.is_some() {
            for n in 0..o.frames as i64 {
                positions.extend(
                    o.playback
                        .positions(n)
                        .map_err(plan_error)?
                        .into_iter()
                        .map(f64::to_bits),
                );
            }
        }
        let first = first_source(&plans[0]);
        let rate = o.source_rate;
        let backend = backend_for(&stages.importer).map_err(EngineError)?;
        let source = FrameSource::open(
            &o.path,
            backend,
            ((first - 2) as f64 * rate.den as f64 / rate.num as f64).max(0.0),
            true,
        )
        .map_err(|e| EngineError(format!("the decoder: {e}")))?;
        let mut player = Player::new(
            stages.passes(gpu),
            PlayerOptions {
                raw_size: o.raw_size,
                staged_size: o.staged_size,
                source_rate: rate,
                source_frames: o.playback.source_frames,
                keep_all: false,
                seekable: true,
                two_pass_staging: false,
            },
            source,
            first,
        );
        player.prepare_positions(positions.into_iter().map(f64::from_bits))?;
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        player.raw(&mut encoder, (first - 1).max(0))?;
        gpu.queue.submit([encoder.finish()]);
        for lease in player.leases() {
            lease.retire(&gpu.queue);
        }
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| EngineError(format!("waiting for the first frame: {e}")))?;
        Ok(Self::new(
            gpu,
            &stages.importer,
            &stages.to_code,
            Box::new(ClipMaker { player, plans }),
            o.staged_size,
            o.frames,
            presenter,
            messages,
            deliveries,
            shared,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn new(
        gpu: &'a Gpu,
        importer: &'a Importer,
        to_code: &'a YuvToLinear,
        maker: Box<dyn Maker + 'a>,
        size: (u32, u32),
        frames: usize,
        presenter: &'a Mutex<P>,
        messages: mpsc::Receiver<Message>,
        deliveries: mpsc::Sender<Delivery>,
        shared: &'a Shared,
    ) -> Self {
        let format = presenter.lock().unwrap_or_else(|e| e.into_inner()).format();
        Self::new_with_blit(
            gpu,
            importer,
            to_code,
            Blit::new(&gpu.device, format),
            maker,
            size,
            frames,
            presenter,
            messages,
            deliveries,
            shared,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn new_with_blit(
        gpu: &'a Gpu,
        importer: &'a Importer,
        to_code: &'a YuvToLinear,
        blit: Blit,
        maker: Box<dyn Maker + 'a>,
        size: (u32, u32),
        frames: usize,
        presenter: &'a Mutex<P>,
        messages: mpsc::Receiver<Message>,
        deliveries: mpsc::Sender<Delivery>,
        shared: &'a Shared,
    ) -> Self {
        use wgpu::TextureUsages as U;
        Self {
            gpu,
            importer,
            to_code,
            maker,
            presenter,
            scope_presenter: None,
            scope_renderer: None,
            scope_config: ScopeConfig::default(),
            last_scope_at: None,
            last_scope_frame: None,
            messages,
            deliveries,
            shared,
            scheduler: Scheduler::new(frames),
            request: 0,
            reseeks_before: 0,
            blit,
            compositor: None,
            gop_cache: None,
            staged_size: size,
            picture: texture(
                gpu,
                size,
                U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_DST,
            ),
            cached_picture: texture(gpu, size, U::STORAGE_BINDING | U::TEXTURE_BINDING),
            stills: Lru::new(STILLS),
            cache: None,
            ram_cache: None,
            ram_state: None,
            readback_pool: None,
            ram_upload_tex: None,
            ram_render_tex: None,
            ram_decode_scratch: Vec::new(),
            submitted: 0,
            reverse_drawn: None,
        }
    }

    fn run(mut self) -> Blit {
        while self.step().is_ok() {}
        self.blit
    }

    fn step(&mut self) -> Result<(), Gone> {
        self.drain()?;
        let was_ram_preview = self.scheduler.is_ram_preview();
        match self.scheduler.next(false) {
            Action::Wait => {
                if was_ram_preview {
                    self.mark_ram_preview_done();
                }
                let message = match self.messages.recv_timeout(GRACE) {
                    Ok(message) => message,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let was_ram_preview = self.scheduler.is_ram_preview();
                        match self.scheduler.next(true) {
                            Action::Wait => {
                                if was_ram_preview {
                                    self.mark_ram_preview_done();
                                }
                                self.messages.recv().map_err(|_| Gone)?
                            }
                            action => return self.act(action),
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Gone),
                };
                self.take(message);
                Ok(())
            }
            action => self.act(action),
        }
    }

    fn act(&mut self, action: Action) -> Result<(), Gone> {
        match action {
            Action::Play(n, tick) => self.play(n, tick),
            Action::Cached(n) => self.cached(n),
            Action::Still(n) => self.still(n),
            Action::RamPreview(n) => self.ram_preview(n),
            Action::Ahead(n) => {
                self.ahead(n);
                Ok(())
            }
            Action::Reverse => self.reverse(),
            Action::Wait => Ok(()),
        }
    }

    /// One step of a reverse play: draw the frame under the reverse clock once it changes, else wait a moment for it
    /// (or for a message). When the clock stops (frame 0, or a stop) the last frame stays and the play ends.
    fn reverse(&mut self) -> Result<(), Gone> {
        if self.scheduler.frames() == 0 {
            self.shared.reverse.stop();
            self.reverse_drawn = None;
            self.scheduler.submit(Request::Stop);
            return Ok(());
        }
        let clock = Arc::clone(&self.shared.reverse);
        let manual = {
            let guard = self
                .shared
                .reverse_manual
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            (guard.enabled, guard.frame)
        };
        if manual.0 {
            let running = clock.is_running();
            if let Some(frame) = manual.1 {
                let n = frame.min(self.scheduler.frames().saturating_sub(1));
                if self.reverse_drawn != Some(n) {
                    self.reverse_drawn = Some(n);
                    self.still(n)?;
                    return Ok(());
                }
            }
            if !running || manual.1.is_none() {
                {
                    let mut guard = self
                        .shared
                        .reverse_manual
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    guard.idle = true;
                    self.shared.reverse_manual_cv.notify_all();
                }
                self.scheduler.submit(Request::Stop);
                return Ok(());
            }
            match self.messages.recv_timeout(REVERSE_POLL) {
                Ok(message) => {
                    self.take(message);
                    Ok(())
                }
                Err(mpsc::RecvTimeoutError::Timeout) => Ok(()),
                Err(mpsc::RecvTimeoutError::Disconnected) => Err(Gone),
            }
        } else {
            let running = clock.is_running();
            let n = clock.frame().min(self.scheduler.frames().saturating_sub(1));
            if self.reverse_drawn != Some(n) {
                self.reverse_drawn = Some(n);
                self.still(n)?;
                clock.open_gate();
                if running {
                    return Ok(());
                }
            }
            if !running {
                self.scheduler.submit(Request::Stop);
                return Ok(());
            }
            match self.messages.recv_timeout(REVERSE_POLL) {
                Ok(message) => {
                    self.take(message);
                    Ok(())
                }
                Err(mpsc::RecvTimeoutError::Timeout) => Ok(()),
                Err(mpsc::RecvTimeoutError::Disconnected) => Err(Gone),
            }
        }
    }

    fn mark_ram_preview_done(&self) {
        let _ = self.deliveries.send(Delivery::RamPreviewComplete {
            request: self.request,
        });
    }

    fn sync_ram_hashes(&self) {
        if let Some(hashes) = self.maker.ram_hashes()
            && let Some(cache_arc) = &self.ram_cache
            && let Ok(mut cache) = cache_arc.lock()
        {
            cache.configure(self.staged_size.0, self.staged_size.1, hashes);
        }
    }

    fn take(&mut self, message: Message) -> bool {
        match message {
            Message::Release(slot, generation) => {
                if self
                    .presenter
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .release(slot, generation)
                    .is_err()
                {
                    self.shared.release_errors.fetch_add(1, Ordering::Relaxed);
                }
                false
            }
            Message::ReleaseScope(slot, generation) => {
                if let Some(sp) = self.scope_presenter {
                    let _ = sp
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .release(slot, generation);
                }
                false
            }
            Message::ConfigureScopes(cfg) => {
                self.scope_config = cfg;
                if cfg.enabled
                    && let Some(n) = self.last_scope_frame
                {
                    if let Some(still) = self.stills.get(n as i64).cloned() {
                        let _ = self.maybe_emit_scope(&still, true);
                    } else if self.scheduler.is_stopped()
                        && let Ok(still) = self.make(n)
                    {
                        drop(self.stills.put(n as i64, still.clone()));
                        let _ = self.maybe_emit_scope(&still, true);
                    }
                }
                false
            }
            Message::Document(revision, project, files) => {
                let len = project.length_in_frames();
                match self.maker.update(revision, *project, files) {
                    Ok(()) => {
                        drop(self.stills.drain());
                        if let Some(gop) = &mut self.gop_cache {
                            gop.clear();
                        }
                        self.scheduler.set_frames(len.max(0) as usize);
                        if len <= 0 {
                            self.shared.reverse.stop();
                            self.reverse_drawn = None;
                        } else if let Some(drawn) = self.reverse_drawn
                            && drawn >= len as usize
                        {
                            self.reverse_drawn = Some((len as usize).saturating_sub(1));
                        }
                        self.sync_ram_hashes();
                    }
                    Err(e) => self.fail(format!("the document at revision {revision}: {e}"), None),
                }
                false
            }
            Message::Proxies(proxies) => {
                self.maker.set_proxies(proxies);
                drop(self.stills.drain());
                if let Some(gop) = &mut self.gop_cache {
                    gop.clear();
                }
                self.sync_ram_hashes();
                if self.scheduler.is_stopped()
                    && let Some(n) = self.last_scope_frame
                {
                    self.scheduler.submit(Request::Seek(n));
                }
                false
            }
            Message::CameraView(options) => {
                self.maker.set_camera_view(options);
                drop(self.stills.drain());
                if self.scheduler.is_stopped()
                    && let Some(n) = self.last_scope_frame
                {
                    self.scheduler.submit(Request::Seek(n));
                }
                false
            }
            Message::MulticamView(layout) => {
                self.maker.set_multicam_view(layout);
                drop(self.stills.drain());
                if self.scheduler.is_stopped()
                    && let Some(n) = self.last_scope_frame
                {
                    self.scheduler.submit(Request::Seek(n));
                }
                false
            }
            Message::Request(number, request) => {
                if matches!(request, Request::RamPreview { .. }) && self.ram_cache.is_none() {
                    return false;
                }
                if self.scheduler.is_ram_preview() && !matches!(request, Request::RamPreview { .. })
                {
                    let cancelled = self.ram_state.as_ref().is_some_and(|state_arc| {
                        state_arc.lock().is_ok_and(|mut st| {
                            if st.state == RamPreviewState::Caching {
                                st.state = RamPreviewState::Cancelled;
                                true
                            } else {
                                false
                            }
                        })
                    });
                    if cancelled
                        && let Some(cache_arc) = &self.ram_cache
                        && let Ok(mut cache) = cache_arc.lock()
                    {
                        cache.bump_version();
                    }
                }
                self.request = number;
                self.reseeks_before = self.maker.reseeks();
                self.shared.reseeks.store(0, Ordering::Relaxed);
                self.reverse_drawn = None;
                match &request {
                    Request::Play { from }
                    | Request::Seek(from)
                    | Request::RamPreview { from, .. }
                    | Request::Reverse { from, .. } => {
                        self.maker.reprioritize_stage_prewarms(*from as i64);
                    }
                    Request::PlaySpan(span) => {
                        self.maker.reprioritize_stage_prewarms(span.from as i64);
                    }
                    Request::Stop | Request::Cached(_) => {}
                }
                self.scheduler.submit(request);
                true
            }
        }
    }

    fn drain(&mut self) -> Result<(), Gone> {
        loop {
            match self.messages.try_recv() {
                Ok(message) => {
                    self.take(message);
                }
                Err(mpsc::TryRecvError::Empty) => return Ok(()),
                Err(mpsc::TryRecvError::Disconnected) => return Err(Gone),
            }
        }
    }

    const RAM_PREVIEW_MAX_IN_FLIGHT: usize = 3;

    fn acquire(&mut self) -> Result<Option<Target>, Gone> {
        let started = Instant::now();
        let mut last_warn = Instant::now();
        let mut warned = false;
        loop {
            if self.shared.delivery_dead.load(Ordering::Acquire) {
                return Err(Gone);
            }
            let maybe_target = {
                let mut presenter = self.presenter.lock().unwrap_or_else(|e| e.into_inner());
                let target = presenter.acquire();
                if target.is_none()
                    && started.elapsed() > Duration::from_millis(250)
                    && (!warned || last_warn.elapsed() >= Duration::from_secs(1))
                {
                    warned = true;
                    last_warn = Instant::now();
                    #[cfg(windows)]
                    let device_removed =
                        editor_gpu::interop::d3d11::device_removed_reason(&self.gpu.device)
                            .unwrap_or_else(|| "none".into());
                    #[cfg(not(windows))]
                    let device_removed = "n/a";
                    eprintln!(
                        "[rust-diag] acquire_wait elapsed_ms={} held={} request={} delivery_dead={} device_removed={}",
                        started.elapsed().as_millis(),
                        presenter.held(),
                        self.request,
                        self.shared.delivery_dead.load(Ordering::Acquire),
                        device_removed,
                    );
                }
                target
            };
            if let Some(target) = maybe_target {
                return Ok(Some(target));
            }
            match self.messages.recv_timeout(Duration::from_millis(20)) {
                Ok(message) => {
                    if self.take(message) {
                        return Ok(None);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Gone),
            }
        }
    }

    fn wait_ram_readback_slot(&mut self) -> Result<bool, Gone> {
        loop {
            if self.shared.delivery_dead.load(Ordering::Acquire) {
                return Err(Gone);
            }
            if self.shared.ram_readbacks_in_flight.load(Ordering::Acquire)
                < Self::RAM_PREVIEW_MAX_IN_FLIGHT
            {
                return Ok(true);
            }
            match self.messages.recv_timeout(Duration::from_millis(2)) {
                Ok(message) => {
                    if self.take(message) {
                        return Ok(false);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Gone),
            }
        }
    }

    fn fail(&mut self, what: String, slot: Option<usize>) {
        eprintln!(
            "[rust-diag] producer_fail request={} slot={:?} msg={}",
            self.request, slot, what
        );
        self.shared.fail(what);
        self.maker.abandoned(&self.gpu.queue);
        if let Some(slot) = slot {
            let _ = self
                .presenter
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .cancel(slot);
        }
        if self.scheduler.is_ram_preview() {
            let cancelled = self.ram_state.as_ref().is_some_and(|state_arc| {
                state_arc.lock().is_ok_and(|mut st| {
                    if st.state == RamPreviewState::Caching {
                        st.state = RamPreviewState::Cancelled;
                        true
                    } else {
                        false
                    }
                })
            });
            if cancelled
                && let Some(cache_arc) = &self.ram_cache
                && let Ok(mut cache) = cache_arc.lock()
            {
                cache.bump_version();
            }
        }
        self.scheduler.submit(Request::Stop);
    }

    fn note_reseeks(&self) {
        self.shared.reseeks.store(
            self.maker.reseeks() - self.reseeks_before,
            Ordering::Relaxed,
        );
        self.shared
            .total_reseeks
            .store(self.maker.reseeks(), Ordering::Relaxed);
    }

    fn maybe_emit_scope(&mut self, source: &wgpu::Texture, force: bool) -> Result<(), Gone> {
        let Some(sp) = self.scope_presenter else {
            return Ok(());
        };
        if !self.scope_config.enabled {
            return Ok(());
        }
        if !force
            && self
                .last_scope_at
                .is_some_and(|t| t.elapsed() < Duration::from_millis(66))
        {
            return Ok(());
        }
        let Some(target) = sp.lock().unwrap_or_else(|e| e.into_inner()).acquire() else {
            return Ok(());
        };
        let renderer = self
            .scope_renderer
            .get_or_insert_with(|| ScopeRenderer::new(&self.gpu.device, target.texture.format()));
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        // The HDR view's picture holds BT.2020 PQ codes: the scopes weigh them as BT.2020 and read code values.
        let config = ScopeConfig {
            bt2020: matches!(self.maker.presentation(), Presentation::Pq { .. }),
            ..self.scope_config
        };
        renderer.encode(
            &self.gpu.device,
            &mut encoder,
            source,
            self.staged_size,
            &target.texture,
            config,
        );
        let submission = self.gpu.queue.submit([encoder.finish()]);
        self.last_scope_at = Some(Instant::now());
        if self
            .deliveries
            .send(Delivery::Scope {
                mode: self.scope_config.mode,
                slot: target.slot,
                submission,
            })
            .is_err()
        {
            let _ = sp
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .cancel(target.slot);
            return Err(Gone);
        }
        Ok(())
    }

    fn submit_video(
        &mut self,
        encoder: wgpu::CommandEncoder,
        n: usize,
        tick: u64,
        slot: usize,
        from_cache: bool,
        readback: Option<ReadbackJob>,
    ) -> Result<(), Gone> {
        let submission = self.gpu.queue.submit([encoder.finish()]);
        if !from_cache {
            self.maker.submitted(&self.gpu.queue);
            self.note_reseeks();
        }
        self.submitted += 1;
        if self.submitted.is_multiple_of(64) {
            self.importer.flush();
        }
        self.deliveries
            .send(Delivery::Video {
                n,
                tick,
                revision: self.maker.revision(),
                request: self.request,
                slot,
                submission,
                from_cache,
                readback,
            })
            .map_err(|_| Gone)
    }

    fn try_present_ram_cache(
        &mut self,
        n: usize,
        tick: u64,
        slot: usize,
        target_tex: &wgpu::Texture,
        force_scope: bool,
    ) -> Result<bool, Gone> {
        let Some(cache_arc) = &self.ram_cache else {
            return Ok(false);
        };
        let (w, h, hit) = {
            let Ok(mut cache) = cache_arc.lock() else {
                return Ok(false);
            };
            let hit = cache.get_into(n, &mut self.ram_decode_scratch);
            (cache.width(), cache.height(), hit)
        };
        if !hit || (w, h) != self.staged_size || w == 0 || h == 0 {
            return Ok(false);
        }
        let upload_tex = self.ram_upload_tex.get_or_insert_with(|| {
            self.gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("ram preview upload"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Bgra8Unorm,
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        });
        self.gpu.queue.write_texture(
            upload_tex.as_image_copy(),
            &self.ram_decode_scratch,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        if let Err(e) = self.blit.encode(
            &self.gpu.device,
            &mut encoder,
            upload_tex,
            target_tex,
            Presentation::Sdr,
        ) {
            self.fail(format!("cached frame {n}: {e}"), Some(slot));
            return Ok(true);
        }
        self.last_scope_frame = Some(n);
        self.submit_video(encoder, n, tick, slot, true, None)?;
        self.maker.on_cache_hit();
        if let Some(tex) = self.ram_upload_tex.clone() {
            self.maybe_emit_scope(&tex, force_scope)?;
        }
        Ok(true)
    }

    fn record_ram_readback(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_tex: &wgpu::Texture,
        n: usize,
        evict: EvictPolicy,
    ) -> Option<ReadbackJob> {
        let cache_arc = self.ram_cache.as_ref()?;
        if !target_tex.usage().contains(wgpu::TextureUsages::COPY_SRC) {
            return None;
        }
        let (width, height) = self.staged_size;
        if width == 0 || height == 0 {
            return None;
        }
        let hash = {
            let cache = cache_arc.lock().ok()?;
            if cache.width() != width || cache.height() != height || cache.is_cached(n) {
                return None;
            }
            if cache.is_full_for_policy(evict) {
                return None;
            }
            cache.hash_at(n)?
        };
        let bytes_per_row = (width as usize * 4).div_ceil(256) * 256;
        let needed_bytes = (bytes_per_row * height as usize) as u64;
        let buf = self
            .readback_pool
            .as_ref()
            .and_then(|p| p.lock().ok())
            .and_then(|mut pool| pool.pop().filter(|b| b.size() >= needed_bytes))
            .unwrap_or_else(|| {
                self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("ram preview readback"),
                    size: needed_bytes,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                })
            });
        encoder.copy_texture_to_buffer(
            target_tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row as u32),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        Some(ReadbackJob {
            n,
            hash,
            buf,
            width,
            height,
            bytes_per_row,
            evict,
        })
    }

    fn play(&mut self, n: usize, tick: u64) -> Result<(), Gone> {
        let Some(target) = self.acquire()? else {
            return Ok(());
        };
        if self.try_present_ram_cache(n, tick, target.slot, &target.texture, false)? {
            return Ok(());
        }
        let gpu = self.gpu;
        let device = &gpu.device;
        let mut encoder = device.create_command_encoder(&Default::default());
        let render_start = Instant::now();
        let drawn = self
            .maker
            .render(&mut encoder, n, &self.picture)
            .map_err(|e| e.to_string())
            .and_then(|_| {
                self.blit
                    .encode(
                        device,
                        &mut encoder,
                        &self.picture,
                        &target.texture,
                        self.maker.presentation(),
                    )
                    .map_err(|e| e.to_string())
            });
        let render_ms = render_start.elapsed().as_millis();
        if render_ms > 100 {
            eprintln!(
                "[rust-diag] slow_render kind=play n={} ms={} reseeks={} request={}",
                n,
                render_ms,
                self.maker.reseeks(),
                self.request,
            );
        }
        if let Err(e) = drawn {
            self.fail(format!("frame {n}: {e}"), Some(target.slot));
            return Ok(());
        }
        let readback = self.record_ram_readback(&mut encoder, &target.texture, n, EvictPolicy::Lru);
        self.last_scope_frame = Some(n);
        self.submit_video(encoder, n, tick, target.slot, false, readback)?;
        let pic = self.picture.clone();
        self.maybe_emit_scope(&pic, false)
    }

    fn ram_preview(&mut self, n: usize) -> Result<(), Gone> {
        if self.ram_cache.is_none() {
            return Ok(());
        }
        let policy = self
            .ram_state
            .as_ref()
            .and_then(|s| s.lock().ok())
            .map(|st| EvictPolicy::OutsideRange(st.origin, st.end))
            .unwrap_or(EvictPolicy::Never);
        if let Some(cache_arc) = &self.ram_cache
            && let Ok(cache) = cache_arc.lock()
        {
            if cache.is_cached(n) {
                drop(cache);
                if let Some(state_arc) = &self.ram_state
                    && let Ok(mut st) = state_arc.lock()
                {
                    st.cursor = n;
                }
                return Ok(());
            }
            if cache.is_full_for_policy(policy) {
                drop(cache);
                if let Some(state_arc) = &self.ram_state
                    && let Ok(mut st) = state_arc.lock()
                {
                    st.state = RamPreviewState::Full;
                    st.cursor = n;
                }
                if let Ok(mut cache) = cache_arc.lock() {
                    cache.bump_version();
                }
                self.scheduler.submit(Request::Stop);
                return Ok(());
            }
        }
        if !self.wait_ram_readback_slot()? {
            return Ok(());
        }
        let gpu = self.gpu;
        let device = &gpu.device;
        let staged_size = self.staged_size;
        let ram_tex = self
            .ram_render_tex
            .get_or_insert_with(|| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("ram preview render target"),
                    size: wgpu::Extent3d {
                        width: staged_size.0.max(1),
                        height: staged_size.1.max(1),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Bgra8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                })
            })
            .clone();
        let mut encoder = device.create_command_encoder(&Default::default());
        let render_start = Instant::now();
        let drawn = self
            .maker
            .render(&mut encoder, n, &self.picture)
            .map_err(|e| e.to_string())
            .and_then(|_| {
                self.blit
                    .encode(
                        device,
                        &mut encoder,
                        &self.picture,
                        &ram_tex,
                        self.maker.presentation(),
                    )
                    .map_err(|e| e.to_string())
            });
        let render_ms = render_start.elapsed().as_millis();
        if render_ms > 100 {
            eprintln!(
                "[rust-diag] slow_render kind=ram_preview n={} ms={} reseeks={} request={}",
                n,
                render_ms,
                self.maker.reseeks(),
                self.request,
            );
        }
        if let Err(e) = drawn {
            self.fail(format!("frame {n}: {e}"), None);
            return Ok(());
        }
        let readback = self.record_ram_readback(&mut encoder, &ram_tex, n, policy);
        if let Some(state_arc) = &self.ram_state
            && let Ok(mut st) = state_arc.lock()
        {
            st.cursor = n;
        }
        if let Some(readback) = readback {
            let submission = self.gpu.queue.submit([encoder.finish()]);
            self.maker.submitted(&self.gpu.queue);
            self.note_reseeks();
            self.submitted += 1;
            if self.submitted.is_multiple_of(64) {
                self.importer.flush();
            }
            self.shared
                .ram_readbacks_in_flight
                .fetch_add(1, Ordering::AcqRel);
            if self
                .deliveries
                .send(Delivery::RamReadback {
                    submission,
                    readback,
                })
                .is_err()
            {
                self.shared
                    .ram_readbacks_in_flight
                    .fetch_sub(1, Ordering::AcqRel);
                return Err(Gone);
            }
        } else {
            drop(encoder);
            self.maker.abandoned(&self.gpu.queue);
        }
        Ok(())
    }

    fn make(&mut self, n: usize) -> Result<wgpu::Texture, EngineError> {
        use wgpu::TextureUsages as U;
        let still = texture(
            self.gpu,
            self.staged_size,
            U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_DST,
        );
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        let render_start = Instant::now();
        let res = self.maker.render(&mut encoder, n, &still);
        let render_ms = render_start.elapsed().as_millis();
        if render_ms > 100 {
            eprintln!(
                "[rust-diag] slow_render kind=still n={} ms={} reseeks={} request={}",
                n,
                render_ms,
                self.maker.reseeks(),
                self.request,
            );
        }
        if let Err(e) = res {
            drop(encoder);
            self.maker.abandoned(&self.gpu.queue);
            return Err(e);
        }
        self.gpu.queue.submit([encoder.finish()]);
        self.maker.submitted(&self.gpu.queue);
        self.note_reseeks();
        Ok(still)
    }

    fn still(&mut self, n: usize) -> Result<(), Gone> {
        let Some(target) = self.acquire()? else {
            return Ok(());
        };
        if self.try_present_ram_cache(n, 0, target.slot, &target.texture, true)? {
            return Ok(());
        }
        if let (Some(gop), Some(compositor)) = (self.gop_cache.as_mut(), self.compositor)
            && let Ok(cached) = gop.get_or_render(self.importer, self.to_code, compositor, n)
        {
            let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
            if let Err(e) = self.blit.encode(
                &self.gpu.device,
                &mut encoder,
                &cached,
                &target.texture,
                Presentation::Sdr,
            ) {
                self.fail(format!("frame {n}: {e}"), Some(target.slot));
                return Ok(());
            }
            self.last_scope_frame = Some(n);
            self.submit_video(encoder, n, 0, target.slot, true, None)?;
            return self.maybe_emit_scope(&cached, true);
        }
        let still = match self.stills.get(n as i64) {
            Some(still) => still.clone(),
            None => match self.make(n) {
                Ok(still) => {
                    drop(self.stills.put(n as i64, still.clone()));
                    still
                }
                Err(e) => {
                    self.fail(format!("frame {n}: {e}"), Some(target.slot));
                    return Ok(());
                }
            },
        };
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        if let Err(e) = self.blit.encode(
            &self.gpu.device,
            &mut encoder,
            &still,
            &target.texture,
            self.maker.presentation(),
        ) {
            self.fail(format!("frame {n}: {e}"), Some(target.slot));
            return Ok(());
        }
        self.last_scope_frame = Some(n);
        self.submit_video(encoder, n, 0, target.slot, false, None)?;
        self.maybe_emit_scope(&still, true)
    }

    fn ahead(&mut self, n: usize) {
        if self.gop_cache.is_some() {
            return;
        }
        if let Some(cache_arc) = &self.ram_cache
            && let Ok(cache) = cache_arc.lock()
            && cache.is_cached(n)
        {
            return;
        }
        if self.stills.get(n as i64).is_some() {
            return;
        }
        if let Ok(still) = self.make(n) {
            drop(self.stills.put(n as i64, still));
        }
    }

    fn cached(&mut self, n: usize) -> Result<(), Gone> {
        if n == 0 {
            self.cache = None;
            let opened = self.scheduler.cache().map(|path| {
                backend_for(self.importer).and_then(|backend| {
                    FrameSource::open(path, backend, 0.0, true).map_err(|e| e.to_string())
                })
            });
            match opened {
                Some(Ok(source)) => self.cache = Some(source),
                Some(Err(e)) => {
                    self.fail(format!("the pre-render's decoder: {e}"), None);
                    return Ok(());
                }
                None => {
                    self.fail("a cached play without a pre-render".into(), None);
                    return Ok(());
                }
            }
        }
        let next = match self.cache.as_mut() {
            Some(source) => source.try_next(),
            None => {
                self.fail(format!("cached frame {n} without a pre-render open"), None);
                return Ok(());
            }
        };
        let frame = match next {
            Ok(Some(frame)) => frame,
            Ok(None) => {
                self.fail(format!("the pre-render ends before frame {n}"), None);
                return Ok(());
            }
            Err(e) => {
                self.fail(format!("cached frame {n}: {e}"), None);
                return Ok(());
            }
        };
        let info = frame.info;
        let Some(target) = self.acquire()? else {
            return Ok(());
        };
        let gpu = self.gpu;
        let device = &gpu.device;
        let lease = match self.importer.import_surface(device, frame.surface, info) {
            Ok(lease) => lease,
            Err(e) => {
                self.fail(format!("cached frame {n}: {e}"), Some(target.slot));
                return Ok(());
            }
        };
        let conversion = match Conversion::display_referred(info.format, info.color) {
            Ok(conversion) => conversion,
            Err(e) => {
                self.fail(format!("cached frame {n}: {e}"), Some(target.slot));
                return Ok(());
            }
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        self.to_code.encode(
            device,
            &mut encoder,
            &lease.planes,
            &conversion,
            &self.cached_picture,
        );
        if let Err(e) = self.blit.encode(
            device,
            &mut encoder,
            &self.cached_picture,
            &target.texture,
            Presentation::Sdr,
        ) {
            self.fail(format!("cached frame {n}: {e}"), Some(target.slot));
            return Ok(());
        }
        let submission = self.gpu.queue.submit([encoder.finish()]);
        lease.retire(&self.gpu.queue);
        self.deliveries
            .send(Delivery::Video {
                n,
                tick: n as u64,
                revision: self.maker.revision(),
                request: self.request,
                slot: target.slot,
                submission,
                from_cache: true,
                readback: None,
            })
            .map_err(|_| Gone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_gpu::viewport::PresentError;

    struct DummyPresenter {
        slots: Vec<(wgpu::Texture, u64, bool)>,
        fail_deliver: bool,
    }

    impl DummyPresenter {
        fn new(gpu: &Gpu, count: usize) -> Self {
            let slots = (0..count)
                .map(|_| {
                    let t = texture(
                        gpu,
                        (16, 16),
                        wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING,
                    );
                    (t, 0, false)
                })
                .collect();
            Self {
                slots,
                fail_deliver: false,
            }
        }
    }

    impl FramePresenter for DummyPresenter {
        type Delivery = (usize, u64);

        fn format(&self) -> wgpu::TextureFormat {
            PICTURE
        }

        fn size(&self) -> (u32, u32) {
            (16, 16)
        }

        fn acquire(&mut self) -> Option<Target> {
            let slot = self.slots.iter().position(|s| !s.2)?;
            let s = &mut self.slots[slot];
            s.1 += 1;
            s.2 = true;
            Some(Target {
                slot,
                generation: s.1,
                texture: s.0.clone(),
            })
        }

        fn deliver(
            &mut self,
            _device: &wgpu::Device,
            slot: usize,
            _after: wgpu::SubmissionIndex,
        ) -> Result<Self::Delivery, PresentError> {
            if self.fail_deliver {
                return Err(PresentError("deliver failed".into()));
            }
            Ok((slot, self.slots[slot].1))
        }

        fn release(&mut self, slot: usize, generation: u64) -> Result<(), PresentError> {
            let s = &mut self.slots[slot];
            if s.1 != generation || !s.2 {
                return Err(PresentError("not out".into()));
            }
            s.2 = false;
            Ok(())
        }

        fn cancel(&mut self, slot: usize) -> Result<(), PresentError> {
            self.slots[slot].2 = false;
            Ok(())
        }

        fn held(&self) -> usize {
            self.slots.iter().filter(|s| s.2).count()
        }
    }

    struct FailingMaker;

    impl Maker for FailingMaker {
        fn render(
            &mut self,
            _encoder: &mut wgpu::CommandEncoder,
            n: usize,
            _picture: &wgpu::Texture,
        ) -> Result<(), EngineError> {
            Err(EngineError(format!("boom at {n}")))
        }

        fn submitted(&mut self, _queue: &wgpu::Queue) {}
        fn abandoned(&mut self, _queue: &wgpu::Queue) {}
        fn reseeks(&self) -> usize {
            0
        }
    }

    fn dummy_submission(gpu: &Gpu) -> wgpu::SubmissionIndex {
        let enc = gpu.device.create_command_encoder(&Default::default());
        gpu.queue.submit([enc.finish()])
    }

    #[test]
    fn delivery_errors_handle_video_deadlock_and_keep_scope_nonfatal() {
        let gpu = Gpu::new(false).expect("gpu");
        let presenter = Mutex::new(DummyPresenter::new(&gpu, 1));
        let scope_presenter = Mutex::new(DummyPresenter::new(&gpu, 1));
        let shared = Shared::default();

        let scope_target = scope_presenter.lock().unwrap().acquire().unwrap();
        let mut frames = Vec::new();
        let mut scopes = Vec::new();
        {
            let mut ctx = DeliveryTarget {
                device: &gpu.device,
                presenter: &presenter,
                scope_presenter: Some(&scope_presenter),
                shared: &shared,
                ram_cache: None,
                ram_state: None,
                readback_pool: None,
                on_frame: |f: Delivered<(usize, u64)>| frames.push(f.n),
                on_scope: |s: ScopeDelivered<(usize, u64)>| scopes.push(s.mode),
            };
            let keep = handle_delivery(
                Delivery::Scope {
                    mode: ScopeMode::Parade,
                    slot: scope_target.slot,
                    submission: dummy_submission(&gpu),
                },
                &mut ctx,
                |_dev, _sub| Err("scope poll error".into()),
            );
            assert!(keep, "scope poll error must not stop video delivery");
            assert_eq!(scope_presenter.lock().unwrap().held(), 0);
            assert!(!shared.delivery_dead.load(Ordering::Acquire));

            let video_target = presenter.lock().unwrap().acquire().unwrap();
            let keep2 = handle_delivery(
                Delivery::Video {
                    n: 3,
                    tick: 0,
                    revision: 0,
                    request: 1,
                    slot: video_target.slot,
                    submission: dummy_submission(&gpu),
                    from_cache: false,
                    readback: None,
                },
                &mut ctx,
                |_dev, _sub| Ok(()),
            );
            assert!(keep2);
            presenter
                .lock()
                .unwrap()
                .release(video_target.slot, video_target.generation)
                .unwrap();
        }
        assert_eq!(frames, vec![3]);

        let t2 = presenter.lock().unwrap().acquire().unwrap();
        let mut ctx2 = DeliveryTarget {
            device: &gpu.device,
            presenter: &presenter,
            scope_presenter: Some(&scope_presenter),
            shared: &shared,
            ram_cache: None,
            ram_state: None,
            readback_pool: None,
            on_frame: |_: Delivered<(usize, u64)>| {},
            on_scope: |_: ScopeDelivered<(usize, u64)>| {},
        };
        let keep3 = handle_delivery(
            Delivery::Video {
                n: 4,
                tick: 1,
                revision: 0,
                request: 1,
                slot: t2.slot,
                submission: dummy_submission(&gpu),
                from_cache: false,
                readback: None,
            },
            &mut ctx2,
            |_dev, _sub| Err("device lost".into()),
        );
        assert!(!keep3);
        assert_eq!(presenter.lock().unwrap().held(), 0);
        assert!(shared.delivery_dead.load(Ordering::Acquire));

        let _held = presenter.lock().unwrap().acquire().unwrap();
        let importer = Importer::new(&gpu).unwrap();
        let to_code = YuvToLinear::new(&gpu.device, WorkingFormat::Float16);
        let (_msg_tx, msg_rx) = mpsc::channel();
        let (del_tx, _del_rx) = mpsc::channel();
        let mut producer = Producer::new(
            &gpu,
            &importer,
            &to_code,
            Box::new(FailingMaker),
            (16, 16),
            10,
            &presenter,
            msg_rx,
            del_tx,
            &shared,
        );
        assert!(matches!(producer.acquire(), Err(Gone)));
    }

    #[test]
    fn speculative_ahead_failure_does_not_fail_playback() {
        let gpu = Gpu::new(false).expect("gpu");
        let presenter = Mutex::new(DummyPresenter::new(&gpu, 2));
        let shared = Shared::default();
        let importer = Importer::new(&gpu).unwrap();
        let to_code = YuvToLinear::new(&gpu.device, WorkingFormat::Float16);
        let (_msg_tx, msg_rx) = mpsc::channel();
        let (del_tx, _del_rx) = mpsc::channel();
        let mut producer = Producer::new(
            &gpu,
            &importer,
            &to_code,
            Box::new(FailingMaker),
            (16, 16),
            10,
            &presenter,
            msg_rx,
            del_tx,
            &shared,
        );

        producer.ahead(5);
        assert_eq!(*shared.failure.lock().unwrap(), None);

        let _ = producer.still(5);
        assert!(shared.failure.lock().unwrap().is_some());
    }

    #[test]
    fn request_validation_checks_bounds_and_numbering_before_audio() {
        let gpu = Gpu::new(false).expect("gpu");
        let presenter = DummyPresenter::new(&gpu, 2);
        let json = r#"{
            "schemaVersion": "2.1",
            "id": "p",
            "name": "p",
            "metadata": { "width": 16, "height": 16, "fps": 24 },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "audio", "order": 0, "muted": false, "solo": false, "items": [] }],
                "items": [{
                    "id": "a0", "trackId": "t0", "from": 0, "durationInFrames": 48,
                    "type": "audio", "mediaId": "m0", "volume": 0
                }]
            }
        }"#;
        let project = Project::parse(json).expect("parse project");
        let playback = Playback::spawn_project(
            gpu,
            ProjectSetup {
                project,
                files: HashMap::new(),
                pictures: HashMap::new(),
                size: None,
                stage_provider: None,
                disk_cache: None,
            },
            presenter,
            |_| {},
        )
        .expect("spawn project");

        assert!(
            playback
                .request(Request::PlaySpan(Span {
                    from: 9999,
                    ..Span::from(9999)
                }))
                .is_err()
        );
        assert!(!playback.audio_telemetry().playing);

        assert!(playback.request_numbered(Request::Seek(0), 5).is_ok());
        assert!(
            playback
                .request_numbered(Request::Play { from: 0 }, 5)
                .is_err()
        );
        std::thread::sleep(Duration::from_millis(20));
        assert!(
            !playback.audio_telemetry().playing,
            "rejected request number must not start audio"
        );
    }

    #[test]
    fn project_maker_caches_unchanged_png_paths_and_prunes_removed_ids() {
        let dir = std::env::temp_dir().join(format!(
            "dcs_pm_png_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let png_a = dir.join("a.png");
        let png_b = dir.join("b.png");

        let write_png = |path: &std::path::Path, rgba: [u8; 4]| {
            let data: Vec<u8> = rgba.into_iter().cycle().take(2 * 2 * 4).collect();
            editor_media::picture::write_rgba8_png(path, 2, 2, &data).unwrap();
        };
        write_png(&png_a, [255, 0, 0, 255]);
        write_png(&png_b, [0, 255, 0, 255]);

        let gpu = Gpu::new(false).expect("gpu");
        let importer = Importer::new(&gpu).expect("importer");
        let color_spaces = Arc::new(ColorSpaceRegistry::with_defaults());
        let kits =
            ProjectKits::compile(&gpu, color_spaces.clone(), WorkingFormat::Float16).unwrap();
        let offline_slate = crate::scene::offline_slate_picture(&gpu.device, &gpu.queue);
        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, HashMap::new());
        let project = Project::parse(
            r#"{"schemaVersion":"2.1","id":"p","name":"p","metadata":{"width":16,"height":16,"fps":30},"timeline":{"tracks":[],"items":[]}}"#,
        )
        .unwrap();

        let mut maker = ProjectMaker {
            gpu: &gpu,
            device: &gpu.device,
            queue: &gpu.queue,
            kits: &kits,
            switched: None,
            color_spaces,
            texture_pool_bytes: 64 * 1024 * 1024,
            videos: &videos,
            retime: crate::retime::RetimePasses::for_preview(WorkingFormat::Float16),
            node_cache: TwoTierNodeCache::with_vram_budget(64 * 1024 * 1024),
            lotties: LottieKit::new(HashMap::new()),
            stage_provider: None,
            last_prewarms: Vec::new(),
            last_prewarm_playhead: 0,
            project: project.clone().into_render(),
            revision: 0,
            pictures: HashMap::new(),
            picture_paths: HashMap::new(),
            offline_slate,
            size: (16, 16),
            color: None,
            failed_color: None,
            shared: None,
            camera_view: Scene3dViewOptions::default(),
            multicam_layout: None,
            output: OutputTarget::Sdr,
            hdr_view: false,
        };

        maker
            .update(
                1,
                project.clone().into_render(),
                HashMap::from([("img".into(), png_a.clone())]),
            )
            .unwrap();
        assert!(maker.pictures.contains_key("img"));
        assert_eq!(maker.picture_paths.get("img"), Some(&png_a));

        std::fs::write(&png_a, b"not a png").unwrap();
        maker
            .update(
                2,
                project.clone().into_render(),
                HashMap::from([("img".into(), png_a.clone())]),
            )
            .unwrap();
        assert!(
            maker.pictures.contains_key("img"),
            "unchanged path must not re-read disk"
        );

        maker
            .update(
                3,
                project.clone().into_render(),
                HashMap::from([("img".into(), png_b.clone())]),
            )
            .unwrap();
        assert!(maker.pictures.contains_key("img"));
        assert_eq!(maker.picture_paths.get("img"), Some(&png_b));

        maker
            .update(4, project.clone().into_render(), HashMap::new())
            .unwrap();
        assert!(!maker.pictures.contains_key("img"));
        assert!(!maker.picture_paths.contains_key("img"));

        // Switching the project to float32 compiles float32 kits next to the opened ones and draws with them on the
        // same half-float canvas; switching back drops them.
        let mut float32 = project.clone();
        float32.working_format = WorkingFormat::Float32;
        maker
            .update(5, float32.into_render(), HashMap::new())
            .unwrap();
        assert_eq!(maker.kits().working, WorkingFormat::Float32);
        assert_eq!(maker.kits().compositor.working(), WorkingFormat::Float32);
        assert_eq!(videos.working_format(), WorkingFormat::Float32);
        let picture = texture(
            &gpu,
            (16, 16),
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        maker.render(&mut encoder, 0, &picture).unwrap();
        gpu.queue.submit([encoder.finish()]);
        maker.submitted(&gpu.queue);
        maker
            .update(6, project.into_render(), HashMap::new())
            .unwrap();
        assert!(maker.switched.is_none());
        assert_eq!(videos.working_format(), WorkingFormat::Float16);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();

        let _ = std::fs::remove_dir_all(&dir);
    }

    struct BgraDummyPresenter {
        slots: Vec<(wgpu::Texture, u64, bool)>,
    }

    impl BgraDummyPresenter {
        fn new(gpu: &Gpu, count: usize) -> Self {
            let slots = (0..count)
                .map(|_| {
                    let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                        label: Some("bgra test presenter"),
                        size: wgpu::Extent3d {
                            width: 16,
                            height: 16,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Bgra8Unorm,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING
                            | wgpu::TextureUsages::COPY_SRC,
                        view_formats: &[],
                    });
                    (t, 0, false)
                })
                .collect();
            Self { slots }
        }
    }

    impl FramePresenter for BgraDummyPresenter {
        type Delivery = (usize, u64);

        fn format(&self) -> wgpu::TextureFormat {
            wgpu::TextureFormat::Bgra8Unorm
        }

        fn size(&self) -> (u32, u32) {
            (16, 16)
        }

        fn acquire(&mut self) -> Option<Target> {
            let slot = self.slots.iter().position(|s| !s.2)?;
            let s = &mut self.slots[slot];
            s.1 += 1;
            s.2 = true;
            Some(Target {
                slot,
                generation: s.1,
                texture: s.0.clone(),
            })
        }

        fn deliver(
            &mut self,
            _device: &wgpu::Device,
            slot: usize,
            _after: wgpu::SubmissionIndex,
        ) -> Result<Self::Delivery, PresentError> {
            Ok((slot, self.slots[slot].1))
        }

        fn release(&mut self, slot: usize, generation: u64) -> Result<(), PresentError> {
            let s = &mut self.slots[slot];
            if s.1 != generation || !s.2 {
                return Err(PresentError("not out".into()));
            }
            s.2 = false;
            Ok(())
        }

        fn cancel(&mut self, slot: usize) -> Result<(), PresentError> {
            self.slots[slot].2 = false;
            Ok(())
        }

        fn held(&self) -> usize {
            self.slots.iter().filter(|s| s.2).count()
        }
    }

    #[test]
    fn ram_preview_caches_frames_and_deferred_audio_waits_for_matching_request() {
        let gpu = Gpu::new(false).expect("gpu");
        let presenter = BgraDummyPresenter::new(&gpu, 4);
        let json = r##"{
            "schemaVersion": "2.1",
            "id": "p",
            "name": "p",
            "metadata": { "width": 16, "height": 16, "fps": 24, "backgroundColor": "#204060" },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "audio", "order": 0, "muted": false, "solo": false, "items": [] }],
                "items": [{
                    "id": "a0", "trackId": "t0", "from": 0, "durationInFrames": 24,
                    "type": "audio", "mediaId": "m0", "volume": 0
                }]
            }
        }"##;
        let project = Project::parse(json).expect("parse project");
        let (tx, rx) = mpsc::channel();
        let playback = Playback::spawn_project(
            gpu,
            ProjectSetup {
                project,
                files: HashMap::new(),
                pictures: HashMap::new(),
                size: Some((16, 16)),
                stage_provider: None,
                disk_cache: None,
            },
            presenter,
            move |d| {
                let _ = tx.send((d.n, d.request, d.from_cache, d.frame));
            },
        )
        .expect("spawn project");
        playback.set_audio_sync_deferred(true);

        playback
            .request(Request::RamPreview {
                from: 0,
                end: Some(3),
            })
            .expect("ram preview");
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if playback.cache_status().ram_preview_state == RamPreviewState::Done {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            rx.try_recv().is_err(),
            "ram preview must not deliver frames to presenter"
        );
        assert_eq!(
            playback.held(),
            0,
            "ram preview must hold zero presenter slots"
        );
        let st = playback.cache_status();
        assert_eq!(st.ram_preview_state, RamPreviewState::Done);
        assert_eq!(st.ranges, vec![(0, 3)]);

        let play_req = playback
            .request(Request::PlaySpan(Span {
                from: 0,
                end: Some(3),
                rate: (1, 1),
                repeat: None,
            }))
            .expect("play");
        assert!(!playback.audio_telemetry().playing);
        playback.start_audio_for_request(play_req + 99, None);
        assert!(!playback.audio_telemetry().playing);

        let mut cached_flags = Vec::new();
        for _ in 0..3 {
            let (_, req, from_cache, (slot, generation)) =
                rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(req, play_req);
            cached_flags.push(from_cache);
            playback.release(slot, generation);
        }
        assert_eq!(cached_flags, vec![true, true, true]);
    }

    #[test]
    fn ram_preview_completes_contiguously_without_dropped_readbacks() {
        let gpu = Gpu::new(false).expect("gpu");
        let presenter = BgraDummyPresenter::new(&gpu, 16);
        let json = r##"{
            "schemaVersion": "2.1",
            "id": "p-contig",
            "name": "p-contig",
            "metadata": { "width": 16, "height": 16, "fps": 30, "backgroundColor": "#102030" },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "muted": false, "solo": false, "items": [] }],
                "items": [{
                    "id": "txt0", "trackId": "t0", "from": 0, "durationInFrames": 90,
                    "type": "text", "text": "RAM CONTIG", "color": "#ffff00", "fontSize": 8,
                    "fontFamily": "Inter", "fontWeight": "bold"
                }]
            }
        }"##;
        let project = Project::parse(json).expect("parse project");
        let (tx, rx) = mpsc::channel();
        let playback = Playback::spawn_project(
            gpu,
            ProjectSetup {
                project,
                files: HashMap::new(),
                pictures: HashMap::new(),
                size: Some((16, 16)),
                stage_provider: None,
                disk_cache: None,
            },
            presenter,
            move |d| {
                let _ = tx.send((d.n, d.request, d.from_cache, d.frame));
            },
        )
        .expect("spawn project");

        for round in 0..3 {
            playback
                .request(Request::RamPreview {
                    from: 0,
                    end: Some(90),
                })
                .expect("ram preview");
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if playback.cache_status().ram_preview_state == RamPreviewState::Done {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(
                rx.try_recv().is_err(),
                "round {round} ram preview delivered unexpected presenter frames"
            );
            assert_eq!(
                playback.held(),
                0,
                "round {round} ram preview held presenter slots"
            );
            let st = playback.cache_status();
            assert_eq!(
                st.ram_preview_state,
                RamPreviewState::Done,
                "round {round} did not reach Done"
            );
            assert_eq!(
                st.ranges,
                vec![(0, 90)],
                "round {round} had non-contiguous cached ranges: {:?}",
                st.ranges
            );
            playback.clear_ram_cache();
        }
    }
}
