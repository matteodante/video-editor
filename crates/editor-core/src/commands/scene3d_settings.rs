//! Undoable composition-wide 3D scene settings (`setScene3dSettings`), per-layer 3D surface
//! material (`setMaterial3d`), and shared 3D material/extrusion patch specs.

use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError, timeline_mut};
use crate::project::{
    ExtrusionBevelStyle, ExtrusionDirection, ExtrusionMaterial, ExtrusionSettings, Fog3dMode,
    LayerMaterial3D, Project, Scene3dSettings, Sky3dKind,
};
use serde::{Deserialize, Serialize};

/// Typed partial patch for [`Sky3dSettings`] (`setScene3dSettings.patch.sky`).
/// Set `enabled: false` to disable the 3D sky background.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sky3dPatch {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub color: Option<[f64; 3]>,
    #[serde(default)]
    pub top_color: Option<[f64; 3]>,
    #[serde(default)]
    pub bottom_color: Option<[f64; 3]>,
    #[serde(default)]
    pub media_id: Option<String>,
    #[serde(default)]
    pub intensity: Option<f64>,
    #[serde(default)]
    pub rotation_deg: Option<f64>,
}

/// Typed partial patch for [`Fog3dSettings`] (`setScene3dSettings.patch.fog`).
/// Set `enabled: false` to disable 3D distance fog.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fog3dPatch {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub color: Option<[f64; 3]>,
    #[serde(default)]
    pub start: Option<f64>,
    #[serde(default)]
    pub end: Option<f64>,
    #[serde(default)]
    pub density: Option<f64>,
}

/// Typed partial patch for [`crate::project::Scene3dMotionBlurSettings`] (`setScene3dSettings.patch.motionBlur`).
/// Set `enabled: false` to disable 3D sub-frame motion blur.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MotionBlur3dPatch {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub shutter_degrees: Option<f64>,
    #[serde(default)]
    pub shutter_phase: Option<f64>,
    #[serde(default)]
    pub samples: Option<u32>,
    #[serde(default)]
    pub preview_samples: Option<u32>,
    #[serde(default)]
    pub accumulate_dof: Option<bool>,
}

/// Typed partial patch for [`Scene3dSettings`] (`setScene3dSettings`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scene3dSettingsPatch {
    #[serde(default)]
    pub linear_shading: Option<bool>,
    #[serde(default)]
    pub sky: Option<Sky3dPatch>,
    #[serde(default)]
    pub fog: Option<Fog3dPatch>,
    #[serde(default)]
    pub motion_blur: Option<MotionBlur3dPatch>,
}

/// Typed partial patch for [`LayerMaterial3D`] (`setMaterial3d`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Material3dPatch {
    #[serde(default)]
    pub accepts_lights: Option<bool>,
    #[serde(default)]
    pub receives_shadows: Option<bool>,
    #[serde(default)]
    pub shadow_strength: Option<f64>,
    #[serde(default)]
    pub casts_shadows: Option<bool>,
    #[serde(default)]
    pub metallic: Option<f64>,
    #[serde(default)]
    pub roughness: Option<f64>,
    #[serde(default)]
    pub reflection: Option<f64>,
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
    pub accepts_lights: Option<bool>,
    #[serde(default)]
    pub casts_shadows: Option<bool>,
    #[serde(default)]
    pub receives_shadows: Option<bool>,
    #[serde(default)]
    pub shadow_strength: Option<f64>,
    #[serde(default)]
    pub reflection: Option<f64>,
}

/// Typed specification for [`crate::project::ExtrusionSettings`] (`setExtrusion`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtrusionSettingsSpec {
    #[serde(default)]
    pub depth: Option<f64>,
    #[serde(default)]
    pub direction: Option<String>,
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

/// Snapshot used to undo `setScene3dSettings` and `setMaterial3d`.
#[derive(Clone, Debug)]
pub(crate) enum Scene3dSettingsUndo {
    RestoreScene3dSettings {
        composition_id: Option<String>,
        old_settings: Scene3dSettings,
    },
    RestoreMaterial3d {
        composition_id: Option<String>,
        item_id: String,
        old_material: Option<LayerMaterial3D>,
    },
}

pub(super) fn apply_material_spec(
    base: ExtrusionMaterial,
    spec: &ExtrusionMaterialSpec,
    field: &str,
) -> Result<ExtrusionMaterial, SessionError> {
    let mut out = base;
    if let Some(c) = spec.base_color {
        out.base_color = crate::scene3d_bounds::check_rgba(c, &format!("{field}.baseColor"))?;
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
        out.emissive = crate::scene3d_bounds::check_rgb(e, &format!("{field}.emissive"))?;
    }
    if let Some(a) = spec.accepts_lights {
        out.accepts_lights = a;
    }
    if let Some(c) = spec.casts_shadows {
        out.casts_shadows = c;
    }
    if let Some(r) = spec.receives_shadows {
        out.receives_shadows = r;
    }
    if let Some(s) = spec.shadow_strength {
        if !s.is_finite() || !(0.0..=1.0).contains(&s) {
            return Err(SessionError::Invalid {
                reason: format!("`{field}.shadowStrength` must be finite in [0, 1]"),
            });
        }
        out.shadow_strength = s;
    }
    if let Some(refl) = spec.reflection {
        if !refl.is_finite() || !(0.0..=4.0).contains(&refl) {
            return Err(SessionError::Invalid {
                reason: format!("`{field}.reflection` must be finite in [0, 4]"),
            });
        }
        out.reflection = refl;
    }
    Ok(out)
}

pub(super) fn apply_extrusion_spec(
    base: ExtrusionSettings,
    spec: &ExtrusionSettingsSpec,
) -> Result<ExtrusionSettings, SessionError> {
    let mut next = base;
    if let Some(depth) = spec.depth {
        next.depth = crate::scene3d_bounds::check_range(
            depth,
            crate::scene3d_bounds::EXTRUSION_DEPTH_MIN,
            crate::scene3d_bounds::EXTRUSION_DEPTH_MAX,
            "extrusion.depth",
        )?;
    }
    if let Some(dir_str) = &spec.direction {
        next.direction =
            ExtrusionDirection::from_str_id(dir_str).ok_or_else(|| SessionError::Invalid {
                reason: format!("unknown extrusion direction `{dir_str}`"),
            })?;
    }
    if let Some(style_str) = &spec.bevel_style {
        next.bevel_style =
            ExtrusionBevelStyle::from_str_id(style_str).ok_or_else(|| SessionError::Invalid {
                reason: format!("unknown bevel style `{style_str}`"),
            })?;
    }
    if let Some(bevel_depth) = spec.bevel_depth {
        next.bevel_depth = crate::scene3d_bounds::check_range(
            bevel_depth,
            crate::scene3d_bounds::EXTRUSION_BEVEL_DEPTH_MIN,
            crate::scene3d_bounds::EXTRUSION_BEVEL_DEPTH_MAX,
            "extrusion.bevelDepth",
        )?;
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
        next.front_material = apply_material_spec(next.front_material, mat, "frontMaterial")?;
    }
    if let Some(mat) = &spec.bevel_material {
        next.bevel_material = apply_material_spec(next.bevel_material, mat, "bevelMaterial")?;
    }
    if let Some(mat) = &spec.side_material {
        next.side_material = apply_material_spec(next.side_material, mat, "sideMaterial")?;
    }
    Ok(next)
}

fn apply_layer_material_patch(
    base: LayerMaterial3D,
    patch: &Material3dPatch,
) -> Result<LayerMaterial3D, SessionError> {
    let mut out = base;
    if let Some(a) = patch.accepts_lights {
        out.accepts_lights = a;
    }
    if let Some(r) = patch.receives_shadows {
        out.receives_shadows = r;
    }
    if let Some(s) = patch.shadow_strength {
        if !s.is_finite() || !(0.0..=1.0).contains(&s) {
            return Err(SessionError::Invalid {
                reason: "`material.shadowStrength` must be finite in [0, 1]".into(),
            });
        }
        out.shadow_strength = s;
    }
    if let Some(c) = patch.casts_shadows {
        out.casts_shadows = c;
    }
    if let Some(m) = patch.metallic {
        if !m.is_finite() || !(0.0..=1.0).contains(&m) {
            return Err(SessionError::Invalid {
                reason: "`material.metallic` must be finite in [0, 1]".into(),
            });
        }
        out.metallic = m;
    }
    if let Some(r) = patch.roughness {
        if !r.is_finite() || !(0.0..=1.0).contains(&r) {
            return Err(SessionError::Invalid {
                reason: "`material.roughness` must be finite in [0, 1]".into(),
            });
        }
        out.roughness = r.clamp(0.04, 1.0);
    }
    if let Some(refl) = patch.reflection {
        if !refl.is_finite() || !(0.0..=4.0).contains(&refl) {
            return Err(SessionError::Invalid {
                reason: "`material.reflection` must be finite in [0, 4]".into(),
            });
        }
        out.reflection = refl;
    }
    Ok(out)
}

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    match cmd {
        Command::SetScene3dSettings {
            composition_id,
            patch,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old_settings = tl.scene_3d.clone();
            let mut next = old_settings.clone();
            if let Some(linear) = patch.linear_shading {
                next.linear_shading = linear;
            }
            if let Some(sp) = &patch.sky {
                if sp.enabled == Some(false) {
                    next.sky = None;
                } else {
                    let mut sky = next.sky.unwrap_or_default();
                    if let Some(k) = &sp.kind {
                        sky.kind =
                            Sky3dKind::from_str_id(k).ok_or_else(|| SessionError::Invalid {
                                reason: format!("unknown sky kind `{k}`"),
                            })?;
                    }
                    if let Some(c) = sp.color {
                        sky.color = crate::scene3d_bounds::check_rgb(c, "sky.color")?;
                    }
                    if let Some(c) = sp.top_color {
                        sky.top_color = crate::scene3d_bounds::check_rgb(c, "sky.topColor")?;
                    }
                    if let Some(c) = sp.bottom_color {
                        sky.bottom_color = crate::scene3d_bounds::check_rgb(c, "sky.bottomColor")?;
                    }
                    if let Some(mid) = &sp.media_id {
                        sky.media_id = (!mid.is_empty()).then(|| mid.clone());
                    }
                    if let Some(i) = sp.intensity {
                        sky.intensity = crate::scene3d_bounds::check_range(
                            i,
                            crate::scene3d_bounds::SKY_INTENSITY_MIN,
                            crate::scene3d_bounds::SKY_INTENSITY_MAX,
                            "sky.intensity",
                        )?;
                    }
                    if let Some(r) = sp.rotation_deg {
                        sky.rotation_deg = crate::scene3d_bounds::check_range(
                            r,
                            crate::scene3d_bounds::ROTATION_DEG_MIN,
                            crate::scene3d_bounds::ROTATION_DEG_MAX,
                            "sky.rotationDeg",
                        )?;
                    }
                    if sky.kind == Sky3dKind::Image && sky.media_id.is_none() {
                        return Err(SessionError::Invalid {
                            reason: "sky kind `image` requires a non-empty `mediaId`".into(),
                        });
                    }
                    next.sky = Some(sky);
                }
            }
            if let Some(fp) = &patch.fog {
                if fp.enabled == Some(false) {
                    next.fog = None;
                } else {
                    let mut fog = next.fog.unwrap_or_default();
                    if let Some(m) = &fp.mode {
                        fog.mode =
                            Fog3dMode::from_str_id(m).ok_or_else(|| SessionError::Invalid {
                                reason: format!("unknown fog mode `{m}`"),
                            })?;
                    }
                    if let Some(c) = fp.color {
                        fog.color = crate::scene3d_bounds::check_rgb(c, "fog.color")?;
                    }
                    if let Some(s) = fp.start {
                        fog.start = crate::scene3d_bounds::check_range(
                            s,
                            crate::scene3d_bounds::FOG_DISTANCE_MIN,
                            crate::scene3d_bounds::FOG_DISTANCE_MAX,
                            "fog.start",
                        )?;
                    }
                    if let Some(e) = fp.end {
                        fog.end = crate::scene3d_bounds::check_gt_up_to(
                            e,
                            0.0,
                            crate::scene3d_bounds::FOG_DISTANCE_MAX,
                            "fog.end",
                        )?;
                    }
                    fog.end = fog.end.max(fog.start + 1.0);
                    if let Some(d) = fp.density {
                        fog.density = Some(crate::scene3d_bounds::check_gt_up_to(
                            d,
                            0.0,
                            crate::scene3d_bounds::FOG_DENSITY_MAX,
                            "fog.density",
                        )?);
                    } else if fp.end.is_some() {
                        // A stored density hides the end distance: the one set last wins.
                        fog.density = None;
                    }
                    next.fog = Some(fog);
                }
            }
            if let Some(mbp) = &patch.motion_blur {
                if mbp.enabled == Some(false) {
                    next.motion_blur = None;
                } else {
                    let was_enabled = next.motion_blur.is_some();
                    let mut mb = next.motion_blur.unwrap_or_default();
                    let was_centered =
                        !was_enabled || (mb.shutter_phase + mb.shutter_degrees * 0.5).abs() < 1e-6;
                    if let Some(deg) = mbp.shutter_degrees {
                        if !deg.is_finite() || !(0.0..=360.0).contains(&deg) {
                            return Err(SessionError::Invalid {
                                reason: "`motionBlur.shutterDegrees` must be finite in [0, 360]"
                                    .into(),
                            });
                        }
                        mb.shutter_degrees = deg;
                        if mbp.shutter_phase.is_none() && was_centered {
                            mb.shutter_phase = -deg * 0.5;
                        }
                    }
                    if let Some(phase) = mbp.shutter_phase {
                        if !phase.is_finite() || !(-360.0..=360.0).contains(&phase) {
                            return Err(SessionError::Invalid {
                                reason: "`motionBlur.shutterPhase` must be finite in [-360, 360]"
                                    .into(),
                            });
                        }
                        mb.shutter_phase = phase;
                    }
                    if let Some(samples) = mbp.samples {
                        if !(2..=64).contains(&samples) {
                            return Err(SessionError::Invalid {
                                reason: "`motionBlur.samples` must be in 2..=64".into(),
                            });
                        }
                        mb.samples = samples;
                    }
                    if let Some(prev) = mbp.preview_samples {
                        if !(1..=64).contains(&prev) {
                            return Err(SessionError::Invalid {
                                reason: "`motionBlur.previewSamples` must be in 1..=64".into(),
                            });
                        }
                        mb.preview_samples = prev;
                    }
                    if let Some(acc) = mbp.accumulate_dof {
                        mb.accumulate_dof = acc;
                    }
                    next.motion_blur = Some(mb);
                }
            }
            tl.scene_3d = next;
            delta.changes.push(ChangeKind::Metadata);
            Ok(InverseOp::RestoreScene3dSettings(Box::new(
                Scene3dSettingsUndo::RestoreScene3dSettings {
                    composition_id: composition_id.clone(),
                    old_settings,
                },
            )))
        }
        Command::SetMaterial3d {
            composition_id,
            item_id,
            material,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let idx = tl
                .layers
                .iter()
                .position(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            if material.is_some()
                && let Some(reason) = tl.layer_material_3d_ineligible(&tl.layers[idx])
            {
                let msg = match reason {
                    crate::project::Material3dIneligible::GltfModel => format!(
                        "layer `{item_id}` is a glTF model; use glTF material overrides instead of `material3d`"
                    ),
                    crate::project::Material3dIneligible::Null => {
                        format!("null layer `{item_id}` cannot use `material3d`")
                    }
                    crate::project::Material3dIneligible::Extruded => format!(
                        "extruded layer `{item_id}` uses extrusion materials; use `setExtrusion` instead of `material3d`"
                    ),
                    crate::project::Material3dIneligible::Not3d => format!(
                        "layer `{item_id}` is 2D; enable 3D with `setTransform3d` before setting `material3d`"
                    ),
                };
                return Err(SessionError::Invalid { reason: msg });
            }
            let layer = &mut tl.layers[idx];
            let old_material = layer.material_3d;
            let (from, dur) = (layer.from, layer.duration_in_frames);
            layer.material_3d = match material {
                None => None,
                Some(patch) => Some(apply_layer_material_patch(
                    old_material.unwrap_or_default(),
                    patch,
                )?),
            };
            delta.changes.push(ChangeKind::Effects);
            delta.affected_item_ids.push(item_id.clone());
            delta.affected_frame_ranges.push((from, from + dur));
            Ok(InverseOp::RestoreScene3dSettings(Box::new(
                Scene3dSettingsUndo::RestoreMaterial3d {
                    composition_id: composition_id.clone(),
                    item_id: item_id.clone(),
                    old_material,
                },
            )))
        }
        _ => Err(SessionError::Invalid {
            reason: "unexpected command routed to scene3d_settings executor".into(),
        }),
    }
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    let InverseOp::RestoreScene3dSettings(undo) = inv else {
        return Err(SessionError::Invalid {
            reason: "unexpected inverse routed to scene3d_settings".into(),
        });
    };
    match undo.as_ref() {
        Scene3dSettingsUndo::RestoreScene3dSettings {
            composition_id,
            old_settings,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            tl.scene_3d = old_settings.clone();
            Ok(SessionDelta::with_changes(
                delta_command,
                composition_id.clone(),
                vec![ChangeKind::Metadata],
                Vec::new(),
            ))
        }
        Scene3dSettingsUndo::RestoreMaterial3d {
            composition_id,
            item_id,
            old_material,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if let Some(layer) = tl.layers.iter_mut().find(|l| l.id == *item_id) {
                layer.material_3d = *old_material;
            }
            Ok(SessionDelta::with_changes(
                delta_command,
                composition_id.clone(),
                vec![ChangeKind::Effects],
                vec![item_id.clone()],
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::COMMAND_CATALOG;
    use crate::project::{Project, SCHEMA_VERSION};
    use crate::session::Session;

    fn base_session() -> Session {
        let json = format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1280, "height": 720, "fps": 30}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [{{
                        "id": "panel",
                        "type": "shape",
                        "shapeType": "rectangle",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 60,
                        "transform3d": {{"is3d": true}}
                    }}],
                    "transitions": [],
                    "keyframes": []
                }}
            }}"#
        );
        Session::new(Project::parse(&json).expect("parse"), 0)
    }

    #[test]
    fn set_scene3d_settings_round_trips_save_reload_and_undo() {
        assert!(
            COMMAND_CATALOG
                .iter()
                .any(|c| c.name == "setScene3dSettings"),
            "missing setScene3dSettings from COMMAND_CATALOG"
        );
        let mut s = base_session();
        assert!(!s.project().timeline.scene_3d().linear_shading);
        let before_json = s.to_json().expect("json");
        assert!(
            !before_json.contains("scene3d"),
            "default scene3d settings must be omitted from JSON"
        );

        s.apply(
            Command::SetScene3dSettings {
                composition_id: None,
                patch: Box::new(Scene3dSettingsPatch {
                    linear_shading: Some(true),
                    sky: Some(Sky3dPatch {
                        enabled: Some(true),
                        kind: Some("gradient".into()),
                        color: Some([0.5, 0.6, 0.7]),
                        top_color: Some([0.1, 0.2, 0.6]),
                        bottom_color: Some([0.2, 0.15, 0.1]),
                        ..Default::default()
                    }),
                    fog: Some(Fog3dPatch {
                        enabled: Some(true),
                        mode: Some("exponential".into()),
                        color: Some([0.5, 0.6, 0.7]),
                        start: Some(250.0),
                        end: Some(2500.0),
                        density: None,
                    }),
                    motion_blur: Some(MotionBlur3dPatch {
                        enabled: Some(true),
                        shutter_degrees: Some(180.0),
                        shutter_phase: Some(-90.0),
                        samples: Some(16),
                        preview_samples: Some(4),
                        accumulate_dof: Some(true),
                    }),
                }),
            },
            None,
        )
        .expect("apply");
        assert!(s.project().timeline.scene_3d().linear_shading);
        assert!(s.project().timeline.scene_3d().sky.is_some());
        assert!(s.project().timeline.scene_3d().fog.is_some());
        assert!(s.project().timeline.scene_3d().motion_blur.is_some());

        let saved = s.to_json().expect("save");
        let reloaded = Project::parse(&saved).expect("reload");
        assert!(reloaded.warnings.is_empty(), "{:?}", reloaded.warnings);
        assert_eq!(
            reloaded.timeline.scene_3d(),
            s.project().timeline.scene_3d()
        );

        s.undo(None).expect("undo");
        assert!(!s.project().timeline.scene_3d().linear_shading);
        s.redo(None).expect("redo");
        assert!(s.project().timeline.scene_3d().linear_shading);
    }

    #[test]
    fn a_new_fog_end_replaces_the_stored_density() {
        let mut s = base_session();
        let mut patch = |fog: Fog3dPatch| {
            s.apply(
                Command::SetScene3dSettings {
                    composition_id: None,
                    patch: Box::new(Scene3dSettingsPatch {
                        fog: Some(fog),
                        ..Default::default()
                    }),
                },
                None,
            )
            .expect("apply");
            s.project().timeline.scene_3d().fog.expect("fog")
        };
        let set = |end: Option<f64>, density: Option<f64>| Fog3dPatch {
            end,
            density,
            ..Default::default()
        };

        assert_eq!(patch(set(Some(900.0), Some(0.01))).density, Some(0.01));
        assert_eq!(patch(set(Some(900.0), None)).density, None);
        assert_eq!(patch(set(Some(900.0), Some(0.01))).density, Some(0.01));
        // Moving the start past the end pushes the end, which nobody set.
        let pushed = patch(Fog3dPatch {
            start: Some(950.0),
            ..Default::default()
        });
        assert_eq!((pushed.end, pushed.density), (951.0, Some(0.01)));
        assert_eq!(patch(set(Some(500.0), Some(0.02))).density, Some(0.02));
    }

    #[test]
    fn set_material3d_round_trips_save_reload_and_undo() {
        assert!(
            COMMAND_CATALOG.iter().any(|c| c.name == "setMaterial3d"),
            "missing setMaterial3d from COMMAND_CATALOG"
        );
        let mut s = base_session();
        assert!(
            s.project()
                .timeline
                .layer("panel")
                .unwrap()
                .material_3d
                .is_none()
        );

        s.apply(
            Command::SetMaterial3d {
                composition_id: None,
                item_id: "panel".into(),
                material: Some(Box::new(Material3dPatch {
                    accepts_lights: Some(false),
                    receives_shadows: Some(true),
                    shadow_strength: Some(0.5),
                    casts_shadows: Some(false),
                    metallic: Some(0.1),
                    roughness: Some(0.08),
                    reflection: Some(1.2),
                })),
            },
            None,
        )
        .expect("setMaterial3d");

        let mat = s
            .project()
            .timeline
            .layer("panel")
            .unwrap()
            .material_3d
            .expect("material set");
        assert!(!mat.accepts_lights);
        assert!(mat.receives_shadows);
        assert!((mat.shadow_strength - 0.5).abs() < 1e-6);
        assert!(!mat.casts_shadows);
        assert!((mat.roughness - 0.08).abs() < 1e-6);
        assert!((mat.reflection - 1.2).abs() < 1e-6);

        let saved = s.to_json().expect("save");
        let reloaded = Project::parse(&saved).expect("reload");
        assert!(reloaded.warnings.is_empty(), "{:?}", reloaded.warnings);
        assert_eq!(
            reloaded.timeline.layer("panel").unwrap().material_3d,
            Some(mat)
        );

        s.apply(
            Command::SetMaterial3d {
                composition_id: None,
                item_id: "panel".into(),
                material: None,
            },
            None,
        )
        .expect("clear material3d");
        assert!(
            s.project()
                .timeline
                .layer("panel")
                .unwrap()
                .material_3d
                .is_none()
        );

        s.undo(None).expect("undo clear");
        assert_eq!(
            s.project().timeline.layer("panel").unwrap().material_3d,
            Some(mat)
        );
        s.undo(None).expect("undo set");
        assert!(
            s.project()
                .timeline
                .layer("panel")
                .unwrap()
                .material_3d
                .is_none()
        );
    }
}
