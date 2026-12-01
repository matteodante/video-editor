//! A composition layer's frame of its sub-composition against 0.1.11's own answers
//! (`tests/fixtures/composition-frame-0.1.11.json`, made by `v2/tools/composition-frame-fixture.mjs` running
//! `resolveCompositionSourceFrame`): starts, speeds, the parent's, the sub-composition's and the layer's source rates,
//! frames before the layer and far into it; every frame equal.

use editor_core::compose::composition_frame;
use serde_json::Value;

#[test]
fn composition_frames_equal_0_1_11() {
    let fx: Value = serde_json::from_str(include_str!("fixtures/composition-frame-0.1.11.json"))
        .expect("fixture JSON");
    let mut checked = 0;
    for case in fx.as_array().expect("a list of cases") {
        let item = &case["item"];
        let n = |v: &Value| v.as_f64();
        // `sourceStart ?? trimStart ?? offset ?? 0`, as the reader takes it
        let start = n(&item["sourceStart"])
            .or(n(&item["trimStart"]))
            .or(n(&item["offset"]))
            .unwrap_or(0.0) as i64;
        let speed = n(&item["speed"]).unwrap_or(1.0);
        let parent = n(&case["parent"]).unwrap();
        let source = n(&item["sourceFps"]).unwrap_or(n(&case["subFps"]).unwrap());
        let from = item["from"].as_i64().unwrap();
        for (frame, want) in case["frames"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["values"].as_array().unwrap())
        {
            let got =
                composition_frame(start, frame.as_i64().unwrap() - from, speed, parent, source);
            assert_eq!(
                got,
                want.as_i64().unwrap(),
                "{item} at {frame}, {parent} into {source}"
            );
            checked += 1;
        }
    }
    assert!(checked > 3000, "{checked} frames checked");
}
