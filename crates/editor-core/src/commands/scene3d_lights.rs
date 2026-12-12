//! Undoable 3D lighting, vector/text extrusion, and glTF/GLB model commands
//! (`addLight3d`, `updateLight3d`, `removeLight3d`, `setExtrusion`, `addGltfModel`).

use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError, timeline_mut};
use crate::keyframes::ItemKeyframes;
use crate::project::{
    AutoOrientMode, Content, ExtrusionBevelStyle, ExtrusionMaterial, ExtrusionSettings,
    GltfModelRef, Layer, Light3D, Light3DKind, LightFalloff, Project, Transform3D,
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

/// Typed PBR material specification for an extruded 3D face (`frontMaterial`, `bevelMaterial`, `sideMaterial`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtrusionMaterialSpec {
    #[serde(default)]
    pub base_color: Option<[f64; 4]>,
    #[serde(default)]
    pub metallic: Option<f64>,
    #[serde(default)]
    pub roughness: Option<f64>,
    #[serde(default)]
    pub emissive: Option<[f64; 3]>,
    #[serde(default)]
    pub casts_shadows: Option<bool>,
    #[serde(default)]
    pub receives_shadows: Option<bool>,
}

/// Typed specification for [`ExtrusionSettings`] (`setExtrusion`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtrusionSettingsSpec {
    #[serde(default)]
    pub depth: Option<f64>,
    #[serde(default)]
    pub bevel_style: Option<String>,
    #[serde(default)]
    pub bevel_depth: Option<f64>,
    #[serde(default)]
    pub bevel_segments: Option<u32>,
    #[serde(default)]
    pub front_material: Option<ExtrusionMaterialSpec>,
    #[serde(default)]
    pub bevel_material: Option<ExtrusionMaterialSpec>,
    #[serde(default)]
    pub side_material: Option<ExtrusionMaterialSpec>,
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

fn check_vec3_finite(v: [f64; 3], field: &str) -> Result<(), SessionError> {
    if v.iter().all(|x| x.is_finite()) {
        Ok(())
    } else {
        Err(SessionError::Invalid {
            reason: format!("`{field}` must contain only finite numbers"),
        })
    }
}

fn check_vec4_finite(v: [f64; 4], field: &str) -> Result<(), SessionError> {
    if v.iter().all(|x| x.is_finite()) {
        Ok(())
    } else {
        Err(SessionError::Invalid {
            reason: format!("`{field}` must contain only finite numbers"),
        })
    }
}

fn apply_material_spec(
    base: ExtrusionMaterial,
    spec: &ExtrusionMaterialSpec,
    field: &str,
) -> Result<ExtrusionMaterial, SessionError> {
    let mut out = base;
    if let Some(c) = spec.base_color {
        check_vec4_finite(c, &format!("{field}.baseColor"))?;
        out.base_color = c;
    }
    if let Some(m) = spec.metallic {
        if !m.is_finite() || !(0.0..=1.0).contains(&m) {
            return Err(SessionError::Invalid {
                reason: format!("`{field}.metallic` must be finite in [0, 1]"),
            });
        }
        out.metallic = m;
    }
    if let Some(r) = spec.roughness {
        if !r.is_finite() || !(0.0..=1.0).contains(&r) {
            return Err(SessionError::Invalid {
                reason: format!("`{field}.roughness` must be finite in [0, 1]"),
            });
        }
        out.roughness = r.clamp(0.04, 1.0);
    }
    if let Some(e) = spec.emissive {
        check_vec3_finite(e, &format!("{field}.emissive"))?;
        out.emissive = e;
    }
    if let Some(c) = spec.casts_shadows {
        out.casts_shadows = c;
    }
    if let Some(r) = spec.receives_shadows {
        out.receives_shadows = r;
    }
    Ok(out)
}

fn apply_light_patch(light: &mut Light3D, patch: &Light3dPatch) -> Result<(), SessionError> {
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
        check_vec3_finite(c, "color")?;
        next.color = c;
    }
    if let Some(intensity) = patch.intensity {
        if !intensity.is_finite() || intensity < 0.0 {
            return Err(SessionError::Invalid {
                reason: "`intensity` must be finite and >= 0".into(),
            });
        }
        next.intensity = intensity;
    }
    if let Some(falloff_str) = &patch.falloff {
        next.falloff =
            LightFalloff::from_str_id(falloff_str).ok_or_else(|| SessionError::Invalid {
                reason: format!("unknown light falloff `{falloff_str}`"),
            })?;
    }
    if let Some(radius) = patch.radius {
        if !radius.is_finite() || radius <= 0.0 {
            return Err(SessionError::Invalid {
                reason: "`radius` must be finite and > 0".into(),
            });
        }
        next.radius = radius;
    }
    if let Some(dist) = patch.falloff_distance {
        if !dist.is_finite() || dist <= 0.0 {
            return Err(SessionError::Invalid {
                reason: "`falloffDistance` must be finite and > 0".into(),
            });
        }
        next.falloff_distance = dist;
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
    if let Some(pos) = patch.position {
        check_vec3_finite(pos, "position")?;
        next.position = pos;
    }
    if let Some(target) = patch.target {
        check_vec3_finite(target, "target")?;
        next.target = target;
    }
    if let Some(dir) = patch.direction {
        check_vec3_finite(dir, "direction")?;
        next.direction = dir;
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
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old_last_end = tl.last_end;
            let light = tl
                .lights
                .iter_mut()
                .find(|l| l.id == *light_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("light `{light_id}`"),
                })?;
            let old_light = light.clone();
            apply_light_patch(light, patch)?;
            let span = (light.from, light.from + light.duration_in_frames);
            super::timeline::recompute_timeline_derived(tl);
            delta.changes.push(ChangeKind::Transforms);
            delta.affected_item_ids.push(light_id.clone());
            delta.affected_frame_ranges.push(span);
            Ok(InverseOp::RestoreScene3dLights(Box::new(
                Scene3dLightsUndo::RestoreLight {
                    composition_id: composition_id.clone(),
                    light: Box::new(old_light),
                    old_last_end,
                },
            )))
        }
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
            let old_extrusion = tl.extrusions.get(item_id).copied();
            match extrusion {
                None => {
                    tl.extrusions.remove(item_id);
                }
                Some(spec) => {
                    let mut next = old_extrusion.unwrap_or_default();
                    if let Some(depth) = spec.depth {
                        if !depth.is_finite() || depth < 0.0 {
                            return Err(SessionError::Invalid {
                                reason: "`extrusion.depth` must be finite and >= 0".into(),
                            });
                        }
                        next.depth = depth;
                    }
                    if let Some(style_str) = &spec.bevel_style {
                        next.bevel_style =
                            ExtrusionBevelStyle::from_str_id(style_str).ok_or_else(|| {
                                SessionError::Invalid {
                                    reason: format!("unknown bevel style `{style_str}`"),
                                }
                            })?;
                    }
                    if let Some(bevel_depth) = spec.bevel_depth {
                        if !bevel_depth.is_finite() || bevel_depth < 0.0 {
                            return Err(SessionError::Invalid {
                                reason: "`extrusion.bevelDepth` must be finite and >= 0".into(),
                            });
                        }
                        next.bevel_depth = bevel_depth;
                    }
                    if let Some(segs) = spec.bevel_segments {
                        if segs == 0 || segs > 16 {
                            return Err(SessionError::Invalid {
                                reason: "`extrusion.bevelSegments` must be in 1..=16".into(),
                            });
                        }
                        next.bevel_segments = segs;
                    }
                    if let Some(mat) = &spec.front_material {
                        next.front_material =
                            apply_material_spec(next.front_material, mat, "frontMaterial")?;
                    }
                    if let Some(mat) = &spec.bevel_material {
                        next.bevel_material =
                            apply_material_spec(next.bevel_material, mat, "bevelMaterial")?;
                    }
                    if let Some(mat) = &spec.side_material {
                        next.side_material =
                            apply_material_spec(next.side_material, mat, "sideMaterial")?;
                    }
                    tl.extrusions.insert(item_id.clone(), next);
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
                check_vec3_finite(*p, "position")?;
            }
            if let Some(r) = rotation {
                check_vec3_finite(*r, "rotation")?;
            }
            let model_scale = scale.unwrap_or(1.0);
            if !model_scale.is_finite() || model_scale <= 0.0 {
                return Err(SessionError::Invalid {
                    reason: "glTF model `scale` must be finite and > 0".into(),
                });
            }
            let ibl = ibl_intensity.unwrap_or(1.0);
            if !ibl.is_finite() || ibl < 0.0 {
                return Err(SessionError::Invalid {
                    reason: "glTF model `iblIntensity` must be finite and >= 0".into(),
                });
            }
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
                collapse_transformations: false,
                crop: None,
                blend_mode: 0,
                effects: Vec::new(),
                layer_styles: Vec::new(),
                is_guide: false,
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
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Items],
                affected_item_ids: vec![light_id.clone()],
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
        Scene3dLightsUndo::RestoreLight {
            composition_id,
            light,
            old_last_end,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if let Some(existing) = tl.lights.iter_mut().find(|l| l.id == light.id) {
                *existing = (**light).clone();
            } else {
                tl.lights.push((**light).clone());
            }
            tl.last_end = *old_last_end;
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Transforms],
                affected_item_ids: vec![light.id.clone()],
                affected_frame_ranges: vec![(light.from, light.from + light.duration_in_frames)],
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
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
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Items],
                affected_item_ids: vec![light_id],
                affected_frame_ranges: vec![(light.from, light.from + light.duration_in_frames)],
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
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
            match old_extrusion {
                Some(ext) => {
                    tl.extrusions.insert(item_id.clone(), **ext);
                }
                None => {
                    tl.extrusions.remove(item_id);
                }
            }
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Effects],
                affected_item_ids: vec![item_id.clone()],
                affected_frame_ranges: vec![(from, from + dur)],
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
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
            tl.extrusions.remove(item_id);
            tl.last_end = *old_last_end;
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Items],
                affected_item_ids: vec![item_id.clone()],
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{COMMAND_CATALOG, normalize_command_json};
    use crate::project::{Project, SCHEMA_VERSION};
    use crate::session::Session;

    fn base_session() -> Session {
        let json = format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1280, "height": 720, "fps": 30}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [
                        {{"id": "title", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 90, "shapeType": "rectangle"}}
                    ],
                    "transitions": [],
                    "keyframes": []
                }}
            }}"#
        );
        let project = Project::parse(&json).expect("parse");
        Session::new(project, 0)
    }

    #[test]
    fn light_extrusion_gltf_commands_roundtrip_undo_and_keep_engine_owned() {
        for name in [
            "addLight3d",
            "updateLight3d",
            "removeLight3d",
            "setExtrusion",
            "addGltfModel",
        ] {
            assert!(
                COMMAND_CATALOG.iter().any(|c| c.name == name),
                "missing `{name}` from COMMAND_CATALOG"
            );
        }

        let mut s = base_session();

        // Test camelCase JSON normalization on addLight3d.
        let add_light_val = normalize_command_json(serde_json::json!({
            "op": "addLight3d",
            "id": "spot-key",
            "name": "Key Spot",
            "trackId": "t0",
            "from": 0,
            "durationInFrames": 90,
            "kind": "spot",
            "patch": {
                "intensity": 2.0,
                "coneAngleDeg": 45.0,
                "coneFeather": 0.3,
                "castsShadows": true,
                "shadowDarkness": 0.9,
                "shadowDiffusion": 2.0,
                "position": [0.0, -400.0, -300.0],
                "target": [0.0, 0.0, 0.0]
            }
        }));
        let add_cmd: Command = serde_json::from_value(add_light_val).expect("parse addLight3d");
        s.apply(add_cmd, None).expect("apply addLight3d");
        assert_eq!(s.project().timeline.lights().len(), 1);
        assert_eq!(s.project().timeline.lights()[0].intensity, 2.0);

        // Update light via camelCase JSON.
        let upd_val = normalize_command_json(serde_json::json!({
            "op": "updateLight3d",
            "lightId": "spot-key",
            "patch": { "intensity": 3.5, "shadowDiffusion": 3.0 }
        }));
        let upd_cmd: Command = serde_json::from_value(upd_val).expect("parse updateLight3d");
        s.apply(upd_cmd, None).expect("apply updateLight3d");
        assert_eq!(s.project().timeline.lights()[0].intensity, 3.5);

        // Set extrusion on shape layer.
        let ext_val = normalize_command_json(serde_json::json!({
            "op": "setExtrusion",
            "itemId": "title",
            "extrusion": {
                "depth": 64.0,
                "bevelStyle": "convex",
                "bevelDepth": 6.0,
                "bevelSegments": 6,
                "frontMaterial": { "metallic": 0.2, "roughness": 0.3 }
            }
        }));
        let ext_cmd: Command = serde_json::from_value(ext_val).expect("parse setExtrusion");
        s.apply(ext_cmd, None).expect("apply setExtrusion");
        let ext = s
            .project()
            .timeline
            .extrusion("title")
            .copied()
            .expect("extrusion set");
        assert_eq!(ext.depth, 64.0);
        assert_eq!(ext.bevel_style, ExtrusionBevelStyle::Convex);
        assert_eq!(ext.bevel_segments, 6);

        // Add glTF model layer.
        let gltf_val = normalize_command_json(serde_json::json!({
            "op": "addGltfModel",
            "id": "hero-glb",
            "trackId": "t0",
            "from": 0,
            "durationInFrames": 90,
            "mediaId": "m-cube",
            "scale": 120.0,
            "iblIntensity": 1.25,
            "castsShadows": true,
            "receivesShadows": true,
            "position": [80.0, -40.0, 0.0]
        }));
        let gltf_cmd: Command = serde_json::from_value(gltf_val).expect("parse addGltfModel");
        s.apply(gltf_cmd, None).expect("apply addGltfModel");
        let gltf_layer = s.project().timeline.layer("hero-glb").unwrap();
        assert!(gltf_layer.transform_3d.is_3d);
        assert!(matches!(gltf_layer.content, Content::GltfModel(_)));

        // JSON 2.1 round-trip.
        let serialized = s.project().to_json().expect("serialize");
        let reparsed = Project::parse(&serialized).expect("reparse");
        assert_eq!(reparsed.timeline.lights(), s.project().timeline.lights());
        assert_eq!(
            reparsed.timeline.extrusion("title"),
            s.project().timeline.extrusion("title")
        );
        assert_eq!(
            reparsed.timeline.layer("hero-glb").unwrap().content,
            s.project().timeline.layer("hero-glb").unwrap().content
        );

        // Verify keep_engine_owned preserves lights and extrusion across a compat JSON patch.
        let patch_json = serde_json::json!({
            "ops": [{
                "op": "upsert",
                "in": "items",
                "value": {
                    "id": "title",
                    "type": "shape",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 90,
                    "shapeType": "rectangle"
                }
            }]
        })
        .to_string();
        let (patched, _) =
            crate::project::io::apply_compat_json_patch(s.project(), None, &patch_json)
                .expect("compat patch");
        assert_eq!(
            patched.timeline.lights().len(),
            1,
            "keep_engine_owned must preserve timeline lights across compat patches"
        );
        assert!(
            patched.timeline.extrusion("title").is_some(),
            "keep_engine_owned must preserve layer extrusion across compat patches"
        );

        // Remove light and undo all 5 commands back to clean state.
        s.apply(
            Command::RemoveLight3d {
                composition_id: None,
                light_id: "spot-key".into(),
            },
            None,
        )
        .expect("removeLight3d");
        assert!(s.project().timeline.lights().is_empty());

        s.undo(None).expect("undo removeLight3d");
        assert_eq!(s.project().timeline.lights().len(), 1);
        s.undo(None).expect("undo addGltfModel");
        assert!(s.project().timeline.layer("hero-glb").is_none());
        s.undo(None).expect("undo setExtrusion");
        assert!(s.project().timeline.extrusion("title").is_none());
        s.undo(None).expect("undo updateLight3d");
        assert_eq!(s.project().timeline.lights()[0].intensity, 2.0);
        s.undo(None).expect("undo addLight3d");
        assert!(s.project().timeline.lights().is_empty());
    }
}
