//! Undoable composition-wide 3D scene settings (`setScene3dSettings`), per-layer 3D surface
//! material (`setMaterial3d`), and shared 3D material/extrusion patch specs.

use super::{
    ChangeKind, Command, InverseOp, SessionDelta, SessionError, check_floats_finite, timeline_mut,
};
use crate::project::{ExtrusionMaterial, LayerMaterial3D, Project, Scene3dSettings};
use serde::{Deserialize, Serialize};

/// Typed partial patch for [`Scene3dSettings`] (`setScene3dSettings`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scene3dSettingsPatch {
    #[serde(default)]
    pub linear_shading: Option<bool>,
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
        check_floats_finite(&c, &format!("{field}.baseColor"))?;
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
        check_floats_finite(&e, &format!("{field}.emissive"))?;
        out.emissive = e;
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
            if let Some(linear) = patch.linear_shading {
                tl.scene_3d.linear_shading = linear;
            }
            delta.changes.push(ChangeKind::Effects);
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
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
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
                vec![ChangeKind::Effects],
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
                }),
            },
            None,
        )
        .expect("apply");
        assert!(s.project().timeline.scene_3d().linear_shading);

        let saved = s.to_json().expect("save");
        let reloaded = Project::parse(&saved).expect("reload");
        assert!(reloaded.warnings.is_empty(), "{:?}", reloaded.warnings);
        assert!(reloaded.timeline.scene_3d().linear_shading);

        s.undo(None).expect("undo");
        assert!(!s.project().timeline.scene_3d().linear_shading);
        s.redo(None).expect("redo");
        assert!(s.project().timeline.scene_3d().linear_shading);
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
