use super::video_timing;
use crate::commands::{Command, CommandPropertyValue, SessionError, TrimEdge};
use crate::project::io::document_revision;
use crate::project::{Content, Project};
use crate::session::Session;
use crate::timeline::position::Remainder;
use crate::timeline::video::{source_frame, source_seconds};
use editor_types::property::PropertyId;
use std::collections::BTreeMap;

fn trim_cmd(
    composition_id: Option<&str>,
    item_id: &str,
    new_from: i64,
    new_duration: i64,
    source_start_delta: f64,
) -> Command {
    Command::TrimItem {
        composition_id: composition_id.map(str::to_owned),
        item_id: item_id.into(),
        new_from,
        new_duration,
        source_start_delta,
    }
}

#[test]
fn trim_item_fractional_reverse_and_forward_preserve_remainder_and_audio() {
    let make_session = |reversed: bool| {
        let doc = format!(
            r#"{{
                "schemaVersion": "2.1", "id": "p-frac", "name": "Fractional",
                "metadata": {{ "width": 640, "height": 360, "fps": 30 }},
                "media": {{ "m": "clip.mp4" }},
                "timeline": {{
                    "tracks": [{{ "id": "t", "kind": "video", "order": 0, "visible": true }}],
                    "items": [{{
                        "id": "v", "type": "video", "trackId": "t", "mediaId": "m",
                        "src": "clip.mp4", "audioSrc": "embedded", "embeddedAudioMuted": false,
                        "sourceWidth": 640, "sourceHeight": 360, "sourceFps": 24,
                        "sourceDuration": 100, "sourceStart": 20, "sourceEnd": 32, "speed": 1.5,
                        "from": 7, "durationInFrames": 10, "isReversed": {reversed}
                    }}],
                    "transitions": [], "keyframes": []
                }}
            }}"#
        );
        Session::from_json(&doc, 0).expect("open")
    };
    let capture = |s: &Session, from: i64, dur: i64| {
        let read = |p: &Project| {
            let layer = p.timeline.layer("v").expect("layer");
            let Content::Video { clip, .. } = &layer.content else {
                panic!("missing video");
            };
            assert_eq!((layer.from, layer.duration_in_frames), (from, dur));
            let frames: Vec<i64> = (from..from + dur)
                .map(|t| {
                    let f = source_frame(clip, t, p.fps);
                    assert_eq!(source_seconds(clip, t, p.fps), f as f64 / 24.0);
                    f
                })
                .collect();
            let audio_start = p
                .audio()
                .expect("audio")
                .clips
                .iter()
                .find(|c| c.id == "v")
                .expect("embedded audio")
                .source_start_exact;
            (
                clip.timing.source_start,
                clip.timing.source_end,
                clip.timing.remainder,
                audio_start,
                frames,
            )
        };
        let live = read(s.project());
        let saved = s.saved_project_json(None, None).expect("save");
        assert_eq!(read(&Project::parse(&saved).expect("parse")), live);
        let rev = document_revision(&saved).expect("rev");
        assert_eq!(rev, s.revision());
        let reopened = Session::from_json(&saved, rev).expect("reopen");
        assert_eq!(read(reopened.project()), live);
        live
    };

    for reversed in [false, true] {
        let mut s = make_session(reversed);
        let before = capture(&s, 7, 10);
        let uncut: Vec<i64> = (0..10)
            .map(|i| {
                let adv = 6 * i / 5;
                if reversed { 31 - adv } else { 20 + adv }
            })
            .collect();
        assert_eq!(before.4, uncut);

        let (edge, delta, from, skip, end, rem) = if reversed {
            (
                TrimEdge::Start,
                3,
                10,
                3,
                29.0,
                Some(Remainder { num: 3, den: 5 }),
            )
        } else {
            (TrimEdge::End, -3, 7, 0, 28.0, None)
        };

        let mut control = s.clone();
        control
            .apply(
                Command::EdgeTrim {
                    composition_id: None,
                    item_id: "v".into(),
                    edge,
                    delta,
                    linked_item_ids: Some(vec![]),
                    locked_track_ids: vec![],
                    break_transition_ids: vec![],
                    attached_captions: vec![],
                    media_durations: BTreeMap::new(),
                },
                None,
            )
            .expect("edgeTrim");
        let ctrl = capture(&control, from, 7);
        assert_eq!((ctrl.0, ctrl.1, ctrl.2), (Some(20.0), Some(end), rem));
        assert_eq!(ctrl.4.as_slice(), &uncut[skip..skip + 7]);
        assert!((ctrl.3 - 20.0).abs() < 1e-9);

        // Pure move via TrimItem preserves any non-zero remainder and audio origin.
        control
            .apply(trim_cmd(None, "v", 61, 7, 0.0), None)
            .expect("pure move");
        assert_eq!(capture(&control, 61, 7), ctrl);

        // TrimItem matches EdgeTrim and round-trips through undo/redo.
        s.apply(trim_cmd(None, "v", from, 7, 0.0), None)
            .expect("trimItem");
        let after = capture(&s, from, 7);
        assert_eq!(after, ctrl);
        s.undo(None).expect("undo");
        assert_eq!(capture(&s, 7, 10), before);
        s.redo(None).expect("redo");
        assert_eq!(capture(&s, from, 7), after);
    }

    // Independent timeline move and nonzero fractional sourceStartDelta.
    let mut rev_tail = make_session(true);
    rev_tail
        .apply(trim_cmd(None, "v", 50, 7, 3.6), None)
        .expect("reversed tail trim");
    let rt = capture(&rev_tail, 50, 7);
    assert_eq!((rt.1, rt.2), (Some(32.0), None));
    assert!((rt.0.expect("ss") - 23.6).abs() < 1e-9);
    assert!((rt.3 - 23.6).abs() < 1e-9);
    assert_eq!(rt.4, vec![31, 30, 29, 28, 27, 25, 24]);

    let mut fwd_head = make_session(false);
    fwd_head
        .apply(trim_cmd(None, "v", 50, 7, 1.2), None)
        .expect("forward head trim");
    let fh = capture(&fwd_head, 50, 7);
    assert_eq!(
        (fh.0, fh.1, fh.2),
        (Some(21.0), Some(29.0), Some(Remainder { num: 1, den: 5 }))
    );
    assert!((fh.3 - 21.2).abs() < 1e-9);
    assert_eq!(fh.4, vec![21, 22, 23, 24, 26, 27, 28]);
}

#[test]
fn trim_item_explicit_and_omitted_source_end_with_unshifted_keyframes() {
    let cases = [
        (30.0_f64, 30.0_f64, 1.0_f64, 1i64),
        (30.0, 60.0, 1.5, 3),
        (30_000.0 / 1_001.0, 60_000.0 / 1_001.0, 1.5, 3),
    ];
    for (proj_fps, src_fps, speed, step) in cases {
        for reversed in [false, true] {
            for explicit in [false, true] {
                let old_end = 20 + 12 * step;
                let new_end = 20 + 8 * step;
                let end_field = if explicit {
                    format!(r#", "sourceEnd": {old_end}"#)
                } else {
                    String::new()
                };
                let doc = format!(
                    r#"{{
                        "schemaVersion": "2.1", "id": "p-se", "name": "Synthetic",
                        "metadata": {{ "width": 640, "height": 360, "fps": {proj_fps} }},
                        "timeline": {{
                            "tracks": [{{ "id": "t", "kind": "video", "order": 0, "visible": true }}],
                            "items": [{{
                                "id": "v", "type": "video", "trackId": "t", "mediaId": "m",
                                "sourceWidth": 640, "sourceHeight": 360, "sourceFps": {src_fps},
                                "sourceDuration": 100, "sourceStart": 20, "speed": {speed},
                                "from": 7, "durationInFrames": 12, "isReversed": {reversed},
                                "embeddedAudioMuted": true{end_field}
                            }}],
                            "transitions": [], "keyframes": []
                        }}
                    }}"#
                );
                let mut s = Session::from_json(&doc, 0).expect("open");
                s.apply(
                    Command::SetKeyframe {
                        composition_id: None,
                        item_id: "v".into(),
                        property: "framingX".into(),
                        frame: 3.0,
                        value: CommandPropertyValue::Scalar(0.5),
                        easing: "linear".into(),
                    },
                    None,
                )
                .expect("set keyframe");

                let capture = |sess: &Session, from: i64, dur: i64| -> (Option<f64>, Vec<i64>) {
                    let read = |p: &Project| {
                        let layer = p.timeline.layer("v").expect("layer");
                        let Content::Video { clip, .. } = &layer.content else {
                            panic!("missing video");
                        };
                        let frames = (from..from + dur)
                            .map(|t| source_frame(clip, t, p.fps))
                            .collect();
                        (clip.timing.source_end, frames)
                    };
                    let live = read(sess.project());
                    let saved = sess.saved_project_json(None, None).expect("save");
                    assert_eq!(saved.contains("\"sourceEnd\""), live.0.is_some());
                    assert_eq!(read(&Project::parse(&saved).expect("parse")), live);
                    let rev = document_revision(&saved).expect("rev");
                    let reopened = Session::from_json(&saved, rev).expect("reopen");
                    assert_eq!(read(reopened.project()), live);
                    live
                };

                let before = capture(&s, 7, 12);
                let (from, skip) = if reversed { (11, 4) } else { (7, 0) };
                let expected = before.1[skip..skip + 8].to_vec();

                s.apply(trim_cmd(None, "v", from, 8, 0.0), None)
                    .expect("trimItem");
                let after = capture(&s, from, 8);
                assert_eq!(after.0, explicit.then_some(new_end as f64));
                assert_eq!(after.1, expected);
                let lane = s
                    .project()
                    .timeline
                    .keyframes("v")
                    .expect("keyframes")
                    .lane(&PropertyId::FramingX);
                assert_eq!(lane[0].frame, 3.0);

                s.undo(None).expect("undo");
                assert_eq!(capture(&s, 7, 12), before);
                s.redo(None).expect("redo");
                assert_eq!(capture(&s, from, 8), after);
            }
        }
    }
}

#[test]
fn trim_item_nested_rate_bounds_speed_curve_rejection_and_rollback() {
    // 1. Nested composition uses its own fps (24) rather than root fps (30).
    let nested_doc = r#"{
        "schemaVersion": "2.1", "id": "p-nested", "name": "Nested",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "rt", "kind": "video", "order": 0, "visible": true }],
            "items": [], "transitions": [], "keyframes": [],
            "compositions": [{
                "id": "sub", "width": 640, "height": 360, "fps": 24, "durationInFrames": 120,
                "tracks": [{ "id": "st", "kind": "video", "order": 0, "visible": true }],
                "items": [
                    {
                        "id": "nv", "type": "video", "trackId": "st", "mediaId": "m",
                        "sourceWidth": 640, "sourceHeight": 360, "sourceFps": 60,
                        "sourceDuration": 200, "sourceStart": 20, "sourceEnd": 50,
                        "from": 0, "durationInFrames": 12, "isReversed": true,
                        "embeddedAudioMuted": true
                    },
                    {
                        "id": "nv-open", "type": "video", "trackId": "st", "mediaId": "m",
                        "sourceWidth": 640, "sourceHeight": 360, "sourceFps": 60,
                        "sourceDuration": 200, "sourceStart": 20,
                        "from": 20, "durationInFrames": 12, "isReversed": true,
                        "embeddedAudioMuted": true
                    }
                ],
                "transitions": [], "keyframes": []
            }]
        }
    }"#;
    let mut nested = Session::from_json(nested_doc, 1).expect("open nested");
    for (id, from) in [("nv", 4), ("nv-open", 24)] {
        nested
            .apply(trim_cmd(Some("sub"), id, from, 8, 0.0), None)
            .expect("trim nested");
    }
    let check_nested = |p: &Project| {
        let sub = p.compositions.get("sub").expect("sub");
        let Content::Video { clip: exp, .. } = &sub.timeline.layer("nv").expect("nv").content
        else {
            panic!("video");
        };
        let Content::Video { clip: opn, .. } =
            &sub.timeline.layer("nv-open").expect("nv-open").content
        else {
            panic!("video");
        };
        assert_eq!(
            (exp.timing.source_end, opn.timing.source_end),
            (Some(40.0), None)
        );
        let fe: Vec<i64> = (4..12).map(|t| source_frame(exp, t, sub.fps)).collect();
        let fo: Vec<i64> = (24..32).map(|t| source_frame(opn, t, sub.fps)).collect();
        assert_eq!(fe, fo);
    };
    check_nested(nested.project());
    let saved_nested = nested.saved_project_json(None, None).expect("save");
    check_nested(&Project::parse(&saved_nested).expect("parse"));
    nested.undo(Some("sub")).expect("undo open");
    nested.undo(Some("sub")).expect("undo explicit");
    let Content::Video { clip: restored, .. } = &nested.project().compositions["sub"]
        .timeline
        .layer("nv")
        .expect("nv")
        .content
    else {
        panic!("video");
    };
    assert_eq!(restored.timing.source_end, Some(50.0));

    // 2. Media bounds: forward caps at sourceDuration; reversed rejects overflow before mutation.
    let bounds_doc = |reversed: bool| {
        format!(
            r#"{{
                "schemaVersion": "2.1", "id": "p-bounds", "name": "Bounds",
                "metadata": {{ "width": 640, "height": 360, "fps": 30 }},
                "timeline": {{
                    "tracks": [{{ "id": "t", "kind": "video", "order": 0, "visible": true }}],
                    "items": [{{
                        "id": "v", "type": "video", "trackId": "t", "mediaId": "m",
                        "sourceWidth": 640, "sourceHeight": 360, "sourceFps": 30,
                        "sourceDuration": 100, "sourceStart": 80, "sourceEnd": 92,
                        "from": 0, "durationInFrames": 12, "isReversed": {reversed},
                        "embeddedAudioMuted": true
                    }}],
                    "transitions": [], "keyframes": []
                }}
            }}"#
        )
    };
    let mut fwd = Session::from_json(&bounds_doc(false), 1).expect("open fwd");
    fwd.apply(trim_cmd(None, "v", 0, 30, 0.0), None)
        .expect("forward cap");
    assert_eq!(video_timing(&fwd, "v"), (Some(80.0), Some(100.0)));
    fwd.undo(None).expect("undo cap");
    assert_eq!(video_timing(&fwd, "v"), (Some(80.0), Some(92.0)));

    let mut rev = Session::from_json(&bounds_doc(true), 1).expect("open rev");
    let rev_snap = rev.to_json().expect("snap");
    let rev_num = rev.revision();
    for bad in [
        trim_cmd(None, "v", 0, 30, 0.0),
        trim_cmd(None, "v", 0, 12, -200.0),
        trim_cmd(None, "v", 0, 8, 1e30),
        trim_cmd(None, "v", i64::MAX - 2, 8, 0.0),
    ] {
        assert!(matches!(
            rev.apply(bad, None),
            Err(SessionError::Invalid { .. })
        ));
        assert_eq!(rev.to_json().expect("unchanged"), rev_snap);
        assert_eq!(rev.revision(), rev_num);
    }

    // Failed batch and stale baseRevision roll back cleanly.
    assert!(matches!(
        rev.apply(
            Command::Batch {
                composition_id: None,
                cross_scope: false,
                commands: vec![
                    trim_cmd(None, "v", 4, 8, 0.0),
                    Command::RemoveItem {
                        composition_id: None,
                        item_id: "missing".into(),
                    },
                ],
            },
            None,
        ),
        Err(SessionError::NotFound { .. })
    ));
    assert_eq!(rev.to_json().expect("after batch"), rev_snap);
    assert!(matches!(
        rev.apply(
            trim_cmd(None, "v", 4, 8, 0.0),
            Some(rev_num.saturating_sub(1)),
        ),
        Err(SessionError::RevisionConflict { .. })
    ));
    assert_eq!(rev.to_json().expect("after conflict"), rev_snap);

    // 3. Speed curve: pure move succeeds; timing change rejects before mutation.
    let ramp_doc = r#"{
        "schemaVersion": "2.1", "id": "p-ramp", "name": "Ramp",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t", "kind": "video", "order": 0, "visible": true }],
            "items": [{
                "id": "v", "type": "video", "trackId": "t", "mediaId": "m",
                "sourceWidth": 640, "sourceHeight": 360, "sourceFps": 24,
                "sourceDuration": 300, "sourceStart": 10, "sourceEnd": 70,
                "from": 0, "durationInFrames": 60, "embeddedAudioMuted": true,
                "speedCurve": { "keys": [{ "frame": 0, "speed": 0.5 }, { "frame": 60, "speed": 2.0 }] }
            }],
            "transitions": [], "keyframes": []
        }
    }"#;
    let mut ramp = Session::from_json(ramp_doc, 1).expect("open ramp");
    ramp.apply(trim_cmd(None, "v", 25, 60, 0.0), None)
        .expect("pure move on ramp");
    assert_eq!(video_timing(&ramp, "v"), (Some(10.0), Some(70.0)));
    let ramp_snap = ramp.to_json().expect("ramp snap");
    let err = ramp
        .apply(trim_cmd(None, "v", 25, 30, 0.0), None)
        .expect_err("speed curve timing edit must reject");
    match err {
        SessionError::Invalid { reason } => assert!(reason.contains("edgeTrim"), "{reason}"),
        other => panic!("unexpected error: {other:?}"),
    }
    assert_eq!(ramp.to_json().expect("ramp unchanged"), ramp_snap);
}

#[test]
fn trim_item_reverse_step_gt_1_to_frame_zero_and_shrinking_oob_clips() {
    // 1. Reverse clip with step = 2 (60fps in 30fps): extending tail or slipping down to
    // rendered frame 0 (last_pos = 1 > 0 even though next_bottom = -1 < 0) succeeds.
    let step2_doc = r#"{
        "schemaVersion": "2.1", "id": "p-rev-step2", "name": "RevStep2",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t", "kind": "video", "order": 0, "visible": true }],
            "items": [{
                "id": "v", "type": "video", "trackId": "t", "mediaId": "m",
                "sourceWidth": 640, "sourceHeight": 360, "sourceFps": 60,
                "sourceDuration": 100, "sourceStart": 1, "sourceEnd": 11,
                "from": 10, "durationInFrames": 5, "isReversed": true,
                "embeddedAudioMuted": true
            }],
            "transitions": [], "keyframes": []
        }
    }"#;
    let frames_of = |p: &Project, from: i64, dur: i64| -> Vec<i64> {
        let Content::Video { clip, .. } = &p.timeline.layer("v").expect("v").content else {
            panic!("video");
        };
        (from..from + dur)
            .map(|t| source_frame(clip, t, p.fps))
            .collect()
    };

    let mut ext = Session::from_json(step2_doc, 1).expect("open step2");
    assert_eq!(frames_of(ext.project(), 10, 5), vec![10, 8, 6, 4, 2]);
    ext.apply(trim_cmd(None, "v", 10, 6, -2.0), None)
        .expect("reverse tail extend to frame 0");
    assert_eq!(frames_of(ext.project(), 10, 6), vec![10, 8, 6, 4, 2, 0]);
    let saved = ext.saved_project_json(None, None).expect("save");
    assert_eq!(
        frames_of(&Project::parse(&saved).expect("parse"), 10, 6),
        vec![10, 8, 6, 4, 2, 0]
    );
    ext.undo(None).expect("undo");
    assert_eq!(frames_of(ext.project(), 10, 5), vec![10, 8, 6, 4, 2]);

    // Extending one more frame past frame 0 (last_pos = -1 <= 0) must still reject.
    assert!(matches!(
        ext.apply(trim_cmd(None, "v", 10, 7, -4.0), None),
        Err(SessionError::Invalid { .. })
    ));

    // Slip down by -2.0 to render frame 0 as the last frame.
    let mut slip = Session::from_json(step2_doc, 1).expect("open slip");
    slip.apply(trim_cmd(None, "v", 10, 5, -2.0), None)
        .expect("reverse slip to frame 0");
    assert_eq!(frames_of(slip.project(), 10, 5), vec![8, 6, 4, 2, 0]);
    slip.undo(None).expect("undo slip");
    assert_eq!(frames_of(slip.project(), 10, 5), vec![10, 8, 6, 4, 2]);

    // 2. Shrinking already-OOB reverse clips (both tail-OOB and head-OOB) succeeds,
    // while extending further out of bounds still rejects.
    let tail_oob_doc = r#"{
        "schemaVersion": "2.1", "id": "p-tail-oob", "name": "TailOob",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t", "kind": "video", "order": 0, "visible": true }],
            "items": [{
                "id": "v", "type": "video", "trackId": "t", "mediaId": "m",
                "sourceWidth": 640, "sourceHeight": 360, "sourceFps": 30,
                "sourceDuration": 100, "sourceStart": 0, "sourceEnd": 5,
                "from": 0, "durationInFrames": 10, "isReversed": true,
                "embeddedAudioMuted": true
            }],
            "transitions": [], "keyframes": []
        }
    }"#;
    let mut tail_oob = Session::from_json(tail_oob_doc, 1).expect("open tail oob");
    assert!(matches!(
        tail_oob.apply(trim_cmd(None, "v", 0, 11, -1.0), None),
        Err(SessionError::Invalid { .. })
    ));
    tail_oob
        .apply(trim_cmd(None, "v", 0, 7, 3.0), None)
        .expect("shrink tail of already tail-OOB reverse clip");
    assert_eq!(video_timing(&tail_oob, "v"), (Some(0.0), Some(5.0)));
    tail_oob
        .apply(trim_cmd(None, "v", 1, 6, 0.0), None)
        .expect("shrink head of already tail-OOB reverse clip");
    assert_eq!(video_timing(&tail_oob, "v"), (Some(0.0), Some(4.0)));

    let head_oob_doc = r#"{
        "schemaVersion": "2.1", "id": "p-head-oob", "name": "HeadOob",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t", "kind": "video", "order": 0, "visible": true }],
            "items": [{
                "id": "v", "type": "video", "trackId": "t", "mediaId": "m",
                "sourceWidth": 640, "sourceHeight": 360, "sourceFps": 30,
                "sourceDuration": 100, "sourceStart": 90, "sourceEnd": 110,
                "from": 0, "durationInFrames": 20, "isReversed": true,
                "embeddedAudioMuted": true
            }],
            "transitions": [], "keyframes": []
        }
    }"#;
    let mut head_oob = Session::from_json(head_oob_doc, 1).expect("open head oob");
    assert!(matches!(
        head_oob.apply(trim_cmd(None, "v", 0, 22, 0.0), None),
        Err(SessionError::Invalid { .. })
    ));
    head_oob
        .apply(trim_cmd(None, "v", 5, 15, 0.0), None)
        .expect("shrink head of already head-OOB reverse clip");
    assert_eq!(video_timing(&head_oob, "v"), (Some(90.0), Some(105.0)));
    head_oob
        .apply(trim_cmd(None, "v", 5, 12, 3.0), None)
        .expect("shrink tail of already head-OOB reverse clip");
    assert_eq!(video_timing(&head_oob, "v"), (Some(93.0), Some(105.0)));
}

#[test]
fn trim_item_constant_speed_curve_and_audio_item_bounds_round_trip() {
    // 1. Constant-speed speedCurve normalizes to plain speed & clears speedCurve, using
    // the curve's constant speed for step and restoring cleanly on undo/redo.
    let const_curve_doc = r#"{
        "schemaVersion": "2.1", "id": "p-const-curve", "name": "ConstCurve",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "media": { "m": "clip.mp4" },
        "timeline": {
            "tracks": [{ "id": "t", "kind": "video", "order": 0, "visible": true }],
            "items": [{
                "id": "v", "type": "video", "trackId": "t", "mediaId": "m",
                "src": "clip.mp4", "audioSrc": "embedded", "embeddedAudioMuted": true,
                "sourceWidth": 640, "sourceHeight": 360, "sourceFps": 30,
                "sourceDuration": 300, "sourceStart": 10, "sourceEnd": 130, "speed": 1.0,
                "from": 0, "durationInFrames": 60,
                "speedCurve": { "keys": [{ "frame": 0, "speed": 2.0 }, { "frame": 60, "speed": 2.0 }] }
            }],
            "transitions": [], "keyframes": []
        }
    }"#;
    let mut cs = Session::from_json(const_curve_doc, 1).expect("open const curve");
    let before_json = cs.saved_project_json(None, None).expect("save before");
    cs.apply(trim_cmd(None, "v", 0, 30, 4.0), None)
        .expect("trim constant-speed curve");
    let inspect = |p: &Project| {
        let Content::Video {
            clip,
            embedded_audio,
            ..
        } = &p.timeline.layer("v").expect("v").content
        else {
            panic!("video");
        };
        (
            clip.timing.source_start,
            clip.timing.source_end,
            clip.timing.speed,
            clip.timing.speed_curve.is_some(),
            embedded_audio.speed,
            embedded_audio.source_start_exact,
        )
    };
    let after = inspect(cs.project());
    assert_eq!(after, (Some(14.0), Some(74.0), Some(2.0), false, 2.0, 14.0));
    let saved_after = cs.saved_project_json(None, None).expect("save after");
    assert_eq!(
        inspect(&Project::parse(&saved_after).expect("parse")),
        after
    );

    cs.undo(None).expect("undo const curve");
    let restored = inspect(cs.project());
    assert_eq!(
        restored,
        (Some(10.0), Some(130.0), Some(1.0), true, 1.0, 10.0)
    );
    assert_eq!(
        inspect(&Project::parse(&before_json).expect("parse before")),
        restored
    );
    cs.redo(None).expect("redo const curve");
    assert_eq!(inspect(cs.project()), after);

    // 2. AudioItem: forward, reverse, bounds, FRAME_LIMIT, save/reload, undo/redo.
    let audio_doc = r#"{
        "schemaVersion": "2.1", "id": "p-audio", "name": "AudioTrim",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "media": { "m": "track.wav" },
        "timeline": {
            "tracks": [{ "id": "a1", "kind": "audio", "order": 0, "visible": true }],
            "items": [
                {
                    "id": "af", "type": "audio", "trackId": "a1", "mediaId": "m",
                    "src": "track.wav", "sourceFps": 30, "sourceStart": 10,
                    "from": 5, "durationInFrames": 20, "isReversed": false
                },
                {
                    "id": "ar", "type": "audio", "trackId": "a1", "mediaId": "m",
                    "src": "track.wav", "sourceFps": 30, "sourceStart": 10,
                    "from": 40, "durationInFrames": 20, "isReversed": true
                }
            ],
            "transitions": [], "keyframes": []
        }
    }"#;
    let mut audio = Session::from_json(audio_doc, 1).expect("open audio");
    let read_audio = |p: &Project, id: &str| {
        let a = p.timeline.audio.iter().find(|x| x.id == id).expect("audio");
        (
            a.from,
            a.duration_in_frames,
            a.source_start,
            a.source_start_exact,
        )
    };

    // Forward head trim with fractional delta + undo/redo + save/parse.
    audio
        .apply(trim_cmd(None, "af", 8, 17, 2.5), None)
        .expect("forward audio trim");
    assert_eq!(read_audio(audio.project(), "af"), (8, 17, 12, 12.5));
    let saved_audio = audio.saved_project_json(None, None).expect("save audio");
    assert_eq!(
        read_audio(&Project::parse(&saved_audio).expect("parse audio"), "af"),
        (8, 17, 12, 12.5)
    );
    audio.undo(None).expect("undo af");
    assert_eq!(read_audio(audio.project(), "af"), (5, 20, 10, 10.0));
    audio.redo(None).expect("redo af");
    assert_eq!(read_audio(audio.project(), "af"), (8, 17, 12, 12.5));

    // Reversed audio end trim (positive delta) & start trim (0 delta) + undo/redo.
    audio
        .apply(trim_cmd(None, "ar", 40, 15, 3.25), None)
        .expect("reversed audio end trim");
    assert_eq!(read_audio(audio.project(), "ar"), (40, 15, 13, 13.25));
    audio
        .apply(trim_cmd(None, "ar", 44, 11, 0.0), None)
        .expect("reversed audio start trim");
    assert_eq!(read_audio(audio.project(), "ar"), (44, 11, 13, 13.25));
    audio.undo(None).expect("undo ar start");
    assert_eq!(read_audio(audio.project(), "ar"), (40, 15, 13, 13.25));
    audio.undo(None).expect("undo ar end");
    assert_eq!(read_audio(audio.project(), "ar"), (40, 20, 10, 10.0));

    // Audio bounds & FRAME_LIMIT rejections leave state unchanged.
    let snap = audio.to_json().expect("audio snap");
    let rev = audio.revision();
    for bad in [
        trim_cmd(None, "af", 8, 17, -50.0),
        trim_cmd(None, "af", 8, 17, 1e30),
        trim_cmd(None, "af", 8, (1_i64 << 48) + 1, 0.0),
    ] {
        assert!(matches!(
            audio.apply(bad, None),
            Err(SessionError::Invalid { .. })
        ));
        assert_eq!(audio.to_json().expect("audio unchanged"), snap);
        assert_eq!(audio.revision(), rev);
    }
}
