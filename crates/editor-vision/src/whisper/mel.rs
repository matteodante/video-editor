//! Whisper's log-mel front end: 16 kHz, 400-sample periodic Hann window, hop 160, 80 Slaney mel bands, log10,
//! clamped to 8 dB (in log10 units) under the window's peak, then `(x + 4) / 4`. Matches OpenAI's
//! `log_mel_spectrogram` for one 30 s window (centre-padded with reflection, last frame dropped).

pub const N_FFT: usize = 400;
pub const HOP: usize = 160;
pub const N_MELS: usize = 80;
pub const N_BINS: usize = N_FFT / 2 + 1;
/// Samples in one 30 s window.
pub const WINDOW_SAMPLES: usize = 480_000;
/// Mel frames in one 30 s window (100 per second).
pub const WINDOW_FRAMES: usize = WINDOW_SAMPLES / HOP;

/// Precomputed Hann window, DFT tables and mel filterbank.
pub struct MelFrontEnd {
    window: Vec<f32>,
    cos: Vec<f32>,
    sin: Vec<f32>,
    filters: Vec<f32>,
}

impl Default for MelFrontEnd {
    fn default() -> Self {
        Self::new()
    }
}

impl MelFrontEnd {
    pub fn new() -> Self {
        let window: Vec<f32> = (0..N_FFT)
            .map(|n| {
                (0.5 - 0.5 * (2.0 * std::f64::consts::PI * n as f64 / N_FFT as f64).cos()) as f32
            })
            .collect();
        let mut cos = vec![0f32; N_BINS * N_FFT];
        let mut sin = vec![0f32; N_BINS * N_FFT];
        for k in 0..N_BINS {
            for n in 0..N_FFT {
                let phase = 2.0 * std::f64::consts::PI * ((k * n) % N_FFT) as f64 / N_FFT as f64;
                cos[k * N_FFT + n] = phase.cos() as f32;
                sin[k * N_FFT + n] = phase.sin() as f32;
            }
        }
        Self {
            window,
            cos,
            sin,
            filters: slaney_mel_filters(16_000.0),
        }
    }

    /// Log-mel features `[N_MELS][WINDOW_FRAMES]` (mel-major, the encoder's `input_features` layout) for up to
    /// 30 s of samples; shorter input is zero-padded.
    pub fn features(&self, samples: &[f32]) -> Vec<f32> {
        let take = samples.len().min(WINDOW_SAMPLES);
        let mut audio = vec![0f32; WINDOW_SAMPLES];
        for (dst, &src) in audio[..take].iter_mut().zip(&samples[..take]) {
            *dst = if src.is_finite() { src } else { 0.0 };
        }
        let padded = reflect_pad(&audio, N_FFT / 2);

        let mut mel = vec![0f32; N_MELS * WINDOW_FRAMES];
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(1, 8);
        let per = WINDOW_FRAMES.div_ceil(threads);
        let mut columns = vec![0f32; WINDOW_FRAMES * N_MELS];
        std::thread::scope(|scope| {
            for (chunk_index, out) in columns.chunks_mut(per * N_MELS).enumerate() {
                let padded = &padded;
                scope.spawn(move || {
                    let first = chunk_index * per;
                    let mut frame = [0f32; N_FFT];
                    let mut power = [0f32; N_BINS];
                    for (i, col) in out.chunks_mut(N_MELS).enumerate() {
                        let start = (first + i) * HOP;
                        for (n, v) in frame.iter_mut().enumerate() {
                            *v = padded[start + n] * self.window[n];
                        }
                        for (k, p) in power.iter_mut().enumerate() {
                            let re = dot(&frame, &self.cos[k * N_FFT..(k + 1) * N_FFT]);
                            let im = dot(&frame, &self.sin[k * N_FFT..(k + 1) * N_FFT]);
                            *p = re * re + im * im;
                        }
                        for (m, c) in col.iter_mut().enumerate() {
                            let row = &self.filters[m * N_BINS..(m + 1) * N_BINS];
                            let p = dot(&power, row);
                            let safe_p = if p.is_finite() { p.max(1e-10) } else { 1e-10 };
                            *c = safe_p.log10();
                        }
                    }
                });
            }
        });
        let peak = columns.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        for (t, col) in columns.chunks(N_MELS).enumerate() {
            for (m, &v) in col.iter().enumerate() {
                mel[m * WINDOW_FRAMES + t] = (v.max(peak - 8.0) + 4.0) / 4.0;
            }
        }
        mel
    }
}

/// Dot product with eight independent accumulators so the compiler vectorises it under strict float semantics.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 8];
    let chunks = a.len() / 8;
    for c in 0..chunks {
        let (x, y) = (&a[c * 8..c * 8 + 8], &b[c * 8..c * 8 + 8]);
        for j in 0..8 {
            acc[j] += x[j] * y[j];
        }
    }
    let mut sum = acc.iter().sum::<f32>();
    for i in chunks * 8..a.len().min(b.len()) {
        sum += a[i] * b[i];
    }
    sum
}

fn reflect_pad(x: &[f32], pad: usize) -> Vec<f32> {
    let n = x.len();
    let mut out = Vec::with_capacity(n + 2 * pad);
    for i in (1..=pad).rev() {
        out.push(x[i.min(n - 1)]);
    }
    out.extend_from_slice(x);
    for i in 0..pad {
        out.push(x[n.saturating_sub(2 + i)]);
    }
    out
}

fn hz_to_mel(f: f64) -> f64 {
    let f_sp = 200.0 / 3.0;
    let min_log_hz = 1000.0;
    let min_log_mel = min_log_hz / f_sp;
    let logstep = (6.4f64).ln() / 27.0;
    if f >= min_log_hz {
        min_log_mel + (f / min_log_hz).ln() / logstep
    } else {
        f / f_sp
    }
}

fn mel_to_hz(m: f64) -> f64 {
    let f_sp = 200.0 / 3.0;
    let min_log_hz = 1000.0;
    let min_log_mel = min_log_hz / f_sp;
    let logstep = (6.4f64).ln() / 27.0;
    if m >= min_log_mel {
        min_log_hz * (logstep * (m - min_log_mel)).exp()
    } else {
        f_sp * m
    }
}

/// `librosa.filters.mel(sr, n_fft=400, n_mels=80)` (Slaney scale and area normalisation), row-major `[mel][bin]`.
fn slaney_mel_filters(sr: f64) -> Vec<f32> {
    let fmax = sr / 2.0;
    let (lo, hi) = (hz_to_mel(0.0), hz_to_mel(fmax));
    let mel_f: Vec<f64> = (0..N_MELS + 2)
        .map(|i| mel_to_hz(lo + (hi - lo) * i as f64 / (N_MELS + 1) as f64))
        .collect();
    let fft_freqs: Vec<f64> = (0..N_BINS).map(|k| k as f64 * sr / N_FFT as f64).collect();
    let mut weights = vec![0f32; N_MELS * N_BINS];
    for m in 0..N_MELS {
        let enorm = 2.0 / (mel_f[m + 2] - mel_f[m]);
        for (k, &f) in fft_freqs.iter().enumerate() {
            let lower = (f - mel_f[m]) / (mel_f[m + 1] - mel_f[m]);
            let upper = (mel_f[m + 2] - f) / (mel_f[m + 2] - mel_f[m + 1]);
            weights[m * N_BINS + k] = (lower.min(upper).max(0.0) * enorm) as f32;
        }
    }
    weights
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filterbank_is_slaney_triangles() {
        let f = slaney_mel_filters(16_000.0);
        // Below 1 kHz the Slaney scale is linear: 66.67 Hz per mel, so the first band peaks near 33 Hz (bin 1 of 40 Hz).
        assert!((mel_to_hz(hz_to_mel(1234.5)) - 1234.5).abs() < 1e-6);
        assert!((hz_to_mel(1000.0) - 15.0).abs() < 1e-9);
        let first: Vec<f32> = f[..N_BINS].to_vec();
        assert!(first[1] > first[0] && first[1] > first[2]);
        assert!(f[79 * N_BINS + 199] > 0.0);
        // every band has some weight and no bin is negative
        for m in 0..N_MELS {
            assert!(
                f[m * N_BINS..(m + 1) * N_BINS].iter().any(|&w| w > 0.0),
                "band {m}"
            );
        }
        assert!(f.iter().all(|&w| w >= 0.0));
    }

    #[test]
    fn a_tone_lights_the_band_that_holds_its_frequency() {
        let front = MelFrontEnd::new();
        let samples: Vec<f32> = (0..16_000)
            .map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 16_000.0).sin() * 0.5)
            .collect();
        let mel = front.features(&samples);
        assert_eq!(mel.len(), N_MELS * WINDOW_FRAMES);
        let frame = 50;
        let column: Vec<f32> = (0..N_MELS)
            .map(|m| mel[m * WINDOW_FRAMES + frame])
            .collect();
        let loudest = column
            .iter()
            .enumerate()
            .fold((0, f32::NEG_INFINITY), |best, (m, &v)| {
                if v > best.1 { (m, v) } else { best }
            });
        // 1 kHz sits at mel 15 on the Slaney scale, band index ~ 15 / (hz_to_mel(8000) / 81)
        let expected =
            (hz_to_mel(1000.0) / (hz_to_mel(8000.0) / (N_MELS + 1) as f64)).round() as usize - 1;
        assert!(
            loudest.0.abs_diff(expected) <= 1,
            "loudest band {} expected {expected}",
            loudest.0
        );
        // the silent tail after 1 s sits at the clamp floor
        let tail = mel[10 * WINDOW_FRAMES + 2000];
        assert!(tail < column[loudest.0]);
    }

    #[test]
    fn non_finite_pcm_samples_are_sanitized_to_zero() {
        let front = MelFrontEnd::new();
        let mut clean = vec![0.0_f32; 16_000];
        for (i, s) in clean.iter_mut().enumerate() {
            *s = 0.4 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 16_000.0).sin();
        }
        let mut poisoned = clean.clone();
        poisoned[42] = f32::NAN;
        poisoned[1000] = f32::INFINITY;
        poisoned[2000] = f32::NEG_INFINITY;
        let mut expected_clean = clean;
        expected_clean[42] = 0.0;
        expected_clean[1000] = 0.0;
        expected_clean[2000] = 0.0;

        let mel_poisoned = front.features(&poisoned);
        let mel_expected = front.features(&expected_clean);
        assert!(
            mel_poisoned.iter().all(|v| v.is_finite()),
            "mel output must remain 100% finite on NaN/Inf PCM input"
        );
        assert_eq!(mel_poisoned, mel_expected);
    }
}
