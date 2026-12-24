//! Where the 3D layers of a frame are on the canvas, for the handles and clicks of the preview.
//! It reads the matrices the renderer draws with, so the interface never projects on its own.

use crate::compose::Scene;
use crate::project::{Content, Draw, Layer, Project};
use crate::scene3d::{
    RenderBin, ResolvedTransform3D, resolve_layer_transform_3d, split_render_bins, world_matrix_3d,
};
use crate::scene3d_camera::resolve_camera_state;
use editor_types::scene3d::{CameraViewPreset, CustomCameraOrbit};
use glam::{DMat3, DVec3, Mat4, Vec3, Vec4};
use serde::Serialize;

/// Points closer to the eye plane than this many pixels are cut away before the division, so an
/// outline that passes the camera keeps coordinates a screen can draw. Without perspective every
/// point has 1, which must stay clear of the cut.
pub(crate) const NEAR_W: f32 = 0.5;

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
    /// Width and height before the scale: the flat anchor counts from this box's corner.
    pub size: [f64; 2],
    /// The middle of the box in the scene, whatever the parent and the anchor are.
    pub center: [f32; 3],
    pub position: [f32; 3],
    pub anchor: [f32; 3],
    /// Percent.
    pub scale: [f32; 3],
    pub rotation: [f32; 3],
    pub orientation: [f32; 3],
}

/// The 3D layers drawn at `frame`, as seen by the active camera or by an inspection view.
pub(crate) fn layer_layouts_3d(
    project: &Project,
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
    let bins = split_render_bins(project, scene, frame, false);
    let mut bin = 0;
    let mut layouts = Vec::new();
    for draw in scene.timeline.draws_at(frame) {
        let Draw::Layer(layer) = draw else { continue };
        if !is_3d(layer) {
            continue;
        }
        // Bins follow the order of the draws. What draws nothing, such as a null, stays where
        // the layer before it was.
        if let Some(step) = bins[bin..]
            .iter()
            .position(|b| draws_layer(b, scene, layer))
        {
            bin += step;
        }
        layouts.push(LayerLayout3d {
            bin: bin as u32,
            ..layout(scene, layer, frame, view_proj, depth_view, canvas)
        });
    }
    layouts
}

/// Whether a bin draws the layer, or something inside it for a composition with collapsed
/// transformations.
fn draws_layer(bin: &RenderBin<'_>, scene: &Scene<'_>, layer: &Layer) -> bool {
    let inner = match &layer.content {
        Content::Composition { id, .. } if layer.collapse_transformations => Some(id.as_str()),
        _ => None,
    };
    match bin {
        RenderBin::Bin3D { items, .. } => items.iter().any(|item| match inner {
            Some(_) => item.comp_id.as_deref() == inner,
            None => item.comp_id.as_deref() == scene.comp && item.layer.id == layer.id,
        }),
        RenderBin::Pass2D { comp_id, .. } => inner.is_some() && comp_id.as_deref() == inner,
    }
}

fn is_3d(layer: &Layer) -> bool {
    layer.transform_3d.is_3d || matches!(layer.content, Content::GltfModel(_))
}

/// A 3D layer in the scene.
struct Placed {
    local: ResolvedTransform3D,
    parent: Mat4,
    world: Mat4,
}

impl Placed {
    fn at(scene: &Scene<'_>, layer: &Layer, frame: i64) -> Self {
        let local = resolve_layer_transform_3d(scene, layer, frame);
        let parent = layer
            .parent
            .as_ref()
            .and_then(|b| b.parent.as_deref())
            .map_or(Mat4::IDENTITY, |id| world_matrix_3d(scene, id, frame));
        Self {
            local,
            parent,
            world: parent * local.local_matrix(),
        }
    }

    fn corners(&self) -> [Vec3; 4] {
        let (w, h) = (
            self.local.width as f32 * 0.5,
            self.local.height as f32 * 0.5,
        );
        [(-w, -h), (w, -h), (w, h), (-w, h)].map(|(x, y)| Vec3::new(x, y, 0.0))
    }

    fn center(&self) -> Vec3 {
        self.world.transform_point3(Vec3::ZERO)
    }
}

/// Local-space 8 corners and center of a glTF model's bounding box scaled by `model_ref.scale`.
fn gltf_local_box(scene: &Scene<'_>, layer: &Layer) -> Option<(Vec3, [Vec3; 8])> {
    let Content::GltfModel(model_ref) = &layer.content else {
        return None;
    };
    let (min, max) = scene.model_bounds?.model_bounds(&model_ref.media_id)?;
    let s = (model_ref.scale as f32).max(1e-4);
    let lo = Vec3::from_array(min) * s;
    let hi = Vec3::from_array(max) * s;
    if !lo.is_finite() || !hi.is_finite() {
        return None;
    }
    let corners = [
        Vec3::new(lo.x, lo.y, lo.z),
        Vec3::new(hi.x, lo.y, lo.z),
        Vec3::new(hi.x, hi.y, lo.z),
        Vec3::new(lo.x, hi.y, lo.z),
        Vec3::new(lo.x, lo.y, hi.z),
        Vec3::new(hi.x, lo.y, hi.z),
        Vec3::new(hi.x, hi.y, hi.z),
        Vec3::new(lo.x, hi.y, hi.z),
    ];
    Some(((lo + hi) * 0.5, corners))
}

/// Local-space 4 corners and center of a text layer's laid-out glyph bounds when a `Measurer` is
/// available (`compose::text_rect`). Falls back to `None` for empty text or when no measurer exists.
fn text_local_rect(
    scene: &Scene<'_>,
    layer: &Layer,
    frame: i64,
    local: &ResolvedTransform3D,
) -> Option<(Vec3, [Vec3; 4])> {
    let Content::Text(style) = &layer.content else {
        return None;
    };
    let measurer = scene.measurer?;
    let style_at =
        crate::graph::text_style(scene, layer, style, scene.frame_time(frame), scene.fps)
            .unwrap_or_else(|_| style.clone());
    let [left, top, rw, rh] =
        crate::compose::text_rect(&style_at, local.width, local.height, measurer);
    if !rw.is_finite() || !rh.is_finite() || rw <= 0.0 || rh <= 0.0 {
        return None;
    }
    let x0 = (-local.width * 0.5 + left) as f32;
    let x1 = x0 + rw as f32;
    let y0 = (-local.height * 0.5 + top) as f32;
    let y1 = y0 + rh as f32;
    let corners = [
        Vec3::new(x0, y0, 0.0),
        Vec3::new(x1, y0, 0.0),
        Vec3::new(x1, y1, 0.0),
        Vec3::new(x0, y1, 0.0),
    ];
    Some((Vec3::new((x0 + x1) * 0.5, (y0 + y1) * 0.5, 0.0), corners))
}

/// The middle and the corners of a layer in the scene; `None` for a flat one.
pub(crate) fn layer_box(
    scene: &Scene<'_>,
    layer: &Layer,
    frame: i64,
) -> Option<(DVec3, Vec<DVec3>)> {
    is_3d(layer).then(|| {
        let placed = Placed::at(scene, layer, frame);
        if let Some((center, corners)) = gltf_local_box(scene, layer) {
            let world_center = placed.world.transform_point3(center).as_dvec3();
            let world_corners = corners
                .iter()
                .map(|c| placed.world.transform_point3(*c).as_dvec3())
                .collect();
            return (world_center, world_corners);
        }
        if let Some((center, corners)) = text_local_rect(scene, layer, frame, &placed.local) {
            let world_center = placed.world.transform_point3(center).as_dvec3();
            let world_corners = corners
                .iter()
                .map(|c| placed.world.transform_point3(*c).as_dvec3())
                .collect();
            return (world_center, world_corners);
        }
        let corners = placed
            .corners()
            .into_iter()
            .map(|c| placed.world.transform_point3(c).as_dvec3())
            .collect();
        (placed.center().as_dvec3(), corners)
    })
}

const BOX_FACES: [[usize; 4]; 6] = [
    [0, 1, 2, 3],
    [4, 5, 6, 7],
    [0, 1, 5, 4],
    [2, 3, 7, 6],
    [0, 3, 7, 4],
    [1, 2, 6, 5],
];

/// Projects the 8 corners of a 3D bounding box into a near-clipped 2D convex hull in canvas
/// pixels, along with the camera-space nearness of the closest visible part.
fn box_outline_and_nearness(
    world: Mat4,
    corners: &[Vec3; 8],
    view_proj: Mat4,
    depth_view: Option<Mat4>,
    canvas: (f32, f32),
) -> (Vec<[f32; 2]>, [f64; 3]) {
    let world_pts = corners.map(|c| world.transform_point3(c));
    let clip_pts = world_pts.map(|p| view_proj * p.extend(1.0));
    let mut projected: Vec<[f32; 2]> = Vec::with_capacity(24);
    let mut max_inv_w = f64::NEG_INFINITY;
    for face in BOX_FACES {
        let quad = face.map(|i| clip_pts[i]);
        let seen = cut(&cut(&quad, |p| p.w - NEAR_W), |p| p.z);
        for p in seen {
            if p.w >= NEAR_W {
                max_inv_w = max_inv_w.max(1.0 / f64::from(p.w));
                projected.push([
                    (p.x / p.w * 0.5 + 0.5) * canvas.0,
                    (0.5 - p.y / p.w * 0.5) * canvas.1,
                ]);
            }
        }
    }
    let hull = convex_hull_2d(&mut projected);
    let near = if let Some(view) = depth_view {
        world_pts
            .iter()
            .map(|p| -f64::from((view * p.extend(1.0)).z))
            .fold(f64::NEG_INFINITY, f64::max)
    } else {
        max_inv_w
    };
    let near_val = if near.is_finite() {
        near
    } else {
        f64::from(f32::MIN)
    };
    (hull, [0.0, 0.0, near_val])
}

/// 2D monotone-chain convex hull (Andrew's algorithm).
fn convex_hull_2d(points: &mut [[f32; 2]]) -> Vec<[f32; 2]> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then_with(|| a[1].total_cmp(&b[1])));
    let cross = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| -> f64 {
        f64::from(a[0] - o[0]) * f64::from(b[1] - o[1])
            - f64::from(a[1] - o[1]) * f64::from(b[0] - o[0])
    };
    let mut lower: Vec<[f32; 2]> = Vec::with_capacity(points.len());
    for &p in points.iter() {
        if lower
            .last()
            .is_some_and(|l| (l[0] - p[0]).abs() < 1e-4 && (l[1] - p[1]).abs() < 1e-4)
        {
            continue;
        }
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<[f32; 2]> = Vec::with_capacity(points.len());
    for &p in points.iter().rev() {
        if upper
            .last()
            .is_some_and(|u| (u[0] - p[0]).abs() < 1e-4 && (u[1] - p[1]).abs() < 1e-4)
        {
            continue;
        }
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn layout(
    scene: &Scene<'_>,
    layer: &Layer,
    frame: i64,
    view_proj: Mat4,
    depth_view: Option<Mat4>,
    canvas: (f32, f32),
) -> LayerLayout3d {
    let placed = Placed::at(scene, layer, frame);
    let gltf_box = gltf_local_box(scene, layer);
    let (layer_outline, layer_nearness, center) = if let Some((local_center, corners)) = gltf_box {
        let (hull, near) =
            box_outline_and_nearness(placed.world, &corners, view_proj, depth_view, canvas);
        let world_center = placed.world.transform_point3(local_center).to_array();
        (hull, near, world_center)
    } else {
        let corners = placed
            .corners()
            .map(|c| view_proj * placed.world * c.extend(1.0));
        let near = if matches!(layer.content, Content::GltfModel(_)) {
            // Unloaded model: keep the canvas fallback behind every real layer.
            [0.0, 0.0, f64::from(f32::MIN)]
        } else {
            nearness(
                view_proj * placed.world,
                depth_view.map(|view| view * placed.world),
                canvas,
            )
        };
        (outline(&corners, canvas), near, placed.center().to_array())
    };
    let Placed { local, parent, .. } = placed;
    // The drawing scale carries a flip as a minus sign; the stored one does not.
    let (flip_x, flip_y) = layer
        .transform
        .map_or((false, false), |t| (t.flip_horizontal, t.flip_vertical));
    let flip = |on: bool| if on { -1.0 } else { 1.0 };
    LayerLayout3d {
        id: layer.id.clone(),
        view_proj: (view_proj * parent).to_cols_array(),
        outline: layer_outline,
        bin: 0,
        nearness: layer_nearness,
        size: [local.width, local.height],
        center,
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
        project_with(items, cameras, keyframes, r#""transitions": []"#)
    }

    fn project_with(items: &str, cameras: &str, keyframes: &str, more: &str) -> Project {
        let json = format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1000, "height": 500, "fps": 30}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [{items}], "cameras": [{cameras}], {more}, "keyframes": [{keyframes}]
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
            project,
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

    /// Bins of `a` and `b` with a composition between them that holds one card.
    fn bins_around_collapsed(outer_3d: bool, inner_3d: bool) -> (u32, u32) {
        let items = format!(
            r#"{},{{"id": "pre", "type": "composition", "trackId": "t0", "compositionId": "sub", "from": 0,
                "durationInFrames": 90, "compositionWidth": 1000, "compositionHeight": 500,
                "collapseTransformations": true, "transform3d": {{"is3d": {outer_3d}}}}},{}"#,
            card("a", "[0, 0, 0]", ""),
            card("b", "[0, 0, 0]", "")
        );
        let inner = card("inner", "[0, 0, 0]", "")
            .replace(r#""is3d": true"#, &format!(r#""is3d": {inner_3d}"#));
        let compositions = format!(
            r#""transitions": [], "compositions": [{{"id": "sub", "name": "sub", "fps": 30, "width": 1000,
                "height": 500, "durationInFrames": 90, "items": [{inner}], "transitions": [], "keyframes": [],
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}]}}]"#
        );
        let all = layouts(&project_with(&items, EYE, "", &compositions), 0);
        let of = |id: &str| all.iter().find(|l| l.id == id).expect("layer").bin;
        (of("a"), of("b"))
    }

    #[test]
    fn a_collapsed_composition_joins_or_parts_its_neighbours_as_the_renderer_does() {
        // A flat holder of 3D layers is drawn with them; flat content cuts the depth in two.
        let (a, b) = bins_around_collapsed(false, true);
        assert_eq!(a, b);
        let (a, b) = bins_around_collapsed(true, false);
        assert_ne!(a, b);
    }

    #[test]
    fn a_view_without_perspective_orders_by_distance_and_cuts_what_is_behind_it() {
        let items = format!(
            "{},{}",
            card("far", "[0, 0, 300]", ""),
            card("near", "[0, 0, 0]", "")
        );
        let p = project(&items, EYE, "");
        let all = layer_layouts_3d(&p, &Scene::root(&p), 0, CameraViewPreset::Front, None);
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

    struct StubBounds(Option<([f32; 3], [f32; 3])>);
    impl crate::compose::ModelBoundsLookup for StubBounds {
        fn model_bounds(&self, _media_id: &str) -> Option<([f32; 3], [f32; 3])> {
            self.0
        }
    }

    struct StubMeasurer;
    impl crate::text::Measurer for StubMeasurer {
        fn measure(&self, font: &crate::text::Font, text: &str, letter_spacing: f64) -> f64 {
            let n = text.chars().count() as f64;
            n * font.size * 0.5 + (n - 1.0).max(0.0) * letter_spacing
        }
        fn metrics(&self, font: &crate::text::Font) -> (f64, f64) {
            (font.size * 0.8, font.size * 0.2)
        }
    }

    #[test]
    fn gltf_picking_uses_projected_mesh_hull_and_real_nearness_and_falls_back_when_unloaded() {
        let gltf_item = r#"{"id": "cube", "type": "gltf", "trackId": "t0", "from": 0, "durationInFrames": 90,
            "mediaId": "m-cube", "scale": 100, "transform3d": {"is3d": true, "position": [0, 0, -200]}}"#;
        let items = format!("{gltf_item},{}", card("back", "[0, 0, 0]", ""));
        let p = project(&items, EYE, "");

        // Without bounds lookup, glTF falls back to the canvas behind real layers.
        let fallback = layer_layouts_3d(
            &p,
            &Scene::root(&p),
            0,
            CameraViewPreset::ActiveCamera,
            None,
        );
        let fb_cube = fallback.iter().find(|l| l.id == "cube").expect("cube");
        let fb_back = fallback.iter().find(|l| l.id == "back").expect("back");
        assert!(near_at(fb_cube, 500.0, 250.0) < near_at(fb_back, 500.0, 250.0));

        // With bounds [-1, -1, -1]..[1, 1, 1] scaled by 100 -> [-100..100] at z = -200:
        // front face is at z = -300 (distance 700 from eye at z = -1000, in front of card at z = 0).
        let bounds = StubBounds(Some(([-1.0, -1.0, -1.0], [1.0, 1.0, 1.0])));
        let scene = Scene::root(&p).with_lookups(crate::compose::SceneLookups {
            measurer: None,
            model_bounds: Some(&bounds),
        });
        let loaded = layer_layouts_3d(&p, &scene, 0, CameraViewPreset::ActiveCamera, None);
        let cube = loaded.iter().find(|l| l.id == "cube").expect("cube");
        let back = loaded.iter().find(|l| l.id == "back").expect("back");

        // Outline is much smaller than the full 1000x500 canvas and centered around (500, 250).
        assert!(cube.outline.len() >= 4, "{cube:?}");
        let min_x = cube
            .outline
            .iter()
            .map(|pt| pt[0])
            .fold(f32::INFINITY, f32::min);
        let max_x = cube
            .outline
            .iter()
            .map(|pt| pt[0])
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            min_x > 250.0 && max_x < 750.0,
            "expected mesh hull inside canvas, got [{min_x}, {max_x}]"
        );
        assert!(
            near_at(cube, 500.0, 250.0) > near_at(back, 500.0, 250.0),
            "cube in front of card must win nearness"
        );

        // steerCamera Frame uses the same glTF bounds lookup.
        let s = crate::session::Session::new(p.clone(), 0);
        let cmd = crate::commands::Command::SteerCamera {
            composition_id: None,
            camera_id: "eye".into(),
            frame: 0,
            camera_move: Box::new(crate::commands::CameraMove::Frame {
                item_id: "cube".into(),
            }),
            keyed: vec![],
        };
        let framed = s
            .preview_with_lookups(
                &cmd,
                crate::compose::SceneLookups {
                    measurer: None,
                    model_bounds: Some(&bounds),
                },
            )
            .expect("frame gltf");
        let framed_fallback = s.preview(&cmd).expect("frame fallback");
        // Framing a 200px cube puts the camera much closer than framing the full 1000px canvas fallback.
        let z_with_bounds = framed.timeline.camera("eye").unwrap().position[2];
        let z_without_bounds = framed_fallback.timeline.camera("eye").unwrap().position[2];
        assert!(
            z_with_bounds > z_without_bounds + 200.0,
            "expected bounds framing ({z_with_bounds}) much closer than canvas fallback ({z_without_bounds})"
        );
    }

    #[test]
    fn steer_camera_frames_real_text_box_when_measurer_is_present() {
        let text_item = r##"{"id": "title", "type": "text", "trackId": "t0", "from": 0, "durationInFrames": 90,
            "text": "Hi", "fontSize": 60, "color": "#ffffff",
            "transform": {"x": 0, "y": 0, "width": 800, "height": 400},
            "transform3d": {"is3d": true, "position": [0, 0, 0]}}"##;
        let p = project(text_item, EYE, "");
        let s = crate::session::Session::new(p, 0);
        let cmd = crate::commands::Command::SteerCamera {
            composition_id: None,
            camera_id: "eye".into(),
            frame: 0,
            camera_move: Box::new(crate::commands::CameraMove::Frame {
                item_id: "title".into(),
            }),
            keyed: vec![],
        };
        let with_fonts = s
            .preview_with_lookups(
                &cmd,
                crate::compose::SceneLookups {
                    measurer: Some(&StubMeasurer),
                    model_bounds: None,
                },
            )
            .expect("frame text with measurer");
        let without_fonts = s.preview(&cmd).expect("frame text without measurer");
        // Short word "Hi" inside an 800x400 box frames much closer when measured than the full 800x400 box.
        let z_measured = with_fonts.timeline.camera("eye").unwrap().position[2];
        let z_box = without_fonts.timeline.camera("eye").unwrap().position[2];
        assert!(
            z_measured > z_box + 200.0,
            "expected measured text ({z_measured}) closer than raw box ({z_box})"
        );
    }
}
