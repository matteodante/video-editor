//! What the preview needs to show a 3D scene and let a person move it: the layers, the cameras with
//! their paths, the lights, and the view that holds all of them.

use crate::compose::Scene;
use crate::project::{Camera3D, CameraNodeMode, Light3D, Light3DKind, Project};
use crate::scene3d::world_matrix_3d;
use crate::scene3d_camera::{
    camera_parent, camera_position, camera_values, default_orbit, resolve_camera_state,
    view_zoom_px,
};
use crate::scene3d_layout::{LayerLayout3d, NEAR_W, layer_box, layer_layouts_3d};
use crate::scene3d_lights::light_points;
use crate::scene3d_steer::{ViewAxes, distance_to_hold};
use editor_types::property::PropertyId;
use editor_types::scene3d::{CameraViewPreset, CustomCameraOrbit};
use glam::{DVec2, DVec3, Mat4, Vec3, Vec4};
use serde::Serialize;
use std::collections::BTreeSet;

/// A path is drawn through this many places at most, besides the ones that have a key.
const PATH_STEPS: i64 = 240;

/// How long the light gizmos are, as a part of the longer side of the canvas.
pub const LIGHT_REACH: f64 = 0.3;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scene3dLayout {
    pub layers: Vec<LayerLayout3d>,
    /// The camera that films the frame, whatever the view is.
    pub active_camera_id: Option<String>,
    /// Without the active camera when the view is that camera.
    pub cameras: Vec<CameraLayout3d>,
    /// Ambient lights have no place and are left out.
    pub lights: Vec<LightLayout3d>,
    /// The orbit that shows all of it in this view; `None` for the active camera.
    pub fit: Option<Orbit>,
}

/// A [`CustomCameraOrbit`] as the interface sends and reads it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Orbit {
    pub yaw_deg: f64,
    pub pitch_deg: f64,
    pub distance: f64,
    pub target: [f64; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectPlace {
    pub id: String,
    /// Takes the object's own `position` space (its parent's) to clip space, column-major.
    pub view_proj: [f32; 16],
    pub position: [f64; 3],
    /// What it looks at or shines on, in the same space.
    pub target: Option<[f64; 3]>,
    /// Canvas pixels; `None` behind the view.
    pub at: Option<[f32; 2]>,
    pub target_at: Option<[f32; 2]>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraLayout3d {
    #[serde(flatten)]
    pub place: ObjectPlace,
    pub mode: &'static str,
    pub active: bool,
    pub rotation: [f64; 3],
    /// Where the camera goes, as lines in canvas pixels; empty when it does not move.
    pub path: Vec<Vec<[f32; 2]>>,
    pub keys: Vec<PathKey>,
}

/// A frame of the timeline where the position of a camera has a key.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PathKey {
    pub frame: i64,
    pub at: [f32; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LightLayout3d {
    #[serde(flatten)]
    pub place: ObjectPlace,
    pub kind: &'static str,
}

/// The canvas a view draws on, and the places in the scene its handles are at.
struct View {
    view_proj: Mat4,
    canvas: (f32, f32),
    points: Vec<DVec3>,
}

impl View {
    fn clip(&self, point: Vec3) -> Vec4 {
        self.view_proj * point.extend(1.0)
    }

    fn pixel(&self, clip: Vec4) -> [f32; 2] {
        [
            (clip.x / clip.w * 0.5 + 0.5) * self.canvas.0,
            (0.5 - clip.y / clip.w * 0.5) * self.canvas.1,
        ]
    }

    fn at(&self, point: Vec3) -> Option<[f32; 2]> {
        let clip = self.clip(point);
        (clip.w >= NEAR_W && clip.z >= 0.0).then(|| self.pixel(clip))
    }

    fn place(
        &mut self,
        id: &str,
        parent: Mat4,
        position: [f64; 3],
        target: Option<[f64; 3]>,
    ) -> ObjectPlace {
        let world = |point: [f64; 3]| parent.transform_point3(DVec3::from(point).as_vec3());
        let (stands, aims) = (world(position), target.map(world));
        self.points.push(stands.as_dvec3());
        self.points.extend(aims.map(|p| p.as_dvec3()));
        ObjectPlace {
            id: id.to_owned(),
            view_proj: (self.view_proj * parent).to_cols_array(),
            position,
            target,
            at: self.at(stands),
            target_at: aims.and_then(|p| self.at(p)),
        }
    }

    /// The parts of a line through `points` that are in front of the view.
    fn lines(&self, points: &[Vec3]) -> Vec<Vec<[f32; 2]>> {
        let mut lines: Vec<Vec<[f32; 2]>> = Vec::new();
        let mut goes_on = false;
        for pair in points.windows(2) {
            let (a, b) = (self.clip(pair[0]), self.clip(pair[1]));
            let Some((from, to)) = in_front(a, b) else {
                goes_on = false;
                continue;
            };
            match lines.last_mut() {
                Some(line) if goes_on => line.push(self.pixel(to)),
                _ => lines.push(vec![self.pixel(from), self.pixel(to)]),
            }
            goes_on = to == b;
        }
        lines
    }
}

/// What is left of a line after the near plane cut it.
fn in_front(mut a: Vec4, mut b: Vec4) -> Option<(Vec4, Vec4)> {
    for inside in [|p: Vec4| p.w - NEAR_W, |p: Vec4| p.z] {
        let (da, db) = (inside(a), inside(b));
        if da < 0.0 && db < 0.0 {
            return None;
        }
        if da < 0.0 {
            a = a.lerp(b, da / (da - db));
        } else if db < 0.0 {
            b = a.lerp(b, da / (da - db));
        }
    }
    Some((a, b))
}

/// The 3D scene at `frame` as the active camera or an inspection view shows it.
pub fn scene_layout_3d(
    project: &Project,
    scene: &Scene<'_>,
    frame: i64,
    view_preset: CameraViewPreset,
    custom_orbit: Option<CustomCameraOrbit>,
) -> Scene3dLayout {
    let state = resolve_camera_state(scene, frame, view_preset, custom_orbit);
    let inspects = view_preset != CameraViewPreset::ActiveCamera;
    let active = scene.timeline.active_camera(frame).map(|c| c.id.as_str());
    let mut view = View {
        view_proj: Mat4::from_cols_array(&state.view_proj),
        canvas: (
            scene.logical.0.max(1.0) as f32,
            scene.logical.1.max(1.0) as f32,
        ),
        points: Vec::new(),
    };
    let cameras = scene
        .timeline
        .active_cameras(frame)
        .filter(|camera| inspects || active != Some(camera.id.as_str()))
        .map(|camera| CameraLayout3d {
            active: active == Some(camera.id.as_str()),
            ..camera_layout(&mut view, scene, camera, frame)
        })
        .collect();
    let lights = scene
        .timeline
        .active_lights(frame)
        .into_iter()
        .filter(|light| light.kind != Light3DKind::Ambient)
        .map(|light| light_layout(&mut view, scene, light, frame))
        .collect();
    let layers = layer_layouts_3d(project, scene, frame, view_preset, custom_orbit);
    let fit = inspects.then(|| {
        for layer in &layers {
            if let Some(layer) = scene.timeline.layer(&layer.id)
                && let Some((_, corners)) = layer_box(scene, layer, frame)
            {
                view.points.extend(corners);
            }
        }
        let orbit = custom_orbit.unwrap_or_else(|| default_orbit(view_preset, scene.logical));
        let axes = ViewAxes::of_view(&state.view);
        fit(
            &view.points,
            &axes,
            scene.logical,
            state.is_orthographic,
            orbit,
        )
    });
    Scene3dLayout {
        layers,
        active_camera_id: active.map(str::to_owned),
        cameras,
        lights,
        fit,
    }
}

/// `orbit` moved until it holds every point.
fn fit(
    points: &[DVec3],
    axes: &ViewAxes,
    canvas: (f64, f64),
    flat: bool,
    orbit: CustomCameraOrbit,
) -> Orbit {
    let (mut target, mut distance) = (DVec3::from(orbit.target), orbit.distance);
    if let Some(first) = points.first() {
        let (low, high) = points.iter().fold((*first, *first), |(low, high), p| {
            (low.min(*p), high.max(*p))
        });
        target = (low + high) * 0.5;
        let half = DVec2::new(canvas.0.max(1.0), canvas.1.max(1.0)) * 0.5
            / view_zoom_px(canvas.0.max(1.0));
        let held = distance_to_hold(points.iter().copied(), target, axes, half, !flat);
        // A single point is held from anywhere.
        if held > 10.0 {
            distance = held;
        }
    }
    Orbit {
        yaw_deg: orbit.yaw_deg,
        pitch_deg: orbit.pitch_deg,
        distance,
        target: target.to_array(),
    }
}

fn camera_layout(
    view: &mut View,
    scene: &Scene<'_>,
    camera: &Camera3D,
    frame: i64,
) -> CameraLayout3d {
    let values = camera_values(scene, camera, frame);
    let two_nodes = camera.mode == CameraNodeMode::TwoNode;
    let place = view.place(
        &camera.id,
        camera_parent(scene, camera, frame),
        values.position,
        two_nodes.then_some(values.point_of_interest),
    );
    let (path, keys) = camera_path(view, scene, camera);
    CameraLayout3d {
        place,
        mode: camera.mode.as_str(),
        active: false,
        rotation: values.rotation,
        path,
        keys,
    }
}

fn camera_path(
    view: &mut View,
    scene: &Scene<'_>,
    camera: &Camera3D,
) -> (Vec<Vec<[f32; 2]>>, Vec<PathKey>) {
    let animation = scene.timeline.keyframes(&camera.id);
    if animation.is_none() && camera.parent_id.is_none() {
        return (Vec::new(), Vec::new());
    }
    let last = camera.from + camera.duration_in_frames - 1;
    let keyed: BTreeSet<i64> = animation
        .into_iter()
        .flat_map(|k| {
            [PropertyId::X, PropertyId::Y, PropertyId::Z]
                .into_iter()
                .flat_map(|axis| k.lane(&axis))
        })
        .map(|key| camera.from + key.frame.round() as i64)
        .filter(|at| (camera.from..=last).contains(at))
        .collect();
    let step = ((last - camera.from) / PATH_STEPS + 1).max(1) as usize;
    let mut frames = keyed.clone();
    frames.extend((camera.from..=last).step_by(step));
    frames.insert(last);

    let places: Vec<Vec3> = frames
        .iter()
        .map(|&at| {
            let position = DVec3::from(camera_position(scene, camera, at)).as_vec3();
            camera_parent(scene, camera, at).transform_point3(position)
        })
        .collect();
    let keys = frames
        .iter()
        .zip(&places)
        .filter(|(at, _)| keyed.contains(at))
        .filter_map(|(&frame, &place)| view.at(place).map(|at| PathKey { frame, at }))
        .collect();
    if places.iter().all(|p| p.abs_diff_eq(places[0], 0.01)) {
        return (Vec::new(), keys);
    }
    view.points.extend(places.iter().map(|p| p.as_dvec3()));
    (view.lines(&places), keys)
}

fn light_layout(view: &mut View, scene: &Scene<'_>, light: &Light3D, frame: i64) -> LightLayout3d {
    let parent = light
        .parent_id
        .as_deref()
        .map_or(Mat4::IDENTITY, |id| world_matrix_3d(scene, id, frame));
    let rel = scene.frame_time(frame) - light.from as f64;
    let [mut position, target, direction] = light_points(scene, light, rel);
    if light.kind == Light3DKind::Directional {
        // It shines the same everywhere: its handle stands where its gizmo starts.
        // Its reach is measured in the scene, as the gizmo does, whatever the scale of the parent.
        let world = parent.as_dmat4();
        let toward = world.transform_point3(DVec3::from(target));
        let from = world.transform_point3(DVec3::from(position));
        let along = world
            .transform_vector3(DVec3::from(direction))
            .normalize_or((toward - from).normalize_or(DVec3::Z));
        let reach = scene.logical.0.max(scene.logical.1).max(64.0) * LIGHT_REACH;
        let start = world.inverse().transform_point3(toward - along * reach);
        if start.is_finite() {
            position = start.to_array();
        }
    }
    let target = (light.kind != Light3DKind::Point).then_some(target);
    LightLayout3d {
        place: view.place(&light.id, parent, position, target),
        kind: light.kind.as_str(),
    }
}

#[cfg(test)]
#[path = "scene3d_handles_tests.rs"]
mod tests;
