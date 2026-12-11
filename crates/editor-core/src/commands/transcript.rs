//! Text-based editing: delete spans of source media time (words, sentences, pauses) from one or more clips.
//! The spans become timeline frames once, through each target clip, and those frames are cut out of the clip's
//! track, the tracks of the items that play the same media in sync with it and the named ripple tracks alike
//! (excluding any locked tracks), closing each gap in a single atomic undoable step.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::nle_trim::repair_cut_transitions;
use super::timeline::recompute_timeline_derived;
use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError, execute, timeline_mut};
use crate::project::{Content, Project, Timeline};
use crate::transcript::{SourceRange, SourceWindow, media_window};

/// One clip and the source-time ranges to cut from it inside a multi-clip [`Command::DeleteSourceRanges`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceRangeCutTarget {
    #[serde(alias = "itemId")]
    pub item_id: String,
    pub ranges: Vec<SourceRange>,
}

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let Command::DeleteSourceRanges {
        composition_id,
        item_id,
        ranges,
        cuts,
        ripple_track_ids,
        locked_track_ids,
    } = cmd
    else {
        return Err(SessionError::Invalid {
            reason: "unsupported transcript command".into(),
        });
    };
    let comp = composition_id.as_deref();
    let fps = match comp {
        Some(id) => project.compositions.get(id).map_or(project.fps, |c| c.fps),
        None => project.fps,
    };
    let undo = InverseOp::RestorePatchedSections {
        composition_id: composition_id.clone(),
        root_metadata: None,
        root_master_bus_db: None,
        root_bus_audio_eq: None,
        root_timeline: comp.is_none().then(|| project.timeline.clone()),
        compositions: comp
            .map(|id| (id.to_owned(), project.compositions.get(id).cloned()))
            .into_iter()
            .collect(),
    };

    let mut targets: Vec<(&str, &[SourceRange])> = Vec::new();
    if !item_id.is_empty() && (!ranges.is_empty() || cuts.is_empty()) {
        targets.push((item_id.as_str(), ranges.as_slice()));
    }
    for target in cuts {
        targets.push((target.item_id.as_str(), target.ranges.as_slice()));
    }
    if targets.is_empty() {
        return Err(SessionError::Invalid {
            reason: "deleteSourceRanges requires `item_id` or `cuts`".into(),
        });
    }

    let tl = timeline_mut(project, comp)?;
    for track in ripple_track_ids {
        if !tl.tracks.iter().any(|t| t.id == *track) {
            return Err(SessionError::Invalid {
                reason: format!("unknown ripple track `{track}`"),
            });
        }
    }
    let locked_owned: HashSet<String> = tl
        .tracks
        .iter()
        .filter(|t| t.locked)
        .map(|t| t.id.clone())
        .chain(locked_track_ids.iter().cloned())
        .collect();
    let locked: HashSet<&str> = locked_owned.iter().map(String::as_str).collect();
    let effective_ripple_tracks: Vec<String> = if ripple_track_ids.is_empty() {
        tl.tracks
            .iter()
            .filter(|t| t.sync_locked && !locked.contains(t.id.as_str()))
            .map(|t| t.id.clone())
            .collect()
    } else {
        ripple_track_ids.clone()
    };

    let mut track_order: Vec<String> = Vec::new();
    let mut spans_by_track: HashMap<String, Vec<(i64, i64)>> = HashMap::new();
    for &(target_id, target_ranges) in &targets {
        let (media_id, primary) = media_window(tl, target_id, fps).ok_or_else(|| {
            SessionError::Invalid {
                reason: format!(
                    "item `{target_id}` is not a video or audio clip playing its media forward at a constant speed"
                ),
            }
        })?;
        if let Some(track) = track_of(tl, target_id)
            && locked.contains(track)
        {
            return Err(SessionError::Invalid {
                reason: format!("item `{target_id}` sits on locked track `{track}`"),
            });
        }
        let target_frames = record_spans(&primary, target_ranges);
        if target_frames.is_empty() {
            continue;
        }
        let group = synced_items(tl, target_id, media_id.to_owned(), &primary, fps);
        if let Some(target_link) = linked_group_of(tl, target_id) {
            for partner_id in &group {
                if partner_id == target_id {
                    continue;
                }
                if linked_group_of(tl, partner_id) == Some(target_link)
                    && let Some(track) = track_of(tl, partner_id)
                    && locked.contains(track)
                {
                    return Err(SessionError::Invalid {
                        reason: format!(
                            "linked partner `{partner_id}` of `{target_id}` sits on locked track `{track}`"
                        ),
                    });
                }
            }
        }
        let tracks = span_tracks(tl, &group, &effective_ripple_tracks, &locked);
        for track in tracks {
            if !spans_by_track.contains_key(&track) {
                track_order.push(track.clone());
            }
            spans_by_track
                .entry(track)
                .or_default()
                .extend(target_frames.iter().copied());
        }
    }

    for spans in spans_by_track.values_mut() {
        *spans = merge_frame_spans(std::mem::take(spans));
    }
    let first_frame = spans_by_track.values().flatten().map(|&(a, _)| a).min();
    let Some(first_frame) = first_frame else {
        let reason = if targets.len() == 1 {
            format!(
                "no range falls inside the source span item `{}` plays",
                targets[0].0
            )
        } else {
            "no range falls inside the source spans the target clips play".into()
        };
        return Err(SessionError::Invalid { reason });
    };

    let transitions_before = tl.transitions.clone();
    let ids_before = item_ids(tl);
    let mut lineage = HashMap::new();
    let mut keyframes_changed = false;
    let breakages = cut_per_track(
        project,
        composition_id,
        &track_order,
        &spans_by_track,
        &mut lineage,
        &mut keyframes_changed,
        delta,
    )
    .and_then(|()| {
        let tl = timeline_mut(project, comp)?;
        keep_fades_on_outer_pieces(tl, &lineage);
        split_audio_link_groups(tl, &lineage, &spans_by_track);
        // Transitions follow the pieces: one at a cut item's end moves to the piece that now ends
        // there, and one its clips can no longer hold goes, with the reason the editor shows.
        let tl = project_timeline(project, comp);
        let tails = tails(tl, &lineage);
        let now = item_ids(tl);
        let changed: HashSet<&str> = delta
            .affected_item_ids
            .iter()
            .map(String::as_str)
            .chain(
                ids_before
                    .iter()
                    .filter(|id| !now.contains(*id))
                    .map(String::as_str),
            )
            .collect();
        repair_cut_transitions(project, comp, transitions_before, &tails, &changed)
    });
    let breakages = match breakages {
        Ok(b) => b,
        Err(e) => {
            // A failed step must not leave half a cut behind: the session records nothing for an error.
            let _ = super::apply_inverse(project, &undo, "deleteSourceRanges");
            return Err(e);
        }
    };

    let tl = project_timeline(project, comp);
    delta.changes = vec![ChangeKind::Items, ChangeKind::Transitions];
    if keyframes_changed {
        delta.changes.push(ChangeKind::Keyframes);
    }
    delta.transition_breakages = breakages;
    delta.affected_item_ids.sort();
    delta.affected_item_ids.dedup();
    delta.affected_frame_ranges = vec![(first_frame, tl.last_end.max(first_frame))];
    Ok(undo)
}

/// The unlocked tracks every removed span closes on: those of `group`'s items (a clip's sound trimmed shorter
/// than the clip still keeps sync with it) and the named ones, each once, never any track in `locked`.
fn span_tracks(
    tl: &Timeline,
    group: &[String],
    named: &[String],
    locked: &HashSet<&str>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for track in group.iter().filter_map(|id| track_of(tl, id)) {
        if !locked.contains(track) && !out.iter().any(|t| t == track) {
            out.push(track.to_owned());
        }
    }
    for track in named {
        if !locked.contains(track.as_str()) && !out.contains(track) {
            out.push(track.clone());
        }
    }
    out
}

/// Gives each split slice of a linked group (across video/layers and audio items) its own distinct
/// group id keyed by cut-interval lineage index (preserving J-cut and L-cut pairs whose pieces have
/// different `from` frames) so deleting one piece never deletes every other piece of the original clip.
fn split_audio_link_groups(
    tl: &mut Timeline,
    lineage: &HashMap<String, String>,
    spans_by_track: &HashMap<String, Vec<(i64, i64)>>,
) {
    if lineage.is_empty() {
        return;
    }
    let mut existing_groups: HashSet<String> = tl
        .audio
        .iter()
        .filter_map(|a| a.linked_group_id.clone())
        .chain(tl.layers.iter().filter_map(|l| l.linked_group_id.clone()))
        .collect();
    #[derive(Clone, Copy)]
    enum LinkSlot {
        Audio(usize),
        Layer(usize),
    }
    let mut by_group: HashMap<String, Vec<LinkSlot>> = HashMap::new();
    for (idx, audio) in tl.audio.iter().enumerate() {
        if let Some(group) = &audio.linked_group_id {
            by_group
                .entry(group.clone())
                .or_default()
                .push(LinkSlot::Audio(idx));
        }
    }
    for (idx, layer) in tl.layers.iter().enumerate() {
        if let Some(group) = &layer.linked_group_id {
            by_group
                .entry(group.clone())
                .or_default()
                .push(LinkSlot::Layer(idx));
        }
    }
    fn slot_id(tl: &Timeline, slot: LinkSlot) -> &str {
        match slot {
            LinkSlot::Audio(i) => tl.audio[i].id.as_str(),
            LinkSlot::Layer(i) => tl.layers[i].id.as_str(),
        }
    }
    fn slot_from(tl: &Timeline, slot: LinkSlot) -> i64 {
        match slot {
            LinkSlot::Audio(i) => tl.audio[i].from,
            LinkSlot::Layer(i) => tl.layers[i].from,
        }
    }
    fn slot_track(tl: &Timeline, slot: LinkSlot) -> &str {
        match slot {
            LinkSlot::Audio(i) => tl.audio[i].track_id.as_str(),
            LinkSlot::Layer(i) => tl.layers[i].track_id.as_str(),
        }
    }
    // Map a surviving piece's post-cut `from` back to its pre-cut start frame on its track.
    let pre_cut_from = |track: &str, post_from: i64| -> i64 {
        let mut orig = post_from;
        if let Some(spans) = spans_by_track.get(track) {
            for &(r0, r1) in spans {
                if orig >= r0 {
                    orig += r1 - r0;
                }
            }
        }
        orig
    };

    let mut groups_to_split: Vec<(String, Vec<LinkSlot>)> = by_group
        .into_iter()
        .filter(|(_, slots)| slots.iter().any(|&s| lineage.contains_key(slot_id(tl, s))))
        .collect();
    groups_to_split.sort_by(|a, b| a.0.cmp(&b.0));

    for (group_id, slots) in groups_to_split {
        // Collect all cut boundaries (pre-cut span starts) on any track belonging to this group.
        let mut cut_starts: BTreeSet<i64> = BTreeSet::new();
        for &slot in &slots {
            if let Some(spans) = spans_by_track.get(slot_track(tl, slot)) {
                for &(r0, _) in spans {
                    cut_starts.insert(r0);
                }
            }
        }
        let cuts: Vec<i64> = cut_starts.into_iter().collect();
        let slot_intervals: Vec<(LinkSlot, usize)> = slots
            .into_iter()
            .map(|slot| {
                let orig = pre_cut_from(slot_track(tl, slot), slot_from(tl, slot));
                (slot, cuts.partition_point(|&r0| r0 <= orig))
            })
            .collect();
        let intervals: Vec<usize> = slot_intervals
            .iter()
            .map(|&(_, interval)| interval)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if intervals.len() <= 1 {
            continue;
        }
        // Keep the original group id on the first cut-interval slice; every later slice gets its own fresh id.
        let mut group_for_interval: HashMap<usize, String> = HashMap::new();
        group_for_interval.insert(intervals[0], group_id.clone());
        let mut counter = 1usize;
        for &interval in &intervals[1..] {
            let fresh = loop {
                let candidate = format!("{group_id}~cut{counter}");
                counter += 1;
                if existing_groups.insert(candidate.clone()) {
                    break candidate;
                }
            };
            group_for_interval.insert(interval, fresh);
        }
        for (slot, interval) in slot_intervals {
            if let Some(next_group) = group_for_interval.get(&interval) {
                match slot {
                    LinkSlot::Audio(i) => tl.audio[i].linked_group_id = Some(next_group.clone()),
                    LinkSlot::Layer(i) => tl.layers[i].linked_group_id = Some(next_group.clone()),
                }
            }
        }
    }
}

fn item_ids(tl: &Timeline) -> HashSet<String> {
    tl.layers
        .iter()
        .map(|l| l.id.clone())
        .chain(tl.audio.iter().map(|a| a.id.clone()))
        .chain(tl.masks.iter().map(|m| m.id.clone()))
        .chain(tl.controllers.iter().map(|c| c.id.clone()))
        .chain(tl.adjustments.iter().map(|a| a.id.clone()))
        .collect()
}

/// Each cut item that no longer ends where it did, mapped to the piece of it that does (the last).
fn tails(tl: &Timeline, lineage: &HashMap<String, String>) -> HashMap<String, String> {
    let mut last: HashMap<&str, (&str, i64)> = HashMap::new();
    for (piece, origin) in lineage {
        if let Some((_, end)) = span_of(tl, piece) {
            let slot = last.entry(origin.as_str()).or_insert((piece.as_str(), end));
            if end > slot.1 {
                *slot = (piece.as_str(), end);
            }
        }
    }
    last.into_iter()
        .filter(|(origin, (piece, end))| {
            span_of(tl, origin).is_none_or(|(_, origin_end)| origin_end < *end) && origin != piece
        })
        .map(|(origin, (piece, _))| (origin.to_owned(), piece.to_owned()))
        .collect()
}

/// The pieces a cut leaves of one item play as one clip with gaps closed: only the first keeps the item's
/// fade-in and only the last its fade-out (video and audio fades alike), so the cuts do not dip.
fn keep_fades_on_outer_pieces(tl: &mut Timeline, lineage: &HashMap<String, String>) {
    let mut families: HashMap<&str, Vec<(i64, &str)>> = HashMap::new();
    for (piece, origin) in lineage {
        for id in [piece.as_str(), origin.as_str()] {
            if let Some((from, _)) = span_of(tl, id) {
                let family = families.entry(origin.as_str()).or_default();
                if !family.iter().any(|(_, known)| *known == id) {
                    family.push((from, id));
                }
            }
        }
    }
    let mut no_fade_in: HashSet<String> = HashSet::new();
    let mut no_fade_out: HashSet<String> = HashSet::new();
    for family in families.values_mut() {
        family.sort_unstable();
        let last = family.len().saturating_sub(1);
        for (index, (_, id)) in family.iter().enumerate() {
            if index > 0 {
                no_fade_in.insert((*id).to_owned());
            }
            if index < last {
                no_fade_out.insert((*id).to_owned());
            }
        }
    }
    for layer in &mut tl.layers {
        let (clear_in, clear_out) = (
            no_fade_in.contains(&layer.id),
            no_fade_out.contains(&layer.id),
        );
        if clear_in {
            layer.fade_in_seconds = 0.0;
        }
        if clear_out {
            layer.fade_out_seconds = 0.0;
        }
        if let Content::Video { embedded_audio, .. } = &mut layer.content {
            if clear_in {
                embedded_audio.fade_in.0 = 0.0;
            }
            if clear_out {
                embedded_audio.fade_out.0 = 0.0;
            }
        }
    }
    for audio in &mut tl.audio {
        if no_fade_in.contains(&audio.id) {
            audio.fade_in.0 = 0.0;
        }
        if no_fade_out.contains(&audio.id) {
            audio.fade_out.0 = 0.0;
        }
    }
}

fn track_of<'a>(tl: &'a Timeline, id: &str) -> Option<&'a str> {
    tl.layers
        .iter()
        .find(|l| l.id == id)
        .map(|l| l.track_id.as_str())
        .or_else(|| {
            tl.audio
                .iter()
                .find(|a| a.id == id)
                .map(|a| a.track_id.as_str())
        })
}

/// Removes each track's merged timeline frame spans in reverse timeline order: a ripple only moves what lies
/// after it, so earlier spans keep their frames. Tracks sharing the same cut spans stay in exact sync.
fn cut_per_track(
    project: &mut Project,
    composition_id: &Option<String>,
    track_order: &[String],
    spans_by_track: &HashMap<String, Vec<(i64, i64)>>,
    lineage: &mut HashMap<String, String>,
    keyframes_changed: &mut bool,
    delta: &mut SessionDelta,
) -> Result<(), SessionError> {
    for track in track_order {
        let Some(frames) = spans_by_track.get(track) else {
            continue;
        };
        for &span in frames.iter().rev() {
            close_span(
                project,
                composition_id,
                track,
                span,
                lineage,
                keyframes_changed,
                delta,
            )?;
        }
    }
    Ok(())
}

/// Remaps clip-local keyframes of a shortened span-less item (mask, controller, adjustment) when timeline
/// frames `[r0, r1)` are cut out and rippled left. Keyframes before `r0` keep their timeline frame, keyframes
/// at or after `r1` move left with the ripple, and keyframes strictly inside `[r0, r1)` are dropped.
fn remap_shrunk_keyframes(
    tl: &mut Timeline,
    item_id: &str,
    old_from: i64,
    new_from: i64,
    r0: i64,
    r1: i64,
) -> bool {
    let Some(kf) = tl.keyframes.get_mut(item_id) else {
        return false;
    };
    let cut_len = (r1 - r0) as f64;
    let mut changed = false;
    for lane in &mut kf.lanes {
        let mut next = Vec::with_capacity(lane.keyframes.len());
        for mut key in lane.keyframes.drain(..) {
            let timeline_frame = old_from as f64 + key.frame;
            if timeline_frame < r0 as f64 {
                let remapped = timeline_frame - new_from as f64;
                if (remapped - key.frame).abs() > 1e-9 {
                    changed = true;
                }
                key.frame = remapped;
                next.push(key);
            } else if timeline_frame >= r1 as f64 {
                let remapped = timeline_frame - cut_len - new_from as f64;
                if (remapped - key.frame).abs() > 1e-9 {
                    changed = true;
                }
                key.frame = remapped;
                next.push(key);
            } else {
                changed = true;
            }
        }
        lane.keyframes = next;
    }
    kf.lanes.retain(|lane| !lane.keyframes.is_empty());
    if kf.lanes.is_empty()
        && kf.links.is_empty()
        && kf.expressions.is_empty()
        && kf.controls.is_empty()
    {
        tl.keyframes.remove(item_id);
        changed = true;
    }
    changed
}

/// Clones `source_id`'s keyframes onto `right_id` with every keyframe shifted earlier by `shift_frames`
/// (the split offset from `source_id`'s start), matching how `nle_trim` preserves curves across a split.
fn carry_split_keyframes(
    tl: &mut Timeline,
    source_id: &str,
    right_id: &str,
    shift_frames: i64,
) -> bool {
    let Some(mut keyframes) = tl.keyframes.get(source_id).cloned() else {
        return false;
    };
    let shift = shift_frames as f64;
    for lane in &mut keyframes.lanes {
        for key in &mut lane.keyframes {
            key.frame -= shift;
        }
    }
    tl.keyframes.insert(right_id.to_owned(), keyframes);
    true
}

/// Cuts the frames `r0..r1` out of `track`: what lies inside goes, a clip across an edge is split there (with
/// its keyframes carried and shifted onto the right piece), a mask, controller or adjustment layer across the
/// span is shortened by the frames it shares with it (with its keyframes remapped cleanly), and everything
/// after `r1` moves left by the span's length.
fn close_span(
    project: &mut Project,
    composition_id: &Option<String>,
    track: &str,
    (r0, r1): (i64, i64),
    lineage: &mut HashMap<String, String>,
    keyframes_changed: &mut bool,
    delta: &mut SessionDelta,
) -> Result<(), SessionError> {
    let comp = composition_id.as_deref();
    let tl = timeline_mut(project, comp)?;
    let across =
        |track_id: &str, from: i64, len: i64| track_id == track && from < r1 && from + len > r0;
    // (from, duration) of a span-less item after the cut: the frames before r0 and after r1 stay, joined.
    let shrink = |from: &mut i64, len: &mut i64| {
        let end = *from + *len;
        let kept = (r0 - *from).max(0) + (end - r1).max(0);
        *from = (*from).min(r0);
        *len = kept;
    };
    let mut emptied: Vec<String> = Vec::new();
    let mut shrunk: Vec<(String, i64, i64)> = Vec::new();
    for m in tl
        .masks
        .iter_mut()
        .filter(|m| across(&m.track_id, m.from, m.duration_in_frames))
    {
        let old_from = m.from;
        shrink(&mut m.from, &mut m.duration_in_frames);
        if m.duration_in_frames > 0 {
            shrunk.push((m.id.clone(), old_from, m.from));
        } else {
            emptied.push(m.id.clone());
        }
    }
    for c in tl
        .controllers
        .iter_mut()
        .filter(|c| across(&c.track_id, c.from, c.duration_in_frames))
    {
        let old_from = c.from;
        shrink(&mut c.from, &mut c.duration_in_frames);
        if c.duration_in_frames > 0 {
            shrunk.push((c.id.clone(), old_from, c.from));
        } else {
            emptied.push(c.id.clone());
        }
    }
    for a in tl
        .adjustments
        .iter_mut()
        .filter(|a| across(&a.track_id, a.from, a.duration_in_frames))
    {
        let old_from = a.from;
        shrink(&mut a.from, &mut a.duration_in_frames);
        if a.duration_in_frames > 0 {
            shrunk.push((a.id.clone(), old_from, a.from));
        } else {
            emptied.push(a.id.clone());
        }
    }
    for (id, old_from, new_from) in &shrunk {
        if remap_shrunk_keyframes(tl, id, *old_from, *new_from, r0, r1) {
            *keyframes_changed = true;
        }
        delta.affected_item_ids.push(id.clone());
    }
    for id in emptied {
        if project_timeline(project, comp).keyframes.contains_key(&id) {
            *keyframes_changed = true;
        }
        run(
            project,
            delta,
            Command::RemoveItem {
                composition_id: composition_id.clone(),
                item_id: id,
            },
        )?;
    }
    let tl = project_timeline(project, comp);
    let pieces: Vec<(String, i64, i64)> = tl
        .layers
        .iter()
        .filter(|l| across(&l.track_id, l.from, l.duration_in_frames))
        .map(|l| (l.id.clone(), l.from, l.from + l.duration_in_frames))
        .chain(
            tl.audio
                .iter()
                .filter(|a| across(&a.track_id, a.from, a.duration_in_frames))
                .map(|a| (a.id.clone(), a.from, a.from + a.duration_in_frames)),
        )
        .collect();
    for (piece, from, end) in pieces {
        let mut target = piece.clone();
        if r1 < end {
            let right = fresh_id(project_timeline(project, comp), &piece);
            run(
                project,
                delta,
                Command::SplitClip {
                    composition_id: composition_id.clone(),
                    item_id: piece.clone(),
                    split_frame: r1,
                    new_item_id: right.clone(),
                },
            )?;
            let tl = timeline_mut(project, comp)?;
            if carry_split_keyframes(tl, &piece, &right, r1 - from) {
                *keyframes_changed = true;
            }
            let origin = lineage
                .get(&piece)
                .cloned()
                .unwrap_or_else(|| piece.clone());
            lineage.insert(right, origin);
        }
        if r0 > from {
            let middle = fresh_id(project_timeline(project, comp), &piece);
            run(
                project,
                delta,
                Command::SplitClip {
                    composition_id: composition_id.clone(),
                    item_id: piece.clone(),
                    split_frame: r0,
                    new_item_id: middle.clone(),
                },
            )?;
            target = middle;
        }
        if project_timeline(project, comp)
            .keyframes
            .contains_key(&target)
        {
            *keyframes_changed = true;
        }
        run(
            project,
            delta,
            Command::RemoveItem {
                composition_id: composition_id.clone(),
                item_id: target,
            },
        )?;
    }
    let tl = timeline_mut(project, comp)?;
    let shifted = super::timeline::shift_track_items_after(tl, track, r1, r0 - r1);
    recompute_timeline_derived(tl);
    delta
        .affected_item_ids
        .extend(shifted.into_iter().map(|(id, _)| id));
    Ok(())
}

fn project_timeline<'a>(project: &'a Project, comp: Option<&str>) -> &'a Timeline {
    match comp {
        Some(id) => project
            .compositions
            .get(id)
            .map_or(&project.timeline, |c| &c.timeline),
        None => &project.timeline,
    }
}

/// Merged record-frame spans of `primary` that play `ranges`, in timeline order.
fn record_spans(primary: &SourceWindow, ranges: &[SourceRange]) -> Vec<(i64, i64)> {
    let spans: Vec<(i64, i64)> = ranges
        .iter()
        .filter(|r| r.start.is_finite() && r.end.is_finite() && r.end > r.start)
        .filter_map(|r| primary.record_frames(*r))
        .collect();
    merge_frame_spans(spans)
}

fn merge_frame_spans(mut spans: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    spans.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::with_capacity(spans.len());
    for (a, b) in spans {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    merged
}

fn linked_group_of<'a>(tl: &'a Timeline, id: &str) -> Option<&'a str> {
    tl.audio
        .iter()
        .find(|a| a.id == id)
        .and_then(|a| a.linked_group_id.as_deref())
        .or_else(|| {
            tl.layers
                .iter()
                .find(|l| l.id == id)
                .and_then(|l| l.linked_group_id.as_deref())
        })
}

/// The item itself, every item sharing its `linkedGroupId`, and every video or audio clip that plays the
/// same media at the same speed and sync offset over an overlapping span (a clip and its own sound).
fn synced_items(
    tl: &Timeline,
    item_id: &str,
    media_id: String,
    primary: &SourceWindow,
    fps: f64,
) -> Vec<String> {
    let exact_fps = {
        let r = crate::time::to_rate(fps);
        (r.num as f64 / r.den as f64).max(1e-6)
    };
    let link = linked_group_of(tl, item_id);
    let overlaps = |w: &SourceWindow| {
        w.from < primary.from + primary.duration && w.from + w.duration > primary.from
    };
    let candidates = tl
        .layers
        .iter()
        .map(|l| l.id.as_str())
        .chain(tl.audio.iter().map(|a| a.id.as_str()));
    let mut out = vec![item_id.to_owned()];
    for id in candidates {
        if id == item_id {
            continue;
        }
        let linked = link.is_some() && linked_group_of(tl, id) == link;
        let synced = media_window(tl, id, fps).is_some_and(|(m, w)| {
            m == media_id
                && overlaps(&w)
                && (w.speed - primary.speed).abs() < 1e-9
                && (w.sync_offset() - primary.sync_offset()).abs() < 0.5 / exact_fps
        });
        if linked || synced {
            out.push(id.to_owned());
        }
    }
    out
}

fn span_of(tl: &Timeline, id: &str) -> Option<(i64, i64)> {
    tl.layers
        .iter()
        .find(|l| l.id == id)
        .map(|l| (l.from, l.from + l.duration_in_frames))
        .or_else(|| {
            tl.audio
                .iter()
                .find(|a| a.id == id)
                .map(|a| (a.from, a.from + a.duration_in_frames))
        })
}

/// A new item id derived from `base`, unused in the timeline. Deterministic, so redo replays the same ids.
fn fresh_id(tl: &Timeline, base: &str) -> String {
    let taken = |id: &str| {
        tl.layers.iter().any(|l| l.id == id)
            || tl.audio.iter().any(|a| a.id == id)
            || tl.masks.iter().any(|m| m.id == id)
            || tl.controllers.iter().any(|c| c.id == id)
            || tl.adjustments.iter().any(|a| a.id == id)
    };
    (1..)
        .map(|n| format!("{base}~cut{n}"))
        .find(|id| !taken(id))
        .unwrap_or_else(|| format!("{base}~cut"))
}

fn run(project: &mut Project, delta: &mut SessionDelta, cmd: Command) -> Result<(), SessionError> {
    let (_, inner) = execute(project, &cmd)?;
    delta.affected_item_ids.extend(inner.affected_item_ids);
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::collections::HashMap;

    use super::SourceRangeCutTarget;
    use crate::commands::{ChangeKind, Command, normalize_command_json};
    use crate::project::{Content, Project};
    use crate::session::Session;
    use crate::transcript::{
        CueOptions, SourceRange, Transcript, TranscriptSegment, TranscriptWord, timeline_cues,
    };

    /// A 30 fps talking clip `cam` (media `m`, source starts at 1 s) with its sound `snd` on another
    /// track, a title `card` after it on the video track, and music `bed` after it on the sound track.
    fn session() -> Session {
        Session::from_json(
            r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [ { "id": "v0", "order": 0 }, { "id": "a0", "order": 1 } ],
                "items": [
                    { "id": "cam", "trackId": "v0", "from": 0, "durationInFrames": 300, "type": "video",
                      "mediaId": "m", "src": "talk.mp4", "audioSrc": "embedded", "sourceStart": 30,
                      "sourceFps": 30 },
                    { "id": "snd", "trackId": "a0", "from": 0, "durationInFrames": 300, "type": "audio",
                      "mediaId": "m", "sourceStart": 30, "sourceFps": 30 },
                    { "id": "card", "trackId": "v0", "from": 300, "durationInFrames": 60, "type": "text",
                      "text": "End" },
                    { "id": "bed", "trackId": "a0", "from": 300, "durationInFrames": 60, "type": "audio",
                      "mediaId": "music" }
                ]
            }
        }"#,
            1,
        )
        .unwrap()
    }

    fn w(text: &str, start: f64, end: f64) -> TranscriptWord {
        TranscriptWord {
            text: text.into(),
            start,
            end,
            confidence: None,
        }
    }

    /// Source seconds: sentence A 1.0-2.5, pause, B 3.5-5.0, C 5.2-6.4, pause, D 8.0-10.5.
    fn transcript() -> Transcript {
        Transcript {
            language: Some("en".into()),
            segments: vec![TranscriptSegment {
                text: String::new(),
                start: 1.0,
                end: 10.5,
                words: vec![
                    w("One", 1.0, 1.5),
                    w("two.", 1.5, 2.5),
                    w("Three", 3.5, 4.0),
                    w("four.", 4.0, 5.0),
                    w("Five", 5.2, 5.8),
                    w("six.", 5.8, 6.4),
                    w("Seven", 8.0, 9.0),
                    w("eight.", 9.0, 10.5),
                ],
            }],
            silences: None,
        }
    }

    fn cmd(json: &str) -> Command {
        serde_json::from_value(normalize_command_json(serde_json::from_str(json).unwrap())).unwrap()
    }

    fn delete(ranges: &[SourceRange]) -> Command {
        Command::DeleteSourceRanges {
            composition_id: None,
            item_id: "cam".into(),
            ranges: ranges.to_vec(),
            cuts: Vec::new(),
            ripple_track_ids: Vec::new(),
            locked_track_ids: Vec::new(),
        }
    }

    /// `(id, from, duration, source start in source frames)` for every video layer and audio item.
    fn spans(p: &Project) -> Vec<(String, i64, i64, f64)> {
        let mut v: Vec<_> = p
            .timeline
            .layers
            .iter()
            .map(|l| {
                let src = match &l.content {
                    Content::Video { clip, .. } => clip.timing.source_start.unwrap_or(0.0),
                    _ => -1.0,
                };
                (l.id.clone(), l.from, l.duration_in_frames, src)
            })
            .chain(p.timeline.audio.iter().map(|a| {
                (
                    a.id.clone(),
                    a.from,
                    a.duration_in_frames,
                    a.source_start_exact,
                )
            }))
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    fn cues(s: &Session) -> Vec<(i64, i64, String)> {
        let opts = CueOptions {
            max_chars: 80,
            max_seconds: 30.0,
        };
        timeline_cues(&s.project().timeline, 30.0, "m", &transcript(), &opts)
            .into_iter()
            .map(|c| {
                (
                    (c.start_seconds * 30.0).round() as i64,
                    (c.end_seconds * 30.0).round() as i64,
                    c.text,
                )
            })
            .collect()
    }

    #[test]
    fn deleting_two_sentences_and_long_pauses_ripples_the_clip_and_its_sound() {
        let t = transcript();
        let sentences = t.sentences();
        assert_eq!(sentences, vec![0..2, 2..4, 4..6, 6..8]);
        // Delete sentences B and D, then every pause over 0.5 s in the clip's source window (1 s - 11 s).
        let mut ranges = vec![
            t.word_span_to_source_range(2, 3).unwrap(),
            t.word_span_to_source_range(6, 7).unwrap(),
        ];
        let window = SourceRange {
            start: 1.0,
            end: 11.0,
        };
        let pauses = t.pauses(0.5, Some(window));
        assert_eq!(
            pauses,
            vec![
                SourceRange {
                    start: 2.5,
                    end: 3.5
                },
                SourceRange {
                    start: 6.4,
                    end: 8.0
                },
                SourceRange {
                    start: 10.5,
                    end: 11.0
                },
            ]
        );
        ranges.extend(pauses);

        let mut s = session();
        let delta = s.apply(delete(&ranges), None).unwrap();
        assert_eq!(delta.command, "deleteSourceRanges");
        // Kept source spans: A 1.0-2.5 (45 frames) and C-with-its-lead-in 5.0-6.4 (42 frames); the 0.2 s gap
        // between B and C is under the pause threshold and stays with C.
        assert_eq!(
            spans(s.project()),
            vec![
                ("bed".into(), 87, 60, 0.0),
                ("cam".into(), 0, 45, 30.0),
                ("cam~cut1".into(), 45, 42, 150.0),
                ("card".into(), 87, 60, -1.0),
                ("snd".into(), 0, 45, 30.0),
                ("snd~cut1".into(), 45, 42, 150.0),
            ]
        );
        // Captions follow the cut: A at 0-45, C at 45-87 (its words start 0.2 s into the piece).
        assert_eq!(
            cues(&s),
            vec![(0, 45, "One two.".into()), (51, 87, "Five six.".into())]
        );
    }

    #[test]
    fn undo_restores_the_exact_project_and_redo_reapplies_it() {
        let mut s = session();
        let before = s.to_json().unwrap();
        let cues_before = cues(&s);
        assert_eq!(cues_before.len(), 4);
        let t = transcript();
        let ranges = [t.word_span_to_source_range(2, 3).unwrap()];
        s.apply(delete(&ranges), None).unwrap();
        let after = s.to_json().unwrap();
        let cues_after = cues(&s);
        assert!(!cues_after.iter().any(|c| c.2.contains("Three")));
        // Sentence B (3.5 s .. 5.0 s source, record frames 75..120) is gone; C moved 45 frames left.
        assert_eq!(
            cues_after.iter().find(|c| c.2 == "Five six.").map(|c| c.0),
            Some(126 - 45)
        );

        s.undo(None).unwrap();
        assert_eq!(s.to_json().unwrap(), before);
        assert_eq!(cues(&s), cues_before);

        s.redo(None).unwrap();
        assert_eq!(s.to_json().unwrap(), after);
        assert_eq!(cues(&s), cues_after);
    }

    #[test]
    fn json_command_merges_overlapping_ranges_and_clips_outside_the_window() {
        let mut s = session();
        s.apply(
            cmd(
                r#"{ "op": "deleteSourceRanges", "itemId": "cam", "ranges": [
                { "start": 4.0, "end": 5.0 }, { "start": 0.0, "end": 2.0 },
                { "start": 3.0, "end": 4.5 }, { "start": 12.0, "end": 30.0 } ] }"#,
            ),
            None,
        )
        .unwrap();
        // 0-2 s clips to 1-2 s (frames 0..30), 3-5 s merges to frames 60..120, 12-30 s is outside. The
        // head cut removes the original piece, so the kept head is the second split.
        assert_eq!(
            spans(s.project()),
            vec![
                ("bed".into(), 210, 60, 0.0),
                ("cam~cut1".into(), 30, 180, 150.0),
                ("cam~cut2".into(), 0, 30, 60.0),
                ("card".into(), 210, 60, -1.0),
                ("snd~cut1".into(), 30, 180, 150.0),
                ("snd~cut2".into(), 0, 30, 60.0),
            ]
        );
    }

    #[test]
    fn a_range_covering_the_whole_item_removes_it_and_its_sound() {
        let mut s = session();
        s.apply(
            delete(&[SourceRange {
                start: 0.0,
                end: 60.0,
            }]),
            None,
        )
        .unwrap();
        assert_eq!(
            spans(s.project()),
            vec![("bed".into(), 0, 60, 0.0), ("card".into(), 0, 60, -1.0)]
        );
        assert!(cues(&s).is_empty());
    }

    #[test]
    fn ranges_outside_the_clip_and_non_media_items_are_refused() {
        let mut s = session();
        let before = s.to_json().unwrap();
        assert!(
            s.apply(
                delete(&[SourceRange {
                    start: 20.0,
                    end: 30.0
                }]),
                None
            )
            .is_err()
        );
        let card = Command::DeleteSourceRanges {
            composition_id: None,
            item_id: "card".into(),
            ranges: vec![SourceRange {
                start: 0.0,
                end: 1.0,
            }],
            cuts: Vec::new(),
            ripple_track_ids: Vec::new(),
            locked_track_ids: Vec::new(),
        };
        assert!(s.apply(card, None).is_err());
        assert_eq!(s.to_json().unwrap(), before);
        assert_eq!(s.undo_depth(None), 0);
    }

    /// `session()`'s clip and sound, plus a caption track `t1` (a caption across the first pause and a logo
    /// after the clip's middle), a track `t2` that does not keep sync, adjustment layers on `t3` (one over
    /// the whole clip, one inside the first pause), and a subtitle item on `t4` whose cues follow the speech.
    fn session_with_other_tracks() -> Session {
        Session::from_json(
            r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [ { "id": "v0", "order": 0 }, { "id": "a0", "order": 1 },
                            { "id": "t1", "order": 2 }, { "id": "t2", "order": 3 },
                            { "id": "t3", "order": 4 }, { "id": "t4", "order": 5 } ],
                "items": [
                    { "id": "cam", "trackId": "v0", "from": 0, "durationInFrames": 300, "type": "video",
                      "mediaId": "m", "src": "talk.mp4", "audioSrc": "embedded", "sourceStart": 30,
                      "sourceFps": 30 },
                    { "id": "snd", "trackId": "a0", "from": 0, "durationInFrames": 300, "type": "audio",
                      "mediaId": "m", "sourceStart": 30, "sourceFps": 30 },
                    { "id": "cap", "trackId": "t1", "from": 30, "durationInFrames": 90, "type": "text",
                      "text": "Caption" },
                    { "id": "logo", "trackId": "t1", "from": 200, "durationInFrames": 60, "type": "text",
                      "text": "Logo" },
                    { "id": "keep", "trackId": "t2", "from": 200, "durationInFrames": 60, "type": "text",
                      "text": "Keep" },
                    { "id": "grade", "trackId": "t3", "from": 0, "durationInFrames": 300,
                      "type": "adjustment" },
                    { "id": "flash", "trackId": "t3", "from": 50, "durationInFrames": 10,
                      "type": "adjustment" },
                    { "id": "subs", "trackId": "t4", "from": 0, "durationInFrames": 300, "type": "subtitle",
                      "cues": [ { "startSeconds": 0.0, "endSeconds": 1.4, "text": "One" },
                                { "startSeconds": 1.4, "endSeconds": 2.0, "text": "Two" },
                                { "startSeconds": 2.6, "endSeconds": 4.0, "text": "Three" } ] }
                ]
            }
        }"#,
            1,
        )
        .unwrap()
    }

    fn text_spans(p: &Project) -> Vec<(String, i64, i64)> {
        let mut v: Vec<_> = p
            .timeline
            .layers
            .iter()
            .filter(|l| matches!(l.content, Content::Text { .. }))
            .map(|l| (l.id.clone(), l.from, l.duration_in_frames))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn ripple_tracks_lose_the_same_span_and_others_stay() {
        let mut s = session_with_other_tracks();
        let before = s.to_json().unwrap();
        // The first pause, 2.5-3.5 s of source, plays at frames 45-75.
        let pause = Command::DeleteSourceRanges {
            composition_id: None,
            item_id: "cam".into(),
            ranges: vec![SourceRange {
                start: 2.5,
                end: 3.5,
            }],
            cuts: Vec::new(),
            ripple_track_ids: vec!["t1".into(), "v0".into(), "t3".into(), "t4".into()],
            locked_track_ids: Vec::new(),
        };
        s.apply(pause, None).unwrap();
        let adjustments: Vec<_> = s
            .project()
            .timeline
            .adjustments
            .iter()
            .map(|a| (a.id.clone(), a.from, a.duration_in_frames))
            .collect();
        assert_eq!(adjustments, vec![("grade".into(), 0, 270)]);
        // The subtitle shows after the cut what it showed 30 frames later before it.
        let shown = |s: &Session, frame: i64| {
            s.project()
                .timeline
                .layers
                .iter()
                .filter(|l| {
                    l.track_id == "t4" && l.from <= frame && frame < l.from + l.duration_in_frames
                })
                .find_map(|l| match &l.content {
                    Content::Subtitle(seg) => {
                        crate::subtitle::resolve_subtitle_text(seg, frame, l.from, 30.0)
                            .map(|t| t.spans.iter().map(|sp| sp.text.clone()).collect::<String>())
                    }
                    _ => None,
                })
        };
        assert_eq!(shown(&s, 20).as_deref(), Some("One"));
        assert_eq!(shown(&s, 50).as_deref(), Some("Three"));
        assert_eq!(shown(&s, 80).as_deref(), Some("Three"));
        assert_eq!(shown(&s, 100), None);
        assert_eq!(
            text_spans(s.project()),
            vec![
                ("cap".into(), 30, 15),
                ("cap~cut1".into(), 45, 45),
                ("keep".into(), 200, 60),
                ("logo".into(), 170, 60),
            ]
        );
        let cam: Vec<_> = spans(s.project())
            .into_iter()
            .filter(|(id, ..)| id.starts_with("cam"))
            .collect();
        assert_eq!(
            cam,
            vec![
                ("cam".into(), 0, 45, 30.0),
                ("cam~cut1".into(), 45, 225, 105.0)
            ]
        );
        s.undo(None).unwrap();
        assert_eq!(s.to_json().unwrap(), before);
    }

    #[test]
    fn json_names_ripple_tracks_and_an_unknown_one_changes_nothing() {
        let mut s = session_with_other_tracks();
        let before = s.to_json().unwrap();
        assert!(
            s.apply(
                cmd(
                    r#"{ "op": "deleteSourceRanges", "itemId": "cam", "rippleTrackIds": ["nope"],
                    "ranges": [ { "start": 2.5, "end": 3.5 } ] }"#
                ),
                None,
            )
            .is_err()
        );
        assert_eq!(s.to_json().unwrap(), before);
        s.apply(
            cmd(
                r#"{ "op": "deleteSourceRanges", "itemId": "cam", "rippleTrackIds": ["t1"],
                "ranges": [ { "start": 2.5, "end": 3.5 } ] }"#,
            ),
            None,
        )
        .unwrap();
        assert_eq!(
            text_spans(s.project())
                .into_iter()
                .find(|(id, ..)| id == "logo"),
            Some(("logo".into(), 170, 60))
        );
    }

    #[test]
    fn a_sound_trimmed_shorter_than_its_clip_stays_in_sync() {
        // `snd` starts 100 frames into the clip (source 130), so the first pause (frames 45-75) is outside it.
        let mut s = Session::from_json(
            r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [ { "id": "v0", "order": 0 }, { "id": "a0", "order": 1 } ],
                "items": [
                    { "id": "cam", "trackId": "v0", "from": 0, "durationInFrames": 300, "type": "video",
                      "mediaId": "m", "src": "talk.mp4", "sourceStart": 30, "sourceFps": 30 },
                    { "id": "snd", "trackId": "a0", "from": 100, "durationInFrames": 200, "type": "audio",
                      "mediaId": "m", "sourceStart": 130, "sourceFps": 30 }
                ]
            }
        }"#,
            1,
        )
        .unwrap();
        s.apply(
            delete(&[SourceRange {
                start: 2.5,
                end: 3.5,
            }]),
            None,
        )
        .unwrap();
        assert_eq!(
            spans(s.project()),
            vec![
                ("cam".into(), 0, 45, 30.0),
                ("cam~cut1".into(), 45, 225, 105.0),
                ("snd".into(), 70, 200, 130.0),
            ]
        );
    }

    /// What `track` plays at `frame`: the media and its source frame (30 fps media on a 30 fps timeline).
    fn playing(p: &Project, track: &str, frame: i64) -> Option<(String, i64)> {
        let inside = |from: i64, len: i64| from <= frame && frame < from + len;
        p.timeline
            .layers
            .iter()
            .filter(|l| l.track_id == track && inside(l.from, l.duration_in_frames))
            .find_map(|l| match &l.content {
                Content::Video { media_id, clip, .. } => Some((
                    media_id.clone(),
                    clip.timing.source_start.unwrap_or(0.0).round() as i64 + frame - l.from,
                )),
                _ => None,
            })
            .or_else(|| {
                p.timeline
                    .audio
                    .iter()
                    .filter(|a| a.track_id == track && inside(a.from, a.duration_in_frames))
                    .map(|a| {
                        (
                            a.media_id.clone(),
                            a.source_start_exact.round() as i64 + frame - a.from,
                        )
                    })
                    .next()
            })
    }

    /// Every frame `0..end` of every track before the cut that lies outside `removed` plays, after it, the same
    /// media and source frame at the frame moved left by the removed frames before it; nothing else changes.
    fn assert_every_track_loses_exactly(
        before: &Project,
        after: &Project,
        tracks: &[&str],
        removed: &[(i64, i64)],
        end: i64,
    ) {
        for track in tracks {
            for t in 0..end {
                if removed.iter().any(|&(a, b)| a <= t && t < b) {
                    continue;
                }
                let shift: i64 = removed.iter().map(|&(a, b)| (b.min(t) - a).max(0)).sum();
                assert_eq!(
                    playing(after, track, t - shift),
                    playing(before, track, t),
                    "track {track}: frame {t} should play at {} after the cut",
                    t - shift
                );
            }
        }
    }

    fn snd_cut(start_frame: i64, end_frame: i64) -> Command {
        // `snd` plays its media from source second 1, so timeline frame f is source second 1 + f / 30.
        Command::DeleteSourceRanges {
            composition_id: None,
            item_id: "snd".into(),
            ranges: vec![SourceRange {
                start: 1.0 + start_frame as f64 / 30.0,
                end: 1.0 + end_frame as f64 / 30.0,
            }],
            cuts: Vec::new(),
            ripple_track_ids: Vec::new(),
            locked_track_ids: Vec::new(),
        }
    }

    #[test]
    fn an_l_cut_loses_the_same_frames_on_both_tracks() {
        // `cam`'s sound `snd` runs 20 frames under the next shot `cam2`; `snd2` is `cam2`'s sound.
        let mut s = Session::from_json(
            r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [ { "id": "v0", "order": 0 }, { "id": "a0", "order": 1 } ],
                "items": [
                    { "id": "cam", "trackId": "v0", "from": 0, "durationInFrames": 300, "type": "video",
                      "mediaId": "m", "src": "talk.mp4", "sourceStart": 30, "sourceFps": 30,
                      "fadeIn": 0.5, "fadeOut": 0.5 },
                    { "id": "cam2", "trackId": "v0", "from": 300, "durationInFrames": 100, "type": "video",
                      "mediaId": "m2", "src": "next.mp4", "sourceStart": 0, "sourceFps": 30 },
                    { "id": "snd", "trackId": "a0", "from": 0, "durationInFrames": 320, "type": "audio",
                      "mediaId": "m", "sourceStart": 30, "sourceFps": 30 },
                    { "id": "snd2", "trackId": "a0", "from": 320, "durationInFrames": 100, "type": "audio",
                      "mediaId": "m2", "sourceStart": 20, "sourceFps": 30 }
                ],
                "transitions": [
                    { "id": "dissolve", "type": "visual", "presentation": "fade", "timing": "linear",
                      "leftClipId": "cam", "rightClipId": "cam2", "trackId": "v0", "durationInFrames": 10 }
                ],
                "keyframes": [ { "itemId": "cam2", "lanes": [ { "property": "x", "keyframes": [
                    { "id": "k0", "frame": 0, "value": 0, "easing": "linear" },
                    { "id": "k1", "frame": 50, "value": 100, "easing": "linear" } ] } ] } ]
            }
        }"#,
            1,
        )
        .unwrap();
        let before = s.project().clone();
        // The pause after `snd`'s last word plays at frames 290-320.
        s.apply(snd_cut(290, 320), None).unwrap();
        // Both tracks lose frames 290-320: the end of `cam`, the first 20 frames of `cam2`, the end of `snd`.
        assert_eq!(
            spans(s.project()),
            vec![
                ("cam".into(), 0, 290, 30.0),
                ("cam2~cut1".into(), 290, 80, 20.0),
                ("snd".into(), 0, 290, 30.0),
                ("snd2".into(), 290, 100, 20.0),
            ]
        );
        assert_every_track_loses_exactly(&before, s.project(), &["v0", "a0"], &[(290, 320)], 420);
        // `cam2` lost its first 20 frames, so `cam2~cut1` carries its keyframes shifted by -20.
        let cam2_cut_kf = s
            .project()
            .timeline
            .keyframes
            .get("cam2~cut1")
            .expect("cam2~cut1 keeps shifted keyframes");
        assert_eq!(
            cam2_cut_kf.lanes[0]
                .keyframes
                .iter()
                .map(|k| k.frame)
                .collect::<Vec<_>>(),
            vec![-20.0, 30.0]
        );
        // Undo restores the fades, the keyframes and the transition of the cut clips.
        assert!(before.timeline.keyframes.contains_key("cam2"));
        s.undo(None).unwrap();
        assert_eq!(s.project(), &before);
        assert_eq!(s.project().timeline.transitions.len(), 1);
    }

    #[test]
    fn a_split_video_under_one_sound_loses_the_same_frames_as_the_sound() {
        // `cam1` and `cam2` are one shot split at frame 100, under its continuous sound `snd`.
        let session = || {
            Session::from_json(
                r#"{
                "schemaVersion": "2.1", "id": "p", "name": "p",
                "metadata": { "width": 320, "height": 180, "fps": 30 },
                "timeline": {
                    "tracks": [ { "id": "v0", "order": 0 }, { "id": "a0", "order": 1 } ],
                    "items": [
                        { "id": "cam1", "trackId": "v0", "from": 0, "durationInFrames": 100, "type": "video",
                          "mediaId": "m", "src": "talk.mp4", "sourceStart": 30, "sourceFps": 30 },
                        { "id": "cam2", "trackId": "v0", "from": 100, "durationInFrames": 200, "type": "video",
                          "mediaId": "m", "src": "talk.mp4", "sourceStart": 130, "sourceFps": 30 },
                        { "id": "snd", "trackId": "a0", "from": 0, "durationInFrames": 300, "type": "audio",
                          "mediaId": "m", "sourceStart": 30, "sourceFps": 30 }
                    ]
                }
            }"#,
                1,
            )
            .unwrap()
        };
        let mut s = session();
        let before = s.project().clone();
        s.apply(snd_cut(90, 110), None).unwrap();
        assert_eq!(
            spans(s.project()),
            vec![
                ("cam1".into(), 0, 90, 30.0),
                ("cam2~cut1".into(), 90, 190, 140.0),
                ("snd".into(), 0, 90, 30.0),
                ("snd~cut1".into(), 90, 190, 140.0),
            ]
        );
        assert_every_track_loses_exactly(&before, s.project(), &["v0", "a0"], &[(90, 110)], 300);
        s.undo(None).unwrap();
        assert_eq!(s.project(), &before);

        // Any span, also several at once, across or beside the split: both tracks stay in sync.
        for spans in [
            vec![(95, 100)],
            vec![(100, 105)],
            vec![(0, 10), (99, 101), (290, 300)],
            vec![(40, 60), (80, 120), (150, 151)],
            vec![(0, 300)],
        ] {
            let mut s = session();
            let before = s.project().clone();
            let cmd = Command::DeleteSourceRanges {
                composition_id: None,
                item_id: "snd".into(),
                ranges: spans
                    .iter()
                    .map(|&(a, b)| SourceRange {
                        start: 1.0 + a as f64 / 30.0,
                        end: 1.0 + b as f64 / 30.0,
                    })
                    .collect(),
                cuts: Vec::new(),
                ripple_track_ids: Vec::new(),
                locked_track_ids: Vec::new(),
            };
            s.apply(cmd, None).unwrap();
            assert_every_track_loses_exactly(&before, s.project(), &["v0", "a0"], &spans, 300);
            s.undo(None).unwrap();
            assert_eq!(s.project(), &before);
        }
    }

    #[test]
    fn only_the_outer_pieces_keep_the_fades() {
        let mut s = Session::from_json(
            r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [ { "id": "v0", "order": 0 }, { "id": "a0", "order": 1 } ],
                "items": [
                    { "id": "cam", "trackId": "v0", "from": 0, "durationInFrames": 300, "type": "video",
                      "mediaId": "m", "src": "talk.mp4", "audioSrc": "embedded", "sourceStart": 30,
                      "sourceFps": 30, "fadeIn": 0.5, "fadeOut": 0.5, "audioFadeIn": 0.25,
                      "audioFadeOut": 0.25 },
                    { "id": "snd", "trackId": "a0", "from": 0, "durationInFrames": 300, "type": "audio",
                      "mediaId": "m", "sourceStart": 30, "sourceFps": 30, "audioFadeIn": 0.5,
                      "audioFadeOut": 0.5 }
                ]
            }
        }"#,
            1,
        )
        .unwrap();
        let before = s.to_json().unwrap();
        // Two pauses, frames 45-75 and 162-210: three pieces of each clip.
        s.apply(
            delete(&[
                SourceRange {
                    start: 2.5,
                    end: 3.5,
                },
                SourceRange {
                    start: 6.4,
                    end: 8.0,
                },
            ]),
            None,
        )
        .unwrap();
        let p = s.project();
        let mut video: Vec<_> = p
            .timeline
            .layers
            .iter()
            .map(|l| {
                let Content::Video { embedded_audio, .. } = &l.content else {
                    panic!("not a video layer");
                };
                (
                    l.from,
                    l.fade_in_seconds,
                    l.fade_out_seconds,
                    embedded_audio.fade_in.0,
                    embedded_audio.fade_out.0,
                )
            })
            .collect();
        video.sort_by_key(|v| v.0);
        assert_eq!(
            video,
            vec![
                (0, 0.5, 0.0, 0.25, 0.0),
                (45, 0.0, 0.0, 0.0, 0.0),
                (132, 0.0, 0.5, 0.0, 0.25),
            ]
        );
        let mut audio: Vec<_> = p
            .timeline
            .audio
            .iter()
            .map(|a| (a.from, a.fade_in.0, a.fade_out.0))
            .collect();
        audio.sort_by_key(|a| a.0);
        assert_eq!(audio, vec![(0, 0.5, 0.0), (45, 0.0, 0.0), (132, 0.0, 0.5)]);
        s.undo(None).unwrap();
        assert_eq!(s.to_json().unwrap(), before);
    }

    #[test]
    fn transitions_follow_the_pieces_of_a_text_cut() {
        // `cam` dissolves into the still `next`; on the sync-locked `t1` two stills dissolve at frame 60.
        let mut s = Session::from_json(
            r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [ { "id": "v0", "order": 0 }, { "id": "t1", "order": 1 } ],
                "items": [
                    { "id": "cam", "trackId": "v0", "from": 0, "durationInFrames": 300, "type": "video",
                      "mediaId": "m", "src": "talk.mp4", "sourceStart": 30, "sourceEnd": 330,
                      "sourceDuration": 400, "sourceFps": 30 },
                    { "id": "next", "trackId": "v0", "from": 300, "durationInFrames": 60, "type": "image",
                      "mediaId": "still" },
                    { "id": "img1", "trackId": "t1", "from": 40, "durationInFrames": 20, "type": "image",
                      "mediaId": "s1" },
                    { "id": "img2", "trackId": "t1", "from": 60, "durationInFrames": 40, "type": "image",
                      "mediaId": "s2" }
                ],
                "transitions": [
                    { "id": "out", "type": "visual", "presentation": "fade", "timing": "linear",
                      "leftClipId": "cam", "rightClipId": "next", "trackId": "v0", "durationInFrames": 10 },
                    { "id": "mid", "type": "visual", "presentation": "fade", "timing": "linear",
                      "leftClipId": "img1", "rightClipId": "img2", "trackId": "t1", "durationInFrames": 4 }
                ]
            }
        }"#,
            1,
        )
        .unwrap();
        let before = s.to_json().unwrap();
        // The first pause, frames 45-75.
        let delta = s
            .apply(
                Command::DeleteSourceRanges {
                    composition_id: None,
                    item_id: "cam".into(),
                    ranges: vec![SourceRange {
                        start: 2.5,
                        end: 3.5,
                    }],
                    cuts: Vec::new(),
                    ripple_track_ids: vec!["t1".into()],
                    locked_track_ids: Vec::new(),
                },
                None,
            )
            .unwrap();
        assert_eq!(delta.transition_breakages, vec![]);
        let joined: Vec<_> = s
            .project()
            .timeline
            .transitions
            .iter()
            .map(|t| {
                (
                    t.id.clone(),
                    t.left_clip_id.clone(),
                    t.right_clip_id.clone(),
                )
            })
            .collect();
        assert_eq!(
            joined,
            vec![
                ("out".into(), "cam~cut1".into(), "next".into()),
                ("mid".into(), "img1".into(), "img2~cut1".into()),
            ]
        );
        s.undo(None).unwrap();
        assert_eq!(s.to_json().unwrap(), before);
    }

    #[test]
    fn locked_tracks_are_never_cut_or_rippled() {
        let mut s = session_with_other_tracks();
        let before = s.to_json().unwrap();
        // Locking the target clip's own track refuses without changing anything.
        let refused = Command::DeleteSourceRanges {
            composition_id: None,
            item_id: "cam".into(),
            ranges: vec![SourceRange {
                start: 2.5,
                end: 3.5,
            }],
            cuts: Vec::new(),
            ripple_track_ids: vec!["t1".into()],
            locked_track_ids: vec!["v0".into()],
        };
        assert!(s.apply(refused, None).is_err());
        assert_eq!(s.to_json().unwrap(), before);

        // Locking synced audio track `a0` and ripple track `t1` keeps both untouched while cutting `v0` and `t3`.
        s.apply(
            cmd(r#"{ "op": "deleteSourceRanges", "itemId": "cam",
                     "ranges": [ { "start": 2.5, "end": 3.5 } ],
                     "rippleTrackIds": ["t1", "t3"],
                     "lockedTrackIds": ["a0", "t1"] }"#),
            None,
        )
        .unwrap();
        // `v0` was cut, `a0` stayed intact (0..300), `t1` (`cap` at 30..120 and `logo` at 200..260) stayed intact,
        // and unlocked ripple track `t3` (`grade`) shortened to 270.
        let media: Vec<_> = spans(s.project())
            .into_iter()
            .filter(|(id, ..)| id.starts_with("cam") || id.starts_with("snd"))
            .collect();
        assert_eq!(
            media,
            vec![
                ("cam".into(), 0, 45, 30.0),
                ("cam~cut1".into(), 45, 225, 105.0),
                ("snd".into(), 0, 300, 30.0),
            ]
        );
        assert_eq!(
            text_spans(s.project()),
            vec![
                ("cap".into(), 30, 90),
                ("keep".into(), 200, 60),
                ("logo".into(), 200, 60),
            ]
        );
        assert_eq!(
            s.project()
                .timeline
                .adjustments
                .iter()
                .map(|a| (a.id.clone(), a.from, a.duration_in_frames))
                .collect::<Vec<_>>(),
            vec![("grade".into(), 0, 270)]
        );
        s.undo(None).unwrap();
        assert_eq!(s.to_json().unwrap(), before);
    }

    #[test]
    fn multi_clip_cuts_execute_atomically_in_one_undo_step() {
        // Two clips on `v0` with synced sound on `a0`: A plays 0-2 s at 0..60, B plays 4-6 s at 60..120.
        let mut s = Session::from_json(
            r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [ { "id": "v0", "order": 0 }, { "id": "a0", "order": 1 } ],
                "items": [
                    { "id": "a", "trackId": "v0", "from": 0, "durationInFrames": 60, "type": "video",
                      "mediaId": "m", "src": "talk.mp4", "sourceStart": 0, "sourceFps": 30 },
                    { "id": "b", "trackId": "v0", "from": 60, "durationInFrames": 60, "type": "video",
                      "mediaId": "m", "src": "talk.mp4", "sourceStart": 120, "sourceFps": 30 },
                    { "id": "sa", "trackId": "a0", "from": 0, "durationInFrames": 60, "type": "audio",
                      "mediaId": "m", "sourceStart": 0, "sourceFps": 30, "linkedGroupId": "ga" },
                    { "id": "sb", "trackId": "a0", "from": 60, "durationInFrames": 60, "type": "audio",
                      "mediaId": "m", "sourceStart": 120, "sourceFps": 30, "linkedGroupId": "gb" }
                ]
            }
        }"#,
            1,
        )
        .unwrap();
        let before = s.to_json().unwrap();
        s.apply(
            cmd(r#"{ "op": "deleteSourceRanges",
                     "cuts": [
                       { "itemId": "a", "ranges": [ { "start": 0.5, "end": 1.0 } ] },
                       { "itemId": "sa", "ranges": [ { "start": 0.5, "end": 1.0 } ] },
                       { "itemId": "b", "ranges": [ { "start": 4.5, "end": 5.0 } ] }
                     ],
                     "rippleTrackIds": ["v0", "a0"] }"#),
            None,
        )
        .unwrap();
        assert_eq!(s.undo_depth(None), 1);
        assert_eq!(
            spans(s.project()),
            vec![
                ("a".into(), 0, 15, 0.0),
                ("a~cut1".into(), 15, 30, 30.0),
                ("b".into(), 45, 15, 120.0),
                ("b~cut1".into(), 60, 30, 150.0),
                ("sa".into(), 0, 15, 0.0),
                ("sa~cut1".into(), 15, 30, 30.0),
                ("sb".into(), 45, 15, 120.0),
                ("sb~cut1".into(), 60, 30, 150.0),
            ]
        );
        // Split audio pieces get distinct linked_group IDs per slice (#41).
        let audio_groups: HashMap<&str, Option<&str>> = s
            .project()
            .timeline
            .audio
            .iter()
            .map(|a| (a.id.as_str(), a.linked_group_id.as_deref()))
            .collect();
        assert_eq!(audio_groups["sa"], Some("ga"));
        assert_eq!(audio_groups["sa~cut1"], Some("ga~cut1"));
        assert_eq!(audio_groups["sb"], Some("gb"));
        assert_eq!(audio_groups["sb~cut1"], Some("gb~cut1"));

        // Single undo restores the entire multi-clip edit.
        s.undo(None).unwrap();
        assert_eq!(s.to_json().unwrap(), before);
    }

    #[test]
    fn keyframes_are_remapped_across_split_pieces_and_shortened_adjustments() {
        let mut s = Session::from_json(
            r##"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [ { "id": "v0", "order": 0 }, { "id": "adj", "order": 1 }, { "id": "msk", "order": 2 } ],
                "items": [
                    { "id": "cam", "trackId": "v0", "from": 0, "durationInFrames": 300, "type": "video",
                      "mediaId": "m", "src": "talk.mp4", "sourceStart": 30, "sourceFps": 30 },
                    { "id": "grade", "trackId": "adj", "from": 0, "durationInFrames": 300, "type": "adjustment" },
                    { "id": "vignette", "trackId": "msk", "from": 60, "durationInFrames": 180,
                      "type": "shape", "isMask": true, "shapeType": "rectangle", "fillColor": "#ffffff",
                      "transform": { "x": 0, "y": 0, "width": 100, "height": 100 } }
                ],
                "keyframes": [
                    { "itemId": "cam", "lanes": [ { "property": "opacity", "keyframes": [
                        { "id": "c0", "frame": 0, "value": 0, "easing": "linear" },
                        { "id": "c1", "frame": 150, "value": 1, "easing": "linear" } ] } ] },
                    { "itemId": "grade", "lanes": [ { "property": "opacity", "keyframes": [
                        { "id": "g0", "frame": 10, "value": 0, "easing": "linear" },
                        { "id": "g1", "frame": 60, "value": 0.5, "easing": "linear" },
                        { "id": "g2", "frame": 120, "value": 1, "easing": "linear" } ] } ] },
                    { "itemId": "vignette", "lanes": [ { "property": "opacity", "keyframes": [
                        { "id": "m0", "frame": 0, "value": 0, "easing": "linear" },
                        { "id": "m1", "frame": 40, "value": 1, "easing": "linear" } ] } ] }
                ]
            }
        }"##,
            1,
        )
        .unwrap();
        let before = s.project().clone();
        // Cut frames 45..75 (source 2.5..3.5 s) on `v0`, `adj`, and `msk`.
        let delta = s
            .apply(
                Command::DeleteSourceRanges {
                    composition_id: None,
                    item_id: String::new(),
                    ranges: Vec::new(),
                    cuts: vec![SourceRangeCutTarget {
                        item_id: "cam".into(),
                        ranges: vec![SourceRange {
                            start: 2.5,
                            end: 3.5,
                        }],
                    }],
                    ripple_track_ids: vec!["adj".into(), "msk".into()],
                    locked_track_ids: Vec::new(),
                },
                None,
            )
            .unwrap();
        assert!(delta.changes.contains(&ChangeKind::Keyframes));

        let kf_frames = |id: &str| -> Vec<f64> {
            s.project().timeline.keyframes.get(id).unwrap().lanes[0]
                .keyframes
                .iter()
                .map(|k| k.frame)
                .collect()
        };
        // `cam` (0..45) keeps its original curve; `cam~cut1` (starts at original frame 75) shifts by -75.
        assert_eq!(kf_frames("cam"), vec![0.0, 150.0]);
        assert_eq!(kf_frames("cam~cut1"), vec![-75.0, 75.0]);
        // `grade` (0..300 -> 0..270): frame 10 stays 10, frame 60 inside [45,75) is dropped, frame 120 shifts to 90.
        assert_eq!(kf_frames("grade"), vec![10.0, 90.0]);
        // `vignette` (60..240 -> 45..210, head [60,75) cut): frame 0 (timeline 60) inside [45,75) is dropped;
        // frame 40 (timeline 100) ripples to timeline 70 -> local frame 70 - 45 = 25!
        assert_eq!(kf_frames("vignette"), vec![25.0]);

        s.undo(None).unwrap();
        assert_eq!(s.project(), &before);
    }

    #[test]
    fn delete_source_ranges_derives_track_locks_and_sync_locks_from_session() {
        let mut s = Session::from_json(
            r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [
                    { "id": "v0", "order": 0 },
                    { "id": "a0", "order": 1 },
                    { "id": "t_sync", "order": 2 },
                    { "id": "t_nosync", "order": 3, "syncLock": false },
                    { "id": "t_locked", "order": 4, "locked": true }
                ],
                "items": [
                    { "id": "cam", "trackId": "v0", "from": 0, "durationInFrames": 300, "type": "video",
                      "mediaId": "m", "src": "talk.mp4", "audioSrc": "embedded", "sourceStart": 30,
                      "sourceFps": 30, "linkedGroupId": "g-talk" },
                    { "id": "snd", "trackId": "a0", "from": 0, "durationInFrames": 300, "type": "audio",
                      "mediaId": "m", "sourceStart": 30, "sourceFps": 30, "linkedGroupId": "g-talk" },
                    { "id": "sync_txt", "trackId": "t_sync", "from": 200, "durationInFrames": 60, "type": "text",
                      "text": "Sync" },
                    { "id": "nosync_txt", "trackId": "t_nosync", "from": 200, "durationInFrames": 60, "type": "text",
                      "text": "NoSync" },
                    { "id": "locked_txt", "trackId": "t_locked", "from": 200, "durationInFrames": 60, "type": "text",
                      "text": "Locked" }
                ]
            }
        }"#,
            1,
        )
        .unwrap();
        let before = s.to_json().unwrap();

        // Empty ripple_track_ids and locked_track_ids: Session derives sync-locked and locked tracks.
        let cut = Command::DeleteSourceRanges {
            composition_id: None,
            item_id: "cam".into(),
            ranges: vec![SourceRange {
                start: 2.5,
                end: 3.5,
            }],
            cuts: Vec::new(),
            ripple_track_ids: Vec::new(),
            locked_track_ids: Vec::new(),
        };
        s.apply(cut, None).unwrap();

        // t_sync shifts left by 30 frames (200 -> 170); t_nosync and t_locked stay at 200.
        assert_eq!(
            text_spans(s.project()),
            vec![
                ("locked_txt".into(), 200, 60),
                ("nosync_txt".into(), 200, 60),
                ("sync_txt".into(), 170, 60),
            ]
        );
        // Video and audio split slices both get matching distinct linked_group_id values.
        let cam_cut = s
            .project()
            .timeline
            .layers
            .iter()
            .find(|l| l.id == "cam~cut1")
            .unwrap();
        let snd_cut = s
            .project()
            .timeline
            .audio
            .iter()
            .find(|a| a.id == "snd~cut1")
            .unwrap();
        assert_eq!(cam_cut.linked_group_id, snd_cut.linked_group_id);
        assert_ne!(cam_cut.linked_group_id.as_deref(), Some("g-talk"));

        s.undo(None).unwrap();
        assert_eq!(s.to_json().unwrap(), before);
    }

    #[test]
    fn delete_source_ranges_preserves_j_l_cut_link_groups_and_refuses_locked_linked_partner() {
        // J-cut: linked audio starts at frame 0 (sourceStart 0), linked video starts at frame 30 (sourceStart 30).
        let mut s = Session::from_json(
            r#"{
            "schemaVersion": "2.1", "id": "p-jcut", "name": "J-Cut",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [
                    { "id": "v0", "order": 0 },
                    { "id": "a0", "order": 1 }
                ],
                "items": [
                    { "id": "cam", "trackId": "v0", "from": 30, "durationInFrames": 90, "type": "video",
                      "mediaId": "m", "src": "talk.mp4", "sourceStart": 30, "sourceFps": 30,
                      "linkedGroupId": "g-jcut" },
                    { "id": "snd", "trackId": "a0", "from": 0, "durationInFrames": 120, "type": "audio",
                      "mediaId": "m", "sourceStart": 0, "sourceFps": 30,
                      "linkedGroupId": "g-jcut" }
                ]
            }
        }"#,
            1,
        )
        .unwrap();
        let before = s.to_json().unwrap();

        // Locking linked partner's track `a0` must REFUSE the cut without mutating timeline.
        let refused = Command::DeleteSourceRanges {
            composition_id: None,
            item_id: "cam".into(),
            ranges: vec![SourceRange {
                start: 2.0,
                end: 2.5,
            }],
            cuts: Vec::new(),
            ripple_track_ids: Vec::new(),
            locked_track_ids: vec!["a0".into()],
        };
        assert!(
            s.apply(refused, None).is_err(),
            "cutting when linked partner is on a locked track must be refused"
        );
        assert_eq!(s.to_json().unwrap(), before);

        // Unlocked cut at [2.0s, 2.5s) (frames [60, 75)) splits both cam and snd:
        // Left J-cut pair (cam@30 and snd@0) MUST stay in the SAME linkedGroupId,
        // and right pair (cam~cut1@60 and snd~cut1@60) MUST share a distinct linkedGroupId!
        let cut = Command::DeleteSourceRanges {
            composition_id: None,
            item_id: "cam".into(),
            ranges: vec![SourceRange {
                start: 2.0,
                end: 2.5,
            }],
            cuts: Vec::new(),
            ripple_track_ids: Vec::new(),
            locked_track_ids: Vec::new(),
        };
        s.apply(cut, None).unwrap();
        let tl = &s.project().timeline;
        let cam_l = tl.layers.iter().find(|l| l.id == "cam").unwrap();
        let cam_r = tl.layers.iter().find(|l| l.id == "cam~cut1").unwrap();
        let snd_l = tl.audio.iter().find(|a| a.id == "snd").unwrap();
        let snd_r = tl.audio.iter().find(|a| a.id == "snd~cut1").unwrap();
        assert_eq!(
            cam_l.linked_group_id, snd_l.linked_group_id,
            "left J-cut video@30 and audio@0 must stay linked"
        );
        assert_eq!(
            cam_r.linked_group_id, snd_r.linked_group_id,
            "right J-cut video and audio must stay linked"
        );
        assert_ne!(
            cam_l.linked_group_id, cam_r.linked_group_id,
            "left and right slices must have distinct link groups"
        );
    }
}
