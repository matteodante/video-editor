use std::collections::BTreeMap;

use num_traits::{Signed, ToPrimitive, Zero};

use super::types::*;
use crate::commands::{RemovedItemSnapshot, SessionError};
use crate::project::types::AudioItem;
use crate::project::{
    AdjustmentLayer, Content, Controller, EmbeddedAudio, Layer, MaskLayer, Timeline,
};
use crate::subtitle::SubtitleCue;
use crate::time::{
    Fraction, Rate, exact_speed, fraction_to_f64, nearest_fraction_of, rate_ratio,
    timeline_to_source_frames,
};
use crate::timeline::position::{Remainder, clip_source_base, clip_source_offset};
use crate::timeline::speed::{MAX_RAMP_SEGMENT_FRAMES, SpeedCurve};
use crate::timeline::video::VideoClip;

// ---------------------------------------------------------------------------
// Items
// ---------------------------------------------------------------------------

/// Any timeline item, owned.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum AnyItem {
    Layer(Box<Layer>),
    Mask(MaskLayer),
    Controller(Controller),
    Adjustment(AdjustmentLayer),
    Audio(AudioItem),
}

/// Access shared by the five item vectors of a [`Timeline`].
pub(super) trait Kind: Clone + PartialEq + Sized {
    fn id(&self) -> &str;
    fn set_id(&mut self, id: String);
    fn track(&self) -> &str;
    fn start(&self) -> i64;
    fn frames(&self) -> i64;
    fn set_start(&mut self, from: i64);
    fn into_any(self) -> AnyItem;
    fn from_any(item: AnyItem) -> Option<Self>;
    fn snapshot(index: usize, item: Self) -> RemovedItemSnapshot;
    fn items(tl: &mut Timeline) -> &mut Vec<Self>;
}

macro_rules! plain_kind {
    ($ty:ty, $variant:ident, $field:ident) => {
        impl Kind for $ty {
            fn id(&self) -> &str {
                &self.id
            }
            fn set_id(&mut self, id: String) {
                self.id = id;
            }
            fn track(&self) -> &str {
                &self.track_id
            }
            fn start(&self) -> i64 {
                self.from
            }
            fn frames(&self) -> i64 {
                self.duration_in_frames
            }
            fn set_start(&mut self, from: i64) {
                self.from = from;
            }
            fn into_any(self) -> AnyItem {
                AnyItem::$variant(self)
            }
            fn from_any(item: AnyItem) -> Option<Self> {
                match item {
                    AnyItem::$variant(inner) => Some(inner),
                    _ => None,
                }
            }
            fn snapshot(index: usize, item: Self) -> RemovedItemSnapshot {
                RemovedItemSnapshot::$variant(index, item)
            }
            fn items(tl: &mut Timeline) -> &mut Vec<Self> {
                &mut tl.$field
            }
        }
    };
}

plain_kind!(MaskLayer, Mask, masks);
plain_kind!(Controller, Controller, controllers);
plain_kind!(AdjustmentLayer, Adjustment, adjustments);
plain_kind!(AudioItem, Audio, audio);

impl Kind for Layer {
    fn id(&self) -> &str {
        &self.id
    }
    fn set_id(&mut self, id: String) {
        self.id = id;
    }
    fn track(&self) -> &str {
        &self.track_id
    }
    fn start(&self) -> i64 {
        self.from
    }
    fn frames(&self) -> i64 {
        self.duration_in_frames
    }
    fn set_start(&mut self, from: i64) {
        self.from = from;
        if let Content::Video { clip, .. } = &mut self.content {
            clip.from = from;
            clip.span_from = from;
        }
    }
    fn into_any(self) -> AnyItem {
        AnyItem::Layer(Box::new(self))
    }
    fn from_any(item: AnyItem) -> Option<Self> {
        match item {
            AnyItem::Layer(inner) => Some(*inner),
            _ => None,
        }
    }
    fn snapshot(index: usize, item: Self) -> RemovedItemSnapshot {
        RemovedItemSnapshot::Layer(index, Box::new(item))
    }
    fn items(tl: &mut Timeline) -> &mut Vec<Self> {
        &mut tl.layers
    }
}

/// Runs `$body` with `$bound` bound to the item inside an [`AnyItem`] reference.
macro_rules! each_item {
    ($item:expr, $layer:ty, |$bound:ident| $body:expr) => {
        match $item {
            AnyItem::Layer(boxed) => {
                let $bound: $layer = boxed;
                $body
            }
            AnyItem::Mask($bound) => $body,
            AnyItem::Controller($bound) => $body,
            AnyItem::Adjustment($bound) => $body,
            AnyItem::Audio($bound) => $body,
        }
    };
}

/// The source window of a video clip: for forward clips, frame `k` shows `anchor + advance(k)`
/// (`source_start + remainder`). For reversed clips, frame `k` plays downward from `anchor`
/// (`source_end - remainder`) at constant `step = speed * ratio`.
pub(super) struct VideoWindow<'c> {
    pub(super) anchor: Fraction,
    pub(super) speed: Fraction,
    pub(super) ratio: Fraction,
    pub(super) curve: Option<&'c SpeedCurve>,
    pub(super) rate: Rate,
    pub(super) reversed: bool,
}

impl VideoWindow<'_> {
    /// Source frames from the window start to clip frame `k`; `k` is negative only for a clip
    /// without a curve.
    pub(super) fn advance(&self, k: i64) -> Fraction {
        match self.curve {
            Some(curve) if k >= 0 => curve.exact_area_at(k).mul(&self.ratio),
            _ => self.speed.mul(&frac(k)).mul(&self.ratio),
        }
    }

    pub(super) fn position(&self, k: i64) -> Fraction {
        self.anchor.add(&self.advance(k))
    }

    /// Source frames per timeline frame at clip frame `k`.
    pub(super) fn step_at(&self, k: i64) -> Fraction {
        match self.curve {
            Some(curve) => curve.exact_speed_at(k).mul(&self.ratio),
            None => self.speed.mul(&self.ratio),
        }
    }

    /// The forward window start after moving the clip's start by `advance` frames: into the curve,
    /// or back at the speed of its first frame, as the UI extends a start.
    pub(super) fn start_after(&self, advance: i64) -> Fraction {
        if advance < 0 {
            self.anchor.sub(&self.step_at(0).mul(&frac(-advance)))
        } else {
            self.position(advance)
        }
    }
}

pub(super) fn video_window<'c>(
    clip: &'c VideoClip,
    project: Rate,
    id: &str,
) -> Result<VideoWindow<'c>, SessionError> {
    let timing = &clip.timing;
    let speed = timing.speed.unwrap_or(1.0);
    if !(speed.is_finite() && speed > 0.0) {
        return Err(invalid(format!("clip `{id}` has invalid speed {speed}")));
    }
    let rate = timing
        .source_rate
        .map_or(project, Rate::normalized)
        .normalized();
    if rate.num <= 0 || rate.den <= 0 {
        return Err(invalid(format!(
            "clip `{id}` has no usable source frame rate"
        )));
    }
    let remainder = match timing.remainder {
        None => Fraction::zero(),
        Some(r) if r.den > 0 => Fraction::new(r.num, r.den),
        Some(r) => {
            return Err(invalid(format!(
                "clip `{id}` has invalid source frame offset {}/{}",
                r.num, r.den
            )));
        }
    };
    let exact = exact_speed(speed);
    let ratio = rate_ratio(rate, project);
    let curve = (!timing.reversed)
        .then_some(timing.speed_curve.as_ref())
        .flatten();
    if curve.is_none() && !exact.mul(&ratio).num.is_positive() {
        return Err(invalid(format!(
            "clip `{id}` has speed {speed} too small to edit"
        )));
    }
    let anchor = if timing.reversed {
        let end_int = match timing.source_end {
            Some(end) if end.is_finite() => end.floor() as i64,
            _ => {
                let dur = clip.duration_in_frames.round().max(0.0) as i64;
                let reach = floor_i64(&exact.mul(&frac(dur)).mul(&ratio))?;
                clip_source_base(timing) + reach
            }
        };
        frac(end_int).sub(&remainder)
    } else {
        frac(clip_source_base(timing)).add(&remainder)
    };
    Ok(VideoWindow {
        anchor,
        speed: exact,
        ratio,
        curve,
        rate,
        reversed: timing.reversed,
    })
}

/// A source frame offset in `[0, 1)` as the UI stores it (`toSourceRemainder`): terms that fit
/// a double exactly, the nearest such fraction when they do not, and none for a whole frame.
pub(in crate::commands) fn source_remainder(
    rest: &Fraction,
) -> Result<Option<Remainder>, SessionError> {
    let fitting = nearest_fraction_of(rest, MAX_SAFE_INTEGER);
    if fitting.num.is_zero() || fitting.num == fitting.den {
        return Ok(None);
    }
    match (fitting.num.to_i64(), fitting.den.to_i64()) {
        (Some(num), Some(den)) => Ok(Some(Remainder { num, den })),
        _ => Err(invalid("source frame offset overflows i64")),
    }
}

pub(super) fn write_video_start(
    clip: &mut VideoClip,
    audio: &mut EmbeddedAudio,
    start: &Fraction,
) -> Result<(), SessionError> {
    let base = floor_i64(start)?;
    clip.timing.remainder = source_remainder(&start.sub(&frac(base)))?;
    let base = base as f64;
    clip.timing.source_start = Some(base);
    clip.span_source_start = base;
    audio.source_start_exact =
        crate::timeline::position::exact_video_source_start(base, clip.timing.remainder);
    Ok(())
}

/// Sets a clip's length and keeps `sourceEnd` as the UI computes it: the source
/// start plus the frames the clip consumes, capped at the media length.
pub(super) fn set_video_frames(
    clip: &mut VideoClip,
    start: &Fraction,
    step: &Fraction,
    frames: i64,
) -> Result<(), SessionError> {
    clip.duration_in_frames = frames as f64;
    clip.timing.duration_in_frames = Some(frames as f64);
    let mut end = floor_i64(&start.add(&step.mul(&frac(frames))))?;
    if let Some(len) = known_length(clip.source_duration) {
        end = end.min(len);
    }
    clip.timing.source_end = Some(end as f64);
    Ok(())
}

/// The curve of clip frames `advance..advance + frames` of a clip that lasts `old` frames, as
/// the UI's `trimClipTiming` and `splitClipTiming` cut it: a moved start cuts the curve there or
/// grows it at its first speed, and a moved end cuts it there or holds its last speed.
pub(super) fn retimed_curve(
    curve: &SpeedCurve,
    old: i64,
    advance: i64,
    frames: i64,
) -> Option<SpeedCurve> {
    if advance > 0 {
        return curve.window(advance, advance + frames);
    }
    let (curve, old) = if advance < 0 {
        let grown = old - advance;
        (curve.extend_start(-advance, grown)?, grown)
    } else {
        (curve.clone(), old)
    };
    match frames.cmp(&old) {
        std::cmp::Ordering::Less => curve.window(0, frames),
        std::cmp::Ordering::Greater => curve.normalized(frames),
        std::cmp::Ordering::Equal => Some(curve),
    }
}

/// Stores a re-timed curve as the UI keeps one: a constant curve as the plain speed, any other
/// with its average speed in `speed`. The embedded audio reads the clip's speed.
pub(super) fn set_video_curve(clip: &mut VideoClip, audio: &mut EmbeddedAudio, curve: SpeedCurve) {
    let speed = curve.clip_speed();
    clip.timing.speed = Some(speed);
    clip.timing.speed_curve = curve.constant_speed().is_none().then_some(curve);
    audio.speed = speed;
}

/// `sourceEnd` of a clip with a speed curve after its end or source moved, as the UI sets it:
/// the source frame its end reaches, at least one past its start and at most the media length.
pub(super) fn set_curve_source_end(
    clip: &mut VideoClip,
    project: Rate,
) -> Result<(), SessionError> {
    let base = clip_source_base(&clip.timing);
    let frames = clip.duration_in_frames as i64;
    let reach = floor_i64(&clip_source_offset(&clip.timing, frames, project))?;
    let mut end = (base + reach).max(base + 1);
    if let Some(len) = known_length(clip.source_duration) {
        end = end.min(len);
    }
    clip.timing.source_end = Some(end as f64);
    Ok(())
}

pub(super) fn write_video_reversed(
    clip: &mut VideoClip,
    audio: &mut EmbeddedAudio,
    end: &Fraction,
    step: &Fraction,
    frames: i64,
) -> Result<(), SessionError> {
    let mut end_int = ceil_i64(end)?;
    let rest = frac(end_int).sub(end);
    let fitting = nearest_fraction_of(&rest, MAX_SAFE_INTEGER);
    let remainder = if fitting.num.is_zero() {
        None
    } else if fitting.num == fitting.den {
        end_int = end_int.saturating_sub(1);
        None
    } else {
        match (fitting.num.to_i64(), fitting.den.to_i64()) {
            (Some(num), Some(den)) => Some(Remainder { num, den }),
            _ => return Err(invalid("source frame offset overflows i64")),
        }
    };
    let bottom = fraction_to_f64(&end.sub(&step.mul(&frac(frames)))).max(0.0);
    clip.timing.remainder = remainder;
    clip.timing.source_end = Some(end_int as f64);
    clip.timing.source_start = Some(bottom);
    clip.timing.speed_curve = None;
    clip.span_source_start = bottom;
    clip.duration_in_frames = frames as f64;
    clip.timing.duration_in_frames = Some(frames as f64);
    audio.source_start_exact = bottom;
    Ok(())
}

pub(in crate::commands) fn retime_video(
    clip: &mut VideoClip,
    embedded_audio: &mut EmbeddedAudio,
    id: &str,
    rate: Rate,
    old_frames: i64,
    advance: i64,
    frames: i64,
) -> Result<(), SessionError> {
    let end_moved = frames != old_frames - advance;
    let window = video_window(clip, rate, id)?;
    let step = window.step_at(0);
    if window.reversed {
        let next_end = window.anchor.sub(&step.mul(&frac(advance)));
        if !next_end.num.is_positive() {
            return Err(invalid(format!(
                "clip `{id}` would start before source frame 0"
            )));
        }
        let last_pos = next_end.sub(&step.mul(&frac(frames - 1)));
        if advance + frames > old_frames && !last_pos.num.is_positive() {
            return Err(invalid(format!(
                "clip `{id}` would run past source frame 0"
            )));
        }
        if advance < 0
            && let Some(len) = known_length(clip.source_duration)
            && next_end.sub(&frac(len)).num.is_positive()
        {
            return Err(invalid(format!(
                "clip `{id}` would extend past media duration"
            )));
        }
        return write_video_reversed(clip, embedded_audio, &next_end, &step, frames);
    }
    let start = window.start_after(advance);
    let curve = match window.curve {
        Some(_) if advance == 0 && !end_moved => None,
        Some(curve) => Some(retimed_curve(curve, old_frames, advance, frames).ok_or_else(|| {
            invalid(format!(
                "clip `{id}` has a speed ramp longer than {MAX_RAMP_SEGMENT_FRAMES} frames, which an edit cannot cut"
            ))
        })?),
        None => None,
    };
    let curved = window.curve.is_some();
    if start.num.is_negative() {
        return Err(invalid(format!(
            "clip `{}` would start before source frame 0",
            id
        )));
    }
    if advance != 0 {
        write_video_start(clip, embedded_audio, &start)?;
    }
    if !curved {
        set_video_frames(clip, &start, &step, frames)?;
    } else {
        if let Some(curve) = curve {
            set_video_curve(clip, embedded_audio, curve);
        }
        clip.duration_in_frames = frames as f64;
        clip.timing.duration_in_frames = Some(frames as f64);
        if end_moved {
            set_curve_source_end(clip, rate)?;
        }
    }
    Ok(())
}

/// The frames of its composition a composition clip moves through in `frames` of its own timeline
/// frames (negative goes back), rounded toward zero as a UI trim rounds them.
pub(super) fn composition_frames(
    l: &Layer,
    frames: i64,
    ctx: Ctx<'_>,
) -> Result<i64, SessionError> {
    let Content::Composition {
        id,
        speed,
        source_fps,
        ..
    } = &l.content
    else {
        return Ok(0);
    };
    if !(speed.is_finite() && *speed > 0.0) {
        return Err(invalid(format!(
            "clip `{}` has invalid speed {speed}",
            l.id
        )));
    }
    let inner = ctx.inner_fps(*source_fps, id);
    Ok(timeline_to_source_frames(frames as f64, *speed, ctx.fps, inner) as i64)
}

/// The first composition frame a composition clip shows and the composition frames it advances
/// per timeline frame.
pub(super) fn composition_window(l: &Layer, ctx: Ctx<'_>) -> Result<(f64, f64), SessionError> {
    let Content::Composition {
        id,
        source_start,
        speed,
        source_fps,
        ..
    } = &l.content
    else {
        return Err(invalid(format!(
            "item `{}` is not a composition clip",
            l.id
        )));
    };
    if !(speed.is_finite() && *speed > 0.0) {
        return Err(invalid(format!(
            "clip `{}` has invalid speed {speed}",
            l.id
        )));
    }
    let inner = ctx.inner_fps(*source_fps, id);
    Ok((*source_start as f64, *speed * inner / ctx.fps))
}

/// Drops the cues before `offset` seconds and moves the rest that much earlier, as a start trim
/// by `offset` does (a negative offset moves them later).
pub(super) fn cues_from(cues: &mut Vec<SubtitleCue>, offset: f64) {
    cues.retain_mut(|cue| {
        if cue.end_seconds <= offset {
            return false;
        }
        cue.start_seconds = (cue.start_seconds - offset).max(0.0);
        cue.end_seconds -= offset;
        cue.end_seconds > cue.start_seconds
    });
}

/// Drops the cues from `end` seconds on and ends the rest by then, as an end trim does.
pub(super) fn cues_until(cues: &mut Vec<SubtitleCue>, end: f64) {
    cues.retain_mut(|cue| {
        if cue.start_seconds >= end {
            return false;
        }
        cue.end_seconds = cue.end_seconds.min(end);
        cue.end_seconds > cue.start_seconds
    });
}

/// The source window of an audio item: `start + k * step` for frame `k`. A reversed item plays
/// the window from its end back, as the mixer does, so its first frame plays the window's top.
pub(super) struct AudioWindow {
    pub(super) start: f64,
    pub(super) step: f64,
    pub(super) reversed: bool,
}

/// The rate an audio item counts its source frames in; a composition's sound counts at the
/// composition's rate, as the mixer plays it.
pub(super) fn audio_source_fps(a: &AudioItem, ctx: Ctx<'_>) -> f64 {
    match &a.composition_id {
        Some(composition) => ctx.inner_fps(a.source_fps, composition),
        None => a.source_fps.unwrap_or(ctx.fps),
    }
}

pub(super) fn audio_window(a: &AudioItem, ctx: Ctx<'_>) -> Result<AudioWindow, SessionError> {
    let source_fps = audio_source_fps(a, ctx);
    if !(a.speed.is_finite() && a.speed > 0.0 && source_fps.is_finite() && source_fps > 0.0) {
        return Err(invalid(format!(
            "audio item `{}` has invalid speed or source rate",
            a.id
        )));
    }
    Ok(AudioWindow {
        start: a.source_start_exact,
        step: a.speed * source_fps / ctx.fps,
        reversed: a.is_reversed,
    })
}

impl AnyItem {
    pub(super) fn id(&self) -> &str {
        each_item!(self, &Layer, |i| Kind::id(i))
    }

    pub(super) fn set_id(&mut self, id: String) {
        each_item!(self, &mut Layer, |i| Kind::set_id(i, id))
    }

    pub(super) fn track(&self) -> &str {
        each_item!(self, &Layer, |i| Kind::track(i))
    }

    pub(super) fn start(&self) -> i64 {
        each_item!(self, &Layer, |i| Kind::start(i))
    }

    pub(super) fn frames(&self) -> i64 {
        each_item!(self, &Layer, |i| Kind::frames(i))
    }

    pub(super) fn end(&self) -> i64 {
        self.start() + self.frames()
    }

    pub(super) fn set_start(&mut self, from: i64) {
        each_item!(self, &mut Layer, |i| Kind::set_start(i, from))
    }

    /// The link group the engine stores on every layer and audio item.
    pub(super) fn link(&self) -> Option<&str> {
        match self {
            Self::Audio(a) => a.linked_group_id.as_deref(),
            Self::Layer(l) => l.linked_group_id.as_deref(),
            _ => None,
        }
    }

    pub(super) fn set_link(&mut self, group: Option<String>) {
        match self {
            Self::Audio(a) => a.linked_group_id = group,
            Self::Layer(l) => l.linked_group_id = group,
            _ => {}
        }
    }

    pub(super) fn ensure_origin(&mut self) -> Option<String> {
        match self {
            Self::Layer(l) => {
                let origin = l.origin_id.clone().unwrap_or_else(|| l.id.clone());
                l.origin_id = Some(origin.clone());
                Some(origin)
            }
            Self::Audio(a) => {
                let origin = a.origin_id.clone().unwrap_or_else(|| a.id.clone());
                a.origin_id = Some(origin.clone());
                Some(origin)
            }
            _ => None,
        }
    }

    pub(super) fn set_origin(&mut self, origin: Option<String>) {
        match self {
            Self::Layer(l) => l.origin_id = origin,
            Self::Audio(a) => a.origin_id = origin,
            _ => {}
        }
    }

    pub(super) fn clear_fade_in(&mut self) {
        match self {
            Self::Layer(l) => {
                l.fade_in_seconds = 0.0;
                if let Content::Video { embedded_audio, .. } = &mut l.content
                    && embedded_audio.fade_in.0 > 0.0
                {
                    embedded_audio.fade_in = NO_FADE;
                }
            }
            Self::Audio(a) if a.fade_in.0 > 0.0 => a.fade_in = NO_FADE,
            _ => {}
        }
    }

    pub(super) fn clear_fade_out(&mut self) {
        match self {
            Self::Layer(l) => {
                l.fade_out_seconds = 0.0;
                if let Content::Video { embedded_audio, .. } = &mut l.content
                    && embedded_audio.fade_out.0 > 0.0
                {
                    embedded_audio.fade_out = NO_FADE;
                }
            }
            Self::Audio(a) if a.fade_out.0 > 0.0 => a.fade_out = NO_FADE,
            _ => {}
        }
    }

    /// Advances the source window by `advance` timeline frames (negative reveals
    /// earlier media) and sets the length to `frames`, keeping `from`. A composition
    /// clip advances into its composition; subtitle cues follow the cut edges. Items
    /// without source media only change length. Keyframes are the [`Draft`]'s.
    pub(super) fn retime(
        &mut self,
        advance: i64,
        frames: i64,
        ctx: Ctx<'_>,
    ) -> Result<(), SessionError> {
        if frames < 1 {
            return Err(invalid(format!(
                "item `{}` would last {frames} frames",
                self.id()
            )));
        }
        let old_frames = self.frames();
        let end_moved = frames != old_frames - advance;
        match self {
            Self::Layer(l) => {
                match &mut l.content {
                    Content::Video {
                        clip,
                        embedded_audio,
                        ..
                    } => {
                        retime_video(
                            clip,
                            embedded_audio,
                            &l.id,
                            ctx.rate,
                            old_frames,
                            advance,
                            frames,
                        )?;
                    }
                    Content::Composition { .. } if advance != 0 => {
                        let moved = composition_frames(l, advance, ctx)?;
                        if let Content::Composition { source_start, .. } = &mut l.content {
                            let next = source_start
                                .checked_add(moved)
                                .filter(|next| *next >= 0)
                                .ok_or_else(|| {
                                    invalid(format!(
                                        "clip `{}` would start before its composition's frame 0",
                                        l.id
                                    ))
                                })?;
                            *source_start = next;
                        }
                    }
                    Content::Subtitle(segment) => {
                        if advance != 0 {
                            cues_from(&mut segment.cues, advance as f64 / ctx.fps);
                        }
                        if end_moved {
                            cues_until(&mut segment.cues, frames as f64 / ctx.fps);
                        }
                    }
                    _ => {}
                }
                l.duration_in_frames = frames;
            }
            Self::Audio(a) => {
                let window = audio_window(a, ctx)?;
                // A reversed item plays its window from the top down, so its source start stays
                // with its last frame: it moves only when the end does, by what the end gains or
                // loses, and a moved start only shortens or lengthens the window's top.
                let moved = if window.reversed {
                    old_frames - advance - frames
                } else {
                    advance
                };
                if moved != 0 {
                    let start = window.start + moved as f64 * window.step;
                    if start < -EPS {
                        return Err(invalid(format!(
                            "audio item `{}` would start before source frame 0",
                            a.id
                        )));
                    }
                    let start = start.max(0.0);
                    a.source_start_exact = start;
                    a.source_start = start.floor() as i64;
                }
                a.duration_in_frames = frames;
            }
            Self::Mask(m) => m.duration_in_frames = frames,
            Self::Controller(c) => c.duration_in_frames = frames,
            Self::Adjustment(a) => a.duration_in_frames = frames,
        }
        Ok(())
    }

    /// Timeline frames the start can move earlier before the source runs out.
    /// `None` when nothing bounds it.
    pub(super) fn head_room(
        &self,
        ctx: Ctx<'_>,
        media: &BTreeMap<String, f64>,
    ) -> Result<Option<i64>, SessionError> {
        match self {
            Self::Layer(l) => match &l.content {
                Content::Video { media_id, clip, .. } => {
                    let window = video_window(clip, ctx.rate, &l.id)?;
                    if window.reversed {
                        let Some(len) = known_length(clip.source_duration)
                            .or_else(|| known_length(media.get(media_id).copied()))
                        else {
                            return Ok(None);
                        };
                        let room = frac(len).sub(&window.anchor);
                        return Ok(Some(floor_i64(&frac_div(&room, &window.step_at(0)))?));
                    }
                    // The source before the window, at the speed of the first frame.
                    Ok(Some(floor_i64(&frac_div(
                        &window.anchor,
                        &window.step_at(0),
                    ))?))
                }
                Content::Composition {
                    id,
                    source_start,
                    speed,
                    source_fps,
                    ..
                } => {
                    // The most frames back whose composition frames still fit before `source_start`.
                    let back = |n: i64| composition_frames(l, -n, ctx).map(|m| -m);
                    let step = speed * ctx.inner_fps(*source_fps, id) / ctx.fps;
                    let estimate = ((*source_start + 1) as f64 / step).ceil();
                    let mut n = if estimate.is_finite() {
                        (estimate as i64).clamp(0, FRAME_LIMIT)
                    } else {
                        0
                    };
                    while n > 0 && back(n)? > *source_start {
                        n -= 1;
                    }
                    while n < FRAME_LIMIT && back(n + 1)? <= *source_start {
                        n += 1;
                    }
                    Ok(Some(n))
                }
                _ => Ok(None),
            },
            Self::Audio(a) => {
                let window = audio_window(a, ctx)?;
                if window.reversed {
                    // A reversed item's first frame plays the window's top, so the start reaches
                    // back as far as media remains after the window.
                    let Some(len) = known_length(media.get(&a.media_id).copied()) else {
                        return Ok(None);
                    };
                    let top = window.start + a.duration_in_frames as f64 * window.step;
                    return Ok(Some(((len as f64 - top) / window.step + EPS).floor() as i64));
                }
                Ok(Some((window.start / window.step + EPS).floor() as i64))
            }
            _ => Ok(None),
        }
    }

    /// The longest the item can last from its current source start, or `None`
    /// when the media length is unknown.
    pub(super) fn max_frames(
        &self,
        ctx: Ctx<'_>,
        media: &BTreeMap<String, f64>,
    ) -> Result<Option<i64>, SessionError> {
        match self {
            Self::Layer(l) => match &l.content {
                Content::Video { media_id, clip, .. } => {
                    let window = video_window(clip, ctx.rate, &l.id)?;
                    if window.reversed {
                        return Ok(Some(
                            ceil_i64(&frac_div(&window.anchor, &window.step_at(0)))?.max(0),
                        ));
                    }
                    let len = known_length(clip.source_duration)
                        .or_else(|| known_length(media.get(media_id).copied()));
                    let Some(len) = len else {
                        return Ok(None);
                    };
                    if window.curve.is_some() {
                        // As the UI's `maxTrimExtension`: the media left after the clip's end, at
                        // the speed of its last frame. Media shorter than the clip already is
                        // gives fewer frames than it has, which allows no extension.
                        let frames = l.duration_in_frames;
                        let left = frac(len).sub(&window.position(frames));
                        let more = floor_i64(&frac_div(&left, &window.step_at(frames)))?;
                        return Ok(Some(frames + more));
                    }
                    let room = frac(len).sub(&window.anchor);
                    Ok(Some(ceil_i64(&frac_div(&room, &window.step_at(0)))?.max(0)))
                }
                _ => Ok(None),
            },
            Self::Audio(a) => {
                let window = audio_window(a, ctx)?;
                if window.reversed {
                    // The end grows by moving the source start earlier, as far as frame 0.
                    let more = (window.start / window.step + EPS).floor() as i64;
                    return Ok(Some(a.duration_in_frames + more));
                }
                let Some(len) = known_length(media.get(&a.media_id).copied()) else {
                    return Ok(None);
                };
                let frames = ((len as f64 - window.start) / window.step - EPS).ceil();
                Ok(Some(frames.max(0.0) as i64))
            }
            _ => Ok(None),
        }
    }

    /// The frame rate the item's source frames count in.
    pub(super) fn source_rate(&self, ctx: Ctx<'_>) -> Result<Rate, SessionError> {
        match self {
            Self::Layer(l) => match &l.content {
                Content::Video { clip, .. } => Ok(video_window(clip, ctx.rate, &l.id)?.rate),
                Content::Composition { id, source_fps, .. } => rate_of(
                    ctx.inner_fps(*source_fps, id),
                    "composition clip source fps",
                ),
                _ => Err(invalid(format!(
                    "item `{}` has no source media to slip",
                    l.id
                ))),
            },
            Self::Audio(a) => {
                audio_window(a, ctx)?;
                rate_of(audio_source_fps(a, ctx), "audio source fps")
            }
            other => Err(invalid(format!(
                "item `{}` has no source media to slip",
                other.id()
            ))),
        }
    }

    /// Exact fractional range of slip deltas (in source frames of the slip anchor) that keeps the
    /// item inside its media. `ratio` converts anchor frames to this item's frames.
    pub(super) fn slip_bounds_frac(
        &self,
        ratio: &Fraction,
        ctx: Ctx<'_>,
        media: &BTreeMap<String, f64>,
    ) -> Result<(Fraction, Option<Fraction>), SessionError> {
        let frames = self.frames();
        match self {
            Self::Layer(l) => match &l.content {
                Content::Video { media_id, clip, .. } => {
                    let window = video_window(clip, ctx.rate, &l.id)?;
                    let len = known_length(clip.source_duration)
                        .or_else(|| known_length(media.get(media_id).copied()));
                    if window.reversed {
                        let step = window.step_at(0);
                        // Strict lower bound: last_pos = anchor + delta - step*(frames-1) > 0.
                        // Keep a tiny rational margin? No, callers check strictly > min_delta or >= lo.
                        let min_delta = step.mul(&frac(frames - 1)).sub(&window.anchor);
                        let lo = frac_div(&min_delta, ratio);
                        let hi = len.map(|len| frac_div(&frac(len).sub(&window.anchor), ratio));
                        return Ok((lo, hi));
                    }
                    let lo = frac_div(&window.anchor.mul(&frac(-1)), ratio);
                    let last = window.position(frames - 1);
                    let hi = len.map(|len| frac_div(&frac(len).sub(&last), ratio));
                    Ok((lo, hi))
                }
                Content::Composition { id, .. } => {
                    let (start, step) = composition_window(l, ctx)?;
                    let r = fraction_to_f64(ratio);
                    let lo_f = -start / r;
                    let last = start + (frames - 1) as f64 * step;
                    let hi_f = ctx.compositions.get(id).map(|c| (c.1 as f64 - last) / r);
                    let to_frac_ceil =
                        |v: f64| Fraction::new((v * 1_000_000.0).ceil() as i64, 1_000_000i64);
                    let to_frac_floor =
                        |v: f64| Fraction::new((v * 1_000_000.0).floor() as i64, 1_000_000i64);
                    Ok((to_frac_ceil(lo_f), hi_f.map(to_frac_floor)))
                }
                _ => Err(invalid(format!(
                    "item `{}` has no source media to slip",
                    l.id
                ))),
            },
            Self::Audio(a) => {
                let window = audio_window(a, ctx)?;
                let r = fraction_to_f64(ratio);
                let lo_f = -window.start / r;
                let last = window.start + (frames - 1) as f64 * window.step;
                let hi_f = known_length(media.get(&a.media_id).copied())
                    .map(|len| (len as f64 - last) / r);
                let to_frac_ceil =
                    |v: f64| Fraction::new((v * 1_000_000.0).ceil() as i64, 1_000_000i64);
                let to_frac_floor =
                    |v: f64| Fraction::new((v * 1_000_000.0).floor() as i64, 1_000_000i64);
                Ok((to_frac_ceil(lo_f), hi_f.map(to_frac_floor)))
            }
            other => Err(invalid(format!(
                "item `{}` has no source media to slip",
                other.id()
            ))),
        }
    }

    /// Range of slip deltas (in source frames of the slip anchor) that keeps the
    /// item inside its media. `ratio` converts anchor frames to this item's frames.
    pub(super) fn slip_bounds(
        &self,
        ratio: &Fraction,
        ctx: Ctx<'_>,
        media: &BTreeMap<String, f64>,
    ) -> Result<(i64, Option<i64>), SessionError> {
        let frames = self.frames();
        match self {
            Self::Layer(l) => match &l.content {
                Content::Video { media_id, clip, .. } => {
                    let window = video_window(clip, ctx.rate, &l.id)?;
                    let len = known_length(clip.source_duration)
                        .or_else(|| known_length(media.get(media_id).copied()));
                    if window.reversed {
                        let step = window.step_at(0);
                        let min_delta = step.mul(&frac(frames - 1)).sub(&window.anchor);
                        let lo = floor_i64(&frac_div(&min_delta, ratio))? + 1;
                        let hi = match len {
                            Some(len) => {
                                Some(floor_i64(&frac_div(&frac(len).sub(&window.anchor), ratio))?)
                            }
                            None => None,
                        };
                        return Ok((lo, hi));
                    }
                    let lo = ceil_i64(&frac_div(&window.anchor.mul(&frac(-1)), ratio))?;
                    let last = window.position(frames - 1);
                    let hi = match len {
                        Some(len) => Some(ceil_i64(&frac_div(&frac(len).sub(&last), ratio))? - 1),
                        None => None,
                    };
                    Ok((lo, hi))
                }
                Content::Composition { id, .. } => {
                    let (start, step) = composition_window(l, ctx)?;
                    let r = fraction_to_f64(ratio);
                    let lo = (-start / r - EPS).ceil() as i64;
                    let last = start + (frames - 1) as f64 * step;
                    let hi = ctx
                        .compositions
                        .get(id)
                        .map(|c| ((c.1 as f64 - last) / r - EPS).ceil() as i64 - 1);
                    Ok((lo, hi))
                }
                _ => Err(invalid(format!(
                    "item `{}` has no source media to slip",
                    l.id
                ))),
            },
            Self::Audio(a) => {
                let window = audio_window(a, ctx)?;
                let r = fraction_to_f64(ratio);
                let lo = (-window.start / r - EPS).ceil() as i64;
                let last = window.start + (frames - 1) as f64 * window.step;
                let hi = known_length(media.get(&a.media_id).copied())
                    .map(|len| ((len as f64 - last) / r - EPS).ceil() as i64 - 1);
                Ok((lo, hi))
            }
            other => Err(invalid(format!(
                "item `{}` has no source media to slip",
                other.id()
            ))),
        }
    }

    /// Moves the source window by `by` of the item's own source frames.
    pub(super) fn slip(&mut self, by: &Fraction, ctx: Ctx<'_>) -> Result<(), SessionError> {
        let frames = self.frames();
        match self {
            Self::Layer(l) => {
                if let Content::Video {
                    clip,
                    embedded_audio,
                    ..
                } = &mut l.content
                {
                    let window = video_window(clip, ctx.rate, &l.id)?;
                    let step = window.step_at(0);
                    if window.reversed {
                        let next_end = window.anchor.add(by);
                        let last_pos = next_end.sub(&step.mul(&frac(frames - 1)));
                        if !last_pos.num.is_positive() {
                            return Err(invalid(format!(
                                "clip `{}` would start before source frame 0",
                                l.id
                            )));
                        }
                        if let Some(len) = known_length(clip.source_duration)
                            && next_end.sub(&frac(len)).num.is_positive()
                        {
                            return Err(invalid(format!(
                                "clip `{}` would extend past media duration",
                                l.id
                            )));
                        }
                        write_video_reversed(clip, embedded_audio, &next_end, &step, frames)?;
                        return Ok(());
                    }
                    let start = window.anchor.add(by);
                    let curved = window.curve.is_some();
                    if start.num.is_negative() {
                        return Err(invalid(format!(
                            "clip `{}` would start before source frame 0",
                            l.id
                        )));
                    }
                    let old_base = clip_source_base(&clip.timing);
                    write_video_start(clip, embedded_audio, &start)?;
                    if !curved {
                        set_video_frames(clip, &start, &step, frames)?;
                    } else if let Some(end) = clip.timing.source_end {
                        // The curve stays as it is and `sourceEnd` moves with the start, as the
                        // UI's slip moved both.
                        let moved = (clip_source_base(&clip.timing) - old_base) as f64;
                        let len =
                            known_length(clip.source_duration).map_or(f64::INFINITY, |l| l as f64);
                        clip.timing.source_end = Some((end + moved).min(len));
                    } else {
                        set_curve_source_end(clip, ctx.rate)?;
                    }
                } else if let Content::Composition { source_start, .. } = &mut l.content {
                    let start = frac(*source_start).add(by);
                    if start.num.is_negative() {
                        return Err(invalid(format!(
                            "clip `{}` would start before composition frame 0",
                            l.id
                        )));
                    }
                    *source_start = floor_i64(&start)?;
                }
                Ok(())
            }
            Self::Audio(a) => {
                let window = audio_window(a, ctx)?;
                let start = window.start + fraction_to_f64(by);
                if start < -EPS {
                    return Err(invalid(format!(
                        "audio item `{}` would start before source frame 0",
                        a.id
                    )));
                }
                let start = start.max(0.0);
                a.source_start_exact = start;
                a.source_start = start.floor() as i64;
                Ok(())
            }
            other => Err(invalid(format!(
                "item `{}` has no source media to slip",
                other.id()
            ))),
        }
    }
}
