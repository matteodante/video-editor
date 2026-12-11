use super::producer::{
    DeliveryTarget, cancel_delivery_slot, handle_delivery, produce, produce_project,
};
use super::{
    AudioSink, ClipSetup, Delivered, Delivery, Message, Playback, ProjectSetup, RamPreviewTracker,
    RenderProjectSetup, Running, ScopeDelivered, Shared, gop_cache,
};
use crate::audio_out::{AudioOutput, AudioTelemetry};
use crate::color_kit::ColorConfigWarning;
use crate::player::{EngineError, PICTURE};
use crate::ram_cache::{MemoryBudget, PreviewRamCache, RamCacheStatus, RamPreviewState};
use crate::render_graph::Scene3dViewOptions;
use crate::render_graph::multicam::MulticamGridLayout;
use crate::reverse_audio::{ReverseAudio, is_reverse_speed};
use crate::schedule::{Request, Span};
use editor_core::audio::AudioPlan;
use editor_core::project::Project;
use editor_core::time::Rate;
use editor_gpu::color::ColorSpaceRegistry;
use editor_gpu::device::Gpu;
use editor_gpu::scopes::ScopeConfig;
use editor_gpu::viewport::FramePresenter;
use editor_gpu::working;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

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
