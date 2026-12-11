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
fn the_patch_targets_are_the_sections_a_patch_writes() {
    let targets = patch_targets(
        r#"{"ops": [
            {"op": "set", "key": "metadata", "value": {"width": 640, "height": 360, "fps": 24}},
            {"op": "set", "key": "busAudioEq", "value": {}},
            {"op": "upsert", "in": "items", "composition": "c1", "value": {"id": "a"}},
            {"op": "remove", "in": "compositions", "id": "c2"},
            {"op": "upsert", "in": "compositions", "value": {"id": "c3"}}
        ]}"#,
    )
    .unwrap();
    let compositions = ["c1", "c2", "c3"].map(String::from).into();
    assert_eq!(
        targets,
        PatchTargets {
            metadata: true,
            bus_audio_eq: true,
            compositions,
            ..PatchTargets::default()
        }
    );
    let targets = patch_targets(
        r#"{"ops": [{"op": "set", "key": "masterBusDb", "value": -3},
            {"op": "set", "key": "audioBuses", "value": []}]}"#,
    )
    .unwrap();
    let expected = PatchTargets {
        master_bus_db: true,
        root_timeline: true,
        ..PatchTargets::default()
    };
    assert_eq!(targets, expected);
    let targets =
        patch_targets(r#"{"ops": [{"op": "upsert", "in": "items", "value": {"id": "a"}}]}"#);
    let expected = PatchTargets {
        root_timeline: true,
        ..PatchTargets::default()
    };
    assert_eq!(targets.unwrap(), expected);
    assert_eq!(patch_targets("{}").unwrap(), PatchTargets::default());
    assert!(
        patch_targets("{ops")
            .unwrap_err()
            .starts_with("invalid patch JSON: ")
    );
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

    // Through the patch the editor sends (`ApplyJsonPatch`): a patch that leaves the clip and its sound alone keeps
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

/// Patches in the shapes the editor's document sync and an agent's `applyJsonPatch` send, each carrying an older or
/// missing copy of an engine-owned part next to an edit of its own (a clip or composition 40 frames long). None of
/// them changes the engine's copy, on the root timeline or inside the composition, and undo and redo keep it too.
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

        // Through the session: the patch, its undo and its redo.
        let mut session = crate::session::Session::from_json(ENGINE_OWNED, 1).unwrap();
        session
            .apply(
                crate::commands::Command::ApplyJsonPatch {
                    composition_id: None,
                    patch_json: patch,
                },
                None,
            )
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert_eq!(engine_owned(session.project()), kept, "{what}: applied");
        session.undo(None).unwrap();
        assert!(!edited(session.project()), "{what}: undone");
        assert_eq!(engine_owned(session.project()), kept, "{what}: undone");
        session.redo(None).unwrap();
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
                measured_true_peak_dbtp: Some(-3.0),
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
