//! 4x oversampled true-peak lookahead brickwall limiter.
//!
//! Uses the ITU-R BS.1770-5 Annex 2 48-order 4-phase interpolating FIR to detect inter-sample
//! peaks ahead of a fixed-capacity lookahead delay line, ensuring output true peak stays at or
//! below `ceiling_dbtp + 0.1 dB`. Zero heap allocations during [`LimiterProcessor::process_block`].

use editor_core::audio_dsp::LimiterConfig;
use editor_core::loudness::{TRUE_PEAK_FIR_TAPS, eval_true_peak_4x};

/// Maximum lookahead length in samples (covers up to 10.67 ms at 48 kHz).
const MAX_LOOKAHEAD: usize = 512;
const FIR_GUARD_MARGIN: usize = 8;

/// Fixed-capacity monotonic minimum queue over a sliding window (zero allocation).
struct MinDeque {
    entries: [(u64, f64); MAX_LOOKAHEAD],
    head: usize,
    tail: usize,
    len: usize,
}

impl MinDeque {
    fn new() -> Self {
        Self {
            entries: [(0, 1.0); MAX_LOOKAHEAD],
            head: 0,
            tail: 0,
            len: 0,
        }
    }

    fn reset(&mut self) {
        self.head = 0;
        self.tail = 0;
        self.len = 0;
    }

    #[inline]
    fn push(&mut self, idx: u64, val: f64, window: u64) {
        while self.len > 0 {
            let back = (self.tail + MAX_LOOKAHEAD - 1) % MAX_LOOKAHEAD;
            if self.entries[back].1 >= val {
                self.tail = back;
                self.len -= 1;
            } else {
                break;
            }
        }
        if self.len < MAX_LOOKAHEAD {
            self.entries[self.tail] = (idx, val);
            self.tail = (self.tail + 1) % MAX_LOOKAHEAD;
            self.len += 1;
        }
        while self.len > 0 && idx.saturating_sub(self.entries[self.head].0) >= window {
            self.head = (self.head + 1) % MAX_LOOKAHEAD;
            self.len -= 1;
        }
    }

    #[inline]
    fn min_value(&self) -> f64 {
        if self.len == 0 {
            1.0
        } else {
            self.entries[self.head].1
        }
    }
}

struct TruePeakDetector {
    history: [[f64; TRUE_PEAK_FIR_TAPS]; 2],
    at: usize,
}

impl TruePeakDetector {
    fn new() -> Self {
        Self {
            history: [[0.0; TRUE_PEAK_FIR_TAPS]; 2],
            at: 0,
        }
    }

    fn reset(&mut self) {
        self.history = [[0.0; TRUE_PEAK_FIR_TAPS]; 2];
        self.at = 0;
    }

    #[inline]
    fn push(&mut self, l: f64, r: f64) -> f64 {
        self.at = (self.at + 1) % TRUE_PEAK_FIR_TAPS;
        self.history[0][self.at] = l;
        self.history[1][self.at] = r;
        eval_true_peak_4x(&self.history[0], self.at)
            .max(eval_true_peak_4x(&self.history[1], self.at))
    }
}

pub struct LimiterProcessor {
    sample_rate: f64,
    enabled: bool,
    ceiling_lin: f64,
    release_coeff: f64,
    lookahead_samples: usize,
    delay: Box<[[f64; 2]; MAX_LOOKAHEAD]>,
    delay_pos: usize,
    detector: TruePeakDetector,
    min_deque: MinDeque,
    sample_index: u64,
    env_gain: f64,
    smooth_gain: f64,
    smooth_buf: Box<[f64; MAX_LOOKAHEAD]>,
    smooth_pos: usize,
    smooth_sum: f64,
    smooth_len: usize,
    last_gr_db: f64,
}

impl LimiterProcessor {
    pub fn new(sample_rate: f64) -> Self {
        let mut p = Self {
            sample_rate: sample_rate.max(1.0),
            enabled: false,
            ceiling_lin: 10f64.powf(-1.0 / 20.0),
            release_coeff: 0.999,
            lookahead_samples: 240,
            delay: Box::new([[0.0; 2]; MAX_LOOKAHEAD]),
            delay_pos: 0,
            detector: TruePeakDetector::new(),
            min_deque: MinDeque::new(),
            sample_index: 0,
            env_gain: 1.0,
            smooth_gain: 1.0,
            smooth_buf: Box::new([1.0; MAX_LOOKAHEAD]),
            smooth_pos: 0,
            smooth_sum: 64.0,
            smooth_len: 64,
            last_gr_db: 0.0,
        };
        p.update(&LimiterConfig::default());
        p
    }

    pub fn update(&mut self, cfg: &LimiterConfig) {
        self.enabled = cfg.enabled;
        // Slight 0.02 dB internal headroom absorbs any numerical rounding in the 4x FIR boundary.
        let ceiling_db = cfg.ceiling_dbtp.clamp(-12.0, 0.0) - 0.02;
        self.ceiling_lin = 10f64.powf(ceiling_db / 20.0);
        let tau_r = (cfg.release_ms.clamp(10.0, 1_000.0) * 0.001) * self.sample_rate;
        self.release_coeff = (-1.0 / tau_r).exp();

        let new_lookahead = ((cfg.lookahead_ms.clamp(0.5, 10.0) * 0.001) * self.sample_rate)
            .round()
            .clamp(24.0, (MAX_LOOKAHEAD - 16) as f64) as usize;
        if new_lookahead != self.lookahead_samples {
            self.lookahead_samples = new_lookahead;
            self.smooth_len = (new_lookahead / 3).clamp(8, 96);
            self.reset();
        }
        if !self.enabled {
            self.last_gr_db = 0.0;
        }
    }

    /// Convenience updater for a true-peak ceiling guard (e.g. inside the loudness normalizer).
    pub fn set_guard(&mut self, enabled: bool, ceiling_dbtp: f64, release_ms: f64) {
        self.update(&LimiterConfig {
            enabled,
            ceiling_dbtp,
            release_ms,
            lookahead_ms: 5.0,
        });
    }

    pub fn reset(&mut self) {
        self.delay.fill([0.0; 2]);
        self.delay_pos = 0;
        self.detector.reset();
        self.min_deque.reset();
        self.sample_index = 0;
        self.env_gain = 1.0;
        self.smooth_gain = 1.0;
        self.smooth_buf.fill(1.0);
        self.smooth_pos = 0;
        self.smooth_sum = self.smooth_len as f64;
        self.last_gr_db = 0.0;
    }

    pub fn is_active(&self) -> bool {
        self.enabled
    }

    /// Lookahead delay in samples when active (`24..=496` at 48 kHz).
    pub fn latency_samples(&self) -> usize {
        if self.enabled {
            self.lookahead_samples
        } else {
            0
        }
    }

    pub fn gain_reduction_db(&self) -> f64 {
        self.last_gr_db
    }

    pub fn process_block(&mut self, interleaved: &mut [f64]) {
        if !self.enabled {
            self.last_gr_db = 0.0;
            return;
        }
        let frames = interleaved.len() / 2;
        let la = self.lookahead_samples;
        // Cover the lookahead delay plus the full 12-tap FIR footprint around the peak.
        let win = (la + FIR_GUARD_MARGIN) as u64;
        let sl = self.smooth_len;
        let inv_sl = 1.0 / sl as f64;
        let mut min_gain = 1.0_f64;

        for f in 0..frames {
            let in_l = interleaved[f * 2];
            let in_r = interleaved[f * 2 + 1];

            let [del_l, del_r] = self.delay[self.delay_pos];
            self.delay[self.delay_pos] = [in_l, in_r];
            self.delay_pos += 1;
            if self.delay_pos >= la {
                self.delay_pos = 0;
            }

            let tp = self.detector.push(in_l, in_r);
            let req_gain = if tp > self.ceiling_lin {
                self.ceiling_lin / tp
            } else {
                1.0
            };

            self.sample_index += 1;
            self.min_deque.push(self.sample_index, req_gain, win);
            let held_min = self.min_deque.min_value();

            if held_min < self.env_gain {
                self.env_gain = held_min;
            } else {
                self.env_gain =
                    self.release_coeff * self.env_gain + (1.0 - self.release_coeff) * held_min;
            }

            // Short boxcar smoother removes sharp gain corners while staying inside the lookahead.
            let old = self.smooth_buf[self.smooth_pos];
            self.smooth_buf[self.smooth_pos] = self.env_gain;
            self.smooth_pos += 1;
            if self.smooth_pos >= sl {
                self.smooth_pos = 0;
            }
            self.smooth_sum += self.env_gain - old;
            let avg = (self.smooth_sum * inv_sl).clamp(0.0, 1.0);
            // Never exceed the required gain floor so the peak is strictly protected.
            self.smooth_gain = avg.min(held_min);
            min_gain = min_gain.min(self.smooth_gain);

            let mut out_l = del_l * self.smooth_gain;
            let mut out_r = del_r * self.smooth_gain;
            // Hard safety clamp at ceiling in case a discontinuity occurs on startup/seek.
            let max_sample = out_l.abs().max(out_r.abs());
            if max_sample > self.ceiling_lin {
                let s = self.ceiling_lin / max_sample;
                out_l *= s;
                out_r *= s;
                min_gain = min_gain.min(self.smooth_gain * s);
            }
            interleaved[f * 2] = out_l;
            interleaved[f * 2 + 1] = out_r;
        }
        self.last_gr_db = if min_gain < 1.0 {
            -20.0 * min_gain.max(1e-12).log10()
        } else {
            0.0
        };
    }
}
