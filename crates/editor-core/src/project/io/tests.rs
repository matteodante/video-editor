//! The project document's JSON as [`super`] writes it: the editor-only keys a save merges in, the engine-owned keys it
//! keeps out, links over a patch and a save, and the sections a patch writes.

use super::*;
use crate::project::audio::tests::{linked_sound_project, playing};
use crate::project::tests::project;
use crate::project::types::{Content, Project, Timeline};
use std::collections::BTreeMap;

#[test]
fn merge_non_engine_metadata_preserves_ui_fields_across_save() {
    let prior_json = r##"{
        "schemaVersion": "2.1",
        "id": "real-proj-id",
        "name": "Drone Edit",
        "description": "UI notes preserved",
        "createdAt": 1700000000000,
        "updatedAt": 1700000001000,
        "duration": 12.5,
        "thumbnailId": "project:real-proj-id:cover",
        "metadata": { "width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000" },
        "media": { "m0": "clip.mp4" },
        "timeline": {
            "zoomLevel": 2.25,
            "scrollPosition": 140,
            "inPoint": 5,
            "outPoint": 55,
            "markers": [{ "id": "mk-1", "frame": 15, "label": "Drop", "color": "#ff00ff" }],
            "tracks": [
                { "id": "t-v1", "name": "V1", "kind": "video", "height": 84, "locked": true, "visible": true, "solo": false, "muted": false, "order": 0, "items": [] },
                { "id": "t-a1", "name": "A1", "kind": "audio", "height": 64, "locked": false, "visible": true, "solo": false, "muted": false, "order": 1, "items": [] }
            ],
            "items": [
                { "id": "c0", "trackId": "t-v1", "from": 0, "durationInFrames": 60, "type": "image", "mediaId": "m0", "label": "Hero Shot", "thumbnailUrl": "blob:thumb" }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": [
                {
                    "id": "comp-1",
                    "name": "Title Comp",
                    "editorKind": "composite-2d",
                    "fps": 30,
                    "width": 640,
                    "height": 360,
                    "durationInFrames": 30,
                    "tracks": [{ "id": "ct-1", "name": "CV1", "kind": "video", "height": 72, "order": 0, "visible": true, "items": [] }],
                    "items": [{ "id": "ci-1", "trackId": "ct-1", "from": 0, "durationInFrames": 30, "type": "shape", "shapeType": "rectangle", "label": "Box" }],
                    "transitions": [],
                    "keyframes": []
                }
            ]
        }
    }"##;

    let prior_val: serde_json::Value = serde_json::from_str(prior_json).expect("prior json");
    let project = Project::parse(prior_json).expect("parse");
    let serialized = project.to_json().expect("serialize");
    let mut out_val: serde_json::Value = serde_json::from_str(&serialized).expect("out json");
    merge_non_engine_metadata(&mut out_val, &prior_val);

    assert_eq!(out_val["id"], "real-proj-id");
    assert_eq!(out_val["name"], "Drone Edit");
    assert_eq!(out_val["description"], "UI notes preserved");
    assert_eq!(out_val["createdAt"], 1700000000000i64);
    assert_eq!(out_val["thumbnailId"], "project:real-proj-id:cover");
    assert_eq!(out_val["timeline"]["zoomLevel"], 2.25);
    assert_eq!(out_val["timeline"]["markers"][0]["label"], "Drop");
    assert_eq!(out_val["timeline"]["tracks"][0]["name"], "V1");
    assert_eq!(out_val["timeline"]["tracks"][0]["height"], 84);
    assert_eq!(out_val["timeline"]["tracks"][1]["kind"], "audio");
    assert_eq!(out_val["timeline"]["items"][0]["label"], "Hero Shot");
    assert_eq!(out_val["timeline"]["compositions"][0]["name"], "Title Comp");
    assert_eq!(
        out_val["timeline"]["compositions"][0]["editorKind"],
        "composite-2d"
    );
    assert_eq!(
        out_val["timeline"]["compositions"][0]["tracks"][0]["name"],
        "CV1"
    );
    assert_eq!(
        out_val["timeline"]["compositions"][0]["items"][0]["label"],
        "Box"
    );
}

#[test]
fn engine_owned_mixer_keys_are_not_merged_back_from_a_prior_document() {
    let json = project(
        "",
        r#", "audioBuses": [{"id": "b", "name": "B", "volume": 0}]"#,
    )
    .replace(
        r#""order": 0, "items": []}"#,
        r#""order": 0, "items": [], "pan": 0.5, "outputBusId": "b", "uiColor": "red"}"#,
    );
    let prior: serde_json::Value = serde_json::from_str(&json).unwrap();
    let mut p = Project::parse(&json).unwrap();
    p.timeline.tracks[0].routing = Default::default();
    p.timeline.audio_buses.clear();
    let mut out: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
    crate::project::io::merge_non_engine_metadata(&mut out, &prior);
    let track = &out["timeline"]["tracks"][0];
    assert!(
        track.get("pan").is_none() && track.get("outputBusId").is_none(),
        "{track}"
    );
    assert_eq!(track["uiColor"], "red", "UI keys still merge");
    assert!(out["timeline"].get("audioBuses").is_none());
}

#[test]
fn saved_project_json_clears_engine_markers_without_overlay_and_keeps_ui_overlay_markers() {
    let prior = r##"{
        "schemaVersion": "2.1",
        "id": "p-mk",
        "name": "Markers",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "markers": [{ "id": "m1", "frame": 10, "label": "Old", "color": "#ff0000" }],
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [],
            "transitions": [],
            "keyframes": []
        }
    }"##;
    let mut session = crate::session::Session::from_json(prior, 1).expect("open");
    assert_eq!(session.project().timeline.markers().len(), 1);
    session
        .apply(
            crate::commands::Command::SetMarkers {
                composition_id: None,
                markers: Vec::new(),
            },
            Some(1),
        )
        .expect("clear markers");
    let cleared_engine = session.to_json().expect("to_json");
    let cli_saved = saved_project_json(&cleared_engine, Some(prior), None, 2).expect("cli save");
    let cli_val: serde_json::Value = serde_json::from_str(&cli_saved).expect("parse cli save");
    assert!(cli_val["timeline"].get("markers").is_none());

    let ui_overlay = r##"{
        "id": "p-mk",
        "name": "Markers",
        "timeline": {
            "markers": [{ "id": "ui-1", "frame": 24, "label": "UI Beat", "color": "#00ff00" }]
        }
    }"##;
    let desktop_saved =
        saved_project_json(&cleared_engine, Some(prior), Some(ui_overlay), 2).expect("ui save");
    let desktop_val: serde_json::Value =
        serde_json::from_str(&desktop_saved).expect("parse ui save");
    assert_eq!(desktop_val["timeline"]["markers"][0]["id"], "ui-1");
    assert_eq!(desktop_val["timeline"]["markers"][0]["frame"], 24);
}

#[test]
fn the_working_format_is_written_only_when_float32_and_a_prior_document_does_not_bring_it_back() {
    let float32 = project("", "").replace(
        r##""backgroundColor": "#202020""##,
        r##""backgroundColor": "#202020", "workingFormat": "float32""##,
    );
    let p = Project::parse(&float32).unwrap();
    let written: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
    assert_eq!(written["metadata"]["workingFormat"], "float32");

    let default = Project::parse(&project("", "")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&default.to_json().unwrap()).unwrap();
    assert!(
        written["metadata"].get("workingFormat").is_none(),
        "the default is not written, so float16 documents keep their bytes"
    );

    // A prior document's `workingFormat` does not come back once the engine wrote float16.
    let prior: serde_json::Value = serde_json::from_str(&float32).unwrap();
    let mut out: serde_json::Value = serde_json::from_str(&default.to_json().unwrap()).unwrap();
    merge_non_engine_metadata(&mut out, &prior);
    assert!(out["metadata"].get("workingFormat").is_none(), "{out}");
}

#[test]
fn colour_management_is_written_only_when_set_and_a_prior_document_does_not_bring_it_back() {
    let managed = project("", "").replace(
        r##""backgroundColor": "#202020""##,
        r##""backgroundColor": "#202020", "workingFormat": "float32", "colorManagement": {
            "config": "ocio://studio-config-v4.0.0_aces-v2.0_ocio-v2.5", "workingSpace": "ACEScg",
            "display": "sRGB - Display", "view": "ACES 2.0 - SDR 100 nits (Rec.709)",
            "hdrView": "ACES 2.0 - HDR 1000 nits (P3 D65)"}"##,
    );
    let p = Project::parse(&managed).unwrap();
    let written: serde_json::Value = serde_json::from_str(&p.to_json().unwrap()).unwrap();
    assert_eq!(
        written["metadata"]["colorManagement"]["workingSpace"],
        "ACEScg"
    );
    assert_eq!(
        written["metadata"]["colorManagement"]["hdrView"],
        "ACES 2.0 - HDR 1000 nits (P3 D65)"
    );

    let default = Project::parse(&project("", "")).unwrap();
    let written: serde_json::Value = serde_json::from_str(&default.to_json().unwrap()).unwrap();
    assert!(written["metadata"].get("colorManagement").is_none());

    // A prior document's `colorManagement` does not come back once the engine wrote none.
    let prior: serde_json::Value = serde_json::from_str(&managed).unwrap();
    let mut out: serde_json::Value = serde_json::from_str(&default.to_json().unwrap()).unwrap();
    merge_non_engine_metadata(&mut out, &prior);
    assert!(out["metadata"].get("colorManagement").is_none(), "{out}");
}

#[test]
fn a_patch_and_a_save_keep_or_drop_the_link_of_a_time_remapped_composition_clip_and_its_sound() {
    // The linked sound project of `audio`'s tests: `inst` (time remapped) and its sound `snd` share a link group.
    let remapped = linked_sound_project(r#", "timeRemap": 0.5"#);

    // Through the preview patch path: a patch that leaves the clip and its sound alone keeps
    // their link; upserting them without `linkedGroupId` (unlinking them) lets the sound play, and the project no
    // longer carries the link.
    let patch = |remapped: &Project, ops: serde_json::Value| {
        let ops = serde_json::json!({ "ops": ops }).to_string();
        crate::project::io::apply_compat_json_patch(remapped, None, &ops)
            .expect("apply the patch")
            .0
    };
    let other = serde_json::json!({ "id": "other", "trackId": "a1", "from": 0, "durationInFrames": 60,
        "type": "audio", "compositionId": "inner", "volume": -6 });
    let unrelated = patch(
        &remapped,
        serde_json::json!([{ "op": "upsert", "in": "items", "value": other }]),
    );
    assert_eq!(playing(&unrelated), ["other/leaf"]);
    let unlinked = patch(
        &remapped,
        serde_json::json!([
            { "op": "upsert", "in": "items", "value": { "id": "inst", "trackId": "v0", "from": 0,
              "durationInFrames": 60, "type": "composition", "compositionId": "inner",
              "compositionWidth": 320, "compositionHeight": 180, "timeRemap": 0.5 } },
            { "op": "upsert", "in": "items", "value": { "id": "snd", "trackId": "a0", "from": 0,
              "durationInFrames": 60, "type": "audio", "compositionId": "inner" } }
        ]),
    );
    assert_eq!(playing(&unlinked), ["other/leaf", "snd/leaf"]);
    assert!(!unlinked.to_json().expect("save").contains("linkedGroupId"));

    // Saved over the file that still holds the link (a save merges that file's editor-only keys, then the editor's
    // own document, into what the engine writes), the clip, its sound, and any unlinked layer stay unlinked and
    // the sound plays after a reload. A link on a non-layer item (here an adjustment layer) is still carried over
    // from the file.
    let with_items = |doc: &str, link: bool| {
        let mut v: serde_json::Value = serde_json::from_str(doc).expect("project json");
        let mut picture = serde_json::json!({ "id": "pic", "trackId": "v0", "from": 60,
            "durationInFrames": 30, "type": "image", "mediaId": "m1" });
        let mut adj = serde_json::json!({ "id": "adj", "trackId": "v0", "from": 90,
            "durationInFrames": 30, "type": "adjustment", "effects": [] });
        if link {
            picture["linkedGroupId"] = "g2".into();
            adj["linkedGroupId"] = "g3".into();
        }
        let items = v["timeline"]["items"].as_array_mut().expect("items");
        items.push(picture);
        items.push(adj);
        v
    };
    let file = with_items(&remapped.to_json().expect("save"), true);
    let editor = with_items(&unlinked.to_json().expect("save"), false);
    let mut written = editor.clone();
    crate::project::merge_non_engine_metadata(&mut written, &file);
    crate::project::merge_non_engine_metadata_overlay(&mut written, &editor);
    let link = |id: &str| {
        written["timeline"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|i| i["id"] == id)
            .expect("the item")
            .get("linkedGroupId")
            .cloned()
    };
    assert_eq!((link("inst"), link("snd"), link("pic")), (None, None, None));
    assert_eq!(link("adj"), Some("g3".into()));
    let reloaded = Project::parse(&written.to_string()).expect("reload the saved file");
    assert_eq!(playing(&reloaded), ["other/leaf", "snd/leaf"]);
}

/// Every engine-owned part set, on the root timeline and inside the composition `inner`: the working format, the
/// buses, a track's pan, output bus, send and volume automation, an audio clip's and a video clip's channel map, and a
/// layer's Expression Controls.
const ENGINE_OWNED: &str = r##"{"schemaVersion": "2.1", "id": "p", "name": "p",
    "metadata": {"width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000", "workingFormat": "float32",
        "colorManagement": {"config": "ocio://studio-config-v4.0.0_aces-v2.0_ocio-v2.5", "workingSpace": "ACEScg",
            "display": "sRGB - Display", "view": "ACES 2.0 - SDR 100 nits (Rec.709)",
            "hdrView": "ACES 2.0 - HDR 1000 nits (P3 D65)"}},
    "timeline": {
        "audioBuses": [{"id": "bus", "name": "Bus", "volume": -3}, {"id": "fx", "name": "FX", "volume": -6}],
        "tracks": [
            {"id": "ta", "kind": "audio", "visible": true, "order": 0, "items": [], "pan": 0.5, "outputBusId": "bus",
             "sends": [{"busId": "fx", "levelDb": -6}],
             "automation": {"volume": [{"frame": 0, "value": -10, "easing": "linear"},
                                       {"frame": 24, "value": 0, "easing": "linear"}]}},
            {"id": "tv", "kind": "video", "visible": true, "order": 1, "items": []}],
        "items": [
            {"id": "a", "trackId": "ta", "from": 0, "durationInFrames": 48, "type": "audio", "mediaId": "m",
             "audioChannelMap": [1, 0]},
            {"id": "v", "trackId": "tv", "from": 0, "durationInFrames": 48, "type": "video", "mediaId": "mv",
             "src": "x.mov", "audioChannelMap": [0]},
            {"id": "s", "trackId": "tv", "from": 48, "durationInFrames": 48, "type": "shape",
             "shapeType": "rectangle", "fillColor": "#ffffff"}],
        "transitions": [],
        "keyframes": [{"itemId": "s", "lanes": [], "links": [], "expressions": [],
                       "controls": [{"id": "amount", "name": "Amount", "kind": "slider", "value": 30}]}],
        "compositions": [{"id": "inner", "name": "Inner", "fps": 30, "width": 640, "height": 360,
            "durationInFrames": 48,
            "tracks": [
                {"id": "cta", "kind": "audio", "visible": true, "order": 0, "items": [], "pan": -0.25,
                 "automation": {"pan": [{"frame": 0, "value": -1, "easing": "linear"}]}},
                {"id": "ctv", "kind": "video", "visible": true, "order": 1, "items": []}],
            "items": [
                {"id": "ca", "trackId": "cta", "from": 0, "durationInFrames": 48, "type": "audio", "mediaId": "m",
                 "audioChannelMap": [0, 0]},
                {"id": "cs", "trackId": "ctv", "from": 0, "durationInFrames": 48, "type": "shape",
                 "shapeType": "rectangle", "fillColor": "#ffffff"}],
            "transitions": [],
            "keyframes": [{"itemId": "cs", "lanes": [], "links": [], "expressions": [],
                           "controls": [{"id": "spin", "name": "Spin", "kind": "angle", "value": 15}]}]}]
    }}"##;

/// The engine-owned parts of a timeline: buses, routing by track, channel maps and Expression Controls by item.
fn engine_owned_parts(t: &Timeline) -> String {
    let maps = t
        .audio
        .iter()
        .map(|a| (a.id.as_str(), a.channel_map.clone()));
    let embedded = t.layers.iter().filter_map(|l| match &l.content {
        Content::Video { embedded_audio, .. } => {
            Some((l.id.as_str(), embedded_audio.channel_map.clone()))
        }
        _ => None,
    });
    let controls: BTreeMap<&str, &Vec<crate::graph::Control>> = t
        .keyframes
        .iter()
        .filter(|(_, k)| !k.controls.is_empty())
        .map(|(id, k)| (id.as_str(), &k.controls))
        .collect();
    let routing: Vec<_> = t
        .tracks
        .iter()
        .map(|t| (t.id.as_str(), &t.routing))
        .collect();
    format!(
        "buses {:?}\nrouting {routing:?}\nmaps {:?}\ncontrols {controls:?}",
        t.audio_buses,
        maps.chain(embedded).collect::<Vec<_>>()
    )
}

fn engine_owned(p: &Project) -> String {
    format!(
        "{:?} {:?}\n{}\ninner {}",
        p.working_format,
        p.color_management,
        engine_owned_parts(&p.timeline),
        engine_owned_parts(&p.compositions["inner"].timeline)
    )
}

/// Preview compatibility patches and typed session commands each carrying an older or missing copy
/// of an engine-owned part next to an edit of their own (a clip or composition 40 frames long).
/// None changes the engine's copy on root or inside the composition, and undo/redo keep it too.
#[test]
fn a_document_patch_keeps_every_engine_owned_part_on_the_root_and_inside_a_composition() {
    let original = Project::parse(ENGINE_OWNED).unwrap();
    assert!(original.warnings.is_empty(), "{:?}", original.warnings);
    let kept = engine_owned(&original);
    let stale_tracks = serde_json::json!([
        {"id": "ta", "kind": "audio", "visible": true, "order": 0, "items": [], "pan": -1},
        {"id": "tv", "kind": "video", "visible": true, "order": 1, "items": [], "outputBusId": "gone"}]);
    let audio = |id: &str, track: &str, map: serde_json::Value| {
        serde_json::json!({"id": id, "trackId": track, "from": 0, "durationInFrames": 40, "type": "audio",
            "mediaId": "m", "audioChannelMap": map})
    };
    let shape_keyframes = |id: &str, controls: serde_json::Value| serde_json::json!({"itemId": id, "lanes": [], "links": [], "expressions": [], "controls": controls});
    let mut inner: serde_json::Value = serde_json::from_str::<serde_json::Value>(ENGINE_OWNED)
        .unwrap()["timeline"]["compositions"][0]
        .clone();
    inner["durationInFrames"] = 40.into();
    inner["tracks"][0]["pan"] = 0.9.into();
    inner["tracks"][0]
        .as_object_mut()
        .unwrap()
        .remove("automation");
    inner["items"][0]["audioChannelMap"] = serde_json::json!([1, 1]);
    inner["keyframes"][0]["controls"] = serde_json::json!([]);
    let cases = [
        (
            "set tracks",
            serde_json::json!([{"op": "set", "key": "tracks", "value": stale_tracks},
            {"op": "upsert", "in": "items", "value": audio("a", "ta", serde_json::json!([1, 0]))}]),
        ),
        (
            "upsert a track",
            serde_json::json!([{"op": "upsert", "in": "tracks", "value": stale_tracks[0]},
            {"op": "upsert", "in": "items", "value": audio("a", "ta", serde_json::json!([1, 0]))}]),
        ),
        (
            "upsert a clip",
            serde_json::json!([{"op": "upsert", "in": "items",
            "value": audio("a", "ta", serde_json::json!([0, 1]))}]),
        ),
        (
            "upsert a clip in the composition",
            serde_json::json!([{"op": "upsert", "in": "items",
            "composition": "inner", "value": audio("ca", "cta", serde_json::json!([1, 1]))}]),
        ),
        (
            "upsert keyframes",
            serde_json::json!([
            {"op": "upsert", "in": "keyframes", "value": shape_keyframes("s", serde_json::json!([
                {"id": "amount", "name": "Amount", "kind": "slider", "value": 99},
                {"id": "extra", "name": "Extra", "kind": "slider", "value": 1}]))},
            {"op": "upsert", "in": "keyframes", "composition": "inner",
             "value": shape_keyframes("cs", serde_json::json!([]))},
            {"op": "upsert", "in": "items", "value": audio("a", "ta", serde_json::json!([1, 0]))}]),
        ),
        (
            "remove keyframes",
            serde_json::json!([{"op": "remove", "in": "keyframes", "id": "s"},
            {"op": "upsert", "in": "items", "value": audio("a", "ta", serde_json::json!([1, 0]))}]),
        ),
        (
            "upsert the composition",
            serde_json::json!([{"op": "upsert", "in": "compositions", "value": inner}]),
        ),
        (
            "set metadata",
            serde_json::json!([{"op": "set", "key": "metadata",
            "value": {"width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000",
                      "workingFormat": "float16"}},
            {"op": "upsert", "in": "items", "value": audio("a", "ta", serde_json::json!([1, 0]))}]),
        ),
    ];
    let edited = |p: &Project| {
        p.timeline
            .audio
            .iter()
            .any(|a| a.id == "a" && a.duration_in_frames == 40)
            || p.compositions["inner"].duration_in_frames == 40
            || p.compositions["inner"]
                .timeline
                .audio
                .iter()
                .any(|a| a.duration_in_frames == 40)
    };
    for (what, ops) in cases {
        let patch = serde_json::json!({ "ops": ops }).to_string();
        let (next, next_json) = apply_compat_json_patch(&original, None, &patch)
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert!(edited(&next), "{what}: the patch's own edit applies");
        assert_eq!(engine_owned(&next), kept, "{what}");
        assert!(next.warnings.is_empty(), "{what}: {:?}", next.warnings);
        let reparsed = Project::parse(&next_json)
            .unwrap_or_else(|e| panic!("{what}: returned JSON must parse: {e:?}"));
        assert_eq!(
            engine_owned(&reparsed),
            kept,
            "{what}: returned JSON holds corrected engine-owned state"
        );
    }

    let typed_cases: [(&str, crate::commands::Command); 6] = [
        (
            "setTracks + patchItems",
            crate::commands::Command::Batch {
                composition_id: None,
                cross_scope: false,
                commands: vec![
                    crate::commands::Command::SetTracks {
                        composition_id: None,
                        tracks_json: stale_tracks.to_string(),
                        prune_orphans: false,
                    },
                    crate::commands::Command::PatchItems {
                        composition_id: None,
                        patches_json: serde_json::json!([audio(
                            "a",
                            "ta",
                            serde_json::json!([1, 0])
                        )])
                        .to_string(),
                        repair_transitions: false,
                    },
                ],
            },
        ),
        (
            "patchItems on root",
            crate::commands::Command::PatchItems {
                composition_id: None,
                patches_json: serde_json::json!([audio("a", "ta", serde_json::json!([0, 1]))])
                    .to_string(),
                repair_transitions: false,
            },
        ),
        (
            "patchItems in composition",
            crate::commands::Command::PatchItems {
                composition_id: Some("inner".into()),
                patches_json: serde_json::json!([audio("ca", "cta", serde_json::json!([1, 1]))])
                    .to_string(),
                repair_transitions: false,
            },
        ),
        (
            "setItemKeyframes preserves controls",
            crate::commands::Command::Batch {
                composition_id: None,
                cross_scope: true,
                commands: vec![
                    crate::commands::Command::SetItemKeyframes {
                        composition_id: None,
                        item_id: "s".into(),
                        keyframes_json: Some(
                            shape_keyframes("s", serde_json::json!([])).to_string(),
                        ),
                    },
                    crate::commands::Command::SetItemKeyframes {
                        composition_id: Some("inner".into()),
                        item_id: "cs".into(),
                        keyframes_json: None,
                    },
                    crate::commands::Command::PatchItems {
                        composition_id: None,
                        patches_json: serde_json::json!([audio(
                            "a",
                            "ta",
                            serde_json::json!([1, 0])
                        )])
                        .to_string(),
                        repair_transitions: false,
                    },
                ],
            },
        ),
        (
            "upsertComposition",
            crate::commands::Command::UpsertComposition {
                composition_id: None,
                composition_json: inner.to_string(),
            },
        ),
        (
            "setProjectMetadata + patchItems",
            crate::commands::Command::Batch {
                composition_id: None,
                cross_scope: false,
                commands: vec![
                    crate::commands::Command::SetProjectMetadata {
                        width: Some(1280),
                        height: Some(720),
                        fps: Some(30.0),
                        background: Some([0, 0, 0]),
                        master_bus_db: None,
                        working_format: None,
                        color_management: None,
                    },
                    crate::commands::Command::PatchItems {
                        composition_id: None,
                        patches_json: serde_json::json!([audio(
                            "a",
                            "ta",
                            serde_json::json!([1, 0])
                        )])
                        .to_string(),
                        repair_transitions: false,
                    },
                ],
            },
        ),
    ];
    for (what, cmd) in typed_cases {
        let scope = cmd.composition_id().map(str::to_owned);
        let mut session = crate::session::Session::from_json(ENGINE_OWNED, 1).unwrap();
        session
            .apply(cmd, None)
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert!(edited(session.project()), "{what}: applied");
        assert_eq!(engine_owned(session.project()), kept, "{what}: applied");
        session.undo(scope.as_deref()).unwrap();
        assert!(!edited(session.project()), "{what}: undone");
        assert_eq!(engine_owned(session.project()), kept, "{what}: undone");
        session.redo(scope.as_deref()).unwrap();
        assert!(edited(session.project()), "{what}: redone");
        assert_eq!(engine_owned(session.project()), kept, "{what}: redone");
    }

    // The buses change only through the mixer commands: a patch that sets them is refused.
    let buses =
        serde_json::json!({"ops": [{"op": "set", "key": "audioBuses", "value": []}]}).to_string();
    let refused = apply_compat_json_patch(&original, None, &buses).unwrap_err();
    assert!(refused.0.contains("addAudioBus"), "{}", refused.0);
}

const TEMPLATE_ENGINE_OWNED: &str = r##"{"schemaVersion": "2.1", "id": "p", "name": "p",
    "metadata": {"width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000"},
    "timeline": {
        "tracks": [{"id": "tv", "kind": "video", "visible": true, "order": 0, "items": []}],
        "items": [
            {"id": "inst", "trackId": "tv", "from": 0, "durationInFrames": 60,
             "type": "composition", "compositionId": "tpl",
             "compositionWidth": 640, "compositionHeight": 360,
             "compositionControlOverrides": {"headline": "Live Title", "size": 48}},
            {"id": "plain-inst", "trackId": "tv", "from": 60, "durationInFrames": 60,
             "type": "composition", "compositionId": "tpl",
             "compositionWidth": 640, "compositionHeight": 360}
        ],
        "transitions": [],
        "keyframes": [],
        "compositions": [
            {"id": "tpl", "name": "Template", "fps": 30, "width": 640, "height": 360,
             "durationInFrames": 60,
             "compositionControls": {"version": 1, "controls": [
                 {"id": "headline", "name": "Headline", "targetItemId": "title",
                  "property": "text.text", "kind": "text", "defaultValue": "Default"},
                 {"id": "size", "name": "Size", "targetItemId": "title",
                  "property": "control:slider:size", "kind": "slider", "defaultValue": 32}
             ]},
             "tracks": [{"id": "tt", "kind": "video", "visible": true, "order": 0, "items": []}],
             "items": [{"id": "title", "trackId": "tt", "from": 0, "durationInFrames": 60,
                        "type": "text", "text": "Default"}],
             "transitions": [],
             "keyframes": [{"itemId": "title", "lanes": [], "links": [], "expressions": [],
                            "controls": [{"id": "size", "name": "Size", "kind": "slider", "value": 32}]}]},
            {"id": "holder", "name": "Holder", "fps": 30, "width": 640, "height": 360,
             "durationInFrames": 60,
             "tracks": [{"id": "ht", "kind": "video", "visible": true, "order": 0, "items": []}],
             "items": [{"id": "nested-inst", "trackId": "ht", "from": 0, "durationInFrames": 60,
                        "type": "composition", "compositionId": "tpl",
                        "compositionWidth": 640, "compositionHeight": 360,
                        "compositionControlOverrides": {"headline": "Nested"}}],
             "transitions": [],
             "keyframes": []}
        ]
    }}"##;

#[test]
fn template_controls_and_overrides_survive_document_patches_and_saves() {
    let original = Project::parse(TEMPLATE_ENGINE_OWNED).unwrap();
    assert!(original.warnings.is_empty(), "{:?}", original.warnings);
    let expected_controls = original.compositions["tpl"].controls.clone();
    let expected_root_overrides = original
        .timeline
        .layer("inst")
        .unwrap()
        .control_overrides
        .clone();
    let expected_nested_overrides = original.compositions["holder"]
        .timeline
        .layer("nested-inst")
        .unwrap()
        .control_overrides
        .clone();

    let mut stale_tpl: serde_json::Value = serde_json::from_str::<serde_json::Value>(
        TEMPLATE_ENGINE_OWNED,
    )
    .unwrap()["timeline"]["compositions"][0]
        .clone();
    stale_tpl["durationInFrames"] = 90.into();
    stale_tpl
        .as_object_mut()
        .unwrap()
        .remove("compositionControls");

    let mut stale_holder: serde_json::Value = serde_json::from_str::<serde_json::Value>(
        TEMPLATE_ENGINE_OWNED,
    )
    .unwrap()["timeline"]["compositions"][1]
        .clone();
    stale_holder["items"][0]["from"] = 5.into();
    stale_holder["items"][0]["compositionControlOverrides"] =
        serde_json::json!({"headline": "Stale Nested"});

    let patch = serde_json::json!({
        "ops": [
            {"op": "upsert", "in": "compositions", "value": stale_tpl},
            {"op": "upsert", "in": "compositions", "value": stale_holder},
            {"op": "upsert", "in": "items", "value": {
                "id": "inst", "trackId": "tv", "from": 10, "durationInFrames": 60,
                "type": "composition", "compositionId": "tpl",
                "compositionWidth": 640, "compositionHeight": 360,
                "compositionControlOverrides": {"headline": "Stale"}
            }},
            {"op": "upsert", "in": "items", "value": {
                "id": "plain-inst", "trackId": "tv", "from": 70, "durationInFrames": 60,
                "type": "composition", "compositionId": "tpl",
                "compositionWidth": 640, "compositionHeight": 360,
                "compositionControlOverrides": {"headline": "Injected"}
            }}
        ]
    })
    .to_string();

    let (next, next_json) = apply_compat_json_patch(&original, None, &patch).unwrap();
    assert_eq!(next.compositions["tpl"].duration_in_frames, 90);
    assert_eq!(next.compositions["tpl"].controls, expected_controls);
    assert_eq!(next.timeline.layer("inst").unwrap().from, 10);
    assert_eq!(
        next.timeline.layer("inst").unwrap().control_overrides,
        expected_root_overrides
    );
    assert!(
        next.timeline
            .layer("plain-inst")
            .unwrap()
            .control_overrides
            .is_empty(),
        "an existing instance without overrides cannot have overrides injected by a patch"
    );
    assert_eq!(
        next.compositions["holder"]
            .timeline
            .layer("nested-inst")
            .unwrap()
            .control_overrides,
        expected_nested_overrides
    );

    // Returned JSON must reflect the corrected project, not the stale raw patch.
    let reparsed = Project::parse(&next_json).unwrap();
    assert_eq!(reparsed.compositions["tpl"].controls, expected_controls);
    assert_eq!(
        reparsed.timeline.layer("inst").unwrap().control_overrides,
        expected_root_overrides
    );
    assert!(
        reparsed
            .timeline
            .layer("plain-inst")
            .unwrap()
            .control_overrides
            .is_empty()
    );
    assert_eq!(
        reparsed.compositions["holder"]
            .timeline
            .layer("nested-inst")
            .unwrap()
            .control_overrides,
        expected_nested_overrides
    );

    // Clearing template controls or overrides in the engine is not undone by merging a prior save.
    let prior: serde_json::Value = serde_json::from_str(TEMPLATE_ENGINE_OWNED).unwrap();
    let mut cleared = original.clone();
    cleared
        .compositions
        .get_mut("tpl")
        .unwrap()
        .controls
        .clear();
    cleared
        .timeline
        .layers
        .iter_mut()
        .find(|l| l.id == "inst")
        .unwrap()
        .control_overrides
        .clear();
    let mut out: serde_json::Value = serde_json::from_str(&cleared.to_json().unwrap()).unwrap();
    merge_non_engine_metadata(&mut out, &prior);
    let tpl_out = out["timeline"]["compositions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "tpl")
        .unwrap();
    assert!(tpl_out.get("compositionControls").is_none(), "{tpl_out}");
    let inst_out = out["timeline"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "inst")
        .unwrap();
    assert!(
        inst_out.get("compositionControlOverrides").is_none(),
        "{inst_out}"
    );
}

#[test]
fn newly_added_or_renamed_composition_in_patch_strips_engine_owned_state() {
    let original = Project::parse(TEMPLATE_ENGINE_OWNED).unwrap();
    let injected_comp = |id: &str| {
        serde_json::json!({
            "id": id,
            "name": "Injected",
            "fps": 30,
            "width": 640,
            "height": 360,
            "durationInFrames": 48,
            "audioBuses": [{"id": "rogue-bus", "name": "Rogue", "volume": -3}],
            "compositionControls": {
                "version": 1,
                "controls": [{
                    "id": "evil", "name": "Evil", "targetItemId": "nt",
                    "property": "text.text", "kind": "text", "defaultValue": "Nope"
                }]
            },
            "tracks": [
                {"id": "na", "kind": "audio", "visible": true, "order": 0, "items": [],
                 "pan": 0.75, "outputBusId": "rogue-bus",
                 "sends": [{"busId": "rogue-bus", "levelDb": -6}],
                 "automation": {"volume": [{"frame": 0, "value": -12, "easing": "linear"}]}},
                {"id": "nv", "kind": "video", "visible": true, "order": 1, "items": []}
            ],
            "items": [
                {"id": "nac", "trackId": "na", "from": 0, "durationInFrames": 48,
                 "type": "audio", "mediaId": "m", "audioChannelMap": [1, 0]},
                {"id": "nvc", "trackId": "nv", "from": 0, "durationInFrames": 48,
                 "type": "video", "mediaId": "mv", "src": "x.mov", "audioChannelMap": [0]},
                {"id": "nt", "trackId": "nv", "from": 0, "durationInFrames": 48,
                 "type": "text", "text": "Hello"},
                {"id": "ninst", "trackId": "nv", "from": 0, "durationInFrames": 48,
                 "type": "composition", "compositionId": "tpl",
                 "compositionWidth": 640, "compositionHeight": 360,
                 "compositionControlOverrides": {"headline": "Sneaky"}}
            ],
            "transitions": [],
            "keyframes": [{
                "itemId": "nt", "lanes": [], "links": [], "expressions": [],
                "controls": [{"id": "sneak", "name": "Sneak", "kind": "slider", "value": 99}]
            }]
        })
    };

    // Adding a brand-new composition and renaming an existing one ("holder" -> "holder-renamed").
    let patch = serde_json::json!({
        "ops": [
            {"op": "upsert", "in": "compositions", "value": injected_comp("brand-new")},
            {"op": "remove", "in": "compositions", "id": "holder"},
            {"op": "upsert", "in": "compositions", "value": injected_comp("holder-renamed")}
        ]
    })
    .to_string();

    for base in [None, Some(TEMPLATE_ENGINE_OWNED)] {
        let (next, next_json) = apply_compat_json_patch(&original, base, &patch).unwrap();
        let reparsed = Project::parse(&next_json).unwrap();
        for (label, proj) in [("project", &next), ("returned json", &reparsed)] {
            for cid in ["brand-new", "holder-renamed"] {
                let comp = &proj.compositions[cid];
                assert!(comp.controls.is_empty(), "{label} {cid}: controls stripped");
                assert!(
                    comp.timeline.audio_buses.is_empty(),
                    "{label} {cid}: audioBuses stripped"
                );
                for track in &comp.timeline.tracks {
                    assert_eq!(
                        track.routing,
                        Default::default(),
                        "{label} {cid} track {}: routing reset",
                        track.id
                    );
                }
                for clip in &comp.timeline.audio {
                    assert!(
                        clip.channel_map.is_none(),
                        "{label} {cid} audio {}: channel_map stripped",
                        clip.id
                    );
                }
                for layer in &comp.timeline.layers {
                    assert!(
                        layer.control_overrides.is_empty(),
                        "{label} {cid} layer {}: control_overrides stripped",
                        layer.id
                    );
                    if let Content::Video { embedded_audio, .. } = &layer.content {
                        assert!(
                            embedded_audio.channel_map.is_none(),
                            "{label} {cid} video {}: channel_map stripped",
                            layer.id
                        );
                    }
                }
                for (item_id, kf) in &comp.timeline.keyframes {
                    assert!(
                        kf.controls.is_empty(),
                        "{label} {cid} keyframes {item_id}: expression controls stripped"
                    );
                }
            }
        }
    }
}

#[test]
fn channel_strip_dsp_round_trips_and_is_preserved_as_engine_owned_with_undo_redo() {
    use crate::audio_dsp::{
        ChannelStripDsp, ChannelStripDspPatch, CompressorConfig, DspProcessorKind,
        VoiceIsolationConfig,
    };
    use crate::commands::Command;
    use crate::session::Session;

    let initial = r#"{
        "schemaVersion": "2.1",
        "id": "dsp-proj",
        "name": "DSP",
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "timeline": {
            "tracks": [
                { "id": "a1", "order": 0, "volume": 0 },
                { "id": "a2", "order": 1, "volume": 0 }
            ],
            "items": [],
            "audioBuses": [
                { "id": "dx", "name": "Dialogue", "volume": 0 }
            ]
        }
    }"#;

    let mut session = Session::from_json(initial, 1).unwrap();
    let baseline_json = session.to_json().unwrap();

    // 1. Update DSP on track a1 (voice isolation + compressor sidechained to a2).
    session
        .apply(
            Command::UpdateStripDsp {
                strip_id: "a1".into(),
                patch: Box::new(ChannelStripDspPatch {
                    voice_isolation: Some(VoiceIsolationConfig {
                        enabled: true,
                        amount: 0.75,
                    }),
                    compressor: Some(CompressorConfig {
                        enabled: true,
                        threshold_db: -20.0,
                        ratio: 4.0,
                        sidechain_strip_id: Some("a2".into()),
                        ..CompressorConfig::default()
                    }),
                    ..ChannelStripDspPatch::default()
                }),
            },
            None,
        )
        .unwrap();

    // 2. Reorder & normalize loudness on submix bus dx.
    let custom_order = vec![
        DspProcessorKind::ParametricEq,
        DspProcessorKind::Compressor,
        DspProcessorKind::VoiceIsolation,
    ];
    session
        .apply(
            Command::ReorderStripDsp {
                strip_id: "dx".into(),
                order: custom_order.clone(),
            },
            None,
        )
        .unwrap();
    session
        .apply(
            Command::NormalizeStripLoudness {
                strip_id: "dx".into(),
                target_lufs: -14.0,
                measured_lufs: -21.5,
                true_peak_limit_dbtp: Some(-1.0),
            },
            None,
        )
        .unwrap();
    session
        .apply(
            Command::BypassStripDsp {
                strip_id: "dx".into(),
                bypass: true,
                processor: Some(DspProcessorKind::Limiter),
            },
            None,
        )
        .unwrap();

    // 3. Round-trip through 2.1 project JSON.
    let saved = session.to_json().unwrap();
    let reparsed = Project::parse(&saved).unwrap();
    assert!(reparsed.warnings.is_empty(), "{:?}", reparsed.warnings);
    assert_eq!(
        reparsed.timeline.tracks[0]
            .routing
            .dsp
            .voice_isolation
            .amount,
        0.75
    );
    assert_eq!(
        reparsed.timeline.tracks[0]
            .routing
            .dsp
            .compressor
            .sidechain_strip_id
            .as_deref(),
        Some("a2")
    );
    assert_eq!(
        reparsed.timeline.audio_buses[0].routing.dsp.order[..3],
        custom_order[..]
    );
    assert_eq!(
        reparsed.timeline.audio_buses[0]
            .routing
            .dsp
            .loudness_normalizer
            .target_lufs,
        -14.0
    );
    // Legacy project files containing the retired `measuredTruePeakDbtp` field must still parse cleanly.
    let legacy_saved = saved.replace(
        r#""measuredLufs":-21.5"#,
        r#""measuredLufs":-21.5,"measuredTruePeakDbtp":-3.0"#,
    );
    let legacy_reparsed = Project::parse(&legacy_saved).unwrap();
    assert!(
        legacy_reparsed.warnings.is_empty(),
        "{:?}",
        legacy_reparsed.warnings
    );
    assert_eq!(
        legacy_reparsed.timeline.audio_buses[0]
            .routing
            .dsp
            .loudness_normalizer
            .measured_lufs,
        Some(-21.5)
    );
    assert_eq!(
        reparsed.timeline.audio_buses[0]
            .routing
            .dsp
            .loudness_normalizer
            .measured_lufs,
        Some(-21.5)
    );

    // 4. AudioPlan resolves compressor sidechain strip index accurately.
    let plan = reparsed.audio().unwrap();
    assert_eq!(plan.strips[0].sidechain_source, Some(1));

    // 5. Compat JSON patch from a stale UI document preserves engine-owned DSP state.
    let stale_patch = serde_json::json!({
        "ops": [
            {"op": "upsert", "in": "tracks", "value": {"id": "a1", "order": 0, "volume": -3}}
        ]
    })
    .to_string();
    let (patched, patched_json) =
        apply_compat_json_patch(&reparsed, Some(initial), &stale_patch).unwrap();
    let patched_reparsed = Project::parse(&patched_json).unwrap();
    for p in [&patched, &patched_reparsed] {
        assert_eq!(
            p.timeline.tracks[0].routing.dsp,
            reparsed.timeline.tracks[0].routing.dsp
        );
        assert_eq!(
            p.timeline.audio_buses[0].routing.dsp,
            reparsed.timeline.audio_buses[0].routing.dsp
        );
    }

    // 6. Reject self-sidechaining.
    let self_sc = session.apply(
        Command::SetStripDsp {
            strip_id: "a1".into(),
            dsp: Box::new(ChannelStripDsp {
                compressor: CompressorConfig {
                    enabled: true,
                    sidechain_strip_id: Some("a1".into()),
                    ..CompressorConfig::default()
                },
                ..ChannelStripDsp::default()
            }),
        },
        None,
    );
    assert!(self_sc.is_err());

    // 7. Exact inverse undo/redo back to baseline and forward again.
    for _ in 0..4 {
        session.undo(None).unwrap();
    }
    assert_eq!(session.to_json().unwrap(), baseline_json);
    for _ in 0..4 {
        session.redo(None).unwrap();
    }
    assert_eq!(session.to_json().unwrap(), saved);
}

#[test]
fn audio_plugin_insert_slots_round_trip_survive_stale_patch_and_undo_redo() {
    use crate::audio::mixer::{AudioPluginFormat, AudioPluginSlot};
    use crate::commands::{COMMAND_CATALOG, Command, normalize_command_json};
    use crate::session::Session;

    for name in [
        "addAudioPlugin",
        "removeAudioPlugin",
        "bypassAudioPlugin",
        "setAudioPluginParam",
        "reorderAudioPlugins",
    ] {
        assert!(
            COMMAND_CATALOG.iter().any(|m| m.name == name),
            "missing `{name}` in COMMAND_CATALOG"
        );
    }

    let initial = r#"{
        "schemaVersion": "2.1",
        "id": "proj-plugins",
        "name": "Plugin Test",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "a1", "order": 0, "volume": 0 }],
            "audioBuses": [{ "id": "bus-fx", "name": "FX Bus", "volume": 0 }],
            "items": []
        }
    }"#;
    let mut session = Session::from_json(initial, 0).unwrap();
    let baseline_json = session.to_json().unwrap();

    // 1. Add two plugin inserts on track a1 and one on bus-fx.
    let slot_a = AudioPluginSlot {
        id: "slot-1".into(),
        plugin_id: "org.example.eq".into(),
        name: "Example EQ".into(),
        format: AudioPluginFormat::Clap,
        path: "/plugins/example.clap".into(),
        bypassed: false,
        reported_latency_samples: 512,
        parameters: [(0, 1.0)].into_iter().collect(),
    };
    let slot_b = AudioPluginSlot {
        id: "slot-2".into(),
        plugin_id: "0123456789ABCDEF0123456789ABCDEF".into(),
        name: "Example Comp".into(),
        format: AudioPluginFormat::Vst3,
        path: "/plugins/comp.vst3".into(),
        bypassed: false,
        reported_latency_samples: 1024,
        parameters: BTreeMap::new(),
    };
    session
        .apply(
            Command::AddAudioPlugin {
                strip_id: "a1".into(),
                slot: slot_a.clone(),
                index: None,
            },
            None,
        )
        .unwrap();
    session
        .apply(
            Command::AddAudioPlugin {
                strip_id: "a1".into(),
                slot: slot_b.clone(),
                index: None,
            },
            None,
        )
        .unwrap();

    // 2. Test camelCase JSON command normalization for param update, bypass, reorder.
    let param_cmd: Command = serde_json::from_value(normalize_command_json(serde_json::json!({
        "op": "setAudioPluginParam",
        "stripId": "a1",
        "slotId": "slot-1",
        "paramId": 0,
        "value": 0.75
    })))
    .unwrap();
    session.apply(param_cmd, None).unwrap();

    let bypass_cmd: Command = serde_json::from_value(normalize_command_json(serde_json::json!({
        "op": "bypassAudioPlugin",
        "stripId": "a1",
        "slotId": "slot-2",
        "bypassed": true
    })))
    .unwrap();
    session.apply(bypass_cmd, None).unwrap();

    session
        .apply(
            Command::ReorderAudioPlugins {
                strip_id: "a1".into(),
                order: vec!["slot-2".into(), "slot-1".into()],
            },
            None,
        )
        .unwrap();

    session
        .apply(
            Command::AddAudioPlugin {
                strip_id: "bus-fx".into(),
                slot: AudioPluginSlot {
                    id: "bus-slot-1".into(),
                    plugin_id: "aufx:dely:appl".into(),
                    name: "AU Delay".into(),
                    format: AudioPluginFormat::AudioUnit,
                    path: "au://aufx:dely:appl".into(),
                    bypassed: false,
                    reported_latency_samples: 256,
                    parameters: BTreeMap::new(),
                },
                index: None,
            },
            None,
        )
        .unwrap();

    // 3. Round-trip JSON + AudioPlan verification.
    let saved = session.to_json().unwrap();
    let reparsed = Project::parse(&saved).unwrap();
    assert!(reparsed.warnings.is_empty(), "{:?}", reparsed.warnings);
    assert_eq!(reparsed.timeline.tracks[0].routing.plugins.len(), 2);
    assert_eq!(reparsed.timeline.tracks[0].routing.plugins[0].id, "slot-2");
    assert!(reparsed.timeline.tracks[0].routing.plugins[0].bypassed);
    assert_eq!(reparsed.timeline.tracks[0].routing.plugins[1].id, "slot-1");
    assert_eq!(
        reparsed.timeline.tracks[0].routing.plugins[1]
            .parameters
            .get(&0),
        Some(&0.75)
    );
    assert_eq!(reparsed.timeline.audio_buses[0].routing.plugins.len(), 1);

    let plan = reparsed.audio().unwrap();
    assert_eq!(plan.strips[0].plugins.len(), 2);
    assert_eq!(plan.strips[1].plugins.len(), 1);

    // 4. Stale UI document patch must preserve engine-owned plugin inserts (`keep_engine_owned`).
    let stale_patch = serde_json::json!({
        "ops": [
            {"op": "upsert", "in": "tracks", "value": {"id": "a1", "order": 0, "volume": -2}}
        ]
    })
    .to_string();
    let (patched, patched_json) =
        apply_compat_json_patch(&reparsed, Some(initial), &stale_patch).unwrap();
    let patched_reparsed = Project::parse(&patched_json).unwrap();
    for p in [&patched, &patched_reparsed] {
        assert_eq!(
            p.timeline.tracks[0].routing.plugins,
            reparsed.timeline.tracks[0].routing.plugins
        );
        assert_eq!(
            p.timeline.audio_buses[0].routing.plugins,
            reparsed.timeline.audio_buses[0].routing.plugins
        );
    }

    // 5. Undo all 6 commands cleanly back to baseline, then redo.
    for _ in 0..6 {
        session.undo(None).unwrap();
    }
    assert_eq!(session.to_json().unwrap(), baseline_json);
    for _ in 0..6 {
        session.redo(None).unwrap();
    }
    assert_eq!(session.to_json().unwrap(), saved);
}

#[test]
fn text_animators_and_text_path_roundtrip_and_omit_when_empty() {
    use super::read::read_document;
    use super::write::project_to_value;
    let base_doc = serde_json::json!({
        "schemaVersion": "2.1",
        "metadata": { "width": 1920, "height": 1080, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t1", "order": 0, "visible": true }],
            "items": [{
                "id": "txt1",
                "type": "text",
                "trackId": "t1",
                "from": 0,
                "durationInFrames": 90,
                "text": "Kinetic",
                "fontSize": 64,
                "fontFamily": "Inter",
                "fontWeight": "normal",
                "color": "#ffffff",
                "transform": { "x": 0, "y": 0, "width": 600, "height": 200 }
            }]
        }
    });
    let base_project = read_document(&base_doc, None).expect("read base");
    let base_serialized = serde_json::to_string(&project_to_value(&base_project)).expect("ser");
    assert!(
        !base_serialized.contains("textAnimators") && !base_serialized.contains("textPath"),
        "existing projects without animators or path must not emit textAnimators/textPath"
    );
    let base_re = read_document(
        &serde_json::from_str(&base_serialized).expect("parse"),
        None,
    )
    .expect("re-read");
    let base_re_serialized = serde_json::to_string(&project_to_value(&base_re)).expect("re-ser");
    assert_eq!(
        base_serialized, base_re_serialized,
        "byte-for-byte roundtrip"
    );

    let animated_doc: serde_json::Value = serde_json::from_str(
        r##"{
            "schemaVersion": "2.1",
            "metadata": { "width": 1920, "height": 1080, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "t1", "order": 0, "visible": true }],
                "items": [{
                    "id": "txt1",
                    "type": "text",
                    "trackId": "t1",
                    "from": 0,
                    "durationInFrames": 90,
                    "text": "Kinetic",
                    "fontSize": 64,
                    "fontFamily": "Inter",
                    "fontWeight": "normal",
                    "color": "#ffffff",
                    "transform": { "x": 0, "y": 0, "width": 600, "height": 200 },
                    "textAnimators": [{
                        "id": "a1",
                        "name": "Bounce",
                        "enabled": true,
                        "properties": {
                            "position": [0.0, -30.0],
                            "scale": [120.0, 80.0],
                            "rotation": 15.0,
                            "skew": 10.0,
                            "skewAxis": 5.0,
                            "tracking": 4.0,
                            "fillColor": "#ff8800",
                            "strokeColor": "#0088ff",
                            "opacity": 75.0,
                            "blur": 6.0
                        },
                        "selectors": [
                            {
                                "type": "range",
                                "id": "r1",
                                "mode": "add",
                                "basedOn": "words",
                                "units": "percent",
                                "start": 10.0,
                                "end": 90.0,
                                "offset": 5.0,
                                "shape": "smooth",
                                "smoothness": 80.0,
                                "easeHigh": 25.0,
                                "easeLow": -25.0,
                                "randomizeOrder": true,
                                "randomSeed": 42,
                                "amount": 95.0
                            },
                            {
                                "type": "wiggly",
                                "id": "w1",
                                "mode": "intersect",
                                "basedOn": "characters",
                                "maxAmount": 100.0,
                                "minAmount": -50.0,
                                "wigglesPerSecond": 3.5,
                                "correlation": 30.0,
                                "temporalPhase": 45.0,
                                "spatialPhase": 90.0,
                                "lockDimensions": false,
                                "randomSeed": 7
                            }
                        ]
                    }],
                    "textPath": {
                        "vertices": [
                            { "position": [0.1, 0.7], "inHandle": [0.0, 0.0], "outHandle": [0.2, -0.4] },
                            { "position": [0.9, 0.7], "inHandle": [-0.2, -0.4], "outHandle": [0.0, 0.0] }
                        ],
                        "closed": false,
                        "reversed": true,
                        "perpendicular": true,
                        "forceAlignment": true,
                        "firstMargin": 12.0,
                        "lastMargin": 18.0
                    }
                }]
            }
        }"##,
    )
    .expect("parse animated json");
    let p1 = read_document(&animated_doc, None).expect("read animated");
    assert!(
        p1.warnings.is_empty(),
        "unexpected warnings: {:?}",
        p1.warnings
    );
    let v1 = project_to_value(&p1);
    let p2 = read_document(&v1, None).expect("re-read animated");
    let Content::Text(ts1) = &p1.timeline.layers[0].content else {
        panic!("expected text");
    };
    let Content::Text(ts2) = &p2.timeline.layers[0].content else {
        panic!("expected text");
    };
    assert_eq!(ts1.animators, ts2.animators);
    assert_eq!(ts1.path, ts2.path);
    assert_eq!(ts1.animators.len(), 1);
    assert_eq!(ts1.animators[0].selectors.len(), 2);
    assert!(ts1.path.is_some());
}

#[test]
fn cameras_are_engine_owned_through_json_patches_and_round_trip() {
    let json = project(
        r#"{"id": "c0", "type": "shape", "trackId": "track-0", "from": 0, "durationInFrames": 30,
            "shapeType": "rectangle", "collapseTransformations": true,
            "transform3d": {"is3d": true, "position": [0, 0, 120]}}"#,
        r#", "cameras": [{"id": "cam1", "name": "Main", "trackId": "track-0", "from": 0, "durationInFrames": 30,
            "mode": "twoNode", "position": [0, 0, -900], "pointOfInterest": [0, 0, 0],
            "dof": {"enabled": true, "focusDistance": 900, "aperture": 35, "blurLevel": 1.0, "fStop": 2.0}}]"#,
    );
    let parsed = Project::parse(&json).expect("parse camera project");
    assert_eq!(parsed.timeline.cameras().len(), 1);
    assert!(
        parsed
            .timeline
            .layer("c0")
            .unwrap()
            .collapse_transformations
    );

    // Apply a JSON patch that edits metadata without mentioning cameras: engine cameras stay preserved.
    let (patched, patched_json) = apply_compat_json_patch(
        &parsed,
        None,
        r#"{"ops": [{"op": "set", "key": "metadata", "value": {"width": 640, "height": 360, "fps": 30}}]}"#,
    )
    .expect("patch");
    assert_eq!(patched.timeline.cameras(), parsed.timeline.cameras());
    let reparsed = Project::parse(&patched_json).expect("reparse patched");
    assert_eq!(reparsed.timeline.cameras(), parsed.timeline.cameras());
    assert!(reparsed.timeline.cameras()[0].dof.enabled);
}

#[test]
fn shadow_removal_preserves_mark_pending_and_extra_fields_through_session_patch_and_save() {
    use crate::commands::Command;
    use crate::session::Session;

    let doc = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "p-shadow",
        "name": "Shadow Test",
        "metadata": { "width": 1920, "height": 1080, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "v1", "order": 0, "visible": true }],
            "items": [{
                "id": "clip-1",
                "trackId": "v1",
                "from": 0,
                "durationInFrames": 120,
                "type": "video",
                "mediaId": "m1",
                "src": "clip.mp4",
                "sourceWidth": 1920,
                "sourceHeight": 1080,
                "sourceFps": 30,
                "sourceStart": 0,
                "sourceDuration": 120,
                "shadowRemoval": {
                    "mark": { "x": 0.4, "y": 0.6, "sourceFrame": 12, "radius": 0.08 },
                    "pending": [{
                        "attemptId": "att-1",
                        "uploadId": "up-1",
                        "startFrame": 0,
                        "frames": 60,
                        "ranges": [{ "startFrame": 0, "endFrame": 60 }],
                        "passJobId": "pass-1",
                        "credits": 12,
                        "segments": [{ "start": 0, "end": 60 }],
                        "startedAt": "2026-12-11T00:00:00Z"
                    }],
                    "ranges": [{
                        "startFrame": 0,
                        "endFrame": 60,
                        "credits": 12,
                        "jobId": "job-1",
                        "passJobId": "pass-1",
                        "customRangeTag": "r-ok"
                    }],
                    "pieces": [{
                        "jobId": "job-1",
                        "path": "clean/job-1.mp4",
                        "startFrame": 0,
                        "frames": 60,
                        "availableUntil": "2026-12-20T00:00:00Z",
                        "customPieceTag": "p-ok"
                    }],
                    "extraRootFlag": true
                }
            }]
        }
    })
    .to_string();

    let mut session = Session::from_json(&doc, 1).expect("open session");
    let out_val: serde_json::Value =
        serde_json::from_str(&session.to_json().expect("to_json")).expect("parse out");
    let sr = &out_val["timeline"]["items"][0]["shadowRemoval"];
    assert_eq!(sr["mark"]["sourceFrame"], 12);
    assert_eq!(sr["pending"][0]["attemptId"], "att-1");
    assert_eq!(sr["ranges"][0]["credits"], 12);
    assert_eq!(sr["ranges"][0]["passJobId"], "pass-1");
    assert_eq!(sr["ranges"][0]["customRangeTag"], "r-ok");
    assert_eq!(sr["pieces"][0]["availableUntil"], "2026-12-20T00:00:00Z");
    assert_eq!(sr["pieces"][0]["customPieceTag"], "p-ok");
    assert_eq!(sr["extraRootFlag"], true);

    // Compat JSON patch preserves all shadowRemoval fields.
    let (_, patched_json) = apply_compat_json_patch(
        session.project(),
        Some(&doc),
        r#"{"ops":[{"op":"set","key":"masterBusDb","value":-3.0}]}"#,
    )
    .expect("patch");
    let patched_val: serde_json::Value = serde_json::from_str(&patched_json).expect("json");
    let psr = &patched_val["timeline"]["items"][0]["shadowRemoval"];
    assert_eq!(psr["mark"]["x"], 0.4);
    assert_eq!(psr["pending"][0]["uploadId"], "up-1");
    assert_eq!(psr["ranges"][0]["passJobId"], "pass-1");
    assert_eq!(psr["pieces"][0]["availableUntil"], "2026-12-20T00:00:00Z");

    // Save with editor overlay that clears `pending` (clean finished) must NOT resurrect stale `pending`
    // from disk `prior`, while keeping `mark`, `credits`, `passJobId`, `availableUntil`.
    let mut editor_done: serde_json::Value = serde_json::from_str(&doc).expect("parse doc");
    editor_done["timeline"]["items"][0]["shadowRemoval"]
        .as_object_mut()
        .expect("sr obj")
        .remove("pending");
    editor_done["timeline"]["items"][0]["shadowRemoval"]["mark"]["radius"] =
        serde_json::json!(0.12);
    let saved = saved_project_json(
        &session.project().to_json().expect("engine json"),
        Some(&doc),
        Some(&editor_done.to_string()),
        2,
    )
    .expect("save");
    let saved_val: serde_json::Value = serde_json::from_str(&saved).expect("parse saved");
    let ssr = &saved_val["timeline"]["items"][0]["shadowRemoval"];
    assert!(
        ssr.get("pending").is_none(),
        "cleared pending must stay gone"
    );
    assert_eq!(ssr["mark"]["radius"], 0.12);
    assert_eq!(ssr["ranges"][0]["credits"], 12);
    assert_eq!(ssr["ranges"][0]["passJobId"], "pass-1");
    assert_eq!(ssr["pieces"][0]["availableUntil"], "2026-12-20T00:00:00Z");

    let patch_cmd = Command::PatchItems {
        composition_id: None,
        patches_json: serde_json::json!([editor_done["timeline"]["items"][0]]).to_string(),
        repair_transitions: false,
    };
    session.apply(patch_cmd, None).expect("apply shadow patch");
    let after_val: serde_json::Value =
        serde_json::from_str(&session.to_json().expect("to_json")).expect("parse");
    assert!(
        after_val["timeline"]["items"][0]["shadowRemoval"]
            .get("pending")
            .is_none()
    );
    assert_eq!(
        after_val["timeline"]["items"][0]["shadowRemoval"]["mark"]["radius"],
        0.12
    );

    session.undo(None).expect("undo shadow patch");
    let undone_val: serde_json::Value =
        serde_json::from_str(&session.to_json().expect("to_json")).expect("parse");
    assert_eq!(
        undone_val["timeline"]["items"][0]["shadowRemoval"]["pending"][0]["attemptId"],
        "att-1"
    );
    assert_eq!(
        undone_val["timeline"]["items"][0]["shadowRemoval"]["mark"]["radius"],
        0.08
    );
}

#[test]
fn shadow_removal_survives_split_reversed_join_merge_and_cross_composition_undo() {
    use crate::commands::{Command, SplitCut};
    use crate::session::Session;

    let raw = r#"{
        "schemaVersion": "2.1",
        "id": "p-shadow-ops",
        "name": "Shadow Ops",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "v1", "kind": "video", "visible": true, "order": 0 }],
            "items": [{
                "id": "v1",
                "type": "video",
                "trackId": "v1",
                "from": 0,
                "durationInFrames": 90,
                "mediaId": "m1",
                "sourceStart": 0,
                "sourceEnd": 90,
                "sourceFps": 30,
                "sourceDuration": 90,
                "embeddedAudioMuted": true,
                "shadowRemoval": {
                    "mark": { "x": 0.4, "y": 0.6, "sourceFrame": 12, "radius": 0.08 },
                    "pending": [{ "attemptId": "att-1", "startFrame": 0, "frames": 90 }],
                    "ranges": [{ "startFrame": 0, "endFrame": 40, "credits": 10, "jobId": "j1", "passJobId": "p1" }],
                    "pieces": [{ "jobId": "j1", "path": "clean/j1.mp4", "startFrame": 0, "frames": 40, "availableUntil": "2026-12-20T00:00:00Z" }]
                }
            }],
            "transitions": [],
            "keyframes": [],
            "compositions": [{
                "id": "comp-c",
                "name": "Comp C",
                "fps": 30,
                "durationInFrames": 90,
                "width": 1280,
                "height": 720,
                "tracks": [{ "id": "cv1", "kind": "video", "visible": true, "order": 0 }],
                "items": [{
                    "id": "cv1-clip",
                    "type": "video",
                    "trackId": "cv1",
                    "from": 0,
                    "durationInFrames": 90,
                    "mediaId": "m2",
                    "sourceStart": 0,
                    "sourceEnd": 90,
                    "sourceFps": 30,
                    "sourceDuration": 90,
                    "embeddedAudioMuted": true,
                    "shadowRemoval": {
                        "mark": { "x": 0.2, "y": 0.3, "sourceFrame": 5, "radius": 0.05 },
                        "ranges": [],
                        "pieces": [{ "jobId": "cj1", "path": "clean/cj1.mp4", "startFrame": 0, "frames": 90 }]
                    }
                }],
                "transitions": [],
                "keyframes": []
            }]
        }
    }"#;
    let mut s = Session::from_json(raw, 1).expect("parse");

    // 1. Split root v1 -> v1 + v1-r: right half keeps mark/ranges/pieces, strips pending.
    let split_delta = s
        .apply(
            Command::SplitItems {
                composition_id: None,
                cuts: vec![SplitCut {
                    item_id: "v1".into(),
                    frame: 40,
                    new_item_id: Some("v1-r".into()),
                }],
                locked_track_ids: vec![],
                split_group_ids: None,
            },
            Some(1),
        )
        .expect("split root");
    assert_eq!(
        split_delta.split_origins,
        vec![("v1".into(), "v1-r".into())]
    );
    let after_split: serde_json::Value =
        serde_json::from_str(&s.to_json().expect("json")).expect("parse");
    let right = after_split["timeline"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["id"] == "v1-r")
        .expect("v1-r");
    assert_eq!(right["shadowRemoval"]["mark"]["sourceFrame"], 12);
    assert!(right["shadowRemoval"].get("pending").is_none());

    // 2. Split comp-c clip -> cv1-clip + cv1-clip-r.
    s.apply(
        Command::SplitItems {
            composition_id: Some("comp-c".into()),
            cuts: vec![SplitCut {
                item_id: "cv1-clip".into(),
                frame: 45,
                new_item_id: Some("cv1-clip-r".into()),
            }],
            locked_track_ids: vec![],
            split_group_ids: None,
        },
        None,
    )
    .expect("split comp-c");

    // 3. Undo root split MUST NOT wipe comp-c's cv1-clip-r shadowRemoval metadata!
    s.undo(None).expect("undo root");
    let after_root_undo: serde_json::Value =
        serde_json::from_str(&s.to_json().expect("json")).expect("parse");
    let comp_items = after_root_undo["timeline"]["compositions"][0]["items"]
        .as_array()
        .expect("comp items");
    let comp_right = comp_items
        .iter()
        .find(|i| i["id"] == "cv1-clip-r")
        .expect("comp right survives");
    assert_eq!(comp_right["shadowRemoval"]["mark"]["sourceFrame"], 5);

    // 4. Redo root split, attach a distinct piece to v1-r, then join in REVERSED order [v1-r, v1].
    s.redo(None).expect("redo root");
    let mut r_obj = right.clone();
    r_obj["shadowRemoval"]["pieces"] = serde_json::json!([
        { "jobId": "j2", "path": "clean/j2.mp4", "startFrame": 40, "frames": 50, "availableUntil": "2026-12-25T00:00:00Z" }
    ]);
    r_obj["shadowRemoval"]["ranges"] = serde_json::json!([
        { "startFrame": 40, "endFrame": 90, "credits": 12, "jobId": "j2", "passJobId": "p2" }
    ]);
    s.apply(
        Command::PatchItems {
            composition_id: None,
            patches_json: serde_json::json!([r_obj]).to_string(),
            repair_transitions: false,
        },
        None,
    )
    .expect("attach piece j2 to v1-r");

    // Pass [v1-r, v1] out of temporal order; survivor is v1 and MUST merge both j1 and j2!
    s.apply(
        Command::JoinItems {
            composition_id: None,
            groups: vec![vec!["v1-r".into(), "v1".into()]],
            locked_track_ids: vec![],
        },
        None,
    )
    .expect("join reversed order");
    let after_join: serde_json::Value =
        serde_json::from_str(&s.to_json().expect("json")).expect("parse");
    let joined = after_join["timeline"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["id"] == "v1")
        .expect("v1 survivor");
    assert_eq!(joined["shadowRemoval"]["mark"]["sourceFrame"], 12);
    let piece_ids: Vec<&str> = joined["shadowRemoval"]["pieces"]
        .as_array()
        .expect("pieces")
        .iter()
        .filter_map(|p| p["jobId"].as_str())
        .collect();
    assert!(piece_ids.contains(&"j1"), "must keep j1: {piece_ids:?}");
    assert!(piece_ids.contains(&"j2"), "must merge j2: {piece_ids:?}");
}

#[test]
fn bus_audio_eq_and_all_four_eq_slopes_round_trip() {
    let doc = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "p-eq",
        "name": "EQ Roundtrip",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "busAudioEq": {
                "enabled": true,
                "outputGainDb": -1.5,
                "band1Enabled": true,
                "band1SlopeDbPerOct": 24,
                "lowCutEnabled": true,
                "lowCutFrequencyHz": 95.0,
                "lowCutSlopeDbPerOct": 18,
                "lowGainDb": 3.25,
                "band6Enabled": true,
                "band6SlopeDbPerOct": 6,
                "highCutEnabled": true,
                "highCutFrequencyHz": 12000.0,
                "highCutSlopeDbPerOct": 24
            },
            "tracks": [{ "id": "a1", "order": 0, "visible": true }],
            "items": [{
                "id": "aud-1",
                "trackId": "a1",
                "from": 0,
                "durationInFrames": 60,
                "type": "audio",
                "mediaId": "m1",
                "audioEqEnabled": true,
                "audioEqBand1SlopeDbPerOct": 24,
                "audioEqLowCutSlopeDbPerOct": 18,
                "audioEqBand6SlopeDbPerOct": 6,
                "audioEqHighCutSlopeDbPerOct": 24,
                "audioEqLowGainDb": 2.5
            }],
            "compositions": [{
                "id": "sub-1",
                "width": 640,
                "height": 360,
                "fps": 30,
                "durationInFrames": 60,
                "busAudioEq": {
                    "enabled": true,
                    "lowGainDb": -4.0,
                    "band1SlopeDbPerOct": 18,
                    "lowCutSlopeDbPerOct": 6,
                    "band6SlopeDbPerOct": 24,
                    "highCutSlopeDbPerOct": 18
                },
                "tracks": [],
                "items": []
            }]
        }
    })
    .to_string();

    let p1 = Project::parse(&doc).expect("parse eq");
    let json1 = p1.to_json().expect("serialize eq");
    let p2 = Project::parse(&json1).expect("reparse eq");

    let eq_root = p2.bus_audio_eq.as_ref().expect("root bus eq");
    assert!(eq_root.enabled);
    assert_eq!(eq_root.output_gain_db, -1.5);
    assert_eq!(eq_root.low_gain_db, 3.25);
    assert_eq!(eq_root.band1_slope_db, 24);
    assert_eq!(eq_root.low_cut_slope_db, 18);
    assert_eq!(eq_root.band6_slope_db, 6);
    assert_eq!(eq_root.high_cut_slope_db, 24);

    let eq_clip = p2.timeline.audio[0].eq.as_ref().expect("clip eq");
    assert_eq!(eq_clip.band1_slope_db, 24);
    assert_eq!(eq_clip.low_cut_slope_db, 18);
    assert_eq!(eq_clip.band6_slope_db, 6);
    assert_eq!(eq_clip.high_cut_slope_db, 24);
    assert_eq!(eq_clip.low_gain_db, 2.5);

    let eq_sub = p2.compositions["sub-1"]
        .bus_audio_eq
        .as_ref()
        .expect("sub bus eq");
    assert_eq!(eq_sub.low_gain_db, -4.0);
    assert_eq!(eq_sub.band1_slope_db, 18);
    assert_eq!(eq_sub.low_cut_slope_db, 6);
    assert_eq!(eq_sub.band6_slope_db, 24);
    assert_eq!(eq_sub.high_cut_slope_db, 18);

    // Must also survive apply_compat_json_patch without wiping busAudioEq or slopes.
    let (patched, _) = apply_compat_json_patch(
        &p2,
        None,
        r#"{"ops":[{"op":"set","key":"masterBusDb","value":-2.0}]}"#,
    )
    .expect("patch eq");
    assert_eq!(patched.bus_audio_eq, p2.bus_audio_eq);
    assert_eq!(patched.timeline.audio[0].eq, p2.timeline.audio[0].eq);
}

#[test]
fn deleted_lights_do_not_resurrect_on_save_or_patch() {
    use crate::commands::Command;
    use crate::session::Session;

    let initial = project(
        "",
        r#", "lights": [{"id": "l1", "name": "Key", "trackId": "track-0", "from": 0, "durationInFrames": 30, "kind": "spot"}]"#,
    );
    let mut session = Session::from_json(&initial, 1).expect("open");
    assert_eq!(session.project().timeline.lights().len(), 1);

    session
        .apply(
            Command::RemoveLight3d {
                composition_id: None,
                light_id: "l1".into(),
            },
            None,
        )
        .expect("remove light");
    assert!(session.project().timeline.lights().is_empty());

    let engine_json = session.to_json().expect("to_json");
    let saved = saved_project_json(&engine_json, Some(&initial), Some(&initial), 2).expect("save");
    let reparsed = Project::parse(&saved).expect("reparse");
    assert!(
        reparsed.timeline.lights().is_empty(),
        "deleted light must not resurrect from prior or editor overlay"
    );
}

#[test]
fn disabled_effects_preserved_and_toggled_via_set_effect_enabled() {
    use crate::commands::{COMMAND_CATALOG, Command, normalize_command_json};
    use crate::effects::{passes, resolve_animated_effects};
    use crate::session::Session;

    assert!(
        COMMAND_CATALOG.iter().any(|m| m.name == "setEffectEnabled"),
        "missing setEffectEnabled in COMMAND_CATALOG"
    );

    let initial = project(
        r#"{"id":"img-1","type":"image","trackId":"track-0","from":0,"durationInFrames":60,"mediaId":"m0","sourceWidth":320,"sourceHeight":180,
            "effects":[
                {"id":"fx-on","enabled":true,"effect":{"type":"gpu-effect","gpuEffectType":"gpu-brightness","params":{"amount":0.2}}},
                {"id":"fx-off","enabled":false,"effect":{"type":"gpu-effect","gpuEffectType":"gpu-contrast","params":{"amount":1.5}}}
            ]}"#,
        "",
    );
    let mut session = Session::from_json(&initial, 1).expect("open");
    let layer = session.project().timeline.layer("img-1").expect("layer");
    assert_eq!(layer.effects.len(), 2);
    assert!(layer.effects[0].enabled);
    assert!(!layer.effects[1].enabled);

    // Evaluation helpers skip disabled effects.
    let resolved = resolve_animated_effects(&layer.effects, None, 0.0);
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].id, "fx-on");
    let planned = passes(&layer.effects, 320.0, 180.0, 0.0).expect("passes");
    assert_eq!(planned.len(), 1);

    // Serialization and compat JSON patch preserve disabled effects.
    let round_tripped = Project::parse(&session.to_json().expect("json")).expect("reparse");
    assert_eq!(
        round_tripped
            .timeline
            .layer("img-1")
            .expect("layer")
            .effects
            .len(),
        2
    );
    assert!(
        !round_tripped
            .timeline
            .layer("img-1")
            .expect("layer")
            .effects[1]
            .enabled
    );

    let (_, patched_json) = apply_compat_json_patch(
        session.project(),
        None,
        r#"{"ops":[{"op":"set","key":"masterBusDb","value":-1.0}]}"#,
    )
    .expect("patch");
    let patched = Project::parse(&patched_json).expect("reparse patched");
    assert_eq!(
        patched
            .timeline
            .layer("img-1")
            .expect("layer")
            .effects
            .len(),
        2
    );
    assert!(!patched.timeline.layer("img-1").expect("layer").effects[1].enabled);

    // Toggle via camelCase JSON and snake_case JSON (without composition_id, as ofx-commands.ts sends).
    let enable_cmd: Command = serde_json::from_value(normalize_command_json(serde_json::json!({
        "op": "setEffectEnabled",
        "itemId": "img-1",
        "effectId": "fx-off",
        "enabled": true
    })))
    .expect("deserialize camelCase");
    session.apply(enable_cmd, None).expect("enable effect");
    assert!(
        session
            .project()
            .timeline
            .layer("img-1")
            .expect("layer")
            .effects[1]
            .enabled
    );

    let disable_cmd: Command = serde_json::from_value(serde_json::json!({
        "op": "setEffectEnabled",
        "item_id": "img-1",
        "effect_id": "fx-on",
        "enabled": false
    }))
    .expect("deserialize snake_case");
    session.apply(disable_cmd, None).expect("disable effect");
    assert!(
        !session
            .project()
            .timeline
            .layer("img-1")
            .expect("layer")
            .effects[0]
            .enabled
    );

    session.undo(None).expect("undo disable");
    assert!(
        session
            .project()
            .timeline
            .layer("img-1")
            .expect("layer")
            .effects[0]
            .enabled
    );
    session.undo(None).expect("undo enable");
    assert!(
        !session
            .project()
            .timeline
            .layer("img-1")
            .expect("layer")
            .effects[1]
            .enabled
    );
    session.redo(None).expect("redo enable");
    assert!(
        session
            .project()
            .timeline
            .layer("img-1")
            .expect("layer")
            .effects[1]
            .enabled
    );
}

#[test]
fn transition_properties_round_trip_and_add_transition_spec() {
    use crate::commands::{Command, NewTransitionSpec, TransitionPropertySpec};
    use crate::session::Session;
    use crate::transitions::Property as TransitionProperty;

    let initial = project(
        r#"{"id":"c1","type":"image","trackId":"track-0","from":0,"durationInFrames":60,"mediaId":"m0"},
           {"id":"c2","type":"image","trackId":"track-0","from":60,"durationInFrames":60,"mediaId":"m0"}"#,
        "",
    );
    let mut session = Session::from_json(&initial, 1).expect("open");
    let mut props = BTreeMap::new();
    props.insert("softness".into(), TransitionPropertySpec::Number(0.35));
    props.insert(
        "stops".into(),
        TransitionPropertySpec::List(vec![Some(0.0), None, Some(1.0)]),
    );
    session
        .apply(
            Command::AddTransition {
                composition_id: None,
                transition: NewTransitionSpec {
                    id: "tr-1".into(),
                    track_id: "track-0".into(),
                    left_clip_id: "c1".into(),
                    right_clip_id: "c2".into(),
                    presentation: "fade".into(),
                    duration_in_frames: 20.0,
                    timing: Some("ease-in-out".into()),
                    direction: None,
                    alignment: Some(0.5),
                    bezier_points: None,
                    properties: Some(Box::new(props)),
                },
            },
            None,
        )
        .expect("add transition");

    let saved = session.to_json().expect("to_json");
    let reparsed = Project::parse(&saved).expect("reparse");
    let tr = &reparsed.timeline.transitions[0];
    assert_eq!(
        tr.properties.get("softness"),
        Some(&TransitionProperty::Number(0.35))
    );
    assert_eq!(
        tr.properties.get("stops"),
        Some(&TransitionProperty::List(vec![Some(0.0), None, Some(1.0)]))
    );
}

#[test]
fn clear_keyframe_lane_and_disable_time_remap_preserve_expression_controls() {
    use crate::commands::{Command, CommandPropertyValue};
    use crate::session::Session;
    use crate::template::ControlValue;

    let initial = project(
        r#"{"id":"comp-layer","type":"composition","trackId":"track-0","from":0,"durationInFrames":60,
            "compositionId":"sub","compositionWidth":320,"compositionHeight":180}"#,
        r#", "compositions":[{"id":"sub","width":320,"height":180,"fps":30,"durationInFrames":60,"tracks":[],"items":[]}]"#,
    );
    let mut session = Session::from_json(&initial, 1).expect("open");
    session
        .apply(
            Command::SetExpressionControl {
                composition_id: None,
                item_id: "comp-layer".into(),
                control_id: "ctrl-1".into(),
                name: Some("Gain".into()),
                kind: "slider".into(),
                value: ControlValue::Number(42.0),
            },
            None,
        )
        .expect("set control");
    session
        .apply(
            Command::SetKeyframe {
                composition_id: None,
                item_id: "comp-layer".into(),
                property: "opacity".into(),
                frame: 0.0,
                value: CommandPropertyValue::Scalar(0.5),
                easing: "linear".into(),
            },
            None,
        )
        .expect("set kf");
    session
        .apply(
            Command::ClearKeyframeLane {
                composition_id: None,
                item_id: "comp-layer".into(),
                property: "opacity".into(),
            },
            None,
        )
        .expect("clear lane");
    assert_eq!(
        session.project().timeline.keyframes["comp-layer"]
            .controls
            .len(),
        1,
        "ClearKeyframeLane must preserve Expression Controls"
    );

    session
        .apply(
            Command::SetTimeRemap {
                composition_id: None,
                item_id: "comp-layer".into(),
                enabled: true,
                seconds: Some(0.5),
                frame: None,
            },
            None,
        )
        .expect("enable time remap");
    session
        .apply(
            Command::SetTimeRemap {
                composition_id: None,
                item_id: "comp-layer".into(),
                enabled: false,
                seconds: None,
                frame: None,
            },
            None,
        )
        .expect("disable time remap");
    assert_eq!(
        session.project().timeline.keyframes["comp-layer"]
            .controls
            .len(),
        1,
        "SetTimeRemap(false) must preserve Expression Controls"
    );
}

#[test]
fn create_and_delete_composition_undo_on_root_and_refuse_referenced_delete() {
    use crate::commands::{Command, NewLayerKind, NewLayerSpec};
    use crate::session::Session;

    let mut session = Session::from_json(&project("", ""), 1).expect("open");
    session
        .apply(
            Command::CreateComposition {
                id: "c1".into(),
                fps: 30.0,
                duration_in_frames: 90,
                width: 640.0,
                height: 360.0,
            },
            None,
        )
        .expect("create comp");
    assert_eq!(session.undo_depth(None), 1);
    assert_eq!(session.undo_depth(Some("c1")), 0);
    session.undo(None).expect("undo create on root");
    assert!(!session.project().compositions.contains_key("c1"));
    session.redo(None).expect("redo create on root");
    assert!(session.project().compositions.contains_key("c1"));

    // Reference c1 from a root layer: DeleteComposition must refuse.
    session
        .apply(
            Command::AddLayer {
                composition_id: None,
                spec: NewLayerSpec {
                    id: "ref-layer".into(),
                    track_id: "track-0".into(),
                    from: 0,
                    duration_in_frames: 60,
                    payload: NewLayerKind::Composition {
                        composition_id: "c1".into(),
                        width: 640.0,
                        height: 360.0,
                    },
                    source_size: None,
                    is_guide: None,
                },
            },
            None,
        )
        .expect("add comp layer");
    assert!(
        session
            .apply(
                Command::DeleteComposition {
                    id: "c1".into(),
                    composition_id: None,
                },
                None,
            )
            .is_err(),
        "DeleteComposition must refuse while referenced"
    );

    // Removing the layer allows deleting c1 and undoing on root restores it.
    session
        .apply(
            Command::RemoveItem {
                composition_id: None,
                item_id: "ref-layer".into(),
            },
            None,
        )
        .expect("remove ref");
    session
        .apply(
            Command::DeleteComposition {
                id: "c1".into(),
                composition_id: None,
            },
            None,
        )
        .expect("delete unreferenced comp");
    assert!(!session.project().compositions.contains_key("c1"));
    session.undo(None).expect("undo delete on root");
    assert!(session.project().compositions.contains_key("c1"));
}

#[test]
fn seven_commands_are_atomic_on_validation_error() {
    use crate::commands::Command;
    use crate::commands::audio::ChannelTarget;
    use crate::commands::scene3d::{Camera3dPatch, CameraDofPatch};
    use crate::commands::scene3d_lights::Light3dPatch;
    use crate::commands::track::{PointTrackBindTarget, PointTrackSource};
    use crate::session::Session;
    use crate::track::{
        MaskTrackCurve, MaskTrackSample, PlanarTrackCurve, PlanarTrackSample, PointTrackCurve,
        TrackPathVertex, TrackPointSample,
    };

    let initial = project(
        r#"{"id":"v1","type":"video","trackId":"track-0","from":0,"durationInFrames":60,"mediaId":"m0","src":"a.mp4","audioSrc":"embedded","sourceWidth":320,"sourceHeight":180,"sourceFps":30},
           {"id":"msk-1","type":"shape","isMask":true,"shapeType":"rectangle","trackId":"track-0","from":0,"durationInFrames":60,"transform":{"width":100,"height":100}}"#,
        r#", "audioBuses":[{"id":"bus-1","name":"Bus","volume":0}],
           "cameras":[{"id":"cam-1","name":"Cam","trackId":"track-0","from":0,"durationInFrames":60,"mode":"oneNode","position":[0,0,-500],"pointOfInterest":[0,0,0]}],
           "lights":[{"id":"light-1","name":"Key","trackId":"track-0","from":0,"durationInFrames":60,"kind":"spot"}]"#,
    );
    let mut session = Session::from_json(&initial, 1).expect("open");
    let before = session.to_json().expect("before");

    // 1. UpdateCamera: valid name + invalid focal_length_mm
    assert!(
        session
            .apply(
                Command::UpdateCamera {
                    composition_id: None,
                    camera_id: "cam-1".into(),
                    patch: Box::new(Camera3dPatch {
                        name: Some("Mutated".into()),
                        focal_length_mm: Some(-10.0),
                        dof: Some(CameraDofPatch {
                            enabled: Some(true),
                            focus_distance: None,
                            aperture: None,
                            blur_level: None,
                            f_stop: None,
                        }),
                        ..Default::default()
                    }),
                },
                None,
            )
            .is_err()
    );
    assert_eq!(session.to_json().expect("after cam"), before);

    // 2. UpdateLight3d: valid name + invalid intensity
    assert!(
        session
            .apply(
                Command::UpdateLight3d {
                    composition_id: None,
                    light_id: "light-1".into(),
                    patch: Box::new(Light3dPatch {
                        name: Some("Mutated".into()),
                        intensity: Some(-5.0),
                        ..Default::default()
                    }),
                    frame: None,
                    keyed: Vec::new(),
                },
                None,
            )
            .is_err()
    );
    assert_eq!(session.to_json().expect("after light"), before);

    // 3. UpdateTrack: valid order + NaN volume
    assert!(
        session
            .apply(
                Command::UpdateTrack {
                    composition_id: None,
                    id: "track-0".into(),
                    order: Some(9.0),
                    visible: Some(false),
                    solo: None,
                    muted: None,
                    volume: Some(f64::NAN),
                    locked: None,
                    sync_locked: None,
                },
                None,
            )
            .is_err()
    );
    assert_eq!(session.to_json().expect("after track"), before);

    // 4. MapClipChannels: first target creates a new track, second target collides with bus-1
    assert!(
        session
            .apply(
                Command::MapClipChannels {
                    composition_id: None,
                    item_id: "v1".into(),
                    targets: vec![
                        ChannelTarget {
                            track_id: "fresh-a1".into(),
                            channels: vec![0],
                            new_item_id: Some("a-ch0".into()),
                        },
                        ChannelTarget {
                            track_id: "bus-1".into(),
                            channels: vec![1],
                            new_item_id: Some("a-ch1".into()),
                        },
                    ],
                },
                None,
            )
            .is_err()
    );
    assert_eq!(session.to_json().expect("after map"), before);

    // 5. ApplyPointTrack: non-finite sample must not leave empty keyframe entry
    assert!(
        session
            .apply(
                Command::ApplyPointTrack {
                    composition_id: None,
                    item_id: "v1".into(),
                    target: PointTrackBindTarget::Transform {
                        apply_position: true,
                        apply_scale: false,
                        apply_rotation: false,
                        offset: [0.0, 0.0],
                    },
                    track: PointTrackSource::Single(PointTrackCurve {
                        reference_frame: 0,
                        reference_position: [0.0, 0.0],
                        samples: vec![TrackPointSample {
                            frame: 0,
                            position: [f64::NAN, 0.0],
                            confidence: 1.0,
                            occluded: false,
                        }],
                    }),
                    timeline_frames: true,
                },
                None,
            )
            .is_err()
    );
    assert_eq!(session.to_json().expect("after point"), before);

    // 6. ApplyPlanarTrack: second sample non-finite must not mutate layer.pin
    let id_h = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    assert!(
        session
            .apply(
                Command::ApplyPlanarTrack {
                    composition_id: None,
                    item_id: "v1".into(),
                    curve: PlanarTrackCurve {
                        reference_frame: 0,
                        reference_quad: [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0],],
                        samples: vec![
                            PlanarTrackSample {
                                frame: 0,
                                quad: [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]],
                                homography: id_h,
                                confidence: 1.0,
                                inlier_ratio: 1.0,
                                occluded: false,
                            },
                            PlanarTrackSample {
                                frame: 1,
                                quad: [[f64::NAN, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]],
                                homography: id_h,
                                confidence: 1.0,
                                inlier_ratio: 1.0,
                                occluded: false,
                            },
                        ],
                    },
                    rect_origin: None,
                    rect_size: None,
                    timeline_frames: true,
                },
                None,
            )
            .is_err()
    );
    assert_eq!(session.to_json().expect("after planar"), before);

    // 7. ApplyMaskTrack: second sample invalid must not mutate mask.shape
    let vtx = |x: f64, y: f64| TrackPathVertex {
        position: [x, y],
        in_handle: [0.0, 0.0],
        out_handle: [0.0, 0.0],
    };
    assert!(
        session
            .apply(
                Command::ApplyMaskTrack {
                    composition_id: None,
                    item_id: "msk-1".into(),
                    curve: MaskTrackCurve {
                        reference_frame: 0,
                        width: 320.0,
                        height: 180.0,
                        samples: vec![
                            MaskTrackSample {
                                frame: 0,
                                vertices: vec![vtx(0.0, 0.0), vtx(10.0, 0.0), vtx(5.0, 10.0)],
                                homography: id_h,
                                confidence: 1.0,
                                occluded: false,
                            },
                            MaskTrackSample {
                                frame: 1,
                                vertices: vec![vtx(0.0, 0.0), vtx(10.0, 0.0)],
                                homography: id_h,
                                confidence: 1.0,
                                occluded: false,
                            },
                        ],
                    },
                    timeline_frames: true,
                },
                None,
            )
            .is_err()
    );
    assert_eq!(session.to_json().expect("after mask"), before);
}

#[test]
fn set_keyframe_works_on_cameras_and_lights_and_map_clip_channels_accepts_add_layer_video() {
    use crate::commands::audio::ChannelTarget;
    use crate::commands::{Command, CommandPropertyValue, NewLayerKind, NewLayerSpec};
    use crate::session::Session;

    let initial = project(
        "",
        r#", "cameras":[{"id":"cam-1","name":"Cam","trackId":"track-0","from":0,"durationInFrames":60,"mode":"oneNode","position":[0,0,-500],"pointOfInterest":[0,0,0]}],
           "lights":[{"id":"light-1","name":"Key","trackId":"track-0","from":0,"durationInFrames":60,"kind":"spot"}]"#,
    );
    let mut session = Session::from_json(&initial, 1).expect("open");

    // DATA-19: SetKeyframe on 3D camera & 3D light.
    session
        .apply(
            Command::SetKeyframe {
                composition_id: None,
                item_id: "cam-1".into(),
                property: "cameraZoom".into(),
                frame: 10.0,
                value: CommandPropertyValue::Scalar(50.0),
                easing: "linear".into(),
            },
            None,
        )
        .expect("keyframe camera");
    session
        .apply(
            Command::SetKeyframe {
                composition_id: None,
                item_id: "light-1".into(),
                property: "lightIntensity".into(),
                frame: 10.0,
                value: CommandPropertyValue::Scalar(2.5),
                easing: "linear".into(),
            },
            None,
        )
        .expect("keyframe light");
    assert!(session.project().timeline.keyframes.contains_key("cam-1"));
    assert!(session.project().timeline.keyframes.contains_key("light-1"));

    // DATA-21: MapClipChannels accepts video clip added via AddLayer with media registered.
    session
        .apply(
            Command::SetMediaPath {
                media_id: "m-added".into(),
                path: "/Volumes/SSD/clip0.mp4".into(),
            },
            None,
        )
        .expect("set media");
    session
        .apply(
            Command::AddLayer {
                composition_id: None,
                spec: NewLayerSpec {
                    id: "vid-added".into(),
                    track_id: "track-0".into(),
                    from: 0,
                    duration_in_frames: 60,
                    payload: NewLayerKind::Video {
                        media_id: "m-added".into(),
                        source_start: 0.0,
                        source_duration: Some(60.0),
                        source_fps: Some(30.0),
                        speed: 1.0,
                        muted: false,
                    },
                    source_size: Some((320.0, 180.0)),
                    is_guide: None,
                },
            },
            None,
        )
        .expect("add video layer");
    session
        .apply(
            Command::MapClipChannels {
                composition_id: None,
                item_id: "vid-added".into(),
                targets: vec![ChannelTarget {
                    track_id: "a-mapped".into(),
                    channels: vec![0],
                    new_item_id: Some("vid-added-ch0".into()),
                }],
            },
            None,
        )
        .expect("map channels on AddLayer video");
    assert!(
        session
            .project()
            .timeline
            .audio
            .iter()
            .any(|a| a.id == "vid-added-ch0")
    );
}

#[test]
fn apply_point_and_planar_track_use_subcomposition_canvas_size() {
    use crate::commands::Command;
    use crate::commands::track::{PointTrackBindTarget, PointTrackSource};
    use crate::session::Session;
    use crate::track::{
        PlanarTrackCurve, PlanarTrackSample, TrackPointSample, TwoPointSample, TwoPointTrackCurve,
    };

    let doc = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "p-sub",
        "name": "Subcomp Canvas",
        "metadata": { "width": 1920, "height": 1080, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "order": 0, "visible": true }],
            "items": [],
            "compositions": [{
                "id": "sub",
                "width": 640,
                "height": 360,
                "fps": 30,
                "durationInFrames": 60,
                "tracks": [{ "id": "st0", "order": 0, "visible": true }],
                "items": [
                    { "id": "pt-item", "type": "image", "trackId": "st0", "from": 0, "durationInFrames": 60, "mediaId": "m0" },
                    { "id": "pl-item", "type": "image", "trackId": "st0", "from": 0, "durationInFrames": 60, "mediaId": "m0" }
                ]
            }]
        }
    })
    .to_string();

    let id_h = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let mut session = Session::from_json(&doc, 1).expect("open");
    session
        .apply(
            Command::ApplyPlanarTrack {
                composition_id: Some("sub".into()),
                item_id: "pl-item".into(),
                curve: PlanarTrackCurve {
                    reference_frame: 0,
                    reference_quad: [[0.0, 0.0], [640.0, 0.0], [640.0, 360.0], [0.0, 360.0]],
                    samples: vec![PlanarTrackSample {
                        frame: 0,
                        quad: [[0.0, 0.0], [640.0, 0.0], [640.0, 360.0], [0.0, 360.0]],
                        homography: id_h,
                        confidence: 1.0,
                        inlier_ratio: 1.0,
                        occluded: false,
                    }],
                },
                rect_origin: None,
                rect_size: None,
                timeline_frames: true,
            },
            None,
        )
        .expect("planar track in subcomp");
    let pin = session.project().compositions["sub"]
        .timeline
        .layer("pl-item")
        .expect("layer")
        .pin
        .expect("pin");
    assert!(
        pin.top_left[0].abs() < 1e-6 && pin.top_left[1].abs() < 1e-6,
        "{pin:?}"
    );
    assert!(
        pin.bottom_right[0].abs() < 1e-6 && pin.bottom_right[1].abs() < 1e-6,
        "{pin:?}"
    );

    session
        .apply(
            Command::ApplyPointTrack {
                composition_id: Some("sub".into()),
                item_id: "pt-item".into(),
                target: PointTrackBindTarget::Transform {
                    apply_position: false,
                    apply_scale: true,
                    apply_rotation: false,
                    offset: [0.0, 0.0],
                },
                track: PointTrackSource::TwoPoint(TwoPointTrackCurve {
                    reference_frame: 0,
                    samples: vec![TwoPointSample {
                        frame: 0,
                        point_a: TrackPointSample {
                            frame: 0,
                            position: [0.0, 0.0],
                            confidence: 1.0,
                            occluded: false,
                        },
                        point_b: TrackPointSample {
                            frame: 0,
                            position: [100.0, 0.0],
                            confidence: 1.0,
                            occluded: false,
                        },
                        translation: [0.0, 0.0],
                        scale: 0.5,
                        rotation_deg: 0.0,
                        confidence: 1.0,
                    }],
                }),
                timeline_frames: true,
            },
            None,
        )
        .expect("point track in subcomp");
    let w_val = session.project().compositions["sub"].timeline.keyframes["pt-item"]
        .lane(&editor_types::property::PropertyId::Width)[0]
        .value
        .as_scalar()
        .expect("width");
    assert!((w_val - 320.0).abs() < 1e-6, "got {w_val}");
}

#[test]
fn new_tracks_alias_and_gltf_editorial_meta_owned() {
    use crate::commands::normalize_command_json;

    let normalized = normalize_command_json(serde_json::json!({
        "op": "insertEdit",
        "newTracks": [{ "id": "t2", "order": 2 }]
    }));
    assert!(normalized.get("new_tracks").is_some());
    assert!(normalized.get("newTracks").is_none());

    let prior = project(
        r#"{"id":"g1","type":"gltf","trackId":"track-0","from":0,"durationInFrames":30,"mediaId":"m0",
            "linkedGroupId":"old-link","originId":"old-origin"}"#,
        "",
    );
    let engine = project(
        r#"{"id":"g1","type":"gltf","trackId":"track-0","from":0,"durationInFrames":30,"mediaId":"m0"}"#,
        "",
    );
    let saved = saved_project_json(&engine, Some(&prior), Some(&prior), 2).expect("save");
    let val: serde_json::Value = serde_json::from_str(&saved).expect("parse");
    let item = &val["timeline"]["items"][0];
    assert!(
        item.get("linkedGroupId").is_none(),
        "cleared linkedGroupId on gltf must not resurrect"
    );
    assert!(
        item.get("originId").is_none(),
        "cleared originId on gltf must not resurrect"
    );
}

#[test]
fn warp_and_plugin_effects_round_trip_and_invalidate_render_hash() {
    use crate::effects::Param;
    use crate::render_plan::compile_render_graph;
    use std::collections::HashMap;

    let json = project(
        r#"{
            "id": "v1",
            "type": "image",
            "trackId": "track-0",
            "from": 0,
            "durationInFrames": 30,
            "mediaId": "m0",
            "effects": [
                {
                    "id": "fx-puppet",
                    "enabled": true,
                    "effect": {
                        "type": "gpu-effect",
                        "gpuEffectType": "gpu-puppet",
                        "params": { "pins": "[]", "density": 8, "bypassed": false }
                    }
                },
                {
                    "id": "fx-puppet-pin",
                    "enabled": true,
                    "effect": {
                        "type": "gpu-effect",
                        "gpuEffectType": "gpu-puppet-pin",
                        "params": { "pins": "[]", "iterations": 6 }
                    }
                },
                {
                    "id": "fx-mesh",
                    "enabled": true,
                    "effect": {
                        "type": "gpu-effect",
                        "gpuEffectType": "gpu-mesh-warp",
                        "params": { "rows": 4, "cols": 4, "grid": "{}" }
                    }
                },
                {
                    "id": "fx-bezier",
                    "enabled": true,
                    "effect": {
                        "type": "gpu-effect",
                        "gpuEffectType": "gpu-bezier-warp",
                        "params": { "spec": "{}", "subdivisions": 24 }
                    }
                },
                {
                    "id": "fx-liquify",
                    "enabled": true,
                    "effect": {
                        "type": "gpu-effect",
                        "gpuEffectType": "gpu-liquify",
                        "params": { "strokes": "[]", "filter": "bicubic", "distortionPct": 50 }
                    }
                },
                {
                    "id": "fx-ofx",
                    "enabled": true,
                    "effect": {
                        "type": "gpu-effect",
                        "gpuEffectType": "ofx.org.editor.gain",
                        "params": { "pluginId": "org.editor.gain", "gain": 1.5, "bypassed": false }
                    }
                },
                {
                    "id": "fx-wasm",
                    "enabled": false,
                    "effect": {
                        "type": "gpu-effect",
                        "gpuEffectType": "wasm.org.editor.wasm.tint_gain",
                        "params": { "pluginId": "org.editor.wasm.tint_gain", "mix": 0.75, "tint": "[1,0.5,0.2,1]" }
                    }
                }
            ]
        }"#,
        "",
    );

    let parsed = Project::parse(&json).expect("parse warp + plugin effects");
    let saved = parsed.to_json().expect("serialize warp + plugin effects");
    let reloaded = Project::parse(&saved).expect("reload warp + plugin effects");

    let effects = &reloaded.timeline.layers[0].effects;
    assert_eq!(effects.len(), 7);
    assert_eq!(effects[0].kind, "gpu-puppet");
    assert_eq!(effects[1].kind, "gpu-puppet-pin");
    assert_eq!(effects[2].kind, "gpu-mesh-warp");
    assert_eq!(effects[3].kind, "gpu-bezier-warp");
    assert_eq!(effects[4].kind, "gpu-liquify");
    assert_eq!(effects[5].kind, "ofx.org.editor.gain");
    assert_eq!(effects[5].params.get("gain"), Some(&Param::Number(1.5)));
    assert_eq!(effects[6].kind, "wasm.org.editor.wasm.tint_gain");
    assert!(!effects[6].enabled);

    let fps = HashMap::new();
    let g_before =
        compile_render_graph(&reloaded, 0, (1280, 720), 0, false, &fps).expect("compile before");
    let hash_before = g_before.node(g_before.root.unwrap()).unwrap().hash;
    let mut toggled = reloaded;
    toggled.timeline.layers[0].effects[6].enabled = true;
    let g_after =
        compile_render_graph(&toggled, 0, (1280, 720), 0, false, &fps).expect("compile after");
    let hash_after = g_after.node(g_after.root.unwrap()).unwrap().hash;
    assert_ne!(
        hash_before, hash_after,
        "toggling Effect.enabled must invalidate render graph hash"
    );
}

#[test]
fn wave3_roundtrips_keyframe_ids_sources_spatial_continuous_and_motion_metadata() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p-w3-rt",
        "name": "Wave3RoundTrip",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "timeline": {
            "tracks": [{"id": "v1", "kind": "video", "visible": true, "order": 0}],
            "items": [{
                "id": "v1",
                "type": "video",
                "trackId": "v1",
                "from": 0,
                "durationInFrames": 60,
                "mediaId": "m1",
                "sourceStart": 0,
                "sourceEnd": 60,
                "sourceFps": 30,
                "sourceDuration": 120,
                "embeddedAudioMuted": true,
                "motionLayers": [{
                    "id": "ml-1",
                    "name": "Bounce",
                    "enabled": true,
                    "source": "saved-preset",
                    "sourcePresetId": "preset-bounce",
                    "tracks": [{
                        "property": "x",
                        "blend": "add",
                        "keyframes": [{"id": "ml-k1", "frame": 0, "value": 10.0, "easing": "linear"}]
                    }]
                }],
                "motionModifiers": [{
                    "version": 2,
                    "id": "mm-1",
                    "type": "sway",
                    "enabled": true,
                    "amplitude": 1.25,
                    "frequency": 0.5,
                    "phaseFrames": 0.0,
                    "seed": 3.0
                }]
            }],
            "transitions": [],
            "keyframes": [{
                "itemId": "v1",
                "lanes": [
                    {
                        "property": "opacity",
                        "keyframes": [{
                            "id": "kf-uuid-1",
                            "frame": 5,
                            "value": 0.5,
                            "easing": "linear",
                            "source": {"applicationId": "app-1", "kind": "saved-preset", "presetId": "p1", "presetName": "Fade"}
                        }]
                    },
                    {
                        "property": "position",
                        "keyframes": [{
                            "id": "vk-uuid-1",
                            "frame": 10,
                            "value": [100, 200],
                            "easing": "linear",
                            "spatial": {"inTangent": [-10, 0], "outTangent": [10, 0], "continuous": true}
                        }]
                    }
                ]
            }],
            "compositions": []
        }
    }"##;
    let s = crate::session::Session::from_json(raw, 1).expect("parse");
    let out: serde_json::Value =
        serde_json::from_str(&s.to_json().expect("serialize")).expect("json");
    let item = &out["timeline"]["items"][0];
    assert_eq!(item["motionLayers"][0]["id"], "ml-1");
    assert_eq!(item["motionLayers"][0]["name"], "Bounce");
    assert_eq!(item["motionLayers"][0]["source"], "saved-preset");
    assert_eq!(item["motionLayers"][0]["sourcePresetId"], "preset-bounce");
    assert_eq!(
        item["motionLayers"][0]["tracks"][0]["keyframes"][0]["id"],
        "ml-k1"
    );
    assert_eq!(item["motionModifiers"][0]["version"], 2);
    assert_eq!(item["motionModifiers"][0]["id"], "mm-1");
    let lanes = out["timeline"]["keyframes"][0]["lanes"]
        .as_array()
        .expect("lanes");
    assert_eq!(lanes[0]["keyframes"][0]["id"], "kf-uuid-1");
    assert_eq!(lanes[0]["keyframes"][0]["source"]["applicationId"], "app-1");
    assert_eq!(lanes[1]["keyframes"][0]["id"], "vk-uuid-1");
    assert_eq!(lanes[1]["keyframes"][0]["spatial"]["continuous"], true);
}

#[test]
fn wave4_p2_hardening_spatial_text_kf_transitions_3d_and_multicam() {
    use crate::commands::{Command, CommandPropertyValue, NewTransitionSpec};
    use crate::multicam::{MulticamAngle, MulticamAudioMode, MulticamSyncMethod};
    use crate::session::Session;

    // 1. DATA-50: spatial tangents on scalar properties warn & are stripped; Vec2 keeps them.
    let raw_spatial = r##"{
        "schemaVersion": "2.1",
        "id": "p-w4-p2",
        "name": "W4P2",
        "metadata": {"width": 1280, "height": 720, "fps": 30},
        "media": {"m0": "clip.png"},
        "timeline": {
            "tracks": [{"id": "track-0", "kind": "video", "visible": true, "order": 0}],
            "items": [
                {"id":"v1","type":"image","trackId":"track-0","from":0,"durationInFrames":60,"mediaId":"m0"},
                {"id":"v2","type":"image","trackId":"track-0","from":60,"durationInFrames":60,"mediaId":"m0"}
            ],
            "transitions": [],
            "keyframes": [{
                "itemId":"v1",
                "lanes":[
                    {"property":"opacity","keyframes":[{"frame":0,"value":0.5,"easing":"linear","spatial":{"inTangent":[1,2],"outTangent":[3,4]}}]},
                    {"property":"position","keyframes":[{"frame":0,"value":[10,20],"easing":"linear","spatial":{"inTangent":[-5,0],"outTangent":[5,0]}}]}
                ]
            }],
            "compositions": []
        }
    }"##;
    let parsed_report = Project::parse_for_render(raw_spatial).expect("parse spatial");
    assert!(
        parsed_report
            .warnings
            .iter()
            .any(|w| w.contains("ignoring spatial tangents")),
        "expected warning for scalar spatial tangents: {:?}",
        parsed_report.warnings
    );
    let kfs = parsed_report
        .timeline
        .keyframes
        .get("v1")
        .expect("v1 keyframes");
    assert!(kfs.lanes[0].keyframes[0].spatial.is_none());
    assert!(kfs.lanes[1].keyframes[0].spatial.is_some());

    // 2. DATA-56: SetKeyframe on PropertyKind::Text (`sourceText`) succeeds and stores Text value.
    let mut s = Session::from_json(raw_spatial, 1).expect("session");
    s.apply(
        Command::SetKeyframe {
            composition_id: None,
            item_id: "v1".into(),
            property: "sourceText".into(),
            frame: 5.0,
            value: CommandPropertyValue::Text("Hello World".into()),
            easing: "hold".into(),
        },
        None,
    )
    .expect("DATA-56: sourceText keyframe must succeed");
    let st_lane = s
        .project()
        .timeline
        .keyframes
        .get("v1")
        .unwrap()
        .lanes
        .iter()
        .find(|l| l.property == editor_types::property::PropertyId::SourceText)
        .expect("sourceText lane");
    assert_eq!(
        st_lane.keyframes[0].value,
        editor_types::property::PropertyValue::Text("Hello World".into())
    );

    // 3. DATA-57: AddTransition rejects self-transitions, missing clips, and track mismatches.
    let mut tr_spec = NewTransitionSpec {
        id: "tr-bad".into(),
        track_id: "track-0".into(),
        left_clip_id: "v1".into(),
        right_clip_id: "v1".into(),
        presentation: "fade".into(),
        duration_in_frames: 10.0,
        timing: None,
        direction: None,
        alignment: None,
        bezier_points: None,
        properties: None,
    };
    assert!(
        s.apply(
            Command::AddTransition {
                composition_id: None,
                transition: tr_spec.clone(),
            },
            None,
        )
        .is_err(),
        "self transition must fail"
    );
    tr_spec.right_clip_id = "missing-clip".into();
    assert!(
        s.apply(
            Command::AddTransition {
                composition_id: None,
                transition: tr_spec.clone(),
            },
            None,
        )
        .is_err(),
        "missing clip transition must fail"
    );
    s.apply(
        Command::AddTrack {
            composition_id: None,
            id: "track-1".into(),
            order: 1.0,
            visible: true,
            solo: false,
            muted: false,
            volume: 0.0,
            kind: None,
            name: None,
        },
        None,
    )
    .expect("add track-1");
    tr_spec.track_id = "track-1".into();
    tr_spec.right_clip_id = "v2".into();
    assert!(
        s.apply(
            Command::AddTransition {
                composition_id: None,
                transition: tr_spec,
            },
            None,
        )
        .is_err(),
        "mismatched track_id transition must fail"
    );

    // 4. DATA-54 & DATA-55: cross-namespace 3D ID collisions & RemoveLight3d keyframe cleanup + undo.
    assert!(
        s.apply(
            Command::AddCamera {
                composition_id: None,
                id: "v1".into(),
                name: None,
                track_id: None,
                from: 0,
                duration_in_frames: 30,
                mode: None,
                position: None,
                point_of_interest: None,
                focal_length_mm: None,
                dof: None,
            },
            None,
        )
        .is_err(),
        "camera colliding with existing layer id must fail"
    );
    s.apply(
        Command::AddLight3d {
            composition_id: None,
            id: "light-1".into(),
            name: None,
            track_id: Some("track-0".into()),
            from: 0,
            duration_in_frames: 30,
            kind: Some("point".into()),
            patch: None,
        },
        None,
    )
    .expect("add light");
    assert!(
        s.apply(
            Command::AddNull3d {
                composition_id: None,
                id: "light-1".into(),
                name: None,
                track_id: "track-0".into(),
                from: 0,
                duration_in_frames: 30,
                position: None,
                rotation: None,
                scale: None,
            },
            None,
        )
        .is_err(),
        "null colliding with existing light id must fail"
    );
    s.apply(
        Command::SetKeyframe {
            composition_id: None,
            item_id: "light-1".into(),
            property: "opacity".into(),
            frame: 0.0,
            value: CommandPropertyValue::Scalar(1.0),
            easing: "linear".into(),
        },
        None,
    )
    .expect("keyframe on light");
    s.apply(
        Command::RemoveLight3d {
            composition_id: None,
            light_id: "light-1".into(),
        },
        None,
    )
    .expect("remove light");
    assert!(
        !s.project().timeline.keyframes.contains_key("light-1"),
        "removing light must clean up its keyframes"
    );
    s.undo(None).expect("undo remove light");
    assert!(
        s.project().timeline.keyframes.contains_key("light-1"),
        "undoing remove light must restore its keyframes"
    );

    // 5. DATA-54 & DATA-55: FlattenMulticam rejects colliding output IDs and cleans up clip keyframes.
    s.apply(
        Command::CreateMulticamSequence {
            composition_id: None,
            sequence_id: "mc-seq".into(),
            item_id: "mc-clip".into(),
            track_id: "track-1".into(),
            name: "MC".into(),
            from: 0,
            duration_in_frames: 60,
            angles: vec![
                MulticamAngle {
                    angle_index: 0,
                    label: "Cam 1".into(),
                    media_id: "m0".into(),
                    sync_offset_frames: 0,
                    source_start_frames: 0,
                    source_fps: Some(30.0),
                    source_duration_frames: Some(120),
                    audio_enabled: true,
                    confidence: None,
                },
                MulticamAngle {
                    angle_index: 1,
                    label: "Cam 2".into(),
                    media_id: "m0".into(),
                    sync_offset_frames: 0,
                    source_start_frames: 0,
                    source_fps: Some(30.0),
                    source_duration_frames: Some(120),
                    audio_enabled: true,
                    confidence: None,
                },
            ],
            audio_mode: MulticamAudioMode::FollowVideo,
            sync_method: MulticamSyncMethod::Manual,
            active_angle: 0,
            replace_item_ids: vec![],
        },
        None,
    )
    .expect("create multicam");
    s.apply(
        Command::SetKeyframe {
            composition_id: None,
            item_id: "mc-clip".into(),
            property: "opacity".into(),
            frame: 0.0,
            value: CommandPropertyValue::Scalar(0.8),
            easing: "linear".into(),
        },
        None,
    )
    .expect("mc keyframe");
    s.apply(
        Command::AddNull3d {
            composition_id: None,
            id: "dup-flat-v0".into(),
            name: None,
            track_id: "track-1".into(),
            from: 60,
            duration_in_frames: 10,
            position: None,
            rotation: None,
            scale: None,
        },
        None,
    )
    .expect("colliding item");
    assert!(
        s.apply(
            Command::FlattenMulticam {
                composition_id: None,
                item_id: "mc-clip".into(),
                video_track_id: None,
                audio_track_id: None,
                id_prefix: Some("dup".into()),
            },
            None,
        )
        .is_err(),
        "flatten colliding with existing id must fail"
    );
    s.apply(
        Command::FlattenMulticam {
            composition_id: None,
            item_id: "mc-clip".into(),
            video_track_id: None,
            audio_track_id: None,
            id_prefix: Some("clean".into()),
        },
        None,
    )
    .expect("flatten clean");
    assert!(
        !s.project().timeline.keyframes.contains_key("mc-clip"),
        "flattening multicam must remove stale keyframes of replaced multicam clip"
    );
}

#[test]
fn saved_project_json_never_resurrects_cleared_engine_item_or_track_fields_from_prior() {
    use crate::commands::Command;
    use crate::session::Session;

    let prior = r#"{
        "schemaVersion": "2.1",
        "id": "p-clear",
        "name": "Clear Test",
        "metadata": { "width": 1920, "height": 1080, "fps": 30 },
        "timeline": {
            "tracks": [{
                "id": "t0",
                "name": "V1",
                "kind": "video",
                "height": 72,
                "order": 0,
                "visible": true,
                "audioEq": { "enabled": true, "lowGainDb": 4.0 }
            }],
            "items": [
                {
                    "id": "v1",
                    "type": "video",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 60,
                    "mediaId": "m0",
                    "label": "Hero Clip",
                    "src": "file:///clip.mp4",
                    "audioSrc": "embedded",
                    "isReversed": true,
                    "embeddedAudioMuted": true,
                    "audioEqEnabled": true,
                    "audioEqLowGainDb": 3.0,
                    "layerStyles": [{ "id": "s1", "kind": "dropShadow", "enabled": true }],
                    "trackMatte": { "layerId": "m1", "mode": "alpha" },
                    "metadata": { "particleSystem": { "birthRate": 100 } }
                },
                {
                    "id": "m1",
                    "type": "shape",
                    "shapeType": "rectangle",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 60,
                    "isMask": true,
                    "maskMode": "subtract",
                    "maskExpansion": 8,
                    "transform": { "x": 0, "y": 0, "width": 200, "height": 200 }
                }
            ]
        }
    }"#;

    let mut session = Session::from_json(prior, 1).expect("open");
    session
        .apply(
            Command::SetTracks {
                composition_id: None,
                tracks_json: r#"[{"id":"t0","order":0,"visible":true}]"#.into(),
                prune_orphans: false,
            },
            Some(1),
        )
        .expect("clear track eq");
    session
        .apply(
            Command::PatchItems {
                composition_id: None,
                patches_json: serde_json::json!([
                    {
                        "id": "v1",
                        "isReversed": null,
                        "embeddedAudioMuted": null,
                        "audioEq": null,
                        "layerStyles": null,
                        "trackMatte": null,
                        "metadata": null
                    },
                    {
                        "id": "m1",
                        "isMask": false,
                        "maskMode": null,
                        "maskExpansion": null
                    }
                ])
                .to_string(),
                repair_transitions: false,
            },
            None,
        )
        .expect("clear item fields");

    let engine_json = session.to_json().expect("to_json");
    let saved = saved_project_json(&engine_json, Some(prior), Some(prior), 3).expect("save");
    let val: serde_json::Value = serde_json::from_str(&saved).expect("parse saved");

    let track0 = &val["timeline"]["tracks"][0];
    assert_eq!(track0["name"], "V1");
    assert!(
        track0.get("audioEq").is_none(),
        "cleared track audioEq must not resurrect: {track0}"
    );

    let items = val["timeline"]["items"].as_array().expect("items");
    let v1 = items.iter().find(|i| i["id"] == "v1").expect("v1");
    assert_eq!(v1["label"], "Hero Clip");
    assert_eq!(v1["src"], "file:///clip.mp4");
    for key in [
        "isReversed",
        "embeddedAudioMuted",
        "audioEqEnabled",
        "audioEqLowGainDb",
        "layerStyles",
        "trackMatte",
        "metadata",
    ] {
        assert!(
            v1.get(key).is_none(),
            "cleared engine key `{key}` must not resurrect from prior: {v1}"
        );
    }

    let m1 = items.iter().find(|i| i["id"] == "m1").expect("m1");
    for key in ["isMask", "maskMode", "maskExpansion"] {
        assert!(
            m1.get(key).is_none(),
            "cleared mask key `{key}` must not resurrect when turned back into shape: {m1}"
        );
    }
}

#[test]
fn patch_items_fixes_text_spans_preset_pitch_cents_gltf_alias_and_type_scoped_save() {
    use crate::commands::Command;
    use crate::session::Session;

    let doc = r##"{
        "schemaVersion": "2.1",
        "id": "p-roundtrip-fixes",
        "name": "Fixes",
        "metadata": { "width": 1920, "height": 1080, "fps": 30 },
        "timeline": {
            "tracks": [
                { "id": "t0", "order": 0, "visible": true },
                { "id": "a0", "order": 1, "visible": true }
            ],
            "items": [
                {
                    "id": "txt1",
                    "type": "text",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 60,
                    "text": "Hello",
                    "color": "#ffffff",
                    "fontFamily": "Inter",
                    "fontSize": 48,
                    "fontWeight": "normal",
                    "fontStyle": "normal",
                    "textStylePresetId": "neon-pop"
                },
                {
                    "id": "aud1",
                    "type": "audio",
                    "trackId": "a0",
                    "from": 0,
                    "durationInFrames": 60,
                    "mediaId": "m-aud",
                    "sourceStart": 0,
                    "sourceEnd": 60,
                    "sourceDuration": 300,
                    "audioPitchSemitones": 2,
                    "audioPitchCents": 25
                },
                {
                    "id": "g1",
                    "type": "gltfModel",
                    "trackId": "t0",
                    "from": 60,
                    "durationInFrames": 30,
                    "mediaId": "m-gltf",
                    "scale": 1.0
                }
            ]
        }
    }"##;

    let mut s = Session::from_json(doc, 1).expect("open");

    // 1. Patch top-level color + fontStyle on text item without textSpans: must update span and keep preset.
    s.apply(
        Command::PatchItems {
            composition_id: None,
            patches_json: r##"[{"id":"txt1","color":"#ff0000","fontStyle":"italic"}]"##.into(),
            repair_transitions: false,
        },
        None,
    )
    .expect("patch text style");
    let txt_layer = s.project().timeline.layer("txt1").expect("txt1");
    match &txt_layer.content {
        Content::Text(ts) => {
            assert_eq!(ts.color, [255, 0, 0]);
            assert_eq!(ts.spans[0].color, [255, 0, 0]);
            assert!(ts.spans[0].font.italic);
            assert!(ts.preset);
            assert_eq!(ts.preset_id.as_deref(), Some("neon-pop"));
        }
        other => panic!("expected text, got {other:?}"),
    }

    // Patching text content without textSpans rebuilds span text cleanly.
    s.apply(
        Command::PatchItems {
            composition_id: None,
            patches_json: r#"[{"id":"txt1","text":"Updated"}]"#.into(),
            repair_transitions: false,
        },
        None,
    )
    .expect("patch text content");
    match &s.project().timeline.layer("txt1").expect("txt1").content {
        Content::Text(ts) => {
            assert_eq!(ts.text, "Updated");
            assert_eq!(ts.spans[0].text, "Updated");
            assert_eq!(ts.spans[0].color, [255, 0, 0]);
            assert!(ts.spans[0].font.italic);
        }
        other => panic!("expected text, got {other:?}"),
    }

    // 2. Patch audioPitchCents without IEEE-754 cancellation drift (2 + 30/100 must keep exact 2.0),
    // verify saved_project_json in (2, 30) state, then reset semitones keeping cents.
    s.apply(
        Command::PatchItems {
            composition_id: None,
            patches_json: r#"[{"id":"aud1","audioPitchCents":30}]"#.into(),
            repair_transitions: false,
        },
        None,
    )
    .expect("patch cents 30");
    let aud = s
        .project()
        .timeline
        .audio
        .iter()
        .find(|a| a.id == "aud1")
        .unwrap();
    assert_eq!(aud.pitch_semitones, 2.0);
    assert_eq!(aud.pitch_cents, 30.0);
    assert!((aud.effective_pitch_semitones() - 2.30).abs() < 1e-12);

    let saved_2_30 = saved_project_json(&s.to_json().expect("to_json"), Some(doc), None, 4)
        .expect("save (2, 30)");
    let val_2_30: serde_json::Value = serde_json::from_str(&saved_2_30).expect("parse (2, 30)");
    let aud_2_30 = val_2_30["timeline"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "aud1")
        .unwrap();
    assert_eq!(
        aud_2_30["audioPitchSemitones"], 2.0,
        "must serialize exact integer semitones without 1.9999999999999998 IEEE-754 drift"
    );
    assert_eq!(aud_2_30["audioPitchCents"], 30.0);

    s.apply(
        Command::PatchItems {
            composition_id: None,
            patches_json: r#"[{"id":"aud1","audioPitchSemitones":0}]"#.into(),
            repair_transitions: false,
        },
        None,
    )
    .expect("reset semitones keeps cents");
    let aud = s
        .project()
        .timeline
        .audio
        .iter()
        .find(|a| a.id == "aud1")
        .unwrap();
    assert_eq!(aud.pitch_semitones, 0.0);
    assert_eq!(aud.pitch_cents, 30.0);
    assert!((aud.effective_pitch_semitones() - 0.30).abs() < 1e-12);

    // 3. Patch glTF with legacy "gltfModel" type alias succeeds.
    s.apply(
        Command::PatchItems {
            composition_id: None,
            patches_json: r#"[{"id":"g1","type":"gltfModel","scale":2.5}]"#.into(),
            repair_transitions: false,
        },
        None,
    )
    .expect("patch gltfModel");

    // 4. saved_project_json preserves UI-only sourceDuration/sourceEnd on AudioItem AND engine pitch cents/preset.
    let engine_json = s.to_json().expect("to_json");
    let saved = saved_project_json(&engine_json, Some(doc), None, 5).expect("save");
    let val: serde_json::Value = serde_json::from_str(&saved).expect("parse saved");
    let items = val["timeline"]["items"].as_array().expect("items");
    let saved_aud = items.iter().find(|i| i["id"] == "aud1").expect("aud1");
    assert_eq!(saved_aud["sourceDuration"], 300);
    assert_eq!(saved_aud["sourceEnd"], 60);
    assert_eq!(saved_aud["audioPitchCents"], 30.0);
    assert!(saved_aud.get("audioPitchSemitones").is_none());
    let saved_txt = items.iter().find(|i| i["id"] == "txt1").expect("txt1");
    assert_eq!(saved_txt["textStylePresetId"], "neon-pop");
}
