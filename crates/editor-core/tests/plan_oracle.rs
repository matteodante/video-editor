#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::time::Rate;
use editor_core::timeline::motion_blur::{
    MotionBlurSample, SmoothSlowMotion, plan_motion_blur, restrict_to_source_range,
};
use editor_core::timeline::position::{ClipTiming, Remainder, clip_source_position};
use editor_core::timeline::speed::{Ease, EaseSlice, SpeedCurve, SpeedKey};
use serde_json::Value;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/plan-0.1.11.json")).expect("fixture JSON")
}

fn rate(v: &Value) -> Rate {
    Rate::new(v["num"].as_i64().unwrap(), v["den"].as_i64().unwrap())
}

fn curve(keys: &Value) -> SpeedCurve {
    let keys = keys
        .as_array()
        .unwrap()
        .iter()
        .map(|k| SpeedKey {
            frame: k["frame"].as_i64().unwrap(),
            speed: k["speed"].as_f64().unwrap(),
            ease: k
                .get("ease")
                .and_then(|e| e.as_str())
                .map(|e| Ease::parse(e).expect("ease name")),
            ease_slice: k.get("easeSlice").map(|s| EaseSlice {
                offset: s["offset"].as_i64().unwrap(),
                length: s["length"].as_i64().unwrap(),
                from: s["from"].as_f64().unwrap(),
                to: s["to"].as_f64().unwrap(),
            }),
        })
        .collect();
    SpeedCurve::new(keys).expect("a valid curve")
}

fn clip(v: &Value) -> ClipTiming {
    ClipTiming {
        curve_kind: true,
        source_start: v["sourceStart"].as_f64(),
        source_end: v["sourceEnd"].as_f64(),
        source_rate: (!v["sourceRate"].is_null()).then(|| rate(&v["sourceRate"])),
        speed: v["speed"].as_f64(),
        speed_curve: (!v["speedCurve"].is_null()).then(|| curve(&v["speedCurve"])),
        remainder: (!v["remainder"].is_null()).then(|| Remainder {
            num: v["remainder"]["num"].as_i64().unwrap(),
            den: v["remainder"]["den"].as_i64().unwrap(),
        }),
        reversed: v["reversed"].as_bool().unwrap(),
        duration_in_frames: v["durationInFrames"].as_f64(),
    }
}

fn bits(v: &Value) -> u64 {
    v.as_f64().expect("a number").to_bits()
}

#[test]
fn every_clip_frame_maps_to_0_1_11s_source_position() {
    let mut checked = 0;
    for case in fixture()["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let c = clip(&case["clip"]);
        let project = rate(&case["project"]);
        for (n, want) in case["positions"].as_array().unwrap().iter().enumerate() {
            let got = clip_source_position(&c, n as i64, project);
            assert_eq!(
                got.frame,
                want["frame"].as_i64().unwrap(),
                "{name}: frame {n}"
            );
            assert_eq!(
                (got.position.num.to_string(), got.position.den.to_string()),
                (
                    want["position"][0].as_str().unwrap().to_string(),
                    want["position"][1].as_str().unwrap().to_string()
                ),
                "{name}: position at {n}"
            );
            checked += 1;
        }
    }
    assert!(checked > 500, "{checked} positions");
}

#[test]
fn every_plan_is_0_1_11s_to_the_bit() {
    let mut checked = 0;
    for case in fixture()["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let c = clip(&case["clip"]);
        let project = rate(&case["project"]);
        let smooth = match case["smooth"].as_str() {
            None => None,
            Some("blend") => Some(SmoothSlowMotion::Blend),
            Some("optical-flow") => Some(SmoothSlowMotion::OpticalFlow),
            Some(other) => panic!("smooth {other}"),
        };
        for plans in case["plans"].as_array().unwrap() {
            let shutter = plans["shutter"].as_f64().unwrap();
            for (n, want) in plans["frames"].as_array().unwrap().iter().enumerate() {
                let got = plan_motion_blur(&c, n as i64, project, shutter, smooth);
                if want.get("error").is_some() {
                    assert!(
                        got.is_err(),
                        "{name} {shutter}: frame {n} must be refused, got {got:?}"
                    );
                    checked += 1;
                    continue;
                }
                let got = got.unwrap_or_else(|e| panic!("{name} {shutter}: frame {n}: {e}"));
                let at = format!("{name}, shutter {shutter}, frame {n}");
                assert_eq!(
                    got.start_frame.to_bits(),
                    bits(&want["startFrame"]),
                    "{at}: start {}",
                    got.start_frame
                );
                assert_eq!(
                    got.end_frame.to_bits(),
                    bits(&want["endFrame"]),
                    "{at}: end {}",
                    got.end_frame
                );
                assert_eq!(
                    got.frame_count,
                    want["frameCount"].as_i64().unwrap(),
                    "{at}: frame count"
                );
                let is_slow_motion = smooth.is_some() && got.end_frame - got.start_frame < 1.0;
                if shutter == 0.0 || is_slow_motion {
                    let samples = want["samples"].as_array().unwrap();
                    assert_eq!(
                        got.samples.len(),
                        samples.len(),
                        "{at}: samples {:?}",
                        got.samples
                    );
                    for (s, w) in got.samples.iter().zip(samples) {
                        assert_eq!(s.source_frame, w[0].as_i64().unwrap(), "{at}: source frame");
                        assert_eq!(
                            s.weight.to_bits(),
                            bits(&w[1]),
                            "{at}: weight {} vs {}",
                            s.weight,
                            w[1]
                        );
                        assert_eq!(
                            s.extent.to_bits(),
                            bits(&w[2]),
                            "{at}: extent {} vs {}",
                            s.extent,
                            w[2]
                        );
                    }
                } else {
                    // D24 / KFRM-7: Shutter window is centered at start_frame ([start - dur/2, start + dur/2])
                    // over each source frame's symmetric VectorBlur interval [k - 0.5, k + 0.5].
                    let duration = (shutter / 360.0) * (got.end_frame - got.start_frame);
                    let open = got.start_frame - duration / 2.0;
                    let close = got.start_frame + duration / 2.0;
                    assert!(!got.samples.is_empty(), "{at}: empty samples");
                    let weight_sum: f64 = got.samples.iter().map(|s| s.weight).sum();
                    let extent_sum: f64 = got.samples.iter().map(|s| s.extent).sum();
                    assert!(
                        (weight_sum - 1.0).abs() < 1e-9,
                        "{at}: weight sum {weight_sum}"
                    );
                    assert!(
                        (extent_sum - duration).abs() < 1e-9,
                        "{at}: extent sum {extent_sum} vs duration {duration}"
                    );
                    let mut weighted_mid = 0.0;
                    for (idx, s) in got.samples.iter().enumerate() {
                        if idx > 0 {
                            assert_eq!(
                                s.source_frame,
                                got.samples[idx - 1].source_frame + 1,
                                "{at}: non-consecutive source frames {:?}",
                                got.samples
                            );
                        }
                        let lo = (s.source_frame as f64 - 0.5).max(open);
                        let hi = (s.source_frame as f64 + 0.5).min(close);
                        let expected_overlap = (hi - lo).max(0.0);
                        assert!(
                            (s.extent - expected_overlap).abs() < 1e-9,
                            "{at}: frame {} extent {} vs {}",
                            s.source_frame,
                            s.extent,
                            expected_overlap
                        );
                        assert!(
                            (s.weight - expected_overlap / duration).abs() < 1e-9,
                            "{at}: frame {} weight {} vs {}",
                            s.source_frame,
                            s.weight,
                            expected_overlap / duration
                        );
                        weighted_mid += s.weight * 0.5 * (lo + hi);
                    }
                    assert!(
                        (weighted_mid - got.start_frame).abs() < 1e-9,
                        "{at}: shutter center {weighted_mid} vs start_frame {}",
                        got.start_frame
                    );
                }
                match want["flowPhase"].as_f64() {
                    None => assert_eq!(got.flow_phase, None, "{at}: phase"),
                    Some(p) => assert_eq!(
                        got.flow_phase.map(f64::to_bits),
                        Some(p.to_bits()),
                        "{at}: phase"
                    ),
                }
                checked += 1;
            }
        }
    }
    assert!(checked > 500, "{checked} plans");
}

#[test]
fn samples_are_restricted_to_the_file_as_0_1_11_restricts_them() {
    let fixture = fixture();
    let restrictions = fixture["restrictions"].as_array().expect("restrictions");
    assert!(restrictions.len() > 100);
    let mut compared = 0;
    for r in restrictions {
        let count = r["frameCount"].as_f64().unwrap();
        if count.fract() != 0.0 {
            continue;
        }
        let samples: Vec<MotionBlurSample> = r["samples"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| MotionBlurSample {
                source_frame: s[0].as_i64().unwrap(),
                weight: s[1].as_f64().unwrap(),
                extent: s[2].as_f64().unwrap(),
            })
            .collect();
        let got = restrict_to_source_range(&samples, count as i64);
        match (&r["result"], got) {
            (Value::Array(want), Ok(got)) => {
                assert_eq!(want.len(), got.len(), "{r}");
                for (w, g) in want.iter().zip(&got) {
                    assert_eq!(w[0].as_i64().unwrap(), g.source_frame, "{r}");
                    assert_eq!(w[1].as_f64().unwrap().to_bits(), g.weight.to_bits(), "{r}");
                    assert_eq!(w[2].as_f64().unwrap().to_bits(), g.extent.to_bits(), "{r}");
                }
            }
            (Value::Object(want), Err(e)) => {
                assert_eq!(want["error"].as_str().unwrap(), e.to_string(), "{r}")
            }
            (want, got) => panic!("0.1.11 answered {want}, the port {got:?}"),
        }
        compared += 1;
    }
    assert!(compared > 100);
}
