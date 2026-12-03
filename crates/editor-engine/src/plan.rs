use editor_core::time::Rate;
use editor_core::timeline::motion_blur::{
    PlanError, SmoothSlowMotion, plan_motion_blur, restrict_to_source_range,
};
use editor_core::timeline::position::{ClipTiming, clip_source_position};

#[derive(Clone, Debug)]
pub struct ClipPlayback {
    pub clip: ClipTiming,
    pub rate: Rate,
    pub blur: Option<(f64, Option<SmoothSlowMotion>)>,
    pub source_frames: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FramePlan {
    Frame(i64),
    Vector {
        jobs: Vec<(i64, f64, f64)>,
        phase: Option<f64>,
    },
}

impl ClipPlayback {
    pub fn plan(&self, n: i64) -> Result<FramePlan, PlanError> {
        let Some((shutter, smooth)) = self.blur else {
            return Ok(FramePlan::Frame(
                clip_source_position(&self.clip, n, self.rate).frame,
            ));
        };
        let plan = plan_motion_blur(&self.clip, n, self.rate, shutter, smooth)?;
        let samples = restrict_to_source_range(&plan.samples, self.source_frames)?;
        let phase = plan.flow_phase.filter(|_| samples.len() == 2);
        if samples.iter().all(|s| s.extent <= 0.0) {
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
