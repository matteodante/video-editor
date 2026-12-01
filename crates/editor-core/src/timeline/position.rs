//! The one mapping from a clip frame to its source position, ported from 0.1.11's
//! `studio/src/studio/speed/position.ts` (`clipSourcePosition`, review finding T8). Every reader asks here, so none can
//! disagree about which source frame a clip frame shows.
//!
//! For a forward clip the position is `floor(sourceStart) + rem + advance(m)`, where `rem` is the cut's remainder (a
//! fraction in [0, 1)) and `advance(m)` is the curve's integral `area(m)`, or `m · speed` without a curve, times the
//! rate ratio. Every term is exact. Before the clip's first frame (a transition's pre-roll) the clip's constant speed
//! holds. A reversed clip has no curve and no remainder: it shows `sourceEnd - 1 - floor(m · speed · ratio)`.
//!
//! Not ported: reading a source rate from a double (0.1.11's `toRate` of `sourceFps`); rates here are exact.

use crate::time::{Fraction, Rate, exact_speed, floor_scaled_frames, rate_ratio};
use crate::timeline::speed::SpeedCurve;
use num_traits::ToPrimitive;

/// A cut's remainder: `num / den` source frames, `0 < num < den`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remainder {
    pub num: i64,
    pub den: i64,
}

/// The fields of a clip the mapping reads (0.1.11's `ClipTiming`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipTiming {
    /// The clip is a video or an audio clip (or of no stated kind): only then does a curve map.
    pub curve_kind: bool,
    /// The source frame at the clip's first frame, before the remainder; floored if fractional.
    pub source_start: Option<f64>,
    /// The source frame the clip ends on (a reversed clip starts there).
    pub source_end: Option<f64>,
    /// The source's frame rate; the project's when absent.
    pub source_rate: Option<Rate>,
    /// The constant speed, or a curved clip's average (used only before frame 0); 1 when absent.
    pub speed: Option<f64>,
    /// The speed curve, on a forward video or audio clip.
    pub speed_curve: Option<SpeedCurve>,
    /// The cut's remainder: the fractional part of the position at frame 0.
    pub remainder: Option<Remainder>,
    /// Whether the clip plays its source backwards.
    pub reversed: bool,
    /// The clip's length in timeline frames: a reversed clip without a `source_end` needs it.
    pub duration_in_frames: Option<f64>,
}

impl ClipTiming {
    /// A forward video clip from `source_start` at one `speed`.
    pub fn video(source_start: f64, speed: f64) -> Self {
        Self {
            curve_kind: true,
            source_start: Some(source_start),
            speed: Some(speed),
            ..Default::default()
        }
    }
}

/// Where a clip frame takes its picture from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipSourcePosition {
    /// The source frame shown: the floor of `position`.
    pub frame: i64,
    /// The exact source position, in source frames, `floor(sourceStart)` included.
    pub position: Fraction,
}

/// JavaScript's `Math.round`: halves go up (toward +infinity), unlike `f64::round`.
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

/// The source frame of the clip's frame 0 before the remainder: a legacy fractional start floored.
pub fn clip_source_base(clip: &ClipTiming) -> i64 {
    clip.source_start.unwrap_or(0.0).floor().max(0.0) as i64
}

fn remainder_fraction(clip: &ClipTiming) -> Fraction {
    clip.remainder
        .map_or_else(Fraction::zero, |r| Fraction::new(r.num, r.den))
}

/// The exact advance from frame 0 to `clip_frame`, in source frames: the curve's integral, or `clip_frame · speed`,
/// times the rate ratio. A frame before 0 advances backwards at the clip's constant speed.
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

/// The exact source position of a forward clip's frame, counted from `floor(sourceStart)`: `rem + advance`.
pub fn clip_source_offset(clip: &ClipTiming, clip_frame: i64, project: Rate) -> Fraction {
    let (source, project) = rates(clip, project);
    remainder_fraction(clip).add(&advance_at(clip, clip_frame, source, project))
}

/// Where the clip's frame `clip_frame` (counted from its first frame; negative inside a transition's pre-roll) takes
/// its picture from (0.1.11's `clipSourcePosition`).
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
        let frame = end - 1 - floor_scaled_frames(clip_frame, &speed, source, project);
        return ClipSourcePosition {
            frame,
            position: Fraction::integer(frame),
        };
    }
    let position = Fraction::integer(base).add(&clip_source_offset(clip, clip_frame, project));
    ClipSourcePosition {
        frame: position.floor().to_i64().expect("a frame index"),
        position,
    }
}
