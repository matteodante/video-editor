#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};

use editor_core::commands::{
    COMMAND_CATALOG, Command, NewLayerKind, NewLayerSpec, SessionError, TransformPatch,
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

fn sample_commands() -> impl Strategy<Value = usize> {
    0usize..6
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
            params: BTreeMap::from([("amount".to_owned(), 0.25)]),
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
        _ => Command::AddLayer {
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
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(8))]
    #[test]
    fn proptest_200_command_undo_redo_identity(kinds in prop::collection::vec(sample_commands(), 200)) {
        let initial = Project::parse(&base_project_json()).expect("base project");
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
fn apply_json_patch_root_undo_preserves_subcomposition_edits() {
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

    // Root timeline edit via applyJsonPatch (simulating root split/upsert).
    let root_patch = r##"{"ops":[{"op":"upsert","in":"items","value":{"id":"r0","trackId":"t0","from":0,"durationInFrames":30,"type":"shape","shapeType":"rectangle","fillColor":"#ffffff"}},{"op":"upsert","in":"items","value":{"id":"r1","trackId":"t0","from":30,"durationInFrames":30,"type":"shape","shapeType":"rectangle","fillColor":"#ffffff"}}]}"##;
    session
        .apply(
            Command::ApplyJsonPatch {
                composition_id: None,
                patch_json: root_patch.to_owned(),
            },
            Some(1),
        )
        .expect("root patch");

    // Independent edit inside subcomposition c1 via applyJsonPatch.
    let sub_patch = r##"{"ops":[{"op":"upsert","in":"items","composition":"c1","value":{"id":"s0","trackId":"ct0","from":12,"durationInFrames":40,"type":"shape","shapeType":"rectangle","fillColor":"#ff0000"}}]}"##;
    session
        .apply(
            Command::ApplyJsonPatch {
                composition_id: Some("c1".into()),
                patch_json: sub_patch.to_owned(),
            },
            Some(2),
        )
        .expect("sub patch");

    // Undoing root patch must restore root items without clobbering c1's edit.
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
