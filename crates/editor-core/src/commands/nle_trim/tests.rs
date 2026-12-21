use std::collections::{BTreeMap, BTreeSet};

use super::types::*;
use super::*;
use crate::commands::{
    ChangeKind, Command, SessionError, TransitionBreakage, TransitionBreakageReason,
};
use crate::lottie::{LoopMode, LottieTiming};
use crate::project::types::AudioItem;
use crate::project::{Content, Layer, Timeline};
use crate::session::Session;
use crate::time::{Fraction, to_rate};
use crate::timeline::position::clip_source_position;
use crate::timeline::speed::Ease;
use crate::timeline::video::{VideoClip, source_frame};

const FPS: f64 = 30.0;

fn doc(items: &[String], attachments: &str) -> String {
    doc_at(items, attachments, FPS)
}

/// A project at `fps` with tracks `v1`..`v3`, `a1` and `a2`.
fn doc_at(items: &[String], attachments: &str, fps: f64) -> String {
    let tracks = ["v1", "v2", "v3", "a1", "a2"]
        .iter()
        .enumerate()
        .map(|(i, id)| {
            format!(
                r#"{{"id": "{id}", "kind": "video", "visible": true, "solo": false, "order": {i}, "items": []}}"#
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let attachments = if attachments.is_empty() {
        r#""transitions": [], "keyframes": []"#
    } else {
        attachments
    };
    format!(
        r##"{{"schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": {{"width": 1280, "height": 720, "fps": {fps}, "backgroundColor": "#101010"}},
            "timeline": {{"tracks": [{tracks}], "items": [{items}], {attachments}, "compositions": []}}}}"##,
        items = items.join(", ")
    )
}

fn image(id: &str, track: &str, from: i64, frames: i64) -> String {
    format!(
        r#"{{"id": "{id}", "trackId": "{track}", "from": {from}, "durationInFrames": {frames},
            "type": "image", "mediaId": "mi", "sourceWidth": 1280, "sourceHeight": 720}}"#
    )
}

fn video(
    id: &str,
    track: &str,
    from: i64,
    frames: i64,
    source_start: i64,
    fps: f64,
    length: i64,
) -> String {
    format!(
        r#"{{"id": "{id}", "trackId": "{track}", "from": {from}, "durationInFrames": {frames},
            "type": "video", "mediaId": "mv", "sourceWidth": 1280, "sourceHeight": 720,
            "sourceStart": {source_start}, "sourceFps": {fps}, "sourceDuration": {length}}}"#
    )
}

fn audio(id: &str, track: &str, from: i64, frames: i64, source_start: i64, fps: f64) -> String {
    format!(
        r#"{{"id": "{id}", "trackId": "{track}", "from": {from}, "durationInFrames": {frames},
            "type": "audio", "mediaId": "mv", "sourceStart": {source_start}, "sourceFps": {fps}}}"#
    )
}

fn session(items: &[String]) -> Session {
    Session::from_json(&doc(items, ""), 1).expect("test project parses")
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| (*v).to_owned()).collect()
}

/// Applies `cmd`, then proves the edit survives a save, undoes to the exact
/// previous document and redoes to the exact edited one.
fn run(s: &mut Session, cmd: Command) -> SessionDelta {
    let scope = cmd.composition_id().map(str::to_owned);
    let scope = scope.as_deref();
    let before = s.to_json().expect("serialize before");
    let delta = s.apply(cmd, None).expect("command applies");
    let after = s.to_json().expect("serialize after");
    let mut reread = Project::parse(&after).expect("edited document parses");
    // Saved compositions already reread with a reader warning before any edit, so
    // compare the warnings with those of the document before the command.
    let warnings_before = Project::parse(&before).expect("parse before").warnings;
    assert_eq!(
        reread.warnings, warnings_before,
        "the edit adds no reader warnings"
    );
    reread.warnings.clone_from(&s.project().warnings);
    assert_eq!(
        &reread,
        s.project(),
        "the edited project must read back unchanged"
    );
    let undo = s.undo(scope).expect("undo");
    assert_eq!(
        s.to_json().expect("serialize undo"),
        before,
        "undo restores the document"
    );
    assert_eq!(undo.affected_item_ids, delta.affected_item_ids);
    s.redo(scope).expect("redo");
    assert_eq!(
        s.to_json().expect("serialize redo"),
        after,
        "redo replays the edit"
    );
    delta
}

/// Applies `cmd`, expects a rejection, and proves nothing changed.
fn refuse(s: &mut Session, cmd: Command) -> SessionError {
    let scope = cmd.composition_id().map(str::to_owned);
    let before = s.to_json().expect("serialize before");
    let depth = s.undo_depth(scope.as_deref());
    let err = s.apply(cmd, None).expect_err("command must be rejected");
    assert_eq!(
        s.to_json().expect("serialize after"),
        before,
        "a rejected command changes nothing"
    );
    assert_eq!(
        s.undo_depth(scope.as_deref()),
        depth,
        "a rejected command adds no undo step"
    );
    err
}

fn spans(s: &Session, track: &str) -> Vec<(String, i64, i64)> {
    spans_of(&s.project().timeline, track)
}

fn spans_of(tl: &Timeline, track: &str) -> Vec<(String, i64, i64)> {
    let mut out: Vec<(String, i64, i64)> = Vec::new();
    let mut add = |id: &str, item_track: &str, from: i64, frames: i64| {
        if item_track == track {
            out.push((id.to_owned(), from, from + frames));
        }
    };
    for i in &tl.layers {
        add(&i.id, &i.track_id, i.from, i.duration_in_frames);
    }
    for i in &tl.masks {
        add(&i.id, &i.track_id, i.from, i.duration_in_frames);
    }
    for i in &tl.controllers {
        add(&i.id, &i.track_id, i.from, i.duration_in_frames);
    }
    for i in &tl.adjustments {
        add(&i.id, &i.track_id, i.from, i.duration_in_frames);
    }
    for i in &tl.audio {
        add(&i.id, &i.track_id, i.from, i.duration_in_frames);
    }
    out.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
    out
}

fn at(id: &str, from: i64, end: i64) -> (String, i64, i64) {
    (id.to_owned(), from, end)
}

fn layer<'a>(s: &'a Session, id: &str) -> &'a Layer {
    s.project()
        .timeline
        .layers
        .iter()
        .find(|l| l.id == id)
        .unwrap_or_else(|| panic!("no layer `{id}`"))
}

fn clip<'a>(s: &'a Session, id: &str) -> &'a VideoClip {
    match &layer(s, id).content {
        Content::Video { clip, .. } => clip,
        other => panic!("`{id}` is not a video: {other:?}"),
    }
}

fn embedded_muted(s: &Session, id: &str) -> bool {
    let layer = s.project().timeline.layers.iter().find(|l| l.id == id);
    match layer.map(|l| &l.content) {
        Some(Content::Video { embedded_audio, .. }) => embedded_audio.muted,
        other => panic!("`{id}` is not a video: {other:?}"),
    }
}

/// The source frame shown at each timeline frame of video `id`.
fn shown(s: &Session, id: &str) -> Vec<(i64, i64)> {
    let c = clip(s, id);
    (c.from..c.from + c.duration_in_frames as i64)
        .map(|f| (f, source_frame(c, f, FPS)))
        .collect()
}

fn source_at(s: &Session, id: &str, frame: i64) -> i64 {
    source_frame(clip(s, id), frame, FPS)
}

fn audio_item<'a>(s: &'a Session, id: &str) -> &'a AudioItem {
    s.project()
        .timeline
        .audio
        .iter()
        .find(|a| a.id == id)
        .unwrap_or_else(|| panic!("no audio item `{id}`"))
}

pub(super) fn image_source(source_in: Option<i64>, source_out: Option<i64>) -> EditSource {
    EditSource {
        media_id: "mi".into(),
        kind: EditSourceKind::Image,
        source_in,
        source_out,
        source_fps: None,
        source_duration: None,
        source_size: Some((1280.0, 720.0)),
        has_audio: false,
    }
}

fn video_source(source_in: i64, source_out: i64, fps: f64) -> EditSource {
    EditSource {
        media_id: "mv".into(),
        kind: EditSourceKind::Video,
        source_in: Some(source_in),
        source_out: Some(source_out),
        source_fps: Some(fps),
        source_duration: Some(1000.0),
        source_size: Some((1280.0, 720.0)),
        has_audio: true,
    }
}

#[derive(Default)]
pub(super) struct Edit {
    record_in: Option<i64>,
    record_out: Option<i64>,
    fit: Option<FitMode>,
    video: Option<(&'static str, &'static str)>,
    audio: Option<(&'static str, &'static str)>,
    sync: Vec<&'static str>,
    locked: Vec<&'static str>,
    split_ids: Vec<(&'static str, &'static str)>,
    linked_group: Option<&'static str>,
    split_groups: Option<Vec<(&'static str, &'static str)>>,
}

impl Edit {
    pub(super) fn at(record_in: i64) -> Self {
        Self {
            record_in: Some(record_in),
            ..Self::default()
        }
    }

    pub(super) fn on_video(mut self, track: &'static str, id: &'static str) -> Self {
        self.video = Some((track, id));
        self
    }

    fn split_ids(&self) -> BTreeMap<String, String> {
        pairs_map(&self.split_ids)
    }

    fn args(self, source: EditSource) -> Box<EditArgs> {
        Box::new(EditArgs {
            composition_id: None,
            source,
            record_in: self.record_in,
            record_out: self.record_out,
            fit: self.fit,
            video_track_id: self.video.map(|v| v.0.to_owned()),
            audio_track_id: self.audio.map(|a| a.0.to_owned()),
            video_item_id: self.video.map(|v| v.1.to_owned()),
            audio_item_id: self.audio.map(|a| a.1.to_owned()),
            new_tracks: Vec::new(),
            sync_locked_track_ids: strings(&self.sync),
            locked_track_ids: strings(&self.locked),
            split_ids: self.split_ids(),
            linked_group_id: self.linked_group.map(str::to_owned),
            split_group_ids: self.split_groups.map(|pairs| pairs_map(&pairs)),
        })
    }

    pub(super) fn insert(self, source: EditSource) -> Command {
        Command::InsertEdit(self.args(source))
    }

    fn overwrite(self, source: EditSource) -> Command {
        Command::OverwriteEdit(self.args(source))
    }
}

fn pairs_map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn with_split_groups(mut ripple: Command, groups: SplitGroups) -> Command {
    if let Command::RippleTrim {
        split_group_ids, ..
    } = &mut ripple
    {
        *split_group_ids = groups;
    }
    ripple
}

fn ripple(item: &str, edge: TrimEdge, delta: i64, linked: &[&str], sync: &[&str]) -> Command {
    Command::RippleTrim {
        composition_id: None,
        item_id: item.into(),
        edge,
        delta,
        linked_item_ids: strings(linked),
        linked_selection: true,
        sync_locked_track_ids: strings(sync),
        locked_track_ids: Vec::new(),
        split_ids: BTreeMap::new(),
        split_group_ids: None,
        media_durations: BTreeMap::new(),
    }
}

pub(super) fn roll(left: &str, right: &str, delta: i64, linked: &[(&str, &str)]) -> Command {
    Command::RollTrim {
        composition_id: None,
        left_item_id: left.into(),
        right_item_id: right.into(),
        delta,
        linked_selection: true,
        linked_edits: linked
            .iter()
            .map(|(l, r)| RollPair {
                left_item_id: (*l).to_owned(),
                right_item_id: (*r).to_owned(),
            })
            .collect(),
        locked_track_ids: Vec::new(),
        media_durations: BTreeMap::new(),
    }
}

fn slip(item: &str, delta: i64, linked: &[&str]) -> Command {
    Command::SlipTrim {
        composition_id: None,
        item_id: item.into(),
        delta,
        linked_item_ids: strings(linked),
        linked_selection: true,
        locked_track_ids: Vec::new(),
        media_durations: BTreeMap::new(),
    }
}

fn slide(item: &str, delta: i64, linked: &[&str]) -> Command {
    Command::SlideTrim {
        composition_id: None,
        item_id: item.into(),
        delta,
        linked_item_ids: strings(linked),
        linked_selection: true,
        locked_track_ids: Vec::new(),
        media_durations: BTreeMap::new(),
        origin_ids: BTreeMap::new(),
    }
}

// ---------------------------------------------------------------------------
// Edit points
// ---------------------------------------------------------------------------

fn same_rate(length: Option<i64>) -> EditMedia {
    EditMedia {
        ratio: frac(1),
        length,
        timed: true,
    }
}

fn film_in_30(length: Option<i64>) -> EditMedia {
    EditMedia {
        ratio: Fraction::new(24, 30),
        length,
        timed: true,
    }
}

fn points(si: Option<i64>, so: Option<i64>, ri: Option<i64>, ro: Option<i64>) -> EditPoints {
    EditPoints {
        source_in: si,
        source_out: so,
        record_in: ri,
        record_out: ro,
    }
}

#[test]
fn every_combination_of_consistent_marks_resolves_to_the_same_edit() {
    // Source 10..40 and record 100..130 describe one 30-frame edit at the same rate.
    let marks = [Some(10), Some(40), Some(100), Some(130)];
    for mask in 0u8..16 {
        let pick = |bit: u8| marks[usize::from(bit)].filter(|_| mask & (1 << bit) != 0);
        let p = points(pick(0), pick(1), pick(2), pick(3));
        let given = mask.count_ones();
        let result = resolve_edit_points(&p, None, &same_rate(Some(1000)));
        if given < 3 {
            assert!(
                matches!(result, Err(SessionError::Invalid { .. })),
                "{given} marks ({p:?}) must be refused, got {result:?}"
            );
        } else {
            assert_eq!(
                result.expect("three or four consistent marks resolve"),
                ResolvedEdit {
                    source_start: frac(10),
                    record_in: 100,
                    frames: 30,
                    speed: 1.0
                },
                "marks {p:?}"
            );
        }
    }
}

#[test]
fn source_ranges_at_another_rate_round_to_whole_timeline_frames() {
    // 10 film frames last 12.5 frames at 30 fps; halves round up.
    let three = resolve_edit_points(
        &points(Some(0), Some(10), Some(0), None),
        None,
        &film_in_30(None),
    )
    .expect("three-point");
    assert_eq!((three.record_in, three.frames), (0, 13));
    let backtimed = resolve_edit_points(
        &points(Some(0), Some(10), None, Some(50)),
        None,
        &film_in_30(None),
    )
    .expect("backtimed from record_out");
    assert_eq!((backtimed.record_in, backtimed.frames), (37, 13));
    let from_out = resolve_edit_points(
        &points(None, Some(20), Some(0), Some(13)),
        None,
        &film_in_30(None),
    )
    .expect("backtimed from source_out");
    // 13 timeline frames consume 10.4 film frames, so the clip starts at 20 - 10.4.
    assert_eq!(from_out.source_start, Fraction::new(48, 5));
    assert!(matches!(
        resolve_edit_points(
            &points(None, Some(10), Some(0), Some(13)),
            None,
            &film_in_30(None)
        ),
        Err(SessionError::Invalid { .. })
    ));
}

#[test]
fn four_point_edits_with_unequal_ranges_follow_the_fit_mode() {
    let p = points(Some(0), Some(10), Some(0), Some(20));
    assert!(matches!(
        resolve_edit_points(&p, None, &film_in_30(Some(1000))),
        Err(SessionError::Invalid { .. })
    ));
    let trim = resolve_edit_points(&p, Some(FitMode::Trim), &film_in_30(Some(1000))).expect("trim");
    assert_eq!(
        trim,
        ResolvedEdit {
            source_start: frac(0),
            record_in: 0,
            frames: 20,
            speed: 1.0
        }
    );
    let fill = resolve_edit_points(&p, Some(FitMode::FitToFill), &film_in_30(Some(1000)))
        .expect("fit to fill");
    // 10 film frames over 20 frames at 30 fps: 10 / (20 * 24/30) = 0.625.
    assert_eq!((fill.frames, fill.speed), (20, 0.625));
    let too_fast = points(Some(0), Some(1000), Some(0), Some(10));
    assert!(matches!(
        resolve_edit_points(&too_fast, Some(FitMode::FitToFill), &same_rate(Some(1000))),
        Err(SessionError::Invalid { .. })
    ));
    let still = EditMedia {
        ratio: frac(1),
        length: None,
        timed: false,
    };
    let held = resolve_edit_points(&points(Some(0), Some(30), Some(5), Some(55)), None, &still)
        .expect("a still fills the record range");
    assert_eq!((held.record_in, held.frames), (5, 50));
}

#[test]
fn edits_that_leave_the_media_or_the_timeline_are_refused() {
    let past_end = points(Some(990), None, Some(0), Some(20));
    assert!(matches!(
        resolve_edit_points(&past_end, None, &same_rate(Some(1000))),
        Err(SessionError::Invalid { .. })
    ));
    let before_zero = points(Some(0), Some(30), None, Some(10));
    assert!(matches!(
        resolve_edit_points(&before_zero, None, &same_rate(None)),
        Err(SessionError::Invalid { .. })
    ));
    let reversed = points(Some(30), Some(10), Some(0), None);
    assert!(matches!(
        resolve_edit_points(&reversed, None, &same_rate(None)),
        Err(SessionError::Invalid { .. })
    ));
}

// ---------------------------------------------------------------------------
// Insert and overwrite
// ---------------------------------------------------------------------------

#[test]
fn insert_splits_the_straddler_and_pushes_later_items_on_the_target() {
    let mut s = session(&[
        image("a", "v1", 0, 100),
        image("b", "v1", 100, 100),
        image("c", "v2", 0, 300),
    ]);
    // Tracks default to sync-locked; turn off sync-lock on v2 so only target v1 ripples.
    run(
        &mut s,
        Command::UpdateTrack {
            composition_id: None,
            id: "v2".into(),
            order: None,
            visible: None,
            solo: None,
            muted: None,
            volume: None,
            locked: None,
            sync_locked: Some(false),
        },
    );
    let delta = run(
        &mut s,
        Edit::at(50)
            .on_video("v1", "new")
            .insert(image_source(Some(0), Some(30))),
    );
    assert_eq!(
        spans(&s, "v1"),
        vec![
            at("a", 0, 50),
            at("new", 50, 80),
            at("a-r", 80, 130),
            at("b", 130, 230)
        ]
    );
    assert_eq!(
        spans(&s, "v2"),
        vec![at("c", 0, 300)],
        "untargeted track stays"
    );
    let mut ids = delta.affected_item_ids.clone();
    ids.sort();
    assert_eq!(ids, strings(&["a", "a-r", "b", "new"]));
    assert_eq!(delta.affected_frame_ranges, vec![(0, 230)]);
    assert_eq!(delta.changes, vec![ChangeKind::Items]);
}

#[test]
fn insert_moves_sync_locked_tracks_and_leaves_locked_and_other_tracks() {
    let mut s = session(&[
        image("a", "v1", 0, 100),
        image("s", "v2", 40, 100),
        image("l", "v3", 40, 100),
        image("o", "a1", 40, 100),
    ]);
    let cmd = Edit {
        sync: vec!["v2", "v3"],
        locked: vec!["v3"],
        ..Edit::at(60).on_video("v1", "new")
    }
    .insert(image_source(Some(0), Some(20)));
    run(&mut s, cmd);
    assert_eq!(
        spans(&s, "v1"),
        vec![at("a", 0, 60), at("new", 60, 80), at("a-r", 80, 120)]
    );
    assert_eq!(spans(&s, "v2"), vec![at("s", 40, 60), at("s-r", 80, 160)]);
    assert_eq!(
        spans(&s, "v3"),
        vec![at("l", 40, 140)],
        "locked track stays"
    );
    assert_eq!(
        spans(&s, "a1"),
        vec![at("o", 40, 140)],
        "track without sync lock stays"
    );
}

#[test]
fn insert_of_a_video_with_audio_creates_a_linked_pair_and_mutes_the_embedded_audio() {
    let mut s = session(&[]);
    let cmd = Edit {
        audio: Some(("a1", "na")),
        ..Edit::at(10).on_video("v1", "nv")
    }
    .insert(video_source(100, 160, 30.0));
    run(&mut s, cmd);
    assert_eq!(spans(&s, "v1"), vec![at("nv", 10, 70)]);
    assert_eq!(spans(&s, "a1"), vec![at("na", 10, 70)]);
    let frames: Vec<i64> = shown(&s, "nv").into_iter().map(|(_, src)| src).collect();
    assert_eq!(frames, (100..160).collect::<Vec<_>>());
    assert!(embedded_muted(&s, "nv"), "the audio item carries the sound");
    let a = audio_item(&s, "na");
    assert_eq!(
        (a.source_start_exact, a.source_fps, a.speed),
        (100.0, Some(30.0), 1.0)
    );

    let mut alone = session(&[]);
    run(
        &mut alone,
        Edit::at(0)
            .on_video("v1", "nv")
            .insert(video_source(100, 160, 30.0)),
    );
    assert!(
        !embedded_muted(&alone, "nv"),
        "a video alone keeps its sound"
    );
}

#[test]
fn insert_at_another_source_rate_shows_every_marked_source_frame() {
    let mut s = session(&[]);
    run(
        &mut s,
        Edit::at(0)
            .on_video("v1", "nv")
            .insert(video_source(100, 110, 24.0)),
    );
    let frames: Vec<i64> = shown(&s, "nv").into_iter().map(|(_, src)| src).collect();
    assert_eq!(frames.len(), 13);
    let distinct: BTreeSet<i64> = frames.iter().copied().collect();
    assert_eq!(distinct, (100..110).collect::<BTreeSet<_>>());
    assert_eq!(clip(&s, "nv").timing.source_end, Some(110.0));
}

#[test]
fn insert_names_split_halves_from_the_map_or_a_free_fallback() {
    let mut s = session(&[
        image("a", "v1", 0, 100),
        image("a-r", "v2", 0, 10),
        image("b", "v3", 0, 100),
    ]);
    let cmd = Edit {
        sync: vec!["v3"],
        split_ids: vec![("b", "b-right")],
        ..Edit::at(50).on_video("v1", "new")
    }
    .insert(image_source(Some(0), Some(10)));
    run(&mut s, cmd);
    assert_eq!(
        spans(&s, "v1"),
        vec![at("a", 0, 50), at("new", 50, 60), at("a-r2", 60, 110)]
    );
    assert_eq!(
        spans(&s, "v3"),
        vec![at("b", 0, 50), at("b-right", 60, 110)]
    );

    let taken = Edit {
        split_ids: vec![("a", "b")],
        ..Edit::at(20).on_video("v1", "new2")
    }
    .insert(image_source(Some(0), Some(10)));
    assert!(matches!(
        refuse(&mut s, taken),
        SessionError::Invalid { .. }
    ));
}

/// A root timeline whose items are `items`, with tracks `v1`-`v3`, `a1`, `a2` and a
/// 30 fps composition `inner` for composition clips to show.
fn doc_with_inner(items: &[String]) -> String {
    doc(items, "").replace(
        r#""compositions": []"#,
        r#""compositions": [{"id": "inner", "fps": 30, "width": 320, "height": 180,
            "durationInFrames": 600,
            "tracks": [{"id": "it", "kind": "video", "visible": true, "order": 0, "items": []}],
            "items": [{"id": "leaf", "trackId": "it", "from": 0, "durationInFrames": 600,
                "type": "image", "mediaId": "mi", "sourceWidth": 320, "sourceHeight": 180}],
            "transitions": [], "keyframes": []}]"#,
    )
}

/// A clip of composition `inner` on `track`, linked to `group`.
fn composition_clip(id: &str, track: &str, from: i64, frames: i64, group: &str) -> String {
    format!(
        r#"{{"id": "{id}", "trackId": "{track}", "from": {from}, "durationInFrames": {frames},
            "type": "composition", "compositionId": "inner", "compositionWidth": 320,
            "compositionHeight": 180, "linkedGroupId": "{group}"}}"#
    )
}

/// The sound of composition `inner` on `track`, linked to `group`.
fn composition_sound(id: &str, track: &str, from: i64, frames: i64, group: &str) -> String {
    format!(
        r#"{{"id": "{id}", "trackId": "{track}", "from": {from}, "durationInFrames": {frames},
            "type": "audio", "compositionId": "inner", "linkedGroupId": "{group}"}}"#
    )
}

/// The link group the engine stores on item `id` (audio items and layers).
fn link_of(s: &Session, id: &str) -> Option<String> {
    let tl = &s.project().timeline;
    if let Some(a) = tl.audio.iter().find(|a| a.id == id) {
        return a.linked_group_id.clone();
    }
    if let Some(l) = tl.layers.iter().find(|l| l.id == id) {
        return l.linked_group_id.clone();
    }
    panic!("`{id}` has no engine link");
}

fn group(name: &str) -> Option<String> {
    Some(name.to_owned())
}

/// A clip `cc` of `inner` on `v1` with its sound `cs` on `a1` (group `g`), a video `vv` on
/// `v3` with its audio `va` on `a2` (group `h`; the engine reads only the audio's link),
/// and an audio item that already holds the group `g-r`.
fn linked_cut_session() -> Session {
    let items = [
        composition_clip("cc", "v1", 0, 100, "g"),
        composition_sound("cs", "a1", 0, 100, "g"),
        video("vv", "v3", 0, 100, 0, 30.0, 1000),
        audio("va", "a2", 0, 100, 0, 30.0)
            .replace(r#""sourceFps""#, r#""linkedGroupId": "h", "sourceFps""#),
        composition_sound("other", "a1", 200, 10, "g-r"),
    ];
    Session::from_json(&doc_with_inner(&items), 1).expect("test project parses")
}

fn cut_everything_at_50(split_groups: Option<Vec<(&'static str, &'static str)>>) -> Command {
    Edit {
        sync: vec!["v1", "v3", "a1", "a2"],
        split_groups,
        ..Edit::at(50).on_video("v2", "still")
    }
    .insert(image_source(Some(0), Some(10)))
}

#[test]
fn cut_halves_of_a_link_group_without_a_map_share_a_free_group_and_a_lone_half_is_unlinked() {
    let mut s = linked_cut_session();
    run(&mut s, cut_everything_at_50(None));
    // `g-r` is taken, so the composition clip's and its sound's right halves share `g-r2`.
    assert_eq!(link_of(&s, "cc-r"), group("g-r2"));
    assert_eq!(link_of(&s, "cs-r"), group("g-r2"));
    // The engine sees one half of `h` (the video's link is display data), so it unlinks it.
    assert_eq!(link_of(&s, "va-r"), None);
    // Left halves keep their groups.
    assert_eq!(link_of(&s, "cc"), group("g"));
    assert_eq!(link_of(&s, "cs"), group("g"));
    assert_eq!(link_of(&s, "va"), group("h"));
}

#[test]
fn cut_halves_follow_the_split_group_map_and_a_group_it_omits_is_unlinked() {
    let mut s = linked_cut_session();
    run(&mut s, cut_everything_at_50(Some(vec![("h", "h2")])));
    assert_eq!(link_of(&s, "va-r"), group("h2"));
    assert_eq!(link_of(&s, "cc-r"), None);
    assert_eq!(link_of(&s, "cs-r"), None);
    assert_eq!(link_of(&s, "va"), group("h"));
}

#[test]
fn a_split_group_map_that_reuses_a_group_is_refused() {
    let mut s = linked_cut_session();
    for map in [
        vec![("g", "g")],
        vec![("g", "g-r")],
        vec![("g", "k"), ("h", "k")],
        vec![("g", "")],
    ] {
        assert!(matches!(
            refuse(&mut s, cut_everything_at_50(Some(map))),
            SessionError::Invalid { .. }
        ));
    }
    let ripple_reuse = with_split_groups(
        ripple("vv", TrimEdge::End, 10, &[], &["v1", "a1"]),
        Some(pairs_map(&[("g", "h")])),
    );
    assert!(matches!(
        refuse(&mut s, ripple_reuse),
        SessionError::Invalid { .. }
    ));
}

#[test]
fn a_sync_locked_ripple_relinks_cut_halves_like_an_insert() {
    let items = [
        composition_clip("cc", "v1", 0, 100, "g"),
        composition_sound("cs", "a1", 0, 100, "g"),
        video("vv", "v3", 0, 50, 0, 30.0, 1000),
    ];
    let session = || Session::from_json(&doc_with_inner(&items), 1).expect("test project parses");
    // Growing `vv` by 10 opens 50..60 on the sync-locked tracks, cutting `cc` and `cs` at 50.
    let grow = |groups: SplitGroups| {
        with_split_groups(ripple("vv", TrimEdge::End, 10, &[], &["v1", "a1"]), groups)
    };
    let mut s = session();
    run(&mut s, grow(Some(pairs_map(&[("g", "g-new")]))));
    assert_eq!(spans(&s, "v1"), vec![at("cc", 0, 50), at("cc-r", 60, 110)]);
    assert_eq!(link_of(&s, "cc-r"), group("g-new"));
    assert_eq!(link_of(&s, "cs-r"), group("g-new"));
    assert_eq!(link_of(&s, "cc"), group("g"));
    let mut s = session();
    run(&mut s, grow(None));
    assert_eq!(link_of(&s, "cc-r"), group("g-r"));
    assert_eq!(link_of(&s, "cs-r"), group("g-r"));
}

#[test]
fn an_inserted_pair_takes_a_new_link_group_on_its_audio_item() {
    let mut s = linked_cut_session();
    let pair = |group: &'static str| Edit {
        audio: Some(("a2", "new-a")),
        linked_group: Some(group),
        ..Edit::at(300).on_video("v2", "new-v")
    };
    run(&mut s, pair("pair").insert(video_source(0, 30, 30.0)));
    assert_eq!(link_of(&s, "new-a"), group("pair"));
    s.undo(None).expect("undo");
    for taken in ["g", "h", ""] {
        assert!(matches!(
            refuse(&mut s, pair(taken).insert(video_source(0, 30, 30.0))),
            SessionError::Invalid { .. }
        ));
    }
    let video_only = Edit {
        linked_group: Some("pair"),
        ..Edit::at(300).on_video("v2", "new-v")
    };
    assert!(matches!(
        refuse(&mut s, video_only.insert(video_source(0, 30, 30.0))),
        SessionError::Invalid { .. }
    ));
}

#[test]
fn insert_refuses_bad_targets_without_touching_the_timeline() {
    let mut s = session(&[image("a", "v1", 0, 100)]);
    let locked = Edit {
        locked: vec!["v1"],
        ..Edit::at(10).on_video("v1", "new")
    }
    .insert(image_source(Some(0), Some(10)));
    assert!(matches!(
        refuse(&mut s, locked),
        SessionError::Invalid { .. }
    ));
    let audio_from_image = Edit {
        audio: Some(("a1", "na")),
        ..Edit::at(10)
    }
    .insert(image_source(Some(0), Some(10)));
    assert!(matches!(
        refuse(&mut s, audio_from_image),
        SessionError::Invalid { .. }
    ));
    let existing_id = Edit::at(10)
        .on_video("v1", "a")
        .insert(image_source(Some(0), Some(10)));
    assert!(matches!(
        refuse(&mut s, existing_id),
        SessionError::Invalid { .. }
    ));
    let missing_track = Edit::at(10)
        .on_video("nope", "new")
        .insert(image_source(Some(0), Some(10)));
    assert!(matches!(
        refuse(&mut s, missing_track),
        SessionError::NotFound { .. }
    ));
    let two_points = Edit::at(10)
        .on_video("v1", "new")
        .insert(image_source(Some(0), None));
    assert!(matches!(
        refuse(&mut s, two_points),
        SessionError::Invalid { .. }
    ));
    let no_target = Edit::at(10).insert(image_source(Some(0), Some(10)));
    assert!(matches!(
        refuse(&mut s, no_target),
        SessionError::Invalid { .. }
    ));
}

#[test]
fn insert_cuts_a_speed_curve_clip_on_a_sync_locked_track_and_keeps_its_frames() {
    let curve = r#"{"id": "c", "trackId": "v2", "from": 0, "durationInFrames": 100, "type": "video",
        "mediaId": "mv", "sourceWidth": 1280, "sourceHeight": 720, "sourceStart": 0, "sourceFps": 30,
        "sourceDuration": 1000, "embeddedAudioMuted": true,
        "speedCurve": {"keys": [{"frame": 0, "speed": 2.0}, {"frame": 10, "speed": 0.5}]}}"#;
    let mut s = session(&[image("a", "v1", 0, 100), curve.to_owned()]);
    let before = curve_frames(&s, "c");
    let cmd = Edit {
        sync: vec!["v2"],
        ..Edit::at(5).on_video("v1", "new")
    }
    .insert(image_source(Some(0), Some(10)));
    run(&mut s, cmd);
    assert_eq!(spans(&s, "v2"), vec![at("c", 0, 5), at("c-r", 15, 110)]);
    assert_eq!(curve_frames(&s, "c"), before[..5]);
    assert_eq!(curve_frames(&s, "c-r"), before[5..]);
}

#[test]
fn overwrite_removes_trims_and_splits_on_the_target_only() {
    let attachments = r#""transitions": [{"id": "tr", "type": "crossfade", "presentation": "fade",
            "timing": "linear", "leftClipId": "y", "rightClipId": "z", "trackId": "v1",
            "durationInFrames": 10}],
        "keyframes": [{"itemId": "y", "lanes": [{"property": "opacity", "keyframes": [
            {"id": "k0", "frame": 0, "value": 1, "easing": "linear"},
            {"id": "k1", "frame": 30, "value": 0, "easing": "linear"}]}]}]"#;
    let items = [
        image("x", "v1", 0, 40),
        image("y", "v1", 40, 60),
        image("z", "v1", 100, 100),
        video("w", "v1", 200, 60, 500, 30.0, 1000),
        image("q", "v2", 0, 300),
    ];
    let mut s = Session::from_json(&doc(&items, attachments), 1).expect("parse");
    let cmd = Edit {
        record_out: Some(220),
        ..Edit::at(30).on_video("v1", "new")
    }
    .overwrite(image_source(Some(0), None));
    let delta = run(&mut s, cmd);
    assert_eq!(
        spans(&s, "v1"),
        vec![at("x", 0, 30), at("new", 30, 220), at("w", 220, 260)]
    );
    assert_eq!(
        source_at(&s, "w", 220),
        520,
        "the tail keeps its source frames"
    );
    assert_eq!(spans(&s, "v2"), vec![at("q", 0, 300)]);
    assert!(s.project().timeline.transitions.is_empty());
    assert!(!s.project().timeline.keyframes.contains_key("y"));
    assert_eq!(
        delta.changes,
        vec![
            ChangeKind::Items,
            ChangeKind::Keyframes,
            ChangeKind::Transitions
        ]
    );

    let mut straddle = session(&[image("big", "v1", 0, 300), image("s", "v2", 0, 300)]);
    run(
        &mut straddle,
        Edit {
            record_out: Some(150),
            sync: vec!["v2"],
            ..Edit::at(100).on_video("v1", "new")
        }
        .overwrite(image_source(Some(0), None)),
    );
    assert_eq!(
        spans(&straddle, "v1"),
        vec![
            at("big", 0, 100),
            at("new", 100, 150),
            at("big-r", 150, 300)
        ]
    );
    assert_eq!(
        spans(&straddle, "v2"),
        vec![at("s", 0, 300)],
        "an overwrite keeps the length of sync-locked tracks"
    );
}

#[test]
fn overwrite_and_insert_cuts_keep_every_source_frame_at_another_rate() {
    for fps in [24.0, 23.976, 25.0] {
        let mut s = session(&[video("a", "v1", 0, 100, 7, fps, 10_000)]);
        let before = shown(&s, "a");
        run(
            &mut s,
            Edit {
                record_out: Some(13),
                ..Edit::at(0).on_video("v1", "new")
            }
            .overwrite(image_source(Some(0), None)),
        );
        assert_eq!(
            shown(&s, "a"),
            before[13..].to_vec(),
            "overwrite tail at {fps} fps"
        );

        let mut s = session(&[video("a", "v1", 0, 100, 7, fps, 10_000)]);
        run(
            &mut s,
            Edit::at(37)
                .on_video("v1", "new")
                .insert(image_source(Some(0), Some(20))),
        );
        assert_eq!(
            shown(&s, "a"),
            before[..37].to_vec(),
            "left half at {fps} fps"
        );
        let right: Vec<(i64, i64)> = before[37..].iter().map(|&(f, src)| (f + 20, src)).collect();
        assert_eq!(shown(&s, "a-r"), right, "right half at {fps} fps");
    }
}

// ---------------------------------------------------------------------------
// Ripple
// ---------------------------------------------------------------------------

#[test]
fn ripple_end_growth_pushes_later_items_and_opens_sync_locked_tracks() {
    let mut s = session(&[
        video("a", "v1", 0, 100, 0, 30.0, 1000),
        image("b", "v1", 100, 50),
        image("s", "v2", 50, 150),
        image("o", "v3", 100, 100),
    ]);
    run(&mut s, ripple("a", TrimEdge::End, 20, &[], &["v2"]));
    assert_eq!(spans(&s, "v1"), vec![at("a", 0, 120), at("b", 120, 170)]);
    assert_eq!(spans(&s, "v2"), vec![at("s", 50, 100), at("s-r", 120, 220)]);
    assert_eq!(spans(&s, "v3"), vec![at("o", 100, 200)]);
}

#[test]
fn ripple_start_keeps_the_position_advances_the_source_and_closes_the_gap() {
    let mut s = session(&[
        video("a", "v1", 40, 100, 200, 30.0, 1000),
        image("b", "v1", 140, 50),
        image("p", "v2", 40, 20),
        image("q", "v2", 60, 30),
        image("u", "v2", 90, 20),
        image("w", "v2", 150, 50),
    ]);
    run(&mut s, ripple("a", TrimEdge::Start, 30, &[], &["v2"]));
    assert_eq!(spans(&s, "v1"), vec![at("a", 40, 110), at("b", 110, 160)]);
    assert_eq!(source_at(&s, "a", 40), 230);
    // The head [40, 70) left the trimmed track, so it leaves the sync track too:
    // what sat under source frame 250 (frame 90) still sits under it (frame 60).
    assert_eq!(
        spans(&s, "v2"),
        vec![at("q", 40, 60), at("u", 60, 80), at("w", 120, 170)]
    );
}

#[test]
fn ripple_start_growth_opens_sync_locked_tracks_at_the_clip_start() {
    let mut s = session(&[
        video("a", "v1", 40, 100, 200, 30.0, 1000),
        image("x", "v2", 0, 60),
        image("u", "v2", 90, 20),
    ]);
    run(&mut s, ripple("a", TrimEdge::Start, -20, &[], &["v2"]));
    assert_eq!(spans(&s, "v1"), vec![at("a", 40, 160)]);
    assert_eq!(source_at(&s, "a", 40), 180);
    assert_eq!(
        source_at(&s, "a", 110),
        250,
        "source frame 250 moved 20 frames later"
    );
    assert_eq!(
        spans(&s, "v2"),
        vec![at("x", 0, 40), at("x-r", 60, 80), at("u", 110, 130)]
    );
}

#[test]
fn ripple_start_keeps_every_source_frame_at_another_rate() {
    let mut s = session(&[video("a", "v1", 0, 100, 7, 24.0, 10_000)]);
    let before: Vec<i64> = shown(&s, "a").into_iter().map(|(_, src)| src).collect();
    run(&mut s, ripple("a", TrimEdge::Start, 13, &[], &[]));
    let after: Vec<i64> = shown(&s, "a").into_iter().map(|(_, src)| src).collect();
    assert_eq!(after, before[13..].to_vec());
}

#[test]
fn ripple_trims_linked_partners_alike_and_clamps_them_together() {
    let mut s = session(&[
        video("va", "v1", 0, 100, 0, 30.0, 110),
        image("vb", "v1", 100, 50),
        audio("aa", "a1", 0, 100, 0, 30.0),
        image("ab", "a1", 100, 50),
    ]);
    run(&mut s, ripple("va", TrimEdge::End, 50, &["aa"], &[]));
    assert_eq!(spans(&s, "v1"), vec![at("va", 0, 110), at("vb", 110, 160)]);
    assert_eq!(spans(&s, "a1"), vec![at("aa", 0, 110), at("ab", 110, 160)]);
}

#[test]
fn ripple_clamps_to_the_media_and_to_one_frame() {
    let mut s = session(&[video("a", "v1", 0, 100, 10, 30.0, 1000)]);
    run(&mut s, ripple("a", TrimEdge::Start, -50, &[], &[]));
    assert_eq!(spans(&s, "v1"), vec![at("a", 0, 110)]);
    assert_eq!(source_at(&s, "a", 0), 0);
    assert!(matches!(
        refuse(&mut s, ripple("a", TrimEdge::Start, -5, &[], &[])),
        SessionError::Invalid { .. }
    ));
    run(&mut s, ripple("a", TrimEdge::End, -500, &[], &[]));
    assert_eq!(spans(&s, "v1"), vec![at("a", 0, 1)]);

    let mut a = session(&[audio("aa", "a1", 0, 100, 0, 30.0)]);
    let bounded = Command::RippleTrim {
        composition_id: None,
        item_id: "aa".into(),
        edge: TrimEdge::End,
        delta: 100,
        linked_item_ids: Vec::new(),
        linked_selection: true,
        sync_locked_track_ids: Vec::new(),
        locked_track_ids: Vec::new(),
        split_ids: BTreeMap::new(),
        split_group_ids: None,
        media_durations: BTreeMap::from([("mv".to_owned(), 120.0)]),
    };
    run(&mut a, bounded);
    assert_eq!(spans(&a, "a1"), vec![at("aa", 0, 120)]);
}

#[test]
fn ripple_shrink_on_a_sync_locked_track_removes_the_range_and_closes_it() {
    let mut s = session(&[
        image("a", "v1", 0, 100),
        image("gone", "v2", 80, 20),
        image("head", "v2", 50, 30),
        image("tail", "v2", 100, 50),
    ]);
    run(&mut s, ripple("a", TrimEdge::End, -30, &[], &["v2"]));
    assert_eq!(spans(&s, "v1"), vec![at("a", 0, 70)]);
    assert_eq!(
        spans(&s, "v2"),
        vec![at("head", 50, 70), at("tail", 70, 120)]
    );
}

#[test]
fn ripple_carries_a_transition_partner_and_keeps_attachments() {
    let attachments = r#""transitions": [{"id": "tr", "type": "crossfade", "presentation": "fade",
            "timing": "linear", "leftClipId": "a", "rightClipId": "b", "trackId": "v1",
            "durationInFrames": 10}],
        "keyframes": [{"itemId": "b", "lanes": [{"property": "opacity", "keyframes": [
            {"id": "k0", "frame": 0, "value": 1, "easing": "linear"},
            {"id": "k1", "frame": 30, "value": 0, "easing": "linear"}]}]}]"#;
    // `b` overlaps the end of `a` under the crossfade.
    let items = [
        image("a", "v1", 0, 100),
        image("b", "v1", 90, 60),
        image("c", "v1", 150, 50),
    ];
    let mut s = Session::from_json(&doc(&items, attachments), 1).expect("parse");
    let keyframes = s.project().timeline.keyframes.clone();
    let transitions = s.project().timeline.transitions.clone();
    let delta = run(&mut s, ripple("a", TrimEdge::End, -20, &[], &[]));
    assert_eq!(
        spans(&s, "v1"),
        vec![at("a", 0, 80), at("b", 70, 130), at("c", 130, 180)],
        "the transition partner follows the edit even though it starts before the old end"
    );
    assert_eq!(s.project().timeline.keyframes, keyframes);
    assert_eq!(s.project().timeline.transitions, transitions);
    assert_eq!(delta.changes, vec![ChangeKind::Items]);
}

#[test]
fn edits_inside_a_composition_count_frames_at_its_rate() {
    let raw = r##"{"schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": {"width": 1280, "height": 720, "fps": 30, "backgroundColor": "#101010"},
        "timeline": {"tracks": [{"id": "v1", "kind": "video", "visible": true, "order": 0, "items": []}],
            "items": [{"id": "root", "trackId": "v1", "from": 0, "durationInFrames": 90, "type": "image",
                "mediaId": "mi", "sourceWidth": 1280, "sourceHeight": 720}],
            "transitions": [], "keyframes": [],
            "compositions": [{"id": "c", "fps": 24, "width": 640, "height": 360, "durationInFrames": 240,
                "tracks": [{"id": "ct", "kind": "video", "visible": true, "order": 0, "items": []}],
                "items": [{"id": "cv", "trackId": "ct", "from": 0, "durationInFrames": 48, "type": "video",
                    "mediaId": "mv", "sourceWidth": 640, "sourceHeight": 360, "sourceStart": 0,
                    "sourceFps": 24, "sourceDuration": 1000}],
                "transitions": [], "keyframes": []}]}}"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    let root = s.project().timeline.clone();
    let mut edit = Edit::at(10)
        .on_video("ct", "new")
        .args(video_source(100, 124, 24.0));
    edit.composition_id = Some("c".into());
    run(&mut s, Command::InsertEdit(edit));
    let comp = |s: &Session| s.project().compositions["c"].timeline.clone();
    // 24 source frames at 24 fps fill 24 frames of the 24 fps composition (30 at the root rate).
    assert_eq!(
        spans_of(&comp(&s), "ct"),
        vec![at("cv", 0, 10), at("new", 10, 34), at("cv-r", 34, 72)]
    );
    let mut trim = ripple("cv-r", TrimEdge::Start, 6, &[], &[]);
    if let Command::RippleTrim { composition_id, .. } = &mut trim {
        *composition_id = Some("c".into());
    }
    run(&mut s, trim);
    assert_eq!(
        spans_of(&comp(&s), "ct"),
        vec![at("cv", 0, 10), at("new", 10, 34), at("cv-r", 34, 66)]
    );
    assert_eq!(s.project().timeline, root, "the root timeline stays");
    assert_eq!(s.undo_depth(None), 0);
    assert_eq!(s.undo_depth(Some("c")), 2);
}

#[test]
fn insert_and_overwrite_create_missing_tracks_atomically_in_one_undo_step() {
    let mut s = session(&[video("c1", "v1", 0, 90, 0, 30.0, 300)]);
    let before = s.project().timeline.clone();
    assert!(!before.tracks.iter().any(|t| t.id == "a-new"));
    let mut edit = Edit::at(30)
        .on_video("v1", "nv")
        .args(video_source(10, 40, 30.0));
    edit.audio_track_id = Some("a-new".into());
    edit.audio_item_id = Some("na".into());
    edit.new_tracks.push(EditNewTrack {
        id: "a-new".into(),
        order: 9.0,
        visible: true,
        solo: false,
        muted: false,
        volume: 0.0,
        kind: None,
        name: None,
    });

    let delta = run(&mut s, Command::InsertEdit(edit));
    assert!(delta.changes.contains(&ChangeKind::Tracks));
    assert!(delta.changes.contains(&ChangeKind::Items));
    assert_eq!(s.undo_depth(None), 1);
    assert!(s.project().timeline.tracks.iter().any(|t| t.id == "a-new"));
    assert!(s.project().timeline.audio.iter().any(|a| a.id == "na"));

    let undo_delta = s.undo(None).expect("single undo removes track and clips");
    assert!(undo_delta.changes.contains(&ChangeKind::Tracks));
    assert_eq!(s.project().timeline, before);
    assert_eq!(s.undo_depth(None), 0);

    let redo_delta = s.redo(None).expect("single redo restores track and clips");
    assert!(redo_delta.changes.contains(&ChangeKind::Tracks));
    assert!(s.project().timeline.tracks.iter().any(|t| t.id == "a-new"));
    assert!(s.project().timeline.audio.iter().any(|a| a.id == "na"));

    // Rejected edit must not create any tracks.
    let mut bad = Edit::at(0)
        .on_video("v-new", "nv2")
        .args(video_source(50, 10, 30.0));
    bad.new_tracks.push(EditNewTrack {
        id: "v-new".into(),
        order: 10.0,
        visible: true,
        solo: false,
        muted: false,
        volume: 0.0,
        kind: None,
        name: None,
    });
    assert!(s.apply(Command::OverwriteEdit(bad), None).is_err());
    assert!(!s.project().timeline.tracks.iter().any(|t| t.id == "v-new"));
}

// ---------------------------------------------------------------------------
// Roll, slip, slide
// ---------------------------------------------------------------------------

#[test]
fn roll_moves_the_edit_point_of_linked_pairs_without_shifting() {
    let mut s = session(&[
        video("l", "v1", 0, 100, 0, 30.0, 1000),
        video("r", "v1", 100, 100, 500, 30.0, 1000),
        image("c", "v1", 200, 50),
        audio("la", "a1", 0, 100, 0, 30.0),
        audio("ra", "a1", 100, 100, 500, 30.0),
    ]);
    run(&mut s, roll("l", "r", 20, &[("la", "ra")]));
    assert_eq!(
        spans(&s, "v1"),
        vec![at("l", 0, 120), at("r", 120, 200), at("c", 200, 250)]
    );
    assert_eq!(source_at(&s, "r", 120), 520);
    assert_eq!(spans(&s, "a1"), vec![at("la", 0, 120), at("ra", 120, 200)]);
    assert_eq!(audio_item(&s, "ra").source_start_exact, 520.0);
}

#[test]
fn roll_clamps_to_both_clips_media_and_needs_an_edit_point() {
    let mut s = session(&[
        video("l", "v1", 0, 100, 0, 30.0, 110),
        video("r", "v1", 100, 100, 5, 30.0, 1000),
    ]);
    run(&mut s, roll("l", "r", 50, &[]));
    assert_eq!(spans(&s, "v1"), vec![at("l", 0, 110), at("r", 110, 200)]);
    let mut s = session(&[
        video("l", "v1", 0, 100, 0, 30.0, 110),
        video("r", "v1", 100, 100, 5, 30.0, 1000),
    ]);
    run(&mut s, roll("l", "r", -50, &[]));
    assert_eq!(spans(&s, "v1"), vec![at("l", 0, 95), at("r", 95, 200)]);
    assert_eq!(source_at(&s, "r", 95), 0);

    let mut gap = session(&[image("l", "v1", 0, 100), image("r", "v1", 110, 100)]);
    assert!(matches!(
        refuse(&mut gap, roll("l", "r", 5, &[])),
        SessionError::Invalid { .. }
    ));
    let mut apart = session(&[image("l", "v1", 0, 100), image("r", "v2", 100, 100)]);
    assert!(matches!(
        refuse(&mut apart, roll("l", "r", 5, &[])),
        SessionError::Invalid { .. }
    ));
}

#[test]
fn roll_keeps_every_source_frame_of_the_right_clip_at_another_rate() {
    let mut s = session(&[
        video("l", "v1", 0, 100, 0, 24.0, 10_000),
        video("r", "v1", 100, 100, 301, 24.0, 10_000),
    ]);
    let before = shown(&s, "r");
    run(&mut s, roll("l", "r", 17, &[]));
    assert_eq!(shown(&s, "r"), before[17..].to_vec());
}

#[test]
fn slip_moves_the_source_window_of_linked_items_and_keeps_their_place() {
    let mut s = session(&[
        video("v", "v1", 50, 100, 100, 30.0, 1000),
        audio("a", "a1", 50, 100, 200, 60.0),
    ]);
    let delta = run(&mut s, slip("v", 10, &["a"]));
    assert_eq!(spans(&s, "v1"), vec![at("v", 50, 150)]);
    assert_eq!(source_at(&s, "v", 50), 110);
    assert_eq!(clip(&s, "v").timing.source_end, Some(210.0));
    // 10 frames at 30 fps are 20 frames of a 60 fps source.
    assert_eq!(audio_item(&s, "a").source_start_exact, 220.0);
    assert_eq!(delta.affected_frame_ranges, vec![(50, 150)]);
}

#[test]
fn slip_clamps_to_the_media_and_needs_source_media() {
    let mut s = session(&[video("v", "v1", 0, 100, 5, 30.0, 200)]);
    run(&mut s, slip("v", -20, &[]));
    assert_eq!(source_at(&s, "v", 0), 0);
    run(&mut s, slip("v", 1000, &[]));
    assert_eq!(source_at(&s, "v", 0), 100);
    assert_eq!(source_at(&s, "v", 99), 199);
    let mut still = session(&[image("i", "v1", 0, 100)]);
    assert!(matches!(
        refuse(&mut still, slip("i", 5, &[])),
        SessionError::Invalid { .. }
    ));
}

#[test]
fn slide_moves_the_clip_and_its_neighbours_absorb_the_move() {
    let items = [
        video("l", "v1", 0, 100, 0, 30.0, 1000),
        video("m", "v1", 100, 50, 300, 30.0, 1000),
        video("r", "v1", 150, 100, 600, 30.0, 1000),
    ];
    let mut s = session(&items);
    run(&mut s, slide("m", 20, &[]));
    assert_eq!(
        spans(&s, "v1"),
        vec![at("l", 0, 120), at("m", 120, 170), at("r", 170, 250)]
    );
    assert_eq!(
        source_at(&s, "m", 120),
        300,
        "the slid clip keeps its source window"
    );
    assert_eq!(source_at(&s, "r", 170), 620);

    let mut s = session(&items);
    run(&mut s, slide("m", -30, &[]));
    assert_eq!(
        spans(&s, "v1"),
        vec![at("l", 0, 70), at("m", 70, 120), at("r", 120, 250)]
    );
    assert_eq!(source_at(&s, "r", 120), 570);

    let mut s = session(&items);
    run(&mut s, slide("m", 500, &[]));
    assert_eq!(
        spans(&s, "v1")[2],
        at("r", 249, 250),
        "the right neighbour keeps one frame"
    );
}

#[test]
fn slide_into_a_gap_stops_at_the_next_clip_or_frame_zero() {
    let mut s = session(&[
        image("m", "v1", 100, 50),
        video("r", "v1", 150, 100, 600, 30.0, 1000),
    ]);
    run(&mut s, slide("m", -150, &[]));
    assert_eq!(spans(&s, "v1"), vec![at("m", 0, 50), at("r", 50, 250)]);
    assert_eq!(source_at(&s, "r", 50), 500);

    let mut s = session(&[
        image("l", "v1", 0, 100),
        image("m", "v1", 100, 50),
        image("x", "v1", 200, 100),
    ]);
    run(&mut s, slide("m", 80, &[]));
    assert_eq!(
        spans(&s, "v1"),
        vec![at("l", 0, 150), at("m", 150, 200), at("x", 200, 300)]
    );
}

#[test]
fn slide_keeps_the_right_neighbours_source_frames_at_another_rate() {
    let mut s = session(&[
        video("l", "v1", 0, 100, 0, 24.0, 10_000),
        image("m", "v1", 100, 50),
        video("r", "v1", 150, 100, 401, 24.0, 10_000),
    ]);
    let before = shown(&s, "r");
    run(&mut s, slide("m", 11, &[]));
    assert_eq!(shown(&s, "r"), before[11..].to_vec());
}

// ---------------------------------------------------------------------------
// Keyframes, transitions and item content that follow an edit
// ---------------------------------------------------------------------------

/// `transitions` (`id`, left clip, right clip, frames) on `v1` and opacity keyframes at the
/// given frames, as the attachments of a document.
fn attachments(transitions: &[(&str, &str, &str, i64)], keys: &[(&str, &[i64])]) -> String {
    let transitions = transitions
        .iter()
        .map(|(id, left, right, frames)| {
            format!(
                r#"{{"id": "{id}", "type": "crossfade", "presentation": "fade", "timing": "linear",
                    "leftClipId": "{left}", "rightClipId": "{right}", "trackId": "v1",
                    "durationInFrames": {frames}}}"#
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let keys = keys
        .iter()
        .map(|(id, frames)| {
            let lane = frames
                .iter()
                .enumerate()
                .map(|(i, f)| format!(r#"{{"frame": {f}, "value": {}, "easing": "linear"}}"#, i % 2))
                .collect::<Vec<_>>()
                .join(", ");
            format!(r#"{{"itemId": "{id}", "lanes": [{{"property": "opacity", "keyframes": [{lane}]}}]}}"#)
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(r#""transitions": [{transitions}], "keyframes": [{keys}]"#)
}

/// The frames of the opacity keyframes of `id`, or `None` when it has no keyframes.
fn key_frames(s: &Session, id: &str) -> Option<Vec<f64>> {
    let keyframes = s.project().timeline.keyframes.get(id)?;
    Some(
        keyframes.lanes[0]
            .keyframes
            .iter()
            .map(|k| k.frame)
            .collect(),
    )
}

/// `(id, left, right, frames)` of every transition.
fn transitions_of(s: &Session) -> Vec<(String, String, String, f64)> {
    s.project()
        .timeline
        .transitions
        .iter()
        .map(|t| {
            (
                t.id.clone(),
                t.left_clip_id.clone(),
                t.right_clip_id.clone(),
                t.duration_in_frames,
            )
        })
        .collect()
}

fn joined(id: &str, left: &str, right: &str, frames: f64) -> (String, String, String, f64) {
    (id.to_owned(), left.to_owned(), right.to_owned(), frames)
}

#[test]
fn every_head_trim_moves_the_keyframes_with_the_content() {
    let items = [
        video("l", "v1", 0, 100, 0, 30.0, 1000),
        video("m", "v1", 100, 50, 300, 30.0, 1000),
        video("r", "v1", 150, 100, 600, 30.0, 1000),
    ];
    let keys = attachments(&[], &[("l", &[0, 50]), ("m", &[0, 10]), ("r", &[0, 30])]);
    let fresh = || Session::from_json(&doc(&items, &keys), 1).expect("parse");

    let mut s = fresh();
    let delta = run(&mut s, ripple("m", TrimEdge::Start, 20, &[], &[]));
    assert_eq!(key_frames(&s, "m"), Some(vec![-20.0, -10.0]));
    assert_eq!(
        key_frames(&s, "r"),
        Some(vec![0.0, 30.0]),
        "a clip that only moves keeps its keyframes"
    );
    assert_eq!(
        delta.changes,
        vec![ChangeKind::Items, ChangeKind::Keyframes]
    );

    let mut s = fresh();
    run(&mut s, ripple("m", TrimEdge::Start, -10, &[], &[]));
    assert_eq!(
        key_frames(&s, "m"),
        Some(vec![10.0, 20.0]),
        "revealing earlier media moves the keyframes later"
    );

    let mut s = fresh();
    run(&mut s, roll("l", "m", 15, &[]));
    assert_eq!(key_frames(&s, "l"), Some(vec![0.0, 50.0]));
    assert_eq!(key_frames(&s, "m"), Some(vec![-15.0, -5.0]));

    let mut s = fresh();
    run(&mut s, slide("m", -20, &[]));
    assert_eq!(
        key_frames(&s, "m"),
        Some(vec![0.0, 10.0]),
        "the slid clip moves whole"
    );
    assert_eq!(key_frames(&s, "r"), Some(vec![20.0, 50.0]));
    // A later slide would trim the head of `r` and its keyframe at frame 0 with it, which the
    // editor never allowed.
    let mut s = fresh();
    assert!(matches!(
        refuse(&mut s, slide("m", 20, &[])),
        SessionError::Invalid { .. }
    ));

    let mut s = fresh();
    run(
        &mut s,
        Edit {
            record_out: Some(160),
            ..Edit::at(140).on_video("v1", "new")
        }
        .overwrite(image_source(Some(0), None)),
    );
    assert_eq!(key_frames(&s, "m"), Some(vec![0.0, 10.0]));
    assert_eq!(
        key_frames(&s, "r"),
        Some(vec![-10.0, 20.0]),
        "an overwrite that covers the head of a clip moves its keyframes"
    );
    assert_eq!(key_frames(&s, "new"), None);
}

#[test]
fn a_cut_right_half_carries_the_keyframes_and_the_transition_at_the_cut_clips_end() {
    // `x` has 300 frames of media before it, the head the crossfade from `w` plays.
    let items = [
        image("w", "v1", 0, 40),
        video("x", "v1", 40, 100, 300, 30.0, 1000),
        image("y", "v1", 140, 100),
    ];
    let keys = attachments(
        &[("tw", "w", "x", 10), ("ty", "x", "y", 10)],
        &[("x", &[0, 30, 70])],
    );
    let mut s = Session::from_json(&doc(&items, &keys), 1).expect("parse");
    let delta = run(
        &mut s,
        Edit {
            sync: vec!["v1"],
            ..Edit::at(90).on_video("v2", "still")
        }
        .insert(image_source(Some(0), Some(10))),
    );
    assert_eq!(
        spans(&s, "v1"),
        vec![
            at("w", 0, 40),
            at("x", 40, 90),
            at("x-r", 100, 150),
            at("y", 150, 250)
        ]
    );
    assert_eq!(key_frames(&s, "x"), Some(vec![0.0, 30.0, 70.0]));
    assert_eq!(
        key_frames(&s, "x-r"),
        Some(vec![-50.0, -20.0, 20.0]),
        "the right half animates as the clip did"
    );
    assert_eq!(
        transitions_of(&s),
        vec![joined("tw", "w", "x", 10.0), joined("ty", "x-r", "y", 10.0)],
        "the transition at the clip's end moves to the half that ends there"
    );
    assert_eq!(
        delta.changes,
        vec![
            ChangeKind::Items,
            ChangeKind::Keyframes,
            ChangeKind::Transitions
        ]
    );

    // A sync-locked ripple that shrinks a clip on another track cuts the same way.
    let mut items = items.to_vec();
    items.push(image("z", "v2", 90, 60));
    let mut s = Session::from_json(&doc(&items, &keys), 1).expect("parse");
    run(&mut s, ripple("z", TrimEdge::Start, 20, &[], &["v1"]));
    assert_eq!(
        spans(&s, "v1"),
        vec![
            at("w", 0, 40),
            at("x", 40, 90),
            at("x-r", 90, 120),
            at("y", 120, 220)
        ]
    );
    assert_eq!(key_frames(&s, "x-r"), Some(vec![-70.0, -40.0, 0.0]));
    assert_eq!(
        transitions_of(&s),
        vec![joined("tw", "w", "x", 10.0), joined("ty", "x-r", "y", 10.0)]
    );
}

#[test]
fn transitions_whose_clips_stop_meeting_go_and_short_overlaps_shrink() {
    // An insert at a crossfaded cut pushes the right clip away from the left one.
    let items = [image("a", "v1", 0, 100), image("b", "v1", 100, 100)];
    let keys = attachments(&[("t", "a", "b", 10)], &[]);
    let mut s = Session::from_json(&doc(&items, &keys), 1).expect("parse");
    let delta = run(
        &mut s,
        Edit::at(100)
            .on_video("v1", "new")
            .insert(image_source(Some(0), Some(10))),
    );
    assert_eq!(
        spans(&s, "v1"),
        vec![at("a", 0, 100), at("new", 100, 110), at("b", 110, 210)]
    );
    assert!(transitions_of(&s).is_empty());
    assert_eq!(
        delta.changes,
        vec![ChangeKind::Items, ChangeKind::Transitions]
    );

    // A ripple that leaves a clip shorter than the overlap under its transition shortens it.
    let items = [image("a", "v1", 0, 100), image("b", "v1", 90, 60)];
    let keys = attachments(&[("t", "a", "b", 10)], &[]);
    let mut s = Session::from_json(&doc(&items, &keys), 1).expect("parse");
    run(&mut s, ripple("b", TrimEdge::Start, 52, &[], &[]));
    assert_eq!(spans(&s, "v1"), vec![at("a", 0, 100), at("b", 90, 98)]);
    assert_eq!(transitions_of(&s), vec![joined("t", "a", "b", 7.0)]);

    // Clips that still meet keep a transition up to one frame shorter than the shorter clip,
    // and lose it when that leaves no frame.
    let items = [image("a", "v1", 0, 100), image("b", "v1", 100, 100)];
    let keys = attachments(&[("t", "a", "b", 10)], &[]);
    let mut s = Session::from_json(&doc(&items, &keys), 1).expect("parse");
    run(&mut s, ripple("b", TrimEdge::End, -95, &[], &[]));
    assert_eq!(spans(&s, "v1"), vec![at("a", 0, 100), at("b", 100, 105)]);
    assert_eq!(transitions_of(&s), vec![joined("t", "a", "b", 4.0)]);
    let mut s = Session::from_json(&doc(&items, &keys), 1).expect("parse");
    run(&mut s, ripple("b", TrimEdge::End, -99, &[], &[]));
    assert_eq!(spans(&s, "v1"), vec![at("a", 0, 100), at("b", 100, 101)]);
    assert!(transitions_of(&s).is_empty());
}

#[test]
fn roll_moves_the_edit_point_of_clips_a_transition_overlaps() {
    let items = [
        video("a", "v1", 0, 100, 0, 30.0, 1000),
        video("b", "v1", 90, 100, 300, 30.0, 1000),
    ];
    let keys = attachments(&[("t", "a", "b", 10)], &[]);
    let mut s = Session::from_json(&doc(&items, &keys), 1).expect("parse");
    run(&mut s, roll("a", "b", 20, &[]));
    assert_eq!(spans(&s, "v1"), vec![at("a", 0, 120), at("b", 110, 190)]);
    assert_eq!(source_at(&s, "b", 110), 320);
    assert_eq!(transitions_of(&s), vec![joined("t", "a", "b", 10.0)]);

    let mut s = Session::from_json(&doc(&items, &keys), 1).expect("parse");
    run(&mut s, roll("a", "b", -500, &[]));
    assert_eq!(
        spans(&s, "v1"),
        vec![at("a", 0, 11), at("b", 1, 190)],
        "the right clip still starts after the left one"
    );

    let mut bare = session(&items);
    assert!(matches!(
        refuse(&mut bare, roll("a", "b", 5, &[])),
        SessionError::Invalid { .. }
    ));

    // Linked sound under the crossfaded pictures overlaps alike, without a transition, and
    // rolls with them.
    let items = [
        video("a", "v1", 0, 100, 0, 30.0, 1000),
        video("b", "v1", 90, 100, 300, 30.0, 1000),
        audio("xa", "a1", 0, 100, 0, 30.0),
        audio("xb", "a1", 90, 100, 300, 30.0),
    ];
    let mut s = Session::from_json(&doc(&items, &keys), 1).expect("parse");
    run(&mut s, roll("a", "b", 20, &[("xa", "xb")]));
    assert_eq!(spans(&s, "v1"), vec![at("a", 0, 120), at("b", 110, 190)]);
    assert_eq!(spans(&s, "a1"), vec![at("xa", 0, 120), at("xb", 110, 190)]);
    assert_eq!(audio_item(&s, "xb").source_start_exact, 320.0);
}

#[test]
fn repeated_single_frame_trims_keep_the_nested_picture_in_sync_with_its_sound() {
    let raw = doc_with_inner(&[
        composition_clip("cc", "v1", 0, 100, "g"),
        composition_sound("cs", "a1", 0, 100, "g"),
    ])
    .replace(r#""id": "inner", "fps": 30"#, r#""id": "inner", "fps": 24"#);
    let mut s = Session::from_json(&raw, 1).expect("parse");
    let picture = |s: &Session, frame| {
        crate::compose::Scene::root(s.project())
            .inside(s.project(), layer(s, "cc"), frame)
            .expect("visible precomp")
            .1
    };
    let original = (0..100).map(|f| picture(&s, f)).collect::<Vec<_>>();
    for _ in 0..5 {
        run(&mut s, ripple("cc", TrimEdge::Start, 1, &["cs"], &[]));
    }
    assert_eq!(audio_item(&s, "cs").source_start_exact, 4.0);
    assert_eq!(picture(&s, 0), 4);
    for f in 0..95 {
        assert_eq!(picture(&s, f), original[f as usize + 5]);
    }
    run(&mut s, ripple("cc", TrimEdge::Start, -4, &["cs"], &[]));
    for f in 0..99 {
        assert_eq!(picture(&s, f), original[f as usize + 1]);
    }
}

#[test]
fn a_head_trim_moves_a_composition_clip_and_its_sound_through_the_composition() {
    // `inner` runs at 24 fps inside a 30 fps timeline: 30 timeline frames are 24 of its frames.
    let items = [
        composition_clip("cc", "v1", 0, 100, "g"),
        composition_sound("cs", "a1", 0, 100, "g"),
    ];
    let raw = doc_with_inner(&items)
        .replace(r#""id": "inner", "fps": 30"#, r#""id": "inner", "fps": 24"#);
    let start_of = |s: &Session| match &s.project().timeline.layers[0].content {
        Content::Composition { source_start, .. } => *source_start,
        other => panic!("not a composition clip: {other:?}"),
    };
    let mut s = Session::from_json(&raw, 1).expect("parse");
    run(&mut s, ripple("cc", TrimEdge::Start, 30, &["cs"], &[]));
    assert_eq!(start_of(&s), 24);
    assert_eq!(audio_item(&s, "cs").source_start_exact, 24.0);
    run(&mut s, ripple("cc", TrimEdge::Start, -40, &["cs"], &[]));
    assert_eq!(
        (start_of(&s), audio_item(&s, "cs").source_start_exact),
        (0, 0.0),
        "the start stops at the composition's first frame"
    );
    assert_eq!(spans(&s, "v1"), vec![at("cc", 0, 100)]);
}

/// A subtitle item whose cues are `(start, end)` seconds from its start.
fn subtitle(id: &str, track: &str, from: i64, frames: i64, cues: &[(f64, f64)]) -> String {
    let cues = cues
        .iter()
        .enumerate()
        .map(|(i, (a, b))| format!(r#"{{"startSeconds": {a}, "endSeconds": {b}, "text": "{i}"}}"#))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        r##"{{"id": "{id}", "trackId": "{track}", "from": {from}, "durationInFrames": {frames},
            "type": "subtitle", "fontFamily": "Inter", "fontSize": 24, "color": "#ffffff",
            "cues": [{cues}], "transform": {{"x": 0, "y": 240, "width": 800, "height": 80}}}}"##
    )
}

/// `(start, end, text)` of every cue of subtitle item `id`.
fn cues_of(s: &Session, id: &str) -> Vec<(f64, f64, String)> {
    let layer = s.project().timeline.layers.iter().find(|l| l.id == id);
    match layer.map(|l| &l.content) {
        Some(Content::Subtitle(segment)) => segment
            .cues
            .iter()
            .map(|c| (c.start_seconds, c.end_seconds, c.text.clone()))
            .collect(),
        other => panic!("`{id}` is not a subtitle: {other:?}"),
    }
}

fn cue(start: f64, end: f64, text: &str) -> (f64, f64, String) {
    (start, end, text.to_owned())
}

#[test]
fn subtitle_cues_follow_trimmed_and_cut_edges() {
    let items = [subtitle(
        "sub",
        "v1",
        0,
        90,
        &[(0.0, 1.0), (1.0, 2.0), (2.0, 3.0)],
    )];
    let mut s = session(&items);
    run(&mut s, ripple("sub", TrimEdge::Start, 45, &[], &[]));
    assert_eq!(
        cues_of(&s, "sub"),
        vec![cue(0.0, 0.5, "1"), cue(0.5, 1.5, "2")]
    );

    let mut s = session(&items);
    run(&mut s, ripple("sub", TrimEdge::End, -45, &[], &[]));
    assert_eq!(
        cues_of(&s, "sub"),
        vec![cue(0.0, 1.0, "0"), cue(1.0, 1.5, "1")]
    );

    let mut s = session(&items);
    run(
        &mut s,
        Edit {
            sync: vec!["v1"],
            ..Edit::at(45).on_video("v2", "still")
        }
        .insert(image_source(Some(0), Some(10))),
    );
    assert_eq!(
        cues_of(&s, "sub"),
        vec![cue(0.0, 1.0, "0"), cue(1.0, 1.5, "1")]
    );
    assert_eq!(
        cues_of(&s, "sub-r"),
        vec![cue(0.0, 0.5, "1"), cue(0.5, 1.5, "2")]
    );

    let mut s = session(&[subtitle("sub", "v1", 0, 90, &[(0.0, 0.5)])]);
    run(&mut s, ripple("sub", TrimEdge::Start, 30, &[], &[]));
    assert!(
        cues_of(&s, "sub").is_empty(),
        "a trim past every cue leaves none"
    );
}

fn lottie_source(duration: Option<f64>) -> EditSource {
    EditSource {
        media_id: "ml".into(),
        kind: EditSourceKind::Lottie,
        source_in: Some(0),
        source_out: Some(48),
        source_fps: Some(24.0),
        source_duration: duration,
        source_size: Some((400.0, 300.0)),
        has_audio: false,
    }
}

#[test]
fn a_lottie_source_inserts_the_whole_animation_looping() {
    let mut s = session(&[image("x", "v1", 0, 100)]);
    run(
        &mut s,
        Edit::at(100)
            .on_video("v1", "lot")
            .insert(lottie_source(Some(96.0))),
    );
    assert_eq!(spans(&s, "v1"), vec![at("x", 0, 100), at("lot", 100, 160)]);
    let layer = s.project().timeline.layers.iter().find(|l| l.id == "lot");
    match layer.map(|l| (&l.content, l.source_size)) {
        Some((Content::Lottie { media_id, timing }, size)) => {
            assert_eq!(media_id, "ml");
            assert_eq!(size, Some((400.0, 300.0)));
            assert_eq!(
                timing,
                &LottieTiming {
                    total_frames: 96.0,
                    frame_rate: 24.0,
                    speed: 1.0,
                    looped: true,
                    reversed: false,
                    loop_mode: LoopMode::Loop,
                    segment_start: None,
                    segment_end: None,
                }
            );
        }
        other => panic!("`lot` is not a Lottie: {other:?}"),
    }

    let lottie = |s: &Session, id: &str| match s
        .project()
        .timeline
        .layers
        .iter()
        .find(|l| l.id == id)
        .map(|l| &l.content)
    {
        Some(Content::Lottie { timing, .. }) => *timing,
        other => panic!("`{id}` is not a Lottie: {other:?}"),
    };
    // Fit to fill plays the animation at the speed that fits two seconds of it into one.
    let mut s = session(&[]);
    let fill = Edit {
        record_out: Some(130),
        fit: Some(FitMode::FitToFill),
        ..Edit::at(100).on_video("v1", "lot")
    };
    run(&mut s, fill.insert(lottie_source(Some(96.0))));
    assert_eq!(spans(&s, "v1"), vec![at("lot", 100, 130)]);
    assert_eq!(lottie(&s, "lot").speed, 2.0);
    // Without a source rate the range and the animation both count at the timeline rate.
    let mut s = session(&[]);
    let unrated = EditSource {
        source_fps: None,
        ..lottie_source(Some(96.0))
    };
    run(&mut s, Edit::at(0).on_video("v1", "lot").insert(unrated));
    assert_eq!(spans(&s, "v1"), vec![at("lot", 0, 48)]);
    assert_eq!(lottie(&s, "lot").frame_rate, 30.0);

    let mut s = session(&[]);
    refuse(
        &mut s,
        Edit::at(0)
            .on_video("v1", "lot")
            .insert(lottie_source(None)),
    );
    let audio_only = Edit {
        audio: Some(("a1", "lot")),
        ..Edit::at(0)
    };
    refuse(&mut s, audio_only.insert(lottie_source(Some(96.0))));
}

// ---------------------------------------------------------------------------
// Speed curves and reversed audio
// ---------------------------------------------------------------------------

/// A muted video clip with a speed curve, as the UI saves one: the curve's keys end at the
/// clip's length and `speed` holds its average.
struct CurveClip {
    id: &'static str,
    from: i64,
    frames: i64,
    source_start: i64,
    source_end: i64,
    source_fps: f64,
    length: i64,
    speed: f64,
    offset: Option<(i64, i64)>,
    keys: &'static str,
}

impl CurveClip {
    fn json(&self, track: &str) -> String {
        let offset = self.offset.map_or(String::new(), |(num, den)| {
            format!(r#", "sourceFrameOffset": {{"num": {num}, "den": {den}}}"#)
        });
        format!(
            r#"{{"id": "{}", "trackId": "{track}", "from": {}, "durationInFrames": {},
                "type": "video", "mediaId": "mv", "sourceWidth": 1280, "sourceHeight": 720,
                "sourceStart": {}, "sourceEnd": {}, "sourceFps": {}, "sourceDuration": {},
                "speed": {}, "embeddedAudioMuted": true, "speedCurve": {{"keys": {}}}{offset}}}"#,
            self.id,
            self.from,
            self.frames,
            self.source_start,
            self.source_end,
            self.source_fps,
            self.length,
            self.speed,
            self.keys
        )
    }
}

/// A linear ramp from 2x to 0.5x over the first ten frames, at the timeline rate.
const RAMP: CurveClip = CurveClip {
    id: "c",
    from: 0,
    frames: 60,
    source_start: 100,
    source_end: 155,
    source_fps: 30.0,
    length: 600,
    speed: 0.625,
    offset: None,
    keys: r#"[{"frame": 0, "speed": 2}, {"frame": 10, "speed": 0.5}, {"frame": 60, "speed": 0.5}]"#,
};

/// A smooth ramp from 0.5x to 3x over 40 frames of 23.976 fps media on a 30 fps timeline, from
/// a third of a source frame in.
const EASED: CurveClip = CurveClip {
    id: "c",
    from: 0,
    frames: 90,
    source_start: 1234,
    source_end: 1400,
    source_fps: 24000.0 / 1001.0,
    length: 5000,
    speed: 2.4444444444444446,
    offset: Some((1, 3)),
    keys: r#"[{"frame": 0, "speed": 0.5, "ease": "smooth"}, {"frame": 40, "speed": 3}, {"frame": 90, "speed": 3}]"#,
};

/// An ease-in from 1.25x down to 0.37x after a held start, 60 fps media on a 29.97 fps timeline.
const EASE_IN: CurveClip = CurveClip {
    id: "c",
    from: 0,
    frames: 80,
    source_start: 50,
    source_end: 300,
    source_fps: 60.0,
    length: 400,
    speed: 0.9566666666666668,
    offset: None,
    keys: r#"[{"frame": 0, "speed": 1.25}, {"frame": 20, "speed": 1.25, "ease": "ease-in"},
        {"frame": 70, "speed": 0.37}, {"frame": 80, "speed": 0.37}]"#,
};

const FPS_2997: f64 = 30000.0 / 1001.0;

fn curve_session(clip: &CurveClip, fps: f64, more: &[String]) -> Session {
    let mut items = vec![clip.json("v1")];
    items.extend_from_slice(more);
    Session::from_json(&doc_at(&items, "", fps), 1).expect("test project parses")
}

/// A key as `(frame, speed, ease, (offset, length, from, to))`.
type CurveKey = (i64, f64, Option<&'static str>, Option<(i64, i64, f64, f64)>);

/// The timing fields the UI stores for a video clip.
#[derive(Debug, PartialEq)]
struct UiTiming {
    source_start: f64,
    source_end: Option<f64>,
    offset: Option<(i64, i64)>,
    speed: f64,
    keys: Option<Vec<CurveKey>>,
    frames: i64,
}

fn ease_name(ease: Ease) -> &'static str {
    match ease {
        Ease::Linear => "linear",
        Ease::Smooth => "smooth",
        Ease::EaseIn => "ease-in",
        Ease::EaseOut => "ease-out",
    }
}

fn ui_timing(s: &Session, id: &str) -> UiTiming {
    let c = clip(s, id);
    let t = &c.timing;
    UiTiming {
        source_start: t.source_start.unwrap_or(0.0),
        source_end: t.source_end,
        offset: t.remainder.map(|r| (r.num, r.den)),
        speed: t.speed.unwrap_or(1.0),
        keys: t.speed_curve.as_ref().map(|curve| {
            curve
                .keys
                .iter()
                .map(|k| {
                    (
                        k.frame,
                        k.speed,
                        k.ease.map(ease_name),
                        k.ease_slice.map(|s| (s.offset, s.length, s.from, s.to)),
                    )
                })
                .collect()
        }),
        frames: c.duration_in_frames as i64,
    }
}

/// The source frame each frame of video `id` shows, by the clip's own mapping (no media clamp).
fn curve_frames(s: &Session, id: &str) -> Vec<i64> {
    let c = clip(s, id);
    let rate = to_rate(s.project().fps);
    (0..c.duration_in_frames as i64)
        .map(|k| clip_source_position(&c.timing, k, rate).frame)
        .collect()
}

/// Runs `cmd` on `clip` and checks every resulting clip against the timing the editor gave it
/// before the session owned these edits (values from its `trimClipTiming`, `splitClipTiming` and
/// `clampTrimExtension` for the same clip), and that each piece shows the frames it showed.
fn matches_the_editor(
    clip: &CurveClip,
    fps: f64,
    cmd: Command,
    want: &[(&str, std::ops::Range<i64>, UiTiming)],
) {
    let mut s = curve_session(clip, fps, &[]);
    let before = curve_frames(&s, clip.id);
    run(&mut s, cmd);
    for (id, kept, timing) in want {
        assert_eq!(&ui_timing(&s, id), timing, "`{id}` after the edit");
        let after = curve_frames(&s, id);
        let (shown, was) = if kept.start < 0 {
            // A head extension: the old frames follow the revealed ones.
            let revealed = (-kept.start) as usize;
            (&after[revealed..], &before[..])
        } else if kept.end > before.len() as i64 {
            // A tail extension: the old frames come first.
            (&after[..before.len()], &before[..])
        } else {
            (&after[..], &before[kept.start as usize..kept.end as usize])
        };
        assert_eq!(shown, was, "`{id}` shows the frames it showed");
    }
}

#[test]
fn ripple_trims_of_a_linear_ramp_cut_and_grow_the_curve_as_the_editor_did() {
    let t = |start, end, offset, speed, keys: Vec<CurveKey>, frames| UiTiming {
        source_start: start,
        source_end: Some(end),
        offset,
        speed,
        keys: Some(keys),
        frames,
    };
    let start = |d| ripple("c", TrimEdge::Start, d, &[], &[]);
    let end = |d| ripple("c", TrimEdge::End, d, &[], &[]);
    let cases = [
        (
            start(5),
            5..60,
            t(
                108.0,
                155.0,
                Some((1, 8)),
                0.5340909090909091,
                vec![
                    (0, 1.25, None, None),
                    (5, 0.5, None, None),
                    (55, 0.5, None, None),
                ],
                55,
            ),
        ),
        (
            start(3),
            3..60,
            t(
                105.0,
                155.0,
                Some((13, 40)),
                0.5644736842105262,
                vec![
                    (0, 1.55, None, None),
                    (7, 0.5, None, None),
                    (57, 0.5, None, None),
                ],
                57,
            ),
        ),
        (
            start(-10),
            -10..60,
            t(
                80.0,
                155.0,
                None,
                0.8214285714285714,
                vec![
                    (0, 2.0, None, None),
                    (10, 2.0, None, None),
                    (20, 0.5, None, None),
                    (70, 0.5, None, None),
                ],
                70,
            ),
        ),
        // The editor reveals at most the 100 source frames before the clip, at 2x: 50 frames.
        (
            start(-80),
            -50..60,
            t(
                0.0,
                155.0,
                None,
                1.25,
                vec![
                    (0, 2.0, None, None),
                    (50, 2.0, None, None),
                    (60, 0.5, None, None),
                    (110, 0.5, None, None),
                ],
                110,
            ),
        ),
        (
            end(-10),
            0..50,
            t(
                100.0,
                132.0,
                None,
                0.65,
                vec![
                    (0, 2.0, None, None),
                    (10, 0.5, None, None),
                    (50, 0.5, None, None),
                ],
                50,
            ),
        ),
        (
            end(-55),
            0..5,
            t(
                100.0,
                108.0,
                None,
                1.625,
                vec![(0, 2.0, None, None), (5, 1.25, None, None)],
                5,
            ),
        ),
        (
            end(10),
            0..70,
            t(
                100.0,
                142.0,
                None,
                0.6071428571428571,
                vec![
                    (0, 2.0, None, None),
                    (10, 0.5, None, None),
                    (60, 0.5, None, None),
                    (70, 0.5, None, None),
                ],
                70,
            ),
        ),
        // The 462.5 source frames after the clip last 925 frames at its last speed.
        (
            end(9999),
            0..985,
            t(
                100.0,
                600.0,
                None,
                0.5076142131979695,
                vec![
                    (0, 2.0, None, None),
                    (10, 0.5, None, None),
                    (60, 0.5, None, None),
                    (985, 0.5, None, None),
                ],
                985,
            ),
        ),
    ];
    for (cmd, kept, timing) in cases {
        matches_the_editor(&RAMP, FPS, cmd, &[("c", kept, timing)]);
    }
}

#[test]
fn ripple_trims_of_eased_ramps_keep_slices_of_the_ease_as_the_editor_did() {
    let start = |d| ripple("c", TrimEdge::Start, d, &[], &[]);
    let end = |d| ripple("c", TrimEdge::End, d, &[], &[]);
    let eased = [
        (
            start(17),
            17..90,
            UiTiming {
                source_start: 1245.0,
                source_end: Some(1400.0),
                offset: Some((184109, 192192)),
                speed: 2.8144480415239723,
                keys: Some(vec![
                    (0, 1.470859375, Some("smooth"), Some((17, 40, 0.5, 3.0))),
                    (23, 3.0, None, None),
                    (73, 3.0, None, None),
                ]),
                frames: 73,
            },
        ),
        (
            start(-20),
            -20..90,
            UiTiming {
                source_start: 1226.0,
                source_end: Some(1400.0),
                offset: Some((1025, 3003)),
                speed: 2.090909090909091,
                keys: Some(vec![
                    (0, 0.5, None, None),
                    (20, 0.5, Some("smooth"), None),
                    (60, 3.0, None, None),
                    (110, 3.0, None, None),
                ]),
                frames: 110,
            },
        ),
        (
            start(-9999),
            -3088..90,
            UiTiming {
                source_start: 0.0,
                source_end: Some(1400.0),
                offset: Some((1103, 3003)),
                speed: 0.5550660792951542,
                keys: Some(vec![
                    (0, 0.5, None, None),
                    (3088, 0.5, Some("smooth"), None),
                    (3128, 3.0, None, None),
                    (3178, 3.0, None, None),
                ]),
                frames: 3178,
            },
        ),
        (
            end(-60),
            0..30,
            UiTiming {
                source_start: 1234.0,
                source_end: Some(1267.0),
                offset: Some((1, 3)),
                speed: 1.37890625,
                keys: Some(vec![
                    (0, 0.5, Some("smooth"), Some((0, 40, 0.5, 3.0))),
                    (30, 2.609375, None, None),
                ]),
                frames: 30,
            },
        ),
        (
            end(15),
            0..105,
            UiTiming {
                source_start: 1234.0,
                source_end: Some(1446.0),
                offset: Some((1, 3)),
                speed: 2.5238095238095237,
                keys: Some(vec![
                    (0, 0.5, Some("smooth"), None),
                    (40, 3.0, None, None),
                    (90, 3.0, None, None),
                    (105, 3.0, None, None),
                ]),
                frames: 105,
            },
        ),
    ];
    for (cmd, kept, timing) in eased {
        matches_the_editor(&EASED, FPS, cmd, &[("c", kept, timing)]);
    }
    let ease_in = [
        (
            start(33),
            33..80,
            UiTiming {
                source_start: 132.0,
                source_end: Some(300.0),
                offset: Some((6227041, 93750000)),
                speed: 0.7561939290780143,
                keys: Some(vec![
                    (0, 1.190512, Some("ease-in"), Some((13, 50, 1.25, 0.37))),
                    (37, 0.37, None, None),
                    (47, 0.37, None, None),
                ]),
                frames: 47,
            },
        ),
        (
            end(-21),
            0..59,
            UiTiming {
                source_start: 50.0,
                source_end: Some(183.0),
                offset: None,
                speed: 1.1320322711864408,
                keys: Some(vec![
                    (0, 1.25, None, None),
                    (20, 1.25, Some("ease-in"), Some((0, 50, 1.25, 0.37))),
                    (59, 0.714608, None, None),
                ]),
                frames: 59,
            },
        ),
        (
            end(9999),
            0..345,
            UiTiming {
                source_start: 50.0,
                source_end: Some(399.0),
                offset: None,
                speed: 0.5060386473429952,
                keys: Some(vec![
                    (0, 1.25, None, None),
                    (20, 1.25, Some("ease-in"), None),
                    (70, 0.37, None, None),
                    (80, 0.37, None, None),
                    (345, 0.37, None, None),
                ]),
                frames: 345,
            },
        ),
    ];
    for (cmd, kept, timing) in ease_in {
        matches_the_editor(&EASE_IN, FPS_2997, cmd, &[("c", kept, timing)]);
    }
}

#[test]
fn an_insert_splits_speed_curves_as_the_editor_did() {
    let insert = |at| {
        Edit::at(at)
            .on_video("v1", "new")
            .insert(image_source(Some(0), Some(10)))
    };
    matches_the_editor(
        &RAMP,
        FPS,
        insert(7),
        &[
            (
                "c",
                0..7,
                UiTiming {
                    source_start: 100.0,
                    source_end: Some(110.0),
                    offset: None,
                    speed: 1.4749999999999999,
                    keys: Some(vec![(0, 2.0, None, None), (7, 0.95, None, None)]),
                    frames: 7,
                },
            ),
            (
                "c-r",
                7..60,
                UiTiming {
                    source_start: 110.0,
                    source_end: Some(155.0),
                    offset: Some((13, 40)),
                    speed: 0.5127358490566037,
                    keys: Some(vec![
                        (0, 0.95, None, None),
                        (3, 0.5, None, None),
                        (53, 0.5, None, None),
                    ]),
                    frames: 53,
                },
            ),
        ],
    );
    matches_the_editor(
        &EASED,
        FPS,
        insert(25),
        &[
            (
                "c",
                0..25,
                UiTiming {
                    source_start: 1234.0,
                    source_end: Some(1257.0),
                    offset: Some((1, 3)),
                    speed: 1.17138671875,
                    keys: Some(vec![
                        (0, 0.5, Some("smooth"), Some((0, 40, 0.5, 3.0))),
                        (25, 2.208984375, None, None),
                    ]),
                    frames: 25,
                },
            ),
            (
                "c-r",
                25..90,
                UiTiming {
                    source_start: 1257.0,
                    source_end: Some(1400.0),
                    offset: Some((141773, 192192)),
                    speed: 2.93408203125,
                    keys: Some(vec![
                        (0, 2.208984375, Some("smooth"), Some((25, 40, 0.5, 3.0))),
                        (15, 3.0, None, None),
                        (65, 3.0, None, None),
                    ]),
                    frames: 65,
                },
            ),
        ],
    );
    matches_the_editor(
        &EASE_IN,
        FPS_2997,
        insert(44),
        &[
            (
                "c",
                0..44,
                UiTiming {
                    source_start: 50.0,
                    source_end: Some(156.0),
                    offset: None,
                    speed: 1.213136,
                    keys: Some(vec![
                        (0, 1.25, None, None),
                        (20, 1.25, Some("ease-in"), Some((0, 50, 1.25, 0.37))),
                        (44, 1.047248, None, None),
                    ]),
                    frames: 44,
                },
            ),
            (
                "c-r",
                44..80,
                UiTiming {
                    source_start: 156.0,
                    source_end: Some(300.0),
                    offset: Some((6740031, 7812500)),
                    speed: 0.6432041481481482,
                    keys: Some(vec![
                        (0, 1.047248, Some("ease-in"), Some((24, 50, 1.25, 0.37))),
                        (26, 0.37, None, None),
                        (36, 0.37, None, None),
                    ]),
                    frames: 36,
                },
            ),
        ],
    );
}

#[test]
fn a_curve_cut_to_a_constant_speed_becomes_a_plain_speed() {
    // Frames 10.. of the ramp run at 0.5x; the UI drops a constant curve for its speed.
    let mut s = curve_session(&RAMP, FPS, &[]);
    let before = curve_frames(&s, "c");
    run(&mut s, ripple("c", TrimEdge::Start, 20, &[], &[]));
    let t = ui_timing(&s, "c");
    assert_eq!((t.keys, t.speed, t.offset), (None, 0.5, Some((1, 2))));
    assert_eq!(curve_frames(&s, "c"), before[20..]);
    let layer = s.project().timeline.layers.iter().find(|l| l.id == "c");
    match layer.map(|l| &l.content) {
        Some(Content::Video { embedded_audio, .. }) => assert_eq!(embedded_audio.speed, 0.5),
        other => panic!("`c` is not a video: {other:?}"),
    }
}

#[test]
fn roll_slide_and_overwrite_keep_the_frames_of_speed_curve_clips() {
    let left = CurveClip { frames: 60, ..RAMP };
    let right = CurveClip {
        id: "d",
        from: 60,
        source_start: 300,
        source_end: 400,
        ..EASED
    };
    let pair = || curve_session(&left, FPS, &[right.json("v1")]);
    for delta in [-17, 9] {
        let mut s = pair();
        let (c, d) = (curve_frames(&s, "c"), curve_frames(&s, "d"));
        run(&mut s, roll("c", "d", delta, &[]));
        let (c2, d2) = (curve_frames(&s, "c"), curve_frames(&s, "d"));
        if delta < 0 {
            assert_eq!(c2, c[..(60 + delta) as usize]);
            assert_eq!(d2[(-delta) as usize..], d[..]);
        } else {
            assert_eq!(c2[..60], c[..]);
            assert_eq!(d2, d[delta as usize..]);
        }
    }

    // A clip slid between the two: its neighbours absorb the move.
    let mid = image("m", "v1", 60, 20);
    let shifted = CurveClip { from: 80, ..right };
    let mut s = curve_session(&left, FPS, &[mid, shifted.json("v1")]);
    let (c, d) = (curve_frames(&s, "c"), curve_frames(&s, "d"));
    run(&mut s, slide("m", -12, &[]));
    assert_eq!(curve_frames(&s, "c"), c[..48]);
    assert_eq!(curve_frames(&s, "d")[12..], d[..]);

    // An overwrite inside a curve clip leaves a head and a tail that show what they showed.
    let mut s = curve_session(&left, FPS, &[]);
    let c = curve_frames(&s, "c");
    let over = Edit {
        record_out: Some(30),
        ..Edit::at(4).on_video("v1", "new")
    };
    run(&mut s, over.overwrite(image_source(Some(0), Some(26))));
    assert_eq!(
        spans(&s, "v1"),
        vec![at("c", 0, 4), at("new", 4, 30), at("c-r", 30, 60)]
    );
    assert_eq!(curve_frames(&s, "c"), c[..4]);
    assert_eq!(curve_frames(&s, "c-r"), c[30..]);
}

#[test]
fn slip_moves_a_speed_curve_clip_over_its_media_and_keeps_the_curve() {
    let mut s = curve_session(&RAMP, FPS, &[]);
    let before = curve_frames(&s, "c");
    let keys = ui_timing(&s, "c").keys;
    run(&mut s, slip("c", 7, &[]));
    let t = ui_timing(&s, "c");
    assert_eq!(
        (t.source_start, t.source_end, t.keys),
        (107.0, Some(162.0), keys)
    );
    let moved: Vec<i64> = before.iter().map(|f| f + 7).collect();
    assert_eq!(curve_frames(&s, "c"), moved);
    // The last frame (source 137.5 + 7) may reach frame 599 of the 600 the media has.
    run(&mut s, slip("c", 10_000, &[]));
    assert_eq!(curve_frames(&s, "c").last(), Some(&599));
    run(&mut s, slip("c", -10_000, &[]));
    assert_eq!(curve_frames(&s, "c").first(), Some(&0));
}

fn reversed_audio(id: &str, track: &str, from: i64, frames: i64, source_start: i64) -> String {
    format!(
        r#"{{"id": "{id}", "trackId": "{track}", "from": {from}, "durationInFrames": {frames},
            "type": "audio", "mediaId": "mv", "sourceStart": {source_start}, "sourceFps": 48,
            "speed": 1.5, "isReversed": true}}"#
    )
}

/// The source position under the start of each frame of audio item `id`: a reversed item plays
/// its window from the top down.
fn played(s: &Session, id: &str) -> Vec<(i64, f64)> {
    let a = audio_item(s, id);
    let step = a.speed * a.source_fps.unwrap_or(FPS) / FPS;
    (0..a.duration_in_frames)
        .map(|k| {
            let offset = if a.is_reversed {
                (a.duration_in_frames - k) as f64 * step
            } else {
                k as f64 * step
            };
            (a.from + k, a.source_start_exact + offset)
        })
        .collect()
}

fn same_sound(after: &[(i64, f64)], before: &[(i64, f64)]) {
    assert_eq!(after.len(), before.len());
    for (a, b) in after.iter().zip(before) {
        assert!((a.1 - b.1).abs() < 1e-9, "{a:?} vs {b:?}");
    }
}

#[test]
fn trims_of_a_reversed_audio_item_keep_the_sound_under_each_frame() {
    let item = || reversed_audio("r", "a1", 0, 100, 960);
    // A head trim only shortens the window's top; a tail trim moves its bottom.
    let mut s = session(&[item()]);
    let before = played(&s, "r");
    run(&mut s, ripple("r", TrimEdge::Start, 10, &[], &[]));
    assert_eq!(audio_item(&s, "r").source_start_exact, 960.0);
    same_sound(&played(&s, "r"), &before[10..]);

    let mut s = session(&[item()]);
    run(&mut s, ripple("r", TrimEdge::End, -10, &[], &[]));
    assert_eq!(audio_item(&s, "r").source_start_exact, 984.0);
    same_sound(&played(&s, "r"), &before[..90]);

    // A tail extension reveals the media before the window, down to source frame 0.
    let mut s = session(&[item()]);
    run(&mut s, ripple("r", TrimEdge::End, 1000, &[], &[]));
    assert_eq!(spans(&s, "a1"), vec![at("r", 0, 500)]);
    assert_eq!(audio_item(&s, "r").source_start_exact, 0.0);
    same_sound(&played(&s, "r")[..100], &before);

    // A head extension reveals the media after it, as far as the media goes.
    let mut s = session(&[item()]);
    let mut grow = ripple("r", TrimEdge::Start, -1000, &[], &[]);
    if let Command::RippleTrim {
        media_durations, ..
    } = &mut grow
    {
        media_durations.insert("mv".into(), 1500.0);
    }
    run(&mut s, grow);
    // 300 source frames remain after the window: 125 frames at 2.4 source frames each.
    assert_eq!(spans(&s, "a1"), vec![at("r", 0, 225)]);
    same_sound(&played(&s, "r")[125..], &before);

    // A cut gives the left piece the window's top and the right piece its bottom.
    let mut s = session(&[item()]);
    let cut = Edit {
        sync: vec!["a1"],
        ..Edit::at(40).on_video("v1", "new")
    };
    run(&mut s, cut.insert(image_source(Some(0), Some(10))));
    assert_eq!(spans(&s, "a1"), vec![at("r", 0, 40), at("r-r", 50, 110)]);
    same_sound(&played(&s, "r"), &before[..40]);
    same_sound(&played(&s, "r-r"), &before[40..]);
    assert_eq!(audio_item(&s, "r-r").source_start_exact, 960.0);
}

#[test]
fn roll_and_slip_of_reversed_audio_keep_the_sound_under_each_frame() {
    let mut s = session(&[
        reversed_audio("l", "a1", 0, 100, 960),
        reversed_audio("r", "a1", 100, 100, 2000),
    ]);
    let (l, r) = (played(&s, "l"), played(&s, "r"));
    run(&mut s, roll("l", "r", -30, &[]));
    same_sound(&played(&s, "l"), &l[..70]);
    same_sound(&played(&s, "r")[30..], &r);
    run(&mut s, roll("l", "r", 60, &[]));
    same_sound(&played(&s, "l")[..100], &l);
    same_sound(&played(&s, "r"), &r[30..]);

    let mut s = session(&[reversed_audio("r", "a1", 0, 100, 960)]);
    let before = played(&s, "r");
    run(&mut s, slip("r", 48, &[]));
    let later: Vec<(i64, f64)> = before.iter().map(|(f, p)| (*f, p + 48.0)).collect();
    same_sound(&played(&s, "r"), &later);
}

// ---------------------------------------------------------------------------
// Transition repair: handles, rejoined clips, clip types and what an edit reports
// ---------------------------------------------------------------------------

/// A video on `v1` with the stored source fields the transition repair reads.
fn handled_video(
    id: &str,
    from: i64,
    frames: i64,
    source: (i64, Option<i64>, i64),
    fps: f64,
    speed: f64,
) -> String {
    let (start, end, length) = source;
    let end = end.map_or(String::new(), |end| format!(r#", "sourceEnd": {end}"#));
    format!(
        r#"{{"id": "{id}", "trackId": "v1", "from": {from}, "durationInFrames": {frames},
            "type": "video", "mediaId": "mv", "sourceWidth": 1280, "sourceHeight": 720,
            "sourceStart": {start}, "sourceDuration": {length}, "sourceFps": {fps},
            "speed": {speed}, "embeddedAudioMuted": true{end}}}"#
    )
}

/// A clip on `v1` of the 24 fps, 90-frame composition `inner`, from its frame 12.
fn handled_composition(id: &str, from: i64, frames: i64) -> String {
    format!(
        r#"{{"id": "{id}", "trackId": "v1", "from": {from}, "durationInFrames": {frames},
            "type": "composition", "compositionId": "inner", "compositionWidth": 320,
            "compositionHeight": 180, "sourceStart": 12, "sourceFps": 24, "speed": 1}}"#
    )
}

fn text_clip(id: &str, from: i64, frames: i64) -> String {
    format!(
        r#"{{"id": "{id}", "trackId": "v1", "from": {from}, "durationInFrames": {frames},
            "type": "text", "text": "{id}"}}"#
    )
}

/// A document at `fps` with the crossfade `t` from `a` to `b` on `v1` (`alignment` when given)
/// and the 24 fps, 90-frame composition `inner`.
fn crossfaded(items: &[String], frames: i64, alignment: Option<f64>, fps: f64) -> String {
    let alignment = alignment.map_or(String::new(), |a| format!(r#", "alignment": {a}"#));
    let attachments = format!(
        r#""transitions": [{{"id": "t", "type": "crossfade", "presentation": "fade",
            "timing": "linear", "leftClipId": "a", "rightClipId": "b", "trackId": "v1",
            "durationInFrames": {frames}{alignment}}}], "keyframes": []"#
    );
    doc_at(items, &attachments, fps).replace(
        r#""compositions": []"#,
        r#""compositions": [{"id": "inner", "fps": 24, "width": 320, "height": 180,
            "durationInFrames": 90,
            "tracks": [{"id": "it", "kind": "video", "visible": true, "order": 0, "items": []}],
            "items": [{"id": "leaf", "trackId": "it", "from": 0, "durationInFrames": 90,
                "type": "image", "mediaId": "mi", "sourceWidth": 320, "sourceHeight": 180}],
            "transitions": [], "keyframes": []}]"#,
    )
}

/// Lengthens the still `p` before `a` and `b` by 10 frames, which moves both later as they are,
/// and returns the session with the edit's delta.
fn after_ripple_before(
    items: &[String],
    doc: impl Fn(&[String]) -> String,
) -> (Session, SessionDelta) {
    let mut all = vec![image("p", "v1", 0, 50)];
    all.extend_from_slice(items);
    let mut s = Session::from_json(&doc(&all), 1).expect("test project parses");
    let delta = run(&mut s, ripple("p", TrimEdge::End, 10, &[], &[]));
    (s, delta)
}

#[test]
fn a_transition_shortens_to_the_media_its_clips_have_past_the_cut() {
    let video = handled_video;
    /// `(name, clips)`, the crossfade's alignment, the timeline rate, and the length the
    /// editor's transition repair gave the 40-frame crossfade once the clips moved.
    type Case = ((&'static str, Vec<String>), Option<f64>, f64, f64);
    let cases: [Case; 6] = [
        (
            // 10 frames after `a`, 7 before `b`: a quarter of the crossfade plays before the cut.
            (
                "unequal handles",
                vec![
                    video("a", 50, 100, (0, Some(100), 110), 30.0, 1.0),
                    video("b", 150, 100, (7, Some(107), 1000), 30.0, 1.0),
                ],
            ),
            Some(0.25),
            FPS,
            13.0,
        ),
        (
            // 23.976 fps media at 1.5x on a 29.97 fps timeline: 16 source frames are 13.3
            // timeline frames and 9 are 7.5.
            (
                "rates",
                vec![
                    video("a", 50, 80, (100, Some(196), 212), 24000.0 / 1001.0, 1.5),
                    video("b", 130, 80, (9, Some(105), 5000), 24000.0 / 1001.0, 1.5),
                ],
            ),
            Some(0.6),
            FPS_2997,
            13.0,
        ),
        (
            // `b` starts at frame 12 of a 24 fps composition: 15 timeline frames before it.
            (
                "composition head",
                vec![
                    video("a", 50, 100, (0, Some(100), 1000), 30.0, 1.0),
                    handled_composition("b", 150, 40),
                ],
            ),
            None,
            FPS,
            31.0,
        ),
        (
            // `a` reaches composition frame 76 of 90: 14 frames, 17.5 timeline frames, after it.
            (
                "composition tail",
                vec![
                    handled_composition("a", 50, 80),
                    video("b", 130, 100, (0, Some(100), 1000), 30.0, 1.0),
                ],
            ),
            Some(0.0),
            FPS,
            17.0,
        ),
        (
            // No media after `a`, so all of the crossfade plays before the cut, in `b`'s head.
            (
                "all before the cut",
                vec![
                    video("a", 50, 100, (0, Some(100), 100), 30.0, 1.0),
                    video("b", 150, 100, (20, Some(120), 1000), 30.0, 1.0),
                ],
            ),
            Some(1.0),
            FPS,
            20.0,
        ),
        (
            // A ramped clip's handle runs at its average speed: 5 source frames at 0.625x.
            (
                "speed curve",
                vec![
                    CurveClip {
                        id: "a",
                        from: 50,
                        length: 160,
                        ..RAMP
                    }
                    .json("v1"),
                    image("b", "v1", 110, 100),
                ],
            ),
            None,
            FPS,
            16.0,
        ),
    ];
    for ((name, items), alignment, fps, frames) in cases {
        let (s, _) = after_ripple_before(&items, |all| crossfaded(all, 40, alignment, fps));
        assert_eq!(
            transitions_of(&s),
            vec![joined("t", "a", "b", frames)],
            "{name}"
        );
    }
}

#[test]
fn a_transition_goes_when_its_clips_have_no_media_past_the_cut() {
    // `a` ends where its media does: a centred crossfade has no frame after the cut to play.
    let no_tail = [
        handled_video("a", 50, 100, (0, Some(100), 100), 30.0, 1.0),
        handled_video("b", 150, 100, (50, Some(150), 1000), 30.0, 1.0),
    ];
    let (s, _) = after_ripple_before(&no_tail, |all| crossfaded(all, 40, None, FPS));
    assert!(transitions_of(&s).is_empty());
    // A video without `sourceEnd` counts as ending at `sourceDuration`, as the editor read it.
    let no_end = [
        handled_video("a", 50, 100, (0, None, 1000), 30.0, 1.0),
        handled_video("b", 150, 100, (50, Some(150), 1000), 30.0, 1.0),
    ];
    let (s, _) = after_ripple_before(&no_end, |all| crossfaded(all, 10, None, FPS));
    assert!(transitions_of(&s).is_empty());
}

/// Overwrites `[from, from + 100)` of `v1` with a 100-frame still or Lottie `n`.
fn overwrite_with(from: i64, source: EditSource) -> Command {
    Edit {
        record_out: Some(from + 100),
        ..Edit::at(from).on_video("v1", "n")
    }
    .overwrite(source)
}

/// 80 frames of a 24 fps Lottie: 100 timeline frames.
fn lottie_100() -> EditSource {
    EditSource {
        source_out: Some(80),
        ..lottie_source(Some(100.0))
    }
}

fn three_stills() -> Vec<String> {
    vec![
        image("a", "v1", 0, 100),
        image("b", "v1", 100, 100),
        image("c", "v1", 200, 100),
    ]
}

#[test]
fn a_transition_moves_to_the_clip_that_takes_the_place_of_its_gone_clip() {
    let fresh =
        || Session::from_json(&crossfaded(&three_stills(), 10, None, FPS), 1).expect("parse");
    let mut s = fresh();
    run(&mut s, overwrite_with(100, image_source(Some(0), None)));
    assert_eq!(transitions_of(&s), vec![joined("t", "a", "n", 10.0)]);

    let mut s = fresh();
    run(&mut s, overwrite_with(0, image_source(Some(0), None)));
    assert_eq!(transitions_of(&s), vec![joined("t", "n", "b", 10.0)]);

    // A Lottie cannot hold a transition, so nothing takes `b`'s place.
    let mut s = fresh();
    run(&mut s, overwrite_with(100, lottie_100()));
    assert!(transitions_of(&s).is_empty());
}

#[test]
fn replacement_transitions_respect_available_media() {
    let fresh =
        || Session::from_json(&crossfaded(&three_stills(), 10, None, FPS), 1).expect("parse");
    let mut s = fresh();
    let delta = run(&mut s, overwrite_with(0, video_source(900, 1000, FPS)));
    assert!(transitions_of(&s).is_empty());
    assert_eq!(
        delta.transition_breakages[0].reason,
        TransitionBreakageReason::InsufficientHandle
    );

    let mut s = fresh();
    run(&mut s, overwrite_with(0, video_source(898, 998, FPS)));
    assert_eq!(transitions_of(&s), vec![joined("t", "n", "b", 4.0)]);
}

#[test]
fn deleting_the_middle_clip_leaves_one_transition_at_the_new_cut() {
    let mut s = Session::from_json(
        &doc(
            &three_stills(),
            &attachments(&[("ab", "a", "b", 10), ("bc", "b", "c", 8)], &[]),
        ),
        1,
    )
    .expect("parse");
    let delta = run(
        &mut s,
        Command::RippleDeleteItems {
            composition_id: None,
            item_ids: strings(&["b"]),
            sync_locked_track_ids: vec![],
            locked_track_ids: vec![],
            linked_selection: true,
        },
    );
    assert_eq!(transitions_of(&s), vec![joined("ab", "a", "c", 10.0)]);
    assert_eq!(delta.transition_breakages.len(), 1);
    assert_eq!(delta.transition_breakages[0].transition_id, "bc");
}

#[test]
fn a_transition_on_a_clip_that_cannot_hold_one_goes_once_an_edit_touches_it() {
    let items = [text_clip("a", 0, 100), image("b", "v1", 100, 100)];
    let mut s = Session::from_json(&crossfaded(&items, 10, None, FPS), 1).expect("parse");
    run(&mut s, ripple("a", TrimEdge::End, 10, &[], &[]));
    assert_eq!(spans(&s, "v1"), vec![at("a", 0, 110), at("b", 110, 210)]);
    assert!(transitions_of(&s).is_empty());
}

fn broke(
    reason: TransitionBreakageReason,
    message: &str,
    clips: &[&str],
) -> Vec<TransitionBreakage> {
    vec![TransitionBreakage {
        transition_id: "t".into(),
        reason,
        message: message.into(),
        affected_clip_ids: clips.iter().map(|c| (*c).to_owned()).collect(),
    }]
}

#[test]
fn an_edit_reports_each_transition_it_removes_with_the_editors_reason() {
    use TransitionBreakageReason as R;
    let both = ["a", "b"];

    let mut s = Session::from_json(&crossfaded(&three_stills(), 10, None, FPS), 1).expect("parse");
    let delta = run(
        &mut s,
        Edit::at(100)
            .on_video("v1", "n")
            .insert(image_source(Some(0), Some(10))),
    );
    let not_adjacent = broke(
        R::NotAdjacent,
        "Transition removed: clips no longer meet at the cut",
        &both,
    );
    assert_eq!(delta.transition_breakages, not_adjacent);
    // Only the edit reports it: its undo puts the transition back and reports nothing.
    assert!(s.undo(None).expect("undo").transition_breakages.is_empty());
    assert_eq!(transitions_of(&s), vec![joined("t", "a", "b", 10.0)]);

    let mut s = Session::from_json(&crossfaded(&three_stills(), 10, None, FPS), 1).expect("parse");
    let delta = run(&mut s, overwrite_with(100, lottie_100()));
    assert_eq!(
        delta.transition_breakages,
        broke(R::ClipDeleted, "Transition removed: clip deleted", &["b"])
    );

    let no_tail = [
        handled_video("a", 50, 100, (0, Some(100), 100), 30.0, 1.0),
        handled_video("b", 150, 100, (50, Some(150), 1000), 30.0, 1.0),
    ];
    let (_, delta) = after_ripple_before(&no_tail, |all| crossfaded(all, 40, None, FPS));
    let no_handle = broke(
        R::InsufficientHandle,
        "Transition removed: clips do not have enough handle for any duration",
        &both,
    );
    assert_eq!(delta.transition_breakages, no_handle);

    // A one-frame clip leaves no frame for any length.
    let stills = [image("a", "v1", 0, 100), image("b", "v1", 100, 100)];
    let mut s = Session::from_json(&crossfaded(&stills, 10, None, FPS), 1).expect("parse");
    let delta = run(&mut s, ripple("b", TrimEdge::End, -99, &[], &[]));
    assert_eq!(delta.transition_breakages, no_handle);

    let items = [text_clip("a", 0, 100), image("b", "v1", 100, 100)];
    let mut s = Session::from_json(&crossfaded(&items, 10, None, FPS), 1).expect("parse");
    let delta = run(&mut s, ripple("a", TrimEdge::End, 10, &[], &[]));
    assert_eq!(
        delta.transition_breakages,
        broke(
            R::InvalidType,
            "Transition removed: clip type does not support transitions",
            &both
        )
    );

    // `b` overlaps `a` by 10 frames under a 20-frame crossfade; trimmed to 4 frames it is too
    // short for the 10 frames the overlap allows.
    let overlapped = [image("a", "v1", 0, 100), image("b", "v1", 90, 60)];
    let mut s = Session::from_json(&crossfaded(&overlapped, 20, None, FPS), 1).expect("parse");
    let delta = run(&mut s, ripple("b", TrimEdge::Start, 56, &[], &[]));
    assert_eq!(spans(&s, "v1"), vec![at("a", 0, 100), at("b", 90, 94)]);
    assert_eq!(
        delta.transition_breakages,
        broke(
            R::InvalidDuration,
            "Transition removed: legacy overlap too small for any transition duration",
            &both
        )
    );
}

#[test]
fn the_delta_names_removed_transitions_in_camel_case_and_omits_an_empty_list() {
    let mut s = Session::from_json(&crossfaded(&three_stills(), 10, None, FPS), 1).expect("parse");
    let delta = run(&mut s, overwrite_with(100, lottie_100()));
    let json = serde_json::to_value(&delta).expect("serialize");
    assert_eq!(
        json["transitionBreakages"],
        serde_json::json!([{
            "transitionId": "t",
            "reason": "clip_deleted",
            "message": "Transition removed: clip deleted",
            "affectedClipIds": ["b"]
        }])
    );
    let undo = serde_json::to_value(s.undo(None).expect("undo")).expect("serialize");
    assert!(undo.get("transitionBreakages").is_none());
}

// ---------------------------------------------------------------------------
// Slide: through edits, transitions and keyframes
// ---------------------------------------------------------------------------

/// A video on `track` of media `mv` with stored `sourceStart`, `sourceEnd` and a 1000-frame
/// `sourceDuration`, at `fps` and `speed`.
fn take(
    id: &str,
    track: &str,
    from: i64,
    frames: i64,
    source: (f64, f64),
    fps: f64,
    speed: f64,
) -> String {
    let (start, end) = source;
    format!(
        r#"{{"id": "{id}", "trackId": "{track}", "from": {from}, "durationInFrames": {frames},
            "type": "video", "mediaId": "mv", "sourceWidth": 1280, "sourceHeight": 720,
            "sourceStart": {start}, "sourceEnd": {end}, "sourceDuration": 1000,
            "sourceFps": {fps}, "speed": {speed}, "embeddedAudioMuted": true}}"#
    )
}

/// Three pieces of one 30 fps take on `v1`, as the editor's razor cuts a clip of source frames
/// 100..350 at frames 100 and 150: `l` shows source frames 100..200, `m` 200..250 and `r` 250..350.
fn three_pieces() -> Vec<String> {
    vec![
        take("l", "v1", 0, 100, (100.0, 200.0), 30.0, 1.0),
        take("m", "v1", 100, 50, (200.0, 250.0), 30.0, 1.0),
        take("r", "v1", 150, 100, (250.0, 350.0), 30.0, 1.0),
    ]
}

fn slide_of_origins(item: &str, delta: i64, linked: &[&str], origins: &[(&str, &str)]) -> Command {
    let Command::SlideTrim {
        composition_id,
        item_id,
        delta,
        linked_item_ids,
        locked_track_ids,
        media_durations,
        ..
    } = slide(item, delta, linked)
    else {
        unreachable!("slide builds a slideTrim");
    };
    Command::SlideTrim {
        composition_id,
        item_id,
        delta,
        linked_item_ids,
        linked_selection: true,
        locked_track_ids,
        media_durations,
        origin_ids: pairs_map(origins),
    }
}

fn source_start(s: &Session, id: &str) -> Option<f64> {
    clip(s, id).timing.source_start
}

/// The picture runs on across both cuts of the slid clip `m`: each clip starts on the source frame
/// after the last one the clip before it shows.
fn runs_on(s: &Session, (l, m, r): (&str, &str, &str)) {
    let spans = spans(s, "v1");
    let start_of = |id: &str| spans.iter().find(|(i, ..)| i == id).expect("clip on v1").1;
    for (before, after) in [(l, m), (m, r)] {
        let cut = start_of(after);
        assert_eq!(
            source_at(s, after, cut),
            source_at(s, before, cut - 1) + 1,
            "`{after}` continues `{before}` at frame {cut}"
        );
    }
}

#[test]
fn a_slide_between_pieces_of_one_take_keeps_the_picture_running() {
    // The source frames `m` slips by, as the editor's slide moved them.
    for (delta, slipped) in [(12, 12.0), (-7, -7.0), (49, 49.0)] {
        let mut s = session(&three_pieces());
        run(&mut s, slide("m", delta, &[]));
        assert_eq!(
            source_start(&s, "m"),
            Some(200.0 + slipped),
            "slide {delta}"
        );
        runs_on(&s, ("l", "m", "r"));
    }

    // The razor's pieces of 23.976 fps media at 1.5x on a 29.97 fps timeline: 10 timeline frames
    // are 12 source frames, -9 are -10.8 (floor 85 with remainder 1/5) and 7 are 8.4 (floor 104
    // with remainder 2/5), keeping exact frame-accurate continuity across all three pieces.
    let ntsc = |id: &str, from: i64, frames: i64, source: (f64, f64)| {
        take(id, "v1", from, frames, source, 24000.0 / 1001.0, 1.5)
    };
    let items = [
        ntsc("l", 0, 80, (0.0, 96.0)),
        ntsc("m", 80, 40, (96.0, 144.0)),
        ntsc("r", 120, 80, (144.0, 240.0)),
    ];
    let full_ntsc = Session::from_json(
        &doc_at(&[ntsc("full", 0, 200, (0.0, 240.0))], "", FPS_2997),
        1,
    )
    .expect("parse full");
    let expected_ntsc: Vec<i64> = (0..200)
        .map(|f| source_frame(clip(&full_ntsc, "full"), f, FPS_2997))
        .collect();
    for (delta, expected_floor) in [(10, 108.0), (-9, 85.0), (7, 104.0)] {
        let mut s = Session::from_json(&doc_at(&items, "", FPS_2997), 1).expect("parse");
        run(&mut s, slide("m", delta, &[]));
        assert_eq!(source_start(&s, "m"), Some(expected_floor), "slide {delta}");
        let m_from = layer(&s, "m").from;
        let m_end = m_from + layer(&s, "m").duration_in_frames;
        for f in 0..m_from {
            assert_eq!(
                source_frame(clip(&s, "l"), f, FPS_2997),
                expected_ntsc[f as usize],
                "slide {delta} l f={f}"
            );
        }
        for f in m_from..m_end {
            assert_eq!(
                source_frame(clip(&s, "m"), f, FPS_2997),
                expected_ntsc[f as usize],
                "slide {delta} m f={f}"
            );
        }
        for f in m_end..200 {
            assert_eq!(
                source_frame(clip(&s, "r"), f, FPS_2997),
                expected_ntsc[f as usize],
                "slide {delta} r f={f}"
            );
        }
    }

    // The sound under the pieces, cut alike, slips with the picture.
    let sound = |id: &str, from: i64, frames: i64, start: i64| {
        format!(
            r#"{{"id": "{id}", "trackId": "a1", "from": {from}, "durationInFrames": {frames},
                "type": "audio", "mediaId": "mv", "sourceStart": {start}, "sourceFps": 30}}"#
        )
    };
    let mut items = three_pieces();
    items.extend([
        sound("la", 0, 100, 100),
        sound("ma", 100, 50, 200),
        sound("ra", 150, 100, 250),
    ]);
    let mut s = session(&items);
    run(&mut s, slide("m", 12, &["ma"]));
    assert_eq!(source_start(&s, "m"), Some(212.0));
    assert_eq!(audio_item(&s, "ma").source_start_exact, 212.0);
    assert_eq!(spans(&s, "a1")[1], at("ma", 112, 162));
}

#[test]
fn a_slide_keeps_the_source_window_of_a_clip_between_other_takes() {
    let origins = [("l", "o"), ("m", "o"), ("r", "o")];
    let mut s = session(&three_pieces());
    run(&mut s, slide_of_origins("m", 12, &[], &origins));
    assert_eq!(source_start(&s, "m"), Some(212.0), "one origin is one take");

    // Two inserts of the same media back to back have origins of their own, as the editor gives
    // each insert, so `m` keeps its source window.
    let mut s = session(&three_pieces());
    run(
        &mut s,
        slide_of_origins("m", 12, &[], &[("l", "o"), ("m", "p"), ("r", "o")]),
    );
    assert_eq!(source_start(&s, "m"), Some(200.0));

    // A frame missing between `l` and `m`.
    let mut items = three_pieces();
    items[1] = take("m", "v1", 100, 50, (201.0, 251.0), 30.0, 1.0);
    let mut s = session(&items);
    run(&mut s, slide("m", 12, &[]));
    assert_eq!(source_start(&s, "m"), Some(201.0));
}

/// Opacity keyframes on `v1` clips and transitions `(id, left, right, frames)` on `v1`.
fn slide_session(
    items: &[String],
    transitions: &[(&str, &str, &str, i64)],
    keys: &[(&str, &[i64])],
) -> Session {
    Session::from_json(&doc(items, &attachments(transitions, keys)), 1).expect("parse")
}

/// `l` (with `tail` source frames of media after it), `m` and `r` (with `head` before it) from
/// three takes on `v1`, `r` `r_frames` long.
fn three_takes(tail: f64, head: f64, r_frames: i64) -> Vec<String> {
    let l = format!(
        r#"{{"id": "l", "trackId": "v1", "from": 0, "durationInFrames": 100, "type": "video",
            "mediaId": "ml", "sourceWidth": 1280, "sourceHeight": 720, "sourceStart": 0,
            "sourceEnd": 100, "sourceDuration": {}, "sourceFps": 30, "speed": 1,
            "embeddedAudioMuted": true}}"#,
        100.0 + tail
    );
    vec![
        l,
        take("m", "v1", 100, 50, (300.0, 350.0), 30.0, 1.0),
        take(
            "r",
            "v1",
            150,
            r_frames,
            (head, head + r_frames as f64),
            30.0,
            1.0,
        ),
    ]
}

#[test]
fn a_slide_stops_where_a_transition_would_no_longer_fit_its_clips() {
    // `l` has 20 frames of media after it, and the crossfade into `m` plays 10 of them: `l` can
    // grow 10 frames before it runs out.
    let mut s = slide_session(&three_takes(20.0, 600.0, 100), &[("t1", "l", "m", 20)], &[]);
    run(&mut s, slide("m", 25, &[]));
    assert_eq!(spans(&s, "v1")[1], at("m", 110, 160));
    assert_eq!(transitions_of(&s), vec![joined("t1", "l", "m", 20.0)]);

    // `r` has 15 frames before it and the crossfade from `m` plays 10: `r` can reveal 5.
    let mut s = slide_session(&three_takes(20.0, 15.0, 100), &[("t2", "m", "r", 20)], &[]);
    run(&mut s, slide("m", -10, &[]));
    assert_eq!(spans(&s, "v1")[1], at("m", 95, 145));
    assert_eq!(transitions_of(&s), vec![joined("t2", "m", "r", 20.0)]);

    // A 20-frame crossfade needs `r` at least 21 frames long.
    let mut s = slide_session(&three_takes(20.0, 600.0, 30), &[("t2", "m", "r", 20)], &[]);
    run(&mut s, slide("m", 15, &[]));
    assert_eq!(spans(&s, "v1")[2], at("r", 159, 180));

    // A transition that already does not fit its clips holds the slide where it is.
    let mut s = slide_session(&three_takes(0.0, 600.0, 100), &[("t1", "l", "m", 20)], &[]);
    assert!(matches!(
        refuse(&mut s, slide("m", -10, &[])),
        SessionError::Invalid { .. }
    ));
}

#[test]
fn a_slide_stops_before_a_keyframe_would_leave_its_clip_or_enter_a_transition() {
    let items = three_takes(900.0, 600.0, 100);
    // Trimming the head of `r` moves its keyframe at frame 30 toward its start.
    let mut s = slide_session(&items, &[], &[("r", &[30])]);
    run(&mut s, slide("m", 40, &[]));
    assert_eq!(key_frames(&s, "r"), Some(vec![0.0]));
    // `l` keeps its keyframe at frame 90 inside it.
    let mut s = slide_session(&items, &[], &[("l", &[90])]);
    run(&mut s, slide("m", -20, &[]));
    assert_eq!(spans(&s, "v1")[0], at("l", 0, 91));
    // The crossfade into `r` covers its first 10 frames, which the keyframe at 25 stays out of.
    let mut s = slide_session(&items, &[("t2", "m", "r", 20)], &[("r", &[25])]);
    run(&mut s, slide("m", 16, &[]));
    assert_eq!(key_frames(&s, "r"), Some(vec![10.0]));
    // A keyframe already under the crossfade does not hold the slide.
    let mut s = slide_session(&items, &[("t2", "m", "r", 20)], &[("r", &[5])]);
    run(&mut s, slide("m", 16, &[]));
    assert_eq!(spans(&s, "v1")[1], at("m", 116, 166));
}

#[test]
fn slip_moves_a_composition_clip_and_its_sound_through_the_composition() {
    let mut s = Session::from_json(
        &doc_with_inner(&[
            composition_clip("k", "v1", 0, 100, "g"),
            composition_sound("ks", "a1", 0, 100, "g"),
        ]),
        1,
    )
    .expect("parse");
    run(&mut s, slip("k", 40, &["ks"]));
    let Content::Composition { source_start, .. } = &layer(&s, "k").content else {
        panic!("`k` is a composition clip");
    };
    assert_eq!(*source_start, 40);
    assert_eq!(audio_item(&s, "ks").source_start, 40);
    // The 600-frame composition leaves 500 frames after the clip's 100.
    run(&mut s, slip("k", 1000, &["ks"]));
    let Content::Composition { source_start, .. } = &layer(&s, "k").content else {
        panic!("`k` is a composition clip");
    };
    assert_eq!(*source_start, 500);
}

#[test]
fn a_slide_between_pieces_of_one_composition_clip_runs_its_composition_on() {
    let piece = |id: &str, from: i64, frames: i64, start: i64| {
        composition_clip(id, "v1", from, frames, id).replace(
            r#""type": "composition","#,
            &format!(r#""type": "composition", "sourceStart": {start},"#),
        )
    };
    let mut s = Session::from_json(
        &doc_with_inner(&[
            piece("k1", 0, 100, 0),
            piece("k2", 100, 50, 100),
            piece("k3", 150, 100, 150),
        ]),
        1,
    )
    .expect("parse");
    run(&mut s, slide("k2", -12, &[]));
    let Content::Composition { source_start, .. } = &layer(&s, "k2").content else {
        panic!("`k2` is a composition clip");
    };
    assert_eq!(
        *source_start, 88,
        "k2 shows composition frames 88..138 at 88..138"
    );
}

#[test]
fn slide_preview_bounds_equal_commit_bounds_on_multi_clip_slide() {
    let clip_json = |id: &str,
                     track: &str,
                     media: &str,
                     from: i64,
                     frames: i64,
                     start: f64,
                     end: f64,
                     duration: f64| {
        format!(
            r#"{{"id": "{id}", "trackId": "{track}", "from": {from}, "durationInFrames": {frames},
                "type": "video", "mediaId": "{media}", "sourceWidth": 1280, "sourceHeight": 720,
                "sourceStart": {start}, "sourceEnd": {end}, "sourceDuration": {duration},
                "sourceFps": 30, "speed": 1, "embeddedAudioMuted": true}}"#
        )
    };
    let transition_json = |id: &str, track: &str, left: &str, right: &str, frames: i64| {
        format!(
            r#"{{"id": "{id}", "type": "crossfade", "presentation": "fade", "timing": "linear",
                "leftClipId": "{left}", "rightClipId": "{right}", "trackId": "{track}",
                "durationInFrames": {frames}}}"#
        )
    };
    let key_json = |id: &str, frame: i64| {
        format!(
            r#"{{"itemId": "{id}", "lanes": [{{"property": "opacity",
                "keyframes": [{{"id": "{id}-k0", "frame": {frame}, "value": 0.5, "easing": "linear"}}]}}]}}"#
        )
    };
    let assert_preview_matches_commit =
        |doc_str: &str,
         anchor: &str,
         linked: &[&str],
         origins: &[(&str, &str)],
         expected: (i64, i64)| {
            let s = Session::from_json(doc_str, 1).expect("parse");
            let linked_vec = strings(linked);
            let origin_map = pairs_map(origins);
            let empty_media = BTreeMap::new();
            let preview = slide_preview_bounds(
                s.project(),
                None,
                anchor,
                &linked_vec,
                &[],
                &empty_media,
                &origin_map,
            )
            .expect("slide preview bounds");
            assert_eq!(preview, expected, "preview bounds");

            let initial_from = layer(&s, anchor).from;
            for (requested, bound) in [(-500, preview.0), (500, preview.1)] {
                let mut test_s = Session::from_json(doc_str, 1).expect("parse");
                let cmd = slide_of_origins(anchor, requested, linked, origins);
                if bound == 0 {
                    assert!(matches!(
                        refuse(&mut test_s, cmd),
                        SessionError::Invalid { .. }
                    ));
                } else {
                    let delta = run(&mut test_s, cmd);
                    assert!(
                        delta.transition_breakages.is_empty(),
                        "bound {bound} must preserve all transitions"
                    );
                    assert_eq!(
                        layer(&test_s, anchor).from - initial_from,
                        bound,
                        "commit delta for requested {requested} must equal preview bound {bound}"
                    );
                }
            }
        };

    // Scenario A: anchor (`m1`) is continuous with `l1`/`r1`, linked partner (`m2`) is NOT
    // continuous with `l2`/`r2` and has a 20-frame crossfade `t2` with `l2` (10f handle each side).
    // Commit slips `m2` with `m1`: `m2` (sourceStart 18) can slip left at most 8 frames before its
    // head handle drops below 10, and `l2` (sourceEnd 100, sourceDuration 124) can grow at most 14.
    let scenario_a = doc(
        &[
            clip_json("l1", "v1", "ma", 0, 100, 100.0, 200.0, 1000.0),
            clip_json("m1", "v1", "ma", 100, 50, 200.0, 250.0, 1000.0),
            clip_json("r1", "v1", "ma", 150, 100, 250.0, 350.0, 1000.0),
            clip_json("l2", "v2", "mb", 0, 100, 0.0, 100.0, 124.0),
            clip_json("m2", "v2", "mc", 100, 50, 18.0, 68.0, 500.0),
            clip_json("r2", "v2", "md", 150, 100, 200.0, 300.0, 500.0),
        ],
        &format!(
            r#""transitions": [{}], "keyframes": []"#,
            transition_json("t2", "v2", "l2", "m2", 20)
        ),
    );
    assert_preview_matches_commit(&scenario_a, "m1", &["m2"], &[], (-8, 14));

    // Scenario B: anchor (`m1`) is NOT continuous, while linked partner (`m2`) IS continuous with
    // `l2`/`r2` and has a 20-frame crossfade `t2` with `l2`. Because commit does not slip `m2`,
    // `m2`'s head handle stays at 18 and the left limit is `r1`'s 40-frame head room, not -8.
    let scenario_b = doc(
        &[
            clip_json("l1", "v1", "ma", 0, 100, 0.0, 100.0, 500.0),
            clip_json("m1", "v1", "mb", 100, 50, 50.0, 100.0, 500.0),
            clip_json("r1", "v1", "mc", 150, 100, 40.0, 140.0, 500.0),
            clip_json("l2", "v2", "md", 0, 100, 0.0, 100.0, 500.0),
            clip_json("m2", "v2", "md", 100, 50, 100.0, 150.0, 500.0),
            clip_json("r2", "v2", "md", 150, 100, 150.0, 250.0, 500.0),
        ],
        &format!(
            r#""transitions": [{}], "keyframes": []"#,
            transition_json("t2", "v2", "l2", "m2", 20)
        ),
    );
    // Right limit: `r1`/`r2` are 100 frames long, so `r` can shrink 99 frames (and `l2` has 400f
    // tail handle while `t2` needs 10f).
    let origins_b = [("l2", "o2"), ("m2", "o2"), ("r2", "o2")];
    assert_preview_matches_commit(&scenario_b, "m1", &["m2"], &origins_b, (-40, 99));

    // Scenario C: both tracks are continuous, `m2`'s tight head (sourceStart 5) caps the shared
    // slip at -5 so `m1` (sourceStart 16) never loses its 10f head handle for `t1`, while `r2`
    // has 25f head room (left limit -25) and a keyframe at local frame 12 (right limit +12).
    let scenario_c = doc(
        &[
            clip_json("l1", "v1", "ma", 0, 100, 0.0, 16.0, 500.0),
            clip_json("m1", "v1", "ma", 100, 50, 16.0, 66.0, 500.0),
            clip_json("r1", "v1", "ma", 150, 100, 66.0, 166.0, 500.0),
            clip_json("l2", "v2", "mb", 0, 100, 0.0, 5.0, 500.0),
            clip_json("m2", "v2", "mb", 100, 50, 5.0, 55.0, 500.0),
            clip_json("r2", "v2", "mb", 150, 100, 25.0, 125.0, 500.0),
        ],
        &format!(
            r#""transitions": [{}], "keyframes": [{}]"#,
            transition_json("t1", "v1", "l1", "m1", 20),
            key_json("r2", 12)
        ),
    );
    assert_preview_matches_commit(&scenario_c, "m1", &["m2"], &[], (-25, 12));
}

#[test]
fn session_owned_track_locks_and_sync_locks_drive_insert_and_ripple_without_ui_overrides() {
    let mut s = session(&[
        image("a", "v1", 0, 100),
        image("s", "v2", 40, 100),
        image("l", "v3", 40, 100),
        image("o", "a1", 40, 100),
    ]);
    // Lock `v3` and disable sync-lock on `a1` directly in Rust Session via UpdateTrack.
    run(
        &mut s,
        Command::UpdateTrack {
            composition_id: None,
            id: "v3".into(),
            order: None,
            visible: None,
            solo: None,
            muted: None,
            volume: None,
            locked: Some(true),
            sync_locked: None,
        },
    );
    run(
        &mut s,
        Command::UpdateTrack {
            composition_id: None,
            id: "a1".into(),
            order: None,
            visible: None,
            solo: None,
            muted: None,
            volume: None,
            locked: None,
            sync_locked: Some(false),
        },
    );

    // JSON round-trip preserves non-default locked/syncLock and omits defaults.
    let saved = s.to_json().expect("serialize");
    let reloaded = Session::from_json(&saved, 1).expect("reload");
    let track_flags = |sess: &Session, id: &str| {
        let t = sess
            .project()
            .timeline
            .tracks
            .iter()
            .find(|t| t.id == id)
            .expect("track");
        (t.locked, t.sync_locked)
    };
    assert_eq!(track_flags(&reloaded, "v1"), (false, true));
    assert_eq!(track_flags(&reloaded, "v2"), (false, true));
    assert_eq!(track_flags(&reloaded, "v3"), (true, true));
    assert_eq!(track_flags(&reloaded, "a1"), (false, false));

    // Insert on locked v3 is refused even with empty locked_track_ids.
    assert!(matches!(
        refuse(
            &mut s,
            Edit::at(60)
                .on_video("v3", "blocked")
                .insert(image_source(Some(0), Some(10))),
        ),
        SessionError::Invalid { .. }
    ));

    // Insert on v1 with empty sync_locked_track_ids and empty locked_track_ids derives both from Session:
    // v2 (sync_locked=true, unlocked) splits and shifts; v3 (locked) stays; a1 (sync_locked=false) stays.
    let before_insert = s.to_json().expect("before insert");
    run(
        &mut s,
        Edit::at(60)
            .on_video("v1", "new")
            .insert(image_source(Some(0), Some(20))),
    );
    assert_eq!(
        spans(&s, "v1"),
        vec![at("a", 0, 60), at("new", 60, 80), at("a-r", 80, 120)]
    );
    assert_eq!(spans(&s, "v2"), vec![at("s", 40, 60), at("s-r", 80, 160)]);
    assert_eq!(spans(&s, "v3"), vec![at("l", 40, 140)]);
    assert_eq!(spans(&s, "a1"), vec![at("o", 40, 140)]);

    // Exact undo/redo across InsertEdit and UpdateTrack.
    s.undo(None).expect("undo insert");
    assert_eq!(s.to_json().expect("after undo insert"), before_insert);
    s.redo(None).expect("redo insert");
    assert_eq!(spans(&s, "v2"), vec![at("s", 40, 60), at("s-r", 80, 160)]);
    s.undo(None).expect("undo insert 2");
    s.undo(None).expect("undo a1 syncLock");
    s.undo(None).expect("undo v3 lock");
    assert_eq!(track_flags(&s, "v3"), (false, true));
    assert_eq!(track_flags(&s, "a1"), (false, true));
}

fn linked_edit_session() -> Session {
    let linked_video = |id: &str, from: i64, dur: i64, start: i64, grp: &str| {
        video(id, "v1", from, dur, start, 30.0, 1000).replace(
            r#""sourceFps""#,
            &format!(r#""linkedGroupId": "{grp}", "sourceFps""#),
        )
    };
    let linked_audio = |id: &str, from: i64, dur: i64, start: i64, grp: &str| {
        audio(id, "a1", from, dur, start, 30.0).replace(
            r#""sourceFps""#,
            &format!(r#""linkedGroupId": "{grp}", "sourceFps""#),
        )
    };
    session(&[
        linked_video("v-a", 0, 100, 100, "g-a"),
        linked_audio("a-a", 0, 100, 100, "g-a"),
        linked_video("v-b", 100, 100, 200, "g-b"),
        linked_audio("a-b", 100, 100, 200, "g-b"),
        linked_video("v-c", 200, 100, 300, "g-c"),
        linked_audio("a-c", 200, 100, 300, "g-c"),
    ])
}

#[test]
fn splitting_the_exposed_video_of_an_l_cut_keeps_the_audio_with_its_piece() {
    let mut s = linked_edit_session();
    run(
        &mut s,
        serde_json::from_str(
            r#"{"op":"edgeTrim","item_id":"a-a","edge":"start","delta":30,"linked_item_ids":[]}"#,
        )
        .expect("trim only audio"),
    );
    run(
        &mut s,
        Command::SplitItems {
            composition_id: None,
            cuts: vec![SplitCut {
                item_id: "v-a".into(),
                frame: 15,
                new_item_id: Some("video-tail".into()),
            }],
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    assert_eq!(layer(&s, "v-a").linked_group_id, None);
    assert_eq!(layer(&s, "video-tail").linked_group_id, group("g-a"));
    assert_eq!(audio_item(&s, "a-a").linked_group_id, group("g-a"));
}

#[test]
fn scene_cuts_before_late_audio_keep_the_link_even_if_sound_outlasts_picture() {
    let mut s = linked_edit_session();
    for (item, edge, delta) in [("a-a", "start", 30), ("v-a", "end", -20)] {
        run(
            &mut s,
            serde_json::from_value(serde_json::json!({
                "op": "edgeTrim", "item_id": item, "edge": edge, "delta": delta,
                "linked_item_ids": []
            }))
            .expect("stagger sound and picture"),
        );
    }
    let cuts = [10, 20].map(|frame| SplitCut {
        item_id: "v-a".into(),
        frame,
        new_item_id: Some(format!("v-{frame}")),
    });
    run(
        &mut s,
        Command::SplitItems {
            composition_id: None,
            cuts: cuts.into(),
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    assert_eq!(layer(&s, "v-a").linked_group_id, None);
    assert_eq!(layer(&s, "v-10").linked_group_id, None);
    assert_eq!(layer(&s, "v-20").linked_group_id, group("g-a"));
    assert_eq!(audio_item(&s, "a-a").linked_group_id, group("g-a"));
}

#[test]
fn scene_cuts_preserve_links_on_both_sides_of_the_shared_cut_only() {
    let mut s = linked_edit_session();
    for (edge, delta) in [("start", 30), ("end", -20)] {
        run(
            &mut s,
            serde_json::from_value(serde_json::json!({
                "op": "edgeTrim", "item_id": "a-a", "edge": edge, "delta": delta,
                "linked_item_ids": []
            }))
            .expect("trim only audio"),
        );
    }
    let cuts = [
        ("v-a", 90, "tail"),
        ("v-a", 50, "v-right"),
        ("a-a", 50, "a-right"),
        ("v-a", 15, "v-left"),
    ]
    .into_iter()
    .map(|(id, frame, new)| SplitCut {
        item_id: id.into(),
        frame,
        new_item_id: Some(new.into()),
    })
    .collect();
    run(
        &mut s,
        Command::SplitItems {
            composition_id: None,
            cuts,
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    assert_eq!(layer(&s, "v-a").linked_group_id, None);
    assert_eq!(layer(&s, "tail").linked_group_id, None);
    assert_eq!(layer(&s, "v-left").linked_group_id, group("g-a"));
    assert_eq!(audio_item(&s, "a-a").linked_group_id, group("g-a"));
    let right = &layer(&s, "v-right").linked_group_id;
    assert!(right.is_some() && *right != group("g-a"));
    assert_eq!(*right, audio_item(&s, "a-right").linked_group_id);
}

#[test]
fn anchor_only_slide_preview_matches_a_solo_commit_with_tighter_audio_handles() {
    let mut s = linked_edit_session();
    run(
        &mut s,
        serde_json::from_str(
            r#"{"op":"edgeTrim","item_id":"a-c","edge":"end","delta":-95,"linked_item_ids":[]}"#,
        )
        .expect("shorten audio neighbour"),
    );
    let bounds = |members: &[String]| {
        slide_preview_bounds(
            s.project(),
            None,
            "v-b",
            members,
            &[],
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .expect("preview bounds")
    };
    assert_eq!(bounds(&[]).1, 4);
    let solo_limit = bounds(&strings(&["v-b"])).1;
    assert_eq!(solo_limit, 99);
    run(
        &mut s,
        serde_json::from_str(
            r#"{"op":"slideTrim","item_id":"v-b","delta":500,"linked_selection":false}"#,
        )
        .expect("solo slide"),
    );
    assert_eq!(layer(&s, "v-b").from, 100 + solo_limit);
    assert_eq!(audio_item(&s, "a-b").from, 100);
}

#[test]
fn solo_trims_leave_linked_audio_alone() {
    // Same payloads as the timeline sends for solo trims. The audio track is outside the ripple.
    for (wire, expected_from, expected_duration, expected_source) in [
        (
            r#"{"op":"rippleTrim","item_id":"v-b","edge":"end","delta":10,"linked_selection":false,"sync_locked_track_ids":["v2"]}"#,
            100,
            110,
            200,
        ),
        (
            r#"{"op":"rollTrim","left_item_id":"v-a","right_item_id":"v-b","delta":10,"linked_selection":false}"#,
            110,
            90,
            210,
        ),
        (
            r#"{"op":"slipTrim","item_id":"v-b","delta":10,"linked_selection":false}"#,
            100,
            100,
            210,
        ),
        (
            r#"{"op":"slideTrim","item_id":"v-b","delta":10,"linked_selection":false}"#,
            110,
            100,
            200,
        ),
    ] {
        let mut s = linked_edit_session();
        let before = s.project().timeline.audio.clone();
        run(&mut s, serde_json::from_str(wire).expect("parse solo trim"));
        let video = layer(&s, "v-b");
        assert_eq!(
            (video.from, video.duration_in_frames),
            (expected_from, expected_duration)
        );
        assert_eq!(source_at(&s, "v-b", video.from), expected_source);
        assert_eq!(s.project().timeline.audio, before, "{wire}");
    }
}

#[test]
fn legacy_trim_with_empty_partners_still_follows_stored_links() {
    let mut s = linked_edit_session();
    let command = serde_json::from_str(
        r#"{"op":"slipTrim","item_id":"v-b","delta":10,"linked_item_ids":[]}"#,
    )
    .expect("legacy slip");
    run(&mut s, command);
    assert_eq!(audio_item(&s, "a-b").source_start_exact, 210.0);
}

#[test]
fn session_owned_linked_groups_drive_ripple_roll_slip_and_slide_without_ui_overrides() {
    let mut s = linked_edit_session();
    let initial_json = s.to_json().expect("initial");

    // 1. RippleTrim with empty linked_item_ids trims both v-a and linked a-a.
    run(&mut s, ripple("v-a", TrimEdge::End, 20, &[], &[]));
    assert_eq!(
        spans(&s, "v1"),
        vec![at("v-a", 0, 120), at("v-b", 120, 220), at("v-c", 220, 320)]
    );
    assert_eq!(
        spans(&s, "a1"),
        vec![at("a-a", 0, 120), at("a-b", 120, 220), at("a-c", 220, 320)]
    );

    // 2. RollTrim with empty linked_edits rolls both (v-a, v-b) and linked (a-a, a-b).
    run(&mut s, roll("v-a", "v-b", -10, &[]));
    assert_eq!(
        spans(&s, "v1"),
        vec![at("v-a", 0, 110), at("v-b", 110, 220), at("v-c", 220, 320)]
    );
    assert_eq!(
        spans(&s, "a1"),
        vec![at("a-a", 0, 110), at("a-b", 110, 220), at("a-c", 220, 320)]
    );

    // 3. SlipTrim with empty linked_item_ids slips both v-b and linked a-b.
    let va_start_before = source_at(&s, "v-b", 0);
    let aa_start_before = audio_item(&s, "a-b").source_start_exact;
    run(&mut s, slip("v-b", 15, &[]));
    assert_eq!(source_at(&s, "v-b", 0), va_start_before + 15);
    assert!((audio_item(&s, "a-b").source_start_exact - (aa_start_before + 15.0)).abs() < 1e-6);

    // 4. SlideTrim with empty linked_item_ids slides both v-b and linked a-b.
    run(&mut s, slide("v-b", 10, &[]));
    assert_eq!(
        spans(&s, "v1"),
        vec![at("v-a", 0, 120), at("v-b", 120, 230), at("v-c", 230, 320)]
    );
    assert_eq!(
        spans(&s, "a1"),
        vec![at("a-a", 0, 120), at("a-b", 120, 230), at("a-c", 230, 320)]
    );

    // Undo all 4 edits restores byte-exact JSON.
    for _ in 0..4 {
        s.undo(None).expect("undo");
    }
    assert_eq!(s.to_json().expect("after undo"), initial_json);
}

#[test]
fn split_clip_propagates_origin_id_and_slide_derives_continuity_from_session() {
    let mut s = session(&[video("take", "v1", 0, 180, 30, 30.0, 500)]);
    let initial_json = s.to_json().expect("initial");
    assert_eq!(layer(&s, "take").origin_id, None);

    // Two splits create and propagate origin_id = Some("take") to all 3 halves.
    run(
        &mut s,
        Command::SplitClip {
            composition_id: None,
            item_id: "take".into(),
            split_frame: 60,
            new_item_id: "take-m".into(),
        },
    );
    run(
        &mut s,
        Command::SplitClip {
            composition_id: None,
            item_id: "take-m".into(),
            split_frame: 120,
            new_item_id: "take-r".into(),
        },
    );
    assert_eq!(layer(&s, "take").origin_id.as_deref(), Some("take"));
    assert_eq!(layer(&s, "take-m").origin_id.as_deref(), Some("take"));
    assert_eq!(layer(&s, "take-r").origin_id.as_deref(), Some("take"));

    // Reloading from JSON preserves originId across all three halves.
    let reloaded_json = s.to_json().expect("serialize");
    let mut reloaded = Session::from_json(&reloaded_json, 1).expect("reload");
    assert_eq!(layer(&reloaded, "take").origin_id.as_deref(), Some("take"));
    assert_eq!(
        layer(&reloaded, "take-m").origin_id.as_deref(),
        Some("take")
    );
    assert_eq!(
        layer(&reloaded, "take-r").origin_id.as_deref(),
        Some("take")
    );

    // SlideTrim with empty origin_ids derives continuity from Session's stored origin_id:
    // sliding take-m by +15 slips take-m's source start from 90 -> 105 (continuous with take and take-r).
    assert_eq!(clip(&reloaded, "take-m").timing.source_start, Some(90.0));
    assert_eq!(source_at(&reloaded, "take-m", 60), 90);
    run(&mut reloaded, slide("take-m", 15, &[]));
    assert_eq!(clip(&reloaded, "take-m").timing.source_start, Some(105.0));
    assert_eq!(source_at(&reloaded, "take-m", 75), 105);

    // Undoing both splits on `s` restores exact initial JSON (origin_id returns to None).
    s.undo(None).expect("undo split 2");
    s.undo(None).expect("undo split 1");
    assert_eq!(layer(&s, "take").origin_id, None);
    assert_eq!(s.to_json().expect("restored"), initial_json);
}

#[test]
fn ripple_roll_slip_and_slide_preserve_reversed_24fps_video_frames_and_undo() {
    let reversed_clip = |id: &str, from: i64, frames: i64, start: f64, end: f64| -> String {
        format!(
            r#"{{"id":"{id}","type":"video","trackId":"v1","from":{from},"durationInFrames":{frames},"mediaId":"m1","sourceStart":{start},"sourceEnd":{end},"sourceFps":24,"sourceDuration":200,"speed":1,"isReversed":true,"embeddedAudioMuted":true}}"#
        )
    };

    // 1. Ripple start shrink + start extend + end shrink + end extend on reversed 24-in-30 clip.
    let mut s = session(&[reversed_clip("rv", 0, 50, 100.0, 140.0)]);
    let initial_json = s.to_json().expect("initial");
    let before: Vec<i64> = (0..50).map(|f| source_at(&s, "rv", f)).collect();

    // Head shrink by +11 frames (fractional 11 * 4/5 = 8.8 source frames -> sourceEnd 132, rem 4/5).
    run(&mut s, ripple("rv", TrimEdge::Start, 11, &[], &[]));
    assert_eq!(spans(&s, "v1"), vec![at("rv", 0, 39)]);
    for f in 0..39 {
        assert_eq!(
            source_at(&s, "rv", f),
            before[(f + 11) as usize],
            "head-shrunk reversed frame {f}"
        );
    }

    // Head extend back out by -11 frames restores every original frame across 0..50.
    run(&mut s, ripple("rv", TrimEdge::Start, -11, &[], &[]));
    assert_eq!(spans(&s, "v1"), vec![at("rv", 0, 50)]);
    for f in 0..50 {
        assert_eq!(
            source_at(&s, "rv", f),
            before[f as usize],
            "head-restored reversed frame {f}"
        );
    }

    // Tail shrink by -12 frames keeps frames 0..38 identical.
    run(&mut s, ripple("rv", TrimEdge::End, -12, &[], &[]));
    assert_eq!(spans(&s, "v1"), vec![at("rv", 0, 38)]);
    for f in 0..38 {
        assert_eq!(
            source_at(&s, "rv", f),
            before[f as usize],
            "tail-shrunk reversed frame {f}"
        );
    }

    // Slip by +10 source frames moves every frame later in the source media by exactly +10.
    let pre_slip: Vec<i64> = (0..38).map(|f| source_at(&s, "rv", f)).collect();
    run(&mut s, slip("rv", 10, &[]));
    for f in 0..38 {
        assert_eq!(
            source_at(&s, "rv", f),
            pre_slip[f as usize] + 10,
            "slipped reversed frame {f}"
        );
    }

    // Undo all 4 edits restores exact initial JSON.
    for _ in 0..4 {
        s.undo(None).expect("undo");
    }
    assert_eq!(s.to_json().expect("restored"), initial_json);

    // 2. Roll between two reversed clips from one split take keeps frame continuity across the cut.
    let mut roll_s = session(&[reversed_clip("take", 0, 100, 20.0, 100.0)]);
    let full_frames: Vec<i64> = (0..100).map(|f| source_at(&roll_s, "take", f)).collect();
    run(
        &mut roll_s,
        Command::SplitClip {
            composition_id: None,
            item_id: "take".into(),
            split_frame: 40,
            new_item_id: "take-r".into(),
        },
    );
    run(&mut roll_s, roll("take", "take-r", 11, &[]));
    assert_eq!(
        spans(&roll_s, "v1"),
        vec![at("take", 0, 51), at("take-r", 51, 100)]
    );
    for f in 0..51 {
        assert_eq!(source_at(&roll_s, "take", f), full_frames[f as usize]);
    }
    for f in 51..100 {
        assert_eq!(source_at(&roll_s, "take-r", f), full_frames[f as usize]);
    }

    // 3. Slide middle piece of a 3-way split reversed take keeps continuous reversed playback.
    let mut slide_s = session(&[reversed_clip("s", 0, 90, 28.0, 100.0)]);
    let slide_full: Vec<i64> = (0..90).map(|f| source_at(&slide_s, "s", f)).collect();
    run(
        &mut slide_s,
        Command::SplitClip {
            composition_id: None,
            item_id: "s".into(),
            split_frame: 30,
            new_item_id: "s-m".into(),
        },
    );
    run(
        &mut slide_s,
        Command::SplitClip {
            composition_id: None,
            item_id: "s-m".into(),
            split_frame: 60,
            new_item_id: "s-r".into(),
        },
    );
    run(&mut slide_s, slide("s-m", 10, &[]));
    assert_eq!(
        spans(&slide_s, "v1"),
        vec![at("s", 0, 40), at("s-m", 40, 70), at("s-r", 70, 90)]
    );
    // Sliding +10 later on a reversed take plays 8 source frames earlier (10 * 24/30 = 8).
    for f in 0..40 {
        assert_eq!(source_at(&slide_s, "s", f), slide_full[f as usize]);
    }
    for f in 40..70 {
        assert_eq!(source_at(&slide_s, "s-m", f), slide_full[f as usize]);
    }
    for f in 70..90 {
        assert_eq!(source_at(&slide_s, "s-r", f), slide_full[f as usize]);
    }
}

#[test]
fn split_items_and_edge_trim_multi_edit_replay_preserves_phase_links_captions_and_undo() {
    let linked_v = r#"{"id":"v1","type":"video","trackId":"v1","from":0,"durationInFrames":90,"mediaId":"m1","sourceStart":0,"sourceEnd":72,"sourceFps":24,"sourceDuration":200,"speed":1,"embeddedAudioMuted":true,"linkedGroupId":"g1","fadeIn":0.5,"fadeOut":0.5}"#;
    let linked_a = r#"{"id":"a1","type":"audio","trackId":"a1","from":0,"durationInFrames":90,"mediaId":"m1","sourceStart":0,"sourceFps":24,"speed":1,"linkedGroupId":"g1","audioFadeIn":0.5,"audioFadeOut":0.5}"#;
    let neighbour_v = r#"{"id":"v2","type":"video","trackId":"v1","from":100,"durationInFrames":40,"mediaId":"m1","sourceStart":80,"sourceEnd":112,"sourceFps":24,"sourceDuration":200,"speed":1,"embeddedAudioMuted":true}"#;
    let caption = r#"{"id":"cap1","type":"text","trackId":"v2","from":0,"durationInFrames":90,"text":"hello","textRole":"caption"}"#;
    let mut s = session(&[
        linked_v.into(),
        linked_a.into(),
        neighbour_v.into(),
        caption.into(),
    ]);
    let initial_json = s.to_json().expect("initial");
    let full_v: Vec<i64> = (0..90).map(|f| source_at(&s, "v1", f)).collect();
    fn audio_item<'a>(s: &'a Session, id: &str) -> &'a AudioItem {
        s.project()
            .timeline
            .audio
            .iter()
            .find(|a| a.id == id)
            .expect("audio item")
    }

    // 1. Multi-frame linked SplitItems at frames 11 and 41 in one atomic undo step:
    //    - interior piece loses both fades, outer pieces keep outer fades
    //    - each cut frame creates a distinct linked group for its [video, audio] pair
    //    - 24-in-30 fractional phase matches original clip at every single frame.
    run(
        &mut s,
        Command::SplitItems {
            composition_id: None,
            cuts: vec![
                crate::commands::SplitCut {
                    item_id: "v1".into(),
                    frame: 11,
                    new_item_id: Some("v1-m".into()),
                },
                crate::commands::SplitCut {
                    item_id: "v1".into(),
                    frame: 41,
                    new_item_id: Some("v1-r".into()),
                },
                crate::commands::SplitCut {
                    item_id: "a1".into(),
                    frame: 11,
                    new_item_id: Some("a1-m".into()),
                },
                crate::commands::SplitCut {
                    item_id: "a1".into(),
                    frame: 41,
                    new_item_id: Some("a1-r".into()),
                },
            ],
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    assert_eq!(
        spans(&s, "v1"),
        vec![
            at("v1", 0, 11),
            at("v1-m", 11, 41),
            at("v1-r", 41, 90),
            at("v2", 100, 140),
        ]
    );
    assert_eq!(layer(&s, "v1").fade_in_seconds, 0.5);
    assert_eq!(layer(&s, "v1").fade_out_seconds, 0.0);
    assert_eq!(layer(&s, "v1-m").fade_in_seconds, 0.0);
    assert_eq!(layer(&s, "v1-m").fade_out_seconds, 0.0);
    assert_eq!(layer(&s, "v1-r").fade_in_seconds, 0.0);
    assert_eq!(layer(&s, "v1-r").fade_out_seconds, 0.5);

    let g_left = layer(&s, "v1").linked_group_id.clone();
    let g_mid = layer(&s, "v1-m").linked_group_id.clone();
    let g_right = layer(&s, "v1-r").linked_group_id.clone();
    assert_eq!(g_left.as_deref(), Some("g1"));
    assert_eq!(audio_item(&s, "a1").linked_group_id, g_left);
    assert!(g_mid.is_some() && g_mid != g_left);
    assert_eq!(audio_item(&s, "a1-m").linked_group_id, g_mid);
    assert!(g_right.is_some() && g_right != g_left && g_right != g_mid);
    assert_eq!(audio_item(&s, "a1-r").linked_group_id, g_right);

    for f in 0..11 {
        assert_eq!(source_at(&s, "v1", f), full_v[f as usize]);
    }
    for f in 11..41 {
        assert_eq!(source_at(&s, "v1-m", f), full_v[f as usize]);
    }
    for f in 41..90 {
        assert_eq!(source_at(&s, "v1-r", f), full_v[f as usize]);
    }
    assert!((audio_item(&s, "a1-m").source_start_exact - 11.0 * 0.8).abs() < 1e-9);
    assert!((audio_item(&s, "a1-r").source_start_exact - 41.0 * 0.8).abs() < 1e-9);

    // 2. EdgeTrim end of v1-r by +25 frames clamps to neighbour v2 at frame 100 (+10 applied),
    //    keeping linked audio a1-r in lockstep (+10 applied).
    let mut media_durations = BTreeMap::new();
    media_durations.insert("m1".into(), 200.0);
    run(
        &mut s,
        Command::EdgeTrim {
            composition_id: None,
            item_id: "v1-r".into(),
            edge: TrimEdge::End,
            delta: 25,
            linked_item_ids: None,
            locked_track_ids: vec![],
            break_transition_ids: vec![],
            attached_captions: vec![],
            media_durations: media_durations.clone(),
        },
    );
    assert_eq!(
        spans(&s, "v1"),
        vec![
            at("v1", 0, 11),
            at("v1-m", 11, 41),
            at("v1-r", 41, 100),
            at("v2", 100, 140),
        ]
    );
    assert_eq!(
        spans(&s, "a1"),
        vec![at("a1", 0, 11), at("a1-m", 11, 41), at("a1-r", 41, 100)]
    );

    // 3. EdgeTrim start of v1-m with attached caption shrinks both v1-m, a1-m, and clamps cap1;
    //    exact fractional source phase stays locked on both video and audio.
    run(
        &mut s,
        Command::EdgeTrim {
            composition_id: None,
            item_id: "v1-m".into(),
            edge: TrimEdge::Start,
            delta: 5,
            linked_item_ids: None,
            locked_track_ids: vec![],
            break_transition_ids: vec![],
            attached_captions: vec![crate::commands::AttachedCaption {
                caption_id: "cap1".into(),
                clip_id: "v1-m".into(),
            }],
            media_durations: media_durations.clone(),
        },
    );
    assert_eq!(layer(&s, "v1-m").from, 16);
    assert_eq!(layer(&s, "v1-m").duration_in_frames, 25);
    assert_eq!(audio_item(&s, "a1-m").from, 16);
    assert_eq!(audio_item(&s, "a1-m").duration_in_frames, 25);
    assert!((audio_item(&s, "a1-m").source_start_exact - 16.0 * 0.8).abs() < 1e-9);
    assert_eq!(layer(&s, "cap1").from, 16);
    assert_eq!(layer(&s, "cap1").duration_in_frames, 25);

    // 4. Solo EdgeTrim (`linked_item_ids: Some([])`) trims ONLY v1-r, leaving a1-r untouched.
    run(
        &mut s,
        Command::EdgeTrim {
            composition_id: None,
            item_id: "v1-r".into(),
            edge: TrimEdge::End,
            delta: -10,
            linked_item_ids: Some(vec![]),
            locked_track_ids: vec![],
            break_transition_ids: vec![],
            attached_captions: vec![],
            media_durations,
        },
    );
    assert_eq!(layer(&s, "v1-r").duration_in_frames, 49);
    assert_eq!(audio_item(&s, "a1-r").duration_in_frames, 59);

    // 5. Lone-item SplitItems on v1-m unlinks BOTH v1-m and its right half from untouched a1-m.
    run(
        &mut s,
        Command::SplitItems {
            composition_id: None,
            cuts: vec![crate::commands::SplitCut {
                item_id: "v1-m".into(),
                frame: 28,
                new_item_id: Some("v1-m2".into()),
            }],
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    assert_eq!(layer(&s, "v1-m").linked_group_id, None);
    assert_eq!(layer(&s, "v1-m2").linked_group_id, None);

    // Full deterministic undo/redo round-trip restores byte-identical JSON.
    let final_json = s.to_json().expect("final");
    for _ in 0..5 {
        s.undo(None).expect("undo");
    }
    assert_eq!(s.to_json().expect("after full undo"), initial_json);
    for _ in 0..5 {
        s.redo(None).expect("redo");
    }
    assert_eq!(s.to_json().expect("after full redo"), final_json);
}

#[test]
fn split_items_refuses_transition_zone_and_edge_trim_breaks_explicit_transitions() {
    let mut s = Session::from_json(
        &crossfaded(
            &[
                video("a", "v1", 0, 60, 0, 30.0, 200),
                video("b", "v1", 60, 60, 60, 30.0, 200),
            ],
            20,
            Some(0.5),
            FPS,
        ),
        1,
    )
    .expect("parse");
    let initial_json = s.to_json().expect("initial");

    // Splitting inside the 20-frame centered crossfade (frames 50..60 on `a`) is refused.
    let err = s
        .apply(
            Command::SplitItems {
                composition_id: None,
                cuts: vec![crate::commands::SplitCut {
                    item_id: "a".into(),
                    frame: 55,
                    new_item_id: Some("a-r".into()),
                }],
                locked_track_ids: vec![],
                split_group_ids: None,
            },
            None,
        )
        .expect_err("split inside transition zone must fail");
    assert!(
        err.to_string().contains("transition zone"),
        "unexpected error: {err}"
    );
    assert_eq!(s.to_json().expect("unchanged"), initial_json);

    // EdgeTrim with explicit break_transition_ids removes transition `t` and reports breakage.
    let delta = run(
        &mut s,
        Command::EdgeTrim {
            composition_id: None,
            item_id: "a".into(),
            edge: TrimEdge::End,
            delta: -5,
            linked_item_ids: Some(vec![]),
            locked_track_ids: vec![],
            break_transition_ids: vec!["t".into()],
            attached_captions: vec![],
            media_durations: BTreeMap::new(),
        },
    );
    assert!(s.project().timeline.transitions.is_empty());
    assert_eq!(delta.transition_breakages.len(), 1);
    assert_eq!(delta.transition_breakages[0].transition_id, "t");
    s.undo(None).expect("undo");
    assert_eq!(s.to_json().expect("restored"), initial_json);

    // EdgeTrim with delta == 0 and valid break_transition_ids removes transition cleanly + undo.
    let zero_delta = run(
        &mut s,
        Command::EdgeTrim {
            composition_id: None,
            item_id: "a".into(),
            edge: TrimEdge::End,
            delta: 0,
            linked_item_ids: Some(vec![]),
            locked_track_ids: vec![],
            break_transition_ids: vec!["t".into()],
            attached_captions: vec![],
            media_durations: BTreeMap::new(),
        },
    );
    assert!(s.project().timeline.transitions.is_empty());
    assert_eq!(zero_delta.transition_breakages.len(), 1);
    assert_eq!(layer(&s, "a").duration_in_frames, 60);
    s.undo(None).expect("undo zero-delta break");
    assert_eq!(s.to_json().expect("restored zero-delta"), initial_json);

    // Nonexistent break_transition_ids is refused with NotFound (both delta == 0 and non-zero).
    let missing_err = s
        .apply(
            Command::EdgeTrim {
                composition_id: None,
                item_id: "a".into(),
                edge: TrimEdge::End,
                delta: 0,
                linked_item_ids: Some(vec![]),
                locked_track_ids: vec![],
                break_transition_ids: vec!["missing-transition".into()],
                attached_captions: vec![],
                media_durations: BTreeMap::new(),
            },
            None,
        )
        .expect_err("nonexistent break transition must fail");
    assert!(
        matches!(missing_err, SessionError::NotFound { .. }),
        "expected NotFound, got {missing_err:?}"
    );
    assert_eq!(s.to_json().expect("unchanged after missing"), initial_json);
}

#[test]
fn split_items_and_edge_trim_handle_adjustments_masks_controllers_and_vector_order() {
    let vid = r#"{"id":"v1","type":"video","trackId":"v1","from":0,"durationInFrames":90,"mediaId":"m1","sourceStart":0,"sourceEnd":90,"sourceFps":30,"sourceDuration":200,"speed":1,"embeddedAudioMuted":true}"#;
    let adj = r#"{"id":"adj1","type":"adjustment","trackId":"v2","from":0,"durationInFrames":90}"#;
    let mask = r#"{"id":"mk1","type":"shape","isMask":true,"shapeType":"rectangle","trackId":"v2","from":0,"durationInFrames":90,"transform":{"x":0,"y":0,"width":200,"height":200}}"#;
    let ctrl = r#"{"id":"ct1","type":"controller","controllerKind":"null","trackId":"v2","from":0,"durationInFrames":90}"#;
    let mut s = session(&[vid.into(), adj.into(), mask.into(), ctrl.into()]);
    let initial_json = s.to_json().expect("initial");

    // 1. Batch SplitItems cutting video + adjustment + mask + controller together,
    //    plus multi-frame split on v1 verifying chronological vector order [v1, v1-m, v1-r].
    run(
        &mut s,
        Command::SplitItems {
            composition_id: None,
            cuts: vec![
                crate::commands::SplitCut {
                    item_id: "v1".into(),
                    frame: 30,
                    new_item_id: Some("v1-m".into()),
                },
                crate::commands::SplitCut {
                    item_id: "v1".into(),
                    frame: 60,
                    new_item_id: Some("v1-r".into()),
                },
                crate::commands::SplitCut {
                    item_id: "adj1".into(),
                    frame: 30,
                    new_item_id: Some("adj1-r".into()),
                },
                crate::commands::SplitCut {
                    item_id: "mk1".into(),
                    frame: 30,
                    new_item_id: Some("mk1-r".into()),
                },
                crate::commands::SplitCut {
                    item_id: "ct1".into(),
                    frame: 30,
                    new_item_id: Some("ct1-r".into()),
                },
            ],
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    let layer_ids: Vec<&str> = s
        .project()
        .timeline
        .layers
        .iter()
        .map(|l| l.id.as_str())
        .collect();
    assert_eq!(layer_ids, vec!["v1", "v1-m", "v1-r"]);
    assert_eq!(
        s.project()
            .timeline
            .adjustments
            .iter()
            .map(|a| (a.id.as_str(), a.from, a.duration_in_frames))
            .collect::<Vec<_>>(),
        vec![("adj1", 0, 30), ("adj1-r", 30, 60)]
    );
    assert_eq!(
        s.project()
            .timeline
            .masks
            .iter()
            .map(|m| (m.id.as_str(), m.from, m.duration_in_frames))
            .collect::<Vec<_>>(),
        vec![("mk1", 0, 30), ("mk1-r", 30, 60)]
    );
    assert_eq!(
        s.project()
            .timeline
            .controllers
            .iter()
            .map(|c| (c.id.as_str(), c.from, c.duration_in_frames))
            .collect::<Vec<_>>(),
        vec![("ct1", 0, 30), ("ct1-r", 30, 60)]
    );

    // 2. Multi-select EdgeTrim includes adjustment, mask, and controller via explicit linked_item_ids.
    run(
        &mut s,
        Command::EdgeTrim {
            composition_id: None,
            item_id: "v1".into(),
            edge: TrimEdge::Start,
            delta: 5,
            linked_item_ids: Some(vec!["adj1".into(), "mk1".into(), "ct1".into()]),
            locked_track_ids: vec![],
            break_transition_ids: vec![],
            attached_captions: vec![],
            media_durations: BTreeMap::new(),
        },
    );
    assert_eq!(layer(&s, "v1").from, 5);
    assert_eq!(s.project().timeline.adjustments[0].from, 5);
    assert_eq!(s.project().timeline.masks[0].from, 5);
    assert_eq!(s.project().timeline.controllers[0].from, 5);

    // 3. Explicit nonexistent linked_item_ids returns NotFound instead of silently dropping.
    let err = s
        .apply(
            Command::EdgeTrim {
                composition_id: None,
                item_id: "v1".into(),
                edge: TrimEdge::Start,
                delta: 2,
                linked_item_ids: Some(vec!["does-not-exist".into()]),
                locked_track_ids: vec![],
                break_transition_ids: vec![],
                attached_captions: vec![],
                media_durations: BTreeMap::new(),
            },
            None,
        )
        .expect_err("nonexistent linked item must fail");
    assert!(matches!(err, SessionError::NotFound { .. }));

    s.undo(None).expect("undo edge trim");
    s.undo(None).expect("undo split");
    assert_eq!(s.to_json().expect("restored"), initial_json);
}

#[test]
fn reversed_24_in_30_split_items_and_edge_trim_preserve_reload_audio_and_handles() {
    let rev_clip = r#"{"id":"rev","type":"video","trackId":"v1","from":0,"durationInFrames":60,"mediaId":"m1","sourceStart":32,"sourceEnd":80,"sourceFps":24,"sourceDuration":100,"speed":1,"isReversed":true,"embeddedAudioMuted":false,"linkedGroupId":"g1"}"#;
    let partner_a = r#"{"id":"aud","type":"audio","trackId":"a1","from":0,"durationInFrames":60,"mediaId":"m1","sourceStart":32,"sourceFps":24,"speed":1,"isReversed":true,"linkedGroupId":"g1"}"#;
    let mut s = session(&[rev_clip.into(), partner_a.into()]);
    let initial_json = s.to_json().expect("initial");
    let full_v: Vec<i64> = (0..60).map(|f| source_at(&s, "rev", f)).collect();

    // 1. Lone-item SplitItems on reversed 24-in-30 clip with explicit split_group_ids still unlinks
    //    both left and right halves because only 1 member of g1 was cut.
    let mut groups = BTreeMap::new();
    groups.insert("g1".into(), "g2".into());
    run(
        &mut s,
        Command::SplitItems {
            composition_id: None,
            cuts: vec![crate::commands::SplitCut {
                item_id: "rev".into(),
                frame: 11,
                new_item_id: Some("rev-r".into()),
            }],
            locked_track_ids: vec![],
            split_group_ids: Some(groups),
        },
    );
    assert_eq!(layer(&s, "rev").linked_group_id, None);
    assert_eq!(layer(&s, "rev-r").linked_group_id, None);
    for f in 0..11 {
        assert_eq!(source_at(&s, "rev", f), full_v[f as usize]);
    }
    for f in 11..60 {
        assert_eq!(source_at(&s, "rev-r", f), full_v[f as usize]);
    }
    // Reload JSON round-trip preserves exact embedded audio plan (items.rs:704 parity).
    let before_audio = s.project().audio().expect("audio before reload");
    let reloaded = Project::parse(&s.to_json().expect("json")).expect("reload");
    let after_audio = reloaded.audio().expect("audio after reload");
    assert_eq!(before_audio.clips.len(), after_audio.clips.len());
    for (b, a) in before_audio.clips.iter().zip(after_audio.clips.iter()) {
        assert_eq!(b.id, a.id);
        assert!(
            (b.source_start_exact - a.source_start_exact).abs() < 1e-9,
            "reload drift on {}: {} vs {}",
            b.id,
            b.source_start_exact,
            a.source_start_exact
        );
    }

    // 2. EdgeTrim on reversed clip clamps to exact media duration (100 source frames -> +25 timeline
    //    frames of head room from sourceEnd 80 at 24/30) and preserves transition handle math.
    s.undo(None).expect("undo split");
    let mut media = BTreeMap::new();
    media.insert("m1".into(), 100.0);
    // Start at frame 40 so there is room to extend head earlier by -40 timeline frames,
    // which must clamp to media head room (-25 timeline frames: (100 - 80) / 0.8 = 25).
    let shifted_rev = r#"{"id":"rev2","type":"video","trackId":"v1","from":40,"durationInFrames":60,"mediaId":"m1","sourceStart":32,"sourceEnd":80,"sourceFps":24,"sourceDuration":100,"speed":1,"isReversed":true,"embeddedAudioMuted":true}"#;
    let mut s2 = session(&[shifted_rev.into()]);
    run(
        &mut s2,
        Command::EdgeTrim {
            composition_id: None,
            item_id: "rev2".into(),
            edge: TrimEdge::Start,
            delta: -40,
            linked_item_ids: Some(vec![]),
            locked_track_ids: vec![],
            break_transition_ids: vec![],
            attached_captions: vec![],
            media_durations: media.clone(),
        },
    );
    assert_eq!(layer(&s2, "rev2").from, 15);
    assert_eq!(layer(&s2, "rev2").duration_in_frames, 85);
    // Extending tail past source frame 0 clamps to remaining bottom frames (32 / 0.8 = 40 frames).
    run(
        &mut s2,
        Command::EdgeTrim {
            composition_id: None,
            item_id: "rev2".into(),
            edge: TrimEdge::End,
            delta: 100,
            linked_item_ids: Some(vec![]),
            locked_track_ids: vec![],
            break_transition_ids: vec![],
            attached_captions: vec![],
            media_durations: media,
        },
    );
    assert_eq!(layer(&s2, "rev2").duration_in_frames, 125);
    assert_eq!(source_at(&s2, "rev2", 139), 0);

    assert_eq!(s.to_json().expect("restored"), initial_json);
}

#[test]
fn edge_trim_removes_fully_trimmed_attached_caption_with_keyframes_and_skips_locked_caption() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": {"width": 1280, "height": 720, "fps": 30, "backgroundColor": "#101010"},
        "timeline": {
            "tracks": [
                {"id": "v1", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []},
                {"id": "v2", "kind": "video", "visible": true, "solo": false, "order": 1, "items": []},
                {"id": "v3", "kind": "video", "visible": true, "solo": false, "order": 2, "locked": true, "items": []}
            ],
            "items": [
                {"id": "clip", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 90, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 90, "sourceFps": 30, "sourceDuration": 200, "speed": 1, "embeddedAudioMuted": true},
                {"id": "cap-del", "type": "text", "trackId": "v2", "from": 0, "durationInFrames": 20, "text": "gone", "textRole": "caption", "captionSource": {"type": "transcript", "clipId": "clip", "mediaId": "m1"}},
                {"id": "cap-lock", "type": "text", "trackId": "v3", "from": 0, "durationInFrames": 20, "text": "locked", "textRole": "caption", "captionSource": {"type": "transcript", "clipId": "clip", "mediaId": "m1"}}
            ],
            "transitions": [],
            "keyframes": [
                {"itemId": "cap-del", "lanes": [{"property": "opacity", "keyframes": [{"id": "k1", "frame": 5, "value": 0.4, "easing": "linear"}]}]}
            ],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    let initial_json = s.to_json().expect("initial");

    // Shrink clip start by +30 frames: cap-del (0..20) falls completely outside 30..90 so it
    // and its keyframes are removed; cap-lock sits on locked track v3 so it stays intact.
    run(
        &mut s,
        Command::EdgeTrim {
            composition_id: None,
            item_id: "clip".into(),
            edge: TrimEdge::Start,
            delta: 30,
            linked_item_ids: Some(vec![]),
            locked_track_ids: vec![],
            break_transition_ids: vec![],
            attached_captions: vec![
                crate::commands::AttachedCaption {
                    caption_id: "cap-del".into(),
                    clip_id: "clip".into(),
                },
                crate::commands::AttachedCaption {
                    caption_id: "cap-lock".into(),
                    clip_id: "clip".into(),
                },
            ],
            media_durations: BTreeMap::new(),
        },
    );
    assert!(
        s.project()
            .timeline
            .layers
            .iter()
            .all(|l| l.id != "cap-del")
    );
    assert!(!s.project().timeline.keyframes.contains_key("cap-del"));
    assert_eq!(layer(&s, "cap-lock").from, 0);
    assert_eq!(layer(&s, "cap-lock").duration_in_frames, 20);

    // Undo restores both cap-del and its opacity keyframe identically.
    s.undo(None).expect("undo");
    assert_eq!(s.to_json().expect("restored"), initial_json);
}

#[test]
fn insert_freeze_frame_splits_shifts_copies_transform_and_undoes_cleanly() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": {"width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000"},
        "timeline": {
            "tracks": [
                {"id": "v1", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}
            ],
            "items": [
                {"id": "c1", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 60, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 60, "sourceFps": 30, "sourceDuration": 120, "speed": 1, "embeddedAudioMuted": true, "transform": {"x": 12, "y": -8, "width": 640, "height": 360}},
                {"id": "c2", "type": "video", "trackId": "v1", "from": 60, "durationInFrames": 40, "mediaId": "m1", "sourceStart": 60, "sourceEnd": 100, "sourceFps": 30, "sourceDuration": 120, "speed": 1, "embeddedAudioMuted": true}
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    let initial_json = s.to_json().expect("initial");

    run(
        &mut s,
        Command::InsertFreezeFrame {
            composition_id: None,
            item_id: "c1".into(),
            frame: 20,
            freeze_duration: 60,
            freeze_item_id: "ff-1".into(),
            right_item_id: "c1-r".into(),
            media_id: "m-ff".into(),
            source_width: Some(1280),
            source_height: Some(720),
            locked_track_ids: vec![],
        },
    );

    assert_eq!(layer(&s, "c1").from, 0);
    assert_eq!(layer(&s, "c1").duration_in_frames, 20);
    assert_eq!(layer(&s, "ff-1").from, 20);
    assert_eq!(layer(&s, "ff-1").duration_in_frames, 60);
    assert_eq!(
        layer(&s, "ff-1").transform.as_ref().and_then(|t| t.x),
        Some(12.0)
    );
    assert_eq!(layer(&s, "c1-r").from, 80);
    assert_eq!(layer(&s, "c1-r").duration_in_frames, 40);
    assert_eq!(layer(&s, "c2").from, 120);

    s.undo(None).expect("undo");
    assert_eq!(s.to_json().expect("undo json"), initial_json);
    s.redo(None).expect("redo");
    assert_eq!(layer(&s, "ff-1").from, 20);
    assert_eq!(layer(&s, "c1-r").from, 80);
    assert_eq!(layer(&s, "c2").from, 120);
}

#[test]
fn joining_split_pieces_keeps_local_animation_edits_without_reviving_stale_keys() {
    let mut s = Session::from_json(
        &doc(
            &[image("a", "v1", 0, 100)],
            &attachments(&[], &[("a", &[-5, 10, 20, 60, 110])]),
        ),
        1,
    )
    .expect("animated still");
    run(
        &mut s,
        Command::SplitItems {
            composition_id: None,
            cuts: vec![SplitCut {
                item_id: "a".into(),
                frame: 50,
                new_item_id: Some("b".into()),
            }],
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    for (item, frame) in [("a", 20.0), ("b", 10.0)] {
        run(
            &mut s,
            Command::RemoveKeyframe {
                composition_id: None,
                item_id: item.into(),
                property: "opacity".into(),
                frame,
            },
        );
    }
    for (item, frame) in [("a", 10.0), ("b", 5.25), ("b", 5.375)] {
        run(
            &mut s,
            Command::SetKeyframe {
                composition_id: None,
                item_id: item.into(),
                property: "opacity".into(),
                frame,
                value: crate::commands::CommandPropertyValue::Scalar(0.75),
                easing: "linear".into(),
            },
        );
    }
    run(
        &mut s,
        Command::JoinItems {
            composition_id: None,
            groups: vec![strings(&["a", "b"])],
            locked_track_ids: vec![],
        },
    );
    assert_eq!(
        key_frames(&s, "a"),
        Some(vec![-5.0, 10.0, 55.25, 55.375, 110.0])
    );
    let lane = &s.project().timeline.keyframes["a"].lanes[0];
    assert_eq!(
        lane.keyframes[1].value,
        editor_types::property::PropertyValue::Scalar(0.75)
    );
}

#[test]
fn join_items_merges_keyframes_coalesces_speed_curves_and_drops_internal_transition() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": {"width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000"},
        "timeline": {
            "tracks": [
                {"id": "v1", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}
            ],
            "items": [
                {"id": "v-a", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 60, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 120, "sourceFps": 30, "sourceDuration": 240, "speed": 2.0, "speedCurve": {"keys": [{"frame": 0, "speed": 1.0, "ease": "smooth"}, {"frame": 60, "speed": 3.0}]}, "embeddedAudioMuted": true}
            ],
            "transitions": [],
            "keyframes": [
                {"itemId": "v-a", "lanes": [{"property": "opacity", "keyframes": [{"id": "k0", "frame": 0, "value": 0.2, "easing": "linear"}, {"id": "k60", "frame": 60, "value": 1.0, "easing": "linear"}]}]}
            ],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    let before_split = s.to_json().expect("before");

    run(
        &mut s,
        Command::SplitItems {
            composition_id: None,
            cuts: vec![crate::commands::SplitCut {
                item_id: "v-a".into(),
                frame: 25,
                new_item_id: Some("v-b".into()),
            }],
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    let after_split = s.to_json().expect("after split");

    run(
        &mut s,
        Command::JoinItems {
            composition_id: None,
            groups: vec![vec!["v-a".into(), "v-b".into()]],
            locked_track_ids: vec![],
        },
    );

    assert_eq!(s.project().timeline.layers.len(), 1);
    let joined = layer(&s, "v-a");
    assert_eq!(joined.duration_in_frames, 60);
    if let Content::Video { clip, .. } = &joined.content {
        let curve = clip.timing.speed_curve.as_ref().expect("coalesced curve");
        assert_eq!(curve.keys.len(), 2);
        assert_eq!(curve.keys[0].frame, 0);
        assert_eq!(curve.keys[1].frame, 60);
        assert!(curve.keys[0].ease_slice.is_none());
    } else {
        panic!("expected video");
    }
    let kf = s
        .project()
        .timeline
        .keyframes
        .get("v-a")
        .expect("merged kf");
    let frames: Vec<f64> = kf.lanes[0].keyframes.iter().map(|k| k.frame).collect();
    assert_eq!(frames, vec![0.0, 60.0]);

    s.undo(None).expect("undo join");
    assert_eq!(s.to_json().expect("after undo join"), after_split);
    s.undo(None).expect("undo split");
    assert_eq!(s.to_json().expect("after undo split"), before_split);
}

#[test]
fn rate_stretch_scales_off_clip_keyframes_stretches_curve_and_ripples_linked_downstream() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": {"width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000"},
        "timeline": {
            "tracks": [
                {"id": "v1", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []},
                {"id": "a1", "kind": "audio", "visible": true, "solo": false, "order": 1, "items": []}
            ],
            "items": [
                {"id": "v1c", "type": "video", "trackId": "v1", "from": 10, "durationInFrames": 30, "mediaId": "m1", "sourceStart": 20, "sourceEnd": 50, "sourceFps": 30, "sourceDuration": 200, "speed": 1, "linkedGroupId": "g1", "embeddedAudioMuted": true},
                {"id": "a1c", "type": "audio", "trackId": "a1", "from": 10, "durationInFrames": 30, "mediaId": "m1", "sourceStart": 20, "sourceFps": 30, "speed": 1, "linkedGroupId": "g1"},
                {"id": "v2c", "type": "video", "trackId": "v1", "from": 40, "durationInFrames": 20, "mediaId": "m1", "sourceStart": 50, "sourceEnd": 70, "sourceFps": 30, "sourceDuration": 200, "speed": 1, "embeddedAudioMuted": true}
            ],
            "transitions": [],
            "keyframes": [
                {"itemId": "v1c", "lanes": [{"property": "opacity", "keyframes": [{"id": "k1", "frame": -20, "value": 0.0, "easing": "ease-in"}, {"id": "k2", "frame": 30, "value": 1.0, "easing": "linear"}]}]}
            ],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    let initial_json = s.to_json().expect("initial");

    run(
        &mut s,
        Command::RateStretch {
            composition_id: None,
            targets: vec![crate::commands::RateStretchTarget {
                item_id: "v1c".into(),
                new_from: 10,
                new_duration: 60,
                new_speed: 0.5,
                linked_item_ids: None,
                keep_speed_curve: false,
            }],
            ripple_mode: crate::commands::RateStretchRippleMode::Always,
            locked_track_ids: vec![],
        },
    );

    assert_eq!(layer(&s, "v1c").duration_in_frames, 60);
    let a1c = s
        .project()
        .timeline
        .audio
        .iter()
        .find(|a| a.id == "a1c")
        .expect("a1c");
    assert_eq!(a1c.duration_in_frames, 60);
    assert!((a1c.speed - 0.5).abs() < 1e-6);
    assert_eq!(layer(&s, "v2c").from, 70);
    let kf = s
        .project()
        .timeline
        .keyframes
        .get("v1c")
        .expect("scaled kf");
    let frames: Vec<f64> = kf.lanes[0].keyframes.iter().map(|k| k.frame).collect();
    assert_eq!(frames, vec![-40.0, 60.0]);

    s.undo(None).expect("undo stretch");
    assert_eq!(s.to_json().expect("restored"), initial_json);
}

#[test]
fn set_speed_curve_mutes_embedded_audio_ripples_overlap_and_undoes() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": {"width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000"},
        "timeline": {
            "tracks": [
                {"id": "v1", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []},
                {"id": "a1", "kind": "audio", "visible": true, "solo": false, "order": 1, "items": []}
            ],
            "items": [
                {"id": "v1c", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 60, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 60, "sourceFps": 30, "sourceDuration": 200, "speed": 1, "linkedGroupId": "g1", "embeddedAudioMuted": false},
                {"id": "a1c", "type": "audio", "trackId": "a1", "from": 0, "durationInFrames": 60, "mediaId": "m1", "sourceStart": 0, "sourceFps": 30, "speed": 1, "linkedGroupId": "g1"}
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    let initial_json = s.to_json().expect("initial");

    run(
        &mut s,
        Command::SetSpeedCurve {
            composition_id: None,
            item_id: "v1c".into(),
            keys: Some(vec![
                crate::timeline::speed::SpeedKey {
                    frame: 0,
                    speed: 0.5,
                    ease: Some(crate::timeline::speed::Ease::Smooth),
                    ease_slice: None,
                },
                crate::timeline::speed::SpeedKey {
                    frame: 60,
                    speed: 1.5,
                    ease: None,
                    ease_slice: None,
                },
            ]),
            linked_item_ids: None,
            locked_track_ids: vec![],
        },
    );

    if let Content::Video {
        clip,
        embedded_audio,
        ..
    } = &layer(&s, "v1c").content
    {
        assert!(clip.timing.speed_curve.is_some());
        assert!(embedded_audio.muted);
    } else {
        panic!("expected video");
    }
    let a1c = s
        .project()
        .timeline
        .audio
        .iter()
        .find(|a| a.id == "a1c")
        .expect("a1c");
    assert_eq!(a1c.duration_in_frames, layer(&s, "v1c").duration_in_frames);

    s.undo(None).expect("undo");
    assert_eq!(s.to_json().expect("restored"), initial_json);
}

#[test]
fn ripple_delete_closes_only_vacated_frames_at_overlapping_transitions() {
    let raw = doc(
        &[
            image("left", "v1", 0, 100),
            image("mid", "v1", 90, 100),
            image("right", "v1", 180, 100),
            image("tail", "v1", 280, 100),
            video("sync", "v2", 0, 380, 0, 30.0, 500),
        ],
        &attachments(
            &[("a", "left", "mid", 10), ("b", "mid", "right", 10)],
            &[("left", &[5]), ("right", &[10])],
        ),
    );
    for (deleted, new_cut, old_cut) in [
        (vec!["mid"], 100, 180),
        (vec!["mid", "right"], 100, 280),
        (vec!["left", "mid"], 0, 180),
    ] {
        let mut s = Session::from_json(&raw, 1).expect("crossfades");
        run(
            &mut s,
            Command::RippleDeleteItems {
                composition_id: None,
                item_ids: strings(&deleted),
                sync_locked_track_ids: strings(&["v2"]),
                locked_track_ids: vec![],
                linked_selection: true,
            },
        );
        if !deleted.contains(&"left") {
            assert_eq!(key_frames(&s, "left"), Some(vec![5.0]));
            assert_eq!(layer(&s, "left").duration_in_frames, 100);
        }
        if !deleted.contains(&"right") {
            assert_eq!(key_frames(&s, "right"), Some(vec![10.0]));
            assert_eq!(layer(&s, "right").from, new_cut);
        }
        assert_eq!(layer(&s, "tail").from, 280 - (old_cut - new_cut));
        let sync = if new_cut == 0 { "sync" } else { "sync-r" };
        assert_eq!(source_at(&s, sync, new_cut), old_cut);
    }
}

#[test]
fn ripple_delete_does_not_overwrite_unselected_audio_under_linked_follower() {
    let mut s = session(&[
        image("cut", "v1", 0, 50),
        video("next", "v1", 50, 100, 0, 30.0, 500)
            .replace(r#""sourceFps""#, r#""linkedGroupId":"g","sourceFps""#),
        audio("next-a", "a1", 50, 100, 0, 30.0)
            .replace(r#""sourceFps""#, r#""linkedGroupId":"g","sourceFps""#),
        audio("intro", "a1", 0, 50, 0, 30.0),
    ]);
    refuse(
        &mut s,
        Command::RippleDeleteItems {
            composition_id: None,
            item_ids: strings(&["cut"]),
            sync_locked_track_ids: strings(&["v2"]),
            locked_track_ids: vec![],
            linked_selection: true,
        },
    );
}

#[test]
fn ripple_delete_items_and_close_gap_propagate_to_sync_locked_tracks_with_exact_undo() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": {"width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000"},
        "timeline": {
            "tracks": [
                {"id": "v1", "kind": "video", "visible": true, "solo": false, "order": 0, "syncLock": true, "items": []},
                {"id": "v2", "kind": "video", "visible": true, "solo": false, "order": 1, "syncLock": true, "items": []}
            ],
            "items": [
                {"id": "c1", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 30, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 30, "sourceFps": 30, "sourceDuration": 200, "speed": 1, "embeddedAudioMuted": true},
                {"id": "c2", "type": "video", "trackId": "v1", "from": 60, "durationInFrames": 30, "mediaId": "m1", "sourceStart": 60, "sourceEnd": 90, "sourceFps": 30, "sourceDuration": 200, "speed": 1, "embeddedAudioMuted": true},
                {"id": "sync", "type": "video", "trackId": "v2", "from": 0, "durationInFrames": 120, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 120, "sourceFps": 30, "sourceDuration": 200, "speed": 1, "embeddedAudioMuted": true}
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    let initial_json = s.to_json().expect("initial");

    // Close the 30-frame gap [30, 60) on v1; sync on v2 splits and removes [30, 60) -> total 90f.
    run(
        &mut s,
        Command::CloseGap {
            composition_id: None,
            track_id: "v1".into(),
            frame: 40,
            sync_locked_track_ids: vec!["v2".into()],
            locked_track_ids: vec![],
        },
    );
    assert_eq!(layer(&s, "c2").from, 30);
    let v2_total: i64 = s
        .project()
        .timeline
        .layers
        .iter()
        .filter(|l| l.track_id == "v2")
        .map(|l| l.duration_in_frames)
        .sum();
    assert_eq!(v2_total, 90);

    // Ripple delete c1 [0, 30) on v1; c2 shifts to 0 and v2 loses [0, 30) -> total 60f.
    run(
        &mut s,
        Command::RippleDeleteItems {
            composition_id: None,
            item_ids: vec!["c1".into()],
            sync_locked_track_ids: vec!["v2".into()],
            locked_track_ids: vec![],
            linked_selection: true,
        },
    );
    assert_eq!(layer(&s, "c2").from, 0);
    let v2_after_del: i64 = s
        .project()
        .timeline
        .layers
        .iter()
        .filter(|l| l.track_id == "v2")
        .map(|l| l.duration_in_frames)
        .sum();
    assert_eq!(v2_after_del, 60);

    s.undo(None).expect("undo ripple delete");
    s.undo(None).expect("undo close gap");
    assert_eq!(s.to_json().expect("restored"), initial_json);
}

#[test]
fn batch_command_applies_atomically_rolls_back_on_error_and_undoes_in_one_step() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": {"width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000"},
        "timeline": {
            "tracks": [
                {"id": "v1", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}
            ],
            "items": [
                {"id": "c1", "type": "image", "trackId": "v1", "from": 0, "durationInFrames": 30, "mediaId": "m1"},
                {"id": "c2", "type": "image", "trackId": "v1", "from": 30, "durationInFrames": 30, "mediaId": "m1"}
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    let initial_json = s.to_json().expect("initial");

    // Mid-batch failure rolls back earlier step leaving project and revision untouched.
    let err = s
        .apply(
            Command::Batch {
                composition_id: None,
                cross_scope: false,
                commands: vec![
                    Command::MoveItem {
                        composition_id: None,
                        item_id: "c1".into(),
                        new_from: 100,
                        new_track_id: None,
                    },
                    Command::MoveItem {
                        composition_id: None,
                        item_id: "missing".into(),
                        new_from: 200,
                        new_track_id: None,
                    },
                ],
            },
            Some(1),
        )
        .expect_err("mid-batch failure must error");
    assert!(matches!(err, SessionError::NotFound { .. }));
    assert_eq!(s.revision(), 1);
    assert_eq!(s.undo_depth(None), 0);
    assert_eq!(s.to_json().expect("unchanged"), initial_json);

    // Valid batch commits as one revision and one undo step.
    let delta = s
        .apply(
            Command::Batch {
                composition_id: None,
                cross_scope: false,
                commands: vec![
                    Command::MoveItem {
                        composition_id: None,
                        item_id: "c1".into(),
                        new_from: 10,
                        new_track_id: None,
                    },
                    Command::MoveItem {
                        composition_id: None,
                        item_id: "c2".into(),
                        new_from: 40,
                        new_track_id: None,
                    },
                ],
            },
            Some(1),
        )
        .expect("batch succeeds");
    assert_eq!(delta.revision, 2);
    assert_eq!(s.undo_depth(None), 1);
    assert_eq!(layer(&s, "c1").from, 10);
    assert_eq!(layer(&s, "c2").from, 40);

    s.undo(None).expect("single undo reverts whole batch");
    assert_eq!(s.to_json().expect("restored"), initial_json);
    s.redo(None).expect("single redo reapplies whole batch");
    assert_eq!(layer(&s, "c1").from, 10);
    assert_eq!(layer(&s, "c2").from, 40);
}

#[test]
fn captions_preserve_role_source_and_remap_across_split_trim_and_join() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-cap",
        "name": "Captions",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [
                {"id": "v1", "kind": "video", "visible": true, "order": 0},
                {"id": "v2", "kind": "video", "visible": true, "order": 1}
            ],
            "items": [
                {"id": "c1", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 90, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 90, "sourceFps": 30, "sourceDuration": 90, "embeddedAudioMuted": true},
                {"id": "cap-l", "type": "text", "trackId": "v2", "from": 5, "durationInFrames": 20, "text": "left", "textRole": "caption", "captionSource": {"type": "transcript", "clipId": "c1", "mediaId": "m1"}},
                {"id": "cap-r", "type": "text", "trackId": "v2", "from": 50, "durationInFrames": 20, "text": "right", "textRole": "caption", "captionSource": {"type": "transcript", "clipId": "c1", "mediaId": "m1"}}
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");

    // Split c1 at 40 -> cap-r remaps captionSource.clipId to c1-r, cap-l stays on c1.
    run(
        &mut s,
        Command::SplitItems {
            composition_id: None,
            cuts: vec![SplitCut {
                item_id: "c1".into(),
                frame: 40,
                new_item_id: Some("c1-r".into()),
            }],
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    let reloaded = Session::from_json(&s.to_json().expect("json"), 2).expect("reload");
    let text_meta = |sess: &Session, id: &str| {
        let Content::Text(ts) = &layer(sess, id).content else {
            panic!("expected text {id}");
        };
        (
            ts.text_role.clone(),
            ts.caption_source.as_ref().map(|c| c.clip_id.clone()),
        )
    };
    assert_eq!(
        text_meta(&reloaded, "cap-l"),
        (Some("caption".into()), Some("c1".into()))
    );
    assert_eq!(
        text_meta(&reloaded, "cap-r"),
        (Some("caption".into()), Some("c1-r".into()))
    );

    // Two consecutive edge trims on c1-r using cap-r still work because captionSource persisted.
    run(
        &mut s,
        Command::EdgeTrim {
            composition_id: None,
            item_id: "c1-r".into(),
            edge: TrimEdge::Start,
            delta: 15,
            linked_item_ids: None,
            locked_track_ids: vec![],
            break_transition_ids: vec![],
            attached_captions: vec![AttachedCaption {
                caption_id: "cap-r".into(),
                clip_id: "c1-r".into(),
            }],
            media_durations: BTreeMap::new(),
        },
    );
    assert_eq!(layer(&s, "cap-r").from, 55);
    assert_eq!(layer(&s, "cap-r").duration_in_frames, 15);
    run(
        &mut s,
        Command::EdgeTrim {
            composition_id: None,
            item_id: "c1-r".into(),
            edge: TrimEdge::End,
            delta: -25,
            linked_item_ids: None,
            locked_track_ids: vec![],
            break_transition_ids: vec![],
            attached_captions: vec![AttachedCaption {
                caption_id: "cap-r".into(),
                clip_id: "c1-r".into(),
            }],
            media_durations: BTreeMap::new(),
        },
    );
    assert_eq!(layer(&s, "cap-r").from, 55);
    assert_eq!(layer(&s, "cap-r").duration_in_frames, 10);

    // Undo back to split, then join c1 + c1-r -> cap-r remaps back to c1.
    s.undo(None).expect("undo trim 2");
    s.undo(None).expect("undo trim 1");
    run(
        &mut s,
        Command::JoinItems {
            composition_id: None,
            groups: vec![vec!["c1".into(), "c1-r".into()]],
            locked_track_ids: vec![],
        },
    );
    let reloaded_join = Session::from_json(&s.to_json().expect("json"), 3).expect("reload");
    assert_eq!(
        text_meta(&reloaded_join, "cap-r"),
        (Some("caption".into()), Some("c1".into()))
    );
}

#[test]
fn set_speed_curve_constant_round_trips_and_leaves_audio_active() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-const-curve",
        "name": "ConstCurve",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [{"id": "v1", "kind": "video", "visible": true, "order": 0}],
            "items": [
                {"id": "v1", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 60, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 60, "sourceFps": 30, "sourceDuration": 120, "speed": 1}
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    run(
        &mut s,
        Command::SetSpeedCurve {
            composition_id: None,
            item_id: "v1".into(),
            keys: Some(vec![crate::timeline::speed::SpeedKey {
                frame: 0,
                speed: 2.0,
                ease: Some(crate::timeline::speed::Ease::Linear),
                ease_slice: None,
            }]),
            linked_item_ids: Some(vec![]),
            locked_track_ids: vec![],
        },
    );
    let Content::Video {
        clip,
        embedded_audio,
        ..
    } = &layer(&s, "v1").content
    else {
        panic!("expected video");
    };
    assert!(clip.timing.speed_curve.is_none());
    assert_eq!(clip.timing.speed, Some(2.0));
    assert!(!embedded_audio.muted);
    // Serialized project MUST reopen cleanly!
    let json = s.to_json().expect("to_json");
    let reopened = Session::from_json(&json, 2).expect("reopen constant curve project");
    assert_eq!(layer(&reopened, "v1").duration_in_frames, 30);
}

#[test]
fn batch_rejects_mixed_composition_scope() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-batch-scope",
        "name": "BatchScope",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [{"id": "v1", "kind": "video", "visible": true, "order": 0}],
            "items": [{"id": "a", "type": "image", "trackId": "v1", "from": 0, "durationInFrames": 30, "mediaId": "m1"}],
            "transitions": [],
            "keyframes": [],
            "compositions": [{
                "id": "comp-c",
                "name": "C",
                "fps": 30,
                "durationInFrames": 60,
                "width": 1280,
                "height": 720,
                "tracks": [{"id": "cv1", "kind": "video", "visible": true, "order": 0}],
                "items": [{"id": "b", "type": "image", "trackId": "cv1", "from": 0, "durationInFrames": 30, "mediaId": "m1"}],
                "transitions": [],
                "keyframes": []
            }]
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    let before = s.to_json().expect("before");
    let err = s
        .apply(
            Command::Batch {
                composition_id: None,
                cross_scope: false,
                commands: vec![
                    Command::MoveItem {
                        composition_id: Some("comp-c".into()),
                        item_id: "b".into(),
                        new_from: 10,
                        new_track_id: None,
                    },
                    Command::MoveItem {
                        composition_id: None,
                        item_id: "a".into(),
                        new_from: 5,
                        new_track_id: None,
                    },
                ],
            },
            Some(1),
        )
        .expect_err("mixed-scope batch must be rejected");
    assert!(matches!(err, SessionError::Invalid { .. }));
    assert_eq!(s.to_json().expect("unchanged"), before);
}

#[test]
fn rate_stretch_multi_target_accumulates_shifts_without_overlap() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-multi-stretch",
        "name": "MultiStretch",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [{"id": "v1", "kind": "video", "visible": true, "order": 0}],
            "items": [
                {"id": "a", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 30, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 30, "sourceFps": 30, "sourceDuration": 120, "speed": 1, "embeddedAudioMuted": true},
                {"id": "b", "type": "video", "trackId": "v1", "from": 30, "durationInFrames": 30, "mediaId": "m1", "sourceStart": 30, "sourceEnd": 60, "sourceFps": 30, "sourceDuration": 120, "speed": 1, "embeddedAudioMuted": true},
                {"id": "c", "type": "video", "trackId": "v1", "from": 60, "durationInFrames": 30, "mediaId": "m1", "sourceStart": 60, "sourceEnd": 90, "sourceFps": 30, "sourceDuration": 120, "speed": 1, "embeddedAudioMuted": true}
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    run(
        &mut s,
        Command::RateStretch {
            composition_id: None,
            targets: vec![
                RateStretchTarget {
                    item_id: "b".into(),
                    new_from: 30,
                    new_duration: 60,
                    new_speed: 0.5,
                    linked_item_ids: Some(vec![]),
                    keep_speed_curve: false,
                },
                RateStretchTarget {
                    item_id: "a".into(),
                    new_from: 0,
                    new_duration: 60,
                    new_speed: 0.5,
                    linked_item_ids: Some(vec![]),
                    keep_speed_curve: false,
                },
            ],
            ripple_mode: RateStretchRippleMode::Always,
            locked_track_ids: vec![],
        },
    );
    assert_eq!(layer(&s, "a").from, 0);
    assert_eq!(layer(&s, "a").duration_in_frames, 60);
    assert_eq!(layer(&s, "b").from, 60);
    assert_eq!(layer(&s, "b").duration_in_frames, 60);
    assert_eq!(layer(&s, "c").from, 120);
    assert_eq!(layer(&s, "c").duration_in_frames, 30);
}

#[test]
fn join_items_handles_reversed_windows_restores_fade_out_and_rejects_mismatched_media() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-join-rev",
        "name": "JoinRev",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [
                {"id": "v1", "kind": "video", "visible": true, "order": 0},
                {"id": "a1", "kind": "audio", "visible": true, "order": 1}
            ],
            "items": [
                {"id": "vr", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 60, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 60, "sourceFps": 30, "sourceDuration": 120, "speed": 1, "isReversed": true, "fadeIn": 0.25, "fadeOut": 0.5, "embeddedAudioMuted": true},
                {"id": "ar", "type": "audio", "trackId": "a1", "from": 0, "durationInFrames": 60, "mediaId": "m1", "sourceStart": 0, "sourceFps": 30, "speed": 1, "isReversed": true, "audioFadeIn": 0.2, "audioFadeOut": 0.4},
                {"id": "other", "type": "video", "trackId": "v1", "from": 60, "durationInFrames": 30, "mediaId": "m-other", "sourceStart": 0, "sourceEnd": 30, "sourceFps": 30, "sourceDuration": 60, "speed": 1, "isReversed": true, "embeddedAudioMuted": true}
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    let expected_frames: Vec<i64> = (0..60).map(|f| source_at(&s, "vr", f)).collect();
    run(
        &mut s,
        Command::SplitItems {
            composition_id: None,
            cuts: vec![
                SplitCut {
                    item_id: "vr".into(),
                    frame: 30,
                    new_item_id: Some("vr-r".into()),
                },
                SplitCut {
                    item_id: "ar".into(),
                    frame: 30,
                    new_item_id: Some("ar-r".into()),
                },
            ],
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    // Joining clips with mismatched media must be rejected.
    let err = s
        .apply(
            Command::JoinItems {
                composition_id: None,
                groups: vec![vec!["vr-r".into(), "other".into()]],
                locked_track_ids: vec![],
            },
            None,
        )
        .expect_err("mismatched media join must fail");
    assert!(matches!(err, SessionError::Invalid { .. }));

    run(
        &mut s,
        Command::JoinItems {
            composition_id: None,
            groups: vec![
                vec!["vr".into(), "vr-r".into()],
                vec!["ar".into(), "ar-r".into()],
            ],
            locked_track_ids: vec![],
        },
    );
    let rejoined_frames: Vec<i64> = (0..60).map(|f| source_at(&s, "vr", f)).collect();
    assert_eq!(rejoined_frames, expected_frames);
    assert!((layer(&s, "vr").fade_out_seconds - 0.5).abs() < 1e-6);
    assert!((audio_item(&s, "ar").source_start_exact - 0.0).abs() < 1e-6);
    assert!((audio_item(&s, "ar").fade_out.0 - 0.4).abs() < 1e-6);
}

#[test]
fn close_gap_relinks_sync_locked_split_halves_and_ripple_delete_moves_attached_captions() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-sync-relink",
        "name": "SyncRelink",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [
                {"id": "v1", "kind": "video", "visible": true, "order": 0, "syncLock": true},
                {"id": "v2", "kind": "video", "visible": true, "order": 1, "syncLock": true},
                {"id": "a2", "kind": "audio", "visible": true, "order": 2, "syncLock": true},
                {"id": "cap-t", "kind": "video", "visible": true, "order": 3, "syncLock": false}
            ],
            "items": [
                {"id": "v1-a", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 30, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 30, "sourceFps": 30, "sourceDuration": 120, "embeddedAudioMuted": true},
                {"id": "v1-b", "type": "video", "trackId": "v1", "from": 60, "durationInFrames": 30, "mediaId": "m1", "sourceStart": 60, "sourceEnd": 90, "sourceFps": 30, "sourceDuration": 120, "embeddedAudioMuted": true},
                {"id": "v2-span", "type": "video", "trackId": "v2", "from": 0, "durationInFrames": 120, "mediaId": "m2", "sourceStart": 0, "sourceEnd": 120, "sourceFps": 30, "sourceDuration": 120, "linkedGroupId": "grp-2", "embeddedAudioMuted": true},
                {"id": "a2-span", "type": "audio", "trackId": "a2", "from": 0, "durationInFrames": 120, "mediaId": "m2", "sourceStart": 0, "sourceFps": 30, "linkedGroupId": "grp-2"},
                {"id": "cap-a", "type": "text", "trackId": "cap-t", "from": 0, "durationInFrames": 25, "text": "A", "textRole": "caption", "captionSource": {"type": "transcript", "clipId": "v1-a", "mediaId": "m1"}},
                {"id": "cap-b", "type": "text", "trackId": "cap-t", "from": 65, "durationInFrames": 20, "text": "B", "textRole": "caption", "captionSource": {"type": "transcript", "clipId": "v1-b", "mediaId": "m1"}}
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");

    // CloseGap [30, 60) on v1 splits linked v2-span & a2-span; right halves must get a distinct group!
    let gap_delta = s
        .apply(
            Command::CloseGap {
                composition_id: None,
                track_id: "v1".into(),
                frame: 40,
                sync_locked_track_ids: vec!["v1".into(), "v2".into(), "a2".into()],
                locked_track_ids: vec![],
            },
            Some(1),
        )
        .expect("closeGap");
    assert_eq!(gap_delta.split_origins.len(), 2);
    let v2_right_id = gap_delta
        .split_origins
        .iter()
        .find(|(src, _)| src == "v2-span")
        .expect("v2 split origin")
        .1
        .clone();
    let a2_right_id = gap_delta
        .split_origins
        .iter()
        .find(|(src, _)| src == "a2-span")
        .expect("a2 split origin")
        .1
        .clone();
    let v2_left_grp = layer(&s, "v2-span").linked_group_id.clone();
    let v2_right_grp = layer(&s, &v2_right_id).linked_group_id.clone();
    let a2_right_grp = audio_item(&s, &a2_right_id).linked_group_id.clone();
    assert_eq!(v2_left_grp.as_deref(), Some("grp-2"));
    assert!(v2_right_grp.is_some());
    assert_ne!(v2_right_grp, v2_left_grp);
    assert_eq!(v2_right_grp, a2_right_grp);
    // cap-b followed v1-b from 65 -> 35 even though cap-t is not sync-locked!
    assert_eq!(layer(&s, "cap-b").from, 35);

    // RippleDelete v1-a deletes cap-a and shifts v1-b (30->0) and cap-b (35->5)!
    run(
        &mut s,
        Command::RippleDeleteItems {
            composition_id: None,
            item_ids: vec!["v1-a".into()],
            sync_locked_track_ids: vec![],
            locked_track_ids: vec![],
            linked_selection: true,
        },
    );
    assert!(s.project().timeline.layers.iter().all(|l| l.id != "cap-a"));
    assert_eq!(layer(&s, "v1-b").from, 0);
    assert_eq!(layer(&s, "cap-b").from, 5);
}

#[test]
fn edge_trim_rejects_non_caption_and_unrelated_transition_ids() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-guard",
        "name": "Guard",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [
                {"id": "v1", "kind": "video", "visible": true, "order": 0},
                {"id": "v2", "kind": "video", "visible": true, "order": 1}
            ],
            "items": [
                {"id": "a", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 60, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 60, "sourceFps": 30, "sourceDuration": 120, "embeddedAudioMuted": true},
                {"id": "b", "type": "video", "trackId": "v2", "from": 0, "durationInFrames": 20, "mediaId": "m2", "sourceStart": 0, "sourceEnd": 20, "sourceFps": 30, "sourceDuration": 120, "embeddedAudioMuted": true},
                {"id": "c", "type": "video", "trackId": "v2", "from": 20, "durationInFrames": 40, "mediaId": "m2", "sourceStart": 20, "sourceEnd": 60, "sourceFps": 30, "sourceDuration": 120, "embeddedAudioMuted": true}
            ],
            "transitions": [
                {"id": "tr-bc", "trackId": "v2", "leftClipId": "b", "rightClipId": "c", "type": "crossfade", "presentation": "fade", "durationInFrames": 10}
            ],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");

    // Passing a video clip as attached caption must be rejected, never deleted.
    let err = s
        .apply(
            Command::EdgeTrim {
                composition_id: None,
                item_id: "a".into(),
                edge: TrimEdge::Start,
                delta: 30,
                linked_item_ids: None,
                locked_track_ids: vec![],
                break_transition_ids: vec![],
                attached_captions: vec![AttachedCaption {
                    caption_id: "b".into(),
                    clip_id: "a".into(),
                }],
                media_durations: BTreeMap::new(),
            },
            Some(1),
        )
        .expect_err("non-caption item must be refused");
    assert!(matches!(err, SessionError::Invalid { .. }));
    assert_eq!(layer(&s, "b").duration_in_frames, 20);

    // Passing an unrelated transition in break_transition_ids must be rejected.
    let err = s
        .apply(
            Command::EdgeTrim {
                composition_id: None,
                item_id: "a".into(),
                edge: TrimEdge::End,
                delta: -10,
                linked_item_ids: None,
                locked_track_ids: vec![],
                break_transition_ids: vec!["tr-bc".into()],
                attached_captions: vec![],
                media_durations: BTreeMap::new(),
            },
            Some(1),
        )
        .expect_err("unrelated transition must be refused");
    assert!(matches!(err, SessionError::Invalid { .. }));
    assert_eq!(s.project().timeline.transitions.len(), 1);
}

#[test]
fn slide_reversed_fractional_continuity_at_single_frame_24_in_30() {
    let rev_clip = r#"{"id":"v1","type":"video","trackId":"v1","from":0,"durationInFrames":90,"mediaId":"m1","sourceStart":28,"sourceEnd":100,"sourceFps":24,"sourceDuration":200,"speed":1,"isReversed":true,"embeddedAudioMuted":true,"originId":"take-rev"}"#;
    let mut base = session(&[rev_clip.into()]);
    let expected_full: Vec<i64> = (0..90).map(|f| source_at(&base, "v1", f)).collect();
    run(
        &mut base,
        Command::SplitItems {
            composition_id: None,
            cuts: vec![
                SplitCut {
                    item_id: "v1".into(),
                    frame: 30,
                    new_item_id: Some("v1-m".into()),
                },
                SplitCut {
                    item_id: "v1".into(),
                    frame: 60,
                    new_item_id: Some("v1-r".into()),
                },
            ],
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    let split_json = base.to_json().expect("split json");
    for delta in [1, -1, 11, -11] {
        let mut s = Session::from_json(&split_json, 1).expect("parse");
        run(&mut s, slide("v1-m", delta, &[]));
        let l_end = layer(&s, "v1").duration_in_frames;
        let m_from = layer(&s, "v1-m").from;
        let m_end = m_from + layer(&s, "v1-m").duration_in_frames;
        assert_eq!(m_from, l_end);
        for f in 0..l_end {
            assert_eq!(
                source_at(&s, "v1", f),
                expected_full[f as usize],
                "delta {delta} left f={f}"
            );
        }
        for f in m_from..m_end {
            assert_eq!(
                source_at(&s, "v1-m", f),
                expected_full[f as usize],
                "delta {delta} mid f={f}"
            );
        }
        for f in m_end..90 {
            assert_eq!(
                source_at(&s, "v1-r", f),
                expected_full[f as usize],
                "delta {delta} right f={f}"
            );
        }
    }
}

#[test]
fn split_items_blocks_cut_inside_overlapping_transition_window() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-ov",
        "name": "Overlap",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [{"id": "v1", "kind": "video", "visible": true, "order": 0}],
            "items": [
                {"id": "a", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 60, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 60, "sourceFps": 30, "sourceDuration": 120, "embeddedAudioMuted": true},
                {"id": "b", "type": "video", "trackId": "v1", "from": 40, "durationInFrames": 60, "mediaId": "m2", "sourceStart": 0, "sourceEnd": 60, "sourceFps": 30, "sourceDuration": 120, "embeddedAudioMuted": true}
            ],
            "transitions": [
                {"id": "tr1", "trackId": "v1", "leftClipId": "a", "rightClipId": "b", "type": "crossfade", "presentation": "fade", "durationInFrames": 20, "alignment": 0.5}
            ],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    // Frame 45 is inside the actual [40, 60) overlap even though nominal left_portion is 10 (50..60).
    let err = s
        .apply(
            Command::SplitItems {
                composition_id: None,
                cuts: vec![SplitCut {
                    item_id: "a".into(),
                    frame: 45,
                    new_item_id: Some("a-r".into()),
                }],
                locked_track_ids: vec![],
                split_group_ids: None,
            },
            Some(1),
        )
        .expect_err("split inside overlap window must be refused");
    assert!(matches!(err, SessionError::Invalid { .. }));
    // Frame 35 is outside [40, 60) and succeeds.
    run(
        &mut s,
        Command::SplitItems {
            composition_id: None,
            cuts: vec![SplitCut {
                item_id: "a".into(),
                frame: 35,
                new_item_id: Some("a-r".into()),
            }],
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    assert_eq!(layer(&s, "a").duration_in_frames, 35);
}

#[test]
fn reversed_clip_from_source_zero_with_step_lt_one_splits_and_head_trims() {
    // 0.5x reversed clip starting at sourceStart 0 with duration 5 (floor sourceEnd = 2):
    // splitting at frame 2 and head-trimming must succeed rather than failing on floored tail.
    let slow_rev = r#"{"id":"v1","type":"video","trackId":"v1","from":0,"durationInFrames":5,"mediaId":"m1","sourceStart":0,"sourceEnd":2,"sourceFps":30,"sourceDuration":60,"speed":0.5,"isReversed":true,"embeddedAudioMuted":true}"#;
    let mut s = session(&[slow_rev.into()]);
    run(
        &mut s,
        Command::SplitItems {
            composition_id: None,
            cuts: vec![SplitCut {
                item_id: "v1".into(),
                frame: 2,
                new_item_id: Some("v1-r".into()),
            }],
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    assert_eq!(layer(&s, "v1").duration_in_frames, 2);
    assert_eq!(layer(&s, "v1-r").duration_in_frames, 3);

    // 24-in-30 reversed clip starting at sourceStart 0: head trim must succeed too.
    let rate_rev = r#"{"id":"v2","type":"video","trackId":"v1","from":0,"durationInFrames":11,"mediaId":"m1","sourceStart":0,"sourceEnd":8,"sourceFps":24,"sourceDuration":60,"speed":1,"isReversed":true,"embeddedAudioMuted":true}"#;
    let mut s2 = session(&[rate_rev.into()]);
    run(
        &mut s2,
        Command::EdgeTrim {
            composition_id: None,
            item_id: "v2".into(),
            edge: TrimEdge::Start,
            delta: 3,
            linked_item_ids: None,
            locked_track_ids: vec![],
            break_transition_ids: vec![],
            attached_captions: vec![],
            media_durations: BTreeMap::new(),
        },
    );
    assert_eq!(layer(&s2, "v2").from, 3);
    assert_eq!(layer(&s2, "v2").duration_in_frames, 8);
}

#[test]
fn edge_trim_clamps_before_overlapping_kept_transition_partner() {
    let mut s = Session::from_json(
        &crossfaded(
            &[
                video("a", "v1", 0, 60, 0, 30.0, 200),
                video("b", "v1", 60, 60, 60, 30.0, 200),
            ],
            20,
            Some(0.5),
            FPS,
        ),
        1,
    )
    .expect("parse");
    let err = s
        .apply(
            Command::EdgeTrim {
                composition_id: None,
                item_id: "a".into(),
                edge: TrimEdge::End,
                delta: 10,
                linked_item_ids: Some(vec![]),
                locked_track_ids: vec![],
                break_transition_ids: vec![],
                attached_captions: vec![],
                media_durations: BTreeMap::new(),
            },
            Some(1),
        )
        .expect_err("extending end over adjacent transition partner must clamp to 0");
    assert!(matches!(err, SessionError::Invalid { .. }));
    assert_eq!(layer(&s, "a").duration_in_frames, 60);
}

#[test]
fn set_motion_blur_and_smooth_edit_batch_undo_in_one_step() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-smooth-batch",
        "name": "SmoothBatch",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [{"id": "v1", "kind": "video", "visible": true, "order": 0}],
            "items": [
                {"id": "v1", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 60, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 60, "sourceFps": 30, "sourceDuration": 120, "speed": 1}
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    let initial_json = s.to_json().expect("initial");

    run(
        &mut s,
        Command::Batch {
            composition_id: None,
            cross_scope: false,
            commands: vec![
                Command::SetSpeedCurve {
                    composition_id: None,
                    item_id: "v1".into(),
                    keys: Some(vec![
                        crate::timeline::speed::SpeedKey {
                            frame: 0,
                            speed: 2.0,
                            ease: Some(crate::timeline::speed::Ease::EaseOut),
                            ease_slice: None,
                        },
                        crate::timeline::speed::SpeedKey {
                            frame: 30,
                            speed: 0.5,
                            ease: Some(crate::timeline::speed::Ease::EaseIn),
                            ease_slice: None,
                        },
                        crate::timeline::speed::SpeedKey {
                            frame: 60,
                            speed: 2.0,
                            ease: None,
                            ease_slice: None,
                        },
                    ]),
                    linked_item_ids: Some(vec![]),
                    locked_track_ids: vec![],
                },
                Command::SetMotionBlur {
                    composition_id: None,
                    item_id: "v1".into(),
                    motion_blur: Some(crate::commands::MotionBlurPatch {
                        shutter_degrees: 180.0,
                        smooth_slow_motion: Some("optical-flow".into()),
                        flow_detail: None,
                        flow_edges: None,
                    }),
                },
                Command::ClearKeyframeLane {
                    composition_id: None,
                    item_id: "v1".into(),
                    property: "width".into(),
                },
                Command::SetKeyframe {
                    composition_id: None,
                    item_id: "v1".into(),
                    property: "width".into(),
                    frame: 0.0,
                    value: crate::commands::CommandPropertyValue::Scalar(1280.0),
                    easing: "ease-in-out".into(),
                },
            ],
        },
    );
    let Content::Video { motion_blur, .. } = &layer(&s, "v1").content else {
        panic!("expected video");
    };
    assert!(motion_blur.is_some());
    assert_eq!(
        motion_blur.as_ref().and_then(|m| m.smooth_slow_motion),
        Some(crate::timeline::motion_blur::SmoothSlowMotion::OpticalFlow)
    );
    assert!(s.project().timeline.keyframes.contains_key("v1"));
    s.undo(None).expect("single undo restores everything");
    assert_eq!(s.to_json().expect("restored"), initial_json);
}

#[test]
fn rate_stretch_overlap_only_preserves_upstream_and_shifts_attached_captions() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-rs-cap",
        "name": "RsCap",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [
                {"id": "v1", "kind": "video", "visible": true, "order": 0},
                {"id": "c1", "kind": "video", "visible": true, "order": 1}
            ],
            "items": [
                {"id": "up1", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 20, "mediaId": "m0", "sourceStart": 0, "sourceEnd": 20, "sourceFps": 30, "sourceDuration": 60, "embeddedAudioMuted": true},
                {"id": "up2", "type": "video", "trackId": "v1", "from": 10, "durationInFrames": 20, "mediaId": "m0", "sourceStart": 0, "sourceEnd": 20, "sourceFps": 30, "sourceDuration": 60, "embeddedAudioMuted": true},
                {"id": "mid", "type": "video", "trackId": "v1", "from": 40, "durationInFrames": 30, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 30, "sourceFps": 30, "sourceDuration": 60, "embeddedAudioMuted": true},
                {"id": "after", "type": "video", "trackId": "v1", "from": 70, "durationInFrames": 30, "mediaId": "m2", "sourceStart": 0, "sourceEnd": 30, "sourceFps": 30, "sourceDuration": 60, "embeddedAudioMuted": true},
                {"id": "cap", "type": "text", "trackId": "c1", "from": 75, "durationInFrames": 15, "text": "Hi", "textRole": "caption", "captionSource": {"type": "transcript", "clipId": "after", "mediaId": "m2"}}
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    run(
        &mut s,
        Command::RateStretch {
            composition_id: None,
            targets: vec![crate::commands::RateStretchTarget {
                item_id: "mid".into(),
                new_from: 40,
                new_duration: 60,
                new_speed: 0.5,
                linked_item_ids: Some(vec![]),
                keep_speed_curve: false,
            }],
            ripple_mode: crate::commands::RateStretchRippleMode::OverlapOnly,
            locked_track_ids: vec![],
        },
    );
    // Upstream pre-existing overlap (up1 [0,20), up2 [10,30)) must NOT be touched!
    assert_eq!(layer(&s, "up2").from, 10);
    // Downstream `after` pushed 70 -> 100 and its attached `cap` followed 75 -> 105!
    assert_eq!(layer(&s, "after").from, 100);
    assert_eq!(layer(&s, "cap").from, 105);
}

#[test]
fn smooth_edit_timeline_batch_with_fractional_offset_and_single_undo() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-smooth-tl",
        "name": "SmoothTl",
        "metadata": {"width": 1920, "height": 1080, "fps": 30},
        "timeline": {
            "tracks": [
                {"id": "v1", "kind": "video", "visible": true, "order": 0},
                {"id": "a1", "kind": "audio", "visible": true, "order": 1}
            ],
            "items": [
                {"id": "v1", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 90, "mediaId": "m1", "sourceStart": 20, "sourceEnd": 92, "sourceFrameOffset": {"num": 4, "den": 5}, "sourceFps": 24, "sourceDuration": 300, "embeddedAudioMuted": true},
                {"id": "v2", "type": "video", "trackId": "v1", "from": 90, "durationInFrames": 90, "mediaId": "m2", "sourceStart": 20, "sourceEnd": 92, "sourceFps": 24, "sourceDuration": 300, "embeddedAudioMuted": true},
                {"id": "song", "type": "audio", "trackId": "a1", "from": 0, "durationInFrames": 240, "mediaId": "m3", "sourceStart": 0, "sourceEnd": 240, "sourceFps": 30, "sourceDuration": 240}
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    let initial_json = s.to_json().expect("initial");

    // Simulate an `applySmoothPlan`-style single atomic Batch: park -> trim -> speed curve ->
    // motion blur -> zoom keyframes -> place sequentially -> crossfade transition.
    run(
        &mut s,
        Command::Batch {
            composition_id: None,
            cross_scope: false,
            commands: vec![
                Command::MoveItem {
                    composition_id: None,
                    item_id: "v1".into(),
                    new_from: 1000,
                    new_track_id: None,
                },
                Command::MoveItem {
                    composition_id: None,
                    item_id: "v2".into(),
                    new_from: 1500,
                    new_track_id: None,
                },
                Command::EdgeTrim {
                    composition_id: None,
                    item_id: "v1".into(),
                    edge: TrimEdge::End,
                    delta: -10,
                    linked_item_ids: Some(vec![]),
                    locked_track_ids: vec![],
                    break_transition_ids: vec![],
                    attached_captions: vec![],
                    media_durations: Default::default(),
                },
                Command::SetSpeedCurve {
                    composition_id: None,
                    item_id: "v1".into(),
                    keys: Some(vec![
                        crate::timeline::speed::SpeedKey {
                            frame: 0,
                            speed: 2.0,
                            ease: Some(crate::timeline::speed::Ease::EaseOut),
                            ease_slice: None,
                        },
                        crate::timeline::speed::SpeedKey {
                            frame: 40,
                            speed: 0.6,
                            ease: Some(crate::timeline::speed::Ease::EaseIn),
                            ease_slice: None,
                        },
                        crate::timeline::speed::SpeedKey {
                            frame: 80,
                            speed: 2.0,
                            ease: Some(crate::timeline::speed::Ease::Linear),
                            ease_slice: None,
                        },
                    ]),
                    linked_item_ids: Some(vec![]),
                    locked_track_ids: vec![],
                },
                Command::SetMotionBlur {
                    composition_id: None,
                    item_id: "v1".into(),
                    motion_blur: Some(crate::commands::MotionBlurPatch {
                        shutter_degrees: 180.0,
                        smooth_slow_motion: Some("optical-flow".into()),
                        flow_detail: None,
                        flow_edges: None,
                    }),
                },
                Command::SetKeyframe {
                    composition_id: None,
                    item_id: "v1".into(),
                    property: "width".into(),
                    frame: 0.0,
                    value: crate::commands::CommandPropertyValue::Scalar(1920.0),
                    easing: "ease-in-out".into(),
                },
                Command::SetKeyframe {
                    composition_id: None,
                    item_id: "v1".into(),
                    property: "width".into(),
                    frame: 50.0,
                    value: crate::commands::CommandPropertyValue::Scalar(2073.6),
                    easing: "ease-in-out".into(),
                },
                Command::MoveItem {
                    composition_id: None,
                    item_id: "v1".into(),
                    new_from: 0,
                    new_track_id: Some("v1".into()),
                },
                Command::MoveItem {
                    composition_id: None,
                    item_id: "v2".into(),
                    new_from: 65,
                    new_track_id: Some("v1".into()),
                },
            ],
        },
    );

    let v1 = layer(&s, "v1");
    assert_eq!(v1.from, 0);
    let Content::Video { clip, .. } = &v1.content else {
        panic!("expected video");
    };
    assert!(clip.timing.speed_curve.is_some());
    assert!(clip.timing.remainder.is_none());
    assert_eq!(s.undo_depth(None), 1);

    // One undo restores the exact initial JSON (including fractional sourceFrameOffset 4/5).
    s.undo(None).expect("single undo restores entire timeline");
    assert_eq!(s.to_json().expect("restored"), initial_json);
}

#[test]
fn join_rejects_discontinuous_source_mismatched_speed_and_origin_and_freeze_shifts_downstream_captions()
 {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-w1-polish",
        "name": "W1Polish",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [
                {"id": "v1", "kind": "video", "visible": true, "order": 0},
                {"id": "cap", "kind": "video", "visible": true, "order": 1}
            ],
            "items": [
                {"id": "a", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 30, "mediaId": "m1", "originId": "orig-1", "sourceStart": 0, "sourceEnd": 30, "sourceFps": 30, "sourceDuration": 300, "speed": 1, "embeddedAudioMuted": true},
                {"id": "b-gap", "type": "video", "trackId": "v1", "from": 30, "durationInFrames": 30, "mediaId": "m1", "originId": "orig-1", "sourceStart": 100, "sourceEnd": 130, "sourceFps": 30, "sourceDuration": 300, "speed": 1, "embeddedAudioMuted": true},
                {"id": "c-spd", "type": "video", "trackId": "v1", "from": 60, "durationInFrames": 30, "mediaId": "m1", "originId": "orig-1", "sourceStart": 130, "sourceEnd": 190, "sourceFps": 30, "sourceDuration": 300, "speed": 2, "embeddedAudioMuted": true},
                {"id": "cap-b", "type": "text", "trackId": "cap", "from": 35, "durationInFrames": 10, "text": "Downstream", "textRole": "caption", "captionSource": {"type": "transcript", "clipId": "b-gap", "mediaId": "m1"}}
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");

    // Discontinuous source [0..30] and [100..130] must be refused.
    let err = s
        .apply(
            Command::JoinItems {
                composition_id: None,
                groups: vec![vec!["a".into(), "b-gap".into()]],
                locked_track_ids: vec![],
            },
            Some(1),
        )
        .expect_err("discontinuous source join must fail");
    assert!(matches!(err, SessionError::Invalid { .. }));

    // Mismatched constant speed (1x vs 2x) must be refused.
    let err = s
        .apply(
            Command::JoinItems {
                composition_id: None,
                groups: vec![vec!["b-gap".into(), "c-spd".into()]],
                locked_track_ids: vec![],
            },
            Some(1),
        )
        .expect_err("mismatched speed join must fail");
    assert!(matches!(err, SessionError::Invalid { .. }));

    // InsertFreezeFrame on `a` shifts `b-gap` by +15 AND shifts `cap-b` by +15!
    run(
        &mut s,
        Command::InsertFreezeFrame {
            composition_id: None,
            item_id: "a".into(),
            frame: 10,
            freeze_duration: 15,
            freeze_item_id: "freeze-1".into(),
            right_item_id: "a-right".into(),
            media_id: "img-1".into(),
            source_width: Some(1280),
            source_height: Some(720),
            locked_track_ids: vec![],
        },
    );
    assert_eq!(layer(&s, "b-gap").from, 45);
    assert_eq!(layer(&s, "cap-b").from, 50);
}

#[test]
fn overlap_only_fixed_point_pushes_neighbors_of_linked_companion_on_earlier_track() {
    // Track "a1" sorts lexicographically BEFORE "v1". Stretching `v1-a` pushes `v1-b`,
    // which is linked to `a1-b` (shifted earlier on `a1`); fixed-point pass must push `a1-c`
    // so `a1-b` does not end up overlapping `a1-c`!
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-overlap-fp",
        "name": "OverlapFP",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [
                {"id": "a1", "kind": "audio", "visible": true, "order": 1},
                {"id": "v1", "kind": "video", "visible": true, "order": 0}
            ],
            "items": [
                {"id": "v1-a", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 30, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 30, "sourceFps": 30, "sourceDuration": 120, "speed": 1, "embeddedAudioMuted": true},
                {"id": "v1-b", "type": "video", "trackId": "v1", "from": 30, "durationInFrames": 30, "mediaId": "m2", "sourceStart": 0, "sourceEnd": 30, "sourceFps": 30, "sourceDuration": 120, "speed": 1, "linkedGroupId": "grp-b", "embeddedAudioMuted": true},
                {"id": "a1-b", "type": "audio", "trackId": "a1", "from": 20, "durationInFrames": 30, "mediaId": "m2", "sourceStart": 0, "sourceFps": 30, "speed": 1, "linkedGroupId": "grp-b"},
                {"id": "a1-c", "type": "audio", "trackId": "a1", "from": 50, "durationInFrames": 30, "mediaId": "m3", "sourceStart": 0, "sourceFps": 30, "speed": 1}
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse");
    run(
        &mut s,
        Command::RateStretch {
            composition_id: None,
            targets: vec![crate::commands::RateStretchTarget {
                item_id: "v1-a".into(),
                new_from: 0,
                new_duration: 60,
                new_speed: 0.5,
                keep_speed_curve: false,
                linked_item_ids: None,
            }],
            ripple_mode: crate::commands::RateStretchRippleMode::OverlapOnly,
            locked_track_ids: vec![],
        },
    );
    assert_eq!(layer(&s, "v1-b").from, 60);
    assert_eq!(audio_item(&s, "a1-b").from, 50);
    assert_eq!(audio_item(&s, "a1-c").from, 80);
}

#[test]
fn split_then_join_roundtrips_reversed_fractional_curved_and_nested_fps_composition() {
    // 1. Reversed 0.25x video split at frame 3 (non-zero remainder on right half) -> join succeeds.
    let raw_rev = r##"{
        "schemaVersion": "2.1",
        "id": "p-join-rev",
        "name": "JoinRev",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [{"id": "v1", "kind": "video", "visible": true, "order": 0}],
            "items": [{
                "id": "v-rev", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 20,
                "mediaId": "m1", "sourceStart": 95, "sourceEnd": 100, "sourceFps": 30,
                "sourceDuration": 120, "speed": 0.25, "isReversed": true,
                "originId": "orig-rev", "embeddedAudioMuted": true
            }],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"##;
    let mut s_rev = Session::from_json(raw_rev, 1).expect("parse rev");
    run(
        &mut s_rev,
        Command::SplitItems {
            composition_id: None,
            cuts: vec![crate::commands::SplitCut {
                item_id: "v-rev".into(),
                new_item_id: Some("v-rev-r".into()),
                frame: 3,
            }],
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    run(
        &mut s_rev,
        Command::JoinItems {
            composition_id: None,
            groups: vec![vec!["v-rev".into(), "v-rev-r".into()]],
            locked_track_ids: vec![],
        },
    );
    assert_eq!(layer(&s_rev, "v-rev").duration_in_frames, 20);

    // 2. Forward 0.3x video split at frame 1 (remainder 3/10 on right) -> join succeeds.
    let raw_fwd = r##"{
        "schemaVersion": "2.1",
        "id": "p-join-fwd",
        "name": "JoinFwd",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [{"id": "v1", "kind": "video", "visible": true, "order": 0}],
            "items": [{
                "id": "v-fwd", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 10,
                "mediaId": "m1", "sourceStart": 0, "sourceEnd": 3, "sourceFps": 30,
                "sourceDuration": 120, "speed": 0.3, "originId": "orig-fwd", "embeddedAudioMuted": true
            }],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"##;
    let mut s_fwd = Session::from_json(raw_fwd, 1).expect("parse fwd");
    run(
        &mut s_fwd,
        Command::SplitItems {
            composition_id: None,
            cuts: vec![crate::commands::SplitCut {
                item_id: "v-fwd".into(),
                new_item_id: Some("v-fwd-r".into()),
                frame: 1,
            }],
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    run(
        &mut s_fwd,
        Command::JoinItems {
            composition_id: None,
            groups: vec![vec!["v-fwd".into(), "v-fwd-r".into()]],
            locked_track_ids: vec![],
        },
    );
    assert_eq!(layer(&s_fwd, "v-fwd").duration_in_frames, 10);

    // 3. Nested 60fps composition in 30fps timeline with source_fps=None and 0.75x speed -> join succeeds.
    let raw_comp = r##"{
        "schemaVersion": "2.1",
        "id": "p-join-comp",
        "name": "JoinComp",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [{"id": "v1", "kind": "video", "visible": true, "order": 0}],
            "items": [{
                "id": "c-item", "type": "composition", "trackId": "v1", "from": 0, "durationInFrames": 10,
                "compositionId": "sub-60", "compositionWidth": 1280, "compositionHeight": 720, "sourceStart": 0, "speed": 0.75, "originId": "orig-c"
            }],
            "transitions": [],
            "keyframes": [],
            "compositions": [{
                "id": "sub-60", "name": "Sub60", "width": 1280, "height": 720, "fps": 60,
                "durationInFrames": 120,
                "tracks": [{"id": "sv1", "kind": "video", "visible": true, "order": 0}],
                "items": [], "transitions": [], "keyframes": []
            }]
        }
    }"##;
    let mut s_comp = Session::from_json(raw_comp, 1).expect("parse comp");
    let assert_right_frames = |s: &Session| {
        let scene = crate::compose::Scene::root(s.project());
        let right = layer(s, "c-item-r");
        let comp = &s.project().compositions["sub-60"];
        for f in 3..10 {
            let expected = 3 * f / 2;
            assert_eq!(scene.inside(s.project(), right, f).unwrap().1, expected);
            assert_eq!(
                crate::timeline::precomp::natural_time_seconds(FPS, right, comp, f),
                Some(expected as f64 / comp.fps),
            );
        }
    };
    run(
        &mut s_comp,
        Command::SplitItems {
            composition_id: None,
            cuts: vec![crate::commands::SplitCut {
                item_id: "c-item".into(),
                new_item_id: Some("c-item-r".into()),
                frame: 3,
            }],
            locked_track_ids: vec![],
            split_group_ids: None,
        },
    );
    assert_right_frames(&s_comp);
    run(
        &mut s_comp,
        Command::JoinItems {
            composition_id: None,
            groups: vec![vec!["c-item".into(), "c-item-r".into()]],
            locked_track_ids: vec![],
        },
    );
    assert_eq!(layer(&s_comp, "c-item").duration_in_frames, 10);
    run(
        &mut s_comp,
        Command::SplitClip {
            composition_id: None,
            item_id: "c-item".into(),
            new_item_id: "c-item-r".into(),
            split_frame: 3,
        },
    );
    assert_right_frames(&s_comp);
}

#[test]
fn overlap_only_rate_stretch_converges_across_multi_hop_two_track_chain() {
    // 2 tracks (a1, v1) with 4 linked pairs where overlap hops v1 -> a1 -> v1 -> a1 -> v1 -> a1.
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-overlap-chain",
        "name": "OverlapChain",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [
                {"id": "a1", "kind": "audio", "visible": true, "order": 1},
                {"id": "v1", "kind": "video", "visible": true, "order": 0}
            ],
            "items": [
                {"id": "v0", "type": "video", "trackId": "v1", "from": 0, "durationInFrames": 10, "mediaId": "m0", "sourceStart": 0, "sourceEnd": 10, "sourceFps": 30, "sourceDuration": 120, "speed": 1, "embeddedAudioMuted": true},
                {"id": "v1", "type": "video", "trackId": "v1", "from": 10, "durationInFrames": 10, "mediaId": "m1", "sourceStart": 0, "sourceEnd": 10, "sourceFps": 30, "sourceDuration": 120, "speed": 1, "linkedGroupId": "g1", "embeddedAudioMuted": true},
                {"id": "a1", "type": "audio", "trackId": "a1", "from": 10, "durationInFrames": 20, "mediaId": "m1", "sourceStart": 0, "sourceFps": 30, "speed": 1, "linkedGroupId": "g1"},
                {"id": "a2", "type": "audio", "trackId": "a1", "from": 30, "durationInFrames": 10, "mediaId": "m2", "sourceStart": 0, "sourceFps": 30, "speed": 1, "linkedGroupId": "g2"},
                {"id": "v2", "type": "video", "trackId": "v1", "from": 30, "durationInFrames": 20, "mediaId": "m2", "sourceStart": 0, "sourceEnd": 20, "sourceFps": 30, "sourceDuration": 120, "speed": 1, "linkedGroupId": "g2", "embeddedAudioMuted": true},
                {"id": "v3", "type": "video", "trackId": "v1", "from": 50, "durationInFrames": 10, "mediaId": "m3", "sourceStart": 0, "sourceEnd": 10, "sourceFps": 30, "sourceDuration": 120, "speed": 1, "linkedGroupId": "g3", "embeddedAudioMuted": true},
                {"id": "a3", "type": "audio", "trackId": "a1", "from": 50, "durationInFrames": 20, "mediaId": "m3", "sourceStart": 0, "sourceFps": 30, "speed": 1, "linkedGroupId": "g3"},
                {"id": "a4", "type": "audio", "trackId": "a1", "from": 70, "durationInFrames": 10, "mediaId": "m4", "sourceStart": 0, "sourceFps": 30, "speed": 1, "linkedGroupId": "g4"},
                {"id": "v4", "type": "video", "trackId": "v1", "from": 70, "durationInFrames": 10, "mediaId": "m4", "sourceStart": 0, "sourceEnd": 10, "sourceFps": 30, "sourceDuration": 120, "speed": 1, "linkedGroupId": "g4", "embeddedAudioMuted": true}
            ],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"##;
    let mut s = Session::from_json(raw, 1).expect("parse chain");
    run(
        &mut s,
        Command::RateStretch {
            composition_id: None,
            targets: vec![crate::commands::RateStretchTarget {
                item_id: "v0".into(),
                new_from: 0,
                new_duration: 20,
                new_speed: 0.5,
                keep_speed_curve: false,
                linked_item_ids: None,
            }],
            ripple_mode: crate::commands::RateStretchRippleMode::OverlapOnly,
            locked_track_ids: vec![],
        },
    );
    // Every linked pair shifts by +10 with zero remaining overlap on either track.
    assert_eq!(layer(&s, "v1").from, 20);
    assert_eq!(audio_item(&s, "a1").from, 20);
    assert_eq!(audio_item(&s, "a2").from, 40);
    assert_eq!(layer(&s, "v2").from, 40);
    assert_eq!(layer(&s, "v3").from, 60);
    assert_eq!(audio_item(&s, "a3").from, 60);
    assert_eq!(audio_item(&s, "a4").from, 80);
    assert_eq!(layer(&s, "v4").from, 80);
}
