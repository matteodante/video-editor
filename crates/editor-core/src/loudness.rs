//! Loudness and true-peak metering after ITU-R BS.1770-5 (11/2023) with the EBU Tech 3341 'EBU Mode'
//! time scales.
//!
//! Covered:
//! - **Annex 1**, the objective loudness algorithm for up to five main channels: the two-stage
//!   K-weighting with the 48 kHz coefficients of Tables 1 and 2, the mean square per channel, the
//!   channel weights of Table 3 (callers pass them; LFE weighs 0), 400 ms gating blocks with 75 %
//!   overlap, the -70 LKFS absolute gate and the -10 LU relative gate.
//! - **Annex 2**, true-peak: 4x oversampling through the annex's 48-order, 4-phase interpolating FIR,
//!   absolute value, dB TP. The arithmetic is floating point, so the annex's 12.04 dB attenuation and
//!   make-up gain are not needed.
//! - EBU Tech 3341: momentary (sliding 0.4 s rectangular window, ungated), short-term (sliding 3 s
//!   rectangular window, ungated), integrated (BS.1770 gating), and the maxima of momentary and
//!   short-term, reset with the integrated measurement. Windows slide in 100 ms steps (the gating-block
//!   step), which meets Tech 3341's 10 Hz update rate.
//!
//! Not covered: Annex 3 (more than five channels, BS.2051 layouts), Annex 4 (object-based audio), and
//! EBU Tech 3342 loudness range. The meter runs at 48 kHz only, the rate the annexes' coefficients are
//! given for and the mix rate of this engine.
//!
//! The meter allocates once, when it is made; `push_interleaved` never allocates.

pub const LOUDNESS_RATE: u32 = 48_000;
pub const MAX_CHANNELS: usize = 8;

/// Gating-block step: 100 ms (400 ms blocks overlapping by 75 %).
const STEP_SAMPLES: usize = LOUDNESS_RATE as usize / 10;
const BLOCK_STEPS: usize = 4;
const SHORT_TERM_STEPS: usize = 30;
const ABSOLUTE_GATE: f64 = -70.0;
const RELATIVE_GATE: f64 = -10.0;
const HISTOGRAM_FLOOR: f64 = ABSOLUTE_GATE;
const HISTOGRAM_STEP: f64 = 0.01;
const HISTOGRAM_BINS: usize = 8_000;

/// BS.1770-5 Annex 1, Table 1: the stage 1 pre-filter (spherical head), 48 kHz.
const STAGE1: Biquad = Biquad::new(
    [
        1.535_124_859_586_97,
        -2.691_696_189_406_38,
        1.198_392_810_852_85,
    ],
    [-1.690_659_293_182_41, 0.732_480_774_215_85],
);
/// BS.1770-5 Annex 1, Table 2: the stage 2 high-pass (RLB weighting), 48 kHz.
const STAGE2: Biquad = Biquad::new(
    [1.0, -2.0, 1.0],
    [-1.990_047_454_833_98, 0.990_072_250_366_21],
);

/// Number of polyphase taps per phase in [`TRUE_PEAK_TAPS`].
pub const TRUE_PEAK_FIR_TAPS: usize = 12;

/// BS.1770-5 Annex 2: the order-48, 4-phase interpolating FIR, one row per tap, one column per phase.
pub const TRUE_PEAK_TAPS: [[f64; 4]; TRUE_PEAK_FIR_TAPS] = [
    [
        0.001_708_984_375,
        -0.029_174_804_687_5,
        -0.018_920_898_437_5,
        -0.008_300_781_25,
    ],
    [
        0.010_986_328_125,
        0.029_296_875,
        0.033_081_054_687_5,
        0.014_892_578_125,
    ],
    [
        -0.019_653_320_312_5,
        -0.051_757_812_5,
        -0.058_227_539_062_5,
        -0.026_611_328_125,
    ],
    [
        0.033_203_125,
        0.089_111_328_125,
        0.101_562_5,
        0.047_607_421_875,
    ],
    [
        -0.059_448_242_187_5,
        -0.166_503_906_25,
        -0.200_317_382_812_5,
        -0.102_294_921_875,
    ],
    [
        0.137_329_101_562_5,
        0.465_087_890_625,
        0.779_785_156_25,
        0.972_167_968_75,
    ],
    [
        0.972_167_968_75,
        0.779_785_156_25,
        0.465_087_890_625,
        0.137_329_101_562_5,
    ],
    [
        -0.102_294_921_875,
        -0.200_317_382_812_5,
        -0.166_503_906_25,
        -0.059_448_242_187_5,
    ],
    [
        0.047_607_421_875,
        0.101_562_5,
        0.089_111_328_125,
        0.033_203_125,
    ],
    [
        -0.026_611_328_125,
        -0.058_227_539_062_5,
        -0.051_757_812_5,
        -0.019_653_320_312_5,
    ],
    [
        0.014_892_578_125,
        0.033_081_054_687_5,
        0.029_296_875,
        0.010_986_328_125,
    ],
    [
        -0.008_300_781_25,
        -0.018_920_898_437_5,
        -0.029_174_804_687_5,
        0.001_708_984_375,
    ],
];

/// BS.1770-5 Annex 1, Table 3 weights for a channel count, in the usual file order (L, R, C, LFE, Ls,
/// Rs for 5.1). `None` above six channels: those layouts need Annex 3, which this meter does not cover.
pub fn weights_for_channels(channels: usize) -> Option<&'static [f64]> {
    match channels {
        1 => Some(&[1.0]),
        2 => Some(&[1.0, 1.0]),
        3 => Some(&[1.0, 1.0, 1.0]),
        5 => Some(&[1.0, 1.0, 1.0, 1.41, 1.41]),
        6 => Some(&[1.0, 1.0, 1.0, 0.0, 1.41, 1.41]),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    const fn new(b: [f64; 3], a: [f64; 2]) -> Self {
        Self { b, a, z: [0.0; 2] }
    }

    fn step(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Bin {
    blocks: u64,
    energy: f64,
}

/// A K-weighted loudness meter for up to [`MAX_CHANNELS`] channels, with optional true-peak.
#[derive(Clone, Debug)]
pub struct LoudnessMeter {
    channels: usize,
    weights: [f64; MAX_CHANNELS],
    filters: [[Biquad; 2]; MAX_CHANNELS],
    step_energy: f64,
    step_fill: usize,
    steps: [f64; SHORT_TERM_STEPS],
    steps_done: u64,
    /// The gated blocks by loudness in 0.01 LU bins, kept as a Fenwick tree indexed from the loudest bin
    /// down (index `HISTOGRAM_BINS - bin`), so adding a block and summing every bin from the threshold up
    /// each take about 13 steps: a meter read every audio block would otherwise sum all 8000 bins.
    above: Box<[Bin]>,
    gated_blocks: u64,
    gated_energy: f64,
    momentary_max: f64,
    short_term_max: f64,
    true_peak: Option<TruePeak>,
}

#[derive(Clone, Debug)]
struct TruePeak {
    history: [[f64; 12]; MAX_CHANNELS],
    at: usize,
    peak: f64,
}

fn loudness_of(mean_square: f64) -> f64 {
    if mean_square > 0.0 {
        -0.691 + 10.0 * mean_square.log10()
    } else {
        f64::NEG_INFINITY
    }
}

impl LoudnessMeter {
    /// A meter for `weights.len()` channels (one to [`MAX_CHANNELS`]; extra weights are ignored, no
    /// weights means one channel of weight 1), interleaved in that order. `true_peak` adds the Annex 2
    /// oversampling, about 48 multiplies a sample per channel.
    pub fn new(weights: &[f64], true_peak: bool) -> Self {
        let given = weights.len().min(MAX_CHANNELS);
        let channels = given.max(1);
        let mut w = [1.0; MAX_CHANNELS];
        w[..given].copy_from_slice(&weights[..given]);
        Self {
            channels,
            weights: w,
            filters: [[STAGE1, STAGE2]; MAX_CHANNELS],
            step_energy: 0.0,
            step_fill: 0,
            steps: [0.0; SHORT_TERM_STEPS],
            steps_done: 0,
            above: vec![Bin::default(); HISTOGRAM_BINS + 1].into_boxed_slice(),
            gated_blocks: 0,
            gated_energy: 0.0,
            momentary_max: f64::NEG_INFINITY,
            short_term_max: f64::NEG_INFINITY,
            true_peak: true_peak.then_some(TruePeak {
                history: [[0.0; 12]; MAX_CHANNELS],
                at: 0,
                peak: 0.0,
            }),
        }
    }

    pub fn stereo(true_peak: bool) -> Self {
        Self::new(&[1.0, 1.0], true_peak)
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Starts every measurement over: windows, filters, the integrated gate, the maxima, the true peak.
    pub fn reset(&mut self) {
        for f in self.filters.iter_mut().flatten() {
            f.z = [0.0; 2];
        }
        self.step_energy = 0.0;
        self.step_fill = 0;
        self.steps = [0.0; SHORT_TERM_STEPS];
        self.steps_done = 0;
        self.above.fill(Bin::default());
        self.gated_blocks = 0;
        self.gated_energy = 0.0;
        self.momentary_max = f64::NEG_INFINITY;
        self.short_term_max = f64::NEG_INFINITY;
        if let Some(tp) = self.true_peak.as_mut() {
            tp.history = [[0.0; 12]; MAX_CHANNELS];
            tp.at = 0;
            tp.peak = 0.0;
        }
    }

    /// Feeds whole frames of `channels()` interleaved samples; a trailing partial frame is ignored.
    pub fn push_interleaved(&mut self, samples: &[f32]) {
        let channels = self.channels;
        for frame in samples.chunks_exact(channels) {
            let mut energy = 0.0;
            for (c, &x) in frame.iter().enumerate() {
                let [s1, s2] = &mut self.filters[c];
                let y = s2.step(s1.step(f64::from(x)));
                energy += self.weights[c] * y * y;
            }
            if let Some(tp) = self.true_peak.as_mut() {
                tp.push(frame);
            }
            self.step_energy += energy;
            self.step_fill += 1;
            if self.step_fill == STEP_SAMPLES {
                self.finish_step();
            }
        }
    }

    fn finish_step(&mut self) {
        let slot = (self.steps_done % SHORT_TERM_STEPS as u64) as usize;
        self.steps[slot] = self.step_energy;
        self.steps_done += 1;
        self.step_energy = 0.0;
        self.step_fill = 0;
        if self.steps_done >= BLOCK_STEPS as u64 {
            let block = self.window_mean_square(BLOCK_STEPS);
            let level = loudness_of(block);
            self.momentary_max = self.momentary_max.max(level);
            if level > ABSOLUTE_GATE {
                let bin =
                    (((level - HISTOGRAM_FLOOR) / HISTOGRAM_STEP) as usize).min(HISTOGRAM_BINS - 1);
                let mut p = HISTOGRAM_BINS - bin;
                while p <= HISTOGRAM_BINS {
                    self.above[p].blocks += 1;
                    self.above[p].energy += block;
                    p += p.isolate_lowest_one();
                }
                self.gated_blocks += 1;
                self.gated_energy += block;
            }
        }
        if self.steps_done >= SHORT_TERM_STEPS as u64 {
            self.short_term_max = self.short_term_max.max(self.short_term());
        }
    }

    fn window_mean_square(&self, steps: usize) -> f64 {
        let mut sum = 0.0;
        for back in 0..steps as u64 {
            let index = self.steps_done.wrapping_sub(1 + back) % SHORT_TERM_STEPS as u64;
            sum += self.steps[index as usize];
        }
        sum / (steps * STEP_SAMPLES) as f64
    }

    /// Momentary loudness (LUFS) of the last 400 ms; `-inf` before 400 ms or on silence.
    pub fn momentary(&self) -> f64 {
        if self.steps_done < BLOCK_STEPS as u64 {
            return f64::NEG_INFINITY;
        }
        loudness_of(self.window_mean_square(BLOCK_STEPS))
    }

    /// Short-term loudness (LUFS) of the last 3 s; `-inf` before 3 s or on silence.
    pub fn short_term(&self) -> f64 {
        if self.steps_done < SHORT_TERM_STEPS as u64 {
            return f64::NEG_INFINITY;
        }
        loudness_of(self.window_mean_square(SHORT_TERM_STEPS))
    }

    pub fn momentary_max(&self) -> f64 {
        self.momentary_max
    }

    pub fn short_term_max(&self) -> f64 {
        self.short_term_max
    }

    /// Integrated (gated) loudness (LUFS) since the last reset; `-inf` when no block passed the
    /// absolute gate. The block energies are summed exactly; only the relative gate's decision for blocks
    /// within 0.01 LU of the threshold is quantized by the histogram.
    pub fn integrated(&self) -> f64 {
        if self.gated_blocks == 0 {
            return f64::NEG_INFINITY;
        }
        let threshold = loudness_of(self.gated_energy / self.gated_blocks as f64) + RELATIVE_GATE;
        let first = ((threshold - HISTOGRAM_FLOOR) / HISTOGRAM_STEP)
            .ceil()
            .max(0.0) as usize;
        let (mut blocks, mut energy) = (0u64, 0.0);
        let mut q = HISTOGRAM_BINS.saturating_sub(first);
        while q > 0 {
            blocks += self.above[q].blocks;
            energy += self.above[q].energy;
            q &= q - 1;
        }
        if blocks == 0 {
            return f64::NEG_INFINITY;
        }
        loudness_of(energy / blocks as f64)
    }

    /// Maximum true-peak level (dB TP) since the last reset; `-inf` without true-peak or on silence.
    pub fn true_peak_db(&self) -> f64 {
        match &self.true_peak {
            Some(tp) if tp.peak > 0.0 => 20.0 * tp.peak.log10(),
            _ => f64::NEG_INFINITY,
        }
    }
}

/// Evaluates the ITU-R BS.1770-5 Annex 2 4x oversampled true-peak amplitude over a 12-sample
/// circular `history` whose newest sample sits at `at`.
#[inline]
pub fn eval_true_peak_4x(history: &[f64; TRUE_PEAK_FIR_TAPS], at: usize) -> f64 {
    let mut phases = [0.0f64; 4];
    for (tap, row) in TRUE_PEAK_TAPS.iter().enumerate() {
        let sample = history[(at + TRUE_PEAK_FIR_TAPS - tap) % TRUE_PEAK_FIR_TAPS];
        for (p, coeff) in row.iter().enumerate() {
            phases[p] += coeff * sample;
        }
    }
    let mut peak = history[at].abs();
    for value in phases {
        peak = peak.max(value.abs());
    }
    peak
}

impl TruePeak {
    fn push(&mut self, frame: &[f32]) {
        self.at = (self.at + 1) % TRUE_PEAK_FIR_TAPS;
        for (c, &x) in frame.iter().enumerate() {
            let history = &mut self.history[c];
            history[self.at] = f64::from(x);
            self.peak = self.peak.max(eval_true_peak_4x(history, self.at));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = LOUDNESS_RATE as f64;

    fn tone(meter: &mut LoudnessMeter, seconds: f64, levels_dbfs: &[f64]) {
        tone_at(meter, seconds, levels_dbfs, 1000.0);
    }

    fn tone_at(meter: &mut LoudnessMeter, seconds: f64, levels_dbfs: &[f64], hz: f64) {
        let channels = meter.channels();
        let frames = (seconds * FS).round() as usize;
        let mut buf = vec![0f32; frames * channels];
        for i in 0..frames {
            let s = (2.0 * std::f64::consts::PI * hz * i as f64 / FS).sin();
            for c in 0..channels {
                let level = levels_dbfs[c.min(levels_dbfs.len() - 1)];
                let amp = if level.is_finite() {
                    10f64.powf(level / 20.0)
                } else {
                    0.0
                };
                buf[i * channels + c] = (amp * s) as f32;
            }
        }
        for block in buf.chunks(512 * channels) {
            meter.push_interleaved(block);
        }
    }

    fn near(actual: f64, expected: f64, tolerance: f64, what: &str) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{what}: {actual:.4} is not within {tolerance} of {expected}"
        );
    }

    #[test]
    fn ebu_tech_3341_cases_1_and_2_read_the_tone_level() {
        for level in [-23.0, -33.0] {
            let mut m = LoudnessMeter::stereo(false);
            tone(&mut m, 20.0, &[level]);
            near(m.momentary(), level, 0.1, "M");
            near(m.short_term(), level, 0.1, "S");
            near(m.integrated(), level, 0.1, "I");
        }
    }

    #[test]
    fn ebu_tech_3341_cases_3_to_5_gate_the_quiet_parts() {
        let cases: [&[(f64, f64)]; 3] = [
            &[(10.0, -36.0), (60.0, -23.0), (10.0, -36.0)],
            &[
                (10.0, -72.0),
                (10.0, -36.0),
                (60.0, -23.0),
                (10.0, -36.0),
                (10.0, -72.0),
            ],
            &[(20.0, -26.0), (20.1, -20.0), (20.0, -26.0)],
        ];
        for (n, segments) in cases.iter().enumerate() {
            let mut m = LoudnessMeter::stereo(false);
            for &(seconds, level) in *segments {
                tone(&mut m, seconds, &[level]);
            }
            near(m.integrated(), -23.0, 0.1, &format!("case {}", n + 3));
        }
    }

    #[test]
    fn ebu_tech_3341_case_6_weighs_the_surrounds() {
        let weights = weights_for_channels(5).unwrap_or(&[]);
        let mut m = LoudnessMeter::new(weights, false);
        tone(&mut m, 20.0, &[-28.0, -28.0, -24.0, -30.0, -30.0]);
        near(m.integrated(), -23.0, 0.1, "case 6");
    }

    #[test]
    fn ebu_tech_3341_cases_9_and_12_hold_short_term_and_momentary_steady() {
        let mut m = LoudnessMeter::stereo(false);
        for _ in 0..5 {
            tone(&mut m, 1.34, &[-20.0]);
            tone(&mut m, 1.66, &[-30.0]);
        }
        near(m.short_term(), -23.0, 0.1, "case 9 S");
        let mut m = LoudnessMeter::stereo(false);
        let mut readings = Vec::new();
        for _ in 0..25 {
            tone(&mut m, 0.18, &[-20.0]);
            tone(&mut m, 0.22, &[-30.0]);
            readings.push(m.momentary());
        }
        for (n, reading) in readings.iter().enumerate().skip(3) {
            near(*reading, -23.0, 0.1, &format!("case 12 M after period {n}"));
        }
    }

    #[test]
    fn ebu_tech_3341_cases_15_to_19_find_the_true_peak_between_samples() {
        let quarter = FS / 4.0;
        let cases = [
            (quarter, 0.5, 0.0_f64, -6.0),
            (quarter, 0.5, 45.0, -6.0),
            (FS / 6.0, 0.5, 60.0, -6.0),
            (FS / 8.0, 0.5, 67.5, -6.0),
            (quarter, 1.41, 45.0, 3.0),
        ];
        for (n, (hz, amp, phase_deg, expected)) in cases.into_iter().enumerate() {
            let mut m = LoudnessMeter::stereo(true);
            let frames = FS as usize;
            let fade = (0.01 * FS) as usize;
            let mut buf = vec![0f32; frames * 2];
            for i in 0..frames {
                let ramp = (i.min(frames - 1 - i) as f64 / fade as f64).min(1.0);
                let phase = f64::to_radians(phase_deg);
                let v =
                    amp * ramp * (2.0 * std::f64::consts::PI * hz * i as f64 / FS + phase).sin();
                buf[i * 2] = v as f32;
                buf[i * 2 + 1] = v as f32;
            }
            m.push_interleaved(&buf);
            let tp = m.true_peak_db();
            assert!(
                tp <= expected + 0.2 && tp >= expected - 0.4,
                "case {}: {tp:.3} dB TP is outside {expected} +0.2/-0.4",
                n + 15
            );
        }
    }

    #[test]
    fn silence_reads_minus_infinity_and_reset_starts_over() {
        let mut m = LoudnessMeter::stereo(true);
        tone(&mut m, 4.0, &[f64::NEG_INFINITY]);
        assert_eq!(m.integrated(), f64::NEG_INFINITY);
        assert_eq!(m.momentary(), f64::NEG_INFINITY);
        tone(&mut m, 20.0, &[-23.0]);
        near(m.integrated(), -23.0, 0.1, "after silence");
        m.reset();
        assert_eq!(m.integrated(), f64::NEG_INFINITY);
        assert_eq!(m.short_term_max(), f64::NEG_INFINITY);
        assert_eq!(m.true_peak_db(), f64::NEG_INFINITY);
    }

    #[test]
    fn the_meter_is_independent_of_how_the_samples_are_chunked() {
        let mut whole = LoudnessMeter::stereo(true);
        let mut pieces = LoudnessMeter::stereo(true);
        let frames = (5.0 * FS) as usize;
        let buf: Vec<f32> = (0..frames * 2)
            .map(|i| (((i / 2) as f64 * 0.013).sin() * 0.3) as f32)
            .collect();
        whole.push_interleaved(&buf);
        for chunk in buf.chunks(2 * 333) {
            pieces.push_interleaved(chunk);
        }
        assert_eq!(whole.integrated(), pieces.integrated());
        assert_eq!(whole.true_peak_db(), pieces.true_peak_db());
    }

    /// The gate read from the tree of bins equals the gate worked out block by block, bin for bin, as the
    /// relative threshold wanders across thousands of bins.
    #[test]
    fn the_integrated_gate_matches_a_block_by_block_count() {
        let mut m = LoudnessMeter::stereo(false);
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut steps: Vec<f64> = Vec::new();
        let (mut checked, mut beside_threshold) = (0, 0);
        for n in 0..6_000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            // Step levels from -90 to +5 LUFS, the louder ones rarer, so the threshold keeps moving.
            let u = (seed >> 11) as f64 / (1u64 << 53) as f64;
            let lufs = -90.0 + 95.0 * u.powf(0.6);
            let energy = 10f64.powf((lufs + 0.691) / 10.0) * STEP_SAMPLES as f64;
            m.step_energy = energy;
            m.finish_step();
            steps.push(energy);
            if n % 7 != 6 {
                continue;
            }
            let blocks: Vec<(f64, f64)> = steps
                .windows(BLOCK_STEPS)
                .map(|w| {
                    let ms = w.iter().sum::<f64>() / (BLOCK_STEPS * STEP_SAMPLES) as f64;
                    (loudness_of(ms), ms)
                })
                .filter(|&(l, _)| l > ABSOLUTE_GATE)
                .collect();
            let mean = blocks.iter().map(|b| b.1).sum::<f64>() / blocks.len() as f64;
            let threshold = loudness_of(mean) + RELATIVE_GATE;
            // The relative gate keeps whole 0.01 LU bins: those from the first one at or above the threshold.
            let bin = |l: f64| {
                (((l - HISTOGRAM_FLOOR) / HISTOGRAM_STEP) as usize).min(HISTOGRAM_BINS - 1)
            };
            let first = ((threshold - HISTOGRAM_FLOOR) / HISTOGRAM_STEP)
                .ceil()
                .max(0.0) as usize;
            let kept: Vec<f64> = blocks
                .iter()
                .filter(|b| bin(b.0) >= first)
                .map(|b| b.1)
                .collect();
            let expected = loudness_of(kept.iter().sum::<f64>() / kept.len() as f64);
            near(m.integrated(), expected, 1e-9, "integrated");
            if blocks.iter().any(|b| bin(b.0) + 1 == first) {
                beside_threshold += 1;
            }
            checked += 1;
        }
        assert!(checked > 800, "only {checked} checks");
        assert!(
            beside_threshold > 0,
            "no block fell in the bin just under the threshold"
        );
    }
}
