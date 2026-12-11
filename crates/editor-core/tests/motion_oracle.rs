#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::compose::{Scene, mask_set};
use editor_core::effects::{Effect, Param, resolve_animated_effects};
use editor_core::graph::{self, Items, Node};
use editor_core::keyframes::interpolate;
use editor_core::motion::{apply_motion_layers, apply_motion_modifiers};
use editor_core::project::io::{
    parse_item_keyframes_json, parse_motion_layers_json, parse_motion_modifiers_json,
};
use editor_core::project::{MaskShapeKind, Project};
use editor_core::transforms::{ResolvedTransform, TransformOverride};
use editor_types::property::PropertyId;
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

fn to_v21_kf(entry: &Json) -> Json {
    let mut lanes = Vec::new();
    if let Some(arr) = entry.get("properties").and_then(Json::as_array) {
        lanes.extend(arr.iter().cloned());
    }
    if let Some(arr) = entry.get("vectorProperties").and_then(Json::as_array) {
        lanes.extend(arr.iter().cloned());
    }
    let mut out = json!({
        "itemId": entry.get("itemId").cloned().unwrap_or_else(|| json!("i")),
        "lanes": lanes,
    });
    if let Some(links) = entry.get("propertyLinks") {
        out["links"] = links.clone();
    }
    if let Some(exprs) = entry.get("expressions") {
        out["expressions"] = exprs.clone();
    }
    out
}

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
        flip_horizontal: false,
        flip_vertical: false,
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
        let layers = parse_motion_layers_json(&map.to_string(), name).unwrap();
        for res in case["results"].as_array().unwrap() {
            let frame = res["frame"].as_f64().unwrap();
            let mut want = read_transform(&res["transform"]);
            // D24 (XFORM-1): motion-layer scale keeps anchor proportional to new dimensions.
            want.rescale_anchor(&base, false, false, true, true);
            let got = apply_motion_layers(base, &layers, frame);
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
        let mods = parse_motion_modifiers_json(&map.to_string(), name).unwrap();
        for res in case["results"].as_array().unwrap() {
            let frame = res["frame"].as_f64().unwrap();
            let mut want = read_transform(&res["transform"]);
            // D24 (XFORM-1): BreathPulse scale keeps anchor proportional to new dimensions.
            want.rescale_anchor(&base, false, false, true, true);
            let got = apply_motion_modifiers(base, &mods, frame, fps, fw, fh);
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
        "schemaVersion": "2.1",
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
            "keyframes": [to_v21_kf(&combined["keyframes"])],
            "compositions": []
        }
    });
    let project =
        Project::parse(&project_json.to_string()).expect("project parses motion behaviors");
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
        let mut want_child = read_transform(&entry["child"]);
        // D24 (XFORM-1): centered child scaled by motion layer keeps anchor at width/2, height/2.
        want_child.anchor_x = want_child.width / 2.0;
        want_child.anchor_y = want_child.height / 2.0;
        assert_transform(got_child, want_child, 1e-9, &format!("child@{frame}"));
        let mut live_node: Node<'_> = scene.node("child-1").unwrap();
        let override_t = TransformOverride {
            x: Some(333.0),
            y: Some(-44.0),
            ..TransformOverride::default()
        };
        live_node.live = Some(&override_t);
        let got_live = graph::world_of(&scene, "child-1", live_node, frame, scene.fps);
        let mut want_live = read_transform(&entry["childLive"]);
        want_live.anchor_x = want_live.width / 2.0;
        want_live.anchor_y = want_live.height / 2.0;
        assert_transform(got_live, want_live, 1e-9, &format!("childLive@{frame}"));
    }
}

#[test]
fn animated_path_vertices_and_live_preview_override_match_0_1_11() {
    let fx = fixture();
    let path = &fx["path"];
    let (_, kfs) = parse_item_keyframes_json(&to_v21_kf(&path["keyframes"]).to_string())
        .expect("pathVertex keyframes parse");
    let base_verts = path["shapeItem"]["pathVertices"].as_array().unwrap();
    for entry in path["frames"].as_array().unwrap() {
        let frame = entry["frame"].as_f64().unwrap();
        let want_verts = entry["vertices"].as_array().unwrap();
        for (idx, (base_v, want_v)) in base_verts.iter().zip(want_verts).enumerate() {
            let check = |prop: PropertyId, base_val: f64, want_val: f64, label: &str| {
                let got = interpolate(kfs.lane(&prop), frame, base_val);
                assert_same(got, want_val, 0.0, &format!("v{idx}.{label}@{frame}"));
            };
            check(
                PropertyId::MaskVertexPositionX(idx),
                base_v["position"][0].as_f64().unwrap(),
                want_v["position"][0].as_f64().unwrap(),
                "positionX",
            );
            check(
                PropertyId::MaskVertexPositionY(idx),
                base_v["position"][1].as_f64().unwrap(),
                want_v["position"][1].as_f64().unwrap(),
                "positionY",
            );
            check(
                PropertyId::MaskVertexOutY(idx),
                base_v["outHandle"][1].as_f64().unwrap(),
                want_v["outHandle"][1].as_f64().unwrap(),
                "outY",
            );
        }
    }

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
        Project::parse(
            &json!({
                "schemaVersion": "2.1",
                "metadata": { "width": 320, "height": 180, "fps": 30 },
                "timeline": {
                    "tracks": [
                        { "id": "t0", "name": "M1", "order": 0 },
                        { "id": "t1", "name": "V1", "order": 1 }
                    ],
                    "items": [mask_val, layer],
                    "transitions": [],
                    "keyframes": [to_v21_kf(&path["keyframes"])],
                    "compositions": []
                }
            })
            .to_string(),
        )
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
    let mut mask_committed = mask.clone();
    mask_committed["pathVertices"] = live_verts;
    let proj_committed = Project::parse(
        &json!({
            "schemaVersion": "2.1",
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
        })
        .to_string(),
    )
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
    let (_, kfs) = parse_item_keyframes_json(&to_v21_kf(&eff["keyframes"]).to_string())
        .expect("effect keyframes parse");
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
                enabled: true,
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

    let proj = Project::parse(
        &json!({
            "schemaVersion": "2.1",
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
                to_v21_kf(&eff["keyframes"]),
                {
                    "itemId": "adj-1",
                    "lanes": [
                        { "property": "effect:gpu-brightness:ef-1:amount", "keyframes": [{ "id": "a0", "frame": 0, "value": -0.5, "easing": "linear" }] }
                    ]
                }
            ],
            "compositions": []
        }
    })
    .to_string(),
    )
    .unwrap();
    let img = proj.timeline.layer("img-1").unwrap();
    let resolved = proj.timeline.effects_for(img, 10);
    assert_eq!(resolved.len(), 2);
    let Param::Number(b10) = resolved[0].params["amount"] else {
        panic!("expected number");
    };
    assert_same(b10, 0.1, 1e-12, "img-1 brightness@10");
    assert_eq!(resolved[1].params["samples"], Param::Number(12.0));
    let adj = &proj.timeline.adjustments()[0];
    let adj_resolved = proj.timeline.adjustment_effects(adj, 10);
    assert_eq!(adj_resolved.len(), 1);
    assert_eq!(adj_resolved[0].params["amount"], Param::Number(0.77));
}

#[test]
fn xform1_motion_layers_and_modifiers_scale_anchor_and_pin_custom_anchor() {
    use editor_core::transforms::{FitMode, TransformProperties, place_media, resolve_transform};

    // 1. MotionAnimationLayer Multiply width/height 2x keeps default anchor centered
    let base_center = resolve_transform(
        Some(&TransformProperties {
            x: Some(0.0),
            y: Some(0.0),
            width: Some(200.0),
            height: Some(100.0),
            ..Default::default()
        }),
        (1000.0, 1000.0),
        None,
    );
    let layer_map = json!({
        "motionLayers": [{
            "enabled": true,
            "tracks": [
                { "property": "width", "blend": "multiply", "keyframes": [{ "frame": 0, "value": 2.0, "easing": "linear" }] },
                { "property": "height", "blend": "multiply", "keyframes": [{ "frame": 0, "value": 2.0, "easing": "linear" }] }
            ]
        }]
    });
    let layers = parse_motion_layers_json(&layer_map.to_string(), "xform1").unwrap();
    let scaled_center = apply_motion_layers(base_center, &layers, 0.0);
    assert!(
        (scaled_center.anchor_x - scaled_center.width / 2.0).abs() < 1e-9
            && (scaled_center.anchor_y - scaled_center.height / 2.0).abs() < 1e-9,
        "motion layer scale froze anchor: width={}, anchor_x={}",
        scaled_center.width,
        scaled_center.anchor_x
    );

    // 2. BreathPulse on custom anchor (0, 0) pins top-left corner in canvas space
    let base_tl = resolve_transform(
        Some(&TransformProperties {
            x: Some(0.0),
            y: Some(0.0),
            width: Some(200.0),
            height: Some(100.0),
            anchor_x: Some(0.0),
            anchor_y: Some(0.0),
            ..Default::default()
        }),
        (1000.0, 1000.0),
        None,
    );
    let mod_map = json!({
        "motionModifiers": [{
            "type": "breath-pulse",
            "enabled": true,
            "amplitude": 2.0,
            "frequency": 1.0,
            "phaseFrames": 0.0,
            "seed": 1.0
        }]
    });
    let mods = parse_motion_modifiers_json(&mod_map.to_string(), "xform1").unwrap();
    // At frame 7.5 of 30fps (t = 0.25s, sin(2*pi*0.25) = 1.0), BreathPulse scales up
    let pulsed = apply_motion_modifiers(base_tl, &mods, 7.5, 30.0, 1000.0, 1000.0);
    assert!(pulsed.width > base_tl.width + 1.0);
    let p0 = place_media(
        (200.0, 100.0),
        &base_tl,
        false,
        false,
        (1000.0, 1000.0),
        None,
        FitMode::Fill,
    );
    let p1 = place_media(
        (200.0, 100.0),
        &pulsed,
        false,
        false,
        (1000.0, 1000.0),
        None,
        FitMode::Fill,
    );
    let tl0 = p0.matrix.apply(p0.media_rect.x, p0.media_rect.y);
    let tl1 = p1.matrix.apply(p1.media_rect.x, p1.media_rect.y);
    assert!(
        (tl1.0 - tl0.0).abs() < 1e-9 && (tl1.1 - tl0.1).abs() < 1e-9,
        "BreathPulse dragged custom anchor (0,0): {tl0:?} -> {tl1:?}"
    );
}
