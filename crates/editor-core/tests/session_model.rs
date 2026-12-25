#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};

use editor_core::commands::{
    COMMAND_CATALOG, Command, EditArgs, EditSource, EditSourceKind, FitMode, NewLayerKind,
    NewLayerSpec, RollPair, SessionError, TransformPatch, TrimEdge,
};
use editor_core::journal::{
    decode_journal, encode_entry, encode_header, recover_journal, replay_from_offset,
};
use editor_core::project::Project;
use editor_core::session::Session;
use proptest::prelude::*;
use stateright::{Checker, Model, Property};

fn base_project_json() -> String {
    r##"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 1280, "height": 720, "fps": 30, "backgroundColor": "#101010" },
        "timeline": {
            "tracks": [
                { "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] },
                { "id": "t1", "kind": "video", "visible": true, "solo": false, "order": 1, "items": [] }
            ],
            "items": [
                {
                    "id": "clip-0", "trackId": "t0", "from": 0, "durationInFrames": 120,
                    "type": "image", "mediaId": "m0", "sourceWidth": 1280, "sourceHeight": 720
                },
                {
                    "id": "clip-1", "trackId": "t0", "from": 120, "durationInFrames": 120,
                    "type": "image", "mediaId": "m0", "sourceWidth": 1280, "sourceHeight": 720
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##
    .to_owned()
}

/// The base project plus a 24 fps video track `t2` (`r-a`, `r-b`, `r-c` back to back),
/// an audio track `t3` whose items `x-a`, `x-b`, `x-c` sit under them, each linked to
/// the video above it (`g-a`, `g-b`, `g-c`), crossfades `r-a`->`r-b` and
/// `clip-0`->`clip-1`, and opacity keyframes on `r-b` and `clip-0`. `r-a` and `r-b` end
/// 800 source frames in, leaving media past the crossfaded cut; `r-c` ramps its speed with
/// linear and eased segments, and `x-c` plays reversed.
fn editorial_project_json() -> String {
    let video = |id: &str, from: i64, group: &str, extra: &str| {
        format!(
            r#"{{"id": "{id}", "trackId": "t2", "from": {from}, "durationInFrames": 1000,
                "type": "video", "mediaId": "mv", "sourceWidth": 1280, "sourceHeight": 720,
                "sourceStart": 10000, "sourceFps": 24, "sourceDuration": 1000000,
                "embeddedAudioMuted": true, "linkedGroupId": "{group}"{extra}}}"#
        )
    };
    let audio = |id: &str, from: i64, group: &str, extra: &str| {
        format!(
            r#"{{"id": "{id}", "trackId": "t3", "from": {from}, "durationInFrames": 1000,
                "type": "audio", "mediaId": "mv", "sourceStart": 10000, "sourceFps": 24,
                "linkedGroupId": "{group}"{extra}}}"#
        )
    };
    let ramp = r#", "speed": 1.2, "speedCurve": {"keys": [
        {"frame": 0, "speed": 0.75, "ease": "smooth"}, {"frame": 300, "speed": 2.4},
        {"frame": 450, "speed": 2.4}, {"frame": 700, "speed": 0.33, "ease": "ease-out"},
        {"frame": 1000, "speed": 1.37}]}"#;
    let items = [
        video("r-a", 0, "g-a", r#", "sourceEnd": 10800"#),
        video("r-b", 1000, "g-b", r#", "sourceEnd": 10800"#),
        video("r-c", 2000, "g-c", ramp),
        audio("x-a", 0, "g-a", ""),
        audio("x-b", 1000, "g-b", ""),
        audio("x-c", 2000, "g-c", r#", "isReversed": true"#),
    ]
    .join(", ");
    let transition = |id: &str, left: &str, right: &str, track: &str| {
        format!(
            r#"{{"id": "{id}", "type": "crossfade", "presentation": "fade", "timing": "linear",
                "leftClipId": "{left}", "rightClipId": "{right}", "trackId": "{track}",
                "durationInFrames": 10, "alignment": 0.5}}"#
        )
    };
    let fade = |item: &str| {
        format!(
            r#"{{"itemId": "{item}", "lanes": [{{"property": "opacity", "keyframes": [
                {{"id": "{item}-k0", "frame": 0, "value": 1, "easing": "linear"}},
                {{"id": "{item}-k1", "frame": 30, "value": 0.5, "easing": "linear"}}]}}]}}"#
        )
    };
    let mut json = base_project_json();
    let mut swap = |from: &str, to: &str| {
        assert!(json.contains(from), "base project lacks {from}");
        json = json.replacen(from, to, 1);
    };
    swap(
        r#"{ "id": "t1", "kind": "video", "visible": true, "solo": false, "order": 1, "items": [] }"#,
        r#"{ "id": "t1", "kind": "video", "visible": true, "solo": false, "order": 1, "items": [] },
                { "id": "t2", "kind": "video", "visible": true, "solo": false, "order": 2, "items": [] },
                { "id": "t3", "kind": "audio", "visible": true, "solo": false, "order": 3, "items": [] }"#,
    );
    swap(
        r#""items": [
                {
                    "id": "clip-0""#,
        &format!(
            r#""items": [
                {items},
                {{
                    "id": "clip-0""#
        ),
    );
    swap(
        r#""transitions": [],
            "keyframes": [],"#,
        &format!(
            r#""transitions": [{}, {}],
            "keyframes": [{}, {}],"#,
            transition("tr-ab", "r-a", "r-b", "t2"),
            transition("tr-01", "clip-0", "clip-1", "t0"),
            fade("r-b"),
            fade("clip-0"),
        ),
    );
    json
}

fn sample_commands() -> impl Strategy<Value = usize> {
    0usize..12
}

fn edit_source(kind: EditSourceKind, source_in: i64, source_out: Option<i64>) -> EditSource {
    EditSource {
        media_id: "mv".into(),
        kind,
        source_in: Some(source_in),
        source_out,
        source_fps: Some(24.0),
        source_duration: Some(1_000_000.0),
        source_size: Some((1280.0, 720.0)),
        has_audio: true,
    }
}

fn edit_args(source: EditSource, record_in: i64, record_out: Option<i64>) -> EditArgs {
    EditArgs {
        composition_id: None,
        source,
        record_in: Some(record_in),
        record_out,
        fit: None,
        video_track_id: None,
        audio_track_id: None,
        video_item_id: None,
        audio_item_id: None,
        new_tracks: Vec::new(),
        sync_locked_track_ids: Vec::new(),
        locked_track_ids: Vec::new(),
        split_ids: BTreeMap::new(),
        linked_group_id: None,
        split_group_ids: None,
    }
}

fn ids(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| (*v).to_owned()).collect()
}

fn nth_command(seq: usize, kind: usize) -> Command {
    match kind {
        0 => Command::MoveItem {
            composition_id: None,
            item_id: "clip-0".into(),
            new_from: (seq % 40) as i64,
            new_track_id: Some(if seq.is_multiple_of(2) { "t0" } else { "t1" }.into()),
        },
        1 => Command::SetTransform {
            composition_id: None,
            item_id: "clip-0".into(),
            transform: TransformPatch {
                x: Some((seq as f64) * 3.0 - 150.0),
                y: Some((seq as f64) * 1.5),
                width: Some(640.0),
                height: Some(360.0),
                anchor_x: None,
                anchor_y: None,
                rotation: Some((seq % 360) as f64),
                flip_horizontal: Some(seq.is_multiple_of(3)),
                flip_vertical: None,
                opacity: Some(0.5 + (seq % 5) as f64 * 0.1),
                corner_radius: Some(8.0),
                aspect_ratio_locked: None,
            },
        },
        2 => Command::SetGuide {
            composition_id: None,
            item_id: "clip-1".into(),
            is_guide: seq.is_multiple_of(2),
        },
        3 => Command::AddEffect {
            composition_id: None,
            item_id: "clip-0".into(),
            effect_id: format!("fx-{seq}"),
            kind: "gpu-brightness".into(),
            params: BTreeMap::from([("amount".to_owned(), 0.25.into())]),
        },
        4 => Command::SetProjectMetadata {
            width: Some(1280 + (seq as u32 % 4) * 16),
            height: None,
            fps: None,
            background: Some([((seq * 17) & 0xff) as u8, 32, 64]),
            master_bus_db: Some(-1.5),
            working_format: None,
            color_management: None,
        },
        5 => Command::AddLayer {
            composition_id: None,
            spec: NewLayerSpec {
                id: format!("dyn-{seq}"),
                track_id: "t1".into(),
                from: (seq * 10) as i64,
                duration_in_frames: 20,
                source_size: Some((320.0, 180.0)),
                is_guide: Some(true),
                payload: NewLayerKind::Null,
            },
        },
        6 => {
            let mut args = edit_args(
                EditSource {
                    kind: EditSourceKind::Image,
                    source_fps: None,
                    source_duration: None,
                    has_audio: false,
                    ..edit_source(EditSourceKind::Image, 0, Some(10))
                },
                ((seq * 7) % 300) as i64,
                None,
            );
            args.video_track_id = Some("t1".into());
            args.video_item_id = Some(format!("ins-{seq}"));
            args.sync_locked_track_ids = ids(&["t0"]);
            Command::InsertEdit(Box::new(args))
        }
        7 => {
            let record_in = ((seq * 13) % 500) as i64;
            let mut args = edit_args(
                edit_source(EditSourceKind::Audio, (seq % 50) as i64, None),
                record_in,
                Some(record_in + 20),
            );
            args.audio_track_id = Some("t3".into());
            args.audio_item_id = Some(format!("ow-{seq}"));
            Command::OverwriteEdit(Box::new(args))
        }
        8 => Command::RippleTrim {
            composition_id: None,
            item_id: "clip-1".into(),
            edge: TrimEdge::End,
            delta: 2,
            linked_item_ids: Vec::new(),
            linked_selection: true,
            sync_locked_track_ids: ids(&["t1"]),
            locked_track_ids: Vec::new(),
            split_ids: BTreeMap::new(),
            split_group_ids: None,
            media_durations: BTreeMap::new(),
        },
        9 => Command::RollTrim {
            composition_id: None,
            left_item_id: "r-a".into(),
            right_item_id: "r-b".into(),
            delta: if seq.is_multiple_of(2) { 2 } else { -2 },
            linked_edits: Vec::new(),
            linked_selection: true,
            locked_track_ids: Vec::new(),
            media_durations: BTreeMap::new(),
        },
        10 => Command::SlipTrim {
            composition_id: None,
            item_id: "r-b".into(),
            delta: if seq.is_multiple_of(2) { 3 } else { -3 },
            linked_item_ids: Vec::new(),
            linked_selection: true,
            locked_track_ids: Vec::new(),
            media_durations: BTreeMap::new(),
        },
        _ => Command::SlideTrim {
            composition_id: None,
            item_id: "r-b".into(),
            delta: if seq.is_multiple_of(2) { 2 } else { -2 },
            linked_item_ids: Vec::new(),
            linked_selection: true,
            locked_track_ids: Vec::new(),
            media_durations: BTreeMap::new(),
            origin_ids: BTreeMap::new(),
        },
    }
}

/// One editorial command from random bits: mostly plausible, sometimes impossible
/// (missing items, locked targets, too few edit points, media overruns, huge deltas).
///
/// `pick` bits: 0-3 item, 4 linked partner, 5 media lengths, 6-7 sync-locked tracks,
/// 8-9 locked tracks, 10-11 source kind, 12-13 link groups for cut halves. Edits reuse
/// bits 0-5 for targets, points and the new pair's link group.
fn editorial_command(seq: usize, kind: u8, pick: usize, a: i64, b: i64) -> Command {
    const ITEMS: [&str; 9] = [
        "r-a", "r-b", "r-c", "x-a", "x-b", "clip-0", "clip-1", "ins-0", "nope",
    ];
    let item = ITEMS[(pick & 15) % ITEMS.len()];
    let partner = match item {
        "r-a" => vec!["x-a"],
        "r-b" => vec!["x-b"],
        "r-c" => vec!["x-c"],
        _ => Vec::new(),
    };
    let linked = if pick & 16 == 0 {
        ids(&partner)
    } else {
        Vec::new()
    };
    let linked_selection = pick & 2048 == 0;
    let media_durations = if pick & 32 == 0 {
        BTreeMap::from([("mv".to_owned(), 1_000_000.0)])
    } else {
        BTreeMap::new()
    };
    let sync = [&[][..], &["t1"], &["t0", "t3"], &["t0", "t1", "t3"]][(pick >> 6) & 3];
    let locked = ids([&[][..], &[], &["t3"], &["t2"]][(pick >> 8) & 3]);
    let split_group_ids = [
        None,
        Some(BTreeMap::new()),
        Some(BTreeMap::from([("g-a".to_owned(), format!("g-a-{seq}"))])),
        Some(BTreeMap::from([("g-b".to_owned(), "g-a".to_owned())])),
    ][(pick >> 12) & 3]
        .clone();
    match kind {
        0 | 1 => {
            let source_kind = [
                EditSourceKind::Video,
                EditSourceKind::Lottie,
                EditSourceKind::Audio,
                EditSourceKind::Image,
            ][(pick >> 10) & 3];
            let span = b.rem_euclid(300) + 1;
            let record_in = a.rem_euclid(3000);
            let mut args = edit_args(
                edit_source(source_kind, a, (pick & 16 == 0).then_some(a + span)),
                record_in,
                (pick & 32 == 0).then_some(record_in + span + b.rem_euclid(5)),
            );
            args.fit =
                [None, Some(FitMode::Trim), Some(FitMode::FitToFill)][b.rem_euclid(3) as usize];
            let (video, audio) =
                [(true, false), (false, true), (true, true), (true, true)][pick & 3];
            if video {
                args.video_track_id = Some(["t1", "t2", "t0", "t1"][(pick >> 2) & 3].to_owned());
                args.video_item_id = Some(format!("ins-{seq}"));
            }
            if audio {
                args.audio_track_id = Some("t3".to_owned());
                args.audio_item_id = Some(format!("aud-{seq}"));
            }
            if pick & 16 == 0 {
                args.linked_group_id = Some(format!("g-new-{seq}"));
            }
            args.sync_locked_track_ids = ids(sync);
            args.locked_track_ids = locked;
            args.split_group_ids = split_group_ids;
            if kind == 0 {
                Command::InsertEdit(Box::new(args))
            } else {
                Command::OverwriteEdit(Box::new(args))
            }
        }
        2 => Command::RippleTrim {
            composition_id: None,
            item_id: item.into(),
            edge: if b % 2 == 0 {
                TrimEdge::Start
            } else {
                TrimEdge::End
            },
            delta: b,
            linked_item_ids: linked,
            linked_selection,
            sync_locked_track_ids: ids(sync),
            locked_track_ids: locked,
            split_ids: BTreeMap::new(),
            split_group_ids,
            media_durations,
        },
        3 => {
            let (left, right, partners) = [
                ("r-a", "r-b", ("x-a", "x-b")),
                ("r-b", "r-c", ("x-b", "x-c")),
                ("clip-0", "clip-1", ("x-a", "x-b")),
                ("r-a", "r-c", ("x-a", "x-c")),
            ][pick & 3];
            Command::RollTrim {
                composition_id: None,
                left_item_id: left.into(),
                right_item_id: right.into(),
                delta: b,
                linked_selection,
                linked_edits: if pick & 16 == 0 {
                    vec![RollPair {
                        left_item_id: partners.0.into(),
                        right_item_id: partners.1.into(),
                    }]
                } else {
                    Vec::new()
                },
                locked_track_ids: locked,
                media_durations,
            }
        }
        4 => Command::SlipTrim {
            composition_id: None,
            item_id: item.into(),
            delta: b,
            linked_item_ids: linked,
            linked_selection,
            locked_track_ids: locked,
            media_durations,
        },
        _ => Command::SlideTrim {
            composition_id: None,
            item_id: item.into(),
            delta: b,
            linked_item_ids: linked,
            linked_selection,
            locked_track_ids: locked,
            media_durations,
            origin_ids: BTreeMap::new(),
        },
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(8))]
    #[test]
    fn proptest_200_command_undo_redo_identity(kinds in prop::collection::vec(sample_commands(), 200)) {
        let initial = Project::parse(&editorial_project_json()).expect("base project");
        let mut session = Session::new(initial.clone(), 1);
        for (seq, kind) in kinds.iter().enumerate() {
            let cmd = nth_command(seq, *kind);
            session.apply(cmd, None).expect("apply succeeds");
        }
        let final_proj = session.project().clone();
        assert_eq!(session.undo_depth(None), 200);
        for _ in 0..200 {
            session.undo(None).expect("undo succeeds");
        }
        assert_eq!(session.project(), &initial, "200 undos must restore initial Project exactly");
        for _ in 0..200 {
            session.redo(None).expect("redo succeeds");
        }
        assert_eq!(session.project(), &final_proj, "200 redos must restore final Project exactly");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn proptest_editorial_commands_are_atomic_and_undo_byte_exact(
        steps in prop::collection::vec(
            (0u8..6, 0usize..4096, -40i64..1200, -1500i64..1500),
            40,
        )
    ) {
        let mut session = Session::from_json(&editorial_project_json(), 1).expect("base project");
        for (seq, (kind, pick, a, b)) in steps.into_iter().enumerate() {
            let cmd = editorial_command(seq, kind, pick, a, b);
            let before = session.to_json().expect("serialize");
            let depth = session.undo_depth(None);
            match session.apply(cmd.clone(), None) {
                Err(_) => {
                    prop_assert_eq!(&session.to_json().expect("serialize"), &before, "rejected {:?} changed the project", cmd);
                    prop_assert_eq!(session.undo_depth(None), depth);
                }
                Ok(_) => {
                    let after = session.to_json().expect("serialize");
                    prop_assert_eq!(
                        &Project::parse(&after).expect("edited project parses"),
                        session.project()
                    );
                    session.undo(None).expect("undo");
                    prop_assert_eq!(&session.to_json().expect("serialize"), &before, "undo of {:?}", cmd);
                    session.redo(None).expect("redo");
                    prop_assert_eq!(&session.to_json().expect("serialize"), &after, "redo of {:?}", cmd);
                }
            }
        }
    }
}

#[test]
fn journal_replay_from_every_offset_and_truncated_tail_recovery() {
    let base_json = base_project_json();
    let mut session = Session::from_json(&base_json, 1).expect("session");
    let canonical_base = session.to_json().expect("serialize");
    let mut journal = encode_header(1, canonical_base).expect("header");

    let cmds = [
        Command::SplitClip {
            composition_id: None,
            item_id: "clip-0".into(),
            split_frame: 40,
            new_item_id: "clip-0b".into(),
        },
        Command::SetTransform {
            composition_id: None,
            item_id: "clip-0b".into(),
            transform: TransformPatch {
                x: Some(42.0),
                y: Some(-10.0),
                width: None,
                height: None,
                anchor_x: None,
                anchor_y: None,
                rotation: Some(15.0),
                flip_horizontal: None,
                flip_vertical: None,
                opacity: None,
                corner_radius: None,
                aspect_ratio_locked: None,
            },
        },
        Command::RippleDelete {
            composition_id: None,
            item_id: "clip-0".into(),
        },
        Command::SetProjectMetadata {
            width: Some(1920),
            height: Some(1080),
            fps: Some(60.0),
            background: Some([10, 20, 30]),
            master_bus_db: Some(-3.0),
            working_format: None,
            color_management: None,
        },
    ];

    let mut expected_snapshots = vec![session.project().clone()];
    for (idx, cmd) in cmds.iter().enumerate() {
        let base_rev = session.revision();
        session.apply(cmd.clone(), Some(base_rev)).expect("apply");
        expected_snapshots.push(session.project().clone());
        journal
            .push_str(&encode_entry((idx + 1) as u64, Some(base_rev), cmd.clone()).expect("entry"));
    }

    let decoded = decode_journal(&journal).expect("decode");
    assert!(!decoded.ignored_truncated_tail);
    assert_eq!(decoded.entries.len(), cmds.len());
    for (offset, want) in expected_snapshots
        .iter()
        .enumerate()
        .take(decoded.entries.len() + 1)
    {
        let replayed =
            replay_from_offset(&decoded.header, &decoded.entries, offset).expect("replay");
        assert_eq!(
            replayed.project(),
            want,
            "replay at offset {offset} mismatch"
        );
    }

    // Truncate final byte of last record to simulate mid-write crash.
    let mut crashed = journal.clone();
    crashed.pop();
    crashed.pop();
    let decoded_crash = decode_journal(&crashed).expect("decode crashed");
    assert!(decoded_crash.ignored_truncated_tail);
    assert_eq!(decoded_crash.entries.len(), cmds.len() - 1);
    let recovered = recover_journal(&crashed).expect("recover partial");
    assert_eq!(recovered.project(), &expected_snapshots[cmds.len() - 1]);

    // Project JSON round-trip preserves Project cleanly.
    let serialized = session.to_json().expect("to_json");
    let reparsed = Project::parse(&serialized).expect("reparse serialized 2.1");
    assert_eq!(&reparsed, session.project());
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct OptimisticState {
    revision: u64,
    value: i32,
    client_known_rev: [u64; 2],
    committed_values: BTreeSet<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum OptimisticAction {
    Edit {
        client: usize,
        base_rev: u64,
        next_val: i32,
    },
    Sync {
        client: usize,
    },
}

struct OptimisticSessionModel;

impl Model for OptimisticSessionModel {
    type State = OptimisticState;
    type Action = OptimisticAction;

    fn init_states(&self) -> Vec<Self::State> {
        vec![OptimisticState {
            revision: 1,
            value: 0,
            client_known_rev: [1, 1],
            committed_values: BTreeSet::from([0]),
        }]
    }

    fn actions(&self, state: &Self::State, actions: &mut Vec<Self::Action>) {
        if state.revision >= 4 {
            return;
        }
        for client in 0..2 {
            actions.push(OptimisticAction::Edit {
                client,
                base_rev: state.client_known_rev[client],
                next_val: (client as i32 + 1) * 10 + state.revision as i32,
            });
            actions.push(OptimisticAction::Sync { client });
        }
    }

    fn next_state(&self, state: &Self::State, action: Self::Action) -> Option<Self::State> {
        let mut next = state.clone();
        match action {
            OptimisticAction::Edit {
                client,
                base_rev,
                next_val,
            } => {
                // Authoritative check matching Session::apply(cmd, Some(base_revision))
                let mut sess = Session::from_json(&base_project_json(), state.revision).ok()?;
                let cmd = Command::SetProjectMetadata {
                    width: None,
                    height: None,
                    fps: None,
                    background: None,
                    master_bus_db: Some(f64::from(next_val)),
                    working_format: None,
                    color_management: None,
                };
                match sess.apply(cmd, Some(base_rev)) {
                    Ok(delta) => {
                        next.revision = delta.revision;
                        next.value = next_val;
                        next.client_known_rev[client] = delta.revision;
                        next.committed_values.insert(next_val);
                    }
                    Err(SessionError::RevisionConflict { .. }) => {
                        // Conflict rejected cleanly without advancing server revision
                    }
                    Err(_) => return None,
                }
            }
            OptimisticAction::Sync { client } => {
                next.client_known_rev[client] = next.revision;
            }
        }
        Some(next)
    }
    fn properties(&self) -> Vec<Property<Self>> {
        vec![Property::always(
            "revision matches committed history",
            |_, state: &OptimisticState| {
                state.revision >= 1
                    && state.client_known_rev.iter().all(|&r| r <= state.revision)
                    && state.committed_values.contains(&state.value)
            },
        )]
    }
}

#[test]
fn stateright_optimistic_base_revision_never_overwrites_unseen_commit() {
    let checker = OptimisticSessionModel.checker().spawn_bfs().join();
    checker.assert_properties();
    assert!(checker.unique_state_count() > 5);
}

#[test]
fn command_catalog_has_unique_names_and_valid_metadata() {
    let mut seen = BTreeSet::new();
    for entry in COMMAND_CATALOG {
        assert!(
            seen.insert(entry.name),
            "duplicate catalog name {}",
            entry.name
        );
        assert!(!entry.domain.is_empty());
        assert!(!entry.description.is_empty());
    }
    assert!(COMMAND_CATALOG.len() >= 36);
}

#[test]
fn perf_500_sequential_commands_on_100_clip_project_within_budget() {
    let mut items = Vec::new();
    for i in 0..100 {
        let from = i * 30;
        items.push(format!(
            r#"{{"id":"c{i}","trackId":"t0","from":{from},"durationInFrames":30,"type":"image","mediaId":"m0","sourceWidth":1280,"sourceHeight":720}}"#
        ));
    }
    let raw = format!(
        r##"{{"schemaVersion":"2.1","id":"p","name":"p","metadata":{{"width":1280,"height":720,"fps":30}},"timeline":{{"tracks":[{{"id":"t0","kind":"video","visible":true,"order":0,"items":[]}}],"items":[{}],"transitions":[],"keyframes":[],"compositions":[]}}}}"##,
        items.join(",")
    );
    let mut session = Session::from_json(&raw, 1).expect("100-clip project");
    let mut latencies_us = Vec::with_capacity(500);
    for i in 0..500u64 {
        let target = format!("c{}", i % 100);
        let t0 = std::time::Instant::now();
        session
            .apply(
                Command::SetTransform {
                    composition_id: None,
                    item_id: target,
                    transform: TransformPatch {
                        x: Some((i as f64) * 0.5),
                        y: Some(12.0),
                        width: None,
                        height: None,
                        anchor_x: None,
                        anchor_y: None,
                        rotation: Some((i % 360) as f64),
                        flip_horizontal: None,
                        flip_vertical: None,
                        opacity: Some(0.9),
                        corner_radius: None,
                        aspect_ratio_locked: None,
                    },
                },
                None,
            )
            .expect("apply");
        latencies_us.push(t0.elapsed().as_secs_f64() * 1e6);
    }
    latencies_us.sort_by(f64::total_cmp);
    let median_us = latencies_us[latencies_us.len() / 2];
    let p95_us = latencies_us[latencies_us.len() * 95 / 100];
    let mem_bytes = session.estimated_history_bytes();
    println!(
        "perf_500_sequential_commands_100_clip: median={median_us:.1} us, p95={p95_us:.1} us, undo_bytes={mem_bytes} bytes"
    );
    assert_eq!(session.undo_depth(None), 500);
    assert!(
        mem_bytes <= 50 * 1024 * 1024,
        "500 undo entries exceeded 50 MB: {mem_bytes} bytes"
    );
    if !cfg!(debug_assertions) {
        assert!(
            median_us <= 500.0,
            "500 sequential commands median {median_us:.1} us exceeded 0.5 ms (500 us)"
        );
    }
}

#[test]
fn schema_21_round_trip_preserves_vec3_easing_config_styles_subtitles_text_shape_audio() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "rt-full",
        "name": "Round-trip Full",
        "metadata": { "width": 1280, "height": 720, "fps": 30, "backgroundColor": "#10141c" },
        "media": { "a0": "/tmp/audio.wav" },
        "timeline": {
            "tracks": [
                { "id": "t1", "kind": "video", "visible": true, "order": 0, "items": [] },
                { "id": "t2", "kind": "audio", "visible": true, "order": 1, "items": [] }
            ],
            "items": [
                {
                    "id": "shp1", "trackId": "t1", "from": 0, "durationInFrames": 60,
                    "type": "shape", "shapeType": "rectangle", "cornerRadius": 8,
                    "fillEnabled": true, "fillType": "linear",
                    "gradientStartColor": "#112233", "gradientEndColor": "#445566", "gradientAngle": 45,
                    "strokeEnabled": true, "strokeColor": "#ffffff", "strokeWidth": 3,
                    "strokeLineCap": "round", "strokeLineJoin": "bevel", "strokeMiterLimit": 6.5,
                    "transform": { "x": 0, "y": 0, "width": 200, "height": 120, "aspectRatioLocked": false },
                    "layerStyles": [
                        {
                            "id": "st1", "kind": "dropShadow", "enabled": true,
                            "color": "#00000080", "opacity": 0.75, "angle": 135, "distance": 12,
                            "spread": 15, "size": 18, "soften": 2, "depth": 4, "altitude": 30,
                            "position": "outside"
                        },
                        {
                            "id": "st2", "kind": "stroke", "enabled": true,
                            "color": "#ff00ff", "opacity": 1.0, "size": 4, "position": "inside"
                        }
                    ]
                },
                {
                    "id": "txt1", "trackId": "t1", "from": 0, "durationInFrames": 60,
                    "type": "text", "text": "Hello", "fontFamily": "Inter", "fontSize": 32,
                    "fontWeight": "bold", "fontStyle": "italic", "spanLayout": "inline",
                    "color": "#fafafa", "underline": true,
                    "textSpans": [
                        { "text": "Hel", "fontWeight": "bold", "color": "#ff8800" },
                        { "text": "lo", "fontWeight": "normal", "color": "#fafafa" }
                    ],
                    "textMotion": {
                        "in": { "presetId": "fade-up", "durationFrames": 10, "staggerFrames": 2, "intensity": 0.8, "order": "forward", "easing": "ease-out", "seed": 1, "unit": "character", "offsetFrames": 0 }
                    },
                    "transform": { "x": 10, "y": -20, "width": 300, "height": 60 }
                },
                {
                    "id": "sub1", "trackId": "t1", "from": 0, "durationInFrames": 60,
                    "type": "subtitle", "fontFamily": "Inter", "fontSize": 24,
                    "fontWeight": "semibold", "fontStyle": "italic", "underline": true,
                    "color": "#ffffff", "backgroundColor": "#000000", "backgroundRadius": 6,
                    "textAlign": "center", "verticalAlign": "bottom", "lineHeight": 1.3,
                    "letterSpacing": 1.5, "textPadding": 10,
                    "cues": [ { "startSeconds": 0.1, "endSeconds": 1.4, "text": "Line 1" } ],
                    "transform": { "x": 0, "y": 240, "width": 800, "height": 80 }
                },
                {
                    "id": "aud1", "trackId": "t2", "from": 0, "durationInFrames": 60,
                    "type": "audio", "mediaId": "a0", "volume": -6,
                    "audioFadeIn": 0.5, "audioFadeInCurve": 0.3, "audioFadeInCurveX": 0.4,
                    "audioFadeOut": 0.4, "audioFadeOutCurve": -0.2, "audioFadeOutCurveX": 0.6,
                    "audioDucking": { "enabled": true, "targetGainDb": -12, "thresholdDb": -30, "attackMs": 25, "releaseMs": 250, "triggerTrackIds": ["t1"] }
                }
            ],
            "transitions": [],
            "keyframes": [
                {
                    "itemId": "shp1",
                    "lanes": [
                        {
                            "property": "orientation",
                            "keyframes": [
                                {
                                    "frame": 0,
                                    "value": [10.0, 20.0, 30.0],
                                    "easing": "cubic-bezier",
                                    "easingConfig": { "type": "cubic-bezier", "bezier": { "x1": 0.2, "y1": 0.1, "x2": 0.8, "y2": 0.9 } }
                                },
                                {
                                    "frame": 30,
                                    "value": [40.0, 50.0, 60.0],
                                    "easing": "spring",
                                    "easingConfig": { "type": "spring", "spring": { "tension": 180.0, "friction": 14.0, "mass": 1.2 } }
                                }
                            ]
                        }
                    ],
                    "links": [],
                    "expressions": []
                }
            ],
            "compositions": []
        }
    }"##;

    let parsed = Project::parse(raw).expect("parse rich 2.1 project");
    let serialized = parsed.to_json().expect("serialize rich 2.1 project");
    let reparsed = Project::parse(&serialized).expect("reparse serialized 2.1 project");
    assert_eq!(parsed, reparsed);
}

#[test]
fn journal_undo_and_redo_replay_deterministically() {
    use editor_core::journal::{encode_redo, encode_undo};

    let base = r##"{
        "schemaVersion": "2.1",
        "id": "j-undo",
        "name": "Journal Undo",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{ "id": "s0", "trackId": "t0", "from": 0, "durationInFrames": 30, "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff" }],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"##;
    let mut j = encode_header(1, base.to_owned()).expect("header");
    j.push_str(
        &encode_entry(
            1,
            Some(1),
            Command::SetTransform {
                composition_id: None,
                item_id: "s0".into(),
                transform: TransformPatch {
                    x: Some(42.0),
                    y: None,
                    width: None,
                    height: None,
                    anchor_x: None,
                    anchor_y: None,
                    rotation: None,
                    flip_horizontal: None,
                    flip_vertical: None,
                    opacity: None,
                    corner_radius: None,
                    aspect_ratio_locked: None,
                },
            },
        )
        .expect("entry"),
    );
    j.push_str(&encode_undo(2, None).expect("undo"));
    let after_undo = recover_journal(&j).expect("recover after undo");
    assert_eq!(
        after_undo.project().timeline.layers()[0]
            .transform
            .and_then(|t| t.x),
        None
    );

    j.push_str(&encode_redo(3, None).expect("redo"));
    let after_redo = recover_journal(&j).expect("recover after redo");
    assert_eq!(
        after_redo.project().timeline.layers()[0]
            .transform
            .and_then(|t| t.x),
        Some(42.0)
    );
}

#[test]
fn set_keyframe_rejects_mismatched_kind_and_set_metadata_is_atomic() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "val-test",
        "name": "Validation",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{ "id": "s0", "trackId": "t0", "from": 0, "durationInFrames": 30, "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff" }],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"##;
    let mut session = Session::from_json(raw, 1).expect("open");
    use editor_core::commands::CommandPropertyValue;
    let err = session
        .apply(
            Command::SetKeyframe {
                composition_id: None,
                item_id: "s0".into(),
                property: "opacity".into(),
                frame: 0.0,
                value: CommandPropertyValue::Vec2([1.0, 2.0]),
                easing: "linear".into(),
            },
            Some(1),
        )
        .unwrap_err();
    assert!(matches!(err, SessionError::Invalid { .. }));

    let meta_err = session
        .apply(
            Command::SetProjectMetadata {
                width: Some(1920),
                height: Some(0),
                fps: None,
                background: None,
                master_bus_db: None,
                working_format: None,
                color_management: None,
            },
            Some(1),
        )
        .unwrap_err();
    assert!(matches!(meta_err, SessionError::Invalid { .. }));
    assert_eq!(session.project().width, 640);
}

#[test]
fn journal_snapshot_encode_decode_and_recover_work_cleanly() {
    use editor_core::journal::encode_snapshot;

    let base = r##"{
        "schemaVersion": "2.1",
        "id": "j-snap",
        "name": "Journal Snap",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{ "id": "s0", "trackId": "t0", "from": 0, "durationInFrames": 30, "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff" }],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"##;
    let snapped = r##"{
        "schemaVersion": "2.1",
        "id": "j-snap",
        "name": "Journal Snap",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{ "id": "s0", "trackId": "t0", "from": 0, "durationInFrames": 30, "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff" }],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"##;

    let mut j = encode_header(1, base.to_owned()).expect("header");
    j.push_str(&encode_snapshot(1, 5, snapped.to_owned()).expect("snap"));
    let decoded = decode_journal(&j).expect("decode");
    assert_eq!(decoded.records.len(), 1);
    let recovered = recover_journal(&j).expect("recover");
    assert_eq!(recovered.revision(), 5);
    assert_eq!(recovered.project().width, 1280);
    assert_eq!(recovered.project().height, 720);
}

#[test]
fn scoped_structure_root_undo_preserves_subcomposition_edits() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "scoped-undo",
        "name": "Scoped Undo",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{ "id": "r0", "trackId": "t0", "from": 0, "durationInFrames": 60, "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff" }],
            "transitions": [],
            "keyframes": [],
            "compositions": [{
                "id": "c1",
                "fps": 30,
                "width": 640,
                "height": 360,
                "durationInFrames": 60,
                "tracks": [{ "id": "ct0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                "items": [{ "id": "s0", "trackId": "ct0", "from": 0, "durationInFrames": 30, "type": "shape", "shapeType": "rectangle", "fillColor": "#ff0000" }],
                "transitions": [],
                "keyframes": []
            }]
        }
    }"##;
    let mut session = Session::from_json(raw, 1).expect("open");

    session
        .apply(
            Command::Batch {
                composition_id: None,
                cross_scope: false,
                commands: vec![
                    Command::PatchItems {
                        composition_id: None,
                        patches_json: r##"[{"id":"r0","durationInFrames":30}]"##.into(),
                        repair_transitions: false,
                    },
                    Command::InsertItems {
                        composition_id: None,
                        items_json: r##"[{"id":"r1","trackId":"t0","from":30,"durationInFrames":30,"type":"shape","shapeType":"rectangle","fillColor":"#ffffff"}]"##.into(),
                        repair_transitions: false,
                    },
                ],
            },
            Some(1),
        )
        .expect("root batch");

    session
        .apply(
            Command::PatchItems {
                composition_id: Some("c1".into()),
                patches_json: r##"[{"id":"s0","from":12,"durationInFrames":40}]"##.into(),
                repair_transitions: false,
            },
            Some(2),
        )
        .expect("sub patch");

    session.undo(None).expect("undo root");
    assert_eq!(session.project().timeline.layers().len(), 1);
    assert_eq!(
        session.project().timeline.layers()[0].duration_in_frames,
        60
    );
    let c1_layer = &session.project().compositions["c1"].timeline.layers()[0];
    assert_eq!(c1_layer.from, 12);
    assert_eq!(c1_layer.duration_in_frames, 40);
}

#[test]
fn set_project_metadata_switches_the_working_format_and_undo_restores_it() {
    use editor_core::commands::normalize_command_json;
    use editor_core::project::WorkingFormat;
    let mut session = Session::from_json(&base_project_json(), 1).unwrap();
    assert_eq!(session.project().working_format, WorkingFormat::Float16);
    let cmd: Command = serde_json::from_value(normalize_command_json(serde_json::json!({
        "op": "setProjectMetadata",
        "workingFormat": "float32"
    })))
    .unwrap();
    session.apply(cmd, None).unwrap();
    assert_eq!(session.project().working_format, WorkingFormat::Float32);
    assert_eq!(session.project().width, 1280, "the other fields stay");
    session.undo(None).unwrap();
    assert_eq!(session.project().working_format, WorkingFormat::Float16);

    let err = session
        .apply(
            Command::SetProjectMetadata {
                width: None,
                height: None,
                fps: None,
                background: None,
                master_bus_db: None,
                working_format: Some("float64".into()),
                color_management: None,
            },
            None,
        )
        .unwrap_err();
    assert!(matches!(err, SessionError::Invalid { .. }));
}

#[test]
fn turning_colour_management_on_lifts_float32_and_undo_restores_both() {
    use editor_core::commands::normalize_command_json;
    use editor_core::project::{ColorManagement, WorkingFormat};
    let mut session = Session::from_json(&base_project_json(), 1).unwrap();
    let on: Command = serde_json::from_value(normalize_command_json(serde_json::json!({
        "op": "setProjectMetadata",
        "colorManagement": {
            "config": "ocio://studio-config-v4.0.0_aces-v2.0_ocio-v2.5", "workingSpace": "ACEScg",
            "display": "sRGB - Display", "view": "ACES 2.0 - SDR 100 nits (Rec.709)",
            "hdrView": "ACES 2.0 - HDR 1000 nits (P3 D65)"
        }
    })))
    .unwrap();
    session.apply(on, None).unwrap();
    assert_eq!(
        session.project().color_management,
        Some(ColorManagement::aces())
    );
    assert_eq!(session.project().working_format, WorkingFormat::Float32);

    // A colour-managed project cannot go back to float16, and a refused command changes nothing.
    let half: Command = serde_json::from_value(normalize_command_json(serde_json::json!({
        "op": "setProjectMetadata", "workingFormat": "float16", "width": 640
    })))
    .unwrap();
    assert!(matches!(
        session.apply(half, None),
        Err(SessionError::Invalid { .. })
    ));
    assert_eq!(session.project().width, 1280);
    assert_eq!(session.project().working_format, WorkingFormat::Float32);

    // `null` turns it off and keeps float32; undo walks back through both.
    let off: Command = serde_json::from_value(normalize_command_json(serde_json::json!({
        "op": "setProjectMetadata", "colorManagement": null
    })))
    .unwrap();
    session.apply(off, None).unwrap();
    assert_eq!(session.project().color_management, None);
    assert_eq!(session.project().working_format, WorkingFormat::Float32);
    session.undo(None).unwrap();
    assert_eq!(
        session.project().color_management,
        Some(ColorManagement::aces())
    );
    session.undo(None).unwrap();
    assert_eq!(session.project().color_management, None);
    assert_eq!(session.project().working_format, WorkingFormat::Float16);

    // An unpinned config is refused before anything changes.
    let bad: Command = serde_json::from_value(normalize_command_json(serde_json::json!({
        "op": "setProjectMetadata",
        "colorManagement": {"config": "ocio://default", "workingSpace": "ACEScg",
            "display": "sRGB - Display", "view": "Raw", "hdrView": "Raw"}
    })))
    .unwrap();
    assert!(matches!(
        session.apply(bad, None),
        Err(SessionError::Invalid { .. })
    ));
    assert_eq!(session.project().working_format, WorkingFormat::Float16);
}

// ---------------------------------------------------------------------------
// Clip links across a desktop save
// ---------------------------------------------------------------------------

/// The links the editor holds for [`editorial_project_json`]: each video with the audio item under it.
const EDITORIAL_LINKS: [(&str, &str); 6] = [
    ("r-a", "g-a"),
    ("x-a", "g-a"),
    ("r-b", "g-b"),
    ("x-b", "g-b"),
    ("r-c", "g-c"),
    ("x-c", "g-c"),
];

/// The document the editor sends with a save: the session's project with the editor's `linkedGroupId` on
/// every linked item (the editor keeps links with the rest of an item's display data).
fn editor_doc(session: &Session, links: &[(&str, &str)]) -> serde_json::Value {
    let mut doc: serde_json::Value =
        serde_json::from_str(&session.to_json().expect("serialize")).expect("session json");
    let items = doc["timeline"]["items"].as_array_mut().expect("items");
    for (id, group) in links {
        let item = items
            .iter_mut()
            .find(|i| i["id"] == *id)
            .unwrap_or_else(|| panic!("no item `{id}`"));
        item["linkedGroupId"] = (*group).into();
    }
    doc
}

/// Saves `session` over `file` the way the desktop save does (`save_project_checked` in `editor-engine`):
/// the session's JSON, then the editor-only keys of the file it overwrites, then the editor's own document.
fn save_over(
    session: &Session,
    file: &serde_json::Value,
    editor: &serde_json::Value,
) -> serde_json::Value {
    let mut out: serde_json::Value =
        serde_json::from_str(&session.to_json().expect("serialize")).expect("session json");
    editor_core::project::merge_non_engine_metadata(&mut out, file);
    editor_core::project::merge_non_engine_metadata_overlay(&mut out, editor);
    out
}

/// The `linkedGroupId` of item `id` in a project file.
fn saved_link(saved: &serde_json::Value, id: &str) -> Option<String> {
    let item = saved["timeline"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["id"] == id)
        .unwrap_or_else(|| panic!("no item `{id}` in the saved file"));
    item.get("linkedGroupId")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

/// Saves the edited `session` over `file` with the editor's `links`, reloads the file, and returns the link
/// of each of `ids` in the saved file and in the reloaded session's own JSON (audio items only there).
fn links_after_save(
    session: &Session,
    file: &serde_json::Value,
    links: &[(&str, &str)],
    ids: &[&str],
) -> Vec<(String, Option<String>)> {
    let saved = save_over(session, file, &editor_doc(session, links));
    let reloaded = Session::from_json(&saved.to_string(), 1).expect("the saved file reloads");
    let engine: serde_json::Value =
        serde_json::from_str(&reloaded.to_json().expect("serialize")).expect("session json");
    for id in ids {
        let engine_item = engine["timeline"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|i| i["id"] == *id)
            .unwrap_or_else(|| panic!("no item `{id}` after the reload"));
        if engine_item["type"] == "audio" {
            assert_eq!(
                engine_item
                    .get("linkedGroupId")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned),
                saved_link(&saved, id),
                "the reloaded session reads `{id}`'s link from the file"
            );
        }
    }
    ids.iter()
        .map(|id| ((*id).to_owned(), saved_link(&saved, id)))
        .collect()
}

fn link(id: &str, group: Option<&str>) -> (String, Option<String>) {
    (id.to_owned(), group.map(str::to_owned))
}

#[test]
fn a_video_and_audio_pair_from_an_insert_stays_linked_after_a_save_over_the_old_file() {
    let mut session = Session::from_json(&editorial_project_json(), 1).expect("open");
    let file = editor_doc(&session, &EDITORIAL_LINKS);
    let mut args = edit_args(edit_source(EditSourceKind::Video, 0, Some(48)), 3000, None);
    args.video_track_id = Some("t1".into());
    args.video_item_id = Some("new-v".into());
    args.audio_track_id = Some("t3".into());
    args.audio_item_id = Some("new-a".into());
    args.linked_group_id = Some("g-new".into());
    session
        .apply(Command::InsertEdit(Box::new(args)), None)
        .expect("insert");

    let mut links = EDITORIAL_LINKS.to_vec();
    links.extend([("new-v", "g-new"), ("new-a", "g-new")]);
    assert_eq!(
        links_after_save(&session, &file, &links, &["new-v", "new-a"]),
        [link("new-v", Some("g-new")), link("new-a", Some("g-new"))]
    );
}

/// The links after the editor cut `r-a` and `x-a` at one frame: the left halves keep `g-a`, and the right
/// halves `r-a2` and `x-a2` share the new group the editor gave them, `g-a2`.
fn assert_cut_pair_links(session: &Session, file: &serde_json::Value) {
    let mut links = EDITORIAL_LINKS.to_vec();
    links.extend([("r-a2", "g-a2"), ("x-a2", "g-a2")]);
    assert_eq!(
        links_after_save(session, file, &links, &["r-a", "x-a", "r-a2", "x-a2"]),
        [
            link("r-a", Some("g-a")),
            link("x-a", Some("g-a")),
            link("r-a2", Some("g-a2")),
            link("x-a2", Some("g-a2")),
        ]
    );
}

#[test]
fn an_insert_that_cuts_a_linked_pair_on_sync_locked_tracks_links_the_right_halves_anew() {
    let mut session = Session::from_json(&editorial_project_json(), 1).expect("open");
    let file = editor_doc(&session, &EDITORIAL_LINKS);
    let mut args = edit_args(
        EditSource {
            kind: EditSourceKind::Image,
            source_fps: None,
            source_duration: None,
            has_audio: false,
            ..edit_source(EditSourceKind::Image, 0, Some(10))
        },
        500,
        None,
    );
    args.video_track_id = Some("t1".into());
    args.video_item_id = Some("still".into());
    args.sync_locked_track_ids = ids(&["t2", "t3"]);
    args.split_ids = BTreeMap::from([
        ("r-a".to_owned(), "r-a2".to_owned()),
        ("x-a".to_owned(), "x-a2".to_owned()),
    ]);
    args.split_group_ids = Some(BTreeMap::from([("g-a".to_owned(), "g-a2".to_owned())]));
    session
        .apply(Command::InsertEdit(Box::new(args)), None)
        .expect("insert");
    assert_cut_pair_links(&session, &file);
}

#[test]
fn a_sync_locked_ripple_that_cuts_a_linked_pair_links_the_right_halves_anew() {
    let mut session = Session::from_json(&editorial_project_json(), 1).expect("open");
    let file = editor_doc(&session, &EDITORIAL_LINKS);
    session
        .apply(
            Command::RippleTrim {
                composition_id: None,
                item_id: "clip-1".into(),
                edge: TrimEdge::End,
                delta: 10,
                linked_item_ids: Vec::new(),
                linked_selection: true,
                sync_locked_track_ids: ids(&["t2", "t3"]),
                locked_track_ids: Vec::new(),
                split_ids: BTreeMap::from([
                    ("r-a".to_owned(), "r-a2".to_owned()),
                    ("x-a".to_owned(), "x-a2".to_owned()),
                ]),
                split_group_ids: Some(BTreeMap::from([("g-a".to_owned(), "g-a2".to_owned())])),
                media_durations: BTreeMap::new(),
            },
            None,
        )
        .expect("ripple");
    assert_cut_pair_links(&session, &file);
}

#[test]
fn insert_items_is_strictly_insert_only_with_clean_undo_redo_and_refusals() {
    let mut session = Session::from_json(&base_project_json(), 1).expect("open");
    let before_json = session.to_json().expect("initial json");

    let dup_err = session
        .apply(
            Command::InsertItems {
                composition_id: None,
                items_json: r##"[
                    {"id":"dup-1","trackId":"t0","from":0,"durationInFrames":30,"type":"shape","shapeType":"rectangle","fillColor":"#ffffff"},
                    {"id":"dup-1","trackId":"t0","from":30,"durationInFrames":30,"type":"shape","shapeType":"rectangle","fillColor":"#ff0000"}
                ]"##
                .into(),
                repair_transitions: false,
            },
            Some(1),
        )
        .expect_err("duplicate ids in batch must fail");
    assert!(
        matches!(dup_err, SessionError::Invalid { .. }),
        "{dup_err:?}"
    );
    assert_eq!(session.revision(), 1);
    assert!(!session.is_dirty());
    assert_eq!(session.undo_depth(None), 0);
    assert_eq!(session.to_json().expect("unchanged"), before_json);

    let existing_err = session
        .apply(
            Command::InsertItems {
                composition_id: None,
                items_json: r##"[
                    {"id":"fresh-1","trackId":"t0","from":0,"durationInFrames":20,"type":"shape","shapeType":"rectangle","fillColor":"#ffffff"},
                    {"id":"clip-0","trackId":"t0","from":20,"durationInFrames":20,"type":"shape","shapeType":"rectangle","fillColor":"#00ff00"}
                ]"##
                .into(),
                repair_transitions: false,
            },
            Some(1),
        )
        .expect_err("existing item id must fail");
    assert!(
        matches!(existing_err, SessionError::Invalid { .. }),
        "{existing_err:?}"
    );
    assert_eq!(session.revision(), 1);
    assert!(!session.is_dirty());
    assert_eq!(session.undo_depth(None), 0);
    assert_eq!(session.to_json().expect("unchanged"), before_json);

    let delta = session
        .apply(
            Command::InsertItems {
                composition_id: None,
                items_json: r##"[
                    {"id":"new-a","trackId":"t0","from":120,"durationInFrames":30,"type":"shape","shapeType":"rectangle","fillColor":"#112233"},
                    {"id":"new-b","trackId":"t0","from":150,"durationInFrames":30,"type":"shape","shapeType":"rectangle","fillColor":"#445566"}
                ]"##
                .into(),
                repair_transitions: false,
            },
            Some(1),
        )
        .expect("insert new items");
    assert_eq!(delta.command, "insertItems");
    assert_eq!(session.revision(), 2);
    assert!(session.project().timeline.layer("new-a").is_some());
    assert!(session.project().timeline.layer("new-b").is_some());
    let inserted_json = session.to_json().expect("inserted json");
    Project::parse(&inserted_json).expect("parse inserted");

    session.undo(None).expect("undo insert");
    assert!(session.project().timeline.layer("new-a").is_none());
    assert!(session.project().timeline.layer("new-b").is_none());
    assert_eq!(session.to_json().expect("undone"), before_json);

    session.redo(None).expect("redo insert");
    assert_eq!(session.to_json().expect("redone"), inserted_json);
}

#[test]
fn set_markers_validates_sorts_clears_and_round_trips_undo_redo() {
    use editor_core::project::TimelineMarker;

    let mut session = Session::from_json(&base_project_json(), 1).expect("open");
    let before_json = session.to_json().expect("initial");
    assert!(!before_json.contains("\"markers\""));

    let empty_id_err = session
        .apply(
            Command::SetMarkers {
                composition_id: None,
                markers: vec![TimelineMarker {
                    id: String::new(),
                    frame: 10,
                    label: None,
                    color: None,
                }],
            },
            Some(1),
        )
        .expect_err("empty id must fail");
    assert!(matches!(empty_id_err, SessionError::Invalid { .. }));

    let neg_frame_err = session
        .apply(
            Command::SetMarkers {
                composition_id: None,
                markers: vec![TimelineMarker {
                    id: "m1".into(),
                    frame: -5,
                    label: None,
                    color: None,
                }],
            },
            Some(1),
        )
        .expect_err("negative frame must fail");
    assert!(matches!(neg_frame_err, SessionError::Invalid { .. }));
    assert_eq!(session.revision(), 1);
    assert_eq!(session.undo_depth(None), 0);

    let delta = session
        .apply(
            Command::SetMarkers {
                composition_id: None,
                markers: vec![
                    TimelineMarker {
                        id: "m-b".into(),
                        frame: 30,
                        label: Some("Chorus".into()),
                        color: None,
                    },
                    TimelineMarker {
                        id: "m-a".into(),
                        frame: 10,
                        label: Some("Intro".into()),
                        color: Some("#ff5500".into()),
                    },
                    TimelineMarker {
                        id: "m-a2".into(),
                        frame: 10,
                        label: None,
                        color: None,
                    },
                ],
            },
            Some(1),
        )
        .expect("setMarkers");
    assert_eq!(delta.command, "setMarkers");
    let ids_after: Vec<&str> = session
        .project()
        .timeline
        .markers()
        .iter()
        .map(|m| m.id.as_str())
        .collect();
    assert_eq!(ids_after, vec!["m-a", "m-a2", "m-b"]);
    let with_markers_json = session.to_json().expect("with markers");
    let reparsed = Project::parse(&with_markers_json).expect("reparse");
    assert_eq!(reparsed.timeline.markers().len(), 3);

    session
        .apply(
            Command::SetMarkers {
                composition_id: None,
                markers: Vec::new(),
            },
            Some(2),
        )
        .expect("clear markers");
    assert!(session.project().timeline.markers().is_empty());
    let cleared_json = session.to_json().expect("cleared");
    let cleared_val: serde_json::Value = serde_json::from_str(&cleared_json).expect("json");
    assert!(cleared_val["timeline"].get("markers").is_none());

    session.undo(None).expect("undo clear");
    assert_eq!(session.to_json().expect("restored"), with_markers_json);
    session.undo(None).expect("undo set");
    assert_eq!(session.to_json().expect("initial restored"), before_json);
    session.redo(None).expect("redo set");
    assert_eq!(session.to_json().expect("redone"), with_markers_json);
}

#[test]
fn remaining_mutators_validate_timeline_invariants_and_roll_back_cleanly() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-inv",
        "name": "Invariants",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [
                { "id": "t-muted", "kind": "video", "visible": true, "muted": true, "volume": 0, "order": 0, "items": [] },
                { "id": "t-quiet", "kind": "video", "visible": true, "muted": false, "volume": -60, "order": 1, "items": [] },
                { "id": "t-adj", "kind": "video", "visible": true, "muted": false, "volume": 0, "order": 2, "items": [] },
                { "id": "t-aud", "kind": "audio", "visible": true, "muted": false, "volume": 0, "order": 3, "items": [] }
            ],
            "items": [
                {
                    "id": "vid-ramp-muted-track",
                    "type": "video",
                    "trackId": "t-muted",
                    "from": 0,
                    "durationInFrames": 60,
                    "mediaId": "m-vid",
                    "audioSrc": "embedded",
                    "speedCurve": { "keys": [{ "frame": 0, "speed": 0.5 }, { "frame": 60, "speed": 2.0 }] }
                },
                {
                    "id": "vid-ramp-quiet-track",
                    "type": "video",
                    "trackId": "t-quiet",
                    "from": 0,
                    "durationInFrames": 60,
                    "mediaId": "m-vid",
                    "audioSrc": "embedded",
                    "volume": 0,
                    "speedCurve": { "keys": [{ "frame": 0, "speed": 0.5 }, { "frame": 60, "speed": 2.0 }] }
                },
                { "id": "sh-a", "type": "shape", "shapeType": "rectangle", "trackId": "t-adj", "from": 0, "durationInFrames": 60 },
                { "id": "sh-b", "type": "shape", "shapeType": "rectangle", "trackId": "t-adj", "from": 0, "durationInFrames": 60 },
                { "id": "adj-1", "type": "adjustment", "trackId": "t-adj", "from": 0, "durationInFrames": 60 },
                { "id": "aud-1", "type": "audio", "trackId": "t-aud", "from": 0, "durationInFrames": 60, "mediaId": "m-aud" }
            ],
            "transitions": [],
            "keyframes": []
        }
    }"##;
    let mut session = Session::from_json(raw, 1).expect("open");
    let baseline = session.to_json().expect("baseline");

    let assert_refused_clean = |s: &mut Session, cmd: Command, expected_json: &str, rev: u64| {
        let depth = s.undo_depth(None);
        let err = s.apply(cmd, Some(rev)).expect_err("must be refused");
        assert!(matches!(err, SessionError::Invalid { .. }), "{err:?}");
        assert_eq!(s.revision(), rev);
        assert_eq!(s.undo_depth(None), depth);
        let after = s.to_json().expect("to_json after refusal");
        assert_eq!(after, expected_json);
        Project::parse(&after).expect("project remains parseable");
    };

    assert_refused_clean(
        &mut session,
        Command::UpdateTrack {
            composition_id: None,
            id: "t-muted".into(),
            order: None,
            visible: None,
            solo: None,
            muted: Some(false),
            volume: None,
            locked: None,
            sync_locked: None,
        },
        &baseline,
        1,
    );

    assert_refused_clean(
        &mut session,
        Command::UpdateMixerStrip {
            strip_id: "t-muted".into(),
            name: None,
            volume: None,
            pan: None,
            muted: Some(false),
            solo: None,
            output_bus_id: None,
        },
        &baseline,
        1,
    );

    assert_refused_clean(
        &mut session,
        Command::UpdateMixerStrip {
            strip_id: "t-quiet".into(),
            name: None,
            volume: Some(0.0),
            pan: None,
            muted: None,
            solo: None,
            output_bus_id: None,
        },
        &baseline,
        1,
    );

    assert_refused_clean(
        &mut session,
        Command::SetItemKeyframes {
            composition_id: None,
            item_id: "vid-ramp-quiet-track".into(),
            keyframes_json: Some(
                r#"{"itemId":"vid-ramp-quiet-track","lanes":[{"property":"volume","keyframes":[{"frame":0,"value":-60.0,"easing":"linear"}]}]}"#.into(),
            ),
        },
        &baseline,
        1,
    );

    assert_refused_clean(
        &mut session,
        Command::SetKeyframe {
            composition_id: None,
            item_id: "vid-ramp-quiet-track".into(),
            property: "volume".into(),
            frame: 0.0,
            value: editor_core::commands::CommandPropertyValue::Scalar(-60.0),
            easing: "linear".into(),
        },
        &baseline,
        1,
    );

    assert_refused_clean(
        &mut session,
        Command::SetPropertyLink {
            composition_id: None,
            item_id: "sh-a".into(),
            target_property: "x".into(),
            source_item_id: "adj-1".into(),
            source_property: "x".into(),
            enabled: true,
            offset_frames: 0.0,
        },
        &baseline,
        1,
    );

    assert_refused_clean(
        &mut session,
        Command::SetPropertyLink {
            composition_id: None,
            item_id: "sh-a".into(),
            target_property: "x".into(),
            source_item_id: "nonexistent".into(),
            source_property: "x".into(),
            enabled: true,
            offset_frames: 0.0,
        },
        &baseline,
        1,
    );

    assert_refused_clean(
        &mut session,
        Command::SetPropertyLink {
            composition_id: None,
            item_id: "sh-a".into(),
            target_property: "x".into(),
            source_item_id: "sh-a".into(),
            source_property: "x".into(),
            enabled: true,
            offset_frames: 0.0,
        },
        &baseline,
        1,
    );

    assert_refused_clean(
        &mut session,
        Command::SetPropertyExpression {
            composition_id: None,
            item_id: "sh-a".into(),
            target_property: "x".into(),
            source: r#"thisComp.layer("aud-1").transform.x"#.into(),
            enabled: true,
        },
        &baseline,
        1,
    );

    session
        .apply(
            Command::SetPropertyLink {
                composition_id: None,
                item_id: "sh-a".into(),
                target_property: "x".into(),
                source_item_id: "sh-b".into(),
                source_property: "x".into(),
                enabled: true,
                offset_frames: 0.0,
            },
            Some(1),
        )
        .expect("valid link sh-a -> sh-b");
    let linked_json = session.to_json().expect("linked json");
    Project::parse(&linked_json).expect("linked parses");

    assert_refused_clean(
        &mut session,
        Command::SetPropertyLink {
            composition_id: None,
            item_id: "sh-b".into(),
            target_property: "x".into(),
            source_item_id: "sh-a".into(),
            source_property: "x".into(),
            enabled: true,
            offset_frames: 0.0,
        },
        &linked_json,
        2,
    );
}

#[test]
fn interleaved_cross_scope_undo_refuses_until_newer_scope_change_is_undone_and_never_duplicates_ids()
 {
    let doc = r#"{
        "schemaVersion": "2.1",
        "id": "p-xscope-undo",
        "name": "CrossScopeUndo",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "order": 0, "visible": true }],
            "items": [
                {
                    "id": "w1",
                    "type": "composition",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 200,
                    "compositionId": "c1",
                    "compositionWidth": 1280,
                    "compositionHeight": 720,
                    "sourceStart": 0,
                    "sourceDuration": 200,
                    "sourceFps": 30,
                    "speed": 1
                },
                {
                    "id": "tail",
                    "type": "image",
                    "trackId": "t0",
                    "from": 200,
                    "durationInFrames": 200,
                    "mediaId": "m-tail"
                }
            ],
            "compositions": [
                {
                    "id": "c1",
                    "name": "Comp 1",
                    "width": 1280,
                    "height": 720,
                    "fps": 30,
                    "durationInFrames": 200,
                    "tracks": [{ "id": "ct0", "order": 0, "visible": true }],
                    "items": [
                        {
                            "id": "inner-v",
                            "type": "video",
                            "trackId": "ct0",
                            "from": 0,
                            "durationInFrames": 200,
                            "mediaId": "m-inner",
                            "sourceStart": 0,
                            "sourceEnd": 200,
                            "sourceDuration": 200,
                            "sourceFps": 30,
                            "speed": 1
                        }
                    ]
                }
            ]
        }
    }"#;
    let mut session = Session::from_json(doc, 1).expect("parse fixture");

    session
        .apply(
            Command::Batch {
                composition_id: Some("c1".into()),
                cross_scope: true,
                commands: vec![
                    Command::RateStretch {
                        composition_id: Some("c1".into()),
                        targets: vec![editor_core::commands::RateStretchTarget {
                            item_id: "inner-v".into(),
                            new_from: 0,
                            new_duration: 400,
                            new_speed: 0.5,
                            linked_item_ids: Some(vec![]),
                            keep_speed_curve: false,
                        }],
                        ripple_mode: editor_core::commands::RateStretchRippleMode::Always,
                        locked_track_ids: vec![],
                    },
                    Command::UpdateComposition {
                        composition_id: Some("c1".into()),
                        id: "c1".into(),
                        duration_in_frames: Some(400),
                        width: None,
                        height: None,
                        fps: None,
                        background: None,
                    },
                    Command::PatchItems {
                        composition_id: None,
                        patches_json: r#"[{"id":"w1","durationInFrames":400,"sourceDuration":400},{"id":"tail","from":400}]"#.into(),
                        repair_transitions: false,
                    },
                ],
            },
            None,
        )
        .expect("cross-scope motion 0.5x");

    session
        .apply(
            Command::RemoveItems {
                composition_id: None,
                item_ids: vec!["tail".into()],
                repair_transitions: false,
            },
            None,
        )
        .expect("delete tail in root");

    let err = session
        .undo(Some("c1"))
        .expect_err("out-of-order motion undo must be refused while root has newer edit");
    assert!(matches!(err, SessionError::Invalid { .. }));
    assert_eq!(session.undo_depth(Some("c1")), 1);
    assert_eq!(
        session
            .project()
            .timeline
            .layers()
            .iter()
            .filter(|l| l.id == "tail")
            .count(),
        0
    );

    session.undo(None).expect("undo root delete first");
    assert_eq!(
        session
            .project()
            .timeline
            .layers()
            .iter()
            .filter(|l| l.id == "tail")
            .count(),
        1
    );

    session
        .undo(Some("c1"))
        .expect("motion undo now succeeds cleanly");
    assert_eq!(
        session
            .project()
            .timeline
            .layers()
            .iter()
            .filter(|l| l.id == "tail")
            .count(),
        1
    );
    let tail = session
        .project()
        .timeline
        .layers()
        .iter()
        .find(|l| l.id == "tail")
        .expect("tail restored");
    assert_eq!(tail.from, 200);
    assert_eq!(session.redo_depth(None), 0);
    Project::parse(&session.to_json().expect("json")).expect("round-trip clean");

    session
        .apply(
            Command::MoveItem {
                composition_id: None,
                item_id: "tail".into(),
                new_from: 250,
                new_track_id: None,
            },
            None,
        )
        .expect("diverge root after motion undo");
    let redo_err = session
        .redo(Some("c1"))
        .expect_err("cross-scope redo must be refused once root diverged");
    assert!(matches!(redo_err, SessionError::Invalid { .. }));
    assert_eq!(session.redo_depth(Some("c1")), 1);
}

#[test]
fn project_parse_rejects_duplicate_item_ids() {
    let dup_json = r#"{
        "schemaVersion": "2.1",
        "id": "p-dup",
        "name": "Dup",
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "order": 0, "visible": true }],
            "items": [
                { "id": "same", "type": "image", "trackId": "t0", "from": 0, "durationInFrames": 30, "mediaId": "m1" },
                { "id": "same", "type": "image", "trackId": "t0", "from": 30, "durationInFrames": 30, "mediaId": "m2" }
            ]
        }
    }"#;
    let err = Project::parse(dup_json).expect_err("duplicate item id must be rejected");
    assert!(err.0.contains("duplicate item id `same`"), "got: {}", err.0);
}

#[test]
fn cross_scope_history_handles_delete_restore_out_of_order_refusal_and_full_undo_redo_cycle() {
    let doc = r#"{
        "schemaVersion": "2.1",
        "id": "p-xscope-all",
        "name": "CrossScopeAll",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "order": 0, "visible": true }],
            "items": [
                {
                    "id": "w1",
                    "type": "composition",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 200,
                    "compositionId": "c1",
                    "compositionWidth": 1280,
                    "compositionHeight": 720,
                    "sourceStart": 0,
                    "sourceDuration": 200,
                    "sourceFps": 30,
                    "speed": 1
                },
                {
                    "id": "tail",
                    "type": "image",
                    "trackId": "t0",
                    "from": 200,
                    "durationInFrames": 200,
                    "mediaId": "m-tail"
                }
            ],
            "compositions": [
                {
                    "id": "c1",
                    "name": "Comp 1",
                    "width": 1280,
                    "height": 720,
                    "fps": 30,
                    "durationInFrames": 200,
                    "tracks": [{ "id": "ct0", "order": 0, "visible": true }],
                    "items": [
                        {
                            "id": "inner-v",
                            "type": "video",
                            "trackId": "ct0",
                            "from": 0,
                            "durationInFrames": 200,
                            "mediaId": "m-inner",
                            "sourceStart": 0,
                            "sourceEnd": 200,
                            "sourceDuration": 200,
                            "sourceFps": 30,
                            "speed": 1
                        }
                    ]
                }
            ]
        }
    }"#;

    let edit_2x_batch = Command::Batch {
        composition_id: None,
        cross_scope: true,
        commands: vec![
            Command::RateStretch {
                composition_id: Some("c1".into()),
                targets: vec![editor_core::commands::RateStretchTarget {
                    item_id: "inner-v".into(),
                    new_from: 0,
                    new_duration: 100,
                    new_speed: 2.0,
                    linked_item_ids: Some(vec![]),
                    keep_speed_curve: false,
                }],
                ripple_mode: editor_core::commands::RateStretchRippleMode::Always,
                locked_track_ids: vec![],
            },
            Command::UpdateComposition {
                composition_id: None,
                id: "c1".into(),
                duration_in_frames: Some(100),
                width: None,
                height: None,
                fps: None,
                background: None,
            },
            Command::PatchItems {
                composition_id: None,
                patches_json: r#"[{"id":"w1","durationInFrames":100,"sourceDuration":100},{"id":"tail","from":100}]"#.into(),
                repair_transitions: false,
            },
        ],
    };

    let mut s_del = Session::from_json(doc, 1).expect("parse s_del");
    s_del.apply(edit_2x_batch.clone(), None).expect("edit 2x");
    s_del
        .apply(
            Command::Batch {
                composition_id: None,
                cross_scope: false,
                commands: vec![
                    Command::RemoveItems {
                        composition_id: None,
                        item_ids: vec!["w1".into()],
                        repair_transitions: false,
                    },
                    Command::DeleteComposition {
                        composition_id: None,
                        id: "c1".into(),
                    },
                ],
            },
            None,
        )
        .expect("delete wrapper and comp");
    s_del.undo(None).expect("undo delete comp");
    s_del
        .undo(None)
        .expect("undo edit 2x after restoring deleted comp");
    assert_eq!(s_del.project().compositions["c1"].duration_in_frames, 200);

    let mut s_order = Session::from_json(doc, 1).expect("parse s_order");
    s_order
        .apply(
            Command::MoveItem {
                composition_id: Some("c1".into()),
                item_id: "inner-v".into(),
                new_from: 5,
                new_track_id: None,
            },
            None,
        )
        .expect("motion edit");
    s_order.apply(edit_2x_batch.clone(), None).expect("edit 2x");
    assert!(
        s_order.undo(Some("c1")).is_err(),
        "out-of-order motion undo must be refused while root 2x is newer"
    );
    s_order.undo(None).expect("undo root 2x first");
    s_order.undo(Some("c1")).expect("undo motion edit");
    s_order.redo(Some("c1")).expect("redo motion edit");
    s_order
        .redo(None)
        .expect("redo root 2x after redoing motion edit");
    assert_eq!(s_order.project().compositions["c1"].duration_in_frames, 100);

    let mut s_rev = Session::from_json(doc, 1).expect("parse s_rev");
    s_rev
        .apply(
            Command::MoveItem {
                composition_id: None,
                item_id: "tail".into(),
                new_from: 220,
                new_track_id: None,
            },
            None,
        )
        .expect("root move");
    s_rev
        .apply(
            Command::Batch {
                composition_id: Some("c1".into()),
                cross_scope: true,
                commands: vec![
                    Command::RateStretch {
                        composition_id: Some("c1".into()),
                        targets: vec![editor_core::commands::RateStretchTarget {
                            item_id: "inner-v".into(),
                            new_from: 0,
                            new_duration: 400,
                            new_speed: 0.5,
                            linked_item_ids: Some(vec![]),
                            keep_speed_curve: false,
                        }],
                        ripple_mode: editor_core::commands::RateStretchRippleMode::Always,
                        locked_track_ids: vec![],
                    },
                    Command::UpdateComposition {
                        composition_id: Some("c1".into()),
                        id: "c1".into(),
                        duration_in_frames: Some(400),
                        width: None,
                        height: None,
                        fps: None,
                        background: None,
                    },
                    Command::PatchItems {
                        composition_id: None,
                        patches_json: r#"[{"id":"w1","durationInFrames":400,"sourceDuration":400},{"id":"tail","from":420}]"#.into(),
                        repair_transitions: false,
                    },
                ],
            },
            None,
        )
        .expect("motion 0.5x");
    assert!(
        s_rev.undo(None).is_err(),
        "out-of-order root undo must be refused while motion 0.5x is newer"
    );
    s_rev.undo(Some("c1")).expect("undo motion 0.5x first");
    s_rev.undo(None).expect("undo root move");
    s_rev.redo(None).expect("redo root move");
    s_rev.redo(Some("c1")).expect("redo motion 0.5x");
    assert_eq!(s_rev.project().compositions["c1"].duration_in_frames, 400);

    let nested_doc = r#"{
        "schemaVersion": "2.1",
        "id": "p-nested-del",
        "name": "NestedDel",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "order": 0, "visible": true }],
            "items": [
                {
                    "id": "w1",
                    "type": "composition",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 100,
                    "compositionId": "c1",
                    "compositionWidth": 1280,
                    "compositionHeight": 720,
                    "sourceStart": 0,
                    "sourceDuration": 100,
                    "sourceFps": 30,
                    "speed": 1
                }
            ],
            "compositions": [
                {
                    "id": "c1",
                    "name": "Outer",
                    "width": 1280,
                    "height": 720,
                    "fps": 30,
                    "durationInFrames": 100,
                    "tracks": [{ "id": "ct1", "order": 0, "visible": true }],
                    "items": [
                        {
                            "id": "w2",
                            "type": "composition",
                            "trackId": "ct1",
                            "from": 0,
                            "durationInFrames": 100,
                            "compositionId": "c2",
                            "compositionWidth": 1280,
                            "compositionHeight": 720,
                            "sourceStart": 0,
                            "sourceDuration": 100,
                            "sourceFps": 30,
                            "speed": 1
                        }
                    ]
                },
                {
                    "id": "c2",
                    "name": "Inner",
                    "width": 1280,
                    "height": 720,
                    "fps": 30,
                    "durationInFrames": 100,
                    "tracks": [{ "id": "ct2", "order": 0, "visible": true }],
                    "items": [
                        {
                            "id": "v2",
                            "type": "image",
                            "trackId": "ct2",
                            "from": 0,
                            "durationInFrames": 100,
                            "mediaId": "m2"
                        }
                    ]
                }
            ]
        }
    }"#;
    let mut s_nested = Session::from_json(nested_doc, 1).expect("parse nested");
    s_nested
        .apply(
            Command::Batch {
                composition_id: None,
                cross_scope: true,
                commands: vec![
                    Command::RemoveItems {
                        composition_id: None,
                        item_ids: vec!["w1".into()],
                        repair_transitions: false,
                    },
                    Command::RemoveItems {
                        composition_id: Some("c1".into()),
                        item_ids: vec!["w2".into()],
                        repair_transitions: false,
                    },
                    Command::DeleteComposition {
                        composition_id: None,
                        id: "c1".into(),
                    },
                    Command::DeleteComposition {
                        composition_id: None,
                        id: "c2".into(),
                    },
                ],
            },
            None,
        )
        .expect("delete nested comps");
    s_nested.undo(None).expect("undo nested comp delete");
    assert!(s_nested.project().compositions.contains_key("c1"));
    assert!(s_nested.project().compositions.contains_key("c2"));
    s_nested.redo(None).expect("redo nested comp delete");
    s_nested.undo(None).expect("second undo nested comp delete");
    assert!(s_nested.project().compositions.contains_key("c1"));

    let two_comp_doc = r#"{
        "schemaVersion": "2.1",
        "id": "p-two-comps",
        "name": "TwoComps",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "order": 0, "visible": true }],
            "items": [
                {
                    "id": "orig-v",
                    "type": "video",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 200,
                    "mediaId": "m1",
                    "sourceStart": 0,
                    "sourceEnd": 200,
                    "sourceDuration": 200,
                    "sourceFps": 30,
                    "speed": 1
                },
                {
                    "id": "w2",
                    "type": "composition",
                    "trackId": "t0",
                    "from": 200,
                    "durationInFrames": 200,
                    "compositionId": "c2",
                    "compositionWidth": 1280,
                    "compositionHeight": 720,
                    "sourceStart": 0,
                    "sourceDuration": 200,
                    "sourceFps": 30,
                    "speed": 1
                }
            ],
            "compositions": [
                {
                    "id": "c2",
                    "name": "Comp 2",
                    "width": 1280,
                    "height": 720,
                    "fps": 30,
                    "durationInFrames": 200,
                    "tracks": [{ "id": "ct2", "order": 0, "visible": true }],
                    "items": [
                        {
                            "id": "iv2",
                            "type": "video",
                            "trackId": "ct2",
                            "from": 0,
                            "durationInFrames": 200,
                            "mediaId": "m2",
                            "sourceStart": 0,
                            "sourceEnd": 200,
                            "sourceDuration": 200,
                            "sourceFps": 30,
                            "speed": 1
                        }
                    ]
                }
            ]
        }
    }"#;
    let precomp_c1 = Command::Batch {
        composition_id: None,
        cross_scope: false,
        commands: vec![
            Command::UpsertComposition {
                composition_id: None,
                composition_json: r#"{
                    "id": "c1",
                    "name": "Comp 1",
                    "width": 1280,
                    "height": 720,
                    "fps": 30,
                    "durationInFrames": 200,
                    "tracks": [{ "id": "ct1", "order": 0, "visible": true }],
                    "items": [
                        {
                            "id": "iv1",
                            "type": "video",
                            "trackId": "ct1",
                            "from": 0,
                            "durationInFrames": 200,
                            "mediaId": "m1",
                            "sourceStart": 0,
                            "sourceEnd": 200,
                            "sourceDuration": 200,
                            "sourceFps": 30,
                            "speed": 1
                        }
                    ]
                }"#
                .into(),
            },
            Command::RemoveItems {
                composition_id: None,
                item_ids: vec!["orig-v".into()],
                repair_transitions: false,
            },
            Command::InsertItems {
                composition_id: None,
                items_json: r#"[{
                    "id": "w1",
                    "type": "composition",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 200,
                    "compositionId": "c1",
                    "compositionWidth": 1280,
                    "compositionHeight": 720,
                    "sourceStart": 0,
                    "sourceDuration": 200,
                    "sourceFps": 30,
                    "speed": 1
                }]"#
                .into(),
                repair_transitions: false,
            },
        ],
    };
    let motion_speed_batch =
        |comp: &str, inner: &str, wrapper: &str, dur: i64, speed: f64| Command::Batch {
            composition_id: Some(comp.into()),
            cross_scope: true,
            commands: vec![
                Command::RateStretch {
                    composition_id: Some(comp.into()),
                    targets: vec![editor_core::commands::RateStretchTarget {
                        item_id: inner.into(),
                        new_from: 0,
                        new_duration: dur,
                        new_speed: speed,
                        linked_item_ids: Some(vec![]),
                        keep_speed_curve: false,
                    }],
                    ripple_mode: editor_core::commands::RateStretchRippleMode::Always,
                    locked_track_ids: vec![],
                },
                Command::UpdateComposition {
                    composition_id: Some(comp.into()),
                    id: comp.into(),
                    duration_in_frames: Some(dur),
                    width: None,
                    height: None,
                    fps: None,
                    background: None,
                },
                Command::PatchItems {
                    composition_id: None,
                    patches_json: format!(
                        r#"[{{"id":"{wrapper}","durationInFrames":{dur},"sourceDuration":{dur}}}]"#
                    ),
                    repair_transitions: false,
                },
            ],
        };

    let mut s_chain = Session::from_json(two_comp_doc, 1).expect("parse s_chain");
    s_chain.apply(precomp_c1.clone(), None).expect("precomp c1");
    s_chain
        .apply(motion_speed_batch("c2", "iv2", "w2", 100, 2.0), None)
        .expect("motion c2");
    s_chain
        .apply(motion_speed_batch("c1", "iv1", "w1", 100, 2.0), None)
        .expect("motion c1");
    assert!(
        s_chain.undo(None).is_err(),
        "precomp c1 undo must be refused when c2 also modified root in between"
    );
    s_chain.undo(Some("c1")).expect("undo c1 first");
    s_chain.undo(Some("c2")).expect("undo c2 second");
    s_chain.undo(None).expect("undo precomp c1 last");

    let mut s_redo_motion = Session::from_json(two_comp_doc, 1).expect("parse s_redo_motion");
    s_redo_motion.apply(precomp_c1, None).expect("precomp c1");
    s_redo_motion
        .apply(motion_speed_batch("c1", "iv1", "w1", 133, 1.5), None)
        .expect("motion 1.5x");
    s_redo_motion.undo(None).expect("undo precomp c1");
    s_redo_motion.redo(None).expect("redo precomp c1");
    assert_eq!(
        s_redo_motion.project().compositions["c1"].duration_in_frames,
        133,
        "redoing precomp c1 must restore composition duration"
    );
    assert_eq!(
        s_redo_motion
            .project()
            .timeline
            .layer("w1")
            .expect("w1 exists after redo")
            .duration_in_frames,
        133,
        "redoing precomp c1 must restore wrapper duration synced by edits inside c1"
    );
    s_redo_motion
        .undo(Some("c1"))
        .expect("undo motion 1.5x after redoing precomp c1");
    assert_eq!(
        s_redo_motion.project().compositions["c1"].duration_in_frames,
        200
    );
    assert_eq!(
        s_redo_motion
            .project()
            .timeline
            .layer("w1")
            .expect("w1 exists after undoing motion 1.5x")
            .duration_in_frames,
        200
    );
    s_redo_motion
        .undo(None)
        .expect("undo precomp c1 after undoing motion 1.5x");

    let upsert_c1 = Command::UpsertComposition {
        composition_id: None,
        composition_json: r#"{
            "id": "c1",
            "name": "Comp 1 Updated",
            "width": 1280,
            "height": 720,
            "fps": 30,
            "durationInFrames": 100,
            "tracks": [{ "id": "ct0", "order": 0, "visible": true }],
            "items": [
                {
                    "id": "inner-v",
                    "type": "video",
                    "trackId": "ct0",
                    "from": 0,
                    "durationInFrames": 100,
                    "mediaId": "m-inner",
                    "sourceStart": 0,
                    "sourceEnd": 200,
                    "sourceDuration": 200,
                    "sourceFps": 30,
                    "speed": 2
                }
            ]
        }"#
        .into(),
    };
    let mut s_upsert0 = Session::from_json(doc, 1).expect("parse s_upsert0");
    s_upsert0
        .apply(edit_2x_batch.clone(), None)
        .expect("edit 2x");
    s_upsert0
        .apply(upsert_c1.clone(), None)
        .expect("upsert c1 keep_depth=0");
    s_upsert0.undo(None).expect("undo upsert c1");
    s_upsert0
        .undo(None)
        .expect("undo edit 2x after upsert undo (keep_depth=0)");

    let mut s_upsert1 = Session::from_json(doc, 1).expect("parse s_upsert1");
    s_upsert1
        .apply(
            Command::MoveItem {
                composition_id: Some("c1".into()),
                item_id: "inner-v".into(),
                new_from: 5,
                new_track_id: None,
            },
            None,
        )
        .expect("motion edit before upsert");
    s_upsert1.apply(edit_2x_batch, None).expect("edit 2x");
    s_upsert1
        .apply(upsert_c1, None)
        .expect("upsert c1 keep_depth=1");
    s_upsert1.undo(None).expect("undo upsert c1");
    s_upsert1
        .undo(None)
        .expect("undo edit 2x after upsert undo (keep_depth=1)");
    s_upsert1.undo(Some("c1")).expect("undo motion edit");
}

#[test]
fn update_composition_dimensions_sync_wrappers_and_compose_uses_authoritative_size() {
    use editor_core::compose::{Scene, layer_placement};
    use editor_core::project::Content;

    let doc = r##"{
        "schemaVersion": "2.1",
        "id": "comp-resize-sync",
        "name": "Comp Resize Sync",
        "metadata": { "width": 1920, "height": 1080, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [
                {
                    "id": "w-explicit",
                    "type": "composition",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 60,
                    "compositionId": "c1",
                    "compositionWidth": 1080,
                    "compositionHeight": 1920,
                    "transform": { "x": 0, "y": 0, "width": 1080, "height": 1920, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "w-scaled",
                    "type": "composition",
                    "trackId": "t0",
                    "from": 60,
                    "durationInFrames": 60,
                    "compositionId": "c1",
                    "compositionWidth": 1080,
                    "compositionHeight": 1920,
                    "transform": { "x": 10, "y": 20, "width": 540, "height": 960, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "w-auto",
                    "type": "composition",
                    "trackId": "t0",
                    "from": 120,
                    "durationInFrames": 60,
                    "compositionId": "c1",
                    "compositionWidth": 1080,
                    "compositionHeight": 1920
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": [
                {
                    "id": "c1",
                    "name": "Motion 1",
                    "editorKind": "composite-2d",
                    "fps": 30,
                    "width": 1080,
                    "height": 1920,
                    "durationInFrames": 60,
                    "tracks": [{ "id": "ct0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                    "items": [
                        {
                            "id": "inner-s",
                            "type": "shape",
                            "trackId": "ct0",
                            "from": 0,
                            "durationInFrames": 60,
                            "shapeType": "rectangle",
                            "fillColor": "#ff0000"
                        }
                    ],
                    "transitions": [],
                    "keyframes": []
                }
            ]
        }
    }"##;

    let mut session = Session::from_json(doc, 1).expect("open");
    session
        .apply(
            Command::UpdateComposition {
                id: "c1".into(),
                composition_id: Some("c1".into()),
                fps: None,
                duration_in_frames: None,
                width: Some(1920.0),
                height: Some(1080.0),
                background: None,
            },
            Some(1),
        )
        .expect("swap comp dimensions to 1920x1080");

    let check_wrapper = |s: &Session, id: &str| {
        let layer = s.project().timeline.layer(id).expect("wrapper");
        let Content::Composition { width, height, .. } = layer.content else {
            panic!("expected composition layer");
        };
        let tr = layer.transform.map(|t| (t.width, t.height));
        (width, height, tr)
    };

    assert_eq!(
        check_wrapper(&session, "w-explicit"),
        (1920.0, 1080.0, Some((Some(1920.0), Some(1080.0))))
    );
    assert_eq!(
        check_wrapper(&session, "w-scaled"),
        (1920.0, 1080.0, Some((Some(960.0), Some(540.0))))
    );
    assert_eq!(check_wrapper(&session, "w-auto"), (1920.0, 1080.0, None));

    session.undo(Some("c1")).expect("undo comp resize");
    assert_eq!(
        check_wrapper(&session, "w-explicit"),
        (1080.0, 1920.0, Some((Some(1080.0), Some(1920.0))))
    );
    assert_eq!(
        check_wrapper(&session, "w-scaled"),
        (1080.0, 1920.0, Some((Some(540.0), Some(960.0))))
    );
    assert_eq!(check_wrapper(&session, "w-auto"), (1080.0, 1920.0, None));

    session.redo(Some("c1")).expect("redo comp resize");
    assert_eq!(
        check_wrapper(&session, "w-explicit"),
        (1920.0, 1080.0, Some((Some(1920.0), Some(1080.0))))
    );

    let stale_doc = r##"{
        "schemaVersion": "2.1",
        "id": "stale-wrapper",
        "name": "Stale Wrapper",
        "metadata": { "width": 1920, "height": 1080, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [
                {
                    "id": "w0",
                    "type": "composition",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "compositionId": "c1",
                    "compositionWidth": 1080,
                    "compositionHeight": 1920
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": [
                {
                    "id": "c1",
                    "name": "Motion 1",
                    "fps": 30,
                    "width": 1920,
                    "height": 1080,
                    "durationInFrames": 30,
                    "tracks": [],
                    "items": [],
                    "transitions": [],
                    "keyframes": []
                }
            ]
        }
    }"##;
    let project = Project::parse(stale_doc).expect("parse stale");
    let root = Scene::root(&project);
    let w0 = project.timeline.layer("w0").expect("w0");
    let (inner, _) = root.inside(&project, w0, 0).expect("inside");
    assert_eq!(inner.logical, (1920.0, 1080.0));
    let placed = layer_placement(&root, w0, (1920, 1080), 0)
        .expect("placement")
        .expect("visible");
    assert!((placed.media[2] - 1920.0).abs() < 0.5 && (placed.media[3] - 1080.0).abs() < 0.5);
}

#[test]
fn delegated_wrapper_duration_sync_scales_keyframes_across_wrappers_and_undoes() {
    let doc = r##"{
        "schemaVersion": "2.1",
        "id": "wrapper-kf-sync",
        "name": "Wrapper Keyframe Sync",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [
                {
                    "id": "w1",
                    "type": "composition",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 200,
                    "compositionId": "c1",
                    "compositionWidth": 1280,
                    "compositionHeight": 720,
                    "sourceStart": 0,
                    "sourceDuration": 200,
                    "sourceFps": 30
                },
                {
                    "id": "w2",
                    "type": "composition",
                    "trackId": "t0",
                    "from": 250,
                    "durationInFrames": 100,
                    "compositionId": "c1",
                    "compositionWidth": 1280,
                    "compositionHeight": 720,
                    "sourceStart": 0,
                    "sourceDuration": 200,
                    "sourceFps": 30
                },
                {
                    "id": "w3",
                    "type": "composition",
                    "trackId": "t0",
                    "from": 400,
                    "durationInFrames": 200,
                    "compositionId": "c1",
                    "compositionWidth": 1280,
                    "compositionHeight": 720,
                    "sourceStart": 0,
                    "sourceDuration": 200,
                    "sourceFps": 30,
                    "timeRemap": 0.0
                }
            ],
            "transitions": [],
            "keyframes": [
                {
                    "itemId": "w1",
                    "lanes": [{
                        "property": "opacity",
                        "keyframes": [
                            { "id": "k1", "frame": 0, "value": 0.0, "easing": "linear" },
                            { "id": "k2", "frame": 100, "value": 1.0, "easing": "linear" },
                            { "id": "k3", "frame": 200, "value": 0.5, "easing": "linear" }
                        ]
                    }]
                },
                {
                    "itemId": "w2",
                    "lanes": [{
                        "property": "opacity",
                        "keyframes": [
                            { "id": "k4", "frame": 0, "value": 1.0, "easing": "linear" },
                            { "id": "k5", "frame": 50, "value": 0.5, "easing": "linear" },
                            { "id": "k6", "frame": 100, "value": 0.0, "easing": "linear" }
                        ]
                    }]
                },
                {
                    "itemId": "w3",
                    "lanes": [{
                        "property": "opacity",
                        "keyframes": [
                            { "id": "k7", "frame": 0, "value": 0.2, "easing": "linear" },
                            { "id": "k8", "frame": 100, "value": 0.8, "easing": "linear" }
                        ]
                    }]
                }
            ],
            "compositions": [{
                "id": "c1",
                "name": "Comp 1",
                "fps": 30,
                "width": 1280,
                "height": 720,
                "durationInFrames": 200,
                "tracks": [{ "id": "ct0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                "items": [{
                    "id": "iv1",
                    "type": "video",
                    "trackId": "ct0",
                    "from": 0,
                    "durationInFrames": 200,
                    "mediaId": "m1",
                    "sourceStart": 0,
                    "sourceEnd": 200,
                    "sourceDuration": 200,
                    "sourceFps": 30,
                    "speed": 1
                }],
                "transitions": [],
                "keyframes": []
            }]
        }
    }"##;

    let frames_of = |s: &Session, id: &str| -> Vec<f64> {
        s.project()
            .timeline
            .keyframes(id)
            .expect("item has keyframes")
            .lanes[0]
            .keyframes
            .iter()
            .map(|k| k.frame)
            .collect()
    };

    let mut s = Session::from_json(doc, 1).expect("parse");

    // First verify an ordinary patchItems trim carrying durationInFrames + sourceDuration WITHOUT
    // `scaleKeyframes: true` leaves wrapper keyframes untouched.
    s.apply(
        Command::PatchItems {
            composition_id: None,
            patches_json: r#"[{"id":"w2","durationInFrames":80,"sourceDuration":200}]"#.into(),
            repair_transitions: false,
        },
        Some(1),
    )
    .expect("plain trim without scaleKeyframes");
    assert_eq!(
        frames_of(&s, "w2"),
        vec![0.0, 50.0, 100.0],
        "ordinary patchItems without scaleKeyframes: true must not alter wrapper keyframes"
    );
    s.undo(None).expect("undo plain trim");
    let rev = s.revision();

    let batch = Command::Batch {
        composition_id: None,
        cross_scope: true,
        commands: vec![
            Command::RateStretch {
                composition_id: Some("c1".into()),
                targets: vec![editor_core::commands::RateStretchTarget {
                    item_id: "iv1".into(),
                    new_from: 0,
                    new_duration: 100,
                    new_speed: 2.0,
                    linked_item_ids: Some(vec![]),
                    keep_speed_curve: false,
                }],
                ripple_mode: editor_core::commands::RateStretchRippleMode::Always,
                locked_track_ids: vec![],
            },
            Command::UpdateComposition {
                composition_id: None,
                id: "c1".into(),
                duration_in_frames: Some(100),
                width: None,
                height: None,
                fps: None,
                background: None,
            },
            Command::PatchItems {
                composition_id: None,
                patches_json: r#"[
                    {"id":"w1","durationInFrames":100,"sourceDuration":100,"scaleKeyframes":true},
                    {"id":"w2","durationInFrames":50,"sourceDuration":100,"scaleKeyframes":true},
                    {"id":"w3","durationInFrames":100,"sourceDuration":100,"scaleKeyframes":true}
                ]"#
                .into(),
                repair_transitions: false,
            },
        ],
    };

    let delta = s.apply(batch, Some(rev)).expect("apply delegated stretch");
    assert!(
        delta
            .changes
            .contains(&editor_core::commands::ChangeKind::Keyframes)
    );
    assert_eq!(frames_of(&s, "w1"), vec![0.0, 50.0, 100.0]);
    assert_eq!(frames_of(&s, "w2"), vec![0.0, 25.0, 50.0]);
    assert_eq!(
        frames_of(&s, "w3"),
        vec![0.0, 100.0],
        "time-remapped wrapper keyframes must not be scaled"
    );

    let saved = s.to_json().expect("serialize");
    Project::parse(&saved).expect("round-trip parse");

    s.undo(None).expect("undo delegated stretch");
    assert_eq!(frames_of(&s, "w1"), vec![0.0, 100.0, 200.0]);
    assert_eq!(frames_of(&s, "w2"), vec![0.0, 50.0, 100.0]);
    assert_eq!(frames_of(&s, "w3"), vec![0.0, 100.0]);
    assert_eq!(
        s.project().timeline.layer("w1").unwrap().duration_in_frames,
        200
    );
    assert_eq!(
        s.project().timeline.layer("w2").unwrap().duration_in_frames,
        100
    );

    s.redo(None).expect("redo delegated stretch");
    assert_eq!(frames_of(&s, "w1"), vec![0.0, 50.0, 100.0]);
    assert_eq!(frames_of(&s, "w2"), vec![0.0, 25.0, 50.0]);
    assert_eq!(frames_of(&s, "w3"), vec![0.0, 100.0]);
}

#[test]
fn re_enabling_saved_disabled_clip_clears_enabled_through_merge_non_engine_metadata() {
    let doc = r##"{
        "schemaVersion": "2.1",
        "id": "enabled-merge",
        "name": "Enabled Merge",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "timeline": {
            "tracks": [
                { "id": "v1", "kind": "video", "visible": true, "order": 0, "items": [] },
                { "id": "a1", "kind": "audio", "visible": true, "order": 1, "items": [] }
            ],
            "items": [
                {
                    "id": "img1",
                    "type": "image",
                    "trackId": "v1",
                    "from": 0,
                    "durationInFrames": 30,
                    "mediaId": "m-img",
                    "label": "Hero"
                },
                {
                    "id": "aud1",
                    "type": "audio",
                    "trackId": "a1",
                    "from": 0,
                    "durationInFrames": 30,
                    "mediaId": "m-aud",
                    "label": "Voice"
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(doc, 1).expect("parse");
    for id in ["img1", "aud1"] {
        s.apply(
            Command::SetItemEnabled {
                composition_id: None,
                item_id: id.into(),
                enabled: false,
            },
            None,
        )
        .expect("disable");
    }
    let disabled_saved: serde_json::Value =
        serde_json::from_str(&s.to_json().expect("save disabled")).expect("json");

    for id in ["img1", "aud1"] {
        s.apply(
            Command::SetItemEnabled {
                composition_id: None,
                item_id: id.into(),
                enabled: true,
            },
            None,
        )
        .expect("re-enable");
    }
    let mut reenabled_out: serde_json::Value =
        serde_json::from_str(&s.to_json().expect("save enabled")).expect("json");
    editor_core::project::merge_non_engine_metadata(&mut reenabled_out, &disabled_saved);

    let items = reenabled_out["timeline"]["items"]
        .as_array()
        .expect("items");
    for item in items {
        assert!(
            item.get("enabled").is_none(),
            "stale enabled:false must not be resurrected on merge: {item}"
        );
    }
    let reparsed = Project::parse(&serde_json::to_string(&reenabled_out).unwrap()).expect("parse");
    assert!(reparsed.timeline.layer("img1").unwrap().enabled);
    assert!(
        !reparsed.audio().expect("audio plan").clips.is_empty(),
        "re-enabled audio clip must produce audio after merge + reparse"
    );
}

#[test]
fn disabled_track_matte_produces_undrawn_matte_changes_hash_and_drops_needed_media() {
    let doc = r##"{
        "schemaVersion": "2.1",
        "id": "matte-disable",
        "name": "Matte Disable",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "timeline": {
            "tracks": [
                { "id": "v2", "kind": "video", "visible": false, "order": -1, "items": [] },
                { "id": "v1", "kind": "video", "visible": true, "order": 0, "items": [] }
            ],
            "items": [
                {
                    "id": "matte-src",
                    "type": "image",
                    "trackId": "v2",
                    "from": 0,
                    "durationInFrames": 30,
                    "mediaId": "m-matte"
                },
                {
                    "id": "fill-layer",
                    "type": "image",
                    "trackId": "v1",
                    "from": 0,
                    "durationInFrames": 30,
                    "mediaId": "m-fill",
                    "trackMatte": { "layerId": "matte-src", "mode": "alpha" }
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut s = Session::from_json(doc, 1).expect("parse");
    let fps_map = std::collections::HashMap::new();
    let g_enabled = editor_core::render_plan::compile_render_graph(
        s.project(),
        10,
        (640, 360),
        0,
        false,
        &fps_map,
    )
    .expect("compile enabled");
    let matte_drawn_before = g_enabled.nodes.iter().find_map(|n| match &n.kind {
        editor_core::render_plan::RenderNodeKind::MatteSource { drawn, .. } => Some(*drawn),
        _ => None,
    });
    assert_eq!(matte_drawn_before, Some(true));
    assert!(s.project().needed_media_at(10).images.contains("m-matte"));
    assert!(s.project().needed_media().images.contains("m-matte"));

    s.apply(
        Command::SetItemEnabled {
            composition_id: None,
            item_id: "matte-src".into(),
            enabled: false,
        },
        None,
    )
    .expect("disable matte");
    let g_disabled = editor_core::render_plan::compile_render_graph(
        s.project(),
        10,
        (640, 360),
        0,
        false,
        &fps_map,
    )
    .expect("compile disabled");
    let matte_drawn_after = g_disabled.nodes.iter().find_map(|n| match &n.kind {
        editor_core::render_plan::RenderNodeKind::MatteSource { drawn, .. } => Some(*drawn),
        _ => None,
    });
    assert_eq!(matte_drawn_after, Some(false));
    assert_ne!(
        g_enabled.node(g_enabled.root.unwrap()).unwrap().hash,
        g_disabled.node(g_disabled.root.unwrap()).unwrap().hash
    );
    assert!(!s.project().needed_media_at(10).images.contains("m-matte"));
    assert!(!s.project().needed_media().images.contains("m-matte"));
}

#[test]
fn disabling_controller_bypasses_parent_transform_and_enabling_restores_it() {
    let doc = r##"{
        "schemaVersion": "2.1",
        "id": "ctrl-disable",
        "name": "Controller Disable",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "timeline": {
            "tracks": [
                { "id": "v2", "kind": "video", "visible": true, "order": -1, "items": [] },
                { "id": "v1", "kind": "video", "visible": true, "order": 0, "items": [] }
            ],
            "items": [
                {
                    "id": "ctrl1",
                    "type": "controller",
                    "controllerKind": "null",
                    "trackId": "v2",
                    "from": 0,
                    "durationInFrames": 30,
                    "transform": { "x": 150, "y": 0, "width": 100, "height": 100 }
                },
                {
                    "id": "child1",
                    "type": "image",
                    "trackId": "v1",
                    "from": 0,
                    "durationInFrames": 30,
                    "mediaId": "m1",
                    "transform": { "x": 0, "y": 0, "width": 100, "height": 100 },
                    "transformParent": {
                        "parentItemId": "ctrl1",
                        "parentReference": { "x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0 },
                        "childLocalReference": { "x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0 },
                        "childWorldReference": { "x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0 }
                    }
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let placed_x = |s: &Session| -> f64 {
        let scene = editor_core::compose::Scene::root(s.project());
        let layer = s.project().timeline.layer("child1").unwrap();
        editor_core::compose::layer_placement(&scene, layer, (640, 360), 10)
            .unwrap()
            .unwrap()
            .media[0] as f64
    };
    let mut s = Session::from_json(doc, 1).expect("parse");
    let x_enabled = placed_x(&s);
    s.apply(
        Command::SetItemEnabled {
            composition_id: None,
            item_id: "ctrl1".into(),
            enabled: false,
        },
        None,
    )
    .expect("disable controller");
    let x_disabled = placed_x(&s);
    assert!(
        (x_enabled - x_disabled - 150.0).abs() < 1.0,
        "disabling parent controller must remove its 150px offset (enabled={x_enabled}, disabled={x_disabled})"
    );
    s.undo(None).expect("undo");
    assert!((placed_x(&s) - x_enabled).abs() < 0.01);
}
