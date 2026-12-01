//! GPU optical-flow interpolation (Twixtor-style smooth slow motion) and vector motion blur
//! (RSMB-style shutter blur) for timeline [`Content::Video`] layers with `motionBlur` / `speedCurve`.

use crate::scene::{VideoKit, VideoStageRequest};
use editor_core::project::{MotionBlurSpec, StabilizationSettings};
use editor_core::time::{Rate, to_rate};
use editor_core::timeline::motion_blur::{
    MotionBlurSample, plan_motion_blur, restrict_to_source_range,
};
use editor_core::timeline::video::{VideoClip, frame_seconds};
use editor_gpu::compositing::Picture;
use editor_gpu::effects::blur::{FlowPair, GatherStep, VectorBlur, VectorSample};
use editor_gpu::effects::flow::{FlowDetail, FlowEdges, FlowSize, GapFlow, OpticalFlow};
use editor_gpu::pool::TexturePool;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;

type RetimeKey = (u32, u32, bool);
type PassCache = HashMap<RetimeKey, (OpticalFlow, VectorBlur)>;
pub(crate) type RetimedPicture = (Rc<Picture>, (u32, u32));

/// Cached GPU optical-flow and vector-blur passes per `(width, height, high_detail)`.
pub struct RetimePasses {
    format: wgpu::TextureFormat,
    passes: RefCell<PassCache>,
}

struct StagedSource {
    picture: Rc<Picture>,
    texture: Option<Rc<wgpu::Texture>>,
    size: (u32, u32),
    offline: bool,
}

impl StagedSource {
    fn tex(&self) -> Option<&wgpu::Texture> {
        self.picture.texture().or(self.texture.as_deref())
    }
}

impl RetimePasses {
    /// Creates an empty cache targeting textures in `format`.
    pub fn new(format: wgpu::TextureFormat) -> Self {
        Self {
            format,
            passes: RefCell::new(HashMap::new()),
        }
    }

    fn with_passes<R>(
        &self,
        device: &wgpu::Device,
        size: (u32, u32),
        high_detail: bool,
        f: impl FnOnce(&OpticalFlow, &VectorBlur) -> R,
    ) -> R {
        let mut cache = self.passes.borrow_mut();
        let key = (size.0.max(1), size.1.max(1), high_detail);
        let (flow, blur) = cache.entry(key).or_insert_with(|| {
            let frame_size = FlowSize {
                width: key.0,
                height: key.1,
            };
            let detail = if high_detail {
                FlowDetail::High
            } else {
                FlowDetail::Normal
            };
            let flow = OpticalFlow::new(device, self.format, frame_size, detail);
            let blur = VectorBlur::new(device, self.format, frame_size, flow.flow_size);
            (flow, blur)
        });
        f(flow, blur)
    }

    /// Renders one output frame for a `Content::Video` layer carrying `motion_blur` / `speedCurve`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_video_layer(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        kit: &VideoKit<'_>,
        layer_id: &str,
        media_id: &str,
        orig_path: Option<&Path>,
        clip: &VideoClip,
        project_size: (u32, u32),
        project_fps: f64,
        timeline_frame: i64,
        stabilization: Option<&StabilizationSettings>,
        framing: Option<(f64, f64)>,
        mb: &MotionBlurSpec,
    ) -> Result<Option<RetimedPicture>, String> {
        let source_fps = clip.source_fps.unwrap_or(project_fps).max(1.0);
        let source_rate = to_rate(source_fps);
        let project_rate = to_rate(project_fps);
        let clip_frame = (timeline_frame - clip.from).max(0);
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

        let mut staged: HashMap<i64, StagedSource> = HashMap::new();
        let decode_and_stage = |encoder: &mut wgpu::CommandEncoder,
                                src_idx: i64|
         -> Result<Option<StagedSource>, String> {
            let seconds = frame_seconds(source_rate, src_idx.max(0));
            let Some(video) = (kit.frames)(encoder, layer_id, media_id, seconds)
                .map_err(|e| format!("the video `{layer_id}`: {e}"))?
            else {
                return Ok(None);
            };
            if !video.offline
                && let Some(stab) = stabilization
                && stab.enabled
                && let (Some(src_tex), Some(stages), Some(queue), Some(original)) =
                    (video.texture.as_deref(), kit.stages, kit.queue, orig_path)
            {
                let req = VideoStageRequest {
                    layer_id,
                    media_id,
                    original_path: original,
                    source_frame: seconds * source_fps,
                    source_rate: clip
                        .source_fps
                        .map(to_rate)
                        .unwrap_or_else(|| Rate::new(project_rate.num, project_rate.den)),
                    input_size: video.size,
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
                    return Ok(Some(StagedSource {
                        picture: Rc::new(out_pic),
                        texture: None,
                        size: out_dim,
                        offline: false,
                    }));
                }
            }
            Ok(Some(StagedSource {
                picture: video.picture,
                texture: video.texture,
                size: video.size,
                offline: video.offline,
            }))
        };

        // Fast path: 1 sample with no blur extent.
        if samples.len() == 1 && plan.flow_phase.is_none() && samples[0].extent <= 0.0 {
            let Some(s) = decode_and_stage(encoder, samples[0].source_frame)? else {
                return Ok(None);
            };
            return Ok(Some((s.picture, s.size)));
        }

        // Collect all unique integer source frame indices needed, and decode strictly in ascending order
        // so forward decoders never seek backwards inside one output frame.
        let mut needed = BTreeSet::new();
        for s in &samples {
            needed.insert(s.source_frame);
            if mb.shutter_degrees > 0.0 && plan.flow_phase.is_none() {
                if s.source_frame > 0 {
                    needed.insert(s.source_frame - 1);
                }
                if s.source_frame + 1 < max_source_frames {
                    needed.insert(s.source_frame + 1);
                }
            }
        }
        for idx in needed {
            if let Some(frame) = decode_and_stage(encoder, idx)? {
                if frame.offline {
                    return Ok(Some((frame.picture, frame.size)));
                }
                staged.insert(idx, frame);
            }
        }

        // Optical-flow intermediate synthesis (Twixtor slow-motion path).
        if let Some(phase) = plan.flow_phase
            && samples.len() == 2
        {
            let f0_idx = samples[0].source_frame;
            let f1_idx = samples[1].source_frame;
            let Some(s0) = staged.get(&f0_idx) else {
                return Ok(None);
            };
            let Some(s1) = staged.get(&f1_idx) else {
                return Ok(Some((s0.picture.clone(), s0.size)));
            };
            if s0.size != s1.size {
                return Ok(Some((s0.picture.clone(), s0.size)));
            }
            let (Some(t0), Some(t1)) = (s0.tex(), s1.tex()) else {
                return Ok(Some((s0.picture.clone(), s0.size)));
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
            let gap = self.with_passes(device, size, mb.high_detail, |flow, _| {
                let gap = flow.measure(device, encoder, t0, t1);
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
            });
            if mb.shutter_degrees > 0.0 && samples[0].extent > 0.0 {
                let blurred = pool.take(device, "retime-blur", size, self.format, usage);
                self.with_passes(device, size, mb.high_detail, |_, blur| {
                    let pair = FlowPair::from(&gap);
                    let (before, after) = if phase <= 0.5 {
                        (None, Some(pair))
                    } else {
                        (Some(pair), None)
                    };
                    let sample = VectorSample {
                        picture: interp.texture(),
                        before,
                        after,
                        extent: samples[0].extent as f32,
                        weight: 1.0,
                    };
                    blur.pass(
                        device,
                        encoder,
                        &sample,
                        GatherStep::Only,
                        Some(blurred.view()),
                    )
                })?;
                return Ok(Some((Rc::new(Picture::from_pooled(blurred)), size)));
            }
            return Ok(Some((Rc::new(Picture::from_pooled(interp)), size)));
        }

        // Vector motion blur gather across 1..N samples (RSMB shutter / frame-blend path).
        let Some(first_src) = staged.get(&samples[0].source_frame) else {
            return Ok(None);
        };
        let size = first_src.size;
        let active: Vec<&MotionBlurSample> = samples
            .iter()
            .filter(|s| {
                staged
                    .get(&s.source_frame)
                    .is_some_and(|st| st.size == size && st.tex().is_some())
            })
            .collect();
        if active.is_empty() {
            return Ok(Some((first_src.picture.clone(), size)));
        }
        if active.len() == 1 && (mb.shutter_degrees <= 0.0 || active[0].extent <= 0.0) {
            let s = &staged[&active[0].source_frame];
            return Ok(Some((s.picture.clone(), size)));
        }

        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let output = pool.take(device, "retime-vector-blur", size, self.format, usage);

        self.with_passes(
            device,
            size,
            mb.high_detail,
            |flow, blur| -> Result<(), String> {
                let mut gaps: HashMap<i64, GapFlow> = HashMap::new();
                let mut measure_adjacent = |first_idx: i64, gaps: &mut HashMap<i64, GapFlow>| {
                    if gaps.contains_key(&first_idx) {
                        return;
                    }
                    if let (Some(a), Some(b)) =
                        (staged.get(&first_idx), staged.get(&(first_idx + 1)))
                        && a.size == size
                        && b.size == size
                        && let (Some(ta), Some(tb)) = (a.tex(), b.tex())
                    {
                        gaps.insert(first_idx, flow.measure(device, encoder, ta, tb));
                    }
                };
                let need_motion = mb.shutter_degrees > 0.0;
                if need_motion {
                    for s in &active {
                        if s.extent > 0.0 {
                            if s.source_frame > 0 {
                                measure_adjacent(s.source_frame - 1, &mut gaps);
                            }
                            if s.source_frame + 1 < max_source_frames {
                                measure_adjacent(s.source_frame, &mut gaps);
                            }
                        }
                    }
                }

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
                    let into = matches!(step, GatherStep::Only | GatherStep::Last)
                        .then_some(output.view());
                    let (before, after) = if need_motion && s.extent > 0.0 {
                        (
                            gaps.get(&(s.source_frame - 1)).map(FlowPair::from),
                            gaps.get(&s.source_frame).map(FlowPair::from),
                        )
                    } else {
                        (None, None)
                    };
                    let sample = VectorSample {
                        picture: tex,
                        before,
                        after,
                        // `VectorBlur::pass` rejects extent <= 0; with both flow pairs None, zero blur is added.
                        extent: if s.extent > 0.0 {
                            s.extent as f32
                        } else {
                            1e-4
                        },
                        weight: ((s.weight / weight_sum.max(1e-6)) as f32).clamp(1e-5, 1.0),
                    };
                    blur.pass(device, encoder, &sample, step, into)?;
                }
                Ok(())
            },
        )?;

        Ok(Some((Rc::new(Picture::from_pooled(output)), size)))
    }
}
