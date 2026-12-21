use std::collections::{BTreeMap, HashMap, HashSet};

use num_traits::{Signed, Zero};

use super::draft::*;
use super::plans::MemberRequest;
use super::transitions::{meet, overlap, transition_handle};
use super::types::*;
use super::window::*;
use crate::commands::SessionError;
use crate::project::{Content, Layer, Project, Timeline};
use crate::time::{Fraction, rate_ratio};
use crate::transitions::Transition;

pub(super) struct SlideParts {
    pub(super) member: String,
    pub(super) left: Option<String>,
    pub(super) right: Option<String>,
}

pub(super) struct SlidePlan<'a> {
    pub(super) draft: Draft<'a>,
    pub(super) parts: Vec<SlideParts>,
    pub(super) lo: i64,
    pub(super) hi: i64,
}

pub(super) enum SlideClampStop {
    Range,
    Transition,
    Keyframe,
}

pub(super) fn prepare_slide<'a>(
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
pub(super) fn clamp_slide_delta(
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
/// keyframe clamping as `slideTrim`. An empty list infers stored links. Pass only the anchor
/// in the explicit member list to preview a solo slide (`linked_selection: false`).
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

pub(super) fn plan_slide<'a>(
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
pub(super) fn last_valid(requested: i64, zero_first: bool, valid: impl Fn(i64) -> bool) -> i64 {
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
pub(super) struct StoredWindow<'a> {
    /// The media, or the composition, it shows.
    pub(super) source: &'a str,
    pub(super) start: f64,
    /// The source frame after its last. `None` for a video that stores no `sourceEnd`; the
    /// session keeps no end for audio items and composition clips, so theirs is where their
    /// last frame reaches.
    pub(super) end: Option<f64>,
    pub(super) speed: f64,
    pub(super) reversed: bool,
}

pub(super) fn stored_window<'a>(item: &'a AnyItem, ctx: Ctx<'_>) -> Option<StoredWindow<'a>> {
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
pub(super) fn through_edit(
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
pub(super) fn slide_slips(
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
pub(super) fn transition_layer(item: &AnyItem) -> Option<&Layer> {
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
pub(super) fn transition_fits(
    t: &Transition,
    left: &AnyItem,
    right: &AnyItem,
    ctx: Ctx<'_>,
) -> bool {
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
pub(super) fn slide_keeps_transitions(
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
pub(super) fn in_transition_region(
    frame: f64,
    id: &str,
    frames: f64,
    transitions: &[Transition],
) -> bool {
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
pub(super) fn slide_keeps_keyframes(
    tl: &Timeline,
    draft: &Draft<'_>,
    parts: &[SlideParts],
    d: i64,
) -> bool {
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
