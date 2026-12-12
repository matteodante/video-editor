//! Expression Controls and Motion Graphics Templates: a layer's controls, a composition's
//! promoted controls, an instance's values and template packages.

use serde::{Deserialize, Serialize};

use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError, timeline_mut};
use crate::graph::Control;
use crate::project::{Content, Project};
use crate::template::{self, ControlValue, PromotedControl};
use editor_types::property::ExpressionControlKind;

/// A promoted control as `setCompositionControls` takes it: `property` is a promotable key
/// (`text.text`, `text.color`, `shape.fillColor`, `shape.strokeColor`,
/// `control:<kind>:<control id>`); a missing `defaultValue` takes the property's current value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromotedControlSpec {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub target_item_id: String,
    pub property: String,
    #[serde(default)]
    pub default_value: Option<ControlValue>,
}

fn invalid(reason: impl Into<String>) -> SessionError {
    SessionError::Invalid {
        reason: reason.into(),
    }
}

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    match cmd {
        Command::SetExpressionControl {
            composition_id,
            item_id,
            control_id,
            name,
            kind,
            value,
        } => {
            if control_id.is_empty() || control_id.contains(':') {
                return Err(invalid(format!(
                    "`{control_id}` is not a usable Expression Control id (empty or with `:`)"
                )));
            }
            let kind = ExpressionControlKind::from_key(kind).ok_or_else(|| {
                invalid(format!(
                    "`{kind}` is not an Expression Control kind (slider, point, point3d, angle, \
                     checkbox, color, layer)"
                ))
            })?;
            let value = value.to_property(kind.value_kind()).ok_or_else(|| {
                invalid(format!(
                    "the value does not fit a {} control (a number, a point, a `#rrggbb` colour, \
                     a boolean or a layer id)",
                    kind.key()
                ))
            })?;
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if !super::timeline::has_item_id(tl, item_id) {
                return Err(SessionError::NotFound {
                    what: format!("item `{item_id}`"),
                });
            }
            let old = tl.keyframes.get(item_id).cloned();
            let entry = tl.keyframes.entry(item_id.clone()).or_default();
            let control = Control {
                id: control_id.clone(),
                name: name.clone().unwrap_or_else(|| control_id.clone()),
                kind,
                value,
            };
            match entry.controls.iter_mut().find(|c| c.id == *control_id) {
                Some(existing) => {
                    if existing.kind != kind {
                        let property = existing.property();
                        entry.lanes.retain(|lane| lane.property != property);
                    }
                    *existing = control;
                }
                None => entry.controls.push(control),
            }
            delta.changes.push(ChangeKind::Keyframes);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreKeyframes {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old,
            })
        }
        Command::RemoveExpressionControl {
            composition_id,
            item_id,
            control_id,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old = tl.keyframes.get(item_id).cloned();
            let entry = tl
                .keyframes
                .get_mut(item_id)
                .filter(|k| k.controls.iter().any(|c| c.id == *control_id))
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("Expression Control `{control_id}` on `{item_id}`"),
                })?;
            if let Some(control) = entry.controls.iter().find(|c| c.id == *control_id) {
                let property = control.property();
                entry.lanes.retain(|lane| lane.property != property);
            }
            entry.controls.retain(|c| c.id != *control_id);
            delta.changes.push(ChangeKind::Keyframes);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreKeyframes {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old,
            })
        }
        Command::SetCompositionControls {
            composition_id,
            controls,
        } => {
            let comp =
                project
                    .compositions
                    .get(composition_id)
                    .ok_or_else(|| SessionError::NotFound {
                        what: format!("composition `{composition_id}`"),
                    })?;
            let mut promoted = Vec::with_capacity(controls.len());
            for spec in controls {
                if promoted.iter().any(|c: &PromotedControl| c.id == spec.id) {
                    return Err(invalid(format!(
                        "two template controls have the id `{}`",
                        spec.id
                    )));
                }
                let property = template::parse_property(&spec.property).ok_or_else(|| {
                    invalid(format!(
                        "`{}` is not a property a template promotes (text.text, text.color, \
                         shape.fillColor, shape.strokeColor, control:<kind>:<id>)",
                        spec.property
                    ))
                })?;
                let mut control = PromotedControl {
                    id: spec.id.clone(),
                    name: spec.name.clone().unwrap_or_else(|| spec.id.clone()),
                    target_item_id: spec.target_item_id.clone(),
                    default_value: editor_types::property::PropertyValue::Scalar(0.0),
                    property,
                };
                control.default_value = match &spec.default_value {
                    Some(value) => value.to_property(control.property.kind()).ok_or_else(|| {
                        invalid(format!(
                            "the default of the template control `{}` does not fit its property",
                            spec.id
                        ))
                    })?,
                    None => template::read(comp, &control).ok_or_else(|| {
                        invalid(format!(
                            "the template control `{}` promotes {} of `{}`, which the \
                             composition does not have",
                            spec.id, spec.property, spec.target_item_id
                        ))
                    })?,
                };
                template::validate(comp, &control).map_err(invalid)?;
                promoted.push(control);
            }
            let old = comp.clone();
            if let Some(comp) = project.compositions.get_mut(composition_id) {
                comp.controls = promoted;
            }
            delta.changes.push(ChangeKind::Composition);
            Ok(InverseOp::RestoreComposition {
                id: composition_id.clone(),
                scope_composition_id: Some(composition_id.clone()),
                comp: old,
            })
        }
        Command::SetCompositionControlOverride {
            composition_id,
            item_id,
            control_id,
            value,
        } => {
            let template_id = {
                let tl = timeline_mut(project, composition_id.as_deref())?;
                let layer = tl.layer(item_id).ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
                match &layer.content {
                    Content::Composition { id, .. } => id.clone(),
                    _ => {
                        return Err(invalid(format!(
                            "`{item_id}` is not a composition layer, so it has no template \
                             controls"
                        )));
                    }
                }
            };
            if let Some(value) = value {
                let control = project
                    .compositions
                    .get(&template_id)
                    .and_then(|c| c.controls.iter().find(|c| c.id == *control_id))
                    .ok_or_else(|| SessionError::NotFound {
                        what: format!(
                            "template control `{control_id}` of the composition `{template_id}`"
                        ),
                    })?;
                if value.to_property(control.property.kind()).is_none() {
                    return Err(invalid(format!(
                        "the value does not fit the template control `{control_id}`"
                    )));
                }
            }
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            let old = match value {
                Some(value) => layer
                    .control_overrides
                    .insert(control_id.clone(), value.clone()),
                None => layer.control_overrides.remove(control_id),
            };
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreControlOverride {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                control_id: control_id.clone(),
                old,
            })
        }
        Command::ImportTemplatePackage { package_json } => {
            let package = crate::project::io::parse_template_package(package_json)
                .map_err(|e| SessionError::Parse { reason: e.0 })?;
            let imported = template::import(project, &package).map_err(invalid)?;
            delta.changes.push(ChangeKind::Composition);
            if !imported.media.is_empty() {
                delta.changes.push(ChangeKind::Media);
            }
            delta.affected_item_ids.push(imported.root.clone());
            delta.affected_item_ids.extend(
                imported
                    .compositions
                    .iter()
                    .filter(|id| **id != imported.root)
                    .cloned(),
            );
            Ok(InverseOp::RemoveImportedTemplate {
                compositions: imported.compositions,
                media: imported.media,
            })
        }
        _ => Err(invalid("not a template command")),
    }
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    match inv {
        InverseOp::RestoreControlOverride {
            composition_id,
            item_id,
            control_id,
            old,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if let Some(layer) = tl.layers.iter_mut().find(|l| l.id == *item_id) {
                match old {
                    Some(value) => {
                        layer
                            .control_overrides
                            .insert(control_id.clone(), value.clone());
                    }
                    None => {
                        layer.control_overrides.remove(control_id);
                    }
                }
            }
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
        InverseOp::RemoveImportedTemplate {
            compositions,
            media,
        } => {
            for id in compositions {
                project.compositions.remove(id);
            }
            for id in media {
                project.media.remove(id);
            }
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: None,
                changes: vec![ChangeKind::Composition, ChangeKind::Media],
                affected_item_ids: compositions.clone(),
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
        _ => Err(invalid("not a template inverse")),
    }
}
