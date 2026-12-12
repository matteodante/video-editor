use crate::time::{
    Fraction, MAX_SPEED_DENOMINATOR, Rate, exact_speed, fraction_to_f64, rate_ratio,
};
use num_bigint::BigInt;
use num_traits::ToPrimitive;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::BTreeMap;

pub const MIN_CURVE_SPEED: f64 = 0.1;
pub const MAX_CURVE_SPEED: f64 = 10.0;
/// The longest ramp (a segment whose speed changes) a normalized curve keeps: past it the exact
/// speeds along the ramp no longer fit the speed denominator.
pub const MAX_RAMP_SEGMENT_FRAMES: i64 = MAX_SPEED_DENOMINATOR / 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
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

    pub fn value(self, x: f64) -> f64 {
        match self {
            Self::Linear => x,
            Self::Smooth => x * x * (3.0 - 2.0 * x),
            Self::EaseIn => x * x,
            Self::EaseOut => x * (2.0 - x),
        }
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EaseSlice {
    pub offset: i64,
    pub length: i64,
    pub from: f64,
    pub to: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedKey {
    pub frame: i64,
    pub speed: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<Ease>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "ease_slice")]
    pub ease_slice: Option<EaseSlice>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpeedCurve {
    pub keys: Vec<SpeedKey>,
}

#[derive(Debug, PartialEq)]
pub struct CurveError(pub String);

impl SpeedCurve {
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
        let Some(last) = self.keys.last() else {
            return 1.0;
        };
        if last.frame == 0 {
            return self.keys[0].speed;
        }
        self.area_at(last.frame as f64) / last.frame as f64
    }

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
            return source_start + value.floor().to_i64().unwrap_or(0);
        }
        let exact = self
            .exact_area_at(timeline_frame)
            .mul(&rate_ratio(source, project));
        source_start + exact.floor().to_i64().unwrap_or(0)
    }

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
            return value.ceil().to_i64().unwrap_or(source_frames);
        }
        let estimate = self
            .timeline_duration_for_source(source_frames, source, project)
            .ceil() as i64;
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

    /// The speed a clip's `speed` field holds for this curve: the constant speed, else the
    /// average over the keyed frames.
    pub fn clip_speed(&self) -> f64 {
        self.constant_speed()
            .unwrap_or_else(|| self.average_speed())
    }

    /// The speed a cut at `frame` gives the key it makes: a key's own speed on a key or at and
    /// past the last one, else the exact speed there as the nearest double.
    fn cut_speed(&self, frame: i64) -> f64 {
        let last = &self.keys[self.keys.len() - 1];
        if frame >= last.frame {
            return last.speed;
        }
        match self.keys.iter().find(|k| k.frame == frame) {
            Some(key) => key.speed,
            None => fraction_to_f64(&self.exact_speed_at(frame)),
        }
    }

    /// The ease a cut keeps for its part `from..to` of the segment `from` falls in: the
    /// segment's own ease when the part is the whole eased shape, else a slice of that shape.
    fn ease_for_part(&self, from: i64, to: i64) -> (Option<Ease>, Option<EaseSlice>) {
        let Some(index) = self.keys.iter().rposition(|k| k.frame <= from) else {
            return (None, None);
        };
        let (start, Some(end)) = (&self.keys[index], self.keys.get(index + 1)) else {
            return (None, None);
        };
        let ease = match start.ease {
            None | Some(Ease::Linear) => return (None, None),
            Some(ease) => ease,
        };
        let parent_length = start
            .ease_slice
            .map_or(end.frame - start.frame, |s| s.length);
        let offset = start.ease_slice.map_or(0, |s| s.offset) + (from - start.frame);
        if offset == 0 && to - from == parent_length {
            return (Some(ease), start.ease_slice);
        }
        let slice = EaseSlice {
            offset,
            length: parent_length,
            from: start.ease_slice.map_or(start.speed, |s| s.from),
            to: start.ease_slice.map_or(end.speed, |s| s.to),
        };
        (Some(ease), Some(slice))
    }

    /// The part of the curve from clip frame `from` to `to`, re-keyed from frame 0: the keys
    /// inside it keep their speeds and the cut ends take the speed there, so frame `k` of the
    /// part moves as frame `from + k` of the whole. `None` when the part would hold a ramp longer
    /// than [`MAX_RAMP_SEGMENT_FRAMES`].
    pub fn window(&self, from: i64, to: i64) -> Option<SpeedCurve> {
        let length = (to - from).max(1);
        let inner: Vec<&SpeedKey> = self
            .keys
            .iter()
            .filter(|k| k.frame > from && k.frame < to)
            .collect();
        let mut cuts = Vec::with_capacity(inner.len() + 2);
        cuts.push(from);
        cuts.extend(inner.iter().map(|k| k.frame));
        cuts.push(to);
        let mut keys = Vec::with_capacity(cuts.len());
        keys.push(plain_key(0, self.cut_speed(from)));
        keys.extend(inner.iter().map(|k| plain_key(k.frame - from, k.speed)));
        keys.push(plain_key(length, self.cut_speed(to)));
        for i in 0..keys.len() - 1 {
            let (ease, slice) = self.ease_for_part(cuts[i], cuts[i + 1]);
            keys[i].ease = ease;
            keys[i].ease_slice = slice;
        }
        normalize_keys(&keys, length)
    }

    /// The curve with `frames` more frames before its start, run at its first speed, for a clip
    /// that then lasts `duration` frames.
    pub fn extend_start(&self, frames: i64, duration: i64) -> Option<SpeedCurve> {
        let mut keys = Vec::with_capacity(self.keys.len() + 1);
        keys.push(plain_key(0, self.keys[0].speed));
        keys.extend(self.keys.iter().map(|k| SpeedKey {
            frame: k.frame + frames,
            ..*k
        }));
        normalize_keys(&keys, duration)
    }

    /// The curve for a clip of `duration` frames: keys past the end move onto it, a key at frame
    /// 0 and one at the end hold the speeds there, and linear eases are dropped.
    pub fn normalized(&self, duration: i64) -> Option<SpeedCurve> {
        normalize_keys(&self.keys, duration)
    }

    /// Normalize raw authored keys into a valid curve for `duration` frames.
    pub fn from_raw_keys(keys: &[SpeedKey], duration: i64) -> Option<SpeedCurve> {
        normalize_keys(keys, duration)
    }

    /// Scale keyframe positions from `from_duration` to `to_duration` while keeping key speeds.
    pub fn scale_frames(&self, from_duration: i64, to_duration: i64) -> Option<SpeedCurve> {
        if from_duration < 1 || to_duration < 1 {
            return None;
        }
        let factor = to_duration as f64 / from_duration as f64;
        let keys: Vec<SpeedKey> = self
            .keys
            .iter()
            .map(|key| {
                let (ease, ease_slice) = scale_ease_fields(*key, factor, 1.0);
                SpeedKey {
                    frame: (key.frame as f64 * factor).round() as i64,
                    speed: key.speed,
                    ease,
                    ease_slice,
                }
            })
            .collect();
        normalize_keys(&keys, to_duration)
    }

    /// Rate-stretch the curve from `from_duration` to `to_duration`, dividing speeds by `factor`.
    /// Returns `None` if any key speed leaves `[MIN_CURVE_SPEED, MAX_CURVE_SPEED]`.
    pub fn stretch(&self, from_duration: i64, to_duration: i64) -> Option<SpeedCurve> {
        if from_duration < 1 || to_duration < 1 {
            return None;
        }
        let factor = to_duration as f64 / from_duration as f64;
        let mut keys = Vec::with_capacity(self.keys.len());
        for key in &self.keys {
            let speed = key.speed / factor;
            if !(MIN_CURVE_SPEED..=MAX_CURVE_SPEED).contains(&speed) {
                return None;
            }
            let (ease, ease_slice) = scale_ease_fields(*key, factor, factor);
            keys.push(SpeedKey {
                frame: (key.frame as f64 * factor).round() as i64,
                speed: (speed * 100.0).round() / 100.0,
                ease,
                ease_slice,
            });
        }
        normalize_keys(&keys, to_duration)
    }

    /// Join adjacent parts `(from, duration, speed, curve)` spanning `total_duration` from `first_from`.
    pub fn join(
        parts: &[(i64, i64, f64, Option<&SpeedCurve>)],
        total_duration: i64,
        first_from: i64,
    ) -> Option<SpeedCurve> {
        if !parts.iter().any(|part| part.3.is_some()) {
            return None;
        }
        let mut keys: Vec<SpeedKey> = Vec::new();
        for &(from, duration, speed, curve_opt) in parts {
            let owned;
            let curve = match curve_opt {
                Some(c) => c,
                None => {
                    owned = normalize_keys(&[plain_key(0, speed)], duration)?;
                    &owned
                }
            };
            let offset = from - first_from;
            for key in &curve.keys {
                let frame = offset + key.frame;
                match keys.last_mut() {
                    None => keys.push(SpeedKey { frame, ..*key }),
                    Some(prev) if frame > prev.frame => keys.push(SpeedKey { frame, ..*key }),
                    Some(prev) if (key.speed - prev.speed).abs() > f64::EPSILON => {
                        let next_frame = prev.frame + 1;
                        keys.push(SpeedKey {
                            frame: next_frame,
                            ..*key
                        });
                    }
                    Some(prev) => {
                        let prev_frame = prev.frame;
                        *prev = SpeedKey {
                            frame: prev_frame,
                            ..*key
                        };
                    }
                }
            }
        }
        let joined = normalize_keys(&keys, total_duration)?;
        let coalesced = coalesce_ease_slices(&joined.keys);
        SpeedCurve::new(coalesced).ok()
    }
}

fn scale_ease_fields(
    key: SpeedKey,
    factor: f64,
    speed_divisor: f64,
) -> (Option<Ease>, Option<EaseSlice>) {
    let Some(ease) = key.ease else {
        return (None, None);
    };
    let Some(slice) = key.ease_slice else {
        return (Some(ease), None);
    };
    let scale_speed = |s: f64| -> f64 {
        if (speed_divisor - 1.0).abs() < f64::EPSILON {
            s
        } else {
            ((s / speed_divisor) * 100.0).round() / 100.0
        }
    };
    (
        Some(ease),
        Some(EaseSlice {
            offset: (slice.offset as f64 * factor).round() as i64,
            length: (slice.length as f64 * factor).round().max(1.0) as i64,
            from: scale_speed(slice.from),
            to: scale_speed(slice.to),
        }),
    )
}

fn coalesce_ease_slices(keys: &[SpeedKey]) -> Vec<SpeedKey> {
    let mut merged: Vec<SpeedKey> = Vec::with_capacity(keys.len());
    for (index, key) in keys.iter().enumerate() {
        let is_inner = index + 1 < keys.len();
        let skip = if is_inner
            && let Some(prev) = merged.last()
            && prev.ease.is_some()
            && prev.ease == key.ease
            && let (Some(ps), Some(ks)) = (prev.ease_slice, key.ease_slice)
        {
            ps.length == ks.length
                && (ps.from - ks.from).abs() <= f64::EPSILON
                && (ps.to - ks.to).abs() <= f64::EPSILON
                && ps.offset + (key.frame - prev.frame) == ks.offset
        } else {
            false
        };
        if !skip {
            merged.push(*key);
        }
    }
    let len = merged.len();
    for i in 0..len {
        if let Some(slice) = merged[i].ease_slice
            && let Some(next) = merged.get(i + 1)
            && slice.offset == 0
            && next.frame - merged[i].frame == slice.length
        {
            merged[i] = SpeedKey {
                frame: merged[i].frame,
                speed: slice.from,
                ease: merged[i].ease,
                ease_slice: None,
            };
        }
    }
    merged
}

fn plain_key(frame: i64, speed: f64) -> SpeedKey {
    SpeedKey {
        frame,
        speed,
        ease: None,
        ease_slice: None,
    }
}

fn clamp_curve_speed(speed: f64) -> f64 {
    speed.clamp(MIN_CURVE_SPEED, MAX_CURVE_SPEED)
}

/// An ease slice that still holds a segment `segment_length` frames long, its speeds clamped.
fn holding_slice(slice: EaseSlice, segment_length: i64) -> Option<EaseSlice> {
    if slice.offset < 0
        || slice.length < 1
        || slice.offset + segment_length > slice.length
        || !slice.from.is_finite()
        || !slice.to.is_finite()
    {
        return None;
    }
    Some(EaseSlice {
        from: clamp_curve_speed(slice.from),
        to: clamp_curve_speed(slice.to),
        ..slice
    })
}

/// Keys as a curve for a clip of `duration` frames, as the UI normalizes a curve: frames clamped
/// to `0..=duration` (a later key at the same frame wins), speeds clamped, linear eases and
/// slices that no longer fit dropped, and keys added at frame 0 and at the end.
fn normalize_keys(keys: &[SpeedKey], duration: i64) -> Option<SpeedCurve> {
    if keys.is_empty() || duration < 1 {
        return None;
    }
    let mut at: BTreeMap<i64, SpeedKey> = BTreeMap::new();
    for key in keys {
        if !key.speed.is_finite() {
            return None;
        }
        let frame = key.frame.clamp(0, duration);
        at.insert(
            frame,
            SpeedKey {
                frame,
                speed: clamp_curve_speed(key.speed),
                ease: key.ease.filter(|e| *e != Ease::Linear),
                ease_slice: key.ease_slice,
            },
        );
    }
    let frames: Vec<i64> = at.keys().copied().collect();
    let mut out: Vec<SpeedKey> = Vec::with_capacity(frames.len() + 2);
    for (i, frame) in frames.iter().enumerate() {
        let key = at[frame];
        match (key.ease, frames.get(i + 1)) {
            (Some(ease), Some(next)) => out.push(SpeedKey {
                ease: Some(ease),
                ease_slice: key.ease_slice.and_then(|s| holding_slice(s, next - frame)),
                ..plain_key(*frame, key.speed)
            }),
            _ => out.push(plain_key(*frame, key.speed)),
        }
    }
    if out[0].frame != 0 {
        out.insert(0, plain_key(0, out[0].speed));
    }
    let last = out[out.len() - 1];
    if last.frame != duration {
        out.push(plain_key(duration, last.speed));
    }
    let overlong = out
        .windows(2)
        .any(|w| w[0].speed != w[1].speed && w[1].frame - w[0].frame > MAX_RAMP_SEGMENT_FRAMES);
    if overlong {
        return None;
    }
    SpeedCurve::new(out).ok()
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
