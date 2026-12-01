//! Keyframes against 0.1.11's own answers (`tests/fixtures/keyframes-0.1.11.json`, made by
//! `v2/tools/keyframes-fixture.mjs` running studio/'s code): easings, scalar and coupled lanes, an item's transform and
//! its crop, every value equal to its bits, except where `exp`, `cos`, `sin` or `hypot` is in the chain (a spring, a
//! temporal ease), whose last bits V8 and Rust's libm may round differently: there within 1e-12.

use editor_core::keyframes::{
    ItemKeyframes, Property, VectorProperty, animated_crop, apply_easing, apply_easing_config,
    interpolate, interpolate_vector, parse_item_keyframes,
};
use editor_core::transforms::{CropSettings, ResolvedTransform};
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/keyframes-0.1.11.json")).expect("fixture JSON")
}

fn f(v: &Value) -> f64 {
    v.as_f64().expect("a number")
}

/// `got` equal to `want` to the bit, or within 1e-12 when the chain runs through a transcendental function.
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

/// A lane's keyframes as an item's keyframes entry would hold them, through the reader.
fn lanes(properties: Value, vectors: Value) -> ItemKeyframes {
    parse_item_keyframes(
        &json!({ "itemId": "i", "properties": properties, "vectorProperties": vectors }),
    )
    .expect("keyframes the reader takes")
    .1
}

fn spring_in(v: &Value) -> bool {
    v.to_string().contains("spring")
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
        let easing = config.lane(Property::X)[0].easing;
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
        let config = k.lane(Property::X)[0].config.expect("its config");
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
        let loose = spring_in(&case["keyframes"]);
        for (frame, want) in case["frames"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["values"].as_array().unwrap())
        {
            let got = interpolate(k.lane(Property::X), f(frame), f(&case["base"]));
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
            "position" => VectorProperty::Position,
            "scale" => VectorProperty::Scale,
            _ => VectorProperty::Anchor,
        };
        let k = lanes(
            json!([]),
            json!([{ "property": name, "keyframes": case["keyframes"] }]),
        );
        let loose = case["keyframes"].to_string().contains("temporalEase");
        let base = [f(&case["base"]["x"]), f(&case["base"]["y"])];
        for (frame, want) in case["frames"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["values"].as_array().unwrap())
        {
            let got = interpolate_vector(
                property,
                k.vector_lane(property),
                f(frame),
                base,
                f(&case["fps"]),
            );
            let what = format!(
                "{name} {} at {frame}, {} fps",
                case["keyframes"], case["fps"]
            );
            same(got[0], f(&want["x"]), loose, &what);
            same(got[1], f(&want["y"]), loose, &what);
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
    }
}

#[test]
fn an_items_transform_equals_0_1_11() {
    let fx = fixture();
    for case in fx["transform"].as_array().unwrap() {
        let (_, k) = parse_item_keyframes(&case["keyframes"]).expect("keyframes the reader takes");
        let base = resolved(&case["base"]);
        let loose =
            case["keyframes"].to_string().contains("temporalEase") || spring_in(&case["keyframes"]);
        for (frame, want) in case["frames"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["values"].as_array().unwrap())
        {
            let got = k.transform(&base, f(frame), f(&case["fps"]));
            let want = resolved(want);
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

#[test]
fn an_items_crop_equals_0_1_11() {
    let fx = fixture();
    for case in fx["crop"].as_array().unwrap() {
        let (_, k) = parse_item_keyframes(&case["keyframes"]).expect("keyframes the reader takes");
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
            json!({ "itemId": "i", "properties": [{ "property": "letterSpacing", "keyframes": [] }] }),
            "letterSpacing",
        ),
        // a link or an expression on a shape's property while enabled, a property 0.1.11 does not have
        (
            json!({ "itemId": "i", "properties": [], "propertyLinks": [{ "type": "link", "targetProperty": "x", "sourceItemId": "s", "sourceProperty": "trimPathEnd", "enabled": true, "timeOffsetFrames": 0 }] }),
            "trimPathEnd",
        ),
        (
            json!({ "itemId": "i", "properties": [], "expressions": [{ "type": "expression", "targetProperty": "x", "source": "prop('s', 'taperEndWidth')", "enabled": true }] }),
            "taperEndWidth",
        ),
        (
            json!({ "itemId": "i", "properties": [], "propertyLinks": [{ "type": "link", "targetProperty": "bogus", "sourceItemId": "s", "sourceProperty": "x", "enabled": true, "timeOffsetFrames": 0 }] }),
            "bogus",
        ),
        (
            json!({ "itemId": "i", "properties": [{ "property": "x", "keyframes": [{ "frame": 0, "value": 0, "easing": "bounce" }] }] }),
            "bounce",
        ),
    ] {
        let e = parse_item_keyframes(&entry).unwrap_err();
        assert!(e.contains(needle), "{e} should name {needle}");
    }
    // the editor's own flags are taken and ignored
    assert!(
        parse_item_keyframes(&json!({ "itemId": "i", "animationVersion": 2, "properties": [], "separatedVectorProperties": ["position"] }))
            .is_ok()
    );
}
