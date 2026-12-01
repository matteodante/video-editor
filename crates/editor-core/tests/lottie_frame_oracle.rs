//! Lottie timing against 0.1.11's own answers (`tests/fixtures/lottie-frame-0.1.11.json`, made by
//! `v2/tools/lottie-frame-fixture.mjs` running `mapTimelineFrameToLottieFrame`): every frame equal to its bits.

use editor_core::lottie::{LoopMode, LottieTiming, lottie_frame};
use serde_json::Value;

#[test]
fn frames_equal_0_1_11() {
    let fx: Value = serde_json::from_str(include_str!("fixtures/lottie-frame-0.1.11.json"))
        .expect("fixture JSON");
    let frames: Vec<f64> = fx["frames"]
        .as_array()
        .expect("frames")
        .iter()
        .map(|f| f.as_f64().expect("a frame"))
        .collect();
    let mut checked = 0;
    for case in fx["cases"].as_array().expect("cases") {
        let fps = case[0].as_f64().expect("fps");
        let item = &case[1];
        let number = |key: &str| item.get(key).and_then(Value::as_f64);
        let timing = LottieTiming {
            total_frames: number("totalFrames").expect("totalFrames"),
            frame_rate: number("frameRate").expect("frameRate"),
            speed: number("speed").unwrap_or(1.0),
            looped: item["loop"].as_bool().expect("loop"),
            reversed: item
                .get("reversed")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            loop_mode: if item.get("loopMode").and_then(Value::as_str) == Some("pingpong") {
                LoopMode::PingPong
            } else {
                LoopMode::Loop
            },
            segment_start: number("segmentStart"),
            segment_end: number("segmentEnd"),
        };
        for (local, want) in frames.iter().zip(case[2].as_array().expect("results")) {
            let got = lottie_frame(&timing, *local, fps);
            let want = want.as_f64().expect("a result");
            assert_eq!(
                got.to_bits(),
                want.to_bits(),
                "{item} at {local} ({fps} fps): {got} against {want}"
            );
            checked += 1;
        }
    }
    assert!(checked > 20_000, "{checked} frames checked");
}
