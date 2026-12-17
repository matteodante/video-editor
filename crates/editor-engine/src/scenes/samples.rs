//! The first pass: two pictures close together, twice a second.

use super::cuts::Features;
use super::motion::{Flow, Tracked};
use super::picture::Look;
use super::{Footage, Picture};

/// Time between samples.
pub const STEP_SECONDS: f64 = 0.5;
/// How far a sample may move to land on a picture that is cheaper to read.
const SNAP_SECONDS: f64 = 0.2;
/// Least time between a sample's two pictures. A time, not a number of frames, so the same shot reads the same at any
/// frame rate.
const PAIR_SECONDS: f64 = 0.05;

pub struct Sample {
    /// When the sample's first picture is.
    pub seconds: f64,
    pub look: Look,
    /// From the sample's first picture to its second.
    pub pair: Step,
    /// From the sample's second picture to the next sample's first.
    pub link: Option<Step>,
}

/// What happened between two pictures.
pub struct Step {
    pub from: f64,
    pub to: f64,
    pub flow: Flow,
    /// How much of the picture changed colour.
    pub recolored: f64,
}

impl Step {
    fn between(before: &Seen, after: &Seen) -> Self {
        Self {
            from: before.picture.seconds,
            to: after.picture.seconds,
            flow: before.tracked.flow_to(&after.tracked),
            recolored: before.features.recolored(&after.features),
        }
    }

    /// A length on the picture, a share of its width, as percent of the width per second.
    pub fn per_second(&self, share: f64) -> f64 {
        share * 100.0 / (self.to - self.from).max(1e-6)
    }

    /// Whether the two pictures may belong to different shots: the patches of one are not found in the other, and the
    /// colours changed too. Fast flying alone often loses the patches, but keeps its colours. Two pictures spliced at
    /// random from the same drone footage pass both tests 98 times in 100.
    pub fn may_hide_a_cut(&self) -> bool {
        self.flow.followed < 0.45 && self.recolored > 0.1
    }
}

struct Seen {
    picture: Picture,
    tracked: Tracked,
    features: Features,
}

impl Seen {
    fn new(picture: Picture) -> Self {
        Self {
            tracked: Tracked::new(&picture.luma),
            features: Features::of(&picture),
            picture,
        }
    }
}

pub fn read(
    footage: &mut impl Footage,
    progress: &mut dyn FnMut(f64),
) -> Result<Vec<Sample>, String> {
    let duration = footage.duration_seconds();
    let mut samples: Vec<Sample> = Vec::new();
    let mut last: Option<Seen> = None;
    let mut due = 0.0;
    loop {
        let first = match last.take() {
            Some(seen) if seen.picture.seconds >= due => seen,
            before => {
                let cheapest = footage.cheapest_near(due, SNAP_SECONDS);
                let at = match &before {
                    Some(before) if cheapest <= before.picture.seconds => due,
                    _ => cheapest,
                };
                let Some(picture) = footage.picture_from(at)? else {
                    break;
                };
                let seen = Seen::new(picture);
                if let (Some(before), Some(sample)) = (before, samples.last_mut()) {
                    sample.link = Some(Step::between(&before, &seen));
                }
                seen
            }
        };
        let start = first.picture.seconds;
        let Some(second) = footage.picture_from(start + PAIR_SECONDS)?.map(Seen::new) else {
            break;
        };
        samples.push(Sample {
            seconds: start,
            look: first.picture.look(),
            pair: Step::between(&first, &second),
            link: None,
        });
        last = Some(second);
        due = (due + STEP_SECONDS).max(start + STEP_SECONDS - SNAP_SECONDS);
        progress((start / duration.max(1e-9)).clamp(0.0, 1.0));
    }
    Ok(samples)
}
