//! Where the 3D layers of a frame are on the canvas, for the handles and clicks of the preview.
//! It reads the matrices the renderer draws with, so the interface never projects on its own.

use crate::compose::Scene;
use crate::project::{Content, Draw, Layer};
use crate::scene3d::{
    is_3d_raster_barrier, resolve_camera_state, resolve_layer_transform_3d, world_matrix_3d,
};
use editor_types::scene3d::{CameraViewPreset, CustomCameraOrbit};
use glam::{DMat3, DVec3, Mat4, Vec4};
use serde::Serialize;

/// Points closer to the eye plane than this many pixels are cut away before the division, so an
/// outline that passes the camera keeps coordinates a screen can draw.
const NEAR_W: f32 = 1.0;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerLayout3d {
    pub id: String,
    /// Takes the layer's own `position` space (its parent's) to clip space, column-major.
    pub view_proj: [f32; 16],
    /// The layer's outline in canvas pixels, cut at the near plane; empty when it is behind it.
    pub outline: Vec<[f32; 2]>,
    /// Layers with the same number cover each other by depth; between others the later one covers.
    pub bin: u32,
    /// `a * x + b * y + c` at a point of the canvas grows as the layer's plane comes closer there,
    /// so a tilted floor is behind a card in one place and in front of it in another.
    pub nearness: [f64; 3],
    pub position: [f32; 3],
    pub anchor: [f32; 3],
    /// Percent.
    pub scale: [f32; 3],
    pub rotation: [f32; 3],
    pub orientation: [f32; 3],
}

/// The 3D layers drawn at `frame`, as seen by the active camera or by an inspection view.
pub fn layer_layouts_3d(
    scene: &Scene<'_>,
    frame: i64,
    view_preset: CameraViewPreset,
    custom_orbit: Option<CustomCameraOrbit>,
) -> Vec<LayerLayout3d> {
    let camera = resolve_camera_state(scene, frame, view_preset, custom_orbit);
    let view_proj = Mat4::from_cols_array(&camera.view_proj);
    let depth_view = camera
        .is_orthographic
        .then(|| Mat4::from_cols_array(&camera.view));
    let canvas = (
        scene.logical.0.max(1.0) as f32,
        scene.logical.1.max(1.0) as f32,
    );
    let mut bin = 0;
    let mut layouts = Vec::new();
    for draw in scene.timeline.draws_at(frame) {
        // The same cuts as `split_render_bins`: flat draws and masked or styled 3D layers.
        match draw {
            Draw::Layer(layer) if is_3d(layer) => {
                let alone = is_3d_raster_barrier(layer);
                bin += u32::from(alone);
                layouts.push(LayerLayout3d {
                    bin,
                    ..layout(scene, layer, frame, view_proj, depth_view, canvas)
                });
                bin += u32::from(alone);
            }
            _ => bin += 1,
        }
    }
    layouts
}

fn is_3d(layer: &Layer) -> bool {
    layer.transform_3d.is_3d || matches!(layer.content, Content::GltfModel(_))
}

fn layout(
    scene: &Scene<'_>,
    layer: &Layer,
    frame: i64,
    view_proj: Mat4,
    depth_view: Option<Mat4>,
    canvas: (f32, f32),
) -> LayerLayout3d {
    let local = resolve_layer_transform_3d(scene, layer, frame);
    let parent = layer
        .parent
        .as_ref()
        .and_then(|b| b.parent.as_deref())
        .map_or(Mat4::IDENTITY, |id| world_matrix_3d(scene, id, frame));
    let world = parent * local.local_matrix();
    let (w, h) = (local.width as f32 * 0.5, local.height as f32 * 0.5);
    let corners = [(-w, -h), (w, -h), (w, h), (-w, h)]
        .map(|(x, y)| view_proj * world * Vec4::new(x, y, 0.0, 1.0));
    // The drawing scale carries a flip as a minus sign; the stored one does not.
    let (flip_x, flip_y) = layer
        .transform
        .map_or((false, false), |t| (t.flip_horizontal, t.flip_vertical));
    let flip = |on: bool| if on { -1.0 } else { 1.0 };
    LayerLayout3d {
        id: layer.id.clone(),
        view_proj: (view_proj * parent).to_cols_array(),
        outline: outline(&corners, canvas),
        bin: 0,
        nearness: if matches!(layer.content, Content::GltfModel(_)) {
            // Its outline is the canvas and not the mesh, so any other layer there goes first.
            [0.0, 0.0, f64::from(f32::MIN)]
        } else {
            nearness(
                view_proj * world,
                depth_view.map(|view| view * world),
                canvas,
            )
        },
        position: local.position.to_array(),
        anchor: local.anchor.to_array(),
        scale: [
            local.scale.x * 100.0 * flip(flip_x),
            local.scale.y * 100.0 * flip(flip_y),
            local.scale.z * 100.0,
        ],
        rotation: local.rotation_deg.to_array(),
        orientation: local.orientation_deg.to_array(),
    }
}

/// The plane `z = 0` of a layer as a function of the canvas. A plane seen through a camera has a
/// reciprocal distance that is linear on the screen; without perspective the distance itself is.
fn nearness(clip: Mat4, view: Option<Mat4>, canvas: (f32, f32)) -> [f64; 3] {
    let column = |c: Vec4| DVec3::new(c.x.into(), c.y.into(), c.w.into());
    let to_clip = DMat3::from_cols(
        column(clip.x_axis),
        column(clip.y_axis),
        column(clip.w_axis),
    );
    let value = view.map_or(DVec3::Z, |v| {
        -DVec3::new(v.x_axis.z.into(), v.y_axis.z.into(), v.w_axis.z.into())
    });
    let plane = to_clip.inverse().transpose() * value;
    if !plane.is_finite() {
        // Seen exactly from the side: there is only the distance of its centre.
        let centre = value.z / f64::from(clip.w_axis.w);
        return [0.0, 0.0, if centre.is_finite() { centre } else { 0.0 }];
    }
    let (sx, sy) = (2.0 / f64::from(canvas.0), 2.0 / f64::from(canvas.1));
    [plane.x * sx, -plane.y * sy, plane.z - plane.x + plane.y]
}

/// The polygon in front of the camera, in canvas pixels.
fn outline(corners: &[Vec4; 4], canvas: (f32, f32)) -> Vec<[f32; 2]> {
    let seen = cut(&cut(corners, |p| p.w - NEAR_W), |p| p.z);
    seen.iter()
        .map(|p| {
            [
                (p.x / p.w * 0.5 + 0.5) * canvas.0,
                (0.5 - p.y / p.w * 0.5) * canvas.1,
            ]
        })
        .collect()
}

/// What is left of a polygon where `inside` is not negative.
fn cut(polygon: &[Vec4], inside: impl Fn(&Vec4) -> f32) -> Vec<Vec4> {
    let mut kept = Vec::with_capacity(polygon.len() + 1);
    for (i, a) in polygon.iter().enumerate() {
        let b = &polygon[(i + 1) % polygon.len()];
        let (da, db) = (inside(a), inside(b));
        if da >= 0.0 {
            kept.push(*a);
        }
        if (da >= 0.0) != (db >= 0.0) {
            kept.push(a.lerp(*b, da / (da - db)));
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Project, SCHEMA_VERSION};

    fn project(items: &str, cameras: &str, keyframes: &str) -> Project {
        let json = format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1000, "height": 500, "fps": 30}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [{items}], "cameras": [{cameras}], "transitions": [], "keyframes": [{keyframes}]
                }}
            }}"#
        );
        Project::parse(&json).expect("parse")
    }

    fn card(id: &str, position: &str, more: &str) -> String {
        format!(
            r#"{{"id": "{id}", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 90, "shapeType": "rectangle",
               "transform": {{"x": 0, "y": 0, "width": 200, "height": 100}},
               "transform3d": {{"is3d": true, "position": {position}}}{more}}}"#
        )
    }

    fn layouts(project: &Project, frame: i64) -> Vec<LayerLayout3d> {
        layer_layouts_3d(
            &Scene::root(project),
            frame,
            CameraViewPreset::ActiveCamera,
            None,
        )
    }

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 0.05 && (a[1] - b[1]).abs() < 0.05
    }

    #[test]
    fn follows_a_keyed_camera_with_its_own_zoom() {
        let p = project(
            &card("card", "[0, 0, 0]", ""),
            r#"{"id": "eye", "from": 0, "durationInFrames": 90, "mode": "oneNode", "position": [0, 0, -1000], "zoomPx": 1000}"#,
            r#"{"itemId": "eye", "lanes": [{"property": "x", "keyframes": [
                {"frame": 0, "value": 0, "easing": "linear"}, {"frame": 30, "value": 100, "easing": "linear"}]}]}"#,
        );
        let start = layouts(&p, 0);
        assert!(close(start[0].outline[0], [400.0, 200.0]), "{start:?}");
        assert!(close(start[0].outline[2], [600.0, 300.0]), "{start:?}");
        assert!(close(layouts(&p, 30)[0].outline[0], [300.0, 200.0]));
    }

    #[test]
    fn cuts_a_floor_that_passes_under_the_camera() {
        let p = project(
            &card("floor", "[0, 100, 0]", "").replace(
                r#""is3d": true"#,
                r#""is3d": true, "rotation": [90, 0, 0], "scale": [100, 5000, 100]"#,
            ),
            r#"{"id": "eye", "from": 0, "durationInFrames": 90, "mode": "oneNode", "position": [0, 0, -1000], "zoomPx": 1000}"#,
            "",
        );
        let floor = &layouts(&p, 0)[0];
        assert_eq!(floor.outline.len(), 4);
        assert!(floor.outline.iter().all(|p| p[1] > 250.0), "{floor:?}");
    }

    fn near_at(layout: &LayerLayout3d, x: f64, y: f64) -> f64 {
        let [a, b, c] = layout.nearness;
        a * x + b * y + c
    }

    const EYE: &str = r#"{"id": "eye", "from": 0, "durationInFrames": 90, "mode": "oneNode", "position": [0, 0, -1000], "zoomPx": 1000}"#;

    #[test]
    fn a_floor_under_the_camera_is_behind_a_card_that_stands_on_it() {
        // Its centre is behind the eye, and still it is far away where the card is.
        let floor = card("floor", "[0, 100, -1500]", "").replace(
            r#""is3d": true"#,
            r#""is3d": true, "rotation": [90, 0, 0], "scale": [1000, 5000, 100]"#,
        );
        let p = project(
            &format!("{floor},{}", card("card", "[0, 0, 0]", "")),
            EYE,
            "",
        );
        let all = layouts(&p, 0);
        let of = |id: &str| all.iter().find(|l| l.id == id).expect("layer");
        assert_eq!(of("floor").bin, of("card").bin);
        assert!((near_at(of("card"), 500.0, 250.0) - 0.001).abs() < 1e-7);
        // The bottom edge of the card is in front of the floor behind it; below it the floor is near.
        assert!(near_at(of("card"), 500.0, 290.0) > near_at(of("floor"), 500.0, 290.0));
        assert!((near_at(of("floor"), 500.0, 450.0) - 0.002).abs() < 1e-6);
    }

    #[test]
    fn a_flat_layer_between_two_3d_ones_keeps_them_apart() {
        let flat = card("flat", "[0, 0, 0]", "").replace(r#""is3d": true"#, r#""is3d": false"#);
        let items = format!(
            "{},{flat},{}",
            card("a", "[0, 0, 0]", ""),
            card("b", "[0, 0, 0]", "")
        );
        let bins: Vec<u32> = layouts(&project(&items, EYE, ""), 0)
            .iter()
            .map(|l| l.bin)
            .collect();
        assert_eq!(bins.len(), 2);
        assert_ne!(bins[0], bins[1]);
    }

    #[test]
    fn a_view_without_perspective_orders_by_distance_and_cuts_what_is_behind_it() {
        let items = format!(
            "{},{}",
            card("far", "[0, 0, 300]", ""),
            card("near", "[0, 0, 0]", "")
        );
        let all = layer_layouts_3d(
            &Scene::root(&project(&items, EYE, "")),
            0,
            CameraViewPreset::Front,
            None,
        );
        let of = |id: &str| all.iter().find(|l| l.id == id).expect("layer");
        let gap = near_at(of("near"), 500.0, 250.0) - near_at(of("far"), 500.0, 250.0);
        assert!((gap - 300.0).abs() < 0.1, "{gap}");
        let corners = [-1.0_f32, 1.0].map(|z| Vec4::new(0.0, 0.0, z, 1.0));
        let quad = [corners[0], corners[1], corners[1], corners[0]];
        assert!(cut(&quad, |p| p.z).iter().all(|p| p.z >= 0.0));
    }

    #[test]
    fn a_child_moves_in_the_space_of_its_parent() {
        let p = project(
            &format!(
                "{},{}",
                card("base", "[100, 0, 0]", ""),
                card(
                    "child",
                    "[50, 0, 0]",
                    r#", "transformParent": {"parentItemId": "base",
                    "parentReference": {"x": 100, "y": 0, "width": 200, "height": 100, "rotation": 0},
                    "childLocalReference": {"x": 50, "y": 0, "width": 200, "height": 100, "rotation": 0},
                    "childWorldReference": {"x": 150, "y": 0, "width": 200, "height": 100, "rotation": 0}}"#
                )
            ),
            r#"{"id": "eye", "from": 0, "durationInFrames": 90, "mode": "oneNode", "position": [0, 0, -1000], "zoomPx": 1000}"#,
            "",
        );
        let all = layouts(&p, 0);
        let child = all.iter().find(|l| l.id == "child").expect("child");
        let clip = Mat4::from_cols_array(&child.view_proj) * Vec4::new(50.0, 0.0, 0.0, 1.0);
        assert!(((clip.x / clip.w * 0.5 + 0.5) * 1000.0 - 650.0).abs() < 0.1);
        assert_eq!(child.position[0], 50.0);
    }
}
