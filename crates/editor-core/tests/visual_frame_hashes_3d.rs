//! Finding 4 regression tests: exhaustive `Project::visual_frame_hashes` (RAM preview cache)
//! coverage for root and arbitrarily nested 3D scenes, plus strict isolation against unrelated edits.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::{Project, SCHEMA_VERSION};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;

fn make_3d_timeline_body(
    prefix: &str,
    from: i64,
    dur: i64,
    sky_media_id: &str,
    extra_items: Vec<Value>,
) -> Value {
    let mut items = vec![
        json!({
            "id": format!("{prefix}-gp-null"),
            "type": "null",
            "trackId": format!("{prefix}-t0"),
            "from": from,
            "durationInFrames": dur,
            "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [0, 0, 0], "rotation": [0, 0, 0], "scale": [100, 100, 100]}
        }),
        json!({
            "id": format!("{prefix}-cam-null"),
            "type": "null",
            "trackId": format!("{prefix}-t0"),
            "from": from,
            "durationInFrames": dur,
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
            "from": from,
            "durationInFrames": dur,
            "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [0, -100, -100], "rotation": [0, 0, 0], "scale": [100, 100, 100]}
        }),
        json!({
            "id": format!("{prefix}-driver"),
            "type": "null",
            "trackId": format!("{prefix}-t0"),
            "from": from,
            "durationInFrames": dur,
            "transform": {"x": 25, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [25, 0, 0], "rotation": [0, 0, 0], "scale": [100, 100, 100]}
        }),
        json!({
            "id": format!("{prefix}-ext-box"),
            "type": "shape",
            "trackId": format!("{prefix}-t1"),
            "from": from,
            "durationInFrames": dur,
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
            "from": from,
            "durationInFrames": dur,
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
            "from": from,
            "durationInFrames": dur,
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
            "from": from,
            "durationInFrames": dur,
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
            "from": from,
            "durationInFrames": dur,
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
            "from": from,
            "durationInFrames": dur,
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
                "kind": "image",
                "mediaId": sky_media_id,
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
            },
            "motionBlur": {
                "shutterDegrees": 180.0,
                "shutterPhase": -90.0,
                "samples": 8,
                "previewSamples": 2,
                "accumulateDof": false
            }
        },
        "keyframes": [
            {
                "itemId": format!("{prefix}-cam"),
                "lanes": [{
                    "property": "z",
                    "keyframes": [
                        {"id": "ck0", "frame": 0, "value": -800.0, "easing": "linear"},
                        {"id": "ck1", "frame": 30, "value": -600.0, "easing": "linear"}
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
                        {"id": "cnk1", "frame": 30, "value": -120.0, "easing": "linear"}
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
                        {"id": "gpk1", "frame": 30, "value": 30.0, "easing": "linear"}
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
                        {"id": "lk1", "frame": 30, "value": 2.0, "easing": "linear"}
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
                        {"id": "lnk1", "frame": 30, "value": 200.0, "easing": "linear"}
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
                        {"id": "pk1", "frame": 30, "value": 50.0, "easing": "linear"}
                    ]
                }],
                "links": [],
                "expressions": []
            }
        ]
    })
}

fn make_3d_comp(prefix: &str, sky_media_id: &str, extra_items: Vec<Value>) -> Value {
    let mut body = make_3d_timeline_body(prefix, 0, 60, sky_media_id, extra_items);
    let obj = body.as_object_mut().unwrap();
    obj.insert("id".into(), json!(prefix));
    obj.insert("name".into(), json!(prefix));
    obj.insert("fps".into(), json!(30));
    obj.insert("width".into(), json!(640));
    obj.insert("height".into(), json!(360));
    obj.insert("durationInFrames".into(), json!(60));
    body
}

fn base_project_json() -> Value {
    let deep = make_3d_comp("deep", "sky-deep", vec![]);
    let mid = make_3d_comp(
        "mid",
        "sky-mid",
        vec![json!({
            "id": "mid-embeds-deep",
            "type": "composition",
            "trackId": "mid-t5",
            "compositionId": "deep",
            "from": 0,
            "durationInFrames": 60,
            "compositionWidth": 640,
            "compositionHeight": 360,
            "collapseTransformations": false,
            "transform": {"x": 0, "y": 0, "width": 320, "height": 180, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [0, 0, 20], "rotation": [0, 0, 0], "scale": [100, 100, 100]}
        })],
    );
    let late = make_3d_comp("late", "sky-late", vec![]);
    let unrelated = make_3d_comp("unrelated", "sky-unrelated", vec![]);

    // Root timeline has:
    // - 3D items + camera + light on frames [0, 60)
    // - nested `mid` (which embeds `deep`) on frames [0, 60)
    // - nested `late` on frames [60, 120) so edits to `late` must not invalidate [0, 60)
    // - a late camera + late light on frames [60, 120) for span-isolation tests
    let mut root_tl = make_3d_timeline_body(
        "root",
        0,
        60,
        "sky-root",
        vec![
            json!({
                "id": "root-mid",
                "type": "composition",
                "trackId": "root-t5",
                "compositionId": "mid",
                "from": 0,
                "durationInFrames": 60,
                "compositionWidth": 640,
                "compositionHeight": 360,
                "collapseTransformations": false,
                "transform": {"x": 0, "y": 0, "width": 640, "height": 360, "rotation": 0, "opacity": 1}
            }),
            json!({
                "id": "root-late",
                "type": "composition",
                "trackId": "root-t5",
                "compositionId": "late",
                "from": 60,
                "durationInFrames": 60,
                "compositionWidth": 640,
                "compositionHeight": 360,
                "collapseTransformations": false,
                "transform": {"x": 0, "y": 0, "width": 640, "height": 360, "rotation": 0, "opacity": 1}
            }),
        ],
    );
    root_tl["cameras"].as_array_mut().unwrap().push(json!({
        "id": "root-late-cam",
        "name": "Late Camera",
        "trackId": "root-t0",
        "from": 60,
        "durationInFrames": 60,
        "mode": "twoNode",
        "position": [0.0, 0.0, -700.0],
        "pointOfInterest": [0.0, 0.0, 0.0],
        "enabled": true
    }));
    root_tl["lights"].as_array_mut().unwrap().push(json!({
        "id": "root-late-light",
        "name": "Late Light",
        "trackId": "root-t0",
        "from": 60,
        "durationInFrames": 60,
        "kind": "directional",
        "color": [1.0, 1.0, 1.0],
        "intensity": 1.0,
        "direction": [0.0, 0.0, 1.0],
        "enabled": true
    }));
    root_tl
        .as_object_mut()
        .unwrap()
        .insert("compositions".into(), json!([mid, deep, late, unrelated]));

    json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "vfh-3d-test",
        "name": "VFH 3D Test",
        "metadata": {
            "width": 640,
            "height": 360,
            "fps": 30,
            "backgroundColor": "#101218"
        },
        "media": {
            "mesh-1": "/assets/cube.glb",
            "sky-root": "/assets/sky_root.png",
            "sky-mid": "/assets/sky_mid.png",
            "sky-deep": "/assets/sky_deep.png",
            "sky-late": "/assets/sky_late.png",
            "sky-unrelated": "/assets/sky_unrelated.png",
            "unused-media": "/assets/unused.png"
        },
        "timeline": root_tl
    })
}

fn default_media() -> HashMap<String, PathBuf> {
    HashMap::from([
        ("mesh-1".into(), PathBuf::from("/assets/cube.glb")),
        ("sky-root".into(), PathBuf::from("/assets/sky_root.png")),
        ("sky-mid".into(), PathBuf::from("/assets/sky_mid.png")),
        ("sky-deep".into(), PathBuf::from("/assets/sky_deep.png")),
        ("sky-late".into(), PathBuf::from("/assets/sky_late.png")),
        (
            "sky-unrelated".into(),
            PathBuf::from("/assets/sky_unrelated.png"),
        ),
        ("unused-media".into(), PathBuf::from("/assets/unused.png")),
    ])
}

fn hashes_of(val: &Value, media: &HashMap<String, PathBuf>) -> Vec<u64> {
    let project = Project::parse(&val.to_string()).expect("project parses");
    project.visual_frame_hashes((640, 360), media)
}

fn tl_mut<'a>(root: &'a mut Value, comp_id: Option<&str>) -> &'a mut Value {
    match comp_id {
        None => &mut root["timeline"],
        Some(cid) => root["timeline"]["compositions"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == cid)
            .unwrap_or_else(|| panic!("missing comp `{cid}`")),
    }
}

fn item_mut<'a>(tl: &'a mut Value, item_id: &str) -> &'a mut Value {
    tl["items"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|i| i["id"] == item_id)
        .unwrap_or_else(|| panic!("missing item `{item_id}`"))
}

fn kf_mut<'a>(tl: &'a mut Value, item_id: &str) -> &'a mut Value {
    tl["keyframes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|k| k["itemId"] == item_id)
        .unwrap_or_else(|| panic!("missing keyframes for `{item_id}`"))
}

type Mutation = (String, Box<dyn Fn(&mut Value)>);

fn build_3d_mutations(prefix: &'static str, comp: Option<&'static str>) -> Vec<Mutation> {
    let mut out: Vec<Mutation> = Vec::new();
    macro_rules! case {
        ($label:expr, $f:expr) => {
            out.push((format!("{prefix}.{}", $label), Box::new($f)));
        };
    }

    // --- Camera3D fields ---
    case!(
        "cam.position",
        move |v| tl_mut(v, comp)["cameras"][0]["position"][0] = json!(45.0)
    );
    case!("cam.pointOfInterest", move |v| tl_mut(v, comp)["cameras"]
        [0]["pointOfInterest"][1] =
        json!(30.0));
    case!("cam.orientation", move |v| tl_mut(v, comp)["cameras"][0]
        ["orientation"][1] =
        json!(12.0));
    case!(
        "cam.rotation",
        move |v| tl_mut(v, comp)["cameras"][0]["rotation"][2] = json!(15.0)
    );
    case!("cam.focalLengthMm", move |v| tl_mut(v, comp)["cameras"]
        [0]["focalLengthMm"] =
        json!(85.0));
    case!(
        "cam.filmSizeMm",
        move |v| tl_mut(v, comp)["cameras"][0]["filmSizeMm"] = json!(24.0)
    );
    case!(
        "cam.zoomPx",
        move |v| tl_mut(v, comp)["cameras"][0]["zoomPx"] = json!(1200.0)
    );
    case!(
        "cam.nearPlane",
        move |v| tl_mut(v, comp)["cameras"][0]["nearPlane"] = json!(5.0)
    );
    case!(
        "cam.farPlane",
        move |v| tl_mut(v, comp)["cameras"][0]["farPlane"] = json!(50000.0)
    );
    case!("cam.mode", move |v| tl_mut(v, comp)["cameras"][0]["mode"] =
        json!("oneNode"));
    case!(
        "cam.enabled",
        move |v| tl_mut(v, comp)["cameras"][0]["enabled"] = json!(false)
    );
    case!("cam.from", move |v| tl_mut(v, comp)["cameras"][0]["from"] =
        json!(2));
    case!("cam.durationInFrames", move |v| tl_mut(v, comp)["cameras"]
        [0]["durationInFrames"] =
        json!(50));
    case!("cam.dof.enabled", move |v| tl_mut(v, comp)["cameras"][0]
        ["dof"]["enabled"] =
        json!(true));
    case!("cam.dof.focusDistance", move |v| tl_mut(v, comp)["cameras"]
        [0]["dof"]["focusDistance"] =
        json!(650.0));
    case!("cam.dof.aperture", move |v| tl_mut(v, comp)["cameras"][0]
        ["dof"]["aperture"] =
        json!(48.0));
    case!("cam.dof.blurLevel", move |v| tl_mut(v, comp)["cameras"]
        [0]["dof"]["blurLevel"] =
        json!(1.5));
    case!(
        "cam.dof.fStop",
        move |v| tl_mut(v, comp)["cameras"][0]["dof"]["fStop"] = json!(1.4)
    );

    // --- Camera keyframes, expressions, links, parent & grandparent nulls ---
    case!("cam.keyframe", move |v| {
        let id = format!("{prefix}-cam");
        kf_mut(tl_mut(v, comp), &id)["lanes"][0]["keyframes"][1]["value"] = json!(250.0);
    });
    case!("cam.expression", move |v| {
        let id = format!("{prefix}-cam");
        kf_mut(tl_mut(v, comp), &id)["expressions"][0]["source"] = json!("-600 + time * 25");
    });
    case!("cam.link.offset", move |v| {
        let id = format!("{prefix}-cam");
        kf_mut(tl_mut(v, comp), &id)["links"][0]["timeOffsetFrames"] = json!(5.0);
    });
    case!("cam.link.source_transform", move |v| {
        let id = format!("{prefix}-driver");
        item_mut(tl_mut(v, comp), &id)["transform"]["x"] = json!(99.0);
    });
    case!("cam.parent_null.transform3d", move |v| {
        let id = format!("{prefix}-cam-null");
        item_mut(tl_mut(v, comp), &id)["transform3d"]["position"][2] = json!(-200.0);
    });
    case!("cam.parent_null.keyframe", move |v| {
        let id = format!("{prefix}-cam-null");
        kf_mut(tl_mut(v, comp), &id)["lanes"][0]["keyframes"][1]["value"] = json!(-300.0);
    });
    case!("cam.grandparent_null.keyframe", move |v| {
        let id = format!("{prefix}-gp-null");
        kf_mut(tl_mut(v, comp), &id)["lanes"][0]["keyframes"][1]["value"] = json!(75.0);
    });

    // --- Light3D fields + drivers + parent null ---
    case!(
        "light.intensity",
        move |v| tl_mut(v, comp)["lights"][0]["intensity"] = json!(3.5)
    );
    case!(
        "light.color",
        move |v| tl_mut(v, comp)["lights"][0]["color"] = json!([0.2, 0.8, 1.0])
    );
    case!("light.shadowResolution", move |v| tl_mut(v, comp)["lights"]
        [0]["shadowResolution"] =
        json!(2048));
    case!("light.shadowLightSize", move |v| tl_mut(v, comp)["lights"]
        [0]["shadowLightSize"] =
        json!(28.0));
    case!("light.shadowFitCamera", move |v| tl_mut(v, comp)["lights"]
        [0]["shadowFitCamera"] =
        json!(false));
    case!("light.keyframe", move |v| {
        let id = format!("{prefix}-light");
        kf_mut(tl_mut(v, comp), &id)["lanes"][0]["keyframes"][1]["value"] = json!(4.5);
    });
    case!("light.expression", move |v| {
        let id = format!("{prefix}-light");
        kf_mut(tl_mut(v, comp), &id)["expressions"][0]["source"] = json!("0.5 + time * 0.1");
    });
    case!("light.link.offset", move |v| {
        let id = format!("{prefix}-light");
        kf_mut(tl_mut(v, comp), &id)["links"][0]["timeOffsetFrames"] = json!(8.0);
    });
    case!("light.parent_null.transform3d", move |v| {
        let id = format!("{prefix}-light-null");
        item_mut(tl_mut(v, comp), &id)["transform3d"]["position"][1] = json!(-250.0);
    });
    case!("light.parent_null.keyframe", move |v| {
        let id = format!("{prefix}-light-null");
        kf_mut(tl_mut(v, comp), &id)["lanes"][0]["keyframes"][1]["value"] = json!(450.0);
    });

    // --- Extrusion geometry & per-face materials ---
    case!("extrusion.depth", move |v| {
        let id = format!("{prefix}-ext-box");
        item_mut(tl_mut(v, comp), &id)["extrusion"]["depth"] = json!(72.0);
    });
    case!("extrusion.direction", move |v| {
        let id = format!("{prefix}-ext-box");
        item_mut(tl_mut(v, comp), &id)["extrusion"]["direction"] = json!("back");
    });
    case!("extrusion.bevelStyle", move |v| {
        let id = format!("{prefix}-ext-box");
        item_mut(tl_mut(v, comp), &id)["extrusion"]["bevelStyle"] = json!("convex");
    });
    case!("extrusion.frontMaterial.reflection", move |v| {
        let id = format!("{prefix}-ext-box");
        item_mut(tl_mut(v, comp), &id)["extrusion"]["frontMaterial"]["reflection"] = json!(1.2);
    });
    case!("extrusion.bevelMaterial.roughness", move |v| {
        let id = format!("{prefix}-ext-box");
        item_mut(tl_mut(v, comp), &id)["extrusion"]["bevelMaterial"]["roughness"] = json!(0.8);
    });
    case!("extrusion.sideMaterial.metallic", move |v| {
        let id = format!("{prefix}-ext-box");
        item_mut(tl_mut(v, comp), &id)["extrusion"]["sideMaterial"]["metallic"] = json!(0.95);
    });

    // --- Material3D, glTF, particles null ---
    case!("material3d.roughness", move |v| {
        let id = format!("{prefix}-flat-card");
        item_mut(tl_mut(v, comp), &id)["material3d"]["roughness"] = json!(0.15);
    });
    case!("material3d.reflection", move |v| {
        let id = format!("{prefix}-flat-card");
        item_mut(tl_mut(v, comp), &id)["material3d"]["reflection"] = json!(0.9);
    });
    case!("gltf.scale", move |v| {
        let id = format!("{prefix}-gltf");
        item_mut(tl_mut(v, comp), &id)["scale"] = json!(2.5);
    });
    case!("particles_null.birthRate", move |v| {
        let id = format!("{prefix}-particles-null");
        item_mut(tl_mut(v, comp), &id)["metadata"]["particleSystem"]["birthRate"] = json!(450.0);
    });
    case!("particles_null.keyframe", move |v| {
        let id = format!("{prefix}-particles-null");
        kf_mut(tl_mut(v, comp), &id)["lanes"][0]["keyframes"][1]["value"] = json!(180.0);
    });

    // --- scene3d settings ---
    case!("scene3d.linearShading", move |v| tl_mut(v, comp)["scene3d"]
        ["linearShading"] =
        json!(false));
    case!(
        "scene3d.sky.rotationDeg",
        move |v| tl_mut(v, comp)["scene3d"]["sky"]["rotationDeg"] = json!(90.0)
    );
    case!(
        "scene3d.fog.end",
        move |v| tl_mut(v, comp)["scene3d"]["fog"]["end"] = json!(4000.0)
    );
    case!(
        "scene3d.motionBlur.samples",
        move |v| tl_mut(v, comp)["scene3d"]["motionBlur"]["samples"] = json!(16)
    );

    out
}

#[test]
fn visual_frame_hashes_cover_all_3d_inputs_in_root_and_nested_compositions() {
    let base = base_project_json();
    let media = default_media();
    let base_h = hashes_of(&base, &media);
    assert_eq!(base_h.len(), 120);

    for (prefix, comp) in [("root", None), ("mid", Some("mid")), ("deep", Some("deep"))] {
        for (label, mutate) in build_3d_mutations(prefix, comp) {
            let mut mutated = base.clone();
            mutate(&mut mutated);
            let h = hashes_of(&mutated, &media);
            assert_ne!(
                h[15], base_h[15],
                "mutating `{label}` must invalidate visual_frame_hashes[15]"
            );
        }
    }

    // Relinking resolved sky file path in effective_media must invalidate at root, mid, and deep.
    for (sky_id, expect_f15_changed, expect_f90_changed) in [
        ("sky-root", true, true),
        ("sky-mid", true, false),
        ("sky-deep", true, false),
        ("sky-late", false, true),
    ] {
        let mut relinked = media.clone();
        relinked.insert(
            sky_id.into(),
            PathBuf::from(format!("/assets/{sky_id}_v2.png")),
        );
        let h = hashes_of(&base, &relinked);
        assert_eq!(
            h[15] != base_h[15],
            expect_f15_changed,
            "sky relink `{sky_id}` frame 15 invalidation mismatch"
        );
        assert_eq!(
            h[90] != base_h[90],
            expect_f90_changed,
            "sky relink `{sky_id}` frame 90 invalidation mismatch"
        );
    }

    // Relinking glTF file path in effective_media must invalidate.
    let mut gltf_relinked = media.clone();
    gltf_relinked.insert("mesh-1".into(), PathBuf::from("/assets/cube_v2.glb"));
    assert_ne!(hashes_of(&base, &gltf_relinked)[15], base_h[15]);
}

#[test]
fn visual_frame_hashes_ignore_unrelated_compositions_and_non_overlapping_3d_edits() {
    let base = base_project_json();
    let media = default_media();
    let base_h = hashes_of(&base, &media);

    // 1. Editing an unreferenced composition must leave EVERY root frame hash unchanged.
    let mut edit_unreferenced = base.clone();
    tl_mut(&mut edit_unreferenced, Some("unrelated"))["cameras"][0]["position"][0] = json!(999.0);
    tl_mut(&mut edit_unreferenced, Some("unrelated"))["lights"][0]["intensity"] = json!(9.0);
    item_mut(
        tl_mut(&mut edit_unreferenced, Some("unrelated")),
        "unrelated-ext-box",
    )["extrusion"]["depth"] = json!(100.0);
    tl_mut(&mut edit_unreferenced, Some("unrelated"))["scene3d"]["linearShading"] = json!(false);
    assert_eq!(
        hashes_of(&edit_unreferenced, &media),
        base_h,
        "editing an unreferenced composition must not invalidate any root frame"
    );

    // 2. Relinking sky or unused media belonging only to an unreferenced composition must not invalidate.
    let mut relink_unused = media.clone();
    relink_unused.insert(
        "sky-unrelated".into(),
        PathBuf::from("/assets/sky_unrelated_v2.png"),
    );
    relink_unused.insert(
        "unused-media".into(),
        PathBuf::from("/assets/unused_v2.png"),
    );
    assert_eq!(
        hashes_of(&base, &relink_unused),
        base_h,
        "relinking unreferenced media must not invalidate any root frame"
    );

    // 3. Editing a referenced composition active only on [60, 120) must not invalidate [0, 60).
    let mut edit_late_comp = base.clone();
    tl_mut(&mut edit_late_comp, Some("late"))["cameras"][0]["focalLengthMm"] = json!(135.0);
    let h_late_comp = hashes_of(&edit_late_comp, &media);
    assert_eq!(
        h_late_comp[0..60],
        base_h[0..60],
        "editing nested comp active on [60, 120) must not invalidate [0, 60)"
    );
    assert_ne!(
        h_late_comp[60..120],
        base_h[60..120],
        "editing nested comp active on [60, 120) must invalidate [60, 120)"
    );

    // 4. Editing a root camera active only on [60, 120) must not invalidate [0, 58) (allowing motion-blur pad).
    let mut edit_late_cam = base.clone();
    edit_late_cam["timeline"]["cameras"][1]["position"][0] = json!(320.0);
    let h_late_cam = hashes_of(&edit_late_cam, &media);
    assert_eq!(
        h_late_cam[0..58],
        base_h[0..58],
        "editing root camera on [60, 120) must not invalidate unrelated early frames"
    );
    assert_ne!(
        h_late_cam[60..120],
        base_h[60..120],
        "editing root camera on [60, 120) must invalidate [60, 120)"
    );

    // 5. Editing a root light active only on [60, 120) must not invalidate [0, 58).
    let mut edit_late_light = base.clone();
    edit_late_light["timeline"]["lights"][1]["intensity"] = json!(5.0);
    let h_late_light = hashes_of(&edit_late_light, &media);
    assert_eq!(
        h_late_light[0..58],
        base_h[0..58],
        "editing root light on [60, 120) must not invalidate unrelated early frames"
    );
    assert_ne!(
        h_late_light[60..120],
        base_h[60..120],
        "editing root light on [60, 120) must invalidate [60, 120)"
    );
}
