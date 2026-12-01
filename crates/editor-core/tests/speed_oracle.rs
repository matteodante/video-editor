//! The Rust time mapping against 0.1.11's own answers (`tests/fixtures/speed-0.1.11.json`, made by
//! `v2/tools/speed-fixture.ts` running studio/'s code): every chosen frame and exact fraction equal, every double equal
//! to its bits.

use editor_core::time::{Rate, exact_speed};
use editor_core::timeline::speed::{Ease, EaseSlice, SpeedCurve, SpeedKey};
use serde_json::Value;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/speed-0.1.11.json")).expect("fixture JSON")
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

fn frac(v: &Value) -> (String, String) {
    (
        v[0].as_str().unwrap().to_string(),
        v[1].as_str().unwrap().to_string(),
    )
}

#[test]
fn stored_speeds_read_back_as_0_1_11_reads_them() {
    for s in fixture()["exactSpeeds"].as_array().unwrap() {
        let f = exact_speed(s["value"].as_f64().unwrap());
        assert_eq!(
            (f.num.to_string(), f.den.to_string()),
            frac(&s["fraction"]),
            "exact_speed({})",
            s["value"]
        );
    }
}

#[test]
fn every_curve_maps_time_exactly_as_0_1_11() {
    let f = fixture();
    let mut checked = 0usize;
    for case in f["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let c = curve(&case["keys"]);
        let (source, project) = (rate(&case["sourceRate"]), rate(&case["projectRate"]));
        let start = case["sourceStart"].as_i64().unwrap();
        assert_eq!(
            c.average_speed().to_bits(),
            case["averageSpeed"].as_f64().unwrap().to_bits(),
            "{name}: average speed"
        );
        let frames = case["area"].as_array().unwrap().len();
        for n in 0..frames {
            let want_area = case["area"][n].as_f64().unwrap();
            assert_eq!(
                c.area_at(n as f64).to_bits(),
                want_area.to_bits(),
                "{name}: area at {n}: {} vs {want_area}",
                c.area_at(n as f64)
            );
            let want_speed = case["speed"][n].as_f64().unwrap();
            assert_eq!(
                c.speed_at(n as f64).to_bits(),
                want_speed.to_bits(),
                "{name}: speed at {n}"
            );
            assert_eq!(
                c.source_frame_at(n as i64, start, source, project),
                case["sourceFrame"][n].as_i64().unwrap(),
                "{name}: source frame at {n}"
            );
            let ea = c.exact_area_at(n as i64);
            assert_eq!(
                (ea.num.to_string(), ea.den.to_string()),
                frac(&case["exactArea"][n]),
                "{name}: exact area at {n}"
            );
            let es = c.exact_speed_at(n as i64);
            assert_eq!(
                (es.num.to_string(), es.den.to_string()),
                frac(&case["exactSpeed"][n]),
                "{name}: exact speed at {n}"
            );
            checked += 1;
        }
        for p in case["atFractionalFrames"].as_array().unwrap() {
            let frame = p["frame"].as_f64().unwrap();
            assert_eq!(
                c.area_at(frame).to_bits(),
                p["area"].as_f64().unwrap().to_bits(),
                "{name}: area at {frame}"
            );
            assert_eq!(
                c.speed_at(frame).to_bits(),
                p["speed"].as_f64().unwrap().to_bits(),
                "{name}: speed at {frame}"
            );
        }
        for p in case["frameAtArea"].as_array().unwrap() {
            let area = p["area"].as_f64().unwrap();
            assert_eq!(
                c.frame_at_area(area).to_bits(),
                p["frame"].as_f64().unwrap().to_bits(),
                "{name}: frame at area {area}"
            );
        }
        for p in case["timelineFramesForSource"].as_array().unwrap() {
            let s = p["sourceFrames"].as_i64().unwrap();
            assert_eq!(
                c.timeline_frames_for_source(s, source, project),
                p["frames"].as_i64().unwrap(),
                "{name}: timeline frames for {s} source frames"
            );
        }
    }
    assert!(checked > 2500, "only {checked} frames checked");
}
