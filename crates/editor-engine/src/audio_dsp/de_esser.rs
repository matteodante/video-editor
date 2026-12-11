//! Split-band high-frequency sibilance de-esser.
//!
//! Extracts the sibilance band via a constant-0dB-peak RBJ bandpass biquad (unity magnitude and
//! zero phase shift at `frequency_hz`), detects stereo-linked sibilance energy, and dynamically
//! attenuates only the extracted sibilance band (`y = x - bp(x) * (1 - g)`), leaving speech
//! fundamentals completely untouched. Zero heap allocations during [`DeEsserProcessor::process_block`].

use editor_core::audio_dsp::DeEsserConfig;
use std::f64::consts::PI;

const MIN_LEVEL: f64 = 1e-12;

#[derive(Clone, Copy, Debug)]
struct BandpassBiquad {
    b0: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z: [[f64; 2]; 2],
}

impl BandpassBiquad {
    fn design(freq_hz: f64, q: f64, sample_rate: f64) -> Self {
        let sr = sample_rate.max(1.0);
        let fc = freq_hz.clamp(2_000.0, (sr * 0.45).min(14_000.0));
        let w0 = 2.0 * PI * fc / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q.clamp(0.5, 10.0));
        let inv_a0 = 1.0 / (1.0 + alpha);
        Self {
            b0: alpha * inv_a0,
            b2: -alpha * inv_a0,
            a1: (-2.0 * cos_w0) * inv_a0,
            a2: (1.0 - alpha) * inv_a0,
            z: [[0.0; 2]; 2],
        }
    }

    fn set_coeffs(&mut self, other: Self) {
        self.b0 = other.b0;
        self.b2 = other.b2;
        self.a1 = other.a1;
        self.a2 = other.a2;
    }

    fn reset(&mut self) {
        self.z = [[0.0; 2]; 2];
    }

    #[inline]
    fn process_sample(&mut self, ch: usize, x: f64) -> f64 {
        let z = &mut self.z[ch];
        let y = self.b0 * x + z[0];
        z[0] = -self.a1 * y + z[1];
        z[1] = self.b2 * x - self.a2 * y;
        y
    }
}

pub struct DeEsserProcessor {
    sample_rate: f64,
    enabled: bool,
    threshold_db: f64,
    max_reduction_db: f64,
    attack_coeff: f64,
    release_coeff: f64,
    bandpass: BandpassBiquad,
    env_gr_db: f64,
    last_gr_db: f64,
}

impl DeEsserProcessor {
    pub fn new(sample_rate: f64) -> Self {
        let sr = sample_rate.max(1.0);
        let mut p = Self {
            sample_rate: sr,
            enabled: false,
            threshold_db: -24.0,
            max_reduction_db: 12.0,
            attack_coeff: 0.0,
            release_coeff: 0.0,
            bandpass: BandpassBiquad::design(6_500.0, 2.0, sr),
            env_gr_db: 0.0,
            last_gr_db: 0.0,
        };
        p.update(&DeEsserConfig::default());
        p
    }

    pub fn update(&mut self, cfg: &DeEsserConfig) {
        self.enabled = cfg.enabled;
        self.threshold_db = cfg.threshold_db.clamp(-60.0, 0.0);
        self.max_reduction_db = cfg.max_reduction_db.clamp(0.0, 24.0);
        let tau_a = (cfg.attack_ms.clamp(0.1, 50.0) * 0.001) * self.sample_rate;
        let tau_r = (cfg.release_ms.clamp(5.0, 500.0) * 0.001) * self.sample_rate;
        self.attack_coeff = (-1.0 / tau_a).exp();
        self.release_coeff = (-1.0 / tau_r).exp();
        self.bandpass.set_coeffs(BandpassBiquad::design(
            cfg.frequency_hz,
            cfg.q,
            self.sample_rate,
        ));
        if !self.enabled {
            self.last_gr_db = 0.0;
        }
    }

    pub fn reset(&mut self) {
        self.bandpass.reset();
        self.env_gr_db = 0.0;
        self.last_gr_db = 0.0;
    }

    pub fn is_active(&self) -> bool {
        self.enabled && self.max_reduction_db > 1e-4
    }

    pub fn gain_reduction_db(&self) -> f64 {
        self.last_gr_db
    }

    pub fn process_block(&mut self, interleaved: &mut [f64]) {
        if !self.is_active() {
            self.last_gr_db = 0.0;
            return;
        }
        let frames = interleaved.len() / 2;
        let mut max_gr = 0.0_f64;

        for f in 0..frames {
            let l = interleaved[f * 2];
            let r = interleaved[f * 2 + 1];
            let bp_l = self.bandpass.process_sample(0, l);
            let bp_r = self.bandpass.process_sample(1, r);

            let det = bp_l.abs().max(bp_r.abs());
            let det_db = 20.0 * det.max(MIN_LEVEL).log10();
            let over = (det_db - self.threshold_db).max(0.0);
            // 4:1 sibilance suppression above threshold, capped at max_reduction_db.
            let target_gr = (over * 0.75).min(self.max_reduction_db);
            let c = if target_gr > self.env_gr_db {
                self.attack_coeff
            } else {
                self.release_coeff
            };
            self.env_gr_db = c * self.env_gr_db + (1.0 - c) * target_gr;
            max_gr = max_gr.max(self.env_gr_db);

            let band_gain = 10f64.powf(-self.env_gr_db / 20.0);
            let sub = 1.0 - band_gain;
            interleaved[f * 2] = l - bp_l * sub;
            interleaved[f * 2 + 1] = r - bp_r * sub;
        }
        self.last_gr_db = max_gr;
    }
}
