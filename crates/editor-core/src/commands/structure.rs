//! Authoritative timeline structure commands: replacing tracks, upserting/removing/moving/duplicating
//! items, and updating transitions with exact undo/redo, transition repair, and engine-owned field
//! preservation.

use super::{
    ChangeKind, Command, DuplicateItemSpec, InverseOp, MoveItemTarget, RemovedItemSnapshot,
    SessionDelta, SessionError, TransitionPropertySpec,
    nle_trim::repair_timeline_transitions,
    timeline::{
        has_item_id, parse_transition_direction, parse_transition_properties,
        parse_transition_timing, recompute_timeline_derived, remove_item_with_attachments,
        restore_snapshot_item, set_item_pos,
    },
    timeline_mut,
};
use crate::keyframes::{Bezier, ItemKeyframes};
use crate::project::io::{
    PatchItemsParseError, keep_engine_owned_item_against_timeline, keep_engine_owned_track,
    parse_items_json, parse_patched_items_json, parse_tracks_json,
};
use crate::project::types::{Camera3D, Content, ExtrusionSettings, Item, Light3D, Track};
use crate::project::{Project, Timeline};
use crate::transitions::{Timing, Transition, is_supported_transition};
use editor_types::property::{ExpressionControlKind, PropertyId, PropertyValue};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub(crate) struct TracksAndOrphansUndo {
    pub composition_id: Option<String>,
    pub old_tracks: Vec<Track>,
    pub removed_items: Vec<RemovedItemSnapshot>,
    pub removed_cameras: Vec<(usize, Camera3D)>,
    pub removed_lights: Vec<(usize, Light3D)>,
    pub removed_keyframes: Vec<(String, ItemKeyframes)>,
    pub removed_extrusions: Vec<(String, ExtrusionSettings)>,
    pub old_transitions: Option<Vec<Transition>>,
}

#[derive(Clone, Debug)]
pub(crate) struct UpsertedItemsUndo {
    pub composition_id: Option<String>,
    pub items: Vec<(String, Option<RemovedItemSnapshot>)>,
    pub extrusions: Vec<(String, Option<ExtrusionSettings>)>,
    pub old_transitions: Option<Vec<Transition>>,
}

#[derive(Clone, Debug)]
pub(crate) struct RemovedItemsUndo {
    pub composition_id: Option<String>,
    pub items: Vec<RemovedItemSnapshot>,
    pub keyframes: Vec<(String, ItemKeyframes)>,
    pub extrusions: Vec<(String, ExtrusionSettings)>,
    pub old_transitions: Option<Vec<Transition>>,
}

#[derive(Clone, Debug)]
pub(crate) struct MovedItemsUndo {
    pub composition_id: Option<String>,
    pub moves: Vec<(String, i64, String)>,
    pub old_transitions: Option<Vec<Transition>>,
}

#[derive(Clone, Debug)]
pub(crate) struct DuplicatedItemsUndo {
    pub composition_id: Option<String>,
    pub item_ids: Vec<String>,
    pub transition_ids: Vec<String>,
    pub keyframe_item_ids: Vec<String>,
}

fn invalid(reason: impl Into<String>) -> SessionError {
    SessionError::Invalid {
        reason: reason.into(),
    }
}

fn not_found(what: impl Into<String>) -> SessionError {
    SessionError::NotFound { what: what.into() }
}

fn validate_timeline_invariants(tl: &Timeline) -> Result<(), SessionError> {
    let untracked =
        |id: &str| tl.adjustments.iter().any(|a| a.id == id) || tl.audio.iter().any(|a| a.id == id);
    for (id, b) in tl
        .layers
        .iter()
        .map(|l| (&l.id, &l.parent))
        .chain(tl.masks.iter().map(|m| (&m.id, &m.parent)))
        .chain(tl.controllers.iter().map(|c| (&c.id, &c.parent)))
    {
        if let Some(p) = b.as_ref().and_then(|b| b.parent.as_deref())
            && untracked(p)
        {
            return Err(invalid(format!("item `{id}` has unsupported parent `{p}`")));
        }
    }
    for (id, k) in &tl.keyframes {
        let bad_link = k
            .links
            .iter()
            .any(|l| l.enabled && untracked(&l.source_item));
        let bad_expr = k.expressions.iter().any(|e| {
            e.enabled
                && e.references()
                    .items
                    .iter()
                    .any(|(c, s)| c.is_none() && untracked(s))
        });
        if bad_link || bad_expr {
            return Err(invalid(format!(
                "item `{id}` reads an adjustment or audio item in a link or expression"
            )));
        }
    }
    for l in &tl.layers {
        if let Content::Video {
            clip,
            embedded_audio: ea,
            ..
        } = &l.content
            && let Some(curve) = &clip.timing.speed_curve
            && (curve.keys.len() > 1
                || curve
                    .keys
                    .first()
                    .is_some_and(|k| (k.speed - clip.timing.speed.unwrap_or(1.0)).abs() > 1e-6))
        {
            let tr = tl.tracks.iter().find(|t| t.id == l.track_id);
            let has_kf = tl
                .keyframes
                .get(&l.id)
                .is_some_and(|k| !k.lane(&PropertyId::Volume).is_empty());
            if !(tr.is_some_and(|t| t.muted)
                || ea.muted
                || (!has_kf && ea.volume + tr.map_or(0.0, |t| t.volume) <= -59.9))
            {
                return Err(invalid(format!(
                    "video item `{}` has `speedCurve` with unmuted audio",
                    l.id
                )));
            }
        }
    }
    Ok(())
}

fn commit_validated(
    project: &mut Project,
    composition_id: Option<&str>,
    inv: InverseOp,
    cmd_name: &str,
) -> Result<InverseOp, SessionError> {
    if let Err(err) = validate_timeline_invariants(timeline_mut(project, composition_id)?) {
        let _ = apply_inverse(project, &inv, cmd_name);
        return Err(err);
    }
    Ok(inv)
}

fn make_delta(
    command: &str,
    composition_id: Option<String>,
    changes: Vec<ChangeKind>,
    affected_item_ids: Vec<String>,
) -> SessionDelta {
    SessionDelta {
        revision: 0,
        command: command.to_owned(),
        composition_id,
        changes,
        affected_item_ids,
        affected_frame_ranges: Vec::new(),
        transition_breakages: Vec::new(),
        split_origins: Vec::new(),
    }
}

fn collect_track_item_ids(tl: &Timeline, removed_tracks: &HashSet<&str>) -> Vec<String> {
    let mut ids = Vec::new();
    for l in &tl.layers {
        if removed_tracks.contains(l.track_id.as_str()) {
            ids.push(l.id.clone());
        }
    }
    for m in &tl.masks {
        if removed_tracks.contains(m.track_id.as_str()) {
            ids.push(m.id.clone());
        }
    }
    for c in &tl.controllers {
        if removed_tracks.contains(c.track_id.as_str()) {
            ids.push(c.id.clone());
        }
    }
    for a in &tl.adjustments {
        if removed_tracks.contains(a.track_id.as_str()) {
            ids.push(a.id.clone());
        }
    }
    for a in &tl.audio {
        if removed_tracks.contains(a.track_id.as_str()) {
            ids.push(a.id.clone());
        }
    }
    ids
}

fn item_track_id_in_tl<'a>(tl: &'a Timeline, item_id: &str) -> Option<&'a str> {
    if let Some(l) = tl.layers.iter().find(|l| l.id == item_id) {
        return Some(&l.track_id);
    }
    if let Some(m) = tl.masks.iter().find(|m| m.id == item_id) {
        return Some(&m.track_id);
    }
    if let Some(c) = tl.controllers.iter().find(|c| c.id == item_id) {
        return Some(&c.track_id);
    }
    if let Some(a) = tl.adjustments.iter().find(|a| a.id == item_id) {
        return Some(&a.track_id);
    }
    if let Some(a) = tl.audio.iter().find(|a| a.id == item_id) {
        return Some(&a.track_id);
    }
    None
}

fn remove_item_only(tl: &mut Timeline, item_id: &str) -> Option<RemovedItemSnapshot> {
    if let Some(idx) = tl.layers.iter().position(|l| l.id == item_id) {
        return Some(RemovedItemSnapshot::Layer(
            idx,
            Box::new(tl.layers.remove(idx)),
        ));
    }
    if let Some(idx) = tl.masks.iter().position(|m| m.id == item_id) {
        return Some(RemovedItemSnapshot::Mask(idx, tl.masks.remove(idx)));
    }
    if let Some(idx) = tl.controllers.iter().position(|c| c.id == item_id) {
        return Some(RemovedItemSnapshot::Controller(
            idx,
            tl.controllers.remove(idx),
        ));
    }
    if let Some(idx) = tl.adjustments.iter().position(|a| a.id == item_id) {
        return Some(RemovedItemSnapshot::Adjustment(
            idx,
            tl.adjustments.remove(idx),
        ));
    }
    if let Some(idx) = tl.audio.iter().position(|a| a.id == item_id) {
        return Some(RemovedItemSnapshot::Audio(idx, tl.audio.remove(idx)));
    }
    None
}

fn upsert_single_item(tl: &mut Timeline, item: Item) -> Option<RemovedItemSnapshot> {
    let id = item.id().to_owned();
    match item {
        Item::Image(layer) => {
            if let Some(idx) = tl.layers.iter().position(|l| l.id == id) {
                let prev = std::mem::replace(&mut tl.layers[idx], *layer);
                Some(RemovedItemSnapshot::Layer(idx, Box::new(prev)))
            } else {
                let prev = remove_item_only(tl, &id);
                tl.layers.push(*layer);
                prev
            }
        }
        Item::Mask(mask) => {
            if let Some(idx) = tl.masks.iter().position(|m| m.id == id) {
                let prev = std::mem::replace(&mut tl.masks[idx], mask);
                Some(RemovedItemSnapshot::Mask(idx, prev))
            } else {
                let prev = remove_item_only(tl, &id);
                tl.masks.push(mask);
                prev
            }
        }
        Item::Controller(ctrl) => {
            if let Some(idx) = tl.controllers.iter().position(|c| c.id == id) {
                let prev = std::mem::replace(&mut tl.controllers[idx], ctrl);
                Some(RemovedItemSnapshot::Controller(idx, prev))
            } else {
                let prev = remove_item_only(tl, &id);
                tl.controllers.push(ctrl);
                prev
            }
        }
        Item::Adjustment(adj) => {
            if let Some(idx) = tl.adjustments.iter().position(|a| a.id == id) {
                let prev = std::mem::replace(&mut tl.adjustments[idx], adj);
                Some(RemovedItemSnapshot::Adjustment(idx, prev))
            } else {
                let prev = remove_item_only(tl, &id);
                tl.adjustments.push(adj);
                prev
            }
        }
        Item::Audio(audio) => {
            if let Some(idx) = tl.audio.iter().position(|a| a.id == id) {
                let prev = std::mem::replace(&mut tl.audio[idx], audio);
                Some(RemovedItemSnapshot::Audio(idx, prev))
            } else {
                let prev = remove_item_only(tl, &id);
                tl.audio.push(audio);
                prev
            }
        }
    }
}

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    match cmd {
        Command::SetTracks {
            composition_id,
            tracks_json,
            prune_orphans,
        } => exec_set_tracks(
            project,
            composition_id.as_deref(),
            tracks_json,
            *prune_orphans,
            delta,
        ),
        Command::UpsertItems {
            composition_id,
            items_json,
            repair_transitions,
        } => exec_upsert_items(
            project,
            composition_id.as_deref(),
            items_json,
            *repair_transitions,
            delta,
        ),
        Command::PatchItems {
            composition_id,
            patches_json,
            repair_transitions,
        } => exec_patch_items(
            project,
            composition_id.as_deref(),
            patches_json,
            *repair_transitions,
            delta,
        ),
        Command::RemoveItems {
            composition_id,
            item_ids,
            repair_transitions,
        } => exec_remove_items(
            project,
            composition_id.as_deref(),
            item_ids,
            *repair_transitions,
            delta,
        ),
        Command::MoveItems {
            composition_id,
            moves,
            repair_transitions,
        } => exec_move_items(
            project,
            composition_id.as_deref(),
            moves,
            *repair_transitions,
            delta,
        ),
        Command::DuplicateItems {
            composition_id,
            copies,
            copy_transitions,
            copy_keyframes,
        } => exec_duplicate_items(
            project,
            composition_id.as_deref(),
            copies,
            *copy_transitions,
            *copy_keyframes,
            delta,
        ),
        Command::UpdateTransition {
            composition_id,
            transition_id,
            duration_in_frames,
            presentation,
            direction,
            timing,
            alignment,
            bezier_points,
            properties,
        } => exec_update_transition(
            project,
            composition_id.as_deref(),
            transition_id,
            *duration_in_frames,
            presentation.as_deref(),
            direction.as_ref().map(|d| d.as_deref()),
            timing.as_deref(),
            *alignment,
            *bezier_points,
            properties.as_deref(),
            delta,
        ),
        _ => Err(invalid("unsupported structure command")),
    }
}

fn exec_set_tracks(
    project: &mut Project,
    composition_id: Option<&str>,
    tracks_json: &str,
    prune_orphans: bool,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let mut next_tracks =
        parse_tracks_json(tracks_json).map_err(|e| SessionError::Parse { reason: e.0 })?;
    let tl = timeline_mut(project, composition_id)?;
    for tr in &next_tracks {
        if tl.audio_buses.iter().any(|b| b.id == tr.id) {
            return Err(invalid(format!(
                "track id `{}` collides with an audio bus",
                tr.id
            )));
        }
    }
    let surviving_ids: HashSet<String> = next_tracks.iter().map(|t| t.id.clone()).collect();
    if !prune_orphans {
        let orphan_track = tl
            .layers
            .iter()
            .map(|l| l.track_id.as_str())
            .chain(tl.masks.iter().map(|m| m.track_id.as_str()))
            .chain(tl.controllers.iter().map(|c| c.track_id.as_str()))
            .chain(tl.adjustments.iter().map(|a| a.track_id.as_str()))
            .chain(tl.audio.iter().map(|a| a.track_id.as_str()))
            .chain(
                tl.cameras
                    .iter()
                    .map(|c| c.track_id.as_str())
                    .filter(|tid| !tid.is_empty()),
            )
            .chain(
                tl.lights
                    .iter()
                    .map(|l| l.track_id.as_str())
                    .filter(|tid| !tid.is_empty()),
            )
            .find(|tid| !surviving_ids.contains(*tid));
        if let Some(tid) = orphan_track {
            return Err(invalid(format!(
                "track `{tid}` still contains items (pass pruneOrphans: true to remove them)"
            )));
        }
    }

    let old_tracks = tl.tracks.clone();
    {
        let old_by_id: HashMap<&str, &Track> =
            old_tracks.iter().map(|t| (t.id.as_str(), t)).collect();
        for track in &mut next_tracks {
            keep_engine_owned_track(old_by_id.get(track.id.as_str()).copied(), track, false);
        }
    }
    tl.tracks = next_tracks;

    let mut removed_items = Vec::new();
    let mut removed_cameras = Vec::new();
    let mut removed_lights = Vec::new();
    let mut removed_keyframes = Vec::new();
    let mut removed_extrusions = Vec::new();
    let mut old_transitions = None;

    if prune_orphans {
        let removed_track_ids: HashSet<&str> = old_tracks
            .iter()
            .filter(|t| !surviving_ids.contains(&t.id))
            .map(|t| t.id.as_str())
            .collect();
        let orphan_item_ids = collect_track_item_ids(tl, &removed_track_ids);
        if !orphan_item_ids.is_empty() {
            let trans_before = tl.transitions.clone();
            for item_id in &orphan_item_ids {
                if let Ok((snap, kf, _, span)) = remove_item_with_attachments(tl, item_id) {
                    removed_items.push(snap);
                    if let Some(kf_entry) = kf {
                        removed_keyframes.push(kf_entry);
                    }
                    if let Some(ext) = tl.extrusions.remove(item_id) {
                        removed_extrusions.push((item_id.clone(), ext));
                    }
                    delta.affected_item_ids.push(item_id.clone());
                    delta.affected_frame_ranges.push(span);
                }
            }
            if tl.transitions != trans_before {
                old_transitions = Some(trans_before);
                delta.changes.push(ChangeKind::Transitions);
            }
            if !removed_keyframes.is_empty() {
                delta.changes.push(ChangeKind::Keyframes);
            }
            delta.changes.push(ChangeKind::Items);
        }
        // Also prune 3D cameras and lights explicitly bound to a removed track.
        let mut cam_idx = tl.cameras.len();
        while cam_idx > 0 {
            cam_idx -= 1;
            let tid = tl.cameras[cam_idx].track_id.as_str();
            if !tid.is_empty() && removed_track_ids.contains(tid) {
                let cam = tl.cameras.remove(cam_idx);
                if let Some(kf) = tl.keyframes.remove(&cam.id) {
                    removed_keyframes.push((cam.id.clone(), kf));
                }
                delta.affected_item_ids.push(cam.id.clone());
                removed_cameras.push((cam_idx, cam));
            }
        }
        let mut light_idx = tl.lights.len();
        while light_idx > 0 {
            light_idx -= 1;
            let tid = tl.lights[light_idx].track_id.as_str();
            if !tid.is_empty() && removed_track_ids.contains(tid) {
                let light = tl.lights.remove(light_idx);
                if let Some(kf) = tl.keyframes.remove(&light.id) {
                    removed_keyframes.push((light.id.clone(), kf));
                }
                delta.affected_item_ids.push(light.id.clone());
                removed_lights.push((light_idx, light));
            }
        }
        if !removed_cameras.is_empty() || !removed_lights.is_empty() {
            if !delta.changes.contains(&ChangeKind::Items) {
                delta.changes.push(ChangeKind::Items);
            }
            if !removed_keyframes.is_empty() && !delta.changes.contains(&ChangeKind::Keyframes) {
                delta.changes.push(ChangeKind::Keyframes);
            }
        }
    }

    recompute_timeline_derived(tl);
    delta.changes.push(ChangeKind::Tracks);
    let inv = InverseOp::RestoreTracksAndOrphans(Box::new(TracksAndOrphansUndo {
        composition_id: composition_id.map(str::to_owned),
        old_tracks,
        removed_items,
        removed_cameras,
        removed_lights,
        removed_keyframes,
        removed_extrusions,
        old_transitions,
    }));
    commit_validated(project, composition_id, inv, "setTracks")
}

fn prepare_item_updates(tl: &Timeline, items: &mut [Item]) -> Result<bool, SessionError> {
    let mut has_comp_ref = false;
    for item in items.iter() {
        let (from, end) = item.span();
        if from < 0 || end <= from {
            return Err(invalid(format!(
                "item `{}` requires non-negative `from` and positive `durationInFrames`",
                item.id()
            )));
        }
        if !tl.tracks.iter().any(|t| t.id == item.track_id()) {
            return Err(not_found(format!("track `{}`", item.track_id())));
        }
        if matches!(item, Item::Image(l) if matches!(l.content, Content::Composition { .. }))
            || matches!(item, Item::Audio(a) if a.composition_id.is_some())
        {
            has_comp_ref = true;
        }
    }
    for item in items {
        keep_engine_owned_item_against_timeline(tl, item);
    }
    Ok(has_comp_ref)
}

fn finish_item_updates(
    project: &mut Project,
    mut undo: UpsertedItemsUndo,
    has_comp_ref: bool,
    repair_transitions: bool,
    changed_ids: &[String],
    cmd_name: &str,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let check_err = if has_comp_ref && let Err(e) = project.refuse_cycles() {
        Some(invalid(e.0))
    } else {
        validate_timeline_invariants(timeline_mut(project, undo.composition_id.as_deref())?).err()
    };
    if let Some(err) = check_err {
        let rollback = InverseOp::RestoreUpsertedItems(Box::new(undo));
        let _ = apply_inverse(project, &rollback, cmd_name);
        return Err(err);
    }
    if repair_transitions {
        let (before_tr, breakages) =
            repair_timeline_transitions(project, undo.composition_id.as_deref(), changed_ids)?;
        delta.transition_breakages.extend(breakages);
        if before_tr.is_some() {
            delta.changes.push(ChangeKind::Transitions);
            undo.old_transitions = before_tr;
        }
    }
    recompute_timeline_derived(timeline_mut(project, undo.composition_id.as_deref())?);
    delta.changes.push(ChangeKind::Items);
    Ok(InverseOp::RestoreUpsertedItems(Box::new(undo)))
}

fn exec_upsert_items(
    project: &mut Project,
    composition_id: Option<&str>,
    items_json: &str,
    repair_transitions: bool,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let mut parsed =
        parse_items_json(items_json).map_err(|e| SessionError::Parse { reason: e.0 })?;
    let has_comp_ref =
        prepare_item_updates(timeline_mut(project, composition_id)?, &mut parsed.items)?;

    let mut prior_items = Vec::with_capacity(parsed.items.len());
    let mut prior_extrusions = Vec::new();
    let mut changed_ids = Vec::with_capacity(parsed.items.len());
    {
        let tl = timeline_mut(project, composition_id)?;
        for item in parsed.items {
            let id = item.id().to_owned();
            let is_layer = matches!(item, Item::Image(_));
            let span = item.span();
            let prev = upsert_single_item(tl, item);
            if let Some(ext) = parsed.extrusions.remove(&id) {
                let prev_ext = tl.extrusions.insert(id.clone(), ext);
                prior_extrusions.push((id.clone(), prev_ext));
            } else if !is_layer && let Some(prev_ext) = tl.extrusions.remove(&id) {
                prior_extrusions.push((id.clone(), Some(prev_ext)));
            }
            prior_items.push((id.clone(), prev));
            changed_ids.push(id.clone());
            delta.affected_item_ids.push(id);
            delta.affected_frame_ranges.push(span);
        }
    }

    finish_item_updates(
        project,
        UpsertedItemsUndo {
            composition_id: composition_id.map(str::to_owned),
            items: prior_items,
            extrusions: prior_extrusions,
            old_transitions: None,
        },
        has_comp_ref,
        repair_transitions,
        &changed_ids,
        "upsertItems",
        delta,
    )
}

fn exec_patch_items(
    project: &mut Project,
    composition_id: Option<&str>,
    patches_json: &str,
    repair_transitions: bool,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let mut parsed = {
        let tl = timeline_mut(project, composition_id)?;
        parse_patched_items_json(tl, patches_json).map_err(|err| match err {
            PatchItemsParseError::Parse(reason) => SessionError::Parse { reason },
            PatchItemsParseError::Invalid(reason) => SessionError::Invalid { reason },
            PatchItemsParseError::NotFound(what) => SessionError::NotFound { what },
        })?
    };
    let old_spans = parsed.old_spans;
    let has_comp_ref =
        prepare_item_updates(timeline_mut(project, composition_id)?, &mut parsed.items)?;

    let mut prior_items = Vec::with_capacity(parsed.items.len());
    let mut prior_extrusions = Vec::new();
    let mut changed_ids = Vec::with_capacity(parsed.items.len());
    {
        let tl = timeline_mut(project, composition_id)?;
        for item in parsed.items {
            let id = item.id().to_owned();
            let is_layer = matches!(item, Item::Image(_));
            let new_span = item.span();
            let prev = upsert_single_item(tl, item);
            if !is_layer && let Some(prev_ext) = tl.extrusions.remove(&id) {
                prior_extrusions.push((id.clone(), Some(prev_ext)));
            }
            prior_items.push((id.clone(), prev));
            changed_ids.push(id.clone());
            delta.affected_item_ids.push(id.clone());
            if let Some(old_span) = old_spans.get(&id).copied() {
                delta
                    .affected_frame_ranges
                    .push((old_span.0.min(new_span.0), old_span.1.max(new_span.1)));
            } else {
                delta.affected_frame_ranges.push(new_span);
            }
        }
    }

    finish_item_updates(
        project,
        UpsertedItemsUndo {
            composition_id: composition_id.map(str::to_owned),
            items: prior_items,
            extrusions: prior_extrusions,
            old_transitions: None,
        },
        has_comp_ref,
        repair_transitions,
        &changed_ids,
        "patchItems",
        delta,
    )
}

fn exec_remove_items(
    project: &mut Project,
    composition_id: Option<&str>,
    item_ids: &[String],
    repair_transitions: bool,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let mut unique_ids = Vec::with_capacity(item_ids.len());
    let mut seen = HashSet::with_capacity(item_ids.len());
    for id in item_ids {
        if !id.is_empty() && seen.insert(id.as_str()) {
            unique_ids.push(id.clone());
        }
    }

    let trans_before = timeline_mut(project, composition_id)?.transitions.clone();
    let mut removed_items = Vec::new();
    let mut removed_keyframes = Vec::new();
    let mut removed_extrusions = Vec::new();
    let mut actually_removed_ids = Vec::new();
    {
        let tl = timeline_mut(project, composition_id)?;
        for item_id in &unique_ids {
            if let Ok((snap, kf, _, span)) = remove_item_with_attachments(tl, item_id) {
                removed_items.push(snap);
                if let Some(kf_entry) = kf {
                    removed_keyframes.push(kf_entry);
                }
                if let Some(ext) = tl.extrusions.remove(item_id) {
                    removed_extrusions.push((item_id.clone(), ext));
                }
                actually_removed_ids.push(item_id.clone());
                delta.affected_item_ids.push(item_id.clone());
                delta.affected_frame_ranges.push(span);
            }
        }
    }

    if repair_transitions && !actually_removed_ids.is_empty() {
        let (_, breakages) =
            repair_timeline_transitions(project, composition_id, &actually_removed_ids)?;
        if !breakages.is_empty() {
            delta.transition_breakages.extend(breakages);
        }
    }

    let tl = timeline_mut(project, composition_id)?;
    let old_transitions = (tl.transitions != trans_before).then_some(trans_before);
    recompute_timeline_derived(tl);

    if !actually_removed_ids.is_empty() {
        delta.changes.push(ChangeKind::Items);
    }
    if !removed_keyframes.is_empty() {
        delta.changes.push(ChangeKind::Keyframes);
    }
    if old_transitions.is_some() {
        delta.changes.push(ChangeKind::Transitions);
    }

    Ok(InverseOp::RestoreRemovedItems(Box::new(RemovedItemsUndo {
        composition_id: composition_id.map(str::to_owned),
        items: removed_items,
        keyframes: removed_keyframes,
        extrusions: removed_extrusions,
        old_transitions,
    })))
}

fn exec_move_items(
    project: &mut Project,
    composition_id: Option<&str>,
    moves: &[MoveItemTarget],
    repair_transitions: bool,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let mut seen = HashSet::with_capacity(moves.len());
    {
        let tl = timeline_mut(project, composition_id)?;
        for m in moves {
            if m.new_from < 0 {
                return Err(invalid("moveItems requires newFrom >= 0"));
            }
            if !seen.insert(m.item_id.as_str()) {
                return Err(invalid(format!(
                    "duplicate item `{}` in moveItems",
                    m.item_id
                )));
            }
            if item_track_id_in_tl(tl, &m.item_id).is_none() {
                return Err(not_found(format!("item `{}`", m.item_id)));
            }
            if let Some(tid) = &m.new_track_id
                && !tl.tracks.iter().any(|t| t.id == *tid)
            {
                return Err(not_found(format!("track `{tid}`")));
            }
        }
    }

    let trans_before = timeline_mut(project, composition_id)?.transitions.clone();
    let mut old_moves = Vec::with_capacity(moves.len());
    let mut moved_ids = Vec::with_capacity(moves.len());
    {
        let tl = timeline_mut(project, composition_id)?;
        for m in moves {
            let (old_from, old_track, dur) =
                set_item_pos(tl, &m.item_id, m.new_from, &m.new_track_id)?;
            old_moves.push((m.item_id.clone(), old_from, old_track));
            moved_ids.push(m.item_id.clone());
            delta.affected_item_ids.push(m.item_id.clone());
            delta
                .affected_frame_ranges
                .push((old_from.min(m.new_from), old_from.max(m.new_from) + dur));
        }

        // When both clips of a transition moved together onto the same track, carry the transition's
        // track_id along with them before running transition repair.
        let moved_set: HashSet<&str> = moved_ids.iter().map(String::as_str).collect();
        let track_updates: Vec<(usize, String)> = tl
            .transitions
            .iter()
            .enumerate()
            .filter_map(|(idx, tr)| {
                if moved_set.contains(tr.left_clip_id.as_str())
                    && moved_set.contains(tr.right_clip_id.as_str())
                {
                    let left_track = item_track_id_in_tl(tl, &tr.left_clip_id)?;
                    let right_track = item_track_id_in_tl(tl, &tr.right_clip_id)?;
                    if left_track == right_track && tr.track_id != left_track {
                        return Some((idx, left_track.to_owned()));
                    }
                }
                None
            })
            .collect();
        for (idx, new_tid) in track_updates {
            tl.transitions[idx].track_id = new_tid;
        }
    }

    if repair_transitions && !moved_ids.is_empty() {
        let (_, breakages) = repair_timeline_transitions(project, composition_id, &moved_ids)?;
        if !breakages.is_empty() {
            delta.transition_breakages.extend(breakages);
        }
    }

    let tl = timeline_mut(project, composition_id)?;
    let old_transitions = (tl.transitions != trans_before).then_some(trans_before);
    recompute_timeline_derived(tl);

    if !moved_ids.is_empty() {
        delta.changes.push(ChangeKind::Items);
    }
    if old_transitions.is_some() {
        delta.changes.push(ChangeKind::Transitions);
    }

    let inv = InverseOp::RestoreMovedItems(Box::new(MovedItemsUndo {
        composition_id: composition_id.map(str::to_owned),
        moves: old_moves,
        old_transitions,
    }));
    commit_validated(project, composition_id, inv, "moveItems")
}

fn exec_duplicate_items(
    project: &mut Project,
    composition_id: Option<&str>,
    copies: &[DuplicateItemSpec],
    copy_transitions: bool,
    copy_keyframes: bool,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let mut new_ids_seen = HashSet::with_capacity(copies.len());
    {
        let tl = timeline_mut(project, composition_id)?;
        for spec in copies {
            if spec.new_from < 0 {
                return Err(invalid("duplicateItems requires newFrom >= 0"));
            }
            if spec.new_id.is_empty() {
                return Err(invalid("duplicateItems requires non-empty newId"));
            }
            if !new_ids_seen.insert(spec.new_id.as_str()) || has_item_id(tl, &spec.new_id) {
                return Err(invalid(format!("item `{}` already exists", spec.new_id)));
            }
            if item_track_id_in_tl(tl, &spec.source_id).is_none() {
                return Err(not_found(format!("item `{}`", spec.source_id)));
            }
            if !tl.tracks.iter().any(|t| t.id == spec.new_track_id) {
                return Err(not_found(format!("track `{}`", spec.new_track_id)));
            }
        }
    }

    let old_to_new: HashMap<&str, &str> = copies
        .iter()
        .map(|c| (c.source_id.as_str(), c.new_id.as_str()))
        .collect();
    let new_track_by_old: HashMap<&str, &str> = copies
        .iter()
        .map(|c| (c.source_id.as_str(), c.new_track_id.as_str()))
        .collect();

    let mut created_item_ids = Vec::with_capacity(copies.len());
    let mut created_transition_ids = Vec::new();
    let mut created_keyframe_ids = Vec::new();

    {
        let tl = timeline_mut(project, composition_id)?;
        for spec in copies {
            let origin = spec
                .new_origin_id
                .clone()
                .unwrap_or_else(|| spec.new_id.clone());
            if let Some(src) = tl.layers.iter().find(|l| l.id == spec.source_id).cloned() {
                let mut cloned = src;
                cloned.id = spec.new_id.clone();
                cloned.from = spec.new_from;
                cloned.track_id = spec.new_track_id.clone();
                cloned.origin_id = Some(origin);
                cloned.linked_group_id = spec.new_linked_group_id.clone();
                if let Content::Video { clip, .. } = &mut cloned.content {
                    clip.from = spec.new_from;
                    clip.span_from = spec.new_from;
                }
                if let Some(binding) = &mut cloned.parent
                    && let Some(parent_id) = binding.parent.as_deref()
                    && let Some(&mapped) = old_to_new.get(parent_id)
                {
                    binding.parent = Some(mapped.to_owned());
                }
                let span = (cloned.from, cloned.from + cloned.duration_in_frames);
                tl.layers.push(cloned);
                if let Some(ext) = tl.extrusions.get(&spec.source_id).copied() {
                    tl.extrusions.insert(spec.new_id.clone(), ext);
                }
                delta.affected_frame_ranges.push(span);
            } else if let Some(src) = tl.masks.iter().find(|m| m.id == spec.source_id).cloned() {
                let mut cloned = src;
                cloned.id = spec.new_id.clone();
                cloned.from = spec.new_from;
                cloned.track_id = spec.new_track_id.clone();
                if let Some(binding) = &mut cloned.parent
                    && let Some(parent_id) = binding.parent.as_deref()
                    && let Some(&mapped) = old_to_new.get(parent_id)
                {
                    binding.parent = Some(mapped.to_owned());
                }
                let span = (cloned.from, cloned.from + cloned.duration_in_frames);
                tl.masks.push(cloned);
                delta.affected_frame_ranges.push(span);
            } else if let Some(src) = tl
                .controllers
                .iter()
                .find(|c| c.id == spec.source_id)
                .cloned()
            {
                let mut cloned = src;
                cloned.id = spec.new_id.clone();
                cloned.from = spec.new_from;
                cloned.track_id = spec.new_track_id.clone();
                if let Some(binding) = &mut cloned.parent
                    && let Some(parent_id) = binding.parent.as_deref()
                    && let Some(&mapped) = old_to_new.get(parent_id)
                {
                    binding.parent = Some(mapped.to_owned());
                }
                let span = (cloned.from, cloned.from + cloned.duration_in_frames);
                tl.controllers.push(cloned);
                delta.affected_frame_ranges.push(span);
            } else if let Some(src) = tl
                .adjustments
                .iter()
                .find(|a| a.id == spec.source_id)
                .cloned()
            {
                let mut cloned = src;
                cloned.id = spec.new_id.clone();
                cloned.from = spec.new_from;
                cloned.track_id = spec.new_track_id.clone();
                let span = (cloned.from, cloned.from + cloned.duration_in_frames);
                tl.adjustments.push(cloned);
                delta.affected_frame_ranges.push(span);
            } else if let Some(src) = tl.audio.iter().find(|a| a.id == spec.source_id).cloned() {
                let mut cloned = src;
                cloned.id = spec.new_id.clone();
                cloned.from = spec.new_from;
                cloned.track_id = spec.new_track_id.clone();
                cloned.origin_id = Some(origin);
                cloned.linked_group_id = spec.new_linked_group_id.clone();
                let span = (cloned.from, cloned.from + cloned.duration_in_frames);
                tl.audio.push(cloned);
                delta.affected_frame_ranges.push(span);
            }
            created_item_ids.push(spec.new_id.clone());
            delta.affected_item_ids.push(spec.new_id.clone());
            delta
                .split_origins
                .push((spec.source_id.clone(), spec.new_id.clone()));
        }

        if copy_transitions && !copies.is_empty() {
            let mut used_tr_ids: HashSet<String> =
                tl.transitions.iter().map(|t| t.id.clone()).collect();
            let mut cloned_transitions = Vec::new();
            for tr in &tl.transitions {
                let Some(&new_left) = old_to_new.get(tr.left_clip_id.as_str()) else {
                    continue;
                };
                let Some(&new_right) = old_to_new.get(tr.right_clip_id.as_str()) else {
                    continue;
                };
                let Some(&left_track) = new_track_by_old.get(tr.left_clip_id.as_str()) else {
                    continue;
                };
                let Some(&right_track) = new_track_by_old.get(tr.right_clip_id.as_str()) else {
                    continue;
                };
                if left_track != right_track {
                    continue;
                }
                let mut candidate_id = format!("{}-dup-{}", tr.id, new_left);
                let mut suffix = 2usize;
                while used_tr_ids.contains(&candidate_id) {
                    candidate_id = format!("{}-dup-{}-{suffix}", tr.id, new_left);
                    suffix += 1;
                }
                used_tr_ids.insert(candidate_id.clone());
                let mut next = tr.clone();
                next.id = candidate_id.clone();
                next.left_clip_id = new_left.to_owned();
                next.right_clip_id = new_right.to_owned();
                next.track_id = left_track.to_owned();
                created_transition_ids.push(candidate_id);
                cloned_transitions.push(next);
            }
            if !cloned_transitions.is_empty() {
                tl.transitions.extend(cloned_transitions);
                delta.changes.push(ChangeKind::Transitions);
            }
        }

        if copy_keyframes && !copies.is_empty() {
            let mut cloned_kfs = Vec::new();
            for spec in copies {
                let Some(src_kf) = tl.keyframes.get(&spec.source_id).cloned() else {
                    continue;
                };
                let mut next_kf = src_kf;
                for link in &mut next_kf.links {
                    if let Some(&mapped) = old_to_new.get(link.source_item.as_str()) {
                        link.source_item = mapped.to_owned();
                    }
                }
                for ctrl in &mut next_kf.controls {
                    if ctrl.kind == ExpressionControlKind::Layer {
                        match &mut ctrl.value {
                            PropertyValue::Enum(val) | PropertyValue::Text(val) => {
                                if let Some(&mapped) = old_to_new.get(val.as_str()) {
                                    *val = mapped.to_owned();
                                }
                            }
                            _ => {}
                        }
                    }
                }
                created_keyframe_ids.push(spec.new_id.clone());
                cloned_kfs.push((spec.new_id.clone(), next_kf));
            }
            if !cloned_kfs.is_empty() {
                for (id, kf) in cloned_kfs {
                    tl.keyframes.insert(id, kf);
                }
                delta.changes.push(ChangeKind::Keyframes);
            }
        }

        recompute_timeline_derived(tl);
    }

    if !created_item_ids.is_empty() {
        delta.changes.push(ChangeKind::Items);
    }

    let inv = InverseOp::RemoveDuplicatedItems(Box::new(DuplicatedItemsUndo {
        composition_id: composition_id.map(str::to_owned),
        item_ids: created_item_ids,
        transition_ids: created_transition_ids,
        keyframe_item_ids: created_keyframe_ids,
    }));
    commit_validated(project, composition_id, inv, "duplicateItems")
}

#[allow(clippy::too_many_arguments)]
fn exec_update_transition(
    project: &mut Project,
    composition_id: Option<&str>,
    transition_id: &str,
    duration_in_frames: Option<f64>,
    presentation: Option<&str>,
    direction: Option<Option<&str>>,
    timing: Option<&str>,
    alignment: Option<f64>,
    bezier_points: Option<Option<[f64; 4]>>,
    properties: Option<&std::collections::BTreeMap<String, TransitionPropertySpec>>,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    if let Some(d) = duration_in_frames
        && (!d.is_finite() || d <= 0.0)
    {
        return Err(invalid("transition duration must be positive"));
    }
    if let Some(pres) = presentation
        && !is_supported_transition(pres)
    {
        return Err(invalid(format!("unsupported transition `{pres}`")));
    }
    if let Some(align) = alignment
        && (!align.is_finite() || !(0.0..=1.0).contains(&align))
    {
        return Err(invalid("transition alignment must be in 0..=1"));
    }
    let parsed_bezier = match bezier_points {
        None => None,
        Some(None) => Some(None),
        Some(Some([x1, y1, x2, y2])) => {
            if !x1.is_finite() || !y1.is_finite() || !x2.is_finite() || !y2.is_finite() {
                return Err(invalid("transition bezierPoints must be finite"));
            }
            Some(Some(Bezier { x1, y1, x2, y2 }))
        }
    };
    let parsed_props = properties.map(parse_transition_properties).transpose()?;

    let tl = timeline_mut(project, composition_id)?;
    let idx = tl
        .transitions
        .iter()
        .position(|t| t.id == transition_id)
        .ok_or_else(|| not_found(format!("transition `{transition_id}`")))?;

    let mut next = tl.transitions[idx].clone();
    if let Some(d) = duration_in_frames {
        next.duration_in_frames = d;
    }
    if let Some(pres) = presentation {
        next.presentation = pres.to_owned();
    }
    if let Some(dir_opt) = direction {
        next.direction = parse_transition_direction(dir_opt, &next.presentation)?;
    }
    let existing_bezier = match next.timing {
        Timing::CubicBezier(b) => b,
        _ => None,
    };
    let next_bezier = match parsed_bezier {
        Some(b) => b,
        None => existing_bezier,
    };
    if let Some(t_name) = timing {
        next.timing = parse_transition_timing(Some(t_name), next_bezier)?;
    } else if parsed_bezier.is_some() && matches!(next.timing, Timing::CubicBezier(_)) {
        next.timing = Timing::CubicBezier(next_bezier);
    }
    if let Some(align) = alignment {
        next.alignment = Some(align);
    }
    if let Some(props) = parsed_props {
        next.properties = props;
    }

    let old = std::mem::replace(&mut tl.transitions[idx], next);
    recompute_timeline_derived(tl);
    delta.changes.push(ChangeKind::Transitions);
    delta.affected_item_ids.push(transition_id.to_owned());

    Ok(InverseOp::RestoreUpdatedTransition {
        composition_id: composition_id.map(str::to_owned),
        transition: old,
    })
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    match inv {
        InverseOp::RestoreTracksAndOrphans(undo) => {
            let tl = timeline_mut(project, undo.composition_id.as_deref())?;
            tl.tracks = undo.old_tracks.clone();
            let mut affected = Vec::new();
            for item in undo.removed_items.iter().rev() {
                affected.push(restore_snapshot_item(tl, item.clone()));
            }
            for (idx, cam) in undo.removed_cameras.iter().rev() {
                let pos = (*idx).min(tl.cameras.len());
                affected.push(cam.id.clone());
                tl.cameras.insert(pos, cam.clone());
            }
            for (idx, light) in undo.removed_lights.iter().rev() {
                let pos = (*idx).min(tl.lights.len());
                affected.push(light.id.clone());
                tl.lights.insert(pos, light.clone());
            }
            for (id, kf) in &undo.removed_keyframes {
                tl.keyframes.insert(id.clone(), kf.clone());
            }
            for (id, ext) in &undo.removed_extrusions {
                tl.extrusions.insert(id.clone(), *ext);
            }
            let mut changes = vec![ChangeKind::Tracks];
            if !undo.removed_items.is_empty()
                || !undo.removed_cameras.is_empty()
                || !undo.removed_lights.is_empty()
            {
                changes.push(ChangeKind::Items);
            }
            if !undo.removed_keyframes.is_empty() {
                changes.push(ChangeKind::Keyframes);
            }
            if let Some(tr) = &undo.old_transitions {
                tl.transitions = tr.clone();
                changes.push(ChangeKind::Transitions);
            }
            recompute_timeline_derived(tl);
            Ok(make_delta(
                delta_command,
                undo.composition_id.clone(),
                changes,
                affected,
            ))
        }
        InverseOp::RestoreUpsertedItems(undo) => {
            let tl = timeline_mut(project, undo.composition_id.as_deref())?;
            let mut affected = Vec::with_capacity(undo.items.len());
            for (id, prev) in undo.items.iter().rev() {
                remove_item_only(tl, id);
                if let Some(snap) = prev {
                    restore_snapshot_item(tl, snap.clone());
                }
                affected.push(id.clone());
            }
            for (id, prev_ext) in undo.extrusions.iter().rev() {
                match prev_ext {
                    Some(ext) => {
                        tl.extrusions.insert(id.clone(), *ext);
                    }
                    None => {
                        tl.extrusions.remove(id);
                    }
                }
            }
            let mut changes = vec![ChangeKind::Items];
            if let Some(tr) = &undo.old_transitions {
                tl.transitions = tr.clone();
                changes.push(ChangeKind::Transitions);
            }
            recompute_timeline_derived(tl);
            Ok(make_delta(
                delta_command,
                undo.composition_id.clone(),
                changes,
                affected,
            ))
        }
        InverseOp::RestoreRemovedItems(undo) => {
            let tl = timeline_mut(project, undo.composition_id.as_deref())?;
            let mut affected = Vec::with_capacity(undo.items.len());
            for item in undo.items.iter().rev() {
                affected.push(restore_snapshot_item(tl, item.clone()));
            }
            for (id, kf) in &undo.keyframes {
                tl.keyframes.insert(id.clone(), kf.clone());
            }
            for (id, ext) in &undo.extrusions {
                tl.extrusions.insert(id.clone(), *ext);
            }
            let mut changes = vec![ChangeKind::Items];
            if !undo.keyframes.is_empty() {
                changes.push(ChangeKind::Keyframes);
            }
            if let Some(tr) = &undo.old_transitions {
                tl.transitions = tr.clone();
                changes.push(ChangeKind::Transitions);
            }
            recompute_timeline_derived(tl);
            Ok(make_delta(
                delta_command,
                undo.composition_id.clone(),
                changes,
                affected,
            ))
        }
        InverseOp::RestoreMovedItems(undo) => {
            let tl = timeline_mut(project, undo.composition_id.as_deref())?;
            let mut affected = Vec::with_capacity(undo.moves.len());
            for (item_id, old_from, old_track) in undo.moves.iter().rev() {
                let _ = set_item_pos(tl, item_id, *old_from, &Some(old_track.clone()));
                affected.push(item_id.clone());
            }
            let mut changes = vec![ChangeKind::Items];
            if let Some(tr) = &undo.old_transitions {
                tl.transitions = tr.clone();
                changes.push(ChangeKind::Transitions);
            }
            recompute_timeline_derived(tl);
            Ok(make_delta(
                delta_command,
                undo.composition_id.clone(),
                changes,
                affected,
            ))
        }
        InverseOp::RemoveDuplicatedItems(undo) => {
            let tl = timeline_mut(project, undo.composition_id.as_deref())?;
            let item_set: HashSet<&str> = undo.item_ids.iter().map(String::as_str).collect();
            tl.layers.retain(|l| !item_set.contains(l.id.as_str()));
            tl.masks.retain(|m| !item_set.contains(m.id.as_str()));
            tl.controllers.retain(|c| !item_set.contains(c.id.as_str()));
            tl.adjustments.retain(|a| !item_set.contains(a.id.as_str()));
            tl.audio.retain(|a| !item_set.contains(a.id.as_str()));
            for id in &undo.item_ids {
                tl.extrusions.remove(id);
            }
            for id in &undo.keyframe_item_ids {
                tl.keyframes.remove(id);
            }
            let mut changes = vec![ChangeKind::Items];
            if !undo.keyframe_item_ids.is_empty() {
                changes.push(ChangeKind::Keyframes);
            }
            if !undo.transition_ids.is_empty() {
                let tr_set: HashSet<&str> =
                    undo.transition_ids.iter().map(String::as_str).collect();
                tl.transitions.retain(|t| !tr_set.contains(t.id.as_str()));
                changes.push(ChangeKind::Transitions);
            }
            recompute_timeline_derived(tl);
            Ok(make_delta(
                delta_command,
                undo.composition_id.clone(),
                changes,
                undo.item_ids.clone(),
            ))
        }
        InverseOp::RestoreUpdatedTransition {
            composition_id,
            transition,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if let Some(slot) = tl.transitions.iter_mut().find(|t| t.id == transition.id) {
                *slot = transition.clone();
            }
            recompute_timeline_derived(tl);
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                vec![ChangeKind::Transitions],
                vec![transition.id.clone()],
            ))
        }
        _ => Err(invalid("unsupported structure inverse op")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Session;

    const BASE_DOC: &str = r##"{
        "schemaVersion": "2.1",
        "id": "p-struct",
        "name": "StructTest",
        "metadata": { "width": 1920, "height": 1080, "fps": 30 },
        "timeline": {
            "tracks": [
                { "id": "v1", "order": 0, "visible": true, "pan": 0.25, "volume": 0 },
                { "id": "v2", "order": 1, "visible": true, "volume": 0 }
            ],
            "items": [
                {
                    "id": "c1", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 60,
                    "mediaId": "m1", "sourceStart": 0, "sourceEnd": 60, "sourceFps": 30, "sourceDuration": 200,
                    "audioChannelMap": [0],
                    "shadowRemoval": { "mark": { "sourceFrame": 5, "x": 0.5, "y": 0.5 }, "pending": { "jobId": "j1" } }
                },
                {
                    "id": "c2", "type": "video", "trackId": "v1", "from": 60, "durationInFrames": 60,
                    "mediaId": "m2", "sourceStart": 20, "sourceEnd": 80, "sourceFps": 30, "sourceDuration": 200
                }
            ],
            "transitions": [
                {
                    "id": "tr1", "presentation": "fade", "timing": "linear",
                    "leftClipId": "c1", "rightClipId": "c2", "trackId": "v1",
                    "durationInFrames": 10, "alignment": 0.5
                }
            ],
            "keyframes": [
                {
                    "itemId": "c1",
                    "lanes": [{ "property": "opacity", "keyframes": [{ "frame": 0, "value": 1, "easing": "linear" }] }],
                    "controls": [{ "id": "ctrl1", "name": "Target", "kind": "layer", "value": "c2" }]
                }
            ],
            "compositions": []
        }
    }"##;

    #[test]
    fn set_tracks_preserves_routing_prunes_orphans_and_undoes() {
        let mut s = Session::from_json(BASE_DOC, 1).expect("open");
        let initial = s.to_json().expect("initial");

        // Refuses dropping non-empty track when prune_orphans = false.
        let err = s
            .apply(
                Command::SetTracks {
                    composition_id: None,
                    tracks_json: r#"[{"id":"v2","order":0,"visible":true}]"#.into(),
                    prune_orphans: false,
                },
                None,
            )
            .expect_err("must refuse dropping non-empty track");
        assert!(matches!(err, SessionError::Invalid { .. }));

        // Updating v1 preserves engine-owned pan=0.25; pruning v2 keeps v1 intact.
        s.apply(
            Command::SetTracks {
                composition_id: None,
                tracks_json: r#"[{"id":"v1","order":2,"visible":false}]"#.into(),
                prune_orphans: true,
            },
            None,
        )
        .expect("setTracks v1");
        assert_eq!(s.project().timeline.tracks.len(), 1);
        assert!((s.project().timeline.tracks[0].routing.pan - 0.25).abs() < 1e-9);
        assert!(!s.project().timeline.tracks[0].visible);

        // Pruning v1 removes c1, c2, tr1, keyframes, and shadowRemoval; undo restores exact JSON!
        s.apply(
            Command::SetTracks {
                composition_id: None,
                tracks_json: r#"[{"id":"v3","order":0,"visible":true}]"#.into(),
                prune_orphans: true,
            },
            None,
        )
        .expect("prune all");
        assert!(s.project().timeline.layers.is_empty());
        assert!(s.project().timeline.transitions.is_empty());
        assert!(s.project().timeline.keyframes.is_empty());

        s.undo(None).expect("undo prune");
        s.undo(None).expect("undo first setTracks");
        assert_eq!(s.to_json().expect("restored"), initial);
    }

    #[test]
    fn upsert_move_duplicate_remove_and_transition_update_round_trip() {
        let mut s = Session::from_json(BASE_DOC, 1).expect("open");
        let initial = s.to_json().expect("initial");

        // 1. UpsertItems updates c1 preserving audioChannelMap=[0] and updates shadowRemoval.
        s.apply(
            Command::UpsertItems {
                composition_id: None,
                items_json: r##"[{
                    "id": "c1", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 60,
                    "mediaId": "m1", "sourceStart": 0, "sourceEnd": 60, "sourceFps": 30, "sourceDuration": 200,
                    "shadowRemoval": { "mark": { "sourceFrame": 9, "x": 0.2, "y": 0.3 } }
                }]"##
                .into(),
                repair_transitions: true,
            },
            None,
        )
        .expect("upsert c1");
        let Content::Video { embedded_audio, .. } = &s.project().timeline.layers[0].content else {
            panic!("expected video");
        };
        assert_eq!(embedded_audio.channel_map, Some(vec![0]));
        assert!(s.to_json().expect("json").contains("\"sourceFrame\":9"));

        // 2. MoveItems moves both c1 and c2 onto v2 -> transition tr1 retargets to v2!
        s.apply(
            Command::MoveItems {
                composition_id: None,
                moves: vec![
                    MoveItemTarget {
                        item_id: "c1".into(),
                        new_from: 10,
                        new_track_id: Some("v2".into()),
                    },
                    MoveItemTarget {
                        item_id: "c2".into(),
                        new_from: 70,
                        new_track_id: Some("v2".into()),
                    },
                ],
                repair_transitions: true,
            },
            None,
        )
        .expect("move pair");
        assert_eq!(s.project().timeline.transitions.len(), 1);
        assert_eq!(s.project().timeline.transitions[0].track_id, "v2");

        // 3. UpdateTransition updates timing + bezierPoints + duration.
        s.apply(
            Command::UpdateTransition {
                composition_id: None,
                transition_id: "tr1".into(),
                duration_in_frames: Some(16.0),
                presentation: Some("wipe".into()),
                direction: Some(Some("from-right".into())),
                timing: Some("cubic-bezier".into()),
                alignment: Some(0.25),
                bezier_points: Some(Some([0.2, 0.1, 0.8, 0.9])),
                properties: None,
            },
            None,
        )
        .expect("update transition");
        let tr = &s.project().timeline.transitions[0];
        assert_eq!(tr.presentation, "wipe");
        assert_eq!(tr.direction, 1);
        assert_eq!(tr.duration_in_frames, 16.0);
        assert!(matches!(tr.timing, Timing::CubicBezier(Some(_))));

        // 4. DuplicateItems clones c1 & c2, copies internal tr1, remaps layer control c2 -> c2-dup,
        //    and clones shadowRemoval metadata onto c1-dup (without pending)!
        let dup_delta = s
            .apply(
                Command::DuplicateItems {
                    composition_id: None,
                    copies: vec![
                        DuplicateItemSpec {
                            source_id: "c1".into(),
                            new_id: "c1-dup".into(),
                            new_from: 200,
                            new_track_id: "v2".into(),
                            new_linked_group_id: Some("g-dup".into()),
                            new_origin_id: Some("orig-1".into()),
                        },
                        DuplicateItemSpec {
                            source_id: "c2".into(),
                            new_id: "c2-dup".into(),
                            new_from: 260,
                            new_track_id: "v2".into(),
                            new_linked_group_id: Some("g-dup".into()),
                            new_origin_id: Some("orig-2".into()),
                        },
                    ],
                    copy_transitions: true,
                    copy_keyframes: true,
                },
                None,
            )
            .expect("duplicate pair");
        assert_eq!(dup_delta.split_origins.len(), 2);
        assert_eq!(s.project().timeline.transitions.len(), 2);
        let dup_kf = s
            .project()
            .timeline
            .keyframes
            .get("c1-dup")
            .expect("dup kf");
        assert_eq!(
            dup_kf.controls[0].value,
            PropertyValue::Enum("c2-dup".into())
        );
        let after_dup_json = s.to_json().expect("after dup");
        assert!(after_dup_json.contains("c1-dup"));

        // 5. RemoveItems removes the duplicates cleanly.
        s.apply(
            Command::RemoveItems {
                composition_id: None,
                item_ids: vec!["c1-dup".into(), "c2-dup".into(), "nonexistent".into()],
                repair_transitions: true,
            },
            None,
        )
        .expect("remove duplicates");
        assert_eq!(s.project().timeline.layers.len(), 2);
        assert_eq!(s.project().timeline.transitions.len(), 1);

        // Undo all 5 steps -> exact original JSON!
        for _ in 0..5 {
            s.undo(None).expect("undo");
        }
        assert_eq!(s.to_json().expect("restored"), initial);
    }

    #[test]
    fn composition_audio_bus_keyframes_and_cross_scope_batch_round_trip() {
        let mut s = Session::from_json(BASE_DOC, 1).expect("open");
        let initial = s.to_json().expect("initial");

        // UpsertComposition + UpdateComposition + SetAudioBusState + SetItemKeyframes in one
        // cross-scope Batch, then undo in 1 step!
        s.apply(
            Command::Batch {
                composition_id: None,
                cross_scope: true,
                commands: vec![
                    Command::UpsertComposition {
                        composition_id: None,
                        composition_json: r##"{
                            "id": "sub1", "fps": 30, "width": 1280, "height": 720, "durationInFrames": 90,
                            "tracks": [{"id": "sv1", "order": 0, "visible": true}],
                            "items": [{"id": "sclip", "type": "image", "trackId": "sv1", "from": 0, "durationInFrames": 30, "mediaId": "img1"}],
                            "transitions": [], "keyframes": []
                        }"##
                        .into(),
                    },
                    Command::UpdateComposition {
                        id: "sub1".into(),
                        composition_id: None,
                        fps: Some(60.0),
                        duration_in_frames: Some(180),
                        width: Some(1920.0),
                        height: Some(1080.0),
                        background: Some(Some([16, 32, 48])),
                    },
                    Command::SetAudioBusState {
                        composition_id: Some("sub1".into()),
                        master_bus_db: Some(-3.5),
                        bus_audio_eq_json: Some(Some(r#"{"enabled":true,"outputGainDb":2.0}"#.into())),
                    },
                    Command::SetItemKeyframes {
                        composition_id: None,
                        item_id: "c1".into(),
                        keyframes_json: Some(
                            r#"{"itemId":"c1","lanes":[{"property":"opacity","keyframes":[{"frame":0,"value":0.5,"easing":"linear"}]}]}"#
                                .into(),
                        ),
                    },
                ],
            },
            None,
        )
        .expect("cross-scope batch");

        let sub = s.project().compositions.get("sub1").expect("sub1");
        assert_eq!(sub.fps, 60.0);
        assert_eq!(sub.duration_in_frames, 180);
        assert_eq!(sub.background, Some([16, 32, 48]));
        assert!(sub.bus_audio_eq.as_ref().is_some_and(|eq| eq.enabled));
        assert!((s.project().master_bus_db - (-3.5)).abs() < 1e-9);
        // SetItemKeyframes preserved engine-owned expression control `ctrl1` on c1!
        assert_eq!(
            s.project()
                .timeline
                .keyframes
                .get("c1")
                .expect("kf")
                .controls
                .len(),
            1
        );

        s.undo(None)
            .expect("single undo restores entire cross-scope batch");
        assert_eq!(s.to_json().expect("restored"), initial);
    }

    #[test]
    fn review_fixes_track_eq_new_comp_engine_owned_bus_undo_cross_scope_redo_and_3d_guards() {
        let doc = r#"{
            "schemaVersion": "2.1",
            "id": "p-review",
            "name": "Review",
            "metadata": { "width": 640, "height": 360, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "t1", "order": 0, "visible": true, "volume": 0 }],
                "items": [
                    { "id": "c1", "type": "image", "trackId": "t1", "from": 0, "durationInFrames": 30, "mediaId": "m1" }
                ],
                "cameras": [
                    { "id": "cam1", "name": "Cam", "trackId": "t1", "from": 0, "durationInFrames": 30, "mode": "oneNode", "position": [0, 0, -500], "pointOfInterest": [0, 0, 0] }
                ],
                "compositions": []
            }
        }"#;
        let mut s = Session::from_json(doc, 1).expect("open");

        // 1. Track audioEq round-trips through SetTracks and undoes cleanly.
        s.apply(
            Command::SetTracks {
                composition_id: None,
                tracks_json: r#"[{"id":"t1","order":0,"visible":true,"volume":0,"audioEq":{"enabled":true,"lowGainDb":3.5}}]"#.into(),
                prune_orphans: false,
            },
            None,
        )
        .expect("set track eq");
        assert!(
            s.project().timeline.tracks[0]
                .audio_eq
                .as_ref()
                .is_some_and(|eq| eq.enabled && (eq.low_gain_db - 3.5).abs() < 1e-6)
        );
        let serialized = s.to_json().expect("json");
        assert!(serialized.contains("\"audioEq\""));
        s.undo(None).expect("undo track eq");
        assert!(s.project().timeline.tracks[0].audio_eq.is_none());

        // 2. UpsertComposition on a NEW composition preserves engine-owned controls & keyframe controls.
        let new_comp = r#"{
            "id": "sub1",
            "fps": 30,
            "width": 640,
            "height": 360,
            "durationInFrames": 60,
            "tracks": [{"id": "st1", "order": 0, "visible": true}],
            "items": [{"id": "sc1", "type": "image", "trackId": "st1", "from": 0, "durationInFrames": 30, "mediaId": "m1"}],
            "keyframes": [{"itemId": "sc1", "controls": [{"id": "k1", "name": "Amt", "kind": "slider", "value": 42}]}]
        }"#;
        s.apply(
            Command::UpsertComposition {
                composition_id: None,
                composition_json: new_comp.into(),
            },
            None,
        )
        .expect("upsert new comp");
        assert_eq!(
            s.project().compositions["sub1"].timeline.keyframes["sc1"]
                .controls
                .len(),
            1
        );

        // 3. SetAudioBusState on sub1 (master_bus_db: None) undo must NOT overwrite root master_bus_db.
        s.apply(
            Command::SetAudioBusState {
                composition_id: Some("sub1".into()),
                master_bus_db: None,
                bus_audio_eq_json: Some(Some(r#"{"enabled":true,"outputGainDb":1.5}"#.into())),
            },
            None,
        )
        .expect("sub1 bus eq");
        s.apply(
            Command::SetAudioBusState {
                composition_id: None,
                master_bus_db: Some(-6.0),
                bus_audio_eq_json: None,
            },
            None,
        )
        .expect("root master db");
        s.undo(Some("sub1")).expect("undo sub1 bus eq");
        assert!(
            (s.project().master_bus_db - (-6.0)).abs() < 1e-9,
            "sub1 bus EQ undo must not clobber root master_bus_db"
        );
        assert!(s.project().compositions["sub1"].bus_audio_eq.is_none());
        assert_eq!(s.redo_depth(Some("sub1")), 1);

        // 4. Cross-scope batch touching sub1 invalidates sub1's redo stack.
        s.apply(
            Command::Batch {
                composition_id: None,
                cross_scope: true,
                commands: vec![Command::UpdateComposition {
                    id: "sub1".into(),
                    composition_id: None,
                    fps: None,
                    duration_in_frames: Some(90),
                    width: None,
                    height: None,
                    background: None,
                }],
            },
            None,
        )
        .expect("cross-scope update");
        assert_eq!(s.redo_depth(Some("sub1")), 0);

        // 5. MoveItems with [valid layer, 3D camera] fails BEFORE mutating valid layer.
        assert!(
            s.apply(
                Command::MoveItems {
                    composition_id: None,
                    moves: vec![
                        MoveItemTarget {
                            item_id: "c1".into(),
                            new_from: 50,
                            new_track_id: None,
                        },
                        MoveItemTarget {
                            item_id: "cam1".into(),
                            new_from: 10,
                            new_track_id: None,
                        },
                    ],
                    repair_transitions: false,
                },
                None,
            )
            .is_err()
        );
        assert_eq!(s.project().timeline.layers[0].from, 0);

        // 6. DuplicateItems with 3D camera is refused without creating phantom keyframes.
        assert!(
            s.apply(
                Command::DuplicateItems {
                    composition_id: None,
                    copies: vec![DuplicateItemSpec {
                        source_id: "cam1".into(),
                        new_id: "cam1-dup".into(),
                        new_from: 10,
                        new_track_id: "t1".into(),
                        new_linked_group_id: None,
                        new_origin_id: None,
                    }],
                    copy_transitions: false,
                    copy_keyframes: true,
                },
                None,
            )
            .is_err()
        );
        assert!(!s.project().timeline.keyframes.contains_key("cam1-dup"));
    }

    #[test]
    fn patch_items_preserves_authoritative_geometry_engine_fields_and_metadata_siblings() {
        let doc = r#"{
            "schemaVersion": "2.1",
            "metadata": { "width": 1920, "height": 1080, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "t1", "order": 0, "visible": true }],
                "items": [{
                    "id": "v1",
                    "type": "video",
                    "trackId": "t1",
                    "from": 0,
                    "durationInFrames": 100,
                    "mediaId": "m1",
                    "src": "file:///clip.mp4",
                    "audioSrc": "embedded",
                    "sourceStart": 10,
                    "sourceEnd": 110,
                    "audioChannelMap": [0],
                    "metadata": { "multicam": { "id": "mc-1" } },
                    "shadowRemoval": { "mark": { "sourceFrame": 5, "x": 0.5, "y": 0.5 } }
                }]
            }
        }"#;
        let mut s = Session::from_json(doc, 1).unwrap();

        // Split v1 at frame 50 -> [0, 50) + [50, 100).
        s.apply(
            Command::SplitItems {
                composition_id: None,
                cuts: vec![crate::commands::SplitCut {
                    item_id: "v1".into(),
                    frame: 50,
                    new_item_id: Some("v1-r".into()),
                }],
                locked_track_ids: vec![],
                split_group_ids: None,
            },
            Some(1),
        )
        .unwrap();

        // Patch layerStyles + metadataPatch without sending any geometry fields:
        // must keep split [0, 50), audioChannelMap, embedded audio has_src/speaks,
        // sibling multicam metadata, and shadowRemoval mark intact.
        let cmd: Command =
            serde_json::from_value(crate::commands::normalize_command_json(serde_json::json!({
                "op": "patchItems",
                "patchesJson": serde_json::json!([{
                    "id": "v1",
                    "layerStyles": [{
                        "id": "s1",
                        "kind": "dropShadow",
                        "enabled": true,
                        "blur": 25.0,
                        "opacity": 0.8
                    }],
                    "metadataPatch": {
                        "particleSystem": { "birthRate": 500 }
                    }
                }]).to_string()
            })))
            .unwrap();
        s.apply(cmd, None).unwrap();

        let v1 = s
            .project()
            .timeline
            .layers
            .iter()
            .find(|l| l.id == "v1")
            .unwrap();
        assert_eq!((v1.from, v1.duration_in_frames), (0, 50));
        assert_eq!(v1.layer_styles.len(), 1);
        match &v1.content {
            Content::Video {
                speaks,
                embedded_audio,
                ..
            } => {
                assert!(
                    *speaks,
                    "embedded audio speaks must round-trip through patchItems"
                );
                assert!(
                    embedded_audio.has_src,
                    "embedded audio has_src must stay true"
                );
                assert_eq!(embedded_audio.channel_map.as_deref(), Some(&[0u16][..]));
            }
            _ => panic!("expected video"),
        }
        let meta = v1.metadata.as_ref().expect("metadata preserved");
        assert!(meta.get("multicam").is_some());
        assert!(meta.get("particleSystem").is_some());

        let out_str = s.to_json().unwrap();
        assert!(
            out_str.contains(r#""sourceFrame":5"#),
            "shadowRemoval mark must survive patchItems: {out_str}"
        );

        // Delete a metadata key and clear layerStyles with null, then undo & redo.
        s.apply(
            Command::PatchItems {
                composition_id: None,
                patches_json: serde_json::json!([{
                    "id": "v1",
                    "layerStyles": null,
                    "metadataPatch": { "multicam": null }
                }])
                .to_string(),
                repair_transitions: false,
            },
            None,
        )
        .unwrap();
        let v1_after = s
            .project()
            .timeline
            .layers
            .iter()
            .find(|l| l.id == "v1")
            .unwrap();
        assert!(v1_after.layer_styles.is_empty());
        assert!(
            v1_after
                .metadata
                .as_ref()
                .unwrap()
                .get("multicam")
                .is_none()
        );
        assert!(
            v1_after
                .metadata
                .as_ref()
                .unwrap()
                .get("particleSystem")
                .is_some()
        );

        s.undo(None).unwrap();
        let v1_undone = s
            .project()
            .timeline
            .layers
            .iter()
            .find(|l| l.id == "v1")
            .unwrap();
        assert_eq!(v1_undone.layer_styles.len(), 1);
        assert!(
            v1_undone
                .metadata
                .as_ref()
                .unwrap()
                .get("multicam")
                .is_some()
        );

        s.redo(None).unwrap();
        let v1_redone = s
            .project()
            .timeline
            .layers
            .iter()
            .find(|l| l.id == "v1")
            .unwrap();
        assert!(v1_redone.layer_styles.is_empty());

        // Reject missing item, type change, duplicate id, and conflicting metadata + metadataPatch.
        assert!(matches!(
            s.apply(
                Command::PatchItems {
                    composition_id: None,
                    patches_json: r#"[{"id":"missing","layerStyles":null}]"#.into(),
                    repair_transitions: false,
                },
                None,
            ),
            Err(SessionError::NotFound { .. })
        ));
        assert!(matches!(
            s.apply(
                Command::PatchItems {
                    composition_id: None,
                    patches_json: r#"[{"id":"v1","type":"image"}]"#.into(),
                    repair_transitions: false,
                },
                None,
            ),
            Err(SessionError::Invalid { .. })
        ));
        assert!(matches!(
            s.apply(
                Command::PatchItems {
                    composition_id: None,
                    patches_json: r#"[{"id":"v1","metadata":{},"metadataPatch":{"a":1}}]"#.into(),
                    repair_transitions: false,
                },
                None,
            ),
            Err(SessionError::Invalid { .. })
        ));
        assert!(matches!(
            s.apply(
                Command::PatchItems {
                    composition_id: None,
                    patches_json:
                        r#"[{"id":"v1","layerStyles":null},{"id":"v1","layerStyles":null}]"#.into(),
                    repair_transitions: false,
                },
                None,
            ),
            Err(SessionError::Invalid { .. })
        ));
    }

    #[test]
    fn patch_items_rejects_unmuted_speed_curve_and_rolls_back_cleanly() {
        let mut s = Session::from_json(BASE_DOC, 1).expect("open");
        let before = s.to_json().expect("before");
        let patch = |p: &str| Command::PatchItems {
            composition_id: None,
            patches_json: p.into(),
            repair_transitions: false,
        };
        let curve = r#"{"keys":[{"frame":0,"speed":1.0},{"frame":30,"speed":2.0}]}"#;
        let bad = format!(r#"[{{"id":"c1","speedCurve":{curve}}}]"#);
        assert!(matches!(
            s.apply(patch(&bad), None),
            Err(SessionError::Invalid { .. })
        ));
        assert!(!s.is_dirty() && s.revision() == 1);
        assert_eq!(s.to_json().expect("unchanged"), before);

        let constant = r#"[{"id":"c1","speedCurve":{"keys":[{"frame":0,"speed":1.0}]}}]"#;
        s.apply(patch(constant), None).expect("constant curve");
        Project::parse(&s.to_json().expect("const json")).expect("const parseable");

        let muted = format!(r#"[{{"id":"c1","embeddedAudioMuted":true,"speedCurve":{curve}}}]"#);
        s.apply(patch(&muted), None).expect("muted curve");
        Project::parse(&s.to_json().expect("muted json")).expect("muted parseable");
        s.undo(None).expect("undo muted");
        s.undo(None).expect("undo constant");
        assert_eq!(s.to_json().expect("restored"), before);
    }
}
