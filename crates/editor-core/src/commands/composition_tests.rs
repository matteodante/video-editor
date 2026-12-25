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

#[test]
fn update_composition_fps_rescales_contents_wrappers_in_out_and_undoes_atomically() {
    let json = r##"{
      "schemaVersion": "2.1",
      "id": "p-fps",
      "name": "FPS Rescale",
      "metadata": { "width": 1920, "height": 1080, "fps": 30 },
      "media": { "m0": "/tmp/a.mp4" },
      "timeline": {
        "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
        "items": [{
          "id": "wrap", "trackId": "t0", "type": "composition",
          "compositionId": "c1", "from": 0, "durationInFrames": 90,
          "compositionWidth": 1920, "compositionHeight": 1080,
          "sourceStart": 15, "sourceDuration": 90, "sourceFps": 30, "speed": 1
        }],
        "transitions": [],
        "keyframes": [],
        "compositions": [{
          "id": "c1", "name": "Nested", "editorKind": "composite-2d",
          "fps": 30, "width": 1920, "height": 1080, "durationInFrames": 90,
          "inPoint": 10, "outPoint": 80,
          "tracks": [{ "id": "ct0", "kind": "video", "visible": true, "order": 0, "items": [] }],
          "items": [
            {
              "id": "clip-a", "trackId": "ct0", "type": "video", "mediaId": "m0",
              "from": 0, "durationInFrames": 30, "sourceStart": 0, "sourceEnd": 30, "sourceDuration": 120,
              "embeddedAudioMuted": true, "speed": 1, "speedCurve": { "keys": [
                { "frame": 0, "speed": 1.0 },
                { "frame": 15, "speed": 2.0 },
                { "frame": 30, "speed": 1.0 }
              ]}
            },
            {
              "id": "clip-b", "trackId": "ct0", "type": "shape", "shapeType": "rectangle",
              "fillColor": "#ff0000", "from": 30, "durationInFrames": 60
            }
          ],
          "transitions": [{
            "id": "tr-1", "type": "crossfade", "presentation": "fade", "timing": "linear",
            "leftClipId": "clip-a", "rightClipId": "clip-b", "trackId": "ct0",
            "durationInFrames": 10
          }],
          "keyframes": [{
            "itemId": "clip-b",
            "lanes": [{
              "property": "opacity",
              "keyframes": [
                { "id": "k0", "frame": 0, "value": 0.0, "easing": "linear" },
                { "id": "k1", "frame": 30, "value": 1.0, "easing": "linear" }
              ]
            }]
          }],
          "markers": [{ "id": "mk-1", "frame": 15, "label": "Half" }]
        }]
      }
    }"##;
    let mut session = Session::from_json(json, 1).expect("open");
    let before_comp = session
        .project()
        .compositions
        .get("c1")
        .expect("c1")
        .clone();

    // Rescale 30 -> 60 fps (2x).
    session
        .apply(
            Command::UpdateComposition {
                composition_id: Some("c1".into()),
                id: "c1".into(),
                fps: Some(60.0),
                duration_in_frames: None,
                width: None,
                height: None,
                background: None,
            },
            None,
        )
        .expect("rescale 30->60");

    let comp = session.project().compositions.get("c1").expect("c1");
    assert!((comp.fps - 60.0).abs() < 1e-6);
    assert_eq!(comp.duration_in_frames, 180);
    let clip_a = comp.timeline.layer("clip-a").expect("clip-a");
    let clip_b = comp.timeline.layer("clip-b").expect("clip-b");
    assert_eq!((clip_a.from, clip_a.duration_in_frames), (0, 60));
    assert_eq!((clip_b.from, clip_b.duration_in_frames), (60, 120));
    if let crate::project::Content::Video { clip, .. } = &clip_a.content {
        let curve = clip.timing.speed_curve.as_ref().expect("speed curve");
        assert_eq!(curve.keys[1].frame, 30);
        assert_eq!(curve.keys[2].frame, 60);
    } else {
        panic!("expected video clip");
    }
    assert_eq!(comp.timeline.transitions[0].duration_in_frames, 20.0);
    assert_eq!(comp.timeline.markers()[0].frame, 30);
    let kfs = &comp.timeline.keyframes("clip-b").expect("kfs").lanes[0].keyframes;
    assert_eq!(kfs[1].frame, 60.0);

    // Wrapper source timing updated to 60 fps.
    let wrap = session.project().timeline.layer("wrap").expect("wrap");
    assert!(matches!(
        wrap.content,
        crate::project::Content::Composition { source_start: 30, source_fps: Some(f), .. }
            if (f - 60.0).abs() < 1e-6
    ));

    // Saved JSON preserves In/Out rescaling and reparses cleanly.
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct SavedCompProbe {
        in_point: Option<i64>,
        out_point: Option<i64>,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct SavedItemProbe {
        source_duration: Option<f64>,
    }
    #[derive(serde::Deserialize)]
    struct SavedTimelineProbe {
        items: Vec<SavedItemProbe>,
        compositions: Vec<SavedCompProbe>,
    }
    #[derive(serde::Deserialize)]
    struct SavedDocProbe {
        timeline: SavedTimelineProbe,
    }
    let saved = session.to_json().expect("serialize");
    let saved_doc: SavedDocProbe = serde_json::from_str(&saved).expect("json");
    assert_eq!(saved_doc.timeline.compositions[0].in_point, Some(20));
    assert_eq!(saved_doc.timeline.compositions[0].out_point, Some(160));
    assert_eq!(saved_doc.timeline.items[0].source_duration, Some(180.0));
    let reparsed = crate::project::Project::parse(&saved).expect("reparse");
    assert_eq!(
        reparsed
            .compositions
            .get("c1")
            .expect("c1")
            .duration_in_frames,
        180
    );

    // Downscale 60 -> 24 fps with rounding-sensitive boundaries still passes validate_timeline.
    session
        .apply(
            Command::UpdateComposition {
                composition_id: Some("c1".into()),
                id: "c1".into(),
                fps: Some(24.0),
                duration_in_frames: None,
                width: None,
                height: None,
                background: None,
            },
            None,
        )
        .expect("rescale 60->24");
    let comp24 = session.project().compositions.get("c1").expect("c1");
    assert!((comp24.fps - 24.0).abs() < 1e-6);
    assert_eq!(comp24.duration_in_frames, 72);

    // Two undos restore the exact original 30 fps composition and wrapper.
    session.undo(Some("c1")).expect("undo 24");
    session.undo(Some("c1")).expect("undo 60");
    assert_eq!(
        session.project().compositions.get("c1").expect("c1"),
        &before_comp
    );
    let wrap_restored = session.project().timeline.layer("wrap").expect("wrap");
    assert!(matches!(
        wrap_restored.content,
        crate::project::Content::Composition { source_start: 15, source_fps: Some(f), .. }
            if (f - 30.0).abs() < 1e-6
    ));
    let restored_doc: SavedDocProbe =
        serde_json::from_str(&session.to_json().expect("serialize restored")).expect("json");
    assert_eq!(restored_doc.timeline.compositions[0].in_point, Some(10));
    assert_eq!(restored_doc.timeline.compositions[0].out_point, Some(80));
}

#[test]
fn update_composition_fps_rejects_extreme_fps_invalidates_parent_redo_folds_remainder_and_clamps_in_out()
 {
    let doc = r##"{
        "schemaVersion": "2.1",
        "id": "comp-fps-edge",
        "name": "Comp FPS Edge",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{
                "id": "wrap",
                "type": "composition",
                "trackId": "t0",
                "from": 0,
                "durationInFrames": 60,
                "compositionId": "c1",
                "compositionWidth": 640,
                "compositionHeight": 360,
                "sourceStart": 0,
                "sourceEnd": 60,
                "sourceDuration": 60,
                "sourceFps": 60
            }],
            "transitions": [],
            "keyframes": [],
            "compositions": [{
                "id": "c1",
                "name": "Comp 1",
                "fps": 60,
                "width": 640,
                "height": 360,
                "durationInFrames": 60,
                "inPoint": 10,
                "outPoint": 11,
                "tracks": [
                    { "id": "cv1", "kind": "video", "visible": true, "order": 0, "items": [] },
                    { "id": "ca1", "kind": "audio", "visible": true, "order": 1, "items": [] }
                ],
                "items": [
                    {
                        "id": "iv",
                        "type": "video",
                        "trackId": "cv1",
                        "from": 0,
                        "durationInFrames": 60,
                        "mediaId": "m-v",
                        "sourceStart": 10,
                        "sourceFrameOffset": { "num": 1, "den": 2 },
                        "sourceEnd": 70,
                        "sourceDuration": 120
                    },
                    {
                        "id": "ia",
                        "type": "audio",
                        "trackId": "ca1",
                        "from": 0,
                        "durationInFrames": 60,
                        "mediaId": "m-a",
                        "sourceStart": 10,
                        "sourceDuration": 120
                    }
                ],
                "transitions": [],
                "keyframes": []
            }]
        }
    }"##;
    let mut session = Session::from_json(doc, 1).expect("parse");

    // 1. Extreme/non-finite FPS values are rejected cleanly without mutating state.
    for bad_fps in [0.0, -24.0, 1000.1, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            session.apply(
                Command::UpdateComposition {
                    composition_id: Some("c1".into()),
                    id: "c1".into(),
                    fps: Some(bad_fps),
                    duration_in_frames: None,
                    width: None,
                    height: None,
                    background: None,
                },
                None,
            ),
            Err(SessionError::Invalid { .. })
        ));
    }

    // 2. Create a root redo entry; changing child comp FPS must invalidate root's redo stack.
    session
        .apply(
            Command::MoveItem {
                composition_id: None,
                item_id: "wrap".into(),
                new_from: 10,
                new_track_id: None,
            },
            None,
        )
        .expect("move wrap");
    session.undo(None).expect("undo move wrap");
    assert_eq!(session.redo_depth(None), 1);

    let prior_saved = session.to_json().expect("prior saved");

    // 3. Downscale 60 -> 12 fps (ratio = 0.2):
    //    - In/Out [10, 11] would both round to 2 -> must clamp outPoint >= inPoint + 1 (= 3).
    //    - Video remainder 1/2 folds into (10 + 0.5) * 0.2 = 2.1 and clears remainder.
    //    - Inner audio sourceDuration (implicit fps) rescales 120 * 0.2 = 24.
    session
        .apply(
            Command::UpdateComposition {
                composition_id: Some("c1".into()),
                id: "c1".into(),
                fps: Some(12.0),
                duration_in_frames: None,
                width: None,
                height: None,
                background: None,
            },
            None,
        )
        .expect("rescale 60->12");

    assert_eq!(
        session.redo_depth(None),
        0,
        "parent timeline redo stack must be invalidated when wrapper timing changes"
    );

    let iv = session.project().compositions["c1"]
        .timeline
        .layer("iv")
        .expect("iv");
    if let crate::project::Content::Video { clip, .. } = &iv.content {
        assert!(clip.timing.remainder.is_none());
        assert!((clip.timing.source_start.unwrap_or(0.0) - 2.1).abs() < 1e-6);
    } else {
        panic!("expected video");
    }

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ProbeItem {
        id: String,
        source_end: Option<f64>,
        source_duration: Option<f64>,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ProbeComp {
        in_point: Option<i64>,
        out_point: Option<i64>,
        items: Vec<ProbeItem>,
    }
    #[derive(serde::Deserialize)]
    struct ProbeTl {
        items: Vec<ProbeItem>,
        compositions: Vec<ProbeComp>,
    }
    #[derive(serde::Deserialize)]
    struct ProbeDoc {
        timeline: ProbeTl,
    }

    let rescaled_json = session.to_json().expect("rescaled json");
    let parsed: ProbeDoc = serde_json::from_str(&rescaled_json).expect("probe");
    assert_eq!(parsed.timeline.compositions[0].in_point, Some(2));
    assert_eq!(parsed.timeline.compositions[0].out_point, Some(3));
    let ia_probe = parsed.timeline.compositions[0]
        .items
        .iter()
        .find(|i| i.id == "ia")
        .expect("ia");
    assert_eq!(ia_probe.source_duration, Some(24.0));

    // 4. Merging with prior disk JSON must NOT resurrect stale `sourceEnd: 60` on wrapper `wrap`.
    let merged = crate::project::io::saved_project_json(
        &rescaled_json,
        Some(&prior_saved),
        None,
        session.revision(),
    )
    .expect("saved");
    let merged_doc: ProbeDoc = serde_json::from_str(&merged).expect("merged probe");
    assert_eq!(
        merged_doc.timeline.items[0].source_end, None,
        "stale composition wrapper sourceEnd must not survive save merge"
    );
    assert_eq!(merged_doc.timeline.items[0].source_duration, Some(12.0));
}
