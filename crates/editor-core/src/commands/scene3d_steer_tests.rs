use super::*;
use crate::keyframes::Easing;
use crate::project::{CameraViewPreset, SCHEMA_VERSION, Scene3dCameraState};
use crate::scene3d_camera::resolve_camera_state;
use crate::session::Session;
use glam::{Mat4, Vec3};

/// Cameras that stand differently: plain, rolled, turned, on a parent, looking at a point.
const RIGS: [(&str, &str); 10] = [
    (
        "one node",
        r#""mode": "oneNode", "position": [0, 0, -1000]"#,
    ),
    (
        "one node, rolled",
        r#""mode": "oneNode", "position": [300, -200, -900], "rotation": [12, -25, 40]"#,
    ),
    (
        "one node, turned twice",
        r#""mode": "oneNode", "position": [0, 100, -700], "rotation": [-8, 200, 5], "orientation": [10, 20, 0]"#,
    ),
    (
        "one node, on a parent",
        r#""mode": "oneNode", "position": [50, 0, -800], "rotation": [0, 15, 0], "parentId": "base""#,
    ),
    (
        "two nodes",
        r#""mode": "twoNode", "position": [0, 0, -1000], "pointOfInterest": [0, 0, 0]"#,
    ),
    (
        "two nodes, rolled",
        r#""mode": "twoNode", "position": [400, -300, -900], "pointOfInterest": [20, 30, 40], "rotation": [0, 0, 25]"#,
    ),
    (
        "two nodes, looking beside the point",
        r#""mode": "twoNode", "position": [100, -300, -900], "pointOfInterest": [0, 0, 0], "rotation": [4, -6, 10]"#,
    ),
    (
        "two nodes, on a parent",
        r#""mode": "twoNode", "position": [0, -100, -900], "pointOfInterest": [0, 50, 0], "parentId": "base""#,
    ),
    (
        "two nodes, looking aside",
        r#""mode": "twoNode", "position": [0, 0, -1000], "pointOfInterest": [0, 0, 0], "orientation": [0, 45, 0], "rotation": [0, 0, 30]"#,
    ),
    (
        BEHIND,
        r#""mode": "twoNode", "position": [0, 0, -1000], "pointOfInterest": [0, 0, 0], "orientation": [0, 120, 0]"#,
    ),
];

const FRONT: &str = RIGS[0].1;
/// Its point of interest is behind it, so it is not in the picture.
const BEHIND: &str = "two nodes, looking back";

fn key_lanes(properties: &[(&str, f64, f64)]) -> String {
    let lanes: Vec<String> = properties
        .iter()
        .map(|(property, from, to)| {
            format!(
                r#"{{"property": "{property}", "keyframes": [
                    {{"id": "a", "frame": 0, "value": {from}, "easing": "ease-in-out"}},
                    {{"id": "b", "frame": 40, "value": {to}, "easing": "linear"}}]}}"#
            )
        })
        .collect();
    format!(r#"{{"itemId": "eye", "lanes": [{}]}}"#, lanes.join(","))
}

/// A camera `eye` from frame 10 to 89, a card, a flat layer, a locked card and the parent `base`.
fn session(camera: &str, keyframes: &str) -> Session {
    let item = |id: &str, track: &str, is_3d: bool, more: &str| {
        format!(
            r#"{{"id": "{id}", "type": "shape", "trackId": "{track}", "from": 0, "durationInFrames": 90, "shapeType": "rectangle",
               "transform": {{"x": 0, "y": 0, "width": 200, "height": 100}}, "transform3d": {{"is3d": {is_3d}, {more}}}}}"#
        )
    };
    let items = [
        item(
            "card",
            "t0",
            true,
            r#""position": [300, 120, 250], "rotation": [10, 35, 5], "anchor": [40, 0, 0]"#,
        ),
        item("flat", "t0", false, r#""position": [0, 0, 0]"#),
        item("shut", "t1", true, r#""position": [0, 0, 0]"#),
        item(
            "base",
            "t0",
            true,
            r#""position": [200, 50, 100], "rotation": [10, 30, 0], "scale": [150, 80, 100]"#,
        ),
    ];
    let track = |id: &str, order: u32, locked: bool| {
        format!(
            r#"{{"id": "{id}", "name": "{id}", "kind": "video", "order": {order}, "locked": {locked}, "items": []}}"#
        )
    };
    let json = format!(
        r#"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 1000, "height": 500, "fps": 30}},
            "timeline": {{
                "tracks": [{}, {}],
                "items": [{}],
                "cameras": [{{"id": "eye", "trackId": "t0", "from": 10, "durationInFrames": 80, "zoomPx": 1000,
                    "dof": {{"enabled": true, "focusDistance": 600}}, {camera}}}],
                "transitions": [], "keyframes": [{keyframes}]
            }}
        }}"#,
        track("t0", 0, false),
        track("t1", 1, true),
        items.join(",")
    );
    Session::from_json(&json, 7).expect("open")
}

fn steer(frame: i64, camera_move: CameraMove) -> Command {
    steer_keyed(frame, camera_move, &[])
}

fn steer_keyed(frame: i64, camera_move: CameraMove, keyed: &[&str]) -> Command {
    Command::SteerCamera {
        composition_id: None,
        camera_id: "eye".into(),
        frame,
        camera_move: Box::new(camera_move),
        keyed: keyed.iter().map(|k| (*k).to_owned()).collect(),
    }
}

fn orbit(yaw_deg: f64, pitch_deg: f64, pivot: Option<[f64; 3]>) -> CameraMove {
    CameraMove::Orbit {
        yaw_deg,
        pitch_deg,
        pivot,
    }
}

fn look(yaw_deg: f64, pitch_deg: f64, roll_deg: Option<f64>) -> CameraMove {
    CameraMove::Look {
        yaw_deg,
        pitch_deg,
        roll_deg,
    }
}

fn after(session: &Session, command: &Command) -> Project {
    session.preview(command).expect("steer")
}

fn values(project: &Project, frame: i64) -> CameraValues {
    let camera = project.timeline.camera("eye").expect("camera");
    camera_values(&Scene::root(project), camera, frame)
}

fn state(project: &Project, frame: i64) -> Scene3dCameraState {
    resolve_camera_state(
        &Scene::root(project),
        frame,
        CameraViewPreset::ActiveCamera,
        None,
    )
}

fn eye(project: &Project, frame: i64) -> Vec3 {
    Vec3::from_array(state(project, frame).eye_world)
}

/// Where a point of the scene is in the picture, and how deep.
fn seen(project: &Project, frame: i64, point: [f64; 3]) -> Vec3 {
    let clip = Mat4::from_cols_array(&state(project, frame).view_proj)
        * DVec3::from(point).as_vec3().extend(1.0);
    Vec3::new(
        (clip.x / clip.w * 0.5 + 0.5) * 1000.0,
        (0.5 - clip.y / clip.w * 0.5) * 500.0,
        clip.w,
    )
}

fn near(a: Vec3, b: Vec3, by: f32, what: &str) {
    assert!(a.abs_diff_eq(b, by), "{what}: {a} is not {b}");
}

fn pivot_of(project: &Project, frame: i64) -> [f64; 3] {
    let camera = project.timeline.camera("eye").expect("camera");
    CameraRig::at(&Scene::root(project), camera, frame)
        .expect("rig")
        .default_pivot()
        .to_array()
}

#[test]
fn an_orbit_keeps_the_pivot_where_it_is_in_the_picture() {
    for (name, camera) in RIGS {
        let session = session(camera, "");
        let before = session.project();
        for pivot in [None, Some([60.0, 40.0, 30.0])] {
            for (yaw, pitch) in [(30.0, 0.0), (0.0, 20.0), (-140.0, -15.0)] {
                let moved = after(&session, &steer(20, orbit(yaw, pitch, pivot)));
                let point = pivot.unwrap_or_else(|| pivot_of(before, 20));
                near(
                    seen(&moved, 20, point),
                    seen(before, 20, point),
                    0.1,
                    &format!("{name}, {yaw} {pitch} around {pivot:?}"),
                );
                assert!(eye(&moved, 20).distance(eye(before, 20)) > 100.0, "{name}");
            }
        }
    }
}

#[test]
fn an_orbit_goes_to_the_right_and_up() {
    for camera in [FRONT, RIGS[4].1] {
        let session = session(camera, "");
        let round = |yaw, pitch| {
            let origin = Some([0.0; 3]);
            eye(&after(&session, &steer(20, orbit(yaw, pitch, origin))), 20)
        };
        near(round(90.0, 0.0), Vec3::new(1000.0, 0.0, 0.0), 0.1, "yaw");
        let high = Vec3::new(0.0, -500.0, -866.0254);
        near(round(0.0, 30.0), high, 0.1, "pitch");
    }
}

#[test]
fn a_pan_takes_what_is_as_deep_as_the_pivot_along_with_the_pointer() {
    for (name, camera) in RIGS {
        let session = session(camera, "");
        let before = session.project();
        let pivot = pivot_of(before, 20);
        let slide = CameraMove::Pan {
            x: 40.0,
            y: -25.0,
            pivot: None,
        };
        let moved = after(&session, &steer(20, slide));
        if name == BEHIND {
            continue;
        }
        let there = seen(before, 20, pivot) + Vec3::new(40.0, -25.0, 0.0);
        near(seen(&moved, 20, pivot), there, 0.1, name);
    }
}

#[test]
fn a_dolly_changes_the_distance_and_nothing_else_in_the_picture() {
    for (name, camera) in RIGS {
        let session = session(camera, "");
        let before = session.project();
        let pivot = [60.0, 40.0, 30.0];
        let closer = |factor| {
            let pivot = Some(pivot);
            after(&session, &steer(20, CameraMove::Dolly { factor, pivot }))
        };
        let from = seen(before, 20, pivot);
        near(
            seen(&closer(0.5), 20, pivot),
            from * Vec3::new(1.0, 1.0, 0.5),
            0.1,
            name,
        );
        // Never into the pivot itself, where a camera has nothing to look at.
        assert!(state(&closer(1e-12), 20).view.iter().all(|v| v.is_finite()));
    }
}

#[test]
fn a_look_turns_in_place() {
    for (name, camera) in RIGS {
        let session = session(camera, "");
        let before = session.project();
        for turn in [
            look(10.0, 0.0, None),
            look(0.0, 10.0, None),
            look(0.0, 0.0, Some(15.0)),
        ] {
            let moved = after(&session, &steer(20, turn));
            near(eye(&moved, 20), eye(before, 20), 0.01, name);
        }
    }
    let session = session(FRONT, "");
    let point = |turn| seen(&after(&session, &steer(20, turn)), 20, [100.0, 0.0, 0.0]);
    assert!(point(look(10.0, 0.0, None)).x < 500.0, "looks right");
    assert!(point(look(0.0, 10.0, None)).y > 300.0, "looks up");
    // The camera leans to the right, so the picture goes the other way.
    let leaned = point(look(0.0, 0.0, Some(90.0)));
    near(leaned, Vec3::new(500.0, 150.0, 1000.0), 0.1, "roll");
}

#[test]
fn an_aim_and_a_frame_put_the_layer_in_the_middle_and_keep_the_horizon() {
    for (name, camera) in RIGS {
        let session = session(camera, "");
        let before = session.project();
        let scene = Scene::root(before);
        let card = scene.timeline.layer("card").expect("card");
        let (centre, corners) = layer_box(&scene, card, 20).expect("3D");
        let middle = |project: &Project| {
            let at = seen(project, 20, centre.to_array());
            near(
                at.truncate().extend(0.0),
                Vec3::new(500.0, 250.0, 0.0),
                0.1,
                name,
            );
        };
        let item_id = || "card".to_owned();
        let aimed = after(&session, &steer(20, CameraMove::Aim { item_id: item_id() }));
        middle(&aimed);
        near(eye(&aimed, 20), eye(before, 20), 0.01, name);

        let framed = after(
            &session,
            &steer(20, CameraMove::Frame { item_id: item_id() }),
        );
        middle(&framed);
        let reach = corners
            .iter()
            .map(|corner| {
                let at = seen(&framed, 20, corner.to_array());
                ((at.x - 500.0).abs() / 500.0).max((at.y - 250.0).abs() / 250.0)
            })
            .fold(0.0, f32::max);
        assert!((reach - 0.9).abs() < 0.001, "{name}: {reach}");
    }
    for (name, camera) in RIGS.iter().filter(|(name, _)| !name.contains("parent")) {
        let session = session(camera, "");
        let item_id = || "card".to_owned();
        for turn in [
            CameraMove::Aim { item_id: item_id() },
            CameraMove::Frame { item_id: item_id() },
        ] {
            let (was, is) = (
                roll(session.project()),
                roll(&after(&session, &steer(20, turn))),
            );
            assert!((was - is).abs() < 0.01, "{name}: {was} {is}");
        }
    }
}

/// How far the picture leans, from the scene's up in it.
fn roll(project: &Project) -> f32 {
    let view = state(project, 20).view;
    let up = Vec3::new(view[4], view[5], view[6]);
    (up.x).atan2(-up.y).to_degrees()
}

#[test]
fn a_look_and_an_orbit_go_the_same_way_from_every_rig() {
    // Where the camera looks, in the axes of the picture before the move.
    let ahead = |project: &Project| {
        let view = state(project, 20).view;
        Vec3::new(view[2], view[6], view[10])
    };
    for (name, camera) in RIGS {
        let session = session(camera, "");
        let before = session.project();
        let view = Mat4::from_cols_array(&state(before, 20).view);
        for (yaw, pitch) in [(20.0, 0.0), (0.0, 20.0)] {
            let looked = after(&session, &steer(20, look(yaw, pitch, None)));
            let turned = view.transform_vector3(ahead(&looked));
            let along = if yaw > 0.0 { turned.x } else { turned.y };
            assert!(along > 0.2, "{name}: {yaw} {pitch}: {turned}");
            if name == BEHIND {
                continue;
            }
            let round = after(&session, &steer(20, orbit(yaw, pitch, None)));
            let went = view.transform_vector3(eye(&round, 20) - eye(before, 20));
            let along = if yaw > 0.0 { went.x } else { went.y };
            assert!(along > 0.0, "{name}: {yaw} {pitch}: {went}");
        }
    }
}

#[test]
fn a_two_node_camera_that_looks_straight_up_or_down_moves_the_way_of_the_picture() {
    let turned_up = r#""mode": "twoNode", "position": [0, 0, -1000], "pointOfInterest": [0, 0, 0], "orientation": [-90, 0, 0]"#;
    let above = r#""mode": "twoNode", "position": [0, -1000, 0], "pointOfInterest": [0, 0, 0], "rotation": [0, 0, 90]"#;
    let ahead = |project: &Project| {
        let view = state(project, 20).view;
        Vec3::new(view[2], view[6], view[10])
    };
    // Away from the pole: down from straight up, up from straight down.
    for (name, camera, pitch) in [("up", turned_up, -20.0), ("above", above, 20.0)] {
        let session = session(camera, "");
        let view = Mat4::from_cols_array(&state(session.project(), 20).view);
        let looked = after(&session, &steer(20, look(0.0, pitch, None)));
        let turned = view.transform_vector3(ahead(&looked));
        let expected = (pitch as f32).to_radians().sin();
        assert!((turned.y - expected).abs() < 0.001, "{name}: {turned}");
        assert!(turned.x.abs() < 0.001, "{name}: {turned}");
    }
    let aim = CameraMove::Aim {
        item_id: "card".to_owned(),
    };
    let level = after(&session(turned_up, ""), &steer(20, aim.clone()));
    assert!(roll(&level).abs() < 0.01, "{}", roll(&level));
    let leaning = after(&session(above, ""), &steer(20, aim));
    assert!(
        (roll(&leaning).abs() - 90.0).abs() < 0.01,
        "{}",
        roll(&leaning)
    );
}

#[test]
fn a_focus_is_as_deep_as_the_layer() {
    let session = session(FRONT, "");
    let focus = CameraMove::Focus {
        item_id: "card".into(),
    };
    let scene = Scene::root(session.project());
    let card = scene.timeline.layer("card").expect("card");
    let (centre, _) = layer_box(&scene, card, 20).expect("3D");
    let focused = after(&session, &steer(20, focus.clone()));
    let distance = values(&focused, 20).focus_distance;
    assert!((distance - (centre.z + 1000.0)).abs() < 0.001, "{distance}");

    let turned = Session::new(after(&session, &steer(20, look(180.0, 0.0, None))), 0);
    let error = turned.preview(&steer(20, focus)).expect_err("behind");
    assert!(error.to_string().contains("behind camera `eye`"), "{error}");
}

#[test]
fn a_place_changes_only_the_axes_it_names() {
    let session = session(RIGS[1].1, "");
    let place: CameraMove = serde_json::from_str(
        r#"{"type": "place", "position": [null, 12.345678, null], "rotation": [null, null, 0], "zoomPx": 777.5}"#,
    )
    .expect("parse");
    let placed = values(&after(&session, &steer(20, place)), 20);
    assert_eq!(placed.position, [300.0, 12.345678, -900.0]);
    assert_eq!(placed.rotation, [12.0, -25.0, 0.0]);
    assert_eq!((placed.zoom_px, placed.focus_distance), (777.5, 600.0));
}

#[test]
fn a_camera_without_its_own_zoom_keeps_one_that_follows_its_lens() {
    let json = session(FRONT, "").to_json().expect("json");
    let session = Session::from_json(&json.replace(r#""zoomPx":1000"#, r#""filmSizeMm":36"#), 0)
        .expect("open");
    assert_eq!(
        session.project().timeline.camera("eye").map(|c| c.zoom_px),
        Some(None)
    );
    let place: CameraMove =
        serde_json::from_str(r#"{"type": "place", "zoomPx": 2000}"#).expect("parse");
    let zoomed = after(&session, &steer(20, place));
    let camera = zoomed.timeline.camera("eye").expect("camera");
    assert_eq!((camera.zoom_px, camera.focal_length_mm), (None, 72.0));
    assert_eq!(values(&zoomed, 20).zoom_px, 2000.0);
}

#[test]
fn a_value_with_keys_gets_a_key_and_the_others_are_stored() {
    let lanes = key_lanes(&[
        ("x", 0.0, 0.0),
        ("rotationY", 0.0, 0.0),
        ("cameraZoom", 1000.0, 1000.0),
    ]);
    let mut session = session(FRONT, &lanes);
    let origin = Some([0.0; 3]);
    let delta = session
        .apply(steer(30, orbit(90.0, 0.0, origin)), Some(7))
        .expect("orbit");
    assert_eq!(
        delta.changes,
        [ChangeKind::Transforms, ChangeKind::Keyframes]
    );
    assert_eq!(delta.affected_frame_ranges, [(10, 90)]);
    let project = session.project();
    let keys = project.timeline.keyframes("eye").expect("keys");
    // Lane frames count from the start of the camera.
    let frames = |property| -> Vec<f64> { keys.lane(&property).iter().map(|k| k.frame).collect() };
    assert_eq!(frames(PropertyId::X), [0.0, 20.0, 40.0]);
    assert_eq!(frames(PropertyId::RotationY), [0.0, 20.0, 40.0]);
    assert_eq!(
        keys.lane(&PropertyId::X)[1].value,
        PropertyValue::Scalar(1000.0)
    );
    assert_eq!(keys.lane(&PropertyId::X)[1].easing, Easing::Linear);
    // Nothing turned the zoom, the height or the other angles.
    assert_eq!(frames(PropertyId::CameraZoom), [0.0, 40.0]);
    assert_eq!(keys.lanes.len(), 3);
    let camera = project.timeline.camera("eye").expect("camera");
    assert_eq!(camera.position, [0.0, 0.0, 0.0]);
    near(
        eye(project, 30),
        Vec3::new(1000.0, 0.0, 0.0),
        0.01,
        "at the key",
    );

    session
        .apply(steer(10, orbit(45.0, 0.0, origin)), None)
        .expect("orbit on a key");
    let keys = session.project().timeline.keyframes("eye").expect("keys");
    let first = &keys.lane(&PropertyId::X)[0];
    assert_eq!(first.easing, Easing::EaseInOut);
    assert_eq!(first.id.as_deref(), Some("a"));
}

#[test]
fn a_keyed_name_starts_a_lane_when_its_value_changes() {
    let session = session(FRONT, "");
    let all = ["x", "y", "z", "rotationX", "rotationY", "rotationZ"];
    let moved = after(
        &session,
        &steer_keyed(30, orbit(90.0, 0.0, Some([0.0; 3])), &all),
    );
    let keys = moved.timeline.keyframes("eye").expect("keys");
    let lanes: Vec<&PropertyId> = keys.lanes.iter().map(|l| &l.property).collect();
    assert_eq!(
        lanes,
        [&PropertyId::X, &PropertyId::Z, &PropertyId::RotationY]
    );
    assert_eq!(
        moved.timeline.camera("eye").map(|c| c.position),
        Some([0.0, 0.0, -1000.0])
    );
}

#[test]
fn every_rig_moves_the_same_with_keys_as_without() {
    for (name, camera) in RIGS {
        let still = session(camera, "");
        let v = values(still.project(), 20);
        let lanes: Vec<(String, f64)> = v
            .by_lane()
            .iter()
            .map(|(property, value)| (PropertyRegistry::canonical_key(property), *value))
            .collect();
        let lanes: Vec<(&str, f64, f64)> = lanes
            .iter()
            .map(|(name, v)| (name.as_str(), *v, *v))
            .collect();
        let keyed = session(camera, &key_lanes(&lanes));
        for turn in [
            orbit(25.0, -10.0, None),
            look(-12.0, 7.0, Some(3.0)),
            CameraMove::Frame {
                item_id: "card".into(),
            },
        ] {
            let a = after(&still, &steer(20, turn.clone()));
            let b = after(&keyed, &steer(20, turn));
            assert_eq!(values(&a, 20), values(&b, 20), "{name}");
            // The camera of the keyed one is where it was at its other keys.
            near(eye(&b, 10), eye(still.project(), 20), 0.01, name);
        }
    }
}

#[test]
fn angles_go_on_past_half_a_turn() {
    for start in [179.0, -181.0, 264.0, -541.0] {
        let camera =
            format!(r#""mode": "oneNode", "position": [0, 0, -1000], "rotation": [0, {start}, 0]"#);
        let mut session = session(&camera, "");
        for step in 1..=80 {
            session
                .apply(steer(20, look(5.0, 0.0, None)), None)
                .expect("look");
            let [x, y, z] = values(session.project(), 20).rotation;
            let wanted = start + 5.0 * f64::from(step);
            assert!((y - wanted).abs() < 0.01, "{y} is not {wanted}");
            assert!(x.abs() < 0.01 && z.abs() < 0.01, "{x} {z}");
        }
    }
    // Over the top a one-node camera goes on, upside down.
    let mut session = session(FRONT, "");
    let mut last = values(session.project(), 20).rotation;
    for _ in 0..72 {
        session
            .apply(steer(20, look(0.0, 5.0, None)), None)
            .expect("look");
        let next = values(session.project(), 20).rotation;
        assert!(
            (0..3).all(|i| (next[i] - last[i]).abs() < 5.01),
            "{last:?} {next:?}"
        );
        last = next;
    }
    assert!((last[0] - 360.0).abs() < 0.01, "{last:?}");
}

#[test]
fn a_two_node_camera_stops_before_it_looks_straight_down() {
    let mut session = session(RIGS[4].1, "");
    for _ in 0..3 {
        session
            .apply(steer(20, orbit(0.0, 80.0, None)), None)
            .expect("orbit");
    }
    let above = eye(session.project(), 20);
    assert!((above.length() - 1000.0).abs() < 0.1);
    assert!(above.y < -999.0 && above.z < -1.0, "{above}");
}

#[test]
fn undo_puts_back_the_camera_and_its_keys_and_redo_takes_them_again() {
    for keyframes in [
        "",
        &key_lanes(&[("x", 5.0, 80.0), ("pointOfInterestY", 1.0, 2.0)]),
    ] {
        for (name, camera) in RIGS {
            let mut session = session(camera, keyframes);
            let before = session.project().clone();
            let command = steer_keyed(25, orbit(33.0, 12.0, None), &["z"]);
            session.apply(command, None).expect("orbit");
            let moved = session.project().clone();
            assert_ne!(moved, before, "{name}");
            session.undo(None).expect("undo");
            assert_eq!(*session.project(), before, "{name}");
            session.redo(None).expect("redo");
            assert_eq!(*session.project(), moved, "{name}");
        }
    }
}

#[test]
fn keys_of_the_point_of_interest_are_saved_and_read_again() {
    let mut session = session(RIGS[5].1, "");
    let all = ["pointOfInterestX", "pointOfInterestY", "pointOfInterestZ"];
    session
        .apply(steer_keyed(25, look(20.0, 10.0, None), &all), None)
        .expect("look");
    let json = session.to_json().expect("json");
    assert!(json.contains("pointOfInterestZ"));
    let read = Project::parse(&json).expect("parse");
    let keys = read.timeline.keyframes("eye").expect("keys");
    assert_eq!(keys.lanes.len(), 3);
    assert_eq!(values(&read, 25), values(session.project(), 25));
    assert_eq!(state(&read, 60), state(session.project(), 60));
}

#[test]
fn a_preview_leaves_the_session_alone() {
    let mut session = session(FRONT, "");
    session
        .apply(steer(20, look(5.0, 0.0, None)), None)
        .expect("look");
    session.undo(None).expect("undo");
    let before = session.project().clone();
    let shown = after(&session, &steer(20, orbit(30.0, 0.0, None)));
    assert_ne!(shown, before);
    assert_eq!(*session.project(), before);
    assert_eq!((session.undo_depth(None), session.redo_depth(None)), (0, 1));
    let revision = session.revision();
    assert!(session.preview(&steer(500, orbit(1.0, 0.0, None))).is_err());
    assert_eq!(session.revision(), revision);
}

#[test]
fn an_expression_adds_to_the_written_value_and_a_link_refuses() {
    let expression = |source: &str| Command::SetPropertyExpression {
        composition_id: None,
        item_id: "eye".into(),
        target_property: "x".into(),
        source: source.into(),
        enabled: true,
    };
    let to_the_side = || steer(20, orbit(90.0, 0.0, Some([0.0; 3])));
    let mut session = session(FRONT, "");
    session.apply(expression("value + 25"), None).expect("set");
    let moved = after(&session, &to_the_side());
    let distance = 1000.0_f32.hypot(25.0);
    assert!((eye(&moved, 20).length() - distance).abs() < 0.01);
    let camera = moved.timeline.camera("eye").expect("camera");
    assert!((camera.position[0] - (1000.0 - 25.0)).abs() < 0.01);

    session.apply(expression("25"), None).expect("set");
    let before = session.project().clone();
    let error = session.apply(to_the_side(), None).expect_err("fixed");
    assert!(
        error.to_string().contains("`x` of camera `eye` follows"),
        "{error}"
    );
    assert_eq!(*session.project(), before);
}

#[test]
fn says_what_is_wrong() {
    let mut session = session(FRONT, "");
    let mut refused = |command: Command, reason: &str| {
        let before = session.project().clone();
        let error = session.apply(command, None).expect_err(reason).to_string();
        assert!(error.contains(reason), "{error}");
        assert_eq!(*session.project(), before);
    };
    let aim = |item_id: &str| CameraMove::Aim {
        item_id: item_id.into(),
    };
    let turn = || look(5.0, 0.0, None);
    refused(
        steer(90, turn()),
        "frame 90 is outside camera `eye`, which runs from 10 to 89",
    );
    refused(steer(9, turn()), "frame 9 is outside");
    refused(steer(20, aim("gone")), "layer `gone`");
    refused(steer(20, aim("flat")), "layer `flat` is flat");
    refused(
        steer_keyed(20, turn(), &["opacity"]),
        "a camera has no `opacity`",
    );
    refused(steer(20, look(f64::NAN, 0.0, None)), "finite");
    for factor in [0.0, -1.0, f64::INFINITY] {
        refused(
            steer(
                20,
                CameraMove::Dolly {
                    factor,
                    pivot: None,
                },
            ),
            "`factor`",
        );
    }
    let nowhere = Some([f64::NAN, 0.0, 0.0]);
    for turn in [
        orbit(5.0, 0.0, nowhere),
        CameraMove::Pan {
            x: 40.0,
            y: 0.0,
            pivot: nowhere,
        },
        CameraMove::Dolly {
            factor: 0.5,
            pivot: nowhere,
        },
    ] {
        refused(steer(20, turn), "`pivot`");
    }
    let place = r#"{"type": "place", "aperture": -1}"#;
    refused(
        steer(20, serde_json::from_str(place).expect("parse")),
        "`cameraAperture`",
    );
    let gone = Command::SteerCamera {
        composition_id: None,
        camera_id: "gone".into(),
        frame: 20,
        camera_move: Box::new(turn()),
        keyed: vec![],
    };
    refused(gone, "camera `gone`");
    let at_a_locked_layer = steer(20, aim("shut"));
    assert!(session_on("t0").preview(&at_a_locked_layer).is_ok());
    let on_locked_track = session_on("t1");
    let error = on_locked_track
        .preview(&steer(20, turn()))
        .expect_err("locked");
    assert!(
        error
            .to_string()
            .contains("the track of camera `eye` is locked"),
        "{error}"
    );
}

fn session_on(track: &str) -> Session {
    let mut project = session(FRONT, "").project().clone();
    project.timeline.cameras[0].track_id = track.to_owned();
    Session::new(project, 0)
}

#[test]
fn steer_camera_undo_and_rollback_preserve_disabled_expressions_and_links() {
    let disabled_kf = r#"{
        "itemId": "eye",
        "lanes": [],
        "expressions": [
            {"type": "expression", "targetProperty": "y", "source": "500", "enabled": false, "language": "ae"}
        ],
        "links": [
            {"type": "link", "sourceItemId": "card", "sourceProperty": "x", "targetProperty": "x", "enabled": false, "timeOffsetFrames": 0}
        ]
    }"#;
    let mut s = session(FRONT, disabled_kf);
    let before_kf = s
        .project()
        .timeline
        .keyframes
        .get("eye")
        .cloned()
        .expect("kf");
    assert_eq!(before_kf.expressions.len(), 1);
    assert_eq!(before_kf.links.len(), 1);
    // `timeline.keyframes("eye")` returns None because every expression/link is disabled.
    assert!(s.project().timeline.keyframes("eye").is_none());

    s.apply(steer_keyed(20, look(10.0, 0.0, None), &["rotationY"]), None)
        .expect("steer camera");
    s.undo(None).expect("undo steer camera");
    assert_eq!(
        s.project().timeline.keyframes.get("eye"),
        Some(&before_kf),
        "undo must preserve disabled expressions and links on camera"
    );

    // Also verify rollback when another lane has an enabled expression.
    let mixed_kf = r#"{
        "itemId": "eye",
        "lanes": [],
        "expressions": [
            {"type": "expression", "targetProperty": "y", "source": "500", "enabled": false, "language": "ae"},
            {"type": "expression", "targetProperty": "x", "source": "25", "enabled": true, "language": "ae"}
        ]
    }"#;
    let mut s_rb = session(FRONT, mixed_kf);
    let before_rb = s_rb
        .project()
        .timeline
        .keyframes
        .get("eye")
        .cloned()
        .expect("kf");
    assert!(
        s_rb.apply(steer(20, orbit(90.0, 0.0, Some([0.0; 3]))), None)
            .is_err()
    );
    assert_eq!(
        s_rb.project().timeline.keyframes.get("eye"),
        Some(&before_rb),
        "rollback must preserve disabled expressions on camera"
    );
}
