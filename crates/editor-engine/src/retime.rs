//! GPU optical-flow interpolation (Twixtor-style smooth slow motion) and vector motion blur
//! (RSMB-style shutter blur) for timeline [`Content::Video`] layers with `motionBlur` / `speedCurve`.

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
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::rc::Rc;

const MAX_PASS_ENTRIES: usize = 4;
const MAX_GAP_ENTRIES: usize = 16;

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

/// Output produced by [`RetimePasses::render_video_layer`].
pub(crate) struct RetimedFrame {
    pub picture: Rc<Picture>,
    pub size: (u32, u32),
    pub offline: bool,
    pub staged: bool,
    pub input_color_applied: bool,
}

#[derive(Default)]
struct RetimeState {
    passes: Vec<(RetimeKey, (OpticalFlow, VectorBlur))>,
    gaps: Vec<(GapCacheKey, Rc<GapFlow>)>,
    spare_gaps: HashMap<RetimeKey, Vec<GapFlow>>,
}

impl RetimeState {
    fn pass_pair(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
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
            let flow = OpticalFlow::new(device, format, frame_size, detail);
            let blur = VectorBlur::new(device, format, frame_size, flow.flow_size);
            self.passes.push((key, (flow, blur)));
        }
        &self.passes.last().expect("inserted pass entry").1
    }

    fn get_or_measure_gap(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        format: wgpu::TextureFormat,
        key: GapCacheKey,
        first: &wgpu::Texture,
        second: &wgpu::Texture,
    ) -> Rc<GapFlow> {
        if let Some(pos) = self.gaps.iter().position(|(k, _)| *k == key) {
            let entry = self.gaps.remove(pos);
            self.gaps.push(entry);
            return self.gaps.last().expect("hit gap entry").1.clone();
        }
        let pass_key = (key.size.0.max(1), key.size.1.max(1), key.high_detail);
        let reuse = self.spare_gaps.get_mut(&pass_key).and_then(Vec::pop);
        let gap = {
            let (flow, _) = self.pass_pair(device, format, key.size, key.high_detail);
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
                if bucket.len() < 4 {
                    bucket.push(owned);
                }
            }
        }
        self.gaps.push((key, gap.clone()));
        gap
    }
}

/// Cached GPU optical-flow and vector-blur passes plus reusable gap buffers.
pub struct RetimePasses {
    format: wgpu::TextureFormat,
    state: RefCell<RetimeState>,
}

struct StagedSource {
    picture: Rc<Picture>,
    texture: Option<Rc<wgpu::Texture>>,
    size: (u32, u32),
    offline: bool,
    staged: bool,
    input_color_applied: bool,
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
        }
    }
}

fn compute_stage_tag(
    input_color: Option<&str>,
    stabilization: Option<&StabilizationSettings>,
    framing: Option<(f64, f64)>,
    shadow_pieces: &[ShadowPiece],
    shadow_ranges: &[ShadowRange],
) -> u64 {
    let mut h = DefaultHasher::new();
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

impl RetimePasses {
    /// Creates an empty cache targeting textures in `format`.
    pub fn new(format: wgpu::TextureFormat) -> Self {
        Self {
            format,
            state: RefCell::new(RetimeState::default()),
        }
    }

    /// Renders one output frame for a `Content::Video` layer carrying `motion_blur` / `speedCurve`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_video_layer(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        kit: &VideoKit<'_>,
        effects: Option<&EffectKit<'_>>,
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
    ) -> Result<Option<RetimedFrame>, String> {
        let source_fps = clip.source_fps.unwrap_or(project_fps).max(1.0);
        let source_rate = to_rate(source_fps);
        let project_rate = to_rate(project_fps);

        let decode_and_stage = |encoder: &mut wgpu::CommandEncoder,
                                src_idx: i64|
         -> Result<Option<StagedSource>, String> {
            let idx = src_idx.max(0);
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
            )?
            else {
                return Ok(None);
            };
            let mut picture = video.picture;
            let mut texture = video.texture;
            let mut size = video.size;
            let offline = video.offline;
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
            Ok(Some(StagedSource {
                picture,
                texture,
                size,
                offline,
                staged,
                input_color_applied,
            }))
        };

        // Transition pre-roll before `clip.from`: roll linearly at `clip.timing.speed`.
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
        let samples = restrict_to_source_range(&plan.samples, max_source_frames)
            .map_err(|e| format!("motion blur `{layer_id}`: {e}"))?;
        let flow_phase = plan.flow_phase.filter(|_| samples.len() == 2);

        // Fast path: 1 sample with no blur extent.
        if samples.len() == 1 && flow_phase.is_none() && (samples[0].extent as f32) <= 0.0 {
            return Ok(
                decode_and_stage(encoder, samples[0].source_frame)?.map(StagedSource::into_retimed)
            );
        }

        // Collect all unique integer source frame indices needed, decoded strictly in ascending order
        // so forward decoders never seek backwards inside one output frame.
        let mut needed = BTreeSet::new();
        for s in &samples {
            needed.insert(s.source_frame);
            if mb.shutter_degrees > 0.0 && flow_phase.is_none() && (s.extent as f32) > 0.0 {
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

        let stage_tag = compute_stage_tag(
            input_color,
            stabilization,
            framing,
            shadow_pieces,
            shadow_ranges,
        );

        // Optical-flow intermediate synthesis (Twixtor slow-motion path).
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
                }));
            };
            if s0.size != s1.size {
                return Ok(Some(RetimedFrame {
                    picture: s0.picture.clone(),
                    size: s0.size,
                    offline: false,
                    staged: s0.staged,
                    input_color_applied: s0.input_color_applied,
                }));
            }
            let (Some(t0), Some(t1)) = (s0.tex(), s1.tex()) else {
                return Ok(Some(RetimedFrame {
                    picture: s0.picture.clone(),
                    size: s0.size,
                    offline: false,
                    staged: s0.staged,
                    input_color_applied: s0.input_color_applied,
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
                let gap = state.get_or_measure_gap(device, encoder, self.format, gap_key, t0, t1);
                let (flow, _) = state.pass_pair(device, self.format, size, mb.high_detail);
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
                let (_, blur) = state.pass_pair(device, self.format, size, mb.high_detail);
                let pair = FlowPair::from(gap.as_ref());
                let (before, after) = if phase <= 0.5 {
                    (None, Some(pair))
                } else {
                    (Some(pair), None)
                };
                let sample = VectorSample {
                    picture: interp.texture(),
                    before,
                    after,
                    extent: slow_extent,
                    weight: 1.0,
                };
                blur.pass(
                    device,
                    encoder,
                    &sample,
                    GatherStep::Only,
                    Some(blurred.view()),
                )?;
                return Ok(Some(RetimedFrame {
                    picture: Rc::new(Picture::from_pooled(blurred)),
                    size,
                    offline: false,
                    staged: s0.staged,
                    input_color_applied: s0.input_color_applied,
                }));
            }
            return Ok(Some(RetimedFrame {
                picture: Rc::new(Picture::from_pooled(interp)),
                size,
                offline: false,
                staged: s0.staged,
                input_color_applied: s0.input_color_applied,
            }));
        }

        // Vector motion blur gather across 1..N samples (RSMB shutter / frame-blend path; always Normal flow detail).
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
                        high_detail: false,
                        stage_tag,
                    };
                    let gap = state.get_or_measure_gap(device, encoder, self.format, key, ta, tb);
                    gaps.insert(first_idx, gap);
                }
            };
            let need_motion = mb.shutter_degrees > 0.0;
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

            let (_, blur) = state.pass_pair(device, self.format, size, false);
            let weight_sum: f64 = active.iter().map(|s| s.weight).sum();
            let count = active.len();
            for (i, s) in active.iter().enumerate() {
                let st = &staged[&s.source_frame];
                let tex = st.tex().expect("checked tex presence");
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
        }))
    }
}
