//! JSON serialization and deserialization for composition-wide 3D scene settings (`timeline.scene3d`)
//! and optional per-layer 3D surface materials.

use super::super::{
    ProjectError,
    types::{ExtrusionMaterial, ExtrusionSettings, Scene3dSettings},
};
use super::helpers::{flag, object, warn_unknown_keys};
use serde_json::{Map, Value, json};

const SCENE3D_KEYS: &[&str] = &["linearShading"];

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
    Ok(Scene3dSettings { linear_shading })
}

pub(super) fn scene_3d_to_value(settings: &Scene3dSettings) -> Option<Value> {
    if *settings == Scene3dSettings::default() {
        return None;
    }
    let mut m = Map::new();
    if settings.linear_shading {
        m.insert("linearShading".into(), Value::Bool(true));
    }
    if m.is_empty() {
        None
    } else {
        Some(Value::Object(m))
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
    json!({
        "baseColor": mat.base_color,
        "metallic": mat.metallic,
        "roughness": mat.roughness,
        "emissive": mat.emissive,
        "castsShadows": mat.casts_shadows,
        "receivesShadows": mat.receives_shadows,
    })
}

pub(super) fn extrusion_to_value(ext: &ExtrusionSettings) -> Value {
    json!({
        "depth": ext.depth,
        "bevelStyle": ext.bevel_style.as_str(),
        "bevelDepth": ext.bevel_depth,
        "bevelSegments": ext.bevel_segments,
        "frontMaterial": extrusion_material_to_value(&ext.front_material),
        "bevelMaterial": extrusion_material_to_value(&ext.bevel_material),
        "sideMaterial": extrusion_material_to_value(&ext.side_material),
    })
}
