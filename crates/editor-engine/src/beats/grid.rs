//! The steady grid under the beats a model heard. The model gives the tempo, the meter and the bar, in steps of 20 ms;
//! the sound places the grid within one step.

use super::{KnownSong, SongBeats};
use editor_vision::beat_this::BeatTimes;
use std::f64::consts::TAU;
use std::ops::Range;

const BASS_HZ: f64 = 150.0;
const HOP_SECONDS: f64 = 0.005;
/// An onset is the rise over the mean of this many hops before it.
const REFERENCE_HOPS: usize = 6;
const MODEL_STEP_SECONDS: f64 = 0.02;
const TEMPO_RANGE: f64 = 0.015;
/// A song straying further than this from its grid is heard off the beat.
const STEADY_SECONDS: f64 = 0.05;
const MIN_HEARD_BEATS: usize = 4;
/// Beats a stretch needs to have a tempo of its own.
const MIN_STRETCH_BEATS: usize = 8;
/// Beats in a bar, the usual ones first.
const METERS: [u32; 2] = [4, 3];
const FITTED_SECONDS: usize = 600;
const DRIFT_WINDOW_SECONDS: f64 = 20.0;
/// Half-width around each beat timestamp in which to measure its peak onset strength.
const BEAT_STRENGTH_WINDOW_SECONDS: f64 = 0.035;

/// How strongly something starts at each hop, `hop` seconds apart.
struct Onsets {
    strength: Vec<f64>,
    hop: f64,
}

/// A tempo, how clearly the onsets pulse at it (0 to 1) and where in the beat, in seconds.
#[derive(Clone, Copy)]
struct Pulse {
    bpm: f64,
    clarity: f64,
    phase: f64,
}

impl Pulse {
    fn beat(&self) -> f64 {
        60.0 / self.bpm
    }
}

impl Onsets {
    fn of_envelope(envelope: &[f64], hop: f64) -> Self {
        let mut window = 0.0;
        let strength = (0..envelope.len())
            .map(|h| {
                let before = h.min(REFERENCE_HOPS);
                let reference = if before > 0 {
                    window / before as f64
                } else {
                    envelope[h]
                };
                window += envelope[h];
                if h >= REFERENCE_HOPS {
                    window -= envelope[h - REFERENCE_HOPS];
                }
                (envelope[h] - reference).max(0.0)
            })
            .collect();
        Self { strength, hop }
    }

    /// Those of the bass and of the whole band.
    fn of_sound(samples: &[f32], rate: u32) -> [Self; 2] {
        let hop = hop_samples(rate);
        let alpha = 1.0 - (-TAU * BASS_HZ / f64::from(rate)).exp();
        let (mut first, mut second) = (0.0, 0.0);
        let (bass, band): (Vec<f64>, Vec<f64>) = samples
            .chunks_exact(hop)
            .map(|chunk| {
                let (mut low, mut full) = (0.0, 0.0);
                for &sample in chunk {
                    let sample = f64::from(sample);
                    first += alpha * (sample - first);
                    second += alpha * (first - second);
                    low += second * second;
                    full += sample * sample;
                }
                let mean = |sum: f64| (sum / hop as f64).sqrt();
                (mean(low), mean(full))
            })
            .unzip();
        let seconds = hop as f64 / f64::from(rate);
        [bass, band].map(|envelope| Self::of_envelope(&envelope, seconds))
    }

    /// Beats as onsets, so both can be folded alike. A downbeat is also a beat and counts twice.
    fn of_beats(heard: &BeatTimes, hops: usize, hop: f64) -> Self {
        let mut strength = vec![0.0; hops];
        for time in heard.beats.iter().chain(&heard.downbeats) {
            if let Some(slot) = strength.get_mut((time / hop) as usize) {
                *slot += 1.0;
            }
        }
        Self { strength, hop }
    }

    fn seconds(&self) -> f64 {
        self.strength.len() as f64 * self.hop
    }

    fn pulse(&self, bpm: f64, hops: Range<usize>) -> Pulse {
        let turn = TAU * self.hop * bpm / 60.0;
        let (mut re, mut im, mut total) = (0.0, 0.0, 0.0);
        for h in hops {
            let strength = self.strength[h];
            if strength > 0.0 {
                let (sin, cos) = (turn * h as f64).sin_cos();
                re += strength * cos;
                im += strength * sin;
                total += strength;
            }
        }
        if total == 0.0 {
            return Pulse {
                bpm,
                clarity: 0.0,
                phase: 0.0,
            };
        }
        Pulse {
            bpm,
            clarity: re.hypot(im) / total,
            phase: (im.atan2(re) / TAU).rem_euclid(1.0) * 60.0 / bpm,
        }
    }

    /// The clearest pulse within `range` of `bpm`.
    fn clearest_pulse(&self, bpm: f64, range: f64) -> Pulse {
        let at = |bpm: f64| self.pulse(bpm, 0..self.strength.len());
        let clearer = |best: Pulse, candidate: f64| {
            if (candidate - bpm).abs() > range {
                return best;
            }
            let pulse = at(candidate);
            if pulse.clarity > best.clarity {
                pulse
            } else {
                best
            }
        };
        // Two tempos closer than one beat over the whole length peak together, so this step cannot miss the peak.
        let mut step = range.min(60.0 / self.seconds() / 8.0);
        let mut best = (1..=(range / step) as usize)
            .flat_map(|n| [bpm - n as f64 * step, bpm + n as f64 * step])
            .fold(at(bpm), clearer);
        while step > 0.0005 {
            step /= 2.0;
            best = [best.bpm - step, best.bpm + step]
                .into_iter()
                .fold(best, clearer);
        }
        best
    }

    /// Time between `from` and `to` where the onsets pile up once the song is folded on itself beat by beat.
    fn folded_phase(&self, beat: f64, from: f64, to: f64) -> f64 {
        let piled = |phase: f64| {
            let last = self.strength.len() - 1;
            let hops = (0..)
                .map(|n| ((phase.rem_euclid(beat) + f64::from(n) * beat) / self.hop).round())
                .take_while(|&hop| hop < last as f64);
            let (sum, count) = hops.fold((0.0, 0), |(sum, n), hop| {
                (sum + self.strength[hop as usize], n + 1)
            });
            if count > 0 {
                sum / f64::from(count)
            } else {
                0.0
            }
        };
        (0..)
            .map(|n| from + f64::from(n) * self.hop)
            .take_while(|&phase| phase < to)
            .map(|phase| (phase, piled(phase)))
            .reduce(|best, next| if next.1 > best.1 { next } else { best })
            .map_or(from, |(phase, _)| phase)
    }

    /// The furthest the pulse of any stretch lies from `pulse`. A stretch without a clear pulse at that tempo is half a
    /// beat off when its beats keep a tempo of their own, and left out otherwise.
    fn drift(&self, pulse: &Pulse) -> f64 {
        let hops = self.strength.len();
        let window = ((DRIFT_WINDOW_SECONDS / self.hop).min(hops as f64 / 3.0) as usize).max(1);
        (0..=hops - window)
            .step_by(window.div_ceil(2))
            .map(|from| {
                let stretch = from..from + window;
                let local = self.pulse(pulse.bpm, stretch.clone());
                if local.clarity >= pulse.clarity / 2.0 {
                    let beats = (local.phase - pulse.phase) / pulse.beat();
                    (beats - beats.round()).abs() * pulse.beat()
                } else if self.keeps_another_tempo(stretch, pulse) {
                    pulse.beat() / 2.0
                } else {
                    0.0
                }
            })
            .fold(0.0, f64::max)
    }

    /// Whether the beats of a stretch pulse clearly at a tempo of their own, which is not that of `pulse`, its half or
    /// its double.
    fn keeps_another_tempo(&self, stretch: Range<usize>, pulse: &Pulse) -> bool {
        let times: Vec<f64> = stretch
            .clone()
            .filter(|&h| self.strength[h] > 0.0)
            .map(|h| h as f64 * self.hop)
            .collect();
        if times.len() < MIN_STRETCH_BEATS {
            return false;
        }
        tempo_of(&times).is_some_and(|tempo| {
            [0.5, 1.0, 2.0]
                .iter()
                .all(|multiple| (tempo / (multiple * pulse.bpm) - 1.0).abs() > TEMPO_RANGE)
                && self.pulse(tempo, stretch).clarity >= pulse.clarity / 2.0
        })
    }
}

fn hop_samples(rate: u32) -> usize {
    ((f64::from(rate) * HOP_SECONDS).round() as usize).max(1)
}

/// Mean tempo of the beats heard, leaving out the gaps where one was missed or added.
fn tempo_of(beats: &[f64]) -> Option<f64> {
    let mut gaps: Vec<f64> = beats
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .filter(|&gap| gap > 0.0)
        .collect();
    gaps.sort_by(f64::total_cmp);
    let median = *gaps.get(gaps.len() / 2)?;
    gaps.retain(|gap| (gap - median).abs() <= 0.15 * median);
    Some(60.0 * gaps.len() as f64 / gaps.iter().sum::<f64>())
}

/// Votes of the downbeats, as beat numbers, for each beat of a bar of `length` beats.
fn votes(downbeats: &[i64], length: u32) -> Vec<u32> {
    let mut votes = vec![0; length as usize];
    for beat in downbeats {
        votes[beat.rem_euclid(i64::from(length)) as usize] += 1;
    }
    votes
}

/// How many downbeats agree on a bar of `length` beats beyond chance, which favours short bars.
fn agreement(downbeats: &[i64], length: u32) -> f64 {
    let most = votes(downbeats, length).into_iter().max().unwrap_or(0);
    (f64::from(most * length) - downbeats.len() as f64) / f64::from(length - 1)
}

fn times(first: f64, step: f64, end: f64) -> Vec<f64> {
    (0..)
        .map(|n| first.rem_euclid(step) + f64::from(n) * step)
        .take_while(|&time| time < end)
        .collect()
}

fn beat_strengths(
    samples: &[f32],
    rate: u32,
    fitted_sound: &[Onsets; 2],
    beats: &[f64],
) -> Vec<f32> {
    if beats.is_empty() {
        return Vec::new();
    }
    let last_needed = beats.iter().copied().fold(0.0_f64, f64::max) + BEAT_STRENGTH_WINDOW_SECONDS;
    let full_sound;
    let [bass, band] = if last_needed > fitted_sound[0].seconds()
        && samples.len() > FITTED_SECONDS.saturating_mul(rate as usize)
    {
        full_sound = Onsets::of_sound(samples, rate);
        &full_sound
    } else {
        fitted_sound
    };
    let hop = bass.hop;
    let len = bass.strength.len().min(band.strength.len());
    if len == 0 || !(hop.is_finite() && hop > 0.0) {
        return vec![0.0; beats.len()];
    }
    let mut raw = Vec::with_capacity(beats.len());
    let mut peak_all = 0.0_f64;
    for &time in beats {
        let start = (((time - BEAT_STRENGTH_WINDOW_SECONDS).max(0.0)) / hop).floor() as usize;
        let end = (((time + BEAT_STRENGTH_WINDOW_SECONDS).max(0.0)) / hop).ceil() as usize;
        let hi = end.min(len.saturating_sub(1));
        let mut local_peak = 0.0_f64;
        if start <= hi {
            for h in start..=hi {
                let combined = bass.strength[h] + band.strength[h];
                if combined > local_peak {
                    local_peak = combined;
                }
            }
        }
        if local_peak > peak_all {
            peak_all = local_peak;
        }
        raw.push(local_peak);
    }
    if !(peak_all.is_finite() && peak_all > 0.0) {
        return vec![0.0; beats.len()];
    }
    raw.into_iter()
        .map(|v| (v / peak_all).clamp(0.0, 1.0) as f32)
        .collect()
}

pub(super) fn fit(
    samples: &[f32],
    rate: u32,
    heard: &BeatTimes,
    known: &KnownSong,
) -> Option<SongBeats> {
    let fitted = &samples[..samples.len().min(FITTED_SECONDS * rate as usize)];
    let sound = Onsets::of_sound(fitted, rate);
    let (hops, hop) = (sound[0].strength.len(), sound[0].hop);
    let impulses = Onsets::of_beats(heard, hops, hop);
    let reach = heard
        .beats
        .partition_point(|&time| time < impulses.seconds());
    if reach < MIN_HEARD_BEATS {
        return None;
    }
    let tempo = tempo_of(&heard.beats[..reach])?;
    // A caller who asks for half the tempo heard gets every other beat of the same grid.
    let heard_per_beat = known.bpm.map_or(1.0, |bpm| (tempo / bpm).round().max(1.0));
    let about = known.bpm.map_or(tempo, |bpm| bpm * heard_per_beat);
    let near = impulses.clearest_pulse(about, about * TEMPO_RANGE).bpm;
    let [bass_onsets, band_onsets] = sound;
    let bass_pulse =
        bass_onsets.clearest_pulse(near, near * MODEL_STEP_SECONDS / bass_onsets.seconds());
    let band_pulse =
        band_onsets.clearest_pulse(near, near * MODEL_STEP_SECONDS / band_onsets.seconds());
    let (onsets, pulse) = if band_pulse.clarity > bass_pulse.clarity {
        (&band_onsets, band_pulse)
    } else {
        (&bass_onsets, bass_pulse)
    };
    if pulse.clarity == 0.0 {
        return None;
    }
    let placed = impulses.pulse(pulse.bpm, 0..hops);
    let phase = onsets.folded_phase(
        pulse.beat(),
        placed.phase - MODEL_STEP_SECONDS,
        placed.phase + MODEL_STEP_SECONDS,
    );

    let downbeats: Vec<i64> = heard
        .downbeats
        .iter()
        .filter(|&&time| time < impulses.seconds())
        .map(|time| ((time - phase) / pulse.beat()).round() as i64)
        .collect();
    let heard_per_beat = heard_per_beat as u32;
    let beats_per_bar = known.beats_per_bar.unwrap_or_else(|| {
        let agreed = METERS.map(|meter| agreement(&downbeats, meter * heard_per_beat));
        METERS[usize::from(agreed[1] > agreed[0])]
    });
    let votes = votes(&downbeats, beats_per_bar * heard_per_beat);
    let most = votes.iter().copied().max().unwrap_or(0);
    let start = votes.iter().position(|&count| count == most).unwrap_or(0);
    let second = (0..votes.len())
        .filter(|&beat| beat != start)
        .map(|beat| votes[beat])
        .max()
        .unwrap_or(0);
    let lead = if most > 0 {
        1.0 - f64::from(second) / f64::from(most)
    } else {
        0.0
    };

    let beat_seconds = pulse.beat() * f64::from(heard_per_beat);
    let bar_seconds = beat_seconds * f64::from(beats_per_bar);
    let first_downbeat = known
        .first_downbeat
        .unwrap_or(phase + start as f64 * pulse.beat())
        .rem_euclid(bar_seconds);
    // The grid is fitted on the first minutes of the song and laid over all of it, so it is held to every beat heard.
    let whole = Onsets::of_beats(heard, samples.len() / hop_samples(rate), hop);
    let drift_seconds = whole.drift(&placed);
    let steady = drift_seconds <= STEADY_SECONDS;
    let (beats, bars) = if steady || *known != KnownSong::default() {
        let end = samples.len() as f64 / f64::from(rate);
        (
            times(first_downbeat, beat_seconds, end),
            times(first_downbeat, bar_seconds, end),
        )
    } else {
        (heard.beats.clone(), heard.downbeats.clone())
    };
    let strengths = beat_strengths(samples, rate, &[bass_onsets, band_onsets], &beats);
    Some(SongBeats {
        bpm: pulse.bpm / f64::from(heard_per_beat),
        beats_per_bar,
        beat_seconds,
        first_downbeat_seconds: first_downbeat,
        downbeat_confidence: if known.first_downbeat.is_some() {
            1.0
        } else {
            lead
        },
        drift_seconds,
        steady,
        beats,
        bars,
        strengths,
    })
}

#[cfg(test)]
mod tests;
