#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::commands::{Command, DuplicateItemSpec, SessionError, normalize_command_json};
use editor_core::project::Project;
use editor_core::session::Session;
use serde_json::{Value, json};

fn rich_project_json() -> String {
    r##"{
        "schemaVersion": "2.1",
        "id": "proj-123",
        "name": "Aerial Cut",
        "description": "Color graded master",
        "createdAt": 1700000000000,
        "updatedAt": 1700000005000,
        "duration": 10.5,
        "thumbnailId": "thumb-1",
        "metadata": { "width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000" },
        "media": { "m-v": "/media/clip.mp4", "m-a": "/media/audio.wav" },
        "timeline": {
            "inPoint": 5,
            "outPoint": 50,
            "autoMark": "out",
            "separatedVectorProperties": { "v1": ["position"] },
            "tracks": [
                {
                    "id": "tv1",
                    "name": "Video 1",
                    "kind": "video",
                    "height": 84,
                    "color": "#3b82f6",
                    "isGroup": false,
                    "isCollapsed": false,
                    "order": 0,
                    "visible": true,
                    "items": []
                },
                {
                    "id": "ta1",
                    "name": "Audio 1",
                    "kind": "audio",
                    "height": 64,
                    "parentTrackId": "tv1",
                    "order": 1,
                    "visible": true,
                    "items": []
                }
            ],
            "items": [
                {
                    "id": "v1",
                    "type": "video",
                    "trackId": "tv1",
                    "from": 0,
                    "durationInFrames": 60,
                    "mediaId": "m-v",
                    "label": "Hero Drone Shot",
                    "sourceDuration": 120,
                    "transcriptCaptions": { "enabled": true, "style": "clean" }
                },
                {
                    "id": "a1",
                    "type": "audio",
                    "trackId": "ta1",
                    "from": 0,
                    "durationInFrames": 60,
                    "mediaId": "m-a",
                    "label": "Voiceover",
                    "sourceDuration": 240
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": [
                {
                    "id": "comp-1",
                    "name": "Title Overlay",
                    "editorKind": "composite-2d",
                    "fps": 30,
                    "width": 1280,
                    "height": 720,
                    "durationInFrames": 90,
                    "inPoint": 10,
                    "outPoint": 40,
                    "autoMark": "in",
                    "separatedVectorProperties": { "ci1": ["scale"] },
                    "tracks": [
                        { "id": "ct1", "name": "Comp Track", "kind": "video", "height": 72, "order": 0, "visible": true, "items": [] }
                    ],
                    "items": [
                        { "id": "ci1", "type": "image", "trackId": "ct1", "from": 0, "durationInFrames": 60, "mediaId": "m-v", "label": "Logo" }
                    ],
                    "transitions": [],
                    "keyframes": []
                }
            ]
        }
    }"##
    .to_owned()
}

#[test]
fn session_from_json_and_to_json_roundtrip_all_ui_metadata_without_warnings() {
    let input = rich_project_json();
    let session = Session::from_json(&input, 1).expect("open session");
    let out_str = session.to_json().expect("to_json");
    let out: Value = serde_json::from_str(&out_str).expect("parse out");

    assert_eq!(out["id"], "proj-123");
    assert_eq!(out["name"], "Aerial Cut");
    assert_eq!(out["description"], "Color graded master");
    assert_eq!(out["createdAt"], 1700000000000i64);
    assert_eq!(out["updatedAt"], 1700000005000i64);
    assert_eq!(out["duration"], 10.5);
    assert_eq!(out["thumbnailId"], "thumb-1");

    assert_eq!(out["timeline"]["inPoint"], 5);
    assert_eq!(out["timeline"]["outPoint"], 50);
    assert_eq!(out["timeline"]["autoMark"], "out");
    assert_eq!(
        out["timeline"]["separatedVectorProperties"]["v1"],
        json!(["position"])
    );

    assert_eq!(out["timeline"]["tracks"][0]["name"], "Video 1");
    assert_eq!(out["timeline"]["tracks"][0]["kind"], "video");
    assert_eq!(out["timeline"]["tracks"][0]["height"], 84);
    assert_eq!(out["timeline"]["tracks"][0]["color"], "#3b82f6");
    assert_eq!(out["timeline"]["tracks"][0]["isGroup"], false);
    assert_eq!(out["timeline"]["tracks"][0]["isCollapsed"], false);
    assert_eq!(out["timeline"]["tracks"][1]["kind"], "audio");
    assert_eq!(out["timeline"]["tracks"][1]["parentTrackId"], "tv1");

    assert_eq!(out["timeline"]["items"][0]["label"], "Hero Drone Shot");
    assert_eq!(
        out["timeline"]["items"][0]["transcriptCaptions"],
        json!({ "enabled": true, "style": "clean" })
    );
    assert_eq!(out["timeline"]["items"][1]["label"], "Voiceover");
    assert_eq!(out["timeline"]["items"][1]["sourceDuration"], 240);

    let comp = &out["timeline"]["compositions"][0];
    assert_eq!(comp["name"], "Title Overlay");
    assert_eq!(comp["editorKind"], "composite-2d");
    assert_eq!(comp["inPoint"], 10);
    assert_eq!(comp["outPoint"], 40);
    assert_eq!(comp["autoMark"], "in");
    assert_eq!(comp["separatedVectorProperties"]["ci1"], json!(["scale"]));
    assert_eq!(comp["tracks"][0]["name"], "Comp Track");
    assert_eq!(comp["items"][0]["label"], "Logo");

    let reparsed = Project::parse(&out_str).expect("reparse output");
    assert!(
        reparsed.warnings.is_empty(),
        "unexpected parse warnings: {:?}",
        reparsed.warnings
    );
}

#[test]
fn set_timeline_in_out_and_set_ui_meta_validate_and_undo_redo_cleanly() {
    let prior = rich_project_json();
    let mut session = Session::from_json(&prior, 1).expect("open");

    let err = session
        .apply(
            Command::SetTimelineInOut {
                composition_id: None,
                in_point: Some(30),
                out_point: Some(20),
                auto_mark: None,
            },
            Some(1),
        )
        .expect_err("in >= out must fail");
    assert!(matches!(err, SessionError::Invalid { .. }));

    let err = session
        .apply(
            Command::SetTimelineInOut {
                composition_id: None,
                in_point: Some(10),
                out_point: Some(20),
                auto_mark: Some("bogus".into()),
            },
            Some(1),
        )
        .expect_err("invalid autoMark must fail");
    assert!(matches!(err, SessionError::Invalid { .. }));

    session
        .apply(
            Command::SetTimelineInOut {
                composition_id: None,
                in_point: None,
                out_point: None,
                auto_mark: None,
            },
            Some(1),
        )
        .expect("clear root in/out");
    let after_clear: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    assert!(after_clear["timeline"].get("inPoint").is_none());
    assert!(after_clear["timeline"].get("outPoint").is_none());
    assert!(after_clear["timeline"].get("autoMark").is_none());

    let saved = session
        .saved_project_json(Some(&prior), None)
        .expect("save over prior");
    let saved_val: Value = serde_json::from_str(&saved).unwrap();
    assert!(saved_val["timeline"].get("inPoint").is_none());
    assert!(saved_val["timeline"].get("outPoint").is_none());
    assert!(saved_val["timeline"].get("autoMark").is_none());

    session.undo(None).expect("undo clear in/out");
    let after_undo: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    assert_eq!(after_undo["timeline"]["inPoint"], 5);
    assert_eq!(after_undo["timeline"]["outPoint"], 50);
    assert_eq!(after_undo["timeline"]["autoMark"], "out");

    session.redo(None).expect("redo clear in/out");
    let after_redo: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    assert!(after_redo["timeline"].get("inPoint").is_none());

    let missing_err = session
        .apply(
            Command::SetUiMeta {
                composition_id: None,
                tracks_json: Some(r#"[{"id":"no-such-track","name":"X"}]"#.into()),
                items_json: None,
                composition_json: None,
                separated_vector_properties_json: None,
            },
            None,
        )
        .expect_err("missing track must fail");
    assert!(matches!(missing_err, SessionError::NotFound { .. }));

    session
        .apply(
            Command::SetUiMeta {
                composition_id: Some("comp-1".into()),
                tracks_json: Some(r#"[{"id":"ct1","name":"Renamed Track","height":96}]"#.into()),
                items_json: Some(r#"{"ci1":{"label":"Updated Logo"}}"#.into()),
                composition_json: Some(r#"{"name":"Lower Third","editorKind":"sequence"}"#.into()),
                separated_vector_properties_json: Some(r#"{"ci1":["position","scale"]}"#.into()),
            },
            None,
        )
        .expect("apply setUiMeta on comp-1");
    let updated: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    let comp = &updated["timeline"]["compositions"][0];
    assert_eq!(comp["name"], "Lower Third");
    assert_eq!(comp["editorKind"], "sequence");
    assert_eq!(comp["tracks"][0]["name"], "Renamed Track");
    assert_eq!(comp["tracks"][0]["height"], 96);
    assert_eq!(comp["items"][0]["label"], "Updated Logo");
    assert_eq!(
        comp["separatedVectorProperties"]["ci1"],
        json!(["position", "scale"])
    );

    session.undo(Some("comp-1")).expect("undo setUiMeta");
    let reverted: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    let comp_rev = &reverted["timeline"]["compositions"][0];
    assert_eq!(comp_rev["name"], "Title Overlay");
    assert_eq!(comp_rev["editorKind"], "composite-2d");
    assert_eq!(comp_rev["tracks"][0]["name"], "Comp Track");
    assert_eq!(comp_rev["items"][0]["label"], "Logo");
    assert_eq!(
        comp_rev["separatedVectorProperties"]["ci1"],
        json!(["scale"])
    );
}

#[test]
fn split_duplicate_and_delete_clone_prune_and_undo_ui_metadata() {
    let mut session = Session::from_json(&rich_project_json(), 1).expect("open");

    session
        .apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "v1".into(),
                split_frame: 25,
                new_item_id: "v1-right".into(),
            },
            None,
        )
        .expect("split video");
    let after_split: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    let right_item = after_split["timeline"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "v1-right")
        .expect("right half");
    assert_eq!(right_item["label"], "Hero Drone Shot");
    assert_eq!(
        after_split["timeline"]["separatedVectorProperties"]["v1-right"],
        json!(["position"])
    );

    session
        .apply(
            Command::DuplicateItems {
                composition_id: None,
                copies: vec![DuplicateItemSpec {
                    source_id: "a1".into(),
                    new_id: "a1-copy".into(),
                    new_from: 70,
                    new_track_id: "ta1".into(),
                    new_linked_group_id: None,
                    new_origin_id: None,
                }],
                copy_transitions: false,
                copy_keyframes: true,
            },
            None,
        )
        .expect("duplicate audio");
    let after_dup: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    let dup_audio = after_dup["timeline"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "a1-copy")
        .expect("duplicated audio");
    assert_eq!(dup_audio["label"], "Voiceover");
    assert_eq!(dup_audio["sourceDuration"], 240);

    session
        .apply(
            Command::DeleteComposition {
                id: "comp-1".into(),
                composition_id: None,
            },
            None,
        )
        .expect("delete comp");
    assert!(!session.ui_meta().compositions.contains_key("comp-1"));

    session.undo(None).expect("undo delete comp");
    let restored: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    assert_eq!(
        restored["timeline"]["compositions"][0]["name"],
        "Title Overlay"
    );
    assert_eq!(
        restored["timeline"]["compositions"][0]["items"][0]["label"],
        "Logo"
    );

    session.undo(None).expect("undo dup");
    session.undo(None).expect("undo split");
    let original: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    assert!(
        original["timeline"]["separatedVectorProperties"]
            .get("v1-right")
            .is_none()
    );
}

#[test]
fn non_undoable_item_extension_overlay_never_bumps_revision_or_stacks_and_prevents_resurrection() {
    let mut doc: Value = serde_json::from_str(&rich_project_json()).unwrap();
    doc["timeline"]["items"][0]["shadowRemoval"] = json!({
        "pending": [{ "attemptId": "a-disk", "jobId": "j-disk", "range": { "start": 0.0, "end": 1.0 }, "createdAt": 1 }]
    });
    let prior_str = doc.to_string();
    let mut session = Session::from_json(&prior_str, 5).expect("open");
    assert!(!session.is_dirty());
    assert_eq!(session.revision(), 5);

    session
        .apply(
            Command::MoveItem {
                composition_id: None,
                item_id: "v1".into(),
                new_from: 10,
                new_track_id: None,
            },
            Some(5),
        )
        .expect("move v1");
    session
        .undo(None)
        .expect("undo move so redo stack is non-empty");
    session.mark_clean();
    assert_eq!(session.revision(), 7);
    assert_eq!(session.undo_depth(None), 0);
    assert_eq!(session.redo_depth(None), 1);

    assert!(matches!(
        session.set_item_extension_overlay(None, "missing", "ext.a", Some("1")),
        Err(SessionError::NotFound { .. })
    ));
    assert!(matches!(
        session.set_item_extension_overlay(None, "v1", "from", Some("99")),
        Err(SessionError::Invalid { .. })
    ));
    assert!(matches!(
        session.set_item_extension_overlay(None, "v1", "shadowRemoval.pieces", Some("[]")),
        Err(SessionError::Invalid { .. })
    ));
    assert!(matches!(
        session.set_item_extension_overlay(None, "v1", "ext.a", Some("{bad")),
        Err(SessionError::Parse { .. })
    ));
    assert!(!session.is_dirty());

    let pending_json = json!([
        { "attemptId": "a1", "jobId": "j1", "range": { "start": 0.0, "end": 1.0 }, "createdAt": 10 },
        { "attemptId": "a2", "jobId": "j2", "range": { "start": 1.0, "end": 2.0 }, "createdAt": 20 }
    ])
    .to_string();
    session
        .set_item_extension_overlay(None, "v1", "shadowRemoval.pending", Some(&pending_json))
        .expect("set pending overlay");
    assert!(session.is_dirty());
    assert_eq!(session.revision(), 7, "overlay must not bump revision");
    assert_eq!(session.undo_depth(None), 0, "overlay must not push undo");
    assert_eq!(session.redo_depth(None), 1, "overlay must not clear redo");

    let with_overlay: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    assert_eq!(
        with_overlay["timeline"]["items"][0]["shadowRemoval"]["pending"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    session
        .apply(
            Command::PatchItems {
                composition_id: None,
                patches_json: json!([{
                    "id": "v1",
                    "shadowRemoval": {
                        "pieces": [{
                            "id": "p1",
                            "jobId": "j1",
                            "startFrame": 0,
                            "frames": 30,
                            "path": "cleaned/p1.mp4"
                        }]
                    }
                }])
                .to_string(),
                repair_transitions: false,
            },
            Some(7),
        )
        .expect("settle j1 via patchItems");
    let after_settle: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    let remaining_pending = after_settle["timeline"]["items"][0]["shadowRemoval"]["pending"]
        .as_array()
        .expect("j2 should still be pending");
    assert_eq!(remaining_pending.len(), 1);
    assert_eq!(remaining_pending[0]["jobId"], "j2");

    session
        .set_item_extension_overlay(None, "v1", "shadowRemoval.pending", None)
        .expect("clear pending");
    let after_clear: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    assert!(
        after_clear["timeline"]["items"][0]["shadowRemoval"]
            .get("pending")
            .is_none()
    );

    let saved = session
        .saved_project_json(Some(&prior_str), None)
        .expect("save over prior with stale disk pending");
    let saved_val: Value = serde_json::from_str(&saved).unwrap();
    assert!(
        saved_val["timeline"]["items"][0]["shadowRemoval"]
            .get("pending")
            .is_none(),
        "cleared pending overlay must not resurrect from prior disk JSON"
    );

    session
        .set_item_extension_overlay(None, "v1", "customPlugin.badge", Some(r#"{"ok":true}"#))
        .expect("set custom overlay");
    session
        .apply(
            Command::RemoveItem {
                composition_id: None,
                item_id: "v1".into(),
            },
            None,
        )
        .expect("remove v1");
    session.undo(None).expect("undo remove v1");
    let after_remove_undo: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    assert!(
        after_remove_undo["timeline"]["items"][0]
            .get("customPlugin")
            .is_none(),
        "overlay should be pruned when its item is deleted"
    );
}

#[test]
fn set_tracks_ungroup_clears_parent_and_color_and_roundtrips_save() {
    let initial = r##"{
        "schemaVersion": "2.1",
        "id": "p-ungroup",
        "name": "Ungroup",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [
                {
                    "id": "grp-1",
                    "name": "Group 1",
                    "kind": "video",
                    "height": 44,
                    "isGroup": true,
                    "isCollapsed": false,
                    "order": 0,
                    "visible": true,
                    "items": []
                },
                {
                    "id": "t1",
                    "name": "Layer 1",
                    "kind": "video",
                    "height": 64,
                    "color": "#ff0000",
                    "parentTrackId": "grp-1",
                    "order": 1,
                    "visible": true,
                    "items": []
                }
            ],
            "items": [],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut session = Session::from_json(initial, 1).expect("open");
    session
        .apply(
            Command::SetTracks {
                composition_id: None,
                tracks_json: json!([
                    {
                        "id": "t1",
                        "name": "Layer 1",
                        "kind": "video",
                        "height": 64,
                        "visible": true,
                        "muted": false,
                        "solo": false,
                        "locked": false,
                        "order": 0,
                        "items": []
                    }
                ])
                .to_string(),
                prune_orphans: true,
            },
            Some(1),
        )
        .expect("ungroup via setTracks");

    let out: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    let tracks = out["timeline"]["tracks"].as_array().unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0]["id"], "t1");
    assert_eq!(tracks[0]["name"], "Layer 1");
    assert!(tracks[0].get("parentTrackId").is_none());
    assert!(tracks[0].get("color").is_none());
    assert!(tracks[0].get("isGroup").is_none());
    assert!(tracks[0].get("isCollapsed").is_none());

    let saved = session
        .saved_project_json(Some(initial), None)
        .expect("save over prior disk JSON with group and color");
    let saved_val: Value = serde_json::from_str(&saved).unwrap();
    let saved_tracks = saved_val["timeline"]["tracks"].as_array().unwrap();
    assert_eq!(saved_tracks.len(), 1);
    assert!(saved_tracks[0].get("parentTrackId").is_none());
    assert!(saved_tracks[0].get("color").is_none());

    session.undo(None).expect("undo ungroup");
    let undone: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    let undone_tracks = undone["timeline"]["tracks"].as_array().unwrap();
    assert_eq!(undone_tracks.len(), 2);
    let t1 = undone_tracks.iter().find(|t| t["id"] == "t1").unwrap();
    assert_eq!(t1["parentTrackId"], "grp-1");
    assert_eq!(t1["color"], "#ff0000");
}

#[test]
fn duplicate_items_preserves_transcript_captions_while_split_omits_them() {
    let mut session = Session::from_json(&rich_project_json(), 1).expect("open");
    session
        .apply(
            Command::DuplicateItems {
                composition_id: None,
                copies: vec![DuplicateItemSpec {
                    source_id: "v1".into(),
                    new_id: "v1-dup".into(),
                    new_from: 100,
                    new_track_id: "tv1".into(),
                    new_linked_group_id: None,
                    new_origin_id: None,
                }],
                copy_transitions: false,
                copy_keyframes: true,
            },
            Some(1),
        )
        .expect("duplicate v1");

    let out: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    let items = out["timeline"]["items"].as_array().unwrap();
    let dup = items.iter().find(|i| i["id"] == "v1-dup").unwrap();
    assert_eq!(dup["label"], "Hero Drone Shot");
    assert_eq!(dup["transcriptCaptions"]["style"], "clean");
    assert_eq!(dup["transcriptCaptions"]["enabled"], true);

    session
        .apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "v1".into(),
                split_frame: 30,
                new_item_id: "v1-right".into(),
            },
            Some(2),
        )
        .expect("split v1");
    let after_split: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    let right = after_split["timeline"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "v1-right")
        .unwrap();
    assert_eq!(right["label"], "Hero Drone Shot");
    assert!(right.get("transcriptCaptions").is_none());
}

#[test]
fn import_template_package_populates_ui_meta_in_one_undo_step() {
    let mut session = Session::from_json(&rich_project_json(), 1).expect("open");
    let pkg = json!({
        "format": "video-editor-template",
        "version": 1,
        "name": "Imported Lower Third",
        "root": "comp-1",
        "compositions": [{
            "id": "comp-1",
            "name": "comp-1",
            "fps": 30,
            "width": 1280,
            "height": 720,
            "durationInFrames": 90,
            "tracks": [{ "id": "t-tpl", "name": "Title Track", "kind": "video", "order": 0, "visible": true, "items": [] }],
            "items": [{ "id": "txt-1", "type": "text", "trackId": "t-tpl", "from": 0, "durationInFrames": 90, "text": "Hello", "label": "Title Layer" }],
            "transitions": [],
            "keyframes": []
        }],
        "media": {}
    })
    .to_string();

    session
        .apply(
            Command::ImportTemplatePackage { package_json: pkg },
            Some(1),
        )
        .expect("import template");
    assert_eq!(session.undo_depth(None), 1);

    let out: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    let imported = out["timeline"]["compositions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "comp-1-2")
        .expect("renamed imported comp");
    assert_eq!(imported["name"], "Imported Lower Third");
    assert_eq!(imported["editorKind"], "composite-2d");
    assert_eq!(imported["tracks"][0]["name"], "Title Track");
    assert_eq!(imported["items"][0]["label"], "Title Layer");

    session.undo(None).expect("single undo removes template");
    assert_eq!(session.undo_depth(None), 0);
    let undone: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    assert!(
        undone["timeline"]["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["id"] != "comp-1-2")
    );
}

#[test]
fn import_template_package_multi_comp_preserves_order_and_meta() {
    let mut session = Session::from_json(&rich_project_json(), 1).expect("open");
    let pkg = json!({
        "format": "video-editor-template",
        "version": 1,
        "name": "Hero Title Card",
        "root": "title-card",
        "compositions": [
            {
                "id": "title-card",
                "name": "title-card",
                "fps": 30,
                "width": 1280,
                "height": 720,
                "durationInFrames": 90,
                "tracks": [{ "id": "t-root", "name": "Card Track", "kind": "video", "order": 0, "visible": true, "items": [] }],
                "items": [{ "id": "ci-badge", "type": "composition", "compositionId": "badge", "compositionWidth": 400, "compositionHeight": 200, "trackId": "t-root", "from": 0, "durationInFrames": 90, "label": "Badge Instance" }],
                "transitions": [],
                "keyframes": []
            },
            {
                "id": "badge",
                "name": "Badge Subcomp",
                "fps": 30,
                "width": 400,
                "height": 200,
                "durationInFrames": 90,
                "tracks": [{ "id": "t-badge", "name": "Badge Track", "kind": "video", "order": 0, "visible": true, "items": [] }],
                "items": [{ "id": "txt-badge", "type": "text", "trackId": "t-badge", "from": 0, "durationInFrames": 90, "text": "NEW", "label": "Badge Label" }],
                "transitions": [],
                "keyframes": []
            }
        ],
        "media": {}
    })
    .to_string();

    session
        .apply(
            Command::ImportTemplatePackage { package_json: pkg },
            Some(1),
        )
        .expect("import multi-comp template");
    assert_eq!(session.undo_depth(None), 1);

    let out: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    let comps = out["timeline"]["compositions"].as_array().unwrap();
    let root = comps
        .iter()
        .find(|c| c["id"] == "title-card")
        .expect("root comp");
    let badge = comps
        .iter()
        .find(|c| c["id"] == "badge")
        .expect("badge comp");

    assert_eq!(root["name"], "Hero Title Card");
    assert_eq!(root["editorKind"], "composite-2d");
    assert_eq!(root["tracks"][0]["name"], "Card Track");
    assert_eq!(root["items"][0]["label"], "Badge Instance");

    assert_eq!(badge["name"], "Badge Subcomp");
    assert_eq!(badge["editorKind"], "composite-2d");
    assert_eq!(badge["tracks"][0]["name"], "Badge Track");
    assert_eq!(badge["items"][0]["label"], "Badge Label");

    session.undo(None).expect("single undo removes both comps");
    assert_eq!(session.undo_depth(None), 0);
    let undone: Value = serde_json::from_str(&session.to_json().unwrap()).unwrap();
    assert!(
        undone["timeline"]["compositions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["id"] != "title-card" && c["id"] != "badge")
    );
}

fn add_track(fields: Value) -> Command {
    let mut command = json!({
        "op": "addTrack", "id": "added", "order": 2,
        "visible": true, "solo": false, "muted": false, "volume": 0
    });
    command
        .as_object_mut()
        .expect("command object")
        .extend(fields.as_object().expect("fields object").clone());
    serde_json::from_value(normalize_command_json(command)).expect("addTrack")
}

/// The `kind` and `name` of the track `added` in the saved project, on the root timeline or in `comp-1`.
fn saved_track(session: &Session, composition_id: Option<&str>) -> Option<(Value, Value)> {
    let saved: Value = serde_json::from_str(&session.to_json().expect("save")).expect("parse save");
    let timeline = &saved["timeline"];
    let scope = match composition_id {
        None => timeline,
        Some(_) => &timeline["compositions"][0],
    };
    let track = scope["tracks"]
        .as_array()
        .expect("tracks")
        .iter()
        .find(|t| t["id"] == "added")?;
    Some((track["kind"].clone(), track["name"].clone()))
}

#[test]
fn add_track_keeps_its_kind_and_name_through_undo_redo_and_reload() {
    let audio = Some((json!("audio"), json!("Music")));
    for scope in [None, Some("comp-1")] {
        let mut session = Session::from_json(&rich_project_json(), 1).expect("open");
        let typed = json!({ "kind": "audio", "name": "Music", "compositionId": scope });
        session.apply(add_track(typed), None).expect("add");
        assert_eq!(saved_track(&session, scope), audio, "{scope:?}");

        session.undo(scope).expect("undo");
        assert_eq!(saved_track(&session, scope), None, "{scope:?}");
        session.redo(scope).expect("redo");
        assert_eq!(saved_track(&session, scope), audio, "{scope:?}");

        let reopened = Session::from_json(&session.to_json().expect("save"), 1).expect("reopen");
        assert_eq!(saved_track(&reopened, scope), audio, "{scope:?}");
    }
}

#[test]
fn an_undone_add_track_leaves_nothing_for_the_next_track_with_its_id() {
    let mut session = Session::from_json(&rich_project_json(), 1).expect("open");
    let typed = json!({ "kind": "audio", "name": "Music" });
    session.apply(add_track(typed), None).expect("add");
    assert_eq!(
        saved_track(&session, None),
        Some((json!("audio"), json!("Music")))
    );
    session.undo(None).expect("undo");
    session
        .apply(add_track(json!({})), None)
        .expect("add again");
    assert_eq!(
        saved_track(&session, None),
        Some((json!("video"), Value::Null))
    );
}

#[test]
fn add_track_sets_the_kind_in_a_project_without_any_display_metadata() {
    let bare = json!({
        "schemaVersion": "2.1",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": { "tracks": [], "items": [], "transitions": [], "keyframes": [] }
    });
    let mut session = Session::from_json(&bare.to_string(), 1).expect("open");
    assert!(session.ui_meta().is_empty());
    session
        .apply(add_track(json!({ "kind": "audio" })), None)
        .expect("add");
    assert_eq!(
        saved_track(&session, None),
        Some((json!("audio"), Value::Null))
    );
}

#[test]
fn add_track_refuses_a_kind_the_editor_does_not_know() {
    let command = json!({
        "op": "addTrack", "id": "added", "order": 2, "kind": "subtitle",
        "visible": true, "solo": false, "muted": false, "volume": 0
    });
    let error = serde_json::from_value::<Command>(command).expect_err("refused");
    assert!(error.to_string().contains("subtitle"), "{error}");
}

#[test]
fn insert_and_overwrite_edit_preserve_new_track_kind_and_name() {
    let edit = |op: &str, scope: Option<&str>, track: Value| -> Command {
        let command = json!({
            "op": op,
            "compositionId": scope,
            "source": {
                "mediaId": "m-audio", "kind": "audio",
                "sourceIn": 0, "sourceOut": 30, "sourceFps": 30, "sourceDuration": 120
            },
            "recordIn": 0,
            "audioTrackId": "added",
            "audioItemId": "clip-added",
            "newTracks": [track]
        });
        serde_json::from_value(normalize_command_json(command)).expect("edit command")
    };

    for (op, scope) in [
        ("insertEdit", None),
        ("overwriteEdit", None),
        ("insertEdit", Some("comp-1")),
    ] {
        // Explicit kind + name survive undo, redo, save and reload.
        let mut session = Session::from_json(&rich_project_json(), 1).expect("open");
        let track = json!({
            "id": "added", "order": 3, "kind": "audio", "name": "Music"
        });
        session.apply(edit(op, scope, track), None).expect("apply");
        let expected = Some((json!("audio"), json!("Music")));
        assert_eq!(saved_track(&session, scope), expected, "{op} {scope:?}");
        session.undo(scope).expect("undo");
        assert_eq!(saved_track(&session, scope), None, "{op} {scope:?}");
        session.redo(scope).expect("redo");
        assert_eq!(saved_track(&session, scope), expected, "{op} {scope:?}");
        let reopened = Session::from_json(&session.to_json().expect("save"), 1).expect("reopen");
        assert_eq!(saved_track(&reopened, scope), expected, "{op} {scope:?}");

        // Omitting `kind` on an audio target infers `"audio"` without adding a name.
        let mut inferred = Session::from_json(&rich_project_json(), 1).expect("open inferred");
        let bare_track = json!({ "id": "added", "order": 3 });
        inferred
            .apply(edit(op, scope, bare_track), None)
            .expect("apply inferred");
        assert_eq!(
            saved_track(&inferred, scope),
            Some((json!("audio"), Value::Null)),
            "{op} inferred {scope:?}"
        );
    }

    // Unknown track kind in newTracks is refused.
    let bad = json!({
        "op": "insertEdit",
        "source": { "mediaId": "m-audio", "kind": "audio", "sourceIn": 0, "sourceOut": 30 },
        "recordIn": 0,
        "audioTrackId": "added",
        "audioItemId": "clip-added",
        "newTracks": [{ "id": "added", "order": 3, "kind": "subtitle" }]
    });
    let err = serde_json::from_value::<Command>(normalize_command_json(bad)).expect_err("refused");
    assert!(err.to_string().contains("subtitle"), "{err}");
}

#[test]
fn patch_items_updates_auto_text_label_and_preserves_custom_name_across_undo_redo() {
    let doc = r##"{
        "schemaVersion": "2.1",
        "id": "p-text-label",
        "name": "Text Labels",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [
                {
                    "id": "auto-title", "trackId": "t0", "type": "text",
                    "from": 0, "durationInFrames": 30,
                    "text": "Old Title\nSecond line", "label": "Old Title"
                },
                {
                    "id": "custom-title", "trackId": "t0", "type": "text",
                    "from": 30, "durationInFrames": 30,
                    "text": "Initial words", "label": "Opening Card"
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let mut session = Session::from_json(doc, 1).expect("open");
    let label_of = |s: &Session, id: &str| -> Option<String> {
        let v: Value = serde_json::from_str(&s.to_json().expect("json")).expect("parse");
        v["timeline"]["items"]
            .as_array()?
            .iter()
            .find(|i| i["id"] == id)?
            .get("label")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };

    // Changing text on auto-labeled item updates label to trimmed first line; custom label stays.
    session
        .apply(
            Command::PatchItems {
                composition_id: None,
                patches_json: json!([
                    { "id": "auto-title", "text": "  New Headline  \nSubtitle" },
                    { "id": "custom-title", "text": "Updated body text" }
                ])
                .to_string(),
                repair_transitions: false,
            },
            None,
        )
        .expect("patch text");
    assert_eq!(
        label_of(&session, "auto-title").as_deref(),
        Some("New Headline")
    );
    assert_eq!(
        label_of(&session, "custom-title").as_deref(),
        Some("Opening Card")
    );

    // Empty text falls back to "Text" (matching buildTextItemLabelFromText).
    session
        .apply(
            Command::PatchItems {
                composition_id: None,
                patches_json: json!([{ "id": "auto-title", "text": "   \nLine 2" }]).to_string(),
                repair_transitions: false,
            },
            None,
        )
        .expect("patch blank first line");
    assert_eq!(label_of(&session, "auto-title").as_deref(), Some("Text"));

    // Undo restores "New Headline", second undo restores "Old Title".
    session.undo(None).expect("undo blank");
    assert_eq!(
        label_of(&session, "auto-title").as_deref(),
        Some("New Headline")
    );
    session.undo(None).expect("undo headline");
    assert_eq!(
        label_of(&session, "auto-title").as_deref(),
        Some("Old Title")
    );
    assert_eq!(
        label_of(&session, "custom-title").as_deref(),
        Some("Opening Card")
    );

    // Redo re-applies auto-label update and survives save -> Session::from_json reload.
    session.redo(None).expect("redo headline");
    let saved = session.to_json().expect("serialize");
    let reloaded = Session::from_json(&saved, 1).expect("reload");
    assert_eq!(
        label_of(&reloaded, "auto-title").as_deref(),
        Some("New Headline")
    );
    assert_eq!(
        label_of(&reloaded, "custom-title").as_deref(),
        Some("Opening Card")
    );
}
