//! Undoable 3D lighting, vector/text extrusion, and glTF/GLB model commands
//! (`addLight3d`, `updateLight3d`, `removeLight3d`, `setExtrusion`, `addGltfModel`).

use super::scene3d_lights_keyed::{exec_update_light, put_back_light};
use super::scene3d_settings::apply_extrusion_spec;
pub use super::scene3d_settings::{ExtrusionMaterialSpec, ExtrusionSettingsSpec};
use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError, timeline_mut};
use crate::keyframes::ItemKeyframes;
use crate::project::{
    AutoOrientMode, Content, ExtrusionSettings, GltfModelRef, Layer, Light3D, Light3DKind,
    LightFalloff, Project, Transform3D,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Typed partial patch for [`Light3D`] properties (`updateLight3d`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Light3dPatch {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub from: Option<i64>,
    #[serde(default)]
    pub duration_in_frames: Option<i64>,
    #[serde(default)]
    pub color: Option<[f64; 3]>,
    #[serde(default)]
    pub intensity: Option<f64>,
    #[serde(default)]
    pub falloff: Option<String>,
    #[serde(default)]
    pub radius: Option<f64>,
    #[serde(default)]
    pub falloff_distance: Option<f64>,
    #[serde(default)]
    pub cone_angle_deg: Option<f64>,
    #[serde(default)]
    pub cone_feather: Option<f64>,
    #[serde(default)]
    pub casts_shadows: Option<bool>,
    #[serde(default)]
    pub shadow_darkness: Option<f64>,
    #[serde(default)]
    pub shadow_diffusion: Option<f64>,
    #[serde(default)]
    pub shadow_bias: Option<f64>,
    #[serde(default)]
    pub shadow_resolution: Option<u32>,
    #[serde(default)]
    pub shadow_light_size: Option<f64>,
    #[serde(default)]
    pub shadow_fit_camera: Option<bool>,
    #[serde(default)]
    pub position: Option<[f64; 3]>,
    #[serde(default)]
    pub target: Option<[f64; 3]>,
    #[serde(default)]
    pub direction: Option<[f64; 3]>,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// Snapshot used to undo `addLight3d`, `updateLight3d`, `removeLight3d`, `setExtrusion`, and `addGltfModel`.
#[derive(Clone, Debug)]
pub(crate) enum Scene3dLightsUndo {
    RemoveAddedLight {
        composition_id: Option<String>,
        light_id: String,
        old_last_end: i64,
    },
    RestoreLight {
        composition_id: Option<String>,
        light: Box<Light3D>,
        old_keyframes: Option<ItemKeyframes>,
        old_last_end: i64,
    },
    ReinsertLight {
        composition_id: Option<String>,
        index: usize,
        light: Box<Light3D>,
        old_keyframes: Option<ItemKeyframes>,
        old_last_end: i64,
    },
    RestoreExtrusion {
        composition_id: Option<String>,
        item_id: String,
        old_extrusion: Option<Box<ExtrusionSettings>>,
    },
    RemoveAddedGltfModel {
        composition_id: Option<String>,
        item_id: String,
        old_last_end: i64,
    },
}

pub(super) fn apply_light_patch(
    light: &mut Light3D,
    patch: &Light3dPatch,
) -> Result<(), SessionError> {
    let mut next = light.clone();
    if let Some(name) = &patch.name {
        next.name = name.clone();
    }
    if let Some(kind_str) = &patch.kind {
        next.kind = Light3DKind::from_str_id(kind_str).ok_or_else(|| SessionError::Invalid {
            reason: format!("unknown light kind `{kind_str}`"),
        })?;
    }
    if let Some(from) = patch.from {
        next.from = from;
    }
    if let Some(dur) = patch.duration_in_frames {
        if dur < 1 {
            return Err(SessionError::Invalid {
                reason: "light `durationInFrames` must be >= 1".into(),
            });
        }
        next.duration_in_frames = dur;
    }
    if let Some(c) = patch.color {
        next.color = crate::scene3d_bounds::check_rgb(c, "color")?;
    }
    if let Some(intensity) = patch.intensity {
        next.intensity = crate::scene3d_bounds::check_range(
            intensity,
            crate::scene3d_bounds::LIGHT_INTENSITY_MIN,
            crate::scene3d_bounds::LIGHT_INTENSITY_MAX,
            "intensity",
        )?;
    }
    if let Some(falloff_str) = &patch.falloff {
        next.falloff =
            LightFalloff::from_str_id(falloff_str).ok_or_else(|| SessionError::Invalid {
                reason: format!("unknown light falloff `{falloff_str}`"),
            })?;
    }
    if let Some(radius) = patch.radius {
        next.radius = crate::scene3d_bounds::check_range(
            radius,
            crate::scene3d_bounds::LIGHT_DISTANCE_MIN,
            crate::scene3d_bounds::LIGHT_DISTANCE_MAX,
            "radius",
        )?;
    }
    if let Some(dist) = patch.falloff_distance {
        next.falloff_distance = crate::scene3d_bounds::check_range(
            dist,
            crate::scene3d_bounds::LIGHT_DISTANCE_MIN,
            crate::scene3d_bounds::LIGHT_DISTANCE_MAX,
            "falloffDistance",
        )?;
    }
    if let Some(cone) = patch.cone_angle_deg {
        if !cone.is_finite() || !(1.0..=178.0).contains(&cone) {
            return Err(SessionError::Invalid {
                reason: "`coneAngleDeg` must be finite in [1, 178]".into(),
            });
        }
        next.cone_angle_deg = cone;
    }
    if let Some(feather) = patch.cone_feather {
        if !feather.is_finite() || !(0.0..=1.0).contains(&feather) {
            return Err(SessionError::Invalid {
                reason: "`coneFeather` must be finite in [0, 1]".into(),
            });
        }
        next.cone_feather = feather;
    }
    if let Some(casts) = patch.casts_shadows {
        next.casts_shadows = casts;
    }
    if let Some(darkness) = patch.shadow_darkness {
        if !darkness.is_finite() || !(0.0..=1.0).contains(&darkness) {
            return Err(SessionError::Invalid {
                reason: "`shadowDarkness` must be finite in [0, 1]".into(),
            });
        }
        next.shadow_darkness = darkness;
    }
    if let Some(diff) = patch.shadow_diffusion {
        if !diff.is_finite() || !(0.0..=16.0).contains(&diff) {
            return Err(SessionError::Invalid {
                reason: "`shadowDiffusion` must be finite in [0, 16]".into(),
            });
        }
        next.shadow_diffusion = diff;
    }
    if let Some(bias) = patch.shadow_bias {
        if !bias.is_finite() || !(0.0..=0.1).contains(&bias) {
            return Err(SessionError::Invalid {
                reason: "`shadowBias` must be finite in [0, 0.1]".into(),
            });
        }
        next.shadow_bias = bias;
    }
    if let Some(res) = patch.shadow_resolution {
        if res == 0 {
            next.shadow_resolution = None;
        } else if (256..=4096).contains(&res) {
            next.shadow_resolution = Some(res);
        } else {
            return Err(SessionError::Invalid {
                reason: "`shadowResolution` must be 0 (auto) or in 256..=4096".into(),
            });
        }
    }
    if let Some(ls) = patch.shadow_light_size {
        if !ls.is_finite() || !(0.0..=1000.0).contains(&ls) {
            return Err(SessionError::Invalid {
                reason: "`shadowLightSize` must be finite in [0, 1000]".into(),
            });
        }
        next.shadow_light_size = ls;
    }
    if let Some(fit) = patch.shadow_fit_camera {
        next.shadow_fit_camera = fit;
    }
    if let Some(pos) = patch.position {
        next.position = crate::scene3d_bounds::check_vec3_range(
            pos,
            crate::scene3d_bounds::WORLD_COORD_MIN,
            crate::scene3d_bounds::WORLD_COORD_MAX,
            "position",
        )?;
    }
    if let Some(target) = patch.target {
        next.target = crate::scene3d_bounds::check_vec3_range(
            target,
            crate::scene3d_bounds::WORLD_COORD_MIN,
            crate::scene3d_bounds::WORLD_COORD_MAX,
            "target",
        )?;
    }
    if let Some(dir) = patch.direction {
        next.direction = crate::scene3d_bounds::check_vec3_range(
            dir,
            crate::scene3d_bounds::WORLD_COORD_MIN,
            crate::scene3d_bounds::WORLD_COORD_MAX,
            "direction",
        )?;
    }
    if let Some(parent_id) = &patch.parent_id {
        next.parent_id = (!parent_id.is_empty()).then(|| parent_id.clone());
    }
    if let Some(enabled) = patch.enabled {
        next.enabled = enabled;
    }
    *light = next;
    Ok(())
}

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    match cmd {
        Command::AddLight3d {
            composition_id,
            id,
            name,
            track_id,
            from,
            duration_in_frames,
            kind,
            patch,
        } => {
            if id.is_empty() {
                return Err(SessionError::Invalid {
                    reason: "light `id` must be non-empty".into(),
                });
            }
            if *duration_in_frames < 1 {
                return Err(SessionError::Invalid {
                    reason: "light `durationInFrames` must be >= 1".into(),
                });
            }
            let parsed_kind = match kind.as_deref() {
                None => Light3DKind::Spot,
                Some(s) => Light3DKind::from_str_id(s).ok_or_else(|| SessionError::Invalid {
                    reason: format!("unknown light kind `{s}`"),
                })?,
            };
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if super::timeline::has_item_id(tl, id) {
                return Err(SessionError::Invalid {
                    reason: format!("item `{id}` already exists"),
                });
            }
            if let Some(tid) = track_id
                && !tl.tracks.iter().any(|t| t.id == *tid)
            {
                return Err(SessionError::NotFound {
                    what: format!("track `{tid}`"),
                });
            }
            let old_last_end = tl.last_end;
            let track = track_id
                .clone()
                .or_else(|| tl.tracks.first().map(|t| t.id.clone()))
                .unwrap_or_default();
            let mut light =
                Light3D::with_defaults(id.clone(), track, *from, *duration_in_frames, parsed_kind);
            if let Some(n) = name {
                light.name = n.clone();
            }
            if let Some(p) = patch {
                apply_light_patch(&mut light, p)?;
            }
            tl.last_end = tl.last_end.max(light.from + light.duration_in_frames);
            tl.lights.push(light);
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(id.clone());
            delta
                .affected_frame_ranges
                .push((*from, *from + *duration_in_frames));
            Ok(InverseOp::RestoreScene3dLights(Box::new(
                Scene3dLightsUndo::RemoveAddedLight {
                    composition_id: composition_id.clone(),
                    light_id: id.clone(),
                    old_last_end,
                },
            )))
        }
        Command::UpdateLight3d {
            composition_id,
            light_id,
            patch,
            frame,
            keyed,
        } => exec_update_light(
            project,
            composition_id,
            light_id,
            patch,
            *frame,
            keyed,
            delta,
        ),
        Command::RemoveLight3d {
            composition_id,
            light_id,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let index = tl
                .lights
                .iter()
                .position(|l| l.id == *light_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("light `{light_id}`"),
                })?;
            let old_last_end = tl.last_end;
            let removed = tl.lights.remove(index);
            let old_keyframes = tl.keyframes.remove(light_id);
            super::timeline::recompute_timeline_derived(tl);
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(light_id.clone());
            delta
                .affected_frame_ranges
                .push((removed.from, removed.from + removed.duration_in_frames));
            Ok(InverseOp::RestoreScene3dLights(Box::new(
                Scene3dLightsUndo::ReinsertLight {
                    composition_id: composition_id.clone(),
                    index,
                    light: Box::new(removed),
                    old_keyframes,
                    old_last_end,
                },
            )))
        }
        Command::SetExtrusion {
            composition_id,
            item_id,
            extrusion,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let (from, dur) = tl
                .layers
                .iter()
                .find(|l| l.id == *item_id)
                .map(|l| (l.from, l.duration_in_frames))
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            let old_extrusion = tl.extrusion(item_id).copied();
            match extrusion {
                None => {
                    tl.set_extrusion(item_id.clone(), None);
                }
                Some(spec) => {
                    let next = apply_extrusion_spec(old_extrusion.unwrap_or_default(), spec)?;
                    tl.set_extrusion(item_id.clone(), Some(next));
                }
            }
            delta.changes.push(ChangeKind::Effects);
            delta.affected_item_ids.push(item_id.clone());
            delta.affected_frame_ranges.push((from, from + dur));
            Ok(InverseOp::RestoreScene3dLights(Box::new(
                Scene3dLightsUndo::RestoreExtrusion {
                    composition_id: composition_id.clone(),
                    item_id: item_id.clone(),
                    old_extrusion: old_extrusion.map(Box::new),
                },
            )))
        }
        Command::AddGltfModel {
            composition_id,
            id,
            track_id,
            from,
            duration_in_frames,
            media_id,
            scale,
            ibl_intensity,
            casts_shadows,
            receives_shadows,
            position,
            rotation,
        } => {
            if id.is_empty() {
                return Err(SessionError::Invalid {
                    reason: "glTF model `id` must be non-empty".into(),
                });
            }
            if media_id.is_empty() {
                return Err(SessionError::Invalid {
                    reason: "glTF model `mediaId` must be non-empty".into(),
                });
            }
            if *duration_in_frames < 1 {
                return Err(SessionError::Invalid {
                    reason: "glTF model `durationInFrames` must be >= 1".into(),
                });
            }
            if let Some(p) = position {
                crate::scene3d_bounds::check_vec3_range(
                    *p,
                    crate::scene3d_bounds::WORLD_COORD_MIN,
                    crate::scene3d_bounds::WORLD_COORD_MAX,
                    "position",
                )?;
            }
            if let Some(r) = rotation {
                crate::scene3d_bounds::check_vec3_range(
                    *r,
                    crate::scene3d_bounds::ROTATION_DEG_MIN,
                    crate::scene3d_bounds::ROTATION_DEG_MAX,
                    "rotation",
                )?;
            }
            let model_scale = crate::scene3d_bounds::check_range(
                scale.unwrap_or(1.0),
                crate::scene3d_bounds::GLTF_SCALE_MIN,
                crate::scene3d_bounds::GLTF_SCALE_MAX,
                "scale",
            )?;
            let ibl = crate::scene3d_bounds::check_range(
                ibl_intensity.unwrap_or(1.0),
                crate::scene3d_bounds::GLTF_IBL_MIN,
                crate::scene3d_bounds::GLTF_IBL_MAX,
                "iblIntensity",
            )?;
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if !tl.tracks.iter().any(|t| t.id == *track_id) {
                return Err(SessionError::NotFound {
                    what: format!("track `{track_id}`"),
                });
            }
            if super::timeline::has_item_id(tl, id) {
                return Err(SessionError::Invalid {
                    reason: format!("item `{id}` already exists"),
                });
            }
            let old_last_end = tl.last_end;
            let mut model = GltfModelRef::with_defaults(media_id.clone());
            model.scale = model_scale;
            model.ibl_intensity = ibl;
            if let Some(c) = casts_shadows {
                model.casts_shadows = *c;
            }
            if let Some(r) = receives_shadows {
                model.receives_shadows = *r;
            }
            let mut t3 = Transform3D {
                is_3d: true,
                ..Transform3D::default()
            };
            if let Some(p) = position {
                t3.position = *p;
            }
            if let Some(r) = rotation {
                t3.rotation = *r;
            }
            tl.layers.push(Layer {
                id: id.clone(),
                track_id: track_id.clone(),
                from: *from,
                duration_in_frames: *duration_in_frames,
                content: Content::GltfModel(Box::new(model)),
                source_size: None,
                transform: None,
                transform_3d: t3,
                material_3d: None,
                collapse_transformations: false,
                crop: None,
                blend_mode: 0,
                effects: Vec::new(),
                layer_styles: Vec::new(),
                is_guide: false,
                enabled: true,
                auto_orient: AutoOrientMode::Off,
                time_remap: None,
                parent: None,
                motion_layers: Vec::new(),
                motion_modifiers: Vec::new(),
                pin: None,
                live: None,
                live_effects: None,
                fade_in_seconds: 0.0,
                fade_out_seconds: 0.0,
                metadata: None,
                track_matte: None,
                control_overrides: BTreeMap::new(),
                linked_group_id: None,
                origin_id: None,
            });
            tl.last_end = tl.last_end.max(*from + *duration_in_frames);
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(id.clone());
            delta
                .affected_frame_ranges
                .push((*from, *from + *duration_in_frames));
            Ok(InverseOp::RestoreScene3dLights(Box::new(
                Scene3dLightsUndo::RemoveAddedGltfModel {
                    composition_id: composition_id.clone(),
                    item_id: id.clone(),
                    old_last_end,
                },
            )))
        }
        _ => Err(SessionError::Invalid {
            reason: "unexpected command routed to scene3d_lights executor".into(),
        }),
    }
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    let InverseOp::RestoreScene3dLights(undo) = inv else {
        return Err(SessionError::Invalid {
            reason: "unexpected inverse routed to scene3d_lights".into(),
        });
    };
    match undo.as_ref() {
        Scene3dLightsUndo::RemoveAddedLight {
            composition_id,
            light_id,
            old_last_end,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            tl.lights.retain(|l| l.id != *light_id);
            tl.keyframes.remove(light_id);
            tl.last_end = *old_last_end;
            Ok(SessionDelta::with_changes(
                delta_command,
                composition_id.clone(),
                vec![ChangeKind::Items],
                vec![light_id.clone()],
            ))
        }
        Scene3dLightsUndo::RestoreLight {
            composition_id,
            light,
            old_keyframes,
            old_last_end,
        } => {
            put_back_light(
                project,
                composition_id.as_deref(),
                light,
                old_keyframes.clone(),
                *old_last_end,
            )?;
            Ok(SessionDelta {
                affected_frame_ranges: vec![(light.from, light.from + light.duration_in_frames)],
                ..SessionDelta::with_changes(
                    delta_command,
                    composition_id.clone(),
                    vec![ChangeKind::Transforms, ChangeKind::Keyframes],
                    vec![light.id.clone()],
                )
            })
        }
        Scene3dLightsUndo::ReinsertLight {
            composition_id,
            index,
            light,
            old_keyframes,
            old_last_end,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let pos = (*index).min(tl.lights.len());
            let light_id = light.id.clone();
            tl.lights.insert(pos, (**light).clone());
            if let Some(kf) = old_keyframes {
                tl.keyframes.insert(light_id.clone(), kf.clone());
            }
            tl.last_end = *old_last_end;
            Ok(SessionDelta {
                affected_frame_ranges: vec![(light.from, light.from + light.duration_in_frames)],
                ..SessionDelta::with_changes(
                    delta_command,
                    composition_id.clone(),
                    vec![ChangeKind::Items],
                    vec![light_id],
                )
            })
        }
        Scene3dLightsUndo::RestoreExtrusion {
            composition_id,
            item_id,
            old_extrusion,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let (from, dur) = tl
                .layers
                .iter()
                .find(|l| l.id == *item_id)
                .map(|l| (l.from, l.duration_in_frames))
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            tl.restore_extrusion(item_id.clone(), old_extrusion.as_deref().copied());
            Ok(SessionDelta {
                affected_frame_ranges: vec![(from, from + dur)],
                ..SessionDelta::with_changes(
                    delta_command,
                    composition_id.clone(),
                    vec![ChangeKind::Effects],
                    vec![item_id.clone()],
                )
            })
        }
        Scene3dLightsUndo::RemoveAddedGltfModel {
            composition_id,
            item_id,
            old_last_end,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            tl.layers.retain(|l| l.id != *item_id);
            tl.keyframes.remove(item_id);
            tl.remove_extrusion(item_id);
            tl.last_end = *old_last_end;
            Ok(SessionDelta::with_changes(
                delta_command,
                composition_id.clone(),
                vec![ChangeKind::Items],
                vec![item_id.clone()],
            ))
        }
    }
}

#[cfg(test)]
#[path = "scene3d_lights_tests.rs"]
mod tests;
