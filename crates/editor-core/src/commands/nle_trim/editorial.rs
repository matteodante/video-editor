use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::{draft::*, plans::is_in_transition_overlap, types::*, window::*};
use crate::keyframes::ItemKeyframes;
use crate::project::{AutoOrientMode, Content, Layer, Timeline, Transform3D};
use crate::time::{fraction_to_f64, rate_ratio, timeline_to_source_frames, to_rate};
use crate::timeline::position::clip_source_base;
use crate::timeline::speed::{SpeedCurve, SpeedKey};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateStretchTarget {
    #[serde(alias = "item_id")]
    pub item_id: String,
    #[serde(alias = "new_from")]
    pub new_from: i64,
    #[serde(alias = "new_duration")]
    pub new_duration: i64,
    #[serde(alias = "new_speed")]
    pub new_speed: f64,
    #[serde(default, alias = "linked_item_ids")]
    pub linked_item_ids: Option<Vec<String>>,
    #[serde(default, alias = "keep_speed_curve")]
    pub keep_speed_curve: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RateStretchRippleMode {
    #[default]
    Always,
    GrowthOnly,
    OverlapOnly,
    None,
}

pub(super) struct InsertFreezeFrameRequest<'a> {
    pub item_id: &'a str,
    pub frame: i64,
    pub freeze_duration: i64,
    pub freeze_item_id: &'a str,
    pub right_item_id: &'a str,
    pub media_id: &'a str,
    pub source_width: Option<u32>,
    pub source_height: Option<u32>,
    pub locked: &'a [String],
}

pub(super) struct SetSpeedCurveRequest<'a> {
    pub item_id: &'a str,
    pub keys: Option<&'a [SpeedKey]>,
    pub linked: &'a [String],
    pub locked: &'a [String],
}

pub(super) struct RippleDeleteItemsRequest<'a> {
    pub item_ids: &'a [String],
    pub sync_locked: &'a [String],
    pub locked: &'a [String],
    pub linked_selection: bool,
}

pub(super) struct CloseGapRequest<'a> {
    pub track_id: &'a str,
    pub frame: i64,
    pub sync_locked: &'a [String],
    pub locked: &'a [String],
}

fn check_frame_value(frame: i64, what: &str) -> Result<(), SessionError> {
    if !(0..=FRAME_LIMIT).contains(&frame) {
        return Err(invalid(format!("{what} {frame} is out of range")));
    }
    Ok(())
}

fn check_duration_value(duration: i64, what: &str) -> Result<(), SessionError> {
    if !(1..=FRAME_LIMIT).contains(&duration) {
        return Err(invalid(format!("{what} {duration} must be at least 1")));
    }
    Ok(())
}

fn calculate_speed(
    source_span: f64,
    duration_frames: i64,
    source_fps: f64,
    timeline_fps: f64,
) -> f64 {
    let valid_src = if source_fps.is_finite() && source_fps > 0.0 {
        source_fps
    } else {
        timeline_fps
    };
    let (src_rate, tl_rate) = (to_rate(valid_src), to_rate(timeline_fps));
    let denom = duration_frames as f64 * src_rate.num as f64 * tl_rate.den as f64;
    if denom <= 0.0 {
        return 1.0;
    }
    (source_span * src_rate.den as f64 * tl_rate.num as f64) / denom
}

fn clamp_stretch_speed(speed: f64) -> f64 {
    ((speed.clamp(MIN_SPEED, MAX_SPEED) * 100.0).round()) / 100.0
}

pub(in crate::commands) fn scale_item_keyframes(
    keyframes: &ItemKeyframes,
    old_duration: i64,
    new_duration: i64,
) -> ItemKeyframes {
    if old_duration <= 0 || new_duration <= 0 || old_duration == new_duration {
        return keyframes.clone();
    }
    let scale_factor = new_duration as f64 / old_duration as f64;
    let mut scaled = keyframes.clone();
    for lane in &mut scaled.lanes {
        let mut by_frame: BTreeMap<i64, crate::keyframes::UnifiedKeyframe> = BTreeMap::new();
        for kf in &lane.keyframes {
            let next_frame = (kf.frame * scale_factor).round();
            let mut copy = kf.clone();
            copy.frame = next_frame;
            by_frame.insert(next_frame as i64, copy);
        }
        lane.keyframes = by_frame.into_values().collect();
    }
    scaled
}

fn merge_item_keyframes(
    tl: &Timeline,
    primary_id: &str,
    parts: &[(String, i64)],
) -> Option<ItemKeyframes> {
    let primary_existing = tl.keyframes.get(primary_id);
    let mut merged_lanes: Vec<crate::keyframes::KeyframeLane> = Vec::new();
    for (index, (part_id, frame_offset)) in parts.iter().enumerate() {
        let Some(part_kf) = tl.keyframes.get(part_id) else {
            continue;
        };
        for lane in &part_kf.lanes {
            let existing = merged_lanes
                .iter_mut()
                .find(|l| l.property == lane.property);
            let target_lane = if let Some(found) = existing {
                found
            } else {
                merged_lanes.push(crate::keyframes::KeyframeLane {
                    property: lane.property.clone(),
                    keyframes: Vec::new(),
                });
                let Some(lane) = merged_lanes.last_mut() else {
                    continue;
                };
                lane
            };
            for kf in &lane.keyframes {
                // Splits retain hidden copies for interpolation. Only the piece covering a
                // frame owns its edits. Keep the outside handles of the first and last pieces.
                let shifted_frame = kf.frame + *frame_offset as f64;
                if (index > 0 && kf.frame < 0.0)
                    || parts
                        .get(index + 1)
                        .is_some_and(|(_, next)| shifted_frame >= *next as f64)
                {
                    continue;
                }
                let mut shifted = kf.clone();
                shifted.frame = shifted_frame;
                target_lane.keyframes.push(shifted);
            }
        }
    }
    merged_lanes.retain(|lane| !lane.keyframes.is_empty());
    let links = primary_existing
        .map(|k| k.links.clone())
        .unwrap_or_default();
    let expressions = primary_existing
        .map(|k| k.expressions.clone())
        .unwrap_or_default();
    let controls = primary_existing
        .map(|k| k.controls.clone())
        .unwrap_or_default();
    if merged_lanes.is_empty() && links.is_empty() && expressions.is_empty() && controls.is_empty()
    {
        return None;
    }
    for lane in &mut merged_lanes {
        lane.keyframes.sort_by(|a, b| a.frame.total_cmp(&b.frame));
    }
    Some(ItemKeyframes {
        lanes: merged_lanes,
        links,
        expressions,
        controls,
    })
}

fn item_kind_tag(item: &AnyItem) -> u8 {
    match item {
        AnyItem::Layer(l) => match &l.content {
            Content::Image { .. } => 1,
            Content::Composition { .. } => 2,
            Content::Text(_) => 3,
            Content::Lottie { .. } => 4,
            Content::Video { .. } => 5,
            Content::Shape(_) => 6,
            Content::Subtitle(_) => 7,
            Content::GltfModel(_) => 8,
            Content::Null => 9,
        },
        AnyItem::Mask(_) => 10,
        AnyItem::Controller(_) => 11,
        AnyItem::Adjustment(_) => 12,
        AnyItem::Audio(_) => 13,
    }
}

fn is_rate_stretchable(item: &AnyItem) -> bool {
    match item {
        AnyItem::Audio(_) => true,
        AnyItem::Layer(l) => matches!(
            l.content,
            Content::Video { .. } | Content::Composition { .. } | Content::Image { .. }
        ),
        _ => false,
    }
}

fn all_unlocked_tracks(tl: &Timeline, locked: &[String]) -> BTreeSet<String> {
    let mut tracks: BTreeSet<String> = tl
        .tracks
        .iter()
        .filter(|t| !locked.iter().any(|l| l == &t.id))
        .map(|t| t.id.clone())
        .collect();
    for l in &tl.layers {
        if !locked.iter().any(|x| x == &l.track_id) {
            tracks.insert(l.track_id.clone());
        }
    }
    for a in &tl.audio {
        if !locked.iter().any(|x| x == &a.track_id) {
            tracks.insert(a.track_id.clone());
        }
    }
    for m in &tl.masks {
        if !locked.iter().any(|x| x == &m.track_id) {
            tracks.insert(m.track_id.clone());
        }
    }
    for c in &tl.controllers {
        if !locked.iter().any(|x| x == &c.track_id) {
            tracks.insert(c.track_id.clone());
        }
    }
    for a in &tl.adjustments {
        if !locked.iter().any(|x| x == &a.track_id) {
            tracks.insert(a.track_id.clone());
        }
    }
    tracks
}

fn expand_linked_in_timeline(
    tl: &Timeline,
    ids: &[String],
    locked: &[String],
    linked_selection: bool,
) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut groups: HashSet<String> = HashSet::new();
    for id in ids {
        if let Some((_, track, _, _)) = item_meta(tl, id)
            && !locked.iter().any(|l| l == track)
            && seen.insert(id.clone())
        {
            result.push(id.clone());
            if linked_selection && let Some(group) = item_link_group(tl, id) {
                groups.insert(group.to_owned());
            }
        }
    }
    if linked_selection && !groups.is_empty() {
        for l in &tl.layers {
            if let Some(g) = l.linked_group_id.as_deref()
                && groups.contains(g)
                && !locked.iter().any(|x| x == &l.track_id)
                && seen.insert(l.id.clone())
            {
                result.push(l.id.clone());
            }
        }
        for a in &tl.audio {
            if let Some(g) = a.linked_group_id.as_deref()
                && groups.contains(g)
                && !locked.iter().any(|x| x == &a.track_id)
                && seen.insert(a.id.clone())
            {
                result.push(a.id.clone());
            }
        }
    }
    // Expand attached captions (`captionSource.clipId`) targeting any item in `seen`.
    let base_ids: HashSet<String> = seen.clone();
    for l in &tl.layers {
        if let Content::Text(ts) = &l.content
            && let Some(cs) = &ts.caption_source
            && base_ids.contains(&cs.clip_id)
            && !locked.iter().any(|x| x == &l.track_id)
            && seen.insert(l.id.clone())
        {
            result.push(l.id.clone());
        }
    }
    result
}

/// Relinks right halves of split linked groups into fresh groups per cut frame and unlinks any
/// lone half whose original group partner was not split.
fn relink_or_unlink_split_halves(draft: &mut Draft<'_>, tl: &Timeline) -> Result<(), SessionError> {
    let mut orig_group_member_counts: HashMap<&str, usize> = HashMap::new();
    for l in &tl.layers {
        if let Some(g) = l.linked_group_id.as_deref() {
            *orig_group_member_counts.entry(g).or_insert(0) += 1;
        }
    }
    for a in &tl.audio {
        if let Some(g) = a.linked_group_id.as_deref() {
            *orig_group_member_counts.entry(g).or_insert(0) += 1;
        }
    }
    let mut parent_by_child: HashMap<String, String> = HashMap::new();
    for entry in &draft.entries {
        if let Origin::SplitFrom(src) = &entry.origin {
            parent_by_child.insert(entry.item.id().to_owned(), src.clone());
        }
    }
    let root_of = |mut id: String| -> String {
        let mut hops = 0usize;
        while let Some(parent) = parent_by_child.get(&id) {
            if hops > parent_by_child.len() {
                break;
            }
            id = parent.clone();
            hops += 1;
        }
        id
    };
    let mut split_sources_by_group: HashMap<String, HashSet<String>> = HashMap::new();
    for entry in &draft.entries {
        if let Origin::SplitFrom(src) = &entry.origin
            && let Some(g) = entry.item.link()
        {
            split_sources_by_group
                .entry(g.to_owned())
                .or_default()
                .insert(root_of(src.clone()));
        }
    }
    draft.relink_split_halves(tl, None)?;
    for (group, srcs) in split_sources_by_group {
        let orig_members = orig_group_member_counts
            .get(group.as_str())
            .copied()
            .unwrap_or(0);
        if orig_members > 1 && srcs.len() == 1 {
            for src in &srcs {
                if let Ok(item) = draft.item_mut(src) {
                    item.set_link(None);
                }
                for entry in &mut draft.entries {
                    if let Origin::SplitFrom(s) = &entry.origin
                        && root_of(s.clone()) == *src
                    {
                        entry.item.set_link(None);
                    }
                }
            }
        }
    }
    Ok(())
}

fn item_link_group<'a>(tl: &'a Timeline, id: &str) -> Option<&'a str> {
    if let Some(l) = tl.layers.iter().find(|l| l.id == id) {
        return l.linked_group_id.as_deref();
    }
    if let Some(a) = tl.audio.iter().find(|a| a.id == id) {
        return a.linked_group_id.as_deref();
    }
    None
}

pub(super) fn plan_insert_freeze_frame<'a>(
    tl: &Timeline,
    req: &InsertFreezeFrameRequest<'_>,
    ctx: Ctx<'a>,
    ids: IdAlloc<'a>,
) -> Result<Draft<'a>, SessionError> {
    check_frame_value(req.frame, "freeze frame")?;
    check_duration_value(req.freeze_duration, "freezeDuration")?;
    if req.freeze_item_id.is_empty() || req.right_item_id.is_empty() {
        return Err(invalid("insertFreezeFrame requires non-empty item ids"));
    }
    if req.freeze_item_id == req.right_item_id {
        return Err(invalid("freeze_item_id and right_item_id must be distinct"));
    }
    if req.media_id.is_empty() {
        return Err(invalid("insertFreezeFrame requires non-empty media_id"));
    }
    let layer = tl
        .layers
        .iter()
        .find(|l| l.id == req.item_id)
        .ok_or_else(|| not_found(format!("item `{}`", req.item_id)))?;
    if !matches!(layer.content, Content::Video { .. }) {
        return Err(invalid(format!(
            "item `{}` is not a video clip",
            req.item_id
        )));
    }
    if req.locked.iter().any(|l| l == &layer.track_id) {
        return Err(invalid(format!("track `{}` is locked", layer.track_id)));
    }
    let from = layer.from;
    let end = layer.from + layer.duration_in_frames;
    if req.frame <= from || req.frame >= end {
        return Err(invalid(format!(
            "freeze frame {} is outside item `{}` ({from}, {end})",
            req.frame, req.item_id
        )));
    }
    if is_in_transition_overlap(tl, req.item_id, req.frame - from, end - from) {
        return Err(invalid(format!(
            "cannot insert freeze frame inside a transition zone of item `{}`",
            req.item_id
        )));
    }
    let track_id = layer.track_id.clone();
    let copied_transform = layer.transform;

    let mut downstream_ids: HashSet<String> = HashSet::new();
    for l in &tl.layers {
        if l.track_id == track_id && l.id != req.item_id && l.from > req.frame {
            downstream_ids.insert(l.id.clone());
        }
    }
    for m in &tl.masks {
        if m.track_id == track_id && m.from > req.frame {
            downstream_ids.insert(m.id.clone());
        }
    }
    for c in &tl.controllers {
        if c.track_id == track_id && c.from > req.frame {
            downstream_ids.insert(c.id.clone());
        }
    }
    for a in &tl.adjustments {
        if a.track_id == track_id && a.from > req.frame {
            downstream_ids.insert(a.id.clone());
        }
    }
    for a in &tl.audio {
        if a.track_id == track_id && a.from > req.frame {
            downstream_ids.insert(a.id.clone());
        }
    }

    let mut tracks = BTreeSet::new();
    tracks.insert(track_id.clone());
    for l in &tl.layers {
        if let Content::Text(ts) = &l.content
            && let Some(cs) = &ts.caption_source
            && (cs.clip_id == req.item_id || downstream_ids.contains(&cs.clip_id))
            && !req.locked.iter().any(|lk| lk == &l.track_id)
        {
            tracks.insert(l.track_id.clone());
        }
    }
    let mut draft = Draft::load(tl, tracks, ctx, ids);
    draft.ids.reserve(req.freeze_item_id)?;

    let split_index = draft.position(req.item_id)?;
    draft.split_at_with_id(split_index, req.frame, Some(req.right_item_id))?;

    for entry in &mut draft.entries {
        if let AnyItem::Layer(l) = &mut entry.item
            && let Content::Text(ts) = &mut l.content
            && let Some(cs) = &mut ts.caption_source
        {
            if cs.clip_id == req.item_id && l.from >= req.frame {
                cs.clip_id = req.right_item_id.to_owned();
                l.from = l.from.saturating_add(req.freeze_duration);
                continue;
            }
            if downstream_ids.contains(&cs.clip_id) {
                l.from = l.from.saturating_add(req.freeze_duration);
                continue;
            }
        }
        if entry.item.track() != track_id {
            continue;
        }
        let id = entry.item.id();
        if id == req.item_id {
            continue;
        }
        if id == req.right_item_id || entry.item.start() > req.frame {
            let next_from = entry.item.start().saturating_add(req.freeze_duration);
            entry.item.set_start(next_from);
        }
    }

    let source_size = match (req.source_width, req.source_height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => Some((w as f64, h as f64)),
        _ => None,
    };
    let freeze_layer = Layer {
        id: req.freeze_item_id.to_owned(),
        track_id,
        from: req.frame,
        duration_in_frames: req.freeze_duration,
        content: Content::Image {
            media_id: req.media_id.to_owned(),
            speed: None,
            fit: None,
        },
        source_size,
        transform: copied_transform,
        transform_3d: Transform3D::default(),
        material_3d: None,
        collapse_transformations: false,
        crop: None,
        blend_mode: 0,
        effects: Vec::new(),
        layer_styles: Vec::new(),
        is_guide: false,
        enabled: true,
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
        metadata: None,
        track_matte: None,
        control_overrides: BTreeMap::new(),
        linked_group_id: None,
        origin_id: None,
    };
    draft.entries.push(Entry {
        item: AnyItem::Layer(Box::new(freeze_layer)),
        origin: Origin::Fresh,
        piece_of: None,
        shift: 0,
    });
    relink_or_unlink_split_halves(&mut draft, tl)?;
    Ok(draft)
}

pub(super) fn plan_join_items<'a>(
    tl: &Timeline,
    groups: &[Vec<String>],
    locked: &[String],
    ctx: Ctx<'a>,
    ids: IdAlloc<'a>,
) -> Result<Draft<'a>, SessionError> {
    if groups.is_empty() {
        return Err(invalid("joinItems requires at least one group"));
    }
    let mut seen: HashSet<&str> = HashSet::new();
    let mut tracks: BTreeSet<String> = BTreeSet::new();
    for group in groups {
        if group.len() < 2 {
            return Err(invalid("each join group requires at least two items"));
        }
        let mut group_track: Option<String> = None;
        for id in group {
            if !seen.insert(id.as_str()) {
                return Err(invalid(format!("duplicate item `{id}` in joinItems")));
            }
            let (_, track, _, _) =
                item_meta(tl, id).ok_or_else(|| not_found(format!("item `{id}`")))?;
            if locked.iter().any(|l| l == track) {
                return Err(invalid(format!("track `{track}` is locked")));
            }
            match &group_track {
                None => group_track = Some(track.to_owned()),
                Some(t) if t != track => {
                    return Err(invalid(format!(
                        "join group items must be on the same track (`{t}` vs `{track}`)"
                    )));
                }
                _ => {}
            }
            tracks.insert(track.to_owned());
        }
    }

    let joined_ids: HashSet<&str> = groups.iter().flatten().map(String::as_str).collect();
    for l in &tl.layers {
        if let Content::Text(ts) = &l.content
            && let Some(cs) = &ts.caption_source
            && joined_ids.contains(cs.clip_id.as_str())
            && !locked.iter().any(|lk| lk == &l.track_id)
        {
            tracks.insert(l.track_id.clone());
        }
    }

    let mut draft = Draft::load(tl, tracks, ctx, ids);
    for group in groups {
        let mut sorted: Vec<(i64, String)> = Vec::with_capacity(group.len());
        let mut expected_kind: Option<u8> = None;
        for id in group {
            let item = draft.item(id)?;
            let tag = item_kind_tag(item);
            match expected_kind {
                None => expected_kind = Some(tag),
                Some(k) if k != tag => {
                    return Err(invalid(format!(
                        "join group items must share the same type (`{id}`)"
                    )));
                }
                _ => {}
            }
            sorted.push((item.start(), id.clone()));
        }
        sorted.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

        let Some((first_from, primary_id)) = sorted.first().cloned() else {
            continue;
        };
        let Some((_, last_id)) = sorted.last().cloned() else {
            continue;
        };
        // Validate pairwise contiguity, matching media/composition, direction, and origin lineage.
        for pair in sorted.windows(2) {
            let left = draft.item(&pair[0].1)?;
            let right = draft.item(&pair[1].1)?;
            if (left.end() - right.start()).abs() > 1 {
                return Err(invalid(format!(
                    "join items `{}` and `{}` are not adjacent on the timeline",
                    pair[0].1, pair[1].1
                )));
            }
            match (left, right) {
                (AnyItem::Layer(l), AnyItem::Layer(r)) => {
                    if l.origin_id != r.origin_id {
                        return Err(invalid(format!(
                            "join items `{}` and `{}` come from different takes",
                            l.id, r.id
                        )));
                    }
                    match (&l.content, &r.content) {
                        (
                            Content::Video {
                                media_id: lm,
                                clip: lc,
                                ..
                            },
                            Content::Video {
                                media_id: rm,
                                clip: rc,
                                ..
                            },
                        ) => {
                            if lm != rm {
                                return Err(invalid(format!(
                                    "join video items `{}` and `{}` use different media",
                                    l.id, r.id
                                )));
                            }
                            if lc.timing.reversed != rc.timing.reversed {
                                return Err(invalid(format!(
                                    "join video items `{}` and `{}` have opposite playback directions",
                                    l.id, r.id
                                )));
                            }
                            let l_speed = lc.timing.speed.unwrap_or(1.0);
                            let r_speed = rc.timing.speed.unwrap_or(1.0);
                            if lc.timing.speed_curve.is_none()
                                && rc.timing.speed_curve.is_none()
                                && (l_speed - r_speed).abs() > 1e-6
                            {
                                return Err(invalid(format!(
                                    "join video items `{}` and `{}` have different speeds",
                                    l.id, r.id
                                )));
                            }
                            let l_win = video_window(lc, ctx.rate, &l.id)?;
                            let r_win = video_window(rc, ctx.rate, &r.id)?;
                            let l_boundary = if lc.timing.reversed {
                                l_win
                                    .anchor
                                    .sub(&l_win.step_at(0).mul(&frac(l.duration_in_frames)))
                            } else {
                                l_win.start_after(l.duration_in_frames)
                            };
                            let contiguous =
                                fraction_to_f64(&l_boundary.sub(&r_win.anchor)).abs() <= 0.5;
                            if !contiguous {
                                return Err(invalid(format!(
                                    "join video items `{}` and `{}` are not source-contiguous",
                                    l.id, r.id
                                )));
                            }
                        }
                        (
                            Content::Image { media_id: lm, .. },
                            Content::Image { media_id: rm, .. },
                        ) if lm != rm => {
                            return Err(invalid(format!(
                                "join image items `{}` and `{}` use different media",
                                l.id, r.id
                            )));
                        }
                        (
                            Content::Composition {
                                id: lc,
                                source_start: ls,
                                speed: lsp,
                                ..
                            },
                            Content::Composition {
                                id: rc,
                                source_start: rs,
                                speed: rsp,
                                ..
                            },
                        ) => {
                            if lc != rc {
                                return Err(invalid(format!(
                                    "join composition items `{}` and `{}` reference different compositions",
                                    l.id, r.id
                                )));
                            }
                            if (*lsp - *rsp).abs() > 1e-6 {
                                return Err(invalid(format!(
                                    "join composition items `{}` and `{}` have different speeds",
                                    l.id, r.id
                                )));
                            }
                            let expected_rs = ls.saturating_add(composition_frames(
                                l,
                                l.duration_in_frames,
                                ctx,
                            )?);
                            if (expected_rs - *rs).abs() > 1 {
                                return Err(invalid(format!(
                                    "join composition items `{}` and `{}` are not source-contiguous",
                                    l.id, r.id
                                )));
                            }
                        }
                        _ => {}
                    }
                }
                (AnyItem::Audio(l), AnyItem::Audio(r)) => {
                    if l.origin_id != r.origin_id {
                        return Err(invalid(format!(
                            "join audio items `{}` and `{}` come from different takes",
                            l.id, r.id
                        )));
                    }
                    if l.media_id != r.media_id || l.composition_id != r.composition_id {
                        return Err(invalid(format!(
                            "join audio items `{}` and `{}` use different media",
                            l.id, r.id
                        )));
                    }
                    if l.is_reversed != r.is_reversed {
                        return Err(invalid(format!(
                            "join audio items `{}` and `{}` have opposite playback directions",
                            l.id, r.id
                        )));
                    }
                    if (l.speed - r.speed).abs() > 1e-6 {
                        return Err(invalid(format!(
                            "join audio items `{}` and `{}` have different speeds",
                            l.id, r.id
                        )));
                    }
                    let l_fps = l.source_fps.unwrap_or(ctx.fps);
                    let r_fps = r.source_fps.unwrap_or(ctx.fps);
                    let ratio_l = if ctx.fps > 0.0 { l_fps / ctx.fps } else { 1.0 };
                    let ratio_r = if ctx.fps > 0.0 { r_fps / ctx.fps } else { 1.0 };
                    let contiguous = if l.is_reversed {
                        let r_end = r.source_start_exact
                            + (r.duration_in_frames as f64) * r.speed * ratio_r;
                        (l.source_start_exact - r_end).abs() <= 0.5
                    } else {
                        let l_end = l.source_start_exact
                            + (l.duration_in_frames as f64) * l.speed * ratio_l;
                        (l_end - r.source_start_exact).abs() <= 0.5
                    };
                    if !contiguous {
                        return Err(invalid(format!(
                            "join audio items `{}` and `{}` are not source-contiguous",
                            l.id, r.id
                        )));
                    }
                }
                _ => {}
            }
        }
        let last_end = draft.item(&last_id)?.end();
        let total_duration = (last_end - first_from).max(1);

        let parts_offsets: Vec<(String, i64)> = sorted
            .iter()
            .map(|(from, id)| (id.clone(), *from - first_from))
            .collect();
        let merged_kf = merge_item_keyframes(tl, &primary_id, &parts_offsets);
        if tl.keyframes.get(&primary_id) != merged_kf.as_ref() {
            draft
                .keyframe_overrides
                .insert(primary_id.clone(), merged_kf);
        }

        struct JoinedVideoInfo {
            reversed: bool,
            last_source_start: Option<f64>,
            last_source_end: Option<f64>,
            last_fade_out_seconds: f64,
            last_audio_fade_out: (f64, f64, f64),
            curve: Option<SpeedCurve>,
            merged_shadow_pieces: Vec<crate::project::ShadowPiece>,
            merged_shadow_ranges: Vec<crate::project::ShadowRange>,
        }
        let joined_video_update: Option<JoinedVideoInfo> = if let AnyItem::Layer(first_layer) =
            draft.item(&primary_id)?
            && let Content::Video {
                clip: first_clip, ..
            } = &first_layer.content
        {
            let reversed = first_clip.timing.reversed;
            let (last_source_start, last_source_end, last_fade_out_seconds, last_audio_fade_out) =
                if let AnyItem::Layer(last_layer) = draft.item(&last_id)?
                    && let Content::Video {
                        clip,
                        embedded_audio,
                        ..
                    } = &last_layer.content
                {
                    (
                        clip.timing.source_start,
                        clip.timing.source_end,
                        last_layer.fade_out_seconds,
                        embedded_audio.fade_out,
                    )
                } else {
                    (None, None, 0.0, (0.0, 0.0, 0.0))
                };
            let mut owned_parts: Vec<(i64, i64, f64, Option<SpeedCurve>)> =
                Vec::with_capacity(sorted.len());
            let mut merged_shadow_pieces: Vec<crate::project::ShadowPiece> = Vec::new();
            let mut merged_shadow_ranges: Vec<crate::project::ShadowRange> = Vec::new();
            for (from, id) in &sorted {
                if let AnyItem::Layer(l) = draft.item(id)?
                    && let Content::Video {
                        clip,
                        shadow_pieces,
                        shadow_ranges,
                        ..
                    } = &l.content
                {
                    owned_parts.push((
                        *from,
                        l.duration_in_frames,
                        clip.timing.speed.unwrap_or(1.0),
                        clip.timing.speed_curve.clone(),
                    ));
                    for p in shadow_pieces {
                        if !merged_shadow_pieces.contains(p) {
                            merged_shadow_pieces.push(p.clone());
                        }
                    }
                    for r in shadow_ranges {
                        if !merged_shadow_ranges.contains(r) {
                            merged_shadow_ranges.push(r.clone());
                        }
                    }
                }
            }
            merged_shadow_pieces.sort_by_key(|p| p.start_frame);
            merged_shadow_ranges.sort_by_key(|r| r.start_frame);
            let part_refs: Vec<(i64, i64, f64, Option<&SpeedCurve>)> = owned_parts
                .iter()
                .map(|(f, d, s, c)| (*f, *d, *s, c.as_ref()))
                .collect();
            let curve = if reversed {
                None
            } else {
                SpeedCurve::join(&part_refs, total_duration, first_from)
            };
            Some(JoinedVideoInfo {
                reversed,
                last_source_start,
                last_source_end,
                last_fade_out_seconds,
                last_audio_fade_out,
                curve,
                merged_shadow_pieces,
                merged_shadow_ranges,
            })
        } else {
            None
        };

        let last_audio_info = if let AnyItem::Audio(last_a) = draft.item(&last_id)? {
            Some((
                last_a.is_reversed,
                last_a.source_start,
                last_a.source_start_exact,
                last_a.fade_out,
            ))
        } else {
            None
        };
        let last_layer_fade_out = if let AnyItem::Layer(last_l) = draft.item(&last_id)? {
            Some(last_l.fade_out_seconds)
        } else {
            None
        };

        let primary = draft.item_mut(&primary_id)?;
        match primary {
            AnyItem::Layer(l) => {
                l.duration_in_frames = total_duration;
                if let Some(fade_out) = last_layer_fade_out {
                    l.fade_out_seconds = fade_out;
                }
                if let Content::Video {
                    clip,
                    embedded_audio,
                    shadow_pieces,
                    shadow_ranges,
                    ..
                } = &mut l.content
                    && let Some(info) = joined_video_update
                {
                    if info.reversed {
                        // Reversed clips play high->low: left half holds upper `source_end` &
                        // `remainder`, right half holds lower `source_start`.
                        if let Some(s) = info.last_source_start {
                            clip.timing.source_start = Some(s);
                            clip.span_source_start = s;
                            embedded_audio.source_start_exact = s;
                        }
                    } else {
                        clip.timing.source_end = info.last_source_end;
                    }
                    l.fade_out_seconds = info.last_fade_out_seconds;
                    embedded_audio.fade_out = info.last_audio_fade_out;
                    *shadow_pieces = info.merged_shadow_pieces;
                    *shadow_ranges = info.merged_shadow_ranges;
                    clip.duration_in_frames = total_duration as f64;
                    clip.timing.duration_in_frames = Some(total_duration as f64);
                    if let Some(joined_curve) = info.curve {
                        set_video_curve(clip, embedded_audio, joined_curve);
                    }
                }
            }
            AnyItem::Audio(a) => {
                a.duration_in_frames = total_duration;
                if let Some((rev, last_start, last_exact, last_fade_out)) = last_audio_info {
                    if rev {
                        a.source_start = last_start;
                        a.source_start_exact = last_exact;
                    }
                    a.fade_out = last_fade_out;
                }
            }
            AnyItem::Mask(m) => m.duration_in_frames = total_duration,
            AnyItem::Controller(c) => c.duration_in_frames = total_duration,
            AnyItem::Adjustment(a) => a.duration_in_frames = total_duration,
        }

        let removed_list: Vec<String> = sorted.iter().skip(1).map(|(_, id)| id.clone()).collect();
        let removed_set: HashSet<String> = removed_list.iter().cloned().collect();
        draft.join_merges.push((primary_id.clone(), removed_list));
        draft
            .entries
            .retain(|entry| !removed_set.contains(entry.item.id()));
        for entry in &mut draft.entries {
            if let AnyItem::Layer(l) = &mut entry.item
                && let Content::Text(ts) = &mut l.content
                && let Some(cs) = &mut ts.caption_source
                && removed_set.contains(&cs.clip_id)
            {
                cs.clip_id.clone_from(&primary_id);
            }
        }
        for removed_id in removed_set {
            draft
                .transition_remaps
                .insert(removed_id, primary_id.clone());
        }
    }
    Ok(draft)
}

struct StretchSpec<'a> {
    id: &'a str,
    new_from: i64,
    new_duration: i64,
    new_speed: f64,
    keep_speed_curve: bool,
}

fn stretch_single_entry(
    draft: &mut Draft<'_>,
    tl: &Timeline,
    spec: &StretchSpec<'_>,
    ctx: Ctx<'_>,
) -> Result<(i64, i64, f64), SessionError> {
    let id = spec.id;
    let new_from = spec.new_from;
    let new_duration = spec.new_duration;
    let new_speed = spec.new_speed;
    let keep_speed_curve = spec.keep_speed_curve;
    let old_from = draft.item(id)?.start();
    let old_duration = draft.item(id)?.frames();
    let item = draft.item_mut(id)?;
    if !is_rate_stretchable(item) {
        return Err(invalid(format!("item `{id}` cannot be rate-stretched")));
    }

    let mut actual_from = new_from;
    let mut actual_duration = new_duration;
    let mut actual_speed = clamp_stretch_speed(new_speed);

    match item {
        AnyItem::Layer(l) => match &mut l.content {
            Content::Video {
                clip,
                embedded_audio,
                ..
            } => {
                let source_fps = clip.source_fps.unwrap_or(ctx.fps);
                let source_start = clip.timing.source_start.unwrap_or(0.0);
                if keep_speed_curve
                    && !clip.timing.reversed
                    && let Some(existing_curve) = clip.timing.speed_curve.clone()
                {
                    if let Some(stretched) = existing_curve.stretch(old_duration, new_duration) {
                        let speed = stretched.clip_speed();
                        let src_rate = to_rate(source_fps);
                        let span = stretched
                            .exact_area_at(new_duration)
                            .mul(&rate_ratio(src_rate, ctx.rate));
                        let span_whole = floor_i64(&span)?;
                        let base = clip_source_base(&clip.timing);
                        let raw_end = (base + span_whole) as f64;
                        let clamped_end = match clip.source_duration {
                            Some(dur) => raw_end.min(dur),
                            None => raw_end,
                        };
                        l.from = new_from;
                        l.duration_in_frames = new_duration;
                        clip.from = new_from;
                        clip.span_from = new_from;
                        clip.duration_in_frames = new_duration as f64;
                        clip.timing.duration_in_frames = Some(new_duration as f64);
                        clip.timing.speed = Some(speed);
                        clip.timing.speed_curve = Some(stretched);
                        clip.timing.remainder = None;
                        clip.span_source_start = base as f64;
                        clip.timing.source_end = Some(clamped_end);
                        embedded_audio.source_start_exact = base as f64;
                        embedded_audio.speed = speed;
                        actual_speed = speed;
                    } else {
                        actual_from = old_from;
                        actual_duration = old_duration;
                        actual_speed = clip.timing.speed.unwrap_or(1.0);
                    }
                } else {
                    if let Some(source_end) = clip.timing.source_end {
                        let fixed_span = (source_end - source_start).max(1.0);
                        actual_speed = clamp_stretch_speed(calculate_speed(
                            fixed_span,
                            new_duration,
                            source_fps,
                            ctx.fps,
                        ));
                    } else {
                        let needed = timeline_to_source_frames(
                            new_duration as f64,
                            actual_speed,
                            ctx.fps,
                            source_fps,
                        );
                        let raw_end = (source_start + needed).round();
                        clip.timing.source_end = Some(match clip.source_duration {
                            Some(dur) => raw_end.min(dur),
                            None => raw_end,
                        });
                    }
                    l.from = new_from;
                    l.duration_in_frames = new_duration;
                    clip.from = new_from;
                    clip.span_from = new_from;
                    clip.duration_in_frames = new_duration as f64;
                    clip.timing.duration_in_frames = Some(new_duration as f64);
                    clip.timing.speed = Some(actual_speed);
                    clip.timing.speed_curve = None;
                    clip.timing.remainder = None;
                    let aligned_start = clip.timing.source_start.unwrap_or(0.0).floor().max(0.0);
                    clip.span_source_start = aligned_start;
                    embedded_audio.source_start_exact = aligned_start;
                    embedded_audio.speed = actual_speed;
                }
            }
            Content::Composition { speed, .. } => {
                l.from = new_from;
                l.duration_in_frames = new_duration;
                *speed = actual_speed;
            }
            Content::Image { speed, .. } => {
                l.from = new_from;
                l.duration_in_frames = new_duration;
                *speed = Some(actual_speed);
            }
            _ => {}
        },
        AnyItem::Audio(a) => {
            a.from = new_from;
            a.duration_in_frames = new_duration;
            a.speed = actual_speed;
        }
        _ => {}
    }

    if old_duration != actual_duration {
        let base_kf = draft
            .keyframe_overrides
            .get(id)
            .and_then(|v| v.as_ref())
            .or_else(|| tl.keyframes.get(id))
            .cloned();
        if let Some(kf) = base_kf {
            let scaled = scale_item_keyframes(&kf, old_duration, actual_duration);
            draft.keyframe_overrides.insert(id.to_owned(), Some(scaled));
        }
    }

    Ok((actual_from, actual_duration, actual_speed))
}

fn collect_linked_in_draft(draft: &Draft<'_>, item_id: &str) -> Vec<String> {
    let mut out = vec![item_id.to_owned()];
    let group = draft
        .entries
        .iter()
        .find(|e| e.item.id() == item_id)
        .and_then(|e| e.item.link())
        .map(str::to_owned);
    if let Some(g) = group {
        for entry in &draft.entries {
            if entry.item.id() != item_id && entry.item.link() == Some(g.as_str()) {
                out.push(entry.item.id().to_owned());
            }
        }
    }
    out
}

fn add_linked_shift(
    draft: &Draft<'_>,
    shifts: &mut HashMap<String, i64>,
    item_id: &str,
    delta: i64,
    excluded: &HashSet<String>,
) {
    if delta == 0 {
        return;
    }
    for id in collect_linked_in_draft(draft, item_id) {
        if excluded.contains(&id) {
            continue;
        }
        *shifts.entry(id).or_insert(0) += delta;
    }
}

struct StretchedInfo {
    old_from: i64,
    old_end: i64,
    from_delta: i64,
    duration_delta: i64,
    member_ids: Vec<String>,
    touched_tracks: BTreeSet<String>,
}

pub(super) fn plan_rate_stretch<'a>(
    tl: &Timeline,
    targets: &[RateStretchTarget],
    ripple_mode: RateStretchRippleMode,
    locked: &[String],
    ctx: Ctx<'a>,
    ids: IdAlloc<'a>,
) -> Result<Draft<'a>, SessionError> {
    if targets.is_empty() {
        return Err(invalid("rateStretch requires at least one target"));
    }
    let mut ordered_targets: Vec<(i64, &RateStretchTarget)> = Vec::with_capacity(targets.len());
    for t in targets {
        check_frame_value(t.new_from, "rateStretch new_from")?;
        check_duration_value(t.new_duration, "rateStretch new_duration")?;
        if !t.new_speed.is_finite() || t.new_speed <= 0.0 {
            return Err(invalid(format!(
                "rateStretch invalid speed {}",
                t.new_speed
            )));
        }
        let (_, track, orig_from, _) =
            item_meta(tl, &t.item_id).ok_or_else(|| not_found(format!("item `{}`", t.item_id)))?;
        if locked.iter().any(|l| l == track) {
            return Err(invalid(format!("track `{track}` is locked")));
        }
        ordered_targets.push((orig_from, t));
    }
    ordered_targets.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.item_id.cmp(&b.1.item_id)));

    let tracks = all_unlocked_tracks(tl, locked);
    let mut draft = Draft::load(tl, tracks, ctx, ids);
    let orig_spans: HashMap<String, (String, i64, i64)> = draft
        .entries
        .iter()
        .map(|e| {
            (
                e.item.id().to_owned(),
                (e.item.track().to_owned(), e.item.start(), e.item.end()),
            )
        })
        .collect();
    let mut infos: Vec<StretchedInfo> = Vec::with_capacity(ordered_targets.len());
    let mut all_stretched_ids: HashSet<String> = HashSet::new();

    for (_, target) in ordered_targets {
        if all_stretched_ids.contains(&target.item_id) {
            continue;
        }
        let companions: Vec<String> = match &target.linked_item_ids {
            Some(explicit) => {
                let mut list = Vec::with_capacity(explicit.len());
                for id in explicit {
                    if id == &target.item_id {
                        continue;
                    }
                    let track = item_track(tl, id)?;
                    if !locked.iter().any(|l| l == &track) {
                        list.push(id.clone());
                    }
                }
                list
            }
            None => effective_linked_items(tl, &target.item_id, &[], locked, true),
        };
        let anchor_before = draft.item(&target.item_id)?;
        let old_from = anchor_before.start();
        let old_end = anchor_before.end();

        let (actual_from, actual_duration, actual_speed) = stretch_single_entry(
            &mut draft,
            tl,
            &StretchSpec {
                id: &target.item_id,
                new_from: target.new_from,
                new_duration: target.new_duration,
                new_speed: target.new_speed,
                keep_speed_curve: target.keep_speed_curve,
            },
            ctx,
        )?;
        let from_delta = actual_from - old_from;
        let duration_delta = (actual_from + actual_duration) - old_end;

        let mut member_ids = vec![target.item_id.clone()];
        all_stretched_ids.insert(target.item_id.clone());
        let mut touched_tracks = BTreeSet::new();
        touched_tracks.insert(draft.item(&target.item_id)?.track().to_owned());

        for comp_id in &companions {
            if all_stretched_ids.contains(comp_id) {
                continue;
            }
            let comp = draft.item(comp_id)?;
            if !is_rate_stretchable(comp) {
                continue;
            }
            let comp_from = (comp.start() + from_delta).max(0);
            stretch_single_entry(
                &mut draft,
                tl,
                &StretchSpec {
                    id: comp_id,
                    new_from: comp_from,
                    new_duration: actual_duration,
                    new_speed: actual_speed,
                    keep_speed_curve: target.keep_speed_curve,
                },
                ctx,
            )?;
            member_ids.push(comp_id.clone());
            all_stretched_ids.insert(comp_id.clone());
            touched_tracks.insert(draft.item(comp_id)?.track().to_owned());
        }

        infos.push(StretchedInfo {
            old_from,
            old_end,
            from_delta,
            duration_delta,
            member_ids,
            touched_tracks,
        });
    }

    if ripple_mode == RateStretchRippleMode::OverlapOnly {
        // Sweep each touched track left-to-right starting at the earliest stretched target on
        // that track so pre-existing upstream overlaps are untouched while downstream items push
        // right without overlapping and carry linked groups.
        let mut min_target_start_by_track: HashMap<String, i64> = HashMap::new();
        for info in &infos {
            for mid in &info.member_ids {
                if let Some((track_id, orig_from, _)) = orig_spans.get(mid) {
                    let entry = min_target_start_by_track
                        .entry(track_id.clone())
                        .or_insert(*orig_from);
                    *entry = (*entry).min(*orig_from);
                }
            }
        }
        let mut extra_shifts: HashMap<String, i64> = HashMap::new();
        let max_passes = draft.entries.len().max(1) + 1;
        for _pass in 0..max_passes {
            let mut changed = false;
            let mut sorted_tracks: Vec<(String, i64)> = min_target_start_by_track
                .iter()
                .map(|(k, v)| (k.clone(), *v))
                .collect();
            sorted_tracks.sort_by(|a, b| a.0.cmp(&b.0));
            for (track_id, min_start) in &sorted_tracks {
                let mut ordered: Vec<(i64, String)> = draft
                    .entries
                    .iter()
                    .filter(|e| {
                        e.item.track() == track_id
                            && orig_spans.get(e.item.id()).map_or(e.item.start(), |s| s.1)
                                >= *min_start
                    })
                    .map(|e| {
                        let orig_s = orig_spans.get(e.item.id()).map_or(e.item.start(), |s| s.1);
                        (orig_s, e.item.id().to_owned())
                    })
                    .collect();
                ordered.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
                let mut prev_end: Option<i64> = None;
                for (_, id) in ordered {
                    let cur_shift = extra_shifts.get(&id).copied().unwrap_or(0);
                    let item = draft.item(&id)?;
                    let cur_start = item.start() + cur_shift;
                    let cur_frames = item.frames();
                    let mut applied_shift = cur_shift;
                    if let Some(pe) = prev_end
                        && cur_start < pe
                    {
                        let push = pe - cur_start;
                        applied_shift += push;
                        for lid in collect_linked_in_draft(&draft, &id) {
                            let entry = extra_shifts.entry(lid.clone()).or_insert(0);
                            if applied_shift > *entry {
                                *entry = applied_shift;
                                changed = true;
                                if let Some((l_track, l_orig_from, _)) = orig_spans.get(&lid) {
                                    let min_entry = min_target_start_by_track
                                        .entry(l_track.clone())
                                        .or_insert(*l_orig_from);
                                    *min_entry = (*min_entry).min(*l_orig_from);
                                }
                            }
                        }
                    }
                    prev_end = Some(item.start() + applied_shift + cur_frames);
                }
            }
            if !changed {
                break;
            }
        }
        for (id, shift) in extra_shifts {
            if shift != 0
                && let Ok(item) = draft.item_mut(&id)
            {
                item.set_start((item.start() + shift).max(0));
            }
        }
    } else if ripple_mode != RateStretchRippleMode::None {
        // Accumulate shifts across all stretched targets in temporal order, including shifting
        // later targets on the same track and deduplicating linked companions per target step.
        let mut total_shifts: HashMap<String, i64> = HashMap::new();
        for info in &infos {
            let member_set: HashSet<String> = info.member_ids.iter().cloned().collect();
            let end_delta = match ripple_mode {
                RateStretchRippleMode::Always => info.duration_delta,
                RateStretchRippleMode::GrowthOnly => info.duration_delta.max(0),
                _ => 0,
            };
            if end_delta != 0 {
                let mut seen_for_info: HashSet<String> = member_set.clone();
                for track_id in &info.touched_tracks {
                    let mut downstream: Vec<(i64, String)> = draft
                        .entries
                        .iter()
                        .filter(|e| {
                            e.item.track() == track_id
                                && !member_set.contains(e.item.id())
                                && orig_spans
                                    .get(e.item.id())
                                    .is_some_and(|s| s.1 >= info.old_end)
                        })
                        .map(|e| (orig_spans[e.item.id()].1, e.item.id().to_owned()))
                        .collect();
                    downstream.sort_by_key(|a| a.0);
                    for (_, id) in downstream {
                        if seen_for_info.contains(&id) {
                            continue;
                        }
                        add_linked_shift(&draft, &mut total_shifts, &id, end_delta, &seen_for_info);
                        for lid in collect_linked_in_draft(&draft, &id) {
                            seen_for_info.insert(lid);
                        }
                    }
                }
                if ripple_mode != RateStretchRippleMode::GrowthOnly {
                    for member_id in &info.member_ids {
                        for t in &tl.transitions {
                            if t.left_clip_id == *member_id
                                && !seen_for_info.contains(&t.right_clip_id)
                            {
                                add_linked_shift(
                                    &draft,
                                    &mut total_shifts,
                                    &t.right_clip_id,
                                    end_delta,
                                    &seen_for_info,
                                );
                                for lid in collect_linked_in_draft(&draft, &t.right_clip_id) {
                                    seen_for_info.insert(lid);
                                }
                            }
                        }
                    }
                }
            }
            if info.from_delta != 0 && ripple_mode != RateStretchRippleMode::GrowthOnly {
                let mut seen_up: HashSet<String> = member_set.clone();
                for track_id in &info.touched_tracks {
                    let mut upstream: Vec<(i64, String)> = draft
                        .entries
                        .iter()
                        .filter(|e| {
                            e.item.track() == track_id
                                && !member_set.contains(e.item.id())
                                && orig_spans
                                    .get(e.item.id())
                                    .is_some_and(|s| s.2 <= info.old_from)
                        })
                        .map(|e| (orig_spans[e.item.id()].1, e.item.id().to_owned()))
                        .collect();
                    upstream.sort_by_key(|a| a.0);
                    for (_, id) in upstream {
                        if seen_up.contains(&id) {
                            continue;
                        }
                        add_linked_shift(&draft, &mut total_shifts, &id, info.from_delta, &seen_up);
                        for lid in collect_linked_in_draft(&draft, &id) {
                            seen_up.insert(lid);
                        }
                    }
                }
                for member_id in &info.member_ids {
                    for t in &tl.transitions {
                        if t.right_clip_id == *member_id && !seen_up.contains(&t.left_clip_id) {
                            add_linked_shift(
                                &draft,
                                &mut total_shifts,
                                &t.left_clip_id,
                                info.from_delta,
                                &seen_up,
                            );
                            for lid in collect_linked_in_draft(&draft, &t.left_clip_id) {
                                seen_up.insert(lid);
                            }
                        }
                    }
                }
            }
        }
        for (id, shift) in total_shifts {
            if shift != 0
                && let Ok(item) = draft.item_mut(&id)
            {
                item.set_start((item.start() + shift).max(0));
            }
        }
    }

    // Shift unlocked captions bound via `captionSource.clipId` whose parent clip moved and that
    // were not already moved by `linkedGroupId` or direct target stretch.
    let moved_deltas: HashMap<String, i64> = draft
        .entries
        .iter()
        .filter_map(|e| {
            let orig_from = orig_spans.get(e.item.id())?.1;
            let delta = e.item.start() - orig_from;
            (delta != 0).then(|| (e.item.id().to_owned(), delta))
        })
        .collect();
    if !moved_deltas.is_empty() {
        for entry in &mut draft.entries {
            if moved_deltas.contains_key(entry.item.id()) {
                continue;
            }
            if let AnyItem::Layer(l) = &mut entry.item
                && let Content::Text(ts) = &l.content
                && let Some(cs) = &ts.caption_source
                && let Some(&delta) = moved_deltas.get(&cs.clip_id)
            {
                l.from = (l.from + delta).max(0);
            }
        }
    }

    Ok(draft)
}

pub(super) fn plan_set_speed_curve<'a>(
    tl: &Timeline,
    req: &SetSpeedCurveRequest<'_>,
    ctx: Ctx<'a>,
    ids: IdAlloc<'a>,
) -> Result<Draft<'a>, SessionError> {
    let layer = tl
        .layers
        .iter()
        .find(|l| l.id == req.item_id)
        .ok_or_else(|| not_found(format!("item `{}`", req.item_id)))?;
    if req.locked.iter().any(|l| l == &layer.track_id) {
        return Err(invalid(format!("track `{}` is locked", layer.track_id)));
    }
    let Content::Video { clip, .. } = &layer.content else {
        return Err(invalid(format!(
            "item `{}` is not a video clip",
            req.item_id
        )));
    };
    if clip.timing.reversed {
        return Err(invalid(format!(
            "reversed clip `{}` cannot carry a speed curve",
            req.item_id
        )));
    }

    let video_target_ids: Vec<String> = std::iter::once(req.item_id.to_owned())
        .chain(req.linked.iter().cloned())
        .filter(|id| {
            tl.layers.iter().any(|l| {
                l.id == *id
                    && !req.locked.iter().any(|lk| lk == &l.track_id)
                    && matches!(
                        &l.content,
                        Content::Video { clip, .. } if !clip.timing.reversed
                    )
            })
        })
        .collect();

    let Some(raw_keys) = req.keys else {
        let mut tracks = BTreeSet::new();
        for id in &video_target_ids {
            if let Some((_, track, _, _)) = item_meta(tl, id) {
                tracks.insert(track.to_owned());
            }
        }
        let mut draft = Draft::load(tl, tracks, ctx, ids);
        for id in &video_target_ids {
            if let Ok(AnyItem::Layer(l)) = draft.item_mut(id)
                && let Content::Video {
                    clip,
                    embedded_audio,
                    ..
                } = &mut l.content
            {
                let start_floor = clip.timing.source_start.unwrap_or(0.0).floor().max(0.0);
                clip.timing.speed_curve = None;
                clip.timing.remainder = None;
                clip.span_source_start = start_floor;
                embedded_audio.source_start_exact = start_floor;
            }
        }
        return Ok(draft);
    };

    let authored: Vec<SpeedKey> = raw_keys
        .iter()
        .map(|k| SpeedKey {
            frame: k.frame,
            speed: (k.speed * 100.0).round() / 100.0,
            ease: k.ease,
            ease_slice: k.ease_slice,
        })
        .collect();
    let old_duration = layer.duration_in_frames;
    let shape = SpeedCurve::from_raw_keys(&authored, old_duration)
        .ok_or_else(|| invalid("invalid speed curve keys"))?;

    let source_fps = clip.source_fps.unwrap_or(ctx.fps);
    let src_rate = to_rate(source_fps);
    let source_start = clip.timing.source_start.unwrap_or(0.0);
    let source_span = if let Some(source_end) = clip.timing.source_end {
        (source_end - source_start).max(1.0)
    } else if let Some(existing) = &clip.timing.speed_curve {
        (existing.source_frame_at(old_duration, 0, src_rate, ctx.rate) as f64).max(1.0)
    } else {
        timeline_to_source_frames(
            old_duration as f64,
            clip.timing.speed.unwrap_or(1.0),
            ctx.fps,
            source_fps,
        )
        .max(1.0)
    };
    let average = shape.average_speed();
    let duration = (((source_span * src_rate.den as f64 * ctx.rate.num as f64)
        / (average * src_rate.num as f64 * ctx.rate.den as f64))
        .round() as i64)
        .max(1);
    let next_curve = shape
        .scale_frames(old_duration, duration)
        .ok_or_else(|| invalid("scaled speed curve exceeds maximum ramp length"))?;
    let is_non_constant = next_curve.constant_speed().is_none();

    let target = RateStretchTarget {
        item_id: req.item_id.to_owned(),
        new_from: layer.from,
        new_duration: duration,
        new_speed: average,
        linked_item_ids: Some(req.linked.to_vec()),
        keep_speed_curve: false,
    };
    let mut draft = plan_rate_stretch(
        tl,
        &[target],
        RateStretchRippleMode::OverlapOnly,
        req.locked,
        ctx,
        ids,
    )?;

    for id in &video_target_ids {
        if let Ok(AnyItem::Layer(l)) = draft.item_mut(id)
            && let Content::Video {
                clip,
                embedded_audio,
                ..
            } = &mut l.content
        {
            let target_src_rate = to_rate(clip.source_fps.unwrap_or(ctx.fps));
            let span = next_curve
                .exact_area_at(duration)
                .mul(&rate_ratio(target_src_rate, ctx.rate));
            let span_whole = floor_i64(&span)?.max(1);
            let start_floor = clip.timing.source_start.unwrap_or(0.0).floor().max(0.0);
            let end_raw = start_floor + span_whole as f64;
            let clamped_end = match clip.source_duration {
                Some(dur) => end_raw.min(dur),
                None => end_raw,
            };
            set_video_curve(clip, embedded_audio, next_curve.clone());
            clip.timing.source_end = Some(clamped_end);
            clip.timing.remainder = None;
            clip.span_source_start = start_floor;
            embedded_audio.source_start_exact = start_floor;
            if is_non_constant {
                embedded_audio.muted = true;
            }
        }
    }

    Ok(draft)
}

fn normalize_intervals(raw: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut sorted: Vec<(i64, i64)> = raw
        .iter()
        .map(|&(a, b)| (a.max(0), b.max(0)))
        .filter(|&(a, b)| b > a)
        .collect();
    sorted.sort_by_key(|&(a, _)| a);
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (a, b) in sorted {
        if let Some(last) = merged.last_mut()
            && a <= last.1
        {
            last.1 = last.1.max(b);
            continue;
        }
        merged.push((a, b));
    }
    merged
}

// A transition may put two clips over the same frames. Close each deleted frame once,
// and only if no surviving item on this track still occupies it.
fn vacated_intervals(deleted: &[(i64, i64)], kept: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let occupied = normalize_intervals(kept);
    let mut gaps = Vec::new();
    for (mut start, end) in normalize_intervals(deleted) {
        let first = occupied.partition_point(|&(_, b)| b <= start);
        for &(a, b) in &occupied[first..] {
            if a >= end {
                break;
            }
            if start < a {
                gaps.push((start, a));
            }
            start = start.max(b);
        }
        if start < end {
            gaps.push((start, end));
        }
    }
    gaps
}

fn propagate_removed_intervals_on_sync_tracks(
    draft: &mut Draft<'_>,
    sync_tracks: &[String],
    edited_tracks: &HashSet<String>,
    intervals: &[(i64, i64)],
) -> Result<(), SessionError> {
    let merged = normalize_intervals(intervals);
    if merged.is_empty() {
        return Ok(());
    }
    let mut visited = HashSet::new();
    for track_id in sync_tracks {
        if edited_tracks.contains(track_id) || !visited.insert(track_id) {
            continue;
        }
        let mut removed_frames = 0i64;
        for &(start, end) in &merged {
            let cur_start = start - removed_frames;
            let cur_end = end - removed_frames;
            let len = cur_end - cur_start;
            if len <= 0 {
                continue;
            }
            let before_splits: HashSet<String> = draft
                .entries
                .iter()
                .map(|e| e.item.id().to_owned())
                .collect();
            draft.clear_range(track_id, cur_start, cur_end)?;
            let new_splits: Vec<(String, String)> = draft
                .entries
                .iter()
                .filter_map(|e| {
                    if !before_splits.contains(e.item.id())
                        && let Origin::SplitFrom(src) = &e.origin
                    {
                        Some((src.clone(), e.item.id().to_owned()))
                    } else {
                        None
                    }
                })
                .collect();
            for (src_id, right_id) in new_splits {
                for entry in &mut draft.entries {
                    if let AnyItem::Layer(l) = &mut entry.item
                        && let Content::Text(ts) = &mut l.content
                        && let Some(cs) = &mut ts.caption_source
                        && cs.clip_id == src_id
                        && l.from >= cur_end
                    {
                        cs.clip_id = right_id.clone();
                    }
                }
            }
            draft.shift_track(track_id, cur_end, -len);
            removed_frames += len;
        }
    }
    Ok(())
}

pub(super) fn plan_ripple_delete_items<'a>(
    tl: &Timeline,
    req: &RippleDeleteItemsRequest<'_>,
    ctx: Ctx<'a>,
    ids: IdAlloc<'a>,
) -> Result<Draft<'a>, SessionError> {
    if req.item_ids.is_empty() {
        return Err(invalid("rippleDeleteItems requires at least one item"));
    }
    for id in req.item_ids {
        let (_, track, _, _) =
            item_meta(tl, id).ok_or_else(|| not_found(format!("item `{id}`")))?;
        if req.locked.iter().any(|l| l == track) {
            return Err(invalid(format!("track `{track}` is locked")));
        }
    }

    let delete_set: HashSet<String> =
        expand_linked_in_timeline(tl, req.item_ids, req.locked, req.linked_selection)
            .into_iter()
            .collect();

    let tracks = all_unlocked_tracks(tl, req.locked);
    let mut draft = Draft::load(tl, tracks, ctx, ids);

    let mut deleted_by_track: HashMap<String, Vec<(i64, i64)>> = HashMap::new();
    let mut kept_by_track: HashMap<String, Vec<(i64, i64)>> = HashMap::new();
    for entry in &draft.entries {
        let spans = if delete_set.contains(entry.item.id()) {
            &mut deleted_by_track
        } else {
            &mut kept_by_track
        };
        spans
            .entry(entry.item.track().to_owned())
            .or_default()
            .push((entry.item.start(), entry.item.end()));
    }
    let edited_tracks = deleted_by_track.keys().cloned().collect::<HashSet<_>>();
    let mut removed_intervals = Vec::new();
    for (track, spans) in &mut deleted_by_track {
        *spans = vacated_intervals(spans, kept_by_track.get(track).map_or(&[], Vec::as_slice));
        removed_intervals.extend_from_slice(spans);
    }

    draft
        .entries
        .retain(|entry| !delete_set.contains(entry.item.id()));
    let sync_set: HashSet<&str> = req.sync_locked.iter().map(String::as_str).collect();
    let handled_by_sync = |track: &str| !edited_tracks.contains(track) && sync_set.contains(track);
    let mut shift_by_id: HashMap<String, i64> = HashMap::new();
    let mut shift_by_group: HashMap<&str, i64> = HashMap::new();
    for entry in &draft.entries {
        if let Some(spans) = deleted_by_track.get(entry.item.track()) {
            let shift: i64 = spans
                .iter()
                .filter(|&&(_, end)| end <= entry.item.start())
                .map(|&(start, end)| end - start)
                .sum();
            if shift > 0 {
                shift_by_id.insert(entry.item.id().to_owned(), shift);
                if req.linked_selection
                    && let Some(group) = entry.item.link()
                {
                    let group_shift = shift_by_group.entry(group).or_default();
                    *group_shift = (*group_shift).max(shift);
                }
            }
        }
    }

    for entry in &draft.entries {
        if !handled_by_sync(entry.item.track())
            && let Some(group) = entry.item.link()
            && let Some(&shift) = shift_by_group.get(group)
        {
            shift_by_id.insert(entry.item.id().to_owned(), shift);
        }
    }
    // Also shift unlocked captions attached to any shifted clip, unless their track is already
    // propagated by sync-lock (avoiding double-shifting).
    for entry in &draft.entries {
        if let AnyItem::Layer(l) = &entry.item
            && let Content::Text(ts) = &l.content
            && let Some(cs) = &ts.caption_source
            && !handled_by_sync(&l.track_id)
            && let Some(&shift) = shift_by_id.get(&cs.clip_id)
        {
            shift_by_id.insert(l.id.clone(), shift);
        }
    }

    // Linked clips and captions may follow a shift onto a track with no free space.
    // Refuse the edit atomically instead of deleting a neighbour to make it fit.
    for entry in &draft.entries {
        let item = &entry.item;
        let Some(&shift) = shift_by_id.get(item.id()) else {
            continue;
        };
        let from = item.start() - shift;
        if from < 0
            || draft.entries.iter().any(|other| {
                let prev = &other.item;
                if prev.track() != item.track() || prev.start() >= item.start() {
                    return false;
                }
                let prev_shift = shift_by_id.get(prev.id()).copied().unwrap_or(0);
                prev_shift < shift && prev.end() - prev_shift > from
            })
        {
            return Err(invalid(format!(
                "ripple delete has no room for item `{}`",
                item.id()
            )));
        }
    }
    for entry in &mut draft.entries {
        if let Some(shift) = shift_by_id.get(entry.item.id()) {
            entry.item.set_start(entry.item.start() - shift);
        }
    }

    propagate_removed_intervals_on_sync_tracks(
        &mut draft,
        req.sync_locked,
        &edited_tracks,
        &removed_intervals,
    )?;
    relink_or_unlink_split_halves(&mut draft, tl)?;

    Ok(draft)
}

pub(super) fn plan_close_gap<'a>(
    tl: &Timeline,
    req: &CloseGapRequest<'_>,
    ctx: Ctx<'a>,
    ids: IdAlloc<'a>,
) -> Result<Draft<'a>, SessionError> {
    check_frame_value(req.frame, "closeGap frame")?;
    if !tl.tracks.iter().any(|t| t.id == req.track_id) {
        return Err(not_found(format!("track `{}`", req.track_id)));
    }
    if req.locked.iter().any(|l| l == req.track_id) {
        return Err(invalid(format!("track `{}` is locked", req.track_id)));
    }

    let mut tracks = BTreeSet::new();
    tracks.insert(req.track_id.to_owned());
    for t in req.sync_locked {
        if !req.locked.iter().any(|l| l == t) {
            tracks.insert(t.clone());
        }
    }
    // Include unlocked caption tracks whose captions follow clips on `req.track_id`.
    let track_clip_ids: HashSet<&str> = tl
        .layers
        .iter()
        .filter(|l| l.track_id == req.track_id)
        .map(|l| l.id.as_str())
        .collect();
    for l in &tl.layers {
        if let Content::Text(ts) = &l.content
            && let Some(cs) = &ts.caption_source
            && track_clip_ids.contains(cs.clip_id.as_str())
            && !req.locked.iter().any(|lk| lk == &l.track_id)
        {
            tracks.insert(l.track_id.clone());
        }
    }
    let mut draft = Draft::load(tl, tracks, ctx, ids);

    let mut track_spans: Vec<(i64, i64)> = draft
        .entries
        .iter()
        .filter(|e| e.item.track() == req.track_id)
        .map(|e| (e.item.start(), e.item.end()))
        .collect();
    track_spans.sort_by_key(|&(start, _)| start);
    if track_spans.is_empty() {
        return Err(invalid(format!("track `{}` has no items", req.track_id)));
    }

    let mut gap_start = 0i64;
    let mut gap_end = 0i64;
    for &(start, end) in &track_spans {
        if req.frame >= gap_start && req.frame < start {
            gap_end = start;
            break;
        }
        gap_start = gap_start.max(end);
    }
    if gap_end <= gap_start {
        return Err(invalid(format!(
            "no gap at frame {} on track `{}`",
            req.frame, req.track_id
        )));
    }
    let gap_size = gap_end - gap_start;
    let shifted_clip_ids: HashSet<String> = draft
        .entries
        .iter()
        .filter(|e| e.item.track() == req.track_id && e.item.start() >= gap_end)
        .map(|e| e.item.id().to_owned())
        .collect();
    if shifted_clip_ids.is_empty() {
        return Err(invalid(format!(
            "no items after gap at frame {} on track `{}`",
            req.frame, req.track_id
        )));
    }

    draft.shift_track(req.track_id, gap_end, -gap_size);

    let sync_set: HashSet<&str> = req.sync_locked.iter().map(String::as_str).collect();
    for entry in &mut draft.entries {
        if let AnyItem::Layer(l) = &mut entry.item
            && let Content::Text(ts) = &l.content
            && let Some(cs) = &ts.caption_source
            && shifted_clip_ids.contains(&cs.clip_id)
            && l.track_id != req.track_id
            && !sync_set.contains(l.track_id.as_str())
        {
            l.from = (l.from - gap_size).max(0);
        }
    }

    let mut edited = HashSet::new();
    edited.insert(req.track_id.to_owned());
    propagate_removed_intervals_on_sync_tracks(
        &mut draft,
        req.sync_locked,
        &edited,
        &[(gap_start, gap_end)],
    )?;
    relink_or_unlink_split_halves(&mut draft, tl)?;

    Ok(draft)
}
