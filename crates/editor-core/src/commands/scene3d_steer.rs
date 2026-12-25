//! Moving a 3D camera the way an operator does (`steerCamera`), as one undoable step.

use super::keyframes::{put_key, restore_keyframes};
use super::scene3d::Scene3dUndo;
use super::{
    ChangeKind, Command, InverseOp, SessionDelta, SessionError, invalid, parse_property_id,
    timeline_mut,
};
use crate::compose::{Scene, SceneLookups};
use crate::graph::expression_report;
use crate::keyframes::ItemKeyframes;
use crate::project::{Camera3D, Project};
use crate::property_registry::PropertyRegistry;
use crate::scene3d_bounds::{
    ROTATION_DEG_MAX, ROTATION_DEG_MIN, WORLD_COORD_MAX, WORLD_COORD_MIN, check_range,
};
use crate::scene3d_camera::{CameraValues, camera_values};
use crate::scene3d_layout::layer_box;
use crate::scene3d_property::store_camera_value;
use crate::scene3d_steer::CameraRig;
use editor_types::property::{PropertyId, PropertyValue};
use glam::DVec3;
use serde::{Deserialize, Serialize};

/// One axis at a time may stay as it is (`null`).
type Axes = [Option<f64>; 3];

/// A pivot is a world point. Without one it is the point of interest of a two-node camera, or the
/// point in focus on the optical axis of a one-node camera.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum CameraMove {
    /// Goes around the pivot, which stays where it is in the picture. Positive yaw takes the camera
    /// to its right, positive pitch takes it up, as in `CustomCameraOrbit`.
    #[serde(rename_all = "camelCase")]
    Orbit {
        yaw_deg: f64,
        pitch_deg: f64,
        #[serde(default)]
        pivot: Option<[f64; 3]>,
    },
    /// Canvas pixels: what is as far away as the pivot follows the pointer.
    #[serde(rename_all = "camelCase")]
    Pan {
        x: f64,
        y: f64,
        #[serde(default)]
        pivot: Option<[f64; 3]>,
    },
    /// Multiplies the distance to the pivot.
    #[serde(rename_all = "camelCase")]
    Dolly {
        factor: f64,
        #[serde(default)]
        pivot: Option<[f64; 3]>,
    },
    /// Turns in place: positive yaw looks to the right, positive pitch looks up, positive roll leans
    /// the camera to the right.
    #[serde(rename_all = "camelCase")]
    Look {
        yaw_deg: f64,
        pitch_deg: f64,
        #[serde(default)]
        roll_deg: Option<f64>,
    },
    /// Absolute values, in the camera's own space.
    #[serde(rename_all = "camelCase")]
    Place {
        #[serde(default)]
        position: Option<Axes>,
        #[serde(default)]
        rotation: Option<Axes>,
        #[serde(default)]
        point_of_interest: Option<Axes>,
        #[serde(default)]
        zoom_px: Option<f64>,
        #[serde(default)]
        focus_distance: Option<f64>,
        #[serde(default)]
        aperture: Option<f64>,
        #[serde(default)]
        blur_level: Option<f64>,
    },
    /// Turns toward the centre of a layer.
    #[serde(rename_all = "camelCase")]
    Aim { item_id: String },
    /// Turns toward a layer and moves until it fills the picture, with a margin.
    #[serde(rename_all = "camelCase")]
    Frame { item_id: String },
    /// Puts the focus on a layer.
    #[serde(rename_all = "camelCase")]
    Focus { item_id: String },
}

/// The least change of a value that is worth a key: below it there is only rounding.
const CHANGED: f64 = 1e-6;
/// How far from the asked value the camera may be after the write.
const REACHED: f64 = 1e-3;

/// The camera as it was, for undo.
#[derive(Clone, Debug)]
pub(crate) struct Steered {
    composition_id: Option<String>,
    camera: Camera3D,
    keyframes: Option<ItemKeyframes>,
}

/// One value of the camera that has to become another.
struct Change {
    property: PropertyId,
    /// What the camera should have at the frame.
    value: f64,
    /// What to write for that: an expression adds the rest.
    written: f64,
}

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    lookups: SceneLookups<'_>,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let Command::SteerCamera {
        composition_id,
        camera_id,
        frame,
        camera_move,
        keyed,
    } = cmd
    else {
        return Err(invalid("unexpected command routed to steerCamera"));
    };
    let scope = composition_id.as_deref();
    let scene = scene_of(project, scope, lookups)?;
    let camera = scene
        .timeline
        .camera(camera_id)
        .ok_or_else(|| SessionError::NotFound {
            what: format!("camera `{camera_id}`"),
        })?;
    refuse_locked(&scene, &camera.track_id, &format!("camera `{camera_id}`"))?;
    let end = camera.from + camera.duration_in_frames;
    if !(camera.from..end).contains(frame) {
        return Err(invalid(format!(
            "frame {frame} is outside camera `{camera_id}`, which runs from {} to {}",
            camera.from,
            end - 1
        )));
    }
    let rig = CameraRig::at(&scene, camera, *frame).ok_or_else(|| {
        invalid(format!(
            "camera `{camera_id}` cannot move: its parent is scaled to nothing"
        ))
    })?;
    let next = steered(&scene, &rig, camera_id, *frame, camera_move)?;
    let exact = matches!(**camera_move, CameraMove::Place { .. });
    let changes = changes(&scene, camera_id, *frame, &rig.values, &next, exact)?;
    let keyed = keyed_lanes(&rig.values, keyed)?;

    let old = Steered {
        composition_id: composition_id.clone(),
        camera: camera.clone(),
        keyframes: scene.timeline.keyframes.get(camera_id).cloned(),
    };
    let canvas_width = scene.logical.0;
    let tl = timeline_mut(project, scope)?;
    let (mut stored, mut keyframed) = (false, false);
    for change in &changes {
        let has_keys = tl
            .keyframes
            .get(camera_id)
            .is_some_and(|k| !k.lane(&change.property).is_empty());
        if has_keys || keyed.contains(&change.property) {
            put_key(
                tl.keyframes.entry(camera_id.clone()).or_default(),
                change.property.clone(),
                (*frame - old.camera.from) as f64,
                PropertyValue::Scalar(change.written),
                None,
            );
            keyframed = true;
        } else if let Some(camera) = tl.cameras.iter_mut().find(|c| c.id == *camera_id) {
            store_camera_value(camera, &change.property, change.written, canvas_width);
            stored = true;
        }
    }
    if let Some(property) = not_reached(project, scope, lookups, camera_id, *frame, &changes)? {
        put_back(project, &old)?;
        return Err(invalid(format!(
            "`{property}` of camera `{camera_id}` follows a link or an expression: turn that off first"
        )));
    }
    if stored {
        delta.changes.push(ChangeKind::Transforms);
    }
    if keyframed {
        delta.changes.push(ChangeKind::Keyframes);
    }
    delta.affected_item_ids.push(camera_id.clone());
    delta.affected_frame_ranges.push((old.camera.from, end));
    Ok(InverseOp::RestoreScene3d(Box::new(Scene3dUndo::Steered(
        Box::new(old),
    ))))
}

fn scene_of<'a>(
    project: &'a Project,
    composition_id: Option<&str>,
    lookups: SceneLookups<'a>,
) -> Result<Scene<'a>, SessionError> {
    match composition_id {
        None => Ok(Scene::root(project).with_lookups(lookups)),
        Some(id) => Scene::composition(project, id, lookups.measurer)
            .map(|scene| scene.with_lookups(lookups))
            .ok_or_else(|| SessionError::NotFound {
                what: format!("composition `{id}`"),
            }),
    }
}

fn refuse_locked(scene: &Scene<'_>, track_id: &str, what: &str) -> Result<(), SessionError> {
    let mut tracks = scene.timeline.tracks.iter();
    if tracks.any(|t| t.id == track_id && t.locked) {
        return Err(invalid(format!("the track of {what} is locked")));
    }
    Ok(())
}

/// The middle and the corners of the layer a move is about. Its own track may be locked: a camera
/// that looks at a layer does not change it.
fn target(
    scene: &Scene<'_>,
    item_id: &str,
    frame: i64,
) -> Result<(DVec3, Vec<DVec3>), SessionError> {
    let layer = scene
        .timeline
        .layer(item_id)
        .ok_or_else(|| SessionError::NotFound {
            what: format!("layer `{item_id}`"),
        })?;
    layer_box(scene, layer, frame)
        .ok_or_else(|| invalid(format!("layer `{item_id}` is flat: make it 3D first")))
}

fn steered(
    scene: &Scene<'_>,
    rig: &CameraRig,
    camera_id: &str,
    frame: i64,
    camera_move: &CameraMove,
) -> Result<CameraValues, SessionError> {
    let around = |pivot: &Option<[f64; 3]>| match pivot.map(DVec3::from) {
        None => Ok(rig.default_pivot()),
        Some(pivot) if pivot.is_finite() => Ok(pivot),
        Some(_) => Err(invalid("`pivot` must be finite")),
    };
    Ok(match camera_move {
        CameraMove::Orbit {
            yaw_deg,
            pitch_deg,
            pivot,
        } => rig.orbit(*yaw_deg, *pitch_deg, around(pivot)?),
        CameraMove::Pan { x, y, pivot } => rig.pan(*x, *y, around(pivot)?),
        CameraMove::Dolly { factor, pivot } => {
            if !factor.is_finite() || *factor <= 0.0 {
                return Err(invalid("`factor` must be finite and > 0"));
            }
            rig.dolly(*factor, around(pivot)?)
        }
        CameraMove::Look {
            yaw_deg,
            pitch_deg,
            roll_deg,
        } => rig.look(*yaw_deg, *pitch_deg, roll_deg.unwrap_or(0.0)),
        CameraMove::Place {
            position,
            rotation,
            point_of_interest,
            zoom_px,
            focus_distance,
            aperture,
            blur_level,
        } => {
            let axes = |new: &Option<Axes>, old: [f64; 3]| {
                let new = new.unwrap_or_default();
                std::array::from_fn(|i| new[i].unwrap_or(old[i]))
            };
            let old = rig.values;
            CameraValues {
                position: axes(position, old.position),
                rotation: axes(rotation, old.rotation),
                orientation: old.orientation,
                point_of_interest: axes(point_of_interest, old.point_of_interest),
                zoom_px: zoom_px.unwrap_or(old.zoom_px),
                focus_distance: focus_distance.unwrap_or(old.focus_distance),
                aperture: aperture.unwrap_or(old.aperture),
                blur_level: blur_level.unwrap_or(old.blur_level),
            }
        }
        CameraMove::Aim { item_id } => rig.aim(target(scene, item_id, frame)?.0),
        CameraMove::Frame { item_id } => {
            let (centre, corners) = target(scene, item_id, frame)?;
            rig.frame(centre, &corners)
        }
        CameraMove::Focus { item_id } => {
            let focus_distance = rig.depth(target(scene, item_id, frame)?.0);
            if focus_distance < 1.0 {
                return Err(invalid(format!(
                    "layer `{item_id}` is behind camera `{camera_id}`"
                )));
            }
            CameraValues {
                focus_distance,
                ..rig.values
            }
        }
    })
}

fn limits(property: &PropertyId) -> (f64, f64) {
    match property {
        PropertyId::RotationX | PropertyId::RotationY | PropertyId::RotationZ => {
            (ROTATION_DEG_MIN, ROTATION_DEG_MAX)
        }
        PropertyId::CameraZoom | PropertyId::CameraFocusDistance => (1.0, WORLD_COORD_MAX),
        PropertyId::CameraAperture | PropertyId::CameraBlurLevel => (0.0, WORLD_COORD_MAX),
        _ => (WORLD_COORD_MIN, WORLD_COORD_MAX),
    }
}

fn changes(
    scene: &Scene<'_>,
    camera_id: &str,
    frame: i64,
    old: &CameraValues,
    new: &CameraValues,
    exact: bool,
) -> Result<Vec<Change>, SessionError> {
    let mut changes = Vec::new();
    for ((property, old), (_, new)) in old.by_lane().into_iter().zip(new.by_lane()) {
        if (new - old).abs() <= CHANGED {
            continue;
        }
        let (min, max) = limits(&property);
        let new = check_range(new, min, max, &PropertyRegistry::canonical_key(&property))?;
        // Numbers a person can read and still far finer than a pixel.
        let value = if exact {
            new
        } else {
            (new * 1e4).round() / 1e4
        };
        let time = scene.frame_time(frame);
        let before = expression_report(scene, camera_id, &property, time, scene.fps)
            .and_then(|report| report.pre.as_scalar())
            .unwrap_or(old);
        changes.push(Change {
            property,
            value,
            written: value + (before - old),
        });
    }
    Ok(changes)
}

fn keyed_lanes(values: &CameraValues, names: &[String]) -> Result<Vec<PropertyId>, SessionError> {
    names
        .iter()
        .map(|name| {
            let property = parse_property_id(name)?;
            if values.by_lane().iter().any(|(lane, _)| *lane == property) {
                Ok(property)
            } else {
                Err(invalid(format!("a camera has no `{name}` to key")))
            }
        })
        .collect()
}

/// The first value that did not become what was asked.
fn not_reached(
    project: &Project,
    composition_id: Option<&str>,
    lookups: SceneLookups<'_>,
    camera_id: &str,
    frame: i64,
    changes: &[Change],
) -> Result<Option<String>, SessionError> {
    let scene = scene_of(project, composition_id, lookups)?;
    let Some(camera) = scene.timeline.camera(camera_id) else {
        return Ok(None);
    };
    let now = camera_values(&scene, camera, frame).by_lane();
    Ok(changes
        .iter()
        .find(|change| {
            now.iter().any(|(property, value)| {
                *property == change.property && (value - change.value).abs() > REACHED
            })
        })
        .map(|change| PropertyRegistry::canonical_key(&change.property)))
}

fn put_back(project: &mut Project, old: &Steered) -> Result<(), SessionError> {
    let tl = timeline_mut(project, old.composition_id.as_deref())?;
    if let Some(camera) = tl.cameras.iter_mut().find(|c| c.id == old.camera.id) {
        *camera = old.camera.clone();
    }
    restore_keyframes(tl, &old.camera.id, old.keyframes.clone());
    Ok(())
}

pub(super) fn restore(
    project: &mut Project,
    old: &Steered,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    put_back(project, old)?;
    let camera = &old.camera;
    Ok(SessionDelta {
        affected_frame_ranges: vec![(camera.from, camera.from + camera.duration_in_frames)],
        ..SessionDelta::with_changes(
            delta_command,
            old.composition_id.clone(),
            vec![ChangeKind::Transforms, ChangeKind::Keyframes],
            vec![camera.id.clone()],
        )
    })
}

#[cfg(test)]
#[path = "scene3d_steer_tests.rs"]
mod tests;
