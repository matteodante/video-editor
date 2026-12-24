use super::{
    ChangeKind, Command, CommandPropertyValue, InverseOp, SessionDelta, SessionError,
    parse_property_id, timeline_mut,
};
use crate::graph::{Expression, Link};
use crate::keyframes::{Easing, ItemKeyframes, KeyframeLane, UnifiedKeyframe};
use crate::project::{Project, Timeline};
use editor_types::property::{PropertyId, PropertyKind, PropertyValue};
use std::collections::HashSet;

pub(super) fn restore_keyframes(tl: &mut Timeline, item_id: &str, old: Option<ItemKeyframes>) {
    match old {
        Some(kf) => {
            tl.keyframes.insert(item_id.to_owned(), kf);
        }
        None => {
            tl.keyframes.remove(item_id);
        }
    }
}

fn has_property_link_cycle(tl: &Timeline, start_item: &str, start_prop: &PropertyId) -> bool {
    let mut visited = HashSet::new();
    let mut stack = vec![(start_item.to_owned(), start_prop.clone())];
    while let Some((cur_item, cur_prop)) = stack.pop() {
        let Some(kf) = tl.keyframes.get(&cur_item) else {
            continue;
        };
        for link in kf
            .links
            .iter()
            .filter(|l| l.enabled && l.target == cur_prop)
        {
            let next_prop = link.source.clone().unwrap_or_else(|| link.target.clone());
            if link.source_item == start_item && next_prop == *start_prop {
                return true;
            }
            if visited.insert((link.source_item.clone(), next_prop.clone())) {
                stack.push((link.source_item.clone(), next_prop));
            }
        }
    }
    false
}

/// Writes the key of `property` at `frame`. Without an easing, a key already there keeps its curve
/// and a new one is linear.
pub(super) fn put_key(
    entry: &mut ItemKeyframes,
    property: PropertyId,
    frame: f64,
    value: PropertyValue,
    easing: Option<Easing>,
) {
    let kf = UnifiedKeyframe {
        id: None,
        frame,
        value,
        easing: easing.unwrap_or(Easing::Linear),
        config: None,
        ease_in: None,
        ease_out: None,
        spatial: None,
        source: None,
    };
    let Some(lane) = entry.lanes.iter_mut().find(|l| l.property == property) else {
        entry.lanes.push(KeyframeLane {
            property,
            keyframes: vec![kf],
        });
        return;
    };
    match lane
        .keyframes
        .iter_mut()
        .find(|k| (k.frame - frame).abs() < 1e-6)
    {
        Some(existing) if easing.is_none() => existing.value = kf.value,
        Some(existing) => *existing = kf,
        None => {
            lane.keyframes.push(kf);
            lane.keyframes.sort_by(|a, b| a.frame.total_cmp(&b.frame));
        }
    }
}

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    match cmd {
        Command::SetKeyframe {
            composition_id,
            item_id,
            property,
            frame,
            value,
            easing,
        } => {
            if !frame.is_finite() {
                return Err(SessionError::Invalid {
                    reason: "keyframe frame must be finite".into(),
                });
            }
            let prop_id = parse_property_id(property)?;
            let easing_val = parse_easing(easing)?;
            let val = to_property_value(value, prop_id.kind())?;
            if val.kind() != prop_id.kind() {
                return Err(SessionError::Invalid {
                    reason: format!(
                        "property `{property}` expects {:?}, got {:?}",
                        prop_id.kind(),
                        val.kind()
                    ),
                });
            }
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if !super::timeline::has_item_id(tl, item_id) {
                return Err(SessionError::NotFound {
                    what: format!("item `{item_id}`"),
                });
            }
            let old = tl.keyframes.get(item_id).cloned();
            let entry = tl.keyframes.entry(item_id.clone()).or_default();
            put_key(entry, prop_id, *frame, val, Some(easing_val));
            delta.changes.push(ChangeKind::Keyframes);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreKeyframes {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old,
            })
        }
        Command::RemoveKeyframe {
            composition_id,
            item_id,
            property,
            frame,
        } => {
            let prop_id = parse_property_id(property)?;
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old = tl.keyframes.get(item_id).cloned();
            let entry = tl
                .keyframes
                .get_mut(item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("keyframes for `{item_id}`"),
                })?;
            let lane = entry
                .lanes
                .iter_mut()
                .find(|l| l.property == prop_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("keyframe lane `{property}` on `{item_id}`"),
                })?;
            let pos = lane
                .keyframes
                .iter()
                .position(|k| (k.frame - *frame).abs() < 1e-6)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("keyframe at frame {frame} on `{property}`"),
                })?;
            lane.keyframes.remove(pos);
            entry.lanes.retain(|l| !l.keyframes.is_empty());
            delta.changes.push(ChangeKind::Keyframes);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreKeyframes {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old,
            })
        }
        Command::ClearKeyframeLane {
            composition_id,
            item_id,
            property,
        } => {
            let prop_id = parse_property_id(property)?;
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old = tl.keyframes.get(item_id).cloned();
            if let Some(entry) = tl.keyframes.get_mut(item_id) {
                entry.lanes.retain(|l| l.property != prop_id);
                if entry.lanes.is_empty()
                    && entry.links.is_empty()
                    && entry.expressions.is_empty()
                    && entry.controls.is_empty()
                {
                    tl.keyframes.remove(item_id);
                }
            }
            delta.changes.push(ChangeKind::Keyframes);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreKeyframes {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old,
            })
        }
        Command::SetItemKeyframes {
            composition_id,
            item_id,
            keyframes_json,
        } => {
            let parsed = match keyframes_json {
                None => None,
                Some(raw) => {
                    let (parsed_id, kf) = crate::project::io::parse_item_keyframes_json(raw)
                        .map_err(|reason| SessionError::Parse { reason })?;
                    if parsed_id != *item_id {
                        return Err(SessionError::Invalid {
                            reason: format!(
                                "keyframesJson itemId `{parsed_id}` does not match `{item_id}`"
                            ),
                        });
                    }
                    Some(kf)
                }
            };
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if parsed.is_some() && !super::timeline::has_item_id(tl, item_id) {
                return Err(SessionError::NotFound {
                    what: format!("item `{item_id}`"),
                });
            }
            let old = tl.keyframes.get(item_id).cloned();
            let prev_controls = old.as_ref().map(|k| k.controls.clone()).unwrap_or_default();
            match parsed {
                Some(mut next) => {
                    if next.controls.is_empty() && !prev_controls.is_empty() {
                        next.controls = prev_controls;
                    }
                    if next.lanes.is_empty()
                        && next.links.is_empty()
                        && next.expressions.is_empty()
                        && next.controls.is_empty()
                    {
                        tl.keyframes.remove(item_id);
                    } else {
                        tl.keyframes.insert(item_id.clone(), next);
                    }
                }
                None => {
                    if prev_controls.is_empty() {
                        tl.keyframes.remove(item_id);
                    } else {
                        tl.keyframes.insert(
                            item_id.clone(),
                            ItemKeyframes {
                                lanes: Vec::new(),
                                links: Vec::new(),
                                expressions: Vec::new(),
                                controls: prev_controls,
                            },
                        );
                    }
                }
            }
            delta.changes.push(ChangeKind::Keyframes);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreKeyframes {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old,
            })
        }
        Command::SetPropertyLink {
            composition_id,
            item_id,
            target_property,
            source_item_id,
            source_property,
            enabled,
            offset_frames,
        } => {
            if !offset_frames.is_finite() {
                return Err(SessionError::Invalid {
                    reason: "property link offset_frames must be finite".into(),
                });
            }
            let target = parse_property_id(target_property)?;
            let source = parse_property_id(source_property)?;
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if !super::timeline::has_item_id(tl, item_id) {
                return Err(SessionError::Invalid {
                    reason: format!("property link target item `{item_id}` does not exist"),
                });
            }
            if !super::timeline::has_item_id(tl, source_item_id) {
                return Err(SessionError::Invalid {
                    reason: format!("property link source item `{source_item_id}` does not exist"),
                });
            }
            let old = tl.keyframes.get(item_id).cloned();
            let entry = tl.keyframes.entry(item_id.clone()).or_default();
            entry.links.retain(|l| l.target != target);
            entry.links.push(Link {
                target: target.clone(),
                source_item: source_item_id.clone(),
                source: Some(source),
                enabled: *enabled,
                offset: *offset_frames,
            });
            if *enabled && has_property_link_cycle(tl, item_id, &target) {
                restore_keyframes(tl, item_id, old);
                return Err(SessionError::Invalid {
                    reason: format!(
                        "property link on `{item_id}.{target_property}` creates a dependency cycle"
                    ),
                });
            }
            delta.changes.push(ChangeKind::Keyframes);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreKeyframes {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old,
            })
        }
        Command::RemovePropertyLink {
            composition_id,
            item_id,
            target_property,
        } => {
            let target = parse_property_id(target_property)?;
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old = tl.keyframes.get(item_id).cloned();
            if let Some(entry) = tl.keyframes.get_mut(item_id) {
                entry.links.retain(|l| l.target != target);
            }
            delta.changes.push(ChangeKind::Keyframes);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreKeyframes {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old,
            })
        }
        Command::SetPropertyExpression {
            composition_id,
            item_id,
            target_property,
            source,
            enabled,
        } => {
            let target = parse_property_id(target_property)?;
            if !crate::project::io::expressible(&target) {
                return Err(SessionError::Invalid {
                    reason: format!(
                        "`{target_property}` is a property v2 does not evaluate expressions on"
                    ),
                });
            }
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old = tl.keyframes.get(item_id).cloned();
            let entry = tl.keyframes.entry(item_id.clone()).or_default();
            entry.expressions.retain(|e| e.target != target);
            entry
                .expressions
                .push(Expression::new(target, source.clone(), *enabled));
            delta.changes.push(ChangeKind::Keyframes);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreKeyframes {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old,
            })
        }
        Command::RemovePropertyExpression {
            composition_id,
            item_id,
            target_property,
        } => {
            let target = parse_property_id(target_property)?;
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old = tl.keyframes.get(item_id).cloned();
            if let Some(entry) = tl.keyframes.get_mut(item_id) {
                entry.expressions.retain(|e| e.target != target);
            }
            delta.changes.push(ChangeKind::Keyframes);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreKeyframes {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old,
            })
        }
        _ => Err(SessionError::Invalid {
            reason: "unsupported keyframes command".into(),
        }),
    }
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    let InverseOp::RestoreKeyframes {
        composition_id,
        item_id,
        old,
    } = inv
    else {
        return Err(SessionError::Invalid {
            reason: "unsupported keyframes inverse op".into(),
        });
    };
    let tl = timeline_mut(project, composition_id.as_deref())?;
    match old {
        Some(kf) => {
            tl.keyframes.insert(item_id.clone(), kf.clone());
        }
        None => {
            tl.keyframes.remove(item_id);
        }
    }
    Ok(SessionDelta::with_changes(
        delta_command,
        composition_id.clone(),
        vec![ChangeKind::Keyframes],
        vec![item_id.clone()],
    ))
}

pub(super) fn parse_easing(name: &str) -> Result<Easing, SessionError> {
    match name {
        "linear" => Ok(Easing::Linear),
        "ease-in" => Ok(Easing::EaseIn),
        "ease-out" => Ok(Easing::EaseOut),
        "ease-in-out" => Ok(Easing::EaseInOut),
        "hold" => Ok(Easing::Hold),
        "cubic-bezier" => Ok(Easing::CubicBezier),
        "spring" => Ok(Easing::Spring),
        other => Err(SessionError::Invalid {
            reason: format!("unknown easing `{other}`"),
        }),
    }
}

fn to_property_value(
    v: &CommandPropertyValue,
    expected: PropertyKind,
) -> Result<PropertyValue, SessionError> {
    match v {
        CommandPropertyValue::Scalar(x) => {
            if !x.is_finite() {
                return Err(SessionError::Invalid {
                    reason: "non-finite scalar keyframe value".into(),
                });
            }
            Ok(PropertyValue::Scalar(*x))
        }
        CommandPropertyValue::Vec2([x, y]) => {
            if !x.is_finite() || !y.is_finite() {
                return Err(SessionError::Invalid {
                    reason: "non-finite vec2 keyframe value".into(),
                });
            }
            Ok(PropertyValue::Vec2([*x, *y]))
        }
        CommandPropertyValue::Vec3([x, y, z]) => {
            if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                return Err(SessionError::Invalid {
                    reason: "non-finite vec3 keyframe value".into(),
                });
            }
            if expected == PropertyKind::ColorRgba {
                Ok(PropertyValue::ColorRgba([
                    *x as f32, *y as f32, *z as f32, 1.0,
                ]))
            } else {
                Ok(PropertyValue::Vec3([*x, *y, *z]))
            }
        }
        CommandPropertyValue::Bool(b) => Ok(PropertyValue::Bool(*b)),
        CommandPropertyValue::Text(s) => match expected {
            PropertyKind::Text => Ok(PropertyValue::Text(s.clone())),
            PropertyKind::ColorRgba => {
                let trimmed = s.trim();
                let normalized;
                let candidate = if trimmed.starts_with('#') {
                    trimmed
                } else {
                    normalized = format!("#{trimmed}");
                    &normalized
                };
                if let Some([r, g, b, a]) = crate::project::io::hex_colour_alpha(candidate) {
                    Ok(PropertyValue::ColorRgba([
                        f32::from(r) / 255.0,
                        f32::from(g) / 255.0,
                        f32::from(b) / 255.0,
                        f32::from(a) / 255.0,
                    ]))
                } else {
                    Err(SessionError::Invalid {
                        reason: format!("invalid color keyframe value `{s}`"),
                    })
                }
            }
            _ => Ok(PropertyValue::Enum(s.clone())),
        },
    }
}
