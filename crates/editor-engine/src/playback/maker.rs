use super::Shared;
use super::kits::ProjectKits;
use crate::color_kit::{ColorKit, OutputTarget, kit_for_or_fallback};
use crate::lottie::LottieKit;
use crate::plan::FramePlan;
use crate::player::{EngineError, PICTURE, Passes, Player};
use crate::render_graph::multicam::{
    MulticamAngleFrame, MulticamGridLayout, MulticamGridSpec, render_multicam_grid_into,
};
use crate::render_graph::{Scene3dViewOptions, TwoTierNodeCache};
use crate::scene::{
    ClipStageProvider, FrameDrawer, VideoKit, VideoStagePrewarm, VideoStageRequest, place,
    resolve_shadow_piece_path, shadow_piece_at, shadow_piece_cache_key,
};
use crate::video::{PrefetchLayer, PrefetchOutcome, PrewarmRequest, PrewarmStats, Videos};
use editor_core::lottie::LottieTiming;
use editor_core::project::{Content, Draw, Layer, Project, RenderProject};
use editor_core::time::to_rate;
use editor_core::timeline::video::{frame_seconds, source_seconds};
use editor_gpu::color::{ColorSpaceRegistry, YuvToLinear};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::effects::blur::VectorBlur;
use editor_gpu::effects::flow::{FlowDetail, FlowSize, OpticalFlow};
use editor_gpu::interop::Importer;
use editor_gpu::reduce::Reduce;
use editor_gpu::stage::ClipStage;
use editor_gpu::viewport::Presentation;
use editor_gpu::working::WorkingFormat;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

pub(super) struct Stages {
    pub(super) importer: Importer,
    pub(super) to_code: YuvToLinear,
    reduce: Reduce,
    flow_raw: OpticalFlow,
    flow_staged: OpticalFlow,
    blur: VectorBlur,
    pub(super) stage: Option<Box<dyn ClipStage>>,
}

impl Stages {
    pub(super) fn new(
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

    pub(super) fn passes<'a>(&'a self, gpu: &'a Gpu) -> Passes<'a> {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderOutcome {
    Rendered,
    Cancelled,
}

pub trait Maker {
    fn render(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        n: usize,
        picture: &wgpu::Texture,
    ) -> Result<(), EngineError>;
    fn render_cancelable(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        n: usize,
        picture: &wgpu::Texture,
        is_cancelled: &(dyn Fn() -> bool + Sync),
        skip_lookahead: bool,
    ) -> Result<RenderOutcome, EngineError> {
        if is_cancelled() {
            return Ok(RenderOutcome::Cancelled);
        }
        let _ = skip_lookahead;
        self.render(encoder, n, picture)
            .map(|()| RenderOutcome::Rendered)
    }
    fn submitted(&mut self, queue: &wgpu::Queue);
    fn on_cache_hit(&mut self) {}
    fn abandoned(&mut self, queue: &wgpu::Queue);
    fn cancelled(&mut self, queue: &wgpu::Queue) {
        self.abandoned(queue);
    }
    fn reseeks(&self) -> usize;
    fn prewarm_stats(&self) -> PrewarmStats {
        PrewarmStats::default()
    }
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
    fn set_play_mode(&mut self, _playing: bool) {}
    fn used_play_downscale(&self) -> bool {
        false
    }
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

pub(super) struct ClipMaker<'a> {
    pub(super) player: Player<'a>,
    pub(super) plans: Vec<FramePlan>,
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

pub(super) struct ProjectMaker<'a> {
    pub(super) gpu: &'a Gpu,
    pub(super) device: &'a wgpu::Device,
    pub(super) queue: &'a wgpu::Queue,
    /// The kits the playback opened with, and those compiled when the project switched to the other working format.
    pub(super) kits: &'a ProjectKits,
    pub(super) switched: Option<Box<ProjectKits>>,
    pub(super) color_spaces: Arc<ColorSpaceRegistry>,
    pub(super) texture_pool_bytes: u64,
    pub(super) videos: &'a Videos<'a>,
    pub(super) retime: crate::retime::RetimePasses,
    pub(super) node_cache: TwoTierNodeCache,
    pub(super) lotties: LottieKit,
    pub(super) stage_provider: Option<Arc<dyn ClipStageProvider>>,
    pub(super) last_prewarms: Vec<VideoStagePrewarm>,
    pub(super) last_prewarm_playhead: i64,
    pub(super) project: RenderProject,
    pub(super) revision: u64,
    pub(super) pictures: HashMap<String, (Picture, (u32, u32))>,
    pub(super) picture_paths: HashMap<String, PathBuf>,
    pub(super) picture_svg_targets: HashMap<String, (u32, u32)>,
    pub(super) svg_cache: crate::svg_targets::SvgRasterCache,
    pub(super) offline_slate: (Rc<Picture>, (u32, u32)),
    pub(super) size: (u32, u32),
    pub(super) color: Option<Arc<ColorKit>>,
    pub(super) failed_color: Option<editor_core::project::ColorManagement>,
    pub(super) shared: Option<&'a Shared>,
    pub(super) output: OutputTarget,
    pub(super) hdr_view: bool,
    pub(super) camera_view: Scene3dViewOptions,
    pub(super) multicam_layout: Option<MulticamGridLayout>,
    pub(super) playing_mode: bool,
}

impl ProjectMaker<'_> {
    /// Keeps the colour kit in step with the project's colour management: a colour-managed project decodes PQ and
    /// HLG video to its own codes where the config takes them, so the retimed frames it staged are dropped.
    ///
    /// If the configured OCIO config cannot be loaded (e.g. a missing custom `.ocio` on another machine),
    /// playback falls back cleanly to unmanaged rendering and records a structured [`ColorConfigWarning`]
    /// instead of blocking project open or frame delivery.
    pub(super) fn sync_color(&mut self) -> Result<(), EngineError> {
        let wanted = self.project.color_management.as_ref();
        if self.color.as_ref().map(|k| k.settings()) == wanted
            && (wanted.is_some() || self.failed_color.is_none())
        {
            return Ok(());
        }
        if wanted.is_some() && self.failed_color.as_ref() == wanted {
            return Ok(());
        }
        let resolved = kit_for_or_fallback(self.device, &self.project, self.videos);
        let kit = resolved.kit.map(Arc::new);
        let failed = resolved.warning.as_ref().and_then(|_| wanted.cloned());
        if let Some(shared) = self.shared {
            shared.set_color_warning(resolved.warning);
        }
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
        let _ = self.render_with_cancel(encoder, n, picture, false, &|| false, false)?;
        Ok(())
    }

    fn render_cancelable(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        n: usize,
        picture: &wgpu::Texture,
        is_cancelled: &(dyn Fn() -> bool + Sync),
        skip_lookahead: bool,
    ) -> Result<RenderOutcome, EngineError> {
        self.render_with_cancel(encoder, n, picture, true, is_cancelled, skip_lookahead)
    }

    fn submitted(&mut self, queue: &wgpu::Queue) {
        self.videos.retire(queue);
        self.kits().texts.after_submit();
        self.node_cache.poll_pending_disk_writes(self.device);
        let pool = self.kits().compositor.pool();
        pool.advance_frame();
        pool.trim_stale(2);
    }

    fn on_cache_hit(&mut self) {
        self.videos.retire(self.queue);
        self.node_cache.poll_pending_disk_writes(self.device);
        let pool = self.kits().compositor.pool();
        pool.advance_frame();
        pool.trim_stale(2);
    }

    fn abandoned(&mut self, _queue: &wgpu::Queue) {
        self.node_cache.clear_vram();
        self.svg_cache.clear();
        self.lotties.clear_frames();
        self.retime.clear_caches();
        if let Some(switched) = &self.switched {
            switched.trim_idle();
        }
        self.videos.abandon();
    }

    fn cancelled(&mut self, _queue: &wgpu::Queue) {
        self.videos.abandon();
    }

    fn reseeks(&self) -> usize {
        self.videos.seeks()
    }

    fn prewarm_stats(&self) -> PrewarmStats {
        self.videos.prewarm_stats()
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

        let svg_targets = crate::svg_targets::project_svg_target_sizes(&project, Some(self.size));
        let files_empty = files.is_empty();
        let mut video_files = HashMap::new();
        let mut seen_pictures = HashSet::new();
        for (id, file) in files {
            if editor_media::picture::is_picture(&file) {
                seen_pictures.insert(id.clone());
                let same_path = self.picture_paths.get(&id) == Some(&file);
                let same_svg = !editor_media::picture::is_svg(&file)
                    || self.picture_svg_targets.get(&id) == svg_targets.get(&id);
                if same_path && same_svg && self.pictures.contains_key(&id) {
                    continue;
                }
                if let Ok((rgba, dim)) =
                    crate::svg_targets::read_project_picture(&svg_targets, &id, &file)
                {
                    let pic = Picture::upload(self.device, self.queue, &rgba, dim);
                    self.svg_cache.invalidate_media(&id);
                    self.pictures.insert(id.clone(), (pic, dim));
                    self.picture_paths.insert(id.clone(), file);
                    if let Some(&t) = svg_targets.get(&id) {
                        self.picture_svg_targets.insert(id, t);
                    } else {
                        self.picture_svg_targets.remove(&id);
                    }
                } else {
                    self.remove_picture(&id);
                }
            } else {
                self.remove_picture(&id);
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
            self.remove_picture(&id);
        }
        let svg_rescaled: Vec<(String, PathBuf)> = self
            .picture_paths
            .iter()
            .filter(|(id, path)| {
                editor_media::picture::is_svg(path)
                    && self.picture_svg_targets.get(*id) != svg_targets.get(*id)
            })
            .map(|(id, path)| (id.clone(), path.clone()))
            .collect();
        for (id, file) in svg_rescaled {
            if let Ok((rgba, dim)) =
                crate::svg_targets::read_project_picture(&svg_targets, &id, &file)
            {
                let pic = Picture::upload(self.device, self.queue, &rgba, dim);
                self.pictures.insert(id.clone(), (pic, dim));
                if let Some(&t) = svg_targets.get(&id) {
                    self.picture_svg_targets.insert(id, t);
                } else {
                    self.picture_svg_targets.remove(&id);
                }
            }
        }
        self.lotties.add_files(&video_files);
        self.videos.add_files(video_files);
        self.project = project;
        self.revision = revision;
        self.sync_stage_prewarms(self.last_prewarm_playhead);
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

    fn set_play_mode(&mut self, playing: bool) {
        self.playing_mode = playing;
    }

    fn used_play_downscale(&self) -> bool {
        self.videos.has_play_downscale()
    }

    fn reprioritize_stage_prewarms(&mut self, playhead: i64) {
        self.last_prewarm_playhead = playhead;
        self.sync_stage_prewarms(playhead);
    }

    fn ram_hashes(&self) -> Option<Vec<u64>> {
        let mut effective_media = self.picture_paths.clone();
        effective_media.extend(self.videos.original_files_snapshot());
        effective_media.extend(self.videos.proxies_snapshot());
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
    pub(super) fn kits(&self) -> &ProjectKits {
        self.switched.as_deref().unwrap_or(self.kits)
    }

    fn remove_picture(&mut self, id: &str) {
        self.svg_cache.invalidate_media(id);
        self.pictures.remove(id);
        self.picture_paths.remove(id);
        self.picture_svg_targets.remove(id);
    }

    fn sync_stage_prewarms(&mut self, playhead: i64) {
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

    fn collect_prefetch_layers(&self, frame: i64) -> Vec<PrefetchLayer> {
        let mut out = Vec::new();
        let orig_lookup = |id: &str| self.videos.original_path(id);
        let mut push_layer = |layer: &Layer| {
            let Content::Video {
                media_id,
                clip,
                motion_blur: None,
                shadow_pieces,
                shadow_ranges,
                ..
            } = &layer.content
            else {
                return;
            };
            let seconds = source_seconds(clip, frame, self.project.fps);
            if !shadow_pieces.is_empty() {
                let source_fps = clip.source_fps.unwrap_or(self.project.fps).max(1.0);
                let source_rate = to_rate(source_fps);
                if let Some(piece) =
                    shadow_piece_at(shadow_pieces, shadow_ranges, source_rate, seconds)
                    && let Some(path) = resolve_shadow_piece_path(
                        piece,
                        self.videos.original_path(media_id).as_deref(),
                        Some(&orig_lookup),
                    )
                {
                    out.push(PrefetchLayer {
                        layer_id: layer.id.clone(),
                        cache_key: shadow_piece_cache_key(media_id, piece),
                        path,
                        seconds: (seconds - frame_seconds(source_rate, piece.start_frame)).max(0.0),
                    });
                    if piece.patch.is_none() {
                        return;
                    }
                }
            }
            if let Some(path) = self.videos.resolved_path(media_id) {
                out.push(PrefetchLayer {
                    layer_id: layer.id.clone(),
                    cache_key: media_id.clone(),
                    path,
                    seconds,
                });
            }
        };
        for draw in self.project.timeline.draws_at(frame) {
            match draw {
                Draw::Layer(layer) => push_layer(layer),
                Draw::Transition(t) => {
                    push_layer(&t.left);
                    push_layer(&t.right);
                }
                Draw::Adjustment(_) => {}
            }
        }
        out
    }

    fn render_with_cancel(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        n: usize,
        picture: &wgpu::Texture,
        cancelable: bool,
        is_cancelled: &(dyn Fn() -> bool + Sync),
        skip_lookahead: bool,
    ) -> Result<RenderOutcome, EngineError> {
        if is_cancelled() {
            return Ok(RenderOutcome::Cancelled);
        }
        let kits = self.kits();
        kits.compositor.pool().advance_frame();
        if self.playing_mode && self.multicam_layout.is_none() {
            self.videos
                .set_play_target_sizes(super::collect_play_video_target_sizes(
                    &self.project,
                    n as i64,
                    self.size,
                ));
        } else {
            self.videos.clear_play_target_sizes();
        }
        if let Some(layout) = self.multicam_layout
            && self.try_render_multicam(encoder, n as i64, picture, layout, &kits.compositor)?
        {
            if !skip_lookahead && !is_cancelled() {
                self.prewarm_upcoming_clips(n as i64);
            }
            return Ok(RenderOutcome::Rendered);
        }
        // Parallel prefetch runs for interruptible stills and multi-layer playback frames.
        let prefetch = self.collect_prefetch_layers(n as i64);
        if (cancelable || prefetch.len() >= 2)
            && !prefetch.is_empty()
            && (self
                .videos
                .prefetch_layers(encoder, &prefetch, is_cancelled)
                == PrefetchOutcome::Cancelled
                || is_cancelled())
        {
            return Ok(RenderOutcome::Cancelled);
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
            require_providers: false,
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
            node_cache: (!self.videos.has_play_downscale()).then_some(&self.node_cache),
            svg_cache: Some(&self.svg_cache),
            color: self.color.as_deref(),
        };
        // Scene evaluation may cache textures written by this encoder. Once
        // it starts, submit the commands even if the request becomes stale.
        // The producer checks the request again before presenting the still.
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
        if !skip_lookahead && !is_cancelled() {
            self.prewarm_upcoming_clips(n as i64);
        }
        Ok(RenderOutcome::Rendered)
    }

    /// Draws the project's next frames in `requested` (or half float where the adapter cannot filter 32-bit float),
    /// compiling the other format's kits once; the playback keeps its half-float canvas either way.
    fn switch_working_format(&mut self, requested: WorkingFormat) -> Result<(), EngineError> {
        let working = crate::kits::working_format_for(self.device, requested);
        if working == self.kits().working {
            return Ok(());
        }
        self.node_cache.clear_vram();
        self.svg_cache.clear();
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
        let mut requests: Vec<PrewarmRequest> = Vec::new();
        if let Some(layout) = self.multicam_layout {
            let max_from = frame.saturating_add(lookahead_frames);
            let fps = self.project.fps.max(1.0);
            for layer in self.project.timeline.layers() {
                if !layer.enabled || !self.project.timeline.track_visible(&layer.track_id) {
                    continue;
                }
                let end = layer.from.saturating_add(layer.duration_in_frames);
                if layer.from > max_from || end <= frame {
                    continue;
                }
                let Ok(Some(mc)) = editor_core::multicam::MulticamSequence::from_layer_metadata(
                    layer.metadata.as_ref(),
                ) else {
                    continue;
                };
                let effective_layout = if mc.angles.len() > layout.capacity() {
                    MulticamGridLayout::for_angle_count(mc.angles.len())
                } else {
                    layout
                };
                let target_frame = layer.from.max(frame);
                let local_frame = (target_frame - layer.from).max(0);
                for (idx, angle) in mc
                    .angles
                    .iter()
                    .take(effective_layout.capacity())
                    .enumerate()
                {
                    let Some(path) = self.videos.resolved_path(&angle.media_id) else {
                        continue;
                    };
                    let angle_frame = (local_frame + angle.sync_offset_frames).max(0);
                    requests.push(PrewarmRequest {
                        layer_id: format!("multicam:{}:{idx}", layer.id),
                        cache_key: angle.media_id.clone(),
                        path,
                        start_seconds: (angle_frame as f64) / fps,
                    });
                }
            }
        }
        let upcoming = self
            .project
            .upcoming_video_clips(frame, lookahead_frames, 4);
        let orig_lookup = |id: &str| self.videos.original_path(id);
        for c in upcoming {
            if let Some(piece) = &c.shadow_piece
                && let Some(piece_path) = resolve_shadow_piece_path(
                    piece,
                    self.videos.original_path(&c.media_id).as_deref(),
                    Some(&orig_lookup),
                )
            {
                let source_rate = to_rate(c.source_fps);
                let piece_start = frame_seconds(source_rate, piece.start_frame);
                requests.push(PrewarmRequest {
                    layer_id: c.layer_id.clone(),
                    cache_key: shadow_piece_cache_key(&c.media_id, piece),
                    path: piece_path,
                    start_seconds: (c.start_seconds - piece_start).max(0.0),
                });
                if piece.patch.is_none() {
                    continue;
                }
            }
            if let Some(path) = self.videos.resolved_path(&c.media_id) {
                requests.push(PrewarmRequest {
                    layer_id: c.layer_id,
                    cache_key: c.media_id,
                    path,
                    start_seconds: c.start_seconds,
                });
            }
        }
        if !requests.is_empty() {
            self.videos.prewarm_requests(&requests);
        }
    }
}

pub(super) fn collect_stage_prewarms(
    project: &Project,
    files: &HashMap<String, PathBuf>,
    playhead: i64,
) -> Vec<VideoStagePrewarm> {
    let collect = |tl: &editor_core::project::Timeline, fps: f64, comp: Option<&str>| {
        let mut rows: Vec<(i64, i64, VideoStagePrewarm)> = tl
            .layers()
            .iter()
            .filter(|l| l.enabled)
            .filter_map(|l| {
                let Content::Video {
                    media_id,
                    clip,
                    stabilization: Some(s),
                    ..
                } = &l.content
                else {
                    return None;
                };
                if !s.enabled {
                    return None;
                }
                let source_fps = clip.source_fps.unwrap_or(fps).max(1.0);
                let req = VideoStagePrewarm {
                    original_path: files.get(media_id)?.clone(),
                    source_rate: to_rate(source_fps),
                    project_size: project.stabilization_target_size(comp, s),
                    settings: (**s).clone(),
                    source_trim: VideoStageRequest::trimmed_source_span(clip, l, fps),
                };
                Some((l.from, l.from.saturating_add(l.duration_in_frames), req))
            })
            .collect();
        rows.sort_by_key(|(from, ..)| *from);
        rows
    };
    let (mut out, mut passed) = (Vec::new(), Vec::new());
    for (_, end, req) in collect(&project.timeline, project.fps, None) {
        if end > playhead {
            out.push(req);
        } else {
            passed.push(req);
        }
    }
    out.extend(passed);
    let mut comps: Vec<_> = project.compositions.iter().collect();
    comps.sort_by(|a, b| a.0.cmp(b.0));
    for (id, comp) in comps {
        out.extend(
            collect(&comp.timeline, comp.fps, Some(id))
                .into_iter()
                .map(|(_, _, r)| r),
        );
    }
    out
}
