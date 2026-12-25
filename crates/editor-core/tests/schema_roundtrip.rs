use editor_core::commands::{Command, DuplicateItemSpec, MoveItemTarget, SessionError};
use editor_core::project::{ColorManagement, Project};
use editor_core::session::Session;
use serde_json::{Value, json};

const TINY_CUBE: &str = "\
TITLE \"Test\"\n\
LUT_3D_SIZE 2\n\
0.0 0.0 0.0\n\
1.0 0.0 0.0\n\
0.0 1.0 0.0\n\
1.0 1.0 0.0\n\
0.0 0.0 1.0\n\
1.0 0.0 1.0\n\
0.0 1.0 1.0\n\
1.0 1.0 1.0\n";

fn ok<T, E: std::fmt::Display>(res: Result<T, E>, ctx: &str) -> Result<T, String> {
    res.map_err(|e| format!("{ctx}: {e}"))
}

fn full_eq_object() -> Value {
    json!({
        "enabled": true,
        "outputGainDb": 1.5,
        "band1Enabled": true,
        "band1Type": "high-pass",
        "band1FrequencyHz": 90.0,
        "band1GainDb": 0.0,
        "band1Q": 0.8,
        "band1SlopeDbPerOct": 18,
        "lowCutEnabled": true,
        "lowCutFrequencyHz": 75.0,
        "lowCutSlopeDbPerOct": 24,
        "lowEnabled": true,
        "lowType": "low-shelf",
        "lowFrequencyHz": 140.0,
        "lowGainDb": 2.5,
        "lowQ": 0.75,
        "lowMidEnabled": true,
        "lowMidType": "peaking",
        "lowMidFrequencyHz": 420.0,
        "lowMidGainDb": -1.5,
        "lowMidQ": 1.2,
        "midGainDb": 0.5,
        "highMidEnabled": true,
        "highMidType": "notch",
        "highMidFrequencyHz": 2400.0,
        "highMidGainDb": -2.0,
        "highMidQ": 2.5,
        "highEnabled": true,
        "highType": "high-shelf",
        "highFrequencyHz": 8500.0,
        "highGainDb": 1.75,
        "highQ": 0.9,
        "band6Enabled": true,
        "band6Type": "low-pass",
        "band6FrequencyHz": 15000.0,
        "band6GainDb": 0.0,
        "band6Q": 0.707,
        "band6SlopeDbPerOct": 12,
        "highCutEnabled": true,
        "highCutFrequencyHz": 16500.0,
        "highCutSlopeDbPerOct": 6
    })
}

fn sample_dsp() -> Value {
    json!({
        "bypass": false,
        "compressor": {
            "enabled": true,
            "thresholdDb": -18.0,
            "ratio": 4.0,
            "attackMs": 8.0,
            "releaseMs": 120.0,
            "kneeDb": 4.0,
            "makeupGainDb": 2.5
        }
    })
}

fn sample_plugin_slot(id: &str) -> Value {
    json!({
        "id": id,
        "pluginId": "org.example.eq",
        "name": "Sample EQ",
        "format": "clap",
        "path": "/Library/Audio/Plug-Ins/CLAP/sample.clap",
        "bypassed": false,
        "reportedLatencySamples": 128,
        "parameters": { "0": 0.5, "1": -3.0 }
    })
}

fn sample_material(base: [f64; 4], metallic: f64, roughness: f64) -> Value {
    json!({
        "baseColor": base,
        "metallic": metallic,
        "roughness": roughness,
        "emissive": [0.1, 0.2, 0.3],
        "castsShadows": true,
        "receivesShadows": true
    })
}

fn sample_parent_binding(parent_id: &str) -> Value {
    let r = |x: f64, y: f64, w: f64, h: f64, rot: f64| {
        json!({
            "x": x, "y": y, "width": w, "height": h, "rotation": rot,
            "anchorX": w / 2.0, "anchorY": h / 2.0,
            "flipHorizontal": false, "flipVertical": false
        })
    };
    json!({
        "parentItemId": parent_id,
        "parentReference": r(10.0, 20.0, 100.0, 100.0, 5.0),
        "childLocalReference": r(30.0, 40.0, 400.0, 200.0, 10.0),
        "childWorldReference": r(40.0, 60.0, 400.0, 200.0, 15.0)
    })
}

fn sample_vertices() -> Value {
    json!([
        { "position": [0.1, 0.2], "inHandle": [0.05, 0.2], "outHandle": [0.15, 0.2] },
        { "position": [0.9, 0.8], "inHandle": [0.85, 0.8], "outHandle": [0.95, 0.8] }
    ])
}

fn sample_motion_layers() -> Value {
    json!([{
        "id": "ml-1",
        "name": "Bounce",
        "enabled": true,
        "source": "preset",
        "sourcePresetId": "pop-in",
        "tracks": [
            {
                "property": "x",
                "blend": "add",
                "keyframes": [{
                    "id": "mlk-1",
                    "frame": 0.0,
                    "value": -40.0,
                    "easing": "cubic-bezier",
                    "easingConfig": {
                        "type": "cubic-bezier",
                        "bezier": { "x1": 0.2, "y1": 0.0, "x2": 0.4, "y2": 1.0 }
                    },
                    "source": { "kind": "preset" }
                }]
            },
            {
                "property": "opacity",
                "blend": "multiply",
                "keyframes": [{
                    "frame": 15.0,
                    "value": 0.85,
                    "easing": "linear"
                }]
            }
        ]
    }])
}

fn sample_motion_modifiers() -> Value {
    json!([{
        "version": 1,
        "id": "mm-1",
        "type": "float-drift",
        "enabled": true,
        "amplitude": 12.0,
        "frequency": 0.5,
        "phaseFrames": 4.0,
        "seed": 42.0,
        "channelGains": {
            "x": 1.0,
            "y": 0.75,
            "width": 0.2,
            "height": 0.2,
            "rotation": 0.5,
            "opacity": 0.1
        }
    }])
}

fn sample_audio_buses() -> Value {
    json!([
        {
            "id": "bus-sub",
            "name": "Submix",
            "volume": -2.0,
            "muted": false,
            "pan": -0.1,
            "sends": [{ "busId": "bus-fx", "levelDb": -10.0, "preFader": false }],
            "automation": {
                "volume": [{ "frame": 0.0, "value": -2.0, "easing": "linear" }],
                "pan": [{ "frame": 0.0, "value": -0.1, "easing": "linear" }]
            },
            "dsp": sample_dsp(),
            "plugins": [sample_plugin_slot("plug-bus-1")]
        },
        {
            "id": "bus-fx",
            "name": "Reverb Bus",
            "volume": -4.0,
            "muted": true,
            "pan": 0.25
        }
    ])
}

fn sample_tracks() -> Value {
    json!([
        {
            "id": "t-mask",
            "kind": "video",
            "order": 0.0,
            "visible": true,
            "solo": false,
            "muted": false,
            "volume": 0.0
        },
        {
            "id": "t-main",
            "kind": "video",
            "order": 1.0,
            "visible": true,
            "solo": false,
            "muted": false,
            "volume": -1.25,
            "locked": true,
            "syncLock": false,
            "pan": -0.25,
            "outputBusId": "bus-sub",
            "sends": [{ "busId": "bus-fx", "levelDb": -9.0, "preFader": true }],
            "automation": {
                "volume": [{ "frame": 0.0, "value": -1.25, "easing": "linear" }],
                "pan": [{ "frame": 0.0, "value": -0.25, "easing": "linear" }]
            },
            "dsp": sample_dsp(),
            "plugins": [sample_plugin_slot("plug-tr-1")],
            "audioEq": full_eq_object()
        },
        {
            "id": "t-overlay",
            "kind": "video",
            "order": 2.0,
            "visible": true,
            "solo": false,
            "muted": false,
            "volume": 0.0
        },
        {
            "id": "t-audio",
            "kind": "audio",
            "order": 3.0,
            "visible": true,
            "solo": false,
            "muted": false,
            "volume": -3.0,
            "pan": 0.15,
            "outputBusId": "bus-sub"
        },
        {
            "id": "t-muted",
            "kind": "video",
            "order": 4.0,
            "visible": true,
            "solo": false,
            "muted": true,
            "volume": 0.0
        }
    ])
}

fn sample_video_effects() -> Value {
    json!([
        {
            "id": "fx-blur",
            "enabled": true,
            "effect": {
                "type": "gpu-effect",
                "gpuEffectType": "gpu-gaussian-blur",
                "params": { "radius": 8.0, "samples": 16.0 }
            }
        },
        {
            "id": "fx-plugin",
            "enabled": true,
            "effect": {
                "type": "gpu-effect",
                "gpuEffectType": "ofx.vendor.sample",
                "params": { "gain": 1.25, "clamp": true, "mode": "soft" }
            }
        }
    ])
}

fn sample_layer_styles() -> Value {
    json!([
        {
            "id": "ls-drop",
            "kind": "dropShadow",
            "enabled": true,
            "color": "#000000cc",
            "secondaryColor": "#111111",
            "opacity": 0.8,
            "angle": 135.0,
            "distance": 12.0,
            "spread": 10.0,
            "size": 16.0,
            "soften": 2.0,
            "depth": 0.0,
            "altitude": 30.0,
            "position": "outside"
        },
        {
            "id": "ls-inner",
            "kind": "innerGlow",
            "enabled": true,
            "color": "#ffaa22",
            "secondaryColor": "#000000",
            "opacity": 0.6,
            "angle": 90.0,
            "distance": 0.0,
            "choke": 15.0,
            "size": 10.0,
            "soften": 1.0,
            "depth": 0.0,
            "altitude": 30.0,
            "position": "inside"
        },
        {
            "id": "ls-stroke",
            "kind": "stroke",
            "enabled": false,
            "color": "#ffffff",
            "secondaryColor": "#000000",
            "opacity": 1.0,
            "angle": 0.0,
            "distance": 0.0,
            "spread": 0.0,
            "size": 4.0,
            "soften": 0.0,
            "depth": 0.0,
            "altitude": 30.0,
            "position": "center"
        },
        {
            "id": "ls-bevel",
            "kind": "bevel",
            "enabled": true,
            "color": "#ffffff",
            "secondaryColor": "#000000",
            "opacity": 0.7,
            "angle": 120.0,
            "distance": 4.0,
            "spread": 0.0,
            "size": 8.0,
            "soften": 3.0,
            "depth": 150.0,
            "altitude": 45.0,
            "position": "outside"
        }
    ])
}

fn merge_object(target: &mut Value, extra: Value) {
    if let (Some(dst), Value::Object(src)) = (target.as_object_mut(), extra) {
        dst.extend(src);
    }
}

fn sample_video_main() -> Value {
    let mut item = json!({
        "id": "vid-main",
        "type": "video",
        "trackId": "t-main",
        "from": 0,
        "durationInFrames": 90,
        "mediaId": "m-vid",
        "sourceWidth": 3840.0,
        "sourceHeight": 2160.0,
        "sourceStart": 12.0,
        "sourceEnd": 102.0,
        "sourceFps": 60.0,
        "sourceDuration": 600.0,
        "speed": 1.5,
        "speedCurve": {
            "keys": [
                {
                    "frame": 0,
                    "speed": 1.0,
                    "ease": "smooth",
                    "easeSlice": { "offset": 0, "length": 45, "from": 1.0, "to": 2.0 }
                },
                { "frame": 45, "speed": 2.0 }
            ]
        },
        "sourceFrameOffset": { "num": 1, "den": 3 },
        "embeddedAudioMuted": true,
        "audioSrc": "embedded",
        "volume": -4.5,
        "audioFadeIn": 0.4,
        "audioFadeInCurve": 0.25,
        "audioFadeInCurveX": 0.4,
        "audioFadeOut": 0.6,
        "audioFadeOutCurve": -0.2,
        "audioFadeOutCurveX": 0.6,
        "audioPitchSemitones": 2.0,
        "audioPitchCents": 25.0,
        "audioEqEnabled": true,
        "audioEqOutputGainDb": 1.5,
        "audioEqLowGainDb": 2.0,
        "audioEqHighCutEnabled": true,
        "audioEqHighCutFrequencyHz": 14000.0,
        "audioEqHighCutSlopeDbPerOct": 24,
        "audioDucking": {
            "enabled": true,
            "targetGainDb": -12.0,
            "thresholdDb": -26.0,
            "attackMs": 15.0,
            "releaseMs": 220.0,
            "triggerTrackIds": ["t-audio"]
        },
        "audioChannelMap": [0, 1],
        "fadeIn": 0.5,
        "fadeOut": 0.75,
        "linkedGroupId": "grp-1",
        "originId": "orig-vid-1",
        "isGuide": true,
        "autoOrient": "towardsCamera",
        "blendMode": "screen"
    });
    merge_object(
        &mut item,
        json!({
            "transform": {
                "x": 12.0,
                "y": -8.0,
                "width": 1920.0,
                "height": 1080.0,
                "anchorX": 960.0,
                "anchorY": 540.0,
                "rotation": 7.5,
                "flipHorizontal": true,
                "flipVertical": true,
                "opacity": 0.9,
                "cornerRadius": 12.0,
                "aspectRatioLocked": false
            },
            "transform3d": {
                "position": [10.0, 20.0, -30.0],
                "scale": [110.0, 105.0, 100.0],
                "anchor": [1.0, 2.0, 3.0],
                "rotation": [5.0, -10.0, 15.0],
                "orientation": [1.0, 2.0, 3.0],
                "is3d": true
            },
            "extrusion": {
                "depth": 24.0,
                "bevelStyle": "convex",
                "bevelDepth": 3.0,
                "bevelSegments": 4,
                "frontMaterial": sample_material([1.0, 0.9, 0.8, 1.0], 0.1, 0.4),
                "bevelMaterial": sample_material([0.9, 0.8, 0.7, 1.0], 0.5, 0.3),
                "sideMaterial": sample_material([0.4, 0.5, 0.6, 1.0], 0.8, 0.2)
            },
            "crop": {
                "left": 10.0,
                "right": 12.0,
                "top": 8.0,
                "bottom": 6.0,
                "softness": 4.0,
                "refit": true
            },
            "cornerPin": {
                "topLeft": [0.02, 0.01],
                "topRight": [0.98, 0.03],
                "bottomRight": [0.97, 0.99],
                "bottomLeft": [0.04, 0.96],
                "referenceWidth": 1920.0,
                "referenceHeight": 1080.0
            },
            "transformParent": sample_parent_binding("ctl-null"),
            "trackMatte": { "layerId": "shp-solid", "mode": "lumaInverted" },
            "effects": sample_video_effects(),
            "layerStyles": sample_layer_styles(),
            "motionLayers": sample_motion_layers(),
            "motionModifiers": sample_motion_modifiers(),
            "inputColor": "rec709",
            "look": {
                "id": "look-test",
                "intensity": 0.75,
                "cube": TINY_CUBE,
                "blueFastest": true
            },
            "stabilization": {
                "enabled": true,
                "method": "Default",
                "params": { "smoothness": 0.45 },
                "fov": 0.92,
                "horizonLockPercent": 80.0,
                "horizonLockRoll": 1.5,
                "adaptiveZoomSeconds": 3.5,
                "framingX": 0.1,
                "framingY": -0.05,
                "lensProfile": "camera/wide.json"
            },
            "motionBlur": {
                "shutterDegrees": 180.0,
                "smoothSlowMotion": "optical-flow",
                "flowDetail": "high",
                "flowEdges": "nearest"
            },
            "shadowRemoval": {
                "pieces": [{
                    "jobId": "job-1",
                    "startFrame": 0,
                    "frames": 30,
                    "fileName": "piece0.mp4",
                    "path": "/Volumes/SSD/piece0.mp4"
                }],
                "ranges": [{
                    "jobId": "job-1",
                    "startFrame": 0,
                    "endFrame": 30
                }]
            },
            "metadata": {
                "multicam": {
                    "sequenceId": "mc-1",
                    "activeAngle": 0,
                    "angles": ["a0", "a1"]
                },
                "particleSystem": {
                    "birthRate": 90.0,
                    "gravity": 9.8
                },
                "customTag": "initial"
            }
        }),
    );
    item
}

fn sample_text_motion() -> Value {
    json!({
        "in": {
            "presetId": "fade-up",
            "durationFrames": 15.0,
            "staggerFrames": 2.0,
            "intensity": 1.2,
            "order": "center",
            "easing": "overshoot",
            "seed": 7.0,
            "unit": "word",
            "offsetFrames": 1.0
        },
        "out": {
            "presetId": "fade-down",
            "durationFrames": 10.0,
            "staggerFrames": 1.0,
            "intensity": 0.9,
            "order": "backward",
            "easing": "ease-in",
            "seed": 3.0,
            "unit": "character",
            "offsetFrames": 0.0
        },
        "loop": {
            "presetId": "wave",
            "durationFrames": 30.0,
            "staggerFrames": 3.0,
            "intensity": 0.5,
            "order": "forward",
            "easing": "linear",
            "seed": 1.0,
            "unit": "line",
            "offsetFrames": 0.0
        }
    })
}

fn sample_text_animators() -> Value {
    json!([{
        "id": "anim-1",
        "name": "Slide In",
        "enabled": true,
        "properties": {
            "position": [0.0, 24.0],
            "scale": [110.0, 110.0],
            "rotation": 12.0,
            "skew": 8.0,
            "skewAxis": 15.0,
            "tracking": 4.0,
            "fillColor": "#ffcc00",
            "strokeColor": "#112233",
            "opacity": 80.0,
            "blur": 3.5
        },
        "selectors": [
            {
                "type": "range",
                "id": "sel-range",
                "mode": "add",
                "basedOn": "characters",
                "units": "percent",
                "start": 10.0,
                "end": 90.0,
                "offset": 5.0,
                "shape": "rampUp",
                "smoothness": 80.0,
                "easeHigh": 25.0,
                "easeLow": -25.0,
                "randomizeOrder": true,
                "randomSeed": 99,
                "amount": 95.0
            },
            {
                "type": "wiggly",
                "id": "sel-wiggly",
                "mode": "intersect",
                "basedOn": "words",
                "maxAmount": 85.0,
                "minAmount": -40.0,
                "wigglesPerSecond": 3.5,
                "correlation": 60.0,
                "temporalPhase": 45.0,
                "spatialPhase": 15.0,
                "lockDimensions": false,
                "randomSeed": 17
            }
        ]
    }])
}

fn sample_text_main() -> Value {
    let mut item = json!({
        "id": "txt-main",
        "type": "text",
        "trackId": "t-overlay",
        "from": 0,
        "durationInFrames": 90,
        "text": "Hello World",
        "fontSize": 64.0,
        "fontFamily": "Inter",
        "fontWeight": "semibold",
        "fontStyle": "italic",
        "color": "#f5f5f5",
        "letterSpacing": 1.5,
        "lineHeight": 1.35,
        "textPadding": 20.0,
        "backgroundColor": "#112233cc",
        "backgroundRadius": 8.0,
        "underline": true,
        "textAlign": "left",
        "verticalAlign": "bottom",
        "spanLayout": "inline"
    });
    merge_object(
        &mut item,
        json!({
            "textSpans": [
                {
                    "text": "Hello ",
                    "fontSize": 64.0,
                    "fontFamily": "Inter",
                    "fontWeight": "semibold",
                    "fontStyle": "italic",
                    "color": "#f5f5f5",
                    "letterSpacing": 1.5,
                    "underline": true
                },
                {
                    "text": "World",
                    "fontSize": 72.0,
                    "fontFamily": "Inter",
                    "fontWeight": "bold",
                    "fontStyle": "normal",
                    "color": "#ffaa00",
                    "letterSpacing": 2.0,
                    "underline": false
                }
            ],
            "textStylePresetId": "bold-title",
            "textRole": "caption",
            "captionSource": {
                "type": "transcript",
                "clipId": "vid-main",
                "mediaId": "m-vid"
            },
            "stroke": { "width": 2.5, "color": "#000000" },
            "textShadow": {
                "color": "#000000aa",
                "offsetX": 3.0,
                "offsetY": 4.0,
                "blur": 6.0
            },
            "textMotion": sample_text_motion(),
            "textAnimators": sample_text_animators(),
            "textPath": {
                "vertices": sample_vertices(),
                "closed": false,
                "reversed": true,
                "perpendicular": true,
                "forceAlignment": true,
                "firstMargin": 12.0,
                "lastMargin": 8.0
            },
            "transform": {
                "x": 0.0,
                "y": -100.0,
                "width": 900.0,
                "height": 220.0,
                "opacity": 1.0
            },
            "metadata": { "tag": "title" }
        }),
    );
    item
}

fn sample_items() -> Value {
    Value::Array(vec![
        sample_video_main(),
        json!({
            "id": "vid-rev",
            "type": "video",
            "trackId": "t-main",
            "from": 90,
            "durationInFrames": 60,
            "mediaId": "m-vid-rev",
            "sourceStart": 0.0,
            "sourceEnd": 60.0,
            "sourceFps": 30.0,
            "sourceDuration": 120.0,
            "isReversed": true,
            "audioSrc": "embedded",
            "volume": -2.0,
            "linkedGroupId": "grp-rev",
            "originId": "orig-rev"
        }),
        json!({
            "id": "aud-main",
            "type": "audio",
            "trackId": "t-audio",
            "from": 0,
            "durationInFrames": 120,
            "mediaId": "m-aud",
            "sourceStart": 15.5,
            "sourceFps": 48.0,
            "volume": -6.0,
            "speed": 1.25,
            "isReversed": true,
            "audioPitchSemitones": -1.0,
            "audioPitchCents": 50.0,
            "audioFadeIn": 0.5,
            "audioFadeInCurve": 0.1,
            "audioFadeInCurveX": 0.45,
            "audioFadeOut": 0.75,
            "audioFadeOutCurve": -0.15,
            "audioFadeOutCurveX": 0.55,
            "audioEqEnabled": true,
            "audioEqOutputGainDb": -1.0,
            "audioEqLowMidGainDb": 3.0,
            "audioDucking": {
                "enabled": true,
                "targetGainDb": -10.0,
                "thresholdDb": -24.0,
                "attackMs": 20.0,
                "releaseMs": 250.0,
                "triggerTrackIds": ["t-main"]
            },
            "audioChannelMap": [0],
            "linkedGroupId": "grp-1",
            "originId": "orig-aud-1",
            "metadata": { "stem": "dialogue" }
        }),
        json!({
            "id": "aud-comp",
            "type": "audio",
            "trackId": "t-audio",
            "from": 10,
            "durationInFrames": 80,
            "compositionId": "comp-sub",
            "sourceStart": 5.0,
            "volume": -1.5,
            "speed": 1.0
        }),
        sample_text_main(),
        json!({
            "id": "img-main",
            "type": "image",
            "trackId": "t-overlay",
            "from": 90,
            "durationInFrames": 45,
            "mediaId": "m-img",
            "sourceWidth": 1600.0,
            "sourceHeight": 900.0,
            "speed": 1.0,
            "blendMode": "multiply",
            "transform": { "x": 50.0, "y": 25.0, "width": 800.0, "height": 450.0, "opacity": 0.85 },
            "crop": { "left": 5.0, "right": 5.0, "top": 0.0, "bottom": 0.0, "softness": 2.0, "refit": false },
            "metadata": { "role": "watermark" }
        }),
        json!({
            "id": "shp-solid",
            "type": "shape",
            "trackId": "t-overlay",
            "from": 0,
            "durationInFrames": 90,
            "shapeType": "rectangle",
            "fillEnabled": true,
            "fillColor": "#224466",
            "cornerRadius": 16.0,
            "strokeEnabled": true,
            "strokeColor": "#ffffff",
            "strokeWidth": 4.0,
            "strokeLineCap": "round",
            "strokeLineJoin": "bevel",
            "strokeMiterLimit": 6.0,
            "pathClosed": true,
            "trimPathStart": 5.0,
            "trimPathEnd": 95.0,
            "trimPathOffset": 10.0,
            "taperStartWidth": 80.0,
            "taperEndWidth": 60.0,
            "taperStartLength": 15.0,
            "taperEndLength": 20.0,
            "transform": { "x": 0.0, "y": 0.0, "width": 1920.0, "height": 1080.0, "opacity": 1.0 },
            "metadata": {
                "shapeModifiers": [
                    { "type": "repeater", "copies": 3 },
                    { "type": "roundCorners", "radius": 8.0 }
                ]
            }
        }),
        json!({
            "id": "shp-path",
            "type": "shape",
            "trackId": "t-overlay",
            "from": 90,
            "durationInFrames": 60,
            "shapeType": "path",
            "pathVertices": sample_vertices(),
            "pathClosed": false,
            "fillEnabled": true,
            "fillType": "linear",
            "gradientStartColor": "#11aaee",
            "gradientEndColor": "#ee5522",
            "gradientAngle": 45.0,
            "strokeEnabled": false,
            "strokeWidth": 0.0,
            "strokeLineCap": "butt",
            "strokeLineJoin": "miter",
            "strokeMiterLimit": 4.0,
            "cornerRadius": 0.0,
            "trimPathStart": 0.0,
            "trimPathEnd": 100.0,
            "trimPathOffset": 0.0,
            "taperStartWidth": 100.0,
            "taperEndWidth": 100.0,
            "taperStartLength": 0.0,
            "taperEndLength": 0.0,
            "transform": {
                "x": 10.0,
                "y": 15.0,
                "width": 500.0,
                "height": 300.0,
                "aspectRatioLocked": false
            }
        }),
        json!({
            "id": "msk-main",
            "type": "shape",
            "isMask": true,
            "trackId": "t-mask",
            "from": 0,
            "durationInFrames": 90,
            "shapeType": "star",
            "points": 6.0,
            "innerRadius": 0.45,
            "maskType": "alpha",
            "maskMode": "subtract",
            "maskExpansion": 12.5,
            "maskInvert": true,
            "maskOpacity": 75.0,
            "maskFeather": 8.0,
            "cornerRadius": 4.0,
            "transform": {
                "x": 0.0,
                "y": 0.0,
                "width": 640.0,
                "height": 360.0,
                "aspectRatioLocked": false
            },
            "transformParent": sample_parent_binding("ctl-null"),
            "motionLayers": sample_motion_layers(),
            "motionModifiers": sample_motion_modifiers()
        }),
        json!({
            "id": "adj-main",
            "type": "adjustment",
            "trackId": "t-overlay",
            "from": 0,
            "durationInFrames": 150,
            "effects": [{
                "id": "fx-adj-1",
                "enabled": true,
                "effect": {
                    "type": "gpu-effect",
                    "gpuEffectType": "gpu-brightness",
                    "params": { "amount": 0.15 }
                }
            }],
            "metadata": { "gradeLabel": "film-base" }
        }),
        json!({
            "id": "cmp-inst",
            "type": "composition",
            "trackId": "t-overlay",
            "from": 10,
            "durationInFrames": 80,
            "compositionId": "comp-sub",
            "compositionWidth": 1280.0,
            "compositionHeight": 720.0,
            "sourceStart": 5,
            "speed": 1.25,
            "sourceFps": 30.0,
            "timeRemap": 0.75,
            "collapseTransformations": true,
            "fadeIn": 0.25,
            "fadeOut": 0.5,
            "compositionControlOverrides": {
                "ctrl-title": "Overridden",
                "ctrl-accent": "#ff4400"
            },
            "transform": { "x": 0.0, "y": 0.0, "width": 1280.0, "height": 720.0, "opacity": 0.95 },
            "trackMatte": { "layerId": "shp-solid", "mode": "alpha" }
        }),
        json!({
            "id": "lot-main",
            "type": "lottie",
            "trackId": "t-overlay",
            "from": 0,
            "durationInFrames": 60,
            "mediaId": "m-lot",
            "sourceWidth": 512.0,
            "sourceHeight": 512.0,
            "totalFrames": 120.0,
            "frameRate": 60.0,
            "speed": 1.5,
            "loop": true,
            "reversed": true,
            "loopMode": "pingpong",
            "segmentStart": 10.0,
            "segmentEnd": 90.0,
            "transform": { "x": 120.0, "y": -60.0, "width": 512.0, "height": 512.0 }
        }),
        json!({
            "id": "nul-main",
            "type": "null",
            "trackId": "t-overlay",
            "from": 0,
            "durationInFrames": 120,
            "isGuide": true,
            "transform": { "x": 100.0, "y": 50.0, "width": 100.0, "height": 100.0 },
            "transform3d": {
                "position": [0.0, 0.0, -250.0],
                "scale": [100.0, 100.0, 100.0],
                "anchor": [0.0, 0.0, 0.0],
                "rotation": [0.0, 45.0, 0.0],
                "orientation": [0.0, 0.0, 0.0],
                "is3d": true
            },
            "metadata": { "rigRole": "anchor" }
        }),
        json!({
            "id": "ctl-null",
            "type": "controller",
            "controllerKind": "null",
            "trackId": "t-overlay",
            "from": 0,
            "durationInFrames": 120,
            "transform": { "x": 10.0, "y": 20.0, "width": 100.0, "height": 100.0, "rotation": 5.0 },
            "motionLayers": sample_motion_layers(),
            "motionModifiers": sample_motion_modifiers()
        }),
        json!({
            "id": "sub-main",
            "type": "subtitle",
            "trackId": "t-overlay",
            "from": 0,
            "durationInFrames": 90,
            "fontFamily": "Inter",
            "fontSize": 42.0,
            "fontWeight": "bold",
            "fontStyle": "normal",
            "underline": false,
            "color": "#ffffff",
            "letterSpacing": 0.5,
            "lineHeight": 1.25,
            "textPadding": 14.0,
            "backgroundColor": "#00000099",
            "backgroundRadius": 6.0,
            "textAlign": "center",
            "verticalAlign": "bottom",
            "stroke": { "width": 1.5, "color": "#111111" },
            "textShadow": { "color": "#000000bb", "offsetX": 1.0, "offsetY": 2.0, "blur": 3.0 },
            "source": { "type": "subtitle-import", "fileName": "captions.srt", "format": "srt" },
            "sourceLabel": "English",
            "cues": [
                { "id": "cue-1", "startSeconds": 0.0, "endSeconds": 1.5, "text": "Line one" },
                { "id": "cue-2", "startSeconds": 1.5, "endSeconds": 3.0, "text": "Line two" }
            ]
        }),
        json!({
            "id": "gltf-main",
            "type": "gltf",
            "trackId": "t-overlay",
            "from": 0,
            "durationInFrames": 90,
            "mediaId": "m-gltf",
            "scale": 2.5,
            "iblIntensity": 1.4,
            "castsShadows": true,
            "receivesShadows": true,
            "metallicOverride": 0.8,
            "roughnessOverride": 0.25,
            "baseColorTint": [0.9, 0.85, 0.8, 1.0],
            "transform3d": {
                "position": [0.0, -50.0, 200.0],
                "scale": [120.0, 120.0, 120.0],
                "anchor": [0.0, 0.0, 0.0],
                "rotation": [0.0, 30.0, 0.0],
                "orientation": [0.0, 0.0, 0.0],
                "is3d": true
            }
        }),
    ])
}

fn sample_keyframes() -> Value {
    json!([{
        "itemId": "vid-main",
        "lanes": [
            {
                "property": "opacity",
                "keyframes": [
                    {
                        "id": "kf-op-0",
                        "frame": 0.0,
                        "value": 0.25,
                        "easing": "cubic-bezier",
                        "easingConfig": {
                            "type": "cubic-bezier",
                            "bezier": { "x1": 0.4, "y1": 0.0, "x2": 0.2, "y2": 1.0 }
                        },
                        "temporalEase": {
                            "in": { "speed": 0.5, "influence": 33.3 },
                            "out": { "speed": 1.0, "influence": 66.7 }
                        },
                        "source": { "origin": "user" }
                    },
                    {
                        "id": "kf-op-1",
                        "frame": 30.0,
                        "value": 1.0,
                        "easing": "linear"
                    }
                ]
            },
            {
                "property": "position",
                "keyframes": [
                    {
                        "frame": 0.0,
                        "value": { "x": 10.0, "y": 20.0 },
                        "easing": "spring",
                        "easingConfig": {
                            "type": "spring",
                            "spring": { "tension": 180.0, "friction": 14.0, "mass": 1.0 }
                        },
                        "spatial": {
                            "inTangent": [-5.0, 0.0],
                            "outTangent": [5.0, 2.0],
                            "continuous": true
                        }
                    }
                ]
            },
            {
                "property": "effect:gpu-gaussian-blur:fx-blur:radius",
                "keyframes": [
                    { "frame": 0.0, "value": 4.0, "easing": "ease-in-out" },
                    { "frame": 45.0, "value": 16.0, "easing": "linear" }
                ]
            }
        ],
        "links": [{
            "type": "link",
            "targetProperty": "rotation",
            "sourceItemId": "ctl-null",
            "sourceProperty": "rotation",
            "enabled": true,
            "timeOffsetFrames": -2.0
        }],
        "expressions": [
            {
                "type": "expression",
                "targetProperty": "x",
                "source": "value + wiggle(2, 10)",
                "enabled": true,
                "language": "ae"
            },
            {
                "type": "expression",
                "targetProperty": "y",
                "source": "value * 1.0",
                "enabled": true
            }
        ],
        "controls": [
            { "id": "ec-slider", "name": "Amount", "kind": "slider", "value": 42.5 },
            { "id": "ec-point", "name": "Anchor", "kind": "point", "value": [320.0, 180.0] },
            { "id": "ec-color", "name": "Tint", "kind": "color", "value": [0.2, 0.4, 0.8, 1.0] },
            { "id": "ec-check", "name": "Active", "kind": "checkbox", "value": true },
            { "id": "ec-layer", "name": "Driver", "kind": "layer", "value": "ctl-null" },
            { "id": "ec-angle", "name": "Tilt", "kind": "angle", "value": 30.0 }
        ]
    }])
}

fn sample_cameras() -> Value {
    json!([
        {
            "id": "cam-main",
            "name": "Main Camera",
            "trackId": "t-overlay",
            "from": 0,
            "durationInFrames": 150,
            "mode": "twoNode",
            "position": [0.0, 120.0, -1400.0],
            "pointOfInterest": [0.0, 0.0, 0.0],
            "orientation": [0.0, 0.0, 0.0],
            "rotation": [2.0, -3.0, 1.0],
            "focalLengthMm": 35.0,
            "filmSizeMm": 36.0,
            "zoomPx": 1866.0,
            "nearPlane": 2.0,
            "farPlane": 50000.0,
            "dof": {
                "enabled": true,
                "focusDistance": 1400.0,
                "aperture": 40.0,
                "blurLevel": 1.25,
                "fStop": 2.0
            },
            "parentId": "nul-main",
            "enabled": true
        },
        {
            "id": "cam-aux",
            "name": "Aux Camera",
            "trackId": "t-overlay",
            "from": 0,
            "durationInFrames": 90,
            "mode": "oneNode",
            "position": [200.0, 0.0, -900.0],
            "pointOfInterest": [0.0, 0.0, 0.0],
            "orientation": [0.0, 10.0, 0.0],
            "rotation": [0.0, 0.0, 0.0],
            "focalLengthMm": 50.0,
            "filmSizeMm": 36.0,
            "nearPlane": 1.0,
            "farPlane": 100000.0,
            "dof": {
                "enabled": false,
                "focusDistance": 1000.0,
                "aperture": 30.0,
                "blurLevel": 1.0,
                "fStop": 2.8
            },
            "enabled": false
        }
    ])
}

fn sample_lights() -> Value {
    json!([
        {
            "id": "lgt-spot",
            "name": "Key Spot",
            "trackId": "t-overlay",
            "from": 0,
            "durationInFrames": 150,
            "kind": "spot",
            "color": [1.0, 0.95, 0.9],
            "intensity": 1.8,
            "falloff": "inverseSquareClamped",
            "radius": 600.0,
            "falloffDistance": 1200.0,
            "coneAngleDeg": 55.0,
            "coneFeather": 0.4,
            "castsShadows": true,
            "shadowDarkness": 0.75,
            "shadowDiffusion": 4.0,
            "shadowBias": 0.005,
            "position": [-400.0, -300.0, -800.0],
            "target": [0.0, 0.0, 0.0],
            "direction": [0.4, 0.3, 0.85],
            "parentId": "nul-main",
            "enabled": true
        },
        {
            "id": "lgt-amb",
            "name": "Fill Ambient",
            "trackId": "t-overlay",
            "from": 0,
            "durationInFrames": 150,
            "kind": "ambient",
            "color": [0.5, 0.6, 0.7],
            "intensity": 0.35,
            "falloff": "none",
            "radius": 500.0,
            "falloffDistance": 500.0,
            "coneAngleDeg": 90.0,
            "coneFeather": 0.5,
            "castsShadows": false,
            "shadowDarkness": 1.0,
            "shadowDiffusion": 0.0,
            "shadowBias": 0.002,
            "position": [0.0, 0.0, 0.0],
            "target": [0.0, 0.0, 0.0],
            "direction": [0.0, 0.0, 1.0],
            "enabled": false
        }
    ])
}

fn sample_compositions() -> Value {
    json!([{
        "id": "comp-sub",
        "name": "comp-sub",
        "fps": 30.0,
        "durationInFrames": 120,
        "width": 1280.0,
        "height": 720.0,
        "backgroundColor": "#202830",
        "busAudioEq": full_eq_object(),
        "compositionControls": {
            "version": 1,
            "controls": [
                {
                    "id": "ctrl-title",
                    "name": "Title",
                    "targetItemId": "sub-txt",
                    "property": "text.text",
                    "kind": "text",
                    "defaultValue": "Default Title"
                },
                {
                    "id": "ctrl-accent",
                    "name": "Accent",
                    "targetItemId": "sub-shp",
                    "property": "shape.fillColor",
                    "kind": "color",
                    "defaultValue": "#336699"
                }
            ]
        },
        "tracks": [{ "id": "st-1", "kind": "video", "order": 0.0, "visible": true, "volume": 0.0 }],
        "items": [
            {
                "id": "sub-txt",
                "type": "text",
                "trackId": "st-1",
                "from": 0,
                "durationInFrames": 90,
                "text": "Default Title",
                "color": "#ffffff"
            },
            {
                "id": "sub-shp",
                "type": "shape",
                "trackId": "st-1",
                "from": 0,
                "durationInFrames": 90,
                "shapeType": "rectangle",
                "fillColor": "#336699"
            },
            {
                "id": "sub-vid",
                "type": "video",
                "trackId": "st-1",
                "from": 0,
                "durationInFrames": 60,
                "mediaId": "m-vid",
                "audioSrc": "embedded",
                "sourceStart": 0.0,
                "sourceEnd": 60.0,
                "sourceFps": 30.0,
                "sourceDuration": 120.0
            }
        ],
                "transitions": [],
                "keyframes": [],
                "cameras": [{
                    "id": "sub-cam",
                    "name": "Sub Cam",
                    "trackId": "st-1",
                    "from": 0,
                    "durationInFrames": 120,
                    "mode": "twoNode",
                    "position": [0.0, 0.0, -1000.0],
                    "pointOfInterest": [0.0, 0.0, 0.0]
                }],
                "lights": [
                    {
                        "id": "sub-point",
                        "name": "Sub Point",
                        "trackId": "st-1",
                        "from": 0,
                        "durationInFrames": 120,
                        "kind": "point",
                        "falloff": "smooth",
                        "intensity": 1.2
                    },
                    {
                        "id": "sub-dir",
                        "name": "Sub Sun",
                        "trackId": "st-1",
                        "from": 0,
                        "durationInFrames": 120,
                        "kind": "directional",
                        "direction": [0.0, -1.0, 0.5]
                    }
                ]
    }])
}

fn full_schema_project_json() -> Value {
    json!({
        "schemaVersion": "2.1",
        "id": "proj-full-21",
        "name": "Schema21FullCoverage",
        "metadata": {
            "width": 1920,
            "height": 1080,
            "fps": 30.0,
            "backgroundColor": "#101820",
            "workingFormat": "float32",
            "colorManagement": {
                "config": ColorManagement::STUDIO_CONFIG,
                "workingSpace": "ACEScg",
                "display": "sRGB - Display",
                "view": "ACES 2.0 - SDR 100 nits (Rec.709)",
                "hdrView": "ACES 2.0 - HDR 1000 nits (P3 D65)"
            }
        },
        "media": {
            "m-vid": "/Volumes/SSD/clip0.mp4",
            "m-vid-rev": "/Volumes/SSD/clip1.mp4",
            "m-aud": "/Volumes/SSD/audio0.wav",
            "m-img": "/Volumes/SSD/still0.png",
            "m-lot": "/Volumes/SSD/anim0.lottie",
            "m-gltf": "/Volumes/SSD/model0.glb"
        },
        "timeline": {
            "masterBusDb": -1.5,
            "busAudioEq": full_eq_object(),
            "audioBuses": sample_audio_buses(),
            "tracks": sample_tracks(),
            "items": sample_items(),
            "transitions": [{
                "id": "tr-1",
                "type": "crossfade",
                "presentation": "wipe",
                "timing": "cubic-bezier",
                "bezierPoints": { "x1": 0.25, "y1": 0.1, "x2": 0.25, "y2": 1.0 },
                "leftClipId": "vid-main",
                "rightClipId": "vid-rev",
                "trackId": "t-main",
                "durationInFrames": 12.0,
                "direction": "from-right",
                "alignment": 0.5,
                "properties": {
                    "softness": 0.2,
                    "stops": [0.0, null, 1.0]
                }
            }],
            "keyframes": sample_keyframes(),
            "cameras": sample_cameras(),
            "lights": sample_lights(),
            "compositions": sample_compositions()
        }
    })
}

fn find_item<'a>(doc: &'a Value, id: &str) -> Result<&'a Value, String> {
    doc["timeline"]["items"]
        .as_array()
        .and_then(|items| items.iter().find(|i| i["id"] == id))
        .ok_or_else(|| format!("missing item `{id}` in serialized timeline"))
}

fn assert_unpatched_fields_preserved(
    before_doc: &Value,
    after_doc: &Value,
    patches: &Value,
) -> Result<(), String> {
    for section in ["metadata", "media"] {
        assert_eq!(before_doc[section], after_doc[section], "{section} drifted");
    }
    for section in [
        "masterBusDb",
        "busAudioEq",
        "audioBuses",
        "tracks",
        "transitions",
        "keyframes",
        "cameras",
        "lights",
        "compositions",
    ] {
        assert_eq!(
            before_doc["timeline"][section], after_doc["timeline"][section],
            "timeline.{section} drifted"
        );
    }

    let before_items = before_doc["timeline"]["items"]
        .as_array()
        .ok_or("before items array")?;
    let after_items = after_doc["timeline"]["items"]
        .as_array()
        .ok_or("after items array")?;
    assert_eq!(before_items.len(), after_items.len());

    let patch_arr = patches.as_array().ok_or("patches array")?;
    for before_item in before_items {
        let id = before_item["id"].as_str().ok_or("item id")?;
        let after_item = find_item(after_doc, id)?;
        let patch_entry = patch_arr
            .iter()
            .find(|p| p["id"].as_str() == Some(id))
            .and_then(Value::as_object);
        let Some(patch_obj) = patch_entry else {
            assert_eq!(before_item, after_item, "unpatched item `{id}` changed");
            continue;
        };
        let b_map = before_item.as_object().ok_or("before item object")?;
        let a_map = after_item.as_object().ok_or("after item object")?;
        for (key, b_val) in b_map {
            let touched = patch_obj.contains_key(key)
                || (key == "metadata" && patch_obj.contains_key("metadataPatch"))
                || (key == "textSpans"
                    && patch_obj.keys().any(|pk| {
                        matches!(
                            pk.as_str(),
                            "text"
                                | "color"
                                | "fontSize"
                                | "fontFamily"
                                | "fontWeight"
                                | "fontStyle"
                                | "letterSpacing"
                                | "underline"
                        )
                    }));
            if !touched {
                assert_eq!(
                    a_map.get(key),
                    Some(b_val),
                    "unpatched field `{key}` on `{id}` was altered or dropped"
                );
            }
        }
        for key in a_map.keys() {
            if !b_map.contains_key(key) {
                let allowed = patch_obj.contains_key(key)
                    || (key == "metadata" && patch_obj.contains_key("metadataPatch"));
                assert!(allowed, "unexpected resurrected field `{key}` on `{id}`");
            }
        }
    }
    Ok(())
}

#[test]
fn schema_2_1_full_coverage_round_trip_patch_undo_redo() -> Result<(), String> {
    let raw = ok(serde_json::to_string(&full_schema_project_json()), "encode")?;
    let parsed = ok(Project::parse(&raw), "initial Project::parse")?;
    assert!(
        parsed.warnings.is_empty(),
        "canonical schema 2.1 document must parse with zero unknown-key warnings: {:?}",
        parsed.warnings
    );

    let mut session = Session::new(parsed.clone(), 1);
    let canonical_before = ok(session.to_json(), "session.to_json before patch")?;
    let reparsed_before = ok(Project::parse(&canonical_before), "reparse before patch")?;
    assert!(
        reparsed_before.warnings.is_empty(),
        "canonical serialized JSON produced warnings: {:?}",
        reparsed_before.warnings
    );
    assert_eq!(reparsed_before, parsed);
    assert_eq!(
        ok(reparsed_before.to_json(), "second serialize before patch")?,
        canonical_before
    );

    let patches = json!([
        {
            "id": "vid-main",
            "blendMode": "overlay",
            "isGuide": false,
            "stabilization": {
                "enabled": true,
                "method": "Default",
                "params": { "smoothness": 0.65 },
                "fov": 0.9,
                "horizonLockPercent": 100.0,
                "horizonLockRoll": 0.0,
                "adaptiveZoomSeconds": 4.0,
                "framingX": 0.0,
                "framingY": 0.0,
                "lensProfile": "camera/wide.json"
            },
            "metadataPatch": {
                "customTag": "updated",
                "newFlag": true,
                "particleSystem": null
            }
        },
        {
            "id": "aud-main",
            "volume": -3.5,
            "audioPitchSemitones": 1.0,
            "audioPitchCents": -15.0,
            "metadataPatch": { "stem": "music", "ducked": true }
        },
        {
            "id": "txt-main",
            "color": "#00ffcc",
            "metadataPatch": { "tag": "lower-third" }
        },
        {
            "id": "img-main",
            "speed": 2.0,
            "crop": null,
            "metadataPatch": { "role": null, "badge": "hd" }
        },
        {
            "id": "shp-solid",
            "fillColor": "#335577",
            "cornerRadius": 24.0,
            "metadataPatch": { "palette": "ocean" }
        },
        {
            "id": "msk-main",
            "maskMode": "intersect",
            "maskExpansion": -6.0,
            "maskFeather": 12.0
        },
        {
            "id": "adj-main",
            "metadataPatch": { "gradeLabel": "updated-grade" }
        },
        {
            "id": "cmp-inst",
            "timeRemap": 1.5,
            "collapseTransformations": false
        },
        {
            "id": "lot-main",
            "speed": 0.75,
            "loopMode": "loop"
        },
        {
            "id": "nul-main",
            "isGuide": false,
            "metadataPatch": { "rigRole": "pivot" }
        },
        {
            "id": "ctl-null",
            "transform": { "x": 25.0, "y": 35.0, "width": 100.0, "height": 100.0, "rotation": 15.0 }
        },
        {
            "id": "sub-main",
            "sourceLabel": "English (CC)"
        },
        {
            "id": "gltf-main",
            "scale": 3.0,
            "roughnessOverride": 0.5
        }
    ]);

    ok(
        session.apply(
            Command::PatchItems {
                composition_id: None,
                patches_json: patches.to_string(),
                repair_transitions: false,
            },
            Some(1),
        ),
        "patchItems across all item kinds",
    )?;

    let post_patch_json = ok(session.to_json(), "to_json after patch")?;
    let post_patch_project = ok(
        Project::parse(&post_patch_json),
        "Project::parse after patch",
    )?;
    assert!(
        post_patch_project.warnings.is_empty(),
        "post-patch JSON produced warnings: {:?}",
        post_patch_project.warnings
    );
    assert_eq!(&post_patch_project, session.project());

    let before_doc: Value = ok(serde_json::from_str(&canonical_before), "decode before")?;
    let doc: Value = ok(serde_json::from_str(&post_patch_json), "decode post-patch")?;
    assert_unpatched_fields_preserved(&before_doc, &doc, &patches)?;
    let vid = find_item(&doc, "vid-main")?;
    assert_eq!(vid["blendMode"], "overlay");
    assert!(vid.get("isGuide").is_none());
    assert_eq!(vid["stabilization"]["params"]["smoothness"], 0.65);
    assert!(
        vid["stabilization"].get("keepFullFrame").is_none(),
        "keepFullFrame=false/absent must be omitted for bit-identical saved JSON"
    );
    assert_eq!(vid["audioChannelMap"], json!([0, 1]));
    assert_eq!(vid["extrusion"]["depth"], 24.0);
    assert_eq!(vid["trackMatte"]["mode"], "lumaInverted");
    assert_eq!(vid["motionBlur"]["smoothSlowMotion"], "optical-flow");
    assert_eq!(vid["look"]["id"], "look-test");
    assert_eq!(vid["inputColor"], "rec709");
    assert_eq!(vid["shadowRemoval"]["pieces"][0]["jobId"], "job-1");
    assert_eq!(vid["shadowRemoval"]["ranges"][0]["endFrame"], 30);
    assert_eq!(vid["metadata"]["customTag"], "updated");
    assert_eq!(vid["metadata"]["newFlag"], true);
    assert_eq!(vid["metadata"]["multicam"]["sequenceId"], "mc-1");
    assert!(vid["metadata"].get("particleSystem").is_none());

    let aud = find_item(&doc, "aud-main")?;
    assert_eq!(aud["volume"], -3.5);
    assert_eq!(aud["audioPitchSemitones"], 1.0);
    assert_eq!(aud["audioPitchCents"], -15.0);
    assert_eq!(aud["audioChannelMap"], json!([0]));
    assert_eq!(aud["metadata"]["stem"], "music");
    assert_eq!(aud["metadata"]["ducked"], true);

    let txt = find_item(&doc, "txt-main")?;
    assert_eq!(txt["color"], "#00ffcc");
    assert_eq!(
        txt["textAnimators"][0]["selectors"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );
    assert_eq!(txt["textPath"]["firstMargin"], 12.0);
    assert_eq!(txt["metadata"]["tag"], "lower-third");

    let img = find_item(&doc, "img-main")?;
    assert_eq!(img["speed"], 2.0);
    assert!(img.get("crop").is_none());
    assert!(img["metadata"].get("role").is_none());
    assert_eq!(img["metadata"]["badge"], "hd");

    let shp = find_item(&doc, "shp-solid")?;
    assert_eq!(shp["fillColor"], "#335577");
    assert_eq!(shp["cornerRadius"], 24.0);
    assert_eq!(shp["metadata"]["shapeModifiers"][0]["copies"], 3.0);
    assert_eq!(shp["metadata"]["palette"], "ocean");

    let msk = find_item(&doc, "msk-main")?;
    assert_eq!(msk["maskMode"], "intersect");
    assert_eq!(msk["maskExpansion"], -6.0);
    assert_eq!(msk["maskFeather"], 12.0);

    let adj = find_item(&doc, "adj-main")?;
    assert_eq!(adj["metadata"]["gradeLabel"], "updated-grade");

    let cmp = find_item(&doc, "cmp-inst")?;
    assert_eq!(cmp["timeRemap"], 1.5);
    assert!(cmp.get("collapseTransformations").is_none());
    assert_eq!(
        cmp["compositionControlOverrides"]["ctrl-title"],
        "Overridden"
    );

    let lot = find_item(&doc, "lot-main")?;
    assert_eq!(lot["speed"], 0.75);
    assert_eq!(lot["loopMode"], "loop");

    let nul = find_item(&doc, "nul-main")?;
    assert!(nul.get("isGuide").is_none());
    assert_eq!(nul["metadata"]["rigRole"], "pivot");

    let ctl = find_item(&doc, "ctl-null")?;
    assert_eq!(ctl["transform"]["rotation"], 15.0);

    let sub = find_item(&doc, "sub-main")?;
    assert_eq!(sub["sourceLabel"], "English (CC)");
    assert_eq!(sub["cues"].as_array().map(Vec::len), Some(2));

    let gltf = find_item(&doc, "gltf-main")?;
    assert_eq!(gltf["scale"], 3.0);
    assert_eq!(gltf["roughnessOverride"], 0.5);

    assert_eq!(doc["metadata"]["workingFormat"], "float32");
    assert_eq!(doc["metadata"]["colorManagement"]["workingSpace"], "ACEScg");
    assert_eq!(
        doc["timeline"]["audioBuses"].as_array().map(Vec::len),
        Some(2)
    );
    assert_eq!(doc["timeline"]["cameras"].as_array().map(Vec::len), Some(2));
    assert_eq!(doc["timeline"]["lights"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        doc["timeline"]["compositions"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(
        doc["timeline"]["compositions"][0]["cameras"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(
        doc["timeline"]["compositions"][0]["lights"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );

    ok(
        session.apply(
            Command::PatchItems {
                composition_id: None,
                patches_json: json!([{ "id": "vid-main", "audioEq": null }]).to_string(),
                repair_transitions: false,
            },
            None,
        ),
        "clear audioEq via patchItems",
    )?;
    let no_eq_json = ok(session.to_json(), "to_json without audioEq")?;
    ok(Project::parse(&no_eq_json), "parse without audioEq")?;
    let no_eq_doc: Value = ok(serde_json::from_str(&no_eq_json), "decode no_eq")?;
    let vid_no_eq = find_item(&no_eq_doc, "vid-main")?
        .as_object()
        .ok_or("vid object")?;
    assert!(
        !vid_no_eq.keys().any(|k| k.starts_with("audioEq")),
        "audioEq: null must clear all audioEq* fields"
    );

    ok(session.undo(None), "undo clear audioEq")?;
    assert_eq!(
        ok(session.to_json(), "after undo clear audioEq")?,
        post_patch_json
    );

    ok(session.undo(None), "undo patchItems")?;
    assert_eq!(
        ok(session.to_json(), "to_json after undo")?,
        canonical_before
    );

    ok(session.redo(None), "redo patchItems")?;
    assert_eq!(
        ok(session.to_json(), "to_json after redo")?,
        post_patch_json
    );
    Ok(())
}

#[test]
fn all_shape_types_and_mask_boolean_modes_round_trip() -> Result<(), String> {
    let doc = json!({
        "schemaVersion": "2.1",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [
                { "id": "tm", "order": 0, "visible": true },
                { "id": "ts", "order": 1, "visible": true }
            ],
            "items": [
                { "id": "s-rect", "type": "shape", "trackId": "ts", "from": 0, "durationInFrames": 30, "shapeType": "rectangle", "fillColor": "#112233", "cornerRadius": 6.0 },
                { "id": "s-ellipse", "type": "shape", "trackId": "ts", "from": 0, "durationInFrames": 30, "shapeType": "ellipse", "fillColor": "#223344" },
                { "id": "s-circle", "type": "shape", "trackId": "ts", "from": 0, "durationInFrames": 30, "shapeType": "circle", "fillColor": "#334455" },
                { "id": "s-tri", "type": "shape", "trackId": "ts", "from": 0, "durationInFrames": 30, "shapeType": "triangle", "direction": "left", "fillColor": "#445566" },
                { "id": "s-star", "type": "shape", "trackId": "ts", "from": 0, "durationInFrames": 30, "shapeType": "star", "points": 7.0, "innerRadius": 0.4, "fillColor": "#556677" },
                { "id": "s-poly", "type": "shape", "trackId": "ts", "from": 0, "durationInFrames": 30, "shapeType": "polygon", "points": 8.0, "fillColor": "#667788" },
                { "id": "s-heart", "type": "shape", "trackId": "ts", "from": 0, "durationInFrames": 30, "shapeType": "heart", "fillColor": "#778899" },
                { "id": "s-path", "type": "shape", "trackId": "ts", "from": 0, "durationInFrames": 30, "shapeType": "path", "pathVertices": sample_vertices(), "pathClosed": true, "fillColor": "#8899aa" },
                { "id": "m-add", "type": "shape", "isMask": true, "trackId": "tm", "from": 0, "durationInFrames": 30, "shapeType": "rectangle", "maskType": "clip", "maskMode": "add", "maskExpansion": 2.0, "transform": { "width": 200.0, "height": 100.0 } },
                { "id": "m-sub", "type": "shape", "isMask": true, "trackId": "tm", "from": 0, "durationInFrames": 30, "shapeType": "ellipse", "maskType": "alpha", "maskMode": "subtract", "maskFeather": 5.0, "maskExpansion": -3.0, "transform": { "width": 200.0, "height": 100.0 } },
                { "id": "m-int", "type": "shape", "isMask": true, "trackId": "tm", "from": 0, "durationInFrames": 30, "shapeType": "polygon", "points": 5.0, "maskType": "alpha", "maskMode": "intersect", "maskInvert": true, "transform": { "width": 200.0, "height": 100.0 } },
                { "id": "m-diff", "type": "shape", "isMask": true, "trackId": "tm", "from": 0, "durationInFrames": 30, "shapeType": "path", "pathVertices": sample_vertices(), "maskType": "alpha", "maskMode": "difference", "maskOpacity": 50.0, "transform": { "width": 200.0, "height": 100.0 } }
            ]
        }
    });
    let parsed = ok(Project::parse(&doc.to_string()), "parse shapes and masks")?;
    assert!(
        parsed.warnings.is_empty(),
        "warnings: {:?}",
        parsed.warnings
    );
    let mut session = Session::new(parsed.clone(), 1);
    let before = ok(session.to_json(), "before")?;
    assert_eq!(ok(Project::parse(&before), "reparse before")?, parsed);

    ok(
        session.apply(
            Command::PatchItems {
                composition_id: None,
                patches_json: json!([
                    { "id": "s-tri", "direction": "right" },
                    { "id": "m-diff", "maskMode": "add", "maskExpansion": 8.0 }
                ])
                .to_string(),
                repair_transitions: false,
            },
            None,
        ),
        "patch triangle and mask",
    )?;
    let after = ok(session.to_json(), "after")?;
    assert_eq!(
        &ok(Project::parse(&after), "reparse after")?,
        session.project()
    );
    ok(session.undo(None), "undo")?;
    assert_eq!(ok(session.to_json(), "undo")?, before);
    ok(session.redo(None), "redo")?;
    assert_eq!(ok(session.to_json(), "redo")?, after);
    Ok(())
}

#[test]
fn shadow_removal_ui_fields_and_legacy_metadata_round_trip_through_session() -> Result<(), String> {
    let doc = json!({
        "schemaVersion": "2.1",
        "metadata": { "width": 1920, "height": 1080, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t1", "order": 0, "visible": true }],
            "items": [
                {
                    "id": "v1",
                    "type": "video",
                    "trackId": "t1",
                    "from": 0,
                    "durationInFrames": 60,
                    "mediaId": "m1",
                    "audioSrc": "embedded",
                    "audioChannelMap": [0],
                    "particleSystem": { "birthRate": 50.0 },
                    "shapeModifiers": [{ "type": "repeater", "copies": 2 }],
                    "shadowRemoval": {
                        "mark": { "sourceFrame": 12, "x": 0.4, "y": 0.6, "radius": 0.08 },
                        "pieces": [{ "jobId": "j1", "startFrame": 0, "frames": 20, "path": "/Volumes/SSD/p0.mp4" }],
                        "ranges": [{ "jobId": "j1", "startFrame": 0, "endFrame": 20 }],
                        "pending": [{ "attemptId": "att-1", "jobId": "j2" }]
                    }
                }
            ]
        }
    });
    let mut session = ok(Session::from_json(&doc.to_string(), 1), "from_json")?;
    let before = ok(session.to_json(), "before")?;

    ok(
        session.apply(
            Command::PatchItems {
                composition_id: None,
                patches_json: json!([{
                    "id": "v1",
                    "metadataPatch": { "particleSystem": { "birthRate": 150.0 } }
                }])
                .to_string(),
                repair_transitions: false,
            },
            None,
        ),
        "patch metadata",
    )?;
    let after = ok(session.to_json(), "after")?;
    ok(Project::parse(&after), "parse after")?;

    let decoded: Value = ok(serde_json::from_str(&after), "decode after")?;
    let v1 = find_item(&decoded, "v1")?;
    assert_eq!(v1["shadowRemoval"]["mark"]["sourceFrame"], 12);
    assert_eq!(v1["shadowRemoval"]["pending"][0]["attemptId"], "att-1");
    assert_eq!(v1["shadowRemoval"]["pieces"][0]["jobId"], "j1");
    assert_eq!(v1["metadata"]["particleSystem"]["birthRate"], 150.0);
    assert_eq!(v1["metadata"]["shapeModifiers"][0]["copies"], 2.0);
    assert_eq!(v1["audioChannelMap"], json!([0]));

    ok(session.undo(None), "undo")?;
    assert_eq!(ok(session.to_json(), "restored")?, before);
    ok(session.redo(None), "redo")?;
    assert_eq!(ok(session.to_json(), "redone")?, after);
    Ok(())
}

#[test]
fn timeline_invariants_guard_patch_insert_tracks_move_and_duplicate() -> Result<(), String> {
    let raw = ok(serde_json::to_string(&full_schema_project_json()), "encode")?;
    let mut session = ok(Session::from_json(&raw, 1), "from_json")?;
    let initial_json = ok(session.to_json(), "initial")?;

    let assert_refused =
        |s: &mut Session, cmd: Command, expected_json: &str, rev: u64| -> Result<(), String> {
            let res = s.apply(cmd, None);
            assert!(
                matches!(res, Err(SessionError::Invalid { .. })),
                "expected Invalid refusal, got {res:?}"
            );
            assert_eq!(s.revision(), rev);
            assert_eq!(ok(s.to_json(), "rollback json")?, expected_json);
            ok(Project::parse(expected_json), "state remains parseable")?;
            Ok(())
        };

    let ramp = json!({ "keys": [{ "frame": 0, "speed": 1.0 }, { "frame": 30, "speed": 2.0 }] });

    assert_refused(
        &mut session,
        Command::PatchItems {
            composition_id: None,
            patches_json: json!([{ "id": "vid-main", "embeddedAudioMuted": false }]).to_string(),
            repair_transitions: false,
        },
        &initial_json,
        1,
    )?;

    assert_refused(
        &mut session,
        Command::PatchItems {
            composition_id: None,
            patches_json: json!([{ "id": "vid-main", "embeddedAudioMuted": null }]).to_string(),
            repair_transitions: false,
        },
        &initial_json,
        1,
    )?;

    assert_refused(
        &mut session,
        Command::PatchItems {
            composition_id: None,
            patches_json: json!([{
                "id": "img-main",
                "transformParent": sample_parent_binding("aud-main")
            }])
            .to_string(),
            repair_transitions: false,
        },
        &initial_json,
        1,
    )?;

    assert_refused(
        &mut session,
        Command::PatchItems {
            composition_id: None,
            patches_json: json!([{
                "id": "img-main",
                "transformParent": sample_parent_binding("adj-main")
            }])
            .to_string(),
            repair_transitions: false,
        },
        &initial_json,
        1,
    )?;

    assert_refused(
        &mut session,
        Command::PatchItems {
            composition_id: Some("comp-sub".into()),
            patches_json: json!([{ "id": "sub-vid", "speedCurve": ramp }]).to_string(),
            repair_transitions: false,
        },
        &initial_json,
        1,
    )?;

    assert_refused(
        &mut session,
        Command::PatchItems {
            composition_id: Some("comp-sub".into()),
            patches_json: json!([{
                "id": "sub-vid",
                "speedCurve": { "keys": [{ "frame": 0, "speed": 2.0 }] }
            }])
            .to_string(),
            repair_transitions: false,
        },
        &initial_json,
        1,
    )?;

    assert_refused(
        &mut session,
        Command::InsertItems {
            composition_id: None,
            items_json: json!([{
                "id": "vid-bad",
                "type": "video",
                "trackId": "t-main",
                "from": 200,
                "durationInFrames": 40,
                "mediaId": "m-vid",
                "audioSrc": "embedded",
                "speedCurve": ramp
            }])
            .to_string(),
            repair_transitions: false,
        },
        &initial_json,
        1,
    )?;

    assert_refused(
        &mut session,
        Command::InsertItems {
            composition_id: None,
            items_json: json!([{
                "id": "ctl-null",
                "type": "audio",
                "trackId": "t-audio",
                "from": 0,
                "durationInFrames": 60,
                "mediaId": "m-aud"
            }])
            .to_string(),
            repair_transitions: false,
        },
        &initial_json,
        1,
    )?;

    assert_refused(
        &mut session,
        Command::InsertItems {
            composition_id: None,
            items_json: json!([{
                "id": "bad-child",
                "type": "shape",
                "shapeType": "rectangle",
                "trackId": "t-main",
                "from": 0,
                "durationInFrames": 30,
                "transformParent": sample_parent_binding("aud-main")
            }])
            .to_string(),
            repair_transitions: false,
        },
        &initial_json,
        1,
    )?;

    assert!(!session.is_dirty());

    ok(
        session.apply(
            Command::InsertItems {
                composition_id: None,
                items_json: json!([{
                    "id": "vid-muted-track",
                    "type": "video",
                    "trackId": "t-muted",
                    "from": 0,
                    "durationInFrames": 60,
                    "mediaId": "m-vid",
                    "audioSrc": "embedded",
                    "speedCurve": ramp
                }])
                .to_string(),
                repair_transitions: false,
            },
            None,
        ),
        "speedCurve clip on muted track succeeds",
    )?;
    let with_muted_clip = ok(session.to_json(), "with muted track clip")?;
    ok(Project::parse(&with_muted_clip), "parse muted track clip")?;

    assert_refused(
        &mut session,
        Command::PatchItems {
            composition_id: None,
            patches_json: json!([{ "id": "vid-muted-track", "trackId": "t-main" }]).to_string(),
            repair_transitions: false,
        },
        &with_muted_clip,
        2,
    )?;

    assert_refused(
        &mut session,
        Command::MoveItems {
            composition_id: None,
            moves: vec![MoveItemTarget {
                item_id: "vid-muted-track".into(),
                new_from: 10,
                new_track_id: Some("t-main".into()),
            }],
            repair_transitions: false,
        },
        &with_muted_clip,
        2,
    )?;

    assert_refused(
        &mut session,
        Command::DuplicateItems {
            composition_id: None,
            copies: vec![DuplicateItemSpec {
                source_id: "vid-muted-track".into(),
                new_id: "vid-muted-dup".into(),
                new_from: 100,
                new_track_id: "t-main".into(),
                new_linked_group_id: None,
                new_origin_id: None,
            }],
            copy_transitions: false,
            copy_keyframes: false,
        },
        &with_muted_clip,
        2,
    )?;

    let mut unmuted_tracks = full_schema_project_json()["timeline"]["tracks"].clone();
    if let Some(arr) = unmuted_tracks.as_array_mut() {
        for t in arr {
            if t["id"] == "t-muted" {
                t["muted"] = json!(false);
            }
        }
    }
    assert_refused(
        &mut session,
        Command::SetTracks {
            composition_id: None,
            tracks_json: unmuted_tracks.to_string(),
            prune_orphans: false,
        },
        &with_muted_clip,
        2,
    )?;

    ok(
        session.apply(
            Command::PatchItems {
                composition_id: Some("comp-sub".into()),
                patches_json: json!([{
                    "id": "sub-vid",
                    "embeddedAudioMuted": true,
                    "speedCurve": ramp
                }])
                .to_string(),
                repair_transitions: false,
            },
            None,
        ),
        "muted speedCurve in nested composition succeeds",
    )?;
    ok(
        Project::parse(&ok(session.to_json(), "nested curve json")?),
        "nested curve parseable",
    )?;

    ok(session.undo(Some("comp-sub")), "undo nested curve")?;
    assert_eq!(ok(session.to_json(), "after nested undo")?, with_muted_clip);
    ok(session.undo(None), "undo muted track clip")?;
    assert_eq!(ok(session.to_json(), "back to initial")?, initial_json);

    ok(
        session.apply(
            Command::PatchItems {
                composition_id: None,
                patches_json: json!([{
                    "id": "vid-rev",
                    "isReversed": false,
                    "volume": -60.0,
                    "speedCurve": ramp
                }])
                .to_string(),
                repair_transitions: false,
            },
            None,
        ),
        "silent -60 dB clip accepts non-constant speedCurve",
    )?;
    let silent_json = ok(session.to_json(), "silent json")?;
    ok(Project::parse(&silent_json), "silent clip parseable")?;

    let rev_after_silent = session.revision();
    assert_refused(
        &mut session,
        Command::PatchItems {
            composition_id: None,
            patches_json: json!([{ "id": "vid-rev", "volume": -10.0 }]).to_string(),
            repair_transitions: false,
        },
        &silent_json,
        rev_after_silent,
    )?;

    ok(session.undo(None), "undo silent speedCurve")?;
    assert_eq!(ok(session.to_json(), "restored before kf")?, initial_json);

    ok(
        session.apply(
            Command::SetItemKeyframes {
                composition_id: None,
                item_id: "vid-rev".into(),
                keyframes_json: Some(
                    json!({
                        "itemId": "vid-rev",
                        "lanes": [{
                            "property": "volume",
                            "keyframes": [{ "frame": 0.0, "value": -60.0, "easing": "linear" }]
                        }]
                    })
                    .to_string(),
                ),
            },
            None,
        ),
        "add volume keyframe lane",
    )?;
    let with_vol_kf_json = ok(session.to_json(), "with volume kf")?;
    ok(Project::parse(&with_vol_kf_json), "vol kf state parseable")?;
    let rev_with_kf = session.revision();
    assert_refused(
        &mut session,
        Command::PatchItems {
            composition_id: None,
            patches_json: json!([{
                "id": "vid-rev",
                "isReversed": false,
                "volume": -60.0,
                "speedCurve": ramp
            }])
            .to_string(),
            repair_transitions: false,
        },
        &with_vol_kf_json,
        rev_with_kf,
    )?;

    ok(session.undo(None), "undo volume kf")?;
    assert_eq!(ok(session.to_json(), "final restore")?, initial_json);
    Ok(())
}

#[test]
fn stabilization_keep_full_frame_roundtrip_undo_and_hash_stability() -> Result<(), String> {
    let base_json = json!({
        "schemaVersion": "2.1",
        "id": "stab-full-frame",
        "name": "Stabilization Full Frame",
        "metadata": { "width": 1080, "height": 1920, "fps": 30, "backgroundColor": "#000000" },
        "media": { "m1": "/tmp/clip.mp4" },
        "timeline": {
            "tracks": [
                { "id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
            ],
            "items": [
                {
                    "id": "v1",
                    "type": "video",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 60,
                    "mediaId": "m1",
                    "sourceWidth": 3840,
                    "sourceHeight": 2880,
                    "sourceFps": 30,
                    "sourceStart": 0,
                    "sourceDuration": 120,
                    "speed": 1,
                    "stabilization": {
                        "enabled": true,
                        "method": "Default",
                        "params": { "smoothness": 0.5 },
                        "fov": 1.0,
                        "horizonLockPercent": 0.0,
                        "horizonLockRoll": 0.0,
                        "adaptiveZoomSeconds": 4.0
                    }
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    })
    .to_string();

    let mut session = ok(Session::from_json(&base_json, 1), "from_json")?;
    let initial_saved = ok(session.to_json(), "initial save")?;
    let initial_doc: Value = ok(serde_json::from_str(&initial_saved), "decode initial")?;
    assert!(
        find_item(&initial_doc, "v1")?["stabilization"]
            .get("keepFullFrame")
            .is_none(),
        "keepFullFrame absent must remain omitted on save"
    );
    let hashes_default = ok(Project::parse(&initial_saved), "parse default")?
        .visual_frame_hashes((270, 480), &Default::default());

    ok(
        session.apply(
            Command::PatchItems {
                composition_id: None,
                patches_json: json!([{
                    "id": "v1",
                    "stabilization": {
                        "enabled": true,
                        "method": "Default",
                        "params": { "smoothness": 0.5 },
                        "fov": 1.0,
                        "horizonLockPercent": 0.0,
                        "horizonLockRoll": 0.0,
                        "adaptiveZoomSeconds": 4.0,
                        "keepFullFrame": true
                    }
                }])
                .to_string(),
                repair_transitions: false,
            },
            None,
        ),
        "enable keepFullFrame",
    )?;
    let full_saved = ok(session.to_json(), "save keepFullFrame=true")?;
    let full_doc: Value = ok(serde_json::from_str(&full_saved), "decode full")?;
    assert_eq!(
        find_item(&full_doc, "v1")?["stabilization"]["keepFullFrame"],
        Value::Bool(true)
    );
    let parsed_full = ok(Project::parse(&full_saved), "parse full")?;
    let hashes_full = parsed_full.visual_frame_hashes((270, 480), &Default::default());
    assert_ne!(
        hashes_default, hashes_full,
        "keepFullFrame=true must change render frame hashes"
    );

    ok(session.undo(None), "undo keepFullFrame")?;
    assert_eq!(ok(session.to_json(), "after undo")?, initial_saved);

    ok(session.redo(None), "redo keepFullFrame")?;
    assert_eq!(ok(session.to_json(), "after redo")?, full_saved);
    Ok(())
}
