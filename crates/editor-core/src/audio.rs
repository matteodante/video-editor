use crate::audio::mixer::MixStrip;
use crate::audio_dsp::{AudioDuckingSettings, AudioEqSettings};
use crate::keyframes::UnifiedKeyframe;
use crate::time::{Rate, to_rate};

pub const MIX_RATE: i64 = 48_000;
pub const MIX_CHANNELS: usize = 2;

pub fn sample_at(frame: i64, rate: Rate, sample_rate: i64) -> i64 {
    assert!(frame >= 0, "sample_at: frame must be >= 0, got {frame}");
    let n = frame as i128 * sample_rate as i128 * rate.den as i128;
    (n / rate.num as i128) as i64
}

pub fn sample_at_f64(frame: f64, rate: Rate, sample_rate: i64) -> i64 {
    ((frame.max(0.0) * sample_rate as f64 * rate.den as f64) / rate.num as f64).floor() as i64
}

pub fn buffer_samples(frames: i64, rate: Rate, sample_rate: i64) -> i64 {
    assert!(
        frames >= 0,
        "buffer_samples: frames must be >= 0, got {frames}"
    );
    let n = frames as i128 * sample_rate as i128 * rate.den as i128;
    let d = rate.num as i128;
    ((n + d - 1) / d) as i64
}

fn js_round(x: f64) -> f64 {
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

pub fn seconds_to_frame(rate: Rate, seconds: f64) -> i64 {
    js_round(seconds * rate.num as f64 / rate.den as f64) as i64
}

pub fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fade {
    pub frames: i64,
    pub curve: f64,
    pub curve_x: f64,
}

impl Fade {
    pub fn new(seconds: f64, curve: f64, curve_x: f64, rate: Rate) -> Self {
        Self {
            frames: seconds_to_frame(rate, seconds).max(0),
            curve,
            curve_x,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AudioClip {
    pub id: String,
    pub track_id: String,
    pub media_id: String,
    pub from: i64,
    pub duration_in_frames: i64,
    pub source_start: i64,
    pub source_start_exact: f64,
    pub source_rate: Rate,
    pub volume_db: f64,
    pub volume_keyframes: Vec<UnifiedKeyframe>,
    pub fade_in: Fade,
    pub fade_out: Fade,
    pub muted: bool,
    pub speed: f64,
    pub is_reversed: bool,
    pub pitch_semitones: f64,
    pub eq: Option<AudioEqSettings>,
    pub ducking: Option<AudioDuckingSettings>,
    /// The index in [`AudioPlan::strips`] of the root track this clip plays through.
    pub strip: usize,
    /// The source channels the clip plays (see the project's `audioChannelMap`); `None` downmixes.
    pub channel_map: Option<Vec<u16>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AudioTransition {
    pub id: String,
    pub left_clip_id: String,
    pub right_clip_id: String,
    pub start_frame: f64,
    pub duration_frames: f64,
}

impl AudioClip {
    pub fn span(&self, rate: Rate) -> (i64, i64) {
        (
            sample_at(self.from, rate, MIX_RATE),
            sample_at(self.from + self.duration_in_frames, rate, MIX_RATE),
        )
    }

    pub fn window(&self, rate: Rate) -> (i64, usize) {
        let (start, end) = self.span(rate);
        let src = if self.source_start_exact.fract().abs() > 1e-6 {
            sample_at_f64(self.source_start_exact, self.source_rate, MIX_RATE)
        } else {
            sample_at(self.source_start, self.source_rate, MIX_RATE)
        };
        (src, (end - start) as usize)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AudioPlan {
    pub fps: f64,
    pub rate: Rate,
    pub duration_in_frames: i64,
    pub master_db: f64,
    pub bus_audio_eq: Option<AudioEqSettings>,
    pub clips: Vec<AudioClip>,
    pub transitions: Vec<AudioTransition>,
    /// Root tracks, then buses, in signal order (see [`mixer`]). The track volume lives here, not in the
    /// clips; mute and solo are folded into both.
    pub strips: Vec<MixStrip>,
}

impl AudioPlan {
    pub fn active(&self) -> impl Iterator<Item = &AudioClip> {
        self.clips.iter().filter(|c| !c.muted)
    }
}

const CURVE_X_DEFAULT: f64 = 0.52;
const SOLVE_EPSILON: f64 = 0.0001;
const MAX_EXPONENT: f64 = 12.0;

fn clamp_curve(curve: f64) -> f64 {
    let value = if curve.is_finite() { curve } else { 0.0 };
    (js_round(value * 100.0) / 100.0).clamp(-1.0, 1.0)
}

fn clamp_curve_x(curve_x: f64) -> f64 {
    let value = if curve_x.is_finite() {
        curve_x
    } else {
        CURVE_X_DEFAULT
    };
    (js_round(value * 1000.0) / 1000.0).clamp(0.04, 0.96)
}

fn control_y(linear_y: f64, curve: f64) -> f64 {
    let c = clamp_curve(curve);
    if c >= 0.0 {
        linear_y + c * (1.0 - linear_y)
    } else {
        linear_y + c * linear_y
    }
}

fn clamp_solve(value: f64) -> f64 {
    value.clamp(SOLVE_EPSILON, 1.0 - SOLVE_EPSILON)
}

fn solve_exponent(base: f64, target: f64) -> f64 {
    let exponent = clamp_solve(target).ln() / clamp_solve(base).ln();
    if !exponent.is_finite() {
        return MAX_EXPONENT;
    }
    exponent.clamp(1.0, MAX_EXPONENT)
}

fn power(progress: f64, exponent: f64) -> f64 {
    progress.clamp(0.0, 1.0).powf(exponent)
}

pub fn fade_in_gain(progress: f64, curve: f64, curve_x: f64) -> f64 {
    let p = progress.clamp(0.0, 1.0);
    let x = clamp_curve_x(curve_x);
    let y = control_y(x, curve);
    if (y - x).abs() <= SOLVE_EPSILON {
        return p;
    }
    if y > x {
        return 1.0 - power(1.0 - p, solve_exponent(1.0 - x, 1.0 - y));
    }
    power(p, solve_exponent(x, y))
}

pub fn fade_out_gain(progress: f64, curve: f64, curve_x: f64) -> f64 {
    let p = progress.clamp(0.0, 1.0);
    let x = clamp_curve_x(curve_x);
    let linear_y = 1.0 - x;
    let y = control_y(linear_y, curve);
    if (y - linear_y).abs() <= SOLVE_EPSILON {
        return 1.0 - p;
    }
    if y > linear_y {
        return 1.0 - power(p, solve_exponent(x, 1.0 - y));
    }
    power(1.0 - p, solve_exponent(1.0 - x, y))
}

/// The routing graph of root tracks and submix buses: outputs, sends, pan and automation lanes.
pub mod mixer;
/// Index arithmetic of the frame ring between the mix worker and the device callback (Kani-proved).
pub mod ring;

pub fn project_length(last_end: i64, fps: f64) -> Option<i64> {
    let length = (last_end as f64).max(fps);
    (length.fract() == 0.0).then_some(length as i64)
}

pub fn rate_of(fps: f64) -> Rate {
    to_rate(fps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_tiles_at_59_94() {
        let r = Rate::new(60000, 1001);
        let starts: Vec<i64> = (0..6).map(|f| sample_at(f, r, MIX_RATE)).collect();
        assert_eq!(starts, [0, 800, 1601, 2402, 3203, 4004]);
        assert_eq!(buffer_samples(1199, r, MIX_RATE), 960_160);
    }

    #[test]
    fn fade_curves_end_where_they_should() {
        for (curve, x) in [
            (0.0, 0.52),
            (0.6, 0.3),
            (-0.4, 0.8),
            (1.0, 0.96),
            (-1.0, 0.04),
        ] {
            assert_eq!(fade_in_gain(0.0, curve, x), 0.0);
            assert_eq!(fade_in_gain(1.0, curve, x), 1.0);
            assert_eq!(fade_out_gain(0.0, curve, x), 1.0);
            assert_eq!(fade_out_gain(1.0, curve, x), 0.0);
        }
        assert_eq!(fade_in_gain(0.25, 0.0, 0.52), 0.25);
    }

    #[test]
    fn a_project_shorter_than_a_second_lasts_a_second() {
        assert_eq!(project_length(12, 30.0), Some(30));
        assert_eq!(project_length(90, 30.0), Some(90));
        assert_eq!(project_length(30, 60000.0 / 1001.0), None);
        assert_eq!(project_length(90, 60000.0 / 1001.0), Some(90));
    }
}
