//! Shared fixtures for `editor-core` integration tests.
#![allow(
    dead_code,
    unused_imports,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]

use serde_json::{Value, json};

/// Builds a rich 3D timeline body (items, tracks, camera, shadow-casting spot light, sky/fog,
/// keyframes/links/expressions) used by nested-3D hashing and `visual_frame_hashes` tests.
///
/// When `sky_media_id` is `Some(id)`, the sky uses `"kind": "image"` with `mediaId: id` and
/// `scene3d.motionBlur` is included; when `None`, a `"gradient"` sky is emitted without
/// `motionBlur`.
pub fn make_3d_timeline_body(
    prefix: &str,
    from: i64,
    dur: i64,
    sky_media_id: Option<&str>,
    extra_items: Vec<Value>,
) -> Value {
    let kf_mid = dur / 2;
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

    let mut sky = json!({
        "kind": if sky_media_id.is_some() { "image" } else { "gradient" },
        "color": [0.5, 0.6, 0.7],
        "topColor": [0.1, 0.2, 0.4],
        "bottomColor": [0.1, 0.1, 0.12],
        "intensity": 1.0,
        "rotationDeg": 0.0
    });
    if let Some(media_id) = sky_media_id {
        sky.as_object_mut()
            .unwrap()
            .insert("mediaId".into(), json!(media_id));
    }

    let mut scene3d = json!({
        "linearShading": true,
        "sky": sky,
        "fog": {
            "mode": "linear",
            "color": [0.5, 0.6, 0.7],
            "start": 400.0,
            "end": 2500.0
        }
    });
    if sky_media_id.is_some() {
        scene3d.as_object_mut().unwrap().insert(
            "motionBlur".into(),
            json!({
                "shutterDegrees": 180.0,
                "shutterPhase": -90.0,
                "samples": 8,
                "previewSamples": 2,
                "accumulateDof": false
            }),
        );
    }

    json!({
        "tracks": (0..6).map(|i| json!({
            "id": format!("{prefix}-t{i}"),
            "name": format!("T{i}"),
            "kind": "video",
            "order": i,
            "visible": true,
            "muted": false,
            "solo": false,
            "volume": 0,
            "items": []
        })).collect::<Vec<_>>(),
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
        "scene3d": scene3d,
        "keyframes": [
            {
                "itemId": format!("{prefix}-cam"),
                "lanes": [{
                    "property": "z",
                    "keyframes": [
                        {"id": "ck0", "frame": 0, "value": -800.0, "easing": "linear"},
                        {"id": "ck1", "frame": kf_mid, "value": -600.0, "easing": "linear"}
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
                        {"id": "cnk1", "frame": kf_mid, "value": -120.0, "easing": "linear"}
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
                        {"id": "gpk1", "frame": kf_mid, "value": 30.0, "easing": "linear"}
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
                        {"id": "lk1", "frame": kf_mid, "value": 2.0, "easing": "linear"}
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
                        {"id": "lnk1", "frame": kf_mid, "value": 200.0, "easing": "linear"}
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
                        {"id": "pk1", "frame": kf_mid, "value": 50.0, "easing": "linear"}
                    ]
                }],
                "links": [],
                "expressions": []
            }
        ]
    })
}

/// Wraps [`make_3d_timeline_body`] as a named 640x360 @ 30fps composition object.
pub fn make_3d_comp(
    prefix: &str,
    dur: i64,
    sky_media_id: Option<&str>,
    extra_items: Vec<Value>,
) -> Value {
    let mut body = make_3d_timeline_body(prefix, 0, dur, sky_media_id, extra_items);
    let obj = body.as_object_mut().unwrap();
    obj.insert("id".into(), json!(prefix));
    obj.insert("name".into(), json!(prefix));
    obj.insert("fps".into(), json!(30));
    obj.insert("width".into(), json!(640));
    obj.insert("height".into(), json!(360));
    obj.insert("durationInFrames".into(), json!(dur));
    body
}
