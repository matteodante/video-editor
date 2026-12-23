//! Where the 3D layers of a frame are on the canvas, for the handles and clicks of the preview.
//! It reads the matrices the renderer draws with, so the interface never projects on its own.

use crate::compose::Scene;
use crate::project::{Content, Draw, Layer};
use crate::scene3d::{resolve_camera_state, resolve_layer_transform_3d, world_matrix_3d};
use editor_types::scene3d::{CameraViewPreset, CustomCameraOrbit};
use glam::{Mat4, Vec3, Vec4};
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
    /// The layer's outline in canvas pixels, cut at the camera plane; empty when it is behind it.
    pub outline: Vec<[f32; 2]>,
    /// Distance of the layer's centre along the view, to choose the nearest of several.
    pub depth: f32,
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
    let view = Mat4::from_cols_array(&camera.view);
    let canvas = (
        scene.logical.0.max(1.0) as f32,
        scene.logical.1.max(1.0) as f32,
    );
    scene
        .timeline
        .draws_at(frame)
        .iter()
        .filter_map(|draw| match draw {
            Draw::Layer(layer) if is_3d(layer) => Some(*layer),
            _ => None,
        })
        .map(|layer| layout(scene, layer, frame, view_proj, view, canvas))
        .collect()
}

fn is_3d(layer: &Layer) -> bool {
    layer.transform_3d.is_3d || matches!(layer.content, Content::GltfModel(_))
}

fn layout(
    scene: &Scene<'_>,
    layer: &Layer,
    frame: i64,
    view_proj: Mat4,
    view: Mat4,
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
        depth: (view * world).transform_point3(Vec3::ZERO).z,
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

/// The polygon in front of the camera, in canvas pixels.
fn outline(corners: &[Vec4; 4], canvas: (f32, f32)) -> Vec<[f32; 2]> {
    let mut kept: Vec<Vec4> = Vec::with_capacity(5);
    for (i, a) in corners.iter().enumerate() {
        let b = &corners[(i + 1) % corners.len()];
        if a.w >= NEAR_W {
            kept.push(*a);
        }
        if (a.w >= NEAR_W) != (b.w >= NEAR_W) {
            kept.push(a.lerp(*b, (NEAR_W - a.w) / (b.w - a.w)));
        }
    }
    kept.iter()
        .map(|p| {
            [
                (p.x / p.w * 0.5 + 0.5) * canvas.0,
                (0.5 - p.y / p.w * 0.5) * canvas.1,
            ]
        })
        .collect()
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
