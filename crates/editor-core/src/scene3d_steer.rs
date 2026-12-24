//! Moves a camera the way an operator does: around a point, along the picture, toward a layer.
//! Every move reads the camera's values at a frame and returns the new ones. The work is done in
//! the scene's space, so a camera with a parent goes where the picture says.

use crate::compose::Scene;
use crate::project::{Camera3D, CameraNodeMode};
use crate::scene3d_camera::{CameraValues, camera_parent, camera_values};
use glam::{DMat3, DMat4, DQuat, DVec2, DVec3, EulerRot};

/// The part of the picture a framed layer fills.
pub(crate) const FILL: f64 = 0.9;
/// A two-node camera has no way up when it looks straight up or down, so it stops short of that.
const STEEPEST: f64 = 89.5;

/// The picture's axes in the scene.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ViewAxes {
    pub right: DVec3,
    pub up: DVec3,
    pub forward: DVec3,
}

impl ViewAxes {
    /// The axes of a view along `forward` with `up` as close to the top of the picture as it goes.
    fn looking(forward: DVec3, up: DVec3) -> Self {
        let mut right = forward.cross(up);
        if right.length_squared() < 1e-10 {
            // Straight up or down, as `look_at_view_matrix` chooses.
            right = forward.cross(if forward.y.abs() > 0.9 {
                DVec3::Z
            } else {
                DVec3::NEG_Y
            });
        }
        let right = right.normalize();
        Self {
            right,
            up: right.cross(forward).normalize(),
            forward,
        }
    }

    /// The axes of an inspection view from its matrix.
    pub(crate) fn of_view(view: &[f32; 16]) -> Self {
        let row = |i: usize| {
            DVec3::new(view[i].into(), view[i + 4].into(), view[i + 8].into()).normalize()
        };
        Self {
            right: row(0),
            up: row(1),
            forward: row(2),
        }
    }

    /// Turned clockwise around the optical axis, as the operator sees it.
    fn rolled(self, radians: f64) -> Self {
        let turn = DQuat::from_axis_angle(self.forward, radians);
        Self {
            right: turn * self.right,
            up: turn * self.up,
            forward: self.forward,
        }
    }

    /// How far the picture is rolled against `level`, clockwise.
    fn roll_against(&self, level: &Self) -> f64 {
        (-self.right.dot(level.up)).atan2(self.right.dot(level.right))
    }
}

/// The least distance from `centre` at which an eye that looks along `axes` has every point in the
/// picture. `half` is half the picture divided by the zoom.
pub(crate) fn distance_to_hold(
    points: impl IntoIterator<Item = DVec3>,
    centre: DVec3,
    axes: &ViewAxes,
    half: DVec2,
    perspective: bool,
) -> f64 {
    points.into_iter().fold(0.0, |distance: f64, point| {
        let from = point - centre;
        let across = (from.dot(axes.right).abs() / (half.x * FILL))
            .max(from.dot(axes.up).abs() / (half.y * FILL));
        let nearer = if perspective {
            from.dot(axes.forward)
        } else {
            0.0
        };
        distance.max(across - nearer)
    })
}

/// Degrees of the X, then Y, then Z turn that make `turn`, the closest ones to `previous`.
fn euler_near(turn: DQuat, previous: [f64; 3]) -> [f64; 3] {
    let m = DMat3::from_quat(turn);
    let across = m.x_axis.x.hypot(m.x_axis.y);
    let y = (-m.x_axis.z).atan2(across).to_degrees();
    let nearest =
        |angle: f64, axis: usize| angle + ((previous[axis] - angle) / 360.0).round() * 360.0;
    if across < 1e-9 {
        // X and Z turn around the same axis here: X stays and Z takes all of it.
        let (sin, cos) = (m.y_axis.x, m.y_axis.y);
        let z = if y > 0.0 {
            previous[0] - sin.atan2(cos).to_degrees()
        } else {
            (-sin).atan2(cos).to_degrees() - previous[0]
        };
        return [previous[0], nearest(y, 1), nearest(z, 2)];
    }
    let x = m.y_axis.z.atan2(m.z_axis.z).to_degrees();
    let z = m.x_axis.y.atan2(m.x_axis.x).to_degrees();
    let same = [nearest(x, 0), nearest(y, 1), nearest(z, 2)];
    let other = [
        nearest(x + 180.0, 0),
        nearest(180.0 - y, 1),
        nearest(z + 180.0, 2),
    ];
    let away = |angles: &[f64; 3]| -> f64 {
        angles
            .iter()
            .zip(&previous)
            .map(|(a, b)| (a - b) * (a - b))
            .sum()
    };
    if away(&other) < away(&same) {
        other
    } else {
        same
    }
}

fn euler_quat(deg: [f64; 3]) -> DQuat {
    let [x, y, z] = deg.map(f64::to_radians);
    DQuat::from_euler(EulerRot::ZYX, z, y, x)
}

/// A camera at one frame, in its scene.
pub(crate) struct CameraRig {
    mode: CameraNodeMode,
    pub values: CameraValues,
    parent: DMat4,
    to_parent: DMat4,
    /// Half the canvas divided by the zoom.
    half: DVec2,
}

impl CameraRig {
    /// `None` when the parent is scaled flat, so no value of the camera would move it out of there.
    pub(crate) fn at(scene: &Scene<'_>, camera: &Camera3D, frame: i64) -> Option<Self> {
        let values = camera_values(scene, camera, frame);
        let parent = camera_parent(scene, camera, frame).as_dmat4();
        let to_parent = parent.inverse();
        let canvas = DVec2::new(scene.logical.0.max(1.0), scene.logical.1.max(1.0));
        to_parent.is_finite().then_some(Self {
            mode: camera.mode,
            values,
            parent,
            to_parent,
            half: canvas * 0.5 / values.zoom_px,
        })
    }

    fn eye(&self) -> DVec3 {
        self.world(self.values.position)
    }

    fn world(&self, point: [f64; 3]) -> DVec3 {
        self.parent.transform_point3(DVec3::from_array(point))
    }

    fn local(&self, point: DVec3) -> [f64; 3] {
        self.to_parent.transform_point3(point).to_array()
    }

    /// Up in the scene. A two-node camera takes it from its parent.
    fn scene_up(&self) -> DVec3 {
        match self.mode {
            CameraNodeMode::OneNode => DVec3::NEG_Y,
            CameraNodeMode::TwoNode => self
                .parent
                .transform_vector3(DVec3::NEG_Y)
                .normalize_or(DVec3::NEG_Y),
        }
    }

    /// The camera's own turn on top of where its mode points it.
    fn own_turn(&self) -> DQuat {
        euler_quat(self.values.orientation) * euler_quat(self.values.rotation)
    }

    fn view(&self) -> ViewAxes {
        let turn = self.own_turn();
        match self.mode {
            CameraNodeMode::OneNode => {
                let axis = |v: DVec3| self.parent.transform_vector3(turn * v);
                let forward = axis(DVec3::Z).normalize_or(DVec3::Z);
                ViewAxes::looking(forward, axis(DVec3::NEG_Y).normalize_or(DVec3::NEG_Y))
            }
            CameraNodeMode::TwoNode => {
                let base = self.level();
                let axis = |v: DVec3| {
                    let v = turn * v;
                    base.right * v.x + base.up * v.y + base.forward * v.z
                };
                ViewAxes {
                    right: axis(DVec3::X),
                    up: axis(DVec3::Y),
                    forward: axis(DVec3::Z),
                }
            }
        }
    }

    /// The same view with a level horizon: for a two-node camera, the one toward its point of
    /// interest.
    fn level(&self) -> ViewAxes {
        match self.mode {
            CameraNodeMode::OneNode => {
                let view = self.view();
                if view.forward.cross(self.scene_up()).length_squared() < 1e-10 {
                    return view;
                }
                ViewAxes::looking(view.forward, self.scene_up())
            }
            CameraNodeMode::TwoNode => {
                let toward = self.world(self.values.point_of_interest) - self.eye();
                ViewAxes::looking(toward.normalize_or(DVec3::Z), self.scene_up())
            }
        }
    }

    /// What the camera turns around when nobody says: the point of interest, or the point in focus.
    pub(crate) fn default_pivot(&self) -> DVec3 {
        match self.mode {
            CameraNodeMode::OneNode => {
                self.eye() + self.view().forward * self.values.focus_distance
            }
            CameraNodeMode::TwoNode => self.world(self.values.point_of_interest),
        }
    }

    /// How far in front of the lens a point is.
    pub(crate) fn depth(&self, point: DVec3) -> f64 {
        (point - self.eye()).dot(self.view().forward)
    }

    /// The own turn that gives the picture `axes`, which look where the mode points the camera.
    fn rotation_toward(&self, axes: &ViewAxes) -> [f64; 3] {
        let total = match self.mode {
            CameraNodeMode::OneNode => {
                let local = |v: DVec3| self.to_parent.transform_vector3(v);
                let axes = ViewAxes::looking(local(axes.forward).normalize(), local(axes.up));
                DQuat::from_mat3(&DMat3::from_cols(axes.right, -axes.up, axes.forward))
            }
            CameraNodeMode::TwoNode => {
                let level = ViewAxes::looking(axes.forward, self.scene_up());
                DQuat::from_rotation_z(-axes.roll_against(&level))
            }
        };
        euler_near(
            euler_quat(self.values.orientation).inverse() * total,
            self.values.rotation,
        )
    }

    /// The turn for degrees to the right and up in the picture. It keeps the horizon as it is.
    fn turn(&self, yaw_deg: f64, pitch_deg: f64) -> DQuat {
        let level = self.level();
        let (sin, cos) = self.view().roll_against(&level).sin_cos();
        let yaw = yaw_deg * cos + pitch_deg * sin;
        let mut pitch = pitch_deg * cos - yaw_deg * sin;
        let up = self.scene_up();
        if self.mode == CameraNodeMode::TwoNode {
            let rise = level.forward.dot(up).clamp(-1.0, 1.0).asin().to_degrees();
            let steepest = rise.abs().max(STEEPEST);
            pitch = (rise + pitch).clamp(-steepest, steepest) - rise;
        }
        DQuat::from_axis_angle(-up, yaw.to_radians())
            * DQuat::from_axis_angle(level.right, pitch.to_radians())
    }

    /// Turns the whole camera around `pivot` and multiplies its distance to it.
    fn moved(&self, turn: DQuat, pivot: DVec3, stretch: f64) -> CameraValues {
        let place = |point: DVec3| pivot + turn * (point - pivot) * stretch;
        let mut next = self.values;
        next.position = self.local(place(self.eye()));
        match self.mode {
            CameraNodeMode::OneNode => {
                let view = self.view();
                next.rotation = self.rotation_toward(&ViewAxes {
                    right: turn * view.right,
                    up: turn * view.up,
                    forward: turn * view.forward,
                });
            }
            CameraNodeMode::TwoNode => {
                next.point_of_interest =
                    self.local(place(self.world(self.values.point_of_interest)));
            }
        }
        next
    }

    /// Positive yaw takes the camera to its right, positive pitch takes it up.
    pub(crate) fn orbit(&self, yaw_deg: f64, pitch_deg: f64, pivot: DVec3) -> CameraValues {
        self.moved(self.turn(-yaw_deg, -pitch_deg), pivot, 1.0)
    }

    /// Multiplies the distance to `pivot`, but never comes closer to it than a pixel.
    pub(crate) fn dolly(&self, factor: f64, pivot: DVec3) -> CameraValues {
        let least = (1.0 / self.eye().distance(pivot)).min(1.0);
        self.moved(DQuat::IDENTITY, pivot, factor.max(least))
    }

    /// Positive yaw looks to the right, positive pitch looks up, positive roll leans to the right.
    pub(crate) fn look(&self, yaw_deg: f64, pitch_deg: f64, roll_deg: f64) -> CameraValues {
        let turn = self.turn(yaw_deg, pitch_deg);
        let roll = roll_deg.to_radians();
        match self.mode {
            CameraNodeMode::OneNode => {
                let forward = turn * self.view().forward;
                self.moved(
                    DQuat::from_axis_angle(forward, roll) * turn,
                    self.eye(),
                    1.0,
                )
            }
            CameraNodeMode::TwoNode => {
                let mut next = self.moved(turn, self.eye(), 1.0);
                if roll != 0.0 {
                    next.rotation = euler_near(
                        euler_quat(self.values.orientation).inverse()
                            * self.own_turn()
                            * DQuat::from_rotation_z(-roll),
                        self.values.rotation,
                    );
                }
                next
            }
        }
    }

    /// Slides the camera along the picture until what is as deep as `pivot` has moved by `x`, `y`
    /// canvas pixels.
    pub(crate) fn pan(&self, x: f64, y: f64, pivot: DVec3) -> CameraValues {
        let view = self.view();
        let depth = self.depth(pivot);
        let depth = if depth > 1.0 {
            depth
        } else {
            pivot.distance(self.eye()).max(1.0)
        };
        let shift = (view.up * y - view.right * x) * (depth / self.values.zoom_px);
        let mut next = self.values;
        next.position = self.local(self.eye() + shift);
        if self.mode == CameraNodeMode::TwoNode {
            next.point_of_interest = self.local(self.world(self.values.point_of_interest) + shift);
        }
        next
    }

    /// Looks at `target` from `eye` with the horizon leaning as it did.
    fn facing(&self, eye: DVec3, target: DVec3, forward: DVec3) -> CameraValues {
        let roll = self.view().roll_against(&self.level());
        let axes = ViewAxes::looking(forward, self.scene_up()).rolled(roll);
        let mut next = self.values;
        next.position = self.local(eye);
        if self.mode == CameraNodeMode::TwoNode {
            next.point_of_interest = self.local(target);
        }
        next.rotation = self.rotation_toward(&axes);
        next
    }

    fn toward(&self, target: DVec3) -> DVec3 {
        (target - self.eye()).normalize_or(self.view().forward)
    }

    pub(crate) fn aim(&self, target: DVec3) -> CameraValues {
        self.facing(self.eye(), target, self.toward(target))
    }

    /// Looks at `centre` and goes as far from it as `points` need to fill the picture.
    pub(crate) fn frame(&self, centre: DVec3, points: &[DVec3]) -> CameraValues {
        let forward = self.toward(centre);
        let roll = self.view().roll_against(&self.level());
        let axes = ViewAxes::looking(forward, self.scene_up()).rolled(roll);
        let distance =
            distance_to_hold(points.iter().copied(), centre, &axes, self.half, true).max(1.0);
        self.facing(centre - forward * distance, centre, forward)
    }
}
