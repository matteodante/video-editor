use super::super::{
    ProjectError, refuse,
    types::{
        AutoOrientMode, Camera3D, Composition, Content, ExtrusionSettings, Layer, Light3D,
        MaskBooleanMode, Project, Timeline, TimelineMarker, Transform3D, WorkingFormat,
    },
};
use super::audio::{
    audio_bus_to_value, audio_ducking_to_value, audio_item_to_value, insert_audio_fade_fields,
    insert_eq_fields, routing_into,
};
use super::helpers::{hex_rgb, metadata_to_value};
use super::keyframes::{keyframes_to_value, motion_layers_to_value, motion_modifiers_to_value};
use super::properties::{
    binding_to_value, crop_to_value, effects_to_value, layer_styles_to_value,
    transform_props_to_value,
};
use super::templates::{composition_controls_to_value, control_value_to_json};
use super::text_shape::{
    shape_kind_fields, write_shape_content, write_subtitle_content, write_text_content,
};
use crate::audio_dsp::AudioEqSettings;
use crate::lottie::LoopMode;
use crate::timeline::motion_blur::SmoothSlowMotion;
use crate::timeline::speed::{Ease, SpeedCurve};
use crate::transitions::{Property as TransitionProperty, Timing};
use serde_json::{Map, Value, json};

pub fn serialize_project(project: &Project) -> Result<String, ProjectError> {
    let val = project_to_value(project);
    serde_json::to_string(&val).map_err(|e| refuse(format!("serialize project: {e}")))
}

fn speed_curve_to_value(curve: &SpeedCurve) -> Value {
    let keys: Vec<Value> = curve
        .keys
        .iter()
        .map(|k| {
            let mut m = Map::new();
            m.insert("frame".into(), json!(k.frame));
            m.insert("speed".into(), json!(k.speed));
            if let Some(e) = k.ease {
                let s = match e {
                    Ease::Linear => "linear",
                    Ease::Smooth => "smooth",
                    Ease::EaseIn => "ease-in",
                    Ease::EaseOut => "ease-out",
                };
                m.insert("ease".into(), Value::String(s.into()));
            }
            if let Some(sl) = k.ease_slice {
                m.insert(
                    "easeSlice".into(),
                    json!({ "offset": sl.offset, "length": sl.length, "from": sl.from, "to": sl.to }),
                );
            }
            Value::Object(m)
        })
        .collect();
    json!({ "keys": keys })
}

fn layer_to_value(l: &Layer, extrusion: Option<&ExtrusionSettings>) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), Value::String(l.id.clone()));
    m.insert("trackId".into(), Value::String(l.track_id.clone()));
    m.insert("from".into(), json!(l.from));
    m.insert("durationInFrames".into(), json!(l.duration_in_frames));
    if let Some((w, h)) = l.source_size {
        m.insert("sourceWidth".into(), json!(w));
        m.insert("sourceHeight".into(), json!(h));
    }
    if let Some(t) = &l.transform {
        m.insert("transform".into(), transform_props_to_value(t));
    }
    if l.transform_3d != Transform3D::default() {
        m.insert(
            "transform3d".into(),
            json!({
                "position": l.transform_3d.position,
                "scale": l.transform_3d.scale,
                "anchor": l.transform_3d.anchor,
                "rotation": l.transform_3d.rotation,
                "orientation": l.transform_3d.orientation,
                "is3d": l.transform_3d.is_3d,
            }),
        );
    }
    if let Some(mat) = &l.material_3d {
        m.insert(
            "material3d".into(),
            super::scene3d::layer_material_3d_to_value(mat),
        );
    }
    if let Some(ext) = extrusion {
        m.insert("extrusion".into(), super::scene3d::extrusion_to_value(ext));
    }
    if l.collapse_transformations {
        m.insert("collapseTransformations".into(), Value::Bool(true));
    }
    if let Some(c) = &l.crop {
        m.insert("crop".into(), crop_to_value(c));
    }
    if l.blend_mode != 0 {
        let name = editor_types::blend::BLEND_MODES
            .get(l.blend_mode as usize)
            .copied()
            .unwrap_or("normal");
        m.insert("blendMode".into(), Value::String(name.into()));
    }
    if !l.effects.is_empty() {
        m.insert("effects".into(), effects_to_value(&l.effects));
    }
    if !l.layer_styles.is_empty() {
        m.insert("layerStyles".into(), layer_styles_to_value(&l.layer_styles));
    }
    if l.is_guide {
        m.insert("isGuide".into(), Value::Bool(true));
    }
    if l.auto_orient != AutoOrientMode::Off {
        let s = match l.auto_orient {
            AutoOrientMode::Off => "off",
            AutoOrientMode::TowardsPointOfInterest => "towardsPointOfInterest",
            AutoOrientMode::AlongPath => "alongPath",
            AutoOrientMode::TowardsCamera => "towardsCamera",
        };
        m.insert("autoOrient".into(), Value::String(s.into()));
    }
    if let Some(tr) = l.time_remap {
        m.insert("timeRemap".into(), json!(tr));
    }
    if let Some(p) = &l.parent {
        m.insert("transformParent".into(), binding_to_value(p));
    }
    if !l.motion_layers.is_empty() {
        m.insert(
            "motionLayers".into(),
            motion_layers_to_value(&l.motion_layers),
        );
    }
    if !l.motion_modifiers.is_empty() {
        m.insert(
            "motionModifiers".into(),
            motion_modifiers_to_value(&l.motion_modifiers),
        );
    }
    if let Some(pin) = &l.pin {
        m.insert(
            "cornerPin".into(),
            json!({
                "topLeft": pin.top_left,
                "topRight": pin.top_right,
                "bottomRight": pin.bottom_right,
                "bottomLeft": pin.bottom_left,
                "referenceWidth": pin.reference[0],
                "referenceHeight": pin.reference[1],
            }),
        );
    }
    if l.fade_in_seconds > 0.0 {
        m.insert("fadeIn".into(), json!(l.fade_in_seconds));
    }
    if l.fade_out_seconds > 0.0 {
        m.insert("fadeOut".into(), json!(l.fade_out_seconds));
    }
    if let Some(meta) = &l.metadata {
        m.insert("metadata".into(), metadata_to_value(meta));
    }
    if let Some(tm) = &l.track_matte {
        m.insert(
            "trackMatte".into(),
            json!({ "layerId": tm.layer_id, "mode": tm.mode.as_str() }),
        );
    }
    if let Some(group) = &l.linked_group_id {
        m.insert("linkedGroupId".into(), Value::String(group.clone()));
    }
    if let Some(origin) = &l.origin_id {
        m.insert("originId".into(), Value::String(origin.clone()));
    }
    if let Some(f) = l.media_fit() {
        m.insert("fit".into(), Value::String(f.as_str().into()));
    }
    match &l.content {
        Content::Null => {
            m.insert("type".into(), Value::String("null".into()));
        }
        Content::Image {
            media_id, speed, ..
        } => {
            m.insert("type".into(), Value::String("image".into()));
            m.insert("mediaId".into(), Value::String(media_id.clone()));
            if let Some(s) = speed {
                m.insert("speed".into(), json!(*s));
            }
        }
        Content::Composition {
            id,
            width,
            height,
            source_start,
            remainder,
            speed,
            source_fps,
        } => {
            m.insert("type".into(), Value::String("composition".into()));
            m.insert("compositionId".into(), Value::String(id.clone()));
            m.insert("compositionWidth".into(), json!(*width));
            m.insert("compositionHeight".into(), json!(*height));
            m.insert("sourceStart".into(), json!(*source_start));
            if let Some(rem) = remainder {
                m.insert(
                    "sourceFrameOffset".into(),
                    json!({ "num": rem.num, "den": rem.den }),
                );
            }
            m.insert("speed".into(), json!(*speed));
            if let Some(fps) = source_fps {
                m.insert("sourceFps".into(), json!(*fps));
            }
            if !l.control_overrides.is_empty() {
                let overrides: Map<String, Value> = l
                    .control_overrides
                    .iter()
                    .map(|(id, v)| (id.clone(), control_value_to_json(v)))
                    .collect();
                m.insert(
                    "compositionControlOverrides".into(),
                    Value::Object(overrides),
                );
            }
        }
        Content::Lottie { media_id, timing } => {
            m.insert("type".into(), Value::String("lottie".into()));
            m.insert("mediaId".into(), Value::String(media_id.clone()));
            m.insert("totalFrames".into(), json!(timing.total_frames));
            m.insert("frameRate".into(), json!(timing.frame_rate));
            m.insert("speed".into(), json!(timing.speed));
            m.insert("loop".into(), Value::Bool(timing.looped));
            m.insert("reversed".into(), Value::Bool(timing.reversed));
            m.insert(
                "loopMode".into(),
                Value::String(match timing.loop_mode {
                    LoopMode::Loop => "loop".into(),
                    LoopMode::PingPong => "pingpong".into(),
                }),
            );
            if let Some(s) = timing.segment_start {
                m.insert("segmentStart".into(), json!(s));
            }
            if let Some(e) = timing.segment_end {
                m.insert("segmentEnd".into(), json!(e));
            }
        }
        Content::Video {
            media_id,
            clip,
            speaks,
            embedded_audio,
            input_color,
            look,
            stabilization,
            motion_blur,
            shadow_pieces,
            shadow_ranges,
            ..
        } => {
            m.insert("type".into(), Value::String("video".into()));
            m.insert("mediaId".into(), Value::String(media_id.clone()));
            if let Some(ss) = clip.timing.source_start {
                m.insert("sourceStart".into(), json!(ss));
            }
            if let Some(se) = clip.timing.source_end {
                m.insert("sourceEnd".into(), json!(se));
            }
            if let Some(fps) = clip.source_fps {
                m.insert("sourceFps".into(), json!(fps));
            }
            if let Some(dur) = clip.source_duration {
                m.insert("sourceDuration".into(), json!(dur));
            }
            if let Some(sp) = clip.timing.speed {
                m.insert("speed".into(), json!(sp));
            }
            if let Some(sc) = &clip.timing.speed_curve {
                m.insert("speedCurve".into(), speed_curve_to_value(sc));
            }
            if let Some(rem) = clip.timing.remainder {
                m.insert(
                    "sourceFrameOffset".into(),
                    json!({ "num": rem.num, "den": rem.den }),
                );
            }
            if clip.timing.reversed {
                m.insert("isReversed".into(), Value::Bool(true));
            }
            if embedded_audio.muted {
                m.insert("embeddedAudioMuted".into(), Value::Bool(true));
            }
            if *speaks || embedded_audio.has_src {
                m.insert("audioSrc".into(), Value::String("embedded".into()));
            }
            m.insert("volume".into(), json!(embedded_audio.volume));
            insert_audio_fade_fields(&mut m, embedded_audio.fade_in, embedded_audio.fade_out);
            if embedded_audio.pitch_semitones != 0.0 {
                m.insert(
                    "audioPitchSemitones".into(),
                    json!(embedded_audio.pitch_semitones),
                );
            }
            if embedded_audio.pitch_cents != 0.0 {
                m.insert("audioPitchCents".into(), json!(embedded_audio.pitch_cents));
            }
            if let Some(eq) = &embedded_audio.eq {
                insert_eq_fields(&mut m, eq, "audioEq");
            }
            if let Some(ducking) = &embedded_audio.ducking {
                m.insert("audioDucking".into(), audio_ducking_to_value(ducking));
            }
            if let Some(map) = &embedded_audio.channel_map {
                m.insert("audioChannelMap".into(), json!(map));
            }
            if let Some(ic) = input_color {
                m.insert("inputColor".into(), Value::String(ic.clone()));
            }
            if let Some(lk) = look {
                let mut lm = Map::new();
                lm.insert("id".into(), Value::String(lk.id.clone()));
                lm.insert("intensity".into(), json!(lk.intensity));
                if let Some(cube) = &lk.cube {
                    lm.insert("cube".into(), Value::String(cube.clone()));
                }
                if lk.blue_fastest {
                    lm.insert("blueFastest".into(), Value::Bool(true));
                }
                m.insert("look".into(), Value::Object(lm));
            }
            if let Some(st) = stabilization {
                let mut sm = Map::new();
                sm.insert("enabled".into(), Value::Bool(st.enabled));
                sm.insert("method".into(), Value::String(st.method.clone()));
                sm.insert("params".into(), json!(st.params));
                sm.insert("fov".into(), json!(st.fov));
                sm.insert("horizonLockPercent".into(), json!(st.horizon_lock_percent));
                sm.insert("horizonLockRoll".into(), json!(st.horizon_lock_roll));
                sm.insert(
                    "adaptiveZoomSeconds".into(),
                    json!(st.adaptive_zoom_seconds),
                );
                sm.insert("framingX".into(), json!(st.framing_x));
                sm.insert("framingY".into(), json!(st.framing_y));
                sm.insert("lensProfile".into(), json!(st.lens_profile));
                if st.keep_full_frame {
                    sm.insert("keepFullFrame".into(), Value::Bool(true));
                }
                m.insert("stabilization".into(), Value::Object(sm));
            }
            if let Some(mb) = motion_blur {
                let mut mbm = Map::new();
                mbm.insert("shutterDegrees".into(), json!(mb.shutter_degrees));
                if let Some(mode) = mb.smooth_slow_motion {
                    match mode {
                        SmoothSlowMotion::Blend => {
                            mbm.insert("blendSlowMotion".into(), Value::Bool(true));
                        }
                        SmoothSlowMotion::OpticalFlow => {
                            mbm.insert(
                                "smoothSlowMotion".into(),
                                Value::String("optical-flow".into()),
                            );
                        }
                    }
                }
                if mb.high_detail {
                    mbm.insert("flowDetail".into(), Value::String("high".into()));
                }
                if mb.nearest_edges {
                    mbm.insert("flowEdges".into(), Value::String("nearest".into()));
                }
                m.insert("motionBlur".into(), Value::Object(mbm));
            }
            if !shadow_pieces.is_empty() || !shadow_ranges.is_empty() {
                let pieces: Vec<Value> = shadow_pieces
                    .iter()
                    .map(|p| {
                        let mut pm = Map::new();
                        pm.insert("jobId".into(), Value::String(p.job_id.clone()));
                        pm.insert("startFrame".into(), json!(p.start_frame));
                        pm.insert("frames".into(), json!(p.frames));
                        if let Some(name) = &p.file_name {
                            pm.insert("fileName".into(), Value::String(name.clone()));
                        }
                        if let Some(path) = &p.path {
                            pm.insert("path".into(), Value::String(path.clone()));
                        }
                        Value::Object(pm)
                    })
                    .collect();
                m.insert(
                    "shadowRemoval".into(),
                    json!({
                        "pieces": pieces,
                        "ranges": shadow_ranges.iter().map(|r| json!({
                            "jobId": r.job_id,
                            "startFrame": r.start_frame,
                            "endFrame": r.end_frame,
                        })).collect::<Vec<_>>(),
                    }),
                );
            }
        }
        Content::Text(ts) => write_text_content(&mut m, ts),
        Content::Shape(sh) => write_shape_content(&mut m, sh),
        Content::Subtitle(sub) => write_subtitle_content(&mut m, sub),
        Content::GltfModel(model) => {
            m.insert("type".into(), Value::String("gltf".into()));
            m.insert("mediaId".into(), Value::String(model.media_id.clone()));
            m.insert("scale".into(), json!(model.scale));
            m.insert("iblIntensity".into(), json!(model.ibl_intensity));
            m.insert("castsShadows".into(), Value::Bool(model.casts_shadows));
            m.insert(
                "receivesShadows".into(),
                Value::Bool(model.receives_shadows),
            );
            if let Some(met) = model.metallic_override {
                m.insert("metallicOverride".into(), json!(met));
            }
            if let Some(rgh) = model.roughness_override {
                m.insert("roughnessOverride".into(), json!(rgh));
            }
            if model.base_color_tint != [1.0, 1.0, 1.0, 1.0] {
                m.insert("baseColorTint".into(), json!(model.base_color_tint));
            }
        }
    }
    Value::Object(m)
}

fn mask_to_value(mask: &crate::project::types::MaskLayer) -> Value {
    let mut mm = Map::new();
    mm.insert("id".into(), Value::String(mask.id.clone()));
    mm.insert("trackId".into(), Value::String(mask.track_id.clone()));
    mm.insert("from".into(), json!(mask.from));
    mm.insert("durationInFrames".into(), json!(mask.duration_in_frames));
    mm.insert("type".into(), Value::String("shape".into()));
    mm.insert("isMask".into(), Value::Bool(true));
    mm.insert(
        "maskType".into(),
        Value::String(if mask.clip { "clip" } else { "alpha" }.into()),
    );
    mm.insert(
        "maskMode".into(),
        Value::String(
            match mask.boolean_mode {
                MaskBooleanMode::Add => "add",
                MaskBooleanMode::Subtract => "subtract",
                MaskBooleanMode::Intersect => "intersect",
                MaskBooleanMode::Difference => "difference",
            }
            .into(),
        ),
    );
    mm.insert("maskExpansion".into(), json!(mask.expansion));
    mm.insert("maskInvert".into(), Value::Bool(mask.invert));
    mm.insert("maskOpacity".into(), json!(mask.opacity * 100.0));
    mm.insert("maskFeather".into(), json!(mask.feather));
    mm.insert("cornerRadius".into(), json!(mask.corner_radius));
    shape_kind_fields(&mut mm, &mask.shape);
    if let Some(t) = &mask.transform {
        mm.insert("transform".into(), transform_props_to_value(t));
    }
    if let Some(p) = &mask.parent {
        mm.insert("transformParent".into(), binding_to_value(p));
    }
    if !mask.motion_layers.is_empty() {
        mm.insert(
            "motionLayers".into(),
            motion_layers_to_value(&mask.motion_layers),
        );
    }
    if !mask.motion_modifiers.is_empty() {
        mm.insert(
            "motionModifiers".into(),
            motion_modifiers_to_value(&mask.motion_modifiers),
        );
    }
    Value::Object(mm)
}

fn controller_to_value(ctrl: &crate::project::types::Controller) -> Value {
    let mut cm = Map::new();
    cm.insert("id".into(), Value::String(ctrl.id.clone()));
    cm.insert("trackId".into(), Value::String(ctrl.track_id.clone()));
    cm.insert("from".into(), json!(ctrl.from));
    cm.insert("durationInFrames".into(), json!(ctrl.duration_in_frames));
    cm.insert("type".into(), Value::String("controller".into()));
    cm.insert("controllerKind".into(), Value::String("null".into()));
    if let Some(t) = &ctrl.transform {
        cm.insert("transform".into(), transform_props_to_value(t));
    }
    if let Some(p) = &ctrl.parent {
        cm.insert("transformParent".into(), binding_to_value(p));
    }
    if !ctrl.motion_layers.is_empty() {
        cm.insert(
            "motionLayers".into(),
            motion_layers_to_value(&ctrl.motion_layers),
        );
    }
    if !ctrl.motion_modifiers.is_empty() {
        cm.insert(
            "motionModifiers".into(),
            motion_modifiers_to_value(&ctrl.motion_modifiers),
        );
    }
    Value::Object(cm)
}

fn adjustment_to_value(adj: &crate::project::types::AdjustmentLayer) -> Value {
    let mut am = Map::new();
    am.insert("id".into(), Value::String(adj.id.clone()));
    am.insert("trackId".into(), Value::String(adj.track_id.clone()));
    am.insert("from".into(), json!(adj.from));
    am.insert("durationInFrames".into(), json!(adj.duration_in_frames));
    am.insert("type".into(), Value::String("adjustment".into()));
    am.insert("effects".into(), effects_to_value(&adj.effects));
    if let Some(meta) = &adj.metadata {
        am.insert("metadata".into(), metadata_to_value(meta));
    }
    Value::Object(am)
}

/// Serializes one authoritative item in `tl` to its canonical 2.1 JSON object (without
/// engine-owned `extrusion`, which stays owned by `SetExtrusion`).
pub(crate) fn serialize_item_in_timeline(tl: &Timeline, item_id: &str) -> Option<Value> {
    if let Some(l) = tl.layers.iter().find(|l| l.id == item_id) {
        return Some(layer_to_value(l, None));
    }
    if let Some(m) = tl.masks.iter().find(|m| m.id == item_id) {
        return Some(mask_to_value(m));
    }
    if let Some(c) = tl.controllers.iter().find(|c| c.id == item_id) {
        return Some(controller_to_value(c));
    }
    if let Some(a) = tl.adjustments.iter().find(|a| a.id == item_id) {
        return Some(adjustment_to_value(a));
    }
    if let Some(a) = tl.audio.iter().find(|a| a.id == item_id) {
        return Some(audio_item_to_value(a));
    }
    None
}

fn timeline_to_value(
    tl: &Timeline,
    master_bus_db: f64,
    bus_audio_eq: Option<&AudioEqSettings>,
    comps: Option<&Value>,
) -> Value {
    let tracks: Vec<Value> = tl
        .tracks
        .iter()
        .map(|t| {
            let mut track = json!({
                "id": t.id,
                "kind": "video",
                "order": t.order,
                "visible": t.visible,
                "solo": t.solo,
                "muted": t.muted,
                "volume": t.volume,
                "items": [],
            });
            if let Some(m) = track.as_object_mut() {
                if t.locked {
                    m.insert("locked".into(), Value::Bool(true));
                }
                if !t.sync_locked {
                    m.insert("syncLock".into(), Value::Bool(false));
                }
                routing_into(m, &t.routing);
                if let Some(eq) = &t.audio_eq {
                    let mut eqm = Map::new();
                    insert_eq_fields(&mut eqm, eq, "");
                    m.insert("audioEq".into(), Value::Object(eqm));
                }
            }
            track
        })
        .collect();
    let mut items: Vec<Value> = tl
        .layers
        .iter()
        .map(|l| layer_to_value(l, tl.extrusions.get(&l.id)))
        .collect();
    for mask in &tl.masks {
        items.push(mask_to_value(mask));
    }
    for ctrl in &tl.controllers {
        items.push(controller_to_value(ctrl));
    }
    for adj in &tl.adjustments {
        items.push(adjustment_to_value(adj));
    }
    for aud in &tl.audio {
        items.push(audio_item_to_value(aud));
    }
    let transitions: Vec<Value> = tl
        .transitions
        .iter()
        .map(|tr| {
            let timing_str = match tr.timing {
                Timing::Linear => "linear",
                Timing::EaseIn => "ease-in",
                Timing::EaseOut => "ease-out",
                Timing::EaseInOut => "ease-in-out",
                Timing::CubicBezier(_) => "cubic-bezier",
            };
            let dir_str = match tr.direction {
                1 => "from-right",
                2 => "from-top",
                3 => "from-bottom",
                _ => "from-left",
            };
            let mut tm = Map::new();
            tm.insert("id".into(), Value::String(tr.id.clone()));
            tm.insert("type".into(), Value::String("crossfade".into()));
            tm.insert(
                "presentation".into(),
                Value::String(tr.presentation.clone()),
            );
            tm.insert("timing".into(), Value::String(timing_str.into()));
            if let Timing::CubicBezier(Some(b)) = tr.timing {
                tm.insert(
                    "bezierPoints".into(),
                    json!({ "x1": b.x1, "y1": b.y1, "x2": b.x2, "y2": b.y2 }),
                );
            }
            tm.insert("leftClipId".into(), Value::String(tr.left_clip_id.clone()));
            tm.insert(
                "rightClipId".into(),
                Value::String(tr.right_clip_id.clone()),
            );
            tm.insert("trackId".into(), Value::String(tr.track_id.clone()));
            tm.insert("durationInFrames".into(), json!(tr.duration_in_frames));
            tm.insert("direction".into(), Value::String(dir_str.into()));
            if let Some(a) = tr.alignment {
                tm.insert("alignment".into(), json!(a));
            }
            if !tr.properties.is_empty() {
                let mut pm = Map::new();
                for (k, v) in &tr.properties {
                    let pv = match v {
                        TransitionProperty::Number(n) => json!(*n),
                        TransitionProperty::List(list) => Value::Array(
                            list.iter()
                                .map(|item| match item {
                                    Some(n) => json!(*n),
                                    None => Value::Null,
                                })
                                .collect(),
                        ),
                    };
                    pm.insert(k.clone(), pv);
                }
                tm.insert("properties".into(), Value::Object(pm));
            }
            Value::Object(tm)
        })
        .collect();
    let mut kf_keys: Vec<&String> = tl.keyframes.keys().collect();
    kf_keys.sort();
    let keyframes: Vec<Value> = kf_keys
        .into_iter()
        .filter_map(|id| tl.keyframes.get(id).map(|k| keyframes_to_value(id, k)))
        .collect();
    let mut out = Map::new();
    out.insert("masterBusDb".into(), json!(master_bus_db));
    if let Some(eq) = bus_audio_eq {
        let mut eqm = Map::new();
        insert_eq_fields(&mut eqm, eq, "");
        out.insert("busAudioEq".into(), Value::Object(eqm));
    }
    if !tl.audio_buses.is_empty() {
        out.insert(
            "audioBuses".into(),
            Value::Array(tl.audio_buses.iter().map(audio_bus_to_value).collect()),
        );
    }
    if !tl.cameras.is_empty() {
        out.insert(
            "cameras".into(),
            Value::Array(tl.cameras.iter().map(camera_3d_to_value).collect()),
        );
    }
    if !tl.lights.is_empty() {
        out.insert(
            "lights".into(),
            Value::Array(tl.lights.iter().map(light_3d_to_value).collect()),
        );
    }
    if let Some(scene_3d) = super::scene3d::scene_3d_to_value(&tl.scene_3d) {
        out.insert("scene3d".into(), scene_3d);
    }
    if !tl.markers.is_empty() {
        let mut sorted = tl.markers.clone();
        sorted.sort_by(|a, b| a.frame.cmp(&b.frame).then_with(|| a.id.cmp(&b.id)));
        out.insert(
            "markers".into(),
            Value::Array(sorted.iter().map(marker_to_value).collect()),
        );
    }
    out.insert("tracks".into(), Value::Array(tracks));
    out.insert("items".into(), Value::Array(items));
    out.insert("transitions".into(), Value::Array(transitions));
    out.insert("keyframes".into(), Value::Array(keyframes));
    if let Some(c) = comps {
        out.insert("compositions".into(), c.clone());
    }
    Value::Object(out)
}

fn marker_to_value(marker: &TimelineMarker) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), Value::String(marker.id.clone()));
    m.insert("frame".into(), json!(marker.frame));
    if let Some(label) = &marker.label {
        m.insert("label".into(), Value::String(label.clone()));
    }
    if let Some(color) = &marker.color {
        m.insert("color".into(), Value::String(color.clone()));
    }
    Value::Object(m)
}

fn camera_3d_to_value(c: &Camera3D) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), Value::String(c.id.clone()));
    m.insert("name".into(), Value::String(c.name.clone()));
    if !c.track_id.is_empty() {
        m.insert("trackId".into(), Value::String(c.track_id.clone()));
    }
    m.insert("from".into(), json!(c.from));
    m.insert("durationInFrames".into(), json!(c.duration_in_frames));
    m.insert("mode".into(), Value::String(c.mode.as_str().into()));
    m.insert("position".into(), json!(c.position));
    m.insert("pointOfInterest".into(), json!(c.point_of_interest));
    m.insert("orientation".into(), json!(c.orientation));
    m.insert("rotation".into(), json!(c.rotation));
    m.insert("focalLengthMm".into(), json!(c.focal_length_mm));
    m.insert("filmSizeMm".into(), json!(c.film_size_mm));
    if let Some(zoom) = c.zoom_px {
        m.insert("zoomPx".into(), json!(zoom));
    }
    m.insert("nearPlane".into(), json!(c.near_plane));
    m.insert("farPlane".into(), json!(c.far_plane));
    m.insert(
        "dof".into(),
        json!({
            "enabled": c.dof.enabled,
            "focusDistance": c.dof.focus_distance,
            "aperture": c.dof.aperture,
            "blurLevel": c.dof.blur_level,
            "fStop": c.dof.f_stop,
        }),
    );
    if let Some(parent) = &c.parent_id {
        m.insert("parentId".into(), Value::String(parent.clone()));
    }
    if !c.enabled {
        m.insert("enabled".into(), Value::Bool(false));
    }
    Value::Object(m)
}

fn light_3d_to_value(l: &Light3D) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), Value::String(l.id.clone()));
    m.insert("name".into(), Value::String(l.name.clone()));
    if !l.track_id.is_empty() {
        m.insert("trackId".into(), Value::String(l.track_id.clone()));
    }
    m.insert("from".into(), json!(l.from));
    m.insert("durationInFrames".into(), json!(l.duration_in_frames));
    m.insert("kind".into(), Value::String(l.kind.as_str().into()));
    m.insert("color".into(), json!(l.color));
    m.insert("intensity".into(), json!(l.intensity));
    m.insert("falloff".into(), Value::String(l.falloff.as_str().into()));
    m.insert("radius".into(), json!(l.radius));
    m.insert("falloffDistance".into(), json!(l.falloff_distance));
    m.insert("coneAngleDeg".into(), json!(l.cone_angle_deg));
    m.insert("coneFeather".into(), json!(l.cone_feather));
    m.insert("castsShadows".into(), Value::Bool(l.casts_shadows));
    m.insert("shadowDarkness".into(), json!(l.shadow_darkness));
    m.insert("shadowDiffusion".into(), json!(l.shadow_diffusion));
    m.insert("shadowBias".into(), json!(l.shadow_bias));
    if let Some(res) = l.shadow_resolution {
        m.insert("shadowResolution".into(), json!(res));
    }
    if l.shadow_light_size > 0.0 {
        m.insert("shadowLightSize".into(), json!(l.shadow_light_size));
    }
    if l.shadow_fit_camera {
        m.insert("shadowFitCamera".into(), Value::Bool(true));
    }
    m.insert("position".into(), json!(l.position));
    m.insert("target".into(), json!(l.target));
    m.insert("direction".into(), json!(l.direction));
    if let Some(parent) = &l.parent_id {
        m.insert("parentId".into(), Value::String(parent.clone()));
    }
    if !l.enabled {
        m.insert("enabled".into(), Value::Bool(false));
    }
    Value::Object(m)
}

pub(super) fn composition_to_value(id: &str, c: &Composition) -> Value {
    let mut tl_val = timeline_to_value(&c.timeline, 0.0, c.bus_audio_eq.as_ref(), None);
    if let Some(m) = tl_val.as_object_mut() {
        // The master bus is the project's: a composition has none.
        m.remove("masterBusDb");
        m.insert("id".into(), Value::String(id.to_string()));
        m.insert("name".into(), Value::String(id.to_string()));
        m.insert("fps".into(), json!(c.fps));
        m.insert("durationInFrames".into(), json!(c.duration_in_frames));
        m.insert("width".into(), json!(c.width));
        m.insert("height".into(), json!(c.height));
        if let Some(bg) = c.background {
            m.insert("backgroundColor".into(), Value::String(hex_rgb(bg)));
        }
        if !c.controls.is_empty() {
            m.insert(
                "compositionControls".into(),
                composition_controls_to_value(&c.controls),
            );
        }
    }
    tl_val
}

pub(crate) fn project_to_value(project: &Project) -> Value {
    let mut comp_keys: Vec<&String> = project.compositions.keys().collect();
    comp_keys.sort();
    let comps = Value::Array(
        comp_keys
            .into_iter()
            .filter_map(|id| {
                project
                    .compositions
                    .get(id)
                    .map(|c| composition_to_value(id, c))
            })
            .collect(),
    );
    let mut media_map = Map::new();
    let mut mkeys: Vec<&String> = project.media.keys().collect();
    mkeys.sort();
    for k in mkeys {
        if let Some(v) = project.media.get(k) {
            media_map.insert(k.clone(), Value::String(v.clone()));
        }
    }
    let mut metadata = json!({
        "width": project.width,
        "height": project.height,
        "fps": project.fps,
        "backgroundColor": hex_rgb(project.background),
    });
    if project.working_format != WorkingFormat::Float16 {
        metadata["workingFormat"] = Value::String(project.working_format.as_str().into());
    }
    if let Some(color) = &project.color_management {
        metadata["colorManagement"] = json!({
            "config": color.config,
            "workingSpace": color.working_space,
            "display": color.display,
            "view": color.view,
            "hdrView": color.hdr_view,
        });
    }
    json!({
        "schemaVersion": super::super::SCHEMA_VERSION,
        "id": "p",
        "name": "p",
        "metadata": metadata,
        "media": Value::Object(media_map),
        "timeline": timeline_to_value(
            &project.timeline,
            project.master_bus_db,
            project.bus_audio_eq.as_ref(),
            Some(&comps),
        ),
    })
}
