use std::collections::{BTreeMap, HashMap};

use num_traits::{Signed, ToPrimitive};
use serde::{Deserialize, Serialize};

use crate::commands::SessionError;
use crate::time::{Fraction, Rate, exact_speed, fraction_to_f64, to_rate};

/// Largest frame number or delta an editorial command accepts (about 297 years at 30 fps).
pub(super) const FRAME_LIMIT: i64 = 1 << 48;
/// Speed range the project reader keeps for audio items; fit-to-fill stays inside it.
pub(super) const MIN_SPEED: f64 = 0.1;
pub(super) const MAX_SPEED: f64 = 16.0;
/// Tolerance for the `f64` source positions of audio items.
pub(super) const EPS: f64 = 1e-9;
/// Largest denominator of a stored source frame offset: its terms stay exact as doubles.
pub(super) const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;
/// Fade defaults of the project reader (`audioFade*`, `audioFade*Curve`, `audioFade*CurveX`).
pub(super) const NO_FADE: (f64, f64, f64) = (0.0, 0.0, 0.52);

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

pub(super) fn default_true() -> bool {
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

/// One cut in a [`crate::commands::Command::SplitItems`] batch: splits `item_id` at timeline `frame`,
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

/// A caption text item clipped to the bounds of `clip_id` when [`crate::commands::Command::EdgeTrim`] shrinks it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachedCaption {
    #[serde(alias = "caption_id")]
    pub caption_id: String,
    #[serde(alias = "clip_id")]
    pub clip_id: String,
}

pub(super) fn invalid(reason: impl Into<String>) -> SessionError {
    SessionError::Invalid {
        reason: reason.into(),
    }
}

pub(super) fn not_found(what: impl Into<String>) -> SessionError {
    SessionError::NotFound { what: what.into() }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Ctx<'c> {
    pub(super) rate: Rate,
    pub(super) fps: f64,
    /// The frame rate and length in frames of every composition of the project, by id.
    pub(super) compositions: &'c HashMap<String, (f64, i64)>,
}

impl Ctx<'_> {
    /// The rate a composition clip or a composition's sound counts its source frames in, as the
    /// renderer and the mixer read it: its own `sourceFps`, else the composition's rate.
    pub(super) fn inner_fps(&self, source_fps: Option<f64>, composition: &str) -> f64 {
        source_fps
            .or_else(|| self.compositions.get(composition).map(|c| c.0))
            .unwrap_or(self.fps)
    }
}

pub(super) fn rate_of(fps: f64, what: &str) -> Result<Rate, SessionError> {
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

pub(super) fn frac(n: i64) -> Fraction {
    Fraction::integer(n)
}

/// `a / b` for a non-zero `b`.
pub(super) fn frac_div(a: &Fraction, b: &Fraction) -> Fraction {
    Fraction::new(&a.num * &b.den, &a.den * &b.num)
}

pub(super) fn floor_i64(value: &Fraction) -> Result<i64, SessionError> {
    value
        .floor()
        .to_i64()
        .ok_or_else(|| invalid("frame value overflows i64"))
}

pub(super) fn ceil_i64(value: &Fraction) -> Result<i64, SessionError> {
    value
        .ceil()
        .to_i64()
        .ok_or_else(|| invalid("frame value overflows i64"))
}

pub(super) fn known_length(duration: Option<f64>) -> Option<i64> {
    duration
        .filter(|d| d.is_finite() && *d >= 1.0)
        .map(|d| d.floor() as i64)
}

pub(super) fn check_delta(delta: i64, what: &str) -> Result<(), SessionError> {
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

pub(super) fn check_media(media: &BTreeMap<String, f64>) -> Result<(), SessionError> {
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
pub(super) fn clamp_delta(
    requested: i64,
    lo: i64,
    hi: i64,
    what: &str,
) -> Result<i64, SessionError> {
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
pub(super) struct EditPoints {
    pub source_in: Option<i64>,
    pub source_out: Option<i64>,
    pub record_in: Option<i64>,
    pub record_out: Option<i64>,
}

/// What the resolver needs to know about the media.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct EditMedia {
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
pub(super) struct ResolvedEdit {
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
pub(super) fn resolve_edit_points(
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
