//! Finding L regression tests: exhaustive render-graph hashing of nested 3D compositions.
//!
//! Verifies that every 3D input inside a non-collapsed nested composition — 1 level deep AND
//! 2 levels deep — changes both the composition's `Output` node hash (`sub_hash`) and the root
//! output hash, while mutations in unrelated compositions never invalidate the hash.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_core::render_plan::{
    ContentHash, MediaFingerprint, RenderGraph, RenderNodeKind, compile_render_graph,
};
use serde_json::{Value, json};
use std::collections::HashMap;

fn make_3d_comp(prefix: &str, extra_items: Vec<Value>) -> Value {
    let mut items = vec![
        json!({
            "id": format!("{prefix}-gp-null"),
            "type": "null",
            "trackId": format!("{prefix}-t0"),
            "from": 0,
            "durationInFrames": 120,
            "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [0, 0, 0], "rotation": [0, 0, 0], "scale": [100, 100, 100]}
        }),
        json!({
            "id": format!("{prefix}-cam-null"),
            "type": "null",
            "trackId": format!("{prefix}-t0"),
            "from": 0,
            "durationInFrames": 120,
            "transformParent": {
                "parentItemId": format!("{prefix}-gp-null"),
                "childLocalReference": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "anchorX": 50, "anchorY": 50},
                "childWorldReference": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "anchorX": 50, "anchorY": 50}
            },
            "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [10, 0, -50], "rotation": [0, 5, 0], "scale": [100, 100, 100]}
        }),
        json!({
            "id": format!("{prefix}-light-null"),
            "type": "null",
            "trackId": format!("{prefix}-t0"),
            "from": 0,
            "durationInFrames": 120,
            "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [0, -100, -100], "rotation": [0, 0, 0], "scale": [100, 100, 100]}
        }),
        json!({
            "id": format!("{prefix}-driver"),
            "type": "null",
            "trackId": format!("{prefix}-t0"),
            "from": 0,
            "durationInFrames": 120,
            "transform": {"x": 25, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [25, 0, 0], "rotation": [0, 0, 0], "scale": [100, 100, 100]}
        }),
        json!({
            "id": format!("{prefix}-ext-box"),
            "type": "shape",
            "trackId": format!("{prefix}-t1"),
            "from": 0,
            "durationInFrames": 120,
            "shapeType": "rectangle",
            "fillColor": "#cc5533",
            "transform": {"x": 0, "y": 0, "width": 200, "height": 120, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [0, 0, 0], "rotation": [0, 15, 0], "scale": [100, 100, 100]},
            "extrusion": {
                "depth": 32.0,
                "direction": "both",
                "bevelStyle": "angular",
                "bevelDepth": 4.0,
                "bevelSegments": 4,
                "frontMaterial": {
                    "baseColor": [0.9, 0.4, 0.3, 1.0],
                    "metallic": 0.2,
                    "roughness": 0.4,
                    "emissive": [0.0, 0.0, 0.0],
                    "acceptsLights": true,
                    "castsShadows": true,
                    "receivesShadows": true,
                    "shadowStrength": 1.0,
                    "reflection": 0.2
                },
                "bevelMaterial": {
                    "baseColor": [0.8, 0.8, 0.85, 1.0],
                    "metallic": 0.3,
                    "roughness": 0.35,
                    "emissive": [0.0, 0.0, 0.0],
                    "acceptsLights": true,
                    "castsShadows": true,
                    "receivesShadows": true,
                    "shadowStrength": 1.0,
                    "reflection": 0.0
                },
                "sideMaterial": {
                    "baseColor": [0.5, 0.55, 0.6, 1.0],
                    "metallic": 0.25,
                    "roughness": 0.5,
                    "emissive": [0.0, 0.0, 0.0],
                    "acceptsLights": true,
                    "castsShadows": true,
                    "receivesShadows": true,
                    "shadowStrength": 1.0,
                    "reflection": 0.0
                }
            }
        }),
        json!({
            "id": format!("{prefix}-flat-card"),
            "type": "shape",
            "trackId": format!("{prefix}-t2"),
            "from": 0,
            "durationInFrames": 120,
            "shapeType": "rectangle",
            "fillColor": "#3366aa",
            "transform": {"x": 80, "y": 0, "width": 160, "height": 100, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [80, 0, 40], "rotation": [0, 0, 0], "scale": [100, 100, 100]},
            "material3d": {
                "acceptsLights": true,
                "receivesShadows": true,
                "shadowStrength": 0.8,
                "castsShadows": true,
                "metallic": 0.1,
                "roughness": 0.6,
                "reflection": 0.15
            }
        }),
        json!({
            "id": format!("{prefix}-gltf"),
            "type": "gltf",
            "trackId": format!("{prefix}-t3"),
            "from": 0,
            "durationInFrames": 120,
            "mediaId": "mesh-1",
            "scale": 1.0,
            "iblIntensity": 0.8,
            "castsShadows": true,
            "receivesShadows": true,
            "metallicOverride": 0.2,
            "roughnessOverride": 0.5,
            "baseColorTint": [1.0, 0.95, 0.9, 1.0],
            "transform": {"x": -90, "y": 0, "width": 120, "height": 120, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [-90, 0, 10], "rotation": [0, 0, 0], "scale": [100, 100, 100]}
        }),
        json!({
            "id": format!("{prefix}-particles-null"),
            "type": "null",
            "trackId": format!("{prefix}-t4"),
            "from": 0,
            "durationInFrames": 120,
            "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [0, 20, 0], "rotation": [0, 0, 0], "scale": [100, 100, 100]},
            "metadata": {
                "particleSystem": {
                    "birthRate": 120.0,
                    "seed": 7,
                    "emitterOrigin": [0.0, 0.0, 0.0],
                    "physics": {"gravity": [0.0, 200.0, 0.0], "drag": 0.2, "turbulenceStrength": 10.0, "turbulenceScale": 0.01, "turbulenceSpeed": 1.0}
                }
            }
        }),
    ];
    items.extend(extra_items);

    json!({
        "id": prefix,
        "name": prefix,
        "fps": 30,
        "width": 640,
        "height": 360,
        "durationInFrames": 120,
        "tracks": [
            {"id": format!("{prefix}-t0"), "name": "T0", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
            {"id": format!("{prefix}-t1"), "name": "T1", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
            {"id": format!("{prefix}-t2"), "name": "T2", "kind": "video", "order": 2, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
            {"id": format!("{prefix}-t3"), "name": "T3", "kind": "video", "order": 3, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
            {"id": format!("{prefix}-t4"), "name": "T4", "kind": "video", "order": 4, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
            {"id": format!("{prefix}-t5"), "name": "T5", "kind": "video", "order": 5, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}
        ],
        "items": items,
        "transitions": [],
        "cameras": [{
            "id": format!("{prefix}-cam"),
            "name": format!("{prefix} Camera"),
            "trackId": format!("{prefix}-t0"),
            "from": 0,
            "durationInFrames": 120,
            "mode": "twoNode",
            "position": [0.0, -20.0, -800.0],
            "pointOfInterest": [0.0, 0.0, 0.0],
            "orientation": [0.0, 0.0, 0.0],
            "rotation": [0.0, 0.0, 0.0],
            "focalLengthMm": 50.0,
            "filmSizeMm": 36.0,
            "zoomPx": null,
            "nearPlane": 1.0,
            "farPlane": 100000.0,
            "dof": {
                "enabled": false,
                "focusDistance": 800.0,
                "aperture": 24.0,
                "blurLevel": 1.0,
                "fStop": 2.8
            },
            "parentId": format!("{prefix}-cam-null"),
            "enabled": true
        }],
        "lights": [{
            "id": format!("{prefix}-light"),
            "name": format!("{prefix} Key"),
            "trackId": format!("{prefix}-t0"),
            "from": 0,
            "durationInFrames": 120,
            "kind": "spot",
            "color": [1.0, 0.95, 0.9],
            "intensity": 1.2,
            "falloff": "smooth",
            "radius": 300.0,
            "falloffDistance": 2500.0,
            "coneAngleDeg": 55.0,
            "coneFeather": 0.25,
            "castsShadows": true,
            "shadowDarkness": 0.85,
            "shadowDiffusion": 1.5,
            "shadowBias": 0.002,
            "shadowResolution": 1024,
            "shadowLightSize": 12.0,
            "shadowFitCamera": true,
            "position": [0.0, -300.0, -500.0],
            "target": [0.0, 0.0, 0.0],
            "direction": [0.0, 0.5, 0.8],
            "parentId": format!("{prefix}-light-null"),
            "enabled": true
        }],
        "scene3d": {
            "linearShading": true,
            "sky": {
                "kind": "gradient",
                "color": [0.5, 0.6, 0.7],
                "topColor": [0.1, 0.2, 0.4],
                "bottomColor": [0.1, 0.1, 0.12],
                "intensity": 1.0,
                "rotationDeg": 0.0
            },
            "fog": {
                "mode": "linear",
                "color": [0.5, 0.6, 0.7],
                "start": 400.0,
                "end": 2500.0
            }
        },
        "keyframes": [
            {
                "itemId": format!("{prefix}-cam"),
                "lanes": [{
                    "property": "z",
                    "keyframes": [
                        {"id": "ck0", "frame": 0, "value": -800.0, "easing": "linear"},
                        {"id": "ck1", "frame": 60, "value": -600.0, "easing": "linear"}
                    ]
                }],
                "links": [{
                    "targetProperty": "y",
                    "sourceItemId": format!("{prefix}-driver"),
                    "sourceProperty": "x",
                    "enabled": true,
                    "timeOffsetFrames": 0.0
                }],
                "expressions": [{
                    "type": "expression",
                    "language": "ae",
                    "targetProperty": "x",
                    "source": "10 + time * 10",
                    "enabled": true
                }]
            },
            {
                "itemId": format!("{prefix}-cam-null"),
                "lanes": [{
                    "property": "z",
                    "keyframes": [
                        {"id": "cnk0", "frame": 0, "value": -50.0, "easing": "linear"},
                        {"id": "cnk1", "frame": 60, "value": -120.0, "easing": "linear"}
                    ]
                }],
                "links": [],
                "expressions": []
            },
            {
                "itemId": format!("{prefix}-gp-null"),
                "lanes": [{
                    "property": "rotationY",
                    "keyframes": [
                        {"id": "gpk0", "frame": 0, "value": 0.0, "easing": "linear"},
                        {"id": "gpk1", "frame": 60, "value": 30.0, "easing": "linear"}
                    ]
                }],
                "links": [],
                "expressions": []
            },
            {
                "itemId": format!("{prefix}-light"),
                "lanes": [{
                    "property": "lightIntensity",
                    "keyframes": [
                        {"id": "lk0", "frame": 0, "value": 1.0, "easing": "linear"},
                        {"id": "lk1", "frame": 60, "value": 2.0, "easing": "linear"}
                    ]
                }],
                "links": [{
                    "targetProperty": "y",
                    "sourceItemId": format!("{prefix}-driver"),
                    "sourceProperty": "x",
                    "enabled": true,
                    "timeOffsetFrames": 2.0
                }],
                "expressions": [{
                    "type": "expression",
                    "language": "ae",
                    "targetProperty": "x",
                    "source": "20 + time * 15",
                    "enabled": true
                }]
            },
            {
                "itemId": format!("{prefix}-light-null"),
                "lanes": [{
                    "property": "x",
                    "keyframes": [
                        {"id": "lnk0", "frame": 0, "value": 0.0, "easing": "linear"},
                        {"id": "lnk1", "frame": 60, "value": 200.0, "easing": "linear"}
                    ]
                }],
                "links": [],
                "expressions": []
            },
            {
                "itemId": format!("{prefix}-particles-null"),
                "lanes": [{
                    "property": "x",
                    "keyframes": [
                        {"id": "pk0", "frame": 0, "value": 0.0, "easing": "linear"},
                        {"id": "pk1", "frame": 60, "value": 50.0, "easing": "linear"}
                    ]
                }],
                "links": [],
                "expressions": []
            }
        ]
    })
}

fn base_project_json() -> Value {
    let deep = make_3d_comp("deep", vec![]);
    let mid = make_3d_comp(
        "mid",
        vec![json!({
            "id": "mid-embeds-deep",
            "type": "composition",
            "trackId": "mid-t5",
            "compositionId": "deep",
            "from": 0,
            "durationInFrames": 120,
            "compositionWidth": 640,
            "compositionHeight": 360,
            "collapseTransformations": false,
            "transform": {"x": 0, "y": 0, "width": 320, "height": 180, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [0, 0, 20], "rotation": [0, 0, 0], "scale": [100, 100, 100]}
        })],
    );
    let sibling = make_3d_comp("sibling", vec![]);
    let unrelated = make_3d_comp("unrelated", vec![]);

    json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "review-l-nested-hash",
        "name": "Review L Nested Hash",
        "metadata": {
            "width": 640,
            "height": 360,
            "fps": 30,
            "backgroundColor": "#101218"
        },
        "media": {
            "mesh-1": "/assets/cube.glb"
        },
        "timeline": {
            "tracks": [
                {"id": "r0", "name": "R0", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                {"id": "r1", "name": "R1", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}
            ],
            "items": [
                {
                    "id": "root-mid",
                    "type": "composition",
                    "trackId": "r0",
                    "compositionId": "mid",
                    "from": 0,
                    "durationInFrames": 120,
                    "compositionWidth": 640,
                    "compositionHeight": 360,
                    "collapseTransformations": false,
                    "transform": {"x": 0, "y": 0, "width": 640, "height": 360, "rotation": 0, "opacity": 1}
                },
                {
                    "id": "root-sibling",
                    "type": "composition",
                    "trackId": "r1",
                    "compositionId": "sibling",
                    "from": 0,
                    "durationInFrames": 120,
                    "compositionWidth": 640,
                    "compositionHeight": 360,
                    "collapseTransformations": false,
                    "transform": {"x": 0, "y": 0, "width": 160, "height": 90, "rotation": 0, "opacity": 1}
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": [mid, deep, sibling, unrelated]
        }
    })
}

fn default_fps() -> HashMap<String, MediaFingerprint> {
    HashMap::from([(
        "mesh-1".to_string(),
        MediaFingerprint {
            path: "/assets/cube.glb".into(),
            byte_len: 1024,
            modified_unix_secs: 1_700_000_000,
            modified_nanos: 0,
        },
    )])
}

fn compile_hashes(
    val: &Value,
    fps: &HashMap<String, MediaFingerprint>,
) -> (RenderGraph, ContentHash, ContentHash, ContentHash) {
    let project = Project::parse(&val.to_string()).expect("project parses");
    let mid_tl = &project.compositions["mid"].timeline;
    let cam_kf = mid_tl.keyframes("mid-cam").expect("mid-cam keyframes");
    assert_eq!(cam_kf.lanes.len(), 1, "mid-cam lane parsed");
    assert_eq!(cam_kf.links.len(), 1, "mid-cam link parsed");
    assert_eq!(cam_kf.expressions.len(), 1, "mid-cam expression parsed");
    let light_kf = mid_tl.keyframes("mid-light").expect("mid-light keyframes");
    assert_eq!(light_kf.lanes.len(), 1, "mid-light lane parsed");
    assert_eq!(light_kf.links.len(), 1, "mid-light link parsed");
    assert_eq!(light_kf.expressions.len(), 1, "mid-light expression parsed");
    let graph = compile_render_graph(&project, 15, (640, 360), 1, false, fps).expect("graph");
    let root = graph.node(graph.root.unwrap()).unwrap().hash;
    let mid = comp_output_hash(&graph, "mid");
    let deep = comp_output_hash(&graph, "deep");
    (graph, root, mid, deep)
}

fn comp_output_hash(graph: &RenderGraph, target_comp: &str) -> ContentHash {
    graph
        .nodes
        .iter()
        .find(|n| {
            matches!(
                &n.kind,
                RenderNodeKind::Output { comp_id: Some(cid), .. } if cid == target_comp
            )
        })
        .unwrap_or_else(|| panic!("missing Output node for composition `{target_comp}`"))
        .hash
}

fn comp_mut<'a>(root: &'a mut Value, comp_id: &str) -> &'a mut Value {
    root["timeline"]["compositions"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == comp_id)
        .unwrap_or_else(|| panic!("missing comp `{comp_id}`"))
}

fn item_mut<'a>(comp: &'a mut Value, item_id: &str) -> &'a mut Value {
    comp["items"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|i| i["id"] == item_id)
        .unwrap_or_else(|| panic!("missing item `{item_id}`"))
}

fn kf_mut<'a>(comp: &'a mut Value, item_id: &str) -> &'a mut Value {
    comp["keyframes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|k| k["itemId"] == item_id)
        .unwrap_or_else(|| panic!("missing keyframes for `{item_id}`"))
}

#[test]
fn nested_3d_hash_invalidates_for_every_camera_light_extrusion_material_gltf_and_particle_input() {
    let base = base_project_json();
    let fps = default_fps();
    let (_, base_root, base_mid, base_deep) = compile_hashes(&base, &fps);

    type Mutation = (&'static str, Box<dyn Fn(&mut Value)>);

    // Every single mutation inside `mid` (1 level deep) must change BOTH `mid`'s Output hash
    // AND the root Output hash, while keeping `deep`'s Output hash untouched.
    let mid_cases: Vec<Mutation> = vec![
        // --- Camera3D base fields ---
        (
            "cam.position",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["position"][0] = json!(45.0)),
        ),
        (
            "cam.pointOfInterest",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["pointOfInterest"][1] = json!(30.0)),
        ),
        (
            "cam.orientation",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["orientation"][1] = json!(12.0)),
        ),
        (
            "cam.rotation",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["rotation"][2] = json!(15.0)),
        ),
        (
            "cam.focalLengthMm",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["focalLengthMm"] = json!(85.0)),
        ),
        (
            "cam.filmSizeMm",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["filmSizeMm"] = json!(24.0)),
        ),
        (
            "cam.zoomPx",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["zoomPx"] = json!(1200.0)),
        ),
        (
            "cam.nearPlane",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["nearPlane"] = json!(5.0)),
        ),
        (
            "cam.farPlane",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["farPlane"] = json!(50000.0)),
        ),
        (
            "cam.mode",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["mode"] = json!("oneNode")),
        ),
        (
            "cam.enabled",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["enabled"] = json!(false)),
        ),
        (
            "cam.from",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["from"] = json!(2)),
        ),
        (
            "cam.durationInFrames",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["durationInFrames"] = json!(90)),
        ),
        (
            "cam.dof.enabled",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["dof"]["enabled"] = json!(true)),
        ),
        (
            "cam.dof.focusDistance",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["dof"]["focusDistance"] = json!(650.0)),
        ),
        (
            "cam.dof.aperture",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["dof"]["aperture"] = json!(48.0)),
        ),
        (
            "cam.dof.blurLevel",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["dof"]["blurLevel"] = json!(1.5)),
        ),
        (
            "cam.dof.fStop",
            Box::new(|v| comp_mut(v, "mid")["cameras"][0]["dof"]["fStop"] = json!(1.4)),
        ),
        // --- Camera keyframes, expressions, links, parent null chain ---
        (
            "cam.keyframe",
            Box::new(|v| {
                kf_mut(comp_mut(v, "mid"), "mid-cam")["lanes"][0]["keyframes"][1]["value"] =
                    json!(250.0);
            }),
        ),
        (
            "cam.expression",
            Box::new(|v| {
                kf_mut(comp_mut(v, "mid"), "mid-cam")["expressions"][0]["source"] =
                    json!("-600 + time * 25");
            }),
        ),
        (
            "cam.link.offset",
            Box::new(|v| {
                kf_mut(comp_mut(v, "mid"), "mid-cam")["links"][0]["timeOffsetFrames"] = json!(5.0);
            }),
        ),
        (
            "cam.link.source_transform",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-driver")["transform"]["x"] = json!(99.0);
            }),
        ),
        (
            "cam.parent_null.transform3d_z",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-cam-null")["transform3d"]["position"][2] =
                    json!(-200.0);
            }),
        ),
        (
            "cam.parent_null.keyframe",
            Box::new(|v| {
                kf_mut(comp_mut(v, "mid"), "mid-cam-null")["lanes"][0]["keyframes"][1]["value"] =
                    json!(-300.0);
            }),
        ),
        (
            "cam.grandparent_null.keyframe",
            Box::new(|v| {
                kf_mut(comp_mut(v, "mid"), "mid-gp-null")["lanes"][0]["keyframes"][1]["value"] =
                    json!(75.0);
            }),
        ),
        // --- Light keyframes, expressions, links, parent null ---
        (
            "light.keyframe",
            Box::new(|v| {
                kf_mut(comp_mut(v, "mid"), "mid-light")["lanes"][0]["keyframes"][1]["value"] =
                    json!(4.5);
            }),
        ),
        (
            "light.expression",
            Box::new(|v| {
                kf_mut(comp_mut(v, "mid"), "mid-light")["expressions"][0]["source"] =
                    json!("0.5 + time * 0.1");
            }),
        ),
        (
            "light.link.offset",
            Box::new(|v| {
                kf_mut(comp_mut(v, "mid"), "mid-light")["links"][0]["timeOffsetFrames"] =
                    json!(8.0);
            }),
        ),
        (
            "light.parent_null.transform3d",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-light-null")["transform3d"]["position"][1] =
                    json!(-250.0);
            }),
        ),
        (
            "light.parent_null.keyframe",
            Box::new(|v| {
                kf_mut(comp_mut(v, "mid"), "mid-light-null")["lanes"][0]["keyframes"][1]["value"] =
                    json!(450.0);
            }),
        ),
        // --- Extrusion geometry & per-face materials ---
        (
            "extrusion.depth",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-ext-box")["extrusion"]["depth"] = json!(72.0);
            }),
        ),
        (
            "extrusion.direction",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-ext-box")["extrusion"]["direction"] =
                    json!("back");
            }),
        ),
        (
            "extrusion.bevelStyle",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-ext-box")["extrusion"]["bevelStyle"] =
                    json!("convex");
            }),
        ),
        (
            "extrusion.bevelDepth",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-ext-box")["extrusion"]["bevelDepth"] = json!(8.0);
            }),
        ),
        (
            "extrusion.bevelSegments",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-ext-box")["extrusion"]["bevelSegments"] =
                    json!(8);
            }),
        ),
        (
            "extrusion.frontMaterial.baseColor",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-ext-box")["extrusion"]["frontMaterial"]["baseColor"] =
                    json!([0.1, 0.9, 0.2, 1.0]);
            }),
        ),
        (
            "extrusion.frontMaterial.reflection",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-ext-box")["extrusion"]["frontMaterial"]["reflection"] =
                    json!(1.2);
            }),
        ),
        (
            "extrusion.bevelMaterial.roughness",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-ext-box")["extrusion"]["bevelMaterial"]["roughness"] =
                    json!(0.8);
            }),
        ),
        (
            "extrusion.sideMaterial.metallic",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-ext-box")["extrusion"]["sideMaterial"]["metallic"] =
                    json!(0.95);
            }),
        ),
        // --- LayerMaterial3D ---
        (
            "material3d.roughness",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-flat-card")["material3d"]["roughness"] =
                    json!(0.15);
            }),
        ),
        (
            "material3d.reflection",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-flat-card")["material3d"]["reflection"] =
                    json!(0.9);
            }),
        ),
        // --- glTF model settings ---
        (
            "gltf.scale",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-gltf")["scale"] = json!(2.5);
            }),
        ),
        (
            "gltf.roughnessOverride",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-gltf")["roughnessOverride"] = json!(0.9);
            }),
        ),
        // --- Particle emitter on a Null layer (metadata + transform + keyframe) ---
        (
            "particles_null.birthRate",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-particles-null")["metadata"]["particleSystem"]
                    ["birthRate"] = json!(450.0);
            }),
        ),
        (
            "particles_null.transform3d",
            Box::new(|v| {
                item_mut(comp_mut(v, "mid"), "mid-particles-null")["transform3d"]["position"][2] =
                    json!(120.0);
            }),
        ),
        (
            "particles_null.keyframe",
            Box::new(|v| {
                kf_mut(comp_mut(v, "mid"), "mid-particles-null")["lanes"][0]["keyframes"][1]["value"] =
                    json!(180.0);
            }),
        ),
    ];

    for (label, mutate) in &mid_cases {
        let mut mutated = base.clone();
        mutate(&mut mutated);
        let (_, root_h, mid_h, deep_h) = compile_hashes(&mutated, &fps);
        assert_ne!(
            mid_h, base_mid,
            "mutating `mid` {label} must change `mid`'s Output hash"
        );
        assert_ne!(
            root_h, base_root,
            "mutating `mid` {label} must propagate to root Output hash"
        );
        assert_eq!(
            deep_h, base_deep,
            "mutating `mid` {label} must not invalidate child `deep`'s Output hash"
        );
    }

    // glTF media file fingerprint change must also invalidate `mid` and `deep`.
    let mut fps_changed = fps.clone();
    fps_changed.get_mut("mesh-1").unwrap().byte_len = 2048;
    let (_, fp_root, fp_mid, fp_deep) = compile_hashes(&base, &fps_changed);
    assert_ne!(
        fp_mid, base_mid,
        "glTF fingerprint edit must invalidate mid"
    );
    assert_ne!(
        fp_deep, base_deep,
        "glTF fingerprint edit must invalidate deep"
    );
    assert_ne!(
        fp_root, base_root,
        "glTF fingerprint edit must invalidate root"
    );

    // --- Two levels deep (`root -> mid -> deep`) ---
    let deep_cases: Vec<Mutation> = vec![
        (
            "deep.cam.position",
            Box::new(|v| comp_mut(v, "deep")["cameras"][0]["position"][2] = json!(-1200.0)),
        ),
        (
            "deep.cam.focalLengthMm",
            Box::new(|v| comp_mut(v, "deep")["cameras"][0]["focalLengthMm"] = json!(35.0)),
        ),
        (
            "deep.cam.dof.enabled",
            Box::new(|v| comp_mut(v, "deep")["cameras"][0]["dof"]["enabled"] = json!(true)),
        ),
        (
            "deep.cam.keyframe",
            Box::new(|v| {
                kf_mut(comp_mut(v, "deep"), "deep-cam")["lanes"][0]["keyframes"][1]["value"] =
                    json!(190.0);
            }),
        ),
        (
            "deep.cam.parent_null.keyframe",
            Box::new(|v| {
                kf_mut(comp_mut(v, "deep"), "deep-cam-null")["lanes"][0]["keyframes"][1]["value"] =
                    json!(-240.0);
            }),
        ),
        (
            "deep.cam.expression",
            Box::new(|v| {
                kf_mut(comp_mut(v, "deep"), "deep-cam")["expressions"][0]["source"] =
                    json!("-750 + time * 40");
            }),
        ),
        (
            "deep.light.keyframe",
            Box::new(|v| {
                kf_mut(comp_mut(v, "deep"), "deep-light")["lanes"][0]["keyframes"][1]["value"] =
                    json!(3.5);
            }),
        ),
        (
            "deep.light.parent_null.keyframe",
            Box::new(|v| {
                kf_mut(comp_mut(v, "deep"), "deep-light-null")["lanes"][0]["keyframes"][1]["value"] =
                    json!(330.0);
            }),
        ),
        (
            "deep.extrusion.depth",
            Box::new(|v| {
                item_mut(comp_mut(v, "deep"), "deep-ext-box")["extrusion"]["depth"] = json!(80.0);
            }),
        ),
        (
            "deep.extrusion.direction",
            Box::new(|v| {
                item_mut(comp_mut(v, "deep"), "deep-ext-box")["extrusion"]["direction"] =
                    json!("front");
            }),
        ),
        (
            "deep.extrusion.frontMaterial",
            Box::new(|v| {
                item_mut(comp_mut(v, "deep"), "deep-ext-box")["extrusion"]["frontMaterial"]["roughness"] =
                    json!(0.9);
            }),
        ),
        (
            "deep.particles_null.birthRate",
            Box::new(|v| {
                item_mut(comp_mut(v, "deep"), "deep-particles-null")["metadata"]["particleSystem"]
                    ["birthRate"] = json!(999.0);
            }),
        ),
    ];

    for (label, mutate) in &deep_cases {
        let mut mutated = base.clone();
        mutate(&mut mutated);
        let (_, root_h, mid_h, deep_h) = compile_hashes(&mutated, &fps);
        assert_ne!(
            deep_h, base_deep,
            "mutating 2-level nested `{label}` must change `deep`'s Output hash"
        );
        assert_ne!(
            mid_h, base_mid,
            "mutating 2-level nested `{label}` must propagate to `mid`'s Output hash"
        );
        assert_ne!(
            root_h, base_root,
            "mutating 2-level nested `{label}` must propagate to root Output hash"
        );
    }
}

#[test]
fn unrelated_composition_changes_never_invalidate_nested_3d_hashes() {
    let base = base_project_json();
    let fps = default_fps();
    let (_, base_root, base_mid, base_deep) = compile_hashes(&base, &fps);

    // Editing an unreferenced composition must leave root, mid, and deep byte-identical.
    let mut edit_unrelated = base.clone();
    comp_mut(&mut edit_unrelated, "unrelated")["cameras"][0]["position"][0] = json!(500.0);
    comp_mut(&mut edit_unrelated, "unrelated")["lights"][0]["intensity"] = json!(9.0);
    item_mut(
        comp_mut(&mut edit_unrelated, "unrelated"),
        "unrelated-ext-box",
    )["extrusion"]["depth"] = json!(100.0);
    comp_mut(&mut edit_unrelated, "unrelated")["scene3d"]["linearShading"] = json!(false);
    let (_, root_u, mid_u, deep_u) = compile_hashes(&edit_unrelated, &fps);
    assert_eq!(root_u, base_root);
    assert_eq!(mid_u, base_mid);
    assert_eq!(deep_u, base_deep);

    // Editing a referenced sibling composition must leave `mid` and `deep` byte-identical.
    let mut edit_sibling = base.clone();
    comp_mut(&mut edit_sibling, "sibling")["cameras"][0]["focalLengthMm"] = json!(120.0);
    comp_mut(&mut edit_sibling, "sibling")["lights"][0]["intensity"] = json!(5.0);
    item_mut(comp_mut(&mut edit_sibling, "sibling"), "sibling-ext-box")["extrusion"]["depth"] =
        json!(95.0);
    let (_, root_s, mid_s, deep_s) = compile_hashes(&edit_sibling, &fps);
    assert_ne!(root_s, base_root, "sibling edit changes root output");
    assert_eq!(mid_s, base_mid, "sibling edit must not invalidate `mid`");
    assert_eq!(deep_s, base_deep, "sibling edit must not invalidate `deep`");
}
