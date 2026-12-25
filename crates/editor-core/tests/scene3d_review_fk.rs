#![allow(clippy::unwrap_used, clippy::expect_used, reason = "integration test")]

//! Verification tests for review findings F, G, H, I, J, and K covering color keyframe
//! validation, shutter phase centering, `setMaterial3d` layer guards, sky image validation and
//! render-plan cache invalidation, desktop edit/save persistence (root & nested composition),
//! and `shadowResolution` reset to automatic.

use std::collections::HashMap;

use editor_core::commands::{
    Command, CommandPropertyValue, DuplicateItemSpec, ExtrusionSettingsSpec, Light3dPatch,
    Material3dPatch, MotionBlur3dPatch, Scene3dSettingsPatch, SessionError, Sky3dPatch,
    Transform3dPatch,
};
use editor_core::project::io::apply_compat_json_patch;
use editor_core::project::{Project, SCHEMA_VERSION, Sky3dKind};
use editor_core::render_plan::{MediaFingerprint, compile_render_graph};
use editor_core::session::Session;
use editor_types::property::PropertyValue;
use serde_json::json;

fn base_doc() -> serde_json::Value {
    json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "review-fk",
        "name": "Review FK",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "media": {
            "sky_img": "/tmp/sky-v1.png",
            "model_glb": "/tmp/cube.glb"
        },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }],
            "items": [
                {
                    "id": "flat2d",
                    "type": "shape",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 60,
                    "shapeType": "rectangle",
                    "fillColor": "#cccccc",
                    "transform": { "x": 0, "y": 0, "width": 200, "height": 100, "opacity": 1 }
                },
                {
                    "id": "card3d",
                    "type": "shape",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 60,
                    "shapeType": "rectangle",
                    "fillColor": "#4080ff",
                    "transform": { "x": 0, "y": 0, "width": 200, "height": 100, "opacity": 1 },
                    "transform3d": { "is3d": true, "position": [0, 0, 0] }
                },
                {
                    "id": "null3d",
                    "type": "null",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 60,
                    "transform3d": { "is3d": true, "position": [0, 0, 0] }
                },
                {
                    "id": "mesh3d",
                    "type": "gltf",
                    "mediaId": "model_glb",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 60,
                    "transform3d": { "is3d": true, "position": [0, 0, 0] }
                }
            ],
            "lights": [{
                "id": "key",
                "name": "Key",
                "trackId": "t0",
                "from": 0,
                "durationInFrames": 60,
                "kind": "directional",
                "direction": [0, 0.5, 0.8],
                "castsShadows": true
            }],
            "transitions": [],
            "keyframes": [],
            "compositions": [{
                "id": "nested",
                "name": "Nested",
                "width": 320,
                "height": 180,
                "fps": 30,
                "durationInFrames": 60,
                "tracks": [{ "id": "nt0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }],
                "items": [{
                    "id": "n_card3d",
                    "type": "shape",
                    "trackId": "nt0",
                    "from": 0,
                    "durationInFrames": 60,
                    "shapeType": "rectangle",
                    "fillColor": "#ff8040",
                    "transform": { "x": 0, "y": 0, "width": 160, "height": 90, "opacity": 1 },
                    "transform3d": { "is3d": true, "position": [0, 0, 0] }
                }],
                "lights": [{
                    "id": "n_key",
                    "name": "Nested Key",
                    "trackId": "nt0",
                    "from": 0,
                    "durationInFrames": 60,
                    "kind": "directional",
                    "direction": [0, 0.5, 0.8],
                    "castsShadows": true
                }],
                "transitions": [],
                "keyframes": []
            }]
        }
    })
}

#[test]
fn f_color_keyframe_rejects_non_ascii_and_invalid_alpha_without_panicking() {
    let mut session = Session::from_json(&base_doc().to_string(), 1).unwrap();

    // "1é234" is 6 UTF-8 bytes with multi-byte 'é' spanning bytes 1..3 — must return Invalid, never panic.
    for bad in [
        "1é234",
        "#1é234",
        "ff0000zz",
        "#ff0000zz",
        "#12345",
        "gggggg",
    ] {
        let res = session.apply(
            Command::SetKeyframe {
                composition_id: None,
                item_id: "key".into(),
                property: "lightColor".into(),
                frame: 0.0,
                value: CommandPropertyValue::Text(bad.into()),
                easing: "linear".into(),
            },
            None,
        );
        assert!(
            matches!(res, Err(SessionError::Invalid { .. })),
            "expected SessionError::Invalid for `{bad}`, got {res:?}"
        );
    }

    // Valid 6-digit and 8-digit hex strings succeed with exact channels.
    session
        .apply(
            Command::SetKeyframe {
                composition_id: None,
                item_id: "key".into(),
                property: "lightColor".into(),
                frame: 0.0,
                value: CommandPropertyValue::Text("#ff800080".into()),
                easing: "linear".into(),
            },
            None,
        )
        .unwrap();
    let kf = &session.project().timeline.keyframes("key").unwrap().lanes[0].keyframes[0];
    let PropertyValue::ColorRgba(c) = kf.value else {
        panic!("expected ColorRgba, got {:?}", kf.value);
    };
    assert!((c[0] - 1.0).abs() < 1e-4);
    assert!((c[1] - 128.0 / 255.0).abs() < 1e-4);
    assert!(c[2].abs() < 1e-4);
    assert!((c[3] - 128.0 / 255.0).abs() < 1e-4);
}

#[test]
fn g_shutter_phase_recenters_when_centered_and_preserves_custom_phase() {
    // File parse with shutterDegrees=360 and no shutterPhase -> -180.
    let mut doc = base_doc();
    doc["timeline"]["scene3d"] = json!({ "motionBlur": { "shutterDegrees": 360 } });
    let from_file = Project::parse(&doc.to_string()).unwrap();
    assert_eq!(
        from_file
            .timeline
            .scene_3d()
            .motion_blur
            .unwrap()
            .shutter_phase,
        -180.0
    );

    // Command path from off -> shutterDegrees=360 without shutterPhase -> also -180.
    let mut session = Session::from_json(&base_doc().to_string(), 1).unwrap();
    session
        .apply(
            Command::SetScene3dSettings {
                composition_id: None,
                patch: Box::new(Scene3dSettingsPatch {
                    motion_blur: Some(MotionBlur3dPatch {
                        shutter_degrees: Some(360.0),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
            },
            None,
        )
        .unwrap();
    assert_eq!(
        session
            .project()
            .timeline
            .scene_3d()
            .motion_blur
            .unwrap()
            .shutter_phase,
        -180.0
    );

    // Changing shutterDegrees while centered re-centers automatically to -90.
    session
        .apply(
            Command::SetScene3dSettings {
                composition_id: None,
                patch: Box::new(Scene3dSettingsPatch {
                    motion_blur: Some(MotionBlur3dPatch {
                        shutter_degrees: Some(180.0),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
            },
            None,
        )
        .unwrap();
    assert_eq!(
        session
            .project()
            .timeline
            .scene_3d()
            .motion_blur
            .unwrap()
            .shutter_phase,
        -90.0
    );

    // Setting an explicit off-center phase (0.0) and then changing shutterDegrees preserves 0.0.
    session
        .apply(
            Command::SetScene3dSettings {
                composition_id: None,
                patch: Box::new(Scene3dSettingsPatch {
                    motion_blur: Some(MotionBlur3dPatch {
                        shutter_phase: Some(0.0),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
            },
            None,
        )
        .unwrap();
    session
        .apply(
            Command::SetScene3dSettings {
                composition_id: None,
                patch: Box::new(Scene3dSettingsPatch {
                    motion_blur: Some(MotionBlur3dPatch {
                        shutter_degrees: Some(240.0),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
            },
            None,
        )
        .unwrap();
    assert_eq!(
        session
            .project()
            .timeline
            .scene_3d()
            .motion_blur
            .unwrap()
            .shutter_phase,
        0.0
    );
}

#[test]
fn h_set_material3d_refuses_2d_extruded_gltf_null_and_allows_after_enabling_3d() {
    let mut session = Session::from_json(&base_doc().to_string(), 1).unwrap();
    let sample_patch = || {
        Some(Box::new(Material3dPatch {
            accepts_lights: Some(false),
            ..Default::default()
        }))
    };

    // 2D layer, null layer, and glTF layer are refused.
    for id in ["flat2d", "null3d", "mesh3d"] {
        let res = session.apply(
            Command::SetMaterial3d {
                composition_id: None,
                item_id: id.into(),
                material: sample_patch(),
            },
            None,
        );
        assert!(
            matches!(res, Err(SessionError::Invalid { .. })),
            "expected setMaterial3d on `{id}` to be refused, got {res:?}"
        );
    }

    // Extruded 3D layer is refused.
    session
        .apply(
            Command::SetExtrusion {
                composition_id: None,
                item_id: "card3d".into(),
                extrusion: Some(Box::new(ExtrusionSettingsSpec {
                    depth: Some(20.0),
                    ..Default::default()
                })),
            },
            None,
        )
        .unwrap();
    let ext_res = session.apply(
        Command::SetMaterial3d {
            composition_id: None,
            item_id: "card3d".into(),
            material: sample_patch(),
        },
        None,
    );
    assert!(
        matches!(ext_res, Err(SessionError::Invalid { .. })),
        "expected setMaterial3d on extruded layer to be refused, got {ext_res:?}"
    );

    // Enabling 3D on flat2d first allows setMaterial3d to succeed.
    session
        .apply(
            Command::SetTransform3d {
                composition_id: None,
                item_id: "flat2d".into(),
                patch: Box::new(Transform3dPatch {
                    is_3d: Some(true),
                    ..Default::default()
                }),
            },
            None,
        )
        .unwrap();
    session
        .apply(
            Command::SetMaterial3d {
                composition_id: None,
                item_id: "flat2d".into(),
                material: sample_patch(),
            },
            None,
        )
        .unwrap();
    assert!(
        !session
            .project()
            .timeline
            .layer("flat2d")
            .unwrap()
            .material_3d
            .unwrap()
            .accepts_lights
    );

    // File parse warns when material3d is present on a 2D or glTF layer.
    let mut doc = base_doc();
    doc["timeline"]["items"][0]["material3d"] = json!({ "acceptsLights": false });
    doc["timeline"]["items"][3]["material3d"] = json!({ "acceptsLights": false });
    let parsed = Project::parse(&doc.to_string()).unwrap();
    assert!(
        parsed
            .warnings
            .iter()
            .any(|w| w.contains("flat2d") && w.contains("material3d")),
        "expected warning for 2D material3d: {:?}",
        parsed.warnings
    );
    assert!(
        parsed
            .warnings
            .iter()
            .any(|w| w.contains("mesh3d") && w.contains("material3d")),
        "expected warning for glTF material3d: {:?}",
        parsed.warnings
    );
}

#[test]
fn i_sky_image_warns_on_missing_media_and_invalidates_render_plan_cache_on_file_change() {
    // 1. Parse warning for kind="image" without mediaId.
    let mut doc_no_id = base_doc();
    doc_no_id["timeline"]["scene3d"] = json!({ "sky": { "kind": "image" } });
    let p1 = Project::parse(&doc_no_id.to_string()).unwrap();
    assert!(
        p1.warnings
            .iter()
            .any(|w| w.contains("`scene3d`.sky") && w.contains("mediaId")),
        "expected warning for sky image without mediaId: {:?}",
        p1.warnings
    );

    // 2. Parse warning for kind="image" referencing missing mediaId.
    let mut doc_missing = base_doc();
    doc_missing["timeline"]["scene3d"] =
        json!({ "sky": { "kind": "image", "mediaId": "does_not_exist" } });
    let p2 = Project::parse(&doc_missing.to_string()).unwrap();
    assert!(
        p2.warnings
            .iter()
            .any(|w| w.contains("does_not_exist") && w.contains("missing media")),
        "expected warning for missing sky mediaId: {:?}",
        p2.warnings
    );

    // 3. Command rejects kind="image" without mediaId, accepts when mediaId is given.
    let mut session = Session::from_json(&base_doc().to_string(), 1).unwrap();
    let bad = session.apply(
        Command::SetScene3dSettings {
            composition_id: None,
            patch: Box::new(Scene3dSettingsPatch {
                sky: Some(Sky3dPatch {
                    kind: Some("image".into()),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        },
        None,
    );
    assert!(matches!(bad, Err(SessionError::Invalid { .. })));

    // 4. Render-plan cache hash includes sky image file identity (relink/replace invalidates cache).
    let mut doc_sky = base_doc();
    doc_sky["timeline"]["scene3d"] = json!({ "sky": { "kind": "image", "mediaId": "sky_img" } });
    let proj = Project::parse(&doc_sky.to_string()).unwrap();
    assert_eq!(
        proj.timeline.scene_3d().sky.as_ref().unwrap().kind,
        Sky3dKind::Image
    );
    let mut fp1 = HashMap::new();
    fp1.insert(
        "sky_img".into(),
        MediaFingerprint {
            path: "/tmp/sky-v1.png".into(),
            byte_len: 1024,
            modified_unix_secs: 100,
            modified_nanos: 0,
        },
    );
    let mut fp2 = HashMap::new();
    fp2.insert(
        "sky_img".into(),
        MediaFingerprint {
            path: "/tmp/sky-v1.png".into(),
            byte_len: 2048,
            modified_unix_secs: 200,
            modified_nanos: 0,
        },
    );
    let g1 = compile_render_graph(&proj, 0, (640, 360), 0, true, &fp1).unwrap();
    let g2 = compile_render_graph(&proj, 0, (640, 360), 0, true, &fp2).unwrap();
    assert_ne!(
        g1.nodes[g1.root.unwrap().0].hash,
        g2.nodes[g2.root.unwrap().0].hash,
        "replacing sky image file with same mediaId must change render-plan output hash"
    );
}

#[test]
fn j_desktop_edits_and_save_preserve_material3d_scene3d_and_light_fields_root_and_nested() {
    let mut session = Session::from_json(&base_doc().to_string(), 1).unwrap();

    for (comp_id, item_id, light_id, track_id) in [
        (None, "card3d", "key", "t0"),
        (Some("nested"), "n_card3d", "n_key", "nt0"),
    ] {
        let comp_opt = comp_id.map(str::to_owned);
        // Configure scene3d, light fields, and material3d.
        session
            .apply(
                Command::SetScene3dSettings {
                    composition_id: comp_opt.clone(),
                    patch: Box::new(Scene3dSettingsPatch {
                        linear_shading: Some(true),
                        sky: Some(Sky3dPatch {
                            kind: Some("gradient".into()),
                            top_color: Some([0.1, 0.2, 0.5]),
                            bottom_color: Some([0.4, 0.5, 0.7]),
                            ..Default::default()
                        }),
                        motion_blur: Some(MotionBlur3dPatch {
                            shutter_degrees: Some(180.0),
                            samples: Some(12),
                            preview_samples: Some(4),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                },
                None,
            )
            .unwrap();
        session
            .apply(
                Command::UpdateLight3d {
                    composition_id: comp_opt.clone(),
                    light_id: light_id.into(),
                    patch: Box::new(Light3dPatch {
                        shadow_resolution: Some(2048),
                        shadow_light_size: Some(24.0),
                        shadow_fit_camera: Some(true),
                        ..Default::default()
                    }),
                    frame: None,
                    keyed: Vec::new(),
                },
                None,
            )
            .unwrap();
        session
            .apply(
                Command::SetMaterial3d {
                    composition_id: comp_opt.clone(),
                    item_id: item_id.into(),
                    material: Some(Box::new(Material3dPatch {
                        accepts_lights: Some(false),
                        reflection: Some(1.3),
                        roughness: Some(0.1),
                        ..Default::default()
                    })),
                },
                None,
            )
            .unwrap();

        let expected_mat = match comp_id {
            None => {
                session
                    .project()
                    .timeline
                    .layer(item_id)
                    .unwrap()
                    .material_3d
            }
            Some(c) => {
                session.project().compositions[c]
                    .timeline
                    .layer(item_id)
                    .unwrap()
                    .material_3d
            }
        }
        .expect("material set");

        // 1. Move + Trim + Split + Duplicate.
        session
            .apply(
                Command::MoveItem {
                    composition_id: comp_opt.clone(),
                    item_id: item_id.into(),
                    new_track_id: None,
                    new_from: 5,
                },
                None,
            )
            .unwrap();
        session
            .apply(
                Command::TrimItem {
                    composition_id: comp_opt.clone(),
                    item_id: item_id.into(),
                    new_from: 5,
                    new_duration: 50,
                    source_start_delta: 0.0,
                },
                None,
            )
            .unwrap();
        let right_id = format!("{item_id}_split");
        session
            .apply(
                Command::SplitClip {
                    composition_id: comp_opt.clone(),
                    item_id: item_id.into(),
                    split_frame: 25,
                    new_item_id: right_id.clone(),
                },
                None,
            )
            .unwrap();
        let dup_id = format!("{item_id}_dup");
        session
            .apply(
                Command::DuplicateItems {
                    composition_id: comp_opt.clone(),
                    copies: vec![DuplicateItemSpec {
                        source_id: item_id.into(),
                        new_id: dup_id.clone(),
                        new_track_id: track_id.into(),
                        new_from: 60,
                        new_linked_group_id: None,
                        new_origin_id: None,
                    }],
                    copy_keyframes: true,
                    copy_transitions: false,
                },
                None,
            )
            .unwrap();

        // 2. Desktop UI PatchItems omitting material3d (simulates UI transform/label edit).
        let ui_patch = json!([{
            "id": item_id,
            "transform": { "x": 12, "y": 4, "width": 200, "height": 100, "opacity": 1 }
        }]);
        session
            .apply(
                Command::PatchItems {
                    composition_id: comp_opt.clone(),
                    patches_json: ui_patch.to_string(),
                    repair_transitions: false,
                },
                None,
            )
            .unwrap();

        // 3. Copy/paste via InsertItems carrying material3d from saved JSON.
        let pasted_id = format!("{item_id}_paste");
        let pasted_item = json!([{
            "id": pasted_id,
            "type": "shape",
            "trackId": track_id,
            "from": 100,
            "durationInFrames": 20,
            "shapeType": "rectangle",
            "fillColor": "#4080ff",
            "transform": { "x": 0, "y": 0, "width": 200, "height": 100, "opacity": 1 },
            "transform3d": { "is3d": true, "position": [0, 0, 0] },
            "material3d": {
                "acceptsLights": false,
                "reflection": 1.3,
                "roughness": 0.1
            }
        }]);
        session
            .apply(
                Command::InsertItems {
                    composition_id: comp_opt.clone(),
                    items_json: pasted_item.to_string(),
                    repair_transitions: false,
                },
                None,
            )
            .unwrap();

        // Verify undo/redo preserves material3d.
        session.undo(None).unwrap();
        session.redo(None).unwrap();

        // 4. Full desktop compat sync omitting material3d/scene3d/lights preserves engine-owned data!
        let saved = session.saved_project_json(None, None).unwrap();
        let mut stripped: serde_json::Value = serde_json::from_str(&saved).unwrap();
        if let Some(items) = stripped["timeline"]["items"].as_array_mut() {
            for it in items {
                if let Some(obj) = it.as_object_mut() {
                    obj.remove("material3d");
                }
            }
        }
        if let Some(comps) = stripped["timeline"]["compositions"].as_array_mut() {
            for comp in comps {
                if let Some(items) = comp["items"].as_array_mut() {
                    for it in items {
                        if let Some(obj) = it.as_object_mut() {
                            obj.remove("material3d");
                        }
                    }
                }
                if let Some(obj) = comp.as_object_mut() {
                    obj.remove("scene3d");
                    obj.remove("lights");
                }
            }
        }
        if let Some(obj) = stripped["timeline"].as_object_mut() {
            obj.remove("scene3d");
            obj.remove("lights");
        }
        let (_synced, synced_json) = apply_compat_json_patch(
            session.project(),
            Some(&stripped.to_string()),
            r#"{"ops":[]}"#,
        )
        .unwrap();
        let synced_reloaded = Project::parse(&synced_json).unwrap();
        let synced_tl = match comp_id {
            None => &synced_reloaded.timeline,
            Some(c) => &synced_reloaded.compositions[c].timeline,
        };
        assert_eq!(
            synced_tl.layer(item_id).unwrap().material_3d,
            Some(expected_mat),
            "compat UI sync omitting material3d must keep existing material3d"
        );
        assert!(synced_tl.scene_3d().linear_shading);
        assert_eq!(synced_tl.scene_3d().motion_blur.unwrap().samples, 12);
        let synced_light = synced_tl
            .lights()
            .iter()
            .find(|l| l.id == light_id)
            .unwrap();
        assert_eq!(synced_light.shadow_resolution, Some(2048));
        assert_eq!(synced_light.shadow_light_size, 24.0);
        assert!(synced_light.shadow_fit_camera);

        // 5. Full desktop save & reload round-trip.
        let reloaded = Project::parse(&saved).unwrap();
        let tl = match comp_id {
            None => &reloaded.timeline,
            Some(c) => &reloaded.compositions[c].timeline,
        };
        assert_eq!(tl.layer(item_id).unwrap().material_3d, Some(expected_mat));
        assert_eq!(tl.layer(&right_id).unwrap().material_3d, Some(expected_mat));
        assert_eq!(tl.layer(&dup_id).unwrap().material_3d, Some(expected_mat));
        assert!(
            !tl.layer(&pasted_id)
                .unwrap()
                .material_3d
                .unwrap()
                .accepts_lights
        );
        assert!(tl.scene_3d().linear_shading);
        assert!(tl.scene_3d().sky.is_some());
        assert_eq!(tl.scene_3d().motion_blur.unwrap().samples, 12);
        let light = tl.lights().iter().find(|l| l.id == light_id).unwrap();
        assert_eq!(light.shadow_resolution, Some(2048));
        assert_eq!(light.shadow_light_size, 24.0);
        assert!(light.shadow_fit_camera);
    }
}

#[test]
fn k_shadow_resolution_zero_clears_back_to_automatic() {
    let mut session = Session::from_json(&base_doc().to_string(), 1).unwrap();
    assert_eq!(
        session.project().timeline.lights()[0].shadow_resolution,
        None
    );

    session
        .apply(
            Command::UpdateLight3d {
                composition_id: None,
                light_id: "key".into(),
                patch: Box::new(Light3dPatch {
                    shadow_resolution: Some(2048),
                    ..Default::default()
                }),
                frame: None,
                keyed: Vec::new(),
            },
            None,
        )
        .unwrap();
    assert_eq!(
        session.project().timeline.lights()[0].shadow_resolution,
        Some(2048)
    );

    // Passing 0 resets back to automatic (None).
    session
        .apply(
            Command::UpdateLight3d {
                composition_id: None,
                light_id: "key".into(),
                patch: Box::new(Light3dPatch {
                    shadow_resolution: Some(0),
                    ..Default::default()
                }),
                frame: None,
                keyed: Vec::new(),
            },
            None,
        )
        .unwrap();
    assert_eq!(
        session.project().timeline.lights()[0].shadow_resolution,
        None
    );
    let saved = session.saved_project_json(None, None).unwrap();
    let reloaded = Project::parse(&saved).unwrap();
    assert_eq!(reloaded.timeline.lights()[0].shadow_resolution, None);

    // Undo restores 2048.
    session.undo(None).unwrap();
    assert_eq!(
        session.project().timeline.lights()[0].shadow_resolution,
        Some(2048)
    );

    // Out-of-range non-zero values are rejected.
    for bad in [128, 8192] {
        let res = session.apply(
            Command::UpdateLight3d {
                composition_id: None,
                light_id: "key".into(),
                patch: Box::new(Light3dPatch {
                    shadow_resolution: Some(bad),
                    ..Default::default()
                }),
                frame: None,
                keyed: Vec::new(),
            },
            None,
        );
        assert!(matches!(res, Err(SessionError::Invalid { .. })));
    }

    // Finding 13: `"shadowResolution": 0` in a project file means automatic (`None`),
    // matching `updateLight3d({ shadowResolution: 0 })` and omitting it on re-save.
    let mut doc = base_doc();
    doc["timeline"]["lights"][0]["shadowResolution"] = json!(0);
    let parsed = Project::parse(&doc.to_string()).unwrap();
    assert_eq!(
        parsed.timeline.lights()[0].shadow_resolution,
        None,
        "shadowResolution: 0 in project JSON must mean automatic (None), not 256"
    );
    let resaved: serde_json::Value = serde_json::from_str(&parsed.to_json().unwrap()).unwrap();
    assert!(
        resaved["timeline"]["lights"][0]
            .get("shadowResolution")
            .is_none(),
        "automatic shadowResolution must be omitted on save, got {:?}",
        resaved["timeline"]["lights"][0].get("shadowResolution")
    );
}
