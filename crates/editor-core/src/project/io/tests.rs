//! The project document's JSON as [`super`] writes it: the editor-only keys a save merges in, the engine-owned keys it
//! keeps out, links over a patch and a save, and the sections a patch writes.

use super::*;
use crate::project::audio::tests::{linked_sound_project, playing};
use crate::project::tests::project;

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
    // own document, into what the engine writes), the clip and its sound stay unlinked and the sound plays after a
    // reload. A link on an item the engine reads none for (here a picture) is still carried over from the file.
    let with_picture = |doc: &str, link: bool| {
        let mut v: serde_json::Value = serde_json::from_str(doc).expect("project json");
        let mut picture = serde_json::json!({ "id": "pic", "trackId": "v0", "from": 60,
            "durationInFrames": 30, "type": "image", "mediaId": "m1" });
        if link {
            picture["linkedGroupId"] = "g2".into();
        }
        v["timeline"]["items"]
            .as_array_mut()
            .expect("items")
            .push(picture);
        v
    };
    let file = with_picture(&remapped.to_json().expect("save"), true);
    let editor = with_picture(&unlinked.to_json().expect("save"), false);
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
    assert_eq!((link("inst"), link("snd")), (None, None));
    assert_eq!(link("pic"), Some("g2".into()));
    let reloaded = Project::parse(&written.to_string()).expect("reload the saved file");
    assert_eq!(playing(&reloaded), ["other/leaf", "snd/leaf"]);
}
