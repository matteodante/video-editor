#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::io::parse_text_motion_json;
use editor_core::text_motion::{
    GlyphMotionContext, GlyphMotionState, TextMotionSlot, TextMotionUnit, evaluate_glyph_motion,
    get_active_slot_for_unit_count, segment_text_units,
};
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/text-motion-0.1.11.json");

fn close(a: f64, b: f64, label: &str) {
    let diff = (a - b).abs();
    assert!(diff <= 1e-11, "{label}: rust={a} vs js={b} (diff={diff})");
}

fn check_state(got: Option<GlyphMotionState>, want: &Value, label: &str) {
    if want.is_null() {
        assert!(got.is_none(), "{label}: expected None, got {got:?}");
        return;
    }
    let got = got.unwrap_or_else(|| panic!("{label}: expected Some({want}), got None"));
    close(got.dx, want["dx"].as_f64().unwrap(), &format!("{label}.dx"));
    close(got.dy, want["dy"].as_f64().unwrap(), &format!("{label}.dy"));
    close(
        got.scale,
        want["scale"].as_f64().unwrap(),
        &format!("{label}.scale"),
    );
    close(
        got.rotation,
        want["rotation"].as_f64().unwrap(),
        &format!("{label}.rotation"),
    );
    close(
        got.alpha,
        want["alpha"].as_f64().unwrap(),
        &format!("{label}.alpha"),
    );
    close(
        got.soften,
        want["soften"].as_f64().unwrap(),
        &format!("{label}.soften"),
    );
}

#[test]
fn segmentation_matches_0_1_11() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    for case in fixture["segmentation"].as_array().unwrap() {
        let lines: Vec<&str> = case["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        let unit = match case["unit"].as_str().unwrap() {
            "character" => TextMotionUnit::Character,
            "word" => TextMotionUnit::Word,
            "line" => TextMotionUnit::Line,
            "whole-clip" => TextMotionUnit::WholeClip,
            other => panic!("unexpected unit {other}"),
        };
        let got = segment_text_units(&lines, unit);
        let want_count = case["result"]["unitCount"].as_u64().unwrap() as usize;
        assert_eq!(
            got.unit_count, want_count,
            "unitCount mismatch for {lines:?} ({unit:?})"
        );
        let want_lines: Vec<Vec<Option<usize>>> = case["result"]["lineUnitIndices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                row.as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_u64().map(|n| n as usize))
                    .collect()
            })
            .collect();
        assert_eq!(
            got.line_unit_indices, want_lines,
            "lineUnitIndices mismatch for {lines:?} ({unit:?})"
        );
    }
}

#[test]
fn all_17_presets_and_combined_slots_match_0_1_11() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let mut checked = 0usize;
    for case in fixture["evalCases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let wrap = serde_json::json!({ "textMotion": case["spec"] });
        let spec = parse_text_motion_json(&wrap.to_string(), name)
            .expect("parse textMotion")
            .expect("non-empty spec");
        let ctx_v = &case["ctx"];
        let base_fps = ctx_v["fps"].as_f64().unwrap();
        let duration = ctx_v["durationInFrames"].as_f64().unwrap();
        let unit_count = ctx_v["unitCount"].as_u64().unwrap() as usize;
        let font_size = ctx_v["fontSize"].as_f64().unwrap();
        let box_width = ctx_v["boxWidth"].as_f64().unwrap();
        let box_height = ctx_v["boxHeight"].as_f64().unwrap();
        for sample in case["samples"].as_array().unwrap() {
            let relative_frame = sample["relativeFrame"].as_f64().unwrap();
            let unit_index = sample["unitIndex"].as_u64().unwrap() as usize;
            let got_slot =
                get_active_slot_for_unit_count(&spec, relative_frame, duration, unit_count).map(
                    |(s, _)| match s {
                        TextMotionSlot::In => "in",
                        TextMotionSlot::Out => "out",
                        TextMotionSlot::Loop => "loop",
                    },
                );
            let want_slot = sample["activeSlot"].as_str();
            let got = evaluate_glyph_motion(
                &spec,
                &GlyphMotionContext {
                    relative_frame,
                    fps: base_fps,
                    duration_in_frames: duration,
                    unit_index,
                    unit_count,
                    font_size,
                    box_width,
                    box_height,
                },
            );
            // Under D24 / MOTION-1, get_active_slot uses the real unit_count instead of 0.1.11's
            // MAX_SAFE_INTEGER saturation bug: whenever motion is active, the slot matches 0.1.11;
            // when the real slot window is inactive (None), evaluate_glyph_motion must also be None.
            if got.is_some() || got_slot.is_some() {
                assert_eq!(
                    got_slot, want_slot,
                    "{name} f={relative_frame} activeSlot mismatch"
                );
            }
            check_state(
                got,
                &sample["state"],
                &format!("{name} f={relative_frame} u={unit_index}"),
            );
            checked += 1;
        }
    }
    assert!(checked >= 350, "checked {checked} samples");
}
