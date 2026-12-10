//! Text-based editing: delete spans of source media time (words, sentences, pauses) from a clip and the
//! items that play the same media in sync with it, closing each gap with a ripple.

use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError, execute, timeline_mut};
use crate::project::{Project, Timeline};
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
    if let Err(e) = cut(project, composition_id, &frames, group, delta) {
        // A failed step must not leave half a cut behind: the session records nothing for an error.
        let _ = super::apply_inverse(project, &undo, "deleteSourceRanges");
        return Err(e);
    }

    let tl = project_timeline(project, comp);
    delta.changes = vec![ChangeKind::Items];
    delta.affected_item_ids.sort();
    delta.affected_item_ids.dedup();
    delta.affected_frame_ranges = vec![(frames[0].0, tl.last_end.max(frames[0].0))];
    Ok(undo)
}

/// Removes `frames` from every item of `group`, last span first: a ripple only moves what lies after it,
/// so the earlier spans keep their frames. Each removal splits the piece at the span's edges and ripple
/// deletes the middle, so the item's own track closes the gap.
fn cut(
    project: &mut Project,
    composition_id: &Option<String>,
    frames: &[(i64, i64)],
    mut group: Vec<String>,
    delta: &mut SessionDelta,
) -> Result<(), SessionError> {
    let comp = composition_id.as_deref();
    for &(r0, r1) in frames.iter().rev() {
        let tl = project_timeline(project, comp);
        let pieces: Vec<(String, i64, i64)> = group
            .iter()
            .filter_map(|id| span_of(tl, id).map(|(f, e)| (id.clone(), f, e)))
            .filter(|&(_, f, e)| f < r1 && e > r0)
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
                group.push(right);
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
                Command::RippleDelete {
                    composition_id: composition_id.clone(),
                    item_id: target.clone(),
                },
            )?;
            group.retain(|id| *id != target);
        }
    }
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
        };
        assert!(s.apply(card, None).is_err());
        assert_eq!(s.to_json().unwrap(), before);
        assert_eq!(s.undo_depth(None), 0);
    }
}
