//! Multi-band TDF-II biquad parametric EQ with click-free parameter smoothing.
//!
//! Zero heap allocations during [`ParametricEqProcessor::process_block`].

use editor_core::audio_dsp::{
    EqBandType, MAX_PARAMETRIC_EQ_BANDS, ParametricEqBandConfig, ParametricEqConfig,
};
use std::f64::consts::{PI, SQRT_2};

const SMOOTH_SECONDS: f64 = 0.005;

fn safe_sample_rate(sample_rate: f64) -> f64 {
    if sample_rate.is_finite() {
        sample_rate.max(100.0)
    } else {
        48_000.0
    }
}

fn clamp_finite(value: f64, lo: f64, hi: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(lo, hi)
    } else {
        fallback.clamp(lo, hi)
    }
}

#[derive(Clone, Copy, Debug)]
struct Coeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Coeffs {
    const IDENTITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    fn from_raw(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        let inv = if a0.is_finite() && a0.abs() > 1e-12 {
            1.0 / a0
        } else {
            1.0
        };
        Self {
            b0: b0 * inv,
            b1: b1 * inv,
            b2: b2 * inv,
            a1: a1 * inv,
            a2: a2 * inv,
        }
    }

    fn design(band: &ParametricEqBandConfig, sample_rate: f64) -> Self {
        if !band.is_non_flat() {
            return Self::IDENTITY;
        }
        let sr = safe_sample_rate(sample_rate);
        let fc = clamp_finite(band.freq_hz, 10.0, sr * 0.48, 1_000.0);
        let w0 = 2.0 * PI * fc / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let q = clamp_finite(band.q, 0.1, 20.0, 1.0);
        let alpha = sin_w0 / (2.0 * q);
        let a = 10f64.powf(clamp_finite(band.gain_db, -24.0, 24.0, 0.0) / 40.0);

        match band.kind {
            EqBandType::Peaking => Self::from_raw(
                1.0 + alpha * a,
                -2.0 * cos_w0,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cos_w0,
                1.0 - alpha / a,
            ),
            EqBandType::LowShelf => {
                let two_sqrt_a_alpha = 2.0 * a.sqrt() * (sin_w0 / SQRT_2);
                Self::from_raw(
                    a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0),
                    a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0),
                    (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            }
            EqBandType::HighShelf => {
                let two_sqrt_a_alpha = 2.0 * a.sqrt() * (sin_w0 / SQRT_2);
                Self::from_raw(
                    a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0),
                    a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos_w0),
                    (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            }
            EqBandType::HighPass => Self::from_raw(
                (1.0 + cos_w0) * 0.5,
                -(1.0 + cos_w0),
                (1.0 + cos_w0) * 0.5,
                1.0 + alpha,
                -2.0 * cos_w0,
                1.0 - alpha,
            ),
            EqBandType::LowPass => Self::from_raw(
                (1.0 - cos_w0) * 0.5,
                1.0 - cos_w0,
                (1.0 - cos_w0) * 0.5,
                1.0 + alpha,
                -2.0 * cos_w0,
                1.0 - alpha,
            ),
            // Constant peak gain (0 dB) at the centre frequency.
            EqBandType::BandPass => {
                Self::from_raw(alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos_w0, 1.0 - alpha)
            }
            EqBandType::Notch => Self::from_raw(
                1.0,
                -2.0 * cos_w0,
                1.0,
                1.0 + alpha,
                -2.0 * cos_w0,
                1.0 - alpha,
            ),
        }
    }

    fn step_toward(&mut self, delta: Self) {
        self.b0 += delta.b0;
        self.b1 += delta.b1;
        self.b2 += delta.b2;
        self.a1 += delta.a1;
        self.a2 += delta.a2;
    }

    fn delta(from: Self, to: Self, inv_steps: f64) -> Self {
        Self {
            b0: (to.b0 - from.b0) * inv_steps,
            b1: (to.b1 - from.b1) * inv_steps,
            b2: (to.b2 - from.b2) * inv_steps,
            a1: (to.a1 - from.a1) * inv_steps,
            a2: (to.a2 - from.a2) * inv_steps,
        }
    }

    fn is_identity(&self) -> bool {
        (self.b0 - 1.0).abs() < 1e-9
            && self.b1.abs() < 1e-9
            && self.b2.abs() < 1e-9
            && self.a1.abs() < 1e-9
            && self.a2.abs() < 1e-9
    }
}

#[derive(Clone, Copy, Debug)]
struct BandState {
    cur: Coeffs,
    target: Coeffs,
    delta: Coeffs,
    z: [[f64; 2]; 2],
    active: bool,
}

impl BandState {
    const fn identity() -> Self {
        Self {
            cur: Coeffs::IDENTITY,
            target: Coeffs::IDENTITY,
            delta: Coeffs {
                b0: 0.0,
                b1: 0.0,
                b2: 0.0,
                a1: 0.0,
                a2: 0.0,
            },
            z: [[0.0; 2]; 2],
            active: false,
        }
    }

    #[inline]
    fn process_sample(&mut self, ch: usize, x: f64) -> f64 {
        let z = &mut self.z[ch];
        let y = self.cur.b0 * x + z[0];
        z[0] = self.cur.b1 * x - self.cur.a1 * y + z[1];
        z[1] = self.cur.b2 * x - self.cur.a2 * y;
        y
    }
}

pub struct ParametricEqProcessor {
    sample_rate: f64,
    smooth_samples: usize,
    enabled: bool,
    initialized: bool,
    bands: [BandState; MAX_PARAMETRIC_EQ_BANDS],
    band_count: usize,
    output_gain: f64,
    target_output_gain: f64,
    output_gain_delta: f64,
    ramp_remaining: usize,
}

impl ParametricEqProcessor {
    pub fn new(sample_rate: f64) -> Self {
        let sr = safe_sample_rate(sample_rate);
        Self {
            sample_rate: sr,
            smooth_samples: ((SMOOTH_SECONDS * sr).round() as usize).max(1),
            enabled: false,
            initialized: false,
            bands: [BandState::identity(); MAX_PARAMETRIC_EQ_BANDS],
            band_count: 0,
            output_gain: 1.0,
            target_output_gain: 1.0,
            output_gain_delta: 0.0,
            ramp_remaining: 0,
        }
    }

    pub fn update(&mut self, cfg: &ParametricEqConfig) {
        self.enabled = cfg.enabled;
        let count = cfg.bands.len().min(MAX_PARAMETRIC_EQ_BANDS);
        self.band_count = count;

        let target_gain = if cfg.enabled {
            10f64.powf(clamp_finite(cfg.output_gain_db, -24.0, 24.0, 0.0) / 20.0)
        } else {
            1.0
        };

        let snap = !self.initialized;
        let inv_steps = 1.0 / self.smooth_samples as f64;
        for (i, slot) in self.bands.iter_mut().enumerate() {
            let target = if cfg.enabled && i < count {
                Coeffs::design(&cfg.bands[i], self.sample_rate)
            } else {
                Coeffs::IDENTITY
            };
            slot.target = target;
            if snap {
                slot.cur = target;
                slot.delta = Coeffs::delta(target, target, inv_steps);
                slot.active = !target.is_identity();
            } else {
                slot.delta = Coeffs::delta(slot.cur, target, inv_steps);
                slot.active = !slot.cur.is_identity() || !target.is_identity();
            }
        }
        self.target_output_gain = target_gain;
        if snap {
            self.output_gain = target_gain;
            self.output_gain_delta = 0.0;
            self.ramp_remaining = 0;
            self.initialized = true;
        } else {
            self.output_gain_delta = (target_gain - self.output_gain) * inv_steps;
            self.ramp_remaining = self.smooth_samples;
        }
    }

    pub fn reset(&mut self) {
        for b in &mut self.bands {
            b.z = [[0.0; 2]; 2];
            b.cur = b.target;
            b.active = !b.target.is_identity();
        }
        self.output_gain = self.target_output_gain;
        self.ramp_remaining = 0;
    }

    pub fn is_active(&self) -> bool {
        self.enabled
            || self.ramp_remaining > 0
            || (self.output_gain - 1.0).abs() > 1e-6
            || self.bands.iter().any(|b| b.active)
    }

    pub fn process_block(&mut self, interleaved: &mut [f64]) {
        if !self.is_active() {
            return;
        }
        let frames = interleaved.len() / 2;
        for f in 0..frames {
            if self.ramp_remaining > 0 {
                self.ramp_remaining -= 1;
                if self.ramp_remaining == 0 {
                    for b in &mut self.bands {
                        b.cur = b.target;
                        b.active = !b.target.is_identity();
                    }
                    self.output_gain = self.target_output_gain;
                } else {
                    for b in &mut self.bands {
                        if b.active {
                            b.cur.step_toward(b.delta);
                        }
                    }
                    self.output_gain += self.output_gain_delta;
                }
            }
            let mut l = interleaved[f * 2];
            let mut r = interleaved[f * 2 + 1];
            for b in &mut self.bands {
                if b.active {
                    l = b.process_sample(0, l);
                    r = b.process_sample(1, r);
                }
            }
            interleaved[f * 2] = l * self.output_gain;
            interleaved[f * 2 + 1] = r * self.output_gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parametric_eq_handles_low_sample_rate_and_nan_inputs_without_panicking_or_nan() {
        let kinds = [
            EqBandType::LowShelf,
            EqBandType::Peaking,
            EqBandType::HighShelf,
            EqBandType::HighPass,
            EqBandType::LowPass,
            EqBandType::BandPass,
            EqBandType::Notch,
        ];
        for sr in [10.0, 0.0, -48_000.0, f64::NAN, f64::INFINITY] {
            let mut eq = ParametricEqProcessor::new(sr);
            let cfg = ParametricEqConfig {
                enabled: true,
                output_gain_db: f64::NAN,
                bands: kinds
                    .iter()
                    .map(|&kind| ParametricEqBandConfig {
                        enabled: true,
                        kind,
                        freq_hz: f64::NAN,
                        gain_db: if matches!(
                            kind,
                            EqBandType::LowShelf | EqBandType::Peaking | EqBandType::HighShelf
                        ) {
                            6.0
                        } else {
                            f64::NAN
                        },
                        q: f64::NAN,
                    })
                    .collect(),
            };
            eq.update(&cfg);
            let mut block = vec![0.25_f64; 64];
            eq.process_block(&mut block);
            assert!(
                block.iter().all(|s| s.is_finite()),
                "non-finite sample for sr={sr}"
            );
        }
    }
}
