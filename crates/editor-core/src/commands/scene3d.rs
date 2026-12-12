//! Undoable 2.5D / 3D scene commands (`setLayer3d`, `setTransform3d`, `addCamera`, `updateCamera`, `addNull3d`).

use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError, timeline_mut};
use crate::project::{
    AutoOrientMode, Camera3D, CameraDepthOfField, CameraNodeMode, Content, Layer, Project,
    Transform3D,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Typed partial patch for 3D layer transform properties.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transform3dPatch {
    #[serde(default)]
    pub is_3d: Option<bool>,
    #[serde(default)]
    pub position: Option<[f64; 3]>,
    #[serde(default)]
    pub scale: Option<[f64; 3]>,
    #[serde(default)]
    pub anchor: Option<[f64; 3]>,
    #[serde(default)]
    pub rotation: Option<[f64; 3]>,
    #[serde(default)]
    pub orientation: Option<[f64; 3]>,
    #[serde(default)]
    pub collapse_transformations: Option<bool>,
}

/// Typed partial patch for thin-lens Depth-of-Field parameters on a 3D camera.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraDofPatch {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub focus_distance: Option<f64>,
    #[serde(default)]
    pub aperture: Option<f64>,
    #[serde(default)]
    pub blur_level: Option<f64>,
    #[serde(default)]
    pub f_stop: Option<f64>,
}

/// Typed partial patch for [`Camera3D`] properties (`updateCamera`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Camera3dPatch {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub from: Option<i64>,
    #[serde(default)]
    pub duration_in_frames: Option<i64>,
    #[serde(default)]
    pub position: Option<[f64; 3]>,
    #[serde(default)]
    pub point_of_interest: Option<[f64; 3]>,
    #[serde(default)]
    pub orientation: Option<[f64; 3]>,
    #[serde(default)]
    pub rotation: Option<[f64; 3]>,
    #[serde(default)]
    pub focal_length_mm: Option<f64>,
    #[serde(default)]
    pub film_size_mm: Option<f64>,
    #[serde(default)]
    pub zoom_px: Option<f64>,
    #[serde(default)]
    pub near_plane: Option<f64>,
    #[serde(default)]
    pub far_plane: Option<f64>,
    #[serde(default)]
    pub dof: Option<CameraDofPatch>,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// Snapshot used to undo `setLayer3d`, `setTransform3d`, `addCamera`, `updateCamera`, and `addNull3d`.
#[derive(Clone, Debug)]
pub(crate) enum Scene3dUndo {
    Layer3d {
        composition_id: Option<String>,
        item_id: String,
        old_transform_3d: Transform3D,
        old_collapse: bool,
    },
    RemoveAddedCamera {
        composition_id: Option<String>,
        camera_id: String,
        old_last_end: i64,
    },
    RestoreCamera {
        composition_id: Option<String>,
        camera: Box<Camera3D>,
        old_last_end: i64,
    },
    RemoveAddedNull3d {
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

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    match cmd {
        Command::SetLayer3d {
            composition_id,
            item_id,
            is_3d,
            collapse_transformations,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            let old_transform_3d = layer.transform_3d;
            let old_collapse = layer.collapse_transformations;
            layer.transform_3d.is_3d = *is_3d;
            if let Some(collapse) = collapse_transformations {
                layer.collapse_transformations = *collapse;
            }
            delta.changes.push(ChangeKind::Transforms);
            delta.affected_item_ids.push(item_id.clone());
            delta
                .affected_frame_ranges
                .push((layer.from, layer.from + layer.duration_in_frames));
            Ok(InverseOp::RestoreScene3d(Box::new(Scene3dUndo::Layer3d {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_transform_3d,
                old_collapse,
            })))
        }
        Command::SetTransform3d {
            composition_id,
            item_id,
            patch,
        } => {
            if let Some(v) = patch.position {
                check_vec3_finite(v, "position")?;
            }
            if let Some(v) = patch.scale {
                check_vec3_finite(v, "scale")?;
            }
            if let Some(v) = patch.anchor {
                check_vec3_finite(v, "anchor")?;
            }
            if let Some(v) = patch.rotation {
                check_vec3_finite(v, "rotation")?;
            }
            if let Some(v) = patch.orientation {
                check_vec3_finite(v, "orientation")?;
            }
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            let old_transform_3d = layer.transform_3d;
            let old_collapse = layer.collapse_transformations;
            if let Some(is_3d) = patch.is_3d {
                layer.transform_3d.is_3d = is_3d;
            }
            if let Some(position) = patch.position {
                layer.transform_3d.position = position;
            }
            if let Some(scale) = patch.scale {
                layer.transform_3d.scale = scale;
            }
            if let Some(anchor) = patch.anchor {
                layer.transform_3d.anchor = anchor;
            }
            if let Some(rotation) = patch.rotation {
                layer.transform_3d.rotation = rotation;
            }
            if let Some(orientation) = patch.orientation {
                layer.transform_3d.orientation = orientation;
            }
            if let Some(collapse) = patch.collapse_transformations {
                layer.collapse_transformations = collapse;
            }
            delta.changes.push(ChangeKind::Transforms);
            delta.affected_item_ids.push(item_id.clone());
            delta
                .affected_frame_ranges
                .push((layer.from, layer.from + layer.duration_in_frames));
            Ok(InverseOp::RestoreScene3d(Box::new(Scene3dUndo::Layer3d {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_transform_3d,
                old_collapse,
            })))
        }
        Command::AddCamera {
            composition_id,
            id,
            name,
            track_id,
            from,
            duration_in_frames,
            mode,
            position,
            point_of_interest,
            focal_length_mm,
            dof,
        } => {
            if id.is_empty() {
                return Err(SessionError::Invalid {
                    reason: "camera `id` must be non-empty".into(),
                });
            }
            if *duration_in_frames < 1 {
                return Err(SessionError::Invalid {
                    reason: "camera `durationInFrames` must be >= 1".into(),
                });
            }
            if let Some(p) = position {
                check_vec3_finite(*p, "position")?;
            }
            if let Some(poi) = point_of_interest {
                check_vec3_finite(*poi, "pointOfInterest")?;
            }
            let canvas_width = match composition_id.as_deref() {
                None => f64::from(project.width),
                Some(cid) => project
                    .compositions
                    .get(cid)
                    .map(|c| c.width)
                    .ok_or_else(|| SessionError::NotFound {
                        what: format!("composition `{cid}`"),
                    })?,
            };
            let parsed_mode = match mode.as_deref() {
                None => CameraNodeMode::TwoNode,
                Some(s) => CameraNodeMode::from_str_id(s).ok_or_else(|| SessionError::Invalid {
                    reason: format!("unknown camera mode `{s}`"),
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
            let mut cam = Camera3D::with_defaults(
                id.clone(),
                track,
                *from,
                *duration_in_frames,
                canvas_width,
            );
            if let Some(n) = name {
                cam.name = n.clone();
            }
            cam.mode = parsed_mode;
            if let Some(p) = position {
                cam.position = *p;
            }
            if let Some(poi) = point_of_interest {
                cam.point_of_interest = *poi;
            }
            if let Some(fl) = focal_length_mm {
                if !fl.is_finite() || *fl <= 0.0 {
                    return Err(SessionError::Invalid {
                        reason: "`focalLengthMm` must be finite and > 0".into(),
                    });
                }
                cam.focal_length_mm = *fl;
            }
            if let Some(dof_patch) = dof {
                apply_dof_patch(&mut cam.dof, dof_patch)?;
            }
            tl.last_end = tl.last_end.max(cam.from + cam.duration_in_frames);
            tl.cameras.push(cam);
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(id.clone());
            delta
                .affected_frame_ranges
                .push((*from, *from + *duration_in_frames));
            Ok(InverseOp::RestoreScene3d(Box::new(
                Scene3dUndo::RemoveAddedCamera {
                    composition_id: composition_id.clone(),
                    camera_id: id.clone(),
                    old_last_end,
                },
            )))
        }
        Command::UpdateCamera {
            composition_id,
            camera_id,
            patch,
        } => {
            if let Some(v) = patch.position {
                check_vec3_finite(v, "position")?;
            }
            if let Some(v) = patch.point_of_interest {
                check_vec3_finite(v, "pointOfInterest")?;
            }
            if let Some(v) = patch.orientation {
                check_vec3_finite(v, "orientation")?;
            }
            if let Some(v) = patch.rotation {
                check_vec3_finite(v, "rotation")?;
            }
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old_last_end = tl.last_end;
            let cam = tl
                .cameras
                .iter_mut()
                .find(|c| c.id == *camera_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("camera `{camera_id}`"),
                })?;
            let old_camera = cam.clone();
            let mut next = old_camera.clone();
            if let Some(name) = &patch.name {
                next.name = name.clone();
            }
            if let Some(mode_str) = &patch.mode {
                next.mode =
                    CameraNodeMode::from_str_id(mode_str).ok_or_else(|| SessionError::Invalid {
                        reason: format!("unknown camera mode `{mode_str}`"),
                    })?;
            }
            if let Some(from) = patch.from {
                next.from = from;
            }
            if let Some(dur) = patch.duration_in_frames {
                if dur < 1 {
                    return Err(SessionError::Invalid {
                        reason: "camera `durationInFrames` must be >= 1".into(),
                    });
                }
                next.duration_in_frames = dur;
            }
            if let Some(pos) = patch.position {
                next.position = pos;
            }
            if let Some(poi) = patch.point_of_interest {
                next.point_of_interest = poi;
            }
            if let Some(orient) = patch.orientation {
                next.orientation = orient;
            }
            if let Some(rot) = patch.rotation {
                next.rotation = rot;
            }
            if let Some(fl) = patch.focal_length_mm {
                if !fl.is_finite() || fl <= 0.0 {
                    return Err(SessionError::Invalid {
                        reason: "`focalLengthMm` must be finite and > 0".into(),
                    });
                }
                next.focal_length_mm = fl;
            }
            if let Some(fs) = patch.film_size_mm {
                if !fs.is_finite() || fs <= 0.0 {
                    return Err(SessionError::Invalid {
                        reason: "`filmSizeMm` must be finite and > 0".into(),
                    });
                }
                next.film_size_mm = fs;
            }
            if let Some(z) = patch.zoom_px {
                if !z.is_finite() || z <= 0.0 {
                    return Err(SessionError::Invalid {
                        reason: "`zoomPx` must be finite and > 0".into(),
                    });
                }
                next.zoom_px = Some(z);
            }
            if let Some(near) = patch.near_plane {
                if !near.is_finite() || near <= 0.0 {
                    return Err(SessionError::Invalid {
                        reason: "`nearPlane` must be finite and > 0".into(),
                    });
                }
                next.near_plane = near;
            }
            if let Some(far) = patch.far_plane {
                if !far.is_finite() || far <= next.near_plane {
                    return Err(SessionError::Invalid {
                        reason: "`farPlane` must be greater than `nearPlane`".into(),
                    });
                }
                next.far_plane = far;
            }
            if let Some(dof_patch) = &patch.dof {
                apply_dof_patch(&mut next.dof, dof_patch)?;
            }
            if let Some(parent_id) = &patch.parent_id {
                next.parent_id = (!parent_id.is_empty()).then(|| parent_id.clone());
            }
            if let Some(enabled) = patch.enabled {
                next.enabled = enabled;
            }
            *cam = next;
            let span = (cam.from, cam.from + cam.duration_in_frames);
            super::timeline::recompute_timeline_derived(tl);
            delta.changes.push(ChangeKind::Transforms);
            delta.affected_item_ids.push(camera_id.clone());
            delta.affected_frame_ranges.push(span);
            Ok(InverseOp::RestoreScene3d(Box::new(
                Scene3dUndo::RestoreCamera {
                    composition_id: composition_id.clone(),
                    camera: Box::new(old_camera),
                    old_last_end,
                },
            )))
        }
        Command::AddNull3d {
            composition_id,
            id,
            track_id,
            from,
            duration_in_frames,
            position,
            rotation,
            scale,
        } => {
            if id.is_empty() {
                return Err(SessionError::Invalid {
                    reason: "3D null `id` must be non-empty".into(),
                });
            }
            if *duration_in_frames < 1 {
                return Err(SessionError::Invalid {
                    reason: "3D null `durationInFrames` must be >= 1".into(),
                });
            }
            if let Some(p) = position {
                check_vec3_finite(*p, "position")?;
            }
            if let Some(r) = rotation {
                check_vec3_finite(*r, "rotation")?;
            }
            if let Some(s) = scale {
                check_vec3_finite(*s, "scale")?;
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
            if let Some(s) = scale {
                t3.scale = *s;
            }
            tl.layers.push(Layer {
                id: id.clone(),
                track_id: track_id.clone(),
                from: *from,
                duration_in_frames: *duration_in_frames,
                content: Content::Null,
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
            Ok(InverseOp::RestoreScene3d(Box::new(
                Scene3dUndo::RemoveAddedNull3d {
                    composition_id: composition_id.clone(),
                    item_id: id.clone(),
                    old_last_end,
                },
            )))
        }
        _ => Err(SessionError::Invalid {
            reason: "unexpected command routed to scene3d executor".into(),
        }),
    }
}

fn apply_dof_patch(
    dof: &mut CameraDepthOfField,
    patch: &CameraDofPatch,
) -> Result<(), SessionError> {
    let mut next = *dof;
    if let Some(enabled) = patch.enabled {
        next.enabled = enabled;
    }
    if let Some(focus_distance) = patch.focus_distance {
        if !focus_distance.is_finite() || focus_distance <= 0.0 {
            return Err(SessionError::Invalid {
                reason: "`dof.focusDistance` must be finite and > 0".into(),
            });
        }
        next.focus_distance = focus_distance;
    }
    if let Some(aperture) = patch.aperture {
        if !aperture.is_finite() || aperture < 0.0 {
            return Err(SessionError::Invalid {
                reason: "`dof.aperture` must be finite and >= 0".into(),
            });
        }
        next.aperture = aperture;
    }
    if let Some(blur_level) = patch.blur_level {
        if !blur_level.is_finite() || blur_level < 0.0 {
            return Err(SessionError::Invalid {
                reason: "`dof.blurLevel` must be finite and >= 0".into(),
            });
        }
        next.blur_level = blur_level;
    }
    if let Some(f_stop) = patch.f_stop {
        if !f_stop.is_finite() || f_stop <= 0.0 {
            return Err(SessionError::Invalid {
                reason: "`dof.fStop` must be finite and > 0".into(),
            });
        }
        next.f_stop = f_stop;
    }
    *dof = next;
    Ok(())
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    let InverseOp::RestoreScene3d(undo) = inv else {
        return Err(SessionError::Invalid {
            reason: "unexpected inverse routed to scene3d".into(),
        });
    };
    match undo.as_ref() {
        Scene3dUndo::Layer3d {
            composition_id,
            item_id,
            old_transform_3d,
            old_collapse,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            layer.transform_3d = *old_transform_3d;
            layer.collapse_transformations = *old_collapse;
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Transforms],
                affected_item_ids: vec![item_id.clone()],
                affected_frame_ranges: vec![(layer.from, layer.from + layer.duration_in_frames)],
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
        Scene3dUndo::RemoveAddedCamera {
            composition_id,
            camera_id,
            old_last_end,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            tl.cameras.retain(|c| c.id != *camera_id);
            tl.keyframes.remove(camera_id);
            tl.last_end = *old_last_end;
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Items],
                affected_item_ids: vec![camera_id.clone()],
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
        Scene3dUndo::RestoreCamera {
            composition_id,
            camera,
            old_last_end,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if let Some(existing) = tl.cameras.iter_mut().find(|c| c.id == camera.id) {
                *existing = (**camera).clone();
            } else {
                tl.cameras.push((**camera).clone());
            }
            tl.last_end = *old_last_end;
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Transforms],
                affected_item_ids: vec![camera.id.clone()],
                affected_frame_ranges: vec![(camera.from, camera.from + camera.duration_in_frames)],
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
        Scene3dUndo::RemoveAddedNull3d {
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
                    "items": [
                        {{"id": "card", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 90, "shapeType": "rectangle"}}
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
    fn scene3d_commands_are_in_catalog_and_undo_cleanly() {
        for name in [
            "setLayer3d",
            "setTransform3d",
            "addCamera",
            "updateCamera",
            "addNull3d",
        ] {
            assert!(
                COMMAND_CATALOG.iter().any(|c| c.name == name),
                "missing `{name}` from COMMAND_CATALOG"
            );
        }

        let mut s = base_session();
        s.apply(
            Command::SetLayer3d {
                composition_id: None,
                item_id: "card".into(),
                is_3d: true,
                collapse_transformations: Some(true),
            },
            None,
        )
        .expect("setLayer3d");
        assert!(
            s.project()
                .timeline
                .layer("card")
                .unwrap()
                .transform_3d
                .is_3d
        );
        assert!(
            s.project()
                .timeline
                .layer("card")
                .unwrap()
                .collapse_transformations
        );

        s.apply(
            Command::SetTransform3d {
                composition_id: None,
                item_id: "card".into(),
                patch: Box::new(Transform3dPatch {
                    position: Some([10.0, 20.0, 300.0]),
                    rotation: Some([15.0, -30.0, 5.0]),
                    ..Default::default()
                }),
            },
            None,
        )
        .expect("setTransform3d");
        assert_eq!(
            s.project()
                .timeline
                .layer("card")
                .unwrap()
                .transform_3d
                .position,
            [10.0, 20.0, 300.0]
        );

        s.apply(
            Command::AddCamera {
                composition_id: None,
                id: "cam-main".into(),
                name: Some("Hero Cam".into()),
                track_id: Some("t0".into()),
                from: 0,
                duration_in_frames: 90,
                mode: Some("twoNode".into()),
                position: Some([0.0, 0.0, -1000.0]),
                point_of_interest: Some([0.0, 0.0, 0.0]),
                focal_length_mm: Some(35.0),
                dof: Some(Box::new(CameraDofPatch {
                    enabled: Some(true),
                    focus_distance: Some(1000.0),
                    aperture: Some(40.0),
                    ..Default::default()
                })),
            },
            None,
        )
        .expect("addCamera");
        assert_eq!(s.project().timeline.cameras().len(), 1);
        assert!(s.project().timeline.cameras()[0].dof.enabled);

        s.apply(
            Command::UpdateCamera {
                composition_id: None,
                camera_id: "cam-main".into(),
                patch: Box::new(Camera3dPatch {
                    mode: Some("oneNode".into()),
                    position: Some([50.0, -20.0, -900.0]),
                    ..Default::default()
                }),
            },
            None,
        )
        .expect("updateCamera");
        assert_eq!(
            s.project().timeline.cameras()[0].mode,
            CameraNodeMode::OneNode
        );

        s.apply(
            Command::AddNull3d {
                composition_id: None,
                id: "rig-null".into(),
                track_id: "t0".into(),
                from: 0,
                duration_in_frames: 90,
                position: Some([0.0, 0.0, 150.0]),
                rotation: Some([0.0, 45.0, 0.0]),
                scale: None,
            },
            None,
        )
        .expect("addNull3d");
        let null_layer = s.project().timeline.layer("rig-null").expect("null3d");
        assert!(matches!(null_layer.content, Content::Null));
        assert!(null_layer.transform_3d.is_3d);

        // Round-trip through 2.1 JSON!
        let serialized = s.project().to_json().expect("serialize");
        let reparsed = Project::parse(&serialized).expect("reparse");
        assert_eq!(reparsed.timeline.cameras(), s.project().timeline.cameras());
        assert_eq!(
            reparsed.timeline.layer("card").unwrap().transform_3d,
            s.project().timeline.layer("card").unwrap().transform_3d
        );
        assert!(
            reparsed
                .timeline
                .layer("card")
                .unwrap()
                .collapse_transformations
        );

        // Undo all 5 commands back to clean baseline.
        for _ in 0..5 {
            s.undo(None).expect("undo");
        }
        assert!(s.project().timeline.cameras().is_empty());
        assert!(s.project().timeline.layer("rig-null").is_none());
        assert!(
            !s.project()
                .timeline
                .layer("card")
                .unwrap()
                .transform_3d
                .is_3d
        );
    }
}
