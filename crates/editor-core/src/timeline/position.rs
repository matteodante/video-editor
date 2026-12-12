use crate::time::{Fraction, Rate, exact_speed, floor_scaled_frames, rate_ratio};
use crate::timeline::speed::SpeedCurve;
use num_traits::ToPrimitive;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remainder {
    pub num: i64,
    pub den: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipTiming {
    pub curve_kind: bool,
    pub source_start: Option<f64>,
    pub source_end: Option<f64>,
    pub source_rate: Option<Rate>,
    pub speed: Option<f64>,
    pub speed_curve: Option<SpeedCurve>,
    pub remainder: Option<Remainder>,
    pub reversed: bool,
    pub duration_in_frames: Option<f64>,
}

impl ClipTiming {
    pub fn video(source_start: f64, speed: f64) -> Self {
        Self {
            curve_kind: true,
            source_start: Some(source_start),
            speed: Some(speed),
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipSourcePosition {
    pub frame: i64,
    pub position: Fraction,
}

fn js_round(x: f64) -> f64 {
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

fn mapped_curve(clip: &ClipTiming) -> Option<&SpeedCurve> {
    if clip.reversed || !clip.curve_kind {
        return None;
    }
    clip.speed_curve.as_ref()
}

fn rates(clip: &ClipTiming, project: Rate) -> (Rate, Rate) {
    let project = project.normalized();
    (clip.source_rate.map_or(project, Rate::normalized), project)
}

pub fn clip_source_base(clip: &ClipTiming) -> i64 {
    clip.source_start.unwrap_or(0.0).floor().max(0.0) as i64
}

pub fn exact_video_source_start(source_start: f64, remainder: Option<Remainder>) -> f64 {
    let clamped = source_start.max(0.0);
    match remainder {
        Some(r) if r.den > 0 => clamped.floor() + (r.num as f64) / (r.den as f64),
        _ => clamped,
    }
}

pub fn exact_reversed_source_end(source_end: f64, remainder: Option<Remainder>) -> f64 {
    match remainder {
        Some(r) if r.den > 0 => (source_end.floor() - (r.num as f64) / (r.den as f64)).max(0.0),
        _ => source_end.max(0.0),
    }
}

fn remainder_fraction(clip: &ClipTiming) -> Fraction {
    clip.remainder
        .map_or_else(Fraction::zero, |r| Fraction::new(r.num, r.den))
}

fn advance_at(clip: &ClipTiming, clip_frame: i64, source: Rate, project: Rate) -> Fraction {
    let ratio = rate_ratio(source, project);
    if let Some(curve) = mapped_curve(clip)
        && clip_frame >= 0
    {
        return curve.exact_area_at(clip_frame).mul(&ratio);
    }
    exact_speed(clip.speed.unwrap_or(1.0))
        .mul(&Fraction::integer(clip_frame))
        .mul(&ratio)
}

pub fn clip_source_offset(clip: &ClipTiming, clip_frame: i64, project: Rate) -> Fraction {
    let (source, project) = rates(clip, project);
    remainder_fraction(clip).add(&advance_at(clip, clip_frame, source, project))
}

pub fn clip_source_position(
    clip: &ClipTiming,
    clip_frame: i64,
    project: Rate,
) -> ClipSourcePosition {
    let base = clip_source_base(clip);
    if clip.reversed {
        let (source, project) = rates(clip, project);
        let speed = exact_speed(clip.speed.unwrap_or(1.0));
        let end = match clip.source_end {
            Some(end) => end.floor() as i64,
            None => {
                base + floor_scaled_frames(
                    js_round(clip.duration_in_frames.unwrap_or(0.0)) as i64,
                    &speed,
                    source,
                    project,
                )
            }
        };
        let offset = remainder_fraction(clip).add(&advance_at(clip, clip_frame, source, project));
        let step_back = offset.floor().to_i64().unwrap_or(0);
        let frame = end - 1 - step_back;
        return ClipSourcePosition {
            frame,
            position: Fraction::integer(frame),
        };
    }
    let position = Fraction::integer(base).add(&clip_source_offset(clip, clip_frame, project));
    ClipSourcePosition {
        frame: position.floor().to_i64().unwrap_or(base),
        position,
    }
}
