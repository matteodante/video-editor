use super::EqBandType;
use std::f64::consts::{PI, SQRT_2};

#[derive(Debug, Clone, PartialEq)]
pub struct AudioEqSettings {
    pub enabled: bool,
    pub output_gain_db: f64,
    pub band1_enabled: bool,
    pub band1_type: EqBandType,
    pub band1_freq_hz: f64,
    pub band1_gain_db: f64,
    pub band1_q: f64,
    pub band1_slope_db: u8,
    pub low_cut_enabled: bool,
    pub low_cut_freq_hz: f64,
    pub low_cut_slope_db: u8,
    pub low_enabled: bool,
    pub low_type: EqBandType,
    pub low_freq_hz: f64,
    pub low_gain_db: f64,
    pub low_q: f64,
    pub low_mid_enabled: bool,
    pub low_mid_type: EqBandType,
    pub low_mid_freq_hz: f64,
    pub low_mid_gain_db: f64,
    pub low_mid_q: f64,
    pub mid_gain_db: f64,
    pub high_mid_enabled: bool,
    pub high_mid_type: EqBandType,
    pub high_mid_freq_hz: f64,
    pub high_mid_gain_db: f64,
    pub high_mid_q: f64,
    pub high_enabled: bool,
    pub high_type: EqBandType,
    pub high_freq_hz: f64,
    pub high_gain_db: f64,
    pub high_q: f64,
    pub band6_enabled: bool,
    pub band6_type: EqBandType,
    pub band6_freq_hz: f64,
    pub band6_gain_db: f64,
    pub band6_q: f64,
    pub band6_slope_db: u8,
    pub high_cut_enabled: bool,
    pub high_cut_freq_hz: f64,
    pub high_cut_slope_db: u8,
}

impl Default for AudioEqSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            output_gain_db: 0.0,
            band1_enabled: false,
            band1_type: EqBandType::HighPass,
            band1_freq_hz: 80.0,
            band1_gain_db: 0.0,
            band1_q: 0.707,
            band1_slope_db: 12,
            low_cut_enabled: false,
            low_cut_freq_hz: 80.0,
            low_cut_slope_db: 12,
            low_enabled: true,
            low_type: EqBandType::LowShelf,
            low_freq_hz: 120.0,
            low_gain_db: 0.0,
            low_q: 0.707,
            low_mid_enabled: true,
            low_mid_type: EqBandType::Peaking,
            low_mid_freq_hz: 400.0,
            low_mid_gain_db: 0.0,
            low_mid_q: 1.0,
            mid_gain_db: 0.0,
            high_mid_enabled: true,
            high_mid_type: EqBandType::Peaking,
            high_mid_freq_hz: 2_000.0,
            high_mid_gain_db: 0.0,
            high_mid_q: 1.0,
            high_enabled: true,
            high_type: EqBandType::HighShelf,
            high_freq_hz: 8_000.0,
            high_gain_db: 0.0,
            high_q: 0.707,
            band6_enabled: false,
            band6_type: EqBandType::LowPass,
            band6_freq_hz: 16_000.0,
            band6_gain_db: 0.0,
            band6_q: 0.707,
            band6_slope_db: 12,
            high_cut_enabled: false,
            high_cut_freq_hz: 16_000.0,
            high_cut_slope_db: 12,
        }
    }
}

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

fn band_is_active(enabled: bool, kind: EqBandType, gain_db: f64) -> bool {
    enabled
        && (matches!(
            kind,
            EqBandType::HighPass | EqBandType::LowPass | EqBandType::BandPass | EqBandType::Notch
        ) || (gain_db.is_finite() && gain_db.abs() > 1e-4))
}

impl AudioEqSettings {
    pub fn has_non_flat_bands(&self) -> bool {
        (self.output_gain_db.is_finite() && self.output_gain_db.abs() > 1e-4)
            || band_is_active(self.band1_enabled, self.band1_type, self.band1_gain_db)
            || self.low_cut_enabled
            || band_is_active(self.low_enabled, self.low_type, self.low_gain_db)
            || band_is_active(
                self.low_mid_enabled,
                self.low_mid_type,
                self.low_mid_gain_db,
            )
            || (self.mid_gain_db.is_finite() && self.mid_gain_db.abs() > 1e-4)
            || band_is_active(
                self.high_mid_enabled,
                self.high_mid_type,
                self.high_mid_gain_db,
            )
            || band_is_active(self.high_enabled, self.high_type, self.high_gain_db)
            || band_is_active(self.band6_enabled, self.band6_type, self.band6_gain_db)
            || self.high_cut_enabled
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioDuckingSettings {
    pub enabled: bool,
    pub target_gain_db: f64,
    pub threshold_db: f64,
    pub attack_ms: f64,
    pub release_ms: f64,
    pub trigger_track_ids: Vec<String>,
}

impl Default for AudioDuckingSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            target_gain_db: -12.0,
            threshold_db: -30.0,
            attack_ms: 40.0,
            release_ms: 250.0,
            trigger_track_ids: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct DuckingEnvelope {
    env: f64,
    threshold_lin: f64,
    target_gain_lin: f64,
    attack_coeff: f64,
    release_coeff: f64,
}

impl DuckingEnvelope {
    pub fn new(settings: &AudioDuckingSettings, sample_rate: f64) -> Self {
        let sr = sample_rate.max(1.0);
        let tau_a = (settings.attack_ms.max(1.0) / 1000.0) * sr;
        let tau_r = (settings.release_ms.max(1.0) / 1000.0) * sr;
        Self {
            env: 0.0,
            threshold_lin: 10f64.powf(settings.threshold_db / 20.0),
            target_gain_lin: 10f64.powf(settings.target_gain_db / 20.0),
            attack_coeff: (-1.0 / tau_a).exp(),
            release_coeff: (-1.0 / tau_r).exp(),
        }
    }

    pub fn reset(&mut self) {
        self.env = 0.0;
    }

    #[inline]
    pub fn step(&mut self, trigger_level: f64) -> f64 {
        let target = if trigger_level >= self.threshold_lin {
            1.0
        } else {
            0.0
        };
        let c = if target > self.env {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.env = c * self.env + (1.0 - c) * target;
        1.0 + (self.target_gain_lin - 1.0) * self.env
    }
}

#[derive(Debug, Clone, Copy)]
pub struct BiquadCoeffs {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

impl BiquadCoeffs {
    pub const IDENTITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    pub fn from_raw(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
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

    /// Designs normalized RBJ Audio EQ Cookbook biquad coefficients with caller-specified
    /// symmetric gain clamp (`±max_gain_db`) and non-finite Q fallback (`q_fallback`).
    pub fn design_rbj(
        kind: EqBandType,
        freq_hz: f64,
        gain_db: f64,
        q: f64,
        sample_rate: f64,
        max_gain_db: f64,
        q_fallback: f64,
    ) -> Self {
        let sr = safe_sample_rate(sample_rate);
        let fc = clamp_finite(freq_hz, 10.0, sr * 0.48, 1_000.0);
        let w0 = 2.0 * PI * fc / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let q_clamped = clamp_finite(q, 0.1, 20.0, q_fallback);
        let alpha = sin_w0 / (2.0 * q_clamped);
        let a = 10f64.powf(clamp_finite(gain_db, -max_gain_db, max_gain_db, 0.0) / 40.0);

        match kind {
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
}

#[derive(Debug, Clone)]
pub struct Biquad {
    coeffs: BiquadCoeffs,
    z: [[f64; 2]; 2],
}

impl Biquad {
    fn from_coeffs(coeffs: BiquadCoeffs) -> Self {
        Self {
            coeffs,
            z: [[0.0; 2]; 2],
        }
    }

    pub fn first_order_high_pass(freq_hz: f64, sample_rate: f64) -> Self {
        let sr = safe_sample_rate(sample_rate);
        let fc = clamp_finite(freq_hz, 10.0, sr * 0.45, 80.0);
        let k = (PI * fc / sr).tan();
        let norm = 1.0 / (1.0 + k);
        Self::from_coeffs(BiquadCoeffs {
            b0: norm,
            b1: -norm,
            b2: 0.0,
            a1: (k - 1.0) * norm,
            a2: 0.0,
        })
    }

    pub fn first_order_low_pass(freq_hz: f64, sample_rate: f64) -> Self {
        let sr = safe_sample_rate(sample_rate);
        let fc = clamp_finite(freq_hz, 10.0, sr * 0.45, 16_000.0);
        let k = (PI * fc / sr).tan();
        let norm = 1.0 / (1.0 + k);
        Self::from_coeffs(BiquadCoeffs {
            b0: k * norm,
            b1: k * norm,
            b2: 0.0,
            a1: (k - 1.0) * norm,
            a2: 0.0,
        })
    }

    pub fn design(kind: EqBandType, freq_hz: f64, gain_db: f64, q: f64, sample_rate: f64) -> Self {
        Self::from_coeffs(BiquadCoeffs::design_rbj(
            kind,
            freq_hz,
            gain_db,
            q,
            sample_rate,
            36.0,
            SQRT_2 * 0.5,
        ))
    }

    pub fn reset(&mut self) {
        self.z = [[0.0; 2]; 2];
    }

    #[inline]
    pub fn process_sample(&mut self, channel: usize, x: f64) -> f64 {
        let z = &mut self.z[channel];
        let y = self.coeffs.b0 * x + z[0];
        z[0] = self.coeffs.b1 * x - self.coeffs.a1 * y + z[1];
        z[1] = self.coeffs.b2 * x - self.coeffs.a2 * y;
        y
    }
}

#[derive(Debug, Clone)]
pub struct EqProcessor {
    stages: Vec<Biquad>,
    output_gain: f64,
}

impl EqProcessor {
    pub fn new(settings: &AudioEqSettings, sample_rate: f64) -> Self {
        if !settings.enabled {
            return Self {
                stages: Vec::new(),
                output_gain: 1.0,
            };
        }
        let sr = safe_sample_rate(sample_rate);
        let mut stages = Vec::new();
        let push_cut = |stages: &mut Vec<Biquad>, high_pass: bool, freq: f64, slope: u8| {
            let kind = if high_pass {
                EqBandType::HighPass
            } else {
                EqBandType::LowPass
            };
            match slope {
                6 => stages.push(if high_pass {
                    Biquad::first_order_high_pass(freq, sr)
                } else {
                    Biquad::first_order_low_pass(freq, sr)
                }),
                18 => {
                    stages.push(if high_pass {
                        Biquad::first_order_high_pass(freq, sr)
                    } else {
                        Biquad::first_order_low_pass(freq, sr)
                    });
                    stages.push(Biquad::design(kind, freq, 0.0, 1.0, sr));
                }
                24 => {
                    stages.push(Biquad::design(kind, freq, 0.0, 0.541, sr));
                    stages.push(Biquad::design(kind, freq, 0.0, 1.307, sr));
                }
                _ => stages.push(Biquad::design(kind, freq, 0.0, SQRT_2 * 0.5, sr)),
            }
        };

        if settings.band1_enabled {
            if matches!(settings.band1_type, EqBandType::HighPass) {
                push_cut(
                    &mut stages,
                    true,
                    settings.band1_freq_hz,
                    settings.band1_slope_db,
                );
            } else if band_is_active(true, settings.band1_type, settings.band1_gain_db) {
                stages.push(Biquad::design(
                    settings.band1_type,
                    settings.band1_freq_hz,
                    settings.band1_gain_db,
                    settings.band1_q,
                    sr,
                ));
            }
        }
        if settings.low_cut_enabled {
            push_cut(
                &mut stages,
                true,
                settings.low_cut_freq_hz,
                settings.low_cut_slope_db,
            );
        }
        for (en, kind, freq, gain, q) in [
            (
                settings.low_enabled,
                settings.low_type,
                settings.low_freq_hz,
                settings.low_gain_db,
                settings.low_q,
            ),
            (
                settings.low_mid_enabled,
                settings.low_mid_type,
                settings.low_mid_freq_hz,
                settings.low_mid_gain_db,
                settings.low_mid_q,
            ),
            (true, EqBandType::Peaking, 1000.0, settings.mid_gain_db, 1.0),
            (
                settings.high_mid_enabled,
                settings.high_mid_type,
                settings.high_mid_freq_hz,
                settings.high_mid_gain_db,
                settings.high_mid_q,
            ),
            (
                settings.high_enabled,
                settings.high_type,
                settings.high_freq_hz,
                settings.high_gain_db,
                settings.high_q,
            ),
        ] {
            if band_is_active(en, kind, gain) {
                stages.push(Biquad::design(kind, freq, gain, q, sr));
            }
        }
        if settings.band6_enabled {
            if matches!(settings.band6_type, EqBandType::LowPass) {
                push_cut(
                    &mut stages,
                    false,
                    settings.band6_freq_hz,
                    settings.band6_slope_db,
                );
            } else if band_is_active(true, settings.band6_type, settings.band6_gain_db) {
                stages.push(Biquad::design(
                    settings.band6_type,
                    settings.band6_freq_hz,
                    settings.band6_gain_db,
                    settings.band6_q,
                    sr,
                ));
            }
        }
        if settings.high_cut_enabled {
            push_cut(
                &mut stages,
                false,
                settings.high_cut_freq_hz,
                settings.high_cut_slope_db,
            );
        }

        Self {
            stages,
            output_gain: 10f64.powf(clamp_finite(settings.output_gain_db, -24.0, 24.0, 0.0) / 20.0),
        }
    }

    pub fn is_active(&self) -> bool {
        !self.stages.is_empty() || (self.output_gain - 1.0).abs() > 1e-6
    }

    pub fn reset(&mut self) {
        for s in &mut self.stages {
            s.reset();
        }
    }

    pub fn process_interleaved(&mut self, samples: &mut [f32]) {
        if !self.is_active() {
            return;
        }
        let g = self.output_gain;
        for frame in samples.as_chunks_mut::<2>().0 {
            let mut l = frame[0] as f64;
            let mut r = frame[1] as f64;
            for stage in &mut self.stages {
                l = stage.process_sample(0, l);
                r = stage.process_sample(1, r);
            }
            frame[0] = (l * g) as f32;
            frame[1] = (r * g) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn sine_interleaved(freq_hz: f64, frames: usize, sample_rate: f64) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (0.5 * (TAU * freq_hz * i as f64 / sample_rate).sin()) as f32;
            out.push(v);
            out.push(v);
        }
        out
    }

    fn rms(samples: &[f32]) -> f64 {
        let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
        (sum / samples.len() as f64).sqrt()
    }

    #[test]
    fn band_pass_and_cut_types_are_non_flat_and_active_at_zero_gain() {
        let sr = 48_000.0;
        for kind in [
            EqBandType::BandPass,
            EqBandType::HighPass,
            EqBandType::LowPass,
            EqBandType::Notch,
        ] {
            let eq = AudioEqSettings {
                enabled: true,
                low_mid_enabled: true,
                low_mid_type: kind,
                low_mid_freq_hz: 1_000.0,
                low_mid_gain_db: 0.0,
                low_mid_q: 1.0,
                ..Default::default()
            };
            assert!(eq.has_non_flat_bands(), "{kind:?} must be non-flat at 0 dB");
            assert!(
                EqProcessor::new(&eq, sr).is_active(),
                "{kind:?} must produce an active stage at 0 dB"
            );
        }

        let bp = AudioEqSettings {
            enabled: true,
            low_mid_enabled: true,
            low_mid_type: EqBandType::BandPass,
            low_mid_freq_hz: 1_000.0,
            low_mid_gain_db: 0.0,
            low_mid_q: 1.0,
            ..Default::default()
        };
        let mut low = sine_interleaved(100.0, 9_600, sr);
        let mut center = sine_interleaved(1_000.0, 9_600, sr);
        let mut high = sine_interleaved(10_000.0, 9_600, sr);
        let ref_low = rms(&low[9_600..]);
        let ref_center = rms(&center[9_600..]);
        let ref_high = rms(&high[9_600..]);

        let mut proc = EqProcessor::new(&bp, sr);
        proc.process_interleaved(&mut low);
        proc.reset();
        proc.process_interleaved(&mut center);
        proc.reset();
        proc.process_interleaved(&mut high);

        let low_db = 20.0 * (rms(&low[9_600..]) / ref_low).log10();
        let center_db = 20.0 * (rms(&center[9_600..]) / ref_center).log10();
        let high_db = 20.0 * (rms(&high[9_600..]) / ref_high).log10();
        assert!(
            low_db < -18.0,
            "100 Hz should be attenuated, got {low_db:.2} dB"
        );
        assert!(
            center_db.abs() < 0.25,
            "1 kHz center should pass near 0 dB, got {center_db:.2} dB"
        );
        assert!(
            high_db < -18.0,
            "10 kHz should be attenuated, got {high_db:.2} dB"
        );
    }

    #[test]
    fn biquad_handles_low_sample_rate_and_nan_inputs_without_panicking_or_nan() {
        let all_kinds = [
            EqBandType::LowShelf,
            EqBandType::Peaking,
            EqBandType::HighShelf,
            EqBandType::HighPass,
            EqBandType::LowPass,
            EqBandType::BandPass,
            EqBandType::Notch,
        ];
        for sr in [10.0, 0.0, -48_000.0, f64::NAN, f64::INFINITY] {
            for mut f in [
                Biquad::first_order_high_pass(f64::NAN, sr),
                Biquad::first_order_low_pass(f64::NAN, sr),
                Biquad::first_order_high_pass(1_000.0, sr),
                Biquad::first_order_low_pass(1_000.0, sr),
            ] {
                let y = f.process_sample(0, 0.5);
                assert!(y.is_finite(), "first-order produced non-finite for sr={sr}");
            }
            for kind in all_kinds {
                let mut bq = Biquad::design(kind, f64::NAN, f64::NAN, f64::NAN, sr);
                let y = bq.process_sample(0, 0.5);
                assert!(
                    y.is_finite(),
                    "{kind:?} produced non-finite output for sr={sr} and NaN params"
                );
                let mut bq_low = Biquad::design(kind, 1_000.0, 6.0, 1.0, 10.0);
                let y_low = bq_low.process_sample(0, 0.5);
                assert!(
                    y_low.is_finite(),
                    "{kind:?} produced non-finite output for sr=10.0"
                );
            }
        }
    }
}
