use super::*;
use crate::interchange::imported_project_to_json;
use crate::project::types::{CameraNodeMode, Content, Light3DKind, MaskBooleanMode};
use crate::session::Session;
use std::path::Path;

const FULL_AE_BRIDGE_FIXTURE: &str = r##"{
    "aeBridgeVersion": "1.0",
    "afterEffectsVersion": "25.2.0",
    "projectName": "Hero_Title_3D.aep",
    "activeCompId": "comp-1",
    "compositions": [
        {
            "id": "comp-2",
            "name": "Nested Badge",
            "width": 640,
            "height": 360,
            "fps": 30,
            "duration": 4.0,
            "backgroundColor": [0.05, 0.05, 0.08],
            "markers": [],
            "layers": [
                {
                    "id": "comp-2-layer-1",
                    "index": 1,
                    "name": "Badge Shape",
                    "kind": "shape",
                    "enabled": true,
                    "threeDLayer": true,
                    "inPoint": 0.0,
                    "outPoint": 4.0,
                    "startTime": 0.0,
                    "stretch": 100.0,
                    "shape": {
                        "shapeKind": "rectangle",
                        "size": [400, 120],
                        "cornerRadius": 16,
                        "fillColor": [0.15, 0.55, 0.95],
                        "strokeColor": [1.0, 1.0, 1.0],
                        "strokeWidth": 4
                    },
                    "transform": {
                        "position": { "value": [320, 180, 0] },
                        "scale": { "value": [100, 100, 100] },
                        "opacity": { "value": 100 }
                    }
                }
            ]
        },
        {
            "id": "comp-1",
            "name": "Main 3D Comp",
            "width": 1920,
            "height": 1080,
            "fps": 30,
            "duration": 5.0,
            "backgroundColor": [0.02, 0.03, 0.05],
            "markers": [
                { "time": 1.0, "duration": 0.5, "comment": "Beat Drop" }
            ],
            "layers": [
                {
                    "id": "cam-1",
                    "index": 1,
                    "name": "Main 2-Node Camera",
                    "kind": "camera",
                    "enabled": true,
                    "threeDLayer": true,
                    "inPoint": 0.0,
                    "outPoint": 5.0,
                    "transform": {
                        "position": {
                            "value": [960, 540, -1800],
                            "keyframes": [
                                { "time": 0.0, "value": [960, 540, -2200], "inType": "bezier", "outType": "bezier", "outEase": [{ "speed": 0, "influence": 40 }], "inEase": [{ "speed": 0, "influence": 40 }] },
                                { "time": 2.0, "value": [960, 540, -1400], "inType": "bezier", "outType": "linear", "inEase": [{ "speed": 0, "influence": 60 }] }
                            ]
                        },
                        "orientation": { "value": [0, 0, 0] }
                    },
                    "camera": {
                        "mode": "twoNode",
                        "pointOfInterest": { "value": [960, 540, 0] },
                        "zoom": { "value": 2666.6667 },
                        "depthOfField": { "value": true },
                        "focusDistance": { "value": 1800 },
                        "aperture": { "value": 45 },
                        "blurLevel": { "value": 100 },
                        "filmSizeMm": 36.0
                    }
                },
                {
                    "id": "light-1",
                    "index": 2,
                    "name": "Key Spotlight",
                    "kind": "light",
                    "enabled": true,
                    "threeDLayer": true,
                    "inPoint": 0.0,
                    "outPoint": 5.0,
                    "transform": {
                        "position": { "value": [1260, 140, -900] }
                    },
                    "light": {
                        "lightType": "spot",
                        "pointOfInterest": { "value": [960, 540, 0] },
                        "intensity": { "value": 140 },
                        "color": { "value": [1.0, 0.92, 0.84] },
                        "coneAngle": { "value": 48 },
                        "coneFeather": { "value": 35 },
                        "falloff": { "value": 2 },
                        "radius": { "value": 400 },
                        "falloffDistance": { "value": 2800 },
                        "castsShadows": { "value": true },
                        "shadowDarkness": { "value": 85 },
                        "shadowDiffusion": { "value": 2.0 }
                    }
                },
                {
                    "id": "null-rig",
                    "index": 3,
                    "name": "Master 3D Null",
                    "kind": "null",
                    "enabled": true,
                    "threeDLayer": true,
                    "inPoint": 0.0,
                    "outPoint": 5.0,
                    "transform": {
                        "position": { "value": [960, 540, 0] },
                        "scale": { "value": [100, 100, 100] },
                        "yRotation": { "value": 12 }
                    },
                    "expressionControls": [
                        {
                            "name": "Pulse Amount",
                            "kind": "slider",
                            "enabled": true,
                            "property": { "value": 25.0 }
                        }
                    ]
                },
                {
                    "id": "title-text",
                    "index": 4,
                    "name": "Hero Title",
                    "kind": "text",
                    "enabled": true,
                    "threeDLayer": true,
                    "parentIndex": 3,
                    "inPoint": 0.0,
                    "outPoint": 5.0,
                    "transform": {
                        "position": {
                            "value": [960, 480, -120],
                            "expression": "wiggle(2, 15)",
                            "expressionEnabled": true
                        },
                        "opacity": {
                            "value": 100,
                            "keyframes": [
                                { "time": 0.0, "value": 0, "inType": "linear", "outType": "bezier", "outEase": [{ "speed": 0, "influence": 50 }] },
                                { "time": 0.5, "value": 100, "inType": "bezier", "outType": "hold", "inEase": [{ "speed": 0, "influence": 50 }] }
                            ]
                        }
                    },
                    "text": {
                        "sourceText": {
                            "text": "CINEMATIC BRIDGE",
                            "font": "Inter",
                            "fontSize": 96,
                            "fillColor": [1.0, 1.0, 1.0],
                            "strokeColor": [0.1, 0.1, 0.2],
                            "strokeWidth": 3,
                            "justification": "center",
                            "tracking": 40
                        },
                        "animators": [
                            {
                                "name": "Fade Up",
                                "enabled": true,
                                "properties": {
                                    "position": { "value": [0, 30] },
                                    "opacity": { "value": 0 }
                                },
                                "selectors": [
                                    {
                                        "start": { "value": 0 },
                                        "end": { "value": 100 },
                                        "offset": { "value": 0 },
                                        "units": "percent",
                                        "basedOn": "characters",
                                        "shape": "rampUp",
                                        "smoothness": 100
                                    }
                                ]
                            }
                        ]
                    },
                    "effects": [
                        {
                            "name": "Trapcode Particular",
                            "matchName": "tc Particular",
                            "enabled": true,
                            "isExpressionControl": false
                        },
                        {
                            "name": "Optical Flares",
                            "matchName": "VIDEOCOPILOT OpticalFlares",
                            "enabled": true,
                            "isExpressionControl": false
                        }
                    ]
                },
                {
                    "id": "precomp-badge",
                    "index": 5,
                    "name": "Badge Precomp",
                    "kind": "precomp",
                    "enabled": true,
                    "threeDLayer": true,
                    "collapseTransformations": true,
                    "inPoint": 0.5,
                    "outPoint": 4.5,
                    "startTime": 0.5,
                    "stretch": 100.0,
                    "source": { "precompId": "comp-2", "width": 640, "height": 360 },
                    "transform": {
                        "position": { "value": [960, 720, 50] },
                        "scale": { "value": [100, 100, 100] },
                        "opacity": { "value": 100 }
                    }
                },
                {
                    "id": "plate-video",
                    "index": 6,
                    "name": "Background Plate",
                    "kind": "av",
                    "enabled": true,
                    "threeDLayer": false,
                    "inPoint": 0.0,
                    "outPoint": 5.0,
                    "startTime": 0.0,
                    "stretch": 100.0,
                    "source": {
                        "footagePath": "/Volumes/SSD/clip0.mp4",
                        "isStill": false,
                        "width": 1920,
                        "height": 1080
                    },
                    "transform": {
                        "position": { "value": [960, 540] },
                        "scale": { "value": [100, 100] },
                        "opacity": { "value": 100 }
                    },
                    "masks": [
                        {
                            "name": "Vignette Mask",
                            "mode": "subtract",
                            "inverted": false,
                            "path": {
                                "vertices": [[192, 108], [1728, 108], [1728, 972], [192, 972]],
                                "inTangents": [[0, 0], [0, 0], [0, 0], [0, 0]],
                                "outTangents": [[0, 0], [0, 0], [0, 0], [0, 0]],
                                "closed": true
                            },
                            "opacity": { "value": 90 },
                            "feather": { "value": 24 },
                            "expansion": { "value": -12 }
                        }
                    ]
                },
                {
                    "id": "grade-adj",
                    "index": 7,
                    "name": "Master Grade",
                    "kind": "adjustment",
                    "enabled": true,
                    "inPoint": 0.0,
                    "outPoint": 5.0,
                    "effects": [
                        {
                            "name": "Magic Bullet Looks",
                            "matchName": "MBLooks3",
                            "enabled": true,
                            "isExpressionControl": false
                        }
                    ]
                }
            ]
        }
    ],
    "unsupportedEffects": []
}"##;

#[test]
fn ae_bridge_imports_full_3d_comp_and_roundtrips_through_session() {
    let out = import_ae_bridge_json(FULL_AE_BRIDGE_FIXTURE, &InterchangeOptions::default())
        .expect("import AE bridge fixture");

    let r = &out.report;
    assert_eq!(r.compositions_imported, 2);
    assert_eq!(r.cameras_imported, 1);
    assert_eq!(r.lights_imported, 1);
    assert_eq!(r.null_layers, 1);
    assert_eq!(r.text_layers, 1);
    assert_eq!(r.shape_layers, 1);
    assert_eq!(r.adjustment_layers, 1);
    assert_eq!(r.masks_imported, 1);
    assert_eq!(r.expression_controls_imported, 1);
    assert_eq!(r.expressions_imported, 1);
    assert!(r.keyframes_imported >= 8);
    assert_eq!(r.unsupported_effects.len(), 3);
    assert!(
        r.unsupported_effects
            .iter()
            .any(|e| e.match_name == "tc Particular")
    );
    assert!(
        r.unsupported_effects
            .iter()
            .any(|e| e.match_name == "VIDEOCOPILOT OpticalFlares")
    );
    assert!(
        r.unsupported_effects
            .iter()
            .any(|e| e.match_name == "MBLooks3")
    );

    let proj = &out.imported.project;
    assert_eq!(proj.width, 1920);
    assert_eq!(proj.height, 1080);
    assert_eq!(proj.fps, 30.0);
    assert_eq!(proj.timeline.cameras.len(), 1);
    assert_eq!(proj.timeline.cameras[0].mode, CameraNodeMode::TwoNode);
    assert!(proj.timeline.cameras[0].dof.enabled);
    assert_eq!(proj.timeline.lights.len(), 1);
    assert_eq!(proj.timeline.lights[0].kind, Light3DKind::Spot);
    assert!(proj.timeline.lights[0].casts_shadows);
    assert_eq!(proj.timeline.masks.len(), 1);
    assert_eq!(
        proj.timeline.masks[0].boolean_mode,
        MaskBooleanMode::Subtract
    );
    assert!((proj.timeline.masks[0].expansion - (-12.0)).abs() < 1e-6);
    assert!(proj.compositions.contains_key("comp-2"));
    assert!(
        proj.timeline
            .layers
            .iter()
            .any(|l| l.id == "precomp-badge" && l.collapse_transformations)
    );
    assert!(proj.timeline.layers.iter().any(|l| l.id == "title-text"
        && l.parent.as_ref().and_then(|b| b.parent.as_deref()) == Some("null-rig")));
    assert_eq!(out.imported.markers.len(), 1);
    assert_eq!(out.imported.markers[0].frame, 30);

    let json_21 = imported_project_to_json(&out.imported, InterchangeFormat::AeBridge)
        .expect("serialize schema 2.1 JSON");
    let reparsed = Project::parse(&json_21).expect("Project::parse canonical 2.1");
    assert_eq!(reparsed.timeline.cameras.len(), 1);
    assert_eq!(reparsed.timeline.lights.len(), 1);
    assert_eq!(reparsed.timeline.masks.len(), 1);
    assert!(reparsed.compositions.contains_key("comp-2"));

    let session = Session::from_json(&json_21, 0).expect("Session::from_json canonical 2.1");
    assert_eq!(session.project().width, 1920);
    assert_eq!(session.project().timeline.cameras.len(), 1);
    assert_eq!(session.project().timeline.lights.len(), 1);
}

#[test]
fn ae_bridge_malformed_and_adversarial_inputs_never_panic() {
    let opts = InterchangeOptions::default();
    let samples = [
        "",
        "{}",
        "null",
        "[]",
        r#"{"aeBridgeVersion":"9.9","compositions":[]}"#,
        r#"{"aeBridgeVersion":"1.0","compositions":[]}"#,
        r#"{"aeBridgeVersion":"1.0","compositions":[{"id":"c1","width":0,"height":0,"fps":-5,"duration":-1,"layers":[{"kind":"camera","camera":{"mode":"unknown","zoom":{"value":"nan"}}},{"kind":"light","light":{"lightType":"laser","intensity":{"value":1e308}}},{"kind":"text","text":{"sourceText":{"text":"hi","expression":"((( broken syntax","expressionEnabled":true}}},{"kind":"av","masks":[{"mode":"add","path":{"vertices":[[1],[1,2,3]]}}]}]}]}"#,
    ];
    for sample in samples {
        let _ = import_ae_bridge_json(sample, &opts);
    }
    for cut in (0..FULL_AE_BRIDGE_FIXTURE.len()).step_by(37) {
        if FULL_AE_BRIDGE_FIXTURE.is_char_boundary(cut) {
            let _ = import_ae_bridge_json(&FULL_AE_BRIDGE_FIXTURE[..cut], &opts);
        }
    }
}

#[test]
fn data35_ae_bridge_reverse_3d_anchor_negative_inpoint_audio_and_from_path() {
    assert_eq!(
        InterchangeFormat::from_path(Path::new("/tmp/my_comp.aebridge.json")),
        Some(InterchangeFormat::AeBridge)
    );
    assert_eq!(
        InterchangeFormat::from_path(Path::new("C:\\exports\\Scene.AEBRIDGE.JSON")),
        Some(InterchangeFormat::AeBridge)
    );
    assert_eq!(InterchangeFormat::from_path(Path::new("plain.json")), None);

    let doc = r#"{
        "aeBridgeVersion": "1.0",
        "afterEffectsVersion": "25.0",
        "projectName": "DATA35.aep",
        "activeCompId": "c1",
        "compositions": [{
            "id": "c1",
            "name": "Main",
            "width": 1920,
            "height": 1080,
            "fps": 30,
            "duration": 5.0,
            "layers": [
                {
                    "id": "vid-rev",
                    "index": 1,
                    "name": "Reversed Clip",
                    "kind": "av",
                    "enabled": true,
                    "threeDLayer": true,
                    "inPoint": -1.0,
                    "outPoint": 2.0,
                    "startTime": -2.0,
                    "stretch": -50.0,
                    "source": {
                        "footagePath": "/Volumes/SSD/action.mp4",
                        "isStill": false,
                        "width": 800,
                        "height": 600
                    },
                    "transform": {
                        "anchorPoint": { "value": [400, 300, 12] },
                        "position": { "value": [960, 540, 0] },
                        "scale": { "value": [100, 100, 100] }
                    }
                },
                {
                    "id": "vid-3d-offset",
                    "index": 2,
                    "name": "OffCenter3D",
                    "kind": "av",
                    "enabled": true,
                    "threeDLayer": true,
                    "inPoint": 0.0,
                    "outPoint": 2.0,
                    "startTime": 0.0,
                    "stretch": 100.0,
                    "source": {
                        "footagePath": "/Volumes/SSD/still.png",
                        "isStill": true,
                        "width": 400,
                        "height": 200
                    },
                    "transform": {
                        "anchorPoint": { "value": [100, 50, -5] }
                    }
                },
                {
                    "id": "aud-1",
                    "index": 3,
                    "name": "Music Bed",
                    "kind": "av",
                    "enabled": true,
                    "inPoint": 1.0,
                    "outPoint": 4.0,
                    "startTime": 0.0,
                    "stretch": 50.0,
                    "source": {
                        "footagePath": "/Volumes/SSD/music.wav",
                        "isStill": false,
                        "width": 0,
                        "height": 0
                    }
                }
            ]
        }]
    }"#;

    let out =
        import_ae_bridge_json(doc, &InterchangeOptions::default()).expect("import data35 fixture");

    assert!(
        out.report
            .warnings
            .iter()
            .any(|w| w.code == "unsupported_ae_reverse_stretch"),
        "expected reverse stretch warning, got: {:?}",
        out.report.warnings
    );
    let json_21 = imported_project_to_json(&out.imported, InterchangeFormat::AeBridge)
        .expect("serialize 2.1");
    let parsed = Project::parse(&json_21).expect("Project::parse must accept imported project");

    let v_rev = parsed
        .timeline
        .layers
        .iter()
        .find(|l| l.id == "vid-rev")
        .expect("vid-rev layer");
    assert_eq!(v_rev.from, 0);
    assert_eq!(v_rev.duration_in_frames, 60);
    assert_eq!(v_rev.transform_3d.anchor, [0.0, 0.0, 12.0]);
    let Content::Video {
        clip,
        embedded_audio,
        ..
    } = &v_rev.content
    else {
        panic!("expected video content");
    };
    assert!(!clip.timing.reversed);
    assert!(!embedded_audio.is_reversed);
    assert!((clip.span_source_start - 120.0).abs() < 1e-3);

    let v_off = parsed
        .timeline
        .layers
        .iter()
        .find(|l| l.id == "vid-3d-offset")
        .expect("vid-3d-offset layer");
    assert_eq!(v_off.transform_3d.anchor, [-100.0, -50.0, -5.0]);

    assert!(
        !parsed.timeline.layers.iter().any(|l| l.id == "aud-1"),
        "audio-only footage must not be placed in video layers"
    );
    let aud = parsed
        .timeline
        .audio
        .iter()
        .find(|a| a.id == "aud-1")
        .expect("aud-1 routed to timeline.audio");
    assert_eq!(aud.from, 30);
    assert_eq!(aud.duration_in_frames, 90);
    assert!((aud.source_start_exact - 60.0).abs() < 1e-3);
}
