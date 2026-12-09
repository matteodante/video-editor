use crate::audio_dsp::{AudioDuckingSettings, AudioEqSettings};
use crate::keyframes::{UnifiedKeyframe, interpolate};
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

pub fn apply_volume(samples: &mut [f32], volume_db: f64) {
    let gain = db_to_gain(volume_db);
    for s in samples {
        *s = (*s as f64 * gain) as f32;
    }
}

pub fn apply_animated_volume(samples: &mut [f32], clip: &AudioClip, fps: f64) {
    let rate = MIX_RATE as f64;
    for (i, s) in samples.iter_mut().enumerate() {
        let timeline_frame = clip.from as f64 + (i as f64 / rate) * fps;
        let relative = timeline_frame - clip.from as f64;
        let db = interpolate(&clip.volume_keyframes, relative, clip.volume_db);
        *s = (*s as f64 * db_to_gain(db)) as f32;
    }
}

pub fn apply_fades(samples: &mut [f32], clip: &AudioClip, rate: Rate) {
    let span_end = (samples.len() as i64).min(sample_at(clip.duration_in_frames, rate, MIX_RATE));
    let span = span_end.max(0);
    if span == 0 {
        return;
    }
    let fade_in = sample_at(clip.fade_in.frames, rate, MIX_RATE)
        .min(span)
        .max(0);
    let fade_out = sample_at(clip.fade_out.frames, rate, MIX_RATE)
        .min(span)
        .max(0);
    for i in 0..fade_in {
        let progress = i as f64 / fade_in.max(1) as f64;
        let gain = fade_in_gain(progress, clip.fade_in.curve, clip.fade_in.curve_x);
        let s = &mut samples[i as usize];
        *s = (*s as f64 * gain) as f32;
    }
    let start = span_end - fade_out;
    for i in 0..fade_out {
        let index = start + i;
        if index < 0 || index >= span_end {
            continue;
        }
        let progress = i as f64 / fade_out.max(1) as f64;
        let gain = fade_out_gain(progress, clip.fade_out.curve, clip.fade_out.curve_x);
        let s = &mut samples[index as usize];
        *s = (*s as f64 * gain) as f32;
    }
}

pub fn process_clip(channels: &mut [Vec<f32>], clip: &AudioClip, plan: &AudioPlan) {
    for channel in channels.iter_mut() {
        if !clip.volume_keyframes.is_empty() {
            apply_animated_volume(channel, clip, plan.fps);
        } else if clip.volume_db != 0.0 {
            apply_volume(channel, clip.volume_db);
        }
        apply_fades(channel, clip, plan.rate);
    }
}

pub fn downmix_to_stereo(source: Vec<Vec<f32>>) -> [Vec<f32>; 2] {
    match source.len() {
        0 => [Vec::new(), Vec::new()],
        1 => {
            let mono = source.into_iter().next().unwrap_or_default();
            [mono.clone(), mono]
        }
        2 => {
            let mut it = source.into_iter();
            let left = it.next().unwrap_or_default();
            [left, it.next().unwrap_or_default()]
        }
        _ => {
            let half = std::f64::consts::FRAC_1_SQRT_2;
            let at = |c: usize, i: usize| source.get(c).and_then(|ch| ch.get(i)).map(|&v| v as f64);
            let length = source[0].len();
            let mut left = Vec::with_capacity(length);
            let mut right = Vec::with_capacity(length);
            for i in 0..length {
                let mut lo = at(0, i).unwrap_or(0.0);
                let mut ro = at(1, i).unwrap_or(0.0);
                if let Some(c) = at(2, i) {
                    lo += half * c;
                    ro += half * c;
                }
                if let Some(ls) = at(4, i) {
                    lo += half * ls;
                }
                if let Some(rs) = at(5, i) {
                    ro += half * rs;
                }
                if let Some(lr) = at(6, i) {
                    lo += half * lr;
                }
                if let Some(rr) = at(7, i) {
                    ro += half * rr;
                }
                left.push(lo as f32);
                right.push(ro as f32);
            }
            [left, right]
        }
    }
}

pub fn mix_into(mix: &mut [Vec<f32>; 2], samples: &[Vec<f32>; 2], start: i64) {
    for (out, channel) in mix.iter_mut().zip(samples) {
        let total = out.len() as i64;
        let first = (-start).max(0);
        let last = (channel.len() as i64).min(total - start);
        for i in first..last {
            let o = &mut out[(start + i) as usize];
            *o = (*o as f64 + channel[i as usize] as f64) as f32;
        }
    }
}

pub fn soft_clip(mix: &mut [Vec<f32>; 2]) {
    for s in mix.iter_mut().flatten() {
        if (*s).abs() > 1.0 {
            *s = (*s as f64).tanh() as f32;
        }
    }
}

pub fn apply_master(mix: &mut [Vec<f32>; 2], master_db: f64) {
    if master_db == 0.0 {
        return;
    }
    let gain = db_to_gain(master_db);
    for s in mix.iter_mut().flatten() {
        *s = (*s as f64 * gain) as f32;
    }
}

pub type Decode<'a> = dyn FnMut(&AudioClip) -> Result<Vec<Vec<f32>>, String> + 'a;

pub fn mix(plan: &AudioPlan, decode: &mut Decode<'_>) -> Result<Option<[Vec<f32>; 2]>, String> {
    let active: Vec<&AudioClip> = plan.active().collect();
    if active.is_empty() {
        return Ok(None);
    }
    let total = buffer_samples(plan.duration_in_frames, plan.rate, MIX_RATE) as usize;
    let mut out = [vec![0f32; total], vec![0f32; total]];
    for clip in active {
        let mut channels = decode(clip)?;
        process_clip(&mut channels, clip, plan);
        let (start, _) = clip.span(plan.rate);
        mix_into(&mut out, &downmix_to_stereo(channels), start);
    }
    soft_clip(&mut out);
    apply_master(&mut out, plan.master_db);
    Ok(Some(out))
}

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
    fn the_soft_clip_leaves_one_alone() {
        let mut m = [vec![1.0, -1.0, 1.001, 0.5], vec![0.0; 4]];
        soft_clip(&mut m);
        assert_eq!(m[0][..2], [1.0, -1.0]);
        assert!((m[0][2] - 0.762).abs() < 0.001);
    }

    #[test]
    fn a_project_shorter_than_a_second_lasts_a_second() {
        assert_eq!(project_length(12, 30.0), Some(30));
        assert_eq!(project_length(90, 30.0), Some(90));
        assert_eq!(project_length(30, 60000.0 / 1001.0), None);
        assert_eq!(project_length(90, 60000.0 / 1001.0), Some(90));
    }
}
