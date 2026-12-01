//! Expressions, links and parents against 0.1.11's own answers (`tests/fixtures/transform-graph-0.1.11.json`, made by
//! `v2/tools/transform-graph-fixture.mjs` running studio/'s code): every expression's value and message, and every
//! item's resolved transform on small timelines at each frame, equal to the bit, except where `sin`, `cos` or `atan2` is
//! in the chain (an expression's `sin` and `cos`, a parent's matrix), whose last bits V8 and the C library may round
//! differently: there within 1e-12.

use editor_core::expression::{Context, Value, evaluate};
use serde_json::Value as Json;

fn fixture() -> Json {
    serde_json::from_str(include_str!("fixtures/transform-graph-0.1.11.json"))
        .expect("fixture JSON")
}

/// A number as the fixture writes it: a JSON number, or "-0".
fn num(v: &Json) -> f64 {
    match v {
        Json::String(s) if s == "-0" => -0.0,
        _ => v.as_f64().unwrap_or_else(|| panic!("a number: {v}")),
    }
}

fn value(v: &Json) -> Value {
    if v.is_object() {
        Value::Vector([num(&v["x"]), num(&v["y"])])
    } else {
        Value::Scalar(num(v))
    }
}

/// `got` equal to `want` to the bit (a zero's sign included), or within 1e-12 when `loose`.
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

fn same_value(got: Value, want: Value, loose: bool, what: &str) {
    match (got, want) {
        (Value::Scalar(g), Value::Scalar(w)) => same(g, w, loose, what),
        (Value::Vector([gx, gy]), Value::Vector([wx, wy])) => {
            same(gx, wx, loose, what);
            same(gy, wy, loose, what);
        }
        _ => panic!("{what}: {got:?} against {want:?}"),
    }
}

#[test]
fn expressions_equal_0_1_11() {
    let fx = fixture();
    let cases = fx["expressions"].as_array().unwrap();
    for case in cases {
        let source = case["source"].as_str().unwrap();
        let c = &case["context"];
        let mut resolve = |item: &str, property: &str| match (item, property) {
            ("a", "x") => Some(Value::Scalar(12.5)),
            ("a", "rotation") => Some(Value::Scalar(-30.0)),
            ("a", "position") => Some(Value::Vector([40.0, -20.0])),
            ("a", "scale") => Some(Value::Vector([150.0, 75.0])),
            ("b", "opacity") => Some(Value::Scalar(0.25)),
            _ => None,
        };
        let (got, error) = evaluate(
            source,
            &mut Context {
                pre_value: value(&c["preValue"]),
                global_frame: num(&c["globalFrame"]),
                fps: num(&c["fps"]),
                resolve: &mut resolve,
            },
        );
        let what = format!("`{}` with {c}", source.chars().take(60).collect::<String>());
        assert_eq!(
            error.as_deref(),
            case["error"].as_str(),
            "{what}: its message"
        );
        let loose = source.contains("sin") || source.contains("cos");
        same_value(got, value(&case["value"]), loose, &what);
    }
    assert!(
        cases.len() >= 500,
        "the fixture's expressions: {}",
        cases.len()
    );
}

mod timelines {
    use super::{fixture, num, same};
    use editor_core::graph::{Binding, Items, Node, Reference, world};
    use editor_core::keyframes::{ItemKeyframes, parse_item_keyframes};
    use editor_core::transforms::{ResolvedTransform, TransformProperties, resolve_transform};
    use serde_json::Value as Json;
    use std::collections::HashMap;

    struct Timeline {
        nodes: HashMap<String, (f64, ResolvedTransform, Option<Binding>)>,
        keyframes: HashMap<String, ItemKeyframes>,
    }

    impl Items for Timeline {
        fn node(&self, id: &str) -> Option<Node<'_>> {
            let (from, base, binding) = self.nodes.get(id)?;
            Some(Node {
                from: *from,
                base: *base,
                keyframes: self.keyframes.get(id),
                motion_layers: &[],
                motion_modifiers: &[],
                canvas: (320.0, 180.0),
                binding: binding.as_ref(),
                live: None,
            })
        }
    }

    fn opt(v: &Json, key: &str) -> Option<f64> {
        v.get(key).filter(|x| !x.is_null()).map(num)
    }

    /// A binding as stored, without the reader's check on the references' size (the fixture holds singular ones, which
    /// 0.1.11's resolver handles).
    fn binding(v: &Json) -> Binding {
        let r = |v: &Json| Reference {
            x: num(&v["x"]),
            y: num(&v["y"]),
            width: num(&v["width"]),
            height: num(&v["height"]),
            rotation: num(&v["rotation"]),
        };
        Binding {
            parent: v["parentItemId"].as_str().map(str::to_owned),
            parent_reference: v.get("parentReference").map(r),
            child_local: r(&v["childLocalReference"]),
            child_world: r(&v["childWorldReference"]),
        }
    }

    fn timeline(t: &Json) -> Timeline {
        let canvas = (num(&t["canvas"]["width"]), num(&t["canvas"]["height"]));
        let mut nodes = HashMap::new();
        for item in t["items"].as_array().unwrap() {
            let tr = &item["transform"];
            let stored = TransformProperties {
                x: opt(tr, "x"),
                y: opt(tr, "y"),
                width: opt(tr, "width"),
                height: opt(tr, "height"),
                anchor_x: opt(tr, "anchorX"),
                anchor_y: opt(tr, "anchorY"),
                rotation: opt(tr, "rotation"),
                opacity: opt(tr, "opacity"),
                corner_radius: opt(tr, "cornerRadius"),
                ..TransformProperties::default()
            };
            let source = match item["type"].as_str() {
                Some("image") => Some((num(&item["sourceWidth"]), num(&item["sourceHeight"]))),
                _ => None,
            };
            let base = resolve_transform(Some(&stored), canvas, source);
            let parent = item.get("transformParent").map(binding);
            nodes.insert(
                item["id"].as_str().unwrap().to_owned(),
                (num(&item["from"]), base, parent),
            );
        }
        let keyframes = t["keyframes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| parse_item_keyframes(k).expect("keyframes the reader takes"))
            .collect();
        Timeline { nodes, keyframes }
    }

    #[test]
    fn transforms_equal_0_1_11() {
        let fx = fixture();
        let mut values = 0;
        for t in fx["timelines"].as_array().unwrap() {
            let name = t["name"].as_str().unwrap();
            let graph = timeline(t);
            let fps = num(&t["canvas"]["fps"]);
            let parented = t["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i.get("transformParent").is_some());
            let kf_str = t["keyframes"].to_string();
            let has_trig =
                kf_str.contains("sin(") || kf_str.contains("cos(") || kf_str.contains("atan2(");
            let loose = parented || has_trig;
            for (id, wants) in t["values"].as_object().unwrap() {
                for (frame, want) in t["frames"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .zip(wants.as_array().unwrap())
                {
                    let got = world(&graph, id, num(frame), fps).expect("an item of the timeline");
                    let what = format!("{name}: `{id}` at frame {frame}");
                    for (field, g) in [
                        ("x", got.x),
                        ("y", got.y),
                        ("width", got.width),
                        ("height", got.height),
                        ("anchorX", got.anchor_x),
                        ("anchorY", got.anchor_y),
                        ("rotation", got.rotation),
                        ("opacity", got.opacity),
                        ("cornerRadius", got.corner_radius),
                    ] {
                        // A parent's matrix or expression with cos/sin/atan2 can differ by 1 ULP across
                        // platforms (glibc vs macOS libm vs V8); every other value matches to the bit.
                        same(g, num(&want[field]), loose, &format!("{what}: {field}"));
                        values += 1;
                    }
                }
            }
        }
        assert!(values > 2000, "values compared: {values}");
    }
}
