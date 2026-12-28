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

impl AudioEqSettings {
    pub fn has_non_flat_bands(&self) -> bool {
        self.output_gain_db.abs() > 1e-4
            || self.band1_enabled
            || self.low_cut_enabled
            || (self.low_enabled && self.low_gain_db.abs() > 1e-4)
            || (self.low_mid_enabled && self.low_mid_gain_db.abs() > 1e-4)
            || self.mid_gain_db.abs() > 1e-4
            || (self.high_mid_enabled && self.high_mid_gain_db.abs() > 1e-4)
            || (self.high_enabled && self.high_gain_db.abs() > 1e-4)
            || self.band6_enabled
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

#[derive(Debug, Clone)]
pub struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z: [[f64; 2]; 2],
}

impl Biquad {
    fn from_raw(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        let inv = if a0.abs() > 1e-12 { 1.0 / a0 } else { 1.0 };
        Self {
            b0: b0 * inv,
            b1: b1 * inv,
            b2: b2 * inv,
            a1: a1 * inv,
            a2: a2 * inv,
            z: [[0.0; 2]; 2],
        }
    }

    pub fn first_order_high_pass(freq_hz: f64, sample_rate: f64) -> Self {
        let fc = freq_hz.clamp(10.0, sample_rate * 0.45);
        let k = (PI * fc / sample_rate).tan();
        let norm = 1.0 / (1.0 + k);
        Self {
            b0: norm,
            b1: -norm,
            b2: 0.0,
            a1: (k - 1.0) * norm,
            a2: 0.0,
            z: [[0.0; 2]; 2],
        }
    }

    pub fn first_order_low_pass(freq_hz: f64, sample_rate: f64) -> Self {
        let fc = freq_hz.clamp(10.0, sample_rate * 0.45);
        let k = (PI * fc / sample_rate).tan();
        let norm = 1.0 / (1.0 + k);
        Self {
            b0: k * norm,
            b1: k * norm,
            b2: 0.0,
            a1: (k - 1.0) * norm,
            a2: 0.0,
            z: [[0.0; 2]; 2],
        }
    }

    pub fn design(kind: EqBandType, freq_hz: f64, gain_db: f64, q: f64, sample_rate: f64) -> Self {
        let fc = freq_hz.clamp(10.0, sample_rate * 0.48);
        let w0 = 2.0 * PI * fc / sample_rate;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let q_clamped = q.clamp(0.1, 20.0);
        let alpha = sin_w0 / (2.0 * q_clamped);
        let a = 10f64.powf(gain_db.clamp(-36.0, 36.0) / 40.0);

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

    pub fn reset(&mut self) {
        self.z = [[0.0; 2]; 2];
    }

    #[inline]
    pub fn process_sample(&mut self, channel: usize, x: f64) -> f64 {
        let z = &mut self.z[channel];
        let y = self.b0 * x + z[0];
        z[0] = self.b1 * x - self.a1 * y + z[1];
        z[1] = self.b2 * x - self.a2 * y;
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
        let mut stages = Vec::new();
        let push_cut = |stages: &mut Vec<Biquad>, high_pass: bool, freq: f64, slope: u8| {
            let kind = if high_pass {
                EqBandType::HighPass
            } else {
                EqBandType::LowPass
            };
            match slope {
                6 => stages.push(if high_pass {
                    Biquad::first_order_high_pass(freq, sample_rate)
                } else {
                    Biquad::first_order_low_pass(freq, sample_rate)
                }),
                18 => {
                    stages.push(if high_pass {
                        Biquad::first_order_high_pass(freq, sample_rate)
                    } else {
                        Biquad::first_order_low_pass(freq, sample_rate)
                    });
                    stages.push(Biquad::design(kind, freq, 0.0, 1.0, sample_rate));
                }
                24 => {
                    stages.push(Biquad::design(kind, freq, 0.0, 0.541, sample_rate));
                    stages.push(Biquad::design(kind, freq, 0.0, 1.307, sample_rate));
                }
                _ => stages.push(Biquad::design(kind, freq, 0.0, SQRT_2 * 0.5, sample_rate)),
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
            } else if settings.band1_gain_db.abs() > 1e-4 {
                stages.push(Biquad::design(
                    settings.band1_type,
                    settings.band1_freq_hz,
                    settings.band1_gain_db,
                    settings.band1_q,
                    sample_rate,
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
            if en && (gain.abs() > 1e-4 || matches!(kind, EqBandType::Notch)) {
                stages.push(Biquad::design(kind, freq, gain, q, sample_rate));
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
            } else if settings.band6_gain_db.abs() > 1e-4 {
                stages.push(Biquad::design(
                    settings.band6_type,
                    settings.band6_freq_hz,
                    settings.band6_gain_db,
                    settings.band6_q,
                    sample_rate,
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
            output_gain: 10f64.powf(settings.output_gain_db.clamp(-24.0, 24.0) / 20.0),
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
