//! Native 2.5D and 3D scene math, 1-node and 2-node virtual cameras with physical Depth of Field,
//! orthographic/perspective multi-camera view presets, AE-style 2D/3D bin splitting, and 3D
//! Collapse Transformations for nested compositions.
//!
//! Coordinate system (After Effects 2.5D/3D convention, composition-centered):
//! - `+X` points right
//! - `+Y` points down
//! - `+Z` points into the screen (away from the default camera)
//!
//! `wgpu` clip / NDC space:
//! - `X in [-1, +1]` left to right
//! - `Y in [-1, +1]` bottom to top
//! - `Z in [0, 1]` near plane to far plane (`Depth32Float`, `LessEqual`)

use crate::compose::{Scene, layer_node, layer_opacity};
use crate::graph;
use crate::project::{
    AutoOrientMode, Camera3D, CameraNodeMode, CameraViewPreset, Content, CustomCameraOrbit, Draw,
    Layer, MetadataValue, Project, Scene3dCameraState, Timeline,
};
use crate::timeline::layer_styles::any_enabled;
use crate::transforms::resolve_transform;
use editor_types::property::PropertyId;
use glam::{EulerRot, Mat4, Quat, Vec3, Vec4};
use std::collections::HashSet;

const MAX_PARENT_DEPTH: usize = 64;
const MAX_COLLAPSE_DEPTH: usize = 16;

/// Evaluated local 3D transform of a layer or 3D Null at one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedTransform3D {
    pub position: Vec3,
    pub anchor: Vec3,
    /// Fractional scale (`1.0` = 100%).
    pub scale: Vec3,
    /// Individual X/Y/Z Euler rotations in degrees.
    pub rotation_deg: Vec3,
    /// Combined 3D orientation Euler angles in degrees.
    pub orientation_deg: Vec3,
    /// Layer quad dimensions in composition pixels.
    pub width: f64,
    pub height: f64,
    pub opacity: f32,
    pub is_3d: bool,
}

impl ResolvedTransform3D {
    /// Local-to-parent model matrix:
    /// `T(position) * R_orientation * R_z * R_y * R_x * S(scale) * T(-anchor)`.
    pub fn local_matrix(&self) -> Mat4 {
        let orient = euler_zyx_quat(self.orientation_deg);
        let rot = euler_zyx_quat(self.rotation_deg);
        let q = orient * rot;
        Mat4::from_translation(self.position)
            * Mat4::from_quat(q)
            * Mat4::from_scale(self.scale)
            * Mat4::from_translation(-self.anchor)
    }
}

/// Builds a quaternion from degrees `[rx, ry, rz]` applying X, then Y, then Z (`R_z * R_y * R_x`).
pub fn euler_zyx_quat(deg: Vec3) -> Quat {
    let rx = deg.x.to_radians();
    let ry = deg.y.to_radians();
    let rz = deg.z.to_radians();
    Quat::from_euler(EulerRot::ZYX, rz, ry, rx)
}

fn eval_scalar_lane(
    scene: &Scene<'_>,
    item_id: &str,
    from: i64,
    frame: i64,
    prop: &PropertyId,
    base: f64,
) -> f64 {
    graph::eval_scalar(
        scene,
        item_id,
        from as f64,
        prop,
        base,
        scene.frame_time(frame),
        scene.fps,
    )
}

fn has_2d_driver(timeline: &Timeline, layer: &Layer, props: &[PropertyId], live_set: bool) -> bool {
    live_set
        || timeline.keyframes(&layer.id).is_some_and(|kf| {
            props.iter().any(|p| !kf.lane(p).is_empty())
                || kf
                    .links
                    .iter()
                    .any(|l| l.enabled && props.contains(&l.target))
                || kf
                    .expressions
                    .iter()
                    .any(|e| e.enabled && props.contains(&e.target))
        })
}

fn eval_orientation_lane(
    scene: &Scene<'_>,
    item_id: &str,
    from: i64,
    frame: i64,
    base: [f64; 3],
) -> [f64; 3] {
    let Some(kf) = scene.timeline.keyframes(item_id) else {
        return base;
    };
    let lane = kf.lane(&PropertyId::Orientation);
    if lane.is_empty() {
        return base;
    }
    let rel = scene.frame_time(frame) - from as f64;
    // Keyframe lanes may store Orientation as a vector value (or fallback to scalar).
    let mut prev: Option<(f64, [f64; 3])> = None;
    let mut next: Option<(f64, [f64; 3])> = None;
    for k in lane {
        let Some(arr) = k.value.as_vec3() else {
            continue;
        };
        if k.frame <= rel {
            prev = Some((k.frame, arr));
        } else if next.is_none() {
            next = Some((k.frame, arr));
            break;
        }
    }
    match (prev, next) {
        (Some((_, a)), None) => a,
        (None, Some((_, b))) => b,
        (Some((fa, a)), Some((fb, b))) if fb > fa => {
            let t = ((rel - fa) / (fb - fa)).clamp(0.0, 1.0);
            [
                a[0] + (b[0] - a[0]) * t,
                a[1] + (b[1] - a[1]) * t,
                a[2] + (b[2] - a[2]) * t,
            ]
        }
        _ => base,
    }
}

/// Evaluates the local 3D transform of `layer` in `scene` at `frame`.
pub fn resolve_layer_transform_3d(
    scene: &Scene<'_>,
    layer: &Layer,
    frame: i64,
) -> ResolvedTransform3D {
    let t3 = &layer.transform_3d;
    let mut node = layer_node(scene, layer);
    if t3.position[0] != 0.0 {
        node.base.x = t3.position[0];
    }
    if t3.position[1] != 0.0 {
        node.base.y = t3.position[1];
    }
    if t3.rotation[2] != 0.0 {
        node.base.rotation = t3.rotation[2];
    }
    let local_2d = graph::local(scene, &layer.id, node, scene.frame_time(frame), scene.fps);

    let px = local_2d.x;
    let py = local_2d.y;
    let pz = eval_scalar_lane(
        scene,
        &layer.id,
        layer.from,
        frame,
        &PropertyId::Z,
        t3.position[2],
    );

    let sx = eval_scalar_lane(
        scene,
        &layer.id,
        layer.from,
        frame,
        &PropertyId::ScaleX,
        t3.scale[0],
    ) / 100.0;
    let sy = eval_scalar_lane(
        scene,
        &layer.id,
        layer.from,
        frame,
        &PropertyId::ScaleY,
        t3.scale[1],
    ) / 100.0;
    let sz = eval_scalar_lane(
        scene,
        &layer.id,
        layer.from,
        frame,
        &PropertyId::ScaleZ,
        t3.scale[2],
    ) / 100.0;

    let ax = if has_2d_driver(
        scene.timeline,
        layer,
        &[PropertyId::AnchorX, PropertyId::Anchor],
        layer.live.as_ref().is_some_and(|l| l.anchor_x.is_some()),
    ) {
        local_2d.anchor_x - local_2d.width * 0.5
    } else {
        t3.anchor[0]
    };
    let ay = if has_2d_driver(
        scene.timeline,
        layer,
        &[PropertyId::AnchorY, PropertyId::Anchor],
        layer.live.as_ref().is_some_and(|l| l.anchor_y.is_some()),
    ) {
        local_2d.anchor_y - local_2d.height * 0.5
    } else {
        t3.anchor[1]
    };
    let az = eval_scalar_lane(
        scene,
        &layer.id,
        layer.from,
        frame,
        &PropertyId::AnchorZ,
        t3.anchor[2],
    );

    let rx = eval_scalar_lane(
        scene,
        &layer.id,
        layer.from,
        frame,
        &PropertyId::RotationX,
        t3.rotation[0],
    );
    let ry = eval_scalar_lane(
        scene,
        &layer.id,
        layer.from,
        frame,
        &PropertyId::RotationY,
        t3.rotation[1],
    );
    let rz = eval_scalar_lane(
        scene,
        &layer.id,
        layer.from,
        frame,
        &PropertyId::RotationZ,
        local_2d.rotation,
    );
    let base_orient = eval_orientation_lane(scene, &layer.id, layer.from, frame, t3.orientation);
    let orient = match layer.auto_orient {
        AutoOrientMode::TowardsCamera | AutoOrientMode::TowardsPointOfInterest => {
            let target = auto_orient_3d_target(scene, layer, frame, layer.auto_orient);
            crate::auto_orient::apply_auto_orient_3d(
                base_orient,
                [px, py, pz],
                target,
                layer.auto_orient,
            )
        }
        _ => base_orient,
    };

    let flip_x = if local_2d.flip_horizontal { -1.0 } else { 1.0 };
    let flip_y = if local_2d.flip_vertical { -1.0 } else { 1.0 };

    ResolvedTransform3D {
        position: Vec3::new(px as f32, py as f32, pz as f32),
        anchor: Vec3::new(ax as f32, ay as f32, az as f32),
        scale: Vec3::new((sx * flip_x) as f32, (sy * flip_y) as f32, sz as f32),
        rotation_deg: Vec3::new(rx as f32, ry as f32, rz as f32),
        orientation_deg: Vec3::new(orient[0] as f32, orient[1] as f32, orient[2] as f32),
        width: local_2d.width,
        height: local_2d.height,
        opacity: layer_opacity(scene, layer, frame),
        is_3d: t3.is_3d,
    }
}

fn auto_orient_3d_target(
    scene: &Scene<'_>,
    layer: &Layer,
    frame: i64,
    mode: AutoOrientMode,
) -> Option<[f64; 3]> {
    // Check explicit pointOfInterest override in metadata if present.
    if mode == AutoOrientMode::TowardsPointOfInterest
        && let Some(MetadataValue::Object(map)) = &layer.metadata
        && let Some(MetadataValue::Array(arr)) = map
            .get("pointOfInterest")
            .or_else(|| map.get("point_of_interest"))
        && arr.len() >= 3
    {
        return Some([
            arr[0].as_f64().filter(|v| v.is_finite()).unwrap_or(0.0),
            arr[1].as_f64().filter(|v| v.is_finite()).unwrap_or(0.0),
            arr[2].as_f64().filter(|v| v.is_finite()).unwrap_or(0.0),
        ]);
    }

    let cw = scene.logical.0.max(1.0);
    let cam_opt = scene.timeline.active_camera(frame);
    let cam = match cam_opt {
        Some(c) => c.clone(),
        None => Camera3D::with_defaults("__default__", "", 0, i64::MAX / 4, cw),
    };

    // Guard against parent-cycle recursion if the active camera is parented to this layer.
    let parent_world = cam
        .parent_id
        .as_deref()
        .filter(|pid| *pid != layer.id.as_str())
        .map(|pid| world_matrix_3d(scene, pid, frame))
        .unwrap_or(Mat4::IDENTITY);

    match mode {
        AutoOrientMode::TowardsCamera => {
            let px = eval_scalar_lane(
                scene,
                &cam.id,
                cam.from,
                frame,
                &PropertyId::X,
                cam.position[0],
            );
            let py = eval_scalar_lane(
                scene,
                &cam.id,
                cam.from,
                frame,
                &PropertyId::Y,
                cam.position[1],
            );
            let pz = eval_scalar_lane(
                scene,
                &cam.id,
                cam.from,
                frame,
                &PropertyId::Z,
                cam.position[2],
            );
            let eye = parent_world.transform_point3(Vec3::new(px as f32, py as f32, pz as f32));
            Some([f64::from(eye.x), f64::from(eye.y), f64::from(eye.z)])
        }
        AutoOrientMode::TowardsPointOfInterest => {
            let poi = parent_world.transform_point3(Vec3::new(
                cam.point_of_interest[0] as f32,
                cam.point_of_interest[1] as f32,
                cam.point_of_interest[2] as f32,
            ));
            Some([f64::from(poi.x), f64::from(poi.y), f64::from(poi.z)])
        }
        _ => None,
    }
}

fn item_local_matrix_3d(scene: &Scene<'_>, id: &str, frame: i64) -> Option<(Mat4, Option<String>)> {
    if let Some(layer) = scene.timeline.layer(id) {
        let local = resolve_layer_transform_3d(scene, layer, frame);
        let parent = layer.parent.as_ref().and_then(|b| b.parent.clone());
        return Some((local.local_matrix(), parent));
    }
    if let Some(ctrl) = scene.timeline.controller(id) {
        let base = resolve_transform(ctrl.transform.as_ref(), scene.logical, None);
        let ax = (base.anchor_x - base.width * 0.5) as f32;
        let ay = (base.anchor_y - base.height * 0.5) as f32;
        let mat = Mat4::from_translation(Vec3::new(base.x as f32, base.y as f32, 0.0))
            * Mat4::from_rotation_z((base.rotation as f32).to_radians())
            * Mat4::from_translation(Vec3::new(-ax, -ay, 0.0));
        let parent = ctrl.parent.as_ref().and_then(|b| b.parent.clone());
        return Some((mat, parent));
    }
    None
}

/// Computes the hierarchical 3D world matrix of `item_id` in `scene` at `frame`:
/// `world(child) = world(parent) * local(child)` (cycle-guarded up to 64 levels).
pub fn world_matrix_3d(scene: &Scene<'_>, item_id: &str, frame: i64) -> Mat4 {
    let mut chain: Vec<Mat4> = Vec::new();
    let mut visited: HashSet<String> = HashSet::new();
    let mut current = Some(item_id.to_owned());

    while let Some(id) = current {
        if chain.len() >= MAX_PARENT_DEPTH || !visited.insert(id.clone()) {
            break;
        }
        let Some((local, parent)) = item_local_matrix_3d(scene, &id, frame) else {
            break;
        };
        chain.push(local);
        current = parent;
    }

    let mut world = Mat4::IDENTITY;
    for mat in chain.into_iter().rev() {
        world *= mat;
    }
    world
}

/// Builds a left-handed look-at view matrix for the AE composition world (`+X` right, `+Y` down, `+Z` into screen)
/// mapping into `wgpu` view space (`+X` right, `+Y` up, `+Z` forward into screen).
pub fn look_at_view_matrix(eye: Vec3, target: Vec3, world_up: Vec3) -> Mat4 {
    let delta = target - eye;
    let forward = if delta.length_squared() > 1e-10 {
        delta.normalize()
    } else {
        Vec3::Z
    };
    let mut right = forward.cross(world_up);
    if right.length_squared() < 1e-10 {
        // Fallback when looking nearly parallel to world_up (e.g. Top/Bottom views).
        let alt_up = if forward.y.abs() > 0.9 {
            Vec3::Z
        } else {
            Vec3::NEG_Y
        };
        right = forward.cross(alt_up);
    }
    let right = right.normalize();
    let true_up = right.cross(forward).normalize();

    let tx = -right.dot(eye);
    let ty = -true_up.dot(eye);
    let tz = -forward.dot(eye);

    Mat4::from_cols(
        Vec4::new(right.x, true_up.x, forward.x, 0.0),
        Vec4::new(right.y, true_up.y, forward.y, 0.0),
        Vec4::new(right.z, true_up.z, forward.z, 0.0),
        Vec4::new(tx, ty, tz, 1.0),
    )
}

/// Builds a perspective projection matrix mapping view-space `+Z in [near, far]` to `wgpu` NDC `z in [0, 1]`.
pub fn perspective_projection_wgpu(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let near = near.max(0.01);
    let far = far.max(near + 1.0);
    let aspect = aspect.max(1e-4);
    let fy = 1.0
        / (fov_y_rad * 0.5)
            .clamp(1e-3, std::f32::consts::FRAC_PI_2 - 1e-3)
            .tan();
    let fx = fy / aspect;
    let a = far / (far - near);
    let b = -(far * near) / (far - near);

    Mat4::from_cols(
        Vec4::new(fx, 0.0, 0.0, 0.0),
        Vec4::new(0.0, fy, 0.0, 0.0),
        Vec4::new(0.0, 0.0, a, 1.0),
        Vec4::new(0.0, 0.0, b, 0.0),
    )
}

/// Builds an orthographic projection matrix mapping view-space `[-half_w, half_w] x [-half_h, half_h] x [near, far]`
/// into `wgpu` NDC `[-1, 1] x [-1, 1] x [0, 1]`.
pub fn orthographic_projection_wgpu(half_w: f32, half_h: f32, near: f32, far: f32) -> Mat4 {
    let half_w = half_w.max(1.0);
    let half_h = half_h.max(1.0);
    let span = (far - near).max(1.0);
    Mat4::from_cols(
        Vec4::new(1.0 / half_w, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 1.0 / half_h, 0.0, 0.0),
        Vec4::new(0.0, 0.0, 1.0 / span, 0.0),
        Vec4::new(0.0, 0.0, -near / span, 1.0),
    )
}

fn default_zoom_px(canvas_w: f64, focal_length_mm: f64, film_size_mm: f64) -> f64 {
    (canvas_w.max(1.0) * focal_length_mm.max(1.0)) / film_size_mm.max(1.0)
}

/// The camera's stored zoom in pixels: its own, or the one its lens gives on this canvas.
pub(crate) fn camera_zoom_px(camera: &Camera3D, canvas_w: f64) -> f64 {
    camera
        .zoom_px
        .unwrap_or_else(|| default_zoom_px(canvas_w, camera.focal_length_mm, camera.film_size_mm))
}

/// Evaluates an explicit `Camera3D` (1-node or 2-node, with animated lanes and optional 3D parent).
pub fn evaluate_camera_3d(scene: &Scene<'_>, camera: &Camera3D, frame: i64) -> Scene3dCameraState {
    let (cw, ch) = (scene.logical.0.max(1.0), scene.logical.1.max(1.0));
    let aspect = (cw / ch) as f32;

    let px = eval_scalar_lane(
        scene,
        &camera.id,
        camera.from,
        frame,
        &PropertyId::X,
        camera.position[0],
    );
    let py = eval_scalar_lane(
        scene,
        &camera.id,
        camera.from,
        frame,
        &PropertyId::Y,
        camera.position[1],
    );
    let pz = eval_scalar_lane(
        scene,
        &camera.id,
        camera.from,
        frame,
        &PropertyId::Z,
        camera.position[2],
    );
    let rx = eval_scalar_lane(
        scene,
        &camera.id,
        camera.from,
        frame,
        &PropertyId::RotationX,
        camera.rotation[0],
    );
    let ry = eval_scalar_lane(
        scene,
        &camera.id,
        camera.from,
        frame,
        &PropertyId::RotationY,
        camera.rotation[1],
    );
    let rz = eval_scalar_lane(
        scene,
        &camera.id,
        camera.from,
        frame,
        &PropertyId::RotationZ,
        camera.rotation[2],
    );
    let orient = eval_orientation_lane(scene, &camera.id, camera.from, frame, camera.orientation);

    let base_zoom = camera_zoom_px(camera, cw);
    let zoom_px = eval_scalar_lane(
        scene,
        &camera.id,
        camera.from,
        frame,
        &PropertyId::CameraZoom,
        base_zoom,
    )
    .max(1.0);
    let fov_y_rad = (2.0 * ((ch * 0.5) / zoom_px).atan()) as f32;

    let parent_world = camera
        .parent_id
        .as_deref()
        .map(|pid| world_matrix_3d(scene, pid, frame))
        .unwrap_or(Mat4::IDENTITY);

    let local_pos = Vec3::new(px as f32, py as f32, pz as f32);
    let local_rot = euler_zyx_quat(Vec3::new(
        orient[0] as f32,
        orient[1] as f32,
        orient[2] as f32,
    )) * euler_zyx_quat(Vec3::new(rx as f32, ry as f32, rz as f32));

    let eye_world = parent_world.transform_point3(local_pos);
    let view = match camera.mode {
        CameraNodeMode::TwoNode => {
            let local_poi = Vec3::new(
                camera.point_of_interest[0] as f32,
                camera.point_of_interest[1] as f32,
                camera.point_of_interest[2] as f32,
            );
            let poi_world = parent_world.transform_point3(local_poi);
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

    let focus_distance = eval_scalar_lane(
        scene,
        &camera.id,
        camera.from,
        frame,
        &PropertyId::CameraFocusDistance,
        camera.dof.focus_distance,
    )
    .max(1.0) as f32;
    let aperture = eval_scalar_lane(
        scene,
        &camera.id,
        camera.from,
        frame,
        &PropertyId::CameraAperture,
        camera.dof.aperture,
    )
    .max(0.0) as f32;
    let blur_level = eval_scalar_lane(
        scene,
        &camera.id,
        camera.from,
        frame,
        &PropertyId::CameraBlurLevel,
        camera.dof.blur_level,
    )
    .max(0.0) as f32;

    Scene3dCameraState {
        view: view.to_cols_array(),
        projection: projection.to_cols_array(),
        view_proj: view_proj.to_cols_array(),
        eye_world: eye_world.to_array(),
        near_plane: near,
        far_plane: far,
        focal_length_px: zoom_px as f32,
        dof_enabled: camera.dof.enabled && aperture > 0.0 && blur_level > 0.0,
        focus_distance,
        aperture,
        blur_level,
        f_stop: camera.dof.f_stop.max(0.1) as f32,
        is_orthographic: false,
        view_preset: CameraViewPreset::ActiveCamera,
    }
}

/// Evaluates the camera matrices for any multi-camera preset (`ActiveCamera`, `Top`, `Front`, `Left`, `CustomView1`..`3`).
pub fn resolve_camera_state(
    scene: &Scene<'_>,
    frame: i64,
    view_preset: CameraViewPreset,
    custom_orbit: Option<CustomCameraOrbit>,
) -> Scene3dCameraState {
    let (cw, ch) = (scene.logical.0.max(1.0), scene.logical.1.max(1.0));
    let aspect = (cw / ch) as f32;
    let default_zoom = default_zoom_px(cw, 50.0, 36.0);

    match view_preset {
        CameraViewPreset::ActiveCamera => {
            if let Some(cam) = scene.timeline.active_camera(frame) {
                evaluate_camera_3d(scene, cam, frame)
            } else {
                let fallback = Camera3D::with_defaults("__default__", "", 0, i64::MAX / 4, cw);
                evaluate_camera_3d(scene, &fallback, frame)
            }
        }
        CameraViewPreset::Top
        | CameraViewPreset::Bottom
        | CameraViewPreset::Front
        | CameraViewPreset::Back
        | CameraViewPreset::Left
        | CameraViewPreset::Right => {
            // Orthographic inspection cameras centered on the composition origin.
            let ortho_span = cw.max(ch) as f32 * 1.25;
            let half_h = ortho_span * 0.5;
            let half_w = half_h * aspect;
            let dist = ortho_span * 4.0;
            let (eye, up) = match view_preset {
                CameraViewPreset::Top => (Vec3::new(0.0, -dist, 0.0), Vec3::Z),
                CameraViewPreset::Bottom => (Vec3::new(0.0, dist, 0.0), Vec3::NEG_Z),
                CameraViewPreset::Front => (Vec3::new(0.0, 0.0, -dist), Vec3::NEG_Y),
                CameraViewPreset::Back => (Vec3::new(0.0, 0.0, dist), Vec3::NEG_Y),
                CameraViewPreset::Left => (Vec3::new(-dist, 0.0, 0.0), Vec3::NEG_Y),
                CameraViewPreset::Right => (Vec3::new(dist, 0.0, 0.0), Vec3::NEG_Y),
                _ => (Vec3::new(0.0, 0.0, -dist), Vec3::NEG_Y),
            };
            let near = 1.0_f32;
            let far = dist * 2.0 + ortho_span * 4.0;
            let view = look_at_view_matrix(eye, Vec3::ZERO, up);
            let projection = orthographic_projection_wgpu(half_w, half_h, near, far);
            let view_proj = projection * view;
            Scene3dCameraState {
                view: view.to_cols_array(),
                projection: projection.to_cols_array(),
                view_proj: view_proj.to_cols_array(),
                eye_world: eye.to_array(),
                near_plane: near,
                far_plane: far,
                focal_length_px: default_zoom as f32,
                dof_enabled: false,
                focus_distance: dist,
                aperture: 0.0,
                blur_level: 0.0,
                f_stop: 2.8,
                is_orthographic: true,
                view_preset,
            }
        }
        CameraViewPreset::CustomView1
        | CameraViewPreset::CustomView2
        | CameraViewPreset::CustomView3 => {
            let orbit = custom_orbit.unwrap_or_else(|| match view_preset {
                CameraViewPreset::CustomView1 => CustomCameraOrbit {
                    yaw_deg: -35.0,
                    pitch_deg: 25.0,
                    distance: default_zoom * 1.15,
                    target: [0.0, 0.0, 0.0],
                },
                CameraViewPreset::CustomView2 => CustomCameraOrbit {
                    yaw_deg: 40.0,
                    pitch_deg: 20.0,
                    distance: default_zoom * 1.25,
                    target: [0.0, 0.0, 0.0],
                },
                _ => CustomCameraOrbit {
                    yaw_deg: -55.0,
                    pitch_deg: 45.0,
                    distance: default_zoom * 1.4,
                    target: [0.0, 0.0, 0.0],
                },
            });
            let yaw = (orbit.yaw_deg as f32).to_radians();
            let pitch = (orbit.pitch_deg as f32).clamp(-85.0, 85.0).to_radians();
            let dist = (orbit.distance as f32).max(10.0);
            let target = Vec3::new(
                orbit.target[0] as f32,
                orbit.target[1] as f32,
                orbit.target[2] as f32,
            );
            // Orbit around target in AE world (+X right, +Y down, +Z into screen).
            let eye = target
                + Vec3::new(
                    dist * pitch.cos() * yaw.sin(),
                    -dist * pitch.sin(),
                    -dist * pitch.cos() * yaw.cos(),
                );
            let near = 1.0_f32;
            let far = 100_000.0_f32;
            let fov_y_rad = (2.0 * ((ch * 0.5) / default_zoom).atan()) as f32;
            let view = look_at_view_matrix(eye, target, Vec3::NEG_Y);
            let projection = perspective_projection_wgpu(fov_y_rad, aspect, near, far);
            let view_proj = projection * view;
            Scene3dCameraState {
                view: view.to_cols_array(),
                projection: projection.to_cols_array(),
                view_proj: view_proj.to_cols_array(),
                eye_world: eye.to_array(),
                near_plane: near,
                far_plane: far,
                focal_length_px: default_zoom as f32,
                dof_enabled: false,
                focus_distance: dist,
                aperture: 0.0,
                blur_level: 0.0,
                f_stop: 2.8,
                is_orthographic: false,
                view_preset,
            }
        }
    }
}

/// Projects a world-space point into `[x_px, y_px, ndc_z]` viewport coordinates (top-left origin).
pub fn project_point_to_viewport(
    view_proj: Mat4,
    world_pos: Vec3,
    viewport: (f32, f32),
) -> Option<[f32; 3]> {
    let clip = view_proj * Vec4::new(world_pos.x, world_pos.y, world_pos.z, 1.0);
    if clip.w.abs() < 1e-6 || clip.w < 0.0 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    let sx = (ndc.x * 0.5 + 0.5) * viewport.0;
    let sy = (0.5 - ndc.y * 0.5) * viewport.1;
    Some([sx, sy, ndc.z])
}

/// Returns `true` if the active draws at `frame` contain at least one 3D layer (or a collapsed
/// nested composition containing a 3D layer). When `false`, the engine takes the zero-overhead 2D path.
pub fn scene_has_3d(
    project: &Project,
    scene: &Scene<'_>,
    frame: i64,
    omit_guide_layers: bool,
) -> bool {
    let mut visited = HashSet::new();
    scene_has_3d_walk(project, scene, frame, omit_guide_layers, &mut visited, 0)
}

fn scene_has_3d_walk(
    project: &Project,
    scene: &Scene<'_>,
    frame: i64,
    omit_guide_layers: bool,
    visited: &mut HashSet<String>,
    depth: usize,
) -> bool {
    if depth > MAX_COLLAPSE_DEPTH {
        return false;
    }
    let draws = if omit_guide_layers {
        scene.timeline.draws_for_export(frame)
    } else {
        scene.timeline.draws_at(frame)
    };
    for draw in &draws {
        if let Draw::Layer(layer) = draw {
            if (layer.transform_3d.is_3d || matches!(layer.content, Content::GltfModel(_)))
                && !matches!(layer.content, Content::Null)
            {
                return true;
            }
            if layer.collapse_transformations
                && let Content::Composition { id, .. } = &layer.content
                && visited.insert(id.clone())
            {
                let has = scene
                    .inside(project, layer, frame)
                    .is_some_and(|(inner, local)| {
                        scene_has_3d_walk(
                            project,
                            &inner,
                            local,
                            omit_guide_layers,
                            visited,
                            depth + 1,
                        )
                    });
                visited.remove(id);
                if has {
                    return true;
                }
            }
        }
    }
    false
}

/// One 3D renderable layer inside a depth-buffered [`RenderBin::Bin3D`].
#[derive(Clone, Debug)]
pub struct Bin3DItem<'a> {
    pub layer: &'a Layer,
    /// Composition owning `layer` (`None` for the root timeline, `Some(cid)` when flattened from a collapsed precomp).
    pub comp_id: Option<String>,
    /// Local frame inside `comp_id` at which `layer` is evaluated.
    pub frame: i64,
    /// Fractional sub-frame offset inside `comp_id` (`0.0` outside 3D motion-blur sampling).
    pub subframe_offset: f64,
    /// Index in the owning scene's `draws` slice (used when non-collapsed).
    pub draw_index: usize,
    /// Full 3D world matrix (local-to-world, including any collapsed parent precomp matrices).
    pub world_matrix: Mat4,
    /// Unscaled local layer box dimensions in composition pixels.
    pub size: (f64, f64),
    /// Effective opacity (multiplied through collapsed precomp ancestors).
    pub opacity: f32,
    pub blend_mode: u32,
}

/// One contiguous segment of a scene after AE-style 2D/3D bin splitting.
#[derive(Clone, Debug)]
pub enum RenderBin<'a> {
    /// A single 2D draw item (2D layer, adjustment layer, or transition) that breaks 3D bins.
    Pass2D {
        draw_index: usize,
        /// Owning composition (`None` for the root scene, `Some(cid)` when emitted from a collapsed precomp).
        comp_id: Option<String>,
        /// Local frame inside `comp_id` at which the 2D draw is evaluated.
        frame: i64,
        /// Fractional sub-frame offset inside `comp_id` (`0.0` outside 3D motion-blur sampling).
        subframe_offset: f64,
    },
    /// A contiguous group of 3D layers sharing one `Depth32Float` buffer and camera.
    /// When `isolated_barrier` is `true`, the bin holds a single 3D layer with Layer Styles or Track Matte
    /// that acts as a raster barrier between adjacent 3D bins.
    Bin3D {
        items: Vec<Bin3DItem<'a>>,
        isolated_barrier: bool,
    },
}

pub(crate) fn is_3d_raster_barrier(layer: &Layer) -> bool {
    any_enabled(&layer.layer_styles) || layer.track_matte.is_some()
}

/// Splits a scene's draws at `frame` into contiguous 2D passes and shared-depth 3D bins,
/// applying AE-style 2D/3D bin-splitting and 3D Collapse Transformations for nested precomps.
pub fn split_render_bins<'a>(
    project: &'a Project,
    scene: &Scene<'a>,
    frame: i64,
    omit_guide_layers: bool,
) -> Vec<RenderBin<'a>> {
    let draws = if omit_guide_layers {
        scene.timeline.draws_for_export(frame)
    } else {
        scene.timeline.draws_at(frame)
    };
    let mut bins: Vec<RenderBin<'a>> = Vec::new();
    let mut open_3d: Vec<Bin3DItem<'a>> = Vec::new();
    let mut visited_comps = HashSet::new();

    for (draw_index, draw) in draws.into_iter().enumerate() {
        match draw {
            Draw::Adjustment(_) | Draw::Transition(_) => {
                flush_3d_bin(&mut open_3d, &mut bins);
                bins.push(RenderBin::Pass2D {
                    draw_index,
                    comp_id: scene.comp.map(str::to_owned),
                    frame,
                    subframe_offset: scene.subframe_offset,
                });
            }
            Draw::Layer(layer) => {
                // 3D Nulls participate in parent chains but do not render geometry or split 3D bins.
                if matches!(layer.content, Content::Null) {
                    if !layer.transform_3d.is_3d {
                        flush_3d_bin(&mut open_3d, &mut bins);
                        bins.push(RenderBin::Pass2D {
                            draw_index,
                            comp_id: scene.comp.map(str::to_owned),
                            frame,
                            subframe_offset: scene.subframe_offset,
                        });
                    }
                    continue;
                }

                // Collapsed 3D precomp: flatten nested 3D children into the parent's active 3D bin.
                if layer.collapse_transformations
                    && let Content::Composition { id, .. } = &layer.content
                    && (layer.transform_3d.is_3d
                        || scene
                            .inside(project, layer, frame)
                            .is_some_and(|(inner, local)| {
                                scene_has_3d(project, &inner, local, omit_guide_layers)
                            }))
                {
                    if is_3d_raster_barrier(layer) {
                        flush_3d_bin(&mut open_3d, &mut bins);
                    }
                    let precomp_world = world_matrix_3d(scene, &layer.id, frame);
                    let precomp_opacity = layer_opacity(scene, layer, frame);
                    if visited_comps.insert(id.clone()) {
                        if let Some((inner, local_frame)) = scene.inside(project, layer, frame) {
                            collect_collapsed_precomp(
                                project,
                                &inner,
                                id,
                                local_frame,
                                omit_guide_layers,
                                precomp_world,
                                precomp_opacity,
                                &mut open_3d,
                                &mut bins,
                                &mut visited_comps,
                                1,
                            );
                        }
                        visited_comps.remove(id);
                    }
                    if is_3d_raster_barrier(layer) {
                        flush_3d_bin(&mut open_3d, &mut bins);
                    }
                    continue;
                }

                if !layer.transform_3d.is_3d && !matches!(layer.content, Content::GltfModel(_)) {
                    flush_3d_bin(&mut open_3d, &mut bins);
                    bins.push(RenderBin::Pass2D {
                        draw_index,
                        comp_id: scene.comp.map(str::to_owned),
                        frame,
                        subframe_offset: scene.subframe_offset,
                    });
                    continue;
                }

                let local = resolve_layer_transform_3d(scene, layer, frame);
                let item = Bin3DItem {
                    layer,
                    comp_id: scene.comp.map(str::to_owned),
                    frame,
                    subframe_offset: scene.subframe_offset,
                    draw_index,
                    world_matrix: world_matrix_3d(scene, &layer.id, frame),
                    size: (local.width, local.height),
                    opacity: local.opacity,
                    blend_mode: layer.blend_mode,
                };

                if is_3d_raster_barrier(layer) {
                    // A 3D layer with Layer Styles or Track Matte splits adjacent 3D bins.
                    flush_3d_bin(&mut open_3d, &mut bins);
                    bins.push(RenderBin::Bin3D {
                        items: vec![item],
                        isolated_barrier: true,
                    });
                } else {
                    open_3d.push(item);
                }
            }
        }
    }

    flush_3d_bin(&mut open_3d, &mut bins);
    bins
}

#[allow(clippy::too_many_arguments)]
fn collect_collapsed_precomp<'a>(
    project: &'a Project,
    inner: &Scene<'a>,
    comp_id: &str,
    local_frame: i64,
    omit_guide_layers: bool,
    parent_world: Mat4,
    parent_opacity: f32,
    open_3d: &mut Vec<Bin3DItem<'a>>,
    bins: &mut Vec<RenderBin<'a>>,
    visited_comps: &mut HashSet<String>,
    depth: usize,
) {
    if depth > MAX_COLLAPSE_DEPTH {
        return;
    }
    let draws = if omit_guide_layers {
        inner.timeline.draws_for_export(local_frame)
    } else {
        inner.timeline.draws_at(local_frame)
    };
    for (draw_index, draw) in draws.into_iter().enumerate() {
        match draw {
            Draw::Adjustment(_) | Draw::Transition(_) => {
                // An adjustment/transition inside a collapsed precomp splits the active 3D bin and renders in 2D.
                flush_3d_bin(open_3d, bins);
                bins.push(RenderBin::Pass2D {
                    draw_index,
                    comp_id: Some(comp_id.to_owned()),
                    frame: local_frame,
                    subframe_offset: inner.subframe_offset,
                });
            }
            Draw::Layer(child) => {
                if matches!(child.content, Content::Null) {
                    continue;
                }
                if child.collapse_transformations
                    && let Content::Composition { id: sub_id, .. } = &child.content
                    && visited_comps.insert(sub_id.clone())
                {
                    let sub_world = parent_world * world_matrix_3d(inner, &child.id, local_frame);
                    let sub_opacity = parent_opacity * layer_opacity(inner, child, local_frame);
                    if let Some((sub_scene, sub_frame)) = inner.inside(project, child, local_frame)
                    {
                        collect_collapsed_precomp(
                            project,
                            &sub_scene,
                            sub_id,
                            sub_frame,
                            omit_guide_layers,
                            sub_world,
                            sub_opacity,
                            open_3d,
                            bins,
                            visited_comps,
                            depth + 1,
                        );
                    }
                    visited_comps.remove(sub_id);
                    continue;
                }
                if !child.transform_3d.is_3d {
                    // A 2D layer inside a collapsed precomp splits the active 3D bin and renders in 2D.
                    flush_3d_bin(open_3d, bins);
                    bins.push(RenderBin::Pass2D {
                        draw_index,
                        comp_id: Some(comp_id.to_owned()),
                        frame: local_frame,
                        subframe_offset: inner.subframe_offset,
                    });
                    continue;
                }
                let local = resolve_layer_transform_3d(inner, child, local_frame);
                let item = Bin3DItem {
                    layer: child,
                    comp_id: Some(comp_id.to_owned()),
                    frame: local_frame,
                    subframe_offset: inner.subframe_offset,
                    draw_index,
                    world_matrix: parent_world * world_matrix_3d(inner, &child.id, local_frame),
                    size: (local.width, local.height),
                    opacity: (parent_opacity * local.opacity).clamp(0.0, 1.0),
                    blend_mode: child.blend_mode,
                };
                if is_3d_raster_barrier(child) {
                    flush_3d_bin(open_3d, bins);
                    bins.push(RenderBin::Bin3D {
                        items: vec![item],
                        isolated_barrier: true,
                    });
                } else {
                    open_3d.push(item);
                }
            }
        }
    }
}

fn flush_3d_bin<'a>(open_3d: &mut Vec<Bin3DItem<'a>>, bins: &mut Vec<RenderBin<'a>>) {
    if !open_3d.is_empty() {
        bins.push(RenderBin::Bin3D {
            items: std::mem::take(open_3d),
            isolated_barrier: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::SCHEMA_VERSION;

    fn parse(json: &str) -> Project {
        Project::parse(json).unwrap_or_else(|e| panic!("parse failed: {}", e.0))
    }

    #[test]
    fn default_camera_maps_z0_canvas_corners_to_exact_ndc() {
        let proj = parse(&format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1920, "height": 1080, "fps": 30}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [],
                    "transitions": [],
                    "keyframes": []
                }}
            }}"#
        ));
        let scene = Scene::root(&proj);
        let cam = resolve_camera_state(&scene, 0, CameraViewPreset::ActiveCamera, None);
        let vp = Mat4::from_cols_array(&cam.view_proj);

        // Top-right corner (+W/2, -H/2, 0) -> NDC (+1, +1) -> viewport (1920, 0).
        let tr = project_point_to_viewport(vp, Vec3::new(960.0, -540.0, 0.0), (1920.0, 1080.0))
            .expect("top-right");
        assert!((tr[0] - 1920.0).abs() < 1e-2, "tr.x={}", tr[0]);
        assert!(tr[1].abs() < 1e-2, "tr.y={}", tr[1]);

        // Bottom-left corner (-W/2, +H/2, 0) -> NDC (-1, -1) -> viewport (0, 1080).
        let bl = project_point_to_viewport(vp, Vec3::new(-960.0, 540.0, 0.0), (1920.0, 1080.0))
            .expect("bottom-left");
        assert!(bl[0].abs() < 1e-2, "bl.x={}", bl[0]);
        assert!((bl[1] - 1080.0).abs() < 1e-2, "bl.y={}", bl[1]);

        // Closer plane (z = -200) has smaller NDC depth than z = 0, and z = +200 has larger NDC depth.
        let near_pt = project_point_to_viewport(vp, Vec3::new(0.0, 0.0, -200.0), (1920.0, 1080.0))
            .expect("near");
        let mid_pt =
            project_point_to_viewport(vp, Vec3::new(0.0, 0.0, 0.0), (1920.0, 1080.0)).expect("mid");
        let far_pt = project_point_to_viewport(vp, Vec3::new(0.0, 0.0, 200.0), (1920.0, 1080.0))
            .expect("far");
        assert!(near_pt[2] < mid_pt[2] && mid_pt[2] < far_pt[2]);
    }

    #[test]
    fn nested_3d_null_to_3d_layer_to_2node_camera_oracle() {
        let proj = parse(&format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1280, "height": 720, "fps": 30}},
                "timeline": {{
                    "tracks": [
                        {{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}
                    ],
                    "items": [
                        {{
                            "id": "null3d", "type": "null", "trackId": "t0", "from": 0, "durationInFrames": 60,
                            "transform3d": {{
                                "is3d": true,
                                "position": [100.0, 0.0, 50.0],
                                "rotation": [0.0, 90.0, 0.0]
                            }}
                        }},
                        {{
                            "id": "child3d", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 60,
                            "shapeType": "rectangle",
                            "transform": {{"x": 0, "y": 0, "width": 200, "height": 200, "rotation": 0, "opacity": 1}},
                            "transform3d": {{
                                "is3d": true,
                                "position": [0.0, 0.0, 200.0]
                            }},
                            "transformParent": {{
                                "parentItemId": "null3d",
                                "parentReference": {{"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0}},
                                "childLocalReference": {{"x": 0, "y": 0, "width": 200, "height": 200, "rotation": 0}},
                                "childWorldReference": {{"x": 0, "y": 0, "width": 200, "height": 200, "rotation": 0}}
                            }}
                        }}
                    ],
                    "cameras": [
                        {{
                            "id": "cam1", "name": "Main", "trackId": "t0", "from": 0, "durationInFrames": 60,
                            "mode": "twoNode",
                            "position": [300.0, 0.0, -800.0],
                            "pointOfInterest": [300.0, 0.0, 50.0],
                            "focalLengthMm": 50.0,
                            "filmSizeMm": 36.0
                        }}
                    ],
                    "transitions": [],
                    "keyframes": []
                }}
            }}"#
        ));
        let scene = Scene::root(&proj);
        // Null is at (100, 0, 50) rotated +90 deg around Y.
        // In right-handed rotation around Y (glam::Quat::from_rotation_y(+90 deg)):
        // (0, 0, 200) -> (+200, 0, 0), so child world origin = (100 + 200, 0, 50) = (300, 0, 50)!
        let child_world = world_matrix_3d(&scene, "child3d", 0);
        let origin = child_world.transform_point3(Vec3::ZERO);
        assert!((origin.x - 300.0).abs() < 1e-3, "origin={origin:?}");
        assert!(origin.y.abs() < 1e-3, "origin={origin:?}");
        assert!((origin.z - 50.0).abs() < 1e-3, "origin={origin:?}");

        // 2-node camera at (300, 0, -800) looking directly at POI (300, 0, 50) must project child origin to canvas center!
        let cam = resolve_camera_state(&scene, 0, CameraViewPreset::ActiveCamera, None);
        let vp = Mat4::from_cols_array(&cam.view_proj);
        let projected = project_point_to_viewport(vp, origin, (1280.0, 720.0)).expect("projected");
        assert!((projected[0] - 640.0).abs() < 1e-2, "px={}", projected[0]);
        assert!((projected[1] - 360.0).abs() < 1e-2, "py={}", projected[1]);
    }

    #[test]
    fn bin_splitting_handles_contiguous_3d_2d_adjustments_styles_and_collapsed_precomps() {
        // Case 1: 3D + 3D -> 1 unified Bin3D.
        let p_two_3d = parse(&format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 640, "height": 360, "fps": 30}},
                "timeline": {{
                    "tracks": [
                        {{"id": "t1", "name": "V2", "kind": "video", "order": 0, "items": []}},
                        {{"id": "t0", "name": "V1", "kind": "video", "order": 1, "items": []}}
                    ],
                    "items": [
                        {{"id": "a", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 30, "shapeType": "rectangle", "transform3d": {{"is3d": true}}}},
                        {{"id": "b", "type": "shape", "trackId": "t1", "from": 0, "durationInFrames": 30, "shapeType": "rectangle", "transform3d": {{"is3d": true}}}}
                    ],
                    "transitions": [], "keyframes": []
                }}
            }}"#
        ));
        let bins = split_render_bins(&p_two_3d, &Scene::root(&p_two_3d), 0, false);
        assert_eq!(bins.len(), 1);
        match &bins[0] {
            RenderBin::Bin3D {
                items,
                isolated_barrier,
            } => {
                assert!(!isolated_barrier);
                assert_eq!(items.len(), 2);
            }
            other => panic!("expected Bin3D, got {other:?}"),
        }

        // Case 2: 3D + 2D + 3D -> 3 bins (Bin3D, Pass2D, Bin3D).
        let p_2d_split = parse(&format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 640, "height": 360, "fps": 30}},
                "timeline": {{
                    "tracks": [
                        {{"id": "t2", "name": "V3", "kind": "video", "order": 0, "items": []}},
                        {{"id": "t1", "name": "V2", "kind": "video", "order": 1, "items": []}},
                        {{"id": "t0", "name": "V1", "kind": "video", "order": 2, "items": []}}
                    ],
                    "items": [
                        {{"id": "a", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 30, "shapeType": "rectangle", "transform3d": {{"is3d": true}}}},
                        {{"id": "mid", "type": "shape", "trackId": "t1", "from": 0, "durationInFrames": 30, "shapeType": "rectangle"}},
                        {{"id": "b", "type": "shape", "trackId": "t2", "from": 0, "durationInFrames": 30, "shapeType": "rectangle", "transform3d": {{"is3d": true}}}}
                    ],
                    "transitions": [], "keyframes": []
                }}
            }}"#
        ));
        let bins = split_render_bins(&p_2d_split, &Scene::root(&p_2d_split), 0, false);
        assert_eq!(bins.len(), 3);
        assert!(matches!(bins[0], RenderBin::Bin3D { .. }));
        assert!(matches!(bins[1], RenderBin::Pass2D { .. }));
        assert!(matches!(bins[2], RenderBin::Bin3D { .. }));

        // Case 3: 3D + Adjustment + 3D -> 3 bins.
        let p_adj_split = parse(&format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 640, "height": 360, "fps": 30}},
                "timeline": {{
                    "tracks": [
                        {{"id": "t2", "name": "V3", "kind": "video", "order": 0, "items": []}},
                        {{"id": "t1", "name": "Adj", "kind": "video", "order": 1, "items": []}},
                        {{"id": "t0", "name": "V1", "kind": "video", "order": 2, "items": []}}
                    ],
                    "items": [
                        {{"id": "a", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 30, "shapeType": "rectangle", "transform3d": {{"is3d": true}}}},
                        {{"id": "adj", "type": "adjustment", "trackId": "t1", "from": 0, "durationInFrames": 30, "effects": []}},
                        {{"id": "b", "type": "shape", "trackId": "t2", "from": 0, "durationInFrames": 30, "shapeType": "rectangle", "transform3d": {{"is3d": true}}}}
                    ],
                    "transitions": [], "keyframes": []
                }}
            }}"#
        ));
        let bins = split_render_bins(&p_adj_split, &Scene::root(&p_adj_split), 0, false);
        assert_eq!(bins.len(), 3);
        assert!(matches!(bins[0], RenderBin::Bin3D { .. }));
        assert!(matches!(bins[1], RenderBin::Pass2D { .. }));
        assert!(matches!(bins[2], RenderBin::Bin3D { .. }));

        // Case 4: 3D + CollapsedPrecomp(3D + 3D) -> 1 unified Bin3D with 3 items inheriting precomp world matrix!
        let p_collapsed = parse(&format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 640, "height": 360, "fps": 30}},
                "timeline": {{
                    "tracks": [
                        {{"id": "t1", "name": "V2", "kind": "video", "order": 0, "items": []}},
                        {{"id": "t0", "name": "V1", "kind": "video", "order": 1, "items": []}}
                    ],
                    "items": [
                        {{"id": "root3d", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 30, "shapeType": "rectangle", "transform3d": {{"is3d": true}}}},
                        {{
                            "id": "pre", "type": "composition", "trackId": "t1", "compositionId": "sub",
                            "from": 0, "durationInFrames": 30, "compositionWidth": 640, "compositionHeight": 360,
                            "collapseTransformations": true,
                            "transform3d": {{"is3d": true, "position": [0.0, 0.0, 100.0]}}
                        }}
                    ],
                    "transitions": [], "keyframes": [],
                    "compositions": [{{
                        "id": "sub", "name": "sub", "fps": 30, "width": 640, "height": 360, "durationInFrames": 30,
                        "tracks": [
                            {{"id": "st1", "name": "SV2", "kind": "video", "order": 0, "items": []}},
                            {{"id": "st0", "name": "SV1", "kind": "video", "order": 1, "items": []}}
                        ],
                        "items": [
                            {{"id": "c1", "type": "shape", "trackId": "st0", "from": 0, "durationInFrames": 30, "shapeType": "rectangle", "transform3d": {{"is3d": true, "position": [0.0, 0.0, 25.0]}}}},
                            {{"id": "c2", "type": "shape", "trackId": "st1", "from": 0, "durationInFrames": 30, "shapeType": "rectangle", "transform3d": {{"is3d": true, "position": [0.0, 0.0, 50.0]}}}}
                        ],
                        "transitions": [], "keyframes": []
                    }}]
                }}
            }}"#
        ));
        let bins = split_render_bins(&p_collapsed, &Scene::root(&p_collapsed), 0, false);
        assert_eq!(
            bins.len(),
            1,
            "collapsed 3D precomp merges into parent 3D bin"
        );
        match &bins[0] {
            RenderBin::Bin3D { items, .. } => {
                assert_eq!(items.len(), 3);
                assert_eq!(items[0].layer.id, "root3d");
                assert_eq!(items[1].layer.id, "c1");
                assert_eq!(items[2].layer.id, "c2");
                // c1 inherits precomp +100 Z + own +25 Z = +125 Z!
                let c1_pos = items[1].world_matrix.transform_point3(Vec3::ZERO);
                assert!((c1_pos.z - 125.0).abs() < 1e-3, "c1_pos={c1_pos:?}");
                let c2_pos = items[2].world_matrix.transform_point3(Vec3::ZERO);
                assert!((c2_pos.z - 150.0).abs() < 1e-3, "c2_pos={c2_pos:?}");
            }
            other => panic!("expected unified Bin3D, got {other:?}"),
        }
    }

    #[test]
    fn gpu_09_collapsed_precomp_emits_pass2d_for_inner_2d_layers_instead_of_dropping() {
        let p = parse(&format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "id": "collapsed-2d",
                "name": "Collapsed 2D",
                "metadata": {{"width": 640, "height": 360, "fps": 30}},
                "timeline": {{
                    "tracks": [
                        {{"id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true}}
                    ],
                    "items": [
                        {{
                            "id": "inst", "type": "composition", "trackId": "t0",
                            "from": 0, "durationInFrames": 30,
                            "compositionId": "sub", "compositionWidth": 640, "compositionHeight": 360,
                            "collapseTransformations": true,
                            "transform3d": {{"is3d": true, "position": [0.0, 0.0, 100.0]}}
                        }}
                    ],
                    "transitions": [], "keyframes": [],
                    "compositions": [{{
                        "id": "sub", "name": "Sub", "width": 640, "height": 360, "fps": 30, "durationInFrames": 30,
                        "tracks": [
                            {{"id": "st0", "name": "S1", "kind": "video", "order": 0, "visible": true}},
                            {{"id": "st1", "name": "S2", "kind": "video", "order": 1, "visible": true}}
                        ],
                        "items": [
                            {{"id": "c3d", "type": "shape", "trackId": "st0", "from": 0, "durationInFrames": 30, "shapeType": "rectangle", "transform3d": {{"is3d": true, "position": [0.0, 0.0, 25.0]}}}},
                            {{"id": "c2d", "type": "shape", "trackId": "st1", "from": 0, "durationInFrames": 30, "shapeType": "rectangle"}}
                        ],
                        "transitions": [], "keyframes": []
                    }}]
                }}
            }}"#
        ));
        let bins = split_render_bins(&p, &Scene::root(&p), 0, false);
        assert!(
            bins.iter().any(|b| matches!(
                b,
                RenderBin::Pass2D { comp_id: Some(id), .. } if id == "sub"
            )),
            "collapsed 3D precomp must emit Pass2D for inner 2D layers instead of dropping them: {bins:?}"
        );
    }
}
