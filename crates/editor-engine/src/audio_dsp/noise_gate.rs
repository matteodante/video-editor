//! Real-time stereo-linked noise gate with hysteresis, hold time, and smooth attack/release.
//!
//! Zero heap allocations during [`NoiseGateProcessor::process_block`].

use editor_core::audio_dsp::NoiseGateConfig;

pub struct NoiseGateProcessor {
    sample_rate: f64,
    enabled: bool,
    open_thresh_lin: f64,
    close_thresh_lin: f64,
    range_gain_lin: f64,
    attack_coeff: f64,
    release_coeff: f64,
    hold_samples: usize,
    detector_rise_coeff: f64,
    detector_fall_coeff: f64,
    detector_env: f64,
    gate_open: bool,
    hold_remaining: usize,
    gain: f64,
}

impl NoiseGateProcessor {
    pub fn new(sample_rate: f64) -> Self {
        let sr = sample_rate.max(1.0);
        let mut p = Self {
            sample_rate: sr,
            enabled: false,
            open_thresh_lin: 0.01,
            close_thresh_lin: 0.006,
            range_gain_lin: 0.01,
            attack_coeff: 0.0,
            release_coeff: 0.0,
            hold_samples: 0,
            detector_rise_coeff: (-1.0 / (0.0005 * sr)).exp(),
            detector_fall_coeff: (-1.0 / (0.008 * sr)).exp(),
            detector_env: 0.0,
            gate_open: false,
            hold_remaining: 0,
            gain: 1.0,
        };
        p.update(&NoiseGateConfig::default());
        p
    }

    pub fn update(&mut self, cfg: &NoiseGateConfig) {
        self.enabled = cfg.enabled;
        let thresh = cfg.threshold_db.clamp(-80.0, 0.0);
        let hyst = cfg.hysteresis_db.clamp(0.0, 24.0);
        self.open_thresh_lin = 10f64.powf(thresh / 20.0);
        self.close_thresh_lin = 10f64.powf((thresh - hyst) / 20.0);
        self.range_gain_lin = 10f64.powf(cfg.range_db.clamp(-80.0, 0.0) / 20.0);
        let tau_a = (cfg.attack_ms.clamp(0.1, 100.0) * 0.001) * self.sample_rate;
        let tau_r = (cfg.release_ms.clamp(5.0, 2_000.0) * 0.001) * self.sample_rate;
        self.attack_coeff = (-1.0 / tau_a).exp();
        self.release_coeff = (-1.0 / tau_r).exp();
        self.hold_samples =
            ((cfg.hold_ms.clamp(0.0, 1_000.0) * 0.001) * self.sample_rate).round() as usize;
    }

    pub fn reset(&mut self) {
        self.detector_env = 0.0;
        self.gate_open = false;
        self.hold_remaining = 0;
        self.gain = self.range_gain_lin;
    }

    pub fn is_active(&self) -> bool {
        self.enabled
    }

    pub fn is_open(&self) -> bool {
        self.gate_open
    }

    pub fn process_block(&mut self, interleaved: &mut [f64]) {
        if !self.enabled {
            return;
        }
        let frames = interleaved.len() / 2;
        for f in 0..frames {
            let l = interleaved[f * 2];
            let r = interleaved[f * 2 + 1];
            let peak = l.abs().max(r.abs());
            let det_c = if peak > self.detector_env {
                self.detector_rise_coeff
            } else {
                self.detector_fall_coeff
            };
            self.detector_env = det_c * self.detector_env + (1.0 - det_c) * peak;

            if self.detector_env >= self.open_thresh_lin {
                self.gate_open = true;
                self.hold_remaining = self.hold_samples;
            } else if self.gate_open && self.detector_env < self.close_thresh_lin {
                if self.hold_remaining > 0 {
                    self.hold_remaining -= 1;
                } else {
                    self.gate_open = false;
                }
            }

            let target = if self.gate_open {
                1.0
            } else {
                self.range_gain_lin
            };
            let c = if target > self.gain {
                self.attack_coeff
            } else {
                self.release_coeff
            };
            self.gain = c * self.gain + (1.0 - c) * target;
            interleaved[f * 2] = l * self.gain;
            interleaved[f * 2 + 1] = r * self.gain;
        }
    }
}
