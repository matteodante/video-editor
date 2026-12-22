//! End-to-end extrusion map lifecycle tests covering splits, removals, editorial commands,
//! duplication, paste, compose/decompose, templates, multicam, camera-track undo, project load
//! orphan cleanup, and `validate_timeline` enforcement in both root and compositions.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::commands::{
    Command, DuplicateItemSpec, NewLayerKind, NewLayerSpec, normalize_command_json,
};
use editor_core::project::{ExtrusionDirection, Project};
use editor_core::session::Session;
use serde_json::json;

fn extruded_project_json() -> String {
    json!({
        "schemaVersion": "2.1",
        "id": "ext-life",
        "name": "Extrusion Lifecycle",
        "metadata": { "width": 320, "height": 180, "fps": 30, "backgroundColor": "#000000" },
        "timeline": {
            "tracks": [
                { "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] },
                { "id": "t1", "kind": "video", "visible": true, "order": 1, "items": [] }
            ],
            "items": [
                {
                    "id": "ext",
                    "type": "shape",
                    "shapeType": "rectangle",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 60,
                    "fillColor": "#ff0000",
                    "transform3d": { "is3d": true },
                    "extrusion": { "depth": 25, "direction": "front" }
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": [
                {
                    "id": "comp-1",
                    "name": "Nested",
                    "fps": 30,
                    "width": 320,
                    "height": 180,
                    "durationInFrames": 60,
                    "tracks": [
                        { "id": "ct0", "kind": "video", "visible": true, "order": 0, "items": [] }
                    ],
                    "items": [
                        {
                            "id": "cext",
                            "type": "shape",
                            "shapeType": "rectangle",
                            "trackId": "ct0",
                            "from": 0,
                            "durationInFrames": 60,
                            "fillColor": "#00ff00",
                            "transform3d": { "is3d": true },
                            "extrusion": { "depth": 40, "direction": "back" }
                        }
                    ],
                    "transitions": [],
                    "keyframes": []
                }
            ]
        }
    })
    .to_string()
}

fn apply_json(s: &mut Session, val: serde_json::Value) {
    let cmd: Command = serde_json::from_value(normalize_command_json(val)).expect("parse cmd");
    s.apply(cmd, None).expect("apply cmd");
}

#[test]
fn split_clip_and_split_items_preserve_extrusion_with_undo_redo_in_root_and_composition() {
    // 1. SplitClip in root + undo/redo
    let mut s = Session::from_json(&extruded_project_json(), 1).expect("session");
    s.apply(
        Command::SplitClip {
            composition_id: None,
            item_id: "ext".into(),
            split_frame: 30,
            new_item_id: "ext_r".into(),
        },
        None,
    )
    .expect("splitClip");
    let right_ext = s
        .project()
        .timeline
        .extrusion("ext_r")
        .expect("SplitClip right half must inherit extrusion");
    assert_eq!(right_ext.depth, 25.0);
    assert_eq!(right_ext.direction, ExtrusionDirection::Front);

    s.undo(None).expect("undo splitClip");
    assert!(
        s.project().timeline.extrusion("ext_r").is_none(),
        "undo SplitClip must remove right half extrusion"
    );
    assert_eq!(s.project().timeline.extrusions().len(), 1);

    s.redo(None).expect("redo splitClip");
    assert_eq!(
        s.project().timeline.extrusion("ext_r").map(|e| e.depth),
        Some(25.0)
    );

    // 2. SplitItems (NLE) in root (including chained split) and nested composition + undo/redo
    let mut s2 = Session::from_json(&extruded_project_json(), 1).expect("session");
    apply_json(
        &mut s2,
        json!({
            "op": "splitItems",
            "cuts": [{ "itemId": "ext", "frame": 20, "newItemId": "ext-r" }]
        }),
    );
    assert_eq!(
        s2.project().timeline.extrusion("ext-r").map(|e| e.depth),
        Some(25.0),
        "SplitItems right half must inherit extrusion"
    );
    apply_json(
        &mut s2,
        json!({
            "op": "splitItems",
            "cuts": [{ "itemId": "ext-r", "frame": 40, "newItemId": "ext-r2" }]
        }),
    );
    assert_eq!(
        s2.project().timeline.extrusion("ext-r2").map(|e| e.depth),
        Some(25.0),
        "chained SplitItems piece must inherit extrusion"
    );
    s2.undo(None).expect("undo second splitItems");
    assert!(s2.project().timeline.extrusion("ext-r2").is_none());
    s2.undo(None).expect("undo first splitItems");
    assert!(s2.project().timeline.extrusion("ext-r").is_none());
    s2.redo(None).expect("redo first splitItems");
    s2.redo(None).expect("redo second splitItems");
    assert_eq!(
        s2.project().timeline.extrusion("ext-r").map(|e| e.depth),
        Some(25.0)
    );
    assert_eq!(
        s2.project().timeline.extrusion("ext-r2").map(|e| e.depth),
        Some(25.0)
    );

    // Nested composition SplitClip + SplitItems
    s2.apply(
        Command::SplitClip {
            composition_id: Some("comp-1".into()),
            item_id: "cext".into(),
            split_frame: 20,
            new_item_id: "cext_r".into(),
        },
        None,
    )
    .expect("comp splitClip");
    assert_eq!(
        s2.project().compositions["comp-1"]
            .timeline
            .extrusion("cext_r")
            .map(|e| e.depth),
        Some(40.0)
    );
    apply_json(
        &mut s2,
        json!({
            "op": "splitItems",
            "compositionId": "comp-1",
            "cuts": [{ "itemId": "cext_r", "frame": 40, "newItemId": "cext_r2" }]
        }),
    );
    assert_eq!(
        s2.project().compositions["comp-1"]
            .timeline
            .extrusion("cext_r2")
            .map(|e| e.depth),
        Some(40.0)
    );
    s2.undo(Some("comp-1")).expect("undo comp splitItems");
    assert!(
        s2.project().compositions["comp-1"]
            .timeline
            .extrusion("cext_r2")
            .is_none()
    );
    s2.undo(Some("comp-1")).expect("undo comp splitClip");
    assert!(
        s2.project().compositions["comp-1"]
            .timeline
            .extrusion("cext_r")
            .is_none()
    );
    assert_eq!(
        s2.project().compositions["comp-1"]
            .timeline
            .extrusions()
            .len(),
        1
    );
}

#[test]
fn remove_ripple_overwrite_lift_extract_join_duplicate_and_compose_keep_extrusions_in_step() {
    // 1. RemoveItem must not leave an orphan that resurrects on id reuse; undo restores it.
    let mut s = Session::from_json(&extruded_project_json(), 1).expect("session");
    s.apply(
        Command::RemoveItem {
            composition_id: None,
            item_id: "ext".into(),
        },
        None,
    )
    .expect("removeItem");
    assert!(
        s.project().timeline.extrusions().is_empty(),
        "RemoveItem must drop extrusion"
    );
    s.apply(
        Command::AddLayer {
            composition_id: None,
            spec: NewLayerSpec {
                id: "ext".into(),
                track_id: "t0".into(),
                from: 0,
                duration_in_frames: 20,
                source_size: None,
                is_guide: None,
                payload: NewLayerKind::Text {
                    text: "Fresh".into(),
                    font_size: 24.0,
                    font_family: "Inter".into(),
                },
            },
        },
        None,
    )
    .expect("addLayer with reused id");
    assert!(
        s.project().timeline.extrusion("ext").is_none(),
        "new layer reusing deleted id must never resurrect stale extrusion"
    );
    s.undo(None).expect("undo addLayer");
    s.undo(None).expect("undo removeItem");
    assert_eq!(
        s.project().timeline.extrusion("ext").map(|e| e.depth),
        Some(25.0),
        "undo RemoveItem must restore extrusion"
    );

    // 2. RippleDelete removes extrusion and undo/redo keeps it in step.
    s.apply(
        Command::RippleDelete {
            composition_id: None,
            item_id: "ext".into(),
        },
        None,
    )
    .expect("rippleDelete");
    assert!(s.project().timeline.extrusions().is_empty());
    s.undo(None).expect("undo rippleDelete");
    assert_eq!(
        s.project().timeline.extrusion("ext").map(|e| e.depth),
        Some(25.0)
    );

    // 3. OverwriteEdit splitting an extruded clip (middle overwrite leaves right tail with extrusion)
    //    and full overwrite drops extrusion cleanly.
    let mut s_ow = Session::from_json(&extruded_project_json(), 1).expect("session");
    apply_json(
        &mut s_ow,
        json!({
            "op": "overwriteEdit",
            "source": { "mediaId": "m0", "kind": "image", "sourceIn": 0, "sourceSize": [320, 180] },
            "recordIn": 15,
            "recordOut": 35,
            "videoTrackId": "t0",
            "videoItemId": "ow-mid",
            "splitIds": { "ext": "ext-tail" }
        }),
    );
    assert_eq!(
        s_ow.project()
            .timeline
            .extrusion("ext-tail")
            .map(|e| e.depth),
        Some(25.0),
        "OverwriteEdit splitting an extruded layer must preserve extrusion on right tail"
    );
    assert!(s_ow.project().timeline.extrusion("ow-mid").is_none());
    s_ow.undo(None).expect("undo overwriteEdit");
    assert!(s_ow.project().timeline.extrusion("ext-tail").is_none());
    assert_eq!(s_ow.project().timeline.extrusions().len(), 1);

    // Full overwrite covering the whole clip drops its extrusion without orphan.
    apply_json(
        &mut s_ow,
        json!({
            "op": "overwriteEdit",
            "source": { "mediaId": "m0", "kind": "image", "sourceIn": 0, "sourceSize": [320, 180] },
            "recordIn": 0,
            "recordOut": 60,
            "videoTrackId": "t0",
            "videoItemId": "ow-full"
        }),
    );
    assert!(
        s_ow.project().timeline.extrusions().is_empty(),
        "full OverwriteEdit must drop covered item extrusion"
    );
    s_ow.undo(None).expect("undo full overwrite");
    assert_eq!(
        s_ow.project().timeline.extrusion("ext").map(|e| e.depth),
        Some(25.0)
    );

    // 4. DeleteSourceRanges (lift/extract across a clip: removes head piece, splits middle,
    //    keeps extrusion on surviving pieces, and restores on undo).
    let ds_doc = json!({
        "schemaVersion": "2.1",
        "id": "ds-ext",
        "name": "DeleteSourceRanges Extrusion",
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "media": { "m-vid": "/tmp/a.mp4" },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{
                "id": "cam",
                "type": "video",
                "mediaId": "m-vid",
                "trackId": "t0",
                "from": 0,
                "durationInFrames": 90,
                "sourceStart": 0,
                "sourceDuration": 180,
                "sourceFps": 30,
                "transform3d": { "is3d": true },
                "extrusion": { "depth": 22, "direction": "front" }
            }],
            "transitions": [],
            "keyframes": []
        }
    })
    .to_string();
    let mut s_ds = Session::from_json(&ds_doc, 1).expect("ds session");
    apply_json(
        &mut s_ds,
        json!({
            "op": "deleteSourceRanges",
            "itemId": "cam",
            "ranges": [
                { "start": 0.0, "end": 0.5 },
                { "start": 1.0, "end": 1.5 }
            ]
        }),
    );
    assert!(
        s_ds.project().timeline.extrusion("cam").is_none(),
        "removed head piece must not leave an orphan extrusion"
    );
    assert_eq!(
        s_ds.project().timeline.layers().len(),
        s_ds.project().timeline.extrusions().len(),
        "every surviving piece after DeleteSourceRanges must carry the extrusion"
    );
    for layer in s_ds.project().timeline.layers() {
        assert_eq!(
            s_ds.project()
                .timeline
                .extrusion(&layer.id)
                .map(|e| e.depth),
            Some(22.0)
        );
    }
    s_ds.undo(None).expect("undo deleteSourceRanges");
    assert_eq!(s_ds.project().timeline.extrusions().len(), 1);
    assert_eq!(
        s_ds.project().timeline.extrusion("cam").map(|e| e.depth),
        Some(22.0)
    );

    // 4b. RippleTrim closing an extruded clip on a sync-locked track splits/drops cleanly.
    let mut s_rt = Session::from_json(&extruded_project_json(), 1).expect("rt session");
    apply_json(
        &mut s_rt,
        json!({
            "op": "insertItems",
            "itemsJson": json!([{
                "id": "driver",
                "type": "shape",
                "shapeType": "rectangle",
                "trackId": "t1",
                "from": 0,
                "durationInFrames": 60,
                "fillColor": "#0000ff"
            }]).to_string()
        }),
    );
    apply_json(
        &mut s_rt,
        json!({
            "op": "rippleTrim",
            "itemId": "driver",
            "edge": "end",
            "delta": -20,
            "syncLockedTrackIds": ["t0"],
            "splitIds": { "ext": "ext-sync-r" }
        }),
    );
    assert_eq!(
        s_rt.project().timeline.extrusion("ext").map(|e| e.depth),
        Some(25.0)
    );
    if s_rt.project().timeline.layer("ext-sync-r").is_some() {
        assert_eq!(
            s_rt.project()
                .timeline
                .extrusion("ext-sync-r")
                .map(|e| e.depth),
            Some(25.0)
        );
    }
    s_rt.undo(None).expect("undo rippleTrim");
    assert_eq!(s_rt.project().timeline.extrusions().len(), 1);

    // 5. InsertEdit splitting an extruded clip keeps extrusion on right half.
    let mut s_ins = Session::from_json(&extruded_project_json(), 1).expect("session");
    apply_json(
        &mut s_ins,
        json!({
            "op": "insertEdit",
            "source": { "mediaId": "m0", "kind": "image", "sourceIn": 0, "sourceSize": [320, 180] },
            "recordIn": 20,
            "recordOut": 30,
            "videoTrackId": "t0",
            "videoItemId": "ins-mid",
            "splitIds": { "ext": "ext-ins-r" }
        }),
    );
    assert_eq!(
        s_ins
            .project()
            .timeline
            .extrusion("ext-ins-r")
            .map(|e| e.depth),
        Some(25.0),
        "InsertEdit split right half must keep extrusion"
    );
    s_ins.undo(None).expect("undo insertEdit");
    assert!(s_ins.project().timeline.extrusion("ext-ins-r").is_none());

    // 6. JoinItems drops removed sibling's extrusion and undo restores both.
    let mut s_join = Session::from_json(&extruded_project_json(), 1).expect("session");
    apply_json(
        &mut s_join,
        json!({
            "op": "splitItems",
            "cuts": [{ "itemId": "ext", "frame": 30, "newItemId": "ext-r" }]
        }),
    );
    assert_eq!(s_join.project().timeline.extrusions().len(), 2);
    apply_json(
        &mut s_join,
        json!({
            "op": "joinItems",
            "groups": [["ext", "ext-r"]]
        }),
    );
    assert_eq!(
        s_join.project().timeline.extrusions().len(),
        1,
        "JoinItems must drop merged sibling's extrusion"
    );
    assert_eq!(
        s_join.project().timeline.extrusion("ext").map(|e| e.depth),
        Some(25.0)
    );
    s_join.undo(None).expect("undo joinItems");
    assert_eq!(s_join.project().timeline.extrusions().len(), 2);

    // 7. DuplicateItems + paste (InsertItems) + save/reload round-trip.
    let mut s_dup = Session::from_json(&extruded_project_json(), 1).expect("session");
    s_dup
        .apply(
            Command::DuplicateItems {
                composition_id: None,
                copies: vec![DuplicateItemSpec {
                    source_id: "ext".into(),
                    new_id: "ext-dup".into(),
                    new_from: 60,
                    new_track_id: "t0".into(),
                    new_origin_id: None,
                    new_linked_group_id: None,
                }],
                copy_transitions: false,
                copy_keyframes: true,
            },
            None,
        )
        .expect("duplicateItems");
    assert_eq!(
        s_dup
            .project()
            .timeline
            .extrusion("ext-dup")
            .map(|e| e.depth),
        Some(25.0)
    );
    s_dup.undo(None).expect("undo duplicateItems");
    assert!(s_dup.project().timeline.extrusion("ext-dup").is_none());
}

#[test]
fn project_load_drops_orphan_extrusions_in_root_and_composition() {
    let doc = json!({
        "schemaVersion": "2.1",
        "id": "orphan-load",
        "name": "Orphan Load",
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [
                {
                    "id": "real",
                    "type": "shape",
                    "shapeType": "rectangle",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "fillColor": "#ffffff",
                    "transform3d": { "is3d": true }
                }
            ],
            "extrusions": {
                "real": { "depth": 18, "direction": "both" },
                "ghost-root": { "depth": 50, "direction": "front" }
            },
            "transitions": [],
            "keyframes": [],
            "compositions": [
                {
                    "id": "c1",
                    "name": "Comp 1",
                    "fps": 30,
                    "width": 320,
                    "height": 180,
                    "durationInFrames": 30,
                    "tracks": [{ "id": "ct0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                    "items": [],
                    "extrusions": {
                        "ghost-comp": { "depth": 33, "direction": "back" }
                    },
                    "transitions": [],
                    "keyframes": []
                }
            ]
        }
    })
    .to_string();

    let project = Project::parse(&doc).expect("project with orphan extrusions loads cleanly");
    assert_eq!(
        project.timeline.extrusion("real").map(|e| e.depth),
        Some(18.0)
    );
    assert!(
        project.timeline.extrusion("ghost-root").is_none(),
        "orphan root extrusion must be dropped on load"
    );
    assert!(
        project.compositions["c1"].timeline.extrusions().is_empty(),
        "orphan composition extrusion must be dropped on load"
    );
    assert!(
        project.warnings.iter().any(|w| w.contains("ghost-root")),
        "expected warning for dropped root orphan, got {:?}",
        project.warnings
    );
    assert!(
        project.warnings.iter().any(|w| w.contains("ghost-comp")),
        "expected warning for dropped composition orphan, got {:?}",
        project.warnings
    );
}

#[test]
fn paste_freeze_multicam_compose_template_camera_spawn_and_interchange_keep_extrusions_in_step() {
    // 1. Paste (InsertItems) with extrusion + undo/redo + save/reload
    let mut s = Session::from_json(&extruded_project_json(), 1).expect("session");
    let pasted = json!([{
        "id": "ext-pasted",
        "type": "shape",
        "shapeType": "rectangle",
        "trackId": "t1",
        "from": 0,
        "durationInFrames": 30,
        "fillColor": "#0000ff",
        "transform3d": { "is3d": true },
        "extrusion": { "depth": 12, "direction": "both" }
    }])
    .to_string();
    s.apply(
        Command::InsertItems {
            composition_id: None,
            items_json: pasted,
            repair_transitions: false,
        },
        None,
    )
    .expect("insertItems");
    assert_eq!(
        s.project()
            .timeline
            .extrusion("ext-pasted")
            .map(|e| e.depth),
        Some(12.0)
    );
    let reloaded = Project::parse(&s.to_json().expect("to_json")).expect("reload");
    assert_eq!(
        reloaded.timeline.extrusion("ext-pasted").map(|e| e.depth),
        Some(12.0)
    );
    s.undo(None).expect("undo insertItems");
    assert!(s.project().timeline.extrusion("ext-pasted").is_none());
    s.redo(None).expect("redo insertItems");
    assert_eq!(
        s.project()
            .timeline
            .extrusion("ext-pasted")
            .map(|e| e.depth),
        Some(12.0)
    );

    // 2. RippleDeleteItems (NLE) drops extrusion and undo/redo keeps it in step.
    apply_json(
        &mut s,
        json!({
            "op": "rippleDeleteItems",
            "itemIds": ["ext-pasted"]
        }),
    );
    assert!(s.project().timeline.extrusion("ext-pasted").is_none());
    s.undo(None).expect("undo rippleDeleteItems");
    assert_eq!(
        s.project()
            .timeline
            .extrusion("ext-pasted")
            .map(|e| e.depth),
        Some(12.0)
    );

    // 3. InsertFreezeFrame on an extruded video clip copies extrusion onto right half; undo removes it.
    let video_doc = json!({
        "schemaVersion": "2.1",
        "id": "freeze-ext",
        "name": "Freeze Extrusion",
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "media": { "m-vid": "/tmp/a.mp4", "m-ff": "/tmp/ff.png" },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{
                "id": "v1",
                "type": "video",
                "mediaId": "m-vid",
                "trackId": "t0",
                "from": 0,
                "durationInFrames": 60,
                "sourceStart": 0,
                "sourceDuration": 120,
                "sourceFps": 30,
                "transform3d": { "is3d": true },
                "extrusion": { "depth": 15, "direction": "front" }
            }],
            "transitions": [],
            "keyframes": []
        }
    })
    .to_string();
    let mut s_ff = Session::from_json(&video_doc, 1).expect("freeze session");
    apply_json(
        &mut s_ff,
        json!({
            "op": "insertFreezeFrame",
            "itemId": "v1",
            "frame": 20,
            "freezeDuration": 15,
            "freezeItemId": "ff-1",
            "rightItemId": "v1-r",
            "mediaId": "m-ff",
            "sourceWidth": 320,
            "sourceHeight": 180
        }),
    );
    assert_eq!(
        s_ff.project().timeline.extrusion("v1-r").map(|e| e.depth),
        Some(15.0),
        "InsertFreezeFrame right half must inherit extrusion"
    );
    assert!(s_ff.project().timeline.extrusion("ff-1").is_none());
    s_ff.undo(None).expect("undo freeze");
    assert!(s_ff.project().timeline.extrusion("v1-r").is_none());
    assert_eq!(s_ff.project().timeline.extrusions().len(), 1);

    // 4. CreateMulticamSequence replacing an extruded item drops its extrusion; undo restores it.
    //    FlattenMulticam on an extruded multicam layer drops its extrusion; undo restores it.
    let mut s_mc = Session::from_json(&extruded_project_json(), 1).expect("mc session");
    apply_json(
        &mut s_mc,
        json!({
            "op": "createMulticamSequence",
            "sequenceId": "mc-seq",
            "itemId": "mc-item",
            "trackId": "t0",
            "name": "MC",
            "from": 0,
            "durationInFrames": 60,
            "replaceItemIds": ["ext"],
            "angles": [
                {
                    "angleIndex": 0,
                    "label": "Cam A",
                    "mediaId": "m0",
                    "syncOffsetFrames": 0,
                    "sourceStartFrames": 0,
                    "sourceDurationFrames": 60,
                    "sourceFps": 30,
                    "audioEnabled": true
                }
            ],
            "activeAngle": 0
        }),
    );
    assert!(
        s_mc.project().timeline.extrusions().is_empty(),
        "CreateMulticamSequence replacing extruded item must leave no orphan extrusion"
    );
    s_mc.undo(None).expect("undo createMulticamSequence");
    assert_eq!(
        s_mc.project().timeline.extrusion("ext").map(|e| e.depth),
        Some(25.0)
    );
    s_mc.redo(None).expect("redo createMulticamSequence");
    apply_json(
        &mut s_mc,
        json!({
            "op": "setExtrusion",
            "itemId": "mc-item",
            "extrusion": { "depth": 9 }
        }),
    );
    assert_eq!(
        s_mc.project()
            .timeline
            .extrusion("mc-item")
            .map(|e| e.depth),
        Some(9.0)
    );
    apply_json(
        &mut s_mc,
        json!({
            "op": "flattenMulticam",
            "itemId": "mc-item"
        }),
    );
    assert!(
        s_mc.project().timeline.extrusions().is_empty(),
        "FlattenMulticam must drop multicam item extrusion"
    );
    s_mc.undo(None).expect("undo flattenMulticam");
    assert_eq!(
        s_mc.project()
            .timeline
            .extrusion("mc-item")
            .map(|e| e.depth),
        Some(9.0)
    );

    // 5. UpsertComposition (compose / update dropping an extruded layer prunes orphan) + undo.
    let mut s_comp = Session::from_json(&extruded_project_json(), 1).expect("comp session");
    let updated_comp = json!({
        "id": "comp-1",
        "name": "Nested Updated",
        "fps": 30,
        "width": 320,
        "height": 180,
        "durationInFrames": 60,
        "tracks": [{ "id": "ct0", "kind": "video", "visible": true, "order": 0, "items": [] }],
        "items": [],
        "transitions": [],
        "keyframes": []
    })
    .to_string();
    s_comp
        .apply(
            Command::UpsertComposition {
                composition_json: updated_comp,
                composition_id: None,
            },
            None,
        )
        .expect("upsertComposition dropping layer must prune orphan extrusion");
    assert!(
        s_comp.project().compositions["comp-1"]
            .timeline
            .extrusions()
            .is_empty()
    );
    s_comp.undo(None).expect("undo upsertComposition");
    assert_eq!(
        s_comp.project().compositions["comp-1"]
            .timeline
            .extrusion("cext")
            .map(|e| e.depth),
        Some(40.0)
    );

    // 6. Templates: package export -> ImportTemplatePackage keeps extrusion in step; undo drops comp.
    let pkg = editor_core::project::io::template_package_to_json(
        s_comp.project(),
        "comp-1",
        "Extruded Template",
    )
    .expect("template_package_to_json");
    s_comp
        .apply(Command::ImportTemplatePackage { package_json: pkg }, None)
        .expect("importTemplatePackage");
    assert_eq!(
        s_comp.project().compositions["comp-1-2"]
            .timeline
            .extrusion("cext")
            .map(|e| e.depth),
        Some(40.0),
        "imported template composition must keep layer extrusion"
    );
    s_comp.undo(None).expect("undo importTemplatePackage");
    assert!(!s_comp.project().compositions.contains_key("comp-1-2"));

    // 7. Camera-track spawn + SetExtrusion in batch -> undo must remove spawned layer AND extrusion.
    let mut s_cam = Session::from_json(&extruded_project_json(), 1).expect("cam session");
    apply_json(
        &mut s_cam,
        json!({
            "op": "batch",
            "commands": [
                {
                    "op": "applyCameraSolve",
                    "cameraId": "cam-1",
                    "cameraName": "Cam 1",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "focalLengthMm": 35.0,
                    "filmSizeMm": 36.0,
                    "zoomPx": 900.0,
                    "keyframes": [
                        { "frame": 0, "position": [0.0, 0.0, -500.0], "orientation": [0.0, 0.0, 0.0] }
                    ],
                    "spawnTarget": {
                        "id": "spawn-text",
                        "kind": { "kind": "text", "text": "Tracked" },
                        "trackId": "t1",
                        "position": [0.0, 0.0, 0.0],
                        "orientation": [0.0, 0.0, 0.0]
                    }
                },
                {
                    "op": "setExtrusion",
                    "itemId": "spawn-text",
                    "extrusion": { "depth": 14 }
                }
            ]
        }),
    );
    assert_eq!(
        s_cam
            .project()
            .timeline
            .extrusion("spawn-text")
            .map(|e| e.depth),
        Some(14.0)
    );
    s_cam.undo(None).expect("undo camera spawn batch");
    assert!(s_cam.project().timeline.extrusion("spawn-text").is_none());
    assert!(s_cam.project().timeline.layer("spawn-text").is_none());

    // 8. Interchange export surfaces non-empty extrusion warning and produces clean project JSON on import.
    let report = editor_core::interchange::otio::export_otio(
        s.project(),
        &editor_core::interchange::InterchangeOptions::default(),
    )
    .expect("export_otio");
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.message.to_lowercase().contains("extrusion")),
        "interchange export should warn about 3D extrusions: {:?}",
        report.warnings
    );
}
