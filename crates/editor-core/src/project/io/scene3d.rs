//! JSON serialization and deserialization for composition-wide 3D scene settings (`timeline.scene3d`),
//! per-layer 3D materials (`material3d`), and 3D extrusion settings (`extrusion`).

use super::super::{
    ProjectError, refuse,
    types::{
        ExtrusionBevelStyle, ExtrusionDirection, ExtrusionMaterial, ExtrusionSettings, Fog3dMode,
        Fog3dSettings, LayerMaterial3D, Scene3dMotionBlurSettings, Scene3dSettings, Sky3dKind,
        Sky3dSettings,
    },
};
use super::helpers::{flag, number, object, warn_unknown_keys};
use serde_json::{Map, Value, json};

const SCENE3D_KEYS: &[&str] = &["linearShading", "sky", "fog", "motionBlur"];

const MOTION_BLUR_3D_KEYS: &[&str] = &[
    "shutterDegrees",
    "shutterAngle",
    "shutterPhase",
    "samples",
    "previewSamples",
    "accumulateDof",
];

const SKY3D_KEYS: &[&str] = &[
    "kind",
    "color",
    "topColor",
    "bottomColor",
    "mediaId",
    "intensity",
    "rotationDeg",
];

const FOG3D_KEYS: &[&str] = &["mode", "color", "start", "end", "density"];

const LAYER_MATERIAL_3D_KEYS: &[&str] = &[
    "acceptsLights",
    "receivesShadows",
    "acceptsShadows",
    "shadowStrength",
    "castsShadows",
    "metallic",
    "roughness",
    "reflection",
];

const EXTRUSION_KEYS: &[&str] = &[
    "depth",
    "direction",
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
    "acceptsLights",
    "castsShadows",
    "receivesShadows",
    "acceptsShadows",
    "shadowStrength",
    "reflection",
];

pub(super) fn parse_scene_3d_settings(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Scene3dSettings, ProjectError> {
    let Some(v) = map.get("scene3d").filter(|v| !v.is_null()) else {
        return Ok(Scene3dSettings::default());
    };
    let swhat = format!("{what}'s `scene3d`");
    let obj = object(v, &swhat)?;
    warn_unknown_keys(obj, SCENE3D_KEYS, &swhat, warnings);
    let linear_shading = flag(obj, "linearShading", &swhat)?.unwrap_or(false);
    let sky = parse_sky_3d(obj.get("sky"), &swhat, warnings)?;
    let fog = parse_fog_3d(obj.get("fog"), &swhat, warnings)?;
    let motion_blur = parse_motion_blur_3d(obj.get("motionBlur"), &swhat, warnings)?;
    Ok(Scene3dSettings {
        linear_shading,
        sky,
        fog,
        motion_blur,
    })
}

fn parse_motion_blur_3d(
    v: Option<&Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<Scene3dMotionBlurSettings>, ProjectError> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let mbwhat = format!("{what}.motionBlur");
    let m = object(v, &mbwhat)?;
    warn_unknown_keys(m, MOTION_BLUR_3D_KEYS, &mbwhat, warnings);
    let d = Scene3dMotionBlurSettings::default();
    let shutter_degrees = match number(m, "shutterDegrees", &mbwhat)? {
        Some(v) => v,
        None => number(m, "shutterAngle", &mbwhat)?.unwrap_or(d.shutter_degrees),
    }
    .clamp(0.0, 360.0);
    let shutter_phase = number(m, "shutterPhase", &mbwhat)?
        .unwrap_or(-shutter_degrees * 0.5)
        .clamp(-360.0, 360.0);
    let samples = number(m, "samples", &mbwhat)?
        .map(|n| n.round().clamp(2.0, 64.0) as u32)
        .unwrap_or(d.samples);
    let preview_samples = number(m, "previewSamples", &mbwhat)?
        .map(|n| n.round().clamp(1.0, 64.0) as u32)
        .unwrap_or(d.preview_samples);
    let accumulate_dof = flag(m, "accumulateDof", &mbwhat)?.unwrap_or(d.accumulate_dof);
    Ok(Some(Scene3dMotionBlurSettings {
        shutter_degrees,
        shutter_phase,
        samples,
        preview_samples,
        accumulate_dof,
    }))
}

fn parse_sky_3d(
    v: Option<&Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<Sky3dSettings>, ProjectError> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let swhat = format!("{what}.sky");
    let m = object(v, &swhat)?;
    warn_unknown_keys(m, SKY3D_KEYS, &swhat, warnings);
    let d = Sky3dSettings::default();
    let kind = match m.get("kind").and_then(Value::as_str) {
        None => d.kind,
        Some(s) => Sky3dKind::from_str_id(s)
            .ok_or_else(|| refuse(format!("{swhat} has unknown `kind: {s}`")))?,
    };
    let color = crate::scene3d_bounds::clamp_rgb_warn(
        parse_f64_array(m, "color", d.color, &swhat)?,
        &format!("{swhat}.color"),
        warnings,
    );
    let top_color = crate::scene3d_bounds::clamp_rgb_warn(
        parse_f64_array(m, "topColor", d.top_color, &swhat)?,
        &format!("{swhat}.topColor"),
        warnings,
    );
    let bottom_color = crate::scene3d_bounds::clamp_rgb_warn(
        parse_f64_array(m, "bottomColor", d.bottom_color, &swhat)?,
        &format!("{swhat}.bottomColor"),
        warnings,
    );
    let media_id = m
        .get("mediaId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    if kind == Sky3dKind::Image && media_id.is_none() {
        warnings.push(format!(
            "{swhat} has kind `image` without `mediaId` (falls back to solid sky color)"
        ));
    }
    let intensity = crate::scene3d_bounds::clamp_warn(
        number(m, "intensity", &swhat)?.unwrap_or(d.intensity),
        crate::scene3d_bounds::SKY_INTENSITY_MIN,
        crate::scene3d_bounds::SKY_INTENSITY_MAX,
        &format!("{swhat}.intensity"),
        warnings,
    );
    let rotation_deg = crate::scene3d_bounds::clamp_warn(
        number(m, "rotationDeg", &swhat)?.unwrap_or(d.rotation_deg),
        crate::scene3d_bounds::ROTATION_DEG_MIN,
        crate::scene3d_bounds::ROTATION_DEG_MAX,
        &format!("{swhat}.rotationDeg"),
        warnings,
    );
    Ok(Some(Sky3dSettings {
        kind,
        color,
        top_color,
        bottom_color,
        media_id,
        intensity,
        rotation_deg,
    }))
}

fn parse_fog_3d(
    v: Option<&Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<Fog3dSettings>, ProjectError> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let fwhat = format!("{what}.fog");
    let m = object(v, &fwhat)?;
    warn_unknown_keys(m, FOG3D_KEYS, &fwhat, warnings);
    let d = Fog3dSettings::default();
    let mode = match m.get("mode").and_then(Value::as_str) {
        None => d.mode,
        Some(s) => Fog3dMode::from_str_id(s)
            .ok_or_else(|| refuse(format!("{fwhat} has unknown `mode: {s}`")))?,
    };
    let color = crate::scene3d_bounds::clamp_rgb_warn(
        parse_f64_array(m, "color", d.color, &fwhat)?,
        &format!("{fwhat}.color"),
        warnings,
    );
    let start = crate::scene3d_bounds::clamp_warn(
        number(m, "start", &fwhat)?.unwrap_or(d.start),
        crate::scene3d_bounds::FOG_DISTANCE_MIN,
        crate::scene3d_bounds::FOG_DISTANCE_MAX,
        &format!("{fwhat}.start"),
        warnings,
    );
    let end = crate::scene3d_bounds::clamp_warn(
        number(m, "end", &fwhat)?.unwrap_or(d.end),
        1.0,
        crate::scene3d_bounds::FOG_DISTANCE_MAX,
        &format!("{fwhat}.end"),
        warnings,
    )
    .max(start + 1.0);
    let density = number(m, "density", &fwhat)?
        .filter(|x| x.is_finite() && *x > 0.0)
        .map(|x| {
            crate::scene3d_bounds::clamp_warn(
                x,
                1.0e-9,
                crate::scene3d_bounds::FOG_DENSITY_MAX,
                &format!("{fwhat}.density"),
                warnings,
            )
        });
    Ok(Some(Fog3dSettings {
        mode,
        color,
        start,
        end,
        density,
    }))
}

pub(super) fn scene_3d_to_value(settings: &Scene3dSettings) -> Option<Value> {
    if *settings == Scene3dSettings::default() {
        return None;
    }
    let mut m = Map::new();
    if settings.linear_shading {
        m.insert("linearShading".into(), Value::Bool(true));
    }
    if let Some(sky) = &settings.sky {
        let mut sm = Map::new();
        sm.insert("kind".into(), Value::String(sky.kind.as_str().into()));
        sm.insert("color".into(), json!(sky.color));
        sm.insert("topColor".into(), json!(sky.top_color));
        sm.insert("bottomColor".into(), json!(sky.bottom_color));
        if let Some(mid) = &sky.media_id {
            sm.insert("mediaId".into(), Value::String(mid.clone()));
        }
        sm.insert("intensity".into(), json!(sky.intensity));
        if sky.rotation_deg.abs() > 1e-6 {
            sm.insert("rotationDeg".into(), json!(sky.rotation_deg));
        }
        m.insert("sky".into(), Value::Object(sm));
    }
    if let Some(fog) = &settings.fog {
        let mut fm = Map::new();
        fm.insert("mode".into(), Value::String(fog.mode.as_str().into()));
        fm.insert("color".into(), json!(fog.color));
        fm.insert("start".into(), json!(fog.start));
        fm.insert("end".into(), json!(fog.end));
        if let Some(dens) = fog.density {
            fm.insert("density".into(), json!(dens));
        }
        m.insert("fog".into(), Value::Object(fm));
    }
    if let Some(mb) = &settings.motion_blur {
        let mut mbm = Map::new();
        mbm.insert("shutterDegrees".into(), json!(mb.shutter_degrees));
        mbm.insert("shutterPhase".into(), json!(mb.shutter_phase));
        mbm.insert("samples".into(), json!(mb.samples));
        mbm.insert("previewSamples".into(), json!(mb.preview_samples));
        if !mb.accumulate_dof {
            mbm.insert("accumulateDof".into(), Value::Bool(false));
        }
        m.insert("motionBlur".into(), Value::Object(mbm));
    }
    if m.is_empty() {
        None
    } else {
        Some(Value::Object(m))
    }
}

pub(super) fn parse_layer_material_3d(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<LayerMaterial3D>, ProjectError> {
    let Some(v) = map.get("material3d").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let mwhat = format!("{what}'s material3d");
    let m = object(v, &mwhat)?;
    warn_unknown_keys(m, LAYER_MATERIAL_3D_KEYS, &mwhat, warnings);
    let d = LayerMaterial3D::default();
    let receives_shadows = match flag(m, "receivesShadows", &mwhat)? {
        Some(v) => v,
        None => flag(m, "acceptsShadows", &mwhat)?.unwrap_or(d.receives_shadows),
    };
    Ok(Some(LayerMaterial3D {
        accepts_lights: flag(m, "acceptsLights", &mwhat)?.unwrap_or(d.accepts_lights),
        receives_shadows,
        shadow_strength: number(m, "shadowStrength", &mwhat)?
            .unwrap_or(d.shadow_strength)
            .clamp(0.0, 1.0),
        casts_shadows: flag(m, "castsShadows", &mwhat)?.unwrap_or(d.casts_shadows),
        metallic: number(m, "metallic", &mwhat)?
            .unwrap_or(d.metallic)
            .clamp(0.0, 1.0),
        roughness: number(m, "roughness", &mwhat)?
            .unwrap_or(d.roughness)
            .clamp(0.04, 1.0),
        reflection: number(m, "reflection", &mwhat)?
            .unwrap_or(d.reflection)
            .clamp(0.0, 4.0),
    }))
}

pub(super) fn layer_material_3d_to_value(mat: &LayerMaterial3D) -> Value {
    json!({
        "acceptsLights": mat.accepts_lights,
        "receivesShadows": mat.receives_shadows,
        "shadowStrength": mat.shadow_strength,
        "castsShadows": mat.casts_shadows,
        "metallic": mat.metallic,
        "roughness": mat.roughness,
        "reflection": mat.reflection,
    })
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
    let receives_shadows = match flag(m, "receivesShadows", what)? {
        Some(v) => v,
        None => flag(m, "acceptsShadows", what)?.unwrap_or(default.receives_shadows),
    };
    Ok(ExtrusionMaterial {
        base_color: crate::scene3d_bounds::clamp_rgba_warn(
            parse_f64_array(m, "baseColor", default.base_color, what)?,
            &format!("{what}.baseColor"),
            warnings,
        ),
        metallic: number(m, "metallic", what)?
            .unwrap_or(default.metallic)
            .clamp(0.0, 1.0),
        roughness: number(m, "roughness", what)?
            .unwrap_or(default.roughness)
            .clamp(0.04, 1.0),
        emissive: crate::scene3d_bounds::clamp_rgb_warn(
            parse_f64_array(m, "emissive", default.emissive, what)?,
            &format!("{what}.emissive"),
            warnings,
        ),
        accepts_lights: flag(m, "acceptsLights", what)?.unwrap_or(default.accepts_lights),
        casts_shadows: flag(m, "castsShadows", what)?.unwrap_or(default.casts_shadows),
        receives_shadows,
        shadow_strength: number(m, "shadowStrength", what)?
            .unwrap_or(default.shadow_strength)
            .clamp(0.0, 1.0),
        reflection: number(m, "reflection", what)?
            .unwrap_or(default.reflection)
            .clamp(0.0, 4.0),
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
    let depth = crate::scene3d_bounds::clamp_warn(
        number(em, "depth", &ewhat)?.unwrap_or(defaults.depth),
        crate::scene3d_bounds::EXTRUSION_DEPTH_MIN,
        crate::scene3d_bounds::EXTRUSION_DEPTH_MAX,
        &format!("{ewhat}.depth"),
        warnings,
    );
    let direction = match em.get("direction").and_then(Value::as_str) {
        None => defaults.direction,
        Some(s) => ExtrusionDirection::from_str_id(s)
            .ok_or_else(|| refuse(format!("{ewhat} has unknown `direction: {s}`")))?,
    };
    let bevel_style = match em.get("bevelStyle").and_then(Value::as_str) {
        None => defaults.bevel_style,
        Some(s) => ExtrusionBevelStyle::from_str_id(s)
            .ok_or_else(|| refuse(format!("{ewhat} has unknown `bevelStyle: {s}`")))?,
    };
    let bevel_depth = crate::scene3d_bounds::clamp_warn(
        number(em, "bevelDepth", &ewhat)?.unwrap_or(defaults.bevel_depth),
        crate::scene3d_bounds::EXTRUSION_BEVEL_DEPTH_MIN,
        crate::scene3d_bounds::EXTRUSION_BEVEL_DEPTH_MAX,
        &format!("{ewhat}.bevelDepth"),
        warnings,
    );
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
        direction,
        bevel_style,
        bevel_depth,
        bevel_segments,
        front_material,
        bevel_material,
        side_material,
    }))
}

pub(super) fn warn_timeline_scene3d_issues(
    timeline: &super::super::types::Timeline,
    media: &std::collections::HashMap<String, String>,
    compositions: &std::collections::HashMap<String, super::super::types::Composition>,
    what: &str,
    warnings: &mut Vec<String>,
) {
    if let Some(sky) = &timeline.scene_3d.sky
        && sky.kind == Sky3dKind::Image
        && let Some(mid) = &sky.media_id
        && !media.is_empty()
        && !media.contains_key(mid)
    {
        warnings.push(format!(
            "{what}'s `scene3d.sky` references missing media `{mid}` (falls back to solid sky color)"
        ));
    }
    for layer in &timeline.layers {
        if layer.collapse_transformations
            && let super::super::types::Content::Composition { id: comp_id, .. } = &layer.content
            && let Some(comp) = compositions.get(comp_id)
            && comp.timeline.scene_3d != Scene3dSettings::default()
        {
            warnings.push(format!(
                "{what}'s collapsed composition layer `{}` joins its parent's 3D scene; nested composition `{comp_id}`'s own `scene3d` settings are ignored while collapsed",
                layer.id
            ));
        }
        if layer.material_3d.is_none() {
            continue;
        }
        if matches!(layer.content, super::super::types::Content::GltfModel(_)) {
            warnings.push(format!(
                "{what}'s glTF layer `{}` has `material3d` (ignored; glTF uses its own PBR materials)",
                layer.id
            ));
        } else if matches!(layer.content, super::super::types::Content::Null) {
            warnings.push(format!(
                "{what}'s null layer `{}` has `material3d` (ignored)",
                layer.id
            ));
        } else if timeline.extrusions.contains_key(&layer.id) {
            warnings.push(format!(
                "{what}'s extruded layer `{}` has `material3d` (ignored; extrusion uses front/bevel/side materials)",
                layer.id
            ));
        } else if !layer.transform_3d.is_3d {
            warnings.push(format!(
                "{what}'s 2D layer `{}` has `material3d` (inactive while `transform3d.is3d` is false)",
                layer.id
            ));
        }
    }
}

pub(super) fn keep_engine_owned_scene3d(
    old: Option<&super::super::types::Timeline>,
    next: &mut super::super::types::Timeline,
) {
    match old {
        Some(prev) => {
            next.cameras.clone_from(&prev.cameras);
            next.lights.clone_from(&prev.lights);
            next.scene_3d.clone_from(&prev.scene_3d);
            let live_ids: std::collections::HashSet<&str> =
                next.layers.iter().map(|l| l.id.as_str()).collect();
            next.extrusions.clear();
            for (id, ext) in &prev.extrusions {
                if live_ids.contains(id.as_str()) {
                    next.extrusions.insert(id.clone(), *ext);
                }
            }
        }
        None => {
            next.cameras.clear();
            next.lights.clear();
            next.extrusions.clear();
            next.scene_3d = Default::default();
        }
    }
}

pub(super) fn extrusion_material_to_value(mat: &ExtrusionMaterial) -> Value {
    let mut m = Map::new();
    m.insert("baseColor".into(), json!(mat.base_color));
    m.insert("metallic".into(), json!(mat.metallic));
    m.insert("roughness".into(), json!(mat.roughness));
    m.insert("emissive".into(), json!(mat.emissive));
    if !mat.accepts_lights {
        m.insert("acceptsLights".into(), Value::Bool(false));
    }
    m.insert("castsShadows".into(), Value::Bool(mat.casts_shadows));
    m.insert("receivesShadows".into(), Value::Bool(mat.receives_shadows));
    if (mat.shadow_strength - 1.0).abs() > 1e-6 {
        m.insert("shadowStrength".into(), json!(mat.shadow_strength));
    }
    if mat.reflection > 1e-6 {
        m.insert("reflection".into(), json!(mat.reflection));
    }
    Value::Object(m)
}

pub(super) fn extrusion_to_value(ext: &ExtrusionSettings) -> Value {
    let mut m = Map::new();
    m.insert("depth".into(), json!(ext.depth));
    if ext.direction != ExtrusionDirection::Both {
        m.insert(
            "direction".into(),
            Value::String(ext.direction.as_str().into()),
        );
    }
    m.insert(
        "bevelStyle".into(),
        Value::String(ext.bevel_style.as_str().into()),
    );
    m.insert("bevelDepth".into(), json!(ext.bevel_depth));
    m.insert("bevelSegments".into(), json!(ext.bevel_segments));
    m.insert(
        "frontMaterial".into(),
        extrusion_material_to_value(&ext.front_material),
    );
    m.insert(
        "bevelMaterial".into(),
        extrusion_material_to_value(&ext.bevel_material),
    );
    m.insert(
        "sideMaterial".into(),
        extrusion_material_to_value(&ext.side_material),
    );
    Value::Object(m)
}
