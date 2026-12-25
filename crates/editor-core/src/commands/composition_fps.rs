use std::collections::{BTreeMap, HashMap, HashSet};

use super::nle_trim::scale_item_keyframes;
use super::timeline::recompute_timeline_derived;
use super::types::{CompositionWrapperTimingSnapshot, RedoWrapperSnapshot, RemovedItemSnapshot};
use super::{ChangeKind, SessionDelta, SessionError};
use crate::keyframes::{ItemKeyframes, UnifiedKeyframe};
use crate::motion::{MotionAnimationLayer, MotionModifier};
use crate::project::{Composition, Content, Project, Timeline};
use crate::text_motion::TextMotionEffect;
use crate::ui_meta::SessionUiMeta;

const MAX_SCALED_FRAME: f64 = (i64::MAX / 4) as f64;

fn scale_frame_i64(frame: i64, ratio: f64) -> i64 {
    let scaled = (frame as f64) * ratio;
    if !scaled.is_finite() {
        return 0;
    }
    scaled.round().clamp(0.0, MAX_SCALED_FRAME) as i64
}

fn scale_span(from: i64, dur: i64, ratio: f64) -> (i64, i64) {
    let new_from = scale_frame_i64(from, ratio);
    let old_end = from.saturating_add(dur);
    let new_end = scale_frame_i64(old_end, ratio).max(new_from.saturating_add(1));
    (new_from, new_end.saturating_sub(new_from).max(1))
}

fn scale_keyframes_vec(keyframes: &mut Vec<UnifiedKeyframe>, ratio: f64) {
    let mut by_frame: BTreeMap<i64, UnifiedKeyframe> = BTreeMap::new();
    for kf in keyframes.iter() {
        let next_frame = (kf.frame * ratio).round();
        let mut copy = kf.clone();
        copy.frame = next_frame;
        by_frame.insert(next_frame as i64, copy);
    }
    *keyframes = by_frame.into_values().collect();
}

fn scale_motion_layers_and_modifiers(
    motion_layers: &mut [MotionAnimationLayer],
    motion_modifiers: &mut [MotionModifier],
    ratio: f64,
) {
    for layer in motion_layers {
        for track in &mut layer.tracks {
            scale_keyframes_vec(&mut track.keyframes, ratio);
        }
    }
    for modifier in motion_modifiers {
        modifier.phase_frames *= ratio;
    }
}

fn scale_text_motion_effect(effect: &mut TextMotionEffect, ratio: f64) {
    effect.duration_frames = (effect.duration_frames * ratio).max(0.0);
    effect.stagger_frames = (effect.stagger_frames * ratio).max(0.0);
    effect.offset_frames = (effect.offset_frames * ratio).max(0.0);
}

#[derive(Clone)]
struct SpanEntry {
    id: String,
    track_id: String,
    old_from: i64,
    old_dur: i64,
    new_from: i64,
    new_dur: i64,
}

/// Computes rescaled `(from, duration_in_frames)` for every track-exclusive item in `tl`,
/// resolving any 1-frame rounding collisions on the same track so `validate_timeline` holds.
fn resolve_rescaled_spans(tl: &Timeline, ratio: f64) -> HashMap<String, (i64, i64, i64)> {
    let mut by_track: BTreeMap<String, Vec<SpanEntry>> = BTreeMap::new();
    let mut push = |id: &str, track_id: &str, from: i64, dur: i64| {
        let (new_from, new_dur) = scale_span(from, dur, ratio);
        by_track
            .entry(track_id.to_owned())
            .or_default()
            .push(SpanEntry {
                id: id.to_owned(),
                track_id: track_id.to_owned(),
                old_from: from,
                old_dur: dur,
                new_from,
                new_dur,
            });
    };
    for l in &tl.layers {
        push(&l.id, &l.track_id, l.from, l.duration_in_frames);
    }
    for m in &tl.masks {
        push(&m.id, &m.track_id, m.from, m.duration_in_frames);
    }
    for c in &tl.controllers {
        push(&c.id, &c.track_id, c.from, c.duration_in_frames);
    }
    for a in &tl.adjustments {
        push(&a.id, &a.track_id, a.from, a.duration_in_frames);
    }
    for a in &tl.audio {
        push(&a.id, &a.track_id, a.from, a.duration_in_frames);
    }

    let mut resolved: HashMap<String, (i64, i64, i64)> = HashMap::new();
    for mut entries in by_track.into_values() {
        entries.sort_by(|a, b| {
            a.old_from
                .cmp(&b.old_from)
                .then_with(|| {
                    a.old_from
                        .saturating_add(a.old_dur)
                        .cmp(&b.old_from.saturating_add(b.old_dur))
                })
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut i = 1usize;
        while i < entries.len() {
            let prev_end = entries[i - 1]
                .new_from
                .saturating_add(entries[i - 1].new_dur);
            if entries[i].new_from < prev_end {
                let overlap = prev_end.saturating_sub(entries[i].new_from);
                if entries[i].new_dur > overlap {
                    entries[i].new_from = prev_end;
                    entries[i].new_dur = entries[i].new_dur.saturating_sub(overlap);
                } else if entries[i - 1].new_dur > overlap {
                    entries[i - 1].new_dur = entries[i - 1].new_dur.saturating_sub(overlap);
                } else {
                    entries[i].new_from = prev_end;
                }
            }
            i += 1;
        }
        for entry in entries {
            let _ = &entry.track_id;
            resolved.insert(entry.id, (entry.old_dur, entry.new_from, entry.new_dur));
        }
    }
    resolved
}

fn rescale_timeline_contents(tl: &mut Timeline, ratio: f64) {
    let spans = resolve_rescaled_spans(tl, ratio);

    for layer in &mut tl.layers {
        let (old_dur, new_from, new_dur) = spans.get(&layer.id).copied().unwrap_or_else(|| {
            let (f, d) = scale_span(layer.from, layer.duration_in_frames, ratio);
            (layer.duration_in_frames, f, d)
        });
        layer.from = new_from;
        layer.duration_in_frames = new_dur;
        scale_motion_layers_and_modifiers(
            &mut layer.motion_layers,
            &mut layer.motion_modifiers,
            ratio,
        );
        match &mut layer.content {
            Content::Video {
                clip,
                embedded_audio,
                ..
            } => {
                clip.from = new_from;
                clip.span_from = new_from;
                clip.duration_in_frames = new_dur as f64;
                clip.timing.duration_in_frames = Some(new_dur as f64);
                if let Some(curve) = &clip.timing.speed_curve
                    && let Some(scaled) = curve.scale_frames(old_dur, new_dur)
                {
                    clip.timing.speed_curve = Some(scaled);
                }
                if clip.source_fps.is_none() {
                    let rem_frac = clip
                        .timing
                        .remainder
                        .take()
                        .map_or(0.0, |r| r.num as f64 / r.den as f64);
                    if let Some(ss) = &mut clip.timing.source_start {
                        *ss = ((*ss + rem_frac) * ratio).max(0.0);
                    } else if rem_frac != 0.0 {
                        clip.timing.source_start = Some((rem_frac * ratio).max(0.0));
                    }
                    if let Some(se) = &mut clip.timing.source_end {
                        let min_end = clip.timing.source_start.unwrap_or(0.0) + 1.0;
                        *se = (*se * ratio).max(min_end);
                    }
                    if let Some(sd) = &mut clip.source_duration {
                        *sd = (*sd * ratio).max(1.0);
                    }
                    clip.span_source_start = ((clip.span_source_start + rem_frac) * ratio).max(0.0);
                    embedded_audio.source_start_exact =
                        (embedded_audio.source_start_exact * ratio).max(0.0);
                }
            }
            Content::Text(ts) => {
                if let Some(motion) = &mut ts.motion {
                    if let Some(eff) = &mut motion.r#in {
                        scale_text_motion_effect(eff, ratio);
                    }
                    if let Some(eff) = &mut motion.out {
                        scale_text_motion_effect(eff, ratio);
                    }
                    if let Some(eff) = &mut motion.r#loop {
                        scale_text_motion_effect(eff, ratio);
                    }
                }
            }
            _ => {}
        }
    }

    for mask in &mut tl.masks {
        if let Some(&(_, new_from, new_dur)) = spans.get(&mask.id) {
            mask.from = new_from;
            mask.duration_in_frames = new_dur;
        }
        scale_motion_layers_and_modifiers(
            &mut mask.motion_layers,
            &mut mask.motion_modifiers,
            ratio,
        );
    }

    for ctrl in &mut tl.controllers {
        if let Some(&(_, new_from, new_dur)) = spans.get(&ctrl.id) {
            ctrl.from = new_from;
            ctrl.duration_in_frames = new_dur;
        }
        scale_motion_layers_and_modifiers(
            &mut ctrl.motion_layers,
            &mut ctrl.motion_modifiers,
            ratio,
        );
    }

    for adj in &mut tl.adjustments {
        if let Some(&(_, new_from, new_dur)) = spans.get(&adj.id) {
            adj.from = new_from;
            adj.duration_in_frames = new_dur;
        }
    }

    for aud in &mut tl.audio {
        if let Some(&(_, new_from, new_dur)) = spans.get(&aud.id) {
            aud.from = new_from;
            aud.duration_in_frames = new_dur;
        }
        if aud.source_fps.is_none() && aud.composition_id.is_none() {
            aud.source_start_exact = (aud.source_start_exact * ratio).max(0.0);
            aud.source_start = aud.source_start_exact.floor() as i64;
        }
    }

    for cam in &mut tl.cameras {
        let (new_from, new_dur) = scale_span(cam.from, cam.duration_in_frames, ratio);
        cam.from = new_from;
        cam.duration_in_frames = new_dur;
    }

    for light in &mut tl.lights {
        let (new_from, new_dur) = scale_span(light.from, light.duration_in_frames, ratio);
        light.from = new_from;
        light.duration_in_frames = new_dur;
    }

    for track in &mut tl.tracks {
        if !track.routing.automation.volume.is_empty() {
            scale_keyframes_vec(&mut track.routing.automation.volume, ratio);
        }
        if !track.routing.automation.pan.is_empty() {
            scale_keyframes_vec(&mut track.routing.automation.pan, ratio);
        }
    }

    for kf in tl.keyframes.values_mut() {
        for lane in &mut kf.lanes {
            scale_keyframes_vec(&mut lane.keyframes, ratio);
        }
        for link in &mut kf.links {
            link.offset *= ratio;
        }
    }

    for marker in &mut tl.markers {
        marker.frame = scale_frame_i64(marker.frame, ratio);
    }

    let dur_of = |id: &str| -> Option<i64> {
        tl.layers
            .iter()
            .find(|l| l.id == id)
            .map(|l| l.duration_in_frames)
            .or_else(|| {
                tl.audio
                    .iter()
                    .find(|a| a.id == id)
                    .map(|a| a.duration_in_frames)
            })
    };
    let mut next_transitions = Vec::with_capacity(tl.transitions.len());
    for mut tr in std::mem::take(&mut tl.transitions) {
        let scaled = (tr.duration_in_frames * ratio).round().max(1.0);
        let max_dur = match (dur_of(&tr.left_clip_id), dur_of(&tr.right_clip_id)) {
            (Some(l), Some(r)) => l.min(r).max(1) as f64,
            _ => scaled,
        };
        tr.duration_in_frames = scaled.min(max_dur).max(1.0);
        next_transitions.push(tr);
    }
    tl.transitions = next_transitions;

    recompute_timeline_derived(tl);
}

fn sync_wrappers_for_fps(
    project: &mut Project,
    comp_id: &str,
    new_fps: f64,
    ratio: f64,
) -> Vec<CompositionWrapperTimingSnapshot> {
    let mut snapshots = Vec::new();
    let mut sync_tl = |scope: Option<String>, tl: &mut Timeline| {
        for layer in &mut tl.layers {
            let Content::Composition {
                id: cid,
                source_start,
                remainder,
                source_fps,
                ..
            } = &mut layer.content
            else {
                continue;
            };
            if cid != comp_id {
                continue;
            }
            snapshots.push(CompositionWrapperTimingSnapshot {
                scope: scope.clone(),
                item_id: layer.id.clone(),
                is_audio: false,
                source_start: *source_start,
                source_start_exact: 0.0,
                remainder: *remainder,
                source_fps: *source_fps,
            });
            let exact =
                *source_start as f64 + remainder.map_or(0.0, |r| r.num as f64 / r.den as f64);
            *source_start = (exact * ratio).round().max(0.0) as i64;
            *remainder = None;
            *source_fps = Some(new_fps);
        }
        for aud in &mut tl.audio {
            if aud.composition_id.as_deref() != Some(comp_id) {
                continue;
            }
            snapshots.push(CompositionWrapperTimingSnapshot {
                scope: scope.clone(),
                item_id: aud.id.clone(),
                is_audio: true,
                source_start: aud.source_start,
                source_start_exact: aud.source_start_exact,
                remainder: None,
                source_fps: aud.source_fps,
            });
            aud.source_start_exact = (aud.source_start_exact * ratio).max(0.0);
            aud.source_start = aud.source_start_exact.floor() as i64;
            aud.source_fps = Some(new_fps);
        }
    };
    sync_tl(None, &mut project.timeline);
    for (parent_id, parent_comp) in &mut project.compositions {
        if parent_id != comp_id {
            sync_tl(Some(parent_id.clone()), &mut parent_comp.timeline);
        }
    }
    snapshots
}

/// Rescales all frame-timed values inside composition `id` when its frame rate changes from
/// `old_fps` to `new_fps`, and updates parent wrappers referencing it.
pub(super) fn rescale_composition_for_fps(
    project: &mut Project,
    id: &str,
    old_fps: f64,
    new_fps: f64,
    explicit_duration: Option<i64>,
    delta: &mut SessionDelta,
) -> Result<(Box<Composition>, Vec<CompositionWrapperTimingSnapshot>), SessionError> {
    let old_comp = project
        .compositions
        .get(id)
        .ok_or_else(|| SessionError::NotFound {
            what: format!("composition `{id}`"),
        })?
        .clone();
    let ratio = new_fps / old_fps;
    if let Some(comp) = project.compositions.get_mut(id) {
        comp.fps = new_fps;
        if let Some(d) = explicit_duration {
            comp.duration_in_frames = d;
        } else if comp.duration_in_frames > 0 {
            comp.duration_in_frames = scale_frame_i64(comp.duration_in_frames, ratio).max(1);
        }
        rescale_timeline_contents(&mut comp.timeline, ratio);
    }
    let timing_wrappers = sync_wrappers_for_fps(project, id, new_fps, ratio);
    delta.changes.push(ChangeKind::Items);
    delta.changes.push(ChangeKind::Keyframes);
    delta.changes.push(ChangeKind::Transitions);
    delta.changes.push(ChangeKind::Metadata);
    Ok((Box::new(old_comp), timing_wrappers))
}

/// Restores the exact pre-change composition and all wrapper timings on undo.
pub(super) fn restore_composition_fps(
    project: &mut Project,
    id: &str,
    old_comp: &Composition,
    timing_wrappers: &[CompositionWrapperTimingSnapshot],
) {
    project.compositions.insert(id.to_owned(), old_comp.clone());
    for snap in timing_wrappers {
        let tl = match snap.scope.as_deref() {
            None => Some(&mut project.timeline),
            Some(cid) => project.compositions.get_mut(cid).map(|c| &mut c.timeline),
        };
        let Some(tl) = tl else { continue };
        if snap.is_audio {
            if let Some(aud) = tl.audio.iter_mut().find(|a| a.id == snap.item_id) {
                aud.source_start = snap.source_start;
                aud.source_start_exact = snap.source_start_exact;
                aud.source_fps = snap.source_fps;
            }
        } else if let Some(layer) = tl.layers.iter_mut().find(|l| l.id == snap.item_id)
            && let Content::Composition {
                source_start,
                remainder,
                source_fps,
                ..
            } = &mut layer.content
        {
            *source_start = snap.source_start;
            *remainder = snap.remainder;
            *source_fps = snap.source_fps;
        }
    }
}

/// Captures timing and keyframes of every wrapper referencing `comp_id` across parent timelines
/// so redoing a precompose/upsert restores wrapper duration synced by edits inside `comp_id`.
pub(crate) fn snapshot_redo_wrappers(
    project: &Project,
    ui_meta: &SessionUiMeta,
    comp_id: &str,
) -> Vec<RedoWrapperSnapshot> {
    let mut snapshots = Vec::new();
    let mut collect_tl = |scope: Option<String>, tl: &Timeline| {
        for layer in &tl.layers {
            let Content::Composition {
                id,
                source_start,
                remainder,
                source_fps,
                speed,
                ..
            } = &layer.content
            else {
                continue;
            };
            if id != comp_id {
                continue;
            }
            let source_duration = ui_meta
                .items
                .get(&(scope.clone(), layer.id.clone()))
                .and_then(|m| m.source_duration);
            snapshots.push(RedoWrapperSnapshot {
                scope: scope.clone(),
                item_id: layer.id.clone(),
                is_audio: false,
                from: layer.from,
                duration_in_frames: layer.duration_in_frames,
                source_start: *source_start,
                source_start_exact: 0.0,
                remainder: *remainder,
                source_fps: *source_fps,
                speed: *speed,
                source_duration,
                keyframes: tl.keyframes.get(&layer.id).cloned(),
            });
        }
        for aud in &tl.audio {
            if aud.composition_id.as_deref() != Some(comp_id) {
                continue;
            }
            let source_duration = ui_meta
                .items
                .get(&(scope.clone(), aud.id.clone()))
                .and_then(|m| m.source_duration);
            snapshots.push(RedoWrapperSnapshot {
                scope: scope.clone(),
                item_id: aud.id.clone(),
                is_audio: true,
                from: aud.from,
                duration_in_frames: aud.duration_in_frames,
                source_start: aud.source_start,
                source_start_exact: aud.source_start_exact,
                remainder: None,
                source_fps: aud.source_fps,
                speed: aud.speed,
                source_duration,
                keyframes: tl.keyframes.get(&aud.id).cloned(),
            });
        }
    };
    collect_tl(None, &project.timeline);
    for (parent_id, parent_comp) in &project.compositions {
        if parent_id != comp_id {
            collect_tl(Some(parent_id.clone()), &parent_comp.timeline);
        }
    }
    snapshots
}

/// Re-applies snapshotted wrapper timing and keyframes after redo replays a composition command.
/// Returns `(touched_parent_scopes, restored_any_keyframes)`.
pub(crate) fn apply_redo_wrappers_project(
    project: &mut Project,
    wrappers: &[RedoWrapperSnapshot],
) -> (Vec<Option<String>>, bool) {
    let mut touched_scopes: Vec<Option<String>> = Vec::new();
    let mut restored_keyframes = false;
    for snap in wrappers {
        let tl = match snap.scope.as_deref() {
            None => Some(&mut project.timeline),
            Some(cid) => project.compositions.get_mut(cid).map(|c| &mut c.timeline),
        };
        let Some(tl) = tl else { continue };
        let mut applied = false;
        if snap.is_audio {
            if let Some(aud) = tl.audio.iter_mut().find(|a| a.id == snap.item_id) {
                aud.from = snap.from;
                aud.duration_in_frames = snap.duration_in_frames;
                aud.source_start = snap.source_start;
                aud.source_start_exact = snap.source_start_exact;
                aud.source_fps = snap.source_fps;
                aud.speed = snap.speed;
                applied = true;
            }
        } else if let Some(layer) = tl.layers.iter_mut().find(|l| l.id == snap.item_id)
            && let Content::Composition {
                source_start,
                remainder,
                source_fps,
                speed,
                ..
            } = &mut layer.content
        {
            layer.from = snap.from;
            layer.duration_in_frames = snap.duration_in_frames;
            *source_start = snap.source_start;
            *remainder = snap.remainder;
            *source_fps = snap.source_fps;
            *speed = snap.speed;
            applied = true;
        }
        if applied {
            if let Some(kf) = &snap.keyframes {
                tl.keyframes.insert(snap.item_id.clone(), kf.clone());
                restored_keyframes = true;
            } else if tl.keyframes.remove(&snap.item_id).is_some() {
                restored_keyframes = true;
            }
            if !touched_scopes.contains(&snap.scope) {
                touched_scopes.push(snap.scope.clone());
            }
        }
    }
    for scope in &touched_scopes {
        let tl = match scope.as_deref() {
            None => Some(&mut project.timeline),
            Some(cid) => project.compositions.get_mut(cid).map(|c| &mut c.timeline),
        };
        if let Some(tl) = tl {
            recompute_timeline_derived(tl);
        }
    }
    (touched_scopes, restored_keyframes)
}

/// Restores `source_duration` UI metadata on wrappers re-applied by redo.
pub(crate) fn apply_redo_wrappers_ui_meta(
    ui_meta: &mut SessionUiMeta,
    wrappers: &[RedoWrapperSnapshot],
) {
    for snap in wrappers {
        let key = (snap.scope.clone(), snap.item_id.clone());
        match snap.source_duration {
            Some(sd) => {
                ui_meta.items.entry(key).or_default().source_duration = Some(sd);
            }
            None => {
                if let Some(entry) = ui_meta.items.get_mut(&key) {
                    entry.source_duration = None;
                    if entry.is_empty() {
                        ui_meta.items.remove(&key);
                    }
                }
            }
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WrapperDurationSyncProbe {
    id: Option<String>,
    scale_keyframes: Option<bool>,
}

/// Returns item IDs in a `patchItems` JSON payload that explicitly opt into scaling composition
/// wrapper keyframes (`"scaleKeyframes": true`), rejecting non-boolean `scaleKeyframes` values.
pub(super) fn collect_wrapper_duration_sync_ids(
    patches_json: &str,
) -> Result<HashSet<String>, SessionError> {
    let entries =
        serde_json::from_str::<Vec<WrapperDurationSyncProbe>>(patches_json).map_err(|err| {
            SessionError::Invalid {
                reason: format!("invalid `scaleKeyframes` in patchItems: {err}"),
            }
        })?;
    Ok(entries
        .into_iter()
        .filter(|e| e.scale_keyframes == Some(true))
        .filter_map(|e| e.id)
        .collect())
}

/// Scales keyframes on a non-time-remapped composition wrapper whose duration changed via
/// delegated wrapper sync, returning the previous keyframes for undo when modified.
pub(super) fn scale_delegated_wrapper_keyframes(
    tl: &mut Timeline,
    wrapper_sync_ids: &HashSet<String>,
    prev: Option<&RemovedItemSnapshot>,
    item_id: &str,
) -> Option<(String, ItemKeyframes)> {
    if !wrapper_sync_ids.contains(item_id) {
        return None;
    }
    let (old_dur, new_dur) = match prev? {
        RemovedItemSnapshot::Layer(_, prev_layer) => {
            if !matches!(prev_layer.content, Content::Composition { .. }) {
                return None;
            }
            if crate::timeline::precomp::remaps_time(tl, prev_layer) {
                return None;
            }
            let new_dur = tl
                .layers
                .iter()
                .find(|l| l.id == item_id)?
                .duration_in_frames;
            (prev_layer.duration_in_frames, new_dur)
        }
        RemovedItemSnapshot::Audio(_, prev_aud) => {
            prev_aud.composition_id.as_ref()?;
            let new_dur = tl
                .audio
                .iter()
                .find(|a| a.id == item_id)?
                .duration_in_frames;
            (prev_aud.duration_in_frames, new_dur)
        }
        _ => return None,
    };
    if old_dur <= 0 || new_dur <= 0 || old_dur == new_dur {
        return None;
    }
    let old_kf = tl.keyframes.get(item_id)?.clone();
    let scaled = scale_item_keyframes(&old_kf, old_dur, new_dur);
    tl.keyframes.insert(item_id.to_owned(), scaled);
    Some((item_id.to_owned(), old_kf))
}
