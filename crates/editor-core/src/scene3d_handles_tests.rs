use super::*;
use crate::project::SCHEMA_VERSION;

const FLAT: [CameraViewPreset; 6] = [
    CameraViewPreset::Top,
    CameraViewPreset::Bottom,
    CameraViewPreset::Front,
    CameraViewPreset::Back,
    CameraViewPreset::Left,
    CameraViewPreset::Right,
];

/// A card on a parent, two cameras (`eye` films and moves) and one light of each kind.
fn project(eye: &str, keyframes: &str) -> Project {
    let json = format!(
        r#"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 1000, "height": 500, "fps": 30}},
            "timeline": {{
                "tracks": [
                    {{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}},
                    {{"id": "t1", "name": "V2", "kind": "video", "order": 1, "items": []}},
                    {{"id": "off", "name": "V3", "kind": "video", "order": 2, "visible": false, "items": []}}],
                "items": [
                    {{"id": "base", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 90, "shapeType": "rectangle",
                      "transform": {{"x": 0, "y": 0, "width": 200, "height": 100}},
                      "transform3d": {{"is3d": true, "position": [100, 0, 0], "rotation": [0, 90, 0]}}}},
                    {{"id": "card", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 90, "shapeType": "rectangle",
                      "transform": {{"x": 0, "y": 0, "width": 200, "height": 100}},
                      "transform3d": {{"is3d": true, "position": [50, 0, 0], "anchor": [100, 0, 0]}},
                      "transformParent": {{"parentItemId": "base",
                        "parentReference": {{"x": 100, "y": 0, "width": 200, "height": 100, "rotation": 0}},
                        "childLocalReference": {{"x": 50, "y": 0, "width": 200, "height": 100, "rotation": 0}},
                        "childWorldReference": {{"x": 150, "y": 0, "width": 200, "height": 100, "rotation": 0}}}}}}
                ],
                "cameras": [
                    {{"id": "eye", "trackId": "t0", "from": 10, "durationInFrames": 80, "zoomPx": 1000, {eye}}},
                    {{"id": "other", "trackId": "t1", "from": 0, "durationInFrames": 90, "mode": "twoNode",
                      "position": [0, -400, -1000], "pointOfInterest": [0, 100, 0]}},
                    {{"id": "hidden", "trackId": "off", "from": 0, "durationInFrames": 90, "position": [0, 0, -1000]}},
                    {{"id": "over", "trackId": "t1", "from": 0, "durationInFrames": 5, "position": [0, 0, -1000]}}],
                "lights": [
                    {{"id": "lamp", "trackId": "t0", "from": 0, "durationInFrames": 90, "kind": "point", "position": [300, -200, -100]}},
                    {{"id": "spot", "trackId": "t0", "from": 0, "durationInFrames": 90, "kind": "spot", "position": [-300, -200, -100], "target": [0, 50, 0]}},
                    {{"id": "sun", "trackId": "t0", "from": 0, "durationInFrames": 90, "kind": "directional", "position": [7, 7, 7], "target": [10, 20, 30], "direction": [0, 2, 0]}},
                    {{"id": "sky", "trackId": "t0", "from": 0, "durationInFrames": 90, "kind": "ambient"}}],
                "transitions": [], "keyframes": [{keyframes}]
            }}
        }}"#
    );
    Project::parse(&json).expect("parse")
}

const STILL: &str = r#""mode": "oneNode", "position": [0, 0, -1000], "rotation": [0, 10, 0]"#;
const TRACK_X: &str = r#"{"itemId": "eye", "lanes": [
    {"property": "x", "keyframes": [
        {"frame": 0, "value": -300, "easing": "linear"}, {"frame": 40, "value": 300, "easing": "linear"},
        {"frame": 200, "value": 900, "easing": "linear"}]},
    {"property": "y", "keyframes": [{"frame": 20, "value": -50, "easing": "linear"}]},
    {"property": "rotationY", "keyframes": [{"frame": 30, "value": 5, "easing": "linear"}]}]}"#;

fn layout(
    project: &Project,
    view: CameraViewPreset,
    orbit: Option<CustomCameraOrbit>,
) -> Scene3dLayout {
    scene_layout_3d(project, &Scene::root(project), 20, view, orbit)
}

fn ids(layout: &Scene3dLayout) -> (Vec<&str>, Vec<&str>) {
    (
        layout.cameras.iter().map(|c| c.place.id.as_str()).collect(),
        layout.lights.iter().map(|l| l.place.id.as_str()).collect(),
    )
}

fn close(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() < 0.1 && (a[1] - b[1]).abs() < 0.1
}

#[test]
fn lists_the_cameras_and_lights_a_person_can_take() {
    let project = project(STILL, "");
    let filmed = layout(&project, CameraViewPreset::ActiveCamera, None);
    assert_eq!(ids(&filmed), (vec!["other"], vec!["lamp", "spot", "sun"]));
    assert_eq!(filmed.active_camera_id.as_deref(), Some("eye"));
    assert_eq!(filmed.fit, None);

    let front = layout(&project, CameraViewPreset::Front, None);
    assert_eq!(ids(&front).0, ["eye", "other"]);
    assert_eq!(front.active_camera_id.as_deref(), Some("eye"));
    assert_eq!(
        front.cameras.iter().map(|c| c.active).collect::<Vec<_>>(),
        [true, false]
    );
    let eye = &front.cameras[0];
    assert_eq!((eye.mode, eye.rotation), ("oneNode", [0.0, 10.0, 0.0]));
    assert_eq!((eye.place.target, eye.place.target_at), (None, None));
    assert_eq!((eye.path.len(), eye.keys.len()), (0, 0));
    assert_eq!(front.cameras[1].place.target, Some([0.0, 100.0, 0.0]));
}

#[test]
fn a_directional_light_stands_on_its_way_to_the_target() {
    let project = project(STILL, "");
    let front = layout(&project, CameraViewPreset::Front, None);
    let [lamp, spot, sun] = &front.lights[..] else {
        panic!("{:?}", front.lights);
    };
    assert_eq!((lamp.kind, lamp.place.target), ("point", None));
    assert_eq!(spot.place.target, Some([0.0, 50.0, 0.0]));
    // 0.3 of the longer side, against the direction.
    assert_eq!(sun.place.position, [10.0, 20.0 - 300.0, 30.0]);
    assert_eq!(sun.place.target, Some([10.0, 20.0, 30.0]));
}

#[test]
fn a_directional_light_on_a_scaled_parent_stands_where_its_gizmo_starts() {
    let mut project = project(STILL, "");
    let base = project
        .timeline
        .layers
        .iter_mut()
        .find(|l| l.id == "base")
        .expect("base");
    base.transform_3d.scale = [200.0, 50.0, 100.0];
    let sun = project
        .timeline
        .lights
        .iter_mut()
        .find(|l| l.id == "sun")
        .expect("sun");
    sun.parent_id = Some("base".into());
    sun.direction = [1.0, 1.0, 0.0];
    let front = layout(&project, CameraViewPreset::Front, None);
    let sun = &front.lights[2].place;
    let parent = world_matrix_3d(&Scene::root(&project), "base", 20).as_dmat4();
    let [start, target] = [sun.position, sun.target.expect("target")]
        .map(|p| parent.transform_point3(DVec3::from_array(p)));
    assert!((start.distance(target) - 300.0).abs() < 0.01, "{start}");
    let along = parent
        .transform_vector3(DVec3::new(1.0, 1.0, 0.0))
        .normalize();
    assert!((target - start).normalize().abs_diff_eq(along, 1e-4));
}

#[test]
fn a_layer_says_where_its_middle_is_in_the_scene() {
    let project = project(STILL, "");
    let front = layout(&project, CameraViewPreset::Front, None);
    let card = front.layers.iter().find(|l| l.id == "card").expect("card");
    // 50 along the parent, less the anchor, and the parent looks along Z.
    let center = Vec3::from_array(card.center);
    assert!(
        center.abs_diff_eq(Vec3::new(100.0, 0.0, 50.0), 0.01),
        "{center}"
    );
}

#[test]
fn the_path_of_a_camera_goes_through_its_keys() {
    let project = project(STILL, TRACK_X);
    let top = CustomCameraOrbit {
        yaw_deg: 0.0,
        pitch_deg: 0.0,
        distance: view_zoom_px(1000.0),
        target: [0.0, 0.0, -1000.0],
    };
    let layout = layout(&project, CameraViewPreset::Top, Some(top));
    let eye = &layout.cameras[0];
    // One canvas pixel is one of the scene at this distance.
    let keys: Vec<(i64, [f32; 2])> = eye.keys.iter().map(|k| (k.frame, k.at)).collect();
    assert_eq!(keys.iter().map(|k| k.0).collect::<Vec<_>>(), [10, 30, 50]);
    assert!(close(keys[0].1, [200.0, 250.0]), "{keys:?}");
    assert!(close(keys[1].1, [500.0, 250.0]), "{keys:?}");
    assert!(close(keys[2].1, [800.0, 250.0]), "{keys:?}");
    // The key after the end of the camera still pulls it, up to its last frame.
    let [line] = &eye.path[..] else {
        panic!("{:?}", eye.path);
    };
    assert_eq!(line.len(), 80);
    assert!(close(line[79], [946.25, 250.0]), "{:?}", line[79]);
}

#[test]
fn a_path_that_passes_behind_the_view_is_cut_in_two() {
    let view = View {
        view_proj: Mat4::perspective_rh(1.0, 2.0, 1.0, 1000.0),
        canvas: (1000.0, 500.0),
        points: Vec::new(),
    };
    let at = |x: f32, z: f32| Vec3::new(x, 0.0, z);
    let lines = view.lines(&[
        at(-5.0, -10.0),
        at(-2.0, -10.0),
        at(-1.0, 10.0),
        at(1.0, 10.0),
        at(2.0, -10.0),
    ]);
    assert_eq!(lines.iter().map(Vec::len).collect::<Vec<_>>(), [3, 2]);
    assert!(lines.iter().flatten().flatten().all(|v| v.is_finite()));
    assert_eq!(view.at(at(0.0, 10.0)), None);
}

#[test]
fn the_fitting_orbit_holds_the_whole_scene_in_the_picture() {
    let project = project(STILL, TRACK_X);
    let scene = Scene::root(&project);
    let customs = [
        CameraViewPreset::CustomView1,
        CameraViewPreset::CustomView2,
        CameraViewPreset::CustomView3,
    ];
    let turned = CustomCameraOrbit {
        yaw_deg: 120.0,
        pitch_deg: -30.0,
        distance: 50.0,
        target: [9.0, 9.0, 9.0],
    };
    for view in FLAT.into_iter().chain(customs) {
        for orbit in [None, Some(turned)] {
            let fit = layout(&project, view, orbit).fit.expect("fit");
            let orbit = CustomCameraOrbit {
                yaw_deg: fit.yaw_deg,
                pitch_deg: fit.pitch_deg,
                distance: fit.distance,
                target: fit.target,
            };
            let held = layout(&project, view, Some(orbit));
            let mut seen: Vec<[f32; 2]> = Vec::new();
            for camera in &held.cameras {
                seen.extend(camera.place.at);
                seen.extend(camera.place.target_at);
                seen.extend(camera.path.iter().flatten());
            }
            for light in &held.lights {
                seen.extend(light.place.at);
                seen.extend(light.place.target_at);
            }
            let state = resolve_camera_state(&scene, 20, view, Some(orbit));
            let view_proj = Mat4::from_cols_array(&state.view_proj);
            for layer in &held.layers {
                let layer = scene.timeline.layer(&layer.id).expect("layer");
                let (_, corners) = layer_box(&scene, layer, 20).expect("3D");
                for corner in corners {
                    let clip = view_proj * corner.as_vec3().extend(1.0);
                    assert!(clip.w > 0.0 && clip.z >= 0.0, "{view:?}");
                    seen.push([
                        (clip.x / clip.w * 0.5 + 0.5) * 1000.0,
                        (0.5 - clip.y / clip.w * 0.5) * 500.0,
                    ]);
                }
            }
            assert!(seen.len() > 90, "{view:?}: {}", seen.len());
            let reach = seen
                .iter()
                .map(|p| ((p[0] - 500.0).abs() / 500.0).max((p[1] - 250.0).abs() / 250.0))
                .fold(0.0, f32::max);
            // All inside with a margin, and no farther than that needs.
            assert!((0.85..=0.901).contains(&reach), "{view:?}: {reach}");
        }
    }
}

#[test]
fn a_flat_view_has_its_centre_and_size_from_the_orbit() {
    let project = project(STILL, "");
    let zoom = view_zoom_px(1000.0);
    let seen = |distance: f64, target: [f64; 3]| {
        let orbit = CustomCameraOrbit {
            yaw_deg: 77.0,
            pitch_deg: 12.0,
            distance,
            target,
        };
        let layout = layout(&project, CameraViewPreset::Front, Some(orbit));
        layout.lights[0].place.at.expect("in front")
    };
    // The lamp is at 300, -200.
    assert!(close(seen(zoom, [0.0; 3]), [800.0, 50.0]));
    assert!(close(seen(zoom * 2.0, [0.0; 3]), [650.0, 150.0]));
    assert!(close(seen(zoom, [300.0, -200.0, 900.0]), [500.0, 250.0]));
}
