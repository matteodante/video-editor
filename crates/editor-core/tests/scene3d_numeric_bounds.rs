#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Regression tests for Finding 12:
//! Every new 3D numeric field must be bounded to a safe `f32` range, with the exact
//! same limits in commands (which refuse out-of-range values) and in the JSON file
//! reader (which clamps to the same range and emits a warning so `as f32` can never
//! overflow to `inf` / `NaN`).

use editor_core::commands::{
    Command, ExtrusionMaterialSpec, ExtrusionSettingsSpec, Fog3dPatch, Light3dPatch,
    Scene3dSettingsPatch, Sky3dPatch,
};
use editor_core::project::{Project, SCHEMA_VERSION};
use editor_core::session::Session;
use serde_json::json;

fn base_project_json() -> String {
    json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "bounds-test",
        "name": "bounds-test",
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "media": { "glb": "cube.glb" },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
            "items": [{
                "id": "box", "type": "shape", "trackId": "t0",
                "from": 0, "durationInFrames": 30,
                "shapeType": "rectangle", "fillColor": "#ffffff",
                "transform": { "x": 0, "y": 0, "width": 80, "height": 80 },
                "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] }
            }],
            "lights": [{
                "id": "sun", "name": "Sun", "trackId": "t0",
                "from": 0, "durationInFrames": 30,
                "kind": "directional", "color": [1.0, 1.0, 1.0], "intensity": 1.0
            }],
            "transitions": [], "keyframes": [], "compositions": []
        }
    })
    .to_string()
}

fn scene_cmd(patch: Scene3dSettingsPatch) -> Command {
    Command::SetScene3dSettings {
        composition_id: None,
        patch: Box::new(patch),
    }
}

fn ext_cmd(spec: ExtrusionSettingsSpec) -> Command {
    Command::SetExtrusion {
        composition_id: None,
        item_id: "box".into(),
        extrusion: Some(Box::new(spec)),
    }
}

fn light_cmd(patch: Light3dPatch) -> Command {
    Command::UpdateLight3d {
        composition_id: None,
        light_id: "sun".into(),
        patch: Box::new(patch),
        frame: None,
        keyed: Vec::new(),
    }
}

#[test]
fn commands_refuse_f32_overflow_and_out_of_range_3d_numbers() {
    let cases: Vec<(&str, Command)> = vec![
        (
            "sky.color > max",
            scene_cmd(Scene3dSettingsPatch {
                sky: Some(Sky3dPatch {
                    color: Some([1.0e39, 0.0, 0.0]),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        ),
        (
            "sky.color < 0",
            scene_cmd(Scene3dSettingsPatch {
                sky: Some(Sky3dPatch {
                    color: Some([-0.5, 0.0, 0.0]),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        ),
        (
            "sky.topColor > max",
            scene_cmd(Scene3dSettingsPatch {
                sky: Some(Sky3dPatch {
                    top_color: Some([1.0e39, 0.0, 0.0]),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        ),
        (
            "sky.bottomColor > max",
            scene_cmd(Scene3dSettingsPatch {
                sky: Some(Sky3dPatch {
                    bottom_color: Some([1.0e39, 0.0, 0.0]),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        ),
        (
            "sky.rotationDeg > max",
            scene_cmd(Scene3dSettingsPatch {
                sky: Some(Sky3dPatch {
                    rotation_deg: Some(1.0e308),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        ),
        (
            "fog.color > max",
            scene_cmd(Scene3dSettingsPatch {
                fog: Some(Fog3dPatch {
                    color: Some([1.0e39, 0.0, 0.0]),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        ),
        (
            "fog.start > max",
            scene_cmd(Scene3dSettingsPatch {
                fog: Some(Fog3dPatch {
                    start: Some(1.0e39),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        ),
        (
            "fog.end > max",
            scene_cmd(Scene3dSettingsPatch {
                fog: Some(Fog3dPatch {
                    end: Some(1.0e39),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        ),
        (
            "fog.density > max",
            scene_cmd(Scene3dSettingsPatch {
                fog: Some(Fog3dPatch {
                    density: Some(1.0e39),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        ),
        (
            "extrusion.depth > max",
            ext_cmd(ExtrusionSettingsSpec {
                depth: Some(1.0e39),
                ..Default::default()
            }),
        ),
        (
            "extrusion.bevelDepth > max",
            ext_cmd(ExtrusionSettingsSpec {
                bevel_depth: Some(1.0e39),
                ..Default::default()
            }),
        ),
        (
            "extrusion.frontMaterial.baseColor > max",
            ext_cmd(ExtrusionSettingsSpec {
                front_material: Some(ExtrusionMaterialSpec {
                    base_color: Some([1.0e39, 0.0, 0.0, 1.0]),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        ),
        (
            "extrusion.frontMaterial.emissive > max",
            ext_cmd(ExtrusionSettingsSpec {
                front_material: Some(ExtrusionMaterialSpec {
                    emissive: Some([1.0e39, 0.0, 0.0]),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        ),
        (
            "light.color > max",
            light_cmd(Light3dPatch {
                color: Some([1.0e39, 0.0, 0.0]),
                ..Default::default()
            }),
        ),
        (
            "light.intensity > max",
            light_cmd(Light3dPatch {
                intensity: Some(1.0e39),
                ..Default::default()
            }),
        ),
        (
            "light.radius > max",
            light_cmd(Light3dPatch {
                radius: Some(1.0e39),
                ..Default::default()
            }),
        ),
        (
            "light.falloffDistance > max",
            light_cmd(Light3dPatch {
                falloff_distance: Some(1.0e39),
                ..Default::default()
            }),
        ),
        (
            "light.position > max",
            light_cmd(Light3dPatch {
                position: Some([1.0e39, 0.0, 0.0]),
                ..Default::default()
            }),
        ),
        (
            "gltf.scale > max",
            Command::AddGltfModel {
                composition_id: None,
                id: "m1".into(),
                track_id: "t0".into(),
                from: 0,
                duration_in_frames: 10,
                media_id: "glb".into(),
                scale: Some(1.0e39),
                ibl_intensity: None,
                casts_shadows: None,
                receives_shadows: None,
                position: None,
                rotation: None,
            },
        ),
        (
            "gltf.iblIntensity > max",
            Command::AddGltfModel {
                composition_id: None,
                id: "m2".into(),
                track_id: "t0".into(),
                from: 0,
                duration_in_frames: 10,
                media_id: "glb".into(),
                scale: None,
                ibl_intensity: Some(1.0e39),
                casts_shadows: None,
                receives_shadows: None,
                position: None,
                rotation: None,
            },
        ),
    ];

    for (label, cmd) in cases {
        let mut session = Session::from_json(&base_project_json(), 0).expect("open");
        let res = session.apply(cmd, Some(0));
        assert!(
            res.is_err(),
            "command for `{label}` must refuse out-of-range f32-unsafe number, but succeeded"
        );
    }
}

#[test]
fn file_reader_bounds_hostile_f32_overflows_and_warns() {
    let hostile = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "hostile-bounds",
        "name": "hostile-bounds",
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "media": { "glb": "cube.glb" },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
            "items": [
                {
                    "id": "box", "type": "shape", "trackId": "t0",
                    "from": 0, "durationInFrames": 30,
                    "shapeType": "rectangle", "fillColor": "#ffffff",
                    "transform": { "x": 0, "y": 0, "width": 80, "height": 80 },
                    "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] },
                    "extrusion": {
                        "depth": 1.0e39,
                        "bevelDepth": 1.0e39,
                        "frontMaterial": {
                            "baseColor": [1.0e39, -5.0, 0.5, 2.0],
                            "emissive": [1.0e39, -1.0, 0.0]
                        }
                    }
                },
                {
                    "id": "m0", "type": "gltf", "trackId": "t0", "mediaId": "glb",
                    "from": 0, "durationInFrames": 30,
                    "scale": 1.0e39,
                    "iblIntensity": 1.0e39,
                    "baseColorTint": [1.0e39, -1.0, 0.5, 3.0],
                    "transform": { "x": 0, "y": 0, "width": 80, "height": 80 },
                    "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] }
                }
            ],
            "lights": [{
                "id": "sun", "name": "Sun", "trackId": "t0",
                "from": 0, "durationInFrames": 30,
                "kind": "spot",
                "color": [1.0e39, -1.0, 0.5],
                "intensity": 1.0e39,
                "radius": 1.0e39,
                "falloffDistance": 1.0e39,
                "position": [1.0e39, -1.0e39, 0.0],
                "target": [1.0e39, 0.0, 0.0],
                "direction": [1.0e39, 0.0, 0.0]
            }],
            "scene3d": {
                "sky": {
                    "kind": "gradient",
                    "color": [1.0e39, -1.0, 0.2],
                    "topColor": [1.0e39, 0.0, 0.0],
                    "bottomColor": [0.0, 1.0e39, 0.0],
                    "intensity": 1.0,
                    "rotationDeg": 1.0e308
                },
                "fog": {
                    "mode": "exponential",
                    "color": [1.0e39, -1.0, 0.0],
                    "start": 1.0e39,
                    "end": 2.0e39,
                    "density": 1.0e39
                }
            },
            "transitions": [], "keyframes": [], "compositions": []
        }
    });

    let project = Project::parse(&hostile.to_string()).expect("parse hostile project");
    let s3d = project.timeline.scene_3d();
    let sky = s3d.sky.as_ref().expect("sky");
    let fog = s3d.fog.as_ref().expect("fog");
    let light = &project.timeline.lights()[0];
    let ext = project.timeline.extrusion("box").expect("extrusion");

    for v in sky
        .color
        .into_iter()
        .chain(sky.top_color)
        .chain(sky.bottom_color)
        .chain([sky.intensity, sky.rotation_deg])
        .chain(fog.color)
        .chain([fog.start, fog.end, fog.density.unwrap_or(0.0)])
        .chain(light.color)
        .chain([light.intensity, light.radius, light.falloff_distance])
        .chain(light.position)
        .chain(light.target)
        .chain(light.direction)
        .chain([ext.depth, ext.bevel_depth])
        .chain(ext.front_material.base_color)
        .chain(ext.front_material.emissive)
    {
        assert!(
            (v as f32).is_finite(),
            "parsed value {v} must stay finite in f32"
        );
    }
    assert!(sky.color[0] <= 100.0 && sky.color[1] >= 0.0);
    assert!(fog.color[0] <= 100.0 && fog.color[1] >= 0.0);
    assert!(fog.end > fog.start && (fog.end - fog.start) as f32 > 0.0);
    assert!(fog.density.unwrap() <= 100.0);
    assert!(sky.rotation_deg.abs() <= 360_000.0);
    assert!(light.intensity <= 1000.0);
    assert!(light.position[0].abs() <= 1.0e7);
    assert!(ext.depth <= 100_000.0);
    assert!(
        project.warnings.len() >= 10,
        "reader must emit warnings when clamping out-of-range fields, got {:?}",
        project.warnings
    );
}

#[test]
fn lower_bounds_survive_undo_redo_and_reload_without_clamping() {
    let model = |scale| Command::AddGltfModel {
        composition_id: None,
        id: "m1".into(),
        track_id: "t0".into(),
        from: 0,
        duration_in_frames: 10,
        media_id: "glb".into(),
        scale: Some(scale),
        ibl_intensity: None,
        casts_shadows: None,
        receives_shadows: None,
        position: None,
        rotation: None,
    };
    let mut session = Session::from_json(&base_project_json(), 0).unwrap();
    for cmd in [
        light_cmd(Light3dPatch {
            radius: Some(0.5),
            ..Default::default()
        }),
        light_cmd(Light3dPatch {
            falloff_distance: Some(0.5),
            ..Default::default()
        }),
        model(0.00001),
    ] {
        assert!(session.apply(cmd, Some(0)).is_err());
    }
    session
        .apply(
            light_cmd(Light3dPatch {
                radius: Some(1.0),
                falloff_distance: Some(1.0),
                ..Default::default()
            }),
            Some(0),
        )
        .unwrap();
    session.apply(model(0.0001), Some(1)).unwrap();
    session.undo(None).unwrap();
    session.undo(None).unwrap();
    session.redo(None).unwrap();
    session.redo(None).unwrap();
    let tl = &session.project().timeline;
    let loaded = Project::parse(&session.project().to_json().unwrap()).unwrap();
    assert_eq!(loaded.timeline.lights(), tl.lights());
    assert_eq!(
        loaded.timeline.layer("m1").unwrap().content,
        tl.layer("m1").unwrap().content
    );
}
