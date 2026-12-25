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
    //    - Video with implicit fps pins sourceFps=60 and preserves exact sourceStart + remainder.
    //    - Inner audio with implicit fps pins sourceFps=60 and keeps sourceDuration=120 in 60fps units.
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
    if let crate::project::Content::Video {
        clip,
        embedded_audio,
        ..
    } = &iv.content
    {
        assert_eq!(clip.source_fps, Some(60.0));
        assert_eq!(clip.timing.source_rate, Some(crate::time::to_rate(60.0)));
        assert_eq!(
            clip.timing.remainder,
            Some(crate::timeline::position::Remainder { num: 1, den: 2 })
        );
        assert_eq!(clip.timing.source_start, Some(10.0));
        assert_eq!(clip.source_duration, Some(120.0));
        assert_eq!(embedded_audio.source_fps, Some(60.0));
        assert_eq!(embedded_audio.source_start_exact, 10.5);
    } else {
        panic!("expected video");
    }
    let ia = session.project().compositions["c1"]
        .timeline
        .audio
        .iter()
        .find(|a| a.id == "ia")
        .expect("ia");
    assert_eq!(ia.source_fps, Some(60.0));
    assert_eq!(ia.source_start, 10);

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
    assert_eq!(ia_probe.source_duration, Some(120.0));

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

#[test]
fn update_composition_fps_preserves_reversed_remainder_embedded_audio_shadow_and_rescales_multicam_and_clamped_in_out()
 {
    let doc = r##"{
        "schemaVersion": "2.1",
        "id": "comp-fps-full",
        "name": "Comp FPS Full",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "media": { "mv": "/tmp/v.mp4", "ma": "/tmp/a.mp4" },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [],
            "transitions": [],
            "keyframes": [],
            "compositions": [
                {
                    "id": "c-main",
                    "name": "Main Comp",
                    "fps": 30,
                    "width": 1280,
                    "height": 720,
                    "durationInFrames": 90,
                    "inPoint": 10,
                    "outPoint": 80,
                    "tracks": [
                        { "id": "cv1", "kind": "video", "visible": true, "order": 0, "items": [] },
                        { "id": "cv2", "kind": "video", "visible": true, "order": 1, "items": [] }
                    ],
                    "items": [
                        {
                            "id": "rev-shadow",
                            "type": "video",
                            "trackId": "cv1",
                            "from": 0,
                            "durationInFrames": 30,
                            "mediaId": "mv",
                            "sourceStart": 10,
                            "sourceEnd": 40,
                            "sourceDuration": 90,
                            "reversed": true,
                            "sourceFrameOffset": { "num": 1, "den": 4 },
                            "speed": 1,
                            "shadowRemoval": {
                                "pieces": [{ "jobId": "j1", "startFrame": 10, "frames": 30, "path": "shadow/clean.mp4" }],
                                "ranges": [{ "jobId": "j1", "startFrame": 10, "endFrame": 40 }]
                            }
                        },
                        {
                            "id": "mc-layer",
                            "type": "composition",
                            "trackId": "cv2",
                            "from": 0,
                            "durationInFrames": 60,
                            "compositionId": "mc-sub",
                            "compositionWidth": 1280,
                            "compositionHeight": 720,
                            "sourceStart": 0,
                            "speed": 1,
                            "metadata": {
                                "multicam": {
                                    "id": "mc-sub",
                                    "name": "Multicam",
                                    "activeAngle": 0,
                                    "syncMethod": "manual",
                                    "audioMode": { "mode": "followVideo" },
                                    "angles": [
                                        { "angleIndex": 0, "label": "A", "mediaId": "mv", "syncOffsetFrames": 0, "sourceStartFrames": 0, "audioEnabled": true },
                                        { "angleIndex": 1, "label": "B", "mediaId": "ma", "syncOffsetFrames": 0, "sourceStartFrames": 0, "audioEnabled": true }
                                    ],
                                    "cuts": [
                                        { "timelineFrame": 10, "angleIndex": 1 },
                                        { "timelineFrame": 11, "angleIndex": 0 },
                                        { "timelineFrame": 40, "angleIndex": 1 }
                                    ]
                                }
                            }
                        }
                    ],
                    "transitions": [],
                    "keyframes": []
                },
                {
                    "id": "mc-sub",
                    "name": "MC Sub",
                    "fps": 30,
                    "width": 1280,
                    "height": 720,
                    "durationInFrames": 60,
                    "tracks": [],
                    "items": [],
                    "transitions": [],
                    "keyframes": []
                }
            ]
        }
    }"##;
    let mut session = Session::from_json(doc, 1).expect("parse");

    // Simulate independent embedded_audio.source_fps = None while clip.source_fps = Some(24.0) on a second clip,
    // plus verify our primary reversed+shadow clip starts with source_fps = None.
    let before_mid_src_sec = {
        let layer = session.project().compositions["c-main"]
            .timeline
            .layer("rev-shadow")
            .expect("rev-shadow");
        let Content::Video { clip, .. } = &layer.content else {
            panic!("expected video");
        };
        assert_eq!(clip.source_fps, None);
        // Frame 15 of 30fps is t = 0.5s.
        crate::timeline::video::source_seconds(clip, 15, 30.0)
    };
    let before_comp = session.project().compositions["c-main"].clone();

    // Also decouple embedded_audio.source_fps from clip.source_fps on a copy to verify independent pinning.
    {
        let mut proj = session.project().clone();
        if let Some(layer) = proj
            .compositions
            .get_mut("c-main")
            .and_then(|c| c.timeline.layers.iter_mut().find(|l| l.id == "rev-shadow"))
            && let Content::Video {
                clip,
                embedded_audio,
                ..
            } = &mut layer.content
        {
            clip.source_fps = Some(24.0);
            clip.timing.source_rate = Some(crate::time::to_rate(24.0));
            embedded_audio.source_fps = None;
        }
        let mut s_indep = Session::new(proj, 1);
        s_indep
            .apply(
                Command::UpdateComposition {
                    composition_id: Some("c-main".into()),
                    id: "c-main".into(),
                    fps: Some(60.0),
                    duration_in_frames: None,
                    width: None,
                    height: None,
                    background: None,
                },
                None,
            )
            .expect("rescale independent");
        let layer = s_indep.project().compositions["c-main"]
            .timeline
            .layer("rev-shadow")
            .expect("rev-shadow");
        let Content::Video {
            clip,
            embedded_audio,
            ..
        } = &layer.content
        else {
            panic!("expected video");
        };
        assert_eq!(clip.source_fps, Some(24.0));
        assert_eq!(embedded_audio.source_fps, Some(30.0));
    }

    // 1. Downscale 30 -> 6 fps (ratio = 0.2) with explicit duration = 10:
    //    - In/Out [10, 80] rescales to [2, 16] and clamps to new duration 10 -> [2, 10].
    //    - Multicam cuts [10->1, 11->0, 40->1] rescale to [2->1, 2->0, 8->1] -> deduplicated to [2->0, 8->1].
    //    - Reversed clip pins source_fps=30, keeping remainder 1/4, shadow_ranges [10..40], and exact source_seconds at t=0.5s (frame 3 @ 6fps).
    session
        .apply(
            Command::UpdateComposition {
                composition_id: Some("c-main".into()),
                id: "c-main".into(),
                fps: Some(6.0),
                duration_in_frames: Some(10),
                width: None,
                height: None,
                background: None,
            },
            None,
        )
        .expect("rescale 30->6");

    let comp = &session.project().compositions["c-main"];
    let rev = comp.timeline.layer("rev-shadow").expect("rev-shadow");
    if let Content::Video {
        clip,
        shadow_pieces,
        shadow_ranges,
        ..
    } = &rev.content
    {
        assert_eq!(clip.source_fps, Some(30.0));
        assert_eq!(clip.timing.source_rate, Some(crate::time::to_rate(30.0)));
        assert_eq!(
            clip.timing.remainder,
            Some(crate::timeline::position::Remainder { num: 1, den: 4 })
        );
        let after_mid_src_frame = crate::timeline::video::source_frame(clip, 3, 6.0);
        let after_mid_src_sec = crate::timeline::video::source_seconds(clip, 3, 6.0);
        assert!(
            (after_mid_src_sec - before_mid_src_sec).abs() < 1e-6,
            "reversed clip source time drifted: before={before_mid_src_sec}, after={after_mid_src_sec}"
        );
        assert!(
            (shadow_ranges[0].start_frame..shadow_ranges[0].end_frame)
                .contains(&after_mid_src_frame),
            "shadow range {:?} must still cover source frame {after_mid_src_frame}",
            shadow_ranges[0]
        );
        assert_eq!(shadow_pieces[0].start_frame, 10);
    } else {
        panic!("expected video");
    }

    let mc_layer = comp.timeline.layer("mc-layer").expect("mc-layer");
    let mc = crate::multicam::MulticamSequence::from_layer_metadata(mc_layer.metadata.as_ref())
        .expect("parse mc")
        .expect("mc present");
    assert_eq!(
        mc.cuts,
        vec![
            crate::multicam::MulticamCut {
                timeline_frame: 2,
                angle_index: 0,
            },
            crate::multicam::MulticamCut {
                timeline_frame: 8,
                angle_index: 1,
            },
        ]
    );

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct InOutCompProbe {
        in_point: Option<i64>,
        out_point: Option<i64>,
    }
    #[derive(serde::Deserialize)]
    struct InOutTlProbe {
        compositions: Vec<InOutCompProbe>,
    }
    #[derive(serde::Deserialize)]
    struct InOutDocProbe {
        timeline: InOutTlProbe,
    }
    let after_doc: InOutDocProbe =
        serde_json::from_str(&session.to_json().expect("json")).expect("parse json");
    assert_eq!(after_doc.timeline.compositions[0].in_point, Some(2));
    assert_eq!(after_doc.timeline.compositions[0].out_point, Some(10));

    // 2. Undo restores exact original composition (including source_fps: None, multicam cuts, and In/Out [10, 80]).
    session.undo(Some("c-main")).expect("undo");
    assert_eq!(session.project().compositions["c-main"], before_comp);
    let undone_doc: InOutDocProbe =
        serde_json::from_str(&session.to_json().expect("json")).expect("parse json");
    assert_eq!(undone_doc.timeline.compositions[0].in_point, Some(10));
    assert_eq!(undone_doc.timeline.compositions[0].out_point, Some(80));
}
