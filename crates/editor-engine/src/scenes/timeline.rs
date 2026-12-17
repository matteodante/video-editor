//! From samples and cuts to segments that cover the footage, and from the moving ones to a shortlist of windows.

use super::motion::{MIN_PATCHES, quantile};
use super::samples::{STEP_SECONDS, Sample};
use super::{Kind, Options, Segment, Window};

/// Below this the picture barely moves, in percent of its width per second: at this speed a point takes 50 seconds to
/// cross the frame.
const STILL_SPEED: f64 = 2.0;
/// A subject crossing a still frame is not dead time: one patch in ten may move faster than this, not more.
const STILL_SPEED_OF_MOST: f64 = 8.0;
/// A picture with nothing to follow (fog, a blank wall) is still while its luma changes by less than this.
const STILL_CHANGE: f64 = 0.01;
/// Near black: 95 pixels in 100 are below this luma.
const DARK_HIGHLIGHTS: f64 = 0.12;
/// A shorter dark moment inside a shot is a blink, not a stretch.
const MIN_DARK_SECONDS: f64 = 1.0;

/// One sample's reading, holding from its time to the next sample's.
struct Reading {
    from: f64,
    kind: Kind,
    /// Percent of the width per second, like the rest.
    speed: f64,
    shift: [f64; 2],
    opening: f64,
}

fn reading(sample: &Sample) -> Reading {
    let pair = &sample.pair;
    let mut speed = pair.per_second(pair.flow.typical);
    let mut most = pair.per_second(pair.flow.most);
    let mut change = pair.flow.change;
    if let Some(link) = &sample.link {
        // Noise and tremor look like speed over a pair's twentieth of a second and like nothing over half a second.
        // A fast picture leaves the frame in half a second, so only a slow one is measured on the link.
        if link.flow.is_sure() && speed < 2.0 * STILL_SPEED_OF_MOST {
            speed = speed.min(link.per_second(link.flow.typical));
            most = most.min(link.per_second(link.flow.most));
        }
        change = change.max(link.flow.change);
    }
    let still = if pair.flow.patches < MIN_PATCHES {
        speed = 0.0;
        change < STILL_CHANGE
    } else {
        speed < STILL_SPEED && most < STILL_SPEED_OF_MOST
    };
    let kind = if sample.look.highlights < DARK_HIGHLIGHTS {
        Kind::Dark
    } else if still {
        Kind::Still
    } else {
        Kind::Moving
    };
    Reading {
        from: sample.seconds,
        kind,
        speed,
        shift: pair.flow.shift.map(|axis| pair.per_second(axis)),
        opening: pair.per_second(pair.flow.opening),
    }
}

/// The samples of one segment or window, and what they say together.
struct Stretch<'a> {
    readings: &'a [Reading],
    samples: &'a [Sample],
}

impl Stretch<'_> {
    fn typical(&self, value: impl Fn(&Reading, &Sample) -> f64) -> f64 {
        let mut values: Vec<f64> = self
            .readings
            .iter()
            .zip(self.samples)
            .map(|(r, s)| value(r, s))
            .collect();
        quantile(&mut values, 0.5)
    }

    fn motion(&self) -> f64 {
        self.typical(|r, _| r.speed)
    }

    fn sharpness(&self) -> f64 {
        self.typical(|_, s| s.look.sharpness)
    }

    /// 0 to 1, a heuristic to order a shortlist by. Each part is 0 to 1 and the weights add up to 1:
    ///
    /// - pace, 0.25: full from 15 % of the width per second, half again past 90 where nothing can be made out;
    /// - travel, 0.25: the picture opens up, as it does flying into the scene and not turning on the spot;
    /// - steadiness, 0.15: the movement keeps its speed and direction from one half second to the next;
    /// - colour, 0.15: how colourful the picture is;
    /// - sharpness, 0.1;
    /// - exposure, 0.1: neither burnt nor dark.
    ///
    /// The weights were chosen on hand-cut drone footage; what makes a subject interesting is beyond them.
    fn score(&self) -> f64 {
        let ramp = |value: f64, from: f64, to: f64| ((value - from) / (to - from)).clamp(0.0, 1.0);
        let motion = self.motion();
        let mut changes: Vec<f64> = self
            .readings
            .windows(2)
            .map(|pair| {
                (pair[1].shift[0] - pair[0].shift[0]).hypot(pair[1].shift[1] - pair[0].shift[1])
            })
            .collect();
        let unsteadiness = quantile(&mut changes, 0.5) / (motion + STILL_SPEED);
        let pace = ramp(motion, 2.0, 15.0) * (1.0 - 0.5 * ramp(motion, 40.0, 90.0));
        let travel = ramp(self.typical(|r, _| r.opening), 0.0, 12.0);
        let exposure = (1.0 - ramp(self.typical(|_, s| s.look.burnt), 0.02, 0.25))
            * ramp(self.typical(|_, s| s.look.brightness), 0.08, 0.25);
        0.25 * pace
            + 0.25 * travel
            + 0.15 * (1.0 - ramp(unsteadiness, 0.25, 1.5))
            + 0.15 * ramp(self.typical(|_, s| s.look.colorfulness), 0.08, 0.4)
            + 0.1 * ramp(self.sharpness(), 0.3, 0.6)
            + 0.1 * exposure
    }
}

pub struct Timeline {
    samples: Vec<Sample>,
    readings: Vec<Reading>,
    duration: f64,
    /// From the first picture to the end of the last one. A file can last longer: its clock starts late (MPEG-TS) or
    /// its sound runs on, and that time shows the nearest picture frozen.
    pictured: [f64; 2],
}

impl Timeline {
    /// `pictured` is the time from the first picture to the end of the last one; gaps of under a sample step at either
    /// end of the file are frame timing, not time without pictures.
    pub fn new(samples: Vec<Sample>, duration: f64, pictured: [f64; 2]) -> Self {
        let [first, last] = pictured;
        let pictured = if first < last && first <= duration {
            // Down to the millisecond, so that the first sample stays inside.
            let first = (first * 1000.0 + 1e-6).floor() / 1000.0;
            [
                if first >= STEP_SECONDS { first } else { 0.0 },
                if duration - last >= STEP_SECONDS {
                    round(last, 3)
                } else {
                    duration
                },
            ]
        } else {
            [0.0, duration]
        };
        Self {
            readings: samples.iter().map(reading).collect(),
            samples,
            duration,
            pictured,
        }
    }

    /// The samples taken in `[from, to)`, or the closest one when a stretch is too short to hold any.
    fn stretch(&self, from: f64, to: f64) -> Stretch<'_> {
        let first = self.readings.partition_point(|r| r.from < from);
        let end = self.readings.partition_point(|r| r.from < to);
        let range = if first < end {
            first..end
        } else {
            let closest = first.min(self.readings.len().saturating_sub(1));
            closest..(closest + 1).min(self.readings.len())
        };
        Stretch {
            readings: &self.readings[range.clone()],
            samples: &self.samples[range],
        }
    }

    /// Splits the footage at `cuts` (ascending, in seconds) and wherever it starts or stops moving. Time without
    /// pictures of its own, before the first or after the last, is dead time once it lasts `min_still_seconds`.
    pub fn segments(&self, cuts: &[f64], options: &Options) -> Vec<Segment> {
        let [first, last] = self.pictured;
        let from = if first >= options.min_still_seconds {
            first
        } else {
            0.0
        };
        let to = if self.duration - last >= options.min_still_seconds {
            last
        } else {
            self.duration
        };
        let mut edges = vec![from];
        edges.extend(cuts.iter().copied().filter(|&at| at > from && at < to));
        edges.push(to);
        let mut segments = Vec::new();
        if from > 0.0 {
            segments.push(self.frozen(0.0, from));
        }
        for shot in edges.windows(2) {
            for (from, to, kind) in self.runs(shot[0], shot[1], options) {
                let stretch = self.stretch(from, to);
                segments.push(Segment {
                    start_seconds: from,
                    end_seconds: to,
                    kind,
                    motion: round(stretch.motion(), 2),
                    sharpness: round(stretch.sharpness(), 3),
                    brightness: round(stretch.typical(|_, s| s.look.brightness), 3),
                });
            }
        }
        if to < self.duration {
            segments.push(self.frozen(to, self.duration));
        }
        segments
    }

    /// Time without pictures of its own, which shows the nearest one frozen.
    fn frozen(&self, from: f64, to: f64) -> Segment {
        let stretch = self.stretch(from, to);
        Segment {
            start_seconds: from,
            end_seconds: to,
            kind: Kind::Still,
            motion: 0.0,
            sharpness: round(stretch.sharpness(), 3),
            brightness: round(stretch.typical(|_, s| s.look.brightness), 3),
        }
    }

    /// One shot's runs of the same kind, after the ones too short to count became `Moving`.
    fn runs(&self, from: f64, to: f64, options: &Options) -> Vec<(f64, f64, Kind)> {
        let mut runs: Vec<(f64, f64, Kind)> = Vec::new();
        let inside = self
            .readings
            .iter()
            .filter(|r| r.from >= from && r.from < to);
        for reading in inside {
            let start = match runs.last_mut() {
                Some(last) if last.2 == reading.kind => continue,
                Some(last) => {
                    last.1 = round(reading.from, 3);
                    last.1
                }
                None => from,
            };
            runs.push((start, to, reading.kind));
        }
        if runs.is_empty() {
            let kind = self
                .stretch(from, to)
                .readings
                .first()
                .map_or(Kind::Moving, |r| r.kind);
            runs.push((from, to, kind));
        }
        let whole_shot = runs.len() == 1;
        let mut merged: Vec<(f64, f64, Kind)> = Vec::new();
        for (start, end, kind) in runs {
            let shortest = match kind {
                Kind::Moving => 0.0,
                Kind::Still => options.min_still_seconds,
                Kind::Dark if whole_shot => 0.0,
                Kind::Dark => MIN_DARK_SECONDS,
            };
            let kind = if end - start >= shortest {
                kind
            } else {
                Kind::Moving
            };
            match merged.last_mut() {
                Some(last) if last.2 == kind => last.1 = end,
                _ => merged.push((start, end, kind)),
            }
        }
        merged
    }

    /// The best windows of `options.clip_seconds` that fit inside the moving `segments` and the pictures, none over
    /// another.
    pub fn best(&self, segments: &[Segment], options: &Options) -> Vec<Window> {
        let [first, last] = self.pictured;
        let mut windows: Vec<Window> = Vec::new();
        for segment in segments.iter().filter(|s| s.kind == Kind::Moving) {
            let segment_start = segment.start_seconds.max(first);
            let last_start = round(segment.end_seconds.min(last) - options.clip_seconds, 3);
            if last_start < segment_start {
                continue;
            }
            let starts = self
                .readings
                .iter()
                .map(|r| round(r.from, 3))
                .filter(|&at| at > segment_start && at < last_start);
            for start in [segment_start, last_start].into_iter().chain(starts) {
                let end = round(start + options.clip_seconds, 3);
                let stretch = self.stretch(start, end);
                windows.push(Window {
                    start_seconds: start,
                    end_seconds: end,
                    score: round(stretch.score(), 3),
                    motion: round(stretch.motion(), 2),
                    sharpness: round(stretch.sharpness(), 3),
                });
            }
        }
        windows.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then(a.start_seconds.total_cmp(&b.start_seconds))
        });
        let mut best: Vec<Window> = Vec::new();
        for window in windows {
            if best.len() >= options.count {
                break;
            }
            let apart = |other: &Window| {
                window.start_seconds >= other.end_seconds
                    || window.end_seconds <= other.start_seconds
            };
            if best.iter().all(apart) {
                best.push(window);
            }
        }
        best
    }
}

pub fn round(value: f64, digits: i32) -> f64 {
    let scale = 10f64.powi(digits);
    (value * scale).round() / scale
}
