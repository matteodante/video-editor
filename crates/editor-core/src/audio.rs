//! 0.1.11's export mix (Gate C, audio): the sound of a project as its native export hands it to FFmpeg, 48 kHz
//! stereo `f32`. Ported from `runtime/renderer/audio` (`pipeline.ts` `processAudio`, `dsp.ts`, `mixdown.ts`,
//! `clip-fades.ts`), `shared/utils/audio-fade-curve.ts` and `studio/time/audio-samples.ts`, for the plain clips of
//! this slice: an audio item at speed 1 with its gain, volume keyframes and curved fades, summed in 0.1.11's track
//! order, soft-clipped above 1, then the master bus. What the slice does not mix is refused by the project parser.
//!
//! Every stage mirrors 0.1.11's `Float32Array` writes: the sum and each gain are computed in `f64` and rounded to `f32`
//! where 0.1.11 stores, never fused. `pow` and `tanh` are the system's, as Chrome's are (measured: every one of 400,000
//! arguments the same bits); `log`, which only shapes a curved fade's exponent, is within one unit in the last place
//! of Chrome's on 0.1% of arguments (the gate's README, "The arithmetic").
//!
//! One deliberate difference, at the decode boundary: a clip's samples start exactly on its cut, at
//! [`AudioClip::window`], and last its span on the mix grid. 0.1.11 starts at the packet before the cut and runs past
//! the end (P18 in the parity matrix).

use crate::audio_dsp::{AudioDuckingSettings, AudioEqSettings};
use crate::keyframes::{Keyframe, interpolate};
use crate::time::{Rate, to_rate};

/// The rate every export mixes at (`AudioProcessingConfig.sampleRate`).
pub const MIX_RATE: i64 = 48_000;
/// The channels of every export mix.
pub const MIX_CHANNELS: usize = 2;

/// `sampleAt`: the output sample at which `frame` starts, `floor(frame · sampleRate · den / num)`, exactly.
pub fn sample_at(frame: i64, rate: Rate, sample_rate: i64) -> i64 {
    assert!(frame >= 0, "sample_at: frame must be >= 0, got {frame}");
    let n = frame as i128 * sample_rate as i128 * rate.den as i128;
    (n / rate.num as i128) as i64
}

/// Exact floating-point sample position for fractional `sourceStart` frames.
pub fn sample_at_f64(frame: f64, rate: Rate, sample_rate: i64) -> i64 {
    ((frame.max(0.0) * sample_rate as f64 * rate.den as f64) / rate.num as f64).floor() as i64
}

/// `bufferSamples`: the samples that cover `frames` frames, `ceil(frames · sampleRate · den / num)`.
pub fn buffer_samples(frames: i64, rate: Rate, sample_rate: i64) -> i64 {
    assert!(
        frames >= 0,
        "buffer_samples: frames must be >= 0, got {frames}"
    );
    let n = frames as i128 * sample_rate as i128 * rate.den as i128;
    let d = rate.num as i128;
    ((n + d - 1) / d) as i64
}

/// JavaScript's `Math.round`: halves go up (toward +infinity).
fn js_round(x: f64) -> f64 {
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// `secondsToFrame`: `Math.round(seconds · num / den)`.
pub fn seconds_to_frame(rate: Rate, seconds: f64) -> i64 {
    js_round(seconds * rate.num as f64 / rate.den as f64) as i64
}

/// `dbToGain`.
pub fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// A clip's fade, as `resolveItemFadeFields` resolves it: whole frames at the project rate and its curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fade {
    pub frames: i64,
    /// -1 to 1, 0 linear (`audioFade*Curve`).
    pub curve: f64,
    /// The control point's horizontal place (`audioFade*CurveX`, 0.52 by default).
    pub curve_x: f64,
}

impl Fade {
    /// `resolveItemFadeFields` for one side: `max(0, secondsToFrame(seconds))`.
    pub fn new(seconds: f64, curve: f64, curve_x: f64, rate: Rate) -> Self {
        Self {
            frames: seconds_to_frame(rate, seconds).max(0),
            curve,
            curve_x,
        }
    }
}

/// One audio item of the mix (`buildPlainAudioSegment`), extended with M9 DSP and speed/pitch/reverse fields.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioClip {
    pub id: String,
    pub track_id: String,
    /// The source, by its media id.
    pub media_id: String,
    pub from: i64,
    pub duration_in_frames: i64,
    /// `sourceStart ?? trimStart ?? 0`, whole frames of the source rate.
    pub source_start: i64,
    /// Exact fractional `sourceStart` in source frames.
    pub source_start_exact: f64,
    /// `toRate(sourceFps ?? fps)`.
    pub source_rate: Rate,
    /// The item's `volume` plus its track's, in dB.
    pub volume_db: f64,
    /// The item's `volume` keyframes, frames relative to its start (empty: the static volume).
    pub volume_keyframes: Vec<Keyframe>,
    pub fade_in: Fade,
    pub fade_out: Fade,
    /// Its track's `muted` (or suppressed by another track's `solo`).
    pub muted: bool,
    pub speed: f64,
    pub is_reversed: bool,
    pub pitch_semitones: f64,
    pub eq: Option<AudioEqSettings>,
    pub ducking: Option<AudioDuckingSettings>,
}

/// An equal-power audio transition overlapping `left_clip_id` and `right_clip_id`.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioTransition {
    pub id: String,
    pub left_clip_id: String,
    pub right_clip_id: String,
    pub start_frame: f64,
    pub duration_frames: f64,
}

impl AudioClip {
    /// Where the clip sits on the mix grid: its first sample and the one after its last (`segmentSampleSpan`).
    pub fn span(&self, rate: Rate) -> (i64, i64) {
        (
            sample_at(self.from, rate, MIX_RATE),
            sample_at(self.from + self.duration_in_frames, rate, MIX_RATE),
        )
    }

    /// The source samples the clip plays: the first, `sampleAt(sourceStart, sourceRate)`, and how many, its span's
    /// length. The decoder hands these over (fewer when the source ends first).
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

/// A project's sound, as 0.1.11's export and v2's real-time audio engine plan it.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioPlan {
    /// The project's frame rate as stored (`metadata.fps`): the animated volume reads it as a number.
    pub fps: f64,
    /// `toRate(fps)`.
    pub rate: Rate,
    /// The project's length (`convertTimelineToComposition`): its last item's end, at least one second.
    pub duration_in_frames: i64,
    /// `masterBusDb`.
    pub master_db: f64,
    /// `timeline.busAudioEq`.
    pub bus_audio_eq: Option<AudioEqSettings>,
    /// The clips in 0.1.11's order of the sum: tracks by descending `order`, items as listed.
    pub clips: Vec<AudioClip>,
    /// Resolved audio transition windows between adjacent clips.
    pub transitions: Vec<AudioTransition>,
}

impl AudioPlan {
    /// The clips that sound (`processAudio` drops the muted before anything).
    pub fn active(&self) -> impl Iterator<Item = &AudioClip> {
        self.clips.iter().filter(|c| !c.muted)
    }
}

// ---- the fade curves (`audio-fade-curve.ts`)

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

/// `evaluateAudioFadeInCurve`.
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

/// `evaluateAudioFadeOutCurve`.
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

// ---- the stages of one clip (`dsp.ts`), each on one channel

/// `applyVolume`.
pub fn apply_volume(samples: &mut [f32], volume_db: f64) {
    let gain = db_to_gain(volume_db);
    for s in samples {
        *s = (*s as f64 * gain) as f32;
    }
}

/// `applyAnimatedVolume`: the dB value at each sample's timeline frame, `from + (i / sampleRate) · fps`.
pub fn apply_animated_volume(samples: &mut [f32], clip: &AudioClip, fps: f64) {
    let rate = MIX_RATE as f64;
    for (i, s) in samples.iter_mut().enumerate() {
        let timeline_frame = clip.from as f64 + (i as f64 / rate) * fps;
        let relative = timeline_frame - clip.from as f64;
        let db = interpolate(&clip.volume_keyframes, relative, clip.volume_db);
        *s = (*s as f64 * db_to_gain(db)) as f32;
    }
}

/// `applyClipFadeSpans` with the one span a plain clip carries (`startFrame` 0, its whole duration).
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

/// One clip's channels after its gain and fades, as `processAudio` prepares a plain segment.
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

// ---- the sum (`mixdown.ts`)

/// `downmixToOutputChannels` to stereo: as it is, a lone channel twice, more through ITU-R BS.775's coefficients
/// (`L, R, C, LFE, Ls, Rs, Lr, Rr`; the LFE dropped).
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

/// `mixAudioSegmentInto`: adds a clip's stereo samples into the mix from `start`, cut to the buffer.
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

/// `softClipAudioMix`: `tanh` of every sample beyond ±1, the rest untouched (1.0 stays 1.0).
pub fn soft_clip(mix: &mut [Vec<f32>; 2]) {
    for s in mix.iter_mut().flatten() {
        if (*s).abs() > 1.0 {
            *s = (*s as f64).tanh() as f32;
        }
    }
}

/// The master bus, after the soft clip (`masterBusDb`; 0 leaves the mix as it is).
pub fn apply_master(mix: &mut [Vec<f32>; 2], master_db: f64) {
    if master_db == 0.0 {
        return;
    }
    let gain = db_to_gain(master_db);
    for s in mix.iter_mut().flatten() {
        *s = (*s as f64 * gain) as f32;
    }
}

/// What the mix reads a clip's samples with: its [`AudioClip::window`] at 48 kHz, one `Vec` per channel.
pub type Decode<'a> = dyn FnMut(&AudioClip) -> Result<Vec<Vec<f32>>, String> + 'a;

/// `processAudio`: the project's mix, or `None` when nothing sounds (no clip, or every one muted). `decode` hands over
/// a clip's [`AudioClip::window`] at 48 kHz, one `Vec` per channel.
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

/// The project's length as `convertTimelineToComposition` takes it: its last item's end, at least `fps` frames (one
/// second). 0.1.11 cannot mix a project shorter than a second at a fractional rate (its length is then not a whole
/// number of frames and its sample grid throws): `None`.
pub fn project_length(last_end: i64, fps: f64) -> Option<i64> {
    let length = (last_end as f64).max(fps);
    (length.fract() == 0.0).then_some(length as i64)
}

/// `toRate` of a stored frame rate.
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
