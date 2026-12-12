use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError, timeline_mut};
use crate::keyframes::ItemKeyframes;
use crate::project::{Content, Project};
use crate::text_animator::{
    AnimatorProperties, RangeSelector, RangeShape, RangeUnits, SelectorBasis, SelectorMode,
    TextAnimator, TextPath, TextSelector, WigglySelector,
};
use editor_types::layer::PathVertex;
use editor_types::property::PropertyId;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextPathVertexSpec {
    pub position: [f64; 2],
    #[serde(default)]
    pub in_handle: [f64; 2],
    #[serde(default)]
    pub out_handle: [f64; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextPathSpec {
    pub vertices: Vec<TextPathVertexSpec>,
    #[serde(default)]
    pub closed: bool,
    #[serde(default)]
    pub reversed: bool,
    #[serde(default = "default_true")]
    pub perpendicular: bool,
    #[serde(default)]
    pub force_alignment: bool,
    #[serde(default)]
    pub first_margin: f64,
    #[serde(default)]
    pub last_margin: f64,
}

fn default_true() -> bool {
    true
}

fn default_100() -> f64 {
    100.0
}

fn default_neg_100() -> f64 {
    -100.0
}

fn default_50() -> f64 {
    50.0
}

fn default_wiggles() -> f64 {
    2.0
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimatorPropertiesSpec {
    #[serde(default)]
    pub position: Option<[f64; 2]>,
    #[serde(default)]
    pub scale: Option<[f64; 2]>,
    #[serde(default)]
    pub rotation: Option<f64>,
    #[serde(default)]
    pub skew: Option<f64>,
    #[serde(default)]
    pub skew_axis: Option<f64>,
    #[serde(default)]
    pub tracking: Option<f64>,
    #[serde(default)]
    pub fill_color: Option<String>,
    #[serde(default)]
    pub stroke_color: Option<String>,
    #[serde(default)]
    pub opacity: Option<f64>,
    #[serde(default)]
    pub blur: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TextSelectorSpec {
    #[serde(rename = "range", rename_all = "camelCase")]
    Range {
        id: String,
        #[serde(default)]
        mode: Option<String>,
        #[serde(default)]
        based_on: Option<String>,
        #[serde(default)]
        units: Option<String>,
        #[serde(default)]
        start: f64,
        #[serde(default = "default_100")]
        end: f64,
        #[serde(default)]
        offset: f64,
        #[serde(default)]
        shape: Option<String>,
        #[serde(default = "default_100")]
        smoothness: f64,
        #[serde(default)]
        ease_high: f64,
        #[serde(default)]
        ease_low: f64,
        #[serde(default)]
        randomize_order: bool,
        #[serde(default)]
        random_seed: u32,
        #[serde(default = "default_100")]
        amount: f64,
    },
    #[serde(rename = "wiggly", rename_all = "camelCase")]
    Wiggly {
        id: String,
        #[serde(default)]
        mode: Option<String>,
        #[serde(default)]
        based_on: Option<String>,
        #[serde(default = "default_100")]
        max_amount: f64,
        #[serde(default = "default_neg_100")]
        min_amount: f64,
        #[serde(default = "default_wiggles")]
        wiggles_per_second: f64,
        #[serde(default = "default_50")]
        correlation: f64,
        #[serde(default)]
        temporal_phase: f64,
        #[serde(default)]
        spatial_phase: f64,
        #[serde(default = "default_true")]
        lock_dimensions: bool,
        #[serde(default)]
        random_seed: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextAnimatorSpec {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub properties: AnimatorPropertiesSpec,
    #[serde(default)]
    pub selectors: Vec<TextSelectorSpec>,
}

fn parse_hex_rgb(s: &str) -> Result<[u8; 3], SessionError> {
    let hex = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(SessionError::Invalid {
            reason: format!("invalid hex colour `{s}`"),
        });
    }
    let v = u32::from_str_radix(hex, 16).map_err(|_| SessionError::Invalid {
        reason: format!("invalid hex colour `{s}`"),
    })?;
    Ok([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

fn check_id(id: &str, what: &str) -> Result<(), SessionError> {
    if id.is_empty() || id.contains(':') {
        return Err(SessionError::Invalid {
            reason: format!("{what} id `{id}` must be non-empty and must not contain `:`"),
        });
    }
    Ok(())
}

fn check_finite(v: f64, what: &str) -> Result<f64, SessionError> {
    if !v.is_finite() {
        return Err(SessionError::Invalid {
            reason: format!("{what} must be finite"),
        });
    }
    Ok(v)
}

fn convert_selector(spec: &TextSelectorSpec) -> Result<TextSelector, SessionError> {
    match spec {
        TextSelectorSpec::Range {
            id,
            mode,
            based_on,
            units,
            start,
            end,
            offset,
            shape,
            smoothness,
            ease_high,
            ease_low,
            randomize_order,
            random_seed,
            amount,
        } => {
            check_id(id, "selector")?;
            let mode = match mode.as_deref() {
                None => SelectorMode::Add,
                Some(s) => SelectorMode::parse(s).ok_or_else(|| SessionError::Invalid {
                    reason: format!("unknown selector mode `{s}`"),
                })?,
            };
            let based_on = match based_on.as_deref() {
                None => SelectorBasis::Characters,
                Some(s) => SelectorBasis::parse(s).ok_or_else(|| SessionError::Invalid {
                    reason: format!("unknown selector basis `{s}`"),
                })?,
            };
            let units = match units.as_deref() {
                None => RangeUnits::Percent,
                Some(s) => RangeUnits::parse(s).ok_or_else(|| SessionError::Invalid {
                    reason: format!("unknown range units `{s}`"),
                })?,
            };
            let shape = match shape.as_deref() {
                None => RangeShape::Square,
                Some(s) => RangeShape::parse(s).ok_or_else(|| SessionError::Invalid {
                    reason: format!("unknown range shape `{s}`"),
                })?,
            };
            Ok(TextSelector::Range(RangeSelector {
                id: id.clone(),
                mode,
                based_on,
                units,
                start: check_finite(*start, "start")?,
                end: check_finite(*end, "end")?,
                offset: check_finite(*offset, "offset")?,
                shape,
                smoothness: check_finite(*smoothness, "smoothness")?.clamp(0.0, 100.0),
                ease_high: check_finite(*ease_high, "easeHigh")?.clamp(-100.0, 100.0),
                ease_low: check_finite(*ease_low, "easeLow")?.clamp(-100.0, 100.0),
                randomize_order: *randomize_order,
                random_seed: *random_seed,
                amount: check_finite(*amount, "amount")?.clamp(-100.0, 100.0),
            }))
        }
        TextSelectorSpec::Wiggly {
            id,
            mode,
            based_on,
            max_amount,
            min_amount,
            wiggles_per_second,
            correlation,
            temporal_phase,
            spatial_phase,
            lock_dimensions,
            random_seed,
        } => {
            check_id(id, "selector")?;
            let mode = match mode.as_deref() {
                None => SelectorMode::Add,
                Some(s) => SelectorMode::parse(s).ok_or_else(|| SessionError::Invalid {
                    reason: format!("unknown selector mode `{s}`"),
                })?,
            };
            let based_on = match based_on.as_deref() {
                None => SelectorBasis::Characters,
                Some(s) => SelectorBasis::parse(s).ok_or_else(|| SessionError::Invalid {
                    reason: format!("unknown selector basis `{s}`"),
                })?,
            };
            Ok(TextSelector::Wiggly(WigglySelector {
                id: id.clone(),
                mode,
                based_on,
                max_amount: check_finite(*max_amount, "maxAmount")?.clamp(-100.0, 100.0),
                min_amount: check_finite(*min_amount, "minAmount")?.clamp(-100.0, 100.0),
                wiggles_per_second: check_finite(*wiggles_per_second, "wigglesPerSecond")?,
                correlation: check_finite(*correlation, "correlation")?.clamp(0.0, 100.0),
                temporal_phase: check_finite(*temporal_phase, "temporalPhase")?,
                spatial_phase: check_finite(*spatial_phase, "spatialPhase")?,
                lock_dimensions: *lock_dimensions,
                random_seed: *random_seed,
            }))
        }
    }
}

fn convert_animator(spec: &TextAnimatorSpec) -> Result<TextAnimator, SessionError> {
    check_id(&spec.id, "animator")?;
    let p = &spec.properties;
    let position = match p.position {
        None => None,
        Some([x, y]) => Some([
            check_finite(x, "position[0]")?,
            check_finite(y, "position[1]")?,
        ]),
    };
    let scale = match p.scale {
        None => None,
        Some([x, y]) => Some([check_finite(x, "scale[0]")?, check_finite(y, "scale[1]")?]),
    };
    let rotation = p
        .rotation
        .map(|v| check_finite(v, "rotation"))
        .transpose()?;
    let skew = p
        .skew
        .map(|v| check_finite(v, "skew").map(|x| x.clamp(-85.0, 85.0)))
        .transpose()?;
    let skew_axis = p
        .skew_axis
        .map(|v| check_finite(v, "skewAxis"))
        .transpose()?;
    let tracking = p
        .tracking
        .map(|v| check_finite(v, "tracking"))
        .transpose()?;
    let fill_color = p.fill_color.as_deref().map(parse_hex_rgb).transpose()?;
    let stroke_color = p.stroke_color.as_deref().map(parse_hex_rgb).transpose()?;
    let opacity = p
        .opacity
        .map(|v| check_finite(v, "opacity").map(|x| x.clamp(0.0, 100.0)))
        .transpose()?;
    let blur = p
        .blur
        .map(|v| check_finite(v, "blur").map(|x| x.max(0.0)))
        .transpose()?;
    let selectors = spec
        .selectors
        .iter()
        .map(convert_selector)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(TextAnimator {
        id: spec.id.clone(),
        name: spec.name.clone(),
        enabled: spec.enabled,
        properties: AnimatorProperties {
            position,
            scale,
            rotation,
            skew,
            skew_axis,
            tracking,
            fill_color,
            stroke_color,
            opacity,
            blur,
        },
        selectors,
    })
}

fn convert_path(spec: &TextPathSpec) -> Result<TextPath, SessionError> {
    let mut vertices = Vec::with_capacity(spec.vertices.len());
    for v in &spec.vertices {
        vertices.push(PathVertex {
            position: [
                check_finite(v.position[0], "vertex.position[0]")?,
                check_finite(v.position[1], "vertex.position[1]")?,
            ],
            in_handle: [
                check_finite(v.in_handle[0], "vertex.inHandle[0]")?,
                check_finite(v.in_handle[1], "vertex.inHandle[1]")?,
            ],
            out_handle: [
                check_finite(v.out_handle[0], "vertex.outHandle[0]")?,
                check_finite(v.out_handle[1], "vertex.outHandle[1]")?,
            ],
        });
    }
    Ok(TextPath {
        vertices,
        closed: spec.closed,
        reversed: spec.reversed,
        perpendicular: spec.perpendicular,
        force_alignment: spec.force_alignment,
        first_margin: check_finite(spec.first_margin, "firstMargin")?,
        last_margin: check_finite(spec.last_margin, "lastMargin")?,
    })
}

/// Removes keyframe lanes, links, and expressions whose `PropertyId` matches `drop_pred`.
fn prune_item_keyframes(
    keyframes: &mut std::collections::HashMap<String, ItemKeyframes>,
    item_id: &str,
    drop_pred: impl Fn(&PropertyId) -> bool,
) -> Option<ItemKeyframes> {
    let prev = keyframes.get(item_id).cloned();
    if let Some(ik) = keyframes.get_mut(item_id) {
        ik.lanes.retain(|lane| !drop_pred(&lane.property));
        ik.links.retain(|l| !drop_pred(&l.target));
        ik.expressions.retain(|e| !drop_pred(&e.target));
        if ik.lanes.is_empty()
            && ik.links.is_empty()
            && ik.expressions.is_empty()
            && ik.controls.is_empty()
        {
            keyframes.remove(item_id);
        }
    }
    prev
}

fn text_style_mut<'a>(
    tl: &'a mut crate::project::Timeline,
    item_id: &str,
) -> Result<&'a mut crate::text::TextStyle, SessionError> {
    let layer = tl
        .layers
        .iter_mut()
        .find(|l| l.id == item_id)
        .ok_or_else(|| SessionError::NotFound {
            what: format!("layer `{item_id}`"),
        })?;
    match &mut layer.content {
        Content::Text(style) => Ok(style),
        _ => Err(SessionError::Invalid {
            reason: format!("layer `{item_id}` is not a text layer"),
        }),
    }
}

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    match cmd {
        Command::AddTextAnimator {
            composition_id,
            item_id,
            animator_id,
            name,
        } => {
            check_id(animator_id, "animator")?;
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old_keyframes = tl.keyframes.get(item_id).cloned();
            let style = text_style_mut(tl, item_id)?;
            if style.animators.iter().any(|a| a.id == *animator_id) {
                return Err(SessionError::Invalid {
                    reason: format!("text animator `{animator_id}` already exists"),
                });
            }
            let old_animators = style.animators.clone();
            style.animators.push(TextAnimator {
                id: animator_id.clone(),
                name: name.clone(),
                enabled: true,
                properties: AnimatorProperties::default(),
                selectors: vec![TextSelector::Range(RangeSelector::default())],
            });
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreTextAnimators {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_animators,
                old_keyframes,
            })
        }
        Command::RemoveTextAnimator {
            composition_id,
            item_id,
            animator_id,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old_animators = {
                let style = text_style_mut(tl, item_id)?;
                let prev = style.animators.clone();
                let pos = style
                    .animators
                    .iter()
                    .position(|a| a.id == *animator_id)
                    .ok_or_else(|| SessionError::NotFound {
                        what: format!("text animator `{animator_id}`"),
                    })?;
                style.animators.remove(pos);
                prev
            };
            let old_keyframes = prune_item_keyframes(&mut tl.keyframes, item_id, |p| {
                matches!(
                    p,
                    PropertyId::TextAnimator { animator_id: id, .. }
                        | PropertyId::TextSelector { animator_id: id, .. }
                        if id == animator_id
                )
            });
            delta.changes.push(ChangeKind::Items);
            delta.changes.push(ChangeKind::Keyframes);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreTextAnimators {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_animators,
                old_keyframes,
            })
        }
        Command::SetTextAnimators {
            composition_id,
            item_id,
            animators,
        } => {
            let converted = animators
                .iter()
                .map(convert_animator)
                .collect::<Result<Vec<_>, _>>()?;
            let mut seen_ids = HashSet::new();
            for a in &converted {
                if !seen_ids.insert(a.id.as_str()) {
                    return Err(SessionError::Invalid {
                        reason: format!("duplicate text animator id `{}`", a.id),
                    });
                }
            }
            let valid_anim_ids: HashSet<String> = converted.iter().map(|a| a.id.clone()).collect();
            let valid_sel_pairs: HashSet<(String, String)> = converted
                .iter()
                .flat_map(|a| {
                    a.selectors
                        .iter()
                        .map(|s| (a.id.clone(), s.id().to_owned()))
                })
                .collect();

            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old_animators = {
                let style = text_style_mut(tl, item_id)?;
                std::mem::replace(&mut style.animators, converted)
            };
            let old_keyframes = prune_item_keyframes(&mut tl.keyframes, item_id, |p| match p {
                PropertyId::TextAnimator { animator_id, .. } => {
                    !valid_anim_ids.contains(animator_id)
                }
                PropertyId::TextSelector {
                    animator_id,
                    selector_id,
                    ..
                } => !valid_sel_pairs.contains(&(animator_id.clone(), selector_id.clone())),
                _ => false,
            });
            delta.changes.push(ChangeKind::Items);
            delta.changes.push(ChangeKind::Keyframes);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreTextAnimators {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_animators,
                old_keyframes,
            })
        }
        Command::SetTextPath {
            composition_id,
            item_id,
            path,
        } => {
            let converted = path.as_ref().map(convert_path).transpose()?;
            let clearing = converted.is_none();
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old_path = {
                let style = text_style_mut(tl, item_id)?;
                std::mem::replace(&mut style.path, converted)
            };
            let old_keyframes = if clearing {
                prune_item_keyframes(&mut tl.keyframes, item_id, |p| {
                    matches!(
                        p,
                        PropertyId::TextPathFirstMargin | PropertyId::TextPathLastMargin
                    )
                })
            } else {
                tl.keyframes.get(item_id).cloned()
            };
            delta.changes.push(ChangeKind::Items);
            if clearing {
                delta.changes.push(ChangeKind::Keyframes);
            }
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreTextPath {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_path,
                old_keyframes,
            })
        }
        _ => Err(SessionError::Invalid {
            reason: "unsupported text animator command".into(),
        }),
    }
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    match inv {
        InverseOp::RestoreTextAnimators {
            composition_id,
            item_id,
            old_animators,
            old_keyframes,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            {
                let style = text_style_mut(tl, item_id)?;
                style.animators = old_animators.clone();
            }
            match old_keyframes {
                Some(ik) => {
                    tl.keyframes.insert(item_id.clone(), ik.clone());
                }
                None => {
                    tl.keyframes.remove(item_id);
                }
            }
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Items, ChangeKind::Keyframes],
                affected_item_ids: vec![item_id.clone()],
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
        InverseOp::RestoreTextPath {
            composition_id,
            item_id,
            old_path,
            old_keyframes,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            {
                let style = text_style_mut(tl, item_id)?;
                style.path = old_path.clone();
            }
            match old_keyframes {
                Some(ik) => {
                    tl.keyframes.insert(item_id.clone(), ik.clone());
                }
                None => {
                    tl.keyframes.remove(item_id);
                }
            }
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Items, ChangeKind::Keyframes],
                affected_item_ids: vec![item_id.clone()],
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
        _ => Err(SessionError::Invalid {
            reason: "unsupported text animator inverse op".into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{Command, CommandPropertyValue, NewLayerKind, NewLayerSpec};
    use crate::compose::animated_text;
    use crate::session::Session;

    fn session_with_text() -> Session {
        let project = Project::parse(
            r#"{"schemaVersion":"2.1","metadata":{"width":1920,"height":1080,"fps":30},"timeline":{"tracks":[],"items":[]}}"#,
        )
        .expect("empty project");
        let mut s = Session::new(project, 0);
        s.apply(
            Command::AddTrack {
                composition_id: None,
                id: "t1".into(),
                order: 0.0,
                visible: true,
                solo: false,
                muted: false,
                volume: 0.0,
            },
            None,
        )
        .expect("add track");
        s.apply(
            Command::AddLayer {
                composition_id: None,
                spec: NewLayerSpec {
                    id: "txt1".into(),
                    track_id: "t1".into(),
                    from: 0,
                    duration_in_frames: 90,
                    source_size: None,
                    is_guide: None,
                    payload: NewLayerKind::Text {
                        text: "Hello".into(),
                        font_family: "Inter".into(),
                        font_size: 48.0,
                    },
                },
            },
            None,
        )
        .expect("add text");
        s
    }

    #[test]
    fn add_remove_animator_prunes_keyframes_and_restores_in_one_undo_step() {
        let mut s = session_with_text();
        s.apply(
            Command::AddTextAnimator {
                composition_id: None,
                item_id: "txt1".into(),
                animator_id: "a1".into(),
                name: "Animator 1".into(),
            },
            None,
        )
        .expect("add animator");

        for (prop, frame, val) in [
            ("textAnimator:a1:blur", 0.0, 0.0),
            ("textAnimator:a1:blur", 30.0, 12.0),
            ("textSelector:a1:range-1:start", 0.0, 0.0),
            ("textSelector:a1:range-1:start", 30.0, 100.0),
            ("fontSize", 0.0, 48.0),
        ] {
            s.apply(
                Command::SetKeyframe {
                    composition_id: None,
                    item_id: "txt1".into(),
                    property: prop.into(),
                    frame,
                    value: CommandPropertyValue::Scalar(val),
                    easing: "linear".into(),
                },
                None,
            )
            .expect("set keyframe");
        }

        let Content::Text(style) = &s.project().timeline.layers[0].content else {
            panic!("text");
        };
        let eval = animated_text(style, s.project().timeline.keyframes.get("txt1"), 15.0)
            .expect("animated_text");
        assert_eq!(eval.animators[0].properties.blur, Some(6.0));
        let TextSelector::Range(r) = &eval.animators[0].selectors[0] else {
            panic!("range");
        };
        assert!((r.start - 50.0).abs() < 1e-9);

        s.apply(
            Command::RemoveTextAnimator {
                composition_id: None,
                item_id: "txt1".into(),
                animator_id: "a1".into(),
            },
            None,
        )
        .expect("remove animator");
        let Content::Text(after) = &s.project().timeline.layers[0].content else {
            panic!("text");
        };
        assert!(after.animators.is_empty());
        let ik = s
            .project()
            .timeline
            .keyframes
            .get("txt1")
            .expect("fontSize lane kept");
        assert_eq!(ik.lanes.len(), 1);
        assert_eq!(ik.lanes[0].property, PropertyId::FontSize);

        s.undo(None).expect("undo remove");
        let Content::Text(restored) = &s.project().timeline.layers[0].content else {
            panic!("text");
        };
        assert_eq!(restored.animators.len(), 1);
        let ik_restored = s
            .project()
            .timeline
            .keyframes
            .get("txt1")
            .expect("lanes restored");
        assert_eq!(ik_restored.lanes.len(), 3);
    }

    #[test]
    fn set_and_clear_text_path_prunes_margin_keyframes_and_undoes() {
        let mut s = session_with_text();
        s.apply(
            Command::SetTextPath {
                composition_id: None,
                item_id: "txt1".into(),
                path: Some(TextPathSpec {
                    vertices: vec![
                        TextPathVertexSpec {
                            position: [0.0, 0.5],
                            in_handle: [0.0, 0.0],
                            out_handle: [0.2, -0.2],
                        },
                        TextPathVertexSpec {
                            position: [1.0, 0.5],
                            in_handle: [-0.2, -0.2],
                            out_handle: [0.0, 0.0],
                        },
                    ],
                    closed: false,
                    reversed: false,
                    perpendicular: true,
                    force_alignment: false,
                    first_margin: 0.0,
                    last_margin: 0.0,
                }),
            },
            None,
        )
        .expect("set path");

        for (frame, val) in [(0.0, 0.0), (20.0, 100.0)] {
            s.apply(
                Command::SetKeyframe {
                    composition_id: None,
                    item_id: "txt1".into(),
                    property: "textPathFirstMargin".into(),
                    frame,
                    value: CommandPropertyValue::Scalar(val),
                    easing: "linear".into(),
                },
                None,
            )
            .expect("kf");
        }

        let Content::Text(style) = &s.project().timeline.layers[0].content else {
            panic!("text");
        };
        let eval = animated_text(style, s.project().timeline.keyframes.get("txt1"), 10.0)
            .expect("animated_text");
        assert!((eval.path.as_ref().unwrap().first_margin - 50.0).abs() < 1e-9);

        s.apply(
            Command::SetTextPath {
                composition_id: None,
                item_id: "txt1".into(),
                path: None,
            },
            None,
        )
        .expect("clear path");
        assert!(!s.project().timeline.keyframes.contains_key("txt1"));

        s.undo(None).expect("undo clear path");
        let Content::Text(restored) = &s.project().timeline.layers[0].content else {
            panic!("text");
        };
        assert!(restored.path.is_some());
        assert!(s.project().timeline.keyframes.contains_key("txt1"));
    }
}
