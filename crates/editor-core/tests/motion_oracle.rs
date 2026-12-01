//! Motion Library live behaviors, animated mask path vertices and animated GPU effect parameters against 0.1.11's own
//! evaluators (`tests/fixtures/motion-0.1.11.json`, made by `v2/tools/motion-fixture.mjs` running studio/'s code).

use editor_core::compose::{Scene, mask_set};
use editor_core::effects::{Effect, Param, resolve_animated_effects};
use editor_core::graph::{self, Items, Node};
use editor_core::keyframes::{PathVertexComponent, interpolate, parse_item_keyframes};
use editor_core::motion::{
    apply_motion_layers, apply_motion_modifiers, parse_motion_layers, parse_motion_modifiers,
};
use editor_core::project::{MaskShapeKind, Project};
use editor_core::transforms::{ResolvedTransform, TransformOverride};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

fn fixture() -> Json {
    serde_json::from_str(include_str!("fixtures/motion-0.1.11.json")).expect("motion fixture JSON")
}

fn read_transform(v: &Json) -> ResolvedTransform {
    ResolvedTransform {
        x: v["x"].as_f64().unwrap(),
        y: v["y"].as_f64().unwrap(),
        width: v["width"].as_f64().unwrap(),
        height: v["height"].as_f64().unwrap(),
        anchor_x: v["anchorX"].as_f64().unwrap(),
        anchor_y: v["anchorY"].as_f64().unwrap(),
        rotation: v["rotation"].as_f64().unwrap(),
        opacity: v["opacity"].as_f64().unwrap(),
        corner_radius: v["cornerRadius"].as_f64().unwrap(),
    }
}

fn assert_same(got: f64, want: f64, tol: f64, what: &str) {
    if tol == 0.0 {
        assert_eq!(got.to_bits(), want.to_bits(), "{what}: {got} vs {want}");
    } else {
        assert!(
            (got - want).abs() <= tol * want.abs().max(1.0),
            "{what}: {got} vs {want} (diff {})",
            (got - want).abs()
        );
    }
}

fn assert_transform(got: ResolvedTransform, want: ResolvedTransform, tol: f64, what: &str) {
    assert_same(got.x, want.x, tol, &format!("{what}.x"));
    assert_same(got.y, want.y, tol, &format!("{what}.y"));
    assert_same(got.width, want.width, tol, &format!("{what}.width"));
    assert_same(got.height, want.height, tol, &format!("{what}.height"));
    assert_same(got.anchor_x, want.anchor_x, tol, &format!("{what}.anchorX"));
    assert_same(got.anchor_y, want.anchor_y, tol, &format!("{what}.anchorY"));
    assert_same(
        got.rotation,
        want.rotation,
        tol,
        &format!("{what}.rotation"),
    );
    assert_same(got.opacity, want.opacity, tol, &format!("{what}.opacity"));
    assert_same(
        got.corner_radius,
        want.corner_radius,
        tol,
        &format!("{what}.cornerRadius"),
    );
}

#[test]
fn motion_layers_match_0_1_11() {
    let fx = fixture();
    for case in fx["layers"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let base = read_transform(&case["base"]);
        let map = serde_json::json!({ "motionLayers": case["layers"] });
        let layers = parse_motion_layers(map.as_object().unwrap(), name).unwrap();
        for res in case["results"].as_array().unwrap() {
            let frame = res["frame"].as_f64().unwrap();
            let want = read_transform(&res["transform"]);
            let got = apply_motion_layers(base, &layers, frame);
            // spring uses exp/sin/cos so allow 1e-12 when spring is present, else exact
            let tol = if name == "single-additive-and-scale" {
                1e-12
            } else {
                0.0
            };
            assert_transform(got, want, tol, &format!("{name}@{frame}"));
        }
    }
}

#[test]
fn motion_modifiers_match_0_1_11() {
    let fx = fixture();
    for case in fx["modifiers"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let base = read_transform(&case["base"]);
        let ctx = &case["ctx"];
        let fps = ctx["fps"].as_f64().unwrap();
        let fw = ctx["frameWidth"].as_f64().unwrap();
        let fh = ctx["frameHeight"].as_f64().unwrap();
        let map = serde_json::json!({ "motionModifiers": case["modifiers"] });
        let mods = parse_motion_modifiers(map.as_object().unwrap(), name).unwrap();
        for res in case["results"].as_array().unwrap() {
            let frame = res["frame"].as_f64().unwrap();
            let want = read_transform(&res["transform"]);
            let got = apply_motion_modifiers(base, &mods, frame, fps, fw, fh);
            // sin() in V8 vs libm can differ in the last ULP (scaled up by 43758.5453 in hashNoise)
            assert_transform(got, want, 1e-9, &format!("{name}@{frame}"));
        }
    }
}

#[test]
fn combined_graph_with_parent_motion_and_live_override_matches_0_1_11() {
    let fx = fixture();
    let combined = &fx["combined"];
    let canvas = &combined["canvas"];
    let project_json = json!({
        "schemaVersion": 15,
        "metadata": {
            "width": canvas["width"],
            "height": canvas["height"],
            "fps": canvas["fps"],
        },
        "timeline": {
            "tracks": [
                { "id": "t0", "name": "V1", "order": 0 },
                { "id": "t1", "name": "V2", "order": 1 }
            ],
            "items": [combined["nullParent"], combined["child"]],
            "transitions": [],
            "keyframes": [combined["keyframes"]],
            "compositions": []
        }
    });
    let project = Project::from_value(&project_json).expect("project parses motion behaviors");
    let scene = Scene::root(&project);
    for entry in combined["frames"].as_array().unwrap() {
        let frame = entry["frame"].as_f64().unwrap();
        let got_parent = graph::world(&scene, "null-1", frame, scene.fps).unwrap();
        assert_transform(
            got_parent,
            read_transform(&entry["parent"]),
            1e-9,
            &format!("parent@{frame}"),
        );
        let got_child = graph::world(&scene, "child-1", frame, scene.fps).unwrap();
        assert_transform(
            got_child,
            read_transform(&entry["child"]),
            1e-9,
            &format!("child@{frame}"),
        );
        // Live preview override wins over keyframes + motionLayers + motionModifiers, before parenting
        let mut live_node: Node<'_> = scene.node("child-1").unwrap();
        let override_t = TransformOverride {
            x: Some(333.0),
            y: Some(-44.0),
            ..TransformOverride::default()
        };
        live_node.live = Some(&override_t);
        let got_live = graph::world_of(&scene, "child-1", live_node, frame, scene.fps);
        assert_transform(
            got_live,
            read_transform(&entry["childLive"]),
            1e-9,
            &format!("childLive@{frame}"),
        );
    }
}

#[test]
fn animated_path_vertices_and_live_preview_override_match_0_1_11() {
    let fx = fixture();
    let path = &fx["path"];
    let (_, kfs) = parse_item_keyframes(&path["keyframes"]).expect("pathVertex keyframes parse");
    let base_verts = path["shapeItem"]["pathVertices"].as_array().unwrap();
    for entry in path["frames"].as_array().unwrap() {
        let frame = entry["frame"].as_f64().unwrap();
        let want_verts = entry["vertices"].as_array().unwrap();
        for (idx, (base_v, want_v)) in base_verts.iter().zip(want_verts).enumerate() {
            let check = |comp: PathVertexComponent, base_val: f64, want_val: f64, label: &str| {
                let got = interpolate(kfs.path_vertex_lane(idx, comp), frame, base_val);
                assert_same(got, want_val, 0.0, &format!("v{idx}.{label}@{frame}"));
            };
            check(
                PathVertexComponent::PositionX,
                base_v["position"][0].as_f64().unwrap(),
                want_v["position"][0].as_f64().unwrap(),
                "positionX",
            );
            check(
                PathVertexComponent::PositionY,
                base_v["position"][1].as_f64().unwrap(),
                want_v["position"][1].as_f64().unwrap(),
                "positionY",
            );
            check(
                PathVertexComponent::OutY,
                base_v["outHandle"][1].as_f64().unwrap(),
                want_v["outHandle"][1].as_f64().unwrap(),
                "outY",
            );
        }
    }

    // Verify end-to-end mask_set uses animated vertices AND livePreview.pathVertices overrides them (Appendix C #69)
    let mut mask = path["shapeItem"].clone();
    mask["transform"] = json!({ "x": 0, "y": 0, "width": 320, "height": 180, "rotation": 0 });
    let layer = json!({
        "id": "img-1",
        "type": "image",
        "trackId": "t1",
        "from": 0,
        "durationInFrames": 60,
        "label": "img",
        "mediaId": "m0",
        "sourceWidth": 320,
        "sourceHeight": 180
    });
    let make_project = |mask_val: &Json| {
        Project::from_value(&json!({
            "schemaVersion": 15,
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [
                    { "id": "t0", "name": "M1", "order": 0 },
                    { "id": "t1", "name": "V1", "order": 1 }
                ],
                "items": [mask_val, layer],
                "transitions": [],
                "keyframes": [path["keyframes"]],
                "compositions": []
            }
        }))
        .unwrap()
    };
    let proj_anim = make_project(&mask);
    let scene_anim = Scene::root(&proj_anim);
    let img = proj_anim.timeline.layer("img-1").unwrap();
    let ms_0 = mask_set(&scene_anim, img, 0).unwrap();
    let ms_20 = mask_set(&scene_anim, img, 20).unwrap();
    assert_ne!(
        ms_0.segments, ms_20.segments,
        "animated path mask outline must move between frames 0 and 20"
    );

    // Attach livePreview.pathVertices at frame 20 -> must override animated keyframes
    let live_verts = json!([
        { "position": [0.25, 0.25], "inHandle": [0, 0], "outHandle": [0, 0] },
        { "position": [0.75, 0.25], "inHandle": [0, 0], "outHandle": [0, 0] },
        { "position": [0.75, 0.75], "inHandle": [0, 0], "outHandle": [0, 0] },
        { "position": [0.25, 0.75], "inHandle": [0, 0], "outHandle": [0, 0] }
    ]);
    let mut mask_live = mask.clone();
    mask_live["livePreview"] = json!({ "pathVertices": live_verts });
    let proj_live = make_project(&mask_live);
    let scene_live = Scene::root(&proj_live);
    let ms_live = mask_set(&scene_live, proj_live.timeline.layer("img-1").unwrap(), 20).unwrap();
    // Compare against a non-animated mask with those exact committed vertices
    let mut mask_committed = mask.clone();
    mask_committed["pathVertices"] = live_verts;
    let proj_committed = Project::from_value(&json!({
        "schemaVersion": 15,
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "timeline": {
            "tracks": [
                { "id": "t0", "name": "M1", "order": 0 },
                { "id": "t1", "name": "V1", "order": 1 }
            ],
            "items": [mask_committed, layer],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }))
    .unwrap();
    let ms_committed = mask_set(
        &Scene::root(&proj_committed),
        proj_committed.timeline.layer("img-1").unwrap(),
        20,
    )
    .unwrap();
    assert_eq!(
        ms_live.segments, ms_committed.segments,
        "livePreview.pathVertices must match committed vertices exactly even when keyframes exist"
    );
    assert!(matches!(
        proj_live.timeline.mask("mask-1").unwrap().shape,
        MaskShapeKind::Path(_)
    ));
}

#[test]
fn animated_gpu_effects_and_live_preview_override_match_0_1_11() {
    let fx = fixture();
    let eff = &fx["effects"];
    let (_, kfs) = parse_item_keyframes(&eff["keyframes"]).expect("effect keyframes parse");
    let base_effects: Vec<Effect> = eff["effects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            let mut params = BTreeMap::new();
            for (k, v) in entry["effect"]["params"].as_object().unwrap() {
                params.insert(k.clone(), Param::Number(v.as_f64().unwrap()));
            }
            Effect {
                id: entry["id"].as_str().unwrap().to_owned(),
                kind: entry["effect"]["gpuEffectType"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
                params,
            }
        })
        .collect();
    for entry in eff["frames"].as_array().unwrap() {
        let frame = entry["frame"].as_f64().unwrap();
        let got = resolve_animated_effects(&base_effects, Some(&kfs), frame);
        let want = entry["effects"].as_array().unwrap();
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert_eq!(g.id, w["id"].as_str().unwrap());
            assert_eq!(g.kind, w["kind"].as_str().unwrap());
            for (k, v) in w["params"].as_object().unwrap() {
                let Param::Number(got_v) = g.params[k] else {
                    panic!("expected number param {k}");
                };
                assert_same(
                    got_v,
                    v.as_f64().unwrap(),
                    0.0,
                    &format!("{}[{k}]@{frame}", g.id),
                );
            }
        }
    }

    // Verify Timeline::effects_for evaluates animated adjustment + layer effects AND livePreview.effects overrides
    let proj = Project::from_value(&json!({
        "schemaVersion": 15,
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "timeline": {
            "tracks": [
                { "id": "t0", "name": "A1", "order": 0 },
                { "id": "t1", "name": "V1", "order": 1 }
            ],
            "items": [
                {
                    "id": "adj-1",
                    "type": "adjustment",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 60,
                    "label": "Adj",
                    "effects": [eff["effects"][0]],
                    "livePreview": {
                        "effects": [{
                            "id": "ef-1",
                            "enabled": true,
                            "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-brightness", "params": { "amount": 0.77 } }
                        }]
                    }
                },
                {
                    "id": "img-1",
                    "type": "image",
                    "trackId": "t1",
                    "from": 0,
                    "durationInFrames": 60,
                    "label": "Img",
                    "mediaId": "m0",
                    "sourceWidth": 320,
                    "sourceHeight": 180,
                    "effects": eff["effects"]
                }
            ],
            "transitions": [],
            "keyframes": [
                eff["keyframes"],
                {
                    "itemId": "adj-1",
                    "properties": [
                        { "property": "effect:gpu-brightness:ef-1:amount", "keyframes": [{ "id": "a0", "frame": 0, "value": -0.5, "easing": "linear" }] }
                    ]
                }
            ],
            "compositions": []
        }
    }))
    .unwrap();
    let img = proj.timeline.layer("img-1").unwrap();
    let resolved = proj.timeline.effects_for(img, 10);
    assert_eq!(resolved.len(), 3);
    // Adjustment layer's livePreview.effects overrides its keyframe (-0.5 -> 0.77)
    assert_eq!(resolved[0].params["amount"], Param::Number(0.77));
    // Layer's own animated brightness at frame 10 (-0.2 .. 0.4 -> 0.1)
    let Param::Number(b10) = resolved[1].params["amount"] else {
        panic!("expected number");
    };
    assert_same(b10, 0.1, 1e-12, "img-1 brightness@10");
    // Non-animatable `samples` stays at 12 (never interpolated)
    assert_eq!(resolved[2].params["samples"], Param::Number(12.0));
}
