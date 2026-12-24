//! Evaluates 3D cameras: their values at a frame, the matrices those give, and the inspection views
//! that look at the scene from outside (`top`, `front`, `customView1`...).

use crate::compose::Scene;
use crate::project::{
    Camera3D, CameraNodeMode, CameraViewPreset, CustomCameraOrbit, Scene3dCameraState,
};
use crate::scene3d::{
    euler_zyx_quat, eval_orientation_lane, eval_scalar_lane, look_at_view_matrix,
    orthographic_projection_wgpu, perspective_projection_wgpu, world_matrix_3d,
};
use editor_types::property::PropertyId;
use glam::{Mat4, Vec3};

/// Everything of a camera that keyframes can change, at one frame and in its parent's space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraValues {
    pub position: [f64; 3],
    pub rotation: [f64; 3],
    pub orientation: [f64; 3],
    pub point_of_interest: [f64; 3],
    pub zoom_px: f64,
    pub focus_distance: f64,
    pub aperture: f64,
    pub blur_level: f64,
}

impl CameraValues {
    /// The values under the names of their keyframe lanes. The orientation has one lane for all
    /// its axes and is left out.
    pub(crate) fn by_lane(&self) -> [(PropertyId, f64); 13] {
        let [x, y, z] = self.position;
        let [turn_x, turn_y, turn_z] = self.rotation;
        let [look_x, look_y, look_z] = self.point_of_interest;
        [
            (PropertyId::X, x),
            (PropertyId::Y, y),
            (PropertyId::Z, z),
            (PropertyId::RotationX, turn_x),
            (PropertyId::RotationY, turn_y),
            (PropertyId::RotationZ, turn_z),
            (PropertyId::PointOfInterestX, look_x),
            (PropertyId::PointOfInterestY, look_y),
            (PropertyId::PointOfInterestZ, look_z),
            (PropertyId::CameraZoom, self.zoom_px),
            (PropertyId::CameraFocusDistance, self.focus_distance),
            (PropertyId::CameraAperture, self.aperture),
            (PropertyId::CameraBlurLevel, self.blur_level),
        ]
    }
}

pub(crate) fn default_zoom_px(canvas_w: f64, focal_length_mm: f64, film_size_mm: f64) -> f64 {
    (canvas_w.max(1.0) * focal_length_mm.max(1.0)) / film_size_mm.max(1.0)
}

/// The camera's stored zoom in pixels: its own, or the one its lens gives on this canvas.
pub(crate) fn camera_zoom_px(camera: &Camera3D, canvas_w: f64) -> f64 {
    camera
        .zoom_px
        .unwrap_or_else(|| default_zoom_px(canvas_w, camera.focal_length_mm, camera.film_size_mm))
}

/// The zoom of the inspection views, a 50 mm lens on this canvas.
pub(crate) fn view_zoom_px(canvas_w: f64) -> f64 {
    default_zoom_px(canvas_w, 50.0, 36.0)
}

fn lanes(
    scene: &Scene<'_>,
    camera: &Camera3D,
    frame: i64,
    properties: [PropertyId; 3],
    base: [f64; 3],
) -> [f64; 3] {
    let mut value = base;
    for (axis, property) in value.iter_mut().zip(&properties) {
        *axis = eval_scalar_lane(scene, &camera.id, camera.from, frame, property, *axis);
    }
    value
}

pub(crate) fn camera_position(scene: &Scene<'_>, camera: &Camera3D, frame: i64) -> [f64; 3] {
    let axes = [PropertyId::X, PropertyId::Y, PropertyId::Z];
    lanes(scene, camera, frame, axes, camera.position)
}

pub(crate) fn camera_point_of_interest(
    scene: &Scene<'_>,
    camera: &Camera3D,
    frame: i64,
) -> [f64; 3] {
    let axes = [
        PropertyId::PointOfInterestX,
        PropertyId::PointOfInterestY,
        PropertyId::PointOfInterestZ,
    ];
    lanes(scene, camera, frame, axes, camera.point_of_interest)
}

pub(crate) fn camera_values(scene: &Scene<'_>, camera: &Camera3D, frame: i64) -> CameraValues {
    let lane = |property: PropertyId, base: f64| {
        eval_scalar_lane(scene, &camera.id, camera.from, frame, &property, base)
    };
    let turns = [
        PropertyId::RotationX,
        PropertyId::RotationY,
        PropertyId::RotationZ,
    ];
    CameraValues {
        position: camera_position(scene, camera, frame),
        rotation: lanes(scene, camera, frame, turns, camera.rotation),
        orientation: eval_orientation_lane(
            scene,
            &camera.id,
            camera.from,
            frame,
            camera.orientation,
        ),
        point_of_interest: camera_point_of_interest(scene, camera, frame),
        zoom_px: lane(
            PropertyId::CameraZoom,
            camera_zoom_px(camera, scene.logical.0.max(1.0)),
        )
        .max(1.0),
        focus_distance: lane(PropertyId::CameraFocusDistance, camera.dof.focus_distance).max(1.0),
        aperture: lane(PropertyId::CameraAperture, camera.dof.aperture).max(0.0),
        blur_level: lane(PropertyId::CameraBlurLevel, camera.dof.blur_level).max(0.0),
    }
}

/// The space the values of `camera` are in.
pub(crate) fn camera_parent(scene: &Scene<'_>, camera: &Camera3D, frame: i64) -> Mat4 {
    camera
        .parent_id
        .as_deref()
        .map_or(Mat4::IDENTITY, |pid| world_matrix_3d(scene, pid, frame))
}

fn vec3(value: [f64; 3]) -> Vec3 {
    Vec3::new(value[0] as f32, value[1] as f32, value[2] as f32)
}

/// Evaluates an explicit `Camera3D` (1-node or 2-node, with animated lanes and optional 3D parent).
pub fn evaluate_camera_3d(scene: &Scene<'_>, camera: &Camera3D, frame: i64) -> Scene3dCameraState {
    camera_state(
        camera,
        &camera_values(scene, camera, frame),
        camera_parent(scene, camera, frame),
        scene.logical,
    )
}

pub(crate) fn camera_state(
    camera: &Camera3D,
    values: &CameraValues,
    parent_world: Mat4,
    canvas: (f64, f64),
) -> Scene3dCameraState {
    let (cw, ch) = (canvas.0.max(1.0), canvas.1.max(1.0));
    let aspect = (cw / ch) as f32;
    let fov_y_rad = (2.0 * ((ch * 0.5) / values.zoom_px).atan()) as f32;

    let local_pos = vec3(values.position);
    let local_rot =
        euler_zyx_quat(vec3(values.orientation)) * euler_zyx_quat(vec3(values.rotation));

    let eye_world = parent_world.transform_point3(local_pos);
    let view = match camera.mode {
        CameraNodeMode::TwoNode => {
            let poi_world = parent_world.transform_point3(vec3(values.point_of_interest));
            // Screen-up in AE world is -Y; transform direction through parent.
            let parent_up = parent_world.transform_vector3(Vec3::NEG_Y);
            let world_up = if parent_up.length_squared() > 1e-8 {
                parent_up.normalize()
            } else {
                Vec3::NEG_Y
            };
            let base_view = look_at_view_matrix(eye_world, poi_world, world_up);
            if local_rot.is_near_identity() {
                base_view
            } else {
                // Local orientation/rotation offsets around the camera's own optical axes.
                Mat4::from_quat(local_rot.conjugate()) * base_view
            }
        }
        CameraNodeMode::OneNode => {
            // Camera local axes: +X right, -Y up, +Z forward.
            let cam_local = Mat4::from_translation(local_pos) * Mat4::from_quat(local_rot);
            let cam_world = parent_world * cam_local;
            let forward = cam_world.transform_vector3(Vec3::Z).normalize_or(Vec3::Z);
            let up = cam_world
                .transform_vector3(Vec3::NEG_Y)
                .normalize_or(Vec3::NEG_Y);
            look_at_view_matrix(eye_world, eye_world + forward, up)
        }
    };

    let near = camera.near_plane.max(0.01) as f32;
    let far = camera.far_plane.max(f64::from(near) + 1.0) as f32;
    let projection = perspective_projection_wgpu(fov_y_rad, aspect, near, far);
    let view_proj = projection * view;
    let (aperture, blur_level) = (values.aperture as f32, values.blur_level as f32);

    Scene3dCameraState {
        view: view.to_cols_array(),
        projection: projection.to_cols_array(),
        view_proj: view_proj.to_cols_array(),
        eye_world: eye_world.to_array(),
        near_plane: near,
        far_plane: far,
        focal_length_px: values.zoom_px as f32,
        dof_enabled: camera.dof.enabled && aperture > 0.0 && blur_level > 0.0,
        focus_distance: values.focus_distance as f32,
        aperture,
        blur_level,
        f_stop: camera.dof.f_stop.max(0.1) as f32,
        is_orthographic: false,
        view_preset: CameraViewPreset::ActiveCamera,
    }
}

/// Where the eye of a flat view is from its centre, and which way is up in it.
fn flat_axes(view_preset: CameraViewPreset) -> (Vec3, Vec3) {
    match view_preset {
        CameraViewPreset::Top => (Vec3::NEG_Y, Vec3::Z),
        CameraViewPreset::Bottom => (Vec3::Y, Vec3::NEG_Z),
        CameraViewPreset::Back => (Vec3::Z, Vec3::NEG_Y),
        CameraViewPreset::Left => (Vec3::NEG_X, Vec3::NEG_Y),
        CameraViewPreset::Right => (Vec3::X, Vec3::NEG_Y),
        _ => (Vec3::NEG_Z, Vec3::NEG_Y),
    }
}

/// The orbit an inspection view has until somebody moves it.
///
/// A distance means the same in every view: a point at the target is as large in a flat view as in
/// a perspective one at that distance.
pub(crate) fn default_orbit(
    view_preset: CameraViewPreset,
    canvas: (f64, f64),
) -> CustomCameraOrbit {
    let (cw, ch) = (canvas.0.max(1.0), canvas.1.max(1.0));
    let zoom = view_zoom_px(cw);
    let (yaw_deg, pitch_deg, distance) = match view_preset {
        CameraViewPreset::CustomView1 => (-35.0, 25.0, zoom * 1.15),
        CameraViewPreset::CustomView2 => (40.0, 20.0, zoom * 1.25),
        CameraViewPreset::CustomView3 => (-55.0, 45.0, zoom * 1.4),
        _ => (0.0, 0.0, cw.max(ch) * 1.25 * zoom / ch),
    };
    CustomCameraOrbit {
        yaw_deg,
        pitch_deg,
        distance,
        target: [0.0; 3],
    }
}

fn flat_state(
    canvas: (f64, f64),
    view_preset: CameraViewPreset,
    orbit: CustomCameraOrbit,
) -> Scene3dCameraState {
    let (cw, ch) = canvas;
    let zoom = view_zoom_px(cw);
    let canvas_span = cw.max(ch) as f32 * 1.25;
    let ortho_span = (orbit.distance * ch / zoom) as f32;
    let half_h = ortho_span * 0.5;
    let half_w = half_h * (cw / ch) as f32;
    // Zoomed in, the eye stays outside the scene.
    let depth_span = ortho_span.max(canvas_span);
    let dist = depth_span * 4.0;
    let target = vec3(orbit.target);
    let (side, up) = flat_axes(view_preset);
    let eye = target + side * dist;
    let near = 1.0_f32;
    let far = dist * 2.0 + depth_span * 4.0;
    let view = look_at_view_matrix(eye, target, up);
    let projection = orthographic_projection_wgpu(half_w, half_h, near, far);
    Scene3dCameraState {
        view: view.to_cols_array(),
        projection: projection.to_cols_array(),
        view_proj: (projection * view).to_cols_array(),
        eye_world: eye.to_array(),
        near_plane: near,
        far_plane: far,
        focal_length_px: zoom as f32,
        dof_enabled: false,
        focus_distance: dist,
        aperture: 0.0,
        blur_level: 0.0,
        f_stop: 2.8,
        is_orthographic: true,
        view_preset,
    }
}

fn orbit_state(
    canvas: (f64, f64),
    view_preset: CameraViewPreset,
    orbit: CustomCameraOrbit,
) -> Scene3dCameraState {
    let (cw, ch) = canvas;
    let zoom = view_zoom_px(cw);
    let yaw = (orbit.yaw_deg as f32).to_radians();
    let pitch = (orbit.pitch_deg as f32).clamp(-85.0, 85.0).to_radians();
    let dist = (orbit.distance as f32).max(10.0);
    let target = vec3(orbit.target);
    // Orbit around target in AE world (+X right, +Y down, +Z into screen).
    let eye = target
        + Vec3::new(
            dist * pitch.cos() * yaw.sin(),
            -dist * pitch.sin(),
            -dist * pitch.cos() * yaw.cos(),
        );
    let near = 1.0_f32;
    let far = 100_000.0_f32;
    let fov_y_rad = (2.0 * ((ch * 0.5) / zoom).atan()) as f32;
    let view = look_at_view_matrix(eye, target, Vec3::NEG_Y);
    let projection = perspective_projection_wgpu(fov_y_rad, (cw / ch) as f32, near, far);
    Scene3dCameraState {
        view: view.to_cols_array(),
        projection: projection.to_cols_array(),
        view_proj: (projection * view).to_cols_array(),
        eye_world: eye.to_array(),
        near_plane: near,
        far_plane: far,
        focal_length_px: zoom as f32,
        dof_enabled: false,
        focus_distance: dist,
        aperture: 0.0,
        blur_level: 0.0,
        f_stop: 2.8,
        is_orthographic: false,
        view_preset,
    }
}

/// Evaluates the camera matrices for any multi-camera preset (`ActiveCamera`, `Top`, `Front`, `Left`, `CustomView1`..`3`).
///
/// A flat view takes its centre and its size from `custom_orbit`; the others turn with it too.
pub fn resolve_camera_state(
    scene: &Scene<'_>,
    frame: i64,
    view_preset: CameraViewPreset,
    custom_orbit: Option<CustomCameraOrbit>,
) -> Scene3dCameraState {
    let canvas = (scene.logical.0.max(1.0), scene.logical.1.max(1.0));
    if view_preset == CameraViewPreset::ActiveCamera {
        return match scene.timeline.active_camera(frame) {
            Some(camera) => evaluate_camera_3d(scene, camera, frame),
            None => {
                let fallback =
                    Camera3D::with_defaults("__default__", "", 0, i64::MAX / 4, canvas.0);
                evaluate_camera_3d(scene, &fallback, frame)
            }
        };
    }
    let orbit = custom_orbit.unwrap_or_else(|| default_orbit(view_preset, canvas));
    if view_preset.is_orthographic() {
        flat_state(canvas, view_preset, orbit)
    } else {
        orbit_state(canvas, view_preset, orbit)
    }
}
