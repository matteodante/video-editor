//! A clip's speed curve and the time mapping it implies, ported from 0.1.11 (`studio/src/studio/speed/{curve,ease,
//! exact-curve,mapping}.ts` and the constant-speed mapping of `studio/src/studio/time/frame-mapping.ts`; design 7.1).
//!
//! Keys sit on clip-relative timeline frames; the speed is linear between them, or follows an ease, and holds after the
//! last key. The double functions (`area_at`, `frame_at_area`, `speed_at`) repeat 0.1.11's operations in the same order,
//! so they return the same bits; every frame that is *chosen* (`source_frame_at`, `timeline_frames_for_source`) comes
//! from exact fractions, as in 0.1.11, never from a double. `tests/speed_oracle.rs` holds both to 0.1.11's answers.

use crate::time::{Fraction, Rate, exact_speed, rate_ratio};
use num_bigint::BigInt;
use num_traits::ToPrimitive;
use std::cmp::Ordering;

pub const MIN_CURVE_SPEED: f64 = 0.1;
pub const MAX_CURVE_SPEED: f64 = 10.0;

/// The shape of a segment between two keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ease {
    Linear,
    Smooth,
    EaseIn,
    EaseOut,
}

impl Ease {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "linear" => Some(Self::Linear),
            "smooth" => Some(Self::Smooth),
            "ease-in" => Some(Self::EaseIn),
            "ease-out" => Some(Self::EaseOut),
            _ => None,
        }
    }

    /// The shape's value at `x` in [0, 1].
    pub fn value(self, x: f64) -> f64 {
        match self {
            Self::Linear => x,
            Self::Smooth => x * x * (3.0 - 2.0 * x),
            Self::EaseIn => x * x,
            Self::EaseOut => x * (2.0 - x),
        }
    }

    /// The integral of the shape from 0 to `x`.
    pub fn integral(self, x: f64) -> f64 {
        match self {
            Self::Linear => (x * x) / 2.0,
            Self::Smooth => x * x * x * (1.0 - x / 2.0),
            Self::EaseIn => (x * x * x) / 3.0,
            Self::EaseOut => x * x * (1.0 - x / 3.0),
        }
    }

    fn exact_value(self, t: i64, length: i64) -> Fraction {
        let (u, l) = (BigInt::from(t), BigInt::from(length));
        match self {
            Self::Linear => Fraction::new(u, l),
            Self::Smooth => Fraction::new(
                &u * &u * (BigInt::from(3) * &l - BigInt::from(2) * &u),
                &l * &l * &l,
            ),
            Self::EaseIn => Fraction::new(&u * &u, &l * &l),
            Self::EaseOut => Fraction::new(&u * (BigInt::from(2) * &l - &u), &l * &l),
        }
    }

    fn exact_area(self, t: i64, length: i64) -> Fraction {
        let (u, l) = (BigInt::from(t), BigInt::from(length));
        match self {
            Self::Linear => Fraction::new(&u * &u, BigInt::from(2) * &l),
            Self::Smooth => Fraction::new(
                &u * &u * &u * (BigInt::from(2) * &l - &u),
                BigInt::from(2) * &l * &l * &l,
            ),
            Self::EaseIn => Fraction::new(&u * &u * &u, BigInt::from(3) * &l * &l),
            Self::EaseOut => Fraction::new(
                &u * &u * (BigInt::from(3) * &l - &u),
                BigInt::from(3) * &l * &l,
            ),
        }
    }
}

/// A piece of a longer eased ramp, left by a cut: the segment's speeds stay the parent ramp's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EaseSlice {
    pub offset: i64,
    pub length: i64,
    pub from: f64,
    pub to: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpeedKey {
    /// Clip-relative timeline frame: the first key's 0, strictly increasing.
    pub frame: i64,
    /// In `MIN_CURVE_SPEED..=MAX_CURVE_SPEED`.
    pub speed: f64,
    /// The shape of the segment that starts here; `None` is linear.
    pub ease: Option<Ease>,
    pub ease_slice: Option<EaseSlice>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpeedCurve {
    pub keys: Vec<SpeedKey>,
}

#[derive(Debug, PartialEq)]
pub struct CurveError(pub String);

impl SpeedCurve {
    /// The keys checked as 0.1.11's `checkedCurve` does.
    pub fn new(keys: Vec<SpeedKey>) -> Result<Self, CurveError> {
        if keys.is_empty() {
            return Err(CurveError("a curve needs at least one key".into()));
        }
        let mut previous = -1i64;
        for (i, key) in keys.iter().enumerate() {
            if key.frame < 0 || (i == 0 && key.frame != 0) || (i > 0 && key.frame <= previous) {
                return Err(CurveError(format!(
                    "keys[{i}].frame {} is out of order",
                    key.frame
                )));
            }
            if !(MIN_CURVE_SPEED..=MAX_CURVE_SPEED).contains(&key.speed) {
                return Err(CurveError(format!(
                    "keys[{i}].speed {} is outside 0.1..10",
                    key.speed
                )));
            }
            if i > 0
                && let Some(slice) = keys[i - 1].ease_slice
            {
                let length = key.frame - previous;
                let eased = !matches!(keys[i - 1].ease, None | Some(Ease::Linear));
                if !eased
                    || slice.offset < 0
                    || slice.length < 1
                    || slice.offset + length > slice.length
                    || !(MIN_CURVE_SPEED..=MAX_CURVE_SPEED).contains(&slice.from)
                    || !(MIN_CURVE_SPEED..=MAX_CURVE_SPEED).contains(&slice.to)
                {
                    return Err(CurveError(format!(
                        "keys[{}].easeSlice does not hold its segment",
                        i - 1
                    )));
                }
            }
            previous = key.frame;
        }
        Ok(Self { keys })
    }

    fn segment(&self, i: usize) -> Segment {
        let (start, end) = (&self.keys[i], &self.keys[i + 1]);
        let length = (end.frame - start.frame) as f64;
        let ease = start.ease.unwrap_or(Ease::Linear);
        match (ease, start.ease_slice) {
            (Ease::Linear, _) | (_, None) => Segment {
                ease,
                start_speed: start.speed,
                speed_delta: end.speed - start.speed,
                length,
                parent_length: length,
                offset: 0.0,
            },
            (_, Some(slice)) => Segment {
                ease,
                start_speed: slice.from,
                speed_delta: slice.to - slice.from,
                length,
                parent_length: slice.length as f64,
                offset: slice.offset as f64,
            },
        }
    }

    /// The integral of the speed from 0 to `frame`, in speed x timeline frames.
    pub fn area_at(&self, frame: f64) -> f64 {
        let mut area = 0.0;
        let mut start = &self.keys[0];
        for i in 1..self.keys.len() {
            let key = &self.keys[i];
            let segment = self.segment(i - 1);
            if frame <= key.frame as f64 {
                return area + segment.area(frame - start.frame as f64);
            }
            area += segment.area(segment.length);
            start = key;
        }
        area + (frame - start.frame as f64) * start.speed
    }

    /// The frame at which the area reaches `area`: the inverse of [`Self::area_at`].
    pub fn frame_at_area(&self, area: f64) -> f64 {
        let mut consumed = 0.0;
        let mut start = &self.keys[0];
        for i in 1..self.keys.len() {
            let segment = self.segment(i - 1);
            let end_area = consumed + segment.area(segment.length);
            if area <= end_area {
                return start.frame as f64 + segment.offset_for_area(area - consumed);
            }
            consumed = end_area;
            start = &self.keys[i];
        }
        start.frame as f64 + (area - consumed) / start.speed
    }

    pub fn speed_at(&self, frame: f64) -> f64 {
        let mut start = &self.keys[0];
        for i in 1..self.keys.len() {
            let key = &self.keys[i];
            if frame <= key.frame as f64 {
                if frame == key.frame as f64 {
                    return key.speed;
                }
                return self.segment(i - 1).speed_at(frame - start.frame as f64);
            }
            start = key;
        }
        start.speed
    }

    pub fn average_speed(&self) -> f64 {
        let last = self.keys.last().unwrap();
        if last.frame == 0 {
            return self.keys[0].speed;
        }
        self.area_at(last.frame as f64) / last.frame as f64
    }

    /// The speed when it never changes, else `None`.
    pub fn constant_speed(&self) -> Option<f64> {
        let first = self.keys[0].speed;
        for key in &self.keys {
            if key.speed != first {
                return None;
            }
            if let Some(slice) = key.ease_slice
                && slice.from != slice.to
            {
                return None;
            }
        }
        Some(first)
    }

    pub fn has_eased_segments(&self) -> bool {
        self.keys[..self.keys.len() - 1]
            .iter()
            .any(|k| !matches!(k.ease, None | Some(Ease::Linear)))
    }

    fn exact_segment(&self, i: usize) -> ExactSegment {
        let (start, end) = (&self.keys[i], &self.keys[i + 1]);
        let length = end.frame - start.frame;
        let ease = start.ease.unwrap_or(Ease::Linear);
        let slice = if ease == Ease::Linear {
            None
        } else {
            start.ease_slice
        };
        let s = exact_speed(slice.map_or(start.speed, |s| s.from));
        let e = exact_speed(slice.map_or(end.speed, |s| s.to));
        ExactSegment {
            ease,
            delta: e.sub(&s),
            start: s,
            parent_length: slice.map_or(length, |s| s.length),
            offset: slice.map_or(0, |s| s.offset),
            length,
        }
    }

    /// The area at a whole frame, exactly.
    pub fn exact_area_at(&self, frame: i64) -> Fraction {
        assert!(frame >= 0, "exact_area_at: frame must be >= 0");
        let mut area = Fraction::zero();
        let mut start = &self.keys[0];
        for i in 1..self.keys.len() {
            let key = &self.keys[i];
            let segment = self.exact_segment(i - 1);
            if frame <= key.frame {
                return area.add(&segment.area(frame - start.frame));
            }
            area = area.add(&segment.area(segment.length));
            start = key;
        }
        area.add(&exact_speed(start.speed).mul(&Fraction::integer(frame - start.frame)))
    }

    /// The speed at a whole frame, exactly.
    pub fn exact_speed_at(&self, frame: i64) -> Fraction {
        let mut start = &self.keys[0];
        for i in 1..self.keys.len() {
            let key = &self.keys[i];
            if frame <= key.frame {
                if frame == key.frame {
                    return exact_speed(key.speed);
                }
                let s = self.exact_segment(i - 1);
                return s.start.add(
                    &s.delta.mul(
                        &s.ease
                            .exact_value(s.offset + (frame - start.frame), s.parent_length),
                    ),
                );
            }
            start = key;
        }
        exact_speed(start.speed)
    }

    /// The source frame shown at `timeline_frame` of a clip that starts at `source_start` (0.1.11's `sourceFrameAt`).
    pub fn source_frame_at(
        &self,
        timeline_frame: i64,
        source_start: i64,
        source: Rate,
        project: Rate,
    ) -> i64 {
        let (source, project) = (source.normalized(), project.normalized());
        if let Some(speed) = self.constant_speed() {
            if speed == 1.0 && source == project {
                return source_start + timeline_frame;
            }
            let s = exact_speed(speed);
            let value = Fraction::new(
                BigInt::from(timeline_frame) * &s.num * source.num * project.den,
                &s.den * source.den * project.num,
            );
            return source_start + value.floor().to_i64().unwrap();
        }
        let exact = self
            .exact_area_at(timeline_frame)
            .mul(&rate_ratio(source, project));
        source_start + exact.floor().to_i64().unwrap()
    }

    /// How long, in timeline frames, the clip plays `source_frames` source frames, as a double.
    pub fn timeline_duration_for_source(
        &self,
        source_frames: i64,
        source: Rate,
        project: Rate,
    ) -> f64 {
        let (source, project) = (source.normalized(), project.normalized());
        let sf = source_frames as f64;
        if let Some(speed) = self.constant_speed() {
            return (sf * source.den as f64 * project.num as f64)
                / (source.num as f64 * project.den as f64 * speed);
        }
        self.frame_at_area(
            (sf * source.den as f64 * project.num as f64)
                / (source.num as f64 * project.den as f64),
        )
    }

    /// The whole timeline frames the clip needs to show `source_frames` source frames (0.1.11's
    /// `timelineFramesForSource`).
    pub fn timeline_frames_for_source(
        &self,
        source_frames: i64,
        source: Rate,
        project: Rate,
    ) -> i64 {
        let (source, project) = (source.normalized(), project.normalized());
        if let Some(speed) = self.constant_speed() {
            if speed == 1.0 && source == project {
                return source_frames;
            }
            let s = exact_speed(speed);
            let value = Fraction::new(
                BigInt::from(source_frames) * source.den * project.num * &s.den,
                BigInt::from(source.num) * project.den * &s.num,
            );
            return value.ceil().to_i64().unwrap();
        }
        let estimate = self
            .timeline_duration_for_source(source_frames, source, project)
            .ceil() as i64;
        if !self.has_eased_segments() {
            return estimate;
        }
        let ratio = rate_ratio(source, project);
        let target = Fraction::integer(source_frames);
        let reaches =
            |frames: i64| self.exact_area_at(frames).mul(&ratio).cmp(&target) != Ordering::Less;
        let mut frames = estimate.max(0);
        while !reaches(frames) {
            frames += 1;
        }
        while frames > 0 && reaches(frames - 1) {
            frames -= 1;
        }
        frames
    }
}

struct Segment {
    ease: Ease,
    start_speed: f64,
    speed_delta: f64,
    length: f64,
    parent_length: f64,
    offset: f64,
}

impl Segment {
    fn ramp_area(&self, t: f64) -> f64 {
        t * self.start_speed
            + self.speed_delta * self.parent_length * self.ease.integral(t / self.parent_length)
    }

    fn area(&self, offset: f64) -> f64 {
        if self.ease == Ease::Linear {
            return offset * self.start_speed
                + (self.speed_delta * offset * offset) / (2.0 * self.length);
        }
        if self.offset == 0.0 {
            return self.ramp_area(offset);
        }
        self.ramp_area(self.offset + offset) - self.ramp_area(self.offset)
    }

    fn offset_for_area(&self, area: f64) -> f64 {
        if self.ease == Ease::Linear {
            if self.speed_delta == 0.0 {
                return area / self.start_speed;
            }
            let root = (self.start_speed * self.start_speed
                + (2.0 * area * self.speed_delta) / self.length)
                .sqrt();
            return (2.0 * area) / (self.start_speed + root);
        }
        let (mut low, mut high) = (0.0, self.length);
        for _ in 0..64 {
            let middle = (low + high) / 2.0;
            if self.area(middle) < area {
                low = middle;
            } else {
                high = middle;
            }
        }
        (low + high) / 2.0
    }

    fn speed_at(&self, offset: f64) -> f64 {
        if self.ease == Ease::Linear {
            return self.start_speed + (offset / self.length) * self.speed_delta;
        }
        let shape = self.ease.value((self.offset + offset) / self.parent_length);
        self.start_speed + self.speed_delta * shape
    }
}

struct ExactSegment {
    ease: Ease,
    start: Fraction,
    delta: Fraction,
    parent_length: i64,
    offset: i64,
    length: i64,
}

impl ExactSegment {
    fn ramp_area(&self, t: i64) -> Fraction {
        self.start
            .mul(&Fraction::integer(t))
            .add(&self.delta.mul(&self.ease.exact_area(t, self.parent_length)))
    }

    fn area(&self, offset: i64) -> Fraction {
        if self.offset == 0 {
            return self.ramp_area(offset);
        }
        self.ramp_area(self.offset + offset)
            .sub(&self.ramp_area(self.offset))
    }
}
