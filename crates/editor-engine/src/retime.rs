use crate::scene::{EffectKit, VideoKit, VideoStageRequest, fetch_video_source_frame};
use editor_core::project::{MotionBlurSpec, ShadowPiece, ShadowRange, StabilizationSettings};
use editor_core::time::{Rate, to_rate};
use editor_core::timeline::motion_blur::{
    MotionBlurSample, plan_motion_blur, restrict_to_source_range,
};
use editor_core::timeline::video::{VideoClip, frame_seconds, source_frame};
use editor_gpu::compositing::Picture;
use editor_gpu::effects::blur::{FlowPair, GatherStep, VectorBlur, VectorSample};
use editor_gpu::effects::flow::{FlowDetail, FlowEdges, FlowSize, GapFlow, OpticalFlow};
use editor_gpu::pool::TexturePool;
use editor_gpu::working::{self, WorkingFormat};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::rc::Rc;

const MAX_PASS_ENTRIES: usize = 4;
const MAX_GAP_ENTRIES: usize = 8;
const MAX_STAGED_ENTRIES: usize = 8;
const MAX_PREVIEW_RAMP_SAMPLES: usize = 2;

type RetimeKey = (u32, u32, bool);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct GapCacheKey {
    media_id: String,
    layer_id: String,
    gap_first: i64,
    size: (u32, u32),
    high_detail: bool,
    stage_tag: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct StagedCacheKey {
    media_id: String,
    layer_id: String,
    src_idx: i64,
    project_size: (u32, u32),
    stage_tag: u64,
}

pub(crate) struct RetimedFrame {
    pub picture: Rc<Picture>,
    pub size: (u32, u32),
    pub offline: bool,
    pub staged: bool,
    pub input_color_applied: bool,
    /// What the picture holds ([`VideoFrame::signal`](crate::video::VideoFrame::signal)), or `None`
    /// when a direct OCIO input transform already converted it into the project's working space.
    pub signal: Option<crate::color_kit::Signal>,
}

#[derive(Default)]
struct RetimeState {
    passes: Vec<(RetimeKey, (OpticalFlow, VectorBlur))>,
    gaps: Vec<(GapCacheKey, Rc<GapFlow>)>,
    spare_gaps: HashMap<RetimeKey, Vec<GapFlow>>,
    staged: Vec<(StagedCacheKey, StagedSource)>,
}

impl RetimeState {
    fn pass_pair(
        &mut self,
        device: &wgpu::Device,
        working: WorkingFormat,
        size: (u32, u32),
        high_detail: bool,
    ) -> &(OpticalFlow, VectorBlur) {
        let key = (size.0.max(1), size.1.max(1), high_detail);
        if let Some(pos) = self.passes.iter().position(|(k, _)| *k == key) {
            let entry = self.passes.remove(pos);
            self.passes.push(entry);
        } else {
            if self.passes.len() >= MAX_PASS_ENTRIES {
                self.passes.remove(0);
            }
            let frame_size = FlowSize {
                width: key.0,
                height: key.1,
            };
            let detail = if high_detail {
                FlowDetail::High
            } else {
                FlowDetail::Normal
            };
            let flow = OpticalFlow::new(device, working, frame_size, detail);
            let blur = VectorBlur::new(device, working, frame_size, flow.flow_size);
            self.passes.push((key, (flow, blur)));
        }
        &self.passes[self.passes.len().saturating_sub(1)].1
    }

    fn get_or_measure_gap(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        working: WorkingFormat,
        key: GapCacheKey,
        first: &wgpu::Texture,
        second: &wgpu::Texture,
    ) -> Rc<GapFlow> {
        if let Some(pos) = self.gaps.iter().position(|(k, _)| *k == key) {
            let entry = self.gaps.remove(pos);
            let hit = entry.1.clone();
            self.gaps.push(entry);
            return hit;
        }
        let pass_key = (key.size.0.max(1), key.size.1.max(1), key.high_detail);
        let reuse = self.spare_gaps.get_mut(&pass_key).and_then(Vec::pop);
        let gap = {
            let (flow, _) = self.pass_pair(device, working, key.size, key.high_detail);
            Rc::new(flow.measure_into(device, encoder, first, second, reuse))
        };
        if self.gaps.len() >= MAX_GAP_ENTRIES {
            let (evicted_key, evicted_val) = self.gaps.remove(0);
            if let Ok(owned) = Rc::try_unwrap(evicted_val) {
                let evicted_pass_key = (
                    evicted_key.size.0.max(1),
                    evicted_key.size.1.max(1),
                    evicted_key.high_detail,
                );
                let bucket = self.spare_gaps.entry(evicted_pass_key).or_default();
                if bucket.len() < 2 {
                    bucket.push(owned);
                }
            }
        }
        self.gaps.push((key, gap.clone()));
        gap
    }

    fn get_staged(&mut self, key: &StagedCacheKey) -> Option<StagedSource> {
        let pos = self.staged.iter().position(|(k, _)| k == key)?;
        let entry = self.staged.remove(pos);
        let hit = entry.1.clone();
        self.staged.push(entry);
        Some(hit)
    }

    fn insert_staged(&mut self, key: StagedCacheKey, val: StagedSource) {
        if let Some(pos) = self.staged.iter().position(|(k, _)| k == &key) {
            self.staged.remove(pos);
        } else if self.staged.len() >= MAX_STAGED_ENTRIES {
            self.staged.remove(0);
        }
        self.staged.push((key, val));
    }
}

pub struct RetimePasses {
    working: WorkingFormat,
    format: wgpu::TextureFormat,
    preview_fast_ramp: bool,
    state: RefCell<RetimeState>,
}

#[derive(Clone)]
struct StagedSource {
    picture: Rc<Picture>,
    texture: Option<Rc<wgpu::Texture>>,
    size: (u32, u32),
    offline: bool,
    staged: bool,
    input_color_applied: bool,
    signal: Option<crate::color_kit::Signal>,
}

impl StagedSource {
    fn tex(&self) -> Option<&wgpu::Texture> {
        self.picture.texture().or(self.texture.as_deref())
    }

    fn into_retimed(self) -> RetimedFrame {
        RetimedFrame {
            picture: self.picture,
            size: self.size,
            offline: self.offline,
            staged: self.staged,
            input_color_applied: self.input_color_applied,
            signal: self.signal,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_stage_tag(
    orig_path: Option<&Path>,
    resolved_path: Option<&Path>,
    source_fps: f64,
    input_color: Option<&str>,
    stabilization: Option<&StabilizationSettings>,
    framing: Option<(f64, f64)>,
    shadow_pieces: &[ShadowPiece],
    shadow_ranges: &[ShadowRange],
) -> u64 {
    let mut h = DefaultHasher::new();
    orig_path.hash(&mut h);
    resolved_path.hash(&mut h);
    source_fps.to_bits().hash(&mut h);
    input_color.hash(&mut h);
    if let Some(s) = stabilization.filter(|s| s.enabled) {
        true.hash(&mut h);
        s.method.hash(&mut h);
        for (k, v) in &s.params {
            k.hash(&mut h);
            v.to_bits().hash(&mut h);
        }
        s.fov.to_bits().hash(&mut h);
        s.horizon_lock_percent.to_bits().hash(&mut h);
        s.horizon_lock_roll.to_bits().hash(&mut h);
        s.adaptive_zoom_seconds.to_bits().hash(&mut h);
        s.lens_profile.hash(&mut h);
        if let Some((fx, fy)) = framing {
            ((fx * 10_000.0).round() as i64).hash(&mut h);
            ((fy * 10_000.0).round() as i64).hash(&mut h);
        }
    }
    for p in shadow_pieces {
        p.job_id.hash(&mut h);
        p.start_frame.hash(&mut h);
        p.frames.hash(&mut h);
        p.path.hash(&mut h);
        p.file_name.hash(&mut h);
    }
    for r in shadow_ranges {
        r.job_id.hash(&mut h);
        r.start_frame.hash(&mut h);
        r.end_frame.hash(&mut h);
    }
    h.finish()
}

fn compact_preview_ramp_samples(samples: &[MotionBlurSample]) -> Vec<MotionBlurSample> {
    if samples.len() <= MAX_PREVIEW_RAMP_SAMPLES {
        return samples
            .iter()
            .map(|s| MotionBlurSample {
                source_frame: s.source_frame,
                weight: s.weight,
                extent: 0.0,
            })
            .collect();
    }
    let last_idx = samples.len() - 1;
    let first_frame = samples[0].source_frame;
    let last_frame = samples[last_idx].source_frame;
    if first_frame == last_frame {
        return vec![MotionBlurSample {
            source_frame: first_frame,
            weight: 1.0,
            extent: 0.0,
        }];
    }
    let mut w_first = 0.0_f64;
    let mut w_last = 0.0_f64;
    for (i, s) in samples.iter().enumerate() {
        let t = i as f64 / last_idx as f64;
        w_first += s.weight * (1.0 - t);
        w_last += s.weight * t;
    }
    let sum = (w_first + w_last).max(1e-9);
    vec![
        MotionBlurSample {
            source_frame: first_frame,
            weight: w_first / sum,
            extent: 0.0,
        },
        MotionBlurSample {
            source_frame: last_frame,
            weight: w_last / sum,
            extent: 0.0,
        },
    ]
}

impl RetimePasses {
    /// Retimes and motion-blurs pictures of the `working` format.
    pub fn new(working: WorkingFormat) -> Self {
        Self {
            working,
            format: working::texture_format(working),
            preview_fast_ramp: false,
            state: RefCell::new(RetimeState::default()),
        }
    }

    pub fn for_preview(working: WorkingFormat) -> Self {
        Self {
            preview_fast_ramp: true,
            ..Self::new(working)
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_video_layer(
        &self,
        device: &wgpu::Device,
        queue: Option<&wgpu::Queue>,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        kit: &VideoKit<'_>,
        effects: Option<&EffectKit<'_>>,
        color: Option<&crate::color_kit::ColorKit>,
        layer_id: &str,
        media_id: &str,
        orig_path: Option<&Path>,
        clip: &VideoClip,
        project_size: (u32, u32),
        project_fps: f64,
        timeline_frame: i64,
        stabilization: Option<&StabilizationSettings>,
        framing: Option<(f64, f64)>,
        input_color: Option<&str>,
        shadow_pieces: &[ShadowPiece],
        shadow_ranges: &[ShadowRange],
        mb: &MotionBlurSpec,
        strict_export: bool,
    ) -> Result<Option<RetimedFrame>, String> {
        let source_fps = clip.source_fps.unwrap_or(project_fps).max(1.0);
        let source_rate = to_rate(source_fps);
        let project_rate = to_rate(project_fps);
        let resolved_path = kit.resolved_path.and_then(|f| f(media_id));
        let mut stage_tag = compute_stage_tag(
            orig_path,
            resolved_path.as_deref(),
            source_fps,
            input_color,
            stabilization,
            framing,
            shadow_pieces,
            shadow_ranges,
        );
        if let Some(ck) = color {
            let mut h = DefaultHasher::new();
            stage_tag.hash(&mut h);
            let s = ck.settings();
            s.config.hash(&mut h);
            s.working_space.hash(&mut h);
            s.display.hash(&mut h);
            s.view.hash(&mut h);
            s.hdr_view.hash(&mut h);
            stage_tag = h.finish();
        }

        let decode_and_stage = |encoder: &mut wgpu::CommandEncoder,
                                src_idx: i64|
         -> Result<Option<StagedSource>, String> {
            let idx = src_idx.max(0);
            let staged_key = StagedCacheKey {
                media_id: media_id.to_string(),
                layer_id: layer_id.to_string(),
                src_idx: idx,
                project_size,
                stage_tag,
            };
            if let Some(hit) = self.state.borrow_mut().get_staged(&staged_key) {
                return Ok(Some(hit));
            }
            let seconds = frame_seconds(source_rate, idx);
            let Some(video) = fetch_video_source_frame(
                kit,
                encoder,
                layer_id,
                media_id,
                orig_path,
                shadow_pieces,
                shadow_ranges,
                source_fps,
                seconds,
                strict_export,
            )?
            else {
                return Ok(None);
            };
            let mut picture = video.picture;
            let mut texture = video.texture;
            let mut size = video.size;
            let offline = video.offline;
            let mut signal = Some(video.signal);
            let mut staged = false;
            if !offline
                && let Some(stab) = stabilization
                && stab.enabled
                && let (Some(src_tex), Some(stages), Some(queue), Some(original)) =
                    (texture.as_deref(), kit.stages, kit.queue, orig_path)
            {
                let req = VideoStageRequest {
                    layer_id,
                    media_id,
                    original_path: original,
                    source_frame: idx as f64,
                    source_rate: clip
                        .source_fps
                        .map(to_rate)
                        .unwrap_or_else(|| Rate::new(project_rate.num, project_rate.den)),
                    input_size: size,
                    project_size,
                    framing,
                    settings: stab,
                };
                if let Some((out_pic, out_dim)) = stages.apply_video_stage(
                    device,
                    queue,
                    encoder,
                    pool,
                    self.format,
                    src_tex,
                    &req,
                )? {
                    picture = Rc::new(out_pic);
                    texture = None;
                    size = out_dim;
                    staged = true;
                }
            }
            let mut input_color_applied = false;
            if !offline
                && let (Some(color_id), Some(fx_kit)) = (input_color, effects)
                && let Some(space) = fx_kit.chain.color_spaces().get(color_id)
            {
                if let Some(color_kit) = color
                    && let Some(ocio_name) = space.ocio_space()
                    && color_kit.has_space(ocio_name)
                {
                    let gpu_queue = queue.or(kit.queue).ok_or(
                        "a colour-managed project, with no GPU queue to bake its transforms",
                    )?;
                    picture = Rc::new(color_kit.to_working_from_space(
                        device,
                        gpu_queue,
                        encoder,
                        pool,
                        &picture,
                        size,
                        self.format,
                        ocio_name,
                    )?);
                    texture = None;
                    input_color_applied = true;
                    signal = None;
                } else {
                    picture = Rc::new(fx_kit.chain.apply_input_color(
                        device,
                        encoder,
                        &picture,
                        size,
                        space.as_ref(),
                    )?);
                    texture = None;
                    input_color_applied = true;
                }
            }
            let result = StagedSource {
                picture,
                texture,
                size,
                offline,
                staged,
                input_color_applied,
                signal,
            };
            if !result.offline {
                self.state
                    .borrow_mut()
                    .insert_staged(staged_key, result.clone());
            }
            Ok(Some(result))
        };

        if timeline_frame < clip.from {
            let pre_idx = source_frame(clip, timeline_frame, project_fps);
            return Ok(decode_and_stage(encoder, pre_idx)?.map(StagedSource::into_retimed));
        }

        let clip_frame = timeline_frame - clip.from;
        let plan = plan_motion_blur(
            &clip.timing,
            clip_frame,
            project_rate,
            mb.shutter_degrees,
            mb.smooth_slow_motion,
        )
        .map_err(|e| format!("motion blur `{layer_id}`: {e}"))?;

        let max_source_frames = clip
            .source_duration
            .filter(|d| d.is_finite() && *d >= 1.0)
            .map(|d| d.floor() as i64)
            .unwrap_or(1_000_000_000);
        let mut samples = restrict_to_source_range(&plan.samples, max_source_frames)
            .map_err(|e| format!("motion blur `{layer_id}`: {e}"))?;
        let flow_phase = plan.flow_phase.filter(|_| samples.len() == 2);
        let fast_ramp_preview =
            self.preview_fast_ramp && flow_phase.is_none() && samples.len() >= 2;
        if fast_ramp_preview {
            samples = compact_preview_ramp_samples(&samples);
        }

        if samples.len() == 1 && flow_phase.is_none() && (samples[0].extent as f32) <= 0.0 {
            return Ok(
                decode_and_stage(encoder, samples[0].source_frame)?.map(StagedSource::into_retimed)
            );
        }

        let mut needed = BTreeSet::new();
        for s in &samples {
            needed.insert(s.source_frame);
            if !fast_ramp_preview
                && mb.shutter_degrees > 0.0
                && flow_phase.is_none()
                && (s.extent as f32) > 0.0
            {
                if s.source_frame > 0 {
                    needed.insert(s.source_frame - 1);
                }
                if s.source_frame + 1 < max_source_frames {
                    needed.insert(s.source_frame + 1);
                }
            }
        }
        let mut staged: HashMap<i64, StagedSource> = HashMap::new();
        for idx in needed {
            if let Some(frame) = decode_and_stage(encoder, idx)? {
                if frame.offline {
                    return Ok(Some(frame.into_retimed()));
                }
                staged.insert(idx, frame);
            }
        }

        if let Some(phase) = flow_phase {
            let f0_idx = samples[0].source_frame;
            let f1_idx = samples[1].source_frame;
            let Some(s0) = staged.get(&f0_idx) else {
                return Ok(None);
            };
            let Some(s1) = staged.get(&f1_idx) else {
                return Ok(Some(RetimedFrame {
                    picture: s0.picture.clone(),
                    size: s0.size,
                    offline: false,
                    staged: s0.staged,
                    input_color_applied: s0.input_color_applied,
                    signal: s0.signal,
                }));
            };
            if s0.size != s1.size {
                return Ok(Some(RetimedFrame {
                    picture: s0.picture.clone(),
                    size: s0.size,
                    offline: false,
                    staged: s0.staged,
                    input_color_applied: s0.input_color_applied,
                    signal: s0.signal,
                }));
            }
            let (Some(t0), Some(t1)) = (s0.tex(), s1.tex()) else {
                return Ok(Some(RetimedFrame {
                    picture: s0.picture.clone(),
                    size: s0.size,
                    offline: false,
                    staged: s0.staged,
                    input_color_applied: s0.input_color_applied,
                    signal: s0.signal,
                }));
            };
            let size = s0.size;
            let edges = if mb.nearest_edges {
                FlowEdges::Nearest
            } else {
                FlowEdges::Mix
            };
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let interp = pool.take(device, "retime-interp", size, self.format, usage);
            let gap_key = GapCacheKey {
                media_id: media_id.to_string(),
                layer_id: layer_id.to_string(),
                gap_first: f0_idx,
                size,
                high_detail: mb.high_detail,
                stage_tag,
            };
            let gap = {
                let mut state = self.state.borrow_mut();
                let gap = state.get_or_measure_gap(device, encoder, self.working, gap_key, t0, t1);
                let (flow, _) = state.pass_pair(device, self.working, size, mb.high_detail);
                flow.interpolate(
                    device,
                    encoder,
                    t0,
                    t1,
                    &gap,
                    (phase as f32).clamp(1e-4, 1.0 - 1e-4),
                    interp.view(),
                    edges,
                );
                gap
            };
            let slow_extent = samples[0].extent as f32;
            if mb.shutter_degrees > 0.0 && slow_extent > 0.0 {
                let blurred = pool.take(device, "retime-blur", size, self.format, usage);
                let mut state = self.state.borrow_mut();
                let (_, blur) = state.pass_pair(device, self.working, size, mb.high_detail);
                let pair = FlowPair::from(gap.as_ref());
                let sample = VectorSample {
                    picture: interp.texture(),
                    before: Some(pair),
                    after: Some(pair),
                    extent: slow_extent,
                    weight: 1.0,
                };
                blur.pass_at_phase(
                    device,
                    encoder,
                    &sample,
                    phase as f32,
                    GatherStep::Only,
                    Some(blurred.view()),
                )?;
                return Ok(Some(RetimedFrame {
                    picture: Rc::new(Picture::from_pooled(blurred)),
                    size,
                    offline: false,
                    staged: s0.staged,
                    input_color_applied: s0.input_color_applied,
                    signal: s0.signal,
                }));
            }
            return Ok(Some(RetimedFrame {
                picture: Rc::new(Picture::from_pooled(interp)),
                size,
                offline: false,
                staged: s0.staged,
                input_color_applied: s0.input_color_applied,
                signal: s0.signal,
            }));
        }

        let Some(first_src) = staged.get(&samples[0].source_frame) else {
            return Ok(None);
        };
        let size = first_src.size;
        let any_staged = first_src.staged;
        let any_color = first_src.input_color_applied;
        let active: Vec<&MotionBlurSample> = samples
            .iter()
            .filter(|s| {
                staged
                    .get(&s.source_frame)
                    .is_some_and(|st| st.size == size && st.tex().is_some())
            })
            .collect();
        if active.is_empty() {
            return Ok(Some(RetimedFrame {
                picture: first_src.picture.clone(),
                size,
                offline: false,
                staged: any_staged,
                input_color_applied: any_color,
                signal: first_src.signal,
            }));
        }
        if active.len() == 1 && (mb.shutter_degrees <= 0.0 || (active[0].extent as f32) <= 0.0) {
            let s = &staged[&active[0].source_frame];
            return Ok(Some(RetimedFrame {
                picture: s.picture.clone(),
                size,
                offline: false,
                staged: s.staged,
                input_color_applied: s.input_color_applied,
                signal: s.signal,
            }));
        }

        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let output = pool.take(device, "retime-vector-blur", size, self.format, usage);

        let mut gaps: HashMap<i64, Rc<GapFlow>> = HashMap::new();
        {
            let mut state = self.state.borrow_mut();
            let mut measure_adjacent = |first_idx: i64| {
                if gaps.contains_key(&first_idx) {
                    return;
                }
                if let (Some(a), Some(b)) = (staged.get(&first_idx), staged.get(&(first_idx + 1)))
                    && a.size == size
                    && b.size == size
                    && let (Some(ta), Some(tb)) = (a.tex(), b.tex())
                {
                    let key = GapCacheKey {
                        media_id: media_id.to_string(),
                        layer_id: layer_id.to_string(),
                        gap_first: first_idx,
                        size,
                        high_detail: mb.high_detail,
                        stage_tag,
                    };
                    let gap = state.get_or_measure_gap(device, encoder, self.working, key, ta, tb);
                    gaps.insert(first_idx, gap);
                }
            };
            let need_motion = mb.shutter_degrees > 0.0 && !fast_ramp_preview;
            if need_motion {
                for s in &active {
                    if (s.extent as f32) > 0.0 {
                        if s.source_frame > 0 {
                            measure_adjacent(s.source_frame - 1);
                        }
                        if s.source_frame + 1 < max_source_frames {
                            measure_adjacent(s.source_frame);
                        }
                    }
                }
            }

            let (_, blur) = state.pass_pair(device, self.working, size, mb.high_detail);
            let weight_sum: f64 = active.iter().map(|s| s.weight).sum();
            let count = active.len();
            for (i, s) in active.iter().enumerate() {
                let st = &staged[&s.source_frame];
                let Some(tex) = st.tex() else {
                    return Err("missing staged video texture".into());
                };
                let step = if count == 1 {
                    GatherStep::Only
                } else if i == 0 {
                    GatherStep::First
                } else if i + 1 == count {
                    GatherStep::Last
                } else {
                    GatherStep::Middle
                };
                let into =
                    matches!(step, GatherStep::Only | GatherStep::Last).then_some(output.view());
                let sample_extent = s.extent as f32;
                let has_extent = need_motion && sample_extent > 0.0;
                let (before, after) = if has_extent {
                    (
                        gaps.get(&(s.source_frame - 1))
                            .map(|g| FlowPair::from(g.as_ref())),
                        gaps.get(&s.source_frame)
                            .map(|g| FlowPair::from(g.as_ref())),
                    )
                } else {
                    (None, None)
                };
                let sample = VectorSample {
                    picture: tex,
                    before,
                    after,
                    extent: if has_extent { sample_extent } else { 1e-4 },
                    weight: ((s.weight / weight_sum.max(1e-6)) as f32).clamp(1e-5, 1.0),
                };
                blur.pass(device, encoder, &sample, step, into)?;
            }
        }

        Ok(Some(RetimedFrame {
            picture: Rc::new(Picture::from_pooled(output)),
            size,
            offline: false,
            staged: any_staged,
            input_color_applied: any_color,
            signal: first_src.signal,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{FrameDrawer, place};
    use crate::video::Videos;
    use editor_core::project::Project;
    use editor_gpu::compositing::Compositor;
    use editor_gpu::device::Gpu;
    use editor_gpu::interop::Importer;
    use std::path::PathBuf;

    #[test]
    fn compact_preview_ramp_samples_preserves_endpoints_and_unit_weight_sum() {
        let two = vec![
            MotionBlurSample {
                source_frame: 10,
                weight: 0.7,
                extent: 0.5,
            },
            MotionBlurSample {
                source_frame: 11,
                weight: 0.3,
                extent: 0.5,
            },
        ];
        let out_two = compact_preview_ramp_samples(&two);
        assert_eq!(out_two.len(), 2);
        assert_eq!(out_two[0].source_frame, 10);
        assert_eq!(out_two[1].source_frame, 11);
        assert!((out_two[0].weight - 0.7).abs() < 1e-9);
        assert!((out_two[1].weight - 0.3).abs() < 1e-9);
        assert!(out_two.iter().all(|s| s.extent == 0.0));

        let five = vec![
            MotionBlurSample {
                source_frame: 20,
                weight: 0.15,
                extent: 0.5,
            },
            MotionBlurSample {
                source_frame: 21,
                weight: 0.25,
                extent: 0.8,
            },
            MotionBlurSample {
                source_frame: 22,
                weight: 0.25,
                extent: 0.8,
            },
            MotionBlurSample {
                source_frame: 23,
                weight: 0.20,
                extent: 0.6,
            },
            MotionBlurSample {
                source_frame: 24,
                weight: 0.15,
                extent: 0.4,
            },
        ];
        let out_five = compact_preview_ramp_samples(&five);
        assert_eq!(out_five.len(), 2);
        assert_eq!(out_five[0].source_frame, 20);
        assert_eq!(out_five[1].source_frame, 24);
        assert!(((out_five[0].weight + out_five[1].weight) - 1.0).abs() < 1e-9);
        assert!(out_five.iter().all(|s| s.extent == 0.0));
    }

    #[test]
    fn for_preview_steep_curve_keeps_bounded_staged_cache_and_slowmo_parity() {
        let gpu = Gpu::new(true).expect("GPU with validation");
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
        let proj_json = r##"{
  "schemaVersion": "2.1",
  "id": "retime-fast-ramp-test",
  "name": "retime-fast-ramp-test",
  "metadata": { "width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000" },
  "timeline": {
    "tracks": [{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }],
    "items": [{
      "id": "v0",
      "trackId": "t0",
      "from": 0,
      "durationInFrames": 30,
      "type": "video",
      "mediaId": "m",
      "sourceWidth": 256,
      "sourceHeight": 144,
      "sourceFps": 30,
      "sourceStart": 0,
      "sourceDuration": 90,
      "embeddedAudioMuted": true,
      "speedCurve": {
        "keys": [
          { "frame": 0, "speed": 4.5, "ease": "smooth" },
          { "frame": 10, "speed": 0.25 },
          { "frame": 20, "speed": 0.25, "ease": "smooth" },
          { "frame": 30, "speed": 4.5 }
        ]
      },
      "motionBlur": {
        "shutterDegrees": 180,
        "smoothSlowMotion": "optical-flow",
        "flowDetail": "normal",
        "flowEdges": "mix"
      },
      "transform": { "x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1 }
    }],
    "transitions": [],
    "keyframes": []
  },
  "media": { "m": "fixture" }
}"##;
        let project = Project::parse(proj_json).expect("parse steep project");
        let importer = Importer::new(&gpu).expect("importer");
        let format = wgpu::TextureFormat::Rgba16Float;

        let f16_to_f32 = |bits: u16| -> f32 {
            let sign = u32::from(bits & 0x8000) << 16;
            let exp = u32::from((bits >> 10) & 0x1F);
            let frac = u32::from(bits & 0x03FF);
            if exp == 0 {
                if frac == 0 {
                    return f32::from_bits(sign);
                }
                let mut e = 127 - 14;
                let mut f = frac;
                while (f & 0x0400) == 0 {
                    f <<= 1;
                    e -= 1;
                }
                f &= 0x03FF;
                f32::from_bits(sign | (e << 23) | (f << 13))
            } else if exp == 31 {
                f32::from_bits(sign | 0x7F80_0000 | (frac << 13))
            } else {
                f32::from_bits(sign | ((exp + 127 - 15) << 23) | (frac << 13))
            }
        };

        let render_with = |retime: &RetimePasses, frames_list: &[i64]| -> Vec<Vec<f32>> {
            let videos = Videos::new(
                &gpu.device,
                &gpu.queue,
                &importer,
                HashMap::from([("m".into(), clip.clone())]),
            );
            let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
            let fetch =
                |e: &mut wgpu::CommandEncoder, l: &str, m: &str, s: f64| videos.frame(e, l, m, s);
            let kit = VideoKit {
                frames: &fetch,
                frame_from_path: None,
                original_path: None,
                resolved_path: None,
                stages: None,
                queue: Some(&gpu.queue),
                retime: Some(retime),
                require_providers: false,
            };
            let lotties = crate::lottie::LottieKit::new(HashMap::new());
            let lottie_frames = |id: &str,
                                 timing: &editor_core::lottie::LottieTiming,
                                 local: i64,
                                 fps: f64,
                                 size: (u32, u32)| {
                lotties.frame(&gpu.device, &gpu.queue, id, timing, local, fps, size)
            };
            let drawer = FrameDrawer {
                device: &gpu.device,
                queue: Some(&gpu.queue),
                compositor: &compositor,
                format,
                project: &project,
                pictures: &|_| None,
                place: &place,
                text: None,
                lottie: Some(&lottie_frames),
                transitions: None,
                effects: None,
                pin: None,
                video: Some(&kit),
                media_paths: None,
                node_cache: None,
                color: None,
            };
            let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("retime fast ramp test"),
                size: wgpu::Extent3d {
                    width: 256,
                    height: 144,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let bpr = 256 * 8;
            let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("retime fast ramp readback"),
                size: u64::from(bpr * 144),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let mut results = Vec::with_capacity(frames_list.len());
            for &f in frames_list {
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                let placed = drawer.layers(&mut encoder, f).expect("layers");
                let resolved = drawer.resolve(&placed).expect("resolve");
                compositor.encode_layers(
                    &gpu.device,
                    &mut encoder,
                    &canvas,
                    project.background,
                    &resolved,
                );
                encoder.copy_texture_to_buffer(
                    canvas.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &readback,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(bpr),
                            rows_per_image: Some(144),
                        },
                    },
                    wgpu::Extent3d {
                        width: 256,
                        height: 144,
                        depth_or_array_layers: 1,
                    },
                );
                gpu.queue.submit(Some(encoder.finish()));
                let slice = readback.slice(..);
                let (tx, rx) = std::sync::mpsc::channel();
                slice.map_async(wgpu::MapMode::Read, move |res| {
                    let _ = tx.send(res);
                });
                let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
                rx.recv().unwrap().unwrap();
                let data = slice.get_mapped_range().expect("mapped");
                let floats: Vec<f32> = data
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| f16_to_f32(u16::from_le_bytes(*c)))
                    .collect();
                drop(data);
                readback.unmap();
                videos.retire(&gpu.queue);
                assert!(floats.iter().all(|v| v.is_finite()), "non-finite pixel");
                results.push(floats);
            }
            results
        };

        let preview = RetimePasses::for_preview(WorkingFormat::Float16);
        let export = RetimePasses::new(WorkingFormat::Float16);
        let preview_frames = render_with(&preview, &[0, 1, 2, 14, 15, 16, 27, 28, 29]);
        let export_slowmo = render_with(&export, &[15]);
        assert!(
            preview.state.borrow().staged.len() <= MAX_STAGED_ENTRIES,
            "staged cache exceeded bound"
        );
        let fast_only = RetimePasses::for_preview(WorkingFormat::Float16);
        let _ = render_with(&fast_only, &[0, 1, 28, 29]);
        assert!(
            fast_only.state.borrow().gaps.is_empty(),
            "for_preview must skip optical-flow measurements on fast-forward ramp frames"
        );
        let max_diff = preview_frames[4]
            .iter()
            .zip(export_slowmo[0].iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff < 1e-5,
            "slow-motion optical-flow parity differed (max_diff={max_diff})"
        );
    }
}
