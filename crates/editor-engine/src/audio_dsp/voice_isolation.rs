//! Deterministic, zero-cloud, zero-allocation real-time local Voice Isolation & Dialogue Denoise.
//!
//! Runs inside the audio mix worker using a 512-point STFT overlap-add pipeline (50% overlap,
//! `sqrt(Hann)` analysis/synthesis windows for exact COLA = 1.0). Both stereo channels are packed
//! into a single complex FFT (`Z = L + jR`) so one forward + one inverse FFT processes stereo with
//! exact stereo-image preservation.
//!
//! Spectral gain estimation combines:
//! - Minimum-statistics sliding sub-window noise-floor tracking (tracks stationary and slowly
//!   varying broadband noise without adapting up into speech formants).
//! - Ephraim-Malah decision-directed a priori SNR estimation (`alpha_dd = 0.98`) + MMSE-LSA
//!   spectral amplitude gain for clean speech preservation without musical noise.
//! - Voice-band spectral prior (stronger rumble rejection below 85 Hz and hiss suppression above
//!   8.5 kHz, preserving vocal fundamentals and formants 100 Hz – 4.5 kHz and consonant clarity).
//!
//! All FFT, ring, and spectral buffers are pre-allocated in [`VoiceIsolationProcessor::new`];
//! [`VoiceIsolationProcessor::process_block`] performs zero heap allocations.

use editor_core::audio_dsp::VoiceIsolationConfig;
use std::f64::consts::{EULER_GAMMA, PI};

const FFT_SIZE: usize = 512;
const HOP_SIZE: usize = FFT_SIZE / 2;
const NUM_BINS: usize = FFT_SIZE / 2 + 1;
const SUB_WINDOWS: usize = 8;
const SUB_WINDOW_HOPS: usize = 12;
const MIN_STAT_BIAS: f64 = 1.55;
const ALPHA_DD: f64 = 0.98;
const SMOOTH_SPEC_ALPHA: f64 = 0.72;
const PSD_FLOOR: f64 = 1e-18;

/// Fast accurate exponential integral `E_1(v)` (Abramowitz & Stegun 5.1.53 / 5.1.56).
#[inline]
fn exp_int_e1(v: f64) -> f64 {
    let x = v.clamp(1e-6, 40.0);
    if x <= 1.0 {
        -x.ln() - EULER_GAMMA
            + x * (0.999_991_93
                + x * (-0.249_910_55 + x * (0.055_199_68 + x * (-0.009_760_04 + x * 0.001_078_57))))
    } else {
        let num = x * (x * (x * (x + 8.573_328_740_1) + 18.059_016_973_0) + 8.634_760_892_5)
            + 0.267_773_734_3;
        let den = x * (x * (x * (x + 9.573_322_345_4) + 25.632_956_148_6) + 21.099_653_082_7)
            + 3.958_496_922_8;
        ((-x).exp() / x) * (num / den)
    }
}

/// Precomputed radix-2 Cooley-Tukey FFT tables for [`FFT_SIZE`].
struct Radix2Fft {
    bit_rev: Box<[usize; FFT_SIZE]>,
    twiddle_re: Box<[f64; FFT_SIZE / 2]>,
    twiddle_im: Box<[f64; FFT_SIZE / 2]>,
}

impl Radix2Fft {
    fn new() -> Self {
        let bits = FFT_SIZE.trailing_zeros();
        let mut bit_rev = Box::new([0usize; FFT_SIZE]);
        for (i, slot) in bit_rev.iter_mut().enumerate() {
            *slot = i.reverse_bits() >> (usize::BITS - bits);
        }
        let mut twiddle_re = Box::new([0.0f64; FFT_SIZE / 2]);
        let mut twiddle_im = Box::new([0.0f64; FFT_SIZE / 2]);
        for k in 0..(FFT_SIZE / 2) {
            let angle = -2.0 * PI * (k as f64) / (FFT_SIZE as f64);
            twiddle_re[k] = angle.cos();
            twiddle_im[k] = angle.sin();
        }
        Self {
            bit_rev,
            twiddle_re,
            twiddle_im,
        }
    }

    /// In-place forward complex FFT.
    fn forward(&self, re: &mut [f64; FFT_SIZE], im: &mut [f64; FFT_SIZE]) {
        for i in 0..FFT_SIZE {
            let j = self.bit_rev[i];
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut half = 1usize;
        let mut step_shift = FFT_SIZE / 2;
        while half < FFT_SIZE {
            let full = half * 2;
            let mut start = 0usize;
            while start < FFT_SIZE {
                let mut tw = 0usize;
                for k in 0..half {
                    let i0 = start + k;
                    let i1 = i0 + half;
                    let wr = self.twiddle_re[tw];
                    let wi = self.twiddle_im[tw];
                    let tr = wr * re[i1] - wi * im[i1];
                    let ti = wr * im[i1] + wi * re[i1];
                    let ur = re[i0];
                    let ui = im[i0];
                    re[i0] = ur + tr;
                    im[i0] = ui + ti;
                    re[i1] = ur - tr;
                    im[i1] = ui - ti;
                    tw += step_shift;
                }
                start += full;
            }
            half = full;
            step_shift /= 2;
        }
    }

    /// In-place inverse complex FFT (`conj(FFT(conj(X))) / N`).
    fn inverse(&self, re: &mut [f64; FFT_SIZE], im: &mut [f64; FFT_SIZE]) {
        for v in im.iter_mut() {
            *v = -*v;
        }
        self.forward(re, im);
        let inv_n = 1.0 / (FFT_SIZE as f64);
        for i in 0..FFT_SIZE {
            re[i] *= inv_n;
            im[i] = -im[i] * inv_n;
        }
    }
}

pub struct VoiceIsolationProcessor {
    enabled: bool,
    amount: f64,
    fft: Radix2Fft,
    window: Box<[f64; FFT_SIZE]>,
    voice_weight: Box<[f64; NUM_BINS]>,
    rumble_mask: Box<[f64; NUM_BINS]>,

    // Streaming STFT overlap-add buffers (pre-allocated, fixed size).
    in_ring_l: Box<[f64; FFT_SIZE]>,
    in_ring_r: Box<[f64; FFT_SIZE]>,
    in_fill: usize,
    ola_tail_l: Box<[f64; HOP_SIZE]>,
    ola_tail_r: Box<[f64; HOP_SIZE]>,
    out_fifo_l: Box<[f64; FFT_SIZE]>,
    out_fifo_r: Box<[f64; FFT_SIZE]>,
    out_read: usize,
    out_avail: usize,

    // Scratch FFT buffers.
    fft_re: Box<[f64; FFT_SIZE]>,
    fft_im: Box<[f64; FFT_SIZE]>,
    gain_buf: Box<[f64; NUM_BINS]>,
    smooth_gain_buf: Box<[f64; NUM_BINS]>,

    // Spectral noise-floor and MMSE-LSA state.
    smooth_psd: Box<[f64; NUM_BINS]>,
    noise_psd: Box<[f64; NUM_BINS]>,
    prev_gain: Box<[f64; NUM_BINS]>,
    prev_gamma: Box<[f64; NUM_BINS]>,
    sub_min: Box<[[f64; NUM_BINS]; SUB_WINDOWS]>,
    sub_idx: usize,
    sub_hop_count: usize,
    frames_processed: u64,
}

impl VoiceIsolationProcessor {
    pub fn new(sample_rate: f64) -> Self {
        let sr = sample_rate.max(1.0);
        let mut window = Box::new([0.0f64; FFT_SIZE]);
        for (n, slot) in window.iter_mut().enumerate() {
            let hann = 0.5 * (1.0 - (2.0 * PI * (n as f64) / (FFT_SIZE as f64)).cos());
            *slot = hann.max(0.0).sqrt();
        }

        let mut voice_weight = Box::new([1.0f64; NUM_BINS]);
        let mut rumble_mask = Box::new([1.0f64; NUM_BINS]);
        let bin_hz = sr / (FFT_SIZE as f64);
        for k in 0..NUM_BINS {
            let f = (k as f64) * bin_hz;
            // Sub-85 Hz rumble attenuation curve (blended by amount).
            rumble_mask[k] = if f < 55.0 {
                0.08
            } else if f < 95.0 {
                0.08 + 0.92 * ((f - 55.0) / 40.0)
            } else {
                1.0
            };
            // Voice-band prior multiplier for speech presence / noise threshold:
            // > 1.0 protects vocal formants (120..4500 Hz); < 1.0 tightens suppression in rumble/hiss.
            voice_weight[k] = if f < 95.0 {
                0.35
            } else if f <= 4_500.0 {
                1.20
            } else if f <= 8_000.0 {
                0.85
            } else {
                0.40
            };
        }

        Self {
            enabled: false,
            amount: 0.0,
            fft: Radix2Fft::new(),
            window,
            voice_weight,
            rumble_mask,
            in_ring_l: Box::new([0.0; FFT_SIZE]),
            in_ring_r: Box::new([0.0; FFT_SIZE]),
            in_fill: 0,
            ola_tail_l: Box::new([0.0; HOP_SIZE]),
            ola_tail_r: Box::new([0.0; HOP_SIZE]),
            out_fifo_l: Box::new([0.0; FFT_SIZE]),
            out_fifo_r: Box::new([0.0; FFT_SIZE]),
            out_read: 0,
            out_avail: 0,
            fft_re: Box::new([0.0; FFT_SIZE]),
            fft_im: Box::new([0.0; FFT_SIZE]),
            gain_buf: Box::new([1.0; NUM_BINS]),
            smooth_gain_buf: Box::new([1.0; NUM_BINS]),
            smooth_psd: Box::new([0.0; NUM_BINS]),
            noise_psd: Box::new([0.0; NUM_BINS]),
            prev_gain: Box::new([1.0; NUM_BINS]),
            prev_gamma: Box::new([1.0; NUM_BINS]),
            sub_min: Box::new([[f64::INFINITY; NUM_BINS]; SUB_WINDOWS]),
            sub_idx: 0,
            sub_hop_count: 0,
            frames_processed: 0,
        }
    }

    pub fn update(&mut self, cfg: &VoiceIsolationConfig) {
        let was_active = self.is_active();
        self.enabled = cfg.enabled;
        self.amount = cfg.amount.clamp(0.0, 1.0);
        if !was_active && self.is_active() {
            self.reset();
        }
    }

    pub fn reset(&mut self) {
        self.in_ring_l.fill(0.0);
        self.in_ring_r.fill(0.0);
        self.in_fill = 0;
        self.ola_tail_l.fill(0.0);
        self.ola_tail_r.fill(0.0);
        self.out_fifo_l.fill(0.0);
        self.out_fifo_r.fill(0.0);
        self.out_read = 0;
        self.out_avail = 0;
        self.smooth_psd.fill(0.0);
        self.noise_psd.fill(0.0);
        self.prev_gain.fill(1.0);
        self.prev_gamma.fill(1.0);
        for row in self.sub_min.iter_mut() {
            row.fill(f64::INFINITY);
        }
        self.sub_idx = 0;
        self.sub_hop_count = 0;
        self.frames_processed = 0;
    }

    pub fn is_active(&self) -> bool {
        self.enabled && self.amount > 1e-4
    }

    /// Processing latency in samples when active (`HOP_SIZE = 256`, 5.33 ms at 48 kHz).
    pub fn latency_samples(&self) -> usize {
        if self.is_active() { HOP_SIZE } else { 0 }
    }

    pub fn process_block(&mut self, interleaved: &mut [f64]) {
        if !self.is_active() {
            return;
        }
        let frames = interleaved.len() / 2;
        if frames == 0 {
            return;
        }
        // Prime initial output FIFO with HOP_SIZE zeros on the first block so every input sample
        // yields a valid output sample with fixed HOP_SIZE latency.
        if self.frames_processed == 0 && self.out_avail == 0 {
            self.out_fifo_l[..HOP_SIZE].fill(0.0);
            self.out_fifo_r[..HOP_SIZE].fill(0.0);
            self.out_read = 0;
            self.out_avail = HOP_SIZE;
        }

        for f in 0..frames {
            self.in_ring_l[HOP_SIZE + self.in_fill] = interleaved[f * 2];
            self.in_ring_r[HOP_SIZE + self.in_fill] = interleaved[f * 2 + 1];
            self.in_fill += 1;

            if self.in_fill == HOP_SIZE {
                self.process_hop();
                // Shift second half of input buffer to first half for 50% overlap.
                self.in_ring_l.copy_within(HOP_SIZE..FFT_SIZE, 0);
                self.in_ring_r.copy_within(HOP_SIZE..FFT_SIZE, 0);
                self.in_fill = 0;
            }

            if self.out_avail > 0 {
                interleaved[f * 2] = self.out_fifo_l[self.out_read];
                interleaved[f * 2 + 1] = self.out_fifo_r[self.out_read];
                self.out_read = (self.out_read + 1) % FFT_SIZE;
                self.out_avail -= 1;
            } else {
                interleaved[f * 2] = 0.0;
                interleaved[f * 2 + 1] = 0.0;
            }
        }
    }

    fn process_hop(&mut self) {
        // 1. Apply analysis window and pack stereo into Z[n] = L[n] + j * R[n].
        for n in 0..FFT_SIZE {
            let w = self.window[n];
            self.fft_re[n] = self.in_ring_l[n] * w;
            self.fft_im[n] = self.in_ring_r[n] * w;
        }
        self.fft.forward(&mut self.fft_re, &mut self.fft_im);

        // 2. Rotate minimum-statistics sub-window every SUB_WINDOW_HOPS hops.
        self.sub_hop_count += 1;
        if self.sub_hop_count >= SUB_WINDOW_HOPS {
            self.sub_hop_count = 0;
            self.sub_idx = (self.sub_idx + 1) % SUB_WINDOWS;
            self.sub_min[self.sub_idx].fill(f64::INFINITY);
        }

        let amount = self.amount;
        // Minimum gain floor scales from 0 dB (amount=0) down to -30 dB (amount=1).
        let g_min = 10f64.powf((-30.0 * amount) / 20.0);
        // Mild over-subtraction factor scales from 1.0 up to 1.65 at full isolation.
        let over_sub = 1.0 + 0.65 * amount;
        let first_frame = self.frames_processed == 0;

        // 3. Estimate noise PSD and Ephraim-Malah MMSE-LSA gain per frequency bin.
        for k in 0..NUM_BINS {
            let power = if k == 0 || k == FFT_SIZE / 2 {
                let re = self.fft_re[k];
                let im = self.fft_im[k];
                0.5 * (re * re + im * im)
            } else {
                let m = FFT_SIZE - k;
                let p_k = self.fft_re[k] * self.fft_re[k] + self.fft_im[k] * self.fft_im[k];
                let p_m = self.fft_re[m] * self.fft_re[m] + self.fft_im[m] * self.fft_im[m];
                0.25 * (p_k + p_m)
            };

            let s = if first_frame {
                power
            } else {
                SMOOTH_SPEC_ALPHA * self.smooth_psd[k] + (1.0 - SMOOTH_SPEC_ALPHA) * power
            };
            self.smooth_psd[k] = s;

            let cur_sub = &mut self.sub_min[self.sub_idx][k];
            if s < *cur_sub {
                *cur_sub = s;
            }
            let mut min_psd = f64::INFINITY;
            for w in 0..SUB_WINDOWS {
                let v = self.sub_min[w][k];
                if v < min_psd {
                    min_psd = v;
                }
            }
            let min_est = if min_psd.is_finite() {
                min_psd * MIN_STAT_BIAS
            } else {
                s
            };

            // Initialize noise floor rapidly on first frames, then track with speech-presence gating.
            let prev_noise = if first_frame {
                s.max(PSD_FLOOR)
            } else {
                self.noise_psd[k].max(PSD_FLOOR)
            };
            let instant_snr = s / prev_noise;
            // Speech-presence probability (higher when instant SNR exceeds voice-weighted threshold).
            let snr_ratio = instant_snr / (2.2 / self.voice_weight[k].max(0.25));
            let p_speech = (snr_ratio / (1.0 + snr_ratio)).clamp(0.0, 1.0);
            let alpha_n = 0.85 + 0.145 * p_speech;
            let tracked = if min_est < prev_noise {
                // Fast downward adaptation when actual noise drops.
                0.70 * prev_noise + 0.30 * min_est
            } else {
                alpha_n * prev_noise + (1.0 - alpha_n) * min_est
            };
            let noise = tracked.max(PSD_FLOOR);
            self.noise_psd[k] = noise;

            // Ephraim-Malah decision-directed a priori SNR & MMSE-LSA gain.
            let effective_noise = noise * over_sub / self.voice_weight[k].max(0.25);
            let gamma = (power / effective_noise.max(PSD_FLOOR)).clamp(0.0, 1_000.0);
            let dd_prev = self.prev_gain[k] * self.prev_gain[k] * self.prev_gamma[k];
            let xi = (ALPHA_DD * dd_prev + (1.0 - ALPHA_DD) * (gamma - 1.0).max(0.0)).max(1e-5);
            let nu = (xi / (1.0 + xi)) * gamma;
            let g_lsa = ((xi / (1.0 + xi)) * (0.5 * exp_int_e1(nu)).exp()).clamp(g_min, 1.0);

            // Soft speech-presence weighting prevents isolated low-SNR noise spikes ("musical noise").
            let g_sp = g_lsa * p_speech + g_min * (1.0 - p_speech);
            // Apply voice rumble suppression below 85 Hz scaled by amount.
            let rumble = 1.0 - amount * (1.0 - self.rumble_mask[k]);
            let blended = (1.0 - amount) + amount * g_sp;
            let final_g = (blended * rumble).clamp(g_min, 1.0);

            self.gain_buf[k] = final_g;
            self.prev_gamma[k] = gamma;
        }

        // 4. Light 3-tap spectral smoothing on low-gain bins to suppress residual musical noise.
        self.smooth_gain_buf[0] = self.gain_buf[0];
        self.smooth_gain_buf[NUM_BINS - 1] = self.gain_buf[NUM_BINS - 1];
        for k in 1..(NUM_BINS - 1) {
            let c = self.gain_buf[k];
            let avg = 0.18 * self.gain_buf[k - 1] + 0.64 * c + 0.18 * self.gain_buf[k + 1];
            // Keep sharp speech harmonics intact when c is high; smooth mostly in noise valleys.
            let mix = (1.0 - c).clamp(0.0, 1.0);
            let g = c * (1.0 - mix) + avg * mix;
            self.smooth_gain_buf[k] = g;
            self.prev_gain[k] = g;
        }
        self.prev_gain[0] = self.smooth_gain_buf[0];
        self.prev_gain[NUM_BINS - 1] = self.smooth_gain_buf[NUM_BINS - 1];

        // 5. Apply symmetric real gain mask to packed stereo spectrum Z[k].
        let g0 = self.smooth_gain_buf[0];
        self.fft_re[0] *= g0;
        self.fft_im[0] *= g0;
        let g_nyq = self.smooth_gain_buf[FFT_SIZE / 2];
        self.fft_re[FFT_SIZE / 2] *= g_nyq;
        self.fft_im[FFT_SIZE / 2] *= g_nyq;
        for k in 1..(FFT_SIZE / 2) {
            let g = self.smooth_gain_buf[k];
            let m = FFT_SIZE - k;
            self.fft_re[k] *= g;
            self.fft_im[k] *= g;
            self.fft_re[m] *= g;
            self.fft_im[m] *= g;
        }

        // 6. Inverse FFT, synthesis window, and overlap-add into output FIFO.
        self.fft.inverse(&mut self.fft_re, &mut self.fft_im);
        for n in 0..HOP_SIZE {
            let w0 = self.window[n];
            let out_l = self.ola_tail_l[n] + self.fft_re[n] * w0;
            let out_r = self.ola_tail_r[n] + self.fft_im[n] * w0;

            let write_idx = (self.out_read + self.out_avail) % FFT_SIZE;
            if self.out_avail < FFT_SIZE {
                self.out_fifo_l[write_idx] = out_l;
                self.out_fifo_r[write_idx] = out_r;
                self.out_avail += 1;
            }

            let w1 = self.window[HOP_SIZE + n];
            self.ola_tail_l[n] = self.fft_re[HOP_SIZE + n] * w1;
            self.ola_tail_r[n] = self.fft_im[HOP_SIZE + n] * w1;
        }

        self.frames_processed += 1;
    }
}
