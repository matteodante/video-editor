//! Atomic undoable Session commands that bake 2D Point, 4-Corner Planar, and Mask tracking
//! curves directly into `PropertyRegistry` keyframes, `CornerPin`, and `MaskLayer` paths.

use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError, timeline_mut};
use crate::graph::Control;
use crate::keyframes::{Easing, ItemKeyframes, KeyframeLane, UnifiedKeyframe};
use crate::pin::CornerPin;
use crate::project::{MaskShapeKind, Project, Timeline};
use crate::track::{
    CORNER_PIN_BOTTOM_LEFT_CONTROL, CORNER_PIN_BOTTOM_RIGHT_CONTROL, CORNER_PIN_TOP_LEFT_CONTROL,
    CORNER_PIN_TOP_RIGHT_CONTROL, MaskTrackCurve, PlanarTrackCurve, PointTrackCurve,
    TwoPointTrackCurve, corner_pin_from_quad,
};
use crate::transforms::resolve_transform;
use editor_types::layer::PathVertex;
use editor_types::property::{ExpressionControlKind, PropertyId, PropertyValue};
use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "camelCase")]
pub enum PointTrackSource {
    Single(PointTrackCurve),
    TwoPoint(TwoPointTrackCurve),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PointTrackBindTarget {
    Transform {
        #[serde(default = "default_true", rename = "applyPosition")]
        apply_position: bool,
        #[serde(default, rename = "applyScale")]
        apply_scale: bool,
        #[serde(default, rename = "applyRotation")]
        apply_rotation: bool,
        #[serde(default)]
        offset: [f64; 2],
    },
    Stabilize {
        #[serde(default = "default_true", rename = "stabilizePosition")]
        stabilize_position: bool,
        #[serde(default, rename = "stabilizeScale")]
        stabilize_scale: bool,
        #[serde(default, rename = "stabilizeRotation")]
        stabilize_rotation: bool,
    },
    EffectPoint {
        #[serde(rename = "gpuEffectType")]
        gpu_effect_type: String,
        #[serde(rename = "effectId")]
        effect_id: String,
        #[serde(rename = "paramX")]
        param_x: String,
        #[serde(rename = "paramY")]
        param_y: String,
        #[serde(default, rename = "normalizeWidth")]
        normalize_width: Option<f64>,
        #[serde(default, rename = "normalizeHeight")]
        normalize_height: Option<f64>,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct TrackBindingSnapshot {
    pub composition_id: Option<String>,
    pub item_id: String,
    pub old_keyframes: Option<ItemKeyframes>,
    pub old_pin: Option<Option<CornerPin>>,
    pub old_mask_shape: Option<MaskShapeKind>,
}

fn upsert_lane(
    entry: &mut ItemKeyframes,
    property: PropertyId,
    mut keyframes: Vec<UnifiedKeyframe>,
) {
    keyframes.sort_by(|a, b| a.frame.total_cmp(&b.frame));
    if let Some(lane) = entry.lanes.iter_mut().find(|l| l.property == property) {
        for kf in keyframes {
            if let Some(existing) = lane
                .keyframes
                .iter_mut()
                .find(|k| (k.frame - kf.frame).abs() < 1e-6)
            {
                *existing = kf;
            } else {
                lane.keyframes.push(kf);
            }
        }
        lane.keyframes.sort_by(|a, b| a.frame.total_cmp(&b.frame));
    } else if !keyframes.is_empty() {
        entry.lanes.push(KeyframeLane {
            property,
            keyframes,
        });
    }
}

fn upsert_point_control(entry: &mut ItemKeyframes, control_id: &str, name: &str, value: [f64; 2]) {
    let ctrl = Control {
        id: control_id.to_owned(),
        name: name.to_owned(),
        kind: ExpressionControlKind::Point,
        value: PropertyValue::Vec2(value),
    };
    if let Some(existing) = entry.controls.iter_mut().find(|c| c.id == control_id) {
        *existing = ctrl;
    } else {
        entry.controls.push(ctrl);
    }
}

fn item_from_and_base_transform(
    tl: &Timeline,
    item_id: &str,
    canvas: (f64, f64),
) -> Option<(i64, crate::transforms::ResolvedTransform)> {
    if let Some(layer) = tl.layers.iter().find(|l| l.id == item_id) {
        let resolved = resolve_transform(layer.transform.as_ref(), canvas, layer.source_size);
        return Some((layer.from, resolved));
    }
    if let Some(mask) = tl.masks.iter().find(|m| m.id == item_id) {
        let resolved = resolve_transform(mask.transform.as_ref(), canvas, None);
        return Some((mask.from, resolved));
    }
    if let Some(ctrl) = tl.controllers.iter().find(|c| c.id == item_id) {
        let resolved = resolve_transform(ctrl.transform.as_ref(), canvas, None);
        return Some((ctrl.from, resolved));
    }
    None
}

fn to_local_frame(sample_frame: i64, item_from: i64, timeline_frames: bool) -> f64 {
    if timeline_frames {
        (sample_frame - item_from) as f64
    } else {
        sample_frame as f64
    }
}

fn composition_canvas(
    project: &Project,
    composition_id: Option<&str>,
) -> Result<(f64, f64), SessionError> {
    match composition_id {
        None => Ok((f64::from(project.width), f64::from(project.height))),
        Some(cid) => {
            let comp = project
                .compositions
                .get(cid)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("composition `{cid}`"),
                })?;
            Ok((comp.width, comp.height))
        }
    }
}

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    match cmd {
        Command::ApplyPointTrack {
            composition_id,
            item_id,
            target,
            track,
            timeline_frames,
        } => {
            let canvas = composition_canvas(project, composition_id.as_deref())?;
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let Some((item_from, base)) = item_from_and_base_transform(tl, item_id, canvas) else {
                return Err(SessionError::NotFound {
                    what: format!("item `{item_id}`"),
                });
            };
            let old_keyframes = tl.keyframes.get(item_id).cloned();

            let mut min_frame = i64::MAX;
            let mut max_frame = i64::MIN;
            let mut staged_lanes: Vec<(PropertyId, Vec<UnifiedKeyframe>)> = Vec::new();

            match target {
                PointTrackBindTarget::Transform {
                    apply_position,
                    apply_scale,
                    apply_rotation,
                    offset,
                } => {
                    if !offset[0].is_finite() || !offset[1].is_finite() {
                        return Err(SessionError::Invalid {
                            reason: "track offset must be finite".into(),
                        });
                    }
                    let mut x_kfs = Vec::new();
                    let mut y_kfs = Vec::new();
                    let mut w_kfs = Vec::new();
                    let mut h_kfs = Vec::new();
                    let mut r_kfs = Vec::new();

                    match track {
                        PointTrackSource::Single(curve) => {
                            if curve.samples.is_empty() {
                                return Err(SessionError::Invalid {
                                    reason: "point track has no samples".into(),
                                });
                            }
                            let [rx, ry] = curve.reference_position;
                            if !rx.is_finite() || !ry.is_finite() {
                                return Err(SessionError::Invalid {
                                    reason: "track reference position must be finite".into(),
                                });
                            }
                            for s in &curve.samples {
                                if !s.position[0].is_finite() || !s.position[1].is_finite() {
                                    return Err(SessionError::Invalid {
                                        reason: "track sample position must be finite".into(),
                                    });
                                }
                                min_frame = min_frame.min(s.frame);
                                max_frame = max_frame.max(s.frame);
                                let lf = to_local_frame(s.frame, item_from, *timeline_frames);
                                if *apply_position {
                                    let dx = s.position[0] - rx + offset[0];
                                    let dy = s.position[1] - ry + offset[1];
                                    x_kfs.push(UnifiedKeyframe::scalar(
                                        lf,
                                        base.x + dx,
                                        Easing::Linear,
                                        None,
                                    ));
                                    y_kfs.push(UnifiedKeyframe::scalar(
                                        lf,
                                        base.y + dy,
                                        Easing::Linear,
                                        None,
                                    ));
                                }
                            }
                        }
                        PointTrackSource::TwoPoint(curve) => {
                            if curve.samples.is_empty() {
                                return Err(SessionError::Invalid {
                                    reason: "two-point track has no samples".into(),
                                });
                            }
                            for s in &curve.samples {
                                if !s.translation[0].is_finite()
                                    || !s.translation[1].is_finite()
                                    || !s.scale.is_finite()
                                    || !s.rotation_deg.is_finite()
                                {
                                    return Err(SessionError::Invalid {
                                        reason: "two-point track sample must be finite".into(),
                                    });
                                }
                                min_frame = min_frame.min(s.frame);
                                max_frame = max_frame.max(s.frame);
                                let lf = to_local_frame(s.frame, item_from, *timeline_frames);
                                if *apply_position {
                                    x_kfs.push(UnifiedKeyframe::scalar(
                                        lf,
                                        base.x + s.translation[0] + offset[0],
                                        Easing::Linear,
                                        None,
                                    ));
                                    y_kfs.push(UnifiedKeyframe::scalar(
                                        lf,
                                        base.y + s.translation[1] + offset[1],
                                        Easing::Linear,
                                        None,
                                    ));
                                }
                                if *apply_scale {
                                    w_kfs.push(UnifiedKeyframe::scalar(
                                        lf,
                                        (base.width * s.scale).max(1.0),
                                        Easing::Linear,
                                        None,
                                    ));
                                    h_kfs.push(UnifiedKeyframe::scalar(
                                        lf,
                                        (base.height * s.scale).max(1.0),
                                        Easing::Linear,
                                        None,
                                    ));
                                }
                                if *apply_rotation {
                                    r_kfs.push(UnifiedKeyframe::scalar(
                                        lf,
                                        base.rotation + s.rotation_deg,
                                        Easing::Linear,
                                        None,
                                    ));
                                }
                            }
                        }
                    }

                    if !x_kfs.is_empty() {
                        staged_lanes.push((PropertyId::X, x_kfs));
                    }
                    if !y_kfs.is_empty() {
                        staged_lanes.push((PropertyId::Y, y_kfs));
                    }
                    if !w_kfs.is_empty() {
                        staged_lanes.push((PropertyId::Width, w_kfs));
                    }
                    if !h_kfs.is_empty() {
                        staged_lanes.push((PropertyId::Height, h_kfs));
                    }
                    if !r_kfs.is_empty() {
                        staged_lanes.push((PropertyId::Rotation, r_kfs));
                    }
                }
                PointTrackBindTarget::Stabilize {
                    stabilize_position,
                    stabilize_scale,
                    stabilize_rotation,
                } => {
                    let stab = match track {
                        PointTrackSource::Single(c) => c.stabilize_translation(),
                        PointTrackSource::TwoPoint(c) => c.stabilize_samples(),
                    };
                    if stab.is_empty() {
                        return Err(SessionError::Invalid {
                            reason: "stabilize track has no samples".into(),
                        });
                    }
                    let mut x_kfs = Vec::new();
                    let mut y_kfs = Vec::new();
                    let mut w_kfs = Vec::new();
                    let mut h_kfs = Vec::new();
                    let mut r_kfs = Vec::new();
                    for s in &stab {
                        if !s.dx.is_finite()
                            || !s.dy.is_finite()
                            || !s.scale.is_finite()
                            || !s.rotation_deg.is_finite()
                        {
                            return Err(SessionError::Invalid {
                                reason: "stabilize track sample must be finite".into(),
                            });
                        }
                        min_frame = min_frame.min(s.frame);
                        max_frame = max_frame.max(s.frame);
                        let lf = to_local_frame(s.frame, item_from, *timeline_frames);
                        if *stabilize_position {
                            x_kfs.push(UnifiedKeyframe::scalar(
                                lf,
                                base.x + s.dx,
                                Easing::Linear,
                                None,
                            ));
                            y_kfs.push(UnifiedKeyframe::scalar(
                                lf,
                                base.y + s.dy,
                                Easing::Linear,
                                None,
                            ));
                        }
                        if *stabilize_scale {
                            w_kfs.push(UnifiedKeyframe::scalar(
                                lf,
                                (base.width * s.scale).max(1.0),
                                Easing::Linear,
                                None,
                            ));
                            h_kfs.push(UnifiedKeyframe::scalar(
                                lf,
                                (base.height * s.scale).max(1.0),
                                Easing::Linear,
                                None,
                            ));
                        }
                        if *stabilize_rotation {
                            r_kfs.push(UnifiedKeyframe::scalar(
                                lf,
                                base.rotation + s.rotation_deg,
                                Easing::Linear,
                                None,
                            ));
                        }
                    }
                    if !x_kfs.is_empty() {
                        staged_lanes.push((PropertyId::X, x_kfs));
                    }
                    if !y_kfs.is_empty() {
                        staged_lanes.push((PropertyId::Y, y_kfs));
                    }
                    if !w_kfs.is_empty() {
                        staged_lanes.push((PropertyId::Width, w_kfs));
                    }
                    if !h_kfs.is_empty() {
                        staged_lanes.push((PropertyId::Height, h_kfs));
                    }
                    if !r_kfs.is_empty() {
                        staged_lanes.push((PropertyId::Rotation, r_kfs));
                    }
                }
                PointTrackBindTarget::EffectPoint {
                    gpu_effect_type,
                    effect_id,
                    param_x,
                    param_y,
                    normalize_width,
                    normalize_height,
                } => {
                    if gpu_effect_type.is_empty()
                        || effect_id.is_empty()
                        || param_x.is_empty()
                        || param_y.is_empty()
                    {
                        return Err(SessionError::Invalid {
                            reason: "effect point target requires non-empty effect type, id, and param keys".into(),
                        });
                    }
                    let sx = normalize_width
                        .filter(|w| w.is_finite() && *w > 1e-6)
                        .map_or(1.0, |w| 1.0 / w);
                    let sy = normalize_height
                        .filter(|h| h.is_finite() && *h > 1e-6)
                        .map_or(1.0, |h| 1.0 / h);
                    let mut x_kfs = Vec::new();
                    let mut y_kfs = Vec::new();
                    let points: Vec<(i64, [f64; 2])> = match track {
                        PointTrackSource::Single(c) => {
                            c.samples.iter().map(|s| (s.frame, s.position)).collect()
                        }
                        PointTrackSource::TwoPoint(c) => c
                            .samples
                            .iter()
                            .map(|s| {
                                (
                                    s.frame,
                                    [
                                        0.5 * (s.point_a.position[0] + s.point_b.position[0]),
                                        0.5 * (s.point_a.position[1] + s.point_b.position[1]),
                                    ],
                                )
                            })
                            .collect(),
                    };
                    if points.is_empty() {
                        return Err(SessionError::Invalid {
                            reason: "effect point track has no samples".into(),
                        });
                    }
                    for (frame, pos) in points {
                        if !pos[0].is_finite() || !pos[1].is_finite() {
                            return Err(SessionError::Invalid {
                                reason: "effect point track sample must be finite".into(),
                            });
                        }
                        min_frame = min_frame.min(frame);
                        max_frame = max_frame.max(frame);
                        let lf = to_local_frame(frame, item_from, *timeline_frames);
                        x_kfs.push(UnifiedKeyframe::scalar(
                            lf,
                            pos[0] * sx,
                            Easing::Linear,
                            None,
                        ));
                        y_kfs.push(UnifiedKeyframe::scalar(
                            lf,
                            pos[1] * sy,
                            Easing::Linear,
                            None,
                        ));
                    }
                    staged_lanes.push((
                        PropertyId::Effect {
                            gpu_effect_type: gpu_effect_type.clone(),
                            effect_id: effect_id.clone(),
                            param_key: param_x.clone(),
                        },
                        x_kfs,
                    ));
                    staged_lanes.push((
                        PropertyId::Effect {
                            gpu_effect_type: gpu_effect_type.clone(),
                            effect_id: effect_id.clone(),
                            param_key: param_y.clone(),
                        },
                        y_kfs,
                    ));
                }
            }

            if !staged_lanes.is_empty() {
                let entry = tl.keyframes.entry(item_id.clone()).or_default();
                for (prop_id, kfs) in staged_lanes {
                    upsert_lane(entry, prop_id, kfs);
                }
            }

            delta.changes.push(ChangeKind::Keyframes);
            delta.affected_item_ids.push(item_id.clone());
            if min_frame <= max_frame {
                delta.affected_frame_ranges.push((min_frame, max_frame));
            }
            Ok(InverseOp::RestoreTrackBinding(Box::new(
                TrackBindingSnapshot {
                    composition_id: composition_id.clone(),
                    item_id: item_id.clone(),
                    old_keyframes,
                    old_pin: None,
                    old_mask_shape: None,
                },
            )))
        }

        Command::ApplyPlanarTrack {
            composition_id,
            item_id,
            curve,
            rect_origin,
            rect_size,
            timeline_frames,
        } => apply_planar_track(
            project,
            composition_id,
            item_id,
            curve,
            *rect_origin,
            *rect_size,
            *timeline_frames,
            delta,
        ),

        Command::ApplyMaskTrack {
            composition_id,
            item_id,
            curve,
            timeline_frames,
        } => apply_mask_track(
            project,
            composition_id,
            item_id,
            curve,
            *timeline_frames,
            delta,
        ),

        _ => Err(SessionError::Invalid {
            reason: "unsupported tracking command".into(),
        }),
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_planar_track(
    project: &mut Project,
    composition_id: &Option<String>,
    item_id: &str,
    curve: &PlanarTrackCurve,
    rect_origin: Option<[f64; 2]>,
    rect_size: Option<[f64; 2]>,
    timeline_frames: bool,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    if curve.samples.is_empty() {
        return Err(SessionError::Invalid {
            reason: "planar track has no samples".into(),
        });
    }
    let canvas = composition_canvas(project, composition_id.as_deref())?;
    let tl = timeline_mut(project, composition_id.as_deref())?;
    let layer_idx = tl
        .layers
        .iter()
        .position(|l| l.id == item_id)
        .ok_or_else(|| SessionError::NotFound {
            what: format!("layer `{item_id}`"),
        })?;

    let item_from = tl.layers[layer_idx].from;
    let resolved = resolve_transform(
        tl.layers[layer_idx].transform.as_ref(),
        canvas,
        tl.layers[layer_idx].source_size,
    );
    let origin = rect_origin.unwrap_or([
        canvas.0 * 0.5 + resolved.x - resolved.width * 0.5,
        canvas.1 * 0.5 + resolved.y - resolved.height * 0.5,
    ]);
    let size = rect_size.unwrap_or([resolved.width, resolved.height]);

    let old_pin = tl.layers[layer_idx].pin;
    let old_keyframes = tl.keyframes.get(item_id).cloned();

    let ref_sample = curve
        .samples
        .iter()
        .find(|s| s.frame == curve.reference_frame)
        .unwrap_or(&curve.samples[0]);
    let ref_pin = corner_pin_from_quad(&ref_sample.quad, origin, size);

    let mut tl_kfs = Vec::with_capacity(curve.samples.len());
    let mut tr_kfs = Vec::with_capacity(curve.samples.len());
    let mut br_kfs = Vec::with_capacity(curve.samples.len());
    let mut bl_kfs = Vec::with_capacity(curve.samples.len());

    let mut min_frame = i64::MAX;
    let mut max_frame = i64::MIN;
    for sample in &curve.samples {
        for corner in &sample.quad {
            if !corner[0].is_finite() || !corner[1].is_finite() {
                return Err(SessionError::Invalid {
                    reason: "planar track corner coordinates must be finite".into(),
                });
            }
        }
        min_frame = min_frame.min(sample.frame);
        max_frame = max_frame.max(sample.frame);
        let lf = to_local_frame(sample.frame, item_from, timeline_frames);
        let pin = corner_pin_from_quad(&sample.quad, origin, size);
        tl_kfs.push(UnifiedKeyframe::vec2(
            lf,
            pin.top_left,
            Easing::Linear,
            None,
            None,
            None,
            None,
        ));
        tr_kfs.push(UnifiedKeyframe::vec2(
            lf,
            pin.top_right,
            Easing::Linear,
            None,
            None,
            None,
            None,
        ));
        br_kfs.push(UnifiedKeyframe::vec2(
            lf,
            pin.bottom_right,
            Easing::Linear,
            None,
            None,
            None,
            None,
        ));
        bl_kfs.push(UnifiedKeyframe::vec2(
            lf,
            pin.bottom_left,
            Easing::Linear,
            None,
            None,
            None,
            None,
        ));
    }

    tl.layers[layer_idx].pin = Some(ref_pin);

    let entry = tl.keyframes.entry(item_id.to_owned()).or_default();
    upsert_point_control(
        entry,
        CORNER_PIN_TOP_LEFT_CONTROL,
        "Corner Pin Top Left",
        ref_pin.top_left,
    );
    upsert_point_control(
        entry,
        CORNER_PIN_TOP_RIGHT_CONTROL,
        "Corner Pin Top Right",
        ref_pin.top_right,
    );
    upsert_point_control(
        entry,
        CORNER_PIN_BOTTOM_RIGHT_CONTROL,
        "Corner Pin Bottom Right",
        ref_pin.bottom_right,
    );
    upsert_point_control(
        entry,
        CORNER_PIN_BOTTOM_LEFT_CONTROL,
        "Corner Pin Bottom Left",
        ref_pin.bottom_left,
    );

    let ctrl_id = |id: &str| PropertyId::ExpressionControl {
        kind: ExpressionControlKind::Point,
        control_id: id.to_owned(),
    };
    upsert_lane(entry, ctrl_id(CORNER_PIN_TOP_LEFT_CONTROL), tl_kfs);
    upsert_lane(entry, ctrl_id(CORNER_PIN_TOP_RIGHT_CONTROL), tr_kfs);
    upsert_lane(entry, ctrl_id(CORNER_PIN_BOTTOM_RIGHT_CONTROL), br_kfs);
    upsert_lane(entry, ctrl_id(CORNER_PIN_BOTTOM_LEFT_CONTROL), bl_kfs);

    delta.changes.push(ChangeKind::Transforms);
    delta.changes.push(ChangeKind::Keyframes);
    delta.affected_item_ids.push(item_id.to_owned());
    if min_frame <= max_frame {
        delta.affected_frame_ranges.push((min_frame, max_frame));
    }
    Ok(InverseOp::RestoreTrackBinding(Box::new(
        TrackBindingSnapshot {
            composition_id: composition_id.clone(),
            item_id: item_id.to_owned(),
            old_keyframes,
            old_pin: Some(old_pin),
            old_mask_shape: None,
        },
    )))
}

fn apply_mask_track(
    project: &mut Project,
    composition_id: &Option<String>,
    item_id: &str,
    curve: &MaskTrackCurve,
    timeline_frames: bool,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    if curve.samples.is_empty() {
        return Err(SessionError::Invalid {
            reason: "mask track has no samples".into(),
        });
    }
    let tl = timeline_mut(project, composition_id.as_deref())?;
    let mask_idx = tl
        .masks
        .iter()
        .position(|m| m.id == item_id)
        .ok_or_else(|| SessionError::NotFound {
            what: format!("mask `{item_id}`"),
        })?;
    let item_from = tl.masks[mask_idx].from;
    let old_mask_shape = tl.masks[mask_idx].shape.clone();
    let old_keyframes = tl.keyframes.get(item_id).cloned();

    let ref_sample = curve
        .samples
        .iter()
        .find(|s| s.frame == curve.reference_frame)
        .unwrap_or(&curve.samples[0]);
    if ref_sample.vertices.len() < 3 {
        return Err(SessionError::Invalid {
            reason: "mask track polygon must have at least 3 vertices".into(),
        });
    }
    let ref_verts: Vec<PathVertex> = ref_sample
        .vertices
        .iter()
        .copied()
        .map(Into::into)
        .collect();

    let mut path_kfs = Vec::with_capacity(curve.samples.len());
    let mut min_frame = i64::MAX;
    let mut max_frame = i64::MIN;
    for sample in &curve.samples {
        if sample.vertices.len() < 3 {
            return Err(SessionError::Invalid {
                reason: "every mask track sample must have at least 3 vertices".into(),
            });
        }
        let mut verts = Vec::with_capacity(sample.vertices.len());
        for v in &sample.vertices {
            if !v.position[0].is_finite()
                || !v.position[1].is_finite()
                || !v.in_handle[0].is_finite()
                || !v.in_handle[1].is_finite()
                || !v.out_handle[0].is_finite()
                || !v.out_handle[1].is_finite()
            {
                return Err(SessionError::Invalid {
                    reason: "mask track vertex coordinates must be finite".into(),
                });
            }
            verts.push(PathVertex::from(*v));
        }
        min_frame = min_frame.min(sample.frame);
        max_frame = max_frame.max(sample.frame);
        let lf = to_local_frame(sample.frame, item_from, timeline_frames);
        path_kfs.push(UnifiedKeyframe {
            id: None,
            frame: lf,
            value: PropertyValue::Path(verts),
            easing: Easing::Linear,
            config: None,
            ease_in: None,
            ease_out: None,
            spatial: None,
            source: None,
        });
    }

    tl.masks[mask_idx].shape = MaskShapeKind::Path(ref_verts);

    let entry = tl.keyframes.entry(item_id.to_owned()).or_default();
    upsert_lane(entry, PropertyId::MaskPath, path_kfs);

    delta.changes.push(ChangeKind::Keyframes);
    delta.changes.push(ChangeKind::Effects);
    delta.affected_item_ids.push(item_id.to_owned());
    if min_frame <= max_frame {
        delta.affected_frame_ranges.push((min_frame, max_frame));
    }
    Ok(InverseOp::RestoreTrackBinding(Box::new(
        TrackBindingSnapshot {
            composition_id: composition_id.clone(),
            item_id: item_id.to_owned(),
            old_keyframes,
            old_pin: None,
            old_mask_shape: Some(old_mask_shape),
        },
    )))
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    let InverseOp::RestoreTrackBinding(snap) = inv else {
        return Err(SessionError::Invalid {
            reason: "unsupported tracking inverse op".into(),
        });
    };
    let tl = timeline_mut(project, snap.composition_id.as_deref())?;
    match &snap.old_keyframes {
        Some(kf) => {
            tl.keyframes.insert(snap.item_id.clone(), kf.clone());
        }
        None => {
            tl.keyframes.remove(&snap.item_id);
        }
    }
    let mut changes = vec![ChangeKind::Keyframes];
    if let Some(old_pin) = snap.old_pin
        && let Some(layer) = tl.layers.iter_mut().find(|l| l.id == snap.item_id)
    {
        layer.pin = old_pin;
        changes.push(ChangeKind::Transforms);
    }
    if let Some(old_shape) = &snap.old_mask_shape
        && let Some(mask) = tl.masks.iter_mut().find(|m| m.id == snap.item_id)
    {
        mask.shape = old_shape.clone();
        changes.push(ChangeKind::Effects);
    }
    Ok(SessionDelta {
        revision: 0,
        command: delta_command.to_owned(),
        composition_id: snap.composition_id.clone(),
        changes,
        affected_item_ids: vec![snap.item_id.clone()],
        affected_frame_ranges: Vec::new(),
        transition_breakages: Vec::new(),
        split_origins: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::COMMAND_CATALOG;
    use crate::session::Session;
    use crate::track::{
        IDENTITY_HOMOGRAPHY, MaskTrackSample, PlanarTrackSample, TrackPathVertex, TrackPointSample,
    };

    fn sample_project_json() -> &'static str {
        r##"{
            "schemaVersion": "2.1",
            "metadata": {"width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000"},
            "media": {"m1": "/tmp/sample.png"},
            "timeline": {
                "tracks": [{"id": "t1", "name": "V1", "kind": "video", "height": 80, "order": 0, "visible": true, "solo": false, "muted": false, "volume": 0, "items": []}],
                "items": [
                    {"id": "clip1", "type": "image", "trackId": "t1", "from": 10, "durationInFrames": 90, "mediaId": "m1",
                     "transform": {"x": 0, "y": 0, "width": 640, "height": 360, "rotation": 0}},
                    {"id": "mask1", "type": "shape", "isMask": true, "trackId": "t1", "from": 10, "durationInFrames": 90,
                     "transform": {"x": 0, "y": 0, "width": 1280, "height": 720},
                     "shapeType": "path", "pathVertices": [
                        {"position": [0.2, 0.2], "inHandle": [0, 0], "outHandle": [0, 0]},
                        {"position": [0.8, 0.2], "inHandle": [0, 0], "outHandle": [0, 0]},
                        {"position": [0.8, 0.8], "inHandle": [0, 0], "outHandle": [0, 0]},
                        {"position": [0.2, 0.8], "inHandle": [0, 0], "outHandle": [0, 0]}
                     ]}
                ],
                "keyframes": [],
                "transitions": []
            }
        }"##
    }

    #[test]
    fn tracking_commands_are_in_catalog() {
        for name in ["applyPointTrack", "applyPlanarTrack", "applyMaskTrack"] {
            assert!(
                COMMAND_CATALOG.iter().any(|m| m.name == name),
                "missing catalog entry `{name}`"
            );
        }
    }

    #[test]
    fn point_track_and_stabilize_atomic_undo_redo_roundtrip() {
        let mut session = Session::from_json(sample_project_json(), 1).unwrap();
        let before = session.project().clone();

        let curve = PointTrackCurve {
            reference_frame: 10,
            reference_position: [500.0, 300.0],
            samples: vec![
                TrackPointSample {
                    frame: 10,
                    position: [500.0, 300.0],
                    confidence: 1.0,
                    occluded: false,
                },
                TrackPointSample {
                    frame: 20,
                    position: [530.0, 285.0],
                    confidence: 0.96,
                    occluded: false,
                },
            ],
        };

        let delta = session
            .apply(
                Command::ApplyPointTrack {
                    composition_id: None,
                    item_id: "clip1".into(),
                    target: PointTrackBindTarget::Transform {
                        apply_position: true,
                        apply_scale: false,
                        apply_rotation: false,
                        offset: [5.0, -2.0],
                    },
                    track: PointTrackSource::Single(curve.clone()),
                    timeline_frames: true,
                },
                Some(1),
            )
            .unwrap();
        assert_eq!(delta.command, "applyPointTrack");
        let kfs = session.project().timeline.keyframes("clip1").unwrap();
        assert_eq!(kfs.lane(&PropertyId::X).len(), 2);
        assert_eq!(kfs.lane(&PropertyId::X)[0].frame, 0.0);
        assert_eq!(kfs.lane(&PropertyId::X)[1].frame, 10.0);
        assert_eq!(kfs.lane(&PropertyId::X)[1].value.as_scalar(), Some(35.0));
        assert_eq!(kfs.lane(&PropertyId::Y)[1].value.as_scalar(), Some(-17.0));

        let after_apply = session.project().clone();
        session.undo(None).unwrap();
        assert_eq!(session.project(), &before);
        session.redo(None).unwrap();
        assert_eq!(session.project(), &after_apply);

        // Stabilize inversion
        session
            .apply(
                Command::ApplyPointTrack {
                    composition_id: None,
                    item_id: "clip1".into(),
                    target: PointTrackBindTarget::Stabilize {
                        stabilize_position: true,
                        stabilize_scale: false,
                        stabilize_rotation: false,
                    },
                    track: PointTrackSource::Single(curve),
                    timeline_frames: true,
                },
                None,
            )
            .unwrap();
        let kfs2 = session.project().timeline.keyframes("clip1").unwrap();
        assert_eq!(kfs2.lane(&PropertyId::X)[1].value.as_scalar(), Some(-30.0));
        assert_eq!(kfs2.lane(&PropertyId::Y)[1].value.as_scalar(), Some(15.0));
    }

    #[test]
    fn planar_track_and_mask_track_atomic_undo_redo_roundtrip() {
        let mut session = Session::from_json(sample_project_json(), 1).unwrap();
        let before = session.project().clone();

        let q0 = [
            [320.0, 180.0],
            [960.0, 180.0],
            [960.0, 540.0],
            [320.0, 540.0],
        ];
        let q1 = [
            [335.0, 190.0],
            [950.0, 175.0],
            [970.0, 548.0],
            [312.0, 535.0],
        ];
        let planar = PlanarTrackCurve {
            reference_frame: 10,
            reference_quad: q0,
            samples: vec![
                PlanarTrackSample {
                    frame: 10,
                    quad: q0,
                    homography: IDENTITY_HOMOGRAPHY,
                    confidence: 1.0,
                    inlier_ratio: 1.0,
                    occluded: false,
                },
                PlanarTrackSample {
                    frame: 15,
                    quad: q1,
                    homography: IDENTITY_HOMOGRAPHY,
                    confidence: 0.94,
                    inlier_ratio: 0.92,
                    occluded: false,
                },
            ],
        };

        session
            .apply(
                Command::ApplyPlanarTrack {
                    composition_id: None,
                    item_id: "clip1".into(),
                    curve: planar,
                    rect_origin: None,
                    rect_size: None,
                    timeline_frames: true,
                },
                Some(1),
            )
            .unwrap();

        let layer = session
            .project()
            .timeline
            .layers
            .iter()
            .find(|l| l.id == "clip1")
            .unwrap();
        assert!(layer.pin.is_some());
        let kfs = session.project().timeline.keyframes("clip1").unwrap();
        let tl_lane = kfs.lane(&PropertyId::ExpressionControl {
            kind: ExpressionControlKind::Point,
            control_id: CORNER_PIN_TOP_LEFT_CONTROL.into(),
        });
        assert_eq!(tl_lane.len(), 2);
        assert_eq!(tl_lane[1].value.as_vec2(), Some([15.0, 10.0]));

        let after_planar = session.project().clone();
        session.undo(None).unwrap();
        assert_eq!(session.project(), &before);
        session.redo(None).unwrap();
        assert_eq!(session.project(), &after_planar);

        // Mask path tracking bake + exact undo/redo
        let mask_curve = MaskTrackCurve {
            reference_frame: 10,
            width: 1280.0,
            height: 720.0,
            samples: vec![
                MaskTrackSample {
                    frame: 10,
                    vertices: vec![
                        TrackPathVertex {
                            position: [0.2, 0.2],
                            in_handle: [0.0, 0.0],
                            out_handle: [0.0, 0.0],
                        },
                        TrackPathVertex {
                            position: [0.8, 0.2],
                            in_handle: [0.0, 0.0],
                            out_handle: [0.0, 0.0],
                        },
                        TrackPathVertex {
                            position: [0.8, 0.8],
                            in_handle: [0.0, 0.0],
                            out_handle: [0.0, 0.0],
                        },
                    ],
                    homography: IDENTITY_HOMOGRAPHY,
                    confidence: 1.0,
                    occluded: false,
                },
                MaskTrackSample {
                    frame: 20,
                    vertices: vec![
                        TrackPathVertex {
                            position: [0.25, 0.22],
                            in_handle: [0.0, 0.0],
                            out_handle: [0.0, 0.0],
                        },
                        TrackPathVertex {
                            position: [0.85, 0.22],
                            in_handle: [0.0, 0.0],
                            out_handle: [0.0, 0.0],
                        },
                        TrackPathVertex {
                            position: [0.85, 0.82],
                            in_handle: [0.0, 0.0],
                            out_handle: [0.0, 0.0],
                        },
                    ],
                    homography: IDENTITY_HOMOGRAPHY,
                    confidence: 0.95,
                    occluded: false,
                },
            ],
        };

        let before_mask = session.project().clone();
        session
            .apply(
                Command::ApplyMaskTrack {
                    composition_id: None,
                    item_id: "mask1".into(),
                    curve: mask_curve,
                    timeline_frames: true,
                },
                None,
            )
            .unwrap();
        let mkfs = session.project().timeline.keyframes("mask1").unwrap();
        assert_eq!(mkfs.lane(&PropertyId::MaskPath).len(), 2);
        let after_mask = session.project().clone();
        session.undo(None).unwrap();
        assert_eq!(session.project(), &before_mask);
        session.redo(None).unwrap();
        assert_eq!(session.project(), &after_mask);
    }
}
