use super::*;
use crate::project::SCHEMA_VERSION;
use crate::session::Session;

fn precomp_project(source_fps: Option<f64>, with_lane: bool) -> String {
    let source_fps_field = source_fps
        .map(|fps| format!(r#", "sourceFps": {fps}"#))
        .unwrap_or_default();
    let keyframes = if with_lane {
        r#"{"itemId": "c1", "lanes": [{"property": "timeRemap", "keyframes": [{"id": "k0", "frame": 0, "value": 0.5, "easing": "linear"}]}]}"#
    } else {
        ""
    };
    format!(
        r##"{{
          "schemaVersion": "{SCHEMA_VERSION}",
          "metadata": {{"width": 256, "height": 144, "fps": 60}},
          "timeline": {{
            "tracks": [{{"id": "t1", "name": "V1", "kind": "video", "order": 0, "items": []}}],
            "items": [{{
              "id": "c1", "type": "composition", "trackId": "t1", "compositionId": "sub",
              "from": 100, "durationInFrames": 120, "compositionWidth": 128, "compositionHeight": 72,
              "sourceStart": 12, "speed": 1{source_fps_field},
              "transform": {{"x": 0, "y": 0, "width": 128, "height": 72, "rotation": 0, "opacity": 1}}
            }}],
            "transitions": [],
            "keyframes": [{keyframes}],
            "compositions": [{{
              "id": "sub", "name": "sub", "fps": 24, "width": 128, "height": 72, "durationInFrames": 240,
              "tracks": [], "items": [], "transitions": [], "keyframes": []
            }}]
          }}
        }}"##
    )
}

#[test]
fn set_time_remap_computes_natural_time_with_composition_fps_and_undoes() {
    let mut session = Session::from_json(&precomp_project(Some(48.0), false), 0)
        .unwrap_or_else(|e| panic!("open: {e}"));
    session
        .apply(
            Command::SetTimeRemap {
                composition_id: None,
                item_id: "c1".into(),
                enabled: true,
                seconds: None,
                frame: Some(160),
            },
            None,
        )
        .unwrap_or_else(|e| panic!("enable: {e}"));
    let layer = session.project().timeline.layer("c1").expect("layer");
    assert!((layer.time_remap.expect("enabled") - 2.5).abs() < 1e-9);

    session.undo(None).unwrap_or_else(|e| panic!("undo: {e}"));
    assert_eq!(
        session
            .project()
            .timeline
            .layer("c1")
            .expect("layer")
            .time_remap,
        None
    );
}

#[test]
fn set_time_remap_disable_clears_value_and_keyframe_lane_and_undoes_both() {
    let mut session =
        Session::from_json(&precomp_project(None, true), 0).unwrap_or_else(|e| panic!("open: {e}"));
    session
        .apply(
            Command::SetTimeRemap {
                composition_id: None,
                item_id: "c1".into(),
                enabled: true,
                seconds: Some(999.0),
                frame: None,
            },
            None,
        )
        .unwrap_or_else(|e| panic!("set clamped: {e}"));
    let clamped = session
        .project()
        .timeline
        .layer("c1")
        .expect("layer")
        .time_remap
        .expect("set");
    assert!((clamped - 239.0 / 24.0).abs() < 1e-9);

    session
        .apply(
            Command::SetTimeRemap {
                composition_id: None,
                item_id: "c1".into(),
                enabled: false,
                seconds: None,
                frame: None,
            },
            None,
        )
        .unwrap_or_else(|e| panic!("disable: {e}"));
    assert_eq!(
        session
            .project()
            .timeline
            .layer("c1")
            .expect("layer")
            .time_remap,
        None
    );
    assert!(session.project().timeline.keyframes("c1").is_none());

    session.undo(None).unwrap_or_else(|e| panic!("undo: {e}"));
    let restored = session
        .project()
        .timeline
        .layer("c1")
        .expect("layer")
        .time_remap
        .expect("restored");
    assert!((restored - 239.0 / 24.0).abs() < 1e-9);
    assert_eq!(
        session
            .project()
            .timeline
            .keyframes("c1")
            .expect("restored lane")
            .lane(&PropertyId::TimeRemap)
            .len(),
        1
    );
}

#[test]
fn update_composition_syncs_nested_composition_wrappers_and_undoes() {
    let json = format!(
        r##"{{
          "schemaVersion": "{SCHEMA_VERSION}",
          "metadata": {{"width": 640, "height": 360, "fps": 30}},
          "timeline": {{
            "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
            "items": [{{
              "id": "wrap-outer", "type": "composition", "trackId": "t0", "compositionId": "comp-outer",
              "from": 0, "durationInFrames": 60, "compositionWidth": 640, "compositionHeight": 360,
              "transform": {{"x": 0, "y": 0, "width": 640, "height": 360, "rotation": 0, "opacity": 1}}
            }}],
            "transitions": [],
            "keyframes": [],
            "compositions": [
              {{
                "id": "comp-outer", "name": "Outer", "fps": 30, "width": 640, "height": 360, "durationInFrames": 60,
                "tracks": [{{"id": "to1", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [{{
                  "id": "wrap-inner", "type": "composition", "trackId": "to1", "compositionId": "comp-inner",
                  "from": 0, "durationInFrames": 60, "compositionWidth": 640, "compositionHeight": 360,
                  "transform": {{"x": 0, "y": 0, "width": 320, "height": 180, "rotation": 0, "opacity": 1}}
                }}],
                "transitions": [],
                "keyframes": []
              }},
              {{
                "id": "comp-inner", "name": "Inner", "fps": 30, "width": 640, "height": 360, "durationInFrames": 60,
                "tracks": [], "items": [], "transitions": [], "keyframes": []
              }}
            ]
          }}
        }}"##
    );
    let mut session = Session::from_json(&json, 0).expect("open nested");
    session
        .apply(
            Command::UpdateComposition {
                composition_id: None,
                id: "comp-inner".into(),
                width: Some(360.0),
                height: Some(640.0),
                fps: None,
                duration_in_frames: None,
                background: None,
            },
            None,
        )
        .expect("resize inner");

    let inner_wrapper = |s: &Session| {
        s.project()
            .compositions
            .get("comp-outer")
            .expect("outer")
            .timeline
            .layer("wrap-inner")
            .expect("wrap-inner")
            .clone()
    };

    let after = inner_wrapper(&session);
    assert!(matches!(
        after.content,
        crate::project::Content::Composition { width, height, .. }
            if (width - 360.0).abs() < 1e-6 && (height - 640.0).abs() < 1e-6
    ));
    let after_t = after.transform.as_ref().expect("after transform");
    assert!((after_t.width.expect("w") - 180.0).abs() < 1e-6);
    assert!((after_t.height.expect("h") - 320.0).abs() < 1e-6);

    session.undo(None).expect("undo");
    let undone = inner_wrapper(&session);
    assert!(matches!(
        undone.content,
        crate::project::Content::Composition { width, height, .. }
            if (width - 640.0).abs() < 1e-6 && (height - 360.0).abs() < 1e-6
    ));
    let undone_t = undone.transform.as_ref().expect("undone transform");
    assert!((undone_t.width.expect("w") - 320.0).abs() < 1e-6);
    assert!((undone_t.height.expect("h") - 180.0).abs() < 1e-6);

    session.redo(None).expect("redo");
    let redone = inner_wrapper(&session);
    assert!(matches!(
        redone.content,
        crate::project::Content::Composition { width, height, .. }
            if (width - 360.0).abs() < 1e-6 && (height - 640.0).abs() < 1e-6
    ));
    let redone_t = redone.transform.as_ref().expect("redone transform");
    assert!((redone_t.width.expect("w") - 180.0).abs() < 1e-6);
    assert!((redone_t.height.expect("h") - 320.0).abs() < 1e-6);
}
