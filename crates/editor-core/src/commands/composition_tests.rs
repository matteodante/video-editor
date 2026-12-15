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
