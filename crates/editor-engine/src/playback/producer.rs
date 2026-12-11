use super::kits::ProjectKits;
use super::maker::{ClipMaker, Maker, ProjectMaker, Stages};
use super::{
    ClipSetup, Delivered, Delivery, Message, RamPreviewTracker, ReadbackJob, RenderProjectSetup,
    ScopeDelivered, Shared, gop_cache,
};
use crate::color_kit::OutputTarget;
use crate::lottie::LottieKit;
use crate::lru::Lru;
use crate::plan::{ClipPlayback, FramePlan};
use crate::player::{EngineError, Player, PlayerOptions, texture};
use crate::ram_cache::{
    EvictPolicy, InsertOutcome, MemoryBudget, PreviewRamCache, RamPreviewState,
    encode_bgra_to_ycbcr420,
};
use crate::render_graph::{Scene3dViewOptions, TwoTierNodeCache};
use crate::schedule::{Action, Request, Scheduler};
use crate::source::backend_for;
use crate::video::Videos;
use editor_core::time::Rate;
use editor_gpu::color::{ColorSpaceRegistry, Conversion, YuvToLinear};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_gpu::scopes::{ScopeConfig, ScopeRenderer};
use editor_gpu::viewport::{Blit, FramePresenter, Presentation, Target};
use editor_media::ahead::FrameSource;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const GRACE: Duration = Duration::from_millis(5);
/// How long a reverse play waits for its clock to reach the next frame before it looks at its messages again.
const REVERSE_POLL: Duration = Duration::from_millis(2);

const STILLS: usize = 4;

pub(super) struct DeliveryTarget<'a, P, F, S> {
    pub(super) device: &'a wgpu::Device,
    pub(super) presenter: &'a Mutex<P>,
    pub(super) scope_presenter: Option<&'a Mutex<P>>,
    pub(super) shared: &'a Shared,
    pub(super) ram_cache: Option<&'a Arc<Mutex<PreviewRamCache>>>,
    pub(super) ram_state: Option<&'a Arc<Mutex<RamPreviewTracker>>>,
    pub(super) readback_pool: Option<&'a Arc<Mutex<Vec<wgpu::Buffer>>>>,
    pub(super) on_frame: F,
    pub(super) on_scope: S,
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

pub(super) fn handle_delivery<P, F, S>(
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

pub(super) fn cancel_delivery_slot<P: FramePresenter>(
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

fn first_source(plan: &FramePlan) -> i64 {
    match plan {
        FramePlan::Frame(i) => *i,
        FramePlan::Vector { jobs, .. } => jobs[0].0,
    }
}

pub(super) fn produce<P: FramePresenter>(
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

#[allow(clippy::too_many_arguments)]
pub(super) fn produce_project<P: FramePresenter>(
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

pub(super) struct Gone;

pub(super) struct Producer<'a, P> {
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
    pub(super) fn new(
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

    pub(super) fn acquire(&mut self) -> Result<Option<Target>, Gone> {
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

    pub(super) fn still(&mut self, n: usize) -> Result<(), Gone> {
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

    pub(super) fn ahead(&mut self, n: usize) {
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
