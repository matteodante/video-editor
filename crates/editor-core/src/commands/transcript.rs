//! Text-based editing: delete spans of source media time (words, sentences, pauses) from a clip. The spans
//! become timeline frames once, through the clip, and those frames are cut out of the clip's track, the tracks
//! of the items that play the same media in sync with it and the named ripple tracks alike, closing each gap.

use std::collections::{HashMap, HashSet};

use super::nle_trim::repair_cut_transitions;
use super::timeline::recompute_timeline_derived;
use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError, execute, timeline_mut};
use crate::project::{Content, Project, Timeline};
use crate::transcript::{SourceRange, SourceWindow, media_window};

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let Command::DeleteSourceRanges {
        composition_id,
        item_id,
        ranges,
        ripple_track_ids,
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

    let tl = timeline_mut(project, comp)?;
    let (media_id, primary) = media_window(tl, item_id, fps).ok_or_else(|| {
        SessionError::Invalid {
            reason: format!(
                "item `{item_id}` is not a video or audio clip playing its media forward at a constant speed"
            ),
        }
    })?;
    let frames = record_spans(&primary, ranges);
    if frames.is_empty() {
        return Err(SessionError::Invalid {
            reason: format!("no range falls inside the source span item `{item_id}` plays"),
        });
    }
    let group = synced_items(tl, item_id, media_id.to_owned(), &primary, fps);
    let tracks = span_tracks(tl, &group, ripple_track_ids)?;
    let transitions_before = tl.transitions.clone();
    let ids_before = item_ids(tl);
    let mut lineage = HashMap::new();
    let breakages = cut(
        project,
        composition_id,
        &frames,
        &tracks,
        &mut lineage,
        delta,
    )
    .and_then(|()| {
        keep_fades_on_outer_pieces(timeline_mut(project, comp)?, &lineage);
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
    delta.transition_breakages = breakages;
    delta.affected_item_ids.sort();
    delta.affected_item_ids.dedup();
    delta.affected_frame_ranges = vec![(frames[0].0, tl.last_end.max(frames[0].0))];
    Ok(undo)
}

/// The tracks every removed span closes on: those of `group`'s items (a clip's sound trimmed shorter than the
/// clip still keeps sync with it) and the named ones, each once.
fn span_tracks(
    tl: &Timeline,
    group: &[String],
    named: &[String],
) -> Result<Vec<String>, SessionError> {
    let mut out: Vec<String> = Vec::new();
    for track in group.iter().filter_map(|id| track_of(tl, id)) {
        if !out.iter().any(|t| t == track) {
            out.push(track.to_owned());
        }
    }
    for track in named {
        if !tl.tracks.iter().any(|t| t.id == *track) {
            return Err(SessionError::Invalid {
                reason: format!("unknown ripple track `{track}`"),
            });
        }
        if !out.contains(track) {
            out.push(track.clone());
        }
    }
    Ok(out)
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

/// Removes the timeline frames `frames` (merged, in timeline order) from every one of `tracks`, last span first:
/// a ripple only moves what lies after it, so the earlier spans keep their frames. Every track loses exactly
/// the same frames, so what played in sync before the cut still does after it.
fn cut(
    project: &mut Project,
    composition_id: &Option<String>,
    frames: &[(i64, i64)],
    tracks: &[String],
    lineage: &mut HashMap<String, String>,
    delta: &mut SessionDelta,
) -> Result<(), SessionError> {
    for &span in frames.iter().rev() {
        for track in tracks {
            close_span(project, composition_id, track, span, lineage, delta)?;
        }
    }
    Ok(())
}

/// Cuts the frames `r0..r1` out of `track`: what lies inside goes, a clip across an edge is split there, a
/// mask, controller or adjustment layer across the span is shortened by the frames it shares with it, and
/// everything after `r1` moves left by the span's length.
fn close_span(
    project: &mut Project,
    composition_id: &Option<String>,
    track: &str,
    (r0, r1): (i64, i64),
    lineage: &mut HashMap<String, String>,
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
    let mut shrunk: Vec<String> = Vec::new();
    for m in tl
        .masks
        .iter_mut()
        .filter(|m| across(&m.track_id, m.from, m.duration_in_frames))
    {
        shrink(&mut m.from, &mut m.duration_in_frames);
        if m.duration_in_frames > 0 {
            shrunk.push(m.id.clone())
        } else {
            emptied.push(m.id.clone())
        }
    }
    for c in tl
        .controllers
        .iter_mut()
        .filter(|c| across(&c.track_id, c.from, c.duration_in_frames))
    {
        shrink(&mut c.from, &mut c.duration_in_frames);
        if c.duration_in_frames > 0 {
            shrunk.push(c.id.clone())
        } else {
            emptied.push(c.id.clone())
        }
    }
    for a in tl
        .adjustments
        .iter_mut()
        .filter(|a| across(&a.track_id, a.from, a.duration_in_frames))
    {
        shrink(&mut a.from, &mut a.duration_in_frames);
        if a.duration_in_frames > 0 {
            shrunk.push(a.id.clone())
        } else {
            emptied.push(a.id.clone())
        }
    }
    delta.affected_item_ids.extend(shrunk);
    for id in emptied {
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
    let mut spans: Vec<(i64, i64)> = ranges
        .iter()
        .filter(|r| r.start.is_finite() && r.end.is_finite() && r.end > r.start)
        .filter_map(|r| primary.record_frames(*r))
        .collect();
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

/// The item itself, every item sharing its `linkedGroupId`, and every video or audio clip that plays the
/// same media at the same speed and sync offset over an overlapping span (a clip and its own sound).
fn synced_items(
    tl: &Timeline,
    item_id: &str,
    media_id: String,
    primary: &SourceWindow,
    fps: f64,
) -> Vec<String> {
    let group_of = |id: &str| {
        tl.audio
            .iter()
            .find(|a| a.id == id)
            .and_then(|a| a.linked_group.clone())
    };
    let link = group_of(item_id);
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
        let linked = link.is_some() && group_of(id) == link;
        let synced = media_window(tl, id, fps).is_some_and(|(m, w)| {
            m == media_id
                && overlaps(&w)
                && (w.speed - primary.speed).abs() < 1e-9
                && (w.sync_offset() - primary.sync_offset()).abs() < 0.5 / fps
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
    use crate::commands::{Command, normalize_command_json};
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
            ripple_track_ids: Vec::new(),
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
            ripple_track_ids: Vec::new(),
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
            ripple_track_ids: vec!["t1".into(), "v0".into(), "t3".into(), "t4".into()],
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
            ripple_track_ids: Vec::new(),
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
                ripple_track_ids: Vec::new(),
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
                    ripple_track_ids: vec!["t1".into()],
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
}
