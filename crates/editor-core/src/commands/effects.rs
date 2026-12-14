use super::{
    ChangeKind, Command, EffectParamValue, InverseOp, SessionDelta, SessionError, timeline_mut,
};
use crate::effects::{Effect, Param};
use crate::project::{LayerStyle, MaskBooleanMode, Project};
use editor_types::layer::LayerStyleKind;
use std::collections::{BTreeMap, HashSet};

fn is_supported_effect_kind(kind: &str) -> bool {
    crate::effects::EFFECTS.contains(&kind)
        || matches!(
            kind,
            "gpu-puppet" | "gpu-puppet-pin" | "gpu-mesh-warp" | "gpu-bezier-warp" | "gpu-liquify"
        )
        || kind.strip_prefix("ofx.").is_some_and(|id| !id.is_empty())
        || kind.strip_prefix("wasm.").is_some_and(|id| !id.is_empty())
}

fn effect_param_fits_kind(kind: &str, key: &str, param: &Param) -> bool {
    if matches!(
        kind,
        "gpu-puppet" | "gpu-puppet-pin" | "gpu-mesh-warp" | "gpu-bezier-warp" | "gpu-liquify"
    ) || kind.starts_with("ofx.")
        || kind.starts_with("wasm.")
    {
        return true;
    }
    match (param, key) {
        (Param::Bool(_), "wrap" | "preserveTransparency") => true,
        (Param::Text(_), "layer" | "horizontalSource" | "verticalSource" | "channel") => true,
        (
            Param::Number(_),
            "wrap"
            | "preserveTransparency"
            | "layer"
            | "horizontalSource"
            | "verticalSource"
            | "channel",
        ) => false,
        (
            Param::Bool(_),
            "invert" | "horizontal" | "vertical" | "invertMask" | "showMask" | "animate"
            | "originalColors" | "inverted" | "matchSourceColor" | "transparentBg" | "edgeDetect",
        ) => true,
        (
            Param::Text(_),
            "keyColor" | "shape" | "preset" | "customStops" | "lutName" | "lutSize" | "lutData"
            | "skyColor" | "horizonColor" | "masterPoints" | "redPoints" | "greenPoints"
            | "bluePoints" | "colorA" | "colorB" | "dotColor" | "bgColor" | "direction" | "method"
            | "mode" | "palette" | "pattern" | "charset" | "glowColor" | "colorBack"
            | "colorShadow" | "colorHighlight" | "distortionShape" | "colorFront" | "grid" | "type"
            | "dotStyle" | "style" | "charSet" | "customChars" | "font" | "textColor" | "inkColor"
            | "paperColor" | "order" | "orientation",
        ) => true,
        (
            Param::Number(_),
            "invert" | "horizontal" | "vertical" | "invertMask" | "showMask" | "animate"
            | "originalColors" | "inverted" | "matchSourceColor" | "transparentBg" | "edgeDetect"
            | "keyColor" | "shape" | "preset" | "customStops" | "lutName" | "lutSize" | "lutData"
            | "skyColor" | "horizonColor" | "masterPoints" | "redPoints" | "greenPoints"
            | "bluePoints" | "colorA" | "colorB" | "dotColor" | "bgColor" | "direction" | "method"
            | "mode" | "palette" | "pattern" | "charset" | "glowColor" | "colorBack"
            | "colorShadow" | "colorHighlight" | "distortionShape" | "colorFront" | "grid" | "type"
            | "dotStyle" | "style" | "charSet" | "customChars" | "font" | "textColor" | "inkColor"
            | "paperColor" | "order" | "orientation",
        ) => false,
        (Param::Number(_), _) => true,
        _ => false,
    }
}

fn effect_param_from_value(param: &str, value: &EffectParamValue) -> Result<Param, SessionError> {
    match value {
        EffectParamValue::Number(v) => {
            if !v.is_finite() {
                return Err(SessionError::Invalid {
                    reason: format!("non-finite effect parameter value for `{param}`"),
                });
            }
            Ok(Param::Number(*v))
        }
        EffectParamValue::Bool(b) => Ok(Param::Bool(*b)),
        EffectParamValue::Text(s) => Ok(Param::Text(s.clone())),
    }
}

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
            if effect_id.trim().is_empty() {
                return Err(SessionError::Invalid {
                    reason: "effect `effectId` must be non-empty".into(),
                });
            }
            if kind.trim().is_empty() {
                return Err(SessionError::Invalid {
                    reason: "effect `kind` must be non-empty".into(),
                });
            }
            if !is_supported_effect_kind(kind) {
                return Err(SessionError::Invalid {
                    reason: format!("unsupported effect kind `{kind}`"),
                });
            }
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
                let parsed = effect_param_from_value(k, v)?;
                if !effect_param_fits_kind(kind, k, &parsed) {
                    return Err(SessionError::Invalid {
                        reason: format!(
                            "effect `{kind}` does not accept parameter `{k}` with this value type"
                        ),
                    });
                }
                param_map.insert(k.clone(), parsed);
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
            let parsed_value = effect_param_from_value(param, value)?;
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let list = find_effects_mut(tl, item_id)?;
            let eff = list
                .iter_mut()
                .find(|e| e.id == *effect_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("effect `{effect_id}` on `{item_id}`"),
                })?;
            if !effect_param_fits_kind(&eff.kind, param, &parsed_value) {
                return Err(SessionError::Invalid {
                    reason: format!(
                        "effect `{}` does not accept parameter `{param}` with this value type",
                        eff.kind
                    ),
                });
            }
            let old_value = eff.params.insert(param.clone(), parsed_value);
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
            let mut seen: HashSet<&str> = HashSet::with_capacity(order.len());
            for id in order {
                if !seen.insert(id.as_str()) {
                    return Err(SessionError::Invalid {
                        reason: format!("duplicate effect `{id}` in reorder list"),
                    });
                }
            }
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
        Command::SetItemEffects {
            composition_id,
            item_id,
            effects_json,
        } => {
            let next_effects =
                crate::project::io::parse_effects_json(effects_json, &format!("item `{item_id}`"))
                    .map_err(|e| SessionError::Invalid {
                        reason: e.to_string(),
                    })?;
            let mut seen: HashSet<&str> = HashSet::with_capacity(next_effects.len());
            for eff in &next_effects {
                if eff.id.trim().is_empty() {
                    return Err(SessionError::Invalid {
                        reason: format!("effect on `{item_id}` has empty `id`"),
                    });
                }
                if !seen.insert(eff.id.as_str()) {
                    return Err(SessionError::Invalid {
                        reason: format!("duplicate effect `{}` on `{item_id}`", eff.id),
                    });
                }
            }
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let list = find_effects_mut(tl, item_id)?;
            let old_effects = std::mem::replace(list, next_effects);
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
            Ok(SessionDelta::with_changes(
                delta_command,
                composition_id.clone(),
                vec![ChangeKind::Effects],
                vec![item_id.clone()],
            ))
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
            Ok(SessionDelta::with_changes(
                delta_command,
                composition_id.clone(),
                vec![ChangeKind::Effects],
                vec![item_id.clone()],
            ))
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
            Ok(SessionDelta::with_changes(
                delta_command,
                composition_id.clone(),
                vec![ChangeKind::Effects],
                vec![item_id.clone()],
            ))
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
            Ok(SessionDelta::with_changes(
                delta_command,
                composition_id.clone(),
                vec![ChangeKind::Effects],
                vec![item_id.clone()],
            ))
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
            Ok(SessionDelta::with_changes(
                delta_command,
                composition_id.clone(),
                vec![ChangeKind::Effects],
                vec![item_id.clone()],
            ))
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
            Ok(SessionDelta::with_changes(
                delta_command,
                composition_id.clone(),
                vec![ChangeKind::Effects],
                vec![item_id.clone()],
            ))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::normalize_command_json;
    use crate::session::Session;
    use serde_json::json;

    #[test]
    fn add_and_update_effect_accept_number_bool_and_text_params_and_reject_non_finite() {
        let project_json = json!({
            "schemaVersion": "2.1",
            "id": "p1",
            "name": "Effects",
            "metadata": {
                "fps": 30,
                "width": 1280,
                "height": 720
            },
            "timeline": {
                "tracks": [{ "id": "t1", "name": "V1", "order": 0, "visible": true, "solo": false, "muted": false, "volume": 0.0 }],
                "items": [{
                    "id": "clip-1",
                    "type": "shape",
                    "trackId": "t1",
                    "from": 0,
                    "durationInFrames": 30,
                    "shapeType": "rectangle",
                    "fillColor": "#ffffff"
                }],
                "transitions": [],
                "keyframes": []
            }
        })
        .to_string();
        let mut session = Session::from_json(&project_json, 1).expect("session");

        let add_cmd: Command = serde_json::from_value(normalize_command_json(json!({
            "op": "addEffect",
            "itemId": "clip-1",
            "effectId": "fx-ofx-1",
            "kind": "ofx.org.editor.gain",
            "params": {
                "gain": 1.5,
                "invert": true,
                "bundlePath": "/plugins/gain.ofx.bundle",
                "tint": "[1.0,0.5,0.25,1.0]"
            }
        })))
        .expect("parse addEffect");
        session.apply(add_cmd, None).expect("apply addEffect");

        let fx = &session.project().timeline.layers[0].effects[0];
        assert_eq!(fx.params.get("gain"), Some(&Param::Number(1.5)));
        assert_eq!(fx.params.get("invert"), Some(&Param::Bool(true)));
        assert_eq!(
            fx.params.get("bundlePath"),
            Some(&Param::Text("/plugins/gain.ofx.bundle".into()))
        );
        assert_eq!(
            fx.params.get("tint"),
            Some(&Param::Text("[1.0,0.5,0.25,1.0]".into()))
        );

        let upd_bool: Command = serde_json::from_value(normalize_command_json(json!({
            "op": "updateEffectParam",
            "itemId": "clip-1",
            "effectId": "fx-ofx-1",
            "param": "invert",
            "value": false
        })))
        .expect("parse bool update");
        session.apply(upd_bool, None).expect("apply bool update");

        let upd_text: Command = serde_json::from_value(normalize_command_json(json!({
            "op": "updateEffectParam",
            "itemId": "clip-1",
            "effectId": "fx-ofx-1",
            "param": "pins",
            "value": "[{\"x\":0.5,\"y\":0.5}]"
        })))
        .expect("parse text update");
        session.apply(upd_text, None).expect("apply text update");

        let fx = &session.project().timeline.layers[0].effects[0];
        assert_eq!(fx.params.get("invert"), Some(&Param::Bool(false)));
        assert_eq!(
            fx.params.get("pins"),
            Some(&Param::Text("[{\"x\":0.5,\"y\":0.5}]".into()))
        );

        // Non-finite numbers must still be rejected in both AddEffect and UpdateEffectParam.
        let nan_update = Command::UpdateEffectParam {
            composition_id: None,
            item_id: "clip-1".into(),
            effect_id: "fx-ofx-1".into(),
            param: "gain".into(),
            value: EffectParamValue::Number(f64::NAN),
        };
        assert!(session.apply(nan_update, None).is_err());

        let inf_add = Command::AddEffect {
            composition_id: None,
            item_id: "clip-1".into(),
            effect_id: "fx-bad".into(),
            kind: "gpu-brightness".into(),
            params: BTreeMap::from([("amount".into(), EffectParamValue::Number(f64::INFINITY))]),
        };
        assert!(session.apply(inf_add, None).is_err());

        // DATA-53: empty effect_id/kind and duplicate IDs in ReorderEffects must be rejected.
        assert!(
            session
                .apply(
                    Command::AddEffect {
                        composition_id: None,
                        item_id: "clip-1".into(),
                        effect_id: "  ".into(),
                        kind: "gpu-brightness".into(),
                        params: BTreeMap::new(),
                    },
                    None,
                )
                .is_err()
        );
        assert!(
            session
                .apply(
                    Command::AddEffect {
                        composition_id: None,
                        item_id: "clip-1".into(),
                        effect_id: "fx-empty-kind".into(),
                        kind: "".into(),
                        params: BTreeMap::new(),
                    },
                    None,
                )
                .is_err()
        );
        assert!(
            session
                .apply(
                    Command::ReorderEffects {
                        composition_id: None,
                        item_id: "clip-1".into(),
                        order: vec!["fx-ofx-1".into(), "fx-ofx-1".into()],
                    },
                    None,
                )
                .is_err()
        );
    }

    #[test]
    fn set_item_effects_replaces_effects_without_touching_geometry_and_undoes() {
        let project_json = json!({
            "schemaVersion": "2.1",
            "id": "p-eff",
            "name": "Effects",
            "metadata": { "fps": 30, "width": 1280, "height": 720 },
            "timeline": {
                "tracks": [{ "id": "t1", "name": "V1", "order": 0, "visible": true, "solo": false, "muted": false, "volume": 0.0 }],
                "items": [{
                    "id": "clip-1",
                    "type": "shape",
                    "trackId": "t1",
                    "from": 10,
                    "durationInFrames": 50,
                    "shapeType": "rectangle",
                    "fillColor": "#ffffff"
                }],
                "transitions": [],
                "keyframes": []
            }
        })
        .to_string();
        let mut session = Session::from_json(&project_json, 1).expect("session");

        let effects_json = json!([{
            "id": "fx-1",
            "enabled": true,
            "effect": {
                "type": "gpu-effect",
                "gpuEffectType": "gpu-brightness",
                "params": { "amount": 0.35 }
            }
        }])
        .to_string();
        let cmd: Command = serde_json::from_value(normalize_command_json(json!({
            "op": "setItemEffects",
            "itemId": "clip-1",
            "effectsJson": effects_json
        })))
        .expect("parse setItemEffects");
        session.apply(cmd, Some(1)).expect("apply setItemEffects");

        let layer = &session.project().timeline.layers[0];
        assert_eq!(layer.from, 10);
        assert_eq!(layer.duration_in_frames, 50);
        assert_eq!(layer.effects.len(), 1);
        assert_eq!(layer.effects[0].id, "fx-1");
        assert_eq!(layer.effects[0].kind, "gpu-brightness");
        assert_eq!(
            layer.effects[0].params.get("amount"),
            Some(&Param::Number(0.35))
        );

        session.undo(None).expect("undo setItemEffects");
        assert!(session.project().timeline.layers[0].effects.is_empty());
        session.redo(None).expect("redo setItemEffects");
        assert_eq!(session.project().timeline.layers[0].effects.len(), 1);
    }
}
