//! Multi-band TDF-II biquad parametric EQ with click-free parameter smoothing.
//!
//! Zero heap allocations during [`ParametricEqProcessor::process_block`].

use editor_core::audio_dsp::{
    BiquadCoeffs, MAX_PARAMETRIC_EQ_BANDS, ParametricEqBandConfig, ParametricEqConfig,
};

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

fn design_band_coeffs(band: &ParametricEqBandConfig, sample_rate: f64) -> BiquadCoeffs {
    if !band.is_non_flat() {
        return BiquadCoeffs::IDENTITY;
    }
    BiquadCoeffs::design_rbj(
        band.kind,
        band.freq_hz,
        band.gain_db,
        band.q,
        sample_rate,
        24.0,
        1.0,
    )
}

fn step_coeffs_toward(cur: &mut BiquadCoeffs, delta: BiquadCoeffs) {
    cur.b0 += delta.b0;
    cur.b1 += delta.b1;
    cur.b2 += delta.b2;
    cur.a1 += delta.a1;
    cur.a2 += delta.a2;
}

fn coeffs_delta(from: BiquadCoeffs, to: BiquadCoeffs, inv_steps: f64) -> BiquadCoeffs {
    BiquadCoeffs {
        b0: (to.b0 - from.b0) * inv_steps,
        b1: (to.b1 - from.b1) * inv_steps,
        b2: (to.b2 - from.b2) * inv_steps,
        a1: (to.a1 - from.a1) * inv_steps,
        a2: (to.a2 - from.a2) * inv_steps,
    }
}

fn coeffs_is_identity(c: &BiquadCoeffs) -> bool {
    (c.b0 - 1.0).abs() < 1e-9
        && c.b1.abs() < 1e-9
        && c.b2.abs() < 1e-9
        && c.a1.abs() < 1e-9
        && c.a2.abs() < 1e-9
}

#[derive(Clone, Copy, Debug)]
struct BandState {
    cur: BiquadCoeffs,
    target: BiquadCoeffs,
    delta: BiquadCoeffs,
    z: [[f64; 2]; 2],
    active: bool,
}

impl BandState {
    const fn identity() -> Self {
        Self {
            cur: BiquadCoeffs::IDENTITY,
            target: BiquadCoeffs::IDENTITY,
            delta: BiquadCoeffs {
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
                design_band_coeffs(&cfg.bands[i], self.sample_rate)
            } else {
                BiquadCoeffs::IDENTITY
            };
            slot.target = target;
            if snap {
                slot.cur = target;
                slot.delta = coeffs_delta(target, target, inv_steps);
                slot.active = !coeffs_is_identity(&target);
            } else {
                slot.delta = coeffs_delta(slot.cur, target, inv_steps);
                slot.active = !coeffs_is_identity(&slot.cur) || !coeffs_is_identity(&target);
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
            b.active = !coeffs_is_identity(&b.target);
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
                        b.active = !coeffs_is_identity(&b.target);
                    }
                    self.output_gain = self.target_output_gain;
                } else {
                    for b in &mut self.bands {
                        if b.active {
                            step_coeffs_toward(&mut b.cur, b.delta);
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
    use editor_core::audio_dsp::EqBandType;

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
