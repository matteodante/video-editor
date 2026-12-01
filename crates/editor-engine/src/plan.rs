//! What one output frame of a clip reads: its motion-blur plan (0.1.11's `planMotionBlur`, `editor-core`) mapped to
//! source frames, the samples kept inside the file as 0.1.11's `plan.ts` keeps them (`restrict_to_source_range`).

use editor_core::time::Rate;
use editor_core::timeline::motion_blur::{
    PlanError, SmoothSlowMotion, plan_motion_blur, restrict_to_source_range,
};
use editor_core::timeline::position::{ClipTiming, clip_source_position};

/// How a clip's frames are made: its timing on the timeline, and its motion blur (`None`: the plain frame).
#[derive(Clone, Debug)]
pub struct ClipPlayback {
    pub clip: ClipTiming,
    /// The project's frame rate.
    pub rate: Rate,
    /// The shutter in degrees and the slow-motion mode, when the clip has motion blur.
    pub blur: Option<(f64, Option<SmoothSlowMotion>)>,
    /// The file's frame count, which the blend's samples are kept inside.
    pub source_frames: i64,
}

/// One output frame's reading of its source.
#[derive(Clone, Debug, PartialEq)]
pub enum FramePlan {
    /// The source frame as it is (through the clip's stages).
    Frame(i64),
    /// The vector blur of `jobs` (source frame, weight, extent), each the warped source frame or, with `phase`, the
    /// frame interpolated at `phase` between `jobs[0]`'s frame and the next.
    Vector {
        jobs: Vec<(i64, f64, f64)>,
        phase: Option<f64>,
    },
}

impl ClipPlayback {
    /// Output frame `n` (from the clip's first frame).
    pub fn plan(&self, n: i64) -> Result<FramePlan, PlanError> {
        let Some((shutter, smooth)) = self.blur else {
            return Ok(FramePlan::Frame(
                clip_source_position(&self.clip, n, self.rate).frame,
            ));
        };
        let plan = plan_motion_blur(&self.clip, n, self.rate, shutter, smooth)?;
        let samples = restrict_to_source_range(&plan.samples, self.source_frames)?;
        // a gap whose second frame is past the file's end leaves one sample, shown as it is
        let phase = plan.flow_phase.filter(|_| samples.len() == 2);
        if samples.iter().all(|s| s.extent <= 0.0) {
            // a closed shutter: the frame as it is (0.1.11's plan.ts drops a sample without extent)
            return Ok(FramePlan::Frame(samples[0].source_frame));
        }
        Ok(match phase {
            Some(phase) => FramePlan::Vector {
                jobs: vec![(samples[0].source_frame, 1.0, samples[0].extent)],
                phase: Some(phase),
            },
            None => FramePlan::Vector {
                jobs: samples
                    .iter()
                    .map(|s| (s.source_frame, s.weight, s.extent))
                    .collect(),
                phase: None,
            },
        })
    }

    /// The source positions the stage is asked about for frame `n`'s plan: every source frame it may stage, and the
    /// interpolated position.
    pub fn positions(&self, n: i64) -> Result<Vec<f64>, PlanError> {
        Ok(match self.plan(n)? {
            FramePlan::Frame(i) => vec![i as f64],
            FramePlan::Vector { jobs, phase } => {
                let mut out = Vec::new();
                for (i, _, _) in jobs {
                    for j in [i - 1, i, i + 1, i + 2] {
                        out.push(j as f64);
                    }
                    if let Some(t) = phase {
                        out.push(i as f64 + t);
                    }
                }
                out
            }
        })
    }
}
