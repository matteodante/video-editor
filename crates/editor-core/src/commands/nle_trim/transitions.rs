use std::collections::{BTreeSet, HashMap, HashSet};

use super::draft::*;
use super::types::*;
use super::window::*;
use crate::commands::{
    ChangeKind, RemovedItemSnapshot, SessionDelta, SessionError, TransitionBreakage,
    TransitionBreakageReason, timeline_mut,
};
use crate::keyframes::ItemKeyframes;
use crate::project::types::AudioItem;
use crate::project::{AdjustmentLayer, Content, Controller, Layer, MaskLayer, Project, Timeline};
use crate::time::{timeline_to_source_frames, to_rate};
use crate::transitions::Transition;

// ---------------------------------------------------------------------------
// Commit and undo
// ---------------------------------------------------------------------------

/// What a command changed, for the [`SessionDelta`] of both the edit and its undo.
#[derive(Clone, Debug, Default)]
pub(super) struct Report {
    pub(super) item_ids: Vec<String>,
    pub(super) range: Option<(i64, i64)>,
}

impl Report {
    pub(super) fn touch(&mut self, id: &str, spans: &[(i64, i64)]) {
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
    pub(super) created_tracks: Vec<String>,
    pub(super) created: Vec<String>,
    /// `(source_item_id, created_item_id)` for items cloned/split from an existing item.
    pub(crate) split_origins: Vec<(String, String)>,
    /// `(surviving_primary_id, removed_sibling_ids)` recorded by `JoinItems`.
    pub(crate) join_merges: Vec<(String, Vec<String>)>,
    pub(super) shifted: Vec<(String, i64)>,
    pub(super) modified: Vec<AnyItem>,
    pub(super) removed: Vec<RemovedItemSnapshot>,
    /// The keyframes of every id whose keyframes changed, as they were (`None`: none).
    pub(super) keyframes: Vec<(String, Option<ItemKeyframes>)>,
    /// The extrusions of every id whose extrusion changed, as they were (`None`: none).
    pub(super) extrusions: Vec<(String, Option<crate::project::types::ExtrusionSettings>)>,
    /// The transitions as they were, when the command changed them.
    pub(super) transitions: Option<Vec<Transition>>,
    pub(super) report: Report,
}

impl NleUndo {
    pub(super) fn fill(&self, delta: &mut SessionDelta) {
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

    pub(super) fn restore(&self, tl: &mut Timeline) {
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
        tl.restore_extrusions(&self.extrusions);
        if let Some(transitions) = &self.transitions {
            tl.transitions.clone_from(transitions);
        }
    }
}

pub(super) fn drop_ids<T: Kind>(tl: &mut Timeline, ids: &HashSet<&str>) {
    T::items(tl).retain(|i| !ids.contains(i.id()));
}

pub(super) fn set_start_by_id<T: Kind>(tl: &mut Timeline, id: &str, from: i64) {
    if let Some(item) = T::items(tl).iter_mut().find(|i| i.id() == id) {
        item.set_start(from);
    }
}

pub(super) fn replace_by_id<T: Kind>(tl: &mut Timeline, item: T) {
    if let Some(slot) = T::items(tl).iter_mut().find(|i| i.id() == item.id()) {
        *slot = item;
    }
}

pub(super) fn insert_at<T: Kind>(tl: &mut Timeline, index: usize, item: T) {
    let items = T::items(tl);
    let at = index.min(items.len());
    items.insert(at, item);
}

pub(super) fn insert_after<T: Kind>(tl: &mut Timeline, anchor: Option<&str>, item: T) {
    let items = T::items(tl);
    match anchor.and_then(|a| items.iter().position(|i| i.id() == a)) {
        Some(pos) => items.insert(pos + 1, item),
        None => items.push(item),
    }
}

/// Writes one item vector back from the draft, in place and in order, and records
/// how to undo each change against the item's original index.
pub(super) fn commit_kind<T: Kind>(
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
pub(super) fn planned_keyframes(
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
pub(super) fn cut_tails(entries: &[Entry]) -> HashMap<String, String> {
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
pub(super) struct Joined<'t> {
    pub(super) track: &'t str,
    pub(super) from: i64,
    pub(super) frames: i64,
    /// The layer, when the clip is one a transition can join: a video, a still or a composition.
    pub(super) visual: Option<&'t Layer>,
}

impl Joined<'_> {
    pub(super) fn end(&self) -> i64 {
        self.from + self.frames
    }
}

/// One frame of slack either way at a cut, as the editor and the renderer allow
/// (`transitions::FRAME_EPSILON`).
pub(super) fn meet(left_end: i64, right_from: i64) -> bool {
    (left_end - right_from).abs() <= 1
}

pub(super) fn overlap(left_end: i64, right_from: i64) -> bool {
    right_from < left_end - 1
}

/// Source frames as timeline frames at `speed`, as the editor's `sourceToTimelineFrames` counts
/// them: unchanged at speed 1 and the timeline rate, else scaled and rounded toward zero.
pub(super) fn source_to_timeline_frames(
    frames: f64,
    speed: f64,
    source_fps: f64,
    timeline_fps: f64,
) -> f64 {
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
pub(super) fn transition_handle(l: &Layer, head: bool, ctx: Ctx<'_>) -> f64 {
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
pub(super) fn max_transition_frames(
    left: &Layer,
    right: &Layer,
    alignment: Option<f64>,
    ctx: Ctx<'_>,
) -> i64 {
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
pub(super) enum Repair {
    Keep,
    Resize(f64),
    Drop(TransitionBreakageReason, &'static str, Vec<String>),
}

/// The clip next to `kept` on its track that meets or overlaps it, on the side the gone clip was
/// on (`left`), when a transition can join it.
pub(super) fn neighbour_for(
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

/// Try the neighbour of the surviving clip. The replacement still has to pass the same
/// duration and media handle checks as a transition whose original clips both survived.
fn rejoin_missing(
    t: &mut Transition,
    clips: &HashMap<&str, Joined<'_>>,
    by_track: &HashMap<&str, Vec<(&str, &Joined<'_>)>>,
) -> Option<String> {
    match (
        clips.get(t.left_clip_id.as_str()),
        clips.get(t.right_clip_id.as_str()),
    ) {
        (None, Some(right)) => neighbour_for(&t.right_clip_id, right, true, by_track)
            .map(|id| std::mem::replace(&mut t.left_clip_id, id)),
        (Some(left), None) => neighbour_for(&t.left_clip_id, left, false, by_track)
            .map(|id| std::mem::replace(&mut t.right_clip_id, id)),
        _ => None,
    }
}

pub(super) fn repair(t: &Transition, clips: &HashMap<&str, Joined<'_>>, ctx: Ctx<'_>) -> Repair {
    let both = || vec![t.left_clip_id.clone(), t.right_clip_id.clone()];
    let (left, right) = match (
        clips.get(t.left_clip_id.as_str()),
        clips.get(t.right_clip_id.as_str()),
    ) {
        (Some(left), Some(right)) => (left, right),
        (left, right) => {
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
pub(super) fn repair_transitions(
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
        let mut rejoined_cuts = HashSet::new();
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
                let replaced = rejoin_missing(&mut t, &clips, &by_track);
                let mut decision = repair(&t, &clips, ctx);
                // Removing B from A-B-C can move both transitions onto A-C.
                // Keep the first viable transition in document order.
                if let Some(gone) = replaced
                    && !matches!(decision, Repair::Drop(..))
                    && !rejoined_cuts.insert((t.left_clip_id.clone(), t.right_clip_id.clone()))
                {
                    decision = Repair::Drop(
                        TransitionBreakageReason::ClipDeleted,
                        "Transition removed: replacement cut already has a transition",
                        vec![gone],
                    );
                }
                match decision {
                    Repair::Keep => Some(t),
                    Repair::Resize(frames) => {
                        t.duration_in_frames = frames;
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
pub(in crate::commands) fn repair_cut_transitions(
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

/// Repairs transitions touching `changed_ids` after structural edits (`InsertItems`, `PatchItems`,
/// `MoveItems`, `RemoveItems`), returning the prior transition list if any changed alongside removed breakages.
pub(in crate::commands) fn repair_timeline_transitions(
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
pub(super) fn commit(
    tl: &mut Timeline,
    draft: Draft<'_>,
    ctx: Ctx<'_>,
) -> (NleUndo, Vec<TransitionBreakage>) {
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
    undo.extrusions = tl.sync_extrusions_for_layer_changes(&undo.split_origins, &removed_ids);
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
