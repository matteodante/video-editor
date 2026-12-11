//! Word timing inside a Whisper segment.
//!
//! Whisper's timestamp tokens time segments (a phrase or sentence). The permissively licensed ONNX export has no
//! cross-attention outputs, so token-level DTW alignment is not available. Words are placed on the segment's voiced
//! audio instead: 10 ms frames above an adaptive energy threshold form runs separated by silences of 200 ms or more,
//! each run takes the words whose cumulative character weight best matches its share of voiced time, and inside a
//! run words split its voiced frames by character weight. Silences longer than 200 ms therefore fall between words,
//! where pause removal and sentence cuts need them.

/// 10 ms analysis frames.
pub const FRAME_SECONDS: f64 = 0.01;
const FRAME_SAMPLES: usize = 160;
/// Silence that separates two runs of speech.
const GAP_FRAMES: usize = 20;
/// Frames kept at each edge of a silence, so cutting it never clips a soft consonant below the threshold.
pub const SILENCE_GUARD_FRAMES: usize = 3;

pub struct Voicing {
    voiced: Vec<bool>,
}

impl Voicing {
    pub fn from_samples(samples: &[f32]) -> Self {
        let db: Vec<f32> = samples
            .chunks(FRAME_SAMPLES)
            .map(|frame| {
                let energy = frame
                    .iter()
                    .map(|&s| {
                        let v = if s.is_finite() { s } else { 0.0 };
                        v * v
                    })
                    .sum::<f32>()
                    / frame.len().max(1) as f32;
                let energy = if energy.is_finite() {
                    energy.max(0.0)
                } else {
                    0.0
                };
                10.0 * (energy + 1e-12).log10()
            })
            .collect();
        if db.is_empty() {
            return Self { voiced: Vec::new() };
        }
        let mut sorted = db.clone();
        sorted.sort_by(f32::total_cmp);
        let at = |q: f32| sorted[((sorted.len() - 1) as f32 * q) as usize];
        let (floor, speech) = (at(0.10), at(0.95));
        let threshold = (floor + 0.25 * (speech - floor)).max(floor + 6.0);
        Self {
            voiced: db.iter().map(|&d| d > threshold).collect(),
        }
    }

    pub fn is_voiced(&self, frame: usize) -> bool {
        self.voiced.get(frame).copied().unwrap_or(false)
    }

    /// Returns `true` if at least one analysis frame in `[start_frame, end_frame)` is voiced.
    pub fn has_voiced_in(&self, start_frame: usize, end_frame: usize) -> bool {
        let start = start_frame.min(self.voiced.len());
        let end = end_frame.min(self.voiced.len());
        if start >= end {
            return false;
        }
        self.voiced[start..end].iter().any(|&v| v)
    }

    pub fn frames(&self) -> usize {
        self.voiced.len()
    }

    /// Unvoiced runs of at least `min_seconds`, each shrunk by [`SILENCE_GUARD_FRAMES`] at both ends so a cut
    /// keeps the quiet onset and tail of the words around it. Seconds from the start of the samples.
    pub fn silences(&self, min_seconds: f64) -> Vec<(f64, f64)> {
        let min_frames = (min_seconds / FRAME_SECONDS).ceil() as usize;
        let mut out = Vec::new();
        let mut run_start: Option<usize> = None;
        for frame in 0..=self.voiced.len() {
            let voiced = self.voiced.get(frame).copied().unwrap_or(true);
            match (voiced, run_start) {
                (false, None) => run_start = Some(frame),
                (true, Some(a)) => {
                    run_start = None;
                    let (a, b) = (
                        a + SILENCE_GUARD_FRAMES,
                        frame.saturating_sub(SILENCE_GUARD_FRAMES),
                    );
                    if b > a && b - a >= min_frames {
                        out.push((a as f64 * FRAME_SECONDS, b as f64 * FRAME_SECONDS));
                    }
                }
                _ => {}
            }
        }
        out
    }
}

/// Start and end (seconds) for each word of a segment, from character weights.
pub fn place_words(weights: &[usize], start: f64, end: f64, voicing: &Voicing) -> Vec<(f64, f64)> {
    let n = weights.len();
    if n == 0 {
        return Vec::new();
    }
    let end = end.max(start);
    let first = (start / FRAME_SECONDS).floor().max(0.0) as usize;
    let last = ((end / FRAME_SECONDS).ceil() as usize).min(voicing.frames());
    let voiced: Vec<usize> = (first..last).filter(|&f| voicing.is_voiced(f)).collect();
    let cumulative: Vec<f64> = std::iter::once(0.0)
        .chain(weights.iter().scan(0.0, |acc, &w| {
            *acc += w.max(1) as f64;
            Some(*acc)
        }))
        .collect();
    let total_weight = cumulative[n];

    if voiced.is_empty() {
        let span = end - start;
        return (0..n)
            .map(|i| {
                (
                    start + span * cumulative[i] / total_weight,
                    start + span * cumulative[i + 1] / total_weight,
                )
            })
            .collect();
    }

    // Runs of voiced frames split at silences of GAP_FRAMES or more: (index into `voiced` where each run ends).
    let mut run_ends = Vec::new();
    for i in 1..voiced.len() {
        if voiced[i] - voiced[i - 1] > GAP_FRAMES {
            run_ends.push(i);
        }
    }
    run_ends.push(voiced.len());

    // Word boundary closest to each run end, by share of voiced frames.
    let total_voiced = voiced.len() as f64;
    let mut word_ends = Vec::with_capacity(run_ends.len());
    let mut prev = 0usize;
    for (j, &run_end) in run_ends.iter().enumerate() {
        let b = if j + 1 == run_ends.len() {
            n
        } else {
            let target = run_end as f64 / total_voiced * total_weight;
            (prev..=n)
                .min_by(|&a, &b| {
                    (cumulative[a] - target)
                        .abs()
                        .total_cmp(&(cumulative[b] - target).abs())
                })
                .unwrap_or(prev)
        };
        word_ends.push(b);
        prev = b;
    }

    let mut out = vec![(start, start); n];
    let mut run_start = 0usize;
    let mut word_start = 0usize;
    for (&run_end, &word_end) in run_ends.iter().zip(&word_ends) {
        let frames = &voiced[run_start..run_end];
        let words = word_start..word_end;
        if !words.is_empty() && !frames.is_empty() {
            let base = cumulative[words.start];
            let run_weight = cumulative[words.end] - base;
            let count = frames.len() as f64;
            for w in words.clone() {
                let a = ((cumulative[w] - base) / run_weight * count).floor() as usize;
                let b = ((cumulative[w + 1] - base) / run_weight * count).floor() as usize;
                let a = a.min(frames.len() - 1);
                let b = b.clamp(a + 1, frames.len());
                let s = frames[a] as f64 * FRAME_SECONDS;
                let e = (frames[b - 1] + 1) as f64 * FRAME_SECONDS;
                out[w] = (s.clamp(start, end), e.clamp(start, end));
            }
        } else if !words.is_empty() {
            let t = frames.first().map_or(start, |&f| f as f64 * FRAME_SECONDS);
            for w in words {
                out[w] = (t, t);
            }
        }
        run_start = run_end;
        word_start = word_end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(seconds: f64) -> Vec<f32> {
        (0..(seconds * 16_000.0) as usize)
            .map(|i| (i as f32 * 0.3).sin() * 0.3)
            .collect()
    }

    #[test]
    fn silences_are_the_quiet_runs_minus_a_guard() {
        let mut samples = tone(1.0);
        samples.extend(vec![0.0; 8_000]);
        samples.extend(tone(1.0));
        samples.extend(vec![0.0; 1_600]);
        samples.extend(tone(0.5));
        let voicing = Voicing::from_samples(&samples);
        let silences = voicing.silences(0.3);
        assert_eq!(silences.len(), 1, "{silences:?}");
        let (a, b) = silences[0];
        let guard = SILENCE_GUARD_FRAMES as f64 * FRAME_SECONDS;
        assert!((a - (1.0 + guard)).abs() < 0.02, "{a}");
        assert!((b - (1.5 - guard)).abs() < 0.02, "{b}");
        assert_eq!(voicing.silences(0.03).len(), 2);
    }

    #[test]
    fn a_long_silence_falls_between_words() {
        // speech 0-1 s, silence 1-2 s, speech 2-3 s; two words of equal weight
        let mut s = tone(1.0);
        s.extend(vec![0.0; 16_000]);
        s.extend(tone(1.0));
        let v = Voicing::from_samples(&s);
        let w = place_words(&[5, 5], 0.0, 3.0, &v);
        assert!(w[0].1 <= 1.02, "first word ends at {}", w[0].1);
        assert!(w[1].0 >= 1.98, "second word starts at {}", w[1].0);
        assert!(w[1].1 > 2.9);
    }

    #[test]
    fn silence_only_segment_spreads_words_evenly() {
        let v = Voicing::from_samples(&vec![0.0; 32_000]);
        let w = place_words(&[1, 1], 0.0, 2.0, &v);
        assert_eq!(w, vec![(0.0, 1.0), (1.0, 2.0)]);
    }
}
