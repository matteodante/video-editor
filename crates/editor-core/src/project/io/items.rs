use super::super::{
    ProjectError, refuse,
    types::{
        AdjustmentLayer, AutoOrientMode, ClipLook, Content, Controller, EmbeddedAudio,
        ExtrusionBevelStyle, ExtrusionMaterial, ExtrusionSettings, GltfModelRef, Item, Layer,
        MaskBooleanMode, MaskLayer, MaskShapeKind, MotionBlurSpec, ShadowPiece, ShadowRange,
        StabilizationSettings, TrackMatte, TrackMatteMode, TriangleDirection,
    },
};
use super::audio::{audio_ducking_from_value, audio_eq_from_item_map, audio_item, channel_map};
use super::helpers::{
    flag, number, object, opt_metadata, parse_mask_vertices, required_number, string,
    warn_unknown_keys, whole_frames,
};
use super::keyframes::{parse_motion_layers_with_warnings, parse_motion_modifiers_with_warnings};
use super::properties::{
    binding, crop, effects, live_preview, parse_corner_pin, parse_layer_styles, parse_transform_3d,
    transform,
};
use super::templates::control_overrides;
use super::text_shape::{
    SHAPE_ITEM_KEYS, SUBTITLE_ITEM_KEYS, TEXT_ITEM_KEYS, shape_style, subtitle_segment, text_style,
};
use crate::lottie::{LoopMode, LottieTiming};
use crate::pin::CornerPin;
use crate::time::to_rate;
use crate::timeline::motion_blur::SmoothSlowMotion;
use crate::timeline::position::ClipTiming;
use crate::timeline::speed::{Ease, EaseSlice, SpeedCurve, SpeedKey};
use crate::timeline::video::VideoClip;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

const ITEM_KEYS: &[&str] = &[
    "id",
    "trackId",
    "from",
    "durationInFrames",
    "label",
    "type",
    "originId",
    "linkedGroupId",
    "mediaId",
    "src",
    "sourceWidth",
    "sourceHeight",
    "transform",
    "transform3d",
    "extrusion",
    "collapseTransformations",
    "crop",
    "blendMode",
    "effects",
    "layerStyles",
    "isGuide",
    "autoOrient",
    "timeRemap",
    "transformParent",
    "motionLayers",
    "motionModifiers",
    "cornerPin",
    "livePreview",
    "metadata",
    "trackMatte",
];

const IMAGE_ITEM_KEYS: &[&str] = &["speed"];

const COMPOSITION_ITEM_KEYS: &[&str] = &[
    "compositionId",
    "compositionWidth",
    "compositionHeight",
    "compositionControlOverrides",
    "sourceStart",
    "sourceEnd",
    "sourceDuration",
    "sourceFps",
    "trimStart",
    "trimEnd",
    "offset",
    "speed",
    "fadeIn",
    "fadeOut",
];

const VIDEO_ITEM_KEYS: &[&str] = &[
    "src",
    "audioSrc",
    "thumbnailUrl",
    "offset",
    "embeddedAudioMuted",
    "trimStart",
    "trimEnd",
    "sourceStart",
    "sourceEnd",
    "sourceDuration",
    "sourceFps",
    "speed",
    "speedCurve",
    "sourceFrameOffset",
    "isReversed",
    "fadeIn",
    "fadeOut",
    "volume",
    "audioFadeIn",
    "audioFadeOut",
    "audioFadeInCurve",
    "audioFadeOutCurve",
    "audioFadeInCurveX",
    "audioFadeOutCurveX",
    "audioPitchSemitones",
    "audioPitchCents",
    "audioDucking",
    "originId",
    "linkedGroupId",
    "stabilization",
    "inputColor",
    "look",
    "motionBlur",
    "shadowRemoval",
    "audioChannelMap",
];

const LOTTIE_ITEM_KEYS: &[&str] = &[
    "src",
    "thumbnailUrl",
    "frameRate",
    "totalFrames",
    "loop",
    "reversed",
    "loopMode",
    "segmentStart",
    "segmentEnd",
    "speed",
    "animationId",
    "themeId",
    "textOverrides",
    "colorOverrides",
    "slotOverrides",
];

const GLTF_ITEM_KEYS: &[&str] = &[
    "scale",
    "iblIntensity",
    "castsShadows",
    "receivesShadows",
    "metallicOverride",
    "roughnessOverride",
    "baseColorTint",
];

const MASK_KEYS: &[&str] = &[
    "id",
    "trackId",
    "from",
    "durationInFrames",
    "label",
    "type",
    "originId",
    "linkedGroupId",
    "shapeType",
    "fillColor",
    "fillEnabled",
    "strokeColor",
    "strokeWidth",
    "strokeEnabled",
    "strokeLineCap",
    "strokeLineJoin",
    "strokeMiterLimit",
    "taperStartWidth",
    "taperEndWidth",
    "taperStartLength",
    "taperEndLength",
    "blendMode",
    "isMask",
    "maskType",
    "maskMode",
    "maskExpansion",
    "maskInvert",
    "maskOpacity",
    "maskFeather",
    "cornerRadius",
    "direction",
    "points",
    "innerRadius",
    "pathVertices",
    "pathClosed",
    "transform",
    "transformParent",
    "motionLayers",
    "motionModifiers",
    "livePreview",
    "metadata",
];

const CONTROLLER_KEYS: &[&str] = &[
    "id",
    "trackId",
    "from",
    "durationInFrames",
    "label",
    "type",
    "originId",
    "linkedGroupId",
    "controllerKind",
    "transform",
    "transformParent",
    "motionLayers",
    "motionModifiers",
    "livePreview",
    "metadata",
];

fn fade_seconds(map: &Map<String, Value>, key: &str, what: &str) -> Result<f64, ProjectError> {
    match number(map, key, what)? {
        None => Ok(0.0),
        Some(v) if v.is_finite() && v >= 0.0 => Ok(v),
        Some(v) => Err(refuse(format!(
            "{what}: `{key}` is {v}, not a non-negative number"
        ))),
    }
}

fn parse_stabilization(
    value: Option<&Value>,
    what: &str,
) -> Result<Option<StabilizationSettings>, ProjectError> {
    let Some(v) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let obj = object(v, &format!("{what}'s `stabilization`"))?;
    let enabled = flag(obj, "enabled", what)?.unwrap_or(false);
    let method = match obj.get("method") {
        None | Some(Value::Null) => "Default".to_string(),
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        Some(other) => {
            return Err(refuse(format!(
                "{what} has invalid `stabilization.method: {other}`, expected non-empty string"
            )));
        }
    };
    let mut params = BTreeMap::new();
    if let Some(p) = obj.get("params").filter(|v| !v.is_null()) {
        let p_obj = object(p, &format!("{what}'s `stabilization.params`"))?;
        for (k, val) in p_obj {
            if let Some(num) = val.as_f64().filter(|n| n.is_finite()) {
                params.insert(k.clone(), num);
            } else if let Some(b) = val.as_bool() {
                params.insert(k.clone(), if b { 1.0 } else { 0.0 });
            } else if !val.is_null() {
                return Err(refuse(format!(
                    "{what} has invalid `stabilization.params.{k}`: {val}"
                )));
            }
        }
    }
    let finite_or = |key: &str, default: f64| -> Result<f64, ProjectError> {
        match number(obj, key, what)? {
            Some(n) if n.is_finite() => Ok(n),
            Some(n) => Err(refuse(format!(
                "{what} has non-finite `stabilization.{key}`: {n}"
            ))),
            None => Ok(default),
        }
    };
    let fov = finite_or("fov", 1.0)?;
    let horizon_lock_percent = finite_or("horizonLockPercent", 0.0)?;
    let horizon_lock_roll = finite_or("horizonLockRoll", 0.0)?;
    let adaptive_zoom_seconds = finite_or("adaptiveZoomSeconds", 4.0)?;
    let framing_x = number(obj, "framingX", what)?;
    let framing_y = number(obj, "framingY", what)?;
    let lens_profile = match obj.get("lensProfile") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::String(_)) => None,
        Some(other) => {
            return Err(refuse(format!(
                "{what} has invalid `stabilization.lensProfile`: {other}"
            )));
        }
    };
    Ok(Some(StabilizationSettings {
        enabled,
        method,
        params,
        fov,
        horizon_lock_percent,
        horizon_lock_roll,
        adaptive_zoom_seconds,
        framing_x,
        framing_y,
        lens_profile,
    }))
}

fn parse_shadow_removal(
    value: Option<&Value>,
    what: &str,
) -> Result<(Vec<ShadowPiece>, Vec<ShadowRange>), ProjectError> {
    let Some(v) = value.filter(|v| !v.is_null()) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let obj = object(v, &format!("{what}'s `shadowRemoval`"))?;
    let mut pieces = Vec::new();
    if let Some(pieces_val) = obj.get("pieces").filter(|v| !v.is_null()) {
        let arr = pieces_val
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `shadowRemoval.pieces` must be a list")))?;
        pieces.reserve(arr.len());
        for (i, entry) in arr.iter().enumerate() {
            let p_what = format!("{what}'s `shadowRemoval.pieces[{i}]`");
            let p = object(entry, &p_what)?;
            let start_frame = whole_frames(p, "startFrame", &p_what)?;
            if start_frame < 0 {
                return Err(refuse(format!(
                    "{p_what}: `startFrame` must be non-negative"
                )));
            }
            let frames = whole_frames(p, "frames", &p_what)?;
            if frames < 1 {
                return Err(refuse(format!("{p_what}: `frames` must be positive")));
            }
            let job_id = p
                .get("jobId")
                .or_else(|| p.get("id"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let path = p
                .get("path")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let file_name = p
                .get("fileName")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            pieces.push(ShadowPiece {
                job_id,
                start_frame,
                frames,
                file_name,
                path,
            });
        }
    }
    let mut ranges = Vec::new();
    if let Some(ranges_val) = obj.get("ranges").filter(|v| !v.is_null()) {
        let arr = ranges_val
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `shadowRemoval.ranges` must be a list")))?;
        ranges.reserve(arr.len());
        for (i, entry) in arr.iter().enumerate() {
            let r_what = format!("{what}'s `shadowRemoval.ranges[{i}]`");
            let r = object(entry, &r_what)?;
            let start_frame = whole_frames(r, "startFrame", &r_what)?;
            if start_frame < 0 {
                return Err(refuse(format!(
                    "{r_what}: `startFrame` must be non-negative"
                )));
            }
            let end_frame = whole_frames(r, "endFrame", &r_what)?;
            let job_id = r
                .get("jobId")
                .or_else(|| r.get("id"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if end_frame > start_frame && !job_id.is_empty() {
                ranges.push(ShadowRange {
                    job_id,
                    start_frame,
                    end_frame,
                });
            }
        }
    }
    Ok((pieces, ranges))
}

fn parse_speed_curve(
    value: Option<&Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<SpeedCurve>, ProjectError> {
    let Some(v) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let s_what_root = format!("{what}'s `speedCurve`");
    let obj = object(v, &s_what_root)?;
    warn_unknown_keys(obj, &["keys"], &s_what_root, warnings);
    let keys_val = obj
        .get("keys")
        .and_then(Value::as_array)
        .ok_or_else(|| refuse(format!("{what}'s `speedCurve` must have a `keys` list")))?;
    let mut keys = Vec::with_capacity(keys_val.len());
    for (i, entry) in keys_val.iter().enumerate() {
        let k_what = format!("{what}'s `speedCurve.keys[{i}]`");
        let k = object(entry, &k_what)?;
        warn_unknown_keys(
            k,
            &["frame", "speed", "ease", "easeSlice"],
            &k_what,
            warnings,
        );
        let frame = whole_frames(k, "frame", &k_what)?;
        let speed = required_number(k, "speed", &k_what)?;
        let ease = match k.get("ease").filter(|v| !v.is_null()) {
            None => None,
            Some(Value::String(s)) => Some(
                Ease::parse(s)
                    .ok_or_else(|| refuse(format!("{k_what} has unknown `ease: {s}`")))?,
            ),
            Some(other) => {
                return Err(refuse(format!("{k_what} has invalid `ease`: {other}")));
            }
        };
        let ease_slice = match k.get("easeSlice").filter(|v| !v.is_null()) {
            None => None,
            Some(s_val) => {
                let s_what = format!("{k_what}'s `easeSlice`");
                let s_obj = object(s_val, &s_what)?;
                warn_unknown_keys(
                    s_obj,
                    &["offset", "length", "from", "to"],
                    &s_what,
                    warnings,
                );
                Some(EaseSlice {
                    offset: whole_frames(s_obj, "offset", &s_what)?,
                    length: whole_frames(s_obj, "length", &s_what)?,
                    from: required_number(s_obj, "from", &s_what)?,
                    to: required_number(s_obj, "to", &s_what)?,
                })
            }
        };
        keys.push(SpeedKey {
            frame,
            speed,
            ease,
            ease_slice,
        });
    }
    SpeedCurve::new(keys)
        .map(Some)
        .map_err(|e| refuse(format!("{what}'s `speedCurve` is invalid: {}", e.0)))
}

fn parse_motion_blur(
    value: Option<&Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<MotionBlurSpec>, ProjectError> {
    let Some(v) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let mb_what = format!("{what}'s `motionBlur`");
    let obj = object(v, &mb_what)?;
    warn_unknown_keys(
        obj,
        &[
            "shutterDegrees",
            "smoothSlowMotion",
            "blendSlowMotion",
            "flowDetail",
            "flowEdges",
        ],
        &mb_what,
        warnings,
    );
    let shutter_degrees = required_number(obj, "shutterDegrees", &mb_what)?;
    if !shutter_degrees.is_finite() || !(0.0..=360.0).contains(&shutter_degrees) {
        return Err(refuse(format!(
            "{what}'s `motionBlur.shutterDegrees` must be in 0..=360, got {shutter_degrees}"
        )));
    }
    let smooth_slow_motion = match obj.get("smoothSlowMotion").filter(|v| !v.is_null()) {
        None => match flag(obj, "blendSlowMotion", &mb_what)? {
            Some(true) => Some(SmoothSlowMotion::Blend),
            _ => None,
        },
        Some(Value::String(s)) => match s.as_str() {
            "blend" => Some(SmoothSlowMotion::Blend),
            "optical-flow" => Some(SmoothSlowMotion::OpticalFlow),
            _ => {
                return Err(refuse(format!(
                    "{what}'s `motionBlur.smoothSlowMotion` is unknown: {s}"
                )));
            }
        },
        Some(other) => {
            return Err(refuse(format!(
                "{what} has invalid `motionBlur.smoothSlowMotion`: {other}"
            )));
        }
    };
    let high_detail = match obj.get("flowDetail").filter(|v| !v.is_null()) {
        None => false,
        Some(Value::String(s)) => match s.as_str() {
            "normal" => false,
            "high" => true,
            _ => {
                return Err(refuse(format!(
                    "{what}'s `motionBlur.flowDetail` must be normal or high, got {s}"
                )));
            }
        },
        Some(other) => {
            return Err(refuse(format!(
                "{what} has invalid `motionBlur.flowDetail`: {other}"
            )));
        }
    };
    let nearest_edges = match obj.get("flowEdges").filter(|v| !v.is_null()) {
        None => false,
        Some(Value::String(s)) => match s.as_str() {
            "mix" => false,
            "nearest" => true,
            _ => {
                return Err(refuse(format!(
                    "{what}'s `motionBlur.flowEdges` must be mix or nearest, got {s}"
                )));
            }
        },
        Some(other) => {
            return Err(refuse(format!(
                "{what} has invalid `motionBlur.flowEdges`: {other}"
            )));
        }
    };
    Ok(Some(MotionBlurSpec {
        shutter_degrees,
        smooth_slow_motion,
        high_detail,
        nearest_edges,
    }))
}

fn parse_source_frame_offset(
    value: Option<&Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<crate::timeline::position::Remainder>, ProjectError> {
    let Some(v) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let s_what = format!("{what}'s `sourceFrameOffset`");
    let obj = object(v, &s_what)?;
    warn_unknown_keys(obj, &["num", "den"], &s_what, warnings);
    let num = whole_frames(obj, "num", &s_what)?;
    let den = whole_frames(obj, "den", &s_what)?;
    if den < 1 || num < 0 || num >= den {
        return Err(refuse(format!(
            "{s_what} must have 0 <= num < den and den >= 1, got {num}/{den}"
        )));
    }
    Ok((num > 0).then_some(crate::timeline::position::Remainder { num, den }))
}

fn video_content(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Content, ProjectError> {
    let remainder = parse_source_frame_offset(map.get("sourceFrameOffset"), what, warnings)?;
    let speed_curve = parse_speed_curve(map.get("speedCurve"), what, warnings)?;
    let motion_blur = parse_motion_blur(map.get("motionBlur"), what, warnings)?;
    let stabilization = parse_stabilization(map.get("stabilization"), what)?;
    let (shadow_pieces, shadow_ranges) = parse_shadow_removal(map.get("shadowRemoval"), what)?;
    let input_color = match map.get("inputColor") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s == "none" || s.is_empty() => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(v) => {
            return Err(refuse(format!(
                "{what} has invalid `inputColor: {v}`, expected string"
            )));
        }
    };
    let look = match map.get("look") {
        None | Some(Value::Null) => None,
        Some(Value::Object(obj)) => {
            let id = match obj.get("id") {
                Some(Value::String(s)) if !s.is_empty() => s.clone(),
                _ => {
                    return Err(refuse(format!(
                        "{what}'s `look` must have a non-empty string `id`"
                    )));
                }
            };
            let intensity = match obj.get("intensity").or_else(|| obj.get("blend")) {
                None | Some(Value::Null) => 1.0,
                Some(Value::Number(n)) => {
                    let v = n.as_f64().unwrap_or(1.0);
                    if !v.is_finite() {
                        return Err(refuse(format!("{what}'s `look.intensity` is not finite")));
                    }
                    v.clamp(0.0, 1.0)
                }
                Some(v) => {
                    return Err(refuse(format!("{what} has invalid `look.intensity: {v}`")));
                }
            };
            let blue_fastest = obj.get("blueFastest").and_then(Value::as_bool) == Some(true)
                || obj.get("entryOrder").and_then(Value::as_str) == Some("blue-fastest");
            let cube = match obj.get("cube") {
                None | Some(Value::Null) => None,
                Some(Value::String(text)) => {
                    if let Err(err) = crate::cube::parse_cube(text, blue_fastest) {
                        return Err(refuse(format!(
                            "{what} has invalid `.cube` in `look`: {err}"
                        )));
                    }
                    Some(text.clone())
                }
                Some(v) => return Err(refuse(format!("{what} has invalid `look.cube: {v}`"))),
            };
            Some(ClipLook {
                id,
                intensity,
                cube,
                blue_fastest,
            })
        }
        Some(v) => {
            return Err(refuse(format!(
                "{what} has invalid `look: {v}`, expected object"
            )));
        }
    };
    let is_reversed = flag(map, "isReversed", what)? == Some(true);
    if is_reversed && speed_curve.is_some() {
        return Err(refuse(format!(
            "{what} is reversed and has a speed curve, which cannot be combined"
        )));
    }
    if is_reversed && motion_blur.is_some() {
        return Err(refuse(format!(
            "{what} is reversed and has motion blur, which cannot be combined"
        )));
    }
    let positive = |key: &str| -> Result<Option<f64>, ProjectError> {
        match number(map, key, what)? {
            Some(v) if !(v.is_finite() && v > 0.0) => Err(refuse(format!(
                "{what}: `{key}` is {v}, not a positive number"
            ))),
            v => Ok(v),
        }
    };
    let from = whole_frames(map, "from", what)?;
    let duration = whole_frames(map, "durationInFrames", what)?;
    let source_start = number(map, "sourceStart", what)?;
    let span_source_start = match source_start {
        Some(v) => v,
        None => match number(map, "trimStart", what)? {
            Some(v) => v,
            None => number(map, "offset", what)?.unwrap_or(0.0),
        },
    };
    let source_fps = positive("sourceFps")?;
    let clip = VideoClip {
        timing: ClipTiming {
            curve_kind: true,
            source_start: Some(span_source_start),
            source_end: number(map, "sourceEnd", what)?,
            source_rate: source_fps.map(to_rate),
            speed: positive("speed")?,
            speed_curve,
            remainder,
            reversed: is_reversed,
            duration_in_frames: Some(duration as f64),
        },
        from,
        span_from: from,
        span_source_start,
        duration_in_frames: duration as f64,
        source_fps,
        source_duration: number(map, "sourceDuration", what)?,
    };
    let embedded_muted = flag(map, "embeddedAudioMuted", what)? == Some(true);
    let has_src = map
        .get("src")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
        || map
            .get("audioSrc")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
    let volume = number(map, "volume", what)?.unwrap_or(0.0);
    let speaks = !embedded_muted && has_src && volume > -59.9;
    let fade = |side: &str| -> Result<(f64, f64, f64), ProjectError> {
        Ok((
            number(map, &format!("audioFade{side}"), what)?.unwrap_or(0.0),
            number(map, &format!("audioFade{side}Curve"), what)?.unwrap_or(0.0),
            number(map, &format!("audioFade{side}CurveX"), what)?.unwrap_or(0.52),
        ))
    };
    let pitch_cents = number(map, "audioPitchCents", what)?.unwrap_or(0.0);
    let pitch_semitones =
        number(map, "audioPitchSemitones", what)?.unwrap_or(0.0) + pitch_cents / 100.0;
    let embedded_audio = EmbeddedAudio {
        muted: embedded_muted,
        has_src,
        volume,
        fade_in: fade("In")?,
        fade_out: fade("Out")?,
        speed: clip.timing.speed.unwrap_or(1.0),
        is_reversed,
        pitch_semitones,
        pitch_cents,
        source_start_exact: if is_reversed {
            span_source_start.max(0.0)
        } else {
            crate::timeline::position::exact_video_source_start(span_source_start, remainder)
        },
        source_fps,
        eq: audio_eq_from_item_map(map),
        ducking: map
            .get("audioDucking")
            .filter(|v| !v.is_null())
            .and_then(audio_ducking_from_value),
        channel_map: channel_map(map, what)?,
    };
    Ok(Content::Video {
        media_id: string(map, "mediaId", what)?.to_string(),
        clip,
        speaks,
        embedded_audio: Box::new(embedded_audio),
        input_color,
        look,
        stabilization: stabilization.map(Box::new),
        motion_blur,
        shadow_pieces,
        shadow_ranges,
    })
}

fn lottie_content(map: &Map<String, Value>, what: &str) -> Result<Content, ProjectError> {
    for key in ["animationId", "themeId"] {
        if map.get(key).is_some_and(|v| !v.is_null()) {
            return Err(refuse(format!(
                "{what} is a Lottie with `{key}`, which v2 does not draw yet"
            )));
        }
    }
    for key in ["textOverrides", "colorOverrides", "slotOverrides"] {
        if map
            .get(key)
            .is_some_and(|v| v.as_object().is_none_or(|o| !o.is_empty()))
        {
            return Err(refuse(format!(
                "{what} is a Lottie with `{key}`, which v2 does not draw yet"
            )));
        }
    }
    let loop_mode = match map.get("loopMode") {
        None | Some(Value::Null) => LoopMode::Loop,
        Some(v) => match v.as_str() {
            Some("loop") => LoopMode::Loop,
            Some("pingpong") => LoopMode::PingPong,
            _ => {
                return Err(refuse(format!(
                    "{what} has `loopMode: {v}`, which 0.1.11 does not have"
                )));
            }
        },
    };
    let required = |key: &str| {
        number(map, key, what)?.ok_or_else(|| refuse(format!("{what} is a Lottie without `{key}`")))
    };
    Ok(Content::Lottie {
        media_id: string(map, "mediaId", what)?.to_string(),
        timing: LottieTiming {
            total_frames: required("totalFrames")?,
            frame_rate: required("frameRate")?,
            speed: number(map, "speed", what)?.unwrap_or(1.0),
            looped: flag(map, "loop", what)?.unwrap_or(true),
            reversed: flag(map, "reversed", what)?.unwrap_or(false),
            loop_mode,
            segment_start: number(map, "segmentStart", what)?,
            segment_end: number(map, "segmentEnd", what)?,
        },
    })
}

fn composition_content(map: &Map<String, Value>, what: &str) -> Result<Content, ProjectError> {
    let size = |key: &str| -> Result<f64, ProjectError> {
        let v = required_number(map, key, what)?;
        if v.fract() != 0.0 || v < 1.0 {
            return Err(refuse(format!(
                "{what}: `{key}` {v} is not a whole size, which v2 does not draw yet"
            )));
        }
        Ok(v)
    };
    let start = ["sourceStart", "trimStart", "offset"]
        .iter()
        .find_map(|k| number(map, k, what).transpose())
        .transpose()?
        .unwrap_or(0.0);
    if start.fract() != 0.0 {
        return Err(refuse(format!(
            "{what} starts its composition at the frame {start}, not a whole frame"
        )));
    }
    Ok(Content::Composition {
        id: string(map, "compositionId", what)?.to_string(),
        width: size("compositionWidth")?,
        height: size("compositionHeight")?,
        source_start: start as i64,
        speed: number(map, "speed", what)?.unwrap_or(1.0),
        source_fps: number(map, "sourceFps", what)?,
    })
}

/// The item's `linkedGroupId`, tying paired A/V clips together.
pub(super) fn linked_group(map: &Map<String, Value>) -> Option<String> {
    map.get("linkedGroupId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// The item's `originId`, shared by split halves of one take for slide continuity.
pub(super) fn origin_id(map: &Map<String, Value>) -> Option<String> {
    map.get("originId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn mask(
    map: &Map<String, Value>,
    id: String,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<MaskLayer, ProjectError> {
    warn_unknown_keys(map, MASK_KEYS, what, warnings);
    if flag(map, "isMask", what)? != Some(true) {
        return Err(refuse(format!(
            "{what} is a shape that draws, which v2 does not draw yet"
        )));
    }
    let shape = match string(map, "shapeType", what)? {
        "rectangle" => MaskShapeKind::Rectangle,
        "ellipse" => MaskShapeKind::Ellipse,
        "circle" => MaskShapeKind::Circle,
        "triangle" => MaskShapeKind::Triangle(match map.get("direction") {
            None | Some(Value::Null) => TriangleDirection::Up,
            Some(v) => match v.as_str() {
                Some("up") => TriangleDirection::Up,
                Some("down") => TriangleDirection::Down,
                Some("left") => TriangleDirection::Left,
                Some("right") => TriangleDirection::Right,
                _ => return Err(refuse(format!("{what} has `direction: {v}`"))),
            },
        }),
        "star" => MaskShapeKind::Star {
            points: number(map, "points", what)?.unwrap_or(5.0),
            inner_radius: number(map, "innerRadius", what)?.unwrap_or(0.5),
        },
        "polygon" => MaskShapeKind::Polygon {
            points: number(map, "points", what)?.unwrap_or(6.0),
        },
        "heart" => MaskShapeKind::Heart,
        "path" => MaskShapeKind::Path(parse_mask_vertices(map, what, warnings)?),
        other => {
            return Err(refuse(format!(
                "{what} is a {other} mask, which v2 does not draw yet"
            )));
        }
    };
    let aspect_locked = match map.get("transform").and_then(Value::as_object) {
        Some(t) => flag(t, "aspectRatioLocked", what)?.unwrap_or(true),
        None => true,
    };
    let clip = match map.get("maskType") {
        None | Some(Value::Null) => true,
        Some(v) => match v.as_str() {
            Some("clip") => true,
            Some("alpha") => false,
            _ => return Err(refuse(format!("{what} has `maskType: {v}`"))),
        },
    };
    let boolean_mode = match map.get("maskMode") {
        None | Some(Value::Null) => MaskBooleanMode::Add,
        Some(v) => match v.as_str() {
            Some("add") => MaskBooleanMode::Add,
            Some("subtract") => MaskBooleanMode::Subtract,
            Some("intersect") => MaskBooleanMode::Intersect,
            Some("difference") => MaskBooleanMode::Difference,
            _ => return Err(refuse(format!("{what} has unknown `maskMode: {v}`"))),
        },
    };
    let expansion = number(map, "maskExpansion", what)?.unwrap_or(0.0);
    let feather = if clip {
        0.0
    } else {
        number(map, "maskFeather", what)?.unwrap_or(0.0).max(0.0)
    };
    let transform = map
        .get("transform")
        .map(|v| transform(v, what, warnings))
        .transpose()?;
    if transform.is_none_or(|t| t.width.is_none() || t.height.is_none()) {
        return Err(refuse(format!("{what} is a mask without its size")));
    }
    let live = live_preview(map, what, true, false, warnings)?;
    Ok(MaskLayer {
        track_id: string(map, "trackId", what)?.to_string(),
        from: whole_frames(map, "from", what)?,
        duration_in_frames: whole_frames(map, "durationInFrames", what)?,
        shape,
        transform,
        clip,
        boolean_mode,
        expansion,
        invert: flag(map, "maskInvert", what)?.unwrap_or(false),
        opacity: number(map, "maskOpacity", what)?
            .unwrap_or(100.0)
            .clamp(0.0, 100.0)
            / 100.0,
        feather,
        corner_radius: number(map, "cornerRadius", what)?.unwrap_or(0.0),
        aspect_locked,
        parent: binding(map, what, warnings)?,
        motion_layers: parse_motion_layers_with_warnings(map, what, warnings).map_err(refuse)?,
        motion_modifiers: parse_motion_modifiers_with_warnings(map, what, warnings)
            .map_err(refuse)?,
        live: live.transform,
        live_path_vertices: live.path_vertices,
        id,
    })
}

pub(super) fn item(
    value: &Value,
    _nested: bool,
    warnings: &mut Vec<String>,
) -> Result<Item, ProjectError> {
    let map = object(value, "an item")?;
    let id = string(map, "id", "an item")?.to_string();
    let what = format!("the item `{id}`");
    let kind = string(map, "type", &what)?;
    if kind == "shape" && flag(map, "isMask", &what)? == Some(true) {
        return mask(map, id, &what, warnings).map(Item::Mask);
    }
    if kind == "controller" {
        warn_unknown_keys(map, CONTROLLER_KEYS, &what, warnings);
        if map.get("controllerKind").and_then(Value::as_str) != Some("null") {
            return Err(refuse(format!(
                "{what} is a controller of a kind 0.1.11 does not have"
            )));
        }
        let live = live_preview(map, &what, false, false, warnings)?;
        return Ok(Item::Controller(Controller {
            track_id: string(map, "trackId", &what)?.to_string(),
            from: whole_frames(map, "from", &what)?,
            duration_in_frames: whole_frames(map, "durationInFrames", &what)?,
            transform: map
                .get("transform")
                .map(|v| transform(v, &what, warnings))
                .transpose()?,
            parent: binding(map, &what, warnings)?,
            motion_layers: parse_motion_layers_with_warnings(map, &what, warnings)
                .map_err(refuse)?,
            motion_modifiers: parse_motion_modifiers_with_warnings(map, &what, warnings)
                .map_err(refuse)?,
            live: live.transform,
            id,
        }));
    }
    if kind == "audio" {
        return audio_item(map, id, &what, warnings).map(Item::Audio);
    }
    if kind == "adjustment" {
        warn_unknown_keys(
            map,
            &[
                "id",
                "trackId",
                "from",
                "durationInFrames",
                "label",
                "type",
                "originId",
                "linkedGroupId",
                "effects",
                "effectOpacity",
                "transform",
                "blendMode",
                "crop",
                "livePreview",
                "metadata",
            ],
            &what,
            warnings,
        );
        let live = live_preview(map, &what, false, true, warnings)?;
        return Ok(Item::Adjustment(AdjustmentLayer {
            track_id: string(map, "trackId", &what)?.to_string(),
            from: whole_frames(map, "from", &what)?,
            duration_in_frames: whole_frames(map, "durationInFrames", &what)?,
            effects: effects(map, &what, warnings)?,
            live_effects: live.effects,
            metadata: opt_metadata(map),
            id,
        }));
    }
    if !matches!(
        kind,
        "image"
            | "composition"
            | "text"
            | "lottie"
            | "video"
            | "shape"
            | "subtitle"
            | "gltf"
            | "gltfModel"
            | "null"
    ) {
        return Err(refuse(format!(
            "{what} is a {kind} item, which v2 does not draw yet"
        )));
    }
    let own: &[&str] = match kind {
        "image" => IMAGE_ITEM_KEYS,
        "composition" => COMPOSITION_ITEM_KEYS,
        "text" => TEXT_ITEM_KEYS,
        "lottie" => LOTTIE_ITEM_KEYS,
        "video" => VIDEO_ITEM_KEYS,
        "shape" => SHAPE_ITEM_KEYS,
        "subtitle" => SUBTITLE_ITEM_KEYS,
        "gltf" | "gltfModel" => GLTF_ITEM_KEYS,
        _ => &[],
    };
    let keys: Vec<&str> = ITEM_KEYS
        .iter()
        .chain(own)
        .copied()
        .filter(|k| {
            matches!(
                kind,
                "image" | "lottie" | "video" | "subtitle" | "gltf" | "gltfModel"
            ) || !matches!(*k, "mediaId" | "sourceWidth" | "sourceHeight")
        })
        .collect();
    for key in map.keys() {
        if !(kind == "video" && key.starts_with("audioEq")) && !keys.contains(&key.as_str()) {
            let msg = format!("{what} has unknown field `{key}` (ignored)");
            #[cfg(all(debug_assertions, not(test)))]
            eprintln!("[project] warning: {msg}");
            warnings.push(msg);
        }
    }
    let blend_mode = match map.get("blendMode") {
        None | Some(Value::Null) => 0,
        Some(v) => {
            let name = v.as_str().unwrap_or_default();
            editor_types::blend::blend_index(name).ok_or_else(|| {
                refuse(format!(
                    "{what} has `blendMode: {v}`, which 0.1.11 does not have"
                ))
            })?
        }
    };
    let is_guide = flag(map, "isGuide", &what)?.unwrap_or(false);
    let auto_orient = match map.get("autoOrient") {
        None | Some(Value::Null) => AutoOrientMode::Off,
        Some(v) => match v.as_str() {
            Some("off") => AutoOrientMode::Off,
            Some("towardsPointOfInterest") => AutoOrientMode::TowardsPointOfInterest,
            Some("alongPath") => AutoOrientMode::AlongPath,
            Some("towardsCamera") => AutoOrientMode::TowardsCamera,
            _ => return Err(refuse(format!("{what} has invalid `autoOrient: {v}`"))),
        },
    };
    let time_remap = number(map, "timeRemap", &what)?;
    let transform_3d = parse_transform_3d(map, &what, warnings)?;
    let collapse_transformations = flag(map, "collapseTransformations", &what)?.unwrap_or(false);
    let layer_styles = parse_layer_styles(map, &what, warnings)?;
    let live = live_preview(map, &what, kind == "shape", true, warnings)?;
    let content = match kind {
        "composition" => composition_content(map, &what)?,
        "text" => Content::Text(text_style(map, &what, warnings)?),
        "shape" => Content::Shape(Box::new(shape_style(
            map,
            &what,
            live.path_vertices,
            warnings,
        )?)),
        "subtitle" => Content::Subtitle(Box::new(subtitle_segment(map, &what, warnings)?)),
        "lottie" => lottie_content(map, &what)?,
        "video" => video_content(map, &what, warnings)?,
        "gltf" | "gltfModel" => gltf_content(map, &what)?,
        "null" => Content::Null,
        _ => Content::Image {
            media_id: string(map, "mediaId", &what)?.to_string(),
            speed: match number(map, "speed", &what)? {
                Some(v) if !v.is_finite() || v <= 0.0 => {
                    return Err(refuse(format!("{what} has invalid `speed: {v}`")));
                }
                other => other,
            },
        },
    };
    let source_size = match (
        number(map, "sourceWidth", &what)?,
        number(map, "sourceHeight", &what)?,
    ) {
        (w, h) if kind == "lottie" => {
            let side = |v: Option<f64>| v.filter(|v| *v > 0.0).unwrap_or(512.0);
            let (w, h) = (side(w), side(h));
            if w.fract() != 0.0 || h.fract() != 0.0 || w > 16384.0 || h > 16384.0 {
                return Err(refuse(format!(
                    "{what} is a Lottie drawn at {w}x{h}, which v2 does not draw yet"
                )));
            }
            Some((w, h))
        }
        (Some(w), Some(h)) if w > 0.0 && h > 0.0 => Some((w, h)),
        _ => None,
    };
    let transform = map
        .get("transform")
        .map(|v| transform(v, &what, warnings))
        .transpose()?;
    let crop = map
        .get("crop")
        .map(|v| crop(v, &what, warnings))
        .transpose()?;
    let crop = if matches!(kind, "text" | "subtitle" | "null") {
        None
    } else {
        crop
    };
    let parent = binding(map, &what, warnings)?;
    let pin = match map.get("cornerPin") {
        None | Some(Value::Null) => None,
        Some(v) => {
            Some(parse_corner_pin(v, &what, warnings).map_err(refuse)?).filter(CornerPin::moves)
        }
    };
    if matches!(kind, "text" | "subtitle") {
        let t = transform.unwrap_or_default();
        if t.corner_radius.is_some_and(|r| r > 0.0) {
            return Err(refuse(format!(
                "{what} is a text with rounded corners, which v2 does not draw yet"
            )));
        }
    }
    let (fade_in_seconds, fade_out_seconds) = if matches!(kind, "video" | "composition") {
        (
            fade_seconds(map, "fadeIn", &what)?,
            fade_seconds(map, "fadeOut", &what)?,
        )
    } else {
        (0.0, 0.0)
    };
    Ok(Item::Image(Box::new(Layer {
        track_id: string(map, "trackId", &what)?.to_string(),
        from: whole_frames(map, "from", &what)?,
        duration_in_frames: whole_frames(map, "durationInFrames", &what)?,
        content,
        source_size,
        transform,
        transform_3d,
        collapse_transformations,
        crop,
        blend_mode,
        effects: effects(map, &what, warnings)?,
        layer_styles,
        is_guide,
        auto_orient,
        time_remap,
        parent,
        motion_layers: parse_motion_layers_with_warnings(map, &what, warnings).map_err(refuse)?,
        motion_modifiers: parse_motion_modifiers_with_warnings(map, &what, warnings)
            .map_err(refuse)?,
        pin,
        live: live.transform,
        live_effects: live.effects,
        fade_in_seconds,
        fade_out_seconds,
        metadata: opt_metadata(map),
        track_matte: parse_track_matte(map, &what)?,
        control_overrides: if kind == "composition" {
            control_overrides(map, &what)?
        } else {
            std::collections::BTreeMap::new()
        },
        linked_group_id: linked_group(map),
        origin_id: origin_id(map),
        id,
    })))
}

/// The item's `trackMatte` (absent or `null`: none). Any `layerId` is kept: a name that is no layer of the composition
/// (or the layer itself) shows the layer with no matte.
fn parse_track_matte(
    map: &Map<String, Value>,
    what: &str,
) -> Result<Option<TrackMatte>, ProjectError> {
    let Some(v) = map.get("trackMatte").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let mwhat = format!("{what}'s trackMatte");
    let m = object(v, &mwhat)?;
    let layer_id = string(m, "layerId", &mwhat)?.to_string();
    let mode = match m.get("mode") {
        None | Some(Value::Null) => TrackMatteMode::Alpha,
        Some(v) => v
            .as_str()
            .and_then(TrackMatteMode::from_str_id)
            .ok_or_else(|| refuse(format!("{mwhat} has unknown `mode: {v}`")))?,
    };
    Ok(Some(TrackMatte { layer_id, mode }))
}

fn parse_f64_array<const N: usize>(
    map: &Map<String, Value>,
    key: &str,
    default: [f64; N],
    what: &str,
) -> Result<[f64; N], ProjectError> {
    match map.get(key).filter(|v| !v.is_null()) {
        None => Ok(default),
        Some(Value::Array(arr)) if arr.len() == N => {
            let mut out = default;
            for (i, v) in arr.iter().enumerate() {
                out[i] = v
                    .as_f64()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| refuse(format!("{what}.{key}[{i}] is not a finite number")))?;
            }
            Ok(out)
        }
        Some(v) => Err(refuse(format!(
            "{what}.{key} is not a {N}-number array: {v}"
        ))),
    }
}

const EXTRUSION_KEYS: &[&str] = &[
    "depth",
    "bevelStyle",
    "bevelDepth",
    "bevelSegments",
    "frontMaterial",
    "bevelMaterial",
    "sideMaterial",
];

const EXTRUSION_MATERIAL_KEYS: &[&str] = &[
    "baseColor",
    "metallic",
    "roughness",
    "emissive",
    "castsShadows",
    "receivesShadows",
];

fn parse_extrusion_material(
    value: Option<&Value>,
    default: ExtrusionMaterial,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<ExtrusionMaterial, ProjectError> {
    let Some(v) = value.filter(|v| !v.is_null()) else {
        return Ok(default);
    };
    let m = object(v, what)?;
    warn_unknown_keys(m, EXTRUSION_MATERIAL_KEYS, what, warnings);
    Ok(ExtrusionMaterial {
        base_color: parse_f64_array(m, "baseColor", default.base_color, what)?,
        metallic: number(m, "metallic", what)?
            .unwrap_or(default.metallic)
            .clamp(0.0, 1.0),
        roughness: number(m, "roughness", what)?
            .unwrap_or(default.roughness)
            .clamp(0.04, 1.0),
        emissive: parse_f64_array(m, "emissive", default.emissive, what)?,
        casts_shadows: flag(m, "castsShadows", what)?.unwrap_or(default.casts_shadows),
        receives_shadows: flag(m, "receivesShadows", what)?.unwrap_or(default.receives_shadows),
    })
}

pub(super) fn parse_extrusion(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<ExtrusionSettings>, ProjectError> {
    let Some(v) = map.get("extrusion").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let ewhat = format!("{what}'s extrusion");
    let em = object(v, &ewhat)?;
    warn_unknown_keys(em, EXTRUSION_KEYS, &ewhat, warnings);
    let defaults = ExtrusionSettings::default();
    let depth = number(em, "depth", &ewhat)?
        .unwrap_or(defaults.depth)
        .max(0.0);
    let bevel_style = match em.get("bevelStyle").and_then(Value::as_str) {
        None => defaults.bevel_style,
        Some(s) => ExtrusionBevelStyle::from_str_id(s)
            .ok_or_else(|| refuse(format!("{ewhat} has unknown `bevelStyle: {s}`")))?,
    };
    let bevel_depth = number(em, "bevelDepth", &ewhat)?
        .unwrap_or(defaults.bevel_depth)
        .max(0.0);
    let bevel_segments = number(em, "bevelSegments", &ewhat)?
        .map(|n| n.round().clamp(1.0, 16.0) as u32)
        .unwrap_or(defaults.bevel_segments);
    let front_material = parse_extrusion_material(
        em.get("frontMaterial"),
        defaults.front_material,
        &format!("{ewhat}.frontMaterial"),
        warnings,
    )?;
    let bevel_material = parse_extrusion_material(
        em.get("bevelMaterial"),
        defaults.bevel_material,
        &format!("{ewhat}.bevelMaterial"),
        warnings,
    )?;
    let side_material = parse_extrusion_material(
        em.get("sideMaterial"),
        defaults.side_material,
        &format!("{ewhat}.sideMaterial"),
        warnings,
    )?;
    Ok(Some(ExtrusionSettings {
        depth,
        bevel_style,
        bevel_depth,
        bevel_segments,
        front_material,
        bevel_material,
        side_material,
    }))
}

fn gltf_content(map: &Map<String, Value>, what: &str) -> Result<Content, ProjectError> {
    let media_id = string(map, "mediaId", what)?.to_string();
    let mut model = GltfModelRef::with_defaults(media_id);
    if let Some(s) = number(map, "scale", what)? {
        model.scale = s.max(1e-4);
    }
    if let Some(ibl) = number(map, "iblIntensity", what)? {
        model.ibl_intensity = ibl.max(0.0);
    }
    if let Some(c) = flag(map, "castsShadows", what)? {
        model.casts_shadows = c;
    }
    if let Some(r) = flag(map, "receivesShadows", what)? {
        model.receives_shadows = r;
    }
    if let Some(m) = number(map, "metallicOverride", what)? {
        model.metallic_override = Some(m.clamp(0.0, 1.0));
    }
    if let Some(r) = number(map, "roughnessOverride", what)? {
        model.roughness_override = Some(r.clamp(0.04, 1.0));
    }
    model.base_color_tint = parse_f64_array(map, "baseColorTint", model.base_color_tint, what)?;
    Ok(Content::GltfModel(Box::new(model)))
}
