//! Real-time channel-strip audio DSP suite and local voice isolation.
//!
//! All seven processors are pre-allocated once when a [`ChannelStripProcessor`] is created so
//! [`ChannelStripProcessor::process_block`] executes with zero heap allocations inside the
//! real-time audio mixing loop (`BLOCK_FRAMES = 512`).

pub mod compressor;
pub mod de_esser;
pub mod limiter;
pub mod loudness_norm;
pub mod noise_gate;
pub mod parametric_eq;
pub mod voice_isolation;

use compressor::CompressorProcessor;
use de_esser::DeEsserProcessor;
use editor_core::audio_dsp::{ChannelStripDsp, DEFAULT_DSP_ORDER, DspProcessorKind};
use limiter::LimiterProcessor;
use loudness_norm::LoudnessNormalizerProcessor;
use noise_gate::NoiseGateProcessor;
use parametric_eq::ParametricEqProcessor;
use voice_isolation::VoiceIsolationProcessor;

pub use compressor::static_gain_reduction_db;
pub use loudness_norm::{LoudnessMeasurement, measure_loudness};

const NUM_PROCESSORS: usize = DEFAULT_DSP_ORDER.len();

/// Pre-allocated channel-strip DSP processor rack for one mixer strip (root track or submix bus).
pub struct ChannelStripProcessor {
    bypass: bool,
    order: [DspProcessorKind; NUM_PROCESSORS],
    voice_isolation: VoiceIsolationProcessor,
    parametric_eq: ParametricEqProcessor,
    compressor: CompressorProcessor,
    limiter: LimiterProcessor,
    noise_gate: NoiseGateProcessor,
    de_esser: DeEsserProcessor,
    loudness_normalizer: LoudnessNormalizerProcessor,
}

impl ChannelStripProcessor {
    pub fn new(sample_rate: f64) -> Self {
        Self {
            bypass: false,
            order: DEFAULT_DSP_ORDER,
            voice_isolation: VoiceIsolationProcessor::new(sample_rate),
            parametric_eq: ParametricEqProcessor::new(sample_rate),
            compressor: CompressorProcessor::new(sample_rate),
            limiter: LimiterProcessor::new(sample_rate),
            noise_gate: NoiseGateProcessor::new(sample_rate),
            de_esser: DeEsserProcessor::new(sample_rate),
            loudness_normalizer: LoudnessNormalizerProcessor::new(sample_rate),
        }
    }

    /// Update all processor parameters in place with zero heap allocations.
    pub fn update_config(&mut self, cfg: &ChannelStripDsp) {
        self.bypass = cfg.bypass;
        let mut idx = 0;
        for &kind in &cfg.order {
            if idx < NUM_PROCESSORS && !self.order[..idx].contains(&kind) {
                self.order[idx] = kind;
                idx += 1;
            }
        }
        for kind in DEFAULT_DSP_ORDER {
            if idx < NUM_PROCESSORS && !self.order[..idx].contains(&kind) {
                self.order[idx] = kind;
                idx += 1;
            }
        }
        self.voice_isolation.update(&cfg.voice_isolation);
        self.parametric_eq.update(&cfg.parametric_eq);
        self.compressor.update(&cfg.compressor);
        self.limiter.update(&cfg.limiter);
        self.noise_gate.update(&cfg.noise_gate);
        self.de_esser.update(&cfg.de_esser);
        self.loudness_normalizer.update(&cfg.loudness_normalizer);
    }

    pub fn reset(&mut self) {
        self.voice_isolation.reset();
        self.parametric_eq.reset();
        self.compressor.reset();
        self.limiter.reset();
        self.noise_gate.reset();
        self.de_esser.reset();
        self.loudness_normalizer.reset();
    }

    pub fn is_active(&self) -> bool {
        !self.bypass
            && (self.voice_isolation.is_active()
                || self.parametric_eq.is_active()
                || self.compressor.is_active()
                || self.limiter.is_active()
                || self.noise_gate.is_active()
                || self.de_esser.is_active()
                || self.loudness_normalizer.is_active())
    }

    /// Total algorithmic latency in samples introduced by active channel-strip DSP processors
    /// (Voice Isolation: 256, Limiter lookahead: 24..=496, Loudness Normalizer: 240 at 48 kHz).
    pub fn latency_samples(&self) -> u32 {
        if self.bypass {
            return 0;
        }
        let total = self
            .voice_isolation
            .latency_samples()
            .saturating_add(self.limiter.latency_samples())
            .saturating_add(self.loudness_normalizer.latency_samples());
        u32::try_from(total).unwrap_or(u32::MAX)
    }

    /// Live compressor gain reduction in dB (`>= 0.0`) from the most recent block.
    pub fn compressor_gain_reduction_db(&self) -> f64 {
        if self.bypass {
            0.0
        } else {
            self.compressor.gain_reduction_db()
        }
    }

    /// Live brickwall limiter gain reduction in dB (`>= 0.0`) from the most recent block.
    pub fn limiter_gain_reduction_db(&self) -> f64 {
        if self.bypass {
            0.0
        } else {
            self.limiter.gain_reduction_db()
        }
    }

    /// Combined dynamics gain reduction meter value (dB, `>= 0.0`) reported in strip telemetry.
    pub fn gain_reduction_db(&self) -> f64 {
        if self.bypass {
            0.0
        } else {
            self.compressor
                .gain_reduction_db()
                .max(self.limiter.gain_reduction_db())
        }
    }

    /// Process one interleaved stereo block in place with zero heap allocations.
    pub fn process_block(&mut self, interleaved: &mut [f64], sidechain: Option<&[f64]>) {
        if !self.is_active() {
            return;
        }
        let order = self.order;
        for kind in order {
            match kind {
                DspProcessorKind::VoiceIsolation => {
                    self.voice_isolation.process_block(interleaved);
                }
                DspProcessorKind::NoiseGate => {
                    self.noise_gate.process_block(interleaved);
                }
                DspProcessorKind::DeEsser => {
                    self.de_esser.process_block(interleaved);
                }
                DspProcessorKind::ParametricEq => {
                    self.parametric_eq.process_block(interleaved);
                }
                DspProcessorKind::Compressor => {
                    self.compressor.process_block(interleaved, sidechain);
                }
                DspProcessorKind::LoudnessNormalizer => {
                    self.loudness_normalizer.process_block(interleaved);
                }
                DspProcessorKind::Limiter => {
                    self.limiter.process_block(interleaved);
                }
            }
        }
    }
}
