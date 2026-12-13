use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::draft::*;
use super::types::*;
use super::window::*;
use crate::commands::SessionError;
use crate::lottie::{LoopMode, LottieTiming};
use crate::project::types::{AudioItem, Track};
use crate::project::{AutoOrientMode, Content, EmbeddedAudio, Layer, Timeline, Transform3D};
use crate::time::{fraction_to_f64, rate_ratio, to_rate};
use crate::timeline::position::ClipTiming;
use crate::timeline::video::VideoClip;

// ---------------------------------------------------------------------------
// Insert and overwrite
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EditMode {
    Insert,
    Overwrite,
}

pub(super) fn target<'a>(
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

pub(super) fn plan_edit<'a>(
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
pub(super) fn lottie_size(src: &EditSource) -> (f64, f64) {
    let (w, h) = src.source_size.unwrap_or((0.0, 0.0));
    let side = |v: f64| if v > 0.0 { v } else { 512.0 };
    (side(w), side(h))
}

pub(super) fn fresh_visual(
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

pub(super) fn fresh_audio(
    id: &str,
    track: &str,
    src: &EditSource,
    resolved: &ResolvedEdit,
) -> AnyItem {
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

pub(super) fn is_in_transition_overlap(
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

pub(super) struct SplitItemsRequest<'a> {
    pub(super) cuts: &'a [SplitCut],
    pub(super) locked: &'a [String],
    pub(super) split_groups: Option<&'a BTreeMap<String, String>>,
}

pub(super) fn plan_split_items<'a>(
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

pub(super) struct EdgeTrimRequest<'a> {
    pub(super) item_id: &'a str,
    pub(super) edge: TrimEdge,
    pub(super) delta: i64,
    pub(super) linked: &'a [String],
    pub(super) locked: &'a [String],
    pub(super) break_transitions: &'a [String],
    pub(super) attached_captions: &'a [AttachedCaption],
    pub(super) media: &'a BTreeMap<String, f64>,
}

pub(super) fn plan_edge_trim<'a>(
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

pub(super) struct RippleRequest<'a> {
    pub(super) item_id: &'a str,
    pub(super) edge: TrimEdge,
    pub(super) delta: i64,
    pub(super) linked: &'a [String],
    pub(super) sync_locked: &'a [String],
    pub(super) locked: &'a [String],
    pub(super) split_groups: Option<&'a BTreeMap<String, String>>,
    pub(super) media: &'a BTreeMap<String, f64>,
}

pub(super) fn plan_ripple<'a>(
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

pub(super) struct RollRequest<'a> {
    pub(super) pairs: Vec<(&'a str, &'a str)>,
    pub(super) delta: i64,
    pub(super) locked: &'a [String],
    pub(super) media: &'a BTreeMap<String, f64>,
}

pub(super) fn plan_roll<'a>(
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

pub(super) struct MemberRequest<'a> {
    pub(super) item_id: &'a str,
    pub(super) delta: i64,
    pub(super) linked: &'a [String],
    pub(super) locked: &'a [String],
    pub(super) media: &'a BTreeMap<String, f64>,
}

pub(super) fn plan_slip<'a>(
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
