use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::types::*;
use super::window::*;
use crate::commands::SessionError;
use crate::keyframes::ItemKeyframes;
use crate::project::Timeline;
use crate::project::types::Track;

// ---------------------------------------------------------------------------
// Draft
// ---------------------------------------------------------------------------

/// Pieces per source item, sorted by start frame as (start, end, new item id).
pub(super) type SplitPieces = HashMap<String, Vec<(i64, i64, String)>>;

/// Where an item in the draft comes from, which decides how [`super::transitions::commit`] stores it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Origin {
    Existing,
    /// The right half of a split; it goes right after the left half in its vector.
    SplitFrom(String),
    /// A new clip from an insert or overwrite; it goes at the end of its vector.
    Fresh,
}

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub(super) item: AnyItem,
    pub(super) origin: Origin,
    /// The existing item this one is a piece of: itself, or the item a right half was cut
    /// from. It carries that item's keyframes. `None` for a new clip.
    pub(super) piece_of: Option<String>,
    /// Frames the item's content moved earlier since planning began; its keyframes, which
    /// count from its start, move back by as many.
    pub(super) shift: i64,
}

/// Hands out ids for split right halves: the caller's `split_ids` entry, or
/// `{id}-r`, `{id}-r2`, … skipping every id the timeline or this command uses.
pub(super) struct IdAlloc<'a> {
    pub(super) requested: &'a BTreeMap<String, String>,
    pub(super) taken: HashSet<String>,
}

impl<'a> IdAlloc<'a> {
    pub(super) fn new(tl: &Timeline, requested: &'a BTreeMap<String, String>) -> Self {
        let mut taken = HashSet::new();
        taken.extend(tl.layers.iter().map(|i| i.id.clone()));
        taken.extend(tl.masks.iter().map(|i| i.id.clone()));
        taken.extend(tl.controllers.iter().map(|i| i.id.clone()));
        taken.extend(tl.adjustments.iter().map(|i| i.id.clone()));
        taken.extend(tl.audio.iter().map(|i| i.id.clone()));
        Self { requested, taken }
    }

    pub(super) fn reserve(&mut self, id: &str) -> Result<(), SessionError> {
        if id.is_empty() {
            return Err(invalid("item ids must not be empty"));
        }
        if !self.taken.insert(id.to_owned()) {
            return Err(invalid(format!("item `{id}` already exists")));
        }
        Ok(())
    }

    pub(super) fn split_id(&mut self, original: &str) -> Result<String, SessionError> {
        if let Some(id) = self.requested.get(original) {
            self.reserve(id)?;
            return Ok(id.clone());
        }
        Ok(free_name(original, &mut self.taken))
    }
}

/// Owned copies of every item on the tracks a command may touch.
pub(super) struct Draft<'a> {
    pub(super) entries: Vec<Entry>,
    pub(super) tracks: BTreeSet<String>,
    pub(super) new_tracks: Vec<Track>,
    pub(super) remove_transitions: HashSet<String>,
    pub(super) transition_remaps: HashMap<String, String>,
    pub(super) keyframe_overrides: HashMap<String, Option<ItemKeyframes>>,
    pub(super) join_merges: Vec<(String, Vec<String>)>,
    pub(super) ctx: Ctx<'a>,
    pub(super) ids: IdAlloc<'a>,
}

impl<'a> Draft<'a> {
    pub(super) fn load(
        tl: &Timeline,
        tracks: BTreeSet<String>,
        ctx: Ctx<'a>,
        ids: IdAlloc<'a>,
    ) -> Self {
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

    pub(super) fn position(&self, id: &str) -> Result<usize, SessionError> {
        self.entries
            .iter()
            .position(|e| e.item.id() == id)
            .ok_or_else(|| not_found(format!("item `{id}`")))
    }

    pub(super) fn item(&self, id: &str) -> Result<&AnyItem, SessionError> {
        Ok(&self.entries[self.position(id)?].item)
    }

    pub(super) fn item_mut(&mut self, id: &str) -> Result<&mut AnyItem, SessionError> {
        let index = self.position(id)?;
        Ok(&mut self.entries[index].item)
    }

    /// Retimes the entry at `index` (see [`AnyItem::retime`]) and moves its keyframes with it.
    pub(super) fn retime(
        &mut self,
        index: usize,
        advance: i64,
        frames: i64,
    ) -> Result<(), SessionError> {
        let entry = &mut self.entries[index];
        entry.item.retime(advance, frames, self.ctx)?;
        entry.shift += advance;
        Ok(())
    }

    pub(super) fn retime_id(
        &mut self,
        id: &str,
        advance: i64,
        frames: i64,
    ) -> Result<(), SessionError> {
        let index = self.position(id)?;
        self.retime(index, advance, frames)
    }

    /// Splits the entry at `index` at timeline `frame`, naming the right half `explicit_right_id`
    /// when supplied; the right half follows it and carries the keyframes of the item it was cut from.
    pub(super) fn split_at_with_id(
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
    pub(super) fn split_at(&mut self, index: usize, frame: i64) -> Result<(), SessionError> {
        self.split_at_with_id(index, frame, None).map(|_| ())
    }

    /// Splits every item on `track` that spans `frame`.
    pub(super) fn split_track_at(&mut self, track: &str, frame: i64) -> Result<(), SessionError> {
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
    pub(super) fn shift_track(&mut self, track: &str, at: i64, by: i64) {
        for entry in &mut self.entries {
            let start = entry.item.start();
            if entry.item.track() == track && start >= at {
                entry.item.set_start(start + by);
            }
        }
    }

    /// Opens `frames` of space at `at`: splits what spans it, then pushes the rest later.
    pub(super) fn open_gap(
        &mut self,
        track: &str,
        at: i64,
        frames: i64,
    ) -> Result<(), SessionError> {
        self.split_track_at(track, at)?;
        self.shift_track(track, at, frames);
        Ok(())
    }

    /// Empties `a..b` on `track`: removes covered items, trims overlapping ones,
    /// and splits an item that spans the whole range.
    pub(super) fn clear_range(&mut self, track: &str, a: i64, b: i64) -> Result<(), SessionError> {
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
    pub(super) fn close_range(&mut self, track: &str, a: i64, b: i64) -> Result<(), SessionError> {
        self.clear_range(track, a, b)?;
        self.shift_track(track, b, a - b);
        Ok(())
    }

    pub(super) fn push_fresh(&mut self, item: AnyItem) {
        self.entries.push(Entry {
            item,
            origin: Origin::Fresh,
            piece_of: None,
            shift: 0,
        });
    }

    /// Hand off the original link when scene cuts precede the shared part of a split edit.
    pub(super) fn relink_split_edits(
        &mut self,
        tl: &Timeline,
        left_cut_ids_by_group: HashMap<String, Vec<String>>,
        pieces_by_orig: &SplitPieces,
    ) -> Result<(), SessionError> {
        for (group, item_ids) in left_cut_ids_by_group {
            let [id] = item_ids.as_slice() else {
                // Scene cuts can precede the audio in a J/L edit. The original link belongs
                // to the first overlapping pieces. Shared cuts already got their own links.
                let start = item_ids
                    .iter()
                    .filter_map(|id| pieces_by_orig.get(id)?.first().map(|piece| piece.0))
                    .max()
                    .unwrap_or(0);
                for id in item_ids {
                    if let Some(pieces) = pieces_by_orig.get(&id)
                        && let Some((_, _, piece)) =
                            pieces.iter().find(|(a, b, _)| *a <= start && start < *b)
                        && piece != &id
                        && self.item(piece)?.link().is_none()
                    {
                        self.item_mut(&id)?.set_link(None);
                        self.item_mut(piece)?.set_link(Some(group.clone()));
                    }
                }
                continue;
            };
            // A solo cut inside the shared interval breaks the link. Outside that interval
            // the untouched sound or picture may extend past the cut clip on either side.
            let Some(pieces) = pieces_by_orig.get(id) else {
                continue;
            };
            let Some((_, _, from, to)) = item_meta(tl, id) else {
                continue;
            };
            let overlaps: Vec<_> = effective_linked_items(tl, id, &[], &[], false)
                .iter()
                .filter_map(|partner| item_meta(tl, partner))
                .map(|(_, _, a, b)| (a.max(from), b.min(to)))
                .collect();
            for (start, end, piece) in pieces {
                let keep = !overlaps.is_empty()
                    && overlaps
                        .iter()
                        .all(|(a, b)| a < b && a >= start && b <= end);
                self.item_mut(piece)?.set_link(keep.then(|| group.clone()));
            }
        }
        Ok(())
    }

    /// Moves the right halves of each cut link group out of the group, as [`SplitGroups`] says.
    /// The halves still carry the group of the item they were cut from.
    pub(super) fn relink_split_halves(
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
pub(super) fn timeline_groups(tl: &Timeline) -> HashSet<String> {
    let audio = tl.audio.iter().filter_map(|a| a.linked_group_id.clone());
    let layers = tl.layers.iter().filter_map(|l| l.linked_group_id.clone());
    audio.chain(layers).collect()
}

pub(super) fn effective_locked_tracks(tl: &Timeline, explicit: &[String]) -> Vec<String> {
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

pub(super) fn effective_sync_locked_tracks(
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

pub(super) fn item_meta<'a>(
    tl: &'a Timeline,
    id: &str,
) -> Option<(Option<&'a str>, &'a str, i64, i64)> {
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

pub(super) fn effective_linked_items(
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

pub(super) fn effective_roll_pairs(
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

pub(super) fn effective_origin_ids(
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
pub(super) fn free_name(base: &str, taken: &mut HashSet<String>) -> String {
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

pub(super) fn require_track(tl: &Timeline, track: &str) -> Result<(), SessionError> {
    if tl.tracks.iter().any(|t| t.id == track) {
        Ok(())
    } else {
        Err(not_found(format!("track `{track}`")))
    }
}

pub(super) fn require_track_or_pending(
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

pub(super) fn item_track(tl: &Timeline, id: &str) -> Result<String, SessionError> {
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
pub(super) fn member_ids(anchor: &str, linked: &[String]) -> Vec<String> {
    let mut ids = vec![anchor.to_owned()];
    for id in linked {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    ids
}

/// The track of each member, refusing locked tracks and, when `distinct`, shared ones.
pub(super) fn member_tracks(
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
