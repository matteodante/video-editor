use super::split::NO_AUDIO_FADE;
use crate::commands::{Command, NewTransitionSpec, TransformPatch};
use crate::project::{Content, Project};
use crate::session::Session;
use std::collections::BTreeMap;

fn video_timing(s: &Session, id: &str) -> (Option<f64>, Option<f64>) {
    let layer = s
        .project()
        .timeline
        .layers
        .iter()
        .find(|l| l.id == id)
        .expect("video layer");
    match &layer.content {
        Content::Video { clip, .. } => (clip.timing.source_start, clip.timing.source_end),
        _ => panic!("expected video layer `{id}`"),
    }
}

#[test]
fn split_clip_preserves_forward_ramp_and_animation_without_zombie_keys() {
    let doc = r#"{
        "schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "v", "order": 0 }],
            "items": [{
                "id": "left", "trackId": "v", "from": 5, "durationInFrames": 60,
                "type": "video", "mediaId": "m", "sourceWidth": 1280, "sourceHeight": 720,
                "sourceStart": 3, "sourceDuration": 300, "sourceFps": 24, "embeddedAudioMuted": true,
                "speedCurve": {"keys": [{"frame":0,"speed":0.5},{"frame":60,"speed":2}]}
            }],
            "transitions": [], "keyframes": [{"itemId":"left","lanes":[
                {"property":"opacity","keyframes":[
                    {"id":"a","frame":0,"value":0,"easing":"ease-in"},
                    {"id":"b","frame":30,"value":0.5,"easing":"linear"},
                    {"id":"c","frame":59,"value":1,"easing":"linear"}
                ]}
            ]}]
        }
    }"#;
    let mut s = Session::from_json(doc, 1).expect("open");
    let before = s.to_json().expect("serialize");
    let sample = |s: &Session| {
        let mut frames = Vec::new();
        let mut opacities = Vec::new();
        for layer in &s.project().timeline.layers {
            let Content::Video { clip, .. } = &layer.content else {
                panic!("video")
            };
            let lane = s
                .project()
                .timeline
                .keyframes(&layer.id)
                .map_or(&[][..], |k| {
                    k.lane(&editor_types::property::PropertyId::Opacity)
                });
            for i in 0..layer.duration_in_frames {
                frames.push(crate::timeline::video::source_frame(
                    clip,
                    layer.from + i,
                    30.0,
                ));
                opacities.push(crate::keyframes::interpolate(lane, i as f64, 1.0));
            }
        }
        (frames, opacities)
    };
    let (expected_frames, expected_opacities) = sample(&s);
    s.apply(
        Command::SplitClip {
            composition_id: None,
            item_id: "left".into(),
            split_frame: 22,
            new_item_id: "right".into(),
        },
        None,
    )
    .expect("split");
    let check = |s: &Session| {
        let (frames, opacities) = sample(s);
        assert_eq!(frames, expected_frames);
        for (i, (got, want)) in opacities.iter().zip(&expected_opacities).enumerate() {
            assert!(
                (got - want).abs() < 1e-9,
                "opacity mismatch at frame {i}: {got} vs {want}"
            );
        }
        let left_k = s
            .project()
            .timeline
            .keyframes
            .get("left")
            .expect("left keys");
        assert_eq!(
            left_k.lanes[0]
                .keyframes
                .iter()
                .map(|k| k.frame)
                .collect::<Vec<_>>(),
            vec![0.0, 30.0, 59.0]
        );
        let right_k = s
            .project()
            .timeline
            .keyframes
            .get("right")
            .expect("right keys");
        assert_eq!(
            right_k.lanes[0]
                .keyframes
                .iter()
                .map(|k| k.frame)
                .collect::<Vec<_>>(),
            vec![-17.0, 13.0, 42.0]
        );
    };
    check(&s);
    check(&Session::from_json(&s.to_json().expect("save"), 2).expect("reopen"));
    s.undo(None).expect("undo");
    assert_eq!(s.to_json().expect("serialize"), before);
    s.redo(None).expect("redo");
    check(&s);
}

#[test]
fn split_clip_preserves_fractional_embedded_audio_origin_through_reload() {
    let doc = r#"{
        "schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": { "width": 256, "height": 144, "fps": 30 },
        "media": { "m": "clip.mov" },
        "timeline": {
            "tracks": [{ "id": "v", "order": 0 }],
            "items": [{
                "id": "a", "trackId": "v", "from": 0, "durationInFrames": 60,
                "type": "video", "mediaId": "m", "src": "clip.mov", "audioSrc": "embedded",
                "sourceWidth": 256, "sourceHeight": 144, "sourceStart": 0,
                "sourceDuration": 72, "sourceFps": 24, "embeddedAudioMuted": false
            }],
            "transitions": [], "keyframes": []
        }
    }"#;
    for (cut, expected_start) in [(10, 8.0), (11, 8.8), (12, 9.6)] {
        let mut s = Session::from_json(doc, 1).expect("open");
        s.apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "a".into(),
                split_frame: cut,
                new_item_id: "r".into(),
            },
            None,
        )
        .expect("split");
        let check = |s: &Session| {
            let plan = s.project().audio().expect("audio plan");
            let right = plan
                .clips
                .iter()
                .find(|c| c.id == "r")
                .expect("right audio");
            assert!(
                (right.source_start_exact - expected_start).abs() < 1e-9,
                "cut {cut}: expected {expected_start}, got {}",
                right.source_start_exact
            );
        };
        check(&s);
        let reopened = Session::from_json(&s.to_json().expect("save"), 2).expect("reopen");
        check(&reopened);
    }
}

#[test]
fn split_clip_preserves_reversed_fractional_phase_and_audio_through_cuts_and_reload() {
    let doc = r#"{
        "schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": { "width": 256, "height": 144, "fps": 30 },
        "media": { "m": "clip.mp4" },
        "timeline": {
            "tracks": [{ "id": "v", "order": 0 }],
            "items": [{
                "id": "a", "trackId": "v", "from": 0, "durationInFrames": 40,
                "type": "video", "mediaId": "m", "src": "clip.mp4", "audioSrc": "embedded",
                "sourceWidth": 256, "sourceHeight": 144, "sourceStart": 10, "sourceEnd": 30,
                "sourceDuration": 90, "sourceFps": 30, "speed": 0.5, "isReversed": true,
                "embeddedAudioMuted": false
            }],
            "transitions": [], "keyframes": []
        }
    }"#;
    let base = Session::from_json(doc, 1).expect("open");
    let before_json = base.to_json().expect("serialize");
    let sample_frames = |s: &Session| -> Vec<i64> {
        let mut out = Vec::new();
        for layer in &s.project().timeline.layers {
            let Content::Video { clip, .. } = &layer.content else {
                panic!("video")
            };
            for i in 0..layer.duration_in_frames {
                out.push(crate::timeline::video::source_frame(
                    clip,
                    layer.from + i,
                    30.0,
                ));
            }
        }
        out
    };
    let expected_frames = sample_frames(&base);
    for cut in 1..40 {
        let mut s = Session::from_json(doc, 1).expect("open");
        s.apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "a".into(),
                split_frame: cut,
                new_item_id: "r".into(),
            },
            None,
        )
        .expect("split");
        assert_eq!(sample_frames(&s), expected_frames, "cut {cut}");
        let reopened = Session::from_json(&s.to_json().expect("save"), 2).expect("reopen");
        assert_eq!(
            sample_frames(&reopened),
            expected_frames,
            "reopen cut {cut}"
        );
        let plan = reopened.project().audio().expect("audio plan");
        let left_audio = plan.clips.iter().find(|c| c.id == "a").expect("left audio");
        let right_audio = plan
            .clips
            .iter()
            .find(|c| c.id == "r")
            .expect("right audio");
        let expected_left_start = 30.0 - (cut as f64) * 0.5;
        assert!(
            (left_audio.source_start_exact - expected_left_start).abs() < 1e-9,
            "cut {cut} left audio: {}",
            left_audio.source_start_exact
        );
        assert!(
            (right_audio.source_start_exact - 10.0).abs() < 1e-9,
            "cut {cut} right audio: {}",
            right_audio.source_start_exact
        );
        s.undo(None).expect("undo");
        assert_eq!(s.to_json().expect("undo json"), before_json);
    }
    let mut chained = Session::from_json(doc, 1).expect("open");
    chained
        .apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "a".into(),
                split_frame: 11,
                new_item_id: "b".into(),
            },
            None,
        )
        .expect("first odd cut");
    chained
        .apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "b".into(),
                split_frame: 14,
                new_item_id: "c".into(),
            },
            None,
        )
        .expect("second cut");
    assert_eq!(sample_frames(&chained), expected_frames);
    let reopened = Session::from_json(&chained.to_json().expect("save"), 2).expect("reopen");
    assert_eq!(sample_frames(&reopened), expected_frames);
}

#[test]
fn split_clip_retargets_outgoing_transition_with_exact_undo() {
    let doc = r#"{
        "schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": { "width": 256, "height": 144, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "v", "order": 0 }],
            "items": [
                {
                    "id": "a", "trackId": "v", "from": 0, "durationInFrames": 40,
                    "type": "video", "mediaId": "m", "sourceWidth": 256, "sourceHeight": 144,
                    "sourceStart": 10, "sourceDuration": 120, "sourceFps": 30, "embeddedAudioMuted": true
                },
                {
                    "id": "b", "trackId": "v", "from": 34, "durationInFrames": 40,
                    "type": "video", "mediaId": "m", "sourceWidth": 256, "sourceHeight": 144,
                    "sourceStart": 42, "sourceDuration": 120, "sourceFps": 30, "embeddedAudioMuted": true
                }
            ],
            "transitions": [{
                "id": "t1", "type": "crossfade", "presentation": "fade", "timing": "linear",
                "leftClipId": "a", "rightClipId": "b", "trackId": "v", "durationInFrames": 6
            }],
            "keyframes": []
        }
    }"#;
    let mut s = Session::from_json(doc, 1).expect("open");
    let before = s.to_json().expect("serialize");
    s.apply(
        Command::SplitClip {
            composition_id: None,
            item_id: "a".into(),
            split_frame: 11,
            new_item_id: "r".into(),
        },
        None,
    )
    .expect("split");
    assert_eq!(s.project().timeline.transitions[0].left_clip_id, "r");
    assert_eq!(s.project().timeline.transitions[0].right_clip_id, "b");
    s.undo(None).expect("undo");
    assert_eq!(s.to_json().expect("after undo"), before);
    s.redo(None).expect("redo");
    assert_eq!(s.project().timeline.transitions[0].left_clip_id, "r");
}

#[test]
fn split_clip_cuts_left_source_end_enabling_transition_handles_and_slide_continuity() {
    let doc = r#"{
        "schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "v1", "order": 0 }],
            "items": [{
                "id": "clip-l", "trackId": "v1", "from": 0, "durationInFrames": 180,
                "type": "video", "mediaId": "m0", "sourceWidth": 1280, "sourceHeight": 720,
                "sourceStart": 30, "sourceDuration": 300, "sourceFps": 30, "speed": 1,
                "embeddedAudioMuted": true
            }],
            "transitions": [], "keyframes": []
        }
    }"#;
    let mut s = Session::from_json(doc, 1).expect("parse");
    let before = s.to_json().expect("serialize");
    assert_eq!(video_timing(&s, "clip-l"), (Some(30.0), None));

    s.apply(
        Command::SplitClip {
            composition_id: None,
            item_id: "clip-l".into(),
            split_frame: 60,
            new_item_id: "clip-m".into(),
        },
        None,
    )
    .expect("first split");
    assert_eq!(video_timing(&s, "clip-l"), (Some(30.0), Some(90.0)));
    assert_eq!(video_timing(&s, "clip-m"), (Some(90.0), None));

    s.apply(
        Command::SplitClip {
            composition_id: None,
            item_id: "clip-m".into(),
            split_frame: 120,
            new_item_id: "clip-r".into(),
        },
        None,
    )
    .expect("second split");
    assert_eq!(video_timing(&s, "clip-m"), (Some(90.0), Some(150.0)));
    assert_eq!(video_timing(&s, "clip-r"), (Some(150.0), None));

    s.apply(
        Command::AddTransition {
            composition_id: None,
            transition: NewTransitionSpec {
                id: "t1".into(),
                presentation: "fade".into(),
                timing: Some("linear".into()),
                left_clip_id: "clip-l".into(),
                right_clip_id: "clip-m".into(),
                track_id: "v1".into(),
                duration_in_frames: 20.0,
                direction: None,
                alignment: Some(0.5),
                bezier_points: None,
                properties: None,
            },
        },
        None,
    )
    .expect("add transition");

    let delta = s
        .apply(
            Command::SlideTrim {
                composition_id: None,
                item_id: "clip-m".into(),
                delta: 15,
                linked_item_ids: Vec::new(),
                linked_selection: true,
                locked_track_ids: Vec::new(),
                media_durations: BTreeMap::new(),
                origin_ids: BTreeMap::new(),
            },
            None,
        )
        .expect("slide after CLI/MCP splits");
    assert!(
        delta.transition_breakages.is_empty(),
        "transition handles must keep the 20-frame crossfade intact: {:?}",
        delta.transition_breakages
    );
    assert_eq!(s.project().timeline.transitions.len(), 1);
    assert_eq!(s.project().timeline.transitions[0].duration_in_frames, 20.0);
    assert_eq!(video_timing(&s, "clip-l"), (Some(30.0), Some(105.0)));
    assert_eq!(video_timing(&s, "clip-m"), (Some(105.0), Some(165.0)));
    assert_eq!(video_timing(&s, "clip-r").0, Some(165.0));

    for _ in 0..4 {
        s.undo(None).expect("undo");
    }
    assert_eq!(s.to_json().expect("after undo"), before);
}

#[test]
fn split_clip_keeps_fade_in_on_left_and_fade_out_on_right_with_exact_undo() {
    let doc = r#"{
        "schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "v1", "order": 0 }, { "id": "a1", "order": 1 }],
            "items": [
                {
                    "id": "vid", "trackId": "v1", "from": 0, "durationInFrames": 120,
                    "type": "video", "mediaId": "m0", "src": "clip.mp4",
                    "audioSrc": "embedded", "sourceStart": 0, "sourceEnd": 120,
                    "sourceDuration": 240, "sourceFps": 30,
                    "fadeIn": 0.5, "fadeOut": 0.75,
                    "audioFadeIn": 0.25, "audioFadeInCurve": 0.3,
                    "audioFadeOut": 0.4, "audioFadeOutCurve": -0.2, "audioFadeOutCurveX": 0.6
                },
                {
                    "id": "aud", "trackId": "a1", "from": 0, "durationInFrames": 120,
                    "type": "audio", "mediaId": "m0", "sourceStart": 0, "sourceFps": 30,
                    "audioFadeIn": 0.3, "audioFadeInCurve": 0.25,
                    "audioFadeOut": 0.6, "audioFadeOutCurve": -0.4, "audioFadeOutCurveX": 0.7
                }
            ],
            "transitions": [], "keyframes": []
        }
    }"#;
    let mut s = Session::from_json(doc, 1).expect("parse");
    let before = s.to_json().expect("serialize before");

    s.apply(
        Command::SplitClip {
            composition_id: None,
            item_id: "vid".into(),
            split_frame: 60,
            new_item_id: "vid-r".into(),
        },
        None,
    )
    .expect("split video");
    s.apply(
        Command::SplitClip {
            composition_id: None,
            item_id: "aud".into(),
            split_frame: 60,
            new_item_id: "aud-r".into(),
        },
        None,
    )
    .expect("split audio");

    let layer = |id: &str| {
        s.project()
            .timeline
            .layers
            .iter()
            .find(|l| l.id == id)
            .expect("layer")
    };
    let (vl, vr) = (layer("vid"), layer("vid-r"));
    assert_eq!((vl.fade_in_seconds, vl.fade_out_seconds), (0.5, 0.0));
    assert_eq!((vr.fade_in_seconds, vr.fade_out_seconds), (0.0, 0.75));
    let Content::Video {
        clip: vl_clip,
        embedded_audio: vl_aud,
        ..
    } = &vl.content
    else {
        panic!("left video");
    };
    let Content::Video {
        clip: vr_clip,
        embedded_audio: vr_aud,
        ..
    } = &vr.content
    else {
        panic!("right video");
    };
    assert_eq!(vl_clip.timing.source_end, Some(60.0));
    assert_eq!(vr_clip.timing.source_start, Some(60.0));
    assert_eq!(vr_clip.timing.source_end, Some(120.0));
    assert_eq!(vl_aud.fade_in, (0.25, 0.3, 0.52));
    assert_eq!(vl_aud.fade_out, NO_AUDIO_FADE);
    assert_eq!(vr_aud.fade_in, NO_AUDIO_FADE);
    assert_eq!(vr_aud.fade_out, (0.4, -0.2, 0.6));

    let audio = |id: &str| {
        s.project()
            .timeline
            .audio
            .iter()
            .find(|a| a.id == id)
            .expect("audio")
    };
    let (al, ar) = (audio("aud"), audio("aud-r"));
    assert_eq!(al.fade_in, (0.3, 0.25, 0.52));
    assert_eq!(al.fade_out, NO_AUDIO_FADE);
    assert_eq!(ar.fade_in, NO_AUDIO_FADE);
    assert_eq!(ar.fade_out, (0.6, -0.4, 0.7));

    s.undo(None).expect("undo audio split");
    s.undo(None).expect("undo video split");
    assert_eq!(s.to_json().expect("after undo"), before);
}

#[test]
fn split_clip_advances_composition_source_start_and_syncs_ntsc_av() {
    let doc = r#"{
        "schemaVersion": "2.1",
        "id": "p-split-comp",
        "name": "Split Comp & NTSC",
        "metadata": { "width": 640, "height": 360, "fps": 29.97 },
        "timeline": {
            "tracks": [
                { "id": "v1", "order": 0, "visible": true },
                { "id": "a1", "order": 1, "visible": true }
            ],
            "items": [
                {
                    "id": "comp-clip", "trackId": "v1", "from": 0, "durationInFrames": 60,
                    "type": "composition", "compositionId": "sub",
                    "compositionWidth": 640, "compositionHeight": 360,
                    "sourceStart": 10, "speed": 2.0, "sourceFps": 59.94
                },
                {
                    "id": "ntsc-v", "trackId": "v1", "from": 100, "durationInFrames": 100,
                    "type": "video", "mediaId": "m1", "src": "clip.mp4",
                    "sourceWidth": 640, "sourceHeight": 360, "sourceFps": 29.97,
                    "sourceStart": 0, "sourceDuration": 200
                },
                {
                    "id": "ntsc-a", "trackId": "a1", "from": 100, "durationInFrames": 100,
                    "type": "audio", "mediaId": "m1",
                    "sourceStart": 0, "sourceFps": 29.97
                }
            ],
            "compositions": [{
                "id": "sub", "width": 640, "height": 360, "fps": 59.94, "durationInFrames": 300,
                "tracks": [], "items": []
            }]
        }
    }"#;
    let mut s = Session::from_json(doc, 1).expect("open");
    s.apply(
        Command::SplitClip {
            composition_id: None,
            item_id: "comp-clip".into(),
            split_frame: 15,
            new_item_id: "comp-clip-r".into(),
        },
        None,
    )
    .expect("split comp");
    let right = s
        .project()
        .timeline
        .layers
        .iter()
        .find(|l| l.id == "comp-clip-r")
        .expect("right comp");
    let Content::Composition { source_start, .. } = right.content else {
        panic!("expected composition");
    };
    assert_eq!(source_start, 70);

    s.apply(
        Command::SplitClip {
            composition_id: None,
            item_id: "ntsc-v".into(),
            split_frame: 137,
            new_item_id: "ntsc-v-r".into(),
        },
        None,
    )
    .expect("split ntsc video");
    s.apply(
        Command::SplitClip {
            composition_id: None,
            item_id: "ntsc-a".into(),
            split_frame: 137,
            new_item_id: "ntsc-a-r".into(),
        },
        None,
    )
    .expect("split ntsc audio");
    let vr = s
        .project()
        .timeline
        .layers
        .iter()
        .find(|l| l.id == "ntsc-v-r")
        .expect("vr");
    let Content::Video { clip: vr_clip, .. } = &vr.content else {
        panic!("video");
    };
    let ar = s
        .project()
        .timeline
        .audio
        .iter()
        .find(|a| a.id == "ntsc-a-r")
        .expect("ar");
    assert!(
        (vr_clip.timing.source_start.unwrap_or(0.0) - ar.source_start_exact).abs() < 1e-9,
        "29.97 video and audio split source_start must stay exact: {:?} vs {}",
        vr_clip.timing.source_start,
        ar.source_start_exact
    );
}

#[test]
fn set_transform_preserves_aspect_ratio_locked_across_undo_redo() {
    let doc = r##"{
        "schemaVersion": "2.1",
        "id": "t-aspect",
        "name": "Aspect",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{
                "id": "v0", "trackId": "t0", "from": 0, "durationInFrames": 60,
                "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff",
                "transform": { "x": 0, "y": 0, "width": 480, "height": 270, "aspectRatioLocked": true }
            }],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"##;
    let mut s = Session::from_json(doc, 1).expect("open");
    assert_eq!(
        s.project().timeline.layers[0]
            .transform
            .and_then(|t| t.aspect_ratio_locked),
        Some(true)
    );

    s.apply(
        Command::SetTransform {
            composition_id: None,
            item_id: "v0".into(),
            transform: TransformPatch {
                width: Some(756.0),
                height: Some(298.0),
                aspect_ratio_locked: Some(false),
                ..Default::default()
            },
        },
        None,
    )
    .expect("set transform");
    let after_apply = s.project().timeline.layers[0].transform.expect("transform");
    assert_eq!(after_apply.width, Some(756.0));
    assert_eq!(after_apply.height, Some(298.0));
    assert_eq!(after_apply.aspect_ratio_locked, Some(false));

    s.undo(None).expect("undo");
    let after_undo = s.project().timeline.layers[0].transform.expect("transform");
    assert_eq!(after_undo.width, Some(480.0));
    assert_eq!(after_undo.height, Some(270.0));
    assert_eq!(after_undo.aspect_ratio_locked, Some(true));

    s.redo(None).expect("redo");
    let after_redo = s.project().timeline.layers[0].transform.expect("transform");
    assert_eq!(after_redo.width, Some(756.0));
    assert_eq!(after_redo.height, Some(298.0));
    assert_eq!(after_redo.aspect_ratio_locked, Some(false));
    let json = s.to_json().expect("serialize");
    let reparsed = Project::parse(&json).expect("reparse");
    assert_eq!(
        reparsed.timeline.layers[0]
            .transform
            .and_then(|t| t.aspect_ratio_locked),
        Some(false)
    );
}

#[test]
fn set_item_enabled_hides_picture_and_sound_in_preview_export_and_roundtrips() {
    let doc = r##"{
        "schemaVersion": "2.1",
        "id": "t-enabled",
        "name": "Enabled",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "media": { "m-a": "/tmp/a.wav" },
        "timeline": {
            "tracks": [
                { "id": "t-adj", "kind": "video", "visible": true, "order": 0, "items": [] },
                { "id": "t-vid", "kind": "video", "visible": true, "order": 1, "items": [] },
                { "id": "t-aud", "kind": "audio", "visible": true, "order": 2, "items": [] }
            ],
            "items": [
                {
                    "id": "adj0", "trackId": "t-adj", "from": 0, "durationInFrames": 60,
                    "type": "adjustment", "effects": []
                },
                {
                    "id": "v0", "trackId": "t-vid", "from": 0, "durationInFrames": 60,
                    "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff"
                },
                {
                    "id": "a0", "trackId": "t-aud", "from": 0, "durationInFrames": 60,
                    "type": "audio", "mediaId": "m-a", "sourceStart": 0, "volume": 0
                }
            ],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"##;
    let mut s = Session::from_json(doc, 1).expect("open");
    assert_eq!(s.project().timeline.draws_at(10).len(), 2);
    assert_eq!(s.project().timeline.draws_for_export(10).len(), 2);
    assert_eq!(s.project().timeline.layers_at(10).len(), 1);
    assert_eq!(s.project().audio().expect("audio").clips.len(), 1);
    let hashes_enabled = crate::render_plan::visual_frame_hashes(
        s.project(),
        (1280, 720),
        &std::collections::HashMap::new(),
    );
    // Absent `enabled` stays omitted in serialized JSON so existing projects stay bit-identical.
    let initial_json = s.to_json().expect("serialize");
    assert!(!initial_json.contains("\"enabled\""));

    // Disable layer, adjustment, and audio clip in one batch.
    s.apply(
        Command::Batch {
            composition_id: None,
            cross_scope: false,
            commands: vec![
                Command::SetItemEnabled {
                    composition_id: None,
                    item_id: "v0".into(),
                    enabled: false,
                },
                Command::SetItemEnabled {
                    composition_id: None,
                    item_id: "adj0".into(),
                    enabled: false,
                },
                Command::SetItemEnabled {
                    composition_id: None,
                    item_id: "a0".into(),
                    enabled: false,
                },
            ],
        },
        None,
    )
    .expect("disable batch");

    assert!(s.project().timeline.draws_at(10).is_empty());
    assert!(s.project().timeline.draws_for_export(10).is_empty());
    assert!(s.project().timeline.layers_at(10).is_empty());
    assert!(s.project().audio().expect("audio").clips.is_empty());

    let hashes_disabled = crate::render_plan::visual_frame_hashes(
        s.project(),
        (1280, 720),
        &std::collections::HashMap::new(),
    );
    assert_ne!(hashes_enabled[10], hashes_disabled[10]);

    // Save -> Project::parse round-trip preserves disabled flags.
    let saved = s.to_json().expect("serialize disabled");
    let parsed = Project::parse(&saved).expect("reparse disabled");
    assert!(parsed.timeline.draws_at(10).is_empty());
    assert!(parsed.audio().expect("audio").clips.is_empty());
    assert!(!parsed.timeline.layers[0].enabled);
    assert!(!parsed.timeline.adjustments[0].enabled);
    assert!(!parsed.timeline.audio[0].enabled);

    // One undo restores all three items and exact hashes.
    s.undo(None).expect("undo");
    assert_eq!(s.project().timeline.draws_at(10).len(), 2);
    assert_eq!(s.project().audio().expect("audio").clips.len(), 1);
    let hashes_restored = crate::render_plan::visual_frame_hashes(
        s.project(),
        (1280, 720),
        &std::collections::HashMap::new(),
    );
    assert_eq!(hashes_enabled, hashes_restored);

    // Re-enabling omits `"enabled"` again.
    let after_undo_json = s.to_json().expect("serialize restored");
    assert!(!after_undo_json.contains("\"enabled\""));
}

#[path = "trim_tests.rs"]
mod trim_tests;
