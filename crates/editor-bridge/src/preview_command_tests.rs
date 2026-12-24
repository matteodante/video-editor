use crate::playback::{EnginePlayback, ViewportOpenOptions, open_viewport_for_session};
use crate::session::EngineSession;
use serde_json::{Value, json};

fn session() -> EngineSession {
    let project = json!({
        "schemaVersion": "2.1",
        "revision": 4,
        "metadata": { "width": 1000, "height": 500, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "order": 0, "items": [] }],
            "items": [{
                "id": "card", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 90,
                "shapeType": "rectangle", "fillColor": "#ff0000",
                "transform": { "x": 0, "y": 0, "width": 200, "height": 100 },
                "transform3d": { "is3d": true, "position": [0, 0, 0] }
            }],
            "cameras": [{
                "id": "eye", "trackId": "t0", "from": 0, "durationInFrames": 90, "mode": "oneNode",
                "position": [0, 0, -1000], "zoomPx": 1000
            }],
            "transitions": [],
            "keyframes": []
        },
        "media": {}
    });
    let session = EngineSession::new();
    session.open(project.to_string(), None).expect("open");
    session
}

fn pan(x: f64) -> Value {
    json!({
        "op": "steerCamera", "cameraId": "eye", "frame": 0,
        "move": { "type": "pan", "x": x, "y": 0, "pivot": [0, 0, 0] }
    })
}

fn layout(session: &EngineSession, preview: Option<Value>) -> Value {
    let mut query =
        json!({ "op": "scene3d", "frame": 0, "view": { "viewPreset": "activeCamera" } });
    if let Some(command) = preview {
        query["preview"] = command;
    }
    let answer = session.query_expression(query.to_string()).expect("layout");
    serde_json::from_str(&answer).expect("JSON")
}

#[test]
fn the_layout_answers_for_the_previewed_project_and_the_session_stays() {
    let session = session();
    let corner = |answer: &Value| answer["layers"][0]["outline"][0][0].as_f64().expect("x");
    let before = layout(&session, None);
    assert_eq!(corner(&before), 400.0);
    assert_eq!(before["activeCameraId"], "eye");
    assert_eq!(before["cameras"], json!([]));
    assert_eq!(before["fit"], Value::Null);
    let moved = layout(&session, Some(pan(50.0)));
    assert!((corner(&moved) - 450.0).abs() < 0.01, "{moved}");
    assert_eq!(moved["layers"][0]["center"], json!([0.0, 0.0, 0.0]));
    assert_eq!(layout(&session, None), before);
    assert_eq!(session.revision(), 4);
    assert_eq!(session.undo_depth(None), 0);
}

#[test]
fn a_preview_reaches_the_playback_and_not_the_session() {
    let session = session();
    let mut playback: EnginePlayback = open_viewport_for_session(
        &session,
        ViewportOpenOptions {
            ring: 2,
            player_width: Some(64.0),
            player_height: Some(32.0),
            device_pixel_ratio: Some(1.0),
            quality: Some(1.0),
            cache_dir: None,
            composition_id: None,
            media: None,
            hdr: Some(false),
        },
    )
    .expect("viewport");
    let json = session.project_json().expect("project");
    for x in [10.0, 20.0, 30.0] {
        playback
            .preview_command(&session, pan(x).to_string(), None)
            .expect("preview");
    }
    let batch = json!({ "op": "batch", "commands": [pan(5.0), pan(5.0)] });
    playback
        .preview_command(&session, batch.to_string(), None)
        .expect("batch");
    let mut wrong = pan(10.0);
    wrong["frame"] = json!(500);
    let error = playback
        .preview_command(&session, wrong.to_string(), None)
        .expect_err("out of the camera");
    assert!(error.reason.contains("outside camera `eye`"), "{error}");
    playback
        .clear_preview_patch(&session, None, None)
        .expect("clear");
    assert_eq!(session.project_json().expect("project"), json);
    assert_eq!((session.revision(), session.undo_depth(None)), (4, 0));
    playback.close();
}
