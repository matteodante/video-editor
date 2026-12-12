use super::sha256::Sha256;
use super::*;
use crate::project::{Project, SCHEMA_VERSION};
use proptest::prelude::*;
use serde_json::json;
use std::collections::HashMap;

#[test]
fn sha256_matches_standard_vector_and_hex_roundtrips() {
    let mut h = Sha256::new();
    h.bytes(b"abc");
    let digest = h.finish();
    assert_eq!(
        digest.to_hex(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(ContentHash::from_hex(&digest.to_hex()), Some(digest));
    assert_eq!(ContentHash::from_hex("bad"), None);
}

fn five_layer_nested_project(title: &str) -> Project {
    let json = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "p-dag",
        "name": "DAG Test",
        "metadata": {
            "width": 640,
            "height": 360,
            "fps": 30,
            "backgroundColor": "#101018"
        },
        "timeline": {
            "tracks": [
                {"id": "v5", "name": "V5", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                {"id": "v4", "name": "V4", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                {"id": "v3", "name": "V3", "kind": "video", "order": 2, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                {"id": "v2", "name": "V2", "kind": "video", "order": 3, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                {"id": "v1", "name": "V1", "kind": "video", "order": 4, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}
            ],
            "items": [
                {
                    "id": "bg-comp", "type": "composition", "trackId": "v1",
                    "compositionId": "sub-1", "from": 0, "durationInFrames": 60,
                    "compositionWidth": 640, "compositionHeight": 360, "sourceStart": 0, "speed": 1,
                    "transform": {"x": 0, "y": 0, "width": 640, "height": 360, "rotation": 0, "opacity": 1}
                },
                {
                    "id": "mid-rect", "type": "shape", "trackId": "v2",
                    "from": 0, "durationInFrames": 60,
                    "shapeType": "rectangle", "fillColor": "#884422",
                    "transform": {"x": -40, "y": 20, "width": 220, "height": 120, "rotation": 0, "opacity": 0.9}
                },
                {
                    "id": "mid-adj", "type": "adjustment", "trackId": "v3",
                    "from": 0, "durationInFrames": 60,
                    "effects": [{"id": "fx1", "enabled": true, "effect": {"type": "gpu-effect", "gpuEffectType": "gpu-contrast", "params": {"contrast": 1.15}}}]
                },
                {
                    "id": "badge-star", "type": "shape", "trackId": "v4",
                    "from": 0, "durationInFrames": 60,
                    "shapeType": "star", "fillColor": "#eedd55", "points": 5, "innerRadius": 0.4,
                    "transform": {"x": 120, "y": -60, "width": 90, "height": 90, "rotation": 0, "opacity": 1}
                },
                {
                    "id": "top-title", "type": "text", "trackId": "v5",
                    "from": 0, "durationInFrames": 60,
                    "text": title, "color": "#ffffff", "fontSize": 32,
                    "transform": {"x": 0, "y": 110, "width": 400, "height": 60, "rotation": 0, "opacity": 1}
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": [
                {
                    "id": "sub-1",
                    "name": "Sub",
                    "fps": 30,
                    "width": 640,
                    "height": 360,
                    "durationInFrames": 60,
                    "transitions": [],
                    "keyframes": [],
                    "tracks": [
                        {"id": "st2", "name": "S2", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                        {"id": "st1", "name": "S1", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}
                    ],
                    "items": [
                        {
                            "id": "sub-shape-1", "type": "shape", "trackId": "st1",
                            "from": 0, "durationInFrames": 60,
                            "shapeType": "rectangle", "fillColor": "#112233",
                            "transform": {"x": 0, "y": 0, "width": 640, "height": 360, "rotation": 0, "opacity": 1}
                        },
                        {
                            "id": "sub-shape-2", "type": "shape", "trackId": "st2",
                            "from": 0, "durationInFrames": 60,
                            "shapeType": "circle", "fillColor": "#445566",
                            "transform": {"x": 20, "y": -10, "width": 160, "height": 160, "rotation": 0, "opacity": 1}
                        }
                    ]
                }
            ]
        }
    });
    Project::parse(&json.to_string()).expect("valid nested project")
}

fn layer_hash(g: &RenderGraph, id: &str) -> ContentHash {
    g.nodes
        .iter()
        .find(|n| matches!(&n.kind, RenderNodeKind::Layer { layer_id, .. } if layer_id == id))
        .map(|n| n.hash)
        .unwrap_or_else(|| panic!("no layer node for `{id}`"))
}

#[test]
fn a_layer_drawn_on_a_different_canvas_has_a_different_hash() {
    // The node cache keeps one picture per hash, so a layer drawn at two sizes must not share one.
    let p = five_layer_nested_project("T");
    let fp = HashMap::new();
    let full = compile_render_graph(&p, 5, (640, 360), 1, false, &fp).expect("full");
    let half = compile_render_graph(&p, 5, (320, 180), 1, false, &fp).expect("half");
    for id in ["top-title", "badge-star", "bg-comp", "sub-shape-1"] {
        assert_ne!(layer_hash(&full, id), layer_hash(&half, id), "`{id}`");
    }
    let again = compile_render_graph(&p, 5, (640, 360), 1, false, &fp).expect("again");
    assert_eq!(
        layer_hash(&full, "top-title"),
        layer_hash(&again, "top-title")
    );
}

fn cross_layer_project(a_reads: &str, b_reads: &str, b_color: &str, b_from: i64) -> Project {
    let displace = |reads: &str| {
        json!([{"id": "fx", "enabled": true, "effect": {"type": "gpu-effect",
            "gpuEffectType": "gpu-displacement-map", "params": {"layer": reads, "maxHorizontal": 12}}}])
    };
    let json = json!({
        "schemaVersion": SCHEMA_VERSION,
        "metadata": {"width": 320, "height": 180, "fps": 30},
        "timeline": {
            "tracks": [
                {"id": "t2", "name": "T2", "kind": "video", "order": 0, "items": []},
                {"id": "t1", "name": "T1", "kind": "video", "order": 1, "items": []}
            ],
            "items": [
                {"id": "a", "type": "shape", "trackId": "t2", "from": 0, "durationInFrames": 30,
                 "shapeType": "rectangle", "fillColor": "#ffffff", "effects": displace(a_reads),
                 "transform": {"x": 0, "y": 0, "width": 100, "height": 60, "rotation": 0, "opacity": 1}},
                {"id": "b", "type": "shape", "trackId": "t1", "from": b_from, "durationInFrames": 30,
                 "shapeType": "circle", "fillColor": b_color, "effects": displace(b_reads),
                 "transform": {"x": 0, "y": 0, "width": 80, "height": 80, "rotation": 0, "opacity": 1}}
            ],
            "transitions": [], "keyframes": [], "compositions": []
        }
    });
    Project::parse(&json.to_string()).expect("valid cross-layer project")
}

#[test]
fn a_cross_layer_effect_folds_its_source_into_the_owners_hash_and_reads_cycles_as_nothing() {
    let fp = HashMap::new();
    let graph = |p: &Project| compile_render_graph(p, 5, (320, 180), 1, false, &fp).expect("graph");
    let base = graph(&cross_layer_project("b", "", "#ff0000", 0));
    let recolored = graph(&cross_layer_project("b", "", "#00ff00", 0));
    assert_ne!(
        layer_hash(&base, "a"),
        layer_hash(&recolored, "a"),
        "a reads b's pixels"
    );
    // A layer outside its time at the frame reads as a transparent canvas, so its colour no longer matters; a
    // name that is no layer reads as nothing (the pass is skipped), which is not the same picture.
    let later = graph(&cross_layer_project("b", "", "#ff0000", 20));
    let later_recolored = graph(&cross_layer_project("b", "", "#00ff00", 20));
    assert_eq!(layer_hash(&later, "a"), layer_hash(&later_recolored, "a"));
    assert_ne!(layer_hash(&later, "a"), layer_hash(&base, "a"));
    let missing = graph(&cross_layer_project("gone", "", "#ff0000", 0));
    assert_ne!(layer_hash(&missing, "a"), layer_hash(&base, "a"));
    assert_ne!(layer_hash(&missing, "a"), layer_hash(&later, "a"));
    // A layer reading itself, or two reading each other, compiles (no recursion) and stays deterministic.
    let mutual = graph(&cross_layer_project("b", "a", "#ff0000", 0));
    let again = graph(&cross_layer_project("b", "a", "#ff0000", 0));
    assert_eq!(layer_hash(&mutual, "a"), layer_hash(&again, "a"));
    assert_ne!(
        layer_hash(&mutual, "a"),
        layer_hash(&base, "a"),
        "b now reads a"
    );
    let selfish = graph(&cross_layer_project("a", "", "#ff0000", 0));
    assert!(selfish.validate().is_ok());
    // An effect with no layer chosen leaves the hash as plain effects make it.
    let unset = graph(&cross_layer_project("", "", "#ff0000", 0));
    let unset_recolored = graph(&cross_layer_project("", "", "#00ff00", 0));
    assert_eq!(layer_hash(&unset, "a"), layer_hash(&unset_recolored, "a"));
}

/// `matte` is the fill layer's `trackMatte` as its layer id and mode.
fn matte_project(matte: Option<(&str, &str)>, matte_color: &str, matte_from: i64) -> Project {
    let matte = matte.map(|(layer, mode)| json!({"layerId": layer, "mode": mode}));
    let json = json!({
        "schemaVersion": SCHEMA_VERSION,
        "metadata": {"width": 320, "height": 180, "fps": 30},
        "timeline": {
            "tracks": [
                {"id": "t2", "name": "T2", "kind": "video", "order": 0, "items": []},
                {"id": "t1", "name": "T1", "kind": "video", "order": 1, "visible": false, "items": []}
            ],
            "items": [
                {"id": "fill", "type": "shape", "trackId": "t2", "from": 0, "durationInFrames": 30,
                 "shapeType": "rectangle", "fillColor": "#ffffff", "trackMatte": matte,
                 "transform": {"x": 0, "y": 0, "width": 320, "height": 180, "rotation": 0, "opacity": 1}},
                {"id": "matte", "type": "shape", "trackId": "t1", "from": matte_from, "durationInFrames": 30,
                 "shapeType": "circle", "fillColor": matte_color,
                 "transform": {"x": 0, "y": 0, "width": 80, "height": 80, "rotation": 0, "opacity": 1}}
            ],
            "transitions": [], "keyframes": [], "compositions": []
        }
    });
    Project::parse(&json.to_string()).expect("valid track matte project")
}

#[test]
fn a_track_matte_is_an_edge_of_its_layer_and_its_layer_is_not_drawn() {
    let fp = HashMap::new();
    let graph = |p: &Project| compile_render_graph(p, 5, (320, 180), 1, false, &fp).expect("graph");
    let luma = Some(("matte", "luma"));
    let base = graph(&matte_project(luma, "#808080", 0));
    assert!(base.validate().is_ok());
    let fill = base
        .nodes
        .iter()
        .find(|n| matches!(&n.kind, RenderNodeKind::Layer { layer_id, .. } if layer_id == "fill"))
        .expect("the filled layer's node");
    let matte = fill
        .deps
        .iter()
        .filter_map(|d| base.node(*d))
        .find_map(|n| match &n.kind {
            RenderNodeKind::MatteSource {
                layer_id, drawn, ..
            } => Some((layer_id.clone(), *drawn, n.cacheable)),
            _ => None,
        });
    assert_eq!(matte, Some(("matte".to_owned(), true, true)));
    // The matte layer (on a hidden track, which a matte ignores) has no node of its own.
    assert!(
        !base.nodes.iter().any(
            |n| matches!(&n.kind, RenderNodeKind::Layer { layer_id, .. } if layer_id == "matte")
        )
    );
    // The matte's pixels and the mode reach the layer's hash.
    let recolored = graph(&matte_project(luma, "#ffffff", 0));
    assert_ne!(layer_hash(&base, "fill"), layer_hash(&recolored, "fill"));
    let inverted = graph(&matte_project(
        Some(("matte", "lumaInverted")),
        "#808080",
        0,
    ));
    assert_ne!(layer_hash(&base, "fill"), layer_hash(&inverted, "fill"));
    // Outside its time the matte is empty, whatever its colour.
    let later = graph(&matte_project(luma, "#808080", 20));
    let later_recolored = graph(&matte_project(luma, "#ffffff", 20));
    assert_eq!(
        layer_hash(&later, "fill"),
        layer_hash(&later_recolored, "fill")
    );
    assert!(
        later
            .nodes
            .iter()
            .any(|n| matches!(&n.kind, RenderNodeKind::MatteSource { drawn: false, .. }))
    );
    // A matte naming no layer, or the layer itself, is no matte: the layer hashes as it does without one.
    let none = graph(&matte_project(None, "#808080", 0));
    for orphan in ["gone", "fill"] {
        let g = graph(&matte_project(Some((orphan, "alpha")), "#808080", 0));
        assert_eq!(
            layer_hash(&g, "fill"),
            layer_hash(&none, "fill"),
            "`{orphan}`"
        );
        assert!(
            !g.nodes
                .iter()
                .any(|n| matches!(&n.kind, RenderNodeKind::MatteSource { .. }))
        );
    }
}

#[test]
fn a_composition_read_only_as_a_cross_layer_source_leaves_no_node_that_nothing_depends_on() {
    // `a` displaces by the composition layer `src`, which sits on a hidden track: it is drawn only as `a`'s input.
    let project = |fill: &str| {
        let json = json!({
            "schemaVersion": SCHEMA_VERSION,
            "metadata": {"width": 320, "height": 180, "fps": 30},
            "timeline": {
                "tracks": [
                    {"id": "hidden", "name": "H", "kind": "video", "order": 0, "visible": false, "items": []},
                    {"id": "t1", "name": "T1", "kind": "video", "order": 1, "items": []}
                ],
                "items": [
                    {"id": "src", "type": "composition", "trackId": "hidden", "from": 0, "durationInFrames": 30,
                     "compositionId": "inner", "compositionWidth": 320, "compositionHeight": 180,
                     "transform": {"x": 0, "y": 0, "width": 320, "height": 180, "rotation": 0, "opacity": 1}},
                    {"id": "a", "type": "shape", "trackId": "t1", "from": 0, "durationInFrames": 30,
                     "shapeType": "rectangle", "fillColor": "#ffffff",
                     "effects": [{"id": "fx", "enabled": true, "effect": {"type": "gpu-effect",
                        "gpuEffectType": "gpu-displacement-map", "params": {"layer": "src", "maxHorizontal": 12}}}],
                     "transform": {"x": 0, "y": 0, "width": 100, "height": 60, "rotation": 0, "opacity": 1}}
                ],
                "transitions": [], "keyframes": [],
                "compositions": [{
                    "id": "inner", "name": "Inner", "width": 320, "height": 180, "fps": 30, "durationInFrames": 30,
                    "tracks": [{"id": "it", "name": "IT", "kind": "video", "order": 0}],
                    "items": [{"id": "disc", "type": "shape", "trackId": "it", "from": 0, "durationInFrames": 30,
                        "shapeType": "circle", "fillColor": fill,
                        "transform": {"x": 0, "y": 0, "width": 80, "height": 80, "rotation": 0, "opacity": 1}}]
                }]
            }
        });
        Project::parse(&json.to_string()).expect("valid cross-layer composition project")
    };
    let fp = HashMap::new();
    let graph = |fill: &str| {
        compile_render_graph(&project(fill), 5, (320, 180), 1, false, &fp).expect("graph")
    };
    let white = graph("#ffffff");
    let mut reached = vec![false; white.nodes.len()];
    let mut stack = vec![white.root.expect("a root")];
    while let Some(id) = stack.pop() {
        if !std::mem::replace(&mut reached[id.0], true) {
            stack.extend(white.nodes[id.0].deps.iter().copied());
        }
    }
    let orphans: Vec<_> = white
        .nodes
        .iter()
        .filter(|n| !reached[n.id.0])
        .map(|n| &n.kind)
        .collect();
    assert!(orphans.is_empty(), "nodes nothing depends on: {orphans:?}");
    assert!(
        white
            .nodes
            .iter()
            .all(|n| n.deps.iter().all(|d| d.0 < white.nodes.len()))
    );
    // The source's content still reaches the reader's hash.
    assert_ne!(layer_hash(&white, "a"), layer_hash(&graph("#ff0000"), "a"));
}

#[test]
fn enabled_layer_styles_bake_the_layer_on_an_effect_canvas_and_disabled_ones_do_not() {
    let fp = HashMap::new();
    let with_drop_shadow = |enabled: bool| {
        let mut p = five_layer_nested_project("T");
        let star = p
            .timeline
            .layers
            .iter_mut()
            .find(|l| l.id == "badge-star")
            .unwrap();
        star.layer_styles = vec![crate::project::LayerStyle {
            enabled,
            ..crate::project::LayerStyle::with_defaults(
                "ds",
                editor_types::layer::LayerStyleKind::DropShadow,
            )
        }];
        p
    };
    let off = with_drop_shadow(false);
    let on = with_drop_shadow(true);
    let effects_of = |p: &Project| {
        let g = compile_render_graph(p, 5, (640, 360), 1, false, &fp).expect("graph");
        g.nodes
            .iter()
            .find_map(|n| match &n.kind {
                RenderNodeKind::Layer {
                    layer_id,
                    has_effects,
                    ..
                } if layer_id == "badge-star" => Some((*has_effects, n.cacheable, n.hash)),
                _ => None,
            })
            .unwrap()
    };
    let (off_fx, _, off_hash) = effects_of(&off);
    let (on_fx, on_cache, on_hash) = effects_of(&on);
    assert!(!off_fx && on_fx && on_cache);
    assert_ne!(off_hash, on_hash);
}

#[test]
fn top_title_edit_preserves_lower_prefix_and_subcomp_hashes() {
    let p1 = five_layer_nested_project("ORIGINAL TITLE");
    let p2 = five_layer_nested_project("UPDATED TITLE");
    let fp = HashMap::new();

    let g1 = compile_render_graph(&p1, 5, (640, 360), 1, false, &fp).expect("g1");
    let g2 = compile_render_graph(&p2, 5, (640, 360), 1, false, &fp).expect("g2");
    assert_eq!(g1.nodes.len(), g2.nodes.len());

    let prefix1 = g1
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, RenderNodeKind::CompositePrefix { .. }))
        .map(|n| n.hash)
        .collect::<Vec<_>>();
    let prefix2 = g2
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, RenderNodeKind::CompositePrefix { .. }))
        .map(|n| n.hash)
        .collect::<Vec<_>>();
    assert!(!prefix1.is_empty());
    assert_eq!(prefix1, prefix2, "lower prefixes must match byte-for-byte");

    let root1 = g1.node(g1.root.unwrap()).unwrap().hash;
    let root2 = g2.node(g2.root.unwrap()).unwrap().hash;
    assert_ne!(root1, root2, "root hash must change when top title changes");
}

#[test]
fn motion_layers_modifiers_and_temporal_handles_invalidate_node_hash() {
    let mut p1 = five_layer_nested_project("A");
    let fp = HashMap::new();
    let g1 = compile_render_graph(&p1, 5, (640, 360), 1, false, &fp).expect("g1");

    // Adding a motion modifier to a layer must change its node hash.
    let mut p_mod = p1.clone();
    p_mod.timeline.layers[0]
        .motion_modifiers
        .push(crate::motion::MotionModifier {
            version: None,
            id: String::new(),
            kind: crate::motion::MotionModifierKind::Sway,
            enabled: true,
            amplitude: 12.0,
            frequency: 1.5,
            phase_frames: 0.0,
            seed: 7.0,
            channel_gains: Default::default(),
        });
    let g_mod = compile_render_graph(&p_mod, 5, (640, 360), 1, false, &fp).expect("g_mod");
    assert_ne!(
        g1.node(g1.root.unwrap()).unwrap().hash,
        g_mod.node(g_mod.root.unwrap()).unwrap().hash
    );

    // Changing keyframe ease_in / spatial handles must also invalidate the node hash.
    p1.timeline.layers[0].live = None;
    let layer_id = p1.timeline.layers[0].id.clone();
    let mut kf = crate::keyframes::ItemKeyframes::default();
    kf.lanes.push(crate::keyframes::KeyframeLane {
        property: editor_types::property::PropertyId::X,
        keyframes: vec![crate::keyframes::UnifiedKeyframe {
            id: None,
            frame: 0.0,
            value: editor_types::property::PropertyValue::Scalar(10.0),
            easing: crate::keyframes::Easing::Linear,
            config: None,
            ease_in: Some(crate::keyframes::TemporalHandle {
                speed: Some(0.5),
                influence: Some(33.0),
            }),
            ease_out: None,
            spatial: Some(crate::keyframes::Spatial {
                in_tangent: Some([1.0, 2.0]),
                out_tangent: None,
                continuous: None,
            }),
            source: None,
        }],
    });
    p1.timeline.keyframes.insert(layer_id.clone(), kf);
    let g_kf1 = compile_render_graph(&p1, 5, (640, 360), 1, false, &fp).expect("g_kf1");

    p1.timeline.keyframes.get_mut(&layer_id).unwrap().lanes[0].keyframes[0].spatial =
        Some(crate::keyframes::Spatial {
            in_tangent: Some([9.0, 2.0]),
            out_tangent: None,
            continuous: None,
        });
    let g_kf2 = compile_render_graph(&p1, 5, (640, 360), 1, false, &fp).expect("g_kf2");
    assert_ne!(
        g_kf1.node(g_kf1.root.unwrap()).unwrap().hash,
        g_kf2.node(g_kf2.root.unwrap()).unwrap().hash
    );
}

#[test]
fn validate_rejects_cycles_self_edges_and_out_of_bounds_edges() {
    let mut g = compile_render_graph(
        &five_layer_nested_project("A"),
        0,
        (640, 360),
        1,
        false,
        &HashMap::new(),
    )
    .unwrap();
    let last = g.nodes.len() - 1;
    g.nodes[0].deps.push(RenderNodeId(last));
    assert_eq!(g.validate(), Err(RenderGraphError::CycleDetected));

    g.nodes[0].deps = vec![RenderNodeId(0)];
    assert_eq!(g.validate(), Err(RenderGraphError::CycleDetected));

    g.nodes[0].deps = vec![RenderNodeId(999)];
    assert!(matches!(
        g.validate(),
        Err(RenderGraphError::InvalidEdge { .. })
    ));
}

proptest! {
    #[test]
    fn random_dag_validates_topologically_and_back_edge_cycles_fail(
        edge_mask in proptest::collection::vec(any::<bool>(), 28)
    ) {
        let n = 8usize;
        let mut nodes = Vec::with_capacity(n);
        let mut idx = 0usize;
        for i in 0..n {
            let mut deps = Vec::new();
            for j in 0..i {
                if edge_mask.get(idx).copied().unwrap_or(false) {
                    deps.push(RenderNodeId(j));
                }
                idx += 1;
            }
            nodes.push(RenderNode {
                id: RenderNodeId(i),
                kind: RenderNodeKind::Output {
                    comp_id: None,
                    inputs: deps.clone(),
                    canvas: (64, 64),
                },
                deps,
                hash: ContentHash([i as u8; 32]),
                cacheable: true,
            });
        }
        let graph = RenderGraph {
            nodes: nodes.clone(),
            root: Some(RenderNodeId(n - 1)),
            canvas: (64, 64),
            format_tag: 1,
        };
        let order = graph.validate().expect("lower-index DAG must validate");
        prop_assert_eq!(order.len(), n);
        let mut pos = vec![0usize; n];
        for (p, nid) in order.iter().enumerate() {
            pos[nid.0] = p;
        }
        for node in &graph.nodes {
            for dep in &node.deps {
                prop_assert!(pos[dep.0] < pos[node.id.0]);
            }
        }

        let mut cyclic = graph;
        for (i, node) in cyclic.nodes.iter_mut().enumerate().skip(1) {
            if !node.deps.contains(&RenderNodeId(i - 1)) {
                node.deps.push(RenderNodeId(i - 1));
            }
        }
        cyclic.nodes[0].deps.push(RenderNodeId(n - 1));
        prop_assert_eq!(cyclic.validate(), Err(RenderGraphError::CycleDetected));
    }
}

#[test]
fn linked_and_expression_controller_keyframes_invalidate_layer_node_hash() {
    let base_json = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "dep-hash",
        "name": "Dep Hash",
        "metadata": {"width": 640, "height": 360, "fps": 30},
        "timeline": {
            "tracks": [{"id": "t0", "kind": "video", "visible": true, "order": 0, "items": []}],
            "items": [
                {
                    "id": "ctrl",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "type": "controller",
                    "controllerKind": "null",
                    "transform": {"x": 0, "y": 0}
                },
                {
                    "id": "link-box",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "type": "shape",
                    "shapeType": "rectangle",
                    "fillColor": "#ffffff",
                    "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1}
                },
                {
                    "id": "expr-box",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "type": "shape",
                    "shapeType": "rectangle",
                    "fillColor": "#00ff00",
                    "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1}
                }
            ],
            "transitions": [],
            "keyframes": [
                {
                    "itemId": "ctrl",
                    "lanes": [{
                        "property": "x",
                        "keyframes": [{"frame": 0, "value": 10, "easing": "linear"}]
                    }]
                },
                {
                    "itemId": "link-box",
                    "lanes": [],
                    "links": [{
                        "type": "link",
                        "targetProperty": "x",
                        "sourceItemId": "ctrl",
                        "sourceProperty": "x",
                        "enabled": true
                    }]
                },
                {
                    "itemId": "expr-box",
                    "lanes": [],
                    "expressions": [{
                        "type": "expression",
                        "targetProperty": "y",
                        "source": "prop('ctrl', 'x') * 2",
                        "enabled": true
                    }]
                }
            ],
            "compositions": []
        }
    });
    let p1 = Project::parse(&base_json.to_string()).expect("p1");
    let mut p2 = p1.clone();
    p2.timeline.keyframes.get_mut("ctrl").unwrap().lanes[0].keyframes[0].value =
        editor_types::property::PropertyValue::Scalar(250.0);

    let fp = HashMap::new();
    let g1 = compile_render_graph(&p1, 0, (640, 360), 1, false, &fp).expect("g1");
    let g2 = compile_render_graph(&p2, 0, (640, 360), 1, false, &fp).expect("g2");

    let hash_for = |g: &RenderGraph, lid: &str| {
        g.nodes
            .iter()
            .find(|n| matches!(&n.kind, RenderNodeKind::Layer { layer_id, .. } if layer_id == lid))
            .expect("layer node")
            .hash
    };
    assert_ne!(hash_for(&g1, "link-box"), hash_for(&g2, "link-box"));
    assert_ne!(hash_for(&g1, "expr-box"), hash_for(&g2, "expr-box"));
}

/// A root layer reads a layer of another composition through a dynamic lookup (`toComp`,
/// `.parent`, a Layer Control): moving that layer changes the reader's key, so no stale frame
/// is served, and a frame where nothing it reads moved keeps its key.
#[test]
fn dynamic_expression_reads_of_another_composition_change_the_reader_key() {
    let track = |id: &str, order: u32| {
        json!({"id": id, "kind": "video", "order": order, "visible": true, "muted": false,
               "solo": false, "volume": 0, "items": []})
    };
    let shape = |id: &str, track: &str, x: f64| {
        json!({"id": id, "type": "shape", "trackId": track, "from": 0, "durationInFrames": 30,
               "shapeType": "rectangle", "fillColor": "#884422",
               "transform": {"x": x, "y": 0, "width": 100, "height": 50, "rotation": 0, "opacity": 1}})
    };
    let project = |source: &str, logo_x: f64| {
        let mut child = shape("child", "o2", 10.0);
        child["transformParent"] = json!({"parentItemId": "logo",
            "parentReference": {"x": logo_x, "y": 0, "width": 100, "height": 50, "rotation": 0},
            "childLocalReference": {"x": 10, "y": 0, "width": 100, "height": 50, "rotation": 0},
            "childWorldReference": {"x": 10, "y": 0, "width": 100, "height": 50, "rotation": 0}});
        let json = json!({
            "schemaVersion": SCHEMA_VERSION, "id": "p", "name": "p",
            "metadata": {"width": 640, "height": 360, "fps": 30, "backgroundColor": "#000000"},
            "timeline": {
                "tracks": [track("v1", 0)],
                "items": [shape("reader", "v1", 0.0)],
                "transitions": [],
                "keyframes": [{"itemId": "reader", "lanes": [], "expressions": [{
                    "type": "expression", "targetProperty": "position", "source": source,
                    "enabled": true, "language": "ae"}]}],
                "compositions": [{
                    "id": "other", "name": "other", "fps": 30, "width": 640, "height": 360,
                    "durationInFrames": 30, "transitions": [],
                    "tracks": [track("o1", 0), track("o2", 1), track("o3", 2)],
                    "items": [shape("logo", "o1", logo_x), child, shape("holder", "o3", -50.0)],
                    "keyframes": [{"itemId": "holder", "lanes": [], "controls": [
                        {"id": "target", "name": "Target", "kind": "layer", "value": "logo"}]}]
                }]
            }
        });
        Project::parse(&json.to_string()).expect("valid project")
    };
    let reader_key = |p: &Project| {
        compile_render_graph(p, 5, (640, 360), 1, false, &HashMap::new())
            .expect("graph")
            .nodes
            .iter()
            .find(|n| {
                matches!(&n.kind, RenderNodeKind::Layer { comp_id: None, layer_id, .. } if layer_id == "reader")
            })
            .expect("the reader's node")
            .hash
    };
    for source in [
        "comp('other').layer('logo').toComp([0, 0])",
        "comp('other').layer('child').parent.transform.position",
        "comp('other').layer('holder').effect('Target')('Layer').transform.position",
    ] {
        let before = project(source, 40.0);
        let references = before
            .timeline
            .keyframes("reader")
            .expect("keyframes")
            .expressions[0]
            .references()
            .clone();
        assert!(
            references.dynamic,
            "{source} reads through a dynamic lookup"
        );
        assert_eq!(
            reader_key(&before),
            reader_key(&project(source, 40.0)),
            "{source}"
        );
        assert_ne!(
            reader_key(&before),
            reader_key(&project(source, 140.0)),
            "{source}: moving `logo` in `other` changes the reader's key"
        );
    }
}

#[test]
fn color_config_fingerprint_salts_managed_graph_and_leaves_unmanaged_unchanged() {
    use crate::project::{ColorManagement, SCHEMA_VERSION};
    use serde_json::json;

    let doc = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "p",
        "name": "p",
        "metadata": {"width": 64, "height": 36, "fps": 30, "backgroundColor": "#000000"},
        "timeline": {
            "tracks": [{"id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}],
            "items": [{"id": "s1", "type": "shape", "trackId": "t1", "from": 0, "durationInFrames": 10, "shapeType": "rectangle", "fillColor": "#ffffff"}],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    });
    let plain = Project::parse(&doc.to_string()).expect("plain");
    let mut managed = plain.clone();
    managed.color_management = Some(ColorManagement {
        config: "/configs/custom.ocio".into(),
        ..ColorManagement::aces()
    });

    let fp_a = HashMap::from([(
        COLOR_CONFIG_FINGERPRINT_KEY.to_owned(),
        MediaFingerprint {
            path: "/configs/custom.ocio#sha256:aaaa".into(),
            byte_len: 100,
            modified_unix_secs: 10,
            modified_nanos: 0,
        },
    )]);
    let fp_b = HashMap::from([(
        COLOR_CONFIG_FINGERPRINT_KEY.to_owned(),
        MediaFingerprint {
            path: "/configs/custom.ocio#sha256:bbbb".into(),
            byte_len: 100,
            modified_unix_secs: 10,
            modified_nanos: 0,
        },
    )]);

    let hashes = |p: &Project, fp: &HashMap<String, MediaFingerprint>| -> Vec<ContentHash> {
        compile_render_graph(p, 0, (64, 36), 1, false, fp)
            .expect("graph")
            .nodes
            .iter()
            .map(|n| n.hash)
            .collect()
    };
    assert_eq!(hashes(&plain, &HashMap::new()), hashes(&plain, &fp_a));
    assert_ne!(hashes(&managed, &fp_a), hashes(&managed, &fp_b));
}

#[test]
fn gpu_10_working_format_changes_render_graph_hashes() {
    use crate::project::SCHEMA_VERSION;
    use editor_types::WorkingFormat;
    use serde_json::json;

    let doc = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "wf",
        "name": "wf",
        "metadata": {"width": 64, "height": 36, "fps": 30, "backgroundColor": "#000000"},
        "timeline": {
            "tracks": [{"id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}],
            "items": [{"id": "s1", "type": "shape", "trackId": "t1", "from": 0, "durationInFrames": 10, "shapeType": "rectangle", "fillColor": "#ffffff"}],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    });
    let p16 = Project::parse(&doc.to_string()).expect("p16");
    let mut p32 = p16.clone();
    p32.working_format = WorkingFormat::Float32;
    let h16: Vec<ContentHash> = compile_render_graph(&p16, 0, (64, 36), 1, false, &HashMap::new())
        .expect("g16")
        .nodes
        .iter()
        .map(|n| n.hash)
        .collect();
    let h32: Vec<ContentHash> = compile_render_graph(&p32, 0, (64, 36), 1, false, &HashMap::new())
        .expect("g32")
        .nodes
        .iter()
        .map(|n| n.hash)
        .collect();
    assert_ne!(
        h16, h32,
        "switching working_format must invalidate render-graph hashes"
    );
}
