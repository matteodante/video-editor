//! A transport on its own threads (`docs/v2/designs/playback.md`): a clip's or a project's frames drawn into a
//! [`FramePresenter`]'s slots and handed to the caller once the GPU has finished them (the producer Gate B measured in
//! `v2/gates/b2-fluidity/src/addon.rs`, moved here with the review's debts designed out). What makes the frames is a
//! [`Maker`]: a clip's player ([`Playback::spawn`]) or a project's scene ([`Playback::spawn_project`], M2); the threads,
//! the requests and the ring are the same for both.
//!
//! - **The producer thread** owns the player, the pictures and the [`Scheduler`]; it is the only thread that touches
//!   the player. Requests and releases come through one inbox: between two frames it takes every waiting message
//!   (requests: latest wins; releases: applied whatever it is doing, so a stopped play never leaves the ring held), and
//!   while it waits for a free slot a request ends the wait (a full ring never makes a `Stop` or a `Seek` wait).
//! - **The delivery thread** waits for each frame's GPU work, delivers its slot and calls the caller's `on_frame`.
//! - **The caller** sends [`Request`]s and releases. Every request gets a number ([`Playback::request`]'s answer) that
//!   the frames it makes carry, so the shell can drop (and release) a frame of an older request still on its way: a play
//!   frame that arrives after a seek.
//!
//! A frame that fails is recorded ([`Playback::failure`]), its slot goes back to the ring and the play stops; the
//! producer keeps serving requests. The producer, the delivery and the decoder's thread run in the user-interactive
//! QoS class on macOS (`editor_media::thread::mark_playback`), ahead of a compile or an export beside the editor.

use crate::audio_out::{AudioOutput, AudioTelemetry};
use crate::kits::{Effects, Texts, Transitions};
use crate::lru::Lru;
use crate::plan::{ClipPlayback, FramePlan};
use crate::player::{EngineError, PICTURE, Passes, Player, PlayerOptions, texture};
use crate::scene::{ClipStageProvider, FrameDrawer, VideoKit, place};
use crate::schedule::{Action, Request, Scheduler, Span};
use crate::source::backend_for;
use crate::video::Videos;
use editor_core::project::Project;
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
use editor_gpu::viewport::{Blit, FramePresenter, Target};
use editor_media::ahead::FrameSource;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// How long the producer waits for another request before it makes the frame after a still ahead: a drag over the
/// timeline sends its next seek within this, and a frame being made (tens of milliseconds) would delay it. A request
/// never waits for it.
const GRACE: Duration = Duration::from_millis(5);

/// How many still pictures are kept: the last ones shown and the one made ahead.
const STILLS: usize = 4;

/// What a playback plays.
pub struct ClipSetup {
    pub path: PathBuf,
    /// How the clip's frames are made. Its `source_frames` (the file's frame count) also keeps the player's reads inside
    /// the file.
    pub playback: ClipPlayback,
    /// The clip's output frames.
    pub frames: usize,
    /// The clip's stage (the stabilization warp, registered by the product), `None` for none.
    pub stage: Option<Box<dyn ClipStage>>,
    /// The size each decoded frame is staged at: the file's frame size or an even reduction of it.
    pub raw_size: (u32, u32),
    /// The file's frame rate.
    pub source_rate: Rate,
}

/// What a project's playback plays (M2): the project as v2's reader read it, its media (video files by media id, and
/// pictures as straight 8-bit RGBA with their size), drawn at the project's size. What the scene does not draw yet (a
/// text, a Lottie, a transition, an effect) fails the frame by name.
pub struct ProjectSetup {
    pub project: Project,
    pub files: HashMap<String, PathBuf>,
    pub pictures: HashMap<String, (Vec<u8>, (u32, u32))>,
    /// The size the frames are drawn at (a preview's, `editor_core::preview`; its items scaled as 0.1.11's preview
    /// scales them), or the project's own.
    pub size: Option<(u32, u32)>,
    /// Optional vertical video-stage provider (e.g., GPLv3 Gyroflow stabilization registered by `droneclean`).
    pub stage_provider: Option<Arc<dyn ClipStageProvider>>,
}

impl ProjectSetup {
    /// The size the frames are drawn at.
    pub fn render_size(&self) -> (u32, u32) {
        self.size
            .unwrap_or((self.project.width, self.project.height))
    }
}

/// A frame the GPU has finished, for the shell.
pub struct Delivered<D> {
    /// The output frame's index in the clip.
    pub n: usize,
    /// The document's revision it was drawn at (a project's; 0 for a clip).
    pub revision: u64,
    /// The tick of the play it is due at (`schedule::Span`; a still's is 0, a cached play's its index).
    pub tick: u64,
    /// The number of the request that made it.
    pub request: u64,
    /// What the presenter hands the shell (the slot, its round, the handle).
    pub frame: D,
    /// When its GPU work had finished.
    pub ready: Instant,
}

/// A native GPU scope frame delivered by [`Playback`].
pub struct ScopeDelivered<D> {
    pub mode: ScopeMode,
    pub frame: D,
}

enum Message {
    Request(u64, Request),
    Release(usize, u64),
    ReleaseScope(usize, u64),
    ConfigureScopes(ScopeConfig),
    /// A project's document at a revision, and the files of its media (M3).
    Document(u64, Box<Project>, HashMap<String, PathBuf>),
    /// Preview-only proxy files mapped by media id (M8b).
    Proxies(HashMap<String, PathBuf>),
}

#[derive(Default)]
struct Shared {
    /// The decoder's seeks while serving the latest request (a play from where the decoder is makes none).
    reseeks: AtomicUsize,
    /// The decoder's seeks since the clip was opened.
    total_reseeks: AtomicUsize,
    /// Releases the presenter refused (a slot released twice, or a stale round).
    release_errors: AtomicUsize,
    /// Set when the delivery thread exits due to a fatal video poll error so `Producer::acquire` unblocks.
    delivery_dead: AtomicBool,
    /// The first failure.
    failure: Mutex<Option<String>>,
}

impl Shared {
    fn fail(&self, what: String) {
        self.failure.lock().unwrap().get_or_insert(what);
    }
}

/// GPU work recorded for delivery on the single delivery thread.
enum Delivery {
    Video {
        n: usize,
        tick: u64,
        revision: u64,
        request: u64,
        slot: usize,
        submission: wgpu::SubmissionIndex,
    },
    Scope {
        mode: ScopeMode,
        slot: usize,
        submission: wgpu::SubmissionIndex,
    },
}

/// One clip's transport (module documentation).
pub struct Playback<P: FramePresenter> {
    /// The last request's number, held while it is sent so numbers reach the producer in order.
    requests: Mutex<(u64, mpsc::Sender<Message>)>,
    /// The producer and delivery threads, joined when the playback is dropped (M2's lifecycle: a closed project leaves
    /// no thread, decoder, lease or texture behind).
    threads: Vec<std::thread::JoinHandle<()>>,
    presenter: Arc<Mutex<P>>,
    shared: Arc<Shared>,
    audio: Mutex<Option<AudioOutput>>,
    monitor: Mutex<(f32, bool)>,
    frames: AtomicUsize,
    size: (u32, u32),
}

/// The playback threads running in this process.
static LIVE_THREADS: AtomicUsize = AtomicUsize::new(0);

/// How many playback threads are running in this process (two a playback while it is open).
pub fn live_threads() -> usize {
    LIVE_THREADS.load(Ordering::Relaxed)
}

/// Counts a playback thread while it lives.
struct Running;

impl Running {
    fn new() -> Self {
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
    /// Closes the playback: the producer sees its requests end and stops (its decoders and textures with it), the
    /// delivery thread then runs out of frames; both are joined, so nothing of the playback is left when this returns.
    /// Not to be dropped from the delivery thread's `on_frame` (it would wait for itself): there the threads are let
    /// go and end on their own.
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
    }
}

struct DeliveryTarget<'a, P, F, S> {
    device: &'a wgpu::Device,
    presenter: &'a Mutex<P>,
    scope_presenter: Option<&'a Mutex<P>>,
    shared: &'a Shared,
    on_frame: F,
    on_scope: S,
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
        } => {
            if let Err(e) = poll_wait(ctx.device, &submission) {
                ctx.shared
                    .fail(format!("waiting for frame {n}'s GPU work: {e}"));
                ctx.shared.delivery_dead.store(true, Ordering::Release);
                let _ = ctx.presenter.lock().unwrap().cancel(slot);
                return false;
            }
            let ready = Instant::now();
            let delivered = ctx
                .presenter
                .lock()
                .unwrap()
                .deliver(ctx.device, slot, submission);
            match delivered {
                Ok(frame) => (ctx.on_frame)(Delivered {
                    n,
                    revision,
                    tick,
                    request,
                    frame,
                    ready,
                }),
                Err(e) => {
                    ctx.shared.fail(format!("delivering frame {n}: {e}"));
                    let _ = ctx.presenter.lock().unwrap().cancel(slot);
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
                let _ = sp.lock().unwrap().cancel(slot);
                return true;
            }
            match sp.lock().unwrap().deliver(ctx.device, slot, submission) {
                Ok(frame) => (ctx.on_scope)(ScopeDelivered { mode, frame }),
                Err(_) => {
                    let _ = sp.lock().unwrap().cancel(slot);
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
) {
    match job {
        Delivery::Video { slot, .. } => {
            let _ = presenter.lock().unwrap().cancel(slot);
        }
        Delivery::Scope { slot, .. } => {
            if let Some(sp) = scope_presenter {
                let _ = sp.lock().unwrap().cancel(slot);
            }
        }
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
    /// Opens the clip and readies the player on its own thread (the stage's CPU work for every frame, the decoder, a
    /// first frame decoded and staged), then returns: what an editor does when a clip is opened, not when play is
    /// pressed. Nothing is made until a request. `presenter`'s targets must be the size of the clip's pictures (the
    /// stage's output, or the raw size without a stage). `on_frame` is called on the delivery thread.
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

    /// Opens a project and readies its scene on its own thread (the media's decoders open at the first frame that
    /// shows them), then returns; nothing is made until a request. `presenter`'s targets must be the project's size.
    /// `on_frame` is called on the delivery thread.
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

    /// Starts the producer with an explicit [`ColorSpaceRegistry`] (so verticals can plug in log transforms).
    pub fn spawn_project_with_color_spaces(
        gpu: Gpu,
        setup: ProjectSetup,
        presenter: P,
        color_spaces: Arc<ColorSpaceRegistry>,
        on_frame: impl FnMut(Delivered<P::Delivery>) + Send + 'static,
    ) -> Result<Self, EngineError> {
        Self::spawn_project_with_scopes(gpu, setup, presenter, color_spaces, None, on_frame, |_| {})
    }

    /// Starts the producer with an explicit [`ColorSpaceRegistry`] and an optional secondary scope presenter.
    pub fn spawn_project_with_scopes(
        gpu: Gpu,
        setup: ProjectSetup,
        presenter: P,
        color_spaces: Arc<ColorSpaceRegistry>,
        scope_presenter: Option<P>,
        on_frame: impl FnMut(Delivered<P::Delivery>) + Send + 'static,
        on_scope: impl FnMut(ScopeDelivered<P::Delivery>) + Send + 'static,
    ) -> Result<Self, EngineError> {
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
        let audio = setup
            .project
            .audio()
            .ok()
            .map(|plan| AudioOutput::spawn(Arc::new(plan), setup.files.clone()));
        Self::start_with_scopes_and_audio(
            gpu,
            size,
            frames as usize,
            presenter,
            scope_presenter,
            audio,
            on_frame,
            on_scope,
            move |gpu, presenter, scope_presenter, messages, deliveries, ready, shared| {
                produce_project(
                    gpu,
                    setup,
                    color_spaces,
                    presenter,
                    scope_presenter,
                    messages,
                    deliveries,
                    ready,
                    shared,
                )
            },
        )
    }

    /// The delivery and the producer threads, the producer running `produce` (which says on `ready` once it is open).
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
            on_frame,
            |_| {},
            move |gpu, presenter, _scope_presenter, messages, deliveries, ready, shared| {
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
        ) + Send
        + 'static,
    ) -> Result<Self, EngineError> {
        let presenter = Arc::new(Mutex::new(presenter));
        let scope_presenter = scope_presenter.map(|p| Arc::new(Mutex::new(p)));
        let shared = Arc::new(Shared::default());
        let (message_tx, message_rx) = mpsc::channel();
        let (delivery_tx, delivery_rx) = mpsc::channel::<Delivery>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), EngineError>>();
        let mut threads = Vec::new();
        {
            let device = gpu.device.clone();
            let presenter = presenter.clone();
            let scope_presenter = scope_presenter.clone();
            let shared = shared.clone();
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
                    frames: AtomicUsize::new(frames),
                    size,
                });
            }
            Ok(Err(e)) => e,
            Err(_) => EngineError(
                shared
                    .failure
                    .lock()
                    .unwrap()
                    .clone()
                    .unwrap_or_else(|| "the producer stopped while opening the clip".into()),
            ),
        };
        // a playback that did not open leaves nothing either: its threads end and are joined
        drop(message_tx);
        for thread in threads {
            let _ = thread.join();
        }
        Err(failed)
    }

    /// Sends a request numbered after the last; answers its number, which the frames it makes carry.
    pub fn request(&self, request: Request) -> Result<u64, EngineError> {
        self.send(request, None)
    }

    /// Sends a request with the caller's own number, greater than every number before (the shell counts its requests
    /// itself, so it knows a request's number when it sends it and can drop an older request's frames at once).
    pub fn request_numbered(&self, request: Request, number: u64) -> Result<(), EngineError> {
        self.send(request, Some(number)).map(|_| ())
    }

    fn send(&self, request: Request, number: Option<u64>) -> Result<u64, EngineError> {
        let total_frames = self.frames.load(Ordering::Relaxed);
        match &request {
            Request::Play { from: n }
            | Request::PlaySpan(Span { from: n, .. })
            | Request::Seek(n)
                if *n >= total_frames =>
            {
                return Err(EngineError(format!(
                    "the clip has {} frames, not {}",
                    total_frames,
                    n + 1
                )));
            }
            Request::Cached(path) if !path.is_file() => {
                return Err(EngineError(format!("no pre-render at {}", path.display())));
            }
            _ => {}
        }
        enum AudioAction {
            Play(usize),
            PlaySpan(Span),
            Seek(usize),
            Pause,
        }
        let audio_action = match &request {
            Request::Play { from } => AudioAction::Play(*from),
            Request::PlaySpan(span) => AudioAction::PlaySpan(span.clone()),
            Request::Seek(n) => AudioAction::Seek(*n),
            Request::Stop | Request::Cached(_) => AudioAction::Pause,
        };
        let mut requests = self.requests.lock().unwrap();
        let number = match number {
            None => requests.0 + 1,
            Some(n) if n > requests.0 => n,
            Some(n) => {
                return Err(EngineError(format!(
                    "request number {n} after {}: the numbers must grow",
                    requests.0
                )));
            }
        };
        requests
            .1
            .send(Message::Request(number, request))
            .map_err(|_| EngineError("the producer has stopped".into()))?;
        requests.0 = number;
        drop(requests);
        if let Some(audio) = self.audio.lock().unwrap().as_ref() {
            match audio_action {
                AudioAction::Play(from) => audio.play_from_frame(from),
                AudioAction::PlaySpan(span) => audio.play_span(&span),
                AudioAction::Seek(n) => audio.seek_frame(n),
                AudioAction::Pause => audio.pause(),
            }
        }
        Ok(number)
    }

    /// A project's document at `revision` (M3: the editor's stores pushed after an edit), with the files of its media:
    /// the frames made after it are drawn from it (each carries its revision), the frames kept for a seek are dropped.
    /// A clip's playback refuses it (in `failure`). Ordered with the requests: a seek sent after it draws it.
    pub fn update(
        &self,
        revision: u64,
        project: Project,
        files: HashMap<String, PathBuf>,
    ) -> Result<(), EngineError> {
        let len = project.length_in_frames();
        if len > 0 {
            self.frames.store(len as usize, Ordering::Relaxed);
        }
        let audio_plan = project.audio();
        self.requests
            .lock()
            .unwrap()
            .1
            .send(Message::Document(
                revision,
                Box::new(project),
                files.clone(),
            ))
            .map_err(|_| EngineError("the playback has stopped".into()))?;
        let mut audio_guard = self.audio.lock().unwrap();
        match audio_plan {
            Ok(plan) => {
                if let Some(audio) = audio_guard.as_ref() {
                    audio.update(Arc::new(plan), files);
                } else {
                    let spawned = AudioOutput::spawn(Arc::new(plan), files);
                    let (vol, muted) = *self.monitor.lock().unwrap();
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

    /// The shell has let go of `slot` in its round `generation`.
    pub fn release(&self, slot: usize, generation: u64) {
        // a send fails only when the producer has stopped, and then nothing waits for the slot
        let _ = self
            .requests
            .lock()
            .unwrap()
            .1
            .send(Message::Release(slot, generation));
    }

    /// Replaces the preview-only proxy files (`media_id -> proxy mp4 path`) used during interactive playback.
    pub fn set_proxies(&self, proxies: HashMap<String, PathBuf>) -> Result<(), EngineError> {
        self.requests
            .lock()
            .unwrap()
            .1
            .send(Message::Proxies(proxies))
            .map_err(|_| EngineError("the playback has stopped".into()))
    }

    /// Configures the optional secondary native GPU scope stream.
    pub fn configure_scopes(&self, config: ScopeConfig) {
        let _ = self
            .requests
            .lock()
            .unwrap()
            .1
            .send(Message::ConfigureScopes(config));
    }

    /// The shell has let go of scope `slot` in its round `generation`.
    pub fn release_scope(&self, slot: usize, generation: u64) {
        let _ = self
            .requests
            .lock()
            .unwrap()
            .1
            .send(Message::ReleaseScope(slot, generation));
    }

    /// Sets speaker monitor volume (`0.0..=2.0`) and mute state immediately without rebuilding the mix.
    pub fn set_monitor_audio(&self, volume: f32, muted: bool) {
        *self.monitor.lock().unwrap() = (volume, muted);
        if let Some(audio) = self.audio.lock().unwrap().as_ref() {
            audio.set_monitor(volume, muted);
        }
    }

    /// Latest lock-free audio clock position and stereo VU levels.
    pub fn audio_telemetry(&self) -> AudioTelemetry {
        self.audio
            .lock()
            .unwrap()
            .as_ref()
            .map(|audio| audio.telemetry())
            .unwrap_or_default()
    }

    /// The clip's output frames.
    pub fn frames(&self) -> usize {
        self.frames.load(Ordering::Relaxed)
    }

    /// The size of the frames delivered.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// How many slots the shell holds now.
    pub fn held(&self) -> usize {
        self.presenter.lock().unwrap().held()
    }

    /// The decoder's seeks while serving the latest request.
    pub fn reseeks(&self) -> usize {
        self.shared.reseeks.load(Ordering::Relaxed)
    }

    /// The decoder's seeks since the clip was opened.
    pub fn total_reseeks(&self) -> usize {
        self.shared.total_reseeks.load(Ordering::Relaxed)
    }

    /// Releases the presenter refused so far.
    pub fn release_errors(&self) -> usize {
        self.shared.release_errors.load(Ordering::Relaxed)
    }

    /// The first failure of the producer or the delivery, if any.
    pub fn failure(&self) -> Option<String> {
        self.shared.failure.lock().unwrap().clone()
    }
}

/// The GPU passes a player borrows, owned by the producer thread.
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
        let flow_staged = OpticalFlow::new(device, PICTURE, size(staged_size), FlowDetail::Normal);
        Ok(Self {
            importer: Importer::new(gpu).map_err(|e| EngineError(format!("the importer: {e}")))?,
            to_code: YuvToLinear::new(device),
            reduce: Reduce::new(device, PICTURE),
            flow_raw: OpticalFlow::new(device, PICTURE, size(raw_size), FlowDetail::Normal),
            blur: VectorBlur::new(device, PICTURE, size(staged_size), flow_staged.flow_size),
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

/// What a producer makes its frames with (module documentation). Everything it records goes into the encoder it is
/// given; it is told when that work was submitted or dropped, so the decoded frames it read stay valid until the GPU has
/// run it (plan Appendix A, rule 2).
pub trait Maker {
    /// Records output frame `n` into `picture` (a [`PICTURE`] texture of the playback's size).
    fn render(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        n: usize,
        picture: &wgpu::Texture,
    ) -> Result<(), EngineError>;
    /// The work recorded since the last call was submitted.
    fn submitted(&mut self, queue: &wgpu::Queue);
    /// The work recorded since the last call will never be submitted.
    fn abandoned(&mut self, queue: &wgpu::Queue);
    /// The decoder's seeks so far.
    fn reseeks(&self) -> usize;
    /// A document at a revision (a project's playback; a clip's has none).
    fn update(
        &mut self,
        _revision: u64,
        _project: Project,
        _files: HashMap<String, PathBuf>,
    ) -> Result<(), EngineError> {
        Err(EngineError("a clip's playback takes no document".into()))
    }
    /// Preview-only proxy file substitution (a project's playback; a clip's ignores it).
    fn set_proxies(&mut self, _proxies: HashMap<String, PathBuf>) {}
    /// The revision the frames are drawn at.
    fn revision(&self) -> u64 {
        0
    }
}

/// A clip's frames: its player, each output frame's plan.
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
        // nothing submitted reads the leases or unsubmitted cache entries of a failed frame
        self.player.abandon();
    }

    fn reseeks(&self) -> usize {
        self.player.reseeks
    }
}

/// A project's frames: the scene drawn by the compositor at the render size (`FrameDrawer::layers_at`), the video
/// layers' frames read forward (`crate::video::Videos`), the pictures uploaded once.
struct ProjectMaker<'a> {
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    compositor: &'a Compositor,
    pin: &'a PinWarper,
    /// Effects and adjustment layers (`crate::kits`, M4).
    effects: &'a Effects,
    /// Bundled Latin fonts + Vello text/vector/mask painter (`crate::kits`, M6).
    texts: &'a Texts,
    /// All 44 transition shaders (`crate::kits`, M6).
    transitions: &'a Transitions,
    videos: &'a Videos<'a>,
    retime: crate::retime::RetimePasses,
    stage_provider: Option<Arc<dyn ClipStageProvider>>,
    /// The document drawn, and its revision (a document update replaces both).
    project: Project,
    revision: u64,
    pictures: HashMap<String, (Picture, (u32, u32))>,
    picture_paths: HashMap<String, PathBuf>,
    offline_slate: (Rc<Picture>, (u32, u32)),
    size: (u32, u32),
}

impl Maker for ProjectMaker<'_> {
    fn render(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        n: usize,
        picture: &wgpu::Texture,
    ) -> Result<(), EngineError> {
        let videos = self.videos;
        let frames =
            |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
        let frame_from_path =
            |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &std::path::Path, t: f64| {
                videos.frame_from_path(e, l, k, p, t)
            };
        let orig_path = |m: &str| videos.original_path(m);
        let kit = VideoKit {
            frames: &frames,
            frame_from_path: Some(&frame_from_path),
            original_path: Some(&orig_path),
            stages: self.stage_provider.as_deref(),
            queue: Some(self.queue),
            retime: Some(&self.retime),
        };
        let pictures = &self.pictures;
        let offline = (self.offline_slate.0.as_ref(), self.offline_slate.1);
        let picture_of = |id: &str| pictures.get(id).map(|(p, s)| (p, *s)).or(Some(offline));
        let effects = self.effects.kit();
        let texts = self.texts.kit(self.queue);
        let transitions = self.transitions.kit();
        let drawer = FrameDrawer {
            device: self.device,
            compositor: self.compositor,
            format: PICTURE,
            project: &self.project,
            pictures: &picture_of,
            place: &place,
            text: Some(&texts),
            lottie: None,
            transitions: Some(&transitions),
            effects: Some(&effects),
            pin: Some(self.pin),
            video: Some(&kit),
        };
        let placed = drawer
            .layers_at(encoder, n as i64, self.size)
            .map_err(EngineError)?;
        let layers = drawer.resolve(&placed).map_err(EngineError)?;
        self.compositor.encode_layers(
            self.device,
            encoder,
            picture,
            self.project.background,
            &layers,
        );
        Ok(())
    }

    fn submitted(&mut self, queue: &wgpu::Queue) {
        self.videos.retire(queue);
    }

    fn abandoned(&mut self, _queue: &wgpu::Queue) {
        self.videos.abandon();
    }

    fn reseeks(&self) -> usize {
        self.videos.seeks()
    }

    fn update(
        &mut self,
        revision: u64,
        project: Project,
        files: HashMap<String, PathBuf>,
    ) -> Result<(), EngineError> {
        if (project.width, project.height) != (self.project.width, self.project.height) {
            return Err(EngineError(format!(
                "the project's size changed from {}x{} to {}x{}: a playback is opened again for that",
                self.project.width, self.project.height, project.width, project.height
            )));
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
        self.videos.add_files(video_files);
        self.project = project;
        self.revision = revision;
        Ok(())
    }

    fn set_proxies(&mut self, proxies: HashMap<String, PathBuf>) {
        self.videos.set_proxies(proxies);
    }

    fn revision(&self) -> u64 {
        self.revision
    }
}

/// The first source frame `plan` reads.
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
                producer.run();
            }
        }
        Err(e) => {
            let _ = ready.send(Err(e));
        }
    }
}

/// A project's producer: its scene's resources made on the producer's thread, then the requests served.
#[allow(clippy::too_many_arguments)]
fn produce_project<P: FramePresenter>(
    gpu: Gpu,
    setup: ProjectSetup,
    color_spaces: Arc<ColorSpaceRegistry>,
    presenter: &Mutex<P>,
    scope_presenter: Option<&Mutex<P>>,
    messages: mpsc::Receiver<Message>,
    deliveries: mpsc::Sender<Delivery>,
    ready: mpsc::Sender<Result<(), EngineError>>,
    shared: &Shared,
) {
    let importer = match Importer::new(&gpu) {
        Ok(importer) => importer,
        Err(e) => {
            let _ = ready.send(Err(EngineError(format!("the importer: {e}"))));
            return;
        }
    };
    let size = setup.render_size();
    let ProjectSetup {
        project,
        files,
        pictures,
        stage_provider,
        ..
    } = setup;
    let device = &gpu.device;
    let to_code = YuvToLinear::new(device);
    let compositor = Compositor::new(device, PICTURE);
    let pool = compositor.pool().clone();
    let pin = PinWarper::with_pool(device, PICTURE, pool.clone());
    let effects =
        match Effects::with_pool_and_color_spaces(device, PICTURE, pool.clone(), color_spaces) {
            Ok(effects) => effects,
            Err(e) => {
                let _ = ready.send(Err(EngineError(format!("0.1.11's effect shaders: {e}"))));
                return;
            }
        };
    let texts = Texts::new(device, PICTURE);
    let transitions = match Transitions::with_pool(device, PICTURE, pool) {
        Ok(transitions) => transitions,
        Err(e) => {
            let _ = ready.send(Err(EngineError(format!(
                "0.1.11's transition shaders: {e}"
            ))));
            return;
        }
    };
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
    let videos = Videos::new(device, &gpu.queue, &importer, files)
        .with_offline_slate(Some(offline_slate.clone()));
    let frames = project.length_in_frames() as usize;
    let maker = ProjectMaker {
        device,
        queue: &gpu.queue,
        compositor: &compositor,
        pin: &pin,
        effects: &effects,
        texts: &texts,
        transitions: &transitions,
        videos: &videos,
        retime: crate::retime::RetimePasses::new(PICTURE),
        stage_provider,
        project,
        revision: 0,
        pictures,
        picture_paths,
        offline_slate,
        size,
    };
    let mut producer = Producer::new(
        &gpu,
        &importer,
        &to_code,
        Box::new(maker),
        size,
        frames,
        presenter,
        messages,
        deliveries,
        shared,
    );
    producer.scope_presenter = scope_presenter;
    if ready.send(Ok(())).is_ok() {
        producer.run();
    }
}

struct Opening {
    path: PathBuf,
    playback: ClipPlayback,
    frames: usize,
    raw_size: (u32, u32),
    staged_size: (u32, u32),
    source_rate: Rate,
}

/// The playback was dropped: the producer has nothing more to do.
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
    /// The latest request's number, which the frames made for it carry.
    request: u64,
    /// The player's seeks when the latest request came.
    reseeks_before: usize,
    blit: Blit,
    staged_size: (u32, u32),
    /// The picture a played frame is made in, then drawn into its slot.
    picture: wgpu::Texture,
    /// A pre-rendered frame converted back to the working space.
    cached_picture: wgpu::Texture,
    stills: Lru<wgpu::Texture>,
    /// The pre-render a cached play reads.
    cache: Option<FrameSource>,
    /// Frames submitted, for the importer's flush.
    submitted: u64,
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
        let source = FrameSource::open(
            &o.path,
            backend_for(&stages.importer),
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
        // a first frame decoded and staged, so a play's first frame does not pay for the decoder's start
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

    /// A producer making `frames` frames of `size` with `maker`.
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
            blit: Blit::new(&gpu.device, presenter.lock().unwrap().format()),
            staged_size: size,
            picture: texture(
                gpu,
                size,
                U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_DST,
            ),
            cached_picture: texture(gpu, size, U::STORAGE_BINDING | U::TEXTURE_BINDING),
            stills: Lru::new(STILLS),
            cache: None,
            submitted: 0,
        }
    }

    fn run(mut self) {
        while self.step().is_ok() {}
    }

    /// Takes the waiting messages, then does one thing.
    fn step(&mut self) -> Result<(), Gone> {
        self.drain()?;
        match self.scheduler.next(false) {
            Action::Wait => {
                let message = match self.messages.recv_timeout(GRACE) {
                    Ok(message) => message,
                    Err(mpsc::RecvTimeoutError::Timeout) => match self.scheduler.next(true) {
                        Action::Wait => self.messages.recv().map_err(|_| Gone)?,
                        action => return self.act(action),
                    },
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
            Action::Ahead(n) => {
                self.ahead(n);
                Ok(())
            }
            Action::Wait => Ok(()),
        }
    }

    /// Takes one message; says whether it was a request.
    fn take(&mut self, message: Message) -> bool {
        match message {
            Message::Release(slot, generation) => {
                if self
                    .presenter
                    .lock()
                    .unwrap()
                    .release(slot, generation)
                    .is_err()
                {
                    self.shared.release_errors.fetch_add(1, Ordering::Relaxed);
                }
                false
            }
            Message::ReleaseScope(slot, generation) => {
                if let Some(sp) = self.scope_presenter {
                    let _ = sp.lock().unwrap().release(slot, generation);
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
                    // the frames kept for seeks were drawn from the document before
                    Ok(()) => {
                        drop(self.stills.drain());
                        if len > 0 {
                            self.scheduler.set_frames(len as usize);
                        }
                    }
                    Err(e) => self.fail(format!("the document at revision {revision}: {e}"), None),
                }
                false
            }
            Message::Proxies(proxies) => {
                self.maker.set_proxies(proxies);
                drop(self.stills.drain());
                if self.scheduler.is_stopped()
                    && let Some(n) = self.last_scope_frame
                {
                    self.scheduler.submit(Request::Seek(n));
                }
                false
            }
            Message::Request(number, request) => {
                self.request = number;
                self.reseeks_before = self.maker.reseeks();
                self.shared.reseeks.store(0, Ordering::Relaxed);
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

    /// A free slot, applying releases while every slot is out; `None` when a request comes first (the action it
    /// interrupts is dropped: the scheduler now follows the request).
    fn acquire(&mut self) -> Result<Option<Target>, Gone> {
        loop {
            if self.shared.delivery_dead.load(Ordering::Acquire) {
                return Err(Gone);
            }
            if let Some(target) = self.presenter.lock().unwrap().acquire() {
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

    /// Records a failed frame: its slot back to the ring, the play stopped.
    fn fail(&mut self, what: String, slot: Option<usize>) {
        self.shared.fail(what);
        self.maker.abandoned(&self.gpu.queue);
        if let Some(slot) = slot {
            let _ = self.presenter.lock().unwrap().cancel(slot);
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

    /// Non-blocking emission of a native GPU scope frame from the pre-blit working-space `source`.
    /// During continuous playback this is throttled to ~15 fps (`>= 66 ms`) and skips silently if all
    /// scope slots are busy, so video presentation timing is never affected.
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
        let Some(target) = sp.lock().unwrap().acquire() else {
            return Ok(());
        };
        let renderer = self
            .scope_renderer
            .get_or_insert_with(|| ScopeRenderer::new(&self.gpu.device, target.texture.format()));
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        renderer.encode(
            &self.gpu.device,
            &mut encoder,
            source,
            self.staged_size,
            &target.texture,
            self.scope_config,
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
            let _ = sp.lock().unwrap().cancel(target.slot);
            return Err(Gone);
        }
        Ok(())
    }

    /// Submits a frame recorded into `slot`, retires its leases and hands it to the delivery thread.
    fn submit(
        &mut self,
        encoder: wgpu::CommandEncoder,
        n: usize,
        tick: u64,
        slot: usize,
    ) -> Result<(), Gone> {
        let submission = self.gpu.queue.submit([encoder.finish()]);
        self.maker.submitted(&self.gpu.queue);
        self.note_reseeks();
        self.submitted += 1;
        if self.submitted.is_multiple_of(64) {
            // the platform's wrappers of frames given back (CoreVideo's texture cache) are dropped now and then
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
            })
            .map_err(|_| Gone)
    }

    fn play(&mut self, n: usize, tick: u64) -> Result<(), Gone> {
        let Some(target) = self.acquire()? else {
            return Ok(());
        };
        let gpu = self.gpu;
        let device = &gpu.device;
        let mut encoder = device.create_command_encoder(&Default::default());
        let drawn = self
            .maker
            .render(&mut encoder, n, &self.picture)
            .map_err(|e| e.to_string())
            .and_then(|_| {
                self.blit
                    .encode(device, &mut encoder, &self.picture, &target.texture)
                    .map_err(|e| e.to_string())
            });
        if let Err(e) = drawn {
            self.fail(format!("frame {n}: {e}"), Some(target.slot));
            return Ok(());
        }
        self.last_scope_frame = Some(n);
        self.submit(encoder, n, tick, target.slot)?;
        let pic = self.picture.clone();
        self.maybe_emit_scope(&pic, false)
    }

    /// Frame `n` made into a picture of its own (a still), submitted.
    fn make(&mut self, n: usize) -> Result<wgpu::Texture, EngineError> {
        use wgpu::TextureUsages as U;
        let still = texture(
            self.gpu,
            self.staged_size,
            U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_DST,
        );
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        if let Err(e) = self.maker.render(&mut encoder, n, &still) {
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
        let still = match self.stills.get(n as i64) {
            Some(still) => still.clone(),
            None => match self.make(n) {
                Ok(still) => {
                    // a still pushed out is dropped (stills are few, made apart from the player's pool)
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
        if let Err(e) = self
            .blit
            .encode(&self.gpu.device, &mut encoder, &still, &target.texture)
        {
            self.fail(format!("frame {n}: {e}"), Some(target.slot));
            return Ok(());
        }
        self.last_scope_frame = Some(n);
        self.submit(encoder, n, 0, target.slot)?;
        self.maybe_emit_scope(&still, true)
    }

    fn ahead(&mut self, n: usize) {
        if self.stills.get(n as i64).is_some() {
            return;
        }
        // Speculative ahead work must not permanently fail the playback if a future frame fails.
        if let Ok(still) = self.make(n) {
            drop(self.stills.put(n as i64, still));
        }
    }

    fn cached(&mut self, n: usize) -> Result<(), Gone> {
        if n == 0 {
            self.cache = None;
            let opened = self
                .scheduler
                .cache()
                .map(|path| FrameSource::open(path, backend_for(self.importer), 0.0, true));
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
        if let Err(e) =
            self.blit
                .encode(device, &mut encoder, &self.cached_picture, &target.texture)
        {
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

        // 1. Scope poll failure cancels scope slot and returns true (keeps video delivery alive).
        let scope_target = scope_presenter.lock().unwrap().acquire().unwrap();
        let mut frames = Vec::new();
        let mut scopes = Vec::new();
        {
            let mut ctx = DeliveryTarget {
                device: &gpu.device,
                presenter: &presenter,
                scope_presenter: Some(&scope_presenter),
                shared: &shared,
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

            // 2. Subsequent video frame still delivers cleanly.
            let video_target = presenter.lock().unwrap().acquire().unwrap();
            let keep2 = handle_delivery(
                Delivery::Video {
                    n: 3,
                    tick: 0,
                    revision: 0,
                    request: 1,
                    slot: video_target.slot,
                    submission: dummy_submission(&gpu),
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

        // 3. Video poll failure cancels the slot, marks delivery_dead, and unblocks Producer::acquire().
        let t2 = presenter.lock().unwrap().acquire().unwrap();
        let mut ctx2 = DeliveryTarget {
            device: &gpu.device,
            presenter: &presenter,
            scope_presenter: Some(&scope_presenter),
            shared: &shared,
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
            },
            &mut ctx2,
            |_dev, _sub| Err("device lost".into()),
        );
        assert!(!keep3);
        assert_eq!(presenter.lock().unwrap().held(), 0);
        assert!(shared.delivery_dead.load(Ordering::Acquire));

        // Hold all slots so acquire() would block, then verify delivery_dead unblocks it.
        let _held = presenter.lock().unwrap().acquire().unwrap();
        let importer = Importer::new(&gpu).unwrap();
        let to_code = YuvToLinear::new(&gpu.device);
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
        let to_code = YuvToLinear::new(&gpu.device);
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

        // Demanded still(5) DOES record failure.
        let _ = producer.still(5);
        assert!(shared.failure.lock().unwrap().is_some());
    }

    #[test]
    fn request_validation_checks_bounds_and_numbering_before_audio() {
        let gpu = Gpu::new(false).expect("gpu");
        let presenter = DummyPresenter::new(&gpu, 2);
        let json = r#"{
            "schemaVersion": 15,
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
        let compositor = Compositor::new(&gpu.device, PICTURE);
        let pool = compositor.pool().clone();
        let pin = PinWarper::with_pool(&gpu.device, PICTURE, pool.clone());
        let effects = Effects::with_pool_and_color_spaces(
            &gpu.device,
            PICTURE,
            pool.clone(),
            Arc::new(ColorSpaceRegistry::with_defaults()),
        )
        .unwrap();
        let texts = Texts::new(&gpu.device, PICTURE);
        let transitions = Transitions::with_pool(&gpu.device, PICTURE, pool).unwrap();
        let offline_slate = crate::scene::offline_slate_picture(&gpu.device, &gpu.queue);
        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, HashMap::new());
        let project = Project::parse(
            r#"{"schemaVersion":15,"id":"p","name":"p","metadata":{"width":16,"height":16,"fps":30},"timeline":{"tracks":[],"items":[]}}"#,
        )
        .unwrap();

        let mut maker = ProjectMaker {
            device: &gpu.device,
            queue: &gpu.queue,
            compositor: &compositor,
            pin: &pin,
            effects: &effects,
            texts: &texts,
            transitions: &transitions,
            videos: &videos,
            retime: crate::retime::RetimePasses::new(PICTURE),
            stage_provider: None,
            project: project.clone(),
            revision: 0,
            pictures: HashMap::new(),
            picture_paths: HashMap::new(),
            offline_slate,
            size: (16, 16),
        };

        // 1. Initial upload loads png_a.
        maker
            .update(
                1,
                project.clone(),
                HashMap::from([("img".into(), png_a.clone())]),
            )
            .unwrap();
        assert!(maker.pictures.contains_key("img"));
        assert_eq!(maker.picture_paths.get("img"), Some(&png_a));

        // 2. Corrupt/delete png_a on disk while keeping the same path: unchanged path skips re-reading.
        std::fs::write(&png_a, b"not a png").unwrap();
        maker
            .update(
                2,
                project.clone(),
                HashMap::from([("img".into(), png_a.clone())]),
            )
            .unwrap();
        assert!(
            maker.pictures.contains_key("img"),
            "unchanged path must not re-read disk"
        );

        // 3. Changing path to png_b re-reads and updates picture_paths.
        maker
            .update(
                3,
                project.clone(),
                HashMap::from([("img".into(), png_b.clone())]),
            )
            .unwrap();
        assert!(maker.pictures.contains_key("img"));
        assert_eq!(maker.picture_paths.get("img"), Some(&png_b));

        // 4. Removing "img" from files prunes both pictures and picture_paths.
        maker.update(4, project, HashMap::new()).unwrap();
        assert!(!maker.pictures.contains_key("img"));
        assert!(!maker.picture_paths.contains_key("img"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
