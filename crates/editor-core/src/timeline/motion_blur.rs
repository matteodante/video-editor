//! The source frames an output frame's motion blur is made of, their weights (design 7.2, section 4.1), and the
//! shutter time each one stands for (design 9.2, section 5.3), ported from 0.1.11's
//! `studio/src/studio/motion-blur/weights.ts` (`planMotionBlur`) operation for operation.
//!
//! Output frame `n`'s span is `[P(n), P(n + 1))` in source frames, `P` being [`clip_source_position`]. The shutter
//! window is causal: it opens at `P(n)` and lasts `shutter / 360` of the span. Every integer source frame the span
//! covers takes the part of its own interval inside the window, divided by the sum of those parts; a frame wholly
//! outside the window is no sample. A smooth slow-motion frame (a span shorter than one source frame) is the blend of
//! the two source frames around it, `1 - t` and `t`, and in optical-flow mode it is made at phase `t` between them.

use crate::time::{Rate, fraction_to_f64};
use crate::timeline::position::{ClipTiming, clip_source_position};
use num_traits::ToPrimitive;

pub const MAX_SHUTTER_DEGREES: f64 = 360.0;

/// How a slow-motion frame between two source frames is made (`MotionBlurSettings.smoothSlowMotion`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmoothSlowMotion {
    Blend,
    OpticalFlow,
}

/// One source frame of an output frame's blend.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionBlurSample {
    /// The integer source frame index, the one the decoder is asked for.
    pub source_frame: i64,
    /// The share of the blend: > 0, and a plan's shares sum to 1.
    pub weight: f64,
    /// The shutter time this sample stands for, in source frames (0 for a closed shutter).
    pub extent: f64,
}

/// The blend one output frame is made of.
#[derive(Clone, Debug, PartialEq)]
pub struct MotionBlurPlan {
    /// The span's first edge, a real source frame index, `sourceStart` included.
    pub start_frame: f64,
    /// One past the span's last edge.
    pub end_frame: f64,
    /// The source frames the output frame covers, `ceil(end) - floor(start)`: the decode count.
    pub frame_count: i64,
    /// The frames inside the shutter window, by increasing index; never empty.
    pub samples: Vec<MotionBlurSample>,
    /// Optical-flow slow motion only: the frame lies at this phase in (0, 1) between `samples[0]` and `samples[1]`.
    pub flow_phase: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlanError {
    Shutter(f64),
    Span {
        start: f64,
        end: f64,
    },
    /// `restrict_to_source_range` was given a file of fewer than one frame.
    FrameCount(i64),
    /// `restrict_to_source_range` was given no sample.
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

/// The samples inside the file's frames `[0, frame_count)`, their weights scaled to sum 1 (0.1.11's
/// `restrictToSourceRange`, `studio/src/studio/motion-blur/source-range.ts`): a shutter window that reaches past the
/// file's first or last frame measures only what the file holds (the last output frame of a clip at 4x covers source
/// frames past the file's end). Samples all inside come back as they are; none inside gives the file's nearest frame
/// (0 when the samples lie below it, `frame_count - 1` above) at weight 1, standing for the samples' whole shutter time;
/// a kept sample keeps its own extent. Refuses a frame count below 1 and an empty plan, as 0.1.11 does.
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

/// The frame blend of a slow-motion output frame at `position` between `first` and `first + 1`.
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

/// The blend of output frame `timeline_frame` (counted from the clip's first frame) of `clip` (0.1.11's
/// `planMotionBlur`).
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
    // both finite past the first two tests, so `<=` is 0.1.11's `!(end > start)`
    if !start_frame.is_finite() || !end_frame.is_finite() || end_frame <= start_frame {
        return Err(PlanError::Span {
            start: start_frame,
            end: end_frame,
        });
    }
    let first_frame = start.frame;
    let last_frame = end.position.ceil().to_i64().expect("a frame index") - 1;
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
    let open = start_frame;
    let close = open + duration;
    let mut overlaps: Vec<(i64, f64)> = Vec::new();
    for source_frame in first_frame..=last_frame {
        let overlap = ((source_frame + 1) as f64).min(close) - (source_frame as f64).max(open);
        if overlap > 0.0 {
            overlaps.push((source_frame, overlap));
        }
    }
    // Divided by their own sum (0.1.11 sums with reduce from 0, left to right), so a window inside one frame is that
    // frame at weight 1 exactly.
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
