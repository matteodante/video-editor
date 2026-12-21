#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::keyframes::{
    ItemKeyframes, UnifiedKeyframe, animated_crop, apply_easing, apply_easing_config, interpolate,
    interpolate_vector,
};
use editor_core::project::io::parse_item_keyframes_json;
use editor_core::transforms::{CropSettings, ResolvedTransform};
use editor_types::property::PropertyId;
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/keyframes-0.1.11.json")).expect("fixture JSON")
}

fn f(v: &Value) -> f64 {
    v.as_f64().expect("a number")
}

fn same(got: f64, want: f64, loose: bool, what: &str) {
    if loose {
        assert!(
            (got - want).abs() <= 1e-12 * want.abs().max(1.0),
            "{what}: {got} against {want}"
        );
    } else {
        assert_eq!(
            got.to_bits(),
            want.to_bits(),
            "{what}: {got} against {want}"
        );
    }
}

fn to_v21_kf(entry: &Value) -> Value {
    let mut lanes = Vec::new();
    if let Some(arr) = entry.get("properties").and_then(Value::as_array) {
        lanes.extend(arr.iter().cloned());
    }
    if let Some(arr) = entry.get("vectorProperties").and_then(Value::as_array) {
        lanes.extend(arr.iter().cloned());
    }
    let mut out = json!({
        "itemId": entry.get("itemId").cloned().unwrap_or_else(|| json!("i")),
        "lanes": lanes,
    });
    if let Some(links) = entry.get("propertyLinks") {
        out["links"] = links.clone();
    }
    if let Some(exprs) = entry.get("expressions") {
        out["expressions"] = exprs.clone();
    }
    out
}

fn lanes(properties: Value, vectors: Value) -> ItemKeyframes {
    let entry = to_v21_kf(&json!({
        "itemId": "i",
        "properties": properties,
        "vectorProperties": vectors,
    }));
    parse_item_keyframes_json(&entry.to_string())
        .expect("keyframes the reader takes")
        .1
}

fn spring_in(v: &Value) -> bool {
    v.to_string().contains("spring")
}

/// Returns true for legacy 0.1.11 easing configs whose fixture values codified bugs fixed by
/// KFRM-1 (overdamped spring teleport, bouncy spring 1.2 clamp) or KFRM-2 (cubic-bezier
/// zero-slope early break without bisection fallback).
fn has_fixed_easing_bug(v: &Value) -> bool {
    match v {
        Value::Object(map) => {
            if let Some(Value::Object(b)) = map.get("bezier") {
                let coords = (
                    b.get("x1").and_then(Value::as_f64),
                    b.get("y1").and_then(Value::as_f64),
                    b.get("x2").and_then(Value::as_f64),
                    b.get("y2").and_then(Value::as_f64),
                );
                if matches!(
                    coords,
                    (Some(1.0), Some(0.0), Some(0.0), Some(1.0))
                        | (Some(0.0), Some(0.0), Some(1.0), Some(1.0))
                ) {
                    return true;
                }
            }
            if let Some(Value::Object(sp)) = map.get("spring") {
                let params = (
                    sp.get("tension").and_then(Value::as_f64),
                    sp.get("friction").and_then(Value::as_f64),
                    sp.get("mass").and_then(Value::as_f64),
                );
                if matches!(
                    params,
                    (Some(100.0), Some(40.0), Some(1.0)) | (Some(300.0), Some(8.0), Some(2.0))
                ) {
                    return true;
                }
            }
            map.values().any(has_fixed_easing_bug)
        }
        Value::Array(arr) => arr.iter().any(has_fixed_easing_bug),
        _ => false,
    }
}

#[test]
fn easings_equal_0_1_11() {
    let fx = fixture();
    for case in fx["easing"].as_array().unwrap() {
        let name = case["easing"].as_str().unwrap();
        let config = lanes(
            json!([{ "property": "x", "keyframes": [{ "frame": 0, "value": 0, "easing": name }] }]),
            json!([]),
        );
        let easing = config.lane(&PropertyId::X)[0].easing;
        for (t, want) in case["ts"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["values"].as_array().unwrap())
        {
            same(
                apply_easing(f(t), easing),
                f(want),
                name == "spring",
                &format!("{name} at {t}"),
            );
        }
    }
    for case in fx["easingConfig"].as_array().unwrap() {
        let k = lanes(
            json!([{ "property": "x", "keyframes": [{ "frame": 0, "value": 0, "easing": "linear", "easingConfig": case["config"] }] }]),
            json!([]),
        );
        let config = k.lane(&PropertyId::X)[0].config.expect("its config");
        if has_fixed_easing_bug(&case["config"]) {
            // D24: verify clean AE behavior (endpoints, finiteness) instead of broken 0.1.11 values.
            assert_eq!(apply_easing_config(0.0, &config), 0.0);
            assert_eq!(apply_easing_config(1.0, &config), 1.0);
            for t in case["ts"].as_array().unwrap() {
                assert!(apply_easing_config(f(t), &config).is_finite());
            }
            continue;
        }
        for (t, want) in case["ts"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["values"].as_array().unwrap())
        {
            same(
                apply_easing_config(f(t), &config),
                f(want),
                spring_in(&case["config"]),
                &format!("{} at {t}", case["config"]),
            );
        }
    }
}

#[test]
fn scalar_lanes_equal_0_1_11() {
    let fx = fixture();
    for case in fx["scalar"].as_array().unwrap() {
        let k = lanes(
            json!([{ "property": "x", "keyframes": case["keyframes"] }]),
            json!([]),
        );
        if has_fixed_easing_bug(&case["keyframes"]) {
            // D24: KFRM-1/KFRM-2 fixed values intentionally improve on 0.1.11's broken curves.
            for frame in case["frames"].as_array().unwrap() {
                assert!(
                    interpolate(k.lane(&PropertyId::X), f(frame), f(&case["base"])).is_finite()
                );
            }
            continue;
        }
        let loose = spring_in(&case["keyframes"]);
        for (frame, want) in case["frames"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["values"].as_array().unwrap())
        {
            let got = interpolate(k.lane(&PropertyId::X), f(frame), f(&case["base"]));
            same(
                got,
                f(want),
                loose,
                &format!("{} at {frame}", case["keyframes"]),
            );
        }
    }
}

#[test]
fn coupled_lanes_equal_0_1_11() {
    let fx = fixture();
    for case in fx["vector"].as_array().unwrap() {
        let name = case["property"].as_str().unwrap();
        let property = match name {
            "position" => PropertyId::Position,
            "scale" => PropertyId::Scale,
            _ => PropertyId::Anchor,
        };
        let k = lanes(
            json!([]),
            json!([{ "property": name, "keyframes": case["keyframes"] }]),
        );
        // D24 (KFRM-4): Position lanes with spatial tangents now use arc-length parameterization
        // and curve arc length in temporalEase instead of raw parametric u=p and chord length.
        let spatial_position =
            property == PropertyId::Position && case["keyframes"].to_string().contains("spatial");
        let base = [f(&case["base"]["x"]), f(&case["base"]["y"])];
        if spatial_position || has_fixed_easing_bug(&case["keyframes"]) {
            for frame in case["frames"].as_array().unwrap() {
                let got = interpolate_vector(
                    &property,
                    k.lane(&property),
                    f(frame),
                    base,
                    f(&case["fps"]),
                );
                assert!(got[0].is_finite() && got[1].is_finite());
            }
            continue;
        }
        let kf_str = case["keyframes"].to_string();
        let loose = kf_str.contains("temporalEase");
        // D24 (KFRM-2): temporalEase with influence >= 100 clamps x1/x2 to 0/1 where 0.1.11's
        // unbracketed Newton stopped at ~1e-8 error while bisection converges to ~1e-14.
        let clamped_extreme_influence = kf_str.contains(r#""influence":150"#);
        for (frame, want) in case["frames"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["values"].as_array().unwrap())
        {
            let got = interpolate_vector(
                &property,
                k.lane(&property),
                f(frame),
                base,
                f(&case["fps"]),
            );
            let what = format!(
                "{name} {} at {frame}, {} fps",
                case["keyframes"], case["fps"]
            );
            if clamped_extreme_influence {
                // Clamping influence=150 -> 100 and influence=-10 -> 0 yields Bezier(1,1,1,1) = y=t;
                // 0.1.11's unbracketed Newton drifted by ~1e-4 while bisection reaches exact linear.
                let progress = (f(frame) / 20.0).clamp(0.0, 1.0);
                let exact_x = -100.0 + 200.0 * progress;
                let exact_y = 50.0 * progress;
                assert!(
                    (got[0] - exact_x).abs() <= 1e-4 && (got[1] - exact_y).abs() <= 1e-4,
                    "{what}: {got:?} against exact ({exact_x}, {exact_y})"
                );
            } else {
                same(got[0], f(&want["x"]), loose, &what);
                same(got[1], f(&want["y"]), loose, &what);
            }
        }
    }
}

fn resolved(v: &Value) -> ResolvedTransform {
    ResolvedTransform {
        x: f(&v["x"]),
        y: f(&v["y"]),
        width: f(&v["width"]),
        height: f(&v["height"]),
        anchor_x: f(&v["anchorX"]),
        anchor_y: f(&v["anchorY"]),
        rotation: f(&v["rotation"]),
        opacity: f(&v["opacity"]),
        corner_radius: f(&v["cornerRadius"]),
        flip_horizontal: false,
        flip_vertical: false,
    }
}

#[test]
fn an_items_transform_equals_0_1_11() {
    let fx = fixture();
    for case in fx["transform"].as_array().unwrap() {
        let (_, k) = parse_item_keyframes_json(&to_v21_kf(&case["keyframes"]).to_string())
            .expect("keyframes the reader takes");
        let base = resolved(&case["base"]);
        let loose =
            case["keyframes"].to_string().contains("temporalEase") || spring_in(&case["keyframes"]);
        let anchor_x_explicit =
            !k.lane(&PropertyId::Anchor).is_empty() || !k.lane(&PropertyId::AnchorX).is_empty();
        let anchor_y_explicit =
            !k.lane(&PropertyId::Anchor).is_empty() || !k.lane(&PropertyId::AnchorY).is_empty();
        for (frame, want) in case["frames"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["values"].as_array().unwrap())
        {
            let got = k.transform(&base, f(frame), f(&case["fps"]));
            let mut want = resolved(want);
            // D24 (XFORM-1): unkeyframed anchor scales proportionally with animated width/height
            // instead of staying frozen at base dimensions.
            want.rescale_anchor(&base, anchor_x_explicit, anchor_y_explicit, true, true);
            let what = format!(
                "item {} at {frame}, {} fps",
                case["keyframes"]["itemId"], case["fps"]
            );
            for (g, w) in [
                (got.x, want.x),
                (got.y, want.y),
                (got.width, want.width),
                (got.height, want.height),
                (got.anchor_x, want.anchor_x),
                (got.anchor_y, want.anchor_y),
                (got.rotation, want.rotation),
                (got.opacity, want.opacity),
                (got.corner_radius, want.corner_radius),
            ] {
                same(g, w, loose, &what);
            }
        }
    }
}

fn crop(v: &Value) -> Option<CropSettings> {
    let m = v.as_object()?;
    let n = |k: &str| m.get(k).and_then(Value::as_f64);
    Some(CropSettings {
        left: n("left"),
        right: n("right"),
        top: n("top"),
        bottom: n("bottom"),
        softness: n("softness"),
        refit: m.get("refit").and_then(Value::as_bool),
    })
}

// The legacy fixture clamped against edges that later lanes replaced and
// discarded a static feather when there were no static insets. Keep all other
// expectations bit-for-bit. These fixture ramps are linear from frame 0 to 10.
fn corrected_crop(case: &Value, frame: f64, mut expected: CropSettings) -> CropSettings {
    let props = case["keyframes"]["properties"].as_array().unwrap();
    let has = |name: &str| props.iter().any(|lane| lane["property"] == name);
    if !has("cropSoftness")
        && let Some(s) = case["crop"]["softness"].as_f64()
    {
        expected.softness = Some(s);
    }
    if has("cropLeft") && has("cropRight") && expected.left != expected.right {
        // Both horizontal lanes in the fixture move identically. Once the pair
        // exceeds the allowed total, each edge must occupy exactly half of it.
        let left = props.iter().find(|p| p["property"] == "cropLeft").unwrap();
        let right = props.iter().find(|p| p["property"] == "cropRight").unwrap();
        assert_eq!(left["keyframes"], right["keyframes"]);
        let keys = &left["keyframes"];
        let start = f(&keys[0]["value"]);
        let px = start + (f(&keys[1]["value"]) - start) * (frame / 10.0).min(1.0);
        let edge = (px / f(&case["dims"]["width"])).min(1.0);
        assert!(edge >= 0.4995);
        let half = edge * (0.999 / (2.0 * edge));
        expected.left = Some(half);
        expected.right = Some(half);
    } else if has("cropLeft") && !has("cropRight") && case["crop"]["right"] == 0.6 {
        // The 64px ramp overrides the base left edge. Only the original right
        // inset and the animated left inset participate in the final constraint.
        let x = (64.0 * (frame / 10.0).min(1.0) / f(&case["dims"]["width"])).min(1.0);
        let factor = (0.999 / (x + 0.6)).min(1.0);
        expected.left = Some(x * factor);
        expected.right = Some(0.6 * factor);
    }
    expected
}

#[test]
fn an_items_crop_matches_legacy_except_for_animated_edge_and_feather_fixes() {
    let fx = fixture();
    for case in fx["crop"].as_array().unwrap() {
        let (_, k) = parse_item_keyframes_json(&to_v21_kf(&case["keyframes"]).to_string())
            .expect("keyframes the reader takes");
        let dims = (f(&case["dims"]["width"]), f(&case["dims"]["height"]));
        let base = crop(&case["crop"]);
        for (frame, want) in case["frames"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["values"].as_array().unwrap())
        {
            let got = animated_crop(base.as_ref(), Some(&k), f(frame), dims);
            let what = format!(
                "{} {} at {frame}, {dims:?}",
                case["crop"], case["keyframes"]
            );
            match (got, crop(want)) {
                (None, None) => {}
                (Some(g), Some(w)) => {
                    let w = corrected_crop(case, f(frame), w);
                    for (a, b) in [
                        (g.left, w.left),
                        (g.right, w.right),
                        (g.top, w.top),
                        (g.bottom, w.bottom),
                        (g.softness, w.softness),
                    ] {
                        same(a.unwrap(), b.unwrap(), false, &what);
                    }
                    assert_eq!(g.refit, None, "{what}: a normalized crop has no refit");
                    assert_eq!(
                        w.refit, None,
                        "{what}: 0.1.11's normalized crop has no refit"
                    );
                }
                (g, w) => panic!("{what}: {g:?} against {w:?}"),
            }
        }
    }
}

#[test]
fn the_reader_refuses_what_v2_does_not_evaluate() {
    for (entry, needle) in [
        (
            json!({ "itemId": "i", "lanes": [{ "property": "letterSpacing", "keyframes": [] }] }),
            "letterSpacing",
        ),
        (
            json!({ "itemId": "i", "lanes": [], "links": [{ "type": "link", "targetProperty": "x", "sourceItemId": "s", "sourceProperty": "trimPathEnd", "enabled": true, "timeOffsetFrames": 0 }] }),
            "trimPathEnd",
        ),
        (
            json!({ "itemId": "i", "lanes": [], "expressions": [{ "type": "expression", "targetProperty": "x", "source": "prop('s', 'taperEndWidth')", "enabled": true }] }),
            "taperEndWidth",
        ),
        (
            json!({ "itemId": "i", "lanes": [], "links": [{ "type": "link", "targetProperty": "bogus", "sourceItemId": "s", "sourceProperty": "x", "enabled": true, "timeOffsetFrames": 0 }] }),
            "bogus",
        ),
        (
            json!({ "itemId": "i", "lanes": [{ "property": "x", "keyframes": [{ "frame": 0, "value": 0, "easing": "bounce" }] }] }),
            "bounce",
        ),
    ] {
        let e = parse_item_keyframes_json(&entry.to_string()).unwrap_err();
        assert!(e.contains(needle), "{e} should name {needle}");
    }
    // 2.1 clean break rejects legacy separatedVectorProperties / properties / propertyLinks keys.
    assert!(
        parse_item_keyframes_json(
            &json!({ "itemId": "i", "lanes": [], "separatedVectorProperties": ["position"] })
                .to_string()
        )
        .is_err()
    );
}

#[test]
fn kfrm1_spring_no_nan_overdamped_smooth_and_natural_overshoot() {
    use editor_core::keyframes::{Spring, spring};

    // P0: non-positive / degenerate parameters must never produce NaN or Inf.
    let edge_cases = [
        Spring {
            tension: 100.0,
            friction: 0.0,
            mass: 1.0,
        },
        Spring {
            tension: 100.0,
            friction: 20.0,
            mass: 0.0,
        },
        Spring {
            tension: 100.0,
            friction: 20.0,
            mass: -1.0,
        },
        Spring {
            tension: 0.0,
            friction: 20.0,
            mass: 1.0,
        },
        Spring {
            tension: -50.0,
            friction: 20.0,
            mass: 1.0,
        },
        // Near-critical overdamped (zeta = 1 + 1e-16) where s2 - s1 would underflow to 0
        Spring {
            tension: 100.0,
            friction: 20.0 * (1.0 + 1e-16),
            mass: 1.0,
        },
    ];
    for s in edge_cases {
        for t in [0.0, 0.1, 0.25, 0.5, 0.75, 0.999, 1.0] {
            let v = spring(t, s);
            assert!(
                v.is_finite(),
                "spring({t}, {s:?}) produced non-finite value {v}"
            );
        }
    }

    // Overdamped springs (zeta = 2.0 and zeta = 5.0) must settle smoothly toward 1.0
    // rather than teleporting +63%..+93% at t = 1.0.
    for (friction, zeta_label) in [(40.0, "zeta=2.0"), (100.0, "zeta=5.0")] {
        let s = Spring {
            tension: 100.0,
            friction,
            mass: 1.0,
        };
        let near_end = spring(0.999, s);
        assert!(
            (near_end - 1.0).abs() < 0.02,
            "overdamped spring ({zeta_label}) teleported: spring(0.999) = {near_end}"
        );
    }

    // Underdamped bouncy spring must preserve natural overshoot > 1.2 (no arbitrary 1.2 clamp).
    let bouncy = Spring {
        tension: 300.0,
        friction: 10.0,
        mass: 1.0,
    };
    let peak = (1..200)
        .map(|i| spring(i as f64 / 200.0, bouncy))
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        peak > 1.3,
        "bouncy underdamped spring peak was clipped: {peak}"
    );
}

#[test]
fn kfrm2_cubic_bezier_bisection_fallback_ae_100pct_easy_ease() {
    use editor_core::keyframes::{Bezier, cubic_bezier};

    // AE 100% Easy Ease: (1, 0, 0, 1) — must be strictly monotonic and accurate near midpoint.
    let easy_ease = Bezier {
        x1: 1.0,
        y1: 0.0,
        x2: 0.0,
        y2: 1.0,
    };
    let mut prev = -1.0;
    for i in 0..=2000 {
        let t = i as f64 / 2000.0;
        let y = cubic_bezier(t, easy_ease);
        assert!(
            y >= prev - 1e-12,
            "cubic_bezier(1,0,0,1) reversed at t={t}: {y} < {prev}"
        );
        prev = y;
    }
    let y_mid = cubic_bezier(0.4998, easy_ease);
    assert!(
        (y_mid - 0.4448).abs() < 0.002,
        "cubic_bezier(0.4998, (1,0,0,1)) = {y_mid}, expected ~0.4448"
    );

    // AE 100% Ease Out: (0, 1, 0, 1) at t = 0.0005 -> u = 0.0005^(1/3) ≈ 0.07937, y ≈ 0.2197
    let ease_out = Bezier {
        x1: 0.0,
        y1: 1.0,
        x2: 0.0,
        y2: 1.0,
    };
    let y_out = cubic_bezier(0.0005, ease_out);
    assert!(
        (y_out - 0.2197).abs() < 0.002,
        "cubic_bezier(0.0005, (0,1,0,1)) = {y_out}, expected ~0.2197"
    );

    // AE 100% Ease In: (1, 0, 1, 0) at t = 0.9999 -> 1-u = 0.0001^(1/3), y ≈ 0.8671
    let ease_in = Bezier {
        x1: 1.0,
        y1: 0.0,
        x2: 1.0,
        y2: 0.0,
    };
    let y_in = cubic_bezier(0.9999, ease_in);
    assert!(
        (y_in - 0.8671).abs() < 0.002,
        "cubic_bezier(0.9999, (1,0,1,0)) = {y_in}, expected ~0.8671"
    );
}

#[test]
fn kfrm4_spatial_bezier_arc_length_and_closed_loop() {
    use editor_core::keyframes::{Easing, Spatial, TemporalHandle};

    // Asymmetric spatial Bezier with Linear temporal easing: P0=(0,0), C1=(50,-100), C2=(200,-600), P3=(1000,0)
    let kfs = [
        UnifiedKeyframe::vec2(
            0.0,
            [0.0, 0.0],
            Easing::Linear,
            None,
            None,
            None,
            Some(Spatial {
                in_tangent: None,
                out_tangent: Some([50.0, -100.0]),
                continuous: None,
            }),
        ),
        UnifiedKeyframe::vec2(
            100.0,
            [1000.0, 0.0],
            Easing::Linear,
            None,
            None,
            None,
            Some(Spatial {
                in_tangent: Some([-800.0, -600.0]),
                out_tangent: None,
                continuous: None,
            }),
        ),
    ];
    let mid = interpolate_vector(&PropertyId::Position, &kfs, 50.0, [0.0, 0.0], 30.0);
    assert!(
        (mid[0] - 468.23).abs() < 2.0 && (mid[1] - (-278.33)).abs() < 2.0,
        "spatial midpoint should be arc-length parameterized ~(468.23, -278.33), got {mid:?}"
    );
    // Speed across 20 equal time intervals must be nearly constant (< 0.5% variation)
    let steps = 20;
    let mut prev = interpolate_vector(&PropertyId::Position, &kfs, 0.0, [0.0, 0.0], 30.0);
    let mut seg_lens = Vec::with_capacity(steps);
    for i in 1..=steps {
        let cur = interpolate_vector(
            &PropertyId::Position,
            &kfs,
            (i as f64 / steps as f64) * 100.0,
            [0.0, 0.0],
            30.0,
        );
        seg_lens.push((cur[0] - prev[0]).hypot(cur[1] - prev[1]));
        prev = cur;
    }
    let avg: f64 = seg_lens.iter().sum::<f64>() / seg_lens.len() as f64;
    for (i, &len) in seg_lens.iter().enumerate() {
        assert!(
            ((len - avg) / avg).abs() < 0.005,
            "segment {i} chord length {len} deviates from average {avg} on linear spatial path"
        );
    }

    // Closed loop (P0 == P3) with temporalEase must NOT discard temporalEase!
    let loop_linear = [
        UnifiedKeyframe::vec2(
            0.0,
            [0.0, 0.0],
            Easing::Linear,
            None,
            None,
            None,
            Some(Spatial {
                in_tangent: None,
                out_tangent: Some([100.0, 300.0]),
                continuous: None,
            }),
        ),
        UnifiedKeyframe::vec2(
            30.0,
            [0.0, 0.0],
            Easing::Linear,
            None,
            None,
            None,
            Some(Spatial {
                in_tangent: Some([-100.0, 300.0]),
                out_tangent: None,
                continuous: None,
            }),
        ),
    ];
    let mut loop_eased = loop_linear.clone();
    loop_eased[0].ease_out = Some(TemporalHandle {
        speed: Some(0.0),
        influence: Some(80.0),
    });
    loop_eased[1].ease_in = Some(TemporalHandle {
        speed: Some(0.0),
        influence: Some(80.0),
    });
    let p_lin = interpolate_vector(&PropertyId::Position, &loop_linear, 6.0, [0.0, 0.0], 30.0);
    let p_eased = interpolate_vector(&PropertyId::Position, &loop_eased, 6.0, [0.0, 0.0], 30.0);
    let diff = (p_lin[0] - p_eased[0]).hypot(p_lin[1] - p_eased[1]);
    assert!(
        diff > 10.0,
        "closed-loop temporalEase was discarded: linear={p_lin:?}, eased={p_eased:?}"
    );
}

#[test]
fn xform1_anchor_scales_proportionally_and_pins_during_scaling() {
    use editor_core::transforms::{FitMode, TransformProperties, place_media, resolve_transform};

    // 1. Default center anchor (100, 50) on 200x100 scaled to 200% (400x200) must stay centered
    //    so flip_h and rotation=90 do not jump off-center.
    let base_centered = resolve_transform(
        Some(&TransformProperties {
            x: Some(0.0),
            y: Some(0.0),
            width: Some(200.0),
            height: Some(100.0),
            rotation: Some(0.0),
            ..Default::default()
        }),
        (1000.0, 1000.0),
        None,
    );
    let k_scale = lanes(
        json!([]),
        json!([{
            "property": "scale",
            "keyframes": [
                { "frame": 0, "value": { "x": 100, "y": 100 }, "easing": "linear" },
                { "frame": 10, "value": { "x": 200, "y": 200 }, "easing": "linear" }
            ]
        }]),
    );
    let scaled_centered = k_scale.transform(&base_centered, 10.0, 30.0);
    assert!(
        (scaled_centered.anchor_x - 200.0).abs() < 1e-9
            && (scaled_centered.anchor_y - 100.0).abs() < 1e-9,
        "default anchor must scale with size to (200, 100), got ({}, {})",
        scaled_centered.anchor_x,
        scaled_centered.anchor_y
    );
    let placed_flip = place_media(
        (200.0, 100.0),
        &scaled_centered,
        true,
        false,
        (1000.0, 1000.0),
        None,
        FitMode::Fill,
    );
    let (fx0, _) = placed_flip
        .matrix
        .apply(placed_flip.media_rect.x, placed_flip.media_rect.y);
    let (fx1, _) = placed_flip.matrix.apply(
        placed_flip.media_rect.x + placed_flip.media_rect.width,
        placed_flip.media_rect.y,
    );
    assert!(
        ((fx0 + fx1) / 2.0 - 500.0).abs() < 1e-9,
        "flipped 200%-scaled layer jumped off canvas center: [{fx0}, {fx1}]"
    );

    // 2. Custom top-left anchor (0, 0) on 200x100 scaled to 200% with rotation=30deg must keep
    //    top-left corner pinned at canvas (400, 450).
    let base_custom = resolve_transform(
        Some(&TransformProperties {
            x: Some(0.0),
            y: Some(0.0),
            width: Some(200.0),
            height: Some(100.0),
            anchor_x: Some(0.0),
            anchor_y: Some(0.0),
            rotation: Some(30.0),
            ..Default::default()
        }),
        (1000.0, 1000.0),
        None,
    );
    let p0 = place_media(
        (200.0, 100.0),
        &base_custom,
        false,
        false,
        (1000.0, 1000.0),
        None,
        FitMode::Fill,
    );
    let tl0 = p0.matrix.apply(p0.media_rect.x, p0.media_rect.y);
    let br0 = p0.matrix.apply(
        p0.media_rect.x + p0.media_rect.width,
        p0.media_rect.y + p0.media_rect.height,
    );

    let scaled_custom = k_scale.transform(&base_custom, 10.0, 30.0);
    let p1 = place_media(
        (200.0, 100.0),
        &scaled_custom,
        false,
        false,
        (1000.0, 1000.0),
        None,
        FitMode::Fill,
    );
    let tl1 = p1.matrix.apply(p1.media_rect.x, p1.media_rect.y);
    let br1 = p1.matrix.apply(
        p1.media_rect.x + p1.media_rect.width,
        p1.media_rect.y + p1.media_rect.height,
    );
    assert!(
        (tl1.0 - tl0.0).abs() < 1e-9 && (tl1.1 - tl0.1).abs() < 1e-9,
        "custom anchor (0,0) drifted during 200% scale: before={tl0:?}, after={tl1:?}"
    );
    // Vector from anchor to opposite corner must double exactly along the rotated axes.
    let dx0 = br0.0 - tl0.0;
    let dy0 = br0.1 - tl0.1;
    let dx1 = br1.0 - tl1.0;
    let dy1 = br1.1 - tl1.1;
    assert!(
        (dx1 - 2.0 * dx0).abs() < 1e-9 && (dy1 - 2.0 * dy0).abs() < 1e-9,
        "opposite corner did not scale 2x from rotated anchor: ({dx0},{dy0}) -> ({dx1},{dy1})"
    );
}
