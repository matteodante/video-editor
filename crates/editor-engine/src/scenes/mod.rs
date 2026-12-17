//! What is in a long take: its dead time, its hard cuts, and the stretches worth a look first.
//!
//! [`analyze`] reads [`Footage`] (a file through [`video::VideoFootage`], or pictures in memory) in two passes:
//!
//! 1. Two pictures about a twentieth of a second apart, twice a second. The movement inside a pair gives the speed;
//!    the movement from one pair to the next separates a slow drift from noise and tremor, which do not add up.
//! 2. Every picture, only between the pairs whose pictures do not continue each other, to find the hard cuts.

mod cuts;
mod motion;
mod picture;
mod samples;
mod timeline;
pub mod video;

#[cfg(test)]
mod tests;

pub use picture::Picture;

use samples::Sample;
use serde::Serialize;
use timeline::Timeline;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// The shortest stretch without movement reported as dead time.
    pub min_still_seconds: f64,
    /// The length of each window in [`Report::best`].
    pub clip_seconds: f64,
    /// The most windows in [`Report::best`].
    pub count: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            min_still_seconds: 2.0,
            clip_seconds: 6.0,
            count: 10,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub duration_seconds: f64,
    pub fps: f64,
    pub cuts: Vec<Cut>,
    /// The whole footage in order: each segment starts where the one before it ends, and at every cut.
    pub segments: Vec<Segment>,
    /// Best first. Windows do not overlap, and each lies inside one moving segment.
    pub best: Vec<Window>,
}

/// A hard cut: `at_seconds` is the time of the first picture after it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cut {
    pub at_seconds: f64,
    pub confidence: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Moving,
    /// Dead time: neither the camera nor the picture moves to speak of.
    Still,
    /// Near black.
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub kind: Kind,
    /// Typical movement of the picture, in percent of its width per second.
    pub motion: f64,
    /// 0 to 1.
    pub sharpness: f64,
    /// Mean luma, 0 (black) to 1 (white).
    pub brightness: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub score: f64,
    pub motion: f64,
    pub sharpness: f64,
}

/// A video's pictures, read forward in time.
pub trait Footage {
    fn duration_seconds(&self) -> f64;

    fn fps(&self) -> f64;

    /// The time closest to `seconds`, at most `within` away, where a picture costs least to read; `seconds` itself
    /// when no time is cheaper.
    fn cheapest_near(&self, seconds: f64, within: f64) -> f64 {
        let _ = within;
        seconds
    }

    /// The first picture at or after `seconds`, or `None` past the last one.
    fn picture_from(&mut self, seconds: f64) -> Result<Option<Picture>, String>;

    /// The picture after the last one returned.
    fn next_picture(&mut self) -> Result<Option<Picture>, String>;
}

/// Share of the work the first pass is, for the progress reported.
const FIRST_PASS: f64 = 0.7;
/// How far before two suspect samples reading may start.
const LEAD_SECONDS: f64 = 0.1;

/// `progress` gets the share of the work done so far, 0 to 1.
pub fn analyze(
    footage: &mut impl Footage,
    options: &Options,
    progress: &mut dyn FnMut(f64),
) -> Result<Report, String> {
    let duration = timeline::round(footage.duration_seconds(), 3);
    let samples = samples::read(footage, &mut |share| progress(share * FIRST_PASS))?;
    let (cuts, last_picture) = find_cuts(footage, &samples, &mut |share| {
        progress(FIRST_PASS + share * (1.0 - FIRST_PASS));
    })?;
    let at: Vec<f64> = cuts.iter().map(|cut| cut.at_seconds).collect();
    let frame = 1.0 / footage.fps().max(1.0);
    let pictured = [
        samples.first().map_or(0.0, |sample| sample.seconds),
        last_picture.map_or(duration, |seconds| seconds + frame),
    ];
    let timeline = Timeline::new(samples, duration, pictured);
    let segments = timeline.segments(&at, options);
    let best = timeline.best(&segments, options);
    Ok(Report {
        duration_seconds: duration,
        fps: timeline::round(footage.fps(), 3),
        cuts,
        segments,
        best,
    })
}

/// Reads every picture between the samples that may have a cut between them, and to the end: the cuts, and the time
/// of the last picture.
fn find_cuts(
    footage: &mut impl Footage,
    samples: &[Sample],
    progress: &mut dyn FnMut(f64),
) -> Result<(Vec<Cut>, Option<f64>), String> {
    let Some(last) = samples.last() else {
        return Ok((Vec::new(), None));
    };
    let mut last_picture = last.pair.to;
    let steps = samples
        .iter()
        .flat_map(|s| [Some(&s.pair), s.link.as_ref()]);
    let mut ranges: Vec<[f64; 2]> = Vec::new();
    for [from, to] in steps
        .flatten()
        .filter(|step| step.may_hide_a_cut())
        .map(|step| [step.from, step.to])
        // No sample follows the last one to tell what comes after it.
        .chain([[last.pair.to, footage.duration_seconds()]])
    {
        // A few pictures before, where they cost nothing, tell how much the shot changes anyway.
        let from = from.min(footage.cheapest_near(from, LEAD_SECONDS));
        match ranges.last_mut() {
            Some(last) if from <= last[1] => last[1] = last[1].max(to),
            _ => ranges.push([from, to]),
        }
    }
    let count = ranges.len() as f64;
    let mut ranges = ranges.into_iter().peekable();
    let mut found = Vec::new();
    while let Some([from, mut to]) = ranges.next() {
        let mut run = cuts::Run::default();
        let mut next = footage.picture_from(from)?;
        while let Some(picture) = next {
            // A run goes on past its end while in doubt, and may reach the next one.
            while let Some([_, end]) = ranges.next_if(|[start, _]| *start <= picture.seconds) {
                to = to.max(end);
            }
            if picture.seconds > to && !run.is_open() {
                break;
            }
            last_picture = last_picture.max(picture.seconds);
            run.push(picture);
            next = footage.next_picture()?;
        }
        found.extend(run.cuts().into_iter().map(|(at, confidence)| Cut {
            at_seconds: timeline::round(at, 3),
            confidence: timeline::round(confidence, 2),
        }));
        progress(1.0 - ranges.len() as f64 / count);
    }
    Ok((found, Some(last_picture)))
}
