#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::compose::Scene;
use editor_core::project::{Project, SCHEMA_VERSION};
use editor_core::scene3d::resolve_layer_transform_3d;

fn parse(json: &str) -> Project {
    Project::parse(json).unwrap_or_else(|e| panic!("parse failed: {}", e.0))
}

#[test]
fn resolve_layer_transform_3d_honors_links_expressions_motion_and_live_over_nonzero_t3() {
    // 1. Expression on `x`, `y`, `rotation` must override non-zero `transform3d.position/rotation`.
    let expr_proj = parse(&format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 640, "height": 360, "fps": 30}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true}}],
                "items": [{{
                    "id": "a", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "shapeType": "rectangle", "fillColor": "#ff0000",
                    "transform": {{"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1}},
                    "transform3d": {{"is3d": true, "position": [250, -120, 40], "rotation": [0, 0, 45]}}
                }}],
                "transitions": [],
                "keyframes": [{{
                    "itemId": "a",
                    "lanes": [],
                    "links": [],
                    "expressions": [
                        {{"type": "expression", "targetProperty": "x", "source": "245", "enabled": true, "language": "ae"}},
                        {{"type": "expression", "targetProperty": "y", "source": "240", "enabled": true, "language": "ae"}},
                        {{"type": "expression", "targetProperty": "rotation", "source": "15", "enabled": true, "language": "ae"}}
                    ]
                }}]
            }}
        }}"##
    ));
    let scene = Scene::root(&expr_proj);
    let layer = expr_proj.timeline.layer("a").expect("layer a");
    let resolved = resolve_layer_transform_3d(&scene, layer, 5);
    assert!(
        (resolved.position.x - (-75.0)).abs() < 1e-3,
        "expression on x must override non-zero t3.position[0], got {}",
        resolved.position.x
    );
    assert!(
        (resolved.position.y - 60.0).abs() < 1e-3,
        "expression on y must override non-zero t3.position[1], got {}",
        resolved.position.y
    );
    assert!(
        (resolved.position.z - 40.0).abs() < 1e-3,
        "z should remain 40, got {}",
        resolved.position.z
    );
    assert!(
        (resolved.rotation_deg.z - 15.0).abs() < 1e-3,
        "expression on rotation must override non-zero t3.rotation[2], got {}",
        resolved.rotation_deg.z
    );

    // 2. Property link on `x` must override non-zero `transform3d.position[0]`.
    let link_proj = parse(&format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 640, "height": 360, "fps": 30}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true}}],
                "items": [
                    {{
                        "id": "driver", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 30,
                        "shapeType": "rectangle", "fillColor": "#00ff00",
                        "transform": {{"x": 135, "y": 0, "width": 50, "height": 50, "rotation": 0, "opacity": 1}}
                    }},
                    {{
                        "id": "driven", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 30,
                        "shapeType": "rectangle", "fillColor": "#ff0000",
                        "transform": {{"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1}},
                        "transform3d": {{"is3d": true, "position": [-300, 0, 0]}}
                    }}
                ],
                "transitions": [],
                "keyframes": [{{
                    "itemId": "driven",
                    "lanes": [],
                    "links": [{{"type": "link", "targetProperty": "x", "sourceItemId": "driver", "sourceProperty": "x", "enabled": true, "timeOffsetFrames": 0}}],
                    "expressions": []
                }}]
            }}
        }}"##
    ));
    let scene = Scene::root(&link_proj);
    let driven = link_proj.timeline.layer("driven").expect("driven");
    let resolved = resolve_layer_transform_3d(&scene, driven, 5);
    assert!(
        (resolved.position.x - 135.0).abs() < 1e-3,
        "link on x must override non-zero t3.position[0], got {}",
        resolved.position.x
    );

    // 3. Live transform override must override non-zero `transform3d.position/rotation`.
    let live_proj = parse(&format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 640, "height": 360, "fps": 30}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true}}],
                "items": [{{
                    "id": "a", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "shapeType": "rectangle", "fillColor": "#ff0000",
                    "transform": {{"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1}},
                    "transform3d": {{"is3d": true, "position": [200, -50, 10], "rotation": [0, 0, 30]}},
                    "livePreview": {{"transform": {{"x": -42, "y": 88, "rotation": -12}}}}
                }}],
                "transitions": [],
                "keyframes": []
            }}
        }}"##
    ));
    let scene = Scene::root(&live_proj);
    let layer = live_proj.timeline.layer("a").expect("layer a");
    let resolved = resolve_layer_transform_3d(&scene, layer, 5);
    assert!(
        (resolved.position.x - (-42.0)).abs() < 1e-3,
        "live x must override non-zero t3.position[0], got {}",
        resolved.position.x
    );
    assert!(
        (resolved.position.y - 88.0).abs() < 1e-3,
        "live y must override non-zero t3.position[1], got {}",
        resolved.position.y
    );
    assert!(
        (resolved.rotation_deg.z - (-12.0)).abs() < 1e-3,
        "live rotation must override non-zero t3.rotation[2], got {}",
        resolved.rotation_deg.z
    );

    // 4. Motion layer must still apply on top of non-zero `transform3d.position`.
    let motion_proj = parse(&format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 640, "height": 360, "fps": 30}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true}}],
                "items": [{{
                    "id": "a", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "shapeType": "rectangle", "fillColor": "#ff0000",
                    "transform": {{"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1}},
                    "transform3d": {{"is3d": true, "position": [100, 0, 0]}},
                    "motionLayers": [{{
                        "id": "ml-1",
                        "name": "Slide",
                        "enabled": true,
                        "tracks": [{{
                            "property": "x",
                            "blend": "add",
                            "keyframes": [{{"frame": 0, "value": 35.0, "easing": "linear"}}]
                        }}]
                    }}]
                }}],
                "transitions": [],
                "keyframes": []
            }}
        }}"##
    ));
    let scene = Scene::root(&motion_proj);
    let layer = motion_proj.timeline.layer("a").expect("layer a");
    let resolved = resolve_layer_transform_3d(&scene, layer, 5);
    assert!(
        (resolved.position.x - 135.0).abs() < 1e-3,
        "additive motion layer (+35) must displace non-zero t3.position[0]=100 to 135, got {}",
        resolved.position.x
    );
}
