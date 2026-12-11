//! Automatic per-bus Plugin Delay Compensation (PDC) across arbitrary acyclic track/bus/send
//! routing graphs, plus zero-allocation pre-allocated stereo sample delay lines.

use serde::{Deserialize, Serialize};

/// Input topology for one mixer strip in signal (topological) order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdcStripNode {
    /// Cumulative active insert plugin latency on this strip (samples).
    pub insert_latency_samples: u32,
    /// Target bus strip index (`Some(idx)` with `idx > self_idx`), or `None` for Master.
    pub output: Option<usize>,
    /// Target bus strip indices for all sends (`idx > self_idx`), in strip send order.
    pub send_targets: Vec<usize>,
}

/// Computed sample compensation delays for one strip's outgoing edges.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdcStripPlan {
    /// Arrival latency (samples) of all aligned signals entering this strip's summing bus.
    pub input_arrival_samples: u32,
    /// Total cumulative latency (samples) leaving this strip after its own insert plugins.
    pub output_latency_samples: u32,
    /// Delay (samples) inserted on this strip's main output edge (into its target bus or Master).
    pub output_delay_samples: u32,
    /// Delay (samples) inserted on each send edge (aligned 1:1 with `send_targets`).
    pub send_delays_samples: Vec<u32>,
}

/// Complete per-bus and master PDC solution for a strip graph.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdcPlan {
    pub strips: Vec<PdcStripPlan>,
    /// Total end-to-end latency arriving at the Master bus (samples).
    pub master_latency_samples: u32,
}

/// Solves exact per-bus and master Plugin Delay Compensation in O(V + E).
///
/// Precondition: `nodes` are in topological signal order (every `output` and `send_target` index
/// points strictly forward, `target > i`, matching `editor_core::audio::mixer::route`).
///
/// Guarantee: for every summing node `k` (each submix bus and Master), every incoming edge `u -> k`
/// has `output_latency_samples[u] + edge_delay(u -> k) == arrival_latency[k]`, ensuring exact
/// 0-sample phase alignment across all parallel dry/wet stems, sends, and nested submix buses.
pub fn compute_pdc(nodes: &[PdcStripNode]) -> PdcPlan {
    let n = nodes.len();
    let mut input_arrival = vec![0u32; n];
    let mut output_latency = vec![0u32; n];

    // Forward pass: compute maximum arrival latency at every summing node.
    for i in 0..n {
        let out_lat = input_arrival[i].saturating_add(nodes[i].insert_latency_samples);
        output_latency[i] = out_lat;
        if let Some(target) = nodes[i].output
            && target > i
            && target < n
        {
            input_arrival[target] = input_arrival[target].max(out_lat);
        }
        for &target in &nodes[i].send_targets {
            if target > i && target < n {
                input_arrival[target] = input_arrival[target].max(out_lat);
            }
        }
    }

    // Master arrival latency is the max output latency of every strip feeding Master directly.
    let mut master_latency = 0u32;
    for (i, node) in nodes.iter().enumerate() {
        if node.output.is_none() {
            master_latency = master_latency.max(output_latency[i]);
        }
    }

    // Edge compensation pass: pad every faster edge up to its destination's arrival latency.
    let mut strips = Vec::with_capacity(n);
    for (i, node) in nodes.iter().enumerate() {
        let out_lat = output_latency[i];
        let dest_arrival = match node.output {
            Some(target) if target > i && target < n => input_arrival[target],
            _ => master_latency,
        };
        let output_delay_samples = dest_arrival.saturating_sub(out_lat);
        let send_delays_samples = node
            .send_targets
            .iter()
            .map(|&target| {
                if target > i && target < n {
                    input_arrival[target].saturating_sub(out_lat)
                } else {
                    0
                }
            })
            .collect();
        strips.push(PdcStripPlan {
            input_arrival_samples: input_arrival[i],
            output_latency_samples: out_lat,
            output_delay_samples,
            send_delays_samples,
        });
    }

    PdcPlan {
        strips,
        master_latency_samples: master_latency,
    }
}

/// Pre-allocated, zero-allocation stereo sample delay line (`f64` precision for mixer bus sums).
#[derive(Clone, Debug, Default)]
pub struct StereoDelayLine {
    delay_samples: usize,
    /// Interleaved stereo ring buffer with `delay_samples * 2` entries (empty when `delay == 0`).
    ring: Vec<f64>,
    cursor: usize,
}

impl StereoDelayLine {
    pub fn new(delay_samples: usize) -> Self {
        let mut line = Self::default();
        line.configure(delay_samples);
        line
    }

    /// Reconfigures delay length on plan/latency updates (never called inside audio mix callbacks
    /// unless delay actually changes). Preserves existing capacity when shrinking.
    pub fn configure(&mut self, delay_samples: usize) {
        if self.delay_samples == delay_samples && self.ring.len() == delay_samples * 2 {
            return;
        }
        self.delay_samples = delay_samples;
        self.ring.clear();
        self.ring.resize(delay_samples * 2, 0.0);
        self.cursor = 0;
    }

    pub fn delay_samples(&self) -> usize {
        self.delay_samples
    }

    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.cursor = 0;
    }

    /// Delays stereo interleaved `src` by `self.delay_samples` and adds `delayed * gain` into `dst`.
    /// Strictly zero-allocation and O(frames).
    #[inline]
    pub fn process_add(&mut self, src: &[f64], dst: &mut [f64], gain: f64, frames: usize) {
        let samples = frames * 2;
        if self.delay_samples == 0 {
            for (d, &x) in dst[..samples].iter_mut().zip(&src[..samples]) {
                *d += x * gain;
            }
            return;
        }
        let ring_frames = self.delay_samples;
        let mut cur = self.cursor;
        for f in 0..frames {
            let idx = cur * 2;
            let delayed_l = self.ring[idx];
            let delayed_r = self.ring[idx + 1];
            self.ring[idx] = src[f * 2];
            self.ring[idx + 1] = src[f * 2 + 1];
            dst[f * 2] += delayed_l * gain;
            dst[f * 2 + 1] += delayed_r * gain;
            cur += 1;
            if cur >= ring_frames {
                cur = 0;
            }
        }
        self.cursor = cur;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_dry_and_delayed_tracks_align_at_master() {
        let plan = compute_pdc(&[
            PdcStripNode {
                insert_latency_samples: 0,
                output: None,
                send_targets: vec![],
            },
            PdcStripNode {
                insert_latency_samples: 1024,
                output: None,
                send_targets: vec![],
            },
        ]);
        assert_eq!(plan.master_latency_samples, 1024);
        assert_eq!(plan.strips[0].output_delay_samples, 1024);
        assert_eq!(plan.strips[1].output_delay_samples, 0);
    }

    #[test]
    fn nested_buses_and_parallel_sends_align_every_summing_node() {
        // Track 0 (L=0) -> Master, plus send to Bus FX (index 2, L=1024) -> Master.
        // Track 1 (L=256) -> Bus Sub (index 3, L=128) -> Master.
        // Bus FX (index 2, L=1024) -> Bus Sub (index 3, L=128) -> Master.
        // Expected:
        // - Track 0 out_lat = 0
        // - Track 1 out_lat = 256
        // - Bus FX arrival = 0, out_lat = 1024
        // - Bus Sub arrival = max(256, 1024) = 1024 -> Track 1->Sub delay = 768, FX->Sub delay = 0
        // - Bus Sub out_lat = 1152 -> Master arrival = 1152
        // - Track 0->Master delay = 1152, Track 0->FX send delay = 0
        let plan = compute_pdc(&[
            PdcStripNode {
                insert_latency_samples: 0,
                output: None,
                send_targets: vec![2],
            },
            PdcStripNode {
                insert_latency_samples: 256,
                output: Some(3),
                send_targets: vec![],
            },
            PdcStripNode {
                insert_latency_samples: 1024,
                output: Some(3),
                send_targets: vec![],
            },
            PdcStripNode {
                insert_latency_samples: 128,
                output: None,
                send_targets: vec![],
            },
        ]);
        assert_eq!(plan.master_latency_samples, 1152);
        assert_eq!(plan.strips[0].output_delay_samples, 1152);
        assert_eq!(plan.strips[0].send_delays_samples, vec![0]);
        assert_eq!(plan.strips[1].output_delay_samples, 768);
        assert_eq!(plan.strips[2].output_delay_samples, 0);
        assert_eq!(plan.strips[3].output_delay_samples, 0);
    }

    #[test]
    fn stereo_delay_line_shifts_impulse_by_exact_sample_count() {
        let mut line = StereoDelayLine::new(1024);
        let mut src = vec![0.0_f64; 2048 * 2];
        src[10 * 2] = 0.75;
        src[10 * 2 + 1] = -0.5;
        let mut dst = vec![0.0_f64; 2048 * 2];
        line.process_add(&src, &mut dst, 1.0, 2048);

        for f in 0..2048 {
            if f == 1034 {
                assert!((dst[f * 2] - 0.75).abs() < 1e-12);
                assert!((dst[f * 2 + 1] + 0.5).abs() < 1e-12);
            } else {
                assert_eq!(dst[f * 2], 0.0, "unexpected L at {f}");
                assert_eq!(dst[f * 2 + 1], 0.0, "unexpected R at {f}");
            }
        }
    }
}
