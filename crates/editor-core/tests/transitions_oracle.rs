//! Transitions against 0.1.11's own answers (`tests/fixtures/transitions-0.1.11.json`, made by
//! `v2/tools/transition-fixture.mjs` running its planner, progress, participant spans and `packUniforms`): every
//! window, progress, span and uniform word equal to its bits.

use editor_core::keyframes::Bezier;
use editor_core::transitions::{
    Property, Timing, Transition, participant_span, progress, resolve_windows, uniforms,
};
use serde_json::Value;
use std::collections::BTreeMap;

fn f(v: &Value) -> f64 {
    v.as_f64().expect("a number")
}

fn same(got: f64, want: &Value, what: &str) {
    let want = f(want);
    assert_eq!(
        got.to_bits(),
        want.to_bits(),
        "{what}: {got} against {want}"
    );
}

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/transitions-0.1.11.json")).expect("fixture JSON")
}

#[test]
fn windows_and_spans_equal_0_1_11() {
    let fx = fixture();
    let mut checked = 0;
    for case in fx["windows"].as_array().expect("windows") {
        let clips: Vec<(String, f64, f64)> = case["clips"]
            .as_array()
            .expect("clips")
            .iter()
            .map(|c| {
                (
                    c["id"].as_str().unwrap().to_owned(),
                    f(&c["from"]),
                    f(&c["durationInFrames"]),
                )
            })
            .collect();
        let transitions: Vec<Transition> = case["transitions"]
            .as_array()
            .expect("transitions")
            .iter()
            .map(|t| Transition {
                id: t["id"].as_str().unwrap().to_owned(),
                presentation: "fade".into(),
                timing: Timing::Linear,
                left_clip_id: t["leftClipId"].as_str().unwrap().to_owned(),
                right_clip_id: t["rightClipId"].as_str().unwrap().to_owned(),
                track_id: "t".into(),
                duration_in_frames: f(&t["durationInFrames"]),
                direction: 0,
                alignment: t.get("alignment").and_then(Value::as_f64),
                properties: BTreeMap::new(),
            })
            .collect();
        let clip = |id: &str| clips.iter().find(|c| c.0 == id).map(|c| (c.1, c.2));
        let got = resolve_windows(&transitions, &clip);
        let want = case["windows"].as_array().expect("windows");
        assert_eq!(got.len(), want.len(), "{case}");
        for (g, w) in got.iter().zip(want) {
            let t = &transitions[g.transition];
            assert_eq!(t.id, w["id"].as_str().unwrap(), "{case}");
            same(g.start_frame, &w["startFrame"], "start");
            same(g.end_frame, &w["endFrame"], "end");
            same(g.duration_in_frames, &w["durationInFrames"], "duration");
            same(g.left_portion, &w["leftPortion"], "left portion");
            same(g.right_portion, &w["rightPortion"], "right portion");
            same(g.cut_point, &w["cutPoint"], "cut");
            for (id, span) in [&t.left_clip_id, &t.right_clip_id]
                .iter()
                .zip(w["spans"].as_array().unwrap())
            {
                let (from, duration) = participant_span(clip(id).unwrap(), g);
                same(from, &span[0], "span from");
                same(duration, &span[1], "span duration");
            }
            checked += 1;
        }
    }
    assert!(checked > 400, "{checked} windows");
}

#[test]
fn progress_equals_0_1_11() {
    let fx = fixture();
    let mut checked = 0;
    for case in fx["progress"].as_array().expect("progress") {
        let duration = f(&case["duration"]);
        let bezier = case.get("bezierPoints").map(|b| Bezier {
            x1: f(&b["x1"]),
            y1: f(&b["y1"]),
            x2: f(&b["x2"]),
            y2: f(&b["y2"]),
        });
        let timing = match case["timing"].as_str().unwrap() {
            "ease-in" => Timing::EaseIn,
            "ease-out" => Timing::EaseOut,
            "ease-in-out" => Timing::EaseInOut,
            "cubic-bezier" => Timing::CubicBezier(bezier),
            _ => Timing::Linear,
        };
        for (i, want) in case["frames"].as_array().unwrap().iter().enumerate() {
            same(
                progress(i as f64 - 1.0, duration, timing),
                want,
                &format!("{case}"),
            );
            checked += 1;
        }
    }
    assert!(checked > 500, "{checked} frames");
}

#[test]
fn uniforms_equal_0_1_11() {
    let fx = fixture();
    let odd: BTreeMap<String, Property> = fx["odd"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| {
            let p = match v {
                Value::Array(a) => Property::List(a.iter().map(Value::as_f64).collect()),
                v => Property::Number(f(v)),
            };
            (k.clone(), p)
        })
        .collect();
    let none = BTreeMap::new();
    let mut checked = 0;
    for case in fx["uniforms"].as_array().expect("uniforms") {
        let properties = if case["properties"] == "odd" {
            &odd
        } else {
            &none
        };
        let got = uniforms(
            case["id"].as_str().unwrap(),
            f(&case["progress"]),
            f(&case["width"]),
            f(&case["height"]),
            case["direction"].as_u64().unwrap() as u32,
            properties,
        )
        .unwrap_or_else(|| panic!("no packer for {}", case["id"]));
        let want: Vec<f32> = case["values"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| f(v) as f32)
            .collect();
        assert_eq!(
            got.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            want.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            "{case}"
        );
        checked += 1;
    }
    assert!(checked > 400, "{checked} packings");
}
