//! Editorial edits the session owns as single undo steps: three- and four-point
//! insert and overwrite, and ripple, roll, slip and slide trims.
//!
//! A command plans its result on a [`Draft`], which holds owned copies of every
//! item on the tracks the command may touch. Planning validates and clamps
//! everything first, so a rejected command leaves the timeline as it was.
//! [`commit`] then writes the draft back and records an [`NleUndo`]. The undo
//! holds `(id, old_from)` for items that only moved, and full copies of items
//! whose timing changed. Removed items are copied too. It also lists the ids the
//! command created, the old keyframes of every id whose keyframes changed, and the
//! old transitions when they changed.
//!
//! Keyframes count from an item's start, so a piece whose content moved earlier
//! (a head trim, or a right half) carries its item's keyframes moved back as far.
//! The transition at a cut item's end moves to the piece that ends there, and the
//! transitions of every changed item are repaired: a transition whose clip was
//! removed rejoins an adjacent visual clip when one fits, one longer than its
//! clips or their available media handles allows shortens, and one that can no
//! longer hold is dropped and reported in `transitionBreakages`.
//!
//! A slide stops before a transition of the slid clips or their neighbours no
//! longer fits its clips, and before a neighbour's keyframe leaves its clip or
//! enters a transition. Between pieces of one take (the caller's `origin_ids`)
//! it also slips the slid clips, so the picture runs on across both cuts.
//!
//! Units: `from`, durations, `record_in`/`record_out` and every trim `delta`
//! except slip's are timeline frames of the edited composition.
//! `source_in`/`source_out`, `source_duration`, `media_durations` and the slip
//! `delta` are source frames at the media's own frame rate.

mod editorial;
#[cfg(test)]
mod interchange_tests;
#[cfg(test)]
mod tests;

pub use editorial::{RateStretchRippleMode, RateStretchTarget};

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use num_traits::{Signed, ToPrimitive, Zero};
use serde::{Deserialize, Serialize};

use super::timeline::recompute_timeline_derived;
use super::{
    ChangeKind, Command, InverseOp, RemovedItemSnapshot, SessionDelta, SessionError,
    TransitionBreakage, TransitionBreakageReason, timeline_mut,
};
use crate::keyframes::ItemKeyframes;
use crate::lottie::{LoopMode, LottieTiming};
use crate::project::types::{AudioItem, Track};
use crate::project::{
    AdjustmentLayer, AutoOrientMode, Content, Controller, EmbeddedAudio, Layer, MaskLayer, Project,
    Timeline, Transform3D,
};
use crate::subtitle::SubtitleCue;
use crate::time::{
    Fraction, Rate, exact_speed, fraction_to_f64, nearest_fraction_of, rate_ratio,
    timeline_to_source_frames, to_rate,
};
use crate::timeline::position::{ClipTiming, Remainder, clip_source_base, clip_source_offset};
use crate::timeline::speed::{MAX_RAMP_SEGMENT_FRAMES, SpeedCurve};
use crate::timeline::video::VideoClip;
use crate::transitions::Transition;

/// Largest frame number or delta an editorial command accepts (about 297 years at 30 fps).
const FRAME_LIMIT: i64 = 1 << 48;
/// Speed range the project reader keeps for audio items; fit-to-fill stays inside it.
const MIN_SPEED: f64 = 0.1;
const MAX_SPEED: f64 = 16.0;
/// Tolerance for the `f64` source positions of audio items.
const EPS: f64 = 1e-9;
/// Largest denominator of a stored source frame offset: its terms stay exact as doubles.
const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;
/// Fade defaults of the project reader (`audioFade*`, `audioFade*Curve`, `audioFade*CurveX`).
const NO_FADE: (f64, f64, f64) = (0.0, 0.0, 0.52);

/// What a source range is: timed media (`video`, `audio`), a still `image`, or a `lottie`
/// animation. A Lottie clip lasts as long as the marked range and plays the whole animation
/// from its first frame, looping, as a Lottie dropped on the timeline does; it needs
/// `sourceFps` (the animation's frame rate, 30 when absent) and `sourceDuration` (its frames).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EditSourceKind {
    Video,
    Audio,
    Image,
    Lottie,
}

/// The source side of an insert or overwrite edit, as marked in a source monitor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditSource {
    #[serde(alias = "media_id")]
    pub media_id: String,
    pub kind: EditSourceKind,
    /// First source frame of the range (inclusive), in source frames.
    #[serde(default, alias = "source_in")]
    pub source_in: Option<i64>,
    /// End of the range (exclusive), in source frames.
    #[serde(default, alias = "source_out")]
    pub source_out: Option<i64>,
    /// Frame rate the source frames count in. `None` means the composition rate.
    #[serde(default, alias = "source_fps")]
    pub source_fps: Option<f64>,
    /// Media length in source frames, when known. Edits never reach past it.
    #[serde(default, alias = "source_duration")]
    pub source_duration: Option<f64>,
    /// Pixel size of the media, `[width, height]`.
    #[serde(default, alias = "source_size")]
    pub source_size: Option<(f64, f64)>,
    /// Whether a `video` source carries an audio stream an audio target can use.
    #[serde(default, alias = "has_audio")]
    pub has_audio: bool,
}

/// How a four-point edit resolves a source range and a record range of different lengths.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FitMode {
    /// Keep `source_in` and the record range; the source range ends where the record range does.
    Trim,
    /// Keep both ranges and change the clip speed so the source range fills the record range.
    FitToFill,
}

fn default_true() -> bool {
    true
}

/// A missing target track that `insertEdit` or `overwriteEdit` creates atomically in the same
/// undo step as the edit itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditNewTrack {
    pub id: String,
    pub order: f64,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default)]
    pub solo: bool,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub volume: f64,
}

/// Arguments of `insertEdit` and `overwriteEdit`.
///
/// The command enum carries them boxed so it stays small; on the wire the fields
/// sit next to `op` like those of every other command.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditArgs {
    #[serde(default)]
    pub composition_id: Option<String>,
    pub source: EditSource,
    /// First timeline frame of the record range (inclusive).
    #[serde(default)]
    pub record_in: Option<i64>,
    /// End of the record range (exclusive), in timeline frames.
    #[serde(default)]
    pub record_out: Option<i64>,
    /// Required when all four points are set and the two ranges differ in length.
    #[serde(default)]
    pub fit: Option<FitMode>,
    #[serde(default)]
    pub video_track_id: Option<String>,
    #[serde(default)]
    pub audio_track_id: Option<String>,
    /// Id of the new visual item; required with `video_track_id`.
    #[serde(default)]
    pub video_item_id: Option<String>,
    /// Id of the new audio item; required with `audio_track_id`.
    #[serde(default)]
    pub audio_item_id: Option<String>,
    /// Missing target tracks created atomically with the edit in one undo step.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub new_tracks: Vec<EditNewTrack>,
    /// Tracks an insert also opens a gap on. An overwrite never changes the length of
    /// a track, so it does not read this list.
    #[serde(default)]
    pub sync_locked_track_ids: Vec<String>,
    /// Tracks the edit must not change.
    #[serde(default)]
    pub locked_track_ids: Vec<String>,
    /// Id for the right half of each item the edit cuts, keyed by the cut item's id.
    #[serde(default)]
    pub split_ids: BTreeMap<String, String>,
    /// Link group of the new video and audio pair. The engine keeps links on audio items and
    /// composition clips only, so it sets this on the audio item; the editor keeps the video
    /// item's `linkedGroupId` with its display data. Needs both targets and a group the
    /// timeline does not use yet.
    #[serde(default)]
    pub linked_group_id: Option<String>,
    /// Link group for the right halves of each linked group the edit cuts, keyed by the cut
    /// group (see [`SplitGroups`]).
    #[serde(default)]
    pub split_group_ids: SplitGroups,
}

/// The `split_group_ids` of a command that can cut linked items. Right halves cut from one
/// link group leave the group, which keeps the left halves:
/// - with the map, the halves of a group take its entry, and the halves of a group it leaves
///   out are unlinked;
/// - without it, the halves of a group take `<group>-r` (`-r2`, … when taken) when two or more
///   of them share it, and a lone half is unlinked.
///
/// A new group must not be one the timeline or another entry already uses.
pub type SplitGroups = Option<BTreeMap<String, String>>;

/// The edge of a clip a ripple trim moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TrimEdge {
    Start,
    End,
}

/// One edit point for a roll trim: `left_item_id` ends where `right_item_id` starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RollPair {
    #[serde(alias = "left_item_id")]
    pub left_item_id: String,
    #[serde(alias = "right_item_id")]
    pub right_item_id: String,
}

/// One cut in a [`Command::SplitItems`] batch: splits `item_id` at timeline `frame`,
/// optionally naming the right half `new_item_id`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitCut {
    #[serde(alias = "item_id")]
    pub item_id: String,
    pub frame: i64,
    #[serde(default, alias = "new_item_id")]
    pub new_item_id: Option<String>,
}

/// A caption text item clipped to the bounds of `clip_id` when [`Command::EdgeTrim`] shrinks it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachedCaption {
    #[serde(alias = "caption_id")]
    pub caption_id: String,
    #[serde(alias = "clip_id")]
    pub clip_id: String,
}

fn invalid(reason: impl Into<String>) -> SessionError {
    SessionError::Invalid {
        reason: reason.into(),
    }
}

fn not_found(what: impl Into<String>) -> SessionError {
    SessionError::NotFound { what: what.into() }
}

#[derive(Clone, Copy, Debug)]
struct Ctx<'c> {
    rate: Rate,
    fps: f64,
    /// The frame rate and length in frames of every composition of the project, by id.
    compositions: &'c HashMap<String, (f64, i64)>,
}

impl Ctx<'_> {
    /// The rate a composition clip or a composition's sound counts its source frames in, as the
    /// renderer and the mixer read it: its own `sourceFps`, else the composition's rate.
    fn inner_fps(&self, source_fps: Option<f64>, composition: &str) -> f64 {
        source_fps
            .or_else(|| self.compositions.get(composition).map(|c| c.0))
            .unwrap_or(self.fps)
    }
}

fn rate_of(fps: f64, what: &str) -> Result<Rate, SessionError> {
    if fps.is_finite() && fps > 0.0 {
        let rate = to_rate(fps).normalized();
        if rate.num > 0 && rate.den > 0 {
            return Ok(rate);
        }
    }
    Err(invalid(format!(
        "{what} must be a positive frame rate, got {fps}"
    )))
}

fn frac(n: i64) -> Fraction {
    Fraction::integer(n)
}

/// `a / b` for a non-zero `b`.
fn frac_div(a: &Fraction, b: &Fraction) -> Fraction {
    Fraction::new(&a.num * &b.den, &a.den * &b.num)
}

fn floor_i64(value: &Fraction) -> Result<i64, SessionError> {
    value
        .floor()
        .to_i64()
        .ok_or_else(|| invalid("frame value overflows i64"))
}

fn ceil_i64(value: &Fraction) -> Result<i64, SessionError> {
    value
        .ceil()
        .to_i64()
        .ok_or_else(|| invalid("frame value overflows i64"))
}

fn known_length(duration: Option<f64>) -> Option<i64> {
    duration
        .filter(|d| d.is_finite() && *d >= 1.0)
        .map(|d| d.floor() as i64)
}

fn check_delta(delta: i64, what: &str) -> Result<(), SessionError> {
    if delta == 0 {
        return Err(invalid(format!("{what}: delta must not be 0")));
    }
    if delta.unsigned_abs() > FRAME_LIMIT.unsigned_abs() {
        return Err(invalid(format!(
            "{what}: delta {delta} is outside -{FRAME_LIMIT}..={FRAME_LIMIT}"
        )));
    }
    Ok(())
}

fn check_media(media: &BTreeMap<String, f64>) -> Result<(), SessionError> {
    for (id, frames) in media {
        if !(frames.is_finite() && *frames >= 1.0) {
            return Err(invalid(format!(
                "media_durations[`{id}`] must be at least one source frame, got {frames}"
            )));
        }
    }
    Ok(())
}

/// Clamps `requested` into `lo..=hi`, never past 0, and refuses a result of 0.
fn clamp_delta(requested: i64, lo: i64, hi: i64, what: &str) -> Result<i64, SessionError> {
    let applied = requested.clamp(lo.min(0), hi.max(0));
    if applied == 0 {
        return Err(invalid(format!(
            "{what}: delta {requested} has no room (media or neighbour limits clamp it to 0)"
        )));
    }
    Ok(applied)
}

// ---------------------------------------------------------------------------
// Edit points
// ---------------------------------------------------------------------------

/// The four marks of a three- or four-point edit. Outs are exclusive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct EditPoints {
    pub source_in: Option<i64>,
    pub source_out: Option<i64>,
    pub record_in: Option<i64>,
    pub record_out: Option<i64>,
}

/// What the resolver needs to know about the media.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EditMedia {
    /// Source frames per timeline frame at speed 1 (`source fps / timeline fps`).
    pub ratio: Fraction,
    /// Media length in source frames, when known.
    pub length: Option<i64>,
    /// `false` for stills, which have no source time.
    pub timed: bool,
}

/// A resolved edit: the clip starts at source position `source_start` and covers
/// `record_in..record_in + frames` on the timeline at `speed`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ResolvedEdit {
    pub source_start: Fraction,
    pub record_in: i64,
    pub frames: i64,
    pub speed: f64,
}

/// Resolves three or four edit points into one clip placement.
///
/// - `source_in`, `source_out`, `record_in`: the source range lands at `record_in`.
/// - `source_in`, `source_out`, `record_out`: backtimed, so the range ends at `record_out`.
/// - `source_in`, `record_in`, `record_out`: the record range sets the length from `source_in`.
/// - `source_out`, `record_in`, `record_out`: backtimed, so the source range ends at `source_out`.
/// - All four: equal lengths need no `fit`. Unequal ones need `fit`, except for stills,
///   where the record range always wins.
///
/// A source range of `n` frames lasts `n` timeline frames when the rates match, and
/// otherwise `max(1, round(n * timeline fps / source fps))`, rounding halves up.
pub(crate) fn resolve_edit_points(
    points: &EditPoints,
    fit: Option<FitMode>,
    media: &EditMedia,
) -> Result<ResolvedEdit, SessionError> {
    let named = [
        ("source_in", points.source_in),
        ("source_out", points.source_out),
        ("record_in", points.record_in),
        ("record_out", points.record_out),
    ];
    for (name, value) in named {
        if let Some(v) = value
            && !(0..=FRAME_LIMIT).contains(&v)
        {
            return Err(invalid(format!(
                "`{name}` {v} is outside 0..={FRAME_LIMIT}"
            )));
        }
    }
    let given = named.iter().filter(|(_, v)| v.is_some()).count();
    if given < 3 {
        return Err(invalid(format!(
            "an edit needs three or four of source_in, source_out, record_in and record_out; got {given}"
        )));
    }
    if let (Some(i), Some(o)) = (points.source_in, points.source_out)
        && o <= i
    {
        return Err(invalid(format!(
            "source_out {o} must be after source_in {i}"
        )));
    }
    if let (Some(i), Some(o)) = (points.record_in, points.record_out)
        && o <= i
    {
        return Err(invalid(format!(
            "record_out {o} must be after record_in {i}"
        )));
    }
    if let Some(len) = media.length.filter(|_| media.timed) {
        if let Some(i) = points.source_in.filter(|i| *i >= len) {
            return Err(invalid(format!(
                "source_in {i} is past the media's {len} frames"
            )));
        }
        if let Some(o) = points.source_out.filter(|o| *o > len) {
            return Err(invalid(format!(
                "source_out {o} is past the media's {len} frames"
            )));
        }
    }
    let unit = frac(1);
    let ratio = if media.timed { &media.ratio } else { &unit };
    let timeline_frames = |source_frames: i64| -> Result<i64, SessionError> {
        if *ratio == unit {
            return Ok(source_frames);
        }
        let exact = frac_div(&frac(source_frames), ratio);
        Ok(floor_i64(&exact.add(&Fraction::new(1, 2)))?.max(1))
    };
    let (start, record_in, frames, speed) = match (
        points.source_in,
        points.source_out,
        points.record_in,
        points.record_out,
    ) {
        (Some(si), Some(so), Some(ri), Some(ro)) => {
            let natural = timeline_frames(so - si)?;
            let record = ro - ri;
            if natural == record || !media.timed {
                (frac(si), ri, record, 1.0)
            } else {
                match fit {
                    None => {
                        return Err(invalid(format!(
                            "the source range lasts {natural} timeline frames but the record range lasts {record}; pass `fit` (`trim` or `fitToFill`)"
                        )));
                    }
                    Some(FitMode::Trim) => (frac(si), ri, record, 1.0),
                    Some(FitMode::FitToFill) => {
                        let exact = frac_div(&frac(so - si), &ratio.mul(&frac(record)));
                        let speed = fraction_to_f64(&exact);
                        if !(MIN_SPEED..=MAX_SPEED).contains(&speed) {
                            return Err(invalid(format!(
                                "fit-to-fill needs speed {speed}, outside {MIN_SPEED}..={MAX_SPEED}"
                            )));
                        }
                        (frac(si), ri, record, speed)
                    }
                }
            }
        }
        (Some(si), Some(so), Some(ri), None) => (frac(si), ri, timeline_frames(so - si)?, 1.0),
        (Some(si), Some(so), None, Some(ro)) => {
            let frames = timeline_frames(so - si)?;
            let ri = ro - frames;
            if ri < 0 {
                return Err(invalid(format!(
                    "backtimed edit would start at record frame {ri}"
                )));
            }
            (frac(si), ri, frames, 1.0)
        }
        (Some(si), None, Some(ri), Some(ro)) => (frac(si), ri, ro - ri, 1.0),
        (None, Some(so), Some(ri), Some(ro)) => {
            let frames = ro - ri;
            let start = frac(so).sub(&ratio.mul(&frac(frames)));
            if start.num.is_negative() && media.timed {
                return Err(invalid(format!(
                    "backtimed edit would start before source frame 0 ({} frames before source_out {so})",
                    fraction_to_f64(&ratio.mul(&frac(frames)))
                )));
            }
            let start = if start.num.is_negative() {
                frac(0)
            } else {
                start
            };
            (start, ri, frames, 1.0)
        }
        _ => {
            return Err(invalid(
                "an edit needs three or four of source_in, source_out, record_in and record_out",
            ));
        }
    };
    if frames > FRAME_LIMIT || record_in > FRAME_LIMIT - frames {
        return Err(invalid(format!(
            "edit of {frames} frames at {record_in} passes frame {FRAME_LIMIT}"
        )));
    }
    if media.timed
        && let Some(len) = media.length
    {
        let step = exact_speed(speed).mul(ratio);
        let last = start.add(&step.mul(&frac(frames - 1)));
        if last >= frac(len) {
            return Err(invalid(format!(
                "the edit needs source frame {} but the media has {len} frames",
                floor_i64(&last)?
            )));
        }
    }
    Ok(ResolvedEdit {
        source_start: start,
        record_in,
        frames,
        speed,
    })
}

// ---------------------------------------------------------------------------
// Items
// ---------------------------------------------------------------------------

/// Any timeline item, owned.
#[derive(Clone, Debug, PartialEq)]
enum AnyItem {
    Layer(Box<Layer>),
    Mask(MaskLayer),
    Controller(Controller),
    Adjustment(AdjustmentLayer),
    Audio(AudioItem),
}

/// Access shared by the five item vectors of a [`Timeline`].
trait Kind: Clone + PartialEq + Sized {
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
struct VideoWindow<'c> {
    anchor: Fraction,
    speed: Fraction,
    ratio: Fraction,
    curve: Option<&'c SpeedCurve>,
    rate: Rate,
    reversed: bool,
}

impl VideoWindow<'_> {
    /// Source frames from the window start to clip frame `k`; `k` is negative only for a clip
    /// without a curve.
    fn advance(&self, k: i64) -> Fraction {
        match self.curve {
            Some(curve) if k >= 0 => curve.exact_area_at(k).mul(&self.ratio),
            _ => self.speed.mul(&frac(k)).mul(&self.ratio),
        }
    }

    fn position(&self, k: i64) -> Fraction {
        self.anchor.add(&self.advance(k))
    }

    /// Source frames per timeline frame at clip frame `k`.
    fn step_at(&self, k: i64) -> Fraction {
        match self.curve {
            Some(curve) => curve.exact_speed_at(k).mul(&self.ratio),
            None => self.speed.mul(&self.ratio),
        }
    }

    /// The forward window start after moving the clip's start by `advance` frames: into the curve,
    /// or back at the speed of its first frame, as the UI extends a start.
    fn start_after(&self, advance: i64) -> Fraction {
        if advance < 0 {
            self.anchor.sub(&self.step_at(0).mul(&frac(-advance)))
        } else {
            self.position(advance)
        }
    }
}

fn video_window<'c>(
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
pub(super) fn source_remainder(rest: &Fraction) -> Result<Option<Remainder>, SessionError> {
    let fitting = nearest_fraction_of(rest, MAX_SAFE_INTEGER);
    if fitting.num.is_zero() || fitting.num == fitting.den {
        return Ok(None);
    }
    match (fitting.num.to_i64(), fitting.den.to_i64()) {
        (Some(num), Some(den)) => Ok(Some(Remainder { num, den })),
        _ => Err(invalid("source frame offset overflows i64")),
    }
}

fn write_video_start(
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
fn set_video_frames(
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
fn retimed_curve(curve: &SpeedCurve, old: i64, advance: i64, frames: i64) -> Option<SpeedCurve> {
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
fn set_video_curve(clip: &mut VideoClip, audio: &mut EmbeddedAudio, curve: SpeedCurve) {
    let speed = curve.clip_speed();
    clip.timing.speed = Some(speed);
    clip.timing.speed_curve = curve.constant_speed().is_none().then_some(curve);
    audio.speed = speed;
}

/// `sourceEnd` of a clip with a speed curve after its end or source moved, as the UI sets it:
/// the source frame its end reaches, at least one past its start and at most the media length.
fn set_curve_source_end(clip: &mut VideoClip, project: Rate) -> Result<(), SessionError> {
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

fn write_video_reversed(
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

pub(super) fn retime_video(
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
fn composition_frames(l: &Layer, frames: i64, ctx: Ctx<'_>) -> Result<i64, SessionError> {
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
fn composition_window(l: &Layer, ctx: Ctx<'_>) -> Result<(f64, f64), SessionError> {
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
fn cues_from(cues: &mut Vec<SubtitleCue>, offset: f64) {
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
fn cues_until(cues: &mut Vec<SubtitleCue>, end: f64) {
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
struct AudioWindow {
    start: f64,
    step: f64,
    reversed: bool,
}

/// The rate an audio item counts its source frames in; a composition's sound counts at the
/// composition's rate, as the mixer plays it.
fn audio_source_fps(a: &AudioItem, ctx: Ctx<'_>) -> f64 {
    match &a.composition_id {
        Some(composition) => ctx.inner_fps(a.source_fps, composition),
        None => a.source_fps.unwrap_or(ctx.fps),
    }
}

fn audio_window(a: &AudioItem, ctx: Ctx<'_>) -> Result<AudioWindow, SessionError> {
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
    fn id(&self) -> &str {
        each_item!(self, &Layer, |i| Kind::id(i))
    }

    fn set_id(&mut self, id: String) {
        each_item!(self, &mut Layer, |i| Kind::set_id(i, id))
    }

    fn track(&self) -> &str {
        each_item!(self, &Layer, |i| Kind::track(i))
    }

    fn start(&self) -> i64 {
        each_item!(self, &Layer, |i| Kind::start(i))
    }

    fn frames(&self) -> i64 {
        each_item!(self, &Layer, |i| Kind::frames(i))
    }

    fn end(&self) -> i64 {
        self.start() + self.frames()
    }

    fn set_start(&mut self, from: i64) {
        each_item!(self, &mut Layer, |i| Kind::set_start(i, from))
    }

    /// The link group the engine stores on every layer and audio item.
    fn link(&self) -> Option<&str> {
        match self {
            Self::Audio(a) => a.linked_group_id.as_deref(),
            Self::Layer(l) => l.linked_group_id.as_deref(),
            _ => None,
        }
    }

    fn set_link(&mut self, group: Option<String>) {
        match self {
            Self::Audio(a) => a.linked_group_id = group,
            Self::Layer(l) => l.linked_group_id = group,
            _ => {}
        }
    }

    fn ensure_origin(&mut self) -> Option<String> {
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

    fn set_origin(&mut self, origin: Option<String>) {
        match self {
            Self::Layer(l) => l.origin_id = origin,
            Self::Audio(a) => a.origin_id = origin,
            _ => {}
        }
    }

    fn clear_fade_in(&mut self) {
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

    fn clear_fade_out(&mut self) {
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
    fn retime(&mut self, advance: i64, frames: i64, ctx: Ctx<'_>) -> Result<(), SessionError> {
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
    fn head_room(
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
    fn max_frames(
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
    fn source_rate(&self, ctx: Ctx<'_>) -> Result<Rate, SessionError> {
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
    fn slip_bounds_frac(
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
    fn slip_bounds(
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
    fn slip(&mut self, by: &Fraction, ctx: Ctx<'_>) -> Result<(), SessionError> {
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

// ---------------------------------------------------------------------------
// Draft
// ---------------------------------------------------------------------------

/// Where an item in the draft comes from, which decides how [`commit`] stores it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Origin {
    Existing,
    /// The right half of a split; it goes right after the left half in its vector.
    SplitFrom(String),
    /// A new clip from an insert or overwrite; it goes at the end of its vector.
    Fresh,
}

#[derive(Clone, Debug)]
struct Entry {
    item: AnyItem,
    origin: Origin,
    /// The existing item this one is a piece of: itself, or the item a right half was cut
    /// from. It carries that item's keyframes. `None` for a new clip.
    piece_of: Option<String>,
    /// Frames the item's content moved earlier since planning began; its keyframes, which
    /// count from its start, move back by as many.
    shift: i64,
}

/// Hands out ids for split right halves: the caller's `split_ids` entry, or
/// `{id}-r`, `{id}-r2`, … skipping every id the timeline or this command uses.
struct IdAlloc<'a> {
    requested: &'a BTreeMap<String, String>,
    taken: HashSet<String>,
}

impl<'a> IdAlloc<'a> {
    fn new(tl: &Timeline, requested: &'a BTreeMap<String, String>) -> Self {
        let mut taken = HashSet::new();
        taken.extend(tl.layers.iter().map(|i| i.id.clone()));
        taken.extend(tl.masks.iter().map(|i| i.id.clone()));
        taken.extend(tl.controllers.iter().map(|i| i.id.clone()));
        taken.extend(tl.adjustments.iter().map(|i| i.id.clone()));
        taken.extend(tl.audio.iter().map(|i| i.id.clone()));
        Self { requested, taken }
    }

    fn reserve(&mut self, id: &str) -> Result<(), SessionError> {
        if id.is_empty() {
            return Err(invalid("item ids must not be empty"));
        }
        if !self.taken.insert(id.to_owned()) {
            return Err(invalid(format!("item `{id}` already exists")));
        }
        Ok(())
    }

    fn split_id(&mut self, original: &str) -> Result<String, SessionError> {
        if let Some(id) = self.requested.get(original) {
            self.reserve(id)?;
            return Ok(id.clone());
        }
        Ok(free_name(original, &mut self.taken))
    }
}

/// Owned copies of every item on the tracks a command may touch.
struct Draft<'a> {
    entries: Vec<Entry>,
    tracks: BTreeSet<String>,
    new_tracks: Vec<Track>,
    remove_transitions: HashSet<String>,
    transition_remaps: HashMap<String, String>,
    keyframe_overrides: HashMap<String, Option<ItemKeyframes>>,
    join_merges: Vec<(String, Vec<String>)>,
    ctx: Ctx<'a>,
    ids: IdAlloc<'a>,
}

impl<'a> Draft<'a> {
    fn load(tl: &Timeline, tracks: BTreeSet<String>, ctx: Ctx<'a>, ids: IdAlloc<'a>) -> Self {
        let mut entries = Vec::new();
        let mut take = |item: AnyItem| {
            entries.push(Entry {
                piece_of: Some(item.id().to_owned()),
                item,
                origin: Origin::Existing,
                shift: 0,
            });
        };
        for i in tl.layers.iter().filter(|i| tracks.contains(&i.track_id)) {
            take(i.clone().into_any());
        }
        for i in tl.masks.iter().filter(|i| tracks.contains(&i.track_id)) {
            take(i.clone().into_any());
        }
        for i in tl
            .controllers
            .iter()
            .filter(|i| tracks.contains(&i.track_id))
        {
            take(i.clone().into_any());
        }
        for i in tl
            .adjustments
            .iter()
            .filter(|i| tracks.contains(&i.track_id))
        {
            take(i.clone().into_any());
        }
        for i in tl.audio.iter().filter(|i| tracks.contains(&i.track_id)) {
            take(i.clone().into_any());
        }
        Self {
            entries,
            tracks,
            new_tracks: Vec::new(),
            remove_transitions: HashSet::new(),
            transition_remaps: HashMap::new(),
            keyframe_overrides: HashMap::new(),
            join_merges: Vec::new(),
            ctx,
            ids,
        }
    }

    fn position(&self, id: &str) -> Result<usize, SessionError> {
        self.entries
            .iter()
            .position(|e| e.item.id() == id)
            .ok_or_else(|| not_found(format!("item `{id}`")))
    }

    fn item(&self, id: &str) -> Result<&AnyItem, SessionError> {
        Ok(&self.entries[self.position(id)?].item)
    }

    fn item_mut(&mut self, id: &str) -> Result<&mut AnyItem, SessionError> {
        let index = self.position(id)?;
        Ok(&mut self.entries[index].item)
    }

    /// Retimes the entry at `index` (see [`AnyItem::retime`]) and moves its keyframes with it.
    fn retime(&mut self, index: usize, advance: i64, frames: i64) -> Result<(), SessionError> {
        let entry = &mut self.entries[index];
        entry.item.retime(advance, frames, self.ctx)?;
        entry.shift += advance;
        Ok(())
    }

    fn retime_id(&mut self, id: &str, advance: i64, frames: i64) -> Result<(), SessionError> {
        let index = self.position(id)?;
        self.retime(index, advance, frames)
    }

    /// Splits the entry at `index` at timeline `frame`, naming the right half `explicit_right_id`
    /// when supplied; the right half follows it and carries the keyframes of the item it was cut from.
    fn split_at_with_id(
        &mut self,
        index: usize,
        frame: i64,
        explicit_right_id: Option<&str>,
    ) -> Result<String, SessionError> {
        let origin = self.entries[index].item.ensure_origin();
        let left = &self.entries[index];
        let (from, end) = (left.item.start(), left.item.end());
        let left_id = left.item.id().to_owned();
        let right_id = match explicit_right_id {
            Some(id) => {
                self.ids.reserve(id)?;
                id.to_owned()
            }
            None => self.ids.split_id(&left_id)?,
        };
        let mut right = Entry {
            item: left.item.clone(),
            origin: Origin::SplitFrom(left_id.clone()),
            piece_of: left.piece_of.clone(),
            shift: left.shift,
        };
        right.item.set_id(right_id.clone());
        right.item.set_origin(origin);
        right.item.clear_fade_in();
        right.item.retime(frame - from, end - frame, self.ctx)?;
        right.shift += frame - from;
        right.item.set_start(frame);
        self.entries[index].item.clear_fade_out();
        self.retime(index, 0, frame - from)?;
        self.entries.insert(index + 1, right);
        Ok(right_id)
    }

    /// Splits the entry at `index` at timeline `frame`; the right half follows it and
    /// carries the keyframes of the item it was cut from.
    fn split_at(&mut self, index: usize, frame: i64) -> Result<(), SessionError> {
        self.split_at_with_id(index, frame, None).map(|_| ())
    }

    /// Splits every item on `track` that spans `frame`.
    fn split_track_at(&mut self, track: &str, frame: i64) -> Result<(), SessionError> {
        let mut index = 0;
        while index < self.entries.len() {
            let item = &self.entries[index].item;
            if item.track() == track && item.start() < frame && frame < item.end() {
                self.split_at(index, frame)?;
                index += 2;
            } else {
                index += 1;
            }
        }
        Ok(())
    }

    /// Moves every item on `track` that starts at or after `at` by `by` frames.
    fn shift_track(&mut self, track: &str, at: i64, by: i64) {
        for entry in &mut self.entries {
            let start = entry.item.start();
            if entry.item.track() == track && start >= at {
                entry.item.set_start(start + by);
            }
        }
    }

    /// Opens `frames` of space at `at`: splits what spans it, then pushes the rest later.
    fn open_gap(&mut self, track: &str, at: i64, frames: i64) -> Result<(), SessionError> {
        self.split_track_at(track, at)?;
        self.shift_track(track, at, frames);
        Ok(())
    }

    /// Empties `a..b` on `track`: removes covered items, trims overlapping ones,
    /// and splits an item that spans the whole range.
    fn clear_range(&mut self, track: &str, a: i64, b: i64) -> Result<(), SessionError> {
        let mut index = 0;
        while index < self.entries.len() {
            let item = &self.entries[index].item;
            if item.track() != track || item.end() <= a || item.start() >= b {
                index += 1;
                continue;
            }
            let (from, end) = (item.start(), item.end());
            if from >= a && end <= b {
                self.entries.remove(index);
                continue;
            }
            if from < a && end > b {
                self.split_at(index, b)?;
                self.retime(index, 0, a - from)?;
                index += 2;
                continue;
            }
            if from < a {
                self.retime(index, 0, a - from)?;
            } else {
                self.retime(index, b - from, end - b)?;
                self.entries[index].item.set_start(b);
            }
            index += 1;
        }
        Ok(())
    }

    /// Removes `a..b` on `track` and pulls everything after it back by `b - a`.
    fn close_range(&mut self, track: &str, a: i64, b: i64) -> Result<(), SessionError> {
        self.clear_range(track, a, b)?;
        self.shift_track(track, b, a - b);
        Ok(())
    }

    fn push_fresh(&mut self, item: AnyItem) {
        self.entries.push(Entry {
            item,
            origin: Origin::Fresh,
            piece_of: None,
            shift: 0,
        });
    }

    /// Moves the right halves of each cut link group out of the group, as [`SplitGroups`] says.
    /// The halves still carry the group of the item they were cut from.
    fn relink_split_halves(
        &mut self,
        tl: &Timeline,
        requested: Option<&BTreeMap<String, String>>,
    ) -> Result<(), SessionError> {
        let mut taken = timeline_groups(tl);
        for entry in &self.entries {
            if entry.origin == Origin::Fresh
                && let Some(group) = entry.item.link()
            {
                taken.insert(group.to_owned());
            }
        }
        if let Some(map) = requested {
            for (old, new) in map {
                if new.is_empty() {
                    return Err(invalid("split_group_ids values must not be empty"));
                }
                if !taken.insert(new.clone()) {
                    return Err(invalid(format!(
                        "split_group_ids gives `{old}` the group `{new}`, which is already in use"
                    )));
                }
            }
        }
        let mut halves: BTreeMap<(String, i64), Vec<usize>> = BTreeMap::new();
        let mut cuts_per_group: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
        for (index, entry) in self.entries.iter().enumerate() {
            if let (Origin::SplitFrom(_), Some(group)) = (&entry.origin, entry.item.link()) {
                let start = entry.item.start();
                halves
                    .entry((group.to_owned(), start))
                    .or_default()
                    .push(index);
                cuts_per_group
                    .entry(group.to_owned())
                    .or_default()
                    .insert(start);
            }
        }
        for ((group, start), indices) in halves {
            let single_cut = cuts_per_group
                .get(&group)
                .is_some_and(|frames| frames.len() == 1);
            let next = match requested {
                Some(map) => {
                    let keyed = format!("{group}@{start}");
                    map.get(&keyed)
                        .or_else(|| single_cut.then(|| map.get(&group)).flatten())
                        .cloned()
                }
                None if indices.len() > 1 => Some(free_name(&group, &mut taken)),
                None => None,
            };
            for index in indices {
                self.entries[index].item.set_link(next.clone());
            }
        }
        Ok(())
    }
}

/// Every link group present on `tl`: across audio items and layers.
fn timeline_groups(tl: &Timeline) -> HashSet<String> {
    let audio = tl.audio.iter().filter_map(|a| a.linked_group_id.clone());
    let layers = tl.layers.iter().filter_map(|l| l.linked_group_id.clone());
    audio.chain(layers).collect()
}

fn effective_locked_tracks(tl: &Timeline, explicit: &[String]) -> Vec<String> {
    let mut locked: Vec<String> = tl
        .tracks
        .iter()
        .filter(|t| t.locked)
        .map(|t| t.id.clone())
        .collect();
    for id in explicit {
        if !locked.contains(id) {
            locked.push(id.clone());
        }
    }
    locked
}

fn effective_sync_locked_tracks(
    tl: &Timeline,
    explicit: &[String],
    locked: &[String],
    excluded: &[String],
) -> Vec<String> {
    if !explicit.is_empty() {
        return explicit.to_vec();
    }
    tl.tracks
        .iter()
        .filter(|t| {
            t.sync_locked && !t.locked && !locked.contains(&t.id) && !excluded.contains(&t.id)
        })
        .map(|t| t.id.clone())
        .collect()
}

fn item_meta<'a>(tl: &'a Timeline, id: &str) -> Option<(Option<&'a str>, &'a str, i64, i64)> {
    if let Some(l) = tl.layers.iter().find(|l| l.id == id) {
        return Some((
            l.linked_group_id.as_deref(),
            l.track_id.as_str(),
            l.from,
            l.from + l.duration_in_frames,
        ));
    }
    if let Some(m) = tl.masks.iter().find(|m| m.id == id) {
        return Some((
            None,
            m.track_id.as_str(),
            m.from,
            m.from + m.duration_in_frames,
        ));
    }
    if let Some(c) = tl.controllers.iter().find(|c| c.id == id) {
        return Some((
            None,
            c.track_id.as_str(),
            c.from,
            c.from + c.duration_in_frames,
        ));
    }
    if let Some(a) = tl.adjustments.iter().find(|a| a.id == id) {
        return Some((
            None,
            a.track_id.as_str(),
            a.from,
            a.from + a.duration_in_frames,
        ));
    }
    if let Some(a) = tl.audio.iter().find(|a| a.id == id) {
        return Some((
            a.linked_group_id.as_deref(),
            a.track_id.as_str(),
            a.from,
            a.from + a.duration_in_frames,
        ));
    }
    None
}

fn effective_linked_items(
    tl: &Timeline,
    item_id: &str,
    explicit: &[String],
    locked: &[String],
    distinct_tracks: bool,
) -> Vec<String> {
    if !explicit.is_empty() {
        return explicit.to_vec();
    }
    let Some((Some(group), anchor_track, _, _)) = item_meta(tl, item_id) else {
        return Vec::new();
    };
    let mut used_tracks: HashSet<&str> = HashSet::new();
    used_tracks.insert(anchor_track);
    let mut out = Vec::new();
    let candidates = tl
        .layers
        .iter()
        .map(|l| {
            (
                l.id.as_str(),
                l.track_id.as_str(),
                l.linked_group_id.as_deref(),
            )
        })
        .chain(tl.audio.iter().map(|a| {
            (
                a.id.as_str(),
                a.track_id.as_str(),
                a.linked_group_id.as_deref(),
            )
        }));
    for (id, track, link) in candidates {
        if id == item_id || link != Some(group) {
            continue;
        }
        if locked.iter().any(|l| l == track) {
            continue;
        }
        if distinct_tracks && !used_tracks.insert(track) {
            continue;
        }
        out.push(id.to_owned());
    }
    out
}

fn effective_roll_pairs(
    tl: &Timeline,
    left_id: &str,
    right_id: &str,
    explicit: &[RollPair],
    locked: &[String],
) -> Vec<(String, String)> {
    let mut pairs = vec![(left_id.to_owned(), right_id.to_owned())];
    if !explicit.is_empty() {
        for pair in explicit {
            let next = (pair.left_item_id.clone(), pair.right_item_id.clone());
            if !pairs.contains(&next) {
                pairs.push(next);
            }
        }
        return pairs;
    }
    let (Some((Some(lg), l_track, _, l_end)), Some((Some(rg), r_track, r_start, _))) =
        (item_meta(tl, left_id), item_meta(tl, right_id))
    else {
        return pairs;
    };
    if l_track != r_track || l_end != r_start {
        return pairs;
    }
    let mut used_tracks: HashSet<&str> = HashSet::new();
    used_tracks.insert(l_track);
    let all: Vec<(&str, &str, Option<&str>, i64, i64)> = tl
        .layers
        .iter()
        .map(|l| {
            (
                l.id.as_str(),
                l.track_id.as_str(),
                l.linked_group_id.as_deref(),
                l.from,
                l.from + l.duration_in_frames,
            )
        })
        .chain(tl.audio.iter().map(|a| {
            (
                a.id.as_str(),
                a.track_id.as_str(),
                a.linked_group_id.as_deref(),
                a.from,
                a.from + a.duration_in_frames,
            )
        }))
        .collect();
    for &(lid, track, link, _, end) in &all {
        if lid == left_id || link != Some(lg) || end != l_end {
            continue;
        }
        if locked.iter().any(|l| l == track) || used_tracks.contains(track) {
            continue;
        }
        if let Some(&(rid, ..)) = all.iter().find(|&&(rid, rtr, rlink, rstart, _)| {
            rid != right_id && rtr == track && rlink == Some(rg) && rstart == l_end
        }) {
            used_tracks.insert(track);
            pairs.push((lid.to_owned(), rid.to_owned()));
        }
    }
    pairs
}

fn effective_origin_ids(
    tl: &Timeline,
    explicit: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = tl
        .layers
        .iter()
        .filter_map(|l| l.origin_id.as_ref().map(|o| (l.id.clone(), o.clone())))
        .chain(
            tl.audio
                .iter()
                .filter_map(|a| a.origin_id.as_ref().map(|o| (a.id.clone(), o.clone()))),
        )
        .collect();
    for (id, origin) in explicit {
        out.insert(id.clone(), origin.clone());
    }
    out
}

/// `{base}-r`, then `{base}-r2`, `{base}-r3`, …: the first name not in `taken`, which it joins.
fn free_name(base: &str, taken: &mut HashSet<String>) -> String {
    let mut n: u64 = 1;
    loop {
        let candidate = if n == 1 {
            format!("{base}-r")
        } else {
            format!("{base}-r{n}")
        };
        if taken.insert(candidate.clone()) {
            return candidate;
        }
        n = n.saturating_add(1);
    }
}

fn require_track(tl: &Timeline, track: &str) -> Result<(), SessionError> {
    if tl.tracks.iter().any(|t| t.id == track) {
        Ok(())
    } else {
        Err(not_found(format!("track `{track}`")))
    }
}

fn require_track_or_pending(
    tl: &Timeline,
    pending: &HashSet<&str>,
    track: &str,
) -> Result<(), SessionError> {
    if pending.contains(track) {
        Ok(())
    } else {
        require_track(tl, track)
    }
}

fn item_track(tl: &Timeline, id: &str) -> Result<String, SessionError> {
    let track = tl
        .layers
        .iter()
        .find(|i| i.id == id)
        .map(|i| &i.track_id)
        .or_else(|| tl.masks.iter().find(|i| i.id == id).map(|i| &i.track_id))
        .or_else(|| {
            tl.controllers
                .iter()
                .find(|i| i.id == id)
                .map(|i| &i.track_id)
        })
        .or_else(|| {
            tl.adjustments
                .iter()
                .find(|i| i.id == id)
                .map(|i| &i.track_id)
        })
        .or_else(|| tl.audio.iter().find(|i| i.id == id).map(|i| &i.track_id));
    track
        .cloned()
        .ok_or_else(|| not_found(format!("item `{id}`")))
}

/// The anchor followed by its linked partners, without duplicates.
fn member_ids(anchor: &str, linked: &[String]) -> Vec<String> {
    let mut ids = vec![anchor.to_owned()];
    for id in linked {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    ids
}

/// The track of each member, refusing locked tracks and, when `distinct`, shared ones.
fn member_tracks(
    tl: &Timeline,
    members: &[String],
    locked: &[String],
    distinct: bool,
) -> Result<Vec<String>, SessionError> {
    let mut tracks: Vec<String> = Vec::with_capacity(members.len());
    for id in members {
        let track = item_track(tl, id)?;
        if locked.contains(&track) {
            return Err(invalid(format!(
                "item `{id}` sits on locked track `{track}`"
            )));
        }
        if distinct && tracks.contains(&track) {
            return Err(invalid(format!(
                "linked items must sit on different tracks; `{id}` shares track `{track}`"
            )));
        }
        tracks.push(track);
    }
    Ok(tracks)
}

// ---------------------------------------------------------------------------
// Insert and overwrite
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditMode {
    Insert,
    Overwrite,
}

fn target<'a>(
    pair: (Option<&'a str>, Option<&'a str>),
    side: &str,
) -> Result<Option<(&'a str, &'a str)>, SessionError> {
    match pair {
        (Some(track), Some(item)) => Ok(Some((track, item))),
        (Some(_), None) => Err(invalid(format!("{side}_track_id needs {side}_item_id"))),
        (None, Some(_)) => Err(invalid(format!("{side}_item_id needs {side}_track_id"))),
        (None, None) => Ok(None),
    }
}

fn plan_edit<'a>(
    tl: &Timeline,
    mode: EditMode,
    args: &'a EditArgs,
    ctx: Ctx<'a>,
) -> Result<Draft<'a>, SessionError> {
    let src = &args.source;
    let mut ids = IdAlloc::new(tl, &args.split_ids);
    if src.media_id.is_empty() {
        return Err(invalid("source.mediaId must not be empty"));
    }
    let timed = src.kind != EditSourceKind::Image;
    let source_rate = match src.source_fps {
        Some(fps) => {
            let rate = rate_of(fps, "source.sourceFps")?;
            if timed { rate } else { ctx.rate }
        }
        None => ctx.rate,
    };
    let length = match src.source_duration {
        None => None,
        Some(d) if d.is_finite() && d >= 1.0 => timed.then_some(d.floor() as i64),
        Some(d) => {
            return Err(invalid(format!(
                "source.sourceDuration must be at least one frame, got {d}"
            )));
        }
    };
    if let Some((w, h)) = src.source_size
        && !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0)
    {
        return Err(invalid("source.sourceSize must be two positive numbers"));
    }
    if src.kind == EditSourceKind::Lottie {
        if length.is_none() {
            return Err(invalid("a Lottie source needs source.sourceDuration"));
        }
        // The size the project reader draws a Lottie at.
        let (w, h) = lottie_size(src);
        if w.fract() != 0.0 || h.fract() != 0.0 || w > 16384.0 || h > 16384.0 {
            return Err(invalid(format!(
                "a Lottie source must be at most 16384 whole pixels a side, got {w}x{h}"
            )));
        }
    }
    let points = EditPoints {
        source_in: src.source_in,
        source_out: src.source_out,
        record_in: args.record_in,
        record_out: args.record_out,
    };
    let resolved = resolve_edit_points(
        &points,
        args.fit,
        &EditMedia {
            ratio: rate_ratio(source_rate, ctx.rate),
            length,
            timed,
        },
    )?;
    let video = target(
        (
            args.video_track_id.as_deref(),
            args.video_item_id.as_deref(),
        ),
        "video",
    )?;
    let audio = target(
        (
            args.audio_track_id.as_deref(),
            args.audio_item_id.as_deref(),
        ),
        "audio",
    )?;
    if video.is_some() && src.kind == EditSourceKind::Audio {
        return Err(invalid("an audio source cannot fill a video track"));
    }
    let carries_audio = match src.kind {
        EditSourceKind::Audio => true,
        EditSourceKind::Video => src.has_audio,
        EditSourceKind::Image | EditSourceKind::Lottie => false,
    };
    if audio.is_some() && !carries_audio {
        return Err(invalid(format!(
            "source `{}` has no audio for audio_track_id",
            src.media_id
        )));
    }
    if let (Some((vt, vi)), Some((at, ai))) = (video, audio) {
        if vt == at {
            return Err(invalid(
                "the video and audio targets must be different tracks",
            ));
        }
        if vi == ai {
            return Err(invalid("video_item_id and audio_item_id must differ"));
        }
    }
    let mut pending_track_ids: HashSet<&str> = HashSet::with_capacity(args.new_tracks.len());
    let mut planned_tracks: Vec<Track> = Vec::with_capacity(args.new_tracks.len());
    for spec in &args.new_tracks {
        if spec.id.is_empty() {
            return Err(invalid("new_tracks ids must not be empty"));
        }
        if !spec.order.is_finite() || !spec.volume.is_finite() {
            return Err(invalid("track order and volume must be finite"));
        }
        if tl.tracks.iter().any(|t| t.id == spec.id) || !pending_track_ids.insert(spec.id.as_str())
        {
            return Err(invalid(format!("track `{}` already exists", spec.id)));
        }
        planned_tracks.push(Track {
            id: spec.id.clone(),
            order: spec.order,
            visible: spec.visible,
            solo: spec.solo,
            muted: spec.muted,
            volume: spec.volume,
            locked: false,
            sync_locked: true,
            routing: Default::default(),
            audio_eq: None,
        });
    }
    let locked = effective_locked_tracks(tl, &args.locked_track_ids);
    let mut targets: Vec<String> = Vec::new();
    for &(track, item) in video.iter().chain(audio.iter()) {
        require_track_or_pending(tl, &pending_track_ids, track)?;
        if locked.iter().any(|l| l == track) {
            return Err(invalid(format!("target track `{track}` is locked")));
        }
        ids.reserve(item)?;
        targets.push(track.to_owned());
    }
    if targets.is_empty() {
        return Err(invalid(
            "an edit needs video_track_id with video_item_id, audio_track_id with audio_item_id, or both",
        ));
    }
    if let Some(group) = &args.linked_group_id {
        if video.is_none() || audio.is_none() {
            return Err(invalid(
                "linked_group_id needs both a video and an audio target",
            ));
        }
        if group.is_empty() || timeline_groups(tl).contains(group) {
            return Err(invalid(format!(
                "linked_group_id `{group}` must be a new, non-empty group"
            )));
        }
    }
    let mut affected: BTreeSet<String> = targets.iter().cloned().collect();
    if mode == EditMode::Insert {
        let sync_tracks =
            effective_sync_locked_tracks(tl, &args.sync_locked_track_ids, &locked, &targets);
        for track in &sync_tracks {
            require_track_or_pending(tl, &pending_track_ids, track)?;
            if !locked.contains(track) {
                affected.insert(track.clone());
            }
        }
    }
    let mut draft = Draft::load(tl, affected.clone(), ctx, ids);
    draft.new_tracks = planned_tracks;
    let (record_in, frames) = (resolved.record_in, resolved.frames);
    match mode {
        EditMode::Insert => {
            for track in &affected {
                draft.open_gap(track, record_in, frames)?;
            }
        }
        EditMode::Overwrite => {
            for track in &targets {
                draft.clear_range(track, record_in, record_in + frames)?;
            }
        }
    }
    if let Some((track, id)) = video {
        let muted = audio.is_some() || !src.has_audio;
        let mut item = fresh_visual(id, track, src, &resolved, muted, ctx)?;
        item.set_link(args.linked_group_id.clone());
        draft.push_fresh(item);
    }
    if let Some((track, id)) = audio {
        let mut item = fresh_audio(id, track, src, &resolved);
        item.set_link(args.linked_group_id.clone());
        draft.push_fresh(item);
    }
    draft.relink_split_halves(tl, args.split_group_ids.as_ref())?;
    Ok(draft)
}

/// The pixel size the project reader gives a Lottie layer: the source's, else 512 a side.
fn lottie_size(src: &EditSource) -> (f64, f64) {
    let (w, h) = src.source_size.unwrap_or((0.0, 0.0));
    let side = |v: f64| if v > 0.0 { v } else { 512.0 };
    (side(w), side(h))
}

fn fresh_visual(
    id: &str,
    track: &str,
    src: &EditSource,
    resolved: &ResolvedEdit,
    muted: bool,
    ctx: Ctx<'_>,
) -> Result<AnyItem, SessionError> {
    let from = resolved.record_in;
    let frames = resolved.frames;
    let mut source_size = src.source_size;
    let content = match src.kind {
        EditSourceKind::Image => Content::Image {
            media_id: src.media_id.clone(),
            speed: None,
        },
        EditSourceKind::Lottie => {
            source_size = Some(lottie_size(src));
            Content::Lottie {
                media_id: src.media_id.clone(),
                timing: LottieTiming {
                    total_frames: src.source_duration.unwrap_or(1.0).floor().max(1.0),
                    // The rate the marked range counted in, so a fit-to-fill speed matches it.
                    frame_rate: src.source_fps.unwrap_or(ctx.fps),
                    speed: resolved.speed,
                    looped: true,
                    reversed: false,
                    loop_mode: LoopMode::Loop,
                    segment_start: None,
                    segment_end: None,
                },
            }
        }
        EditSourceKind::Video | EditSourceKind::Audio => {
            let mut clip = VideoClip {
                timing: ClipTiming {
                    curve_kind: true,
                    source_start: Some(0.0),
                    source_end: None,
                    source_rate: src.source_fps.map(to_rate),
                    speed: Some(resolved.speed),
                    speed_curve: None,
                    remainder: None,
                    reversed: false,
                    duration_in_frames: Some(frames as f64),
                },
                from,
                span_from: from,
                span_source_start: 0.0,
                duration_in_frames: frames as f64,
                source_fps: src.source_fps,
                source_duration: src.source_duration,
            };
            // The reader derives `speaks` from a UI `src`, which a new clip lacks;
            // the mixer plays embedded audio from `muted` and the media table.
            let mut embedded = EmbeddedAudio {
                muted,
                has_src: false,
                volume: 0.0,
                fade_in: NO_FADE,
                fade_out: NO_FADE,
                speed: resolved.speed,
                is_reversed: false,
                pitch_semitones: 0.0,
                pitch_cents: 0.0,
                source_start_exact: 0.0,
                source_fps: src.source_fps,
                eq: None,
                ducking: None,
                channel_map: None,
            };
            let step = video_window(&clip, ctx.rate, id)?.step_at(0);
            write_video_start(&mut clip, &mut embedded, &resolved.source_start)?;
            set_video_frames(&mut clip, &resolved.source_start, &step, frames)?;
            Content::Video {
                media_id: src.media_id.clone(),
                clip,
                speaks: false,
                embedded_audio: Box::new(embedded),
                input_color: None,
                look: None,
                stabilization: None,
                motion_blur: None,
                shadow_pieces: Vec::new(),
                shadow_ranges: Vec::new(),
            }
        }
    };
    Ok(AnyItem::Layer(Box::new(Layer {
        id: id.to_owned(),
        track_id: track.to_owned(),
        from,
        duration_in_frames: frames,
        content,
        source_size,
        transform: None,
        transform_3d: Transform3D::default(),
        collapse_transformations: false,
        crop: None,
        blend_mode: 0,
        effects: Vec::new(),
        layer_styles: Vec::new(),
        is_guide: false,
        auto_orient: AutoOrientMode::Off,
        time_remap: None,
        parent: None,
        motion_layers: Vec::new(),
        motion_modifiers: Vec::new(),
        pin: None,
        live: None,
        live_effects: None,
        fade_in_seconds: 0.0,
        fade_out_seconds: 0.0,
        track_matte: None,
        control_overrides: BTreeMap::new(),
        linked_group_id: None,
        origin_id: None,
        metadata: None,
    })))
}

fn fresh_audio(id: &str, track: &str, src: &EditSource, resolved: &ResolvedEdit) -> AnyItem {
    let start = fraction_to_f64(&resolved.source_start).max(0.0);
    AnyItem::Audio(AudioItem {
        id: id.to_owned(),
        track_id: track.to_owned(),
        media_id: src.media_id.clone(),
        composition_id: None,
        from: resolved.record_in,
        duration_in_frames: resolved.frames,
        source_start: start.floor() as i64,
        source_start_exact: start,
        source_fps: src.source_fps,
        volume: 0.0,
        fade_in: NO_FADE,
        fade_out: NO_FADE,
        speed: resolved.speed,
        is_reversed: false,
        pitch_semitones: 0.0,
        pitch_cents: 0.0,
        eq: None,
        ducking: None,
        channel_map: None,
        linked_group_id: None,
        origin_id: None,
        metadata: None,
    })
}

fn is_in_transition_overlap(
    tl: &Timeline,
    item_id: &str,
    relative_frame: i64,
    item_duration: i64,
) -> bool {
    let item_from = item_meta(tl, item_id)
        .map(|(_, _, from, _)| from)
        .unwrap_or(0);
    let abs_frame = (item_from + relative_frame) as f64;
    if !tl.windows.is_empty() {
        return tl.windows.iter().any(|w| {
            tl.transitions.get(w.transition).is_some_and(|t| {
                (t.left_clip_id == item_id || t.right_clip_id == item_id)
                    && abs_frame >= w.start_frame
                    && abs_frame < w.end_frame
            })
        });
    }
    tl.transitions.iter().any(|t| {
        if t.left_clip_id != item_id && t.right_clip_id != item_id {
            return false;
        }
        if let (Some((_, _, _, left_end)), Some((_, _, right_from, _))) = (
            item_meta(tl, &t.left_clip_id),
            item_meta(tl, &t.right_clip_id),
        ) && right_from < left_end
        {
            return abs_frame >= right_from as f64 && abs_frame < left_end as f64;
        }
        let safe_dur = (t.duration_in_frames.floor() as i64).max(1);
        let align = t.alignment.unwrap_or(0.5).clamp(0.0, 1.0);
        let left_portion = (safe_dur as f64 * align).floor() as i64;
        let right_portion = safe_dur - left_portion;
        (t.left_clip_id == item_id && relative_frame >= item_duration - left_portion)
            || (t.right_clip_id == item_id && relative_frame < right_portion)
    })
}

struct SplitItemsRequest<'a> {
    cuts: &'a [SplitCut],
    locked: &'a [String],
    split_groups: Option<&'a BTreeMap<String, String>>,
}

fn plan_split_items<'a>(
    tl: &Timeline,
    req: &SplitItemsRequest<'_>,
    ctx: Ctx<'a>,
    ids: IdAlloc<'a>,
) -> Result<Draft<'a>, SessionError> {
    if req.cuts.is_empty() {
        return Err(invalid("splitItems requires at least one cut"));
    }
    let mut tracks: BTreeSet<String> = BTreeSet::new();
    let mut cuts_by_item: BTreeMap<&str, Vec<(i64, Option<&str>)>> = BTreeMap::new();
    for cut in req.cuts {
        if cut.frame < 0 || cut.frame > FRAME_LIMIT {
            return Err(invalid(format!(
                "split frame {} is out of range",
                cut.frame
            )));
        }
        let (_, track, from, end) = item_meta(tl, &cut.item_id)
            .ok_or_else(|| not_found(format!("item `{}`", cut.item_id)))?;
        if req.locked.iter().any(|l| l == track) {
            return Err(invalid(format!("track `{track}` is locked")));
        }
        if cut.frame <= from || cut.frame >= end {
            return Err(invalid(format!(
                "split frame {} is outside item `{}` ({from}, {end})",
                cut.frame, cut.item_id
            )));
        }
        if is_in_transition_overlap(tl, &cut.item_id, cut.frame - from, end - from) {
            return Err(invalid(format!(
                "cannot split item `{}` inside a transition zone",
                cut.item_id
            )));
        }
        tracks.insert(track.to_owned());
        cuts_by_item
            .entry(cut.item_id.as_str())
            .or_default()
            .push((cut.frame, cut.new_item_id.as_deref()));
    }
    for layer in &tl.layers {
        if let Content::Text(ts) = &layer.content
            && let Some(cs) = &ts.caption_source
            && cuts_by_item.contains_key(cs.clip_id.as_str())
            && !req.locked.iter().any(|l| l == &layer.track_id)
        {
            tracks.insert(layer.track_id.clone());
        }
    }
    let mut draft = Draft::load(tl, tracks, ctx, ids);
    let mut left_cut_count_by_group: HashMap<String, usize> = HashMap::new();
    let mut left_cut_ids_by_group: HashMap<String, Vec<String>> = HashMap::new();
    let cut_source_ids: HashSet<String> = cuts_by_item.keys().map(|k| (*k).to_owned()).collect();
    for (item_id, mut cuts) in cuts_by_item {
        cuts.sort_by_key(|a| std::cmp::Reverse(a.0));
        for pair in cuts.windows(2) {
            if pair[0].0 == pair[1].0 {
                return Err(invalid(format!(
                    "duplicate split frame {} on item `{item_id}`",
                    pair[0].0
                )));
            }
        }
        if let Some(group) = draft.item(item_id)?.link().map(str::to_owned) {
            *left_cut_count_by_group.entry(group.clone()).or_insert(0) += 1;
            left_cut_ids_by_group
                .entry(group)
                .or_default()
                .push(item_id.to_owned());
        }
        for (frame, new_item_id) in cuts {
            let index = draft.position(item_id)?;
            draft.split_at_with_id(index, frame, new_item_id)?;
        }
    }
    draft.relink_split_halves(tl, req.split_groups)?;
    // Remap captionSource.clipId for captions whose clip was split onto whichever half spans them.
    let mut pieces_by_orig: HashMap<String, Vec<(i64, i64, String)>> = HashMap::new();
    for entry in &draft.entries {
        let orig = match &entry.origin {
            Origin::Existing if cut_source_ids.contains(entry.item.id()) => {
                Some(entry.item.id().to_owned())
            }
            Origin::SplitFrom(src) if cut_source_ids.contains(src) => Some(src.clone()),
            _ => None,
        };
        if let Some(orig) = orig {
            pieces_by_orig.entry(orig).or_default().push((
                entry.item.start(),
                entry.item.end(),
                entry.item.id().to_owned(),
            ));
        }
    }
    for pieces in pieces_by_orig.values_mut() {
        pieces.sort_by_key(|p| p.0);
    }
    for entry in &mut draft.entries {
        if let AnyItem::Layer(l) = &mut entry.item
            && let Content::Text(ts) = &mut l.content
            && let Some(cs) = &mut ts.caption_source
            && let Some(pieces) = pieces_by_orig.get(&cs.clip_id)
        {
            let cap_start = l.from;
            let target = pieces
                .iter()
                .find(|(s, e, _)| cap_start >= *s && cap_start < *e)
                .or_else(|| {
                    if cap_start >= pieces.last().map_or(0, |p| p.1) {
                        pieces.last()
                    } else {
                        pieces.first()
                    }
                });
            if let Some((_, _, new_clip_id)) = target {
                cs.clip_id.clone_from(new_clip_id);
            }
        }
    }
    // If only one item from a linked group was split (e.g. linked selection off), unlink both
    // that lone left half and its right halves from the untouched partner.
    for (group, count) in left_cut_count_by_group {
        if count == 1
            && let Some(item_ids) = left_cut_ids_by_group.get(&group)
        {
            for id in item_ids {
                draft.item_mut(id)?.set_link(None);
                for entry in &mut draft.entries {
                    if matches!(&entry.origin, Origin::SplitFrom(orig) if orig == id) {
                        entry.item.set_link(None);
                    }
                }
            }
        }
    }
    Ok(draft)
}

struct EdgeTrimRequest<'a> {
    item_id: &'a str,
    edge: TrimEdge,
    delta: i64,
    linked: &'a [String],
    locked: &'a [String],
    break_transitions: &'a [String],
    attached_captions: &'a [AttachedCaption],
    media: &'a BTreeMap<String, f64>,
}

fn plan_edge_trim<'a>(
    tl: &Timeline,
    req: &EdgeTrimRequest<'_>,
    ctx: Ctx<'a>,
    ids: IdAlloc<'a>,
) -> Result<Draft<'a>, SessionError> {
    let members = member_ids(req.item_id, req.linked);
    let member_set: HashSet<&str> = members.iter().map(String::as_str).collect();
    let mut break_set: HashSet<String> = HashSet::with_capacity(req.break_transitions.len());
    for id in req.break_transitions {
        let Some(t) = tl.transitions.iter().find(|t| t.id == *id) else {
            return Err(not_found(format!("transition `{id}`")));
        };
        if !member_set.contains(t.left_clip_id.as_str())
            && !member_set.contains(t.right_clip_id.as_str())
        {
            return Err(invalid(format!(
                "edgeTrim: transition `{id}` is not attached to any trimmed item"
            )));
        }
        break_set.insert(id.clone());
    }
    if break_set.is_empty() {
        check_delta(req.delta, "edgeTrim")?;
    } else if req.delta.unsigned_abs() > FRAME_LIMIT.unsigned_abs() {
        return Err(invalid(format!(
            "edgeTrim: delta {} is outside -{FRAME_LIMIT}..={FRAME_LIMIT}",
            req.delta
        )));
    }
    check_media(req.media)?;
    let member_tracks = member_tracks(tl, &members, req.locked, false)?;
    let mut tracks: BTreeSet<String> = member_tracks.iter().cloned().collect();
    for cap in req.attached_captions {
        if !member_set.contains(cap.clip_id.as_str()) {
            continue;
        }
        if member_set.contains(cap.caption_id.as_str()) {
            return Err(invalid(format!(
                "edgeTrim: caption `{}` cannot also be a trimmed clip",
                cap.caption_id
            )));
        }
        let Some(layer) = tl.layers.iter().find(|l| l.id == cap.caption_id) else {
            // Ignore missing/already-removed caption IDs, but reject non-layer items.
            if item_meta(tl, &cap.caption_id).is_some() {
                return Err(invalid(format!(
                    "edgeTrim: attached caption `{}` is not a caption text layer",
                    cap.caption_id
                )));
            }
            continue;
        };
        let valid_caption = match &layer.content {
            Content::Text(ts) => {
                let is_caption =
                    ts.text_role.as_deref() == Some("caption") || ts.caption_source.is_some();
                let source_matches = ts
                    .caption_source
                    .as_ref()
                    .is_none_or(|src| src.clip_id == cap.clip_id);
                is_caption && source_matches
            }
            _ => false,
        };
        if !valid_caption {
            return Err(invalid(format!(
                "edgeTrim: item `{}` is not a caption attached to clip `{}`",
                cap.caption_id, cap.clip_id
            )));
        }
        if !req.locked.iter().any(|l| l == &layer.track_id) {
            tracks.insert(layer.track_id.clone());
        }
    }
    let mut draft = Draft::load(tl, tracks, ctx, ids);
    let (mut lo, mut hi) = (-FRAME_LIMIT, FRAME_LIMIT);
    for id in &members {
        let item = draft.item(id)?;
        let frames = item.frames();
        let start = item.start();
        let end = item.end();
        let track = item.track();
        match req.edge {
            TrimEdge::Start => {
                hi = hi.min(frames - 1);
                lo = lo.max(-start);
                if let Some(room) = item.head_room(ctx, req.media)? {
                    lo = lo.max(-room.max(0));
                }
                for other in &draft.entries {
                    let o = &other.item;
                    if o.id() == *id || o.track() != track {
                        continue;
                    }
                    if o.end() <= start {
                        lo = lo.max(o.end() - start);
                    }
                }
            }
            TrimEdge::End => {
                lo = lo.max(1 - frames);
                if let Some(max_f) = item.max_frames(ctx, req.media)? {
                    hi = hi.min((max_f - frames).max(0));
                }
                for other in &draft.entries {
                    let o = &other.item;
                    if o.id() == *id || o.track() != track {
                        continue;
                    }
                    if o.start() >= end {
                        hi = hi.min(o.start() - end);
                    }
                }
            }
        }
    }
    let applied = if break_set.is_empty() {
        clamp_delta(req.delta, lo, hi, "edgeTrim")?
    } else {
        req.delta.clamp(lo.min(0), hi.max(0))
    };
    if applied != 0 {
        for id in &members {
            let item = draft.item(id)?;
            let (old_from, old_frames) = (item.start(), item.frames());
            match req.edge {
                TrimEdge::Start => {
                    draft.retime_id(id, applied, old_frames - applied)?;
                    draft.item_mut(id)?.set_start(old_from + applied);
                }
                TrimEdge::End => {
                    draft.retime_id(id, 0, old_frames + applied)?;
                }
            }
        }
        let did_shrink = match req.edge {
            TrimEdge::Start => applied > 0,
            TrimEdge::End => applied < 0,
        };
        if did_shrink && !req.attached_captions.is_empty() {
            let member_set: HashSet<&str> = members.iter().map(String::as_str).collect();
            let mut removed_captions: HashSet<String> = HashSet::new();
            for cap in req.attached_captions {
                if !member_set.contains(cap.clip_id.as_str())
                    || removed_captions.contains(&cap.caption_id)
                {
                    continue;
                }
                let Ok(clip) = draft.item(&cap.clip_id) else {
                    continue;
                };
                let (clip_start, clip_end) = (clip.start(), clip.end());
                let Ok(cap_index) = draft.position(&cap.caption_id) else {
                    continue;
                };
                let (cap_start, cap_end) = (
                    draft.entries[cap_index].item.start(),
                    draft.entries[cap_index].item.end(),
                );
                let next_start = cap_start.max(clip_start);
                let next_end = cap_end.min(clip_end);
                if next_end <= next_start {
                    draft.entries.remove(cap_index);
                    removed_captions.insert(cap.caption_id.clone());
                } else if next_start != cap_start || next_end != cap_end {
                    let advance = next_start - cap_start;
                    let next_frames = next_end - next_start;
                    draft.retime(cap_index, advance, next_frames)?;
                    draft.entries[cap_index].item.set_start(next_start);
                }
            }
        }
    }
    draft.remove_transitions = break_set;
    Ok(draft)
}

// ---------------------------------------------------------------------------
// Trims
// ---------------------------------------------------------------------------

struct RippleRequest<'a> {
    item_id: &'a str,
    edge: TrimEdge,
    delta: i64,
    linked: &'a [String],
    sync_locked: &'a [String],
    locked: &'a [String],
    split_groups: Option<&'a BTreeMap<String, String>>,
    media: &'a BTreeMap<String, f64>,
}

fn plan_ripple<'a>(
    tl: &Timeline,
    req: &RippleRequest<'_>,
    ctx: Ctx<'a>,
    ids: IdAlloc<'a>,
) -> Result<Draft<'a>, SessionError> {
    check_delta(req.delta, "rippleTrim")?;
    check_media(req.media)?;
    let members = member_ids(req.item_id, req.linked);
    let member_tracks = member_tracks(tl, &members, req.locked, true)?;
    let mut sync: Vec<String> = Vec::new();
    for track in req.sync_locked {
        require_track(tl, track)?;
        if !req.locked.contains(track) && !member_tracks.contains(track) && !sync.contains(track) {
            sync.push(track.clone());
        }
    }
    let tracks = member_tracks.iter().chain(&sync).cloned().collect();
    let mut draft = Draft::load(tl, tracks, ctx, ids);
    let (mut lo, mut hi) = (-FRAME_LIMIT, FRAME_LIMIT);
    for id in &members {
        let item = draft.item(id)?;
        let frames = item.frames();
        match req.edge {
            TrimEdge::Start => {
                hi = hi.min(frames - 1);
                if let Some(room) = item.head_room(ctx, req.media)? {
                    lo = lo.max(-room);
                }
            }
            TrimEdge::End => {
                lo = lo.max(1 - frames);
                if let Some(max) = item.max_frames(ctx, req.media)? {
                    hi = hi.min(max - frames);
                }
            }
        }
    }
    let applied = clamp_delta(req.delta, lo, hi, "rippleTrim")?;
    let change = match req.edge {
        TrimEdge::Start => -applied,
        TrimEdge::End => applied,
    };
    // The edit point: material appears or disappears there on the trimmed track, so
    // sync-locked tracks gain or lose the same range there to stay in sync.
    let edit_point = match req.edge {
        TrimEdge::Start => draft.item(req.item_id)?.start(),
        TrimEdge::End => draft.item(req.item_id)?.end(),
    };
    for (id, track) in members.iter().zip(&member_tracks) {
        let old_end = draft.item(id)?.end();
        // A clip joined to this one by a transition may overlap its old end; it
        // still follows the edit, as in the UI's ripple.
        let followers: Vec<String> = tl
            .transitions
            .iter()
            .filter(|t| t.left_clip_id == *id && t.right_clip_id != *id)
            .map(|t| t.right_clip_id.clone())
            .filter(|r| {
                draft
                    .item(r)
                    .is_ok_and(|it| it.track() == track && it.start() < old_end)
            })
            .collect();
        let frames = draft.item(id)?.frames();
        match req.edge {
            TrimEdge::Start => draft.retime_id(id, applied, frames - applied)?,
            TrimEdge::End => draft.retime_id(id, 0, frames + applied)?,
        }
        draft.shift_track(track, old_end, change);
        for follower in followers {
            let item = draft.item_mut(&follower)?;
            let start = item.start();
            item.set_start((start + change).max(0));
        }
    }
    for track in &sync {
        match (req.edge, change < 0) {
            (TrimEdge::Start, true) => draft.close_range(track, edit_point, edit_point - change)?,
            (TrimEdge::End, true) => draft.close_range(track, edit_point + change, edit_point)?,
            (_, false) => draft.open_gap(track, edit_point, change)?,
        }
    }
    draft.relink_split_halves(tl, req.split_groups)?;
    Ok(draft)
}

struct RollRequest<'a> {
    pairs: Vec<(&'a str, &'a str)>,
    delta: i64,
    locked: &'a [String],
    media: &'a BTreeMap<String, f64>,
}

fn plan_roll<'a>(
    tl: &Timeline,
    req: &RollRequest<'_>,
    ctx: Ctx<'a>,
    ids: IdAlloc<'a>,
) -> Result<Draft<'a>, SessionError> {
    check_delta(req.delta, "rollTrim")?;
    check_media(req.media)?;
    let mut tracks: Vec<String> = Vec::new();
    for (left, right) in &req.pairs {
        if left == right {
            return Err(invalid(format!(
                "roll needs two different clips, got `{left}` twice"
            )));
        }
        let track = item_track(tl, left)?;
        let right_track = item_track(tl, right)?;
        if track != right_track {
            return Err(invalid(format!(
                "roll needs `{left}` and `{right}` on the same track"
            )));
        }
        if req.locked.contains(&track) {
            return Err(invalid(format!("track `{track}` is locked")));
        }
        if tracks.contains(&track) {
            return Err(invalid(format!(
                "linked roll edits must sit on different tracks; `{track}` repeats"
            )));
        }
        tracks.push(track);
    }
    let mut draft = Draft::load(tl, tracks.into_iter().collect(), ctx, ids);
    // A transition may join two clips that overlap under it, as older projects saved them;
    // their edit point rolls too, and so does that of their linked partners, which overlap
    // alike without a transition of their own.
    let joined = req.pairs.iter().any(|(left, right)| {
        tl.transitions
            .iter()
            .any(|t| t.left_clip_id == *left && t.right_clip_id == *right)
    });
    let (mut lo, mut hi) = (-FRAME_LIMIT, FRAME_LIMIT);
    for (left, right) in &req.pairs {
        let l = draft.item(left)?;
        let r = draft.item(right)?;
        let overlap = joined && l.start() < r.start() && r.start() < l.end();
        if l.end() != r.start() && !overlap {
            return Err(invalid(format!(
                "`{left}` ends at {} but `{right}` starts at {}; roll needs an edit point",
                l.end(),
                r.start()
            )));
        }
        lo = lo.max(1 - l.frames()).max(l.start() - r.start() + 1);
        hi = hi.min(r.frames() - 1);
        if let Some(max) = l.max_frames(ctx, req.media)? {
            hi = hi.min(max - l.frames());
        }
        if let Some(room) = r.head_room(ctx, req.media)? {
            lo = lo.max(-room);
        }
    }
    let applied = clamp_delta(req.delta, lo, hi, "rollTrim")?;
    for (left, right) in &req.pairs {
        let frames = draft.item(left)?.frames();
        draft.retime_id(left, 0, frames + applied)?;
        let (start, frames) = {
            let r = draft.item(right)?;
            (r.start(), r.frames())
        };
        draft.retime_id(right, applied, frames - applied)?;
        draft.item_mut(right)?.set_start(start + applied);
    }
    Ok(draft)
}

struct MemberRequest<'a> {
    item_id: &'a str,
    delta: i64,
    linked: &'a [String],
    locked: &'a [String],
    media: &'a BTreeMap<String, f64>,
}

fn plan_slip<'a>(
    tl: &Timeline,
    req: &MemberRequest<'_>,
    ctx: Ctx<'a>,
    ids: IdAlloc<'a>,
) -> Result<Draft<'a>, SessionError> {
    check_delta(req.delta, "slipTrim")?;
    check_media(req.media)?;
    let members = member_ids(req.item_id, req.linked);
    let tracks = member_tracks(tl, &members, req.locked, false)?;
    let mut draft = Draft::load(tl, tracks.into_iter().collect(), ctx, ids);
    let anchor_rate = draft.item(req.item_id)?.source_rate(ctx)?;
    let (mut lo, mut hi) = (-FRAME_LIMIT, FRAME_LIMIT);
    let mut ratios = Vec::with_capacity(members.len());
    for id in &members {
        let item = draft.item(id)?;
        let ratio = rate_ratio(item.source_rate(ctx)?, anchor_rate);
        let (l, h) = item.slip_bounds(&ratio, ctx, req.media)?;
        lo = lo.max(l);
        if let Some(h) = h {
            hi = hi.min(h);
        }
        ratios.push(ratio);
    }
    let applied = clamp_delta(req.delta, lo, hi, "slipTrim")?;
    for (id, ratio) in members.iter().zip(&ratios) {
        draft.item_mut(id)?.slip(&ratio.mul(&frac(applied)), ctx)?;
    }
    Ok(draft)
}

struct SlideParts {
    member: String,
    left: Option<String>,
    right: Option<String>,
}

struct SlidePlan<'a> {
    draft: Draft<'a>,
    parts: Vec<SlideParts>,
    lo: i64,
    hi: i64,
}

enum SlideClampStop {
    Range,
    Transition,
    Keyframe,
}

fn prepare_slide<'a>(
    tl: &Timeline,
    item_id: &str,
    linked: &[String],
    locked: &[String],
    media: &BTreeMap<String, f64>,
    ctx: Ctx<'a>,
    ids: IdAlloc<'a>,
) -> Result<SlidePlan<'a>, SessionError> {
    check_media(media)?;
    let members = member_ids(item_id, linked);
    let tracks = member_tracks(tl, &members, locked, true)?;
    let draft = Draft::load(tl, tracks.iter().cloned().collect(), ctx, ids);
    let (mut lo, mut hi) = (-FRAME_LIMIT, FRAME_LIMIT);
    let mut parts = Vec::with_capacity(members.len());
    for (id, track) in members.iter().zip(&tracks) {
        let item = draft.item(id)?;
        let (start, end) = (item.start(), item.end());
        let mut left: Option<String> = None;
        let mut right: Option<String> = None;
        let mut prev_end = 0i64;
        let mut next_start: Option<i64> = None;
        for other in draft.entries.iter().map(|e| &e.item) {
            if other.track() != track || other.id() == id {
                continue;
            }
            if other.end() == start && left.replace(other.id().to_owned()).is_some() {
                return Err(invalid(format!(
                    "more than one clip ends where `{id}` starts; slide needs one left neighbour"
                )));
            }
            if other.start() == end && right.replace(other.id().to_owned()).is_some() {
                return Err(invalid(format!(
                    "more than one clip starts where `{id}` ends; slide needs one right neighbour"
                )));
            }
            if other.end() <= start {
                prev_end = prev_end.max(other.end());
            }
            if other.start() >= end {
                next_start = Some(next_start.map_or(other.start(), |n| n.min(other.start())));
            }
        }
        let mut earlier = match &left {
            Some(l) => draft.item(l)?.frames() - 1,
            None => start - prev_end,
        };
        if let Some(r) = &right
            && let Some(room) = draft.item(r)?.head_room(ctx, media)?
        {
            earlier = earlier.min(room);
        }
        let mut later = match &right {
            Some(r) => draft.item(r)?.frames() - 1,
            None => next_start.map_or(FRAME_LIMIT, |n| n - end),
        };
        if let Some(l) = &left {
            let l = draft.item(l)?;
            if let Some(max) = l.max_frames(ctx, media)? {
                later = later.min(max - l.frames());
            }
        }
        lo = lo.max(-earlier);
        hi = hi.min(later);
        parts.push(SlideParts {
            member: id.clone(),
            left,
            right,
        });
    }
    Ok(SlidePlan {
        draft,
        parts,
        lo,
        hi,
    })
}

/// Clamps `requested` into the valid slide range using the exact slips commit applies across all
/// slid members, preserving every transition and keyframe of the slid clips and their neighbours.
fn clamp_slide_delta(
    tl: &Timeline,
    plan: &SlidePlan<'_>,
    requested: i64,
    origins: &BTreeMap<String, String>,
    media: &BTreeMap<String, f64>,
) -> Result<i64, SlideClampStop> {
    let mut applied = requested.clamp(plan.lo.min(0), plan.hi.max(0));
    if applied == 0 {
        return Err(SlideClampStop::Range);
    }
    applied = last_valid(applied, true, |d| {
        let Ok(slips) = slide_slips(&plan.draft, &plan.parts, d, origins, media) else {
            return false;
        };
        plan.parts
            .iter()
            .all(|part| slide_keeps_transitions(tl, &plan.draft, part, d, &slips))
    });
    if applied == 0 {
        return Err(SlideClampStop::Transition);
    }
    applied = last_valid(applied, false, |d| {
        slide_keeps_keyframes(tl, &plan.draft, &plan.parts, d)
    });
    if applied == 0 {
        return Err(SlideClampStop::Keyframe);
    }
    Ok(applied)
}

/// Inclusive `(min_delta, max_delta)` range a `slideTrim` commit accepts for `item_id` and its
/// `linked_item_ids`, using the exact same neighbour, media, continuity-slip, transition, and
/// keyframe clamping as `slideTrim`.
#[allow(clippy::too_many_arguments)]
pub fn slide_preview_bounds(
    project: &Project,
    composition_id: Option<&str>,
    item_id: &str,
    linked_item_ids: &[String],
    locked_track_ids: &[String],
    media_durations: &BTreeMap<String, f64>,
    origin_ids: &BTreeMap<String, String>,
) -> Result<(i64, i64), SessionError> {
    let fps = match composition_id {
        Some(cid) => project
            .compositions
            .get(cid)
            .map(|c| c.fps)
            .ok_or_else(|| not_found(format!("composition `{cid}`")))?,
        None => project.fps,
    };
    let compositions: HashMap<String, (f64, i64)> = project
        .compositions
        .iter()
        .map(|(id, c)| (id.clone(), (c.fps, c.duration_in_frames)))
        .collect();
    let ctx = Ctx {
        rate: rate_of(fps, "the composition fps")?,
        fps,
        compositions: &compositions,
    };
    let tl = match composition_id {
        Some(cid) => {
            &project
                .compositions
                .get(cid)
                .ok_or_else(|| not_found(format!("composition `{cid}`")))?
                .timeline
        }
        None => &project.timeline,
    };
    let no_splits = BTreeMap::new();
    let effective_locked = effective_locked_tracks(tl, locked_track_ids);
    let effective_linked =
        effective_linked_items(tl, item_id, linked_item_ids, &effective_locked, true);
    let effective_origins = effective_origin_ids(tl, origin_ids);
    let plan = prepare_slide(
        tl,
        item_id,
        &effective_linked,
        &effective_locked,
        media_durations,
        ctx,
        IdAlloc::new(tl, &no_splits),
    )?;
    let min_delta = if plan.lo < 0 {
        clamp_slide_delta(tl, &plan, plan.lo, &effective_origins, media_durations).unwrap_or(0)
    } else {
        0
    };
    let max_delta = if plan.hi > 0 {
        clamp_slide_delta(tl, &plan, plan.hi, &effective_origins, media_durations).unwrap_or(0)
    } else {
        0
    };
    Ok((min_delta, max_delta))
}

fn plan_slide<'a>(
    tl: &Timeline,
    req: &MemberRequest<'_>,
    origins: &BTreeMap<String, String>,
    ctx: Ctx<'a>,
    ids: IdAlloc<'a>,
) -> Result<Draft<'a>, SessionError> {
    check_delta(req.delta, "slideTrim")?;
    let mut plan = prepare_slide(tl, req.item_id, req.linked, req.locked, req.media, ctx, ids)?;
    let applied = match clamp_slide_delta(tl, &plan, req.delta, origins, req.media) {
        Ok(d) => d,
        Err(SlideClampStop::Range) => {
            return Err(invalid(format!(
                "slideTrim: delta {} has no room (media or neighbour limits clamp it to 0)",
                req.delta
            )));
        }
        Err(SlideClampStop::Transition) => {
            return Err(invalid(format!(
                "slideTrim: delta {} has no room (a transition of the slid clips or their \
                 neighbours would no longer fit its clips)",
                req.delta
            )));
        }
        Err(SlideClampStop::Keyframe) => {
            return Err(invalid(format!(
                "slideTrim: delta {} has no room (a keyframe would leave its clip or enter a \
                 transition)",
                req.delta
            )));
        }
    };
    let slips = slide_slips(&plan.draft, &plan.parts, applied, origins, req.media)?;
    for part in &plan.parts {
        if let Some(l) = &part.left {
            let frames = plan.draft.item(l)?.frames();
            plan.draft.retime_id(l, 0, frames + applied)?;
        }
        if let Some(r) = &part.right {
            let (start, frames) = {
                let item = plan.draft.item(r)?;
                (item.start(), item.frames())
            };
            plan.draft.retime_id(r, applied, frames - applied)?;
            plan.draft.item_mut(r)?.set_start(start + applied);
        }
        let item = plan.draft.item_mut(&part.member)?;
        let start = item.start();
        item.set_start(start + applied);
    }
    for (id, by) in &slips {
        plan.draft.item_mut(id)?.slip(by, ctx)?;
    }
    Ok(plan.draft)
}

/// `requested`, or the largest delta toward it that `valid` accepts, as the editor searched for
/// it (`clampDeltaToLastValidValue`); 0 when `zero_first` and the timeline fails `valid` as it is.
fn last_valid(requested: i64, zero_first: bool, valid: impl Fn(i64) -> bool) -> i64 {
    if requested == 0 || (zero_first && !valid(0)) {
        return 0;
    }
    if valid(requested) {
        return requested;
    }
    let sign = requested.signum();
    let (mut low, mut high) = (0, requested.abs());
    while low < high {
        let mid = (low + high + 1) / 2;
        if valid(sign * mid) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    sign * low
}

/// A clip's source window as the editor stored it, which decides whether two clips are pieces of
/// one take (`canJoinItems`).
struct StoredWindow<'a> {
    /// The media, or the composition, it shows.
    source: &'a str,
    start: f64,
    /// The source frame after its last. `None` for a video that stores no `sourceEnd`; the
    /// session keeps no end for audio items and composition clips, so theirs is where their
    /// last frame reaches.
    end: Option<f64>,
    speed: f64,
    reversed: bool,
}

fn stored_window<'a>(item: &'a AnyItem, ctx: Ctx<'_>) -> Option<StoredWindow<'a>> {
    match item {
        AnyItem::Layer(l) => match &l.content {
            Content::Video { media_id, clip, .. } => Some(StoredWindow {
                source: media_id,
                start: clip.timing.source_start.unwrap_or(0.0),
                end: if clip.timing.reversed {
                    clip.timing.source_end.map(|end| {
                        crate::timeline::position::exact_reversed_source_end(
                            end,
                            clip.timing.remainder,
                        )
                    })
                } else {
                    clip.timing.source_end
                },
                speed: clip.timing.speed.unwrap_or(1.0),
                reversed: clip.timing.reversed,
            }),
            Content::Composition {
                id,
                source_start,
                speed,
                ..
            } => Some(StoredWindow {
                source: id,
                start: *source_start as f64,
                end: composition_frames(l, l.duration_in_frames, ctx)
                    .ok()
                    .map(|reach| (*source_start + reach) as f64),
                speed: *speed,
                reversed: false,
            }),
            _ => None,
        },
        AnyItem::Audio(a) => {
            let window = audio_window(a, ctx).ok()?;
            Some(StoredWindow {
                source: a.composition_id.as_deref().unwrap_or(&a.media_id),
                start: window.start,
                end: Some(window.start + a.duration_in_frames as f64 * window.step),
                speed: a.speed,
                reversed: a.is_reversed,
            })
        }
        _ => None,
    }
}

/// Whether `right` continues `left` as pieces of one take, as the editor's `canJoinItems` decided:
/// one origin (`origins`, where an item left out has none), one track, one media or composition,
/// meeting within a frame, one speed, and the source frame `left` ends on within half a frame of
/// the one `right` starts on.
fn through_edit(
    left: &AnyItem,
    right: &AnyItem,
    origins: &BTreeMap<String, String>,
    ctx: Ctx<'_>,
) -> bool {
    if origins.get(left.id()) != origins.get(right.id()) || left.track() != right.track() {
        return false;
    }
    let (Some(l), Some(r)) = (stored_window(left, ctx), stored_window(right, ctx)) else {
        return false;
    };
    if l.reversed != r.reversed {
        return false;
    }
    let contiguous = if l.reversed {
        let right_end = r.end.unwrap_or(r.start + right.frames() as f64 * r.speed);
        (l.start - right_end).abs() <= 0.5
    } else {
        let left_end = l.end.unwrap_or(l.start + left.frames() as f64 * l.speed);
        (left_end - r.start).abs() <= 0.5
    };
    !l.source.is_empty()
        && l.source == r.source
        && meet(left.end(), right.start())
        && l.speed == r.speed
        && contiguous
}

/// The exact rational source frames each slid member slips by, in its own source frames, when the
/// slide by `applied` moves a clip between two pieces of its own take, so picture and sound run
/// continuously across both cuts even for fractional source/timeline frame-rate ratios.
fn slide_slips(
    draft: &Draft<'_>,
    parts: &[SlideParts],
    applied: i64,
    origins: &BTreeMap<String, String>,
    media: &BTreeMap<String, f64>,
) -> Result<Vec<(String, Fraction)>, SessionError> {
    let ctx = draft.ctx;
    let Some(SlideParts {
        member,
        left: Some(left),
        right: Some(right),
    }) = parts.first()
    else {
        return Ok(Vec::new());
    };
    let item = draft.item(member)?;
    let (left, right) = (draft.item(left)?, draft.item(right)?);
    if applied == 0
        || !through_edit(left, item, origins, ctx)
        || !through_edit(item, right, origins, ctx)
    {
        return Ok(Vec::new());
    }
    let Some(window) = stored_window(item, ctx) else {
        return Ok(Vec::new());
    };
    if window.end.is_none() {
        return Ok(Vec::new());
    }
    let anchor_rate = item.source_rate(ctx)?;
    let anchor_step = match item {
        AnyItem::Layer(l) => match &l.content {
            Content::Video { clip, .. } => video_window(clip, ctx.rate, &l.id)?.step_at(0),
            Content::Composition { speed, .. } => {
                let sr = rate_of(*speed, "composition speed")?;
                rate_ratio(anchor_rate, ctx.rate).mul(&Fraction::new(sr.num, sr.den))
            }
            _ => return Ok(Vec::new()),
        },
        AnyItem::Audio(a) => {
            let sr = rate_of(a.speed, "audio speed")?;
            rate_ratio(anchor_rate, ctx.rate).mul(&Fraction::new(sr.num, sr.den))
        }
        _ => return Ok(Vec::new()),
    };
    let raw_wanted = frac(applied).mul(&anchor_step);
    let wanted = if window.reversed {
        raw_wanted.mul(&frac(-1))
    } else {
        raw_wanted
    };
    let mut by = wanted.clone();
    let mut slipped = Vec::with_capacity(parts.len());
    for part in parts {
        let member = draft.item(&part.member)?;
        let is_media = match member {
            AnyItem::Layer(l) => matches!(
                l.content,
                Content::Video { .. } | Content::Composition { .. }
            ),
            AnyItem::Audio(_) => true,
            _ => false,
        };
        if !is_media {
            continue;
        }
        let ratio = rate_ratio(member.source_rate(ctx)?, anchor_rate);
        let (lo, hi) = member.slip_bounds_frac(&ratio, ctx, media)?;
        let zero = Fraction::zero();
        let lo_cap = if lo.num.is_positive() {
            zero.clone()
        } else {
            lo
        };
        if by.sub(&lo_cap).num.is_negative() {
            by = lo_cap;
        }
        if let Some(hi) = hi {
            let hi_cap = if hi.num.is_negative() {
                zero.clone()
            } else {
                hi
            };
            // Forward media clips require the last played frame to stay strictly `< len`
            // (matching `slip_bounds`'s exclusive upper bound).
            let is_forward_media = match member {
                AnyItem::Layer(l) => match &l.content {
                    Content::Video { clip, .. } => !clip.timing.reversed,
                    Content::Composition { .. } => true,
                    _ => false,
                },
                AnyItem::Audio(_) => true,
                _ => false,
            };
            let diff = by.sub(&hi_cap);
            if diff.num.is_positive() || (is_forward_media && diff.num.is_zero()) {
                if is_forward_media {
                    let (_, int_hi) = member.slip_bounds(&ratio, ctx, media)?;
                    if let Some(int_hi) = int_hi {
                        by = frac(int_hi.max(0));
                    }
                } else {
                    by = hi_cap;
                }
            }
        }
        // Reversed video requires strict `last_pos > 0` (`by > lo`), so if clamping landed on `lo`,
        // fall back to the integer slip bound.
        if let AnyItem::Layer(l) = member
            && let Content::Video { clip, .. } = &l.content
            && clip.timing.reversed
        {
            let vwin = video_window(clip, ctx.rate, &l.id)?;
            let step = vwin.step_at(0);
            let member_by = ratio.mul(&by);
            let next_end = vwin.anchor.add(&member_by);
            let last_pos = next_end.sub(&step.mul(&frac(member.frames() - 1)));
            if !last_pos.num.is_positive() {
                let (int_lo, _) = member.slip_bounds(&ratio, ctx, media)?;
                by = frac(int_lo.min(0));
            }
        }
        slipped.push((part.member.clone(), ratio));
    }
    // Never the other way, which the media of a clip already past its end would ask for.
    if by.num.is_zero() || by.num.is_positive() != wanted.num.is_positive() {
        return Ok(Vec::new());
    }
    Ok(slipped
        .into_iter()
        .map(|(id, ratio)| (id, ratio.mul(&by)))
        .collect())
}

/// The layer of an item a transition can join: a video, a still or a composition clip.
fn transition_layer(item: &AnyItem) -> Option<&Layer> {
    match item {
        AnyItem::Layer(l)
            if matches!(
                l.content,
                Content::Video { .. } | Content::Image { .. } | Content::Composition { .. }
            ) =>
        {
            Some(l)
        }
        _ => None,
    }
}

/// Whether `t` fits `left` and `right` as they are, as the editor's `canAddTransition` decided:
/// one track, clips that meet or overlap, clip types that hold a transition, a frame shorter than
/// the shorter clip, and, at a cut, media past it for both of its parts.
fn transition_fits(t: &Transition, left: &AnyItem, right: &AnyItem, ctx: Ctx<'_>) -> bool {
    if left.track() != right.track() {
        return false;
    }
    let meets = meet(left.end(), right.start());
    if !meets && !overlap(left.end(), right.start()) {
        return false;
    }
    let (Some(left_layer), Some(right_layer)) = (transition_layer(left), transition_layer(right))
    else {
        return false;
    };
    if t.duration_in_frames > (left.frames().min(right.frames()) - 1) as f64 {
        return false;
    }
    if !meets {
        return true;
    }
    let (before, after) = crate::transitions::portions(t.duration_in_frames, t.alignment);
    after <= transition_handle(left_layer, false, ctx)
        && before <= transition_handle(right_layer, true, ctx)
}

/// Whether every transition of the slid member of `part` or of its neighbours still fits its
/// clips after a slide by `d` that slips the members by `slips`, as the editor checked it
/// (`clampSlideDeltaToPreserveTransitions`). The slide runs on copies.
fn slide_keeps_transitions(
    tl: &Timeline,
    draft: &Draft<'_>,
    part: &SlideParts,
    d: i64,
    slips: &[(String, Fraction)],
) -> bool {
    let ctx = draft.ctx;
    let ids: Vec<&str> = [Some(&part.member), part.left.as_ref(), part.right.as_ref()]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect();
    let related: Vec<&Transition> = tl
        .transitions
        .iter()
        .filter(|t| {
            ids.contains(&t.left_clip_id.as_str()) || ids.contains(&t.right_clip_id.as_str())
        })
        .collect();
    if related.is_empty() {
        return true;
    }
    let slid = || -> Result<Vec<AnyItem>, SessionError> {
        let mut pieces = Vec::with_capacity(3);
        if let Some(l) = &part.left {
            let mut left = draft.item(l)?.clone();
            let frames = left.frames();
            left.retime(0, frames + d, ctx)?;
            pieces.push(left);
        }
        if let Some(r) = &part.right {
            let mut right = draft.item(r)?.clone();
            let (start, frames) = (right.start(), right.frames());
            right.retime(d, frames - d, ctx)?;
            right.set_start(start + d);
            pieces.push(right);
        }
        let mut member = draft.item(&part.member)?.clone();
        let start = member.start();
        member.set_start(start + d);
        if let Some((_, by)) = slips.iter().find(|(id, _)| *id == part.member) {
            member.slip(by, ctx)?;
        }
        pieces.push(member);
        Ok(pieces)
    };
    let Ok(pieces) = slid() else {
        return false;
    };
    // A clip the draft does not hold is on another track, which no transition spans.
    let on_another_track =
        |id: &str| tl.layers.iter().any(|l| l.id == id) || tl.audio.iter().any(|a| a.id == id);
    related.iter().all(|t| {
        let find = |id: &str| {
            pieces
                .iter()
                .find(|p| p.id() == id)
                .or_else(|| draft.item(id).ok())
        };
        match (find(&t.left_clip_id), find(&t.right_clip_id)) {
            (Some(left), Some(right)) => transition_fits(t, left, right, ctx),
            (None, _) if on_another_track(&t.left_clip_id) => false,
            (_, None) if on_another_track(&t.right_clip_id) => false,
            _ => true,
        }
    })
}

/// Whether timeline frame `frame` of the clip `id`, `frames` long, lies under a transition at
/// either end of it (`isFrameInTransitionRegion`).
fn in_transition_region(frame: f64, id: &str, frames: f64, transitions: &[Transition]) -> bool {
    let (mut incoming, mut outgoing) = (None, None);
    for t in transitions {
        let (before, after) = crate::transitions::portions(t.duration_in_frames, t.alignment);
        if t.left_clip_id == id {
            outgoing = Some(before);
        }
        if t.right_clip_id == id {
            incoming = Some(after);
        }
    }
    let (incoming, outgoing) = match (incoming, outgoing) {
        (Some(i), Some(o)) => crate::transitions::solve_pressure(frames, i, o),
        (i, o) => (i.unwrap_or(0.0), o.unwrap_or(0.0)),
    };
    (incoming > 0.0 && frame >= 0.0 && frame < incoming.min(frames))
        || (outgoing > 0.0 && frame >= (frames - outgoing).max(0.0) && frame < frames)
}

/// Whether a slide by `d` keeps every keyframe of the slid clips and their neighbours inside its
/// clip and out of the transitions, as the editor checked it (`clampSlideDeltaToPreserveKeyframes`).
/// Only keyframes inside their clip and out of its transitions before the slide count; a right
/// neighbour's keyframes move with its content.
fn slide_keeps_keyframes(tl: &Timeline, draft: &Draft<'_>, parts: &[SlideParts], d: i64) -> bool {
    let rights: Vec<&str> = parts.iter().filter_map(|p| p.right.as_deref()).collect();
    let lefts: Vec<&str> = parts.iter().filter_map(|p| p.left.as_deref()).collect();
    let mut seen = HashSet::new();
    for id in parts.iter().flat_map(|p| {
        [Some(&p.member), p.left.as_ref(), p.right.as_ref()]
            .into_iter()
            .flatten()
    }) {
        if !seen.insert(id.as_str()) {
            continue;
        }
        let (Some(keyframes), Ok(item)) = (tl.keyframes.get(id), draft.item(id)) else {
            continue;
        };
        let frames = item.frames() as f64;
        let (after, shift) = if rights.contains(&id.as_str()) {
            (frames - d as f64, -d as f64)
        } else if lefts.contains(&id.as_str()) {
            (frames + d as f64, 0.0)
        } else {
            (frames, 0.0)
        };
        let kept = keyframes
            .lanes
            .iter()
            .flat_map(|lane| lane.keyframes.iter().map(|k| k.frame))
            .filter(|&f| {
                f >= 0.0 && f < frames && !in_transition_region(f, id, frames, &tl.transitions)
            })
            .all(|f| {
                let moved = f + shift;
                moved >= 0.0
                    && moved < after
                    && !in_transition_region(moved, id, after, &tl.transitions)
            });
        if !kept {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------------------
// Commit and undo
// ---------------------------------------------------------------------------

/// What a command changed, for the [`SessionDelta`] of both the edit and its undo.
#[derive(Clone, Debug, Default)]
struct Report {
    item_ids: Vec<String>,
    range: Option<(i64, i64)>,
}

impl Report {
    fn touch(&mut self, id: &str, spans: &[(i64, i64)]) {
        self.item_ids.push(id.to_owned());
        for &(start, end) in spans {
            self.range = Some(match self.range {
                Some((a, b)) => (a.min(start), b.max(end)),
                None => (start, end),
            });
        }
    }
}

/// The exact inverse of one editorial command.
#[derive(Clone, Debug, Default)]
pub(crate) struct NleUndo {
    created_tracks: Vec<String>,
    created: Vec<String>,
    /// `(source_item_id, created_item_id)` for items cloned/split from an existing item.
    pub(crate) split_origins: Vec<(String, String)>,
    /// `(surviving_primary_id, removed_sibling_ids)` recorded by `JoinItems`.
    pub(crate) join_merges: Vec<(String, Vec<String>)>,
    shifted: Vec<(String, i64)>,
    modified: Vec<AnyItem>,
    removed: Vec<RemovedItemSnapshot>,
    /// The keyframes of every id whose keyframes changed, as they were (`None`: none).
    keyframes: Vec<(String, Option<ItemKeyframes>)>,
    /// The transitions as they were, when the command changed them.
    transitions: Option<Vec<Transition>>,
    report: Report,
}

impl NleUndo {
    fn fill(&self, delta: &mut SessionDelta) {
        if !self.created_tracks.is_empty() {
            delta.changes.push(ChangeKind::Tracks);
            delta
                .affected_item_ids
                .extend(self.created_tracks.iter().cloned());
        }
        delta.changes.push(ChangeKind::Items);
        if !self.keyframes.is_empty() {
            delta.changes.push(ChangeKind::Keyframes);
        }
        if self.transitions.is_some() {
            delta.changes.push(ChangeKind::Transitions);
        }
        delta
            .affected_item_ids
            .extend(self.report.item_ids.iter().cloned());
        if let Some(range) = self.report.range {
            delta.affected_frame_ranges.push(range);
        }
    }

    fn restore(&self, tl: &mut Timeline) {
        let created: HashSet<&str> = self.created.iter().map(String::as_str).collect();
        drop_ids::<Layer>(tl, &created);
        drop_ids::<MaskLayer>(tl, &created);
        drop_ids::<Controller>(tl, &created);
        drop_ids::<AdjustmentLayer>(tl, &created);
        drop_ids::<AudioItem>(tl, &created);
        if !self.created_tracks.is_empty() {
            let created_tracks: HashSet<&str> =
                self.created_tracks.iter().map(String::as_str).collect();
            tl.tracks
                .retain(|track| !created_tracks.contains(track.id.as_str()));
        }
        for (id, from) in &self.shifted {
            set_start_by_id::<Layer>(tl, id, *from);
            set_start_by_id::<MaskLayer>(tl, id, *from);
            set_start_by_id::<Controller>(tl, id, *from);
            set_start_by_id::<AdjustmentLayer>(tl, id, *from);
            set_start_by_id::<AudioItem>(tl, id, *from);
        }
        for item in &self.modified {
            match item.clone() {
                AnyItem::Layer(l) => replace_by_id(tl, *l),
                AnyItem::Mask(m) => replace_by_id(tl, m),
                AnyItem::Controller(c) => replace_by_id(tl, c),
                AnyItem::Adjustment(a) => replace_by_id(tl, a),
                AnyItem::Audio(a) => replace_by_id(tl, a),
            }
        }
        for snapshot in &self.removed {
            match snapshot.clone() {
                RemovedItemSnapshot::Layer(i, l) => insert_at(tl, i, *l),
                RemovedItemSnapshot::Mask(i, m) => insert_at(tl, i, m),
                RemovedItemSnapshot::Controller(i, c) => insert_at(tl, i, c),
                RemovedItemSnapshot::Adjustment(i, a) => insert_at(tl, i, a),
                RemovedItemSnapshot::Audio(i, a) => insert_at(tl, i, a),
            }
        }
        for (id, keyframes) in &self.keyframes {
            match keyframes {
                Some(keyframes) => tl.keyframes.insert(id.clone(), keyframes.clone()),
                None => tl.keyframes.remove(id),
            };
        }
        if let Some(transitions) = &self.transitions {
            tl.transitions.clone_from(transitions);
        }
    }
}

fn drop_ids<T: Kind>(tl: &mut Timeline, ids: &HashSet<&str>) {
    T::items(tl).retain(|i| !ids.contains(i.id()));
}

fn set_start_by_id<T: Kind>(tl: &mut Timeline, id: &str, from: i64) {
    if let Some(item) = T::items(tl).iter_mut().find(|i| i.id() == id) {
        item.set_start(from);
    }
}

fn replace_by_id<T: Kind>(tl: &mut Timeline, item: T) {
    if let Some(slot) = T::items(tl).iter_mut().find(|i| i.id() == item.id()) {
        *slot = item;
    }
}

fn insert_at<T: Kind>(tl: &mut Timeline, index: usize, item: T) {
    let items = T::items(tl);
    let at = index.min(items.len());
    items.insert(at, item);
}

fn insert_after<T: Kind>(tl: &mut Timeline, anchor: Option<&str>, item: T) {
    let items = T::items(tl);
    match anchor.and_then(|a| items.iter().position(|i| i.id() == a)) {
        Some(pos) => items.insert(pos + 1, item),
        None => items.push(item),
    }
}

/// Writes one item vector back from the draft, in place and in order, and records
/// how to undo each change against the item's original index.
fn commit_kind<T: Kind>(
    tl: &mut Timeline,
    tracks: &BTreeSet<String>,
    existing: &mut HashMap<String, AnyItem>,
    undo: &mut NleUndo,
    removed_ids: &mut Vec<String>,
) {
    let old = std::mem::take(T::items(tl));
    let mut kept = Vec::with_capacity(old.len());
    for (index, item) in old.into_iter().enumerate() {
        if !tracks.contains(item.track()) {
            kept.push(item);
            continue;
        }
        let span = (item.start(), item.start() + item.frames());
        let Some(next) = existing.remove(item.id()) else {
            undo.report.touch(item.id(), &[span]);
            removed_ids.push(item.id().to_owned());
            undo.removed.push(T::snapshot(index, item));
            continue;
        };
        // Item ids are unique across kinds, so the draft entry has this vector's kind.
        let Some(next) = T::from_any(next) else {
            kept.push(item);
            continue;
        };
        if next == item {
            kept.push(item);
            continue;
        }
        let next_span = (next.start(), next.start() + next.frames());
        undo.report.touch(item.id(), &[span, next_span]);
        let mut moved = item.clone();
        moved.set_start(next.start());
        if moved == next {
            undo.shifted.push((item.id().to_owned(), item.start()));
        } else {
            undo.modified.push(item.into_any());
        }
        kept.push(next);
    }
    *T::items(tl) = kept;
}

/// The keyframes each draft entry carries after the command, for the entries whose keyframes
/// change: a piece carries its item's keyframes, moved back by its shift.
fn planned_keyframes(
    tl: &Timeline,
    entries: &[Entry],
    overrides: &HashMap<String, Option<ItemKeyframes>>,
) -> Vec<(String, Option<ItemKeyframes>)> {
    let mut out = Vec::new();
    let mut handled: HashSet<&str> = HashSet::new();
    for (id, next) in overrides {
        handled.insert(id.as_str());
        if tl.keyframes.get(id) != next.as_ref() {
            out.push((id.clone(), next.clone()));
        }
    }
    for entry in entries {
        let id = entry.item.id();
        if handled.contains(id) {
            continue;
        }
        if entry.piece_of.as_deref() == Some(id) && entry.shift == 0 {
            continue;
        }
        let next = entry
            .piece_of
            .as_ref()
            .and_then(|of| tl.keyframes.get(of))
            .map(|keyframes| {
                let mut keyframes = keyframes.clone();
                for lane in &mut keyframes.lanes {
                    for key in &mut lane.keyframes {
                        key.frame -= entry.shift as f64;
                    }
                }
                keyframes
            });
        if tl.keyframes.get(id) != next.as_ref() {
            out.push((id.to_owned(), next));
        }
    }
    out
}

/// For each item the command cut, the piece that now holds its end, when that is a right half.
fn cut_tails(entries: &[Entry]) -> HashMap<String, String> {
    let mut last: HashMap<&str, &AnyItem> = HashMap::new();
    for entry in entries {
        if let Some(of) = entry.piece_of.as_deref() {
            let slot = last.entry(of).or_insert(&entry.item);
            if entry.item.end() > slot.end() {
                *slot = &entry.item;
            }
        }
    }
    last.into_iter()
        .filter(|(of, item)| item.id() != *of)
        .map(|(of, item)| (of.to_owned(), item.id().to_owned()))
        .collect()
}

/// A clip as the transition repair reads it.
struct Joined<'t> {
    track: &'t str,
    from: i64,
    frames: i64,
    /// The layer, when the clip is one a transition can join: a video, a still or a composition.
    visual: Option<&'t Layer>,
}

impl Joined<'_> {
    fn end(&self) -> i64 {
        self.from + self.frames
    }
}

/// One frame of slack either way at a cut, as the editor and the renderer allow
/// (`transitions::FRAME_EPSILON`).
fn meet(left_end: i64, right_from: i64) -> bool {
    (left_end - right_from).abs() <= 1
}

fn overlap(left_end: i64, right_from: i64) -> bool {
    right_from < left_end - 1
}

/// Source frames as timeline frames at `speed`, as the editor's `sourceToTimelineFrames` counts
/// them: unchanged at speed 1 and the timeline rate, else scaled and rounded toward zero.
fn source_to_timeline_frames(frames: f64, speed: f64, source_fps: f64, timeline_fps: f64) -> f64 {
    let valid = |fps: f64| fps.is_finite() && fps > 0.0;
    let source_fps = if valid(source_fps) { source_fps } else { 30.0 };
    let timeline_fps = if valid(timeline_fps) {
        timeline_fps
    } else {
        source_fps
    };
    let (source, timeline) = (to_rate(source_fps), to_rate(timeline_fps));
    if speed == 1.0 && source.num * timeline.den == timeline.num * source.den {
        return frames;
    }
    let scaled = (frames * timeline.num as f64 * source.den as f64)
        / (timeline.den as f64 * source.num as f64 * speed);
    if scaled < 0.0 {
        -(-scaled).floor()
    } else {
        scaled.floor()
    }
}

/// Timeline frames of media a clip has before its start (`head`) or after its end, as the
/// editor's `getAvailableHandle` read them from the clip's stored source fields: unbounded for a
/// still; for a video or a composition the source frames before `sourceStart`, or between
/// `sourceEnd` (else `sourceDuration`) and `sourceDuration`, at its `speed` (a ramp's average)
/// and `sourceFps` (else the timeline rate).
fn transition_handle(l: &Layer, head: bool, ctx: Ctx<'_>) -> f64 {
    let (start, end, length, source_fps, speed, reversed) = match &l.content {
        Content::Video { clip, .. } => (
            clip.timing.source_start.unwrap_or(0.0),
            if clip.timing.reversed {
                clip.timing.source_end.map(|end| {
                    crate::timeline::position::exact_reversed_source_end(end, clip.timing.remainder)
                })
            } else {
                clip.timing.source_end
            },
            clip.source_duration,
            clip.source_fps,
            clip.timing.speed.unwrap_or(1.0),
            clip.timing.reversed,
        ),
        Content::Composition {
            id,
            source_start,
            speed,
            source_fps,
            ..
        } => {
            // The session keeps no `sourceEnd` or `sourceDuration` on a composition clip. The
            // editor set both to the composition's length and moved the end with each trim, to
            // the composition frame the clip's last frame reaches.
            let length = ctx.compositions.get(id).map(|c| c.1 as f64);
            let reach = timeline_to_source_frames(
                l.duration_in_frames as f64,
                *speed,
                ctx.fps,
                ctx.inner_fps(*source_fps, id),
            )
            .trunc();
            let end = (speed.is_finite() && *speed > 0.0).then_some(*source_start as f64 + reach);
            (
                *source_start as f64,
                end,
                length,
                *source_fps,
                *speed,
                false,
            )
        }
        _ => return f64::INFINITY,
    };
    let frames = if head ^ reversed {
        start
    } else {
        let length = length.unwrap_or(0.0);
        (length - end.unwrap_or(length)).max(0.0)
    };
    source_to_timeline_frames(frames, speed, source_fps.unwrap_or(ctx.fps), ctx.fps)
}

/// The longest transition two meeting clips hold, as the editor's
/// `getMaxTransitionDurationForHandles`: a frame shorter than the shorter clip at most, with its
/// part after the cut within the left clip's tail handle and its part before the cut within the
/// right clip's head handle. 0 when no length fits.
fn max_transition_frames(left: &Layer, right: &Layer, alignment: Option<f64>, ctx: Ctx<'_>) -> i64 {
    let by_clips = left.duration_in_frames.min(right.duration_in_frames) - 1;
    if by_clips < 1 {
        return 0;
    }
    let tail = transition_handle(left, false, ctx);
    let head = transition_handle(right, true, ctx);
    let alignment = alignment.unwrap_or(0.5).clamp(0.0, 1.0);
    let fits = |frames: i64| {
        let before = (frames as f64 * alignment).floor();
        let after = frames as f64 - before;
        after <= tail && before <= head
    };
    let (mut low, mut high, mut best) = (1, by_clips, 0);
    while low <= high {
        let mid = (low + high) / 2;
        if fits(mid) {
            best = mid;
            low = mid + 1;
        } else {
            high = mid - 1;
        }
    }
    best
}

/// What a transition becomes once its clips changed, as the editor's transition repair
/// (`tryRepairTransition`) decided it.
enum Repair {
    Keep,
    Resize(f64),
    /// A clip of it is gone and the clip next to the other one takes its place: the left clip
    /// when `left` holds, else the right one.
    Rejoin {
        left: bool,
        id: String,
    },
    Drop(TransitionBreakageReason, &'static str, Vec<String>),
}

/// The clip next to `kept` on its track that meets or overlaps it, on the side the gone clip was
/// on (`left`), when a transition can join it.
fn neighbour_for(
    kept_id: &str,
    kept: &Joined<'_>,
    left: bool,
    by_track: &HashMap<&str, Vec<(&str, &Joined<'_>)>>,
) -> Option<String> {
    let clips = by_track.get(kept.track)?;
    let at = clips.iter().position(|(id, _)| *id == kept_id)?;
    let (id, clip) = if left {
        clips.get(at.checked_sub(1)?)?
    } else {
        clips.get(at + 1)?
    };
    let joins = if left {
        meet(clip.end(), kept.from) || overlap(clip.end(), kept.from)
    } else {
        meet(kept.end(), clip.from) || overlap(kept.end(), clip.from)
    };
    joins.then(|| (*id).to_owned())
}

fn repair(
    t: &Transition,
    clips: &HashMap<&str, Joined<'_>>,
    by_track: &HashMap<&str, Vec<(&str, &Joined<'_>)>>,
    ctx: Ctx<'_>,
) -> Repair {
    let both = || vec![t.left_clip_id.clone(), t.right_clip_id.clone()];
    let (left, right) = match (
        clips.get(t.left_clip_id.as_str()),
        clips.get(t.right_clip_id.as_str()),
    ) {
        (Some(left), Some(right)) => (left, right),
        (left, right) => {
            let rejoined = match (left, right) {
                (None, Some(right)) => neighbour_for(&t.right_clip_id, right, true, by_track)
                    .map(|id| Repair::Rejoin { left: true, id }),
                (Some(left), None) => neighbour_for(&t.left_clip_id, left, false, by_track)
                    .map(|id| Repair::Rejoin { left: false, id }),
                _ => None,
            };
            if let Some(rejoined) = rejoined {
                return rejoined;
            }
            let mut gone = Vec::new();
            if left.is_none() {
                gone.push(t.left_clip_id.clone());
            }
            if right.is_none() {
                gone.push(t.right_clip_id.clone());
            }
            let message = if gone.len() > 1 {
                "Transition removed: clips deleted"
            } else {
                "Transition removed: clip deleted"
            };
            return Repair::Drop(TransitionBreakageReason::ClipDeleted, message, gone);
        }
    };
    if left.track != right.track {
        return Repair::Drop(
            TransitionBreakageReason::CrossTrack,
            "Transition removed: clips moved to different tracks",
            both(),
        );
    }
    let left_end = left.end();
    let meets = meet(left_end, right.from);
    if !meets && !overlap(left_end, right.from) {
        return Repair::Drop(
            TransitionBreakageReason::NotAdjacent,
            "Transition removed: clips no longer meet at the cut",
            both(),
        );
    }
    let (Some(left_layer), Some(right_layer)) = (left.visual, right.visual) else {
        return Repair::Drop(
            TransitionBreakageReason::InvalidType,
            "Transition removed: clip type does not support transitions",
            both(),
        );
    };
    if meets {
        let most = max_transition_frames(left_layer, right_layer, t.alignment, ctx);
        return if most <= 0 {
            Repair::Drop(
                TransitionBreakageReason::InsufficientHandle,
                "Transition removed: clips do not have enough handle for any duration",
                both(),
            )
        } else if t.duration_in_frames > most as f64 {
            Repair::Resize(most as f64)
        } else {
            Repair::Keep
        };
    }
    // An overlap under the transition, as older projects saved it.
    let (left_frames, right_frames) = (left.frames as f64, right.frames as f64);
    let overlap = (left_end - right.from) as f64;
    if overlap < t.duration_in_frames {
        let frames = overlap.floor().max(2.0);
        return if frames < left_frames && frames < right_frames {
            Repair::Resize(frames)
        } else {
            Repair::Drop(
                TransitionBreakageReason::InvalidDuration,
                "Transition removed: legacy overlap too small for any transition duration",
                both(),
            )
        };
    }
    if t.duration_in_frames >= left_frames || t.duration_in_frames >= right_frames {
        return Repair::Resize((left_frames.min(right_frames) - 1.0).max(2.0));
    }
    Repair::Keep
}

/// Moves the transitions at the end of each cut item to the piece that now ends there, then
/// repairs those of the `changed` items as the editor did: a transition whose clip is gone moves
/// to the clip that took its place, one longer than its clips' media past the cut allows
/// shortens, and one its clips can no longer hold goes, with the reason. Returns the transitions
/// as they were when any changed, and the ones removed.
fn repair_transitions(
    tl: &mut Timeline,
    tails: &HashMap<String, String>,
    remaps: &HashMap<String, String>,
    changed: &HashSet<&str>,
    force_drop: &HashSet<String>,
    ctx: Ctx<'_>,
) -> (Option<Vec<Transition>>, Vec<TransitionBreakage>) {
    let mut breakages = Vec::new();
    let next: Vec<Transition> = {
        fn joined<T: Kind>(item: &T) -> (&str, Joined<'_>) {
            let clip = Joined {
                track: item.track(),
                from: item.start(),
                frames: item.frames(),
                visual: None,
            };
            (item.id(), clip)
        }
        let layers = tl.layers.iter().map(|l| {
            let (id, mut clip) = joined(l);
            if matches!(
                l.content,
                Content::Video { .. } | Content::Image { .. } | Content::Composition { .. }
            ) {
                clip.visual = Some(l);
            }
            (id, clip)
        });
        let clips: HashMap<&str, Joined<'_>> = layers
            .chain(tl.masks.iter().map(joined))
            .chain(tl.controllers.iter().map(joined))
            .chain(tl.adjustments.iter().map(joined))
            .chain(tl.audio.iter().map(joined))
            .collect();
        // The clips a transition can join on each track, by start; a stable sort keeps the
        // timeline's order among clips that start together.
        let mut by_track: HashMap<&str, Vec<(&str, &Joined<'_>)>> = HashMap::new();
        for l in &tl.layers {
            if let Some(clip) = clips.get(l.id.as_str()).filter(|c| c.visual.is_some()) {
                by_track
                    .entry(clip.track)
                    .or_default()
                    .push((l.id.as_str(), clip));
            }
        }
        for clips in by_track.values_mut() {
            clips.sort_by_key(|(_, clip)| clip.from);
        }
        tl.transitions
            .iter()
            .filter_map(|t| {
                if force_drop.contains(&t.id) {
                    breakages.push(TransitionBreakage {
                        transition_id: t.id.clone(),
                        reason: TransitionBreakageReason::NotAdjacent,
                        message: "Transition removed: clips no longer meet at the cut".into(),
                        affected_clip_ids: vec![t.left_clip_id.clone(), t.right_clip_id.clone()],
                    });
                    return None;
                }
                let mut t = t.clone();
                let mut remapped = false;
                if let Some(target) = remaps.get(&t.left_clip_id) {
                    t.left_clip_id.clone_from(target);
                    remapped = true;
                }
                if let Some(target) = remaps.get(&t.right_clip_id) {
                    t.right_clip_id.clone_from(target);
                    remapped = true;
                }
                if remapped && t.left_clip_id == t.right_clip_id {
                    return None;
                }
                if let Some(tail) = tails.get(&t.left_clip_id) {
                    t.left_clip_id.clone_from(tail);
                }
                if !remapped
                    && !changed.contains(t.left_clip_id.as_str())
                    && !changed.contains(t.right_clip_id.as_str())
                {
                    return Some(t);
                }
                match repair(&t, &clips, &by_track, ctx) {
                    Repair::Keep => Some(t),
                    Repair::Resize(frames) => {
                        t.duration_in_frames = frames;
                        Some(t)
                    }
                    Repair::Rejoin { left: true, id } => {
                        t.left_clip_id = id;
                        Some(t)
                    }
                    Repair::Rejoin { left: false, id } => {
                        t.right_clip_id = id;
                        Some(t)
                    }
                    Repair::Drop(reason, message, affected_clip_ids) => {
                        breakages.push(TransitionBreakage {
                            transition_id: t.id.clone(),
                            reason,
                            message: message.to_owned(),
                            affected_clip_ids,
                        });
                        None
                    }
                }
            })
            .collect()
    };
    let before = (next != tl.transitions).then(|| std::mem::replace(&mut tl.transitions, next));
    (before, breakages)
}

/// Repairs the transitions of a cut made from source ranges as an editorial edit would: `before`
/// are the transitions as they were, `tails` maps each cut item to the piece that now ends where it
/// ended, and `changed` names the items the cut moved, split or removed. Returns the transitions
/// it removed.
pub(super) fn repair_cut_transitions(
    project: &mut Project,
    composition_id: Option<&str>,
    before: Vec<Transition>,
    tails: &HashMap<String, String>,
    changed: &HashSet<&str>,
) -> Result<Vec<TransitionBreakage>, SessionError> {
    let fps = match composition_id {
        Some(cid) => project
            .compositions
            .get(cid)
            .map(|c| c.fps)
            .ok_or_else(|| not_found(format!("composition `{cid}`")))?,
        None => project.fps,
    };
    let compositions: HashMap<String, (f64, i64)> = project
        .compositions
        .iter()
        .map(|(id, c)| (id.clone(), (c.fps, c.duration_in_frames)))
        .collect();
    let ctx = Ctx {
        rate: rate_of(fps, "the composition fps")?,
        fps,
        compositions: &compositions,
    };
    let tl = timeline_mut(project, composition_id)?;
    tl.transitions = before;
    let no_remaps = HashMap::new();
    let no_force = HashSet::new();
    let (_, breakages) = repair_transitions(tl, tails, &no_remaps, changed, &no_force, ctx);
    Ok(breakages)
}

/// Repairs transitions touching `changed_ids` after structural edits (`UpsertItems`, `MoveItems`,
/// `RemoveItems`), returning the prior transition list if any changed alongside removed breakages.
pub(super) fn repair_timeline_transitions(
    project: &mut Project,
    composition_id: Option<&str>,
    changed_ids: &[String],
) -> Result<(Option<Vec<Transition>>, Vec<TransitionBreakage>), SessionError> {
    if changed_ids.is_empty() {
        return Ok((None, Vec::new()));
    }
    let fps = match composition_id {
        Some(cid) => project
            .compositions
            .get(cid)
            .map(|c| c.fps)
            .ok_or_else(|| not_found(format!("composition `{cid}`")))?,
        None => project.fps,
    };
    let compositions: HashMap<String, (f64, i64)> = project
        .compositions
        .iter()
        .map(|(id, c)| (id.clone(), (c.fps, c.duration_in_frames)))
        .collect();
    let ctx = Ctx {
        rate: rate_of(fps, "the composition fps")?,
        fps,
        compositions: &compositions,
    };
    let tl = timeline_mut(project, composition_id)?;
    let no_tails = HashMap::new();
    let no_remaps = HashMap::new();
    let no_force = HashSet::new();
    let changed: HashSet<&str> = changed_ids.iter().map(String::as_str).collect();
    Ok(repair_transitions(
        tl, &no_tails, &no_remaps, &changed, &no_force, ctx,
    ))
}

/// Applies a planned draft to the timeline and returns its exact inverse, with the transitions
/// it removed.
fn commit(tl: &mut Timeline, draft: Draft<'_>, ctx: Ctx<'_>) -> (NleUndo, Vec<TransitionBreakage>) {
    let mut undo = NleUndo {
        join_merges: draft.join_merges,
        ..NleUndo::default()
    };
    for track in draft.new_tracks {
        undo.created_tracks.push(track.id.clone());
        tl.tracks.push(track);
    }
    let keyframes = planned_keyframes(tl, &draft.entries, &draft.keyframe_overrides);
    let tails = cut_tails(&draft.entries);
    let mut existing: HashMap<String, AnyItem> = HashMap::new();
    let mut created: Vec<(Option<String>, AnyItem)> = Vec::new();
    for entry in draft.entries {
        match entry.origin {
            Origin::Existing => {
                existing.insert(entry.item.id().to_owned(), entry.item);
            }
            Origin::SplitFrom(anchor) => created.push((Some(anchor), entry.item)),
            Origin::Fresh => created.push((None, entry.item)),
        }
    }
    let mut removed_ids = Vec::new();
    commit_kind::<Layer>(
        tl,
        &draft.tracks,
        &mut existing,
        &mut undo,
        &mut removed_ids,
    );
    commit_kind::<MaskLayer>(
        tl,
        &draft.tracks,
        &mut existing,
        &mut undo,
        &mut removed_ids,
    );
    commit_kind::<Controller>(
        tl,
        &draft.tracks,
        &mut existing,
        &mut undo,
        &mut removed_ids,
    );
    commit_kind::<AdjustmentLayer>(
        tl,
        &draft.tracks,
        &mut existing,
        &mut undo,
        &mut removed_ids,
    );
    commit_kind::<AudioItem>(
        tl,
        &draft.tracks,
        &mut existing,
        &mut undo,
        &mut removed_ids,
    );
    for id in &removed_ids {
        if let Some(keyframes) = tl.keyframes.remove(id) {
            undo.keyframes.push((id.clone(), Some(keyframes)));
        }
    }
    for (id, next) in keyframes {
        let before = match next {
            Some(next) => tl.keyframes.insert(id.clone(), next),
            None => tl.keyframes.remove(&id),
        };
        undo.keyframes.push((id, before));
    }
    let mut last_anchor: HashMap<String, String> = HashMap::new();
    for (anchor, item) in created {
        undo.report.touch(item.id(), &[(item.start(), item.end())]);
        let item_id = item.id().to_owned();
        undo.created.push(item_id.clone());
        if let Some(orig) = &anchor {
            undo.split_origins.push((orig.clone(), item_id.clone()));
        }
        let resolved_anchor = anchor.as_deref().map(|a| {
            last_anchor
                .get(a)
                .map(String::as_str)
                .unwrap_or(a)
                .to_owned()
        });
        let anchor_ref = resolved_anchor.as_deref();
        match item {
            AnyItem::Layer(l) => insert_after(tl, anchor_ref, *l),
            AnyItem::Mask(m) => insert_after(tl, anchor_ref, m),
            AnyItem::Controller(c) => insert_after(tl, anchor_ref, c),
            AnyItem::Adjustment(a) => insert_after(tl, anchor_ref, a),
            AnyItem::Audio(a) => insert_after(tl, anchor_ref, a),
        }
        if let Some(orig) = anchor {
            last_anchor.insert(orig, item_id);
        }
    }
    let changed: HashSet<&str> = undo.report.item_ids.iter().map(String::as_str).collect();
    let (transitions, breakages) = repair_transitions(
        tl,
        &tails,
        &draft.transition_remaps,
        &changed,
        &draft.remove_transitions,
        ctx,
    );
    undo.transitions = transitions;
    (undo, breakages)
}

// ---------------------------------------------------------------------------
// Session entry points
// ---------------------------------------------------------------------------

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let composition_id = cmd.composition_id().map(str::to_owned);
    let fps = match composition_id.as_deref() {
        Some(cid) => project
            .compositions
            .get(cid)
            .map(|c| c.fps)
            .ok_or_else(|| not_found(format!("composition `{cid}`")))?,
        None => project.fps,
    };
    let compositions: HashMap<String, (f64, i64)> = project
        .compositions
        .iter()
        .map(|(id, c)| (id.clone(), (c.fps, c.duration_in_frames)))
        .collect();
    let ctx = Ctx {
        rate: rate_of(fps, "the composition fps")?,
        fps,
        compositions: &compositions,
    };
    let tl = timeline_mut(project, composition_id.as_deref())?;
    let no_splits = BTreeMap::new();
    let draft = match cmd {
        Command::InsertEdit(args) => plan_edit(tl, EditMode::Insert, args, ctx)?,
        Command::OverwriteEdit(args) => plan_edit(tl, EditMode::Overwrite, args, ctx)?,
        Command::RippleTrim {
            item_id,
            edge,
            delta: frames,
            linked_item_ids,
            sync_locked_track_ids,
            locked_track_ids,
            split_ids,
            split_group_ids,
            media_durations,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let linked = effective_linked_items(tl, item_id, linked_item_ids, &locked, true);
            let sync_locked = effective_sync_locked_tracks(tl, sync_locked_track_ids, &locked, &[]);
            plan_ripple(
                tl,
                &RippleRequest {
                    item_id,
                    edge: *edge,
                    delta: *frames,
                    linked: &linked,
                    sync_locked: &sync_locked,
                    locked: &locked,
                    split_groups: split_group_ids.as_ref(),
                    media: media_durations,
                },
                ctx,
                IdAlloc::new(tl, split_ids),
            )?
        }
        Command::RollTrim {
            left_item_id,
            right_item_id,
            delta: frames,
            linked_edits,
            locked_track_ids,
            media_durations,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let owned_pairs =
                effective_roll_pairs(tl, left_item_id, right_item_id, linked_edits, &locked);
            let pairs: Vec<(&str, &str)> = owned_pairs
                .iter()
                .map(|(l, r)| (l.as_str(), r.as_str()))
                .collect();
            plan_roll(
                tl,
                &RollRequest {
                    pairs,
                    delta: *frames,
                    locked: &locked,
                    media: media_durations,
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::SlipTrim {
            item_id,
            delta: frames,
            linked_item_ids,
            locked_track_ids,
            media_durations,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let linked = effective_linked_items(tl, item_id, linked_item_ids, &locked, false);
            plan_slip(
                tl,
                &MemberRequest {
                    item_id,
                    delta: *frames,
                    linked: &linked,
                    locked: &locked,
                    media: media_durations,
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::SlideTrim {
            item_id,
            delta: frames,
            linked_item_ids,
            locked_track_ids,
            media_durations,
            origin_ids,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let linked = effective_linked_items(tl, item_id, linked_item_ids, &locked, true);
            let origins = effective_origin_ids(tl, origin_ids);
            plan_slide(
                tl,
                &MemberRequest {
                    item_id,
                    delta: *frames,
                    linked: &linked,
                    locked: &locked,
                    media: media_durations,
                },
                &origins,
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::SplitItems {
            cuts,
            locked_track_ids,
            split_group_ids,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            plan_split_items(
                tl,
                &SplitItemsRequest {
                    cuts,
                    locked: &locked,
                    split_groups: split_group_ids.as_ref(),
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::EdgeTrim {
            item_id,
            edge,
            delta: frames,
            linked_item_ids,
            locked_track_ids,
            break_transition_ids,
            attached_captions,
            media_durations,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let linked = match linked_item_ids {
                Some(explicit) => {
                    let mut out = Vec::with_capacity(explicit.len());
                    for id in explicit {
                        let track = item_track(tl, id)?;
                        if !locked.iter().any(|l| l == &track) {
                            out.push(id.clone());
                        }
                    }
                    out
                }
                None => effective_linked_items(tl, item_id, &[], &locked, true),
            };
            plan_edge_trim(
                tl,
                &EdgeTrimRequest {
                    item_id,
                    edge: *edge,
                    delta: *frames,
                    linked: &linked,
                    locked: &locked,
                    break_transitions: break_transition_ids,
                    attached_captions,
                    media: media_durations,
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::InsertFreezeFrame {
            item_id,
            frame,
            freeze_duration,
            freeze_item_id,
            right_item_id,
            media_id,
            source_width,
            source_height,
            locked_track_ids,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            editorial::plan_insert_freeze_frame(
                tl,
                &editorial::InsertFreezeFrameRequest {
                    item_id,
                    frame: *frame,
                    freeze_duration: *freeze_duration,
                    freeze_item_id,
                    right_item_id,
                    media_id,
                    source_width: *source_width,
                    source_height: *source_height,
                    locked: &locked,
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::JoinItems {
            groups,
            locked_track_ids,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            editorial::plan_join_items(tl, groups, &locked, ctx, IdAlloc::new(tl, &no_splits))?
        }
        Command::RateStretch {
            targets,
            ripple_mode,
            locked_track_ids,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            editorial::plan_rate_stretch(
                tl,
                targets,
                *ripple_mode,
                &locked,
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::SetSpeedCurve {
            item_id,
            keys,
            linked_item_ids,
            locked_track_ids,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let linked = match linked_item_ids {
                Some(explicit) => {
                    let mut out = Vec::with_capacity(explicit.len());
                    for id in explicit {
                        let track = item_track(tl, id)?;
                        if !locked.iter().any(|l| l == &track) {
                            out.push(id.clone());
                        }
                    }
                    out
                }
                None => effective_linked_items(tl, item_id, &[], &locked, true),
            };
            editorial::plan_set_speed_curve(
                tl,
                &editorial::SetSpeedCurveRequest {
                    item_id,
                    keys: keys.as_deref(),
                    linked: &linked,
                    locked: &locked,
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::RippleDeleteItems {
            item_ids,
            sync_locked_track_ids,
            locked_track_ids,
            linked_selection,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let sync_locked = effective_sync_locked_tracks(tl, sync_locked_track_ids, &locked, &[]);
            editorial::plan_ripple_delete_items(
                tl,
                &editorial::RippleDeleteItemsRequest {
                    item_ids,
                    sync_locked: &sync_locked,
                    locked: &locked,
                    linked_selection: *linked_selection,
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::CloseGap {
            track_id,
            frame,
            sync_locked_track_ids,
            locked_track_ids,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let sync_locked = effective_sync_locked_tracks(tl, sync_locked_track_ids, &locked, &[]);
            editorial::plan_close_gap(
                tl,
                &editorial::CloseGapRequest {
                    track_id,
                    frame: *frame,
                    sync_locked: &sync_locked,
                    locked: &locked,
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        other => {
            return Err(invalid(format!(
                "`{}` is not an editorial command",
                other.catalog_name()
            )));
        }
    };
    let (undo, breakages) = commit(tl, draft, ctx);
    recompute_timeline_derived(tl);
    undo.fill(delta);
    delta.transition_breakages = breakages;
    delta.split_origins = undo.split_origins.clone();
    Ok(InverseOp::RestoreNleEdit {
        composition_id,
        undo: Box::new(undo),
    })
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    let InverseOp::RestoreNleEdit {
        composition_id,
        undo,
    } = inv
    else {
        return Err(invalid("not an editorial inverse"));
    };
    let tl = timeline_mut(project, composition_id.as_deref())?;
    undo.restore(tl);
    recompute_timeline_derived(tl);
    let mut delta = SessionDelta {
        revision: 0,
        command: delta_command.to_owned(),
        composition_id: composition_id.clone(),
        changes: Vec::new(),
        affected_item_ids: Vec::new(),
        affected_frame_ranges: Vec::new(),
        transition_breakages: Vec::new(),
        split_origins: Vec::new(),
    };
    undo.fill(&mut delta);
    Ok(delta)
}
