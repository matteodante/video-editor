#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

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

#[test]
fn kfrm6_linear_ramp_timeline_frames_for_source_exact_no_off_by_one() {
    let c = SpeedCurve::new(vec![
        SpeedKey {
            frame: 0,
            speed: 0.1,
            ease: Some(Ease::Linear),
            ease_slice: None,
        },
        SpeedKey {
            frame: 30,
            speed: 0.7,
            ease: None,
            ease_slice: None,
        },
    ])
    .unwrap();
    let r30 = Rate::new(30, 1);
    assert_eq!(c.source_frame_at(30, 0, r30, r30), 12);
    assert_eq!(
        c.timeline_frames_for_source(12, r30, r30),
        30,
        "linear ramp 0.1x->0.7x over 30 frames integrates to exact 12 source frames"
    );
}

#[test]
fn kfrm5_video_trim_start_and_offset_populate_clip_timing_source_start() {
    use editor_core::project::{Content, Project};
    use editor_core::timeline::motion_blur::plan_motion_blur;
    use editor_core::timeline::video::source_frame;
    use serde_json::json;

    let make = |extra_field: &str, val: i64| {
        let mut item = json!({
            "id": "v1",
            "trackId": "t0",
            "from": 10,
            "durationInFrames": 60,
            "type": "video",
            "mediaId": "m1",
            "sourceWidth": 1920,
            "sourceHeight": 1080,
            "src": "file:///clip.mp4",
            "sourceFps": 30,
            "sourceDuration": 300,
            "speed": 1,
            "volume": 0
        });
        item[extra_field] = json!(val);
        Project::parse(
            &json!({
                "schemaVersion": "2.1",
                "metadata": { "width": 1920, "height": 1080, "fps": 30 },
                "timeline": {
                    "tracks": [{ "id": "t0", "name": "V1", "order": 0 }],
                    "items": [item],
                    "transitions": [],
                    "keyframes": [],
                    "compositions": []
                }
            })
            .to_string(),
        )
        .unwrap()
    };

    let p_trim = make("trimStart", 100);
    let Content::Video {
        clip,
        embedded_audio,
        ..
    } = &p_trim.timeline.layer("v1").unwrap().content
    else {
        panic!("expected video");
    };
    assert_eq!(clip.timing.source_start, Some(100.0));
    assert_eq!(source_frame(clip, clip.from, 30.0), 100);
    assert_eq!(embedded_audio.source_start_exact, 100.0);
    let mb = plan_motion_blur(&clip.timing, 0, Rate::new(30, 1), 180.0, None).unwrap();
    assert!(
        (mb.start_frame - 100.0).abs() < 1e-6,
        "motion blur should start at trimStart 100.0, got {}",
        mb.start_frame
    );

    let p_off = make("offset", 25);
    let Content::Video { clip, .. } = &p_off.timeline.layer("v1").unwrap().content else {
        panic!("expected video");
    };
    assert_eq!(clip.timing.source_start, Some(25.0));
    assert_eq!(source_frame(clip, clip.from, 30.0), 25);
}
