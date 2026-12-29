#![allow(clippy::unwrap_used)]
use super::*;
use crate::commands::InverseOp;

#[test]
fn undo_and_redo_restore_popped_entry_on_error() {
    let doc = r#"{
        "schemaVersion": "2.1",
        "id": "p-undo-err",
        "name": "UndoErr",
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "order": 0, "visible": true }],
            "items": [{ "id": "i1", "type": "image", "trackId": "t0", "from": 0, "durationInFrames": 30, "mediaId": "m0" }]
        }
    }"#;
    let mut s = Session::from_json(doc, 1).unwrap();
    s.apply(
        Command::MoveItem {
            composition_id: None,
            item_id: "i1".into(),
            new_from: 10,
            new_track_id: None,
        },
        None,
    )
    .unwrap();
    assert_eq!(s.undo_depth(None), 1);

    // Corrupt the undo target so apply_inverse returns Err(NotFound): stack entry must be restored!
    Arc::make_mut(&mut s.undo_stacks.get_mut(&None).unwrap()[0]).undo = InverseOp::RestoreMove {
        composition_id: None,
        item_id: "missing-item".into(),
        old_from: 0,
        old_track_id: "t0".into(),
    };
    assert!(s.undo(None).is_err());
    assert_eq!(
        s.undo_depth(None),
        1,
        "failed undo must push popped pair back onto undo_stacks"
    );

    let mut bad_redo = Arc::unwrap_or_clone(s.undo_stacks.get_mut(&None).unwrap().pop().unwrap());
    bad_redo.cmd_replay = Command::MoveItem {
        composition_id: None,
        item_id: "missing-item".into(),
        new_from: 20,
        new_track_id: None,
    };
    s.redo_stacks
        .entry(None)
        .or_default()
        .push(Arc::new(bad_redo));
    assert_eq!(s.redo_depth(None), 1);
    assert!(s.redo(None).is_err());
    assert_eq!(
        s.redo_depth(None),
        1,
        "failed redo must push popped pair back onto redo_stacks"
    );
}

fn make_500_item_project_json() -> String {
    let mut tracks = Vec::with_capacity(10);
    for t in 0..10 {
        tracks.push(format!(
            r#"{{"id":"t{t}","name":"V{}","kind":"video","height":72,"visible":true,"muted":false,"solo":false,"volume":0,"order":{t},"items":[]}}"#,
            t + 1
        ));
    }
    let mut items = Vec::with_capacity(515);
    for i in 0..500 {
        let t = i % 10;
        let slot = i / 10;
        let from = slot * 30 + (t % 3) * 5;
        items.push(format!(
            r##"{{"id":"s{i}","trackId":"t{t}","from":{from},"durationInFrames":30,"type":"shape","shapeType":"rectangle","fillColor":"#336699","label":"Clip {i}","transform":{{"x":0,"y":0,"width":200,"height":120,"rotation":0,"opacity":0.9}}}}"##
        ));
    }
    // 10 masks on track t0, 5 adjustments on track t1
    for m in 0..10 {
        let from = m * 120;
        items.push(format!(
            r##"{{"id":"m{m}","trackId":"t0","from":{from},"durationInFrames":90,"type":"shape","shapeType":"rectangle","isMask":true,"maskType":"alpha","fillColor":"#ffffff","label":"Mask {m}","transform":{{"x":0,"y":0,"width":200,"height":120}}}}"##
        ));
    }
    for a in 0..5 {
        let from = a * 240;
        items.push(format!(
            r##"{{"id":"adj{a}","trackId":"t1","from":{from},"durationInFrames":120,"type":"adjustment","label":"Adj {a}"}}"##
        ));
    }
    // 10 transitions between consecutive clips on track t0 (s0->s10, s20->s30, ...)
    let mut transitions = Vec::with_capacity(10);
    for k in 0..10 {
        let left = k * 20;
        let right = left + 10;
        transitions.push(format!(
            r#"{{"id":"tr{k}","trackId":"t0","leftClipId":"s{left}","rightClipId":"s{right}","presentation":"fade","timing":"linear","durationInFrames":10}}"#
        ));
    }
    format!(
        r##"{{"schemaVersion":"2.1","revision":1,"id":"bench-500","name":"Bench 500","metadata":{{"width":1920,"height":1080,"fps":30,"backgroundColor":"#000000"}},"timeline":{{"tracks":[{}],"items":[{}],"transitions":[{}],"keyframes":[],"compositions":[],"markers":[]}}}}"##,
        tracks.join(","),
        items.join(","),
        transitions.join(",")
    )
}

#[test]
#[ignore = "P5.1 perf measurement"]
fn perf_p5_1_editor_core_500_items() {
    use crate::commands::TransformPatch;
    use std::time::Instant;

    let doc = make_500_item_project_json();
    let mut session = Session::from_json(&doc, 1).unwrap();

    // 1. Parametric Session::apply (SetTransform opacity) — 5 rounds x 100 edits
    let mut apply_us_rounds = Vec::new();
    for r in 0..5 {
        let t0 = Instant::now();
        for i in 0..100 {
            session
                .apply(
                    Command::SetTransform {
                        composition_id: None,
                        item_id: "s0".into(),
                        transform: TransformPatch {
                            opacity: Some(0.2 + ((r * 100 + i) % 80) as f64 * 0.01),
                            ..Default::default()
                        },
                    },
                    None,
                )
                .unwrap();
        }
        apply_us_rounds.push(t0.elapsed().as_secs_f64() * 1e6 / 100.0);
    }
    apply_us_rounds.sort_by(f64::total_cmp);

    // 2. visual_frame_hashes — 5 rounds x 10 calls
    let empty_media = HashMap::new();
    let mut vfh_ms_rounds = Vec::new();
    let mut vfh_checksum = 0u64;
    let mut vfh_len = 0usize;
    for _ in 0..5 {
        let t0 = Instant::now();
        for _ in 0..10 {
            let hashes = session
                .project()
                .visual_frame_hashes((1920, 1080), &empty_media);
            vfh_len = hashes.len();
            vfh_checksum = hashes.iter().fold(0u64, |acc, &x| acc.rotate_left(5) ^ x);
        }
        vfh_ms_rounds.push(t0.elapsed().as_secs_f64() * 1e3 / 10.0);
    }
    vfh_ms_rounds.sort_by(f64::total_cmp);

    // 3. draws_at across 500 frames — 5 rounds
    let mut draws_ms_rounds = Vec::new();
    let mut draws_total = 0usize;
    for _ in 0..5 {
        let t0 = Instant::now();
        let mut count = 0usize;
        for f in 0..500i64 {
            let draws = session.project().timeline.draws_at(f * 3);
            count += draws.len();
        }
        draws_total = count;
        draws_ms_rounds.push(t0.elapsed().as_secs_f64() * 1e3);
    }
    draws_ms_rounds.sort_by(f64::total_cmp);

    println!(
        "P5_1_CORE apply_us_median={:.2} apply_us_range=[{:.2},{:.2}] vfh_ms_median={:.3} vfh_ms_range=[{:.3},{:.3}] vfh_len={} vfh_checksum={:#018x} draws500_ms_median={:.3} draws500_ms_range=[{:.3},{:.3}] draws_total={}",
        apply_us_rounds[2],
        apply_us_rounds[0],
        apply_us_rounds[4],
        vfh_ms_rounds[2],
        vfh_ms_rounds[0],
        vfh_ms_rounds[4],
        vfh_len,
        vfh_checksum,
        draws_ms_rounds[2],
        draws_ms_rounds[0],
        draws_ms_rounds[4],
        draws_total,
    );
}

#[test]
fn visual_frame_hashes_sweep_line_matches_baseline_checksum_and_draws_at_parity() {
    use crate::commands::TransformPatch;
    let doc = make_500_item_project_json();
    let mut session = Session::from_json(&doc, 1).unwrap();
    // Apply the exact final opacity used in the pre-fix baseline capture (0.2 + (499 % 80) * 0.01).
    session
        .apply(
            Command::SetTransform {
                composition_id: None,
                item_id: "s0".into(),
                transform: TransformPatch {
                    opacity: Some(0.2 + (499 % 80) as f64 * 0.01),
                    ..Default::default()
                },
            },
            None,
        )
        .unwrap();
    let hashes = session
        .project()
        .visual_frame_hashes((1920, 1080), &HashMap::new());
    assert_eq!(hashes.len(), 1510);
    let checksum = hashes.iter().fold(0u64, |acc, &x| acc.rotate_left(5) ^ x);
    assert_eq!(
        checksum, 0x0d9ae7dfa378306d,
        "O(N log N) sweep-line visual_frame_hashes must stay 100% bit-identical to baseline"
    );

    let mut draws_total = 0usize;
    for f in 0..500i64 {
        draws_total += session.project().timeline.draws_at(f * 3).len();
    }
    assert_eq!(
        draws_total, 5182,
        "single-pass bucketed draws_at must match exact baseline draw count"
    );
}

#[test]
fn transactional_rollbacks_restore_project_history_and_sidecars_without_session_clone() {
    let doc = r##"{
        "schemaVersion": "2.1",
        "revision": 1,
        "id": "p-tx",
        "name": "Tx",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true, "items": [] }],
            "items": [{
                "id": "s0", "trackId": "t0", "from": 0, "durationInFrames": 60,
                "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff", "label": "Box",
                "transform": { "x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1 }
            }],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"##;
    let mut s = Session::from_json(doc, 1).unwrap();
    s.set_item_extension_overlay(None, "s0", "custom.tag", Some(r#"{"v":1}"#))
        .unwrap();
    s.mark_clean();
    let before_json = s.to_json().unwrap();

    // 1. Apply + rollback_apply on RemoveItems (which prunes ui_meta & extension_overlays).
    let (_, tx) = s
        .apply_transactional_with_lookups(
            Command::RemoveItems {
                composition_id: None,
                item_ids: vec!["s0".into()],
                repair_transitions: false,
            },
            Some(1),
            SceneLookups::default(),
        )
        .unwrap();
    assert_eq!(s.revision(), 2);
    assert!(s.project().timeline.layers().is_empty());
    s.rollback_apply(tx);
    assert_eq!(s.revision(), 1);
    assert!(!s.is_dirty());
    assert_eq!(s.undo_depth(None), 0);
    assert_eq!(s.to_json().unwrap(), before_json);

    // 2. Commit edit, then undo_transactional + rollback_undo_with_lookups.
    s.apply(
        Command::SetTransform {
            composition_id: None,
            item_id: "s0".into(),
            transform: crate::commands::TransformPatch {
                opacity: Some(0.5),
                ..Default::default()
            },
        },
        Some(1),
    )
    .unwrap();
    let after_edit_json = s.to_json().unwrap();
    let (_, utx) = s.undo_transactional(None).unwrap();
    assert_eq!(s.revision(), 3);
    assert_eq!(s.redo_depth(None), 1);
    s.rollback_undo_with_lookups(utx, SceneLookups::default())
        .unwrap();
    assert_eq!(s.revision(), 2);
    assert_eq!(s.undo_depth(None), 1);
    assert_eq!(s.redo_depth(None), 0);
    assert_eq!(s.to_json().unwrap(), after_edit_json);

    // 3. Commit undo, then redo_transactional + rollback_redo.
    s.undo(None).unwrap();
    let after_undo_json = s.to_json().unwrap();
    let (_, rtx) = s
        .redo_transactional_with_lookups(None, SceneLookups::default())
        .unwrap();
    assert_eq!(s.revision(), 4);
    assert_eq!(s.undo_depth(None), 1);
    assert_eq!(s.redo_depth(None), 0);
    s.rollback_redo(rtx);
    assert_eq!(s.revision(), 3);
    assert_eq!(s.undo_depth(None), 0);
    assert_eq!(s.redo_depth(None), 1);
    assert_eq!(s.to_json().unwrap(), after_undo_json);
}

#[test]
fn redo_rollback_clears_extension_overlays_restored_from_empty_map() {
    let doc = r##"{
        "schemaVersion": "2.1",
        "revision": 1,
        "id": "p-ov-rb",
        "name": "Overlay Redo Rollback",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true, "items": [] }],
            "items": [],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"##;
    let mut s = Session::from_json(doc, 1).unwrap();
    let comp_json = r##"{
        "id": "c1",
        "name": "Nested",
        "fps": 30,
        "width": 1280,
        "height": 720,
        "durationInFrames": 60,
        "tracks": [{ "id": "ct0", "name": "V1", "kind": "video", "order": 0, "visible": true, "items": [] }],
        "items": [{ "id": "ci0", "trackId": "ct0", "from": 0, "durationInFrames": 60, "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff" }],
        "transitions": [], "keyframes": []
    }"##;
    s.apply(
        Command::UpsertComposition {
            composition_id: None,
            composition_json: comp_json.into(),
        },
        Some(1),
    )
    .unwrap();
    s.set_item_extension_overlay(Some("c1"), "ci0", "ext.data", Some(r#"{"k":1}"#))
        .unwrap();
    assert!(!s.extension_overlays.is_empty());

    // Undo removes composition c1 and empties self.extension_overlays.
    s.undo(None).unwrap();
    assert!(s.extension_overlays.is_empty());

    // Redo restores c1 and its overlay; rolling back redo must empty extension_overlays again.
    let (_, rtx) = s
        .redo_transactional_with_lookups(None, SceneLookups::default())
        .unwrap();
    assert!(!s.extension_overlays.is_empty());
    s.rollback_redo(rtx);
    assert!(
        s.extension_overlays.is_empty(),
        "rollback_redo must restore empty extension_overlays when redo re-populated it"
    );
    assert!(!s.to_json().unwrap().contains("\"k\":1"));
}

#[test]
fn delta_patch_json_rejects_cross_scope_batch_redo_and_scene3d_batch() {
    use crate::commands::{ChangeKind, Scene3dSettingsPatch, TransformPatch};

    let doc = r##"{
        "schemaVersion": "2.1",
        "revision": 1,
        "id": "p-dp-guard",
        "name": "Delta Patch Guard",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true, "items": [] }],
            "items": [{ "id": "s0", "trackId": "t0", "from": 0, "durationInFrames": 60, "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff", "transform": { "x": 0, "y": 0, "width": 100, "height": 100, "opacity": 1 } }],
            "transitions": [], "keyframes": [],
            "compositions": [{
                "id": "c1", "name": "Sub", "fps": 30, "width": 1280, "height": 720, "durationInFrames": 60,
                "tracks": [{ "id": "ct0", "name": "V1", "kind": "video", "order": 0, "visible": true, "items": [] }],
                "items": [{ "id": "cs0", "trackId": "ct0", "from": 0, "durationInFrames": 60, "type": "shape", "shapeType": "rectangle", "fillColor": "#00ff00", "transform": { "x": 0, "y": 0, "width": 100, "height": 100, "opacity": 1 } }],
                "transitions": [], "keyframes": []
            }]
        }
    }"##;
    let mut s = Session::from_json(doc, 1).unwrap();

    // 1. Cross-scope Batch must return None on apply, undo, AND redo.
    let d_apply = s
        .apply(
            Command::Batch {
                composition_id: None,
                cross_scope: true,
                commands: vec![
                    Command::SetTransform {
                        composition_id: None,
                        item_id: "s0".into(),
                        transform: TransformPatch {
                            opacity: Some(0.5),
                            ..Default::default()
                        },
                    },
                    Command::SetTransform {
                        composition_id: Some("c1".into()),
                        item_id: "cs0".into(),
                        transform: TransformPatch {
                            opacity: Some(0.4),
                            ..Default::default()
                        },
                    },
                ],
            },
            Some(1),
        )
        .unwrap();
    assert!(s.delta_patch_json(&d_apply).is_none());
    let d_undo = s.undo(None).unwrap();
    assert!(s.delta_patch_json(&d_undo).is_none());
    let d_redo = s.redo(None).unwrap();
    assert!(
        s.delta_patch_json(&d_redo).is_none(),
        "cross-scope Batch redo must fall back to full snapshot"
    );

    // 2. Batch combining SetTransform + SetScene3dSettings must emit Metadata and omit patch.
    let d_s3d = s
        .apply(
            Command::Batch {
                composition_id: None,
                cross_scope: false,
                commands: vec![
                    Command::SetTransform {
                        composition_id: None,
                        item_id: "s0".into(),
                        transform: TransformPatch {
                            opacity: Some(0.75),
                            ..Default::default()
                        },
                    },
                    Command::SetScene3dSettings {
                        composition_id: None,
                        patch: Box::new(Scene3dSettingsPatch {
                            linear_shading: Some(true),
                            ..Default::default()
                        }),
                    },
                ],
            },
            None,
        )
        .unwrap();
    assert!(d_s3d.changes.contains(&ChangeKind::Metadata));
    assert!(s.delta_patch_json(&d_s3d).is_none());
    let d_s3d_undo = s.undo(None).unwrap();
    assert!(s.delta_patch_json(&d_s3d_undo).is_none());
    let d_s3d_redo = s.redo(None).unwrap();
    assert!(s.delta_patch_json(&d_s3d_redo).is_none());
}
