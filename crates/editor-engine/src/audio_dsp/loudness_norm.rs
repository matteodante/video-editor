//! Integrated LUFS loudness normalizer with 4x oversampled true-peak ceiling guard.
//!
//! Uses [`editor_core::loudness::LoudnessMeter`] (ITU-R BS.1770-5 Annexes 1 & 2) for both
//! offline measurement ([`measure_loudness`]) and live adaptive loudness compensation, backed
//! by [`LimiterProcessor`] as the true-peak guard. Zero heap allocations during
//! [`LoudnessNormalizerProcessor::process_block`].

use super::limiter::LimiterProcessor;
use editor_core::audio_dsp::LoudnessNormalizerConfig;
use editor_core::loudness::LoudnessMeter;

const LIVE_METER_CHUNK: usize = 2048;

/// Offline/clip-level ITU-R BS.1770-5 loudness measurement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoudnessMeasurement {
    pub integrated_lufs: f64,
    pub short_term_max_lufs: f64,
    pub true_peak_dbtp: f64,
}

/// Measure integrated LUFS, max short-term LUFS, and 4x oversampled true peak (dBTP) of
/// 48 kHz interleaved stereo audio using BS.1770-5 Annexes 1 & 2.
pub fn measure_loudness(samples_interleaved: &[f32]) -> LoudnessMeasurement {
    let mut meter = LoudnessMeter::stereo(true);
    meter.push_interleaved(samples_interleaved);
    LoudnessMeasurement {
        integrated_lufs: meter.integrated(),
        short_term_max_lufs: meter.short_term_max(),
        true_peak_dbtp: meter.true_peak_db(),
    }
}

pub struct LoudnessNormalizerProcessor {
    sample_rate: f64,
    enabled: bool,
    target_lufs: f64,
    static_comp_db: Option<f64>,
    current_gain: f64,
    target_gain: f64,
    slew_coeff: f64,
    initialized: bool,
    meter: LoudnessMeter,
    meter_scratch: Vec<f32>,
    true_peak_guard: LimiterProcessor,
}

impl LoudnessNormalizerProcessor {
    pub fn new(sample_rate: f64) -> Self {
        let sr = sample_rate.max(1.0);
        let mut p = Self {
            sample_rate: sr,
            enabled: false,
            target_lufs: -14.0,
            static_comp_db: None,
            current_gain: 1.0,
            target_gain: 1.0,
            slew_coeff: (-1.0 / (0.020 * sr)).exp(),
            initialized: false,
            meter: LoudnessMeter::stereo(false),
            meter_scratch: vec![0.0_f32; LIVE_METER_CHUNK * 2],
            true_peak_guard: LimiterProcessor::new(sr),
        };
        p.update(&LoudnessNormalizerConfig::default());
        p
    }

    pub fn update(&mut self, cfg: &LoudnessNormalizerConfig) {
        self.enabled = cfg.enabled;
        self.target_lufs = cfg.target_lufs.clamp(-36.0, -5.0);
        self.static_comp_db = cfg.static_compensation_db();
        self.true_peak_guard
            .set_guard(cfg.enabled, cfg.true_peak_limit_dbtp, 60.0);

        if let Some(comp_db) = self.static_comp_db {
            self.target_gain = 10f64.powf(comp_db / 20.0);
            self.slew_coeff = (-1.0 / (0.010 * self.sample_rate)).exp();
            if !self.initialized {
                self.current_gain = self.target_gain;
                self.initialized = true;
            }
        } else {
            self.slew_coeff = (-1.0 / (0.350 * self.sample_rate)).exp();
            if !self.initialized {
                self.current_gain = 1.0;
                self.target_gain = 1.0;
                self.initialized = true;
            }
        }
    }

    pub fn reset(&mut self) {
        self.meter.reset();
        self.true_peak_guard.reset();
        if let Some(comp_db) = self.static_comp_db {
            self.target_gain = 10f64.powf(comp_db / 20.0);
            self.current_gain = self.target_gain;
        } else {
            self.target_gain = 1.0;
            self.current_gain = 1.0;
        }
    }

    pub fn is_active(&self) -> bool {
        self.enabled
    }

    /// True-peak ceiling guard lookahead latency in samples when active (`240` at 48 kHz).
    pub fn latency_samples(&self) -> usize {
        if self.enabled {
            self.true_peak_guard.latency_samples()
        } else {
            0
        }
    }

    pub fn applied_gain_db(&self) -> f64 {
        20.0 * self.current_gain.max(1e-12).log10()
    }

    pub fn process_block(&mut self, interleaved: &mut [f64]) {
        if !self.enabled {
            return;
        }
        let frames = interleaved.len() / 2;
        if frames == 0 {
            return;
        }

        if self.static_comp_db.is_none() {
            // Feed the pre-allocated BS.1770-5 meter in chunks without allocating.
            let mut offset = 0;
            while offset < frames {
                let n = (frames - offset).min(LIVE_METER_CHUNK);
                for i in 0..(n * 2) {
                    self.meter_scratch[i] = interleaved[offset * 2 + i] as f32;
                }
                self.meter.push_interleaved(&self.meter_scratch[..n * 2]);
                offset += n;
            }
            let measured = self.meter.integrated();
            if measured.is_finite() && measured > -69.5 {
                let comp_db = (self.target_lufs - measured).clamp(-18.0, 18.0);
                self.target_gain = 10f64.powf(comp_db / 20.0);
            }
        }

        let c = self.slew_coeff;
        let tgt = self.target_gain;
        for f in 0..frames {
            self.current_gain = c * self.current_gain + (1.0 - c) * tgt;
            interleaved[f * 2] *= self.current_gain;
            interleaved[f * 2 + 1] *= self.current_gain;
        }

        self.true_peak_guard.process_block(interleaved);
    }
}
