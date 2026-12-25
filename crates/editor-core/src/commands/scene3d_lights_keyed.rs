//! Keyframe-aware `updateLight3d` execution, locked-track checks, winning-lane writes, and
//! link/expression refusal with rollback.

use super::keyframes::{put_key, restore_keyframes};
use super::scene3d_lights::{Light3dPatch, Scene3dLightsUndo, apply_light_patch};
use super::{
    ChangeKind, InverseOp, SessionDelta, SessionError, invalid, parse_property_id, timeline_mut,
};
use crate::compose::Scene;
use crate::graph::expression_report;
use crate::keyframes::ItemKeyframes;
use crate::project::{Light3D, Project};
use crate::property_registry::PropertyRegistry;
use crate::scene3d_lights::{LightValues, light_values};
use editor_types::property::{PropertyId, PropertyValue};
use std::collections::HashMap;

const CHANGED: f64 = 1e-6;
const REACHED: f64 = 1e-3;

enum ExpectedLight {
    Scalar(f64),
    Rgb([f64; 3]),
}

fn scene_of<'a>(
    project: &'a Project,
    composition_id: Option<&str>,
) -> Result<Scene<'a>, SessionError> {
    match composition_id {
        None => Ok(Scene::root(project)),
        Some(id) => Scene::composition(project, id, None).ok_or_else(|| SessionError::NotFound {
            what: format!("composition `{id}`"),
        }),
    }
}

fn is_light_keyable(property: &PropertyId) -> bool {
    matches!(
        property,
        PropertyId::LightIntensity
            | PropertyId::LightColor
            | PropertyId::LightConeAngle
            | PropertyId::LightConeFeather
            | PropertyId::LightPosition
            | PropertyId::Position
            | PropertyId::X
            | PropertyId::Y
            | PropertyId::Z
            | PropertyId::LightTarget
            | PropertyId::LightTargetX
            | PropertyId::LightTargetY
            | PropertyId::LightTargetZ
            | PropertyId::LightDirection
            | PropertyId::LightDirectionX
            | PropertyId::LightDirectionY
            | PropertyId::LightDirectionZ
    )
}

fn keyed_light_lanes(names: &[String]) -> Result<Vec<PropertyId>, SessionError> {
    names
        .iter()
        .map(|name| {
            let prop = parse_property_id(name)?;
            if is_light_keyable(&prop) {
                Ok(prop)
            } else {
                Err(invalid(format!("a light has no `{name}` to key")))
            }
        })
        .collect()
}

fn patch_has_animatable(patch: &Light3dPatch) -> bool {
    patch.color.is_some()
        || patch.intensity.is_some()
        || patch.cone_angle_deg.is_some()
        || patch.cone_feather.is_some()
        || patch.position.is_some()
        || patch.target.is_some()
        || patch.direction.is_some()
}

fn apply_light_non_animatable(
    light: &mut Light3D,
    validated: &Light3D,
    patch: &Light3dPatch,
) -> bool {
    let mut changed = false;
    if patch.name.is_some() {
        light.name = validated.name.clone();
        changed = true;
    }
    if patch.kind.is_some() {
        light.kind = validated.kind;
        changed = true;
    }
    if patch.from.is_some() {
        light.from = validated.from;
        changed = true;
    }
    if patch.duration_in_frames.is_some() {
        light.duration_in_frames = validated.duration_in_frames;
        changed = true;
    }
    if patch.falloff.is_some() {
        light.falloff = validated.falloff;
        changed = true;
    }
    if patch.radius.is_some() {
        light.radius = validated.radius;
        changed = true;
    }
    if patch.falloff_distance.is_some() {
        light.falloff_distance = validated.falloff_distance;
        changed = true;
    }
    if patch.casts_shadows.is_some() {
        light.casts_shadows = validated.casts_shadows;
        changed = true;
    }
    if patch.shadow_darkness.is_some() {
        light.shadow_darkness = validated.shadow_darkness;
        changed = true;
    }
    if patch.shadow_diffusion.is_some() {
        light.shadow_diffusion = validated.shadow_diffusion;
        changed = true;
    }
    if patch.shadow_bias.is_some() {
        light.shadow_bias = validated.shadow_bias;
        changed = true;
    }
    if patch.shadow_resolution.is_some() {
        light.shadow_resolution = validated.shadow_resolution;
        changed = true;
    }
    if patch.shadow_light_size.is_some() {
        light.shadow_light_size = validated.shadow_light_size;
        changed = true;
    }
    if patch.shadow_fit_camera.is_some() {
        light.shadow_fit_camera = validated.shadow_fit_camera;
        changed = true;
    }
    if patch.parent_id.is_some() {
        light.parent_id = validated.parent_id.clone();
        changed = true;
    }
    if patch.enabled.is_some() {
        light.enabled = validated.enabled;
        changed = true;
    }
    changed
}

fn collect_light_pre_expr(
    scene: &Scene<'_>,
    light_id: &str,
    frame: i64,
    patch: &Light3dPatch,
) -> HashMap<PropertyId, f64> {
    let time = scene.frame_time(frame);
    let mut out = HashMap::new();
    let mut record = |prop: PropertyId| {
        if let Some(pre) = expression_report(scene, light_id, &prop, time, scene.fps)
            .and_then(|r| r.pre.as_scalar())
        {
            out.insert(prop, pre);
        }
    };
    if patch.intensity.is_some() {
        record(PropertyId::LightIntensity);
    }
    if patch.cone_angle_deg.is_some() {
        record(PropertyId::LightConeAngle);
    }
    if patch.cone_feather.is_some() {
        record(PropertyId::LightConeFeather);
    }
    if patch.position.is_some() {
        for p in [PropertyId::X, PropertyId::Y, PropertyId::Z] {
            record(p);
        }
    }
    if patch.target.is_some() {
        for p in [
            PropertyId::LightTargetX,
            PropertyId::LightTargetY,
            PropertyId::LightTargetZ,
        ] {
            record(p);
        }
    }
    if patch.direction.is_some() {
        for p in [
            PropertyId::LightDirectionX,
            PropertyId::LightDirectionY,
            PropertyId::LightDirectionZ,
        ] {
            record(p);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn apply_vec3_edit(
    keyframes: &mut HashMap<String, ItemKeyframes>,
    light_id: &str,
    rel: f64,
    keyed: &[PropertyId],
    pre_expr: &HashMap<PropertyId, f64>,
    vec3_prop: PropertyId,
    vec2_prop: Option<PropertyId>,
    scalar_props: [PropertyId; 3],
    old_v: [f64; 3],
    new_v: [f64; 3],
    base_slot: &mut [f64; 3],
    stored: &mut bool,
    keyframed: &mut bool,
    expected: &mut Vec<(PropertyId, ExpectedLight)>,
) {
    let has_lane = |p: &PropertyId| {
        keyframes
            .get(light_id)
            .is_some_and(|k| !k.lane(p).is_empty())
    };
    let changed = [0, 1, 2].map(|i| (new_v[i] - old_v[i]).abs() > CHANGED);
    let has_vec3 = has_lane(&vec3_prop) || keyed.contains(&vec3_prop);
    let has_vec2 = vec2_prop
        .as_ref()
        .is_some_and(|p| has_lane(p) || keyed.contains(p));
    let has_scalar =
        [0, 1, 2].map(|i| has_lane(&scalar_props[i]) || keyed.contains(&scalar_props[i]));
    let written = [0, 1, 2].map(|i| {
        let before = pre_expr.get(&scalar_props[i]).copied().unwrap_or(old_v[i]);
        new_v[i] + (before - old_v[i])
    });

    if let Some(ref vp2) = vec2_prop
        && has_vec2
    {
        let governs_changed = (!has_scalar[0] && changed[0]) || (!has_scalar[1] && changed[1]);
        if governs_changed || keyed.contains(vp2) {
            put_key(
                keyframes.entry(light_id.to_string()).or_default(),
                vp2.clone(),
                rel,
                PropertyValue::Vec2([written[0], written[1]]),
                None,
            );
            *keyframed = true;
        }
    }
    if has_vec3 {
        let governs_changed = (0..3).any(|i| !has_scalar[i] && !(i < 2 && has_vec2) && changed[i]);
        if governs_changed || keyed.contains(&vec3_prop) {
            put_key(
                keyframes.entry(light_id.to_string()).or_default(),
                vec3_prop,
                rel,
                PropertyValue::Vec3(written),
                None,
            );
            *keyframed = true;
        }
    }
    for i in 0..3 {
        if has_scalar[i] {
            if changed[i] || keyed.contains(&scalar_props[i]) {
                put_key(
                    keyframes.entry(light_id.to_string()).or_default(),
                    scalar_props[i].clone(),
                    rel,
                    PropertyValue::Scalar(written[i]),
                    None,
                );
                *keyframed = true;
            }
        } else if !has_vec3 && !(i < 2 && has_vec2) && changed[i] {
            base_slot[i] = written[i];
            *stored = true;
        }
        if changed[i] {
            expected.push((scalar_props[i].clone(), ExpectedLight::Scalar(new_v[i])));
        }
    }
}

fn light_value_matches(now: &LightValues, prop: &PropertyId, expected: &ExpectedLight) -> bool {
    match (prop, expected) {
        (PropertyId::LightIntensity, ExpectedLight::Scalar(v)) => {
            (now.intensity - v).abs() <= REACHED
        }
        (PropertyId::LightConeAngle, ExpectedLight::Scalar(v)) => {
            (now.cone_angle_deg - v).abs() <= REACHED
        }
        (PropertyId::LightConeFeather, ExpectedLight::Scalar(v)) => {
            (now.cone_feather - v).abs() <= REACHED
        }
        (PropertyId::X, ExpectedLight::Scalar(v)) => (now.position[0] - v).abs() <= REACHED,
        (PropertyId::Y, ExpectedLight::Scalar(v)) => (now.position[1] - v).abs() <= REACHED,
        (PropertyId::Z, ExpectedLight::Scalar(v)) => (now.position[2] - v).abs() <= REACHED,
        (PropertyId::LightTargetX, ExpectedLight::Scalar(v)) => {
            (now.target[0] - v).abs() <= REACHED
        }
        (PropertyId::LightTargetY, ExpectedLight::Scalar(v)) => {
            (now.target[1] - v).abs() <= REACHED
        }
        (PropertyId::LightTargetZ, ExpectedLight::Scalar(v)) => {
            (now.target[2] - v).abs() <= REACHED
        }
        (PropertyId::LightDirectionX, ExpectedLight::Scalar(v)) => {
            (now.direction[0] - v).abs() <= REACHED
        }
        (PropertyId::LightDirectionY, ExpectedLight::Scalar(v)) => {
            (now.direction[1] - v).abs() <= REACHED
        }
        (PropertyId::LightDirectionZ, ExpectedLight::Scalar(v)) => {
            (now.direction[2] - v).abs() <= REACHED
        }
        (PropertyId::LightColor, ExpectedLight::Rgb(rgb)) => {
            (0..3).all(|i| (now.color[i] - rgb[i]).abs() <= REACHED)
        }
        _ => true,
    }
}

fn not_reached_light(
    project: &Project,
    composition_id: Option<&str>,
    light_id: &str,
    frame: i64,
    expected: &[(PropertyId, ExpectedLight)],
) -> Result<Option<String>, SessionError> {
    if expected.is_empty() {
        return Ok(None);
    }
    let scene = scene_of(project, composition_id)?;
    let Some(light) = scene.timeline.light(light_id) else {
        return Ok(None);
    };
    let now = light_values(&scene, light, frame as f64);
    Ok(expected
        .iter()
        .find(|(prop, exp)| !light_value_matches(&now, prop, exp))
        .map(|(prop, _)| PropertyRegistry::canonical_key(prop)))
}

pub(super) fn put_back_light(
    project: &mut Project,
    composition_id: Option<&str>,
    old_light: &Light3D,
    old_keyframes: Option<ItemKeyframes>,
    old_last_end: i64,
) -> Result<(), SessionError> {
    let tl = timeline_mut(project, composition_id)?;
    if let Some(existing) = tl.lights.iter_mut().find(|l| l.id == old_light.id) {
        *existing = old_light.clone();
    } else {
        tl.lights.push(old_light.clone());
    }
    restore_keyframes(tl, &old_light.id, old_keyframes);
    tl.last_end = old_last_end;
    Ok(())
}

pub(super) fn exec_update_light(
    project: &mut Project,
    composition_id: &Option<String>,
    light_id: &str,
    patch: &Light3dPatch,
    frame: Option<i64>,
    keyed: &[String],
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let scope = composition_id.as_deref();
    let keyed_props = keyed_light_lanes(keyed)?;
    if !keyed_props.is_empty() && frame.is_none() {
        return Err(invalid("`frame` is required when `keyed` is non-empty"));
    }
    let (old_light, old_keyframes, old_last_end, validated, old_vals, pre_expr) = {
        let scene = scene_of(project, scope)?;
        let light = scene
            .timeline
            .light(light_id)
            .ok_or_else(|| SessionError::NotFound {
                what: format!("light `{light_id}`"),
            })?;
        if scene
            .timeline
            .tracks
            .iter()
            .any(|t| t.id == light.track_id && t.locked)
        {
            return Err(invalid(format!(
                "the track of light `{light_id}` is locked"
            )));
        }
        let mut validated = light.clone();
        apply_light_patch(&mut validated, patch)?;
        if let Some(f) = frame
            && (patch_has_animatable(patch) || !keyed_props.is_empty())
        {
            let end = validated.from + validated.duration_in_frames;
            if !(validated.from..end).contains(&f) {
                return Err(invalid(format!(
                    "frame {f} is outside light `{light_id}`, which runs from {} to {}",
                    validated.from,
                    end - 1
                )));
            }
        }
        let old_vals = frame.map(|f| light_values(&scene, light, f as f64));
        let pre_expr = frame
            .map(|f| collect_light_pre_expr(&scene, light_id, f, patch))
            .unwrap_or_default();
        (
            light.clone(),
            scene.timeline.keyframes.get(light_id).cloned(),
            scene.timeline.last_end,
            validated,
            old_vals,
            pre_expr,
        )
    };

    let tl = timeline_mut(project, scope)?;
    let (mut stored, mut keyframed) = (false, false);
    let mut expected = Vec::new();
    let span = {
        let light = tl
            .lights
            .iter_mut()
            .find(|l| l.id == light_id)
            .ok_or_else(|| SessionError::NotFound {
                what: format!("light `{light_id}`"),
            })?;
        if apply_light_non_animatable(light, &validated, patch) {
            stored = true;
        }
        if let Some(f) = frame {
            let rel = (f - light.from) as f64;
            let old_v = old_vals.unwrap_or(LightValues {
                color: old_light.color,
                intensity: old_light.intensity,
                cone_angle_deg: old_light.cone_angle_deg,
                cone_feather: old_light.cone_feather,
                position: old_light.position,
                target: old_light.target,
                direction: old_light.direction,
            });
            let mut apply_scalar =
                |val: Option<f64>, prop: PropertyId, old_s: f64, slot: &mut f64| {
                    let Some(new_s) = val else { return };
                    let changed = (new_s - old_s).abs() > CHANGED;
                    let has_keys = tl
                        .keyframes
                        .get(light_id)
                        .is_some_and(|k| !k.lane(&prop).is_empty());
                    let force_key = keyed_props.contains(&prop);
                    if changed || force_key {
                        let before = pre_expr.get(&prop).copied().unwrap_or(old_s);
                        let written = new_s + (before - old_s);
                        if has_keys || force_key {
                            put_key(
                                tl.keyframes.entry(light_id.to_string()).or_default(),
                                prop.clone(),
                                rel,
                                PropertyValue::Scalar(written),
                                None,
                            );
                            keyframed = true;
                        } else {
                            *slot = written;
                            stored = true;
                        }
                        if changed {
                            expected.push((prop, ExpectedLight::Scalar(new_s)));
                        }
                    }
                };
            apply_scalar(
                patch.intensity.map(|_| validated.intensity),
                PropertyId::LightIntensity,
                old_v.intensity,
                &mut light.intensity,
            );
            apply_scalar(
                patch.cone_angle_deg.map(|_| validated.cone_angle_deg),
                PropertyId::LightConeAngle,
                old_v.cone_angle_deg,
                &mut light.cone_angle_deg,
            );
            apply_scalar(
                patch.cone_feather.map(|_| validated.cone_feather),
                PropertyId::LightConeFeather,
                old_v.cone_feather,
                &mut light.cone_feather,
            );
            if patch.color.is_some() {
                let new_c = validated.color;
                let changed = (0..3).any(|i| (new_c[i] - old_v.color[i]).abs() > CHANGED);
                let has_keys = tl
                    .keyframes
                    .get(light_id)
                    .is_some_and(|k| !k.lane(&PropertyId::LightColor).is_empty());
                let force_key = keyed_props.contains(&PropertyId::LightColor);
                if changed || force_key {
                    if has_keys || force_key {
                        put_key(
                            tl.keyframes.entry(light_id.to_string()).or_default(),
                            PropertyId::LightColor,
                            rel,
                            PropertyValue::ColorRgba([
                                new_c[0] as f32,
                                new_c[1] as f32,
                                new_c[2] as f32,
                                1.0,
                            ]),
                            None,
                        );
                        keyframed = true;
                    } else {
                        light.color = new_c;
                        stored = true;
                    }
                    if changed {
                        expected.push((PropertyId::LightColor, ExpectedLight::Rgb(new_c)));
                    }
                }
            }
            if patch.position.is_some() {
                apply_vec3_edit(
                    &mut tl.keyframes,
                    light_id,
                    rel,
                    &keyed_props,
                    &pre_expr,
                    PropertyId::LightPosition,
                    Some(PropertyId::Position),
                    [PropertyId::X, PropertyId::Y, PropertyId::Z],
                    old_v.position,
                    validated.position,
                    &mut light.position,
                    &mut stored,
                    &mut keyframed,
                    &mut expected,
                );
            }
            if patch.target.is_some() {
                apply_vec3_edit(
                    &mut tl.keyframes,
                    light_id,
                    rel,
                    &keyed_props,
                    &pre_expr,
                    PropertyId::LightTarget,
                    None,
                    [
                        PropertyId::LightTargetX,
                        PropertyId::LightTargetY,
                        PropertyId::LightTargetZ,
                    ],
                    old_v.target,
                    validated.target,
                    &mut light.target,
                    &mut stored,
                    &mut keyframed,
                    &mut expected,
                );
            }
            if patch.direction.is_some() {
                apply_vec3_edit(
                    &mut tl.keyframes,
                    light_id,
                    rel,
                    &keyed_props,
                    &pre_expr,
                    PropertyId::LightDirection,
                    None,
                    [
                        PropertyId::LightDirectionX,
                        PropertyId::LightDirectionY,
                        PropertyId::LightDirectionZ,
                    ],
                    old_v.direction,
                    validated.direction,
                    &mut light.direction,
                    &mut stored,
                    &mut keyframed,
                    &mut expected,
                );
            }
        } else {
            if patch.color.is_some() {
                light.color = validated.color;
                stored = true;
            }
            if patch.intensity.is_some() {
                light.intensity = validated.intensity;
                stored = true;
            }
            if patch.cone_angle_deg.is_some() {
                light.cone_angle_deg = validated.cone_angle_deg;
                stored = true;
            }
            if patch.cone_feather.is_some() {
                light.cone_feather = validated.cone_feather;
                stored = true;
            }
            if patch.position.is_some() {
                light.position = validated.position;
                stored = true;
            }
            if patch.target.is_some() {
                light.target = validated.target;
                stored = true;
            }
            if patch.direction.is_some() {
                light.direction = validated.direction;
                stored = true;
            }
        }
        (light.from, light.from + light.duration_in_frames)
    };
    super::timeline::recompute_timeline_derived(tl);

    if let Some(f) = frame
        && let Some(property) = not_reached_light(project, scope, light_id, f, &expected)?
    {
        put_back_light(project, scope, &old_light, old_keyframes, old_last_end)?;
        return Err(invalid(format!(
            "`{property}` of light `{light_id}` follows a link or an expression: turn that off first"
        )));
    }

    if stored || !keyframed {
        delta.changes.push(ChangeKind::Transforms);
    }
    if keyframed {
        delta.changes.push(ChangeKind::Keyframes);
    }
    delta.affected_item_ids.push(light_id.to_string());
    delta.affected_frame_ranges.push(span);
    Ok(InverseOp::RestoreScene3dLights(Box::new(
        Scene3dLightsUndo::RestoreLight {
            composition_id: composition_id.clone(),
            light: Box::new(old_light),
            old_keyframes,
            old_last_end,
        },
    )))
}
