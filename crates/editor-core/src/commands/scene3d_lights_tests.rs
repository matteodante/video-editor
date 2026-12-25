use super::*;
use crate::commands::{COMMAND_CATALOG, normalize_command_json};
use crate::compose::Scene;
use crate::graph;
use crate::project::{Project, SCHEMA_VERSION};
use crate::property_registry::PropertyRegistry;
use crate::scene3d_lights::light_values;
use crate::session::Session;
use editor_types::property::{PropertyId, PropertyValue};

fn base_session() -> Session {
    let json = format!(
        r#"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 1280, "height": 720, "fps": 30}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [
                    {{"id": "title", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 90, "shapeType": "rectangle"}}
                ],
                "transitions": [],
                "keyframes": []
            }}
        }}"#
    );
    let project = Project::parse(&json).expect("parse");
    Session::new(project, 0)
}

#[test]
fn light_extrusion_gltf_commands_roundtrip_undo_and_keep_engine_owned() {
    for name in [
        "addLight3d",
        "updateLight3d",
        "removeLight3d",
        "setExtrusion",
        "addGltfModel",
    ] {
        assert!(
            COMMAND_CATALOG.iter().any(|c| c.name == name),
            "missing `{name}` from COMMAND_CATALOG"
        );
    }

    let mut s = base_session();

    let add_light_val = normalize_command_json(serde_json::json!({
        "op": "addLight3d",
        "id": "spot-key",
        "name": "Key Spot",
        "trackId": "t0",
        "from": 0,
        "durationInFrames": 90,
        "kind": "spot",
        "patch": {
            "intensity": 2.0,
            "coneAngleDeg": 45.0,
            "coneFeather": 0.3,
            "castsShadows": true,
            "shadowDarkness": 0.9,
            "shadowDiffusion": 2.0,
            "position": [0.0, -400.0, -300.0],
            "target": [0.0, 0.0, 0.0]
        }
    }));
    let add_cmd: Command = serde_json::from_value(add_light_val).expect("parse addLight3d");
    s.apply(add_cmd, None).expect("apply addLight3d");
    assert_eq!(s.project().timeline.lights().len(), 1);
    assert_eq!(s.project().timeline.lights()[0].intensity, 2.0);

    let upd_val = normalize_command_json(serde_json::json!({
        "op": "updateLight3d",
        "lightId": "spot-key",
        "patch": { "intensity": 3.5, "shadowDiffusion": 3.0 }
    }));
    let upd_cmd: Command = serde_json::from_value(upd_val).expect("parse updateLight3d");
    s.apply(upd_cmd, None).expect("apply updateLight3d");
    assert_eq!(s.project().timeline.lights()[0].intensity, 3.5);

    let ext_val = normalize_command_json(serde_json::json!({
        "op": "setExtrusion",
        "itemId": "title",
        "extrusion": {
            "depth": 64.0,
            "direction": "back",
            "bevelStyle": "convex",
            "bevelDepth": 6.0,
            "bevelSegments": 6,
            "frontMaterial": { "metallic": 0.2, "roughness": 0.3 }
        }
    }));
    let ext_cmd: Command = serde_json::from_value(ext_val).expect("parse setExtrusion");
    s.apply(ext_cmd, None).expect("apply setExtrusion");
    let ext = s
        .project()
        .timeline
        .extrusion("title")
        .copied()
        .expect("extrusion set");
    assert_eq!(ext.depth, 64.0);
    assert_eq!(ext.direction, crate::project::ExtrusionDirection::Back);
    assert_eq!(ext.bevel_style, crate::project::ExtrusionBevelStyle::Convex);
    assert_eq!(ext.bevel_segments, 6);

    let gltf_val = normalize_command_json(serde_json::json!({
        "op": "addGltfModel",
        "id": "hero-glb",
        "trackId": "t0",
        "from": 0,
        "durationInFrames": 90,
        "mediaId": "m-cube",
        "scale": 120.0,
        "iblIntensity": 1.25,
        "castsShadows": true,
        "receivesShadows": true,
        "position": [80.0, -40.0, 0.0]
    }));
    let gltf_cmd: Command = serde_json::from_value(gltf_val).expect("parse addGltfModel");
    s.apply(gltf_cmd, None).expect("apply addGltfModel");
    let gltf_layer = s.project().timeline.layer("hero-glb").unwrap();
    assert!(gltf_layer.transform_3d.is_3d);
    assert!(matches!(gltf_layer.content, Content::GltfModel(_)));

    let serialized = s.project().to_json().expect("serialize");
    let reparsed = Project::parse(&serialized).expect("reparse");
    assert_eq!(reparsed.timeline.lights(), s.project().timeline.lights());
    assert_eq!(
        reparsed.timeline.extrusion("title"),
        s.project().timeline.extrusion("title")
    );
    assert_eq!(
        reparsed.timeline.layer("hero-glb").unwrap().content,
        s.project().timeline.layer("hero-glb").unwrap().content
    );

    let patch_json = serde_json::json!({
        "ops": [{
            "op": "upsert",
            "in": "items",
            "value": {
                "id": "title",
                "type": "shape",
                "trackId": "t0",
                "from": 0,
                "durationInFrames": 90,
                "shapeType": "rectangle"
            }
        }]
    })
    .to_string();
    let (patched, _) = crate::project::io::apply_compat_json_patch(s.project(), None, &patch_json)
        .expect("compat patch");
    assert_eq!(patched.timeline.lights().len(), 1);
    assert!(patched.timeline.extrusion("title").is_some());

    s.apply(
        Command::RemoveLight3d {
            composition_id: None,
            light_id: "spot-key".into(),
        },
        None,
    )
    .expect("removeLight3d");
    assert!(s.project().timeline.lights().is_empty());

    s.undo(None).expect("undo removeLight3d");
    assert_eq!(s.project().timeline.lights().len(), 1);
    s.undo(None).expect("undo addGltfModel");
    assert!(s.project().timeline.layer("hero-glb").is_none());
    s.undo(None).expect("undo setExtrusion");
    assert!(s.project().timeline.extrusion("title").is_none());
    s.undo(None).expect("undo updateLight3d");
    assert_eq!(s.project().timeline.lights()[0].intensity, 2.0);
    s.undo(None).expect("undo addLight3d");
    assert!(s.project().timeline.lights().is_empty());
}

#[test]
fn update_light_refuses_locked_track_and_writes_keyframes_with_full_undo() {
    let json = format!(
        r#"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 1280, "height": 720, "fps": 30}},
            "timeline": {{
                "tracks": [
                    {{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}},
                    {{"id": "t_locked", "name": "Locked", "kind": "video", "order": 1, "locked": true, "items": []}}
                ],
                "items": [],
                "lights": [
                    {{"id": "key", "name": "Key", "trackId": "t0", "from": 10, "durationInFrames": 80, "kind": "spot", "intensity": 1.0, "coneAngleDeg": 50.0, "coneFeather": 0.2, "color": [1.0, 1.0, 1.0], "position": [0.0, -300.0, -400.0], "target": [0.0, 0.0, 0.0]}},
                    {{"id": "locked_light", "name": "Locked Light", "trackId": "t_locked", "from": 0, "durationInFrames": 90, "kind": "point", "intensity": 1.0}}
                ],
                "transitions": [],
                "keyframes": [
                    {{"itemId": "key", "lanes": [
                        {{"property": "lightIntensity", "keyframes": [
                            {{"frame": 0, "value": 1.0, "easing": "linear"}},
                            {{"frame": 60, "value": 3.0, "easing": "linear"}}
                        ]}}
                    ]}}
                ]
            }}
        }}"#
    );
    let mut s = Session::new(Project::parse(&json).expect("parse"), 0);

    // Locked track is refused cleanly.
    let err = s
        .apply(
            Command::UpdateLight3d {
                composition_id: None,
                light_id: "locked_light".into(),
                patch: Box::new(Light3dPatch {
                    intensity: Some(4.0),
                    ..Default::default()
                }),
                frame: Some(15),
                keyed: vec![],
            },
            None,
        )
        .expect_err("locked track must fail");
    assert!(err.to_string().contains("locked"), "got: {err}");
    assert_eq!(
        s.project()
            .timeline
            .light("locked_light")
            .unwrap()
            .intensity,
        1.0
    );

    // Editing animated intensity at frame 40 (relative 30) writes a key instead of changing base.
    s.apply(
        Command::UpdateLight3d {
            composition_id: None,
            light_id: "key".into(),
            patch: Box::new(Light3dPatch {
                intensity: Some(5.0),
                cone_feather: Some(0.75),
                ..Default::default()
            }),
            frame: Some(40),
            keyed: vec!["lightConeFeather".into()],
        },
        None,
    )
    .expect("update animated light");

    assert_eq!(s.project().timeline.light("key").unwrap().intensity, 1.0);
    let vals = light_values(
        &Scene::root(s.project()),
        s.project().timeline.light("key").unwrap(),
        40.0,
    );
    assert!((vals.intensity - 5.0).abs() < 1e-6);
    assert!((vals.cone_feather - 0.75).abs() < 1e-6);

    // Command -> save -> Project::parse round-trip preserves the new keyframes.
    let saved = s.to_json().expect("save");
    let reloaded = Project::parse(&saved).expect("reparse");
    let reloaded_vals = light_values(
        &Scene::root(&reloaded),
        reloaded.timeline.light("key").unwrap(),
        40.0,
    );
    assert!((reloaded_vals.intensity - 5.0).abs() < 1e-6);
    assert!((reloaded_vals.cone_feather - 0.75).abs() < 1e-6);

    // Undo restores BOTH light base fields and keyframes exactly.
    s.undo(None).expect("undo");
    let after_undo = light_values(
        &Scene::root(s.project()),
        s.project().timeline.light("key").unwrap(),
        40.0,
    );
    assert!((after_undo.intensity - 2.0).abs() < 1e-6);
    assert!((after_undo.cone_feather - 0.2).abs() < 1e-6);
    assert!(
        s.project()
            .timeline
            .keyframes("key")
            .unwrap()
            .lane(&PropertyId::LightConeFeather)
            .is_empty()
    );
}

#[test]
fn update_light_position_writes_winning_lane_vec3_vec2_or_scalar() {
    for (lane_prop, lane_val, expected_prop) in [
        (
            "lightPosition",
            serde_json::json!([10.0, 20.0, 30.0]),
            PropertyId::LightPosition,
        ),
        (
            "position",
            serde_json::json!([10.0, 20.0]),
            PropertyId::Position,
        ),
        ("x", serde_json::json!(10.0), PropertyId::X),
    ] {
        let json = format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1280, "height": 720, "fps": 30}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [],
                    "lights": [
                        {{"id": "pt", "name": "Point", "trackId": "t0", "from": 0, "durationInFrames": 60, "kind": "point", "position": [0.0, 0.0, 0.0]}}
                    ],
                    "transitions": [],
                    "keyframes": [
                        {{"itemId": "pt", "lanes": [
                            {{"property": "{lane_prop}", "keyframes": [{{"frame": 0, "value": {lane_val}, "easing": "linear"}}]}}
                        ]}}
                    ]
                }}
            }}"#
        );
        let mut s = Session::new(Project::parse(&json).expect("parse"), 0);
        s.apply(
            Command::UpdateLight3d {
                composition_id: None,
                light_id: "pt".into(),
                patch: Box::new(Light3dPatch {
                    position: Some([120.0, 240.0, -50.0]),
                    ..Default::default()
                }),
                frame: Some(20),
                keyed: vec![],
            },
            None,
        )
        .expect("update position");

        let kf = s.project().timeline.keyframes("pt").unwrap();
        assert_eq!(
            kf.lane(&expected_prop).len(),
            2,
            "expected winning lane {lane_prop} to receive keyframe at frame 20"
        );
        let vals = light_values(
            &Scene::root(s.project()),
            s.project().timeline.light("pt").unwrap(),
            20.0,
        );
        assert!((vals.position[0] - 120.0).abs() < 1e-6);
        assert!((vals.position[1] - 240.0).abs() < 1e-6);
        assert!((vals.position[2] - (-50.0)).abs() < 1e-6);

        // graph::property_value agrees with light_values for X/Y/Z.
        let scene = Scene::root(s.project());
        assert_eq!(
            graph::property_value(&scene, "pt", &PropertyId::X, 20.0, 30.0).unwrap(),
            PropertyValue::Scalar(120.0)
        );
        assert_eq!(
            graph::property_value(&scene, "pt", &PropertyId::Y, 20.0, 30.0).unwrap(),
            PropertyValue::Scalar(240.0)
        );
        assert_eq!(
            graph::property_value(&scene, "pt", &PropertyId::Z, 20.0, 30.0).unwrap(),
            PropertyValue::Scalar(-50.0)
        );
    }
}

#[test]
fn update_light_refuses_expression_or_link_driven_field_and_rolls_back() {
    let json = format!(
        r#"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 1280, "height": 720, "fps": 30}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [],
                "lights": [
                    {{"id": "spot", "name": "Spot", "trackId": "t0", "from": 0, "durationInFrames": 60, "kind": "spot", "intensity": 2.0, "position": [0.0, 0.0, -300.0]}}
                ],
                "transitions": [],
                "keyframes": [
                    {{"itemId": "spot", "lanes": [], "expressions": [
                        {{"type": "expression", "targetProperty": "lightIntensity", "source": "4", "enabled": true, "language": "ae"}}
                    ]}}
                ]
            }}
        }}"#
    );
    let mut s = Session::new(Project::parse(&json).expect("parse"), 0);
    let before = s.to_json().expect("before");

    let err = s
        .apply(
            Command::UpdateLight3d {
                composition_id: None,
                light_id: "spot".into(),
                patch: Box::new(Light3dPatch {
                    intensity: Some(9.0),
                    ..Default::default()
                }),
                frame: Some(10),
                keyed: vec![],
            },
            None,
        )
        .expect_err("expression-driven intensity must fail");
    assert!(
        err.to_string()
            .contains("follows a link or an expression: turn that off first"),
        "got: {err}"
    );
    assert_eq!(s.to_json().expect("after"), before);

    // Editing an unrelated field (position) still succeeds when intensity has an expression.
    s.apply(
        Command::UpdateLight3d {
            composition_id: None,
            light_id: "spot".into(),
            patch: Box::new(Light3dPatch {
                position: Some([50.0, 0.0, -300.0]),
                ..Default::default()
            }),
            frame: Some(10),
            keyed: vec![],
        },
        None,
    )
    .expect("unrelated field succeeds");
    assert_eq!(
        s.project().timeline.light("spot").unwrap().position[0],
        50.0
    );
}

#[test]
fn cone_feather_descriptor_matches_evaluator_zero_to_one_range() {
    let desc = PropertyRegistry::descriptor_by_name("lightConeFeather").expect("descriptor");
    assert_eq!(desc.min, Some(0.0));
    assert_eq!(desc.max, Some(1.0));
}

#[test]
fn update_light_undo_and_rollback_preserve_disabled_expressions_and_links() {
    let json = format!(
        r#"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 1280, "height": 720, "fps": 30}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [{{"id": "ctrl", "type": "null", "trackId": "t0", "from": 0, "durationInFrames": 60}}],
                "lights": [
                    {{"id": "spot", "name": "Spot", "trackId": "t0", "from": 0, "durationInFrames": 60, "kind": "spot", "intensity": 2.0, "position": [0.0, 0.0, -300.0]}}
                ],
                "transitions": [],
                "keyframes": [
                    {{"itemId": "spot", "lanes": [],
                      "expressions": [
                        {{"type": "expression", "targetProperty": "lightIntensity", "source": "4", "enabled": false, "language": "ae"}}
                      ],
                      "links": [
                        {{"type": "link", "sourceItemId": "ctrl", "sourceProperty": "x", "targetProperty": "x", "enabled": false, "timeOffsetFrames": 0}}
                      ]
                    }}
                ]
            }}
        }}"#
    );
    let mut s = Session::new(Project::parse(&json).expect("parse"), 0);
    let before_kf = s
        .project()
        .timeline
        .keyframes
        .get("spot")
        .cloned()
        .expect("kf");
    assert!(s.project().timeline.keyframes("spot").is_none());

    s.apply(
        Command::UpdateLight3d {
            composition_id: None,
            light_id: "spot".into(),
            patch: Box::new(Light3dPatch {
                intensity: Some(5.0),
                ..Default::default()
            }),
            frame: Some(10),
            keyed: vec!["lightIntensity".into()],
        },
        None,
    )
    .expect("update light");
    s.undo(None).expect("undo update light");
    assert_eq!(
        s.project().timeline.keyframes.get("spot"),
        Some(&before_kf),
        "undo must preserve disabled expressions and links on light"
    );

    // Also verify rollback when another property has an active expression.
    let rb_json = format!(
        r#"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 1280, "height": 720, "fps": 30}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [],
                "lights": [
                    {{"id": "spot", "name": "Spot", "trackId": "t0", "from": 0, "durationInFrames": 60, "kind": "spot", "intensity": 2.0, "position": [0.0, 0.0, -300.0]}}
                ],
                "transitions": [],
                "keyframes": [
                    {{"itemId": "spot", "lanes": [], "expressions": [
                        {{"type": "expression", "targetProperty": "lightConeAngle", "source": "30", "enabled": false, "language": "ae"}},
                        {{"type": "expression", "targetProperty": "lightIntensity", "source": "4", "enabled": true, "language": "ae"}}
                    ]}}
                ]
            }}
        }}"#
    );
    let mut s_rb = Session::new(Project::parse(&rb_json).expect("parse"), 0);
    let before_rb = s_rb
        .project()
        .timeline
        .keyframes
        .get("spot")
        .cloned()
        .expect("kf");
    assert!(
        s_rb.apply(
            Command::UpdateLight3d {
                composition_id: None,
                light_id: "spot".into(),
                patch: Box::new(Light3dPatch {
                    intensity: Some(9.0),
                    ..Default::default()
                }),
                frame: Some(10),
                keyed: vec![],
            },
            None,
        )
        .is_err()
    );
    assert_eq!(
        s_rb.project().timeline.keyframes.get("spot"),
        Some(&before_rb),
        "rollback must preserve disabled expressions on light"
    );
}
