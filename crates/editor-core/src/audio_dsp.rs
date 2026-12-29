use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

mod clip;
mod time_pitch;
pub use clip::{
    AudioDuckingSettings, AudioEqSettings, Biquad, BiquadCoeffs, DuckingEnvelope, EqProcessor,
};
pub use time_pitch::{StreamingTimePitch, reverse_stereo, stretch_and_pitch_stereo};

pub const DSP_SAMPLE_RATE: f64 = 48_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EqBandType {
    #[serde(alias = "lowShelf")]
    LowShelf,
    Peaking,
    #[serde(alias = "highShelf")]
    HighShelf,
    #[serde(alias = "highPass")]
    HighPass,
    #[serde(alias = "lowPass")]
    LowPass,
    #[serde(alias = "bandPass")]
    BandPass,
    Notch,
}

impl EqBandType {
    pub fn parse(s: &str, default: Self) -> Self {
        match s {
            "low-shelf" | "lowShelf" => Self::LowShelf,
            "peaking" => Self::Peaking,
            "high-shelf" | "highShelf" => Self::HighShelf,
            "high-pass" | "highPass" => Self::HighPass,
            "low-pass" | "lowPass" => Self::LowPass,
            "band-pass" | "bandPass" => Self::BandPass,
            "notch" => Self::Notch,
            _ => default,
        }
    }
}

#[inline]
pub fn equal_power_gains(progress: f64) -> (f64, f64) {
    let t = progress.clamp(0.0, 1.0);
    let angle = t * (PI * 0.5);
    (angle.cos(), angle.sin())
}

/// Maximum parametric EQ bands in a channel strip.
pub const MAX_PARAMETRIC_EQ_BANDS: usize = 8;

/// Built-in real-time channel-strip DSP processor identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DspProcessorKind {
    VoiceIsolation,
    NoiseGate,
    DeEsser,
    ParametricEq,
    Compressor,
    LoudnessNormalizer,
    Limiter,
}

/// Canonical studio channel-strip processing order.
pub const DEFAULT_DSP_ORDER: [DspProcessorKind; 7] = [
    DspProcessorKind::VoiceIsolation,
    DspProcessorKind::NoiseGate,
    DspProcessorKind::DeEsser,
    DspProcessorKind::ParametricEq,
    DspProcessorKind::Compressor,
    DspProcessorKind::LoudnessNormalizer,
    DspProcessorKind::Limiter,
];

/// Ensure `order` contains each processor kind once, preserving user ordering for listed items
/// and appending any missing processors in canonical order.
pub fn normalize_dsp_order(order: &[DspProcessorKind]) -> Vec<DspProcessorKind> {
    let mut out = Vec::with_capacity(DEFAULT_DSP_ORDER.len());
    for &kind in order {
        if !out.contains(&kind) {
            out.push(kind);
        }
    }
    for kind in DEFAULT_DSP_ORDER {
        if !out.contains(&kind) {
            out.push(kind);
        }
    }
    out
}

fn clamp_finite(value: f64, lo: f64, hi: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(lo, hi)
    } else {
        fallback
    }
}

/// Local real-time voice isolation & dialogue denoise configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VoiceIsolationConfig {
    #[serde(default)]
    pub enabled: bool,
    /// One-knob isolation strength in `0.0..=1.0`.
    #[serde(default)]
    pub amount: f64,
}

impl Default for VoiceIsolationConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            amount: 0.0,
        }
    }
}

impl VoiceIsolationConfig {
    pub fn sanitize(&mut self) {
        self.amount = clamp_finite(self.amount, 0.0, 1.0, 0.0);
    }

    pub fn is_active(&self) -> bool {
        self.enabled && self.amount > 1e-4
    }
}

/// One band of the channel-strip parametric EQ.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ParametricEqBandConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_peaking")]
    pub kind: EqBandType,
    #[serde(default = "default_band_freq")]
    pub freq_hz: f64,
    #[serde(default)]
    pub gain_db: f64,
    #[serde(default = "default_band_q")]
    pub q: f64,
}

fn default_true() -> bool {
    true
}

fn default_peaking() -> EqBandType {
    EqBandType::Peaking
}

fn default_band_freq() -> f64 {
    1_000.0
}

fn default_band_q() -> f64 {
    1.0
}

impl ParametricEqBandConfig {
    pub fn sanitize(&mut self) {
        self.freq_hz = clamp_finite(self.freq_hz, 20.0, 20_000.0, 1_000.0);
        self.gain_db = clamp_finite(self.gain_db, -24.0, 24.0, 0.0);
        self.q = clamp_finite(self.q, 0.1, 18.0, 1.0);
    }

    pub fn is_non_flat(&self) -> bool {
        if !self.enabled {
            return false;
        }
        match self.kind {
            EqBandType::HighPass
            | EqBandType::LowPass
            | EqBandType::BandPass
            | EqBandType::Notch => true,
            EqBandType::LowShelf | EqBandType::Peaking | EqBandType::HighShelf => {
                self.gain_db.abs() > 1e-4
            }
        }
    }
}

/// Multi-band channel-strip parametric EQ configuration (6 default bands: HPF, Low Shelf,
/// 3 Peaking Bells, High Shelf).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ParametricEqConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub output_gain_db: f64,
    #[serde(default = "default_parametric_eq_bands")]
    pub bands: Vec<ParametricEqBandConfig>,
}

pub fn default_parametric_eq_bands() -> Vec<ParametricEqBandConfig> {
    vec![
        ParametricEqBandConfig {
            enabled: false,
            kind: EqBandType::HighPass,
            freq_hz: 80.0,
            gain_db: 0.0,
            q: 0.707,
        },
        ParametricEqBandConfig {
            enabled: true,
            kind: EqBandType::LowShelf,
            freq_hz: 120.0,
            gain_db: 0.0,
            q: 0.707,
        },
        ParametricEqBandConfig {
            enabled: true,
            kind: EqBandType::Peaking,
            freq_hz: 400.0,
            gain_db: 0.0,
            q: 1.0,
        },
        ParametricEqBandConfig {
            enabled: true,
            kind: EqBandType::Peaking,
            freq_hz: 1_500.0,
            gain_db: 0.0,
            q: 1.0,
        },
        ParametricEqBandConfig {
            enabled: true,
            kind: EqBandType::Peaking,
            freq_hz: 4_000.0,
            gain_db: 0.0,
            q: 1.0,
        },
        ParametricEqBandConfig {
            enabled: true,
            kind: EqBandType::HighShelf,
            freq_hz: 10_000.0,
            gain_db: 0.0,
            q: 0.707,
        },
    ]
}

impl Default for ParametricEqConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            output_gain_db: 0.0,
            bands: default_parametric_eq_bands(),
        }
    }
}

impl ParametricEqConfig {
    pub fn sanitize(&mut self) {
        self.output_gain_db = clamp_finite(self.output_gain_db, -24.0, 24.0, 0.0);
        if self.bands.is_empty() {
            self.bands = default_parametric_eq_bands();
        }
        self.bands.truncate(MAX_PARAMETRIC_EQ_BANDS);
        for band in &mut self.bands {
            band.sanitize();
        }
    }

    pub fn is_active(&self) -> bool {
        self.enabled
            && (self.output_gain_db.abs() > 1e-4
                || self.bands.iter().any(ParametricEqBandConfig::is_non_flat))
    }
}

/// Channel-strip dynamics compressor with optional sidechain routing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompressorConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_comp_threshold")]
    pub threshold_db: f64,
    #[serde(default = "default_comp_ratio")]
    pub ratio: f64,
    #[serde(default = "default_comp_attack")]
    pub attack_ms: f64,
    #[serde(default = "default_comp_release")]
    pub release_ms: f64,
    #[serde(default = "default_comp_knee")]
    pub knee_db: f64,
    #[serde(default)]
    pub makeup_gain_db: f64,
    /// Optional strip id (root track or submix bus) used as the external sidechain detector key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidechain_strip_id: Option<String>,
}

fn default_comp_threshold() -> f64 {
    -18.0
}
fn default_comp_ratio() -> f64 {
    4.0
}
fn default_comp_attack() -> f64 {
    10.0
}
fn default_comp_release() -> f64 {
    120.0
}
fn default_comp_knee() -> f64 {
    3.0
}

impl Default for CompressorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_db: default_comp_threshold(),
            ratio: default_comp_ratio(),
            attack_ms: default_comp_attack(),
            release_ms: default_comp_release(),
            knee_db: default_comp_knee(),
            makeup_gain_db: 0.0,
            sidechain_strip_id: None,
        }
    }
}

impl CompressorConfig {
    pub fn sanitize(&mut self) {
        self.threshold_db = clamp_finite(self.threshold_db, -60.0, 0.0, default_comp_threshold());
        self.ratio = clamp_finite(self.ratio, 1.0, 20.0, default_comp_ratio());
        self.attack_ms = clamp_finite(self.attack_ms, 0.1, 200.0, default_comp_attack());
        self.release_ms = clamp_finite(self.release_ms, 10.0, 2_000.0, default_comp_release());
        self.knee_db = clamp_finite(self.knee_db, 0.0, 24.0, default_comp_knee());
        self.makeup_gain_db = clamp_finite(self.makeup_gain_db, -12.0, 24.0, 0.0);
        if self
            .sidechain_strip_id
            .as_deref()
            .is_some_and(|s| s.trim().is_empty())
        {
            self.sidechain_strip_id = None;
        }
    }
}

/// 4x oversampled true-peak brickwall lookahead limiter configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LimiterConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_limiter_ceiling")]
    pub ceiling_dbtp: f64,
    #[serde(default = "default_limiter_release")]
    pub release_ms: f64,
    #[serde(default = "default_limiter_lookahead")]
    pub lookahead_ms: f64,
}

fn default_limiter_ceiling() -> f64 {
    -1.0
}
fn default_limiter_release() -> f64 {
    50.0
}
fn default_limiter_lookahead() -> f64 {
    5.0
}

impl Default for LimiterConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            ceiling_dbtp: default_limiter_ceiling(),
            release_ms: default_limiter_release(),
            lookahead_ms: default_limiter_lookahead(),
        }
    }
}

impl LimiterConfig {
    pub fn sanitize(&mut self) {
        self.ceiling_dbtp = clamp_finite(self.ceiling_dbtp, -12.0, 0.0, default_limiter_ceiling());
        self.release_ms = clamp_finite(self.release_ms, 10.0, 1_000.0, default_limiter_release());
        self.lookahead_ms = clamp_finite(self.lookahead_ms, 0.5, 10.0, default_limiter_lookahead());
    }
}

/// Channel-strip noise gate with hysteresis and hold time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NoiseGateConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_gate_threshold")]
    pub threshold_db: f64,
    /// Maximum attenuation applied when closed (in dB, e.g. -40 dB).
    #[serde(default = "default_gate_range")]
    pub range_db: f64,
    #[serde(default = "default_gate_attack")]
    pub attack_ms: f64,
    #[serde(default = "default_gate_hold")]
    pub hold_ms: f64,
    #[serde(default = "default_gate_release")]
    pub release_ms: f64,
    /// Close threshold sits `hysteresis_db` below `threshold_db`.
    #[serde(default = "default_gate_hysteresis")]
    pub hysteresis_db: f64,
}

fn default_gate_threshold() -> f64 {
    -40.0
}
fn default_gate_range() -> f64 {
    -40.0
}
fn default_gate_attack() -> f64 {
    2.0
}
fn default_gate_hold() -> f64 {
    50.0
}
fn default_gate_release() -> f64 {
    150.0
}
fn default_gate_hysteresis() -> f64 {
    4.0
}

impl Default for NoiseGateConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_db: default_gate_threshold(),
            range_db: default_gate_range(),
            attack_ms: default_gate_attack(),
            hold_ms: default_gate_hold(),
            release_ms: default_gate_release(),
            hysteresis_db: default_gate_hysteresis(),
        }
    }
}

impl NoiseGateConfig {
    pub fn sanitize(&mut self) {
        self.threshold_db = clamp_finite(self.threshold_db, -80.0, 0.0, default_gate_threshold());
        self.range_db = clamp_finite(self.range_db, -80.0, 0.0, default_gate_range());
        self.attack_ms = clamp_finite(self.attack_ms, 0.1, 100.0, default_gate_attack());
        self.hold_ms = clamp_finite(self.hold_ms, 0.0, 1_000.0, default_gate_hold());
        self.release_ms = clamp_finite(self.release_ms, 5.0, 2_000.0, default_gate_release());
        self.hysteresis_db = clamp_finite(self.hysteresis_db, 0.0, 24.0, default_gate_hysteresis());
    }
}

/// Split-band high-frequency sibilance de-esser configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeEsserConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_deesser_freq")]
    pub frequency_hz: f64,
    #[serde(default = "default_deesser_q")]
    pub q: f64,
    #[serde(default = "default_deesser_threshold")]
    pub threshold_db: f64,
    #[serde(default = "default_deesser_max_reduction")]
    pub max_reduction_db: f64,
    #[serde(default = "default_deesser_attack")]
    pub attack_ms: f64,
    #[serde(default = "default_deesser_release")]
    pub release_ms: f64,
}

fn default_deesser_freq() -> f64 {
    6_500.0
}
fn default_deesser_q() -> f64 {
    2.0
}
fn default_deesser_threshold() -> f64 {
    -24.0
}
fn default_deesser_max_reduction() -> f64 {
    12.0
}
fn default_deesser_attack() -> f64 {
    1.0
}
fn default_deesser_release() -> f64 {
    60.0
}

impl Default for DeEsserConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            frequency_hz: default_deesser_freq(),
            q: default_deesser_q(),
            threshold_db: default_deesser_threshold(),
            max_reduction_db: default_deesser_max_reduction(),
            attack_ms: default_deesser_attack(),
            release_ms: default_deesser_release(),
        }
    }
}

impl DeEsserConfig {
    pub fn sanitize(&mut self) {
        self.frequency_hz =
            clamp_finite(self.frequency_hz, 2_000.0, 14_000.0, default_deesser_freq());
        self.q = clamp_finite(self.q, 0.5, 10.0, default_deesser_q());
        self.threshold_db =
            clamp_finite(self.threshold_db, -60.0, 0.0, default_deesser_threshold());
        self.max_reduction_db = clamp_finite(
            self.max_reduction_db,
            0.0,
            24.0,
            default_deesser_max_reduction(),
        );
        self.attack_ms = clamp_finite(self.attack_ms, 0.1, 50.0, default_deesser_attack());
        self.release_ms = clamp_finite(self.release_ms, 5.0, 500.0, default_deesser_release());
    }
}

/// Integrated LUFS loudness normalizer with true-peak ceiling guard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LoudnessNormalizerConfig {
    #[serde(default)]
    pub enabled: bool,
    /// Target integrated loudness in LUFS (e.g. -14, -16, -23).
    #[serde(default = "default_target_lufs")]
    pub target_lufs: f64,
    /// True-peak guard ceiling in dBTP.
    #[serde(default = "default_limiter_ceiling")]
    pub true_peak_limit_dbtp: f64,
    /// Optional offline/clip-level measured integrated loudness (LUFS). When present, exact
    /// gain compensation `(target_lufs - measured_lufs)` is applied with true-peak guarding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_lufs: Option<f64>,
}

fn default_target_lufs() -> f64 {
    -14.0
}

impl Default for LoudnessNormalizerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            target_lufs: default_target_lufs(),
            true_peak_limit_dbtp: default_limiter_ceiling(),
            measured_lufs: None,
        }
    }
}

impl LoudnessNormalizerConfig {
    pub fn sanitize(&mut self) {
        self.target_lufs = clamp_finite(self.target_lufs, -36.0, -5.0, default_target_lufs());
        self.true_peak_limit_dbtp = clamp_finite(
            self.true_peak_limit_dbtp,
            -6.0,
            0.0,
            default_limiter_ceiling(),
        );
        self.measured_lufs = self
            .measured_lufs
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(-70.0, 6.0));
    }

    /// Compensation gain in dB when `measured_lufs` is known.
    pub fn static_compensation_db(&self) -> Option<f64> {
        let measured = self.measured_lufs?;
        Some((self.target_lufs - measured).clamp(-24.0, 24.0))
    }
}

/// Complete real-time channel-strip DSP rack attached to a root track or submix bus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChannelStripDsp {
    #[serde(default)]
    pub bypass: bool,
    #[serde(default = "default_dsp_order_vec")]
    pub order: Vec<DspProcessorKind>,
    #[serde(default)]
    pub voice_isolation: VoiceIsolationConfig,
    #[serde(default)]
    pub parametric_eq: ParametricEqConfig,
    #[serde(default)]
    pub compressor: CompressorConfig,
    #[serde(default)]
    pub limiter: LimiterConfig,
    #[serde(default)]
    pub noise_gate: NoiseGateConfig,
    #[serde(default)]
    pub de_esser: DeEsserConfig,
    #[serde(default)]
    pub loudness_normalizer: LoudnessNormalizerConfig,
}

fn default_dsp_order_vec() -> Vec<DspProcessorKind> {
    DEFAULT_DSP_ORDER.to_vec()
}

impl Default for ChannelStripDsp {
    fn default() -> Self {
        Self {
            bypass: false,
            order: default_dsp_order_vec(),
            voice_isolation: VoiceIsolationConfig::default(),
            parametric_eq: ParametricEqConfig::default(),
            compressor: CompressorConfig::default(),
            limiter: LimiterConfig::default(),
            noise_gate: NoiseGateConfig::default(),
            de_esser: DeEsserConfig::default(),
            loudness_normalizer: LoudnessNormalizerConfig::default(),
        }
    }
}

impl ChannelStripDsp {
    pub fn sanitize(&mut self) {
        self.order = normalize_dsp_order(&self.order);
        self.voice_isolation.sanitize();
        self.parametric_eq.sanitize();
        self.compressor.sanitize();
        self.limiter.sanitize();
        self.noise_gate.sanitize();
        self.de_esser.sanitize();
        self.loudness_normalizer.sanitize();
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn is_active(&self) -> bool {
        !self.bypass
            && (self.voice_isolation.is_active()
                || self.parametric_eq.is_active()
                || self.compressor.enabled
                || self.limiter.enabled
                || self.noise_gate.enabled
                || self.de_esser.enabled
                || self.loudness_normalizer.enabled)
    }

    pub fn set_processor_enabled(&mut self, kind: DspProcessorKind, enabled: bool) {
        match kind {
            DspProcessorKind::VoiceIsolation => self.voice_isolation.enabled = enabled,
            DspProcessorKind::NoiseGate => self.noise_gate.enabled = enabled,
            DspProcessorKind::DeEsser => self.de_esser.enabled = enabled,
            DspProcessorKind::ParametricEq => self.parametric_eq.enabled = enabled,
            DspProcessorKind::Compressor => self.compressor.enabled = enabled,
            DspProcessorKind::LoudnessNormalizer => self.loudness_normalizer.enabled = enabled,
            DspProcessorKind::Limiter => self.limiter.enabled = enabled,
        }
    }

    pub fn apply_patch(&mut self, patch: &ChannelStripDspPatch) {
        if let Some(bypass) = patch.bypass {
            self.bypass = bypass;
        }
        if let Some(order) = &patch.order {
            self.order = normalize_dsp_order(order);
        }
        if let Some(vi) = &patch.voice_isolation {
            self.voice_isolation = vi.clone();
        }
        if let Some(eq) = &patch.parametric_eq {
            self.parametric_eq = eq.clone();
        }
        if let Some(comp) = &patch.compressor {
            self.compressor = comp.clone();
        }
        if let Some(lim) = &patch.limiter {
            self.limiter = lim.clone();
        }
        if let Some(gate) = &patch.noise_gate {
            self.noise_gate = gate.clone();
        }
        if let Some(de) = &patch.de_esser {
            self.de_esser = de.clone();
        }
        if let Some(ln) = &patch.loudness_normalizer {
            self.loudness_normalizer = ln.clone();
        }
        self.sanitize();
    }
}

/// Partial update patch for [`ChannelStripDsp`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChannelStripDspPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bypass: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<DspProcessorKind>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_isolation: Option<VoiceIsolationConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parametric_eq: Option<ParametricEqConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compressor: Option<CompressorConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limiter: Option<LimiterConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noise_gate: Option<NoiseGateConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub de_esser: Option<DeEsserConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loudness_normalizer: Option<LoudnessNormalizerConfig>,
}

#[cfg(test)]
mod tests;
