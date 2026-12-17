#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use serde_json::json;

use crate::audio::mixer::{AudioPluginFormat, AudioPluginSlot};
use crate::commands::nle_trim::{EditArgs, EditNewTrack, EditSource, EditSourceKind};
use crate::commands::templates::PromotedControlSpec;
use crate::commands::{
    Command, CommandPropertyValue, EffectParamValue, NewLayerKind, NewLayerSpec, SessionError,
    normalize_command_json,
};
use crate::multicam::{MulticamAngle, MulticamAudioMode, MulticamSyncMethod};
use crate::project::{Project, SCHEMA_VERSION, TimelineMarker};
use crate::session::Session;
use crate::template::ControlValue;
use crate::timeline::speed::{Ease, SpeedKey};
use crate::transcript::SourceRange;

fn base_project_json() -> String {
    json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "p-inv",
        "name": "Invariants",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [
                { "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "solo": false, "muted": false, "volume": 0.0 },
                { "id": "a1", "name": "A1", "kind": "audio", "order": 1, "visible": true, "solo": false, "muted": false, "volume": 0.0 }
            ],
            "items": [
                {
                    "id": "root-clip",
                    "type": "video",
                    "trackId": "t1",
                    "from": 0,
                    "durationInFrames": 60,
                    "mediaId": "m1",
                    "label": "Root Clip",
                    "transform": { "x": 0, "y": 0, "width": 1280, "height": 720, "rotation": 0, "opacity": 1 }
                }
            ],
            "transitions": [],
            "keyframes": []
        },
        "media": { "m1": "/media/clip1.mp4", "m2": "/media/clip2.mp4" }
    })
    .to_string()
}

fn assert_reopenable(session: &Session) -> Project {
    let saved = session
        .saved_project_json(None, None)
        .expect("saved_project_json");
    Project::parse(&saved).expect("Project::parse must reopen saved project")
}

#[test]
fn upsert_composition_undo_redo_preserves_all_edits_ui_meta_and_stacks() {
    let mut session = Session::from_json(&base_project_json(), 1).expect("open");

    let empty_seq_b = json!({
        "id": "seq-b",
        "name": "Sequence 2",
        "editorKind": "sequence",
        "fps": 30,
        "width": 1280,
        "height": 720,
        "durationInFrames": 0,
        "tracks": [
            { "id": "b-v1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0.0 }
        ],
        "items": [],
        "transitions": [],
        "keyframes": []
    })
    .to_string();

    session
        .apply(
            Command::UpsertComposition {
                composition_json: empty_seq_b,
                composition_id: None,
            },
            None,
        )
        .expect("create seq-b from root");
    assert_eq!(session.undo_depth(None), 1);

    session
        .apply(
            Command::AddTrack {
                composition_id: Some("seq-b".into()),
                id: "b-v2".into(),
                order: 1.0,
                visible: true,
                solo: false,
                muted: false,
                volume: 0.0,
                kind: None,
                name: None,
            },
            None,
        )
        .expect("add b-v2");
    session
        .apply(
            Command::InsertItems {
                composition_id: Some("seq-b".into()),
                items_json: json!([
                    {
                        "id": "b-clip",
                        "type": "video",
                        "trackId": "b-v1",
                        "from": 0,
                        "durationInFrames": 90,
                        "mediaId": "m1",
                        "label": "Edited Shot",
                        "shadowRemoval": {
                            "pieces": [{
                                "id": "sp1",
                                "jobId": "job-1",
                                "startFrame": 0,
                                "frames": 30,
                                "path": "cleaned/sp1.mp4"
                            }]
                        }
                    },
                    {
                        "id": "b-title",
                        "type": "text",
                        "trackId": "b-v2",
                        "from": 10,
                        "durationInFrames": 50,
                        "text": "Lower Third",
                        "label": "Title Layer"
                    }
                ])
                .to_string(),
                repair_transitions: false,
            },
            None,
        )
        .expect("insert items in seq-b");
    session
        .apply(
            Command::SetKeyframe {
                composition_id: Some("seq-b".into()),
                item_id: "b-clip".into(),
                property: "opacity".into(),
                frame: 15.0,
                value: CommandPropertyValue::Scalar(0.65),
                easing: "linear".into(),
            },
            None,
        )
        .expect("keyframe in seq-b");
    session
        .apply(
            Command::SetMarkers {
                composition_id: Some("seq-b".into()),
                markers: vec![TimelineMarker {
                    id: "mk-1".into(),
                    frame: 30,
                    label: Some("Beat".into()),
                    color: Some("#ff0000".into()),
                }],
            },
            None,
        )
        .expect("marker in seq-b");
    session
        .apply(
            Command::SetTimelineInOut {
                composition_id: Some("seq-b".into()),
                in_point: Some(12),
                out_point: Some(72),
                auto_mark: Some("out".into()),
            },
            None,
        )
        .expect("in/out in seq-b");
    session
        .apply(
            Command::SetUiMeta {
                composition_id: Some("seq-b".into()),
                tracks_json: Some(
                    json!({ "b-v2": { "name": "Titles", "color": "#22aaee" } }).to_string(),
                ),
                items_json: None,
                composition_json: Some(json!({ "name": "Hero Cut" }).to_string()),
                separated_vector_properties_json: Some(
                    json!({ "b-clip": ["position"] }).to_string(),
                ),
            },
            None,
        )
        .expect("ui_meta in seq-b");
    session
        .apply(
            Command::MoveItem {
                composition_id: Some("seq-b".into()),
                item_id: "b-clip".into(),
                new_from: 24,
                new_track_id: None,
            },
            None,
        )
        .expect("move b-clip to 24");
    session
        .apply(
            Command::MoveItem {
                composition_id: Some("seq-b".into()),
                item_id: "b-clip".into(),
                new_from: 48,
                new_track_id: None,
            },
            None,
        )
        .expect("move b-clip to 48");
    session
        .undo(Some("seq-b"))
        .expect("undo move to 48 in seq-b");
    session
        .set_item_extension_overlay(
            Some("seq-b"),
            "b-clip",
            "customPlugin.badge",
            Some(r#"{"ready":true}"#),
        )
        .expect("overlay on b-clip");

    let expected_b_undo_depth = session.undo_depth(Some("seq-b"));
    assert_eq!(expected_b_undo_depth, 7);
    assert_eq!(session.redo_depth(Some("seq-b")), 1);
    let json_before_root_undo = session.to_json().expect("json before undo");

    session.undo(None).expect("undo create seq-b from root");
    assert!(!session.project().compositions.contains_key("seq-b"));
    assert!(!session.ui_meta().compositions.contains_key("seq-b"));
    assert_eq!(session.undo_depth(Some("seq-b")), 0);
    assert_eq!(session.redo_depth(Some("seq-b")), 0);
    let reopened_after_undo = assert_reopenable(&session);
    assert!(!reopened_after_undo.compositions.contains_key("seq-b"));

    session.redo(None).expect("redo create seq-b from root");
    let comp_b = session
        .project()
        .compositions
        .get("seq-b")
        .expect("seq-b restored");
    assert_eq!(comp_b.timeline.tracks.len(), 2);
    assert_eq!(comp_b.timeline.layers.len(), 2);
    assert_eq!(comp_b.timeline.layer("b-clip").expect("b-clip").from, 24);
    assert!(comp_b.timeline.layer("b-title").is_some());
    assert!(comp_b.timeline.keyframes.contains_key("b-clip"));
    assert_eq!(comp_b.timeline.markers.len(), 1);
    assert_eq!(
        session
            .ui_meta()
            .compositions
            .get("seq-b")
            .and_then(|m| m.name.as_deref()),
        Some("Hero Cut")
    );
    assert_eq!(
        session
            .ui_meta()
            .compositions
            .get("seq-b")
            .map(|m| (m.in_out.in_point, m.in_out.out_point)),
        Some((Some(12), Some(72)))
    );
    assert_eq!(
        session
            .ui_meta()
            .tracks
            .get(&(Some("seq-b".into()), "b-v2".into()))
            .and_then(|m| m.name.as_deref()),
        Some("Titles")
    );
    assert_eq!(
        session
            .ui_meta()
            .items
            .get(&(Some("seq-b".into()), "b-clip".into()))
            .and_then(|m| m.label.as_deref()),
        Some("Edited Shot")
    );
    assert_eq!(
        session
            .ui_meta()
            .separated_vector_properties
            .get(&(Some("seq-b".into()), "b-clip".into())),
        Some(&vec!["position".to_owned()])
    );
    assert_eq!(session.undo_depth(Some("seq-b")), expected_b_undo_depth);
    assert_eq!(session.redo_depth(Some("seq-b")), 1);

    let json_after_root_redo = session.to_json().expect("json after redo");
    assert_eq!(json_after_root_redo, json_before_root_undo);
    assert!(json_after_root_redo.contains("\"customPlugin\""));
    assert!(json_after_root_redo.contains("cleaned/sp1.mp4"));

    let reloaded = assert_reopenable(&session);
    let reloaded_b = reloaded.compositions.get("seq-b").expect("reloaded seq-b");
    assert_eq!(reloaded_b.timeline.layers.len(), 2);
    assert_eq!(
        reloaded_b.timeline.layer("b-clip").expect("b-clip").from,
        24
    );
    assert_eq!(reloaded_b.timeline.markers.len(), 1);

    session
        .redo(Some("seq-b"))
        .expect("redo move to 48 still works inside restored seq-b");
    assert_eq!(
        session.project().compositions["seq-b"]
            .timeline
            .layer("b-clip")
            .expect("b-clip")
            .from,
        48
    );
    session
        .undo(Some("seq-b"))
        .expect("undo move back to 24 inside seq-b");
    session
        .undo(Some("seq-b"))
        .expect("undo move back to 0 inside seq-b");
    assert_eq!(
        session.project().compositions["seq-b"]
            .timeline
            .layer("b-clip")
            .expect("b-clip")
            .from,
        0
    );

    session.undo(None).expect("second undo of seq-b");
    assert!(!session.project().compositions.contains_key("seq-b"));
    session.redo(None).expect("second redo of seq-b");
    assert_eq!(
        session.project().compositions["seq-b"]
            .timeline
            .layer("b-clip")
            .expect("b-clip")
            .from,
        0
    );
    assert_eq!(session.redo_depth(Some("seq-b")), 2);

    let seq_c = json!({
        "id": "seq-c",
        "name": "Sequence 3",
        "editorKind": "sequence",
        "fps": 30,
        "width": 1280,
        "height": 720,
        "durationInFrames": 0,
        "tracks": [{ "id": "c-v1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0.0 }],
        "items": [],
        "transitions": [],
        "keyframes": []
    })
    .to_string();
    session
        .apply(
            Command::UpsertComposition {
                composition_json: seq_c,
                composition_id: Some("seq-b".into()),
            },
            None,
        )
        .expect("create seq-c from seq-b");
    session
        .apply(
            Command::AddLayer {
                composition_id: Some("seq-c".into()),
                spec: NewLayerSpec {
                    id: "c-note".into(),
                    track_id: "c-v1".into(),
                    from: 0,
                    duration_in_frames: 20,
                    source_size: None,
                    is_guide: None,
                    payload: NewLayerKind::Null,
                },
            },
            None,
        )
        .expect("edit seq-c");
    session.undo(Some("seq-b")).expect("undo seq-c from seq-b");
    assert!(!session.project().compositions.contains_key("seq-c"));
    assert_eq!(session.undo_depth(Some("seq-c")), 0);
    session.redo(Some("seq-b")).expect("redo seq-c from seq-b");
    assert!(
        session.project().compositions["seq-c"]
            .timeline
            .layer("c-note")
            .is_some()
    );
    assert_eq!(session.undo_depth(Some("seq-c")), 1);
    assert_reopenable(&session);
}

#[test]
fn precomp_batch_and_create_composition_undo_redo_preserve_inner_edits() {
    let mut session = Session::from_json(&base_project_json(), 1).expect("open");

    let precomp_json = json!({
        "id": "pre-1",
        "name": "Precomp 1",
        "editorKind": "composite-2d",
        "fps": 30,
        "width": 1280,
        "height": 720,
        "durationInFrames": 60,
        "tracks": [{ "id": "p-t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0.0 }],
        "items": [],
        "transitions": [],
        "keyframes": []
    })
    .to_string();
    let wrapper_json = json!([{
        "id": "wrap-1",
        "type": "composition",
        "trackId": "t1",
        "compositionId": "pre-1",
        "from": 0,
        "durationInFrames": 60,
        "compositionWidth": 1280,
        "compositionHeight": 720,
        "label": "Precomp Wrapper"
    }])
    .to_string();

    session
        .apply(
            Command::Batch {
                composition_id: None,
                cross_scope: true,
                commands: vec![
                    Command::UpsertComposition {
                        composition_json: precomp_json,
                        composition_id: None,
                    },
                    Command::RemoveItems {
                        composition_id: None,
                        item_ids: vec!["root-clip".into()],
                        repair_transitions: false,
                    },
                    Command::InsertItems {
                        composition_id: None,
                        items_json: wrapper_json,
                        repair_transitions: false,
                    },
                ],
            },
            None,
        )
        .expect("create precomp batch");

    session
        .apply(
            Command::AddLayer {
                composition_id: Some("pre-1".into()),
                spec: NewLayerSpec {
                    id: "inner-txt".into(),
                    track_id: "p-t1".into(),
                    from: 5,
                    duration_in_frames: 40,
                    source_size: None,
                    is_guide: None,
                    payload: NewLayerKind::Text {
                        text: "Keep Me".into(),
                        font_size: 48.0,
                        font_family: "Inter".into(),
                    },
                },
            },
            None,
        )
        .expect("add inner layer");

    session.undo(None).expect("undo precomp batch");
    assert!(!session.project().compositions.contains_key("pre-1"));
    assert!(session.project().timeline.layer("root-clip").is_some());
    assert!(session.project().timeline.layer("wrap-1").is_none());

    session.redo(None).expect("redo precomp batch");
    assert!(session.project().timeline.layer("wrap-1").is_some());
    assert!(session.project().timeline.layer("root-clip").is_none());
    assert!(
        session.project().compositions["pre-1"]
            .timeline
            .layer("inner-txt")
            .is_some()
    );
    assert_eq!(session.undo_depth(Some("pre-1")), 1);

    session
        .apply(
            Command::CreateComposition {
                id: "comp-empty".into(),
                fps: 30.0,
                duration_in_frames: 120,
                width: 1280.0,
                height: 720.0,
            },
            None,
        )
        .expect("create empty comp");
    session
        .apply(
            Command::AddTrack {
                composition_id: Some("comp-empty".into()),
                id: "ct1".into(),
                order: 0.0,
                visible: true,
                solo: false,
                muted: false,
                volume: 0.0,
                kind: None,
                name: None,
            },
            None,
        )
        .expect("add track inside comp-empty");
    session
        .apply(
            Command::SetTimelineInOut {
                composition_id: Some("comp-empty".into()),
                in_point: Some(0),
                out_point: Some(60),
                auto_mark: None,
            },
            None,
        )
        .expect("set in/out inside comp-empty");

    session.undo(None).expect("undo CreateComposition");
    assert!(!session.project().compositions.contains_key("comp-empty"));
    session.redo(None).expect("redo CreateComposition");
    assert_eq!(
        session.project().compositions["comp-empty"]
            .timeline
            .tracks
            .len(),
        1
    );
    assert_eq!(
        session
            .ui_meta()
            .compositions
            .get("comp-empty")
            .map(|m| m.in_out.out_point),
        Some(Some(60))
    );
    assert_reopenable(&session);
}

#[test]
fn add_audio_plugin_serde_accepts_non_empty_parameters_and_roundtrips() {
    let raw_cmd = r#"{
        "op": "addAudioPlugin",
        "strip_id": "a1",
        "slot": {
            "id": "slot-eq",
            "pluginId": "org.example.eq",
            "name": "Param EQ",
            "format": "clap",
            "path": "/plugins/eq.clap",
            "bypassed": false,
            "reportedLatencySamples": 128,
            "parameters": { "1": 0.5, "42": -3.25 }
        }
    }"#;
    let parsed: Command = serde_json::from_str(raw_cmd).expect("direct from_str::<Command>");
    let Command::AddAudioPlugin { slot, .. } = &parsed else {
        panic!("expected AddAudioPlugin");
    };
    assert_eq!(slot.parameters.get(&1), Some(&0.5));
    assert_eq!(slot.parameters.get(&42), Some(&-3.25));

    let camel_val = normalize_command_json(json!({
        "op": "addAudioPlugin",
        "stripId": "a1",
        "slot": {
            "id": "slot-comp",
            "pluginId": "org.example.comp",
            "name": "Comp",
            "format": "vst3",
            "parameters": { "1": 0.5, "42": -3.25 }
        }
    }));
    let parsed_camel: Command =
        serde_json::from_value(camel_val).expect("normalized camelCase AddAudioPlugin");

    for bad_key in ["abc", "-1", "4294967296"] {
        let bad = format!(
            r#"{{"op":"addAudioPlugin","strip_id":"a1","slot":{{"id":"s","pluginId":"p","name":"N","format":"clap","parameters":{{"{bad_key}":1.0}}}}}}"#
        );
        assert!(
            serde_json::from_str::<Command>(&bad).is_err(),
            "key `{bad_key}` must fail u32 deserialization"
        );
    }

    let mut session = Session::from_json(&base_project_json(), 1).expect("open");
    session.apply(parsed, None).expect("apply direct");
    session.apply(parsed_camel, None).expect("apply camelCase");

    let reopened = assert_reopenable(&session);
    let track = reopened
        .timeline
        .tracks
        .iter()
        .find(|t| t.id == "a1")
        .expect("a1 track");
    assert_eq!(track.routing.plugins.len(), 2);
    assert_eq!(track.routing.plugins[0].parameters.get(&1), Some(&0.5));
    assert_eq!(track.routing.plugins[0].parameters.get(&42), Some(&-3.25));
    assert_eq!(track.routing.plugins[1].parameters.get(&42), Some(&-3.25));

    session.undo(None).expect("undo second plugin");
    session.redo(None).expect("redo second plugin");
    let direct_slot = AudioPluginSlot {
        id: "s".into(),
        plugin_id: "p".into(),
        name: "N".into(),
        format: AudioPluginFormat::AudioUnit,
        path: String::new(),
        bypassed: false,
        reported_latency_samples: 0,
        parameters: BTreeMap::from([(7, 1.25)]),
    };
    let roundtrip_json = serde_json::to_string(&direct_slot).expect("serialize slot");
    let roundtrip_slot: AudioPluginSlot =
        serde_json::from_str(&roundtrip_json).expect("deserialize slot");
    assert_eq!(roundtrip_slot, direct_slot);
}

#[test]
fn move_item_rejects_unmuted_speed_curve_on_unmuted_track_with_zero_mutation() {
    let doc = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "p-move-inv",
        "name": "MoveInv",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [
                { "id": "t-muted", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": true, "solo": false, "volume": 0.0 },
                { "id": "t-live", "name": "V2", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0.0 }
            ],
            "items": [{
                "id": "v1",
                "type": "video",
                "trackId": "t-muted",
                "from": 0,
                "durationInFrames": 60,
                "mediaId": "m1",
                "sourceStart": 0,
                "sourceDuration": 180,
                "embeddedAudioMuted": false,
                "speedCurve": {
                    "keys": [
                        { "frame": 0, "speed": 0.5, "ease": "linear" },
                        { "frame": 60, "speed": 2.0, "ease": "linear" }
                    ]
                }
            }],
            "transitions": [],
            "keyframes": []
        }
    })
    .to_string();

    let mut session = Session::from_json(&doc, 10).expect("open valid project");
    session
        .apply(
            Command::MoveItem {
                composition_id: None,
                item_id: "v1".into(),
                new_from: 5,
                new_track_id: None,
            },
            Some(10),
        )
        .expect("valid move on muted track");
    session.mark_clean();
    let rev_before = session.revision();
    let undo_before = session.undo_depth(None);
    let redo_before = session.redo_depth(None);
    let json_before = session.to_json().expect("json before");

    let err = session
        .apply(
            Command::MoveItem {
                composition_id: None,
                item_id: "v1".into(),
                new_from: 20,
                new_track_id: Some("t-live".into()),
            },
            Some(rev_before),
        )
        .expect_err("move onto unmuted track must be rejected");
    assert!(matches!(err, SessionError::Invalid { .. }), "{err:?}");

    assert_eq!(session.revision(), rev_before);
    assert!(!session.is_dirty());
    assert_eq!(session.undo_depth(None), undo_before);
    assert_eq!(session.redo_depth(None), redo_before);
    let v1 = session.project().timeline.layer("v1").expect("v1");
    assert_eq!(v1.track_id, "t-muted");
    assert_eq!(v1.from, 5);
    assert_eq!(session.to_json().expect("json after"), json_before);
    assert_reopenable(&session);
}

#[test]
fn batch_validates_once_at_end_and_rolls_back_atomically_on_failure() {
    let doc = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "p-batch-inv",
        "name": "BatchInv",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [
                { "id": "t-muted-1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": true, "solo": false, "volume": 0.0 },
                { "id": "t-muted-2", "name": "V2", "kind": "video", "order": 1, "visible": true, "muted": true, "solo": false, "volume": 0.0 },
                { "id": "t-live", "name": "V3", "kind": "video", "order": 2, "visible": true, "muted": false, "solo": false, "volume": 0.0 }
            ],
            "items": [
                {
                    "id": "v-curve",
                    "type": "video",
                    "trackId": "t-muted-1",
                    "from": 0,
                    "durationInFrames": 60,
                    "mediaId": "m1",
                    "sourceStart": 0,
                    "sourceDuration": 180,
                    "embeddedAudioMuted": false,
                    "speedCurve": {
                        "keys": [
                            { "frame": 0, "speed": 0.5, "ease": "linear" },
                            { "frame": 60, "speed": 2.0, "ease": "linear" }
                        ]
                    }
                },
                {
                    "id": "v-plain",
                    "type": "video",
                    "trackId": "t-live",
                    "from": 0,
                    "durationInFrames": 60,
                    "mediaId": "m2",
                    "sourceStart": 0,
                    "sourceDuration": 180,
                    "embeddedAudioMuted": false
                }
            ],
            "transitions": [],
            "keyframes": []
        }
    })
    .to_string();

    let mut session = Session::from_json(&doc, 1).expect("open");

    session
        .apply(
            Command::Batch {
                composition_id: None,
                cross_scope: false,
                commands: vec![
                    Command::UpdateTrack {
                        composition_id: None,
                        id: "t-muted-1".into(),
                        order: None,
                        visible: None,
                        solo: None,
                        muted: Some(false),
                        volume: None,
                        locked: None,
                        sync_locked: None,
                    },
                    Command::MoveItem {
                        composition_id: None,
                        item_id: "v-curve".into(),
                        new_from: 10,
                        new_track_id: Some("t-muted-2".into()),
                    },
                ],
            },
            None,
        )
        .expect("batch with intermediate invalid state that ends valid must succeed");
    assert_eq!(
        session
            .project()
            .timeline
            .layer("v-curve")
            .expect("v-curve")
            .track_id,
        "t-muted-2"
    );
    assert_reopenable(&session);

    session.mark_clean();
    let rev_before = session.revision();
    let json_before = session.to_json().expect("json before");

    let err = session
        .apply(
            Command::Batch {
                composition_id: None,
                cross_scope: false,
                commands: vec![
                    Command::AddTrack {
                        composition_id: None,
                        id: "t-unmuted-new".into(),
                        order: 3.0,
                        visible: true,
                        solo: false,
                        muted: false,
                        volume: 0.0,
                        kind: None,
                        name: None,
                    },
                    Command::MoveItem {
                        composition_id: None,
                        item_id: "v-curve".into(),
                        new_from: 20,
                        new_track_id: Some("t-unmuted-new".into()),
                    },
                ],
            },
            Some(rev_before),
        )
        .expect_err("batch ending invalid must fail");
    assert!(matches!(err, SessionError::Invalid { .. }), "{err:?}");
    assert_eq!(session.revision(), rev_before);
    assert!(!session.is_dirty());
    assert!(
        !session
            .project()
            .timeline
            .tracks
            .iter()
            .any(|t| t.id == "t-unmuted-new")
    );
    assert_eq!(session.to_json().expect("json after"), json_before);

    let err2 = session
        .apply(
            Command::Batch {
                composition_id: None,
                cross_scope: false,
                commands: vec![
                    Command::SetSpeedCurve {
                        composition_id: None,
                        item_id: "v-plain".into(),
                        keys: Some(vec![
                            SpeedKey {
                                frame: 0,
                                speed: 0.5,
                                ease: Some(Ease::Linear),
                                ease_slice: None,
                            },
                            SpeedKey {
                                frame: 60,
                                speed: 2.0,
                                ease: Some(Ease::Linear),
                                ease_slice: None,
                            },
                        ]),
                        linked_item_ids: None,
                        locked_track_ids: Vec::new(),
                    },
                    Command::PatchItems {
                        composition_id: None,
                        patches_json: json!([{ "id": "v-plain", "embeddedAudioMuted": false }])
                            .to_string(),
                        repair_transitions: false,
                    },
                ],
            },
            Some(rev_before),
        )
        .expect_err("setSpeedCurve + unmute in batch must fail and rollback");
    assert!(matches!(err2, SessionError::Invalid { .. }), "{err2:?}");
    assert_eq!(session.to_json().expect("json after2"), json_before);

    session
        .apply(
            Command::Batch {
                composition_id: None,
                cross_scope: false,
                commands: vec![
                    Command::PatchItems {
                        composition_id: None,
                        patches_json: json!([{
                            "id": "v-plain",
                            "speedCurve": {
                                "keys": [
                                    { "frame": 0, "speed": 0.5, "ease": "linear" },
                                    { "frame": 60, "speed": 2.0, "ease": "linear" }
                                ]
                            }
                        }])
                        .to_string(),
                        repair_transitions: false,
                    },
                    Command::UpdateTrack {
                        composition_id: None,
                        id: "t-live".into(),
                        order: None,
                        visible: None,
                        solo: None,
                        muted: Some(true),
                        volume: None,
                        locked: None,
                        sync_locked: None,
                    },
                ],
            },
            None,
        )
        .expect("patch speedCurve then mute track in one batch must succeed");
    assert_reopenable(&session);
}

#[test]
fn nle_effects_composition_multicam_and_templates_enforce_reopenable_invariants() {
    let mut session = Session::from_json(&base_project_json(), 1).expect("open");

    session
        .apply(
            Command::AddAudioBus {
                id: "bus-1".into(),
                name: Some("Bus 1".into()),
                volume: Some(0.0),
                output_bus_id: None,
            },
            None,
        )
        .expect("add bus-1");

    let rev = session.revision();
    let bad_nle = session.apply(
        Command::InsertEdit(Box::new(EditArgs {
            composition_id: None,
            source: EditSource {
                kind: EditSourceKind::Video,
                media_id: "m2".into(),
                source_in: Some(0),
                source_out: Some(30),
                source_fps: Some(30.0),
                source_duration: Some(120.0),
                source_size: Some((1280.0, 720.0)),
                has_audio: false,
            },
            record_in: Some(0),
            record_out: None,
            fit: None,
            video_track_id: Some("bus-1".into()),
            audio_track_id: None,
            video_item_id: Some("ins-v1".into()),
            audio_item_id: None,
            linked_group_id: None,
            sync_locked_track_ids: Vec::new(),
            locked_track_ids: Vec::new(),
            split_ids: BTreeMap::new(),
            split_group_ids: None,
            new_tracks: vec![EditNewTrack {
                id: "bus-1".into(),
                order: 5.0,
                visible: true,
                solo: false,
                muted: false,
                volume: 0.0,
                kind: None,
                name: None,
            }],
        })),
        Some(rev),
    );
    assert!(matches!(bad_nle, Err(SessionError::Invalid { .. })));
    assert_eq!(session.revision(), rev);
    assert!(session.project().timeline.layer("ins-v1").is_none());

    let bad_fx_kind = session.apply(
        Command::AddEffect {
            composition_id: None,
            item_id: "root-clip".into(),
            effect_id: "fx-bad".into(),
            kind: "gpu-not-a-real-effect".into(),
            params: BTreeMap::new(),
        },
        None,
    );
    assert!(matches!(bad_fx_kind, Err(SessionError::Invalid { .. })));

    let bad_fx_param = session.apply(
        Command::AddEffect {
            composition_id: None,
            item_id: "root-clip".into(),
            effect_id: "fx-bad-param".into(),
            kind: "gpu-brightness".into(),
            params: BTreeMap::from([("amount".into(), EffectParamValue::Bool(true))]),
        },
        None,
    );
    assert!(matches!(bad_fx_param, Err(SessionError::Invalid { .. })));

    session
        .apply(
            Command::AddEffect {
                composition_id: None,
                item_id: "root-clip".into(),
                effect_id: "fx-ok".into(),
                kind: "gpu-brightness".into(),
                params: BTreeMap::from([("amount".into(), EffectParamValue::Number(0.2))]),
            },
            None,
        )
        .expect("valid effect");
    let bad_upd = session.apply(
        Command::UpdateEffectParam {
            composition_id: None,
            item_id: "root-clip".into(),
            effect_id: "fx-ok".into(),
            param: "amount".into(),
            value: EffectParamValue::Text("wrong".into()),
        },
        None,
    );
    assert!(matches!(bad_upd, Err(SessionError::Invalid { .. })));

    assert!(
        session
            .apply(
                Command::CreateComposition {
                    id: "bad-nan".into(),
                    fps: f64::NAN,
                    duration_in_frames: 60,
                    width: 1280.0,
                    height: 720.0,
                },
                None,
            )
            .is_err()
    );
    session
        .apply(
            Command::CreateComposition {
                id: "sub-cycle".into(),
                fps: 30.0,
                duration_in_frames: 60,
                width: 1280.0,
                height: 720.0,
            },
            None,
        )
        .expect("create sub-cycle");
    session
        .apply(
            Command::AddTrack {
                composition_id: Some("sub-cycle".into()),
                id: "sc-t1".into(),
                order: 0.0,
                visible: true,
                solo: false,
                muted: false,
                volume: 0.0,
                kind: None,
                name: None,
            },
            None,
        )
        .expect("add sc-t1");
    let rev_before_cycle = session.revision();
    let cycle_err = session.apply(
        Command::AddLayer {
            composition_id: Some("sub-cycle".into()),
            spec: NewLayerSpec {
                id: "self-ref".into(),
                track_id: "sc-t1".into(),
                from: 0,
                duration_in_frames: 30,
                source_size: None,
                is_guide: None,
                payload: NewLayerKind::Composition {
                    composition_id: "sub-cycle".into(),
                    width: 1280.0,
                    height: 720.0,
                },
            },
        },
        Some(rev_before_cycle),
    );
    assert!(matches!(cycle_err, Err(SessionError::Invalid { .. })));
    assert_eq!(session.revision(), rev_before_cycle);
    assert!(
        session.project().compositions["sub-cycle"]
            .timeline
            .layer("self-ref")
            .is_none()
    );

    session
        .apply(
            Command::CreateMulticamSequence {
                composition_id: None,
                sequence_id: "mc-seq".into(),
                item_id: "mc-item".into(),
                track_id: "t1".into(),
                name: "Multi".into(),
                from: 60,
                duration_in_frames: 60,
                angles: vec![
                    MulticamAngle {
                        angle_index: 0,
                        label: "Cam A".into(),
                        media_id: "m1".into(),
                        source_start_frames: 0,
                        source_fps: Some(30.0),
                        source_duration_frames: Some(120),
                        sync_offset_frames: 0,
                        audio_enabled: true,
                        confidence: None,
                    },
                    MulticamAngle {
                        angle_index: 1,
                        label: "Cam B".into(),
                        media_id: "m2".into(),
                        source_start_frames: 0,
                        source_fps: Some(30.0),
                        source_duration_frames: Some(120),
                        sync_offset_frames: 0,
                        audio_enabled: false,
                        confidence: None,
                    },
                ],
                audio_mode: MulticamAudioMode::FollowVideo,
                sync_method: MulticamSyncMethod::Manual,
                active_angle: 0,
                replace_item_ids: Vec::new(),
            },
            None,
        )
        .expect("create multicam");
    let rev_mc = session.revision();
    let bad_flatten = session.apply(
        Command::FlattenMulticam {
            composition_id: None,
            item_id: "mc-item".into(),
            video_track_id: Some("bus-1".into()),
            audio_track_id: None,
            id_prefix: Some("flat".into()),
        },
        Some(rev_mc),
    );
    assert!(matches!(bad_flatten, Err(SessionError::NotFound { .. })));
    assert_eq!(session.revision(), rev_mc);
    assert!(session.project().timeline.layer("mc-item").is_some());

    session
        .apply(
            Command::AddLayer {
                composition_id: Some("mc-seq".into()),
                spec: NewLayerSpec {
                    id: "mc-overlay".into(),
                    track_id: "mc-seq-angle-track-0".into(),
                    from: 0,
                    duration_in_frames: 20,
                    source_size: None,
                    is_guide: None,
                    payload: NewLayerKind::Null,
                },
            },
            None,
        )
        .expect("edit inside multicam composition");
    session.undo(None).expect("undo CreateMulticamSequence");
    assert!(!session.project().compositions.contains_key("mc-seq"));
    session.redo(None).expect("redo CreateMulticamSequence");
    assert!(
        session.project().compositions["mc-seq"]
            .timeline
            .layer("mc-overlay")
            .is_some()
    );
    session
        .apply(
            Command::SwitchMulticamAngle {
                composition_id: None,
                item_id: "mc-item".into(),
                timeline_frame: 90,
                angle_index: Some(1),
                roll_cut_index: None,
                audio_mode: None,
            },
            None,
        )
        .expect("switch multicam angle");
    session
        .apply(
            Command::FlattenMulticam {
                composition_id: None,
                item_id: "mc-item".into(),
                video_track_id: Some("t1".into()),
                audio_track_id: Some("a1".into()),
                id_prefix: Some("flat".into()),
            },
            None,
        )
        .expect("flatten multicam");

    session
        .apply(
            Command::AddLayer {
                composition_id: Some("sub-cycle".into()),
                spec: NewLayerSpec {
                    id: "tpl-txt".into(),
                    track_id: "sc-t1".into(),
                    from: 0,
                    duration_in_frames: 60,
                    source_size: None,
                    is_guide: None,
                    payload: NewLayerKind::Text {
                        text: "Template".into(),
                        font_size: 40.0,
                        font_family: "Inter".into(),
                    },
                },
            },
            None,
        )
        .expect("add text to sub-cycle");
    session
        .apply(
            Command::SetCompositionControls {
                composition_id: "sub-cycle".into(),
                controls: vec![PromotedControlSpec {
                    id: "headline".into(),
                    name: Some("Headline".into()),
                    target_item_id: "tpl-txt".into(),
                    property: "text.text".into(),
                    default_value: Some(ControlValue::Text("Default".into())),
                }],
            },
            None,
        )
        .expect("promote control");
    let pkg = json!({
        "format": "video-editor-template",
        "version": 1,
        "name": "Imported Template",
        "root": "imp-tpl",
        "compositions": [{
            "id": "imp-tpl",
            "name": "Imported Template",
            "fps": 30,
            "width": 1280,
            "height": 720,
            "durationInFrames": 60,
            "tracks": [{ "id": "it1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0.0 }],
            "items": [],
            "transitions": [],
            "keyframes": []
        }],
        "media": {}
    })
    .to_string();
    session
        .apply(Command::ImportTemplatePackage { package_json: pkg }, None)
        .expect("import template package");
    session
        .apply(
            Command::AddLayer {
                composition_id: Some("imp-tpl".into()),
                spec: NewLayerSpec {
                    id: "imp-edit".into(),
                    track_id: "it1".into(),
                    from: 0,
                    duration_in_frames: 30,
                    source_size: None,
                    is_guide: None,
                    payload: NewLayerKind::Null,
                },
            },
            None,
        )
        .expect("edit imported template comp");
    session.undo(None).expect("undo template import");
    assert!(!session.project().compositions.contains_key("imp-tpl"));
    session.redo(None).expect("redo template import");
    assert!(
        session.project().compositions["imp-tpl"]
            .timeline
            .layer("imp-edit")
            .is_some()
    );

    assert_reopenable(&session);
}

#[test]
fn redo_preserves_live_extension_overlays_for_existing_compositions() {
    let doc = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "p-overlay-redo",
        "name": "OverlayRedo",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0.0 }],
            "items": [],
            "transitions": [],
            "keyframes": [],
            "compositions": [{
                "id": "comp-b",
                "name": "Seq B",
                "editorKind": "sequence",
                "fps": 30,
                "width": 1280,
                "height": 720,
                "durationInFrames": 120,
                "tracks": [{ "id": "bt1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0.0 }],
                "items": [{
                    "id": "bv1",
                    "type": "video",
                    "trackId": "bt1",
                    "from": 0,
                    "durationInFrames": 120,
                    "mediaId": "m1",
                    "sourceStart": 0,
                    "sourceDuration": 120,
                    "sourceFps": 30
                }],
                "transitions": [],
                "keyframes": []
            }]
        },
        "media": { "m1": "/media/clip1.mp4" }
    })
    .to_string();

    let mut session = Session::from_json(&doc, 1).expect("open");
    session
        .apply(
            Command::DeleteSourceRanges {
                composition_id: Some("comp-b".into()),
                item_id: "bv1".into(),
                ranges: vec![SourceRange {
                    start: 3.0,
                    end: 4.0,
                }],
                cuts: Vec::new(),
                ripple_track_ids: Vec::new(),
                locked_track_ids: Vec::new(),
            },
            None,
        )
        .expect("trim tail via deleteSourceRanges");
    session
        .undo(Some("comp-b"))
        .expect("undo deleteSourceRanges");

    let pending_json = json!([{
        "attemptId": "att-paid-1",
        "jobId": "job-paid-1",
        "range": { "start": 0.0, "end": 1.0 },
        "createdAt": 100
    }])
    .to_string();
    session
        .set_item_extension_overlay(
            Some("comp-b"),
            "bv1",
            "shadowRemoval.pending",
            Some(&pending_json),
        )
        .expect("set pending overlay after undo");

    session
        .redo(Some("comp-b"))
        .expect("redo deleteSourceRanges");
    let after_add_redo = session.to_json().expect("json after add redo");
    assert!(
        after_add_redo.contains("att-paid-1"),
        "pending overlay added before redo must survive redo on still-existing composition"
    );

    session
        .undo(Some("comp-b"))
        .expect("second undo deleteSourceRanges");
    session
        .set_item_extension_overlay(Some("comp-b"), "bv1", "shadowRemoval.pending", None)
        .expect("clear pending overlay after second undo");
    session
        .redo(Some("comp-b"))
        .expect("second redo deleteSourceRanges");
    let after_clear_redo = session.to_json().expect("json after clear redo");
    assert!(
        !after_clear_redo.contains("att-paid-1"),
        "pending overlay cleared before redo must stay cleared and never resurrect"
    );

    let updated_comp_b = json!({
        "id": "comp-b",
        "name": "Seq B Updated",
        "editorKind": "sequence",
        "fps": 30,
        "width": 1280,
        "height": 720,
        "durationInFrames": 120,
        "tracks": [{ "id": "bt1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0.0 }],
        "items": [{
            "id": "bv1",
            "type": "video",
            "trackId": "bt1",
            "from": 10,
            "durationInFrames": 90,
            "mediaId": "m1",
            "sourceStart": 0,
            "sourceDuration": 120,
            "sourceFps": 30
        }],
        "transitions": [],
        "keyframes": []
    })
    .to_string();
    session
        .apply(
            Command::UpsertComposition {
                composition_json: updated_comp_b,
                composition_id: None,
            },
            None,
        )
        .expect("upsert existing comp-b");
    session.undo(None).expect("undo upsert existing comp-b");
    let pending_json_2 = json!([{
        "attemptId": "att-paid-2",
        "jobId": "job-paid-2",
        "range": { "start": 0.0, "end": 1.0 },
        "createdAt": 200
    }])
    .to_string();
    session
        .set_item_extension_overlay(
            Some("comp-b"),
            "bv1",
            "shadowRemoval.pending",
            Some(&pending_json_2),
        )
        .expect("set pending overlay before upsert redo");
    session.redo(None).expect("redo upsert existing comp-b");
    let after_upsert_redo = session.to_json().expect("json after upsert redo");
    assert!(
        after_upsert_redo.contains("att-paid-2"),
        "pending overlay must survive redo of upsertComposition on still-existing composition"
    );
    assert_reopenable(&session);
}

#[test]
fn upsert_existing_composition_undo_preserves_preexisting_comp_stack() {
    let mut session = Session::from_json(&base_project_json(), 1).expect("open");
    let initial_b = json!({
        "id": "seq-b",
        "name": "Seq B",
        "editorKind": "sequence",
        "fps": 30,
        "width": 1280,
        "height": 720,
        "durationInFrames": 120,
        "tracks": [{ "id": "bt1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0.0 }],
        "items": [{
            "id": "bc1",
            "type": "video",
            "trackId": "bt1",
            "from": 0,
            "durationInFrames": 30,
            "mediaId": "m1"
        }],
        "transitions": [],
        "keyframes": []
    })
    .to_string();
    session
        .apply(
            Command::UpsertComposition {
                composition_json: initial_b,
                composition_id: None,
            },
            None,
        )
        .expect("create seq-b");

    for next_from in [10, 20, 30] {
        session
            .apply(
                Command::MoveItem {
                    composition_id: Some("seq-b".into()),
                    item_id: "bc1".into(),
                    new_from: next_from,
                    new_track_id: None,
                },
                None,
            )
            .expect("pre-upsert move in seq-b");
    }
    assert_eq!(session.undo_depth(Some("seq-b")), 3);

    let replaced_b = json!({
        "id": "seq-b",
        "name": "Seq B Replaced",
        "editorKind": "sequence",
        "fps": 30,
        "width": 1280,
        "height": 720,
        "durationInFrames": 180,
        "tracks": [{ "id": "bt1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0.0 }],
        "items": [{
            "id": "bc1",
            "type": "video",
            "trackId": "bt1",
            "from": 30,
            "durationInFrames": 30,
            "mediaId": "m1"
        }],
        "transitions": [],
        "keyframes": []
    })
    .to_string();
    session
        .apply(
            Command::UpsertComposition {
                composition_json: replaced_b,
                composition_id: None,
            },
            None,
        )
        .expect("upsert existing seq-b from root");
    assert_eq!(session.undo_depth(Some("seq-b")), 3);

    session
        .apply(
            Command::MoveItem {
                composition_id: Some("seq-b".into()),
                item_id: "bc1".into(),
                new_from: 40,
                new_track_id: None,
            },
            None,
        )
        .expect("post-upsert edit 1");
    session
        .apply(
            Command::MoveItem {
                composition_id: Some("seq-b".into()),
                item_id: "bc1".into(),
                new_from: 50,
                new_track_id: None,
            },
            None,
        )
        .expect("post-upsert edit 2");
    session
        .undo(Some("seq-b"))
        .expect("undo post-upsert edit 2");
    assert_eq!(session.undo_depth(Some("seq-b")), 4);
    assert_eq!(session.redo_depth(Some("seq-b")), 1);

    session
        .undo(None)
        .expect("undo upsert existing seq-b from root");
    assert_eq!(session.undo_depth(Some("seq-b")), 3);
    assert_eq!(session.redo_depth(Some("seq-b")), 0);
    assert_eq!(
        session.project().compositions["seq-b"]
            .timeline
            .layer("bc1")
            .expect("bc1")
            .from,
        30
    );

    session
        .redo(None)
        .expect("redo upsert existing seq-b from root");
    assert_eq!(session.undo_depth(Some("seq-b")), 4);
    assert_eq!(session.redo_depth(Some("seq-b")), 1);
    assert_eq!(
        session.project().compositions["seq-b"]
            .timeline
            .layer("bc1")
            .expect("bc1")
            .from,
        40
    );

    session
        .undo(None)
        .expect("second undo upsert existing seq-b from root");
    assert_eq!(session.undo_depth(Some("seq-b")), 3);
    assert_eq!(session.redo_depth(Some("seq-b")), 0);

    session
        .undo(Some("seq-b"))
        .expect("pre-existing undo entry 3 still works");
    assert_eq!(
        session.project().compositions["seq-b"]
            .timeline
            .layer("bc1")
            .expect("bc1")
            .from,
        20
    );
    assert_eq!(session.undo_depth(Some("seq-b")), 2);
    assert_reopenable(&session);
}

#[test]
fn delete_composition_undo_redo_undo_preserves_subcomp_undo_and_redo_stacks() {
    let mut session = Session::from_json(&base_project_json(), 1).expect("open");
    let seq_b = json!({
        "id": "seq-del",
        "name": "Deletable",
        "editorKind": "sequence",
        "fps": 30,
        "width": 1280,
        "height": 720,
        "durationInFrames": 120,
        "tracks": [{ "id": "dt1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0.0 }],
        "items": [{
            "id": "dc1",
            "type": "video",
            "trackId": "dt1",
            "from": 0,
            "durationInFrames": 30,
            "mediaId": "m1"
        }],
        "transitions": [],
        "keyframes": []
    })
    .to_string();
    session
        .apply(
            Command::UpsertComposition {
                composition_json: seq_b,
                composition_id: None,
            },
            None,
        )
        .expect("create seq-del");
    session
        .apply(
            Command::MoveItem {
                composition_id: Some("seq-del".into()),
                item_id: "dc1".into(),
                new_from: 12,
                new_track_id: None,
            },
            None,
        )
        .expect("move 1");
    session
        .apply(
            Command::MoveItem {
                composition_id: Some("seq-del".into()),
                item_id: "dc1".into(),
                new_from: 24,
                new_track_id: None,
            },
            None,
        )
        .expect("move 2");
    session.undo(Some("seq-del")).expect("undo move 2");
    assert_eq!(session.undo_depth(Some("seq-del")), 1);
    assert_eq!(session.redo_depth(Some("seq-del")), 1);

    session
        .apply(
            Command::DeleteComposition {
                id: "seq-del".into(),
                composition_id: None,
            },
            None,
        )
        .expect("delete seq-del");
    assert_eq!(session.undo_depth(Some("seq-del")), 0);
    assert_eq!(session.redo_depth(Some("seq-del")), 0);

    session.undo(None).expect("undo delete seq-del");
    assert_eq!(session.undo_depth(Some("seq-del")), 1);
    assert_eq!(session.redo_depth(Some("seq-del")), 1);

    session.redo(None).expect("redo delete seq-del");
    assert_eq!(session.undo_depth(Some("seq-del")), 0);
    assert_eq!(session.redo_depth(Some("seq-del")), 0);

    session.undo(None).expect("second undo delete seq-del");
    assert_eq!(session.undo_depth(Some("seq-del")), 1);
    assert_eq!(session.redo_depth(Some("seq-del")), 1);

    session
        .redo(Some("seq-del"))
        .expect("redo move 2 still works after delete->undo->redo->undo");
    assert_eq!(
        session.project().compositions["seq-del"]
            .timeline
            .layer("dc1")
            .expect("dc1")
            .from,
        24
    );
    assert_reopenable(&session);
}
