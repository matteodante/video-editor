use crate::time::{Rate, fraction_to_f64};
use crate::timeline::position::{ClipTiming, clip_source_position};
use num_traits::ToPrimitive;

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
