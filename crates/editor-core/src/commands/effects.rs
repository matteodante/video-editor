use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError, timeline_mut};
use crate::effects::{Effect, Param};
use crate::project::{LayerStyle, MaskBooleanMode, Project};
use editor_types::layer::LayerStyleKind;
use std::collections::BTreeMap;

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    match cmd {
        Command::AddEffect {
            composition_id,
            item_id,
            effect_id,
            kind,
            params,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let list = find_effects_mut(tl, item_id)?;
            if list.iter().any(|e| e.id == *effect_id) {
                return Err(SessionError::Invalid {
                    reason: format!("effect `{effect_id}` already exists on `{item_id}`"),
                });
            }
            let old_effects = list.clone();
            let mut param_map = BTreeMap::new();
            for (k, v) in params {
                param_map.insert(k.clone(), Param::Number(*v));
            }
            list.push(Effect {
                id: effect_id.clone(),
                kind: kind.clone(),
                enabled: true,
                params: param_map,
            });
            delta.changes.push(ChangeKind::Effects);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreEffects {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_effects,
            })
        }
        Command::RemoveEffect {
            composition_id,
            item_id,
            effect_id,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let list = find_effects_mut(tl, item_id)?;
            let old_effects = list.clone();
            let pos = list
                .iter()
                .position(|e| e.id == *effect_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("effect `{effect_id}` on `{item_id}`"),
                })?;
            list.remove(pos);
            delta.changes.push(ChangeKind::Effects);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreEffects {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_effects,
            })
        }
        Command::UpdateEffectParam {
            composition_id,
            item_id,
            effect_id,
            param,
            value,
        } => {
            if !value.is_finite() {
                return Err(SessionError::Invalid {
                    reason: format!("non-finite effect parameter value for `{param}`"),
                });
            }
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let list = find_effects_mut(tl, item_id)?;
            let eff = list
                .iter_mut()
                .find(|e| e.id == *effect_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("effect `{effect_id}` on `{item_id}`"),
                })?;
            let old_value = eff.params.insert(param.clone(), Param::Number(*value));
            delta.changes.push(ChangeKind::Effects);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreEffectParam {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                effect_id: effect_id.clone(),
                param: param.clone(),
                old_value,
            })
        }
        Command::SetEffectEnabled {
            composition_id,
            item_id,
            effect_id,
            enabled,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let list = find_effects_mut(tl, item_id)?;
            let eff = list
                .iter_mut()
                .find(|e| e.id == *effect_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("effect `{effect_id}` on `{item_id}`"),
                })?;
            let old_enabled = eff.enabled;
            eff.enabled = *enabled;
            delta.changes.push(ChangeKind::Effects);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreEffectEnabled {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                effect_id: effect_id.clone(),
                old_enabled,
            })
        }
        Command::ReorderEffects {
            composition_id,
            item_id,
            order,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let list = find_effects_mut(tl, item_id)?;
            let old_effects = list.clone();
            let mut reordered = Vec::with_capacity(list.len());
            for id in order {
                let eff =
                    list.iter()
                        .find(|e| e.id == *id)
                        .ok_or_else(|| SessionError::NotFound {
                            what: format!("effect `{id}` on `{item_id}`"),
                        })?;
                reordered.push(eff.clone());
            }
            for eff in list.iter() {
                if !order.iter().any(|id| id == &eff.id) {
                    reordered.push(eff.clone());
                }
            }
            *list = reordered;
            delta.changes.push(ChangeKind::Effects);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreEffects {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_effects,
            })
        }
        Command::SetMaskExpansion {
            composition_id,
            item_id,
            expansion,
        } => {
            if !expansion.is_finite() {
                return Err(SessionError::Invalid {
                    reason: "mask expansion must be finite".into(),
                });
            }
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let mask = tl
                .masks
                .iter_mut()
                .find(|m| m.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("mask `{item_id}`"),
                })?;
            let old_expansion = mask.expansion;
            mask.expansion = *expansion;
            delta.changes.push(ChangeKind::Effects);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreMaskExpansion {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_expansion,
            })
        }
        Command::SetMaskBooleanMode {
            composition_id,
            item_id,
            mode,
        } => {
            let parsed = match mode.as_str() {
                "add" => MaskBooleanMode::Add,
                "subtract" => MaskBooleanMode::Subtract,
                "intersect" => MaskBooleanMode::Intersect,
                "difference" => MaskBooleanMode::Difference,
                other => {
                    return Err(SessionError::Invalid {
                        reason: format!("unknown mask boolean mode `{other}`"),
                    });
                }
            };
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let mask = tl
                .masks
                .iter_mut()
                .find(|m| m.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("mask `{item_id}`"),
                })?;
            let old_mode = mask.boolean_mode;
            mask.boolean_mode = parsed;
            delta.changes.push(ChangeKind::Effects);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreMaskBooleanMode {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_mode,
            })
        }
        Command::AddLayerStyle {
            composition_id,
            item_id,
            style_id,
            kind,
        } => {
            let parsed_kind =
                LayerStyleKind::from_str_id(kind).ok_or_else(|| SessionError::Invalid {
                    reason: format!("unknown layer style `{kind}`"),
                })?;
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            if layer.layer_styles.iter().any(|s| s.id == *style_id) {
                return Err(SessionError::Invalid {
                    reason: format!("layer style `{style_id}` already exists"),
                });
            }
            let old_styles = layer.layer_styles.clone();
            layer
                .layer_styles
                .push(LayerStyle::with_defaults(style_id.clone(), parsed_kind));
            delta.changes.push(ChangeKind::Effects);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreLayerStyles {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_styles,
            })
        }
        Command::RemoveLayerStyle {
            composition_id,
            item_id,
            style_id,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            let old_styles = layer.layer_styles.clone();
            let pos = layer
                .layer_styles
                .iter()
                .position(|s| s.id == *style_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer style `{style_id}`"),
                })?;
            layer.layer_styles.remove(pos);
            delta.changes.push(ChangeKind::Effects);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreLayerStyles {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_styles,
            })
        }
        _ => Err(SessionError::Invalid {
            reason: "unsupported effects command".into(),
        }),
    }
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    match inv {
        InverseOp::RestoreEffects {
            composition_id,
            item_id,
            old_effects,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let list = find_effects_mut(tl, item_id)?;
            *list = old_effects.clone();
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Effects],
                affected_item_ids: vec![item_id.clone()],
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
            })
        }
        InverseOp::RestoreEffectParam {
            composition_id,
            item_id,
            effect_id,
            param,
            old_value,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let list = find_effects_mut(tl, item_id)?;
            let eff = list
                .iter_mut()
                .find(|e| e.id == *effect_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("effect `{effect_id}`"),
                })?;
            match old_value {
                Some(v) => {
                    eff.params.insert(param.clone(), v.clone());
                }
                None => {
                    eff.params.remove(param);
                }
            }
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Effects],
                affected_item_ids: vec![item_id.clone()],
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
            })
        }
        InverseOp::RestoreEffectEnabled {
            composition_id,
            item_id,
            effect_id,
            old_enabled,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let list = find_effects_mut(tl, item_id)?;
            let eff = list
                .iter_mut()
                .find(|e| e.id == *effect_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("effect `{effect_id}` on `{item_id}`"),
                })?;
            eff.enabled = *old_enabled;
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Effects],
                affected_item_ids: vec![item_id.clone()],
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
            })
        }
        InverseOp::RestoreMaskExpansion {
            composition_id,
            item_id,
            old_expansion,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let mask = tl
                .masks
                .iter_mut()
                .find(|m| m.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("mask `{item_id}`"),
                })?;
            mask.expansion = *old_expansion;
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Effects],
                affected_item_ids: vec![item_id.clone()],
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
            })
        }
        InverseOp::RestoreMaskBooleanMode {
            composition_id,
            item_id,
            old_mode,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let mask = tl
                .masks
                .iter_mut()
                .find(|m| m.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("mask `{item_id}`"),
                })?;
            mask.boolean_mode = *old_mode;
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Effects],
                affected_item_ids: vec![item_id.clone()],
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
            })
        }
        InverseOp::RestoreLayerStyles {
            composition_id,
            item_id,
            old_styles,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            layer.layer_styles = old_styles.clone();
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Effects],
                affected_item_ids: vec![item_id.clone()],
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
            })
        }
        _ => Err(SessionError::Invalid {
            reason: "unsupported effects inverse op".into(),
        }),
    }
}

fn find_effects_mut<'a>(
    tl: &'a mut crate::project::Timeline,
    item_id: &str,
) -> Result<&'a mut Vec<Effect>, SessionError> {
    if let Some(layer) = tl.layers.iter_mut().find(|l| l.id == item_id) {
        return Ok(&mut layer.effects);
    }
    if let Some(adj) = tl.adjustments.iter_mut().find(|a| a.id == item_id) {
        return Ok(&mut adj.effects);
    }
    Err(SessionError::NotFound {
        what: format!("item `{item_id}` with effects"),
    })
}
