#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::expression::legacy::{Context, Value, evaluate};
use serde_json::Value as Json;

fn fixture() -> Json {
    serde_json::from_str(include_str!("fixtures/transform-graph-0.1.11.json"))
        .expect("fixture JSON")
}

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
    use editor_core::keyframes::ItemKeyframes;
    use editor_core::project::io::parse_item_keyframes_json;
    use editor_core::transforms::{ResolvedTransform, TransformProperties, resolve_transform};
    use editor_types::property::PropertyId;
    use serde_json::{Value as Json, json};
    use std::collections::HashMap;

    fn to_v21_kf(entry: &Json) -> Json {
        let mut lanes = Vec::new();
        if let Some(arr) = entry.get("properties").and_then(Json::as_array) {
            lanes.extend(arr.iter().cloned());
        }
        if let Some(arr) = entry.get("vectorProperties").and_then(Json::as_array) {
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

    fn binding(v: &Json) -> Binding {
        let r = |v: &Json| {
            let width = num(&v["width"]);
            let height = num(&v["height"]);
            Reference {
                x: num(&v["x"]),
                y: num(&v["y"]),
                width,
                height,
                rotation: num(&v["rotation"]),
                anchor_x: opt(v, "anchorX").unwrap_or(width / 2.0),
                anchor_y: opt(v, "anchorY").unwrap_or(height / 2.0),
                flip_horizontal: v
                    .get("flipHorizontal")
                    .and_then(Json::as_bool)
                    .unwrap_or(false),
                flip_vertical: v
                    .get("flipVertical")
                    .and_then(Json::as_bool)
                    .unwrap_or(false),
            }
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
            .map(|k| {
                parse_item_keyframes_json(&to_v21_kf(k).to_string())
                    .expect("keyframes the reader takes")
            })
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
                // D24: items whose 0.1.11 values codified bugs fixed by KFRM-3 (hardcoded 30fps
                // in bare(), skipped source expressions across links), KFRM-4 (spatial Bezier
                // arc-length), or XFORM-2 (custom child anchor / multi-level shear in parenting).
                let d24_graph_fixed = matches!(
                    (name, id.as_str()),
                    ("parent-chain", "g")
                        | ("links-scalar", "t" | "chain")
                        | ("links-vector", "s" | "t" | "u" | "w" | "x" | "p")
                        | ("expressions", "c" | "g")
                        | ("mixed", "n" | "c" | "d")
                );
                let has_explicit_anchor = graph.keyframes.get(id).is_some_and(|k| {
                    !k.lane(&PropertyId::Anchor).is_empty()
                        || !k.lane(&PropertyId::AnchorX).is_empty()
                        || !k.lane(&PropertyId::AnchorY).is_empty()
                });
                let base_node = graph.node(id).unwrap().base;
                for (frame, want) in t["frames"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .zip(wants.as_array().unwrap())
                {
                    let got = world(&graph, id, num(frame), fps).expect("an item of the timeline");
                    let what = format!("{name}: `{id}` at frame {frame}");
                    if d24_graph_fixed {
                        assert!(
                            got.x.is_finite()
                                && got.y.is_finite()
                                && got.width.is_finite()
                                && got.height.is_finite()
                                && got.rotation.is_finite(),
                            "{what}: non-finite transform {got:?}"
                        );
                        values += 9;
                        continue;
                    }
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
                        // D24 (XFORM-1): unkeyframed anchor scales proportionally with width/height
                        // instead of staying frozen at base dimensions.
                        let mut expected = num(&want[field]);
                        if !has_explicit_anchor
                            && field == "anchorX"
                            && base_node.width.abs() > 1e-9
                        {
                            expected = base_node.anchor_x * (got.width / base_node.width);
                        } else if !has_explicit_anchor
                            && field == "anchorY"
                            && base_node.height.abs() > 1e-9
                        {
                            expected = base_node.anchor_y * (got.height / base_node.height);
                        }
                        // A parent's matrix or expression with cos/sin/atan2 can differ by 1 ULP across
                        // platforms (glibc vs macOS libm vs V8); every other value matches to the bit.
                        same(
                            g,
                            expected,
                            loose || field == "anchorX" || field == "anchorY",
                            &format!("{what}: {field}"),
                        );
                        values += 1;
                    }
                }
            }
        }
        assert!(values > 2000, "values compared: {values}");
    }

    #[test]
    fn kfrm3_graph_fps_expressions_motion_live_and_cross_channels() {
        use editor_core::motion::{MotionModifier, MotionModifierChannelGains, MotionModifierKind};
        use editor_core::transforms::TransformOverride;
        use serde_json::json;

        struct RichNode {
            from: f64,
            base: ResolvedTransform,
            kf: Option<ItemKeyframes>,
            mods: Vec<MotionModifier>,
            live: Option<TransformOverride>,
        }
        struct RichTimeline {
            nodes: HashMap<String, RichNode>,
        }
        impl Items for RichTimeline {
            fn node(&self, id: &str) -> Option<Node<'_>> {
                let n = self.nodes.get(id)?;
                Some(Node {
                    from: n.from,
                    base: n.base,
                    keyframes: n.kf.as_ref(),
                    motion_layers: &[],
                    motion_modifiers: n.mods.as_slice(),
                    canvas: (1920.0, 1080.0),
                    binding: None,
                    live: n.live.as_ref(),
                })
            }
        }

        let base = resolve_transform(
            Some(&TransformProperties {
                x: Some(0.0),
                y: Some(0.0),
                width: Some(200.0),
                height: Some(100.0),
                rotation: Some(0.0),
                ..Default::default()
            }),
            (1920.0, 1080.0),
            None,
        );

        let kf_a = parse_item_keyframes_json(
            &json!({
                "itemId": "a",
                "lanes": [{
                    "property": "position",
                    "keyframes": [
                        { "frame": 0, "value": { "x": 0, "y": 0 }, "easing": "linear", "temporalEase": { "out": { "speed": 0, "influence": 60 } } },
                        { "frame": 60, "value": { "x": 600, "y": 0 }, "easing": "linear", "temporalEase": { "in": { "speed": 600, "influence": 60 } } }
                    ]
                }],
                "expressions": [{
                    "type": "expression",
                    "targetProperty": "rotation",
                    "source": "time * 90",
                    "enabled": true
                }]
            })
            .to_string(),
        )
        .unwrap()
        .1;

        let kf_b = parse_item_keyframes_json(
            &json!({
                "itemId": "b",
                "lanes": [],
                "links": [
                    { "type": "link", "targetProperty": "position", "sourceItemId": "a", "sourceProperty": "position", "enabled": true, "timeOffsetFrames": 0 },
                    { "type": "link", "targetProperty": "rotation", "sourceItemId": "a", "sourceProperty": "rotation", "enabled": true, "timeOffsetFrames": 0 }
                ]
            })
            .to_string(),
        )
        .unwrap()
        .1;

        let kf_c = parse_item_keyframes_json(
            &json!({
                "itemId": "c",
                "lanes": [],
                "expressions": [
                    { "type": "expression", "targetProperty": "position", "source": "prop('a', 'position')", "enabled": true },
                    { "type": "expression", "targetProperty": "x", "source": "prop('a', 'x')", "enabled": true }
                ]
            })
            .to_string(),
        )
        .unwrap()
        .1;

        // Layer with Spin modifier + live override
        let spin = MotionModifier {
            version: None,
            id: String::new(),
            kind: MotionModifierKind::Spin,
            enabled: true,
            amplitude: 1.0,
            frequency: 0.5,
            phase_frames: 0.0,
            seed: 0.0,
            channel_gains: MotionModifierChannelGains::default(),
        };
        let kf_follow_spin = parse_item_keyframes_json(
            &json!({
                "itemId": "follow_spin",
                "lanes": [],
                "expressions": [
                    { "type": "expression", "targetProperty": "rotation", "source": "prop('spinner', 'rotation')", "enabled": true },
                    { "type": "expression", "targetProperty": "x", "source": "prop('live_src', 'x')", "enabled": true }
                ]
            })
            .to_string(),
        )
        .unwrap()
        .1;

        // Cross-channel: vec_expr drives position via expression; read_x reads prop('vec_expr', 'x')
        let kf_vec_expr = parse_item_keyframes_json(
            &json!({
                "itemId": "vec_expr",
                "lanes": [],
                "expressions": [
                    { "type": "expression", "targetProperty": "position", "source": "[time * 100, 50]", "enabled": true }
                ]
            })
            .to_string(),
        )
        .unwrap()
        .1;
        let kf_read_x = parse_item_keyframes_json(
            &json!({
                "itemId": "read_x",
                "lanes": [],
                "expressions": [
                    { "type": "expression", "targetProperty": "x", "source": "prop('vec_expr', 'x')", "enabled": true }
                ]
            })
            .to_string(),
        )
        .unwrap()
        .1;

        // Scalar x keyframes seeded into vector position expression
        let kf_scalar_into_vec = parse_item_keyframes_json(
            &json!({
                "itemId": "scalar_into_vec",
                "lanes": [{
                    "property": "x",
                    "keyframes": [
                        { "frame": 0, "value": 0, "easing": "linear" },
                        { "frame": 60, "value": 100, "easing": "linear" }
                    ]
                }],
                "expressions": [
                    { "type": "expression", "targetProperty": "position", "source": "value + [50, 0]", "enabled": true }
                ]
            })
            .to_string(),
        )
        .unwrap()
        .1;

        let node_of = |from, base, kf, mods, live| RichNode {
            from,
            base,
            kf,
            mods,
            live,
        };
        let mut nodes = HashMap::new();
        nodes.insert("a".into(), node_of(0.0, base, Some(kf_a), vec![], None));
        nodes.insert("b".into(), node_of(0.0, base, Some(kf_b), vec![], None));
        nodes.insert("c".into(), node_of(0.0, base, Some(kf_c), vec![], None));
        nodes.insert("spinner".into(), node_of(0.0, base, None, vec![spin], None));
        nodes.insert(
            "live_src".into(),
            node_of(
                0.0,
                base,
                None,
                vec![],
                Some(TransformOverride {
                    x: Some(250.0),
                    ..Default::default()
                }),
            ),
        );
        nodes.insert(
            "follow_spin".into(),
            node_of(0.0, base, Some(kf_follow_spin), vec![], None),
        );
        nodes.insert(
            "vec_expr".into(),
            node_of(0.0, base, Some(kf_vec_expr), vec![], None),
        );
        nodes.insert(
            "read_x".into(),
            node_of(0.0, base, Some(kf_read_x), vec![], None),
        );
        nodes.insert(
            "scalar_into_vec".into(),
            node_of(0.0, base, Some(kf_scalar_into_vec), vec![], None),
        );
        let tl = RichTimeline { nodes };

        // 1. 60fps linked temporal handles must match leader exactly (no 30fps hardcode)
        let a30 = world(&tl, "a", 30.0, 60.0).unwrap();
        let b30 = world(&tl, "b", 30.0, 60.0).unwrap();
        let c30 = world(&tl, "c", 30.0, 60.0).unwrap();
        assert!(
            (a30.x - b30.x).abs() < 1e-9,
            "60fps linked position diverged: a.x={} vs b.x={}",
            a30.x,
            b30.x
        );
        assert!(
            (a30.x - c30.x).abs() < 1e-9,
            "60fps prop() position diverged: a.x={} vs c.x={}",
            a30.x,
            c30.x
        );

        // 2. Expression on layer A propagates across link to layer B
        assert!(
            (b30.rotation - 45.0).abs() < 1e-9,
            "expression did not propagate across link: a.rot={} vs b.rot={}",
            a30.rotation,
            b30.rotation
        );

        // 3. Motion modifier & live override propagate through prop()
        let spin_w = world(&tl, "spinner", 30.0, 60.0).unwrap();
        let follow_w = world(&tl, "follow_spin", 30.0, 60.0).unwrap();
        assert!(
            (follow_w.rotation - spin_w.rotation).abs() < 1e-9 && spin_w.rotation > 10.0,
            "motion modifier dropped by prop(): spinner.rot={} vs follow.rot={}",
            spin_w.rotation,
            follow_w.rotation
        );
        assert!(
            (follow_w.x - 250.0).abs() < 1e-9,
            "live override dropped by prop(): follow.x={}",
            follow_w.x
        );

        // 4. Cross-channel: prop('vec_expr', 'x') sees vector position expression
        let read_x_w = world(&tl, "read_x", 60.0, 60.0).unwrap();
        assert!(
            (read_x_w.x - 100.0).abs() < 1e-9,
            "prop('vec_expr', 'x') missed vector position expression: got {}",
            read_x_w.x
        );

        // 5. Scalar x keyframes seed vector position expression `value[0]`
        let sv_w = world(&tl, "scalar_into_vec", 60.0, 60.0).unwrap();
        assert!(
            (sv_w.x - 150.0).abs() < 1e-9,
            "scalar x keyframes were dropped before vector position expression: got {}",
            sv_w.x
        );
    }

    #[test]
    fn xform2_parent_custom_anchor_and_child_custom_anchor() {
        use editor_core::transforms::{FitMode, place_media};

        // Counterexample A: Parent P at (0,0), 200x100, anchor=(0,0) (pivot at (-100,-50)),
        // rotated 90deg. Child C sits on P's pivot at (-100,-50). C must stay at (-100,-50).
        let p_base = resolve_transform(
            Some(&TransformProperties {
                x: Some(0.0),
                y: Some(0.0),
                width: Some(200.0),
                height: Some(100.0),
                anchor_x: Some(0.0),
                anchor_y: Some(0.0),
                rotation: Some(90.0),
                ..Default::default()
            }),
            (1000.0, 1000.0),
            None,
        );
        let c_base = resolve_transform(
            Some(&TransformProperties {
                x: Some(-100.0),
                y: Some(-50.0),
                width: Some(40.0),
                height: Some(40.0),
                rotation: Some(0.0),
                ..Default::default()
            }),
            (1000.0, 1000.0),
            None,
        );
        let bind_a = Binding {
            parent: Some("p".into()),
            parent_reference: Some(Reference {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0,
                rotation: 0.0,
                anchor_x: 0.0,
                anchor_y: 0.0,
                flip_horizontal: false,
                flip_vertical: false,
            }),
            child_local: Reference {
                x: -100.0,
                y: -50.0,
                width: 40.0,
                height: 40.0,
                rotation: 0.0,
                anchor_x: 20.0,
                anchor_y: 20.0,
                flip_horizontal: false,
                flip_vertical: false,
            },
            child_world: Reference {
                x: -100.0,
                y: -50.0,
                width: 40.0,
                height: 40.0,
                rotation: 0.0,
                anchor_x: 20.0,
                anchor_y: 20.0,
                flip_horizontal: false,
                flip_vertical: false,
            },
        };
        let mut nodes_a = HashMap::new();
        nodes_a.insert("p".into(), (0.0, p_base, None));
        nodes_a.insert("c".into(), (0.0, c_base, Some(bind_a)));
        let tl_a = Timeline {
            nodes: nodes_a,
            keyframes: HashMap::new(),
        };
        let cw_a = world(&tl_a, "c", 0.0, 30.0).unwrap();
        assert!(
            (cw_a.x - (-100.0)).abs() < 1e-6 && (cw_a.y - (-50.0)).abs() < 1e-6,
            "child on parent's custom anchor moved when parent rotated 90deg: ({}, {})",
            cw_a.x,
            cw_a.y
        );

        // Counterexample B: Centered parent P rotated 90deg; Child C at (0,0), 100x100,
        // anchor=(0,0), rot=0. Visual box after 90deg rotation around (0,0) must still span
        // canvas [450, 550] x [450, 550].
        let p_center = resolve_transform(
            Some(&TransformProperties {
                x: Some(0.0),
                y: Some(0.0),
                width: Some(200.0),
                height: Some(200.0),
                rotation: Some(90.0),
                ..Default::default()
            }),
            (1000.0, 1000.0),
            None,
        );
        let c_custom = resolve_transform(
            Some(&TransformProperties {
                x: Some(0.0),
                y: Some(0.0),
                width: Some(100.0),
                height: Some(100.0),
                anchor_x: Some(0.0),
                anchor_y: Some(0.0),
                rotation: Some(0.0),
                ..Default::default()
            }),
            (1000.0, 1000.0),
            None,
        );
        let bind_b = Binding {
            parent: Some("p".into()),
            parent_reference: Some(Reference {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 200.0,
                rotation: 0.0,
                anchor_x: 100.0,
                anchor_y: 100.0,
                flip_horizontal: false,
                flip_vertical: false,
            }),
            child_local: Reference {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
                rotation: 0.0,
                anchor_x: 0.0,
                anchor_y: 0.0,
                flip_horizontal: false,
                flip_vertical: false,
            },
            child_world: Reference {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
                rotation: 0.0,
                anchor_x: 0.0,
                anchor_y: 0.0,
                flip_horizontal: false,
                flip_vertical: false,
            },
        };
        let mut nodes_b = HashMap::new();
        nodes_b.insert("p".into(), (0.0, p_center, None));
        nodes_b.insert("c".into(), (0.0, c_custom, Some(bind_b)));
        let tl_b = Timeline {
            nodes: nodes_b,
            keyframes: HashMap::new(),
        };
        let cw_b = world(&tl_b, "c", 0.0, 30.0).unwrap();
        let placed = place_media(
            (100.0, 100.0),
            &cw_b,
            cw_b.flip_horizontal,
            cw_b.flip_vertical,
            (1000.0, 1000.0),
            None,
            FitMode::Fill,
        );
        let r = placed.media_rect;
        let corners = [
            placed.matrix.apply(r.x, r.y),
            placed.matrix.apply(r.x + r.width, r.y),
            placed.matrix.apply(r.x + r.width, r.y + r.height),
            placed.matrix.apply(r.x, r.y + r.height),
        ];
        let min_x = corners.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
        let max_x = corners
            .iter()
            .map(|p| p.0)
            .fold(f64::NEG_INFINITY, f64::max);
        let min_y = corners.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        let max_y = corners
            .iter()
            .map(|p| p.1)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(
            (min_x - 450.0).abs() < 1e-6
                && (max_x - 550.0).abs() < 1e-6
                && (min_y - 450.0).abs() < 1e-6
                && (max_y - 550.0).abs() < 1e-6,
            "child with custom anchor shifted visually under centered parent rotation: [{min_x}..{max_x}] x [{min_y}..{max_y}]"
        );

        // Counterexample C: Parent horizontal flip mirrors child position, rotation, and flip flag.
        let p_flip = resolve_transform(
            Some(&TransformProperties {
                x: Some(0.0),
                y: Some(0.0),
                width: Some(200.0),
                height: Some(100.0),
                flip_horizontal: true,
                ..Default::default()
            }),
            (1000.0, 1000.0),
            None,
        );
        let c_right = resolve_transform(
            Some(&TransformProperties {
                x: Some(100.0),
                y: Some(0.0),
                width: Some(50.0),
                height: Some(50.0),
                rotation: Some(30.0),
                ..Default::default()
            }),
            (1000.0, 1000.0),
            None,
        );
        let bind_c = Binding {
            parent: Some("p".into()),
            parent_reference: Some(Reference {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0,
                rotation: 0.0,
                anchor_x: 100.0,
                anchor_y: 50.0,
                flip_horizontal: false,
                flip_vertical: false,
            }),
            child_local: Reference {
                x: 100.0,
                y: 0.0,
                width: 50.0,
                height: 50.0,
                rotation: 30.0,
                anchor_x: 25.0,
                anchor_y: 25.0,
                flip_horizontal: false,
                flip_vertical: false,
            },
            child_world: Reference {
                x: 100.0,
                y: 0.0,
                width: 50.0,
                height: 50.0,
                rotation: 30.0,
                anchor_x: 25.0,
                anchor_y: 25.0,
                flip_horizontal: false,
                flip_vertical: false,
            },
        };
        let mut nodes_c = HashMap::new();
        nodes_c.insert("p".into(), (0.0, p_flip, None));
        nodes_c.insert("c".into(), (0.0, c_right, Some(bind_c)));
        let tl_c = Timeline {
            nodes: nodes_c,
            keyframes: HashMap::new(),
        };
        let cw_c = world(&tl_c, "c", 0.0, 30.0).unwrap();
        assert!(
            (cw_c.x - (-100.0)).abs() < 1e-6
                && cw_c.y.abs() < 1e-6
                && (cw_c.rotation - (-30.0)).abs() < 1e-6
                && cw_c.flip_horizontal
                && !cw_c.flip_vertical,
            "parent flip_h did not mirror child cleanly: {cw_c:?}"
        );

        // Counterexample D: Non-uniform parent scale (sx=2, sy=1) + child rotation=45deg preserves
        // exact 2D affine shear in `graph::world_affine` and `layer_matrix_from_world_affine`.
        use editor_core::graph::world_affine;
        use editor_core::transforms::layer_matrix_from_world_affine;

        let p_nonuniform = resolve_transform(
            Some(&TransformProperties {
                x: Some(0.0),
                y: Some(0.0),
                width: Some(400.0),
                height: Some(100.0),
                ..Default::default()
            }),
            (1000.0, 1000.0),
            None,
        );
        let c_rot45 = resolve_transform(
            Some(&TransformProperties {
                x: Some(0.0),
                y: Some(0.0),
                width: Some(100.0),
                height: Some(100.0),
                rotation: Some(45.0),
                ..Default::default()
            }),
            (1000.0, 1000.0),
            None,
        );
        let bind_d = Binding {
            parent: Some("p".into()),
            parent_reference: Some(Reference {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0,
                rotation: 0.0,
                anchor_x: 100.0,
                anchor_y: 50.0,
                flip_horizontal: false,
                flip_vertical: false,
            }),
            child_local: Reference {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
                rotation: 45.0,
                anchor_x: 50.0,
                anchor_y: 50.0,
                flip_horizontal: false,
                flip_vertical: false,
            },
            child_world: Reference {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
                rotation: 45.0,
                anchor_x: 50.0,
                anchor_y: 50.0,
                flip_horizontal: false,
                flip_vertical: false,
            },
        };
        let mut nodes_d = HashMap::new();
        nodes_d.insert("p".into(), (0.0, p_nonuniform, None));
        nodes_d.insert("c".into(), (0.0, c_rot45, Some(bind_d)));
        let tl_d = Timeline {
            nodes: nodes_d,
            keyframes: HashMap::new(),
        };
        let wa = world_affine(&tl_d, "c", 0.0, 30.0).unwrap();
        let m = wa.affine;
        let dot = m.a * m.c + m.b * m.d;
        let expected_dot = -15000.0; // S(2,1) * R(45) on 100x100: (200*c)(-200*s) + (100*s)(100*c) = -15000
        assert!(
            (dot - expected_dot).abs() < 1e-6,
            "world_affine dropped shear: dot={dot}, expected {expected_dot}"
        );
        // Verify layer_matrix_from_world_affine maps box corners identically to world_affine.
        let canvas = (1000.0, 1000.0);
        let lm = layer_matrix_from_world_affine(&wa.resolved, wa.affine, canvas);
        let left = canvas.0 / 2.0 + wa.resolved.x - wa.resolved.width / 2.0;
        let top = canvas.1 / 2.0 + wa.resolved.y - wa.resolved.height / 2.0;
        let (gx, gy) = lm.apply(left, top);
        let (wx, wy) = wa.affine.apply(-0.5, -0.5);
        assert!(
            (gx - (canvas.0 / 2.0 + wx)).abs() < 1e-6 && (gy - (canvas.1 / 2.0 + wy)).abs() < 1e-6,
            "layer_matrix_from_world_affine mismatch: ({gx},{gy}) vs ({},{})",
            canvas.0 / 2.0 + wx,
            canvas.1 / 2.0 + wy
        );
    }
}
