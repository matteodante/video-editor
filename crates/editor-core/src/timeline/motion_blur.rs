use crate::project::MotionBlurSpec;
use crate::time::{Rate, fraction_to_f64, to_rate};
use crate::timeline::position::{ClipTiming, clip_source_position};
use crate::timeline::video::{VideoClip, source_frame};
use num_traits::ToPrimitive;
use std::collections::BTreeSet;

pub const MAX_SHUTTER_DEGREES: f64 = 360.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmoothSlowMotion {
    Blend,
    OpticalFlow,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionBlurSample {
    pub source_frame: i64,
    pub weight: f64,
    pub extent: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MotionBlurPlan {
    pub start_frame: f64,
    pub end_frame: f64,
    pub frame_count: i64,
    pub samples: Vec<MotionBlurSample>,
    pub flow_phase: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlanError {
    Shutter(f64),
    Span { start: f64, end: f64 },
    FrameCount(i64),
    NoSample,
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            PlanError::Shutter(v) => write!(
                f,
                "planMotionBlur: shutterDegrees must be a number in [0, 360], got {v}"
            ),
            PlanError::Span { start, end } => write!(
                f,
                "planMotionBlur: the span must be finite and non-empty, got [{start}, {end})"
            ),
            PlanError::FrameCount(n) => write!(
                f,
                "restrictToSourceRange: frameCount must be a whole number >= 1, got {n}"
            ),
            PlanError::NoSample => f.write_str("restrictToSourceRange: a plan has no sample"),
        }
    }
}

pub fn restrict_to_source_range(
    samples: &[MotionBlurSample],
    frame_count: i64,
) -> Result<Vec<MotionBlurSample>, PlanError> {
    if frame_count < 1 {
        return Err(PlanError::FrameCount(frame_count));
    }
    let Some(first) = samples.first() else {
        return Err(PlanError::NoSample);
    };
    let inside: Vec<&MotionBlurSample> = samples
        .iter()
        .filter(|s| s.source_frame >= 0 && s.source_frame < frame_count)
        .collect();
    if inside.len() == samples.len() {
        return Ok(samples.to_vec());
    }
    if inside.is_empty() {
        let nearest = if first.source_frame < 0 {
            0
        } else {
            frame_count - 1
        };
        let extent = samples.iter().fold(0.0, |total, s| total + s.extent);
        return Ok(vec![MotionBlurSample {
            source_frame: nearest,
            weight: 1.0,
            extent,
        }]);
    }
    let sum = inside.iter().fold(0.0, |total, s| total + s.weight);
    Ok(inside
        .iter()
        .map(|s| MotionBlurSample {
            source_frame: s.source_frame,
            weight: s.weight / sum,
            extent: s.extent,
        })
        .collect())
}

fn slow_motion_blend(position: f64, first: i64, extent: f64) -> Vec<MotionBlurSample> {
    let t = position - first as f64;
    if t <= 1e-6 {
        return vec![MotionBlurSample {
            source_frame: first,
            weight: 1.0,
            extent,
        }];
    }
    if t >= 1.0 - 1e-6 {
        return vec![MotionBlurSample {
            source_frame: first + 1,
            weight: 1.0,
            extent,
        }];
    }
    vec![
        MotionBlurSample {
            source_frame: first,
            weight: 1.0 - t,
            extent,
        },
        MotionBlurSample {
            source_frame: first + 1,
            weight: t,
            extent,
        },
    ]
}

pub fn plan_motion_blur(
    clip: &ClipTiming,
    timeline_frame: i64,
    project: Rate,
    shutter_degrees: f64,
    smooth: Option<SmoothSlowMotion>,
) -> Result<MotionBlurPlan, PlanError> {
    if !shutter_degrees.is_finite() || !(0.0..=MAX_SHUTTER_DEGREES).contains(&shutter_degrees) {
        return Err(PlanError::Shutter(shutter_degrees));
    }
    assert!(
        timeline_frame >= 0,
        "planMotionBlur: timelineFrame must be an integer >= 0"
    );
    let fraction = shutter_degrees / MAX_SHUTTER_DEGREES;
    let start = clip_source_position(clip, timeline_frame, project);
    let end = clip_source_position(clip, timeline_frame + 1, project);
    let start_frame = fraction_to_f64(&start.position);
    let end_frame = fraction_to_f64(&end.position);
    if !start_frame.is_finite() || !end_frame.is_finite() || end_frame <= start_frame {
        return Err(PlanError::Span {
            start: start_frame,
            end: end_frame,
        });
    }
    let first_frame = start.frame;
    let last_frame = end.position.ceil().to_i64().unwrap_or(first_frame) - 1;
    let frame_count = last_frame - first_frame + 1;
    let duration = fraction * (end_frame - start_frame);
    if let Some(mode) = smooth
        && end_frame - start_frame < 1.0
    {
        let samples = slow_motion_blend(start_frame, first_frame, duration);
        let flow_phase = (mode == SmoothSlowMotion::OpticalFlow && samples.len() == 2)
            .then(|| samples[1].weight);
        return Ok(MotionBlurPlan {
            start_frame,
            end_frame,
            frame_count,
            samples,
            flow_phase,
        });
    }
    if duration == 0.0 {
        return Ok(MotionBlurPlan {
            start_frame,
            end_frame,
            frame_count,
            samples: vec![MotionBlurSample {
                source_frame: first_frame,
                weight: 1.0,
                extent: 0.0,
            }],
            flow_phase: None,
        });
    }
    // Center the shutter window symmetrically around `start_frame` (AE default shutterPhase = -shutterAngle / 2)
    // and intersect against each source frame's symmetric VectorBlur support [k - 0.5, k + 0.5].
    let open = start_frame - duration / 2.0;
    let close = start_frame + duration / 2.0;
    let sample_first = (open + 0.5).floor() as i64;
    let sample_last = (close + 0.5).ceil() as i64 - 1;
    let mut overlaps: Vec<(i64, f64)> = Vec::new();
    for source_frame in sample_first..=sample_last {
        let frame_lo = source_frame as f64 - 0.5;
        let frame_hi = source_frame as f64 + 0.5;
        let overlap = frame_hi.min(close) - frame_lo.max(open);
        if overlap > 1e-12 {
            overlaps.push((source_frame, overlap));
        }
    }
    if overlaps.is_empty() {
        overlaps.push((start_frame.round() as i64, duration));
    }
    let total = overlaps.iter().fold(0.0, |sum, (_, overlap)| sum + overlap);
    let samples = overlaps
        .into_iter()
        .map(|(source_frame, overlap)| MotionBlurSample {
            source_frame,
            weight: overlap / total,
            extent: overlap,
        })
        .collect();
    Ok(MotionBlurPlan {
        start_frame,
        end_frame,
        frame_count,
        samples,
        flow_phase: None,
    })
}

/// Samples and source frame indices a retimed or motion-blurred clip decodes at one timeline frame.
#[derive(Clone, Debug, PartialEq)]
pub struct RetimeFramePlan {
    pub samples: Vec<MotionBlurSample>,
    pub flow_phase: Option<f64>,
    pub max_source_frames: i64,
    pub needed: BTreeSet<i64>,
    pub fast_ramp_preview: bool,
}

/// Optional compactor applied to multi-sample speed ramps in fast preview mode.
pub type SampleCompactor = fn(&[MotionBlurSample]) -> Vec<MotionBlurSample>;

/// Plans the samples and exact source frame indices decoded for `clip` under `mb` at `timeline_frame`.
/// Export and strict preflight pass `compact_preview = None`; preview passes its ramp compactor.
pub fn plan_retime_frames(
    clip: &VideoClip,
    mb: &MotionBlurSpec,
    project_fps: f64,
    timeline_frame: i64,
    compact_preview: Option<SampleCompactor>,
) -> Result<RetimeFramePlan, PlanError> {
    let max_source_frames = clip
        .source_duration
        .filter(|d| d.is_finite() && *d >= 1.0)
        .map(|d| d.floor() as i64)
        .unwrap_or(1_000_000_000);
    if timeline_frame < clip.from {
        let pre_idx = source_frame(clip, timeline_frame, project_fps).max(0);
        return Ok(RetimeFramePlan {
            samples: vec![MotionBlurSample {
                source_frame: pre_idx,
                weight: 1.0,
                extent: 0.0,
            }],
            flow_phase: None,
            max_source_frames,
            needed: BTreeSet::from([pre_idx]),
            fast_ramp_preview: false,
        });
    }
    let clip_frame = timeline_frame - clip.from;
    let plan = plan_motion_blur(
        &clip.timing,
        clip_frame,
        to_rate(project_fps),
        mb.shutter_degrees,
        mb.smooth_slow_motion,
    )?;
    let mut samples = restrict_to_source_range(&plan.samples, max_source_frames)?;
    let flow_phase = plan.flow_phase.filter(|_| samples.len() == 2);
    let fast_ramp_preview = compact_preview.is_some() && flow_phase.is_none() && samples.len() >= 2;
    if let Some(compact) = compact_preview
        && fast_ramp_preview
    {
        samples = compact(&samples);
    }
    if samples.len() == 1 && flow_phase.is_none() && (samples[0].extent as f32) <= 0.0 {
        let idx = samples[0].source_frame.max(0);
        return Ok(RetimeFramePlan {
            samples,
            flow_phase: None,
            max_source_frames,
            needed: BTreeSet::from([idx]),
            fast_ramp_preview,
        });
    }
    let mut needed = BTreeSet::new();
    for s in &samples {
        needed.insert(s.source_frame.max(0));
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
    Ok(RetimeFramePlan {
        samples,
        flow_phase,
        max_source_frames,
        needed,
        fast_ramp_preview,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Rate;
    use crate::timeline::position::ClipTiming;

    #[test]
    fn centered_shutter_is_symmetric_around_frame_instant_with_zero_phase_lag() {
        let clip = ClipTiming {
            curve_kind: true,
            source_start: Some(0.0),
            source_end: None,
            source_rate: None,
            speed: Some(4.0),
            speed_curve: None,
            remainder: None,
            reversed: false,
            duration_in_frames: None,
        };
        // Timeline frame 1 at 4x -> start_frame = 4.0, end_frame = 8.0.
        // 180° shutter -> duration = 2.0, centered window [3.0, 5.0].
        // Intersecting with symmetric VectorBlur intervals [k - 0.5, k + 0.5]:
        //   k = 3: [3.0, 3.5] -> extent 0.5, weight 0.25
        //   k = 4: [3.5, 4.5] -> extent 1.0, weight 0.50
        //   k = 5: [4.5, 5.0] -> extent 0.5, weight 0.25
        let plan = plan_motion_blur(&clip, 1, Rate::new(30, 1), 180.0, None).expect("plan");
        assert_eq!(plan.samples.len(), 3, "samples: {:?}", plan.samples);
        assert_eq!(plan.samples[0].source_frame, 3);
        assert_eq!(plan.samples[1].source_frame, 4);
        assert_eq!(plan.samples[2].source_frame, 5);
        assert!((plan.samples[0].weight - 0.25).abs() < 1e-9);
        assert!((plan.samples[1].weight - 0.50).abs() < 1e-9);
        assert!((plan.samples[2].weight - 0.25).abs() < 1e-9);
        assert!((plan.samples[0].extent - 0.5).abs() < 1e-9);
        assert!((plan.samples[1].extent - 1.0).abs() < 1e-9);
        assert!((plan.samples[2].extent - 0.5).abs() < 1e-9);
        let center: f64 = plan
            .samples
            .iter()
            .map(|s| s.source_frame as f64 * s.weight)
            .sum();
        assert!(
            (center - plan.start_frame).abs() < 1e-9,
            "shutter center {center} lagged behind start_frame {}",
            plan.start_frame
        );
    }
}
