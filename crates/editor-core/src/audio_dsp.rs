use serde_json::{Map, Value};
use std::f64::consts::{PI, SQRT_2};

pub const DSP_SAMPLE_RATE: f64 = 48_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqBandType {
    LowShelf,
    Peaking,
    HighShelf,
    HighPass,
    LowPass,
    Notch,
}

impl EqBandType {
    fn from_str(s: &str, default: Self) -> Self {
        match s {
            "low-shelf" => Self::LowShelf,
            "peaking" => Self::Peaking,
            "high-shelf" => Self::HighShelf,
            "high-pass" => Self::HighPass,
            "low-pass" => Self::LowPass,
            "notch" => Self::Notch,
            _ => default,
        }
    }
}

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

fn opt_bool(map: &Map<String, Value>, k: &str) -> Option<bool> {
    map.get(k).and_then(Value::as_bool)
}

fn opt_f64(map: &Map<String, Value>, k: &str) -> Option<f64> {
    map.get(k).and_then(Value::as_f64).filter(|v| v.is_finite())
}

fn opt_str<'a>(map: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    map.get(k).and_then(Value::as_str)
}

fn opt_slope(map: &Map<String, Value>, k: &str, default: u8) -> u8 {
    match opt_f64(map, k).map(|v| v.round() as i64) {
        Some(6) => 6,
        Some(12) => 12,
        Some(18) => 18,
        Some(24) => 24,
        _ => default,
    }
}

fn lower_first(suffix: &str) -> String {
    let mut chars = suffix.chars();
    match chars.next() {
        Some(c) => format!("{}{}", c.to_ascii_lowercase(), chars.as_str()),
        None => String::new(),
    }
}

impl AudioEqSettings {
    pub fn from_value(value: &Value) -> Option<Self> {
        let map = value.as_object()?;
        Some(Self::from_prefixed_map(map, ""))
    }

    pub fn from_item_map(map: &Map<String, Value>) -> Option<Self> {
        if !map
            .iter()
            .any(|(k, v)| k.starts_with("audioEq") && !v.is_null())
        {
            return None;
        }
        Some(Self::from_prefixed_map(map, "audioEq"))
    }

    fn from_prefixed_map(map: &Map<String, Value>, prefix: &str) -> Self {
        let mut s = Self::default();
        let key = |name: &str| -> String {
            if prefix.is_empty() {
                lower_first(name)
            } else {
                format!("{prefix}{name}")
            }
        };
        if let Some(v) = opt_bool(map, &key("Enabled")) {
            s.enabled = v;
        }
        if let Some(v) = opt_f64(map, &key("OutputGainDb")) {
            s.output_gain_db = v;
        }
        if let Some(v) = opt_bool(map, &key("Band1Enabled")) {
            s.band1_enabled = v;
        }
        if let Some(v) = opt_str(map, &key("Band1Type")) {
            s.band1_type = EqBandType::from_str(v, EqBandType::HighPass);
        }
        if let Some(v) = opt_f64(map, &key("Band1FrequencyHz")) {
            s.band1_freq_hz = v;
        }
        if let Some(v) = opt_f64(map, &key("Band1GainDb")) {
            s.band1_gain_db = v;
        }
        if let Some(v) = opt_f64(map, &key("Band1Q")) {
            s.band1_q = v;
        }
        s.band1_slope_db = opt_slope(map, &key("Band1SlopeDbPerOct"), s.band1_slope_db);

        if let Some(v) = opt_bool(map, &key("LowCutEnabled")) {
            s.low_cut_enabled = v;
        }
        if let Some(v) = opt_f64(map, &key("LowCutFrequencyHz")) {
            s.low_cut_freq_hz = v;
        }
        s.low_cut_slope_db = opt_slope(map, &key("LowCutSlopeDbPerOct"), s.low_cut_slope_db);

        if let Some(v) = opt_bool(map, &key("LowEnabled")) {
            s.low_enabled = v;
        }
        if let Some(v) = opt_str(map, &key("LowType")) {
            s.low_type = EqBandType::from_str(v, EqBandType::LowShelf);
        }
        if let Some(v) = opt_f64(map, &key("LowGainDb")) {
            s.low_gain_db = v;
        }
        if let Some(v) = opt_f64(map, &key("LowFrequencyHz")) {
            s.low_freq_hz = v;
        }
        if let Some(v) = opt_f64(map, &key("LowQ")) {
            s.low_q = v;
        }

        if let Some(v) = opt_bool(map, &key("LowMidEnabled")) {
            s.low_mid_enabled = v;
        }
        if let Some(v) = opt_str(map, &key("LowMidType")) {
            s.low_mid_type = EqBandType::from_str(v, EqBandType::Peaking);
        }
        if let Some(v) = opt_f64(map, &key("LowMidGainDb")) {
            s.low_mid_gain_db = v;
        }
        if let Some(v) = opt_f64(map, &key("LowMidFrequencyHz")) {
            s.low_mid_freq_hz = v;
        }
        if let Some(v) = opt_f64(map, &key("LowMidQ")) {
            s.low_mid_q = v;
        }

        if let Some(v) = opt_f64(map, &key("MidGainDb")) {
            s.mid_gain_db = v;
        }

        if let Some(v) = opt_bool(map, &key("HighMidEnabled")) {
            s.high_mid_enabled = v;
        }
        if let Some(v) = opt_str(map, &key("HighMidType")) {
            s.high_mid_type = EqBandType::from_str(v, EqBandType::Peaking);
        }
        if let Some(v) = opt_f64(map, &key("HighMidGainDb")) {
            s.high_mid_gain_db = v;
        }
        if let Some(v) = opt_f64(map, &key("HighMidFrequencyHz")) {
            s.high_mid_freq_hz = v;
        }
        if let Some(v) = opt_f64(map, &key("HighMidQ")) {
            s.high_mid_q = v;
        }

        if let Some(v) = opt_bool(map, &key("HighEnabled")) {
            s.high_enabled = v;
        }
        if let Some(v) = opt_str(map, &key("HighType")) {
            s.high_type = EqBandType::from_str(v, EqBandType::HighShelf);
        }
        if let Some(v) = opt_f64(map, &key("HighGainDb")) {
            s.high_gain_db = v;
        }
        if let Some(v) = opt_f64(map, &key("HighFrequencyHz")) {
            s.high_freq_hz = v;
        }
        if let Some(v) = opt_f64(map, &key("HighQ")) {
            s.high_q = v;
        }

        if let Some(v) = opt_bool(map, &key("Band6Enabled")) {
            s.band6_enabled = v;
        }
        if let Some(v) = opt_str(map, &key("Band6Type")) {
            s.band6_type = EqBandType::from_str(v, EqBandType::LowPass);
        }
        if let Some(v) = opt_f64(map, &key("Band6FrequencyHz")) {
            s.band6_freq_hz = v;
        }
        if let Some(v) = opt_f64(map, &key("Band6GainDb")) {
            s.band6_gain_db = v;
        }
        if let Some(v) = opt_f64(map, &key("Band6Q")) {
            s.band6_q = v;
        }
        s.band6_slope_db = opt_slope(map, &key("Band6SlopeDbPerOct"), s.band6_slope_db);

        if let Some(v) = opt_bool(map, &key("HighCutEnabled")) {
            s.high_cut_enabled = v;
        }
        if let Some(v) = opt_f64(map, &key("HighCutFrequencyHz")) {
            s.high_cut_freq_hz = v;
        }
        s.high_cut_slope_db = opt_slope(map, &key("HighCutSlopeDbPerOct"), s.high_cut_slope_db);

        if !prefix.is_empty() && opt_bool(map, &key("Enabled")).is_none() {
            s.enabled = s.has_non_flat_bands();
        }
        s
    }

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

impl AudioDuckingSettings {
    pub fn from_value(value: &Value) -> Option<Self> {
        let map = value.as_object()?;
        let mut s = Self {
            enabled: opt_bool(map, "enabled").unwrap_or(true),
            ..Self::default()
        };
        if let Some(v) = opt_f64(map, "targetGainDb").or_else(|| opt_f64(map, "amountDb")) {
            s.target_gain_db = v.clamp(-60.0, 0.0);
        }
        if let Some(v) = opt_f64(map, "thresholdDb") {
            s.threshold_db = v.clamp(-80.0, 0.0);
        }
        if let Some(v) = opt_f64(map, "attackMs") {
            s.attack_ms = v.clamp(1.0, 2000.0);
        }
        if let Some(v) = opt_f64(map, "releaseMs") {
            s.release_ms = v.clamp(5.0, 5000.0);
        }
        if let Some(arr) = map.get("triggerTrackIds").and_then(Value::as_array) {
            s.trigger_track_ids = arr
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
        }
        Some(s)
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

pub fn reverse_stereo(interleaved: &mut [f32]) {
    let frames = interleaved.len() / 2;
    for i in 0..(frames / 2) {
        let j = frames - 1 - i;
        interleaved.swap(i * 2, j * 2);
        interleaved.swap(i * 2 + 1, j * 2 + 1);
    }
}

pub fn stretch_and_pitch_stereo(input: &[f32], speed: f64, pitch_semitones: f64) -> Vec<f32> {
    let in_frames = input.len() / 2;
    if in_frames == 0 {
        return Vec::new();
    }
    let speed = speed.clamp(0.1, 16.0);
    let pitch_ratio = 2f64.powf(pitch_semitones.clamp(-24.0, 24.0) / 12.0);
    if (speed - 1.0).abs() < 1e-5 && (pitch_ratio - 1.0).abs() < 1e-5 {
        return input.to_vec();
    }

    let wsola_rate = speed / pitch_ratio;
    let stretched = if (wsola_rate - 1.0).abs() < 1e-5 {
        input.to_vec()
    } else {
        wsola_time_scale(input, wsola_rate)
    };

    if (pitch_ratio - 1.0).abs() < 1e-5 {
        return stretched;
    }
    resample_cubic_hermite(
        &stretched,
        pitch_ratio,
        ((in_frames as f64 / speed).round() as usize).max(1),
    )
}

fn wsola_time_scale(input: &[f32], rate: f64) -> Vec<f32> {
    let in_frames = input.len() / 2;
    let target_frames = ((in_frames as f64 / rate).round() as usize).max(1);
    if in_frames < 64 {
        return resample_cubic_hermite(input, rate, target_frames);
    }

    let win = (960usize).min((in_frames / 2) & !1).max(64);
    let syn_hop = win / 2;
    let tolerance = (win / 2).min(480);

    let hann: Vec<f32> = (0..win)
        .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f64 / win as f64).cos()) as f32)
        .collect();

    let mut out = vec![0.0_f32; (target_frames + win) * 2];
    let mut norm = vec![0.0_f32; target_frames + win];

    let first_len = win.min(in_frames);
    for i in 0..first_len {
        let w = if i < syn_hop { 1.0 } else { hann[i] };
        out[i * 2] += input[i * 2] * w;
        out[i * 2 + 1] += input[i * 2 + 1] * w;
        norm[i] += w;
    }

    let mut out_pos = syn_hop;
    let mut prev_chosen = 0usize;

    while out_pos < target_frames {
        let natural_pos = prev_chosen + syn_hop;
        let ideal_in = ((out_pos as f64) * rate).round() as isize;
        let search_lo = (ideal_in - tolerance as isize).max(0) as usize;
        let search_hi =
            ((ideal_in + tolerance as isize) as usize).min(in_frames.saturating_sub(win));

        let chosen = if search_hi <= search_lo || natural_pos + syn_hop > in_frames {
            search_lo.min(in_frames.saturating_sub(win))
        } else {
            let cmp_len = syn_hop.min(in_frames.saturating_sub(natural_pos)).min(256);
            let mut best_pos = search_lo;
            let mut best_score = f64::NEG_INFINITY;
            for cand in (search_lo..=search_hi).step_by(2) {
                let mut dot = 0.0_f64;
                let mut e1 = 1e-12_f64;
                let mut e2 = 1e-12_f64;
                for k in (0..cmp_len).step_by(2) {
                    let a =
                        (input[(natural_pos + k) * 2] + input[(natural_pos + k) * 2 + 1]) as f64;
                    let b = (input[(cand + k) * 2] + input[(cand + k) * 2 + 1]) as f64;
                    dot += a * b;
                    e1 += a * a;
                    e2 += b * b;
                }
                let score = dot / (e1 * e2).sqrt();
                if score > best_score {
                    best_score = score;
                    best_pos = cand;
                }
            }
            best_pos
        };

        let avail = win.min(in_frames.saturating_sub(chosen));
        for i in 0..avail {
            let w = hann[i];
            let oi = out_pos + i;
            if oi >= target_frames + win {
                break;
            }
            out[oi * 2] += input[(chosen + i) * 2] * w;
            out[oi * 2 + 1] += input[(chosen + i) * 2 + 1] * w;
            norm[oi] += w;
        }
        prev_chosen = chosen;
        out_pos += syn_hop;
    }

    for i in 0..target_frames {
        let d = norm[i];
        if d > 1e-6 {
            out[i * 2] /= d;
            out[i * 2 + 1] /= d;
        }
    }
    out.truncate(target_frames * 2);
    out
}

const STREAM_WSOLA_WIN: usize = 960;
const STREAM_WSOLA_SYN_HOP: usize = STREAM_WSOLA_WIN / 2;
const STREAM_WSOLA_TOLERANCE: usize = 480;
const STREAM_WSOLA_CMP: usize = 256;

/// Persistent streaming WSOLA time-stretcher + cubic-Hermite pitch resampler for stereo audio.
/// Maintains a sliding input buffer and overlap-add tail across consecutive blocks so continuous
/// playback produces click-free output without per-block resets or backward container seeks.
pub struct StreamingTimePitch {
    pitch_ratio: f64,
    wsola_rate: f64,
    use_wsola: bool,
    use_resample: bool,
    hann: Vec<f32>,
    w_in: Vec<f32>,
    w_in_origin: u64,
    w_started: bool,
    w_eof: bool,
    w_prev_chosen: i64,
    w_out_produced: u64,
    w_ola_tail: Vec<f32>,
    r_in: Vec<f32>,
    r_in_origin: i64,
    r_pos: f64,
    r_eof: bool,
    out: Vec<f32>,
    out_read: usize,
}

impl StreamingTimePitch {
    pub fn new(speed: f64, pitch_semitones: f64) -> Self {
        let speed = speed.clamp(0.1, 16.0);
        let pitch_ratio = 2f64.powf(pitch_semitones.clamp(-24.0, 24.0) / 12.0);
        let wsola_rate = speed / pitch_ratio;
        let use_wsola = (wsola_rate - 1.0).abs() >= 1e-5;
        let use_resample = (pitch_ratio - 1.0).abs() >= 1e-5;
        let hann: Vec<f32> = (0..STREAM_WSOLA_WIN)
            .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f64 / STREAM_WSOLA_WIN as f64).cos()) as f32)
            .collect();
        Self {
            pitch_ratio,
            wsola_rate,
            use_wsola,
            use_resample,
            hann,
            w_in: Vec::new(),
            w_in_origin: 0,
            w_started: false,
            w_eof: false,
            w_prev_chosen: 0,
            w_out_produced: 0,
            w_ola_tail: vec![0.0_f32; STREAM_WSOLA_SYN_HOP * 2],
            r_in: Vec::new(),
            r_in_origin: 0,
            r_pos: 0.0,
            r_eof: false,
            out: Vec::new(),
            out_read: 0,
        }
    }

    pub fn reset(&mut self) {
        self.w_in.clear();
        self.w_in_origin = 0;
        self.w_started = false;
        self.w_eof = false;
        self.w_prev_chosen = 0;
        self.w_out_produced = 0;
        self.w_ola_tail.fill(0.0);
        self.r_in.clear();
        self.r_in_origin = 0;
        self.r_pos = 0.0;
        self.r_eof = false;
        self.out.clear();
        self.out_read = 0;
    }

    pub fn available_frames(&self) -> usize {
        (self.out.len() / 2).saturating_sub(self.out_read)
    }

    pub fn push_input(&mut self, interleaved: &[f32]) {
        let frames = interleaved.len() / 2;
        if frames == 0 {
            return;
        }
        let slice = &interleaved[..frames * 2];
        if self.use_wsola {
            self.w_in.extend_from_slice(slice);
            self.pump_wsola();
        } else if self.use_resample {
            self.r_in.extend_from_slice(slice);
        } else {
            self.out.extend_from_slice(slice);
        }
        if self.use_resample {
            self.pump_resample();
        }
    }

    pub fn finish(&mut self) {
        if self.use_wsola && !self.w_eof {
            self.w_eof = true;
            self.pump_wsola();
        }
        if self.use_resample && !self.r_eof {
            self.r_eof = true;
            self.pump_resample();
        }
    }

    pub fn pop_output(&mut self, dst_interleaved: &mut [f32]) -> usize {
        let want = dst_interleaved.len() / 2;
        if want == 0 {
            return 0;
        }
        let avail = self.available_frames();
        let take = want.min(avail);
        if take > 0 {
            let src_start = self.out_read * 2;
            dst_interleaved[..take * 2].copy_from_slice(&self.out[src_start..src_start + take * 2]);
            self.out_read += take;
            if self.out_read * 2 >= self.out.len() {
                self.out.clear();
                self.out_read = 0;
            } else if self.out_read >= 4096 {
                self.out.drain(..self.out_read * 2);
                self.out_read = 0;
            }
        }
        if take < want {
            dst_interleaved[take * 2..want * 2].fill(0.0);
        }
        take
    }

    #[inline]
    fn push_wsola_sample(&mut self, l: f32, r: f32) {
        if self.use_resample {
            self.r_in.push(l);
            self.r_in.push(r);
        } else {
            self.out.push(l);
            self.out.push(r);
        }
    }

    fn pump_wsola(&mut self) {
        if !self.w_started {
            let in_frames = self.w_in.len() / 2;
            if !self.w_eof && in_frames < STREAM_WSOLA_WIN {
                return;
            }
            if in_frames == 0 {
                return;
            }
            if self.w_eof && in_frames < STREAM_WSOLA_WIN {
                let scaled = wsola_time_scale(&self.w_in, self.wsola_rate);
                let produced = scaled.len() / 2;
                if self.use_resample {
                    self.r_in.extend_from_slice(&scaled);
                } else {
                    self.out.extend_from_slice(&scaled);
                }
                self.w_out_produced += produced as u64;
                self.w_started = true;
                self.w_in.clear();
                return;
            }
            for i in 0..STREAM_WSOLA_SYN_HOP {
                self.push_wsola_sample(self.w_in[i * 2], self.w_in[i * 2 + 1]);
            }
            for i in 0..STREAM_WSOLA_SYN_HOP {
                let idx = STREAM_WSOLA_SYN_HOP + i;
                let w = self.hann[idx];
                self.w_ola_tail[i * 2] = self.w_in[idx * 2] * w;
                self.w_ola_tail[i * 2 + 1] = self.w_in[idx * 2 + 1] * w;
            }
            self.w_prev_chosen = self.w_in_origin as i64;
            self.w_out_produced = STREAM_WSOLA_SYN_HOP as u64;
            self.w_started = true;
        }

        loop {
            let in_frames = self.w_in.len() / 2;
            let origin = self.w_in_origin as i64;
            let in_end = origin + in_frames as i64;
            let target_total = ((in_end as f64) / self.wsola_rate).round().max(0.0) as u64;
            if self.w_eof && (self.w_out_produced >= target_total || in_frames == 0) {
                break;
            }

            let ideal_abs = (self.w_out_produced as f64 * self.wsola_rate).round() as i64;
            let natural_abs = self.w_prev_chosen + STREAM_WSOLA_SYN_HOP as i64;
            let search_lo_abs = (ideal_abs - STREAM_WSOLA_TOLERANCE as i64).max(origin);
            let search_hi_abs = ideal_abs + STREAM_WSOLA_TOLERANCE as i64;
            let need_end = (search_hi_abs + STREAM_WSOLA_WIN as i64)
                .max(natural_abs + STREAM_WSOLA_CMP as i64);

            if !self.w_eof && in_end < need_end {
                break;
            }

            let max_start_abs = (in_end - STREAM_WSOLA_WIN as i64).max(origin);
            let lo = search_lo_abs.min(max_start_abs);
            let hi = search_hi_abs.min(max_start_abs);

            let chosen_abs = if hi <= lo
                || natural_abs < origin
                || natural_abs + STREAM_WSOLA_CMP as i64 > in_end
                || in_frames < STREAM_WSOLA_CMP
            {
                lo
            } else {
                let nat_local = (natural_abs - origin) as usize;
                let lo_local = (lo - origin) as usize;
                let hi_local = (hi - origin) as usize;
                let cmp_len = STREAM_WSOLA_CMP
                    .min(in_frames.saturating_sub(nat_local))
                    .min(in_frames.saturating_sub(hi_local));
                let mut best_local = lo_local;
                let mut best_score = f64::NEG_INFINITY;
                for cand in (lo_local..=hi_local).step_by(2) {
                    let mut dot = 0.0_f64;
                    let mut e1 = 1e-12_f64;
                    let mut e2 = 1e-12_f64;
                    for k in (0..cmp_len).step_by(2) {
                        let a = (self.w_in[(nat_local + k) * 2]
                            + self.w_in[(nat_local + k) * 2 + 1])
                            as f64;
                        let b = (self.w_in[(cand + k) * 2] + self.w_in[(cand + k) * 2 + 1]) as f64;
                        dot += a * b;
                        e1 += a * a;
                        e2 += b * b;
                    }
                    let score = dot / (e1 * e2).sqrt();
                    if score > best_score {
                        best_score = score;
                        best_local = cand;
                    }
                }
                origin + best_local as i64
            };

            let chosen_local = (chosen_abs - origin).max(0) as usize;
            let avail = in_frames.saturating_sub(chosen_local);
            let emit = if self.w_eof {
                STREAM_WSOLA_SYN_HOP.min((target_total - self.w_out_produced) as usize)
            } else {
                STREAM_WSOLA_SYN_HOP
            };
            for i in 0..emit {
                let w = self.hann[i];
                let (sl, sr) = if i < avail {
                    (
                        self.w_in[(chosen_local + i) * 2],
                        self.w_in[(chosen_local + i) * 2 + 1],
                    )
                } else {
                    (0.0, 0.0)
                };
                let ol = self.w_ola_tail[i * 2] + sl * w;
                let or = self.w_ola_tail[i * 2 + 1] + sr * w;
                self.push_wsola_sample(ol, or);
            }
            self.w_out_produced += emit as u64;

            for i in 0..STREAM_WSOLA_SYN_HOP {
                let idx = STREAM_WSOLA_SYN_HOP + i;
                let w = self.hann[idx];
                if idx < avail {
                    self.w_ola_tail[i * 2] = self.w_in[(chosen_local + idx) * 2] * w;
                    self.w_ola_tail[i * 2 + 1] = self.w_in[(chosen_local + idx) * 2 + 1] * w;
                } else {
                    self.w_ola_tail[i * 2] = 0.0;
                    self.w_ola_tail[i * 2 + 1] = 0.0;
                }
            }
            self.w_prev_chosen = chosen_abs;

            let next_ideal = (self.w_out_produced as f64 * self.wsola_rate).round() as i64;
            let keep_from = (next_ideal - STREAM_WSOLA_TOLERANCE as i64)
                .min(self.w_prev_chosen + STREAM_WSOLA_SYN_HOP as i64)
                .max(origin);
            let drop_frames = (keep_from - origin) as usize;
            if drop_frames >= 2048 && drop_frames <= in_frames {
                self.w_in.drain(..drop_frames * 2);
                self.w_in_origin += drop_frames as u64;
            }
        }
    }

    fn pump_resample(&mut self) {
        let in_frames = self.r_in.len() / 2;
        if in_frames == 0 {
            return;
        }
        let last_abs = self.r_in_origin + in_frames as i64 - 1;
        let max_local = (in_frames - 1) as i64;
        loop {
            let idx = self.r_pos.floor() as i64;
            if !self.r_eof && idx + 2 > last_abs {
                break;
            }
            if self.r_eof && self.r_pos > last_abs as f64 + 1e-9 {
                break;
            }
            let t = self.r_pos - idx as f64;
            for ch in 0..2 {
                let sample = |abs_i: i64| -> f64 {
                    let local = (abs_i - self.r_in_origin).clamp(0, max_local) as usize;
                    self.r_in[local * 2 + ch] as f64
                };
                let y0 = sample(idx - 1);
                let y1 = sample(idx);
                let y2 = sample(idx + 1);
                let y3 = sample(idx + 2);
                let c0 = y1;
                let c1 = 0.5 * (y2 - y0);
                let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
                let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
                let v = ((c3 * t + c2) * t + c1) * t + c0;
                self.out.push(v as f32);
            }
            self.r_pos += self.pitch_ratio;
        }
        let keep_from = (self.r_pos.floor() as i64 - 2).max(self.r_in_origin);
        let drop_frames = (keep_from - self.r_in_origin) as usize;
        if drop_frames >= 2048 && drop_frames < in_frames {
            self.r_in.drain(..drop_frames * 2);
            self.r_in_origin += drop_frames as i64;
        }
    }
}

fn resample_cubic_hermite(input: &[f32], step: f64, target_frames: usize) -> Vec<f32> {
    let in_frames = input.len() / 2;
    if in_frames == 0 || target_frames == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(target_frames * 2);
    let max_idx = (in_frames - 1) as isize;
    let sample_at = |idx: isize, ch: usize| -> f64 {
        let i = idx.clamp(0, max_idx) as usize;
        input[i * 2 + ch] as f64
    };
    for i in 0..target_frames {
        let pos = (i as f64) * step;
        let idx = pos.floor() as isize;
        let t = pos - idx as f64;
        for ch in 0..2 {
            let y0 = sample_at(idx - 1, ch);
            let y1 = sample_at(idx, ch);
            let y2 = sample_at(idx + 1, ch);
            let y3 = sample_at(idx + 2, ch);
            let c0 = y1;
            let c1 = 0.5 * (y2 - y0);
            let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
            let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
            let v = ((c3 * t + c2) * t + c1) * t + c0;
            out.push(v as f32);
        }
    }
    out
}

#[inline]
pub fn equal_power_gains(progress: f64) -> (f64, f64) {
    let t = progress.clamp(0.0, 1.0);
    let angle = t * (PI * 0.5);
    (angle.cos(), angle.sin())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn sine_stereo(freq_hz: f64, frames: usize, amp: f32) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (amp as f64 * (TAU * freq_hz * (i as f64 / DSP_SAMPLE_RATE)).sin()) as f32;
            out.push(v);
            out.push(v);
        }
        out
    }

    fn rms(samples: &[f32]) -> f64 {
        if samples.is_empty() {
            return 0.0;
        }
        let sum: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
        (sum / samples.len() as f64).sqrt()
    }

    fn dominant_freq_hz(samples: &[f32]) -> f64 {
        let frames = samples.len() / 2;
        let skip = frames / 8;
        let end = frames - skip;
        let mut crossings = 0usize;
        for i in (skip + 1)..end {
            let prev = samples[(i - 1) * 2];
            let curr = samples[i * 2];
            if (prev <= 0.0 && curr > 0.0) || (prev >= 0.0 && curr < 0.0) {
                crossings += 1;
            }
        }
        let duration = (end - skip) as f64 / DSP_SAMPLE_RATE;
        (crossings as f64 / 2.0) / duration
    }

    #[test]
    fn eq_high_pass_attenuates_low_frequency() {
        let eq = AudioEqSettings {
            enabled: true,
            low_cut_enabled: true,
            low_cut_freq_hz: 150.0,
            low_cut_slope_db: 24,
            ..Default::default()
        };
        let mut low = sine_stereo(40.0, 24_000, 0.8);
        let mut high = sine_stereo(2_000.0, 24_000, 0.8);
        let mut proc = EqProcessor::new(&eq, DSP_SAMPLE_RATE);
        proc.process_interleaved(&mut low);
        proc.reset();
        proc.process_interleaved(&mut high);

        let low_rms = rms(&low[12_000..]);
        let high_rms = rms(&high[12_000..]);
        assert!(
            low_rms < 0.08,
            "40 Hz should be heavily attenuated: {low_rms}"
        );
        assert!((high_rms - 0.8 * std::f64::consts::FRAC_1_SQRT_2).abs() < 0.05);
    }

    #[test]
    fn eq_peaking_boosts_target_band() {
        let eq = AudioEqSettings {
            enabled: true,
            low_mid_enabled: true,
            low_mid_type: EqBandType::Peaking,
            low_mid_freq_hz: 1_000.0,
            low_mid_gain_db: 6.0,
            low_mid_q: 2.0,
            ..Default::default()
        };
        let mut sig = sine_stereo(1_000.0, 24_000, 0.25);
        let before = rms(&sig[12_000..]);
        EqProcessor::new(&eq, DSP_SAMPLE_RATE).process_interleaved(&mut sig);
        let after = rms(&sig[12_000..]);
        let boost_db = 20.0 * (after / before).log10();
        assert!((boost_db - 6.0).abs() < 0.5, "got {boost_db} dB boost");
    }

    #[test]
    fn wsola_doubles_length_and_preserves_pitch() {
        let src = sine_stereo(440.0, 24_000, 0.6);
        let stretched = stretch_and_pitch_stereo(&src, 0.5, 0.0);
        assert_eq!(stretched.len() / 2, 48_000);
        let freq = dominant_freq_hz(&stretched);
        assert!((freq - 440.0).abs() < 25.0, "freq drifted to {freq}");
    }

    #[test]
    fn pitch_shifter_raises_octave_preserving_duration() {
        let src = sine_stereo(220.0, 24_000, 0.6);
        let shifted = stretch_and_pitch_stereo(&src, 1.0, 12.0);
        assert_eq!(shifted.len() / 2, 24_000);
        let freq = dominant_freq_hz(&shifted);
        assert!((freq - 440.0).abs() < 35.0, "expected ~440 Hz, got {freq}");
    }

    #[test]
    fn ducking_and_reverse_behave_cleanly() {
        let settings = AudioDuckingSettings {
            enabled: true,
            target_gain_db: -12.0,
            threshold_db: -20.0,
            attack_ms: 5.0,
            release_ms: 50.0,
            trigger_track_ids: vec!["vo".into()],
        };
        let mut env = DuckingEnvelope::new(&settings, DSP_SAMPLE_RATE);
        let mut g = 1.0;
        for _ in 0..4_800 {
            g = env.step(0.5);
        }
        assert!((g - 10f64.powf(-12.0 / 20.0)).abs() < 0.02, "duck gain {g}");
        for _ in 0..24_000 {
            g = env.step(0.0);
        }
        assert!((g - 1.0).abs() < 0.02, "released gain {g}");

        let mut pair = vec![1.0_f32, 2.0, 3.0, 4.0, 5.0, 6.0];
        reverse_stereo(&mut pair);
        assert_eq!(pair, vec![5.0, 6.0, 3.0, 4.0, 1.0, 2.0]);
    }

    #[test]
    fn wsola_has_no_zero_click_at_sample_zero_and_handles_short_blocks() {
        // Constant DC signal must stay ~0.5 from sample 0 onward (no hann[0]==0 zero dropout).
        let dc = vec![0.5_f32; 512 * 2];
        let stretched = stretch_and_pitch_stereo(&dc, 0.5, 0.0);
        assert!(
            (stretched[0] - 0.5).abs() < 0.05 && (stretched[1] - 0.5).abs() < 0.05,
            "sample 0 dropped out to ({}, {}), expected ~0.5",
            stretched[0],
            stretched[1]
        );
        let min_abs = stretched
            .iter()
            .copied()
            .fold(f32::INFINITY, |a, b| a.min(b.abs()));
        assert!(
            min_abs > 0.4,
            "DC stretch had amplitude dropout down to {min_abs}"
        );

        // Short input (160 frames): win must be <= in_frames/2 (80), not in_frames (160).
        let short_dc = vec![0.5_f32; 160 * 2];
        let short_out = stretch_and_pitch_stereo(&short_dc, 0.5, 0.0);
        assert_eq!(short_out.len() / 2, 320);
        assert!(
            (short_out[0] - 0.5).abs() < 0.05,
            "short block sample 0 dropped out: {}",
            short_out[0]
        );
    }
}
