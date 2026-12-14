//! The editorial commands' JSON interchange: the documented wire shapes (snake_case and camelCase) parse,
//! round-trip, and sit in the command catalog.

use std::collections::BTreeMap;

use super::tests::{Edit, image_source, roll};
use super::*;
use crate::commands::{COMMAND_CATALOG, Command, normalize_command_json};

#[test]
fn commands_read_their_documented_json_and_round_trip() {
    let documented = [
        r#"{"op": "insertEdit", "source": {"mediaId": "m1", "kind": "video", "sourceIn": 120,
            "sourceOut": 240, "sourceFps": 24, "sourceDuration": 4800, "sourceSize": [1920, 1080],
            "hasAudio": true}, "recordIn": 300, "videoTrackId": "v1", "audioTrackId": "a1",
            "videoItemId": "clip-v", "audioItemId": "clip-a", "syncLockedTrackIds": ["v2", "a2"],
            "lockedTrackIds": ["a2"], "splitIds": {"clip-7": "clip-7b"}, "linkedGroupId": "pair-1",
            "splitGroupIds": {"group-7": "group-7b"}}"#,
        r#"{"op": "overwriteEdit", "source": {"mediaId": "m1", "kind": "video", "sourceIn": 0,
            "sourceOut": 100, "sourceFps": 30}, "recordIn": 50, "recordOut": 110,
            "fit": "fitToFill", "videoTrackId": "v1", "videoItemId": "clip-v"}"#,
        r#"{"op": "insertEdit", "source": {"mediaId": "anim", "kind": "lottie", "sourceIn": 0,
            "sourceOut": 48, "sourceFps": 24, "sourceDuration": 96, "sourceSize": [400, 300]},
            "recordIn": 10, "videoTrackId": "v1", "videoItemId": "clip-l"}"#,
        r#"{"op": "rippleTrim", "itemId": "clip-3", "edge": "end", "delta": -12,
            "linkedItemIds": ["clip-3a"], "syncLockedTrackIds": ["v2"], "mediaDurations": {"m1": 4800},
            "splitIds": {"clip-9": "clip-9b"}, "splitGroupIds": {}}"#,
        r#"{"op": "rollTrim", "leftItemId": "clip-3", "rightItemId": "clip-4", "delta": 6,
            "linkedEdits": [{"leftItemId": "clip-3a", "rightItemId": "clip-4a"}]}"#,
        r#"{"op": "slipTrim", "itemId": "clip-4", "delta": -24, "linkedItemIds": ["clip-4a"]}"#,
        r#"{"op": "slideTrim", "item_id": "clip-4", "delta": 10, "locked_track_ids": ["v3"]}"#,
        r#"{"op": "slideTrim", "itemId": "clip-4", "delta": -6, "linkedItemIds": ["clip-4a"],
            "originIds": {"clip-3": "take-1", "clip-4": "take-1", "clip-5": "take-1"}}"#,
        r#"{"op": "splitItems", "cuts": [{"itemId": "clip-1", "frame": 30, "newItemId": "clip-1-r"},
            {"itemId": "clip-1a", "frame": 30, "newItemId": "clip-1a-r"}],
            "lockedTrackIds": ["v3"], "splitGroupIds": {"g1": "g2"}}"#,
        r#"{"op": "edgeTrim", "itemId": "clip-1", "edge": "start", "delta": 12,
            "linkedItemIds": ["clip-1a"], "lockedTrackIds": ["v3"],
            "breakTransitionIds": ["tr-1"],
            "attachedCaptions": [{"captionId": "cap-1", "clipId": "clip-1"}],
            "mediaDurations": {"m1": 4800}}"#,
        r#"{"op": "insertFreezeFrame", "itemId": "clip-1", "frame": 30, "freezeDuration": 60,
            "freezeItemId": "ff-1", "rightItemId": "clip-1-r", "mediaId": "m-ff",
            "sourceWidth": 1920, "sourceHeight": 1080, "lockedTrackIds": ["v3"]}"#,
        r#"{"op": "joinItems", "groups": [["clip-1", "clip-2"], ["aud-1", "aud-2"]],
            "lockedTrackIds": ["v3"]}"#,
        r#"{"op": "rateStretch", "targets": [{"itemId": "clip-1", "newFrom": 0,
            "newDuration": 120, "newSpeed": 0.5, "linkedItemIds": ["clip-1a"],
            "keepSpeedCurve": true}], "rippleMode": "overlapOnly", "lockedTrackIds": ["v3"]}"#,
        r#"{"op": "setSpeedCurve", "itemId": "clip-1",
            "keys": [{"frame": 0, "speed": 1.0, "ease": "smooth"}, {"frame": 60, "speed": 2.0}],
            "linkedItemIds": ["clip-1a"], "lockedTrackIds": ["v3"]}"#,
        r#"{"op": "rippleDeleteItems", "itemIds": ["clip-1"],
            "syncLockedTrackIds": ["v2"], "lockedTrackIds": ["v3"], "linkedSelection": true}"#,
        r#"{"op": "closeGap", "trackId": "v1", "frame": 45,
            "syncLockedTrackIds": ["v2"], "lockedTrackIds": ["v3"]}"#,
    ];
    let mut names = Vec::new();
    for text in documented {
        let value: serde_json::Value = serde_json::from_str(text).expect("valid JSON");
        let cmd: Command =
            serde_json::from_value(normalize_command_json(value)).expect("documented shape parses");
        let wire = serde_json::to_value(&cmd).expect("serialize");
        let again: Command = serde_json::from_value(normalize_command_json(wire)).expect("reparse");
        assert_eq!(again, cmd);
        names.push(cmd.catalog_name());
    }
    assert_eq!(
        names,
        [
            "insertEdit",
            "overwriteEdit",
            "insertEdit",
            "rippleTrim",
            "rollTrim",
            "slipTrim",
            "slideTrim",
            "slideTrim",
            "splitItems",
            "edgeTrim",
            "insertFreezeFrame",
            "joinItems",
            "rateStretch",
            "setSpeedCurve",
            "rippleDeleteItems",
            "closeGap"
        ]
    );
    for name in names {
        assert!(
            COMMAND_CATALOG
                .iter()
                .any(|e| e.name == name && e.domain == "timeline" && e.mutates_timeline),
            "`{name}` is in the catalog as a timeline edit"
        );
    }
    let snake: Command = serde_json::from_str(
        r#"{"op": "rollTrim", "left_item_id": "l", "right_item_id": "r", "delta": 1,
            "linked_edits": [{"left_item_id": "la", "right_item_id": "ra"}]}"#,
    )
    .expect("snake_case nested pairs parse");
    assert_eq!(snake, roll("l", "r", 1, &[("la", "ra")]));

    // An empty `split_group_ids` map unlinks every cut half; leaving it out lets the engine
    // name the groups, so the two must stay apart on the wire.
    let groups = |text: &str| -> SplitGroups {
        let value: serde_json::Value = serde_json::from_str(text).expect("valid JSON");
        match serde_json::from_value(normalize_command_json(value)).expect("parses") {
            Command::RippleTrim {
                split_group_ids, ..
            } => split_group_ids,
            other => panic!("not a ripple: {other:?}"),
        }
    };
    let base = r#""op": "rippleTrim", "itemId": "c", "edge": "end", "delta": 1"#;
    assert_eq!(groups(&format!("{{{base}}}")), None);
    assert_eq!(
        groups(&format!(r#"{{{base}, "splitGroupIds": null}}"#)),
        None
    );
    assert_eq!(
        groups(&format!(r#"{{{base}, "split_group_ids": {{}}}}"#)),
        Some(BTreeMap::new())
    );

    // `originIds` reaches the slide, and leaving it out leaves no origins.
    let origins = |text: &str| -> BTreeMap<String, String> {
        let value: serde_json::Value = serde_json::from_str(text).expect("valid JSON");
        match serde_json::from_value(normalize_command_json(value)).expect("parses") {
            Command::SlideTrim { origin_ids, .. } => origin_ids,
            other => panic!("not a slide: {other:?}"),
        }
    };
    assert_eq!(
        origins(r#"{"op": "slideTrim", "itemId": "m", "delta": 1, "originIds": {"m": "o"}}"#),
        BTreeMap::from([("m".to_owned(), "o".to_owned())])
    );
    assert!(origins(r#"{"op": "slideTrim", "itemId": "m", "delta": 1}"#).is_empty());

    // The boxed edit arguments still sit next to `op` on the wire.
    let edit = Edit::at(5)
        .on_video("v1", "n")
        .insert(image_source(Some(0), Some(10)));
    let wire = serde_json::to_value(&edit).expect("serialize");
    assert_eq!(wire["op"], "insertEdit");
    assert_eq!(wire["record_in"], 5);
    assert_eq!(wire["video_item_id"], "n");
    assert_eq!(wire["source"]["mediaId"], "mi");
}
