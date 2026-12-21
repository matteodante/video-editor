use super::{ChangeKind, Effect, InverseOp, SessionDelta, SessionError, find_effects_mut};
use crate::keyframes::ItemKeyframes;
use crate::project::Timeline;
use editor_types::property::PropertyId;
use std::collections::{BTreeMap, HashMap};

/// Only properties of removed instances are invalidated. Keeping the same instance while changing
/// its order, enabled flag or base parameters must preserve its animation.
fn remove_targets(
    tl: &mut Timeline,
    item_id: &str,
    old: &[Effect],
) -> Result<BTreeMap<String, ItemKeyframes>, SessionError> {
    let mut previous = BTreeMap::new();
    if tl.keyframes.is_empty() {
        return Ok(previous);
    }
    let remaining = find_effects_mut(tl, item_id)?;
    let mut removed: HashMap<_, _> = old.iter().map(|fx| (fx.id.as_str(), &fx.kind)).collect();
    for fx in remaining {
        if removed.get(fx.id.as_str()).copied() == Some(&fx.kind) {
            removed.remove(fx.id.as_str());
        }
    }
    if removed.is_empty() {
        return Ok(previous);
    }
    let is_removed = |property: &PropertyId| {
        matches!(property, PropertyId::Effect { gpu_effect_type, effect_id, .. }
            if removed.get(effect_id.as_str()).copied() == Some(gpu_effect_type))
    };
    // A link lives on its target, even when the deleted source has no animation of its own.
    tl.keyframes.retain(|owner, animation| {
        let local = owner == item_id;
        let dangling = |link: &crate::graph::Link| {
            (local && is_removed(&link.target))
                || (link.source_item == item_id && link.source.as_ref().is_some_and(is_removed))
        };
        let has_targets = local
            && (animation
                .lanes
                .iter()
                .any(|lane| is_removed(&lane.property))
                || animation
                    .expressions
                    .iter()
                    .any(|expr| is_removed(&expr.target)));
        if !has_targets && !animation.links.iter().any(dangling) {
            return true;
        }
        previous.insert(owner.clone(), animation.clone());
        if has_targets {
            animation.lanes.retain(|lane| !is_removed(&lane.property));
            animation
                .expressions
                .retain(|expr| !is_removed(&expr.target));
        }
        animation.links.retain(|link| !dangling(link));
        *animation != ItemKeyframes::default()
    });
    Ok(previous)
}

pub(super) fn finish_edit(
    tl: &mut Timeline,
    composition_id: Option<String>,
    item_id: &str,
    old_effects: Vec<Effect>,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let old_animations = remove_targets(tl, item_id, &old_effects)?;
    delta.changes.push(ChangeKind::Effects);
    delta.affected_item_ids.push(item_id.to_owned());
    if !old_animations.is_empty() {
        delta.changes.push(ChangeKind::Keyframes);
        delta
            .affected_item_ids
            .extend(old_animations.keys().filter(|id| *id != item_id).cloned());
    }
    Ok(InverseOp::RestoreEffects {
        composition_id,
        item_id: item_id.to_owned(),
        old_effects,
        old_animations,
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::effects_test_session;
    use crate::commands::{ChangeKind, Command, CommandPropertyValue};
    use crate::project::Project;
    use crate::session::Session;
    use serde_json::json;

    fn animated_grade() -> Session {
        let mut session = effects_test_session("animated", 0, 60);
        for (id, kind, key) in [
            ("grade", "gpu-color-wheels", "exposure"),
            ("other", "gpu-brightness", "amount"),
        ] {
            session
                .apply(
                    Command::AddEffect {
                        composition_id: None,
                        item_id: "clip-1".into(),
                        effect_id: id.into(),
                        kind: kind.into(),
                        params: Default::default(),
                    },
                    None,
                )
                .unwrap();
            session
                .apply(
                    Command::SetKeyframe {
                        composition_id: None,
                        item_id: "clip-1".into(),
                        property: format!("effect:{kind}:{id}:{key}"),
                        frame: 3.0,
                        value: CommandPropertyValue::Scalar(0.75),
                        easing: "linear".into(),
                    },
                    None,
                )
                .unwrap();
        }
        session
            .apply(
                Command::SetPropertyLink {
                    composition_id: None,
                    item_id: "clip-1".into(),
                    target_property: "effect:gpu-color-wheels:grade:tint".into(),
                    source_item_id: "clip-1".into(),
                    source_property: "x".into(),
                    enabled: true,
                    offset_frames: 0.0,
                },
                None,
            )
            .unwrap();
        session
            .apply(
                Command::SetPropertyExpression {
                    composition_id: None,
                    item_id: "clip-1".into(),
                    target_property: "effect:gpu-color-wheels:grade:temperature".into(),
                    source: "value + 1".into(),
                    enabled: true,
                },
                None,
            )
            .unwrap();
        session
    }

    fn replace(kind: &str) -> Command {
        Command::SetItemEffects {
            composition_id: None, item_id: "clip-1".into(),
            effects_json: json!([
                {"id":"other","enabled":true,"effect":{"type":"gpu-effect","gpuEffectType":"gpu-brightness","params":{}}},
                {"id":"grade","enabled":false,"effect":{"type":"gpu-effect","gpuEffectType":kind,"params":{}}}
            ]).to_string(),
        }
    }

    #[test]
    fn deleting_or_replacing_an_animated_grade_removes_only_its_targets_and_undo_restores_them() {
        for edit in [
            Command::RemoveEffect {
                composition_id: None,
                item_id: "clip-1".into(),
                effect_id: "grade".into(),
            },
            replace("gpu-curves"),
        ] {
            let mut s = animated_grade();
            let original = s.project().timeline.keyframes.clone();
            let delta = s.apply(edit, None).unwrap();
            let saved = s.saved_project_json(None, None).unwrap();
            let reloaded = Project::parse(&saved).unwrap();
            let animation = &reloaded.timeline.keyframes["clip-1"];
            assert_eq!(animation.lanes.len(), 1);
            assert_eq!(
                animation
                    .effect_param_lane("gpu-brightness", "other", "amount")
                    .len(),
                1
            );
            assert!(animation.links.is_empty() && animation.expressions.is_empty());
            assert!(delta.changes.contains(&ChangeKind::Keyframes));
            let undo = s.undo(None).unwrap();
            assert!(undo.changes.contains(&ChangeKind::Keyframes));
            assert_eq!(s.project().timeline.keyframes, original);
            s.redo(None).unwrap();
            assert_eq!(s.project().timeline.keyframes["clip-1"].lanes.len(), 1);
        }
    }

    #[test]
    fn removing_an_effect_clears_same_item_and_external_source_links_and_undo_restores_both() {
        let mut s = animated_grade();
        s.apply(
            Command::DuplicateItems {
                composition_id: None,
                copies: vec![crate::commands::DuplicateItemSpec {
                    source_id: "clip-1".into(),
                    new_id: "clip-2".into(),
                    new_from: 60,
                    new_track_id: "t1".into(),
                    new_linked_group_id: None,
                    new_origin_id: None,
                }],
                copy_transitions: false,
                copy_keyframes: false,
            },
            None,
        )
        .unwrap();
        for (target, property, source) in [
            ("clip-1", "rotation", "clip-1"),
            ("clip-2", "rotation", "clip-1"),
            ("clip-2", "opacity", "clip-2"),
        ] {
            s.apply(
                Command::SetPropertyLink {
                    composition_id: None,
                    item_id: target.into(),
                    target_property: property.into(),
                    source_item_id: source.into(),
                    source_property: "effect:gpu-color-wheels:grade:exposure".into(),
                    enabled: true,
                    offset_frames: 0.0,
                },
                None,
            )
            .unwrap();
        }
        let original = s.project().timeline.keyframes.clone();
        let delta = s.apply(replace("gpu-curves"), None).unwrap();
        let saved = s.saved_project_json(None, None).unwrap();
        let reloaded = Project::parse(&saved).unwrap();
        let after = &reloaded.timeline.keyframes;
        assert!(after["clip-1"].links.is_empty());
        assert_eq!(after["clip-2"].links.len(), 1);
        assert_eq!(after["clip-2"].links[0].source_item, "clip-2");
        assert!(delta.affected_item_ids.iter().any(|id| id == "clip-2"));
        let undo = s.undo(None).unwrap();
        assert!(undo.affected_item_ids.iter().any(|id| id == "clip-2"));
        assert_eq!(s.project().timeline.keyframes, original);
        s.redo(None).unwrap();
        assert_eq!(s.project().timeline.keyframes["clip-2"].links.len(), 1);

        // The source may have a static grade while a different clip uses it as a driver.
        s.undo(None).unwrap();
        s.apply(
            Command::SetItemKeyframes {
                composition_id: None,
                item_id: "clip-1".into(),
                keyframes_json: None,
            },
            None,
        )
        .unwrap();
        let static_source = s.project().timeline.keyframes.clone();
        assert!(!static_source.contains_key("clip-1"));
        let delta = s
            .apply(
                Command::RemoveEffect {
                    composition_id: None,
                    item_id: "clip-1".into(),
                    effect_id: "grade".into(),
                },
                None,
            )
            .unwrap();
        assert!(delta.changes.contains(&ChangeKind::Keyframes));
        assert_eq!(s.project().timeline.keyframes["clip-2"].links.len(), 1);
        s.undo(None).unwrap();
        assert_eq!(s.project().timeline.keyframes, static_source);
    }

    #[test]
    fn disabling_or_reordering_a_grade_preserves_animation() {
        let mut s = animated_grade();
        let original = s.project().timeline.keyframes.clone();
        let delta = s.apply(replace("gpu-color-wheels"), None).unwrap();
        assert!(!delta.changes.contains(&ChangeKind::Keyframes));
        assert_eq!(s.project().timeline.keyframes, original);
    }
}
