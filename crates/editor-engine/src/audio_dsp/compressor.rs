//! Real-time stereo-linked dynamics compressor with soft knee, external sidechain support,
//! and live gain-reduction metering.
//!
//! Zero heap allocations during [`CompressorProcessor::process_block`].

use editor_core::audio_dsp::CompressorConfig;

const MIN_LEVEL: f64 = 1e-12;

/// Static gain-reduction transfer curve in dB (returns `>= 0.0` dB of attenuation).
#[inline]
pub fn static_gain_reduction_db(input_db: f64, threshold_db: f64, ratio: f64, knee_db: f64) -> f64 {
    let r = ratio.max(1.0);
    if r <= 1.0 + 1e-9 {
        return 0.0;
    }
    let slope = 1.0 - 1.0 / r;
    let w = knee_db.max(0.0);
    if w <= 1e-6 {
        if input_db > threshold_db {
            (input_db - threshold_db) * slope
        } else {
            0.0
        }
    } else {
        let half = w * 0.5;
        let diff = input_db - threshold_db;
        if diff <= -half {
            0.0
        } else if diff >= half {
            diff * slope
        } else {
            let x = diff + half;
            (x * x) / (2.0 * w) * slope
        }
    }
}

pub struct CompressorProcessor {
    sample_rate: f64,
    enabled: bool,
    threshold_db: f64,
    ratio: f64,
    knee_db: f64,
    makeup_lin: f64,
    attack_coeff: f64,
    release_coeff: f64,
    env_gr_db: f64,
    last_gr_db: f64,
}

impl CompressorProcessor {
    pub fn new(sample_rate: f64) -> Self {
        let mut p = Self {
            sample_rate: sample_rate.max(1.0),
            enabled: false,
            threshold_db: -18.0,
            ratio: 4.0,
            knee_db: 3.0,
            makeup_lin: 1.0,
            attack_coeff: 0.0,
            release_coeff: 0.0,
            env_gr_db: 0.0,
            last_gr_db: 0.0,
        };
        p.update(&CompressorConfig::default());
        p
    }

    pub fn update(&mut self, cfg: &CompressorConfig) {
        self.enabled = cfg.enabled;
        self.threshold_db = cfg.threshold_db.clamp(-60.0, 0.0);
        self.ratio = cfg.ratio.clamp(1.0, 20.0);
        self.knee_db = cfg.knee_db.clamp(0.0, 24.0);
        self.makeup_lin = 10f64.powf(cfg.makeup_gain_db.clamp(-12.0, 24.0) / 20.0);
        let tau_a = (cfg.attack_ms.clamp(0.1, 200.0) * 0.001) * self.sample_rate;
        let tau_r = (cfg.release_ms.clamp(10.0, 2_000.0) * 0.001) * self.sample_rate;
        self.attack_coeff = (-1.0 / tau_a).exp();
        self.release_coeff = (-1.0 / tau_r).exp();
        if !self.enabled {
            self.last_gr_db = 0.0;
        }
    }

    pub fn reset(&mut self) {
        self.env_gr_db = 0.0;
        self.last_gr_db = 0.0;
    }

    pub fn is_active(&self) -> bool {
        self.enabled
    }

    /// Peak gain reduction observed in the most recently processed block (dB, `>= 0.0`).
    pub fn gain_reduction_db(&self) -> f64 {
        self.last_gr_db
    }

    pub fn process_block(&mut self, interleaved: &mut [f64], sidechain: Option<&[f64]>) {
        if !self.enabled {
            self.last_gr_db = 0.0;
            return;
        }
        let frames = interleaved.len() / 2;
        let sc = sidechain.filter(|s| s.len() >= frames * 2);
        let mut max_gr = 0.0_f64;

        for f in 0..frames {
            let (kl, kr) = match sc {
                Some(key) => (key[f * 2], key[f * 2 + 1]),
                None => (interleaved[f * 2], interleaved[f * 2 + 1]),
            };
            let peak = kl.abs().max(kr.abs());
            let key_db = 20.0 * peak.max(MIN_LEVEL).log10();
            let target_gr =
                static_gain_reduction_db(key_db, self.threshold_db, self.ratio, self.knee_db);
            let coeff = if target_gr > self.env_gr_db {
                self.attack_coeff
            } else {
                self.release_coeff
            };
            self.env_gr_db = coeff * self.env_gr_db + (1.0 - coeff) * target_gr;
            max_gr = max_gr.max(self.env_gr_db);

            let gain = 10f64.powf(-self.env_gr_db / 20.0) * self.makeup_lin;
            interleaved[f * 2] *= gain;
            interleaved[f * 2 + 1] *= gain;
        }
        self.last_gr_db = max_gr;
    }
}
