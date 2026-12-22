#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use editor_core::commands::{Command, SessionError, normalize_command_json};
use editor_core::compose::{Scene, layer_placement, pin_layer};
use editor_core::project::{MediaFit, Project};
use editor_core::session::Session;
use editor_core::transforms::{FitMode, media_crop_layout};
use serde_json::json;

fn sample_project(image_fit: Option<&str>, video_fit: Option<&str>) -> String {
    let mut img = json!({
        "id": "img1",
        "trackId": "t1",
        "from": 0,
        "durationInFrames": 30,
        "type": "image",
        "mediaId": "m-img",
        "sourceWidth": 160,
        "sourceHeight": 40,
        "transform": { "x": 0, "y": 0, "width": 80, "height": 80 }
    });
    if let Some(f) = image_fit {
        img["fit"] = json!(f);
    }
    let mut vid = json!({
        "id": "vid1",
        "trackId": "t1",
        "from": 30,
        "durationInFrames": 30,
        "type": "video",
        "mediaId": "m-vid",
        "sourceWidth": 256,
        "sourceHeight": 144,
        "sourceFps": 30,
        "sourceStart": 0,
        "sourceDuration": 60,
        "speed": 1,
        "transform": { "x": 0, "y": 0, "width": 80, "height": 120 }
    });
    if let Some(f) = video_fit {
        vid["fit"] = json!(f);
    }
    let txt = json!({
        "id": "txt1",
        "trackId": "t1",
        "from": 60,
        "durationInFrames": 30,
        "type": "text",
        "text": "Hello"
    });
    json!({
        "schemaVersion": "2.1",
        "id": "fit-core",
        "name": "Fit Core Test",
        "metadata": { "width": 160, "height": 160, "fps": 30, "backgroundColor": "#000000" },
        "media": { "m-img": "/tmp/a.png", "m-vid": "/tmp/b.mp4" },
        "timeline": {
            "tracks": [{ "id": "t1", "kind": "video", "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }],
            "items": [img, vid, txt],
            "transitions": [],
            "keyframes": [],
            "compositions": [],
            "markers": []
        }
    })
    .to_string()
}

#[test]
fn media_fit_round_trips_and_rejects_invalid_values() {
    let raw = sample_project(Some("cover"), Some("stretch"));
    let parsed = Project::parse(&raw).expect("parse fit project");
    assert!(
        parsed.warnings.is_empty(),
        "warnings: {:?}",
        parsed.warnings
    );
    assert_eq!(
        parsed.timeline.layer("img1").unwrap().media_fit(),
        Some(MediaFit::Cover)
    );
    assert_eq!(
        parsed.timeline.layer("vid1").unwrap().media_fit(),
        Some(MediaFit::Stretch)
    );

    let saved = parsed.to_json().expect("serialize");
    let reloaded = Project::parse(&saved).expect("reload");
    assert_eq!(
        reloaded.timeline.layer("img1").unwrap().media_fit(),
        Some(MediaFit::Cover)
    );
    assert_eq!(
        reloaded.timeline.layer("vid1").unwrap().media_fit(),
        Some(MediaFit::Stretch)
    );

    // Invalid enum reports field name and allowed values.
    let bad = sample_project(Some("fill"), None);
    let err = Project::parse(&bad).expect_err("fit=fill must fail");
    assert!(err.0.contains("`fit:"), "err: {}", err.0);
    assert!(err.0.contains("contain, cover, stretch"), "err: {}", err.0);
}

#[test]
fn set_fit_command_mutates_persists_undoes_and_rejects_non_media() {
    let mut session = Session::from_json(&sample_project(None, None), 1).expect("open session");
    let set_cover: Command = serde_json::from_value(normalize_command_json(json!({
        "op": "setFit",
        "itemId": "img1",
        "fit": "cover"
    })))
    .expect("setFit command");
    session.apply(set_cover, Some(1)).expect("apply setFit");
    assert_eq!(
        session
            .project()
            .timeline
            .layer("img1")
            .unwrap()
            .media_fit(),
        Some(MediaFit::Cover)
    );
    let saved = session.to_json().expect("save");
    let reloaded = Project::parse(&saved).expect("reload");
    assert_eq!(
        reloaded.timeline.layer("img1").unwrap().media_fit(),
        Some(MediaFit::Cover)
    );

    // Clear fit back to default (None) removes persisted key.
    let clear_fit: Command = serde_json::from_value(normalize_command_json(json!({
        "op": "setFit",
        "itemId": "img1",
        "fit": null
    })))
    .expect("clear fit");
    session.apply(clear_fit, Some(2)).expect("apply clear");
    assert_eq!(
        session
            .project()
            .timeline
            .layer("img1")
            .unwrap()
            .media_fit(),
        None
    );

    // Undo restores cover; second undo restores None.
    session.undo(None).expect("undo clear");
    assert_eq!(
        session
            .project()
            .timeline
            .layer("img1")
            .unwrap()
            .media_fit(),
        Some(MediaFit::Cover)
    );
    session.undo(None).expect("undo set");
    assert_eq!(
        session
            .project()
            .timeline
            .layer("img1")
            .unwrap()
            .media_fit(),
        None
    );

    // Redo restores cover.
    session.redo(None).expect("redo set");
    assert_eq!(
        session
            .project()
            .timeline
            .layer("img1")
            .unwrap()
            .media_fit(),
        Some(MediaFit::Cover)
    );

    // Non-media layer (text) is refused cleanly.
    let bad_cmd: Command = serde_json::from_value(normalize_command_json(json!({
        "op": "setFit",
        "itemId": "txt1",
        "fit": "cover"
    })))
    .expect("setFit text");
    let err = session
        .apply(bad_cmd, None)
        .expect_err("text layer must reject setFit");
    assert!(matches!(err, SessionError::Invalid { .. }), "got {err:?}");
}

#[test]
fn cover_layout_clips_to_box_and_pin_layer_prebakes() {
    let layout = media_crop_layout((160.0, 40.0), (80.0, 80.0), None, FitMode::Cover);
    assert_eq!(layout.media_rect.x, -120.0);
    assert_eq!(layout.media_rect.width, 320.0);
    assert_eq!(layout.media_rect.height, 80.0);
    assert_eq!(layout.viewport_rect.x, 0.0);
    assert_eq!(layout.viewport_rect.y, 0.0);
    assert_eq!(layout.viewport_rect.width, 80.0);
    assert_eq!(layout.viewport_rect.height, 80.0);

    let proj = Project::parse(&sample_project(Some("cover"), None)).expect("parse");
    let scene = Scene::root(&proj);
    let layer = proj.timeline.layer("img1").unwrap();
    let placed = layer_placement(&scene, layer, (160, 40), 0)
        .expect("placement")
        .expect("visible");
    // Box is centered at (80,80) with 80x80 -> viewport [40, 40, 80, 80], media [-80, 40, 320, 80].
    assert_eq!(placed.viewport, [40.0, 40.0, 80.0, 80.0]);
    assert_eq!(placed.media, [-80.0, 40.0, 320.0, 80.0]);

    // Corner-pinned cover layer uses viewport box and requires pre-bake.
    let mut pinned_doc: serde_json::Value =
        serde_json::from_str(&sample_project(Some("cover"), None)).expect("json");
    pinned_doc["timeline"]["items"][0]["cornerPin"] = json!({
        "topLeft": [5.0, 0.0],
        "topRight": [0.0, 0.0],
        "bottomRight": [0.0, 0.0],
        "bottomLeft": [0.0, 0.0],
        "referenceWidth": 80.0,
        "referenceHeight": 80.0
    });
    let pinned_proj = Project::parse(&pinned_doc.to_string()).expect("parse pinned");
    let scene = Scene::root(&pinned_proj);
    let pinned = pin_layer(
        &scene,
        pinned_proj.timeline.layer("img1").unwrap(),
        Some((160, 40)),
        None,
        0,
    )
    .expect("pin")
    .expect("visible");
    assert!(pinned.needs_pre_bake);
    assert_eq!(pinned.mesh.src_rect, [0.0, 0.0, 80.0, 80.0]);
}
