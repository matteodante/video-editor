#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The mixer's session commands: buses, strips, sends, automation and channel mapping, each undone and
//! redone, with the routing graph checked through the audio plan.

use editor_core::commands::{COMMAND_CATALOG, Command, SessionError, normalize_command_json};
use editor_core::session::Session;

fn session() -> Session {
    Session::from_json(
        r#"{
        "schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "timeline": {
            "tracks": [
                { "id": "dx", "order": 0, "volume": -3 },
                { "id": "boom", "order": 1 },
                { "id": "music", "order": 2 }
            ],
            "items": [
                { "id": "cam", "trackId": "dx", "from": 0, "durationInFrames": 90, "type": "audio",
                  "mediaId": "m4", "sourceStart": 12 },
                { "id": "vid", "trackId": "music", "from": 0, "durationInFrames": 60, "type": "video",
                  "mediaId": "mv", "src": "clip.mov", "audioSrc": "embedded" }
            ],
            "keyframes": [{ "itemId": "cam", "lanes": [{ "property": "volume", "keyframes": [
                { "id": "k0", "frame": 0, "value": -20, "easing": "linear" },
                { "id": "k1", "frame": 30, "value": 0, "easing": "linear" }
            ] }] }]
        }
    }"#,
        1,
    )
    .unwrap()
}

/// Commands as a client sends them: camelCase JSON through the same normalization the bridge uses.
fn cmd(json: &str) -> Command {
    serde_json::from_value(normalize_command_json(serde_json::from_str(json).unwrap())).unwrap()
}

fn strip_ids(s: &Session) -> Vec<String> {
    s.project()
        .audio()
        .unwrap()
        .strips
        .iter()
        .map(|x| x.id.clone())
        .collect()
}

fn json(s: &Session) -> String {
    s.to_json().unwrap()
}

#[test]
fn every_mixer_command_is_in_the_catalog() {
    for name in [
        "addAudioBus",
        "removeAudioBus",
        "updateMixerStrip",
        "setAudioSend",
        "removeAudioSend",
        "setAutomation",
        "recordAutomation",
        "mapClipChannels",
    ] {
        let meta = COMMAND_CATALOG.iter().find(|m| m.name == name).unwrap();
        assert_eq!(meta.domain, "mixer");
    }
}

#[test]
fn buses_route_sends_and_undo_back_to_the_bare_mixer() {
    let mut s = session();
    let bare = json(&s);
    s.apply(
        cmd(r#"{"op": "addAudioBus", "id": "stems", "name": "Stems"}"#),
        None,
    )
    .unwrap();
    s.apply(
        cmd(r#"{"op": "addAudioBus", "id": "dialogue", "outputBusId": "stems", "volume": -2}"#),
        None,
    )
    .unwrap();
    s.apply(cmd(r#"{"op": "addAudioBus", "id": "verb"}"#), None)
        .unwrap();
    s.apply(
        cmd(r#"{"op": "updateMixerStrip", "stripId": "dx", "outputBusId": "dialogue", "pan": -0.4}"#),
        None,
    )
    .unwrap();
    s.apply(
        cmd(r#"{"op": "setAudioSend", "stripId": "dx", "busId": "verb", "levelDb": -9, "preFader": true}"#),
        None,
    )
    .unwrap();
    s.apply(
        cmd(r#"{"op": "updateMixerStrip", "stripId": "boom", "outputBusId": "dialogue"}"#),
        None,
    )
    .unwrap();
    assert_eq!(
        strip_ids(&s),
        ["dx", "boom", "music", "dialogue", "stems", "verb"]
    );
    let plan = s.project().audio().unwrap();
    assert_eq!(plan.strips[0].output, Some(3));
    assert_eq!(plan.strips[0].pan, -0.4);
    assert_eq!(plan.strips[0].volume_db, -3.0);
    assert!(plan.strips[0].sends[0].pre_fader);
    assert!((plan.strips[0].sends[0].gain - 10f64.powf(-9.0 / 20.0)).abs() < 1e-12);
    assert_eq!(plan.strips[3].output, Some(4));

    // A loop is refused before anything changes.
    let before = json(&s);
    let refused = s.apply(
        cmd(r#"{"op": "updateMixerStrip", "stripId": "stems", "outputBusId": "dialogue"}"#),
        None,
    );
    assert!(
        matches!(refused, Err(SessionError::Invalid { .. })),
        "{refused:?}"
    );
    let refused = s.apply(
        cmd(r#"{"op": "setAudioSend", "stripId": "stems", "busId": "stems"}"#),
        None,
    );
    assert!(matches!(refused, Err(SessionError::Invalid { .. })));
    assert!(
        s.apply(cmd(r#"{"op": "addAudioBus", "id": "dx"}"#), None)
            .is_err()
    );
    assert!(
        s.apply(
            cmd(r#"{"op": "updateMixerStrip", "stripId": "verb", "solo": true}"#),
            None
        )
        .is_err()
    );
    assert_eq!(json(&s), before);

    // Back to the master with an explicit null; removing a bus hands its inputs to its output.
    s.apply(
        cmd(r#"{"op": "updateMixerStrip", "stripId": "boom", "outputBusId": null}"#),
        None,
    )
    .unwrap();
    assert_eq!(s.project().audio().unwrap().strips[1].output, None);
    s.apply(cmd(r#"{"op": "removeAudioBus", "id": "dialogue"}"#), None)
        .unwrap();
    let plan = s.project().audio().unwrap();
    assert_eq!(strip_ids(&s), ["dx", "boom", "music", "stems", "verb"]);
    assert_eq!(
        plan.strips[0].output,
        Some(3),
        "dx now feeds the removed bus's output"
    );
    s.apply(
        cmd(r#"{"op": "removeAudioSend", "stripId": "dx", "busId": "verb"}"#),
        None,
    )
    .unwrap();
    assert!(s.project().audio().unwrap().strips[0].sends.is_empty());

    let reloaded = Session::from_json(&json(&s), 1).unwrap();
    assert_eq!(strip_ids(&reloaded), strip_ids(&s));
    while s.undo(None).is_ok() {}
    assert_eq!(json(&s), bare);
    while s.redo(None).is_ok() {}
    assert_eq!(strip_ids(&s), ["dx", "boom", "music", "stems", "verb"]);
}

#[test]
fn automation_lanes_are_set_and_recorded_with_touch_semantics() {
    let mut s = session();
    s.apply(
        cmd(
            r#"{"op": "setAutomation", "stripId": "music", "lane": "volume", "keyframes": [
            {"frame": 0, "value": -6}, {"frame": 90, "value": -6}, {"frame": 45, "value": 40}]}"#,
        ),
        None,
    )
    .unwrap();
    let lane = s.project().audio().unwrap().strips[2].volume_lane.clone();
    let frames: Vec<f64> = lane.iter().map(|k| k.frame).collect();
    assert_eq!(frames, [0.0, 45.0, 90.0], "sorted");
    assert_eq!(
        lane[1].value.as_scalar(),
        Some(12.0),
        "clamped to the fader's top"
    );

    for easing in ["ease-in", "ease-in-out", "spring"] {
        let eased = format!(
            r#"{{"op": "setAutomation", "stripId": "music", "lane": "volume", "keyframes": [
            {{"frame": 0, "value": -6, "easing": "{easing}"}}, {{"frame": 30, "value": 0}}]}}"#
        );
        assert!(
            s.apply(cmd(&eased), None).is_err(),
            "lanes refuse the {easing} easing the overlay cannot draw"
        );
    }
    s.apply(
        cmd(
            r#"{"op": "setAutomation", "stripId": "boom", "lane": "volume", "keyframes": [
            {"frame": 0, "value": -6, "easing": "hold"}, {"frame": 30, "value": 0}]}"#,
        ),
        None,
    )
    .unwrap();
    let held = s.project().audio().unwrap().strips[1].volume_lane.clone();
    assert_eq!(editor_core::keyframes::interpolate(&held, 29.0, 0.0), -6.0);
    s.undo(None).unwrap();

    // A recorded pass from frame 30 to 60 holding -20 dB: the lane returns to -6 dB around it.
    let points: Vec<[f64; 2]> = (30..=60).map(|f| [f as f64, -20.0]).collect();
    let record = serde_json::json!({
        "op": "recordAutomation", "stripId": "music", "lane": "volume", "points": points,
        "guardFrames": 3
    });
    let delta = s.apply(cmd(&record.to_string()), None).unwrap();
    assert_eq!(delta.affected_frame_ranges, [(30, 60)]);
    let lane = s.project().audio().unwrap().strips[2].volume_lane.clone();
    let at = |f: f64| editor_core::keyframes::interpolate(&lane, f, 0.0);
    assert_eq!(at(45.0), -20.0);
    assert!(
        (at(10.0) - (-6.0 + 18.0 * 10.0 / 45.0)).abs() < 1e-9,
        "untouched before the guard"
    );
    let frames: Vec<f64> = lane.iter().map(|k| k.frame).collect();
    assert_eq!(
        lane.iter()
            .filter(|k| (30.0..=60.0).contains(&k.frame))
            .count(),
        2,
        "thinned: {frames:?}"
    );

    // A pan pass on a strip with no lane holds the static pan outside the pass.
    s.apply(
        cmd(r#"{"op": "recordAutomation", "stripId": "boom", "lane": "pan", "points": [[10, 1], [20, -1]]}"#),
        None,
    )
    .unwrap();
    let pan = s.project().audio().unwrap().strips[1].pan_lane.clone();
    assert_eq!(editor_core::keyframes::interpolate(&pan, 0.0, 9.0), 0.0);
    assert!(
        s.apply(cmd(r#"{"op": "recordAutomation", "stripId": "boom", "lane": "pan", "points": [[10, 1], [5, 0]]}"#), None)
            .is_err(),
        "frames must not go back"
    );
    s.undo(None).unwrap();
    assert!(s.project().audio().unwrap().strips[1].pan_lane.is_empty());
    s.undo(None).unwrap();
    s.undo(None).unwrap();
    assert!(
        s.project().audio().unwrap().strips[2]
            .volume_lane
            .is_empty()
    );
}

#[test]
fn a_four_channel_clip_maps_onto_dialogue_and_boom_tracks() {
    let mut s = session();
    let bare = json(&s);
    s.apply(
        cmd(r#"{"op": "mapClipChannels", "itemId": "cam", "targets": [
            {"channels": [0], "trackId": "dx"},
            {"channels": [1], "trackId": "boom", "newItemId": "cam-boom"},
            {"channels": [2, 3], "trackId": "ambience", "newItemId": "cam-amb"}]}"#),
        None,
    )
    .unwrap();
    let plan = s.project().audio().unwrap();
    let clip = |id: &str| plan.clips.iter().find(|c| c.id == id).unwrap();
    assert_eq!(clip("cam").channel_map, Some(vec![0]));
    assert_eq!(clip("cam-boom").channel_map, Some(vec![1]));
    assert_eq!(clip("cam-amb").channel_map, Some(vec![2, 3]));
    assert_eq!(
        plan.strips[clip("cam-amb").strip].id,
        "ambience",
        "a new track was made"
    );
    assert_eq!(
        clip("cam-boom").source_start,
        12,
        "copies keep the source position"
    );
    assert_eq!(
        clip("cam-boom").volume_keyframes.len(),
        2,
        "and the clip's volume lane"
    );
    assert_eq!(clip("cam-boom").from, clip("cam").from);

    for bad in [
        r#"{"op": "mapClipChannels", "itemId": "cam", "targets": [{"channels": [0, 1, 2], "trackId": "dx"}]}"#,
        r#"{"op": "mapClipChannels", "itemId": "cam", "targets": [{"channels": [64], "trackId": "dx"}]}"#,
        r#"{"op": "mapClipChannels", "itemId": "cam", "targets": [{"channels": [0], "trackId": "dx"}, {"channels": [1], "trackId": "boom"}]}"#,
        r#"{"op": "mapClipChannels", "itemId": "cam", "targets": [{"channels": [0], "trackId": "dx"}, {"channels": [1], "trackId": "boom", "newItemId": "vid"}]}"#,
    ] {
        let before = json(&s);
        assert!(s.apply(cmd(bad), None).is_err(), "{bad}");
        assert_eq!(json(&s), before, "a refused mapping changes nothing");
    }
    let reloaded = Session::from_json(&json(&s), 1).unwrap();
    let ids = |p: &editor_core::audio::AudioPlan| -> Vec<String> {
        // The video clip's `src` is not part of the engine's document (the UI's copy carries it).
        let mut v: Vec<String> = p
            .clips
            .iter()
            .filter(|c| c.id.starts_with("cam"))
            .map(|c| format!("{}:{:?}", c.id, c.channel_map))
            .collect();
        v.sort();
        v
    };
    assert_eq!(
        ids(&reloaded.project().audio().unwrap()),
        ids(&plan),
        "{}",
        json(&s)
    );
    s.undo(None).unwrap();
    assert_eq!(json(&s), bare);
}

#[test]
fn a_video_clip_hands_its_channels_to_new_audio_clips_and_falls_silent() {
    let mut s = session();
    let before = s.project().audio().unwrap();
    assert!(
        before.clips.iter().any(|c| c.id == "vid"),
        "the video speaks"
    );
    s.apply(
        cmd(r#"{"op": "mapClipChannels", "itemId": "vid", "targets": [
            {"channels": [0, 1], "trackId": "music", "newItemId": "vid-a"}]}"#),
        None,
    )
    .unwrap();
    let plan = s.project().audio().unwrap();
    assert!(
        !plan.clips.iter().any(|c| c.id == "vid"),
        "embedded audio muted"
    );
    let a = plan.clips.iter().find(|c| c.id == "vid-a").unwrap();
    assert_eq!(
        (a.media_id.as_str(), a.channel_map.clone()),
        ("mv", Some(vec![0, 1]))
    );
    s.undo(None).unwrap();
    assert!(
        s.project()
            .audio()
            .unwrap()
            .clips
            .iter()
            .any(|c| c.id == "vid")
    );
}

#[test]
fn removing_a_track_and_undoing_keeps_its_routing() {
    let mut s = session();
    s.apply(cmd(r#"{"op": "addAudioBus", "id": "b"}"#), None)
        .unwrap();
    s.apply(cmd(r#"{"op": "addTrack", "id": "spare", "order": 9, "visible": true, "solo": false, "muted": false, "volume": 0}"#), None)
        .unwrap();
    s.apply(
        cmd(r#"{"op": "updateMixerStrip", "stripId": "spare", "outputBusId": "b", "pan": 0.75}"#),
        None,
    )
    .unwrap();
    s.apply(cmd(r#"{"op": "removeTrack", "id": "spare"}"#), None)
        .unwrap();
    s.undo(None).unwrap();
    let plan = s.project().audio().unwrap();
    let spare = plan.strips.iter().find(|x| x.id == "spare").unwrap();
    assert_eq!(spare.pan, 0.75);
    assert!(spare.output.is_some());
}

#[test]
fn a_document_patch_cannot_undo_mixer_state_it_does_not_carry_or_carries_stale() {
    let mut s = session();
    for c in [
        r#"{"op": "addAudioBus", "id": "dialogue"}"#,
        r#"{"op": "updateMixerStrip", "stripId": "dx", "outputBusId": "dialogue", "pan": -0.4}"#,
        r#"{"op": "setAudioSend", "stripId": "dx", "busId": "dialogue", "levelDb": -9, "preFader": true}"#,
        r#"{"op": "recordAutomation", "stripId": "dx", "lane": "volume", "points": [[0, -6], [10, -3], [20, 0]]}"#,
    ] {
        s.apply(cmd(c), None).unwrap();
    }
    let doc = |s: &Session| -> serde_json::Value { serde_json::from_str(&json(s)).unwrap() };
    let mix = |d: &serde_json::Value| -> Vec<serde_json::Value> {
        ["pan", "outputBusId", "sends", "automation"]
            .iter()
            .map(|k| d["timeline"]["tracks"][0][*k].clone())
            .collect()
    };
    let start = doc(&s);
    let before = mix(&start);
    assert!(before.iter().all(|v| !v.is_null()), "{before:?}");
    let track = start["timeline"]["tracks"][0].clone();

    // The UI's track object without the mixer keys, then with older values, as a whole-list `set` and as
    // an `upsert`: the routing, sends and automation stay.
    let mut bare = track.clone();
    for k in ["pan", "outputBusId", "sends", "automation"] {
        bare.as_object_mut().unwrap().remove(k);
    }
    let mut stale = track.clone();
    stale["pan"] = serde_json::json!(0.9);
    stale["outputBusId"] = serde_json::json!("nowhere");
    stale.as_object_mut().unwrap().remove("automation");
    for (name, t) in [("bare", &bare), ("stale", &stale)] {
        let tracks: Vec<serde_json::Value> = start["timeline"]["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| {
                if x["id"] == t["id"] {
                    t.clone()
                } else {
                    x.clone()
                }
            })
            .collect();
        for ops in [
            serde_json::json!([{ "op": "set", "key": "tracks", "value": tracks }]),
            serde_json::json!([{ "op": "upsert", "in": "tracks", "value": t }]),
        ] {
            let patch = serde_json::json!({
                "op": "applyJsonPatch",
                "patch_json": serde_json::json!({ "ops": ops }).to_string(),
            });
            s.apply(cmd(&patch.to_string()), None).unwrap();
            assert_eq!(mix(&doc(&s)), before, "{name}: {ops}");
        }
    }
}
