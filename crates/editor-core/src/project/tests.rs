use super::*;
use crate::lottie::LoopMode;
use crate::text::{Font, HAlign, TextShadow, VAlign};

pub(super) fn project(items: &str, extra_timeline: &str) -> String {
    format!(
        r##"{{"schemaVersion": "2.1", "id": "p", "name": "p",
              "metadata": {{"width": 320, "height": 180, "fps": 24, "backgroundColor": "#202020"}},
              "timeline": {{"tracks": [
                  {{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}},
                  {{"id": "track-1", "kind": "video", "visible": true, "solo": false, "order": 1, "items": []}}],
                "items": [{items}], "transitions": [], "keyframes": [], "compositions": []{extra_timeline}}}}}"##
    )
}

const IMAGE: &str = r#"{"id": "a", "trackId": "track-0", "from": 0, "durationInFrames": 48, "type": "image",
        "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180}"#;

#[test]
fn reads_an_image_layer_and_the_background() {
    let p = Project::parse(&project(IMAGE, "")).unwrap();
    assert_eq!(
        (p.width, p.height, p.background),
        (320, 180, [0x20, 0x20, 0x20])
    );
    let layers = p.layers_at(0);
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].source_size, Some((320.0, 180.0)));
    assert!(
        p.layers_at(48).is_empty(),
        "an item ends before from + durationInFrames"
    );
}

#[test]
fn draws_the_highest_order_first() {
    let under = r#"{"id": "u", "trackId": "track-1", "from": 0, "durationInFrames": 48, "type": "image", "mediaId": "m"}"#;
    let p = Project::parse(&project(&format!("{IMAGE}, {under}"), "")).unwrap();
    let ids: Vec<&str> = p.layers_at(0).iter().map(|l| l.id.as_str()).collect();
    assert_eq!(ids, ["u", "a"]);
}

#[test]
fn reads_masks_and_whom_they_cut() {
    let mask = |extra: &str| {
        format!(
            r##"{{"id": "m", "trackId": "track-0", "from": 0, "durationInFrames": 48, "type": "shape",
                "shapeType": "ellipse", "fillColor": "#ffffff", "isMask": true{extra},
                "transform": {{"x": 0, "y": 0, "width": 100, "height": 60, "rotation": 0, "opacity": 1}}}}"##
        )
    };
    let under = r#"{"id": "u", "trackId": "track-1", "from": 0, "durationInFrames": 48, "type": "image", "mediaId": "m"}"#;
    let p = Project::parse(&project(
        &format!(
            r#"{}, {under}"#,
            mask(r#", "maskType": "alpha", "maskInvert": true, "maskOpacity": 70"#)
        ),
        "",
    ))
    .unwrap();
    let cut = p.masks_over(&p.layers()[0], 0);
    assert_eq!(cut.len(), 1);
    assert_eq!(
        (&cut[0].shape, cut[0].clip, cut[0].invert, cut[0].opacity),
        (&MaskShapeKind::Ellipse, false, true, 0.7)
    );
    assert!(cut[0].aspect_locked);
    assert!(p.masks_over(&p.layers()[0], 48).is_empty());
    let same = format!(r#"{}, {}"#, mask("").replace("track-0", "track-1"), under);
    let p = Project::parse(&project(&same, "")).unwrap();
    assert!(p.masks_over(&p.layers()[0], 0).is_empty());
    let shaped = |shape: &str, extra: &str| {
        let m = mask(extra).replace(r#""ellipse""#, &format!(r#""{shape}""#));
        let p = Project::parse(&project(&format!("{m}, {under}"), "")).unwrap();
        let m = p.masks_over(&p.layers()[0], 0)[0].clone();
        (m.shape, m.corner_radius)
    };
    assert_eq!(
        shaped("star", ""),
        (
            MaskShapeKind::Star {
                points: 5.0,
                inner_radius: 0.5
            },
            0.0
        )
    );
    assert_eq!(
        shaped("polygon", r#", "points": 5, "cornerRadius": 8"#),
        (MaskShapeKind::Polygon { points: 5.0 }, 8.0)
    );
    assert_eq!(
        shaped("triangle", r#", "direction": "left""#).0,
        MaskShapeKind::Triangle(TriangleDirection::Left)
    );
    assert_eq!(shaped("heart", "").0, MaskShapeKind::Heart);
    assert_eq!(
            shaped(
                "path",
                r#", "pathClosed": false, "pathVertices": [{"position": [0.1, 0.2], "inHandle": [0, 0], "outHandle": [0.2, -0.1], "tangentMode": "smooth"}]"#
            )
            .0,
            MaskShapeKind::Path(vec![MaskVertex {
                position: [0.1, 0.2],
                in_handle: [0.0, 0.0],
                out_handle: [0.2, -0.1],
            }])
        );
    let free = mask("").replace(
        r#""rotation": 0"#,
        r#""rotation": 0, "aspectRatioLocked": false"#,
    );
    let p = Project::parse(&project(&format!("{free}, {under}"), "")).unwrap();
    assert!(!p.masks_over(&p.layers()[0], 0)[0].aspect_locked);
    let pinned = mask(r#", "cornerPin": {"topLeft": [0, 0]}"#);
    let p = Project::parse(&project(&format!("{pinned}, {under}"), "")).unwrap();
    assert!(
        p.warnings.iter().any(|w| w.contains("cornerPin")),
        "warnings should name cornerPin: {:?}",
        p.warnings
    );
    for (extra, needle) in [
        (r#", "direction": "sideways""#, "direction"),
        (r#", "pathVertices": [{"position": [0.1]}]"#, "position"),
    ] {
        let m = mask(extra).replace(r#""ellipse""#, r#""path""#);
        let m = if needle == "direction" {
            m.replace(r#""path""#, r#""triangle""#)
        } else {
            m
        };
        let e = Project::parse(&project(&format!("{m}, {under}"), "")).unwrap_err();
        assert!(e.0.contains(needle), "{e} should name {needle}");
    }
    let blob = mask("").replace(r#""ellipse""#, r#""blob""#);
    assert!(
        Project::parse(&project(&format!("{blob}, {under}"), ""))
            .unwrap_err()
            .0
            .contains("blob mask")
    );
    let drawn = mask("").replace(r#""isMask": true"#, r#""isMask": false"#);
    let parsed = Project::parse(&project(&format!("{drawn}, {under}"), "")).unwrap();
    assert!(
        parsed
            .layers()
            .iter()
            .any(|l| matches!(l.content, Content::Shape(_))),
        "drawn shape should parse as a Content::Shape layer"
    );
    let clip = mask(r#", "maskFeather": 9"#);
    let p = Project::parse(&project(&format!("{clip}, {under}"), "")).unwrap();
    assert_eq!(p.masks_over(&p.layers()[0], 0)[0].feather, 0.0);
    let alpha = mask(r#", "maskType": "alpha", "maskFeather": 9"#);
    let p = Project::parse(&project(&format!("{alpha}, {under}"), "")).unwrap();
    assert_eq!(p.masks_over(&p.layers()[0], 0)[0].feather, 9.0);
}

#[test]
fn mask_modes_expansion_and_opacity_survive_a_round_trip() {
    let mask = r##"{"id": "m", "trackId": "track-0", "from": 0, "durationInFrames": 48, "type": "shape",
        "shapeType": "ellipse", "fillColor": "#ffffff", "isMask": true, "maskType": "alpha",
        "maskMode": "difference", "maskExpansion": -12.5, "maskOpacity": 70,
        "transform": {"x": 0, "y": 0, "width": 100, "height": 60, "rotation": 0, "opacity": 1}}"##;
    let under = r#"{"id": "u", "trackId": "track-1", "from": 0, "durationInFrames": 48, "type": "image", "mediaId": "m"}"#;
    let p = Project::parse(&project(&format!("{mask}, {under}"), "")).unwrap();
    let again = Project::parse(&p.to_json().unwrap()).unwrap();
    for p in [&p, &again] {
        let m = &p.masks_over(&p.layers()[0], 0)[0];
        assert_eq!(
            (m.boolean_mode, m.expansion, m.opacity),
            (MaskBooleanMode::Difference, -12.5, 0.7)
        );
    }
}

#[test]
fn the_ui_patch_that_sets_a_matte_a_mask_mode_and_an_expansion_lane_reaches_the_project() {
    let fill = r#"{"id": "fill", "trackId": "track-1", "from": 0, "durationInFrames": 48, "type": "image", "mediaId": "m"}"#;
    let mask = r##"{"id": "k", "trackId": "track-0", "from": 0, "durationInFrames": 48, "type": "shape",
        "shapeType": "ellipse", "fillColor": "#ffffff", "isMask": true,
        "transform": {"x": 0, "y": 0, "width": 100, "height": 60, "rotation": 0, "opacity": 1}}"##;
    let p = Project::parse(&project(&format!("{mask}, {fill}"), "")).unwrap();
    let patch = r##"{"ops": [
        {"op": "upsert", "in": "items", "value": {"id": "fill", "trackId": "track-1", "from": 0,
            "durationInFrames": 48, "type": "image", "mediaId": "m",
            "trackMatte": {"layerId": "k", "mode": "lumaInverted"}}},
        {"op": "upsert", "in": "items", "value": {"id": "k", "trackId": "track-0", "from": 0,
            "durationInFrames": 48, "type": "shape", "shapeType": "ellipse", "fillColor": "#ffffff",
            "isMask": true, "maskMode": "difference", "maskExpansion": 6,
            "transform": {"x": 0, "y": 0, "width": 100, "height": 60, "rotation": 0, "opacity": 1}}},
        {"op": "upsert", "in": "keyframes", "value": {"itemId": "k", "lanes": [
            {"property": "maskExpansion", "keyframes": [
                {"id": "e0", "frame": 0, "value": -10, "easing": "linear"},
                {"id": "e1", "frame": 20, "value": 30, "easing": "linear"}]}]}}
    ]}"##;
    let (next, _) = io::apply_compat_json_patch(&p, None, patch).unwrap();
    let layer = next.layers().iter().find(|l| l.id == "fill").unwrap();
    assert_eq!(
        layer.track_matte,
        Some(TrackMatte {
            layer_id: "k".into(),
            mode: TrackMatteMode::LumaInverted
        })
    );
    let m = next.timeline.mask("k").unwrap();
    assert_eq!(
        (m.boolean_mode, m.expansion),
        (MaskBooleanMode::Difference, 6.0)
    );
    let set = crate::compose::mask_set(&crate::compose::Scene::root(&next), layer, 10).unwrap();
    assert_eq!(
        (set.masks[0].mode, set.masks[0].expansion),
        (MaskBooleanMode::Difference, 10.0)
    );
}

#[test]
fn a_track_matte_round_trips_and_its_layer_is_not_drawn() {
    let with = |matte: &str| {
        let fill = format!(
            r#"{{"id": "fill", "trackId": "track-0", "from": 0, "durationInFrames": 48, "type": "image",
                "mediaId": "m", "trackMatte": {matte}}}"#
        );
        let matte = r#"{"id": "matte", "trackId": "track-1", "from": 0, "durationInFrames": 48, "type": "image", "mediaId": "m"}"#;
        project(&format!("{fill}, {matte}"), "")
    };
    let p = Project::parse(&with(r#"{"layerId": "matte", "mode": "lumaInverted"}"#)).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let fill = p.layers().iter().find(|l| l.id == "fill").unwrap();
    assert_eq!(
        fill.track_matte,
        Some(TrackMatte {
            layer_id: "matte".into(),
            mode: TrackMatteMode::LumaInverted
        })
    );
    let again = Project::parse(&p.to_json().unwrap()).unwrap();
    assert_eq!(again.timeline.layers, p.timeline.layers);
    let drawn = |p: &Project| -> Vec<String> {
        p.timeline
            .draws_at(0)
            .iter()
            .filter_map(|d| match d {
                Draw::Layer(l) => Some(l.id.clone()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(drawn(&p), ["fill"]);
    let (source, mode) = p.timeline.track_matte_of(fill).unwrap();
    assert_eq!(
        (source.id.as_str(), mode),
        ("matte", TrackMatteMode::LumaInverted)
    );
    // No mode reads the alpha; null is no matte; a name that is no layer (or the layer itself) is kept but draws as no
    // matte, and the layer it would name stays drawn.
    let p = Project::parse(&with(r#"{"layerId": "matte"}"#)).unwrap();
    assert_eq!(
        p.layers()[0].track_matte.as_ref().map(|m| m.mode),
        Some(TrackMatteMode::Alpha)
    );
    let p = Project::parse(&with("null")).unwrap();
    assert_eq!(p.layers()[0].track_matte, None);
    assert_eq!(drawn(&p), ["matte", "fill"]);
    for orphan in ["gone", "fill"] {
        let p = Project::parse(&with(&format!(r#"{{"layerId": "{orphan}"}}"#))).unwrap();
        assert!(p.timeline.track_matte_of(&p.layers()[0]).is_none());
        assert_eq!(drawn(&p), ["matte", "fill"]);
    }
    let e = Project::parse(&with(r#"{"layerId": "matte", "mode": "stencil"}"#)).unwrap_err();
    assert!(e.0.contains("trackMatte"), "{e}");
}

#[test]
fn reads_sub_compositions_and_their_layers() {
    let composition = |items: &str, extra: &str| {
        format!(
            r#", "compositions": [{{"id": "S", "name": "S", "fps": 30, "width": 320, "height": 180,
                  "durationInFrames": 12, "transitions": [], "keyframes": [],
                  "tracks": [{{"id": "track-0", "kind": "video", "order": 0, "items": []}}],
                  "items": [{items}]{extra}}}]"#
        )
    };
    let layer = |extra: &str| {
        format!(
            r#"{{"id": "k", "trackId": "track-0", "from": 4, "durationInFrames": 48, "type": "composition",
                  "compositionId": "S", "compositionWidth": 160, "compositionHeight": 90{extra}}}"#
        )
    };
    let p = Project::parse(&project(
        &layer(r#", "sourceStart": 2, "speed": 2"#),
        &composition(IMAGE, ""),
    ))
    .unwrap();
    assert_eq!(
        p.layers()[0].content,
        Content::Composition {
            id: "S".into(),
            width: 160.0,
            height: 90.0,
            source_start: 2,
            remainder: None,
            speed: 2.0,
            source_fps: None,
        }
    );
    let s = &p.compositions["S"];
    assert_eq!((s.fps, s.duration_in_frames), (30.0, 12));
    assert_eq!(s.timeline.layers().len(), 1);
    let blended = IMAGE.replace(
        r#""type": "image""#,
        r#""type": "image", "blendMode": "multiply""#,
    );
    let sub_blended = Project::parse(&project(&layer(""), &composition(&blended, ""))).unwrap();
    assert_eq!(
        sub_blended.compositions["S"].timeline.layers()[0].blend_mode,
        3
    );
    let faded = Project::parse(&project(
        &layer(r#", "fadeIn": 1, "fadeOut": 0.5"#),
        &composition(IMAGE, ""),
    ))
    .unwrap();
    let faded_layer = faded.timeline.layer("k").unwrap();
    assert_eq!(faded_layer.fade_in_seconds, 1.0);
    assert_eq!(faded_layer.fade_out_seconds, 0.5);
    for (items, extra, needle) in [
        (
            layer(r#", "fadeIn": -1"#),
            composition(IMAGE, ""),
            "not a non-negative number",
        ),
        (
            layer(r#", "fadeOut": -0.5"#),
            composition(IMAGE, ""),
            "not a non-negative number",
        ),
        (
            layer(r#", "sourceStart": 2.5"#),
            composition(IMAGE, ""),
            "not a whole frame",
        ),
        (
            layer("").replace("160", "160.4"),
            composition(IMAGE, ""),
            "not a whole size",
        ),
        (
            layer(""),
            composition(IMAGE, r#", "compositionControls": [{"id": "c"}]"#),
            "controls",
        ),
        (
            layer(""),
            composition(&layer("").replace(r#""k""#, r#""inner""#), ""),
            "plays itself",
        ),
    ] {
        let e = Project::parse(&project(&items, &extra)).unwrap_err();
        assert!(e.0.contains(needle), "{e} should name {needle}");
    }
}

#[test]
fn reads_nulls_parents_links_and_expressions() {
    let null = r#"{"id": "n", "trackId": "track-1", "from": 0, "durationInFrames": 48, "type": "controller",
            "controllerKind": "null", "transform": {"x": 10, "y": 0, "width": 100, "height": 100, "rotation": 0}}"#;
    let child = IMAGE.replace(
            r#""type": "image""#,
            r#""type": "image", "transformParent": {"parentItemId": "n",
                "parentReference": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0},
                "childLocalReference": {"x": 0, "y": 0, "width": 320, "height": 180, "rotation": 0},
                "childWorldReference": {"x": 0, "y": 0, "width": 320, "height": 180, "rotation": 0}}"#,
        );
    let keyframes = r#", "keyframes": [{"itemId": "a", "lanes": [],
            "links": [{"type": "link", "targetProperty": "rotation", "sourceItemId": "n",
                "sourceProperty": "rotation", "enabled": true, "timeOffsetFrames": 2}],
            "expressions": [{"type": "expression", "targetProperty": "opacity", "source": "0.5", "enabled": true},
                {"type": "link", "targetProperty": "volume", "sourceItemId": "n", "sourceProperty": "x",
                 "enabled": true, "timeOffsetFrames": 0}]}]"#;
    let p = Project::parse(&project(&format!("{null}, {child}"), keyframes)).unwrap();
    let t = &p.timeline;
    assert_eq!(t.controller("n").map(|c| c.from), Some(0));
    assert_eq!(
        t.layer("a")
            .and_then(|l| l.parent.as_ref())
            .and_then(|b| b.parent.as_deref()),
        Some("n")
    );
    let k = t.keyframes("a").expect("a link animates its item");
    assert_eq!((k.links.len(), k.expressions.len()), (1, 1));
    assert_eq!(k.links[0].offset, 2.0);
    assert_eq!(p.layers_at(0).len(), 1);
}

#[test]
fn refuses_the_graph_it_does_not_resolve() {
    let text = r#"{"id": "t", "trackId": "track-1", "from": 0, "durationInFrames": 48, "type": "text",
            "text": "Hi", "transform": {"x": 0, "y": 0, "width": 200, "height": 60, "rotation": 0, "opacity": 1}}"#;
    let bound = |parent: &str| {
        format!(
            r#""transformParent": {{"parentItemId": "{parent}",
                "childLocalReference": {{"x": 0, "y": 0, "width": 10, "height": 10, "rotation": 0}},
                "childWorldReference": {{"x": 0, "y": 0, "width": 10, "height": 10, "rotation": 0}}}}"#
        )
    };
    let adjustment = r#"{"id": "adj", "trackId": "track-1", "from": 0, "durationInFrames": 48, "type": "adjustment",
            "effects": []}"#;
    assert!(
        Project::parse(&project(
            &format!(
                "{IMAGE}, {}",
                text.replace(
                    r#""type": "text""#,
                    &format!(r#""type": "text", {}"#, bound("a"))
                )
            ),
            ""
        ))
        .is_ok()
    );
    assert!(
        Project::parse(&project(
            &format!(
                "{text}, {}",
                IMAGE.replace(
                    r#""type": "image""#,
                    &format!(r#""type": "image", {}"#, bound("t"))
                )
            ),
            ""
        ))
        .is_ok()
    );
    let cases = [
            (
                format!(
                    "{adjustment}, {}",
                    IMAGE.replace(
                        r#""type": "image""#,
                        &format!(r#""type": "image", {}"#, bound("adj"))
                    )
                ),
                "the parent `adj`",
            ),
            (
                r#"{"id": "n", "trackId": "track-1", "from": 0, "durationInFrames": 48, "type": "controller",
                    "controllerKind": "spline"}"#
                    .to_string(),
                "controllerKind",
            ),
        ];
    for (items, needle) in cases {
        let e = Project::parse(&project(&items, "")).unwrap_err();
        assert!(e.0.contains(needle), "{e} should name {needle}");
    }
    let reads_adjustment = r#", "keyframes": [{"itemId": "a", "lanes": [], "expressions": [
            {"type": "expression", "targetProperty": "x", "source": "prop('adj', 'x')", "enabled": true}]}]"#;
    let e = Project::parse(&project(
        &format!("{adjustment}, {IMAGE}"),
        reads_adjustment,
    ))
    .unwrap_err();
    assert!(e.0.contains("reads the item `adj`"), "{e}");
}

#[test]
fn refuses_what_it_does_not_draw() {
    let cases = [
        (
            IMAGE.replace(
                r#""type": "image""#,
                r#""type": "image", "blendMode": "plus-lighter""#,
            ),
            "plus-lighter",
        ),
        (
            IMAGE.replace(
                r#""type": "image""#,
                &effect(r#""gpuEffectType": "gpu-nonexistent""#),
            ),
            "the effect `gpu-nonexistent`",
        ),
        (
            IMAGE.replace(
                r#""type": "image""#,
                r#""type": "image", "effects": [{"id": "e", "enabled": true, "audioPulse": {},
                        "effect": {"type": "gpu-effect", "gpuEffectType": "gpu-invert"}}]"#,
            ),
            "driven by audio",
        ),
        (
            IMAGE.replace(
                r#""type": "image""#,
                r#""type": "image", "effects": [{"id": "e", "enabled": true,
                        "effect": {"type": "css-filter"}}]"#,
            ),
            "effect.type",
        ),
        (
            IMAGE.replace(
                r#""type": "image""#,
                &effect(r#""gpuEffectType": "gpu-brightness", "params": {"amount": "x"}"#),
            ),
            "gpu-brightness",
        ),
    ];
    for (items, needle) in cases {
        let e = Project::parse(&project(&items, "")).unwrap_err();
        assert!(e.0.contains(needle), "{e} should name {needle}");
    }
    let e = Project::parse(&project(IMAGE, r#", "transitions": [{"id": "t"}]"#)).unwrap_err();
    assert!(e.0.contains("the transition `t`"), "{e}");
    let old = project(IMAGE, "").replace(r#""schemaVersion": "2.1""#, r#""schemaVersion": 15"#);
    assert!(
        Project::parse(&old).is_err(),
        "v15 integer schema must be rejected"
    );
    let older = project(IMAGE, "").replace(r#""schemaVersion": "2.1""#, r#""schemaVersion": 10"#);
    assert!(
        Project::parse(&older).is_err(),
        "v10 integer schema must be rejected"
    );
}

#[test]
fn audio_items_join_their_tracks_in_the_order_of_the_sum() {
    let audio = |id: &str, track: &str, extra: &str| {
        format!(
            r#"{{"id": "{id}", "trackId": "{track}", "from": 3, "durationInFrames": 30, "type": "audio",
                    "mediaId": "m", "src": "blob:x", "trimStart": 4{extra}}}"#
        )
    };
    let items = [
        audio("a", "track-0", r#", "volume": -2, "audioFadeIn": 0.5"#),
        audio("b", "track-1", r#", "sourceStart": 9, "sourceFps": 25"#),
    ]
    .join(", ");
    let json = project(&items, r#", "masterBusDb": -3"#)
        .replace(
            r#""order": 1, "items": []}"#,
            r#""order": 1, "items": [], "muted": true, "volume": 1.5}"#,
        )
        .replace(
            r#""keyframes": []"#,
            r#""keyframes": [{"itemId": "a", "lanes": [{"property": "volume",
                    "keyframes": [{"id": "k", "frame": 0, "value": -6, "easing": "linear"}]}]}]"#,
        );
    let p = Project::parse(&json).unwrap();
    let plan = p.audio().unwrap();
    let ids: Vec<&str> = plan.clips.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["b", "a"]);
    let (b, a) = (&plan.clips[0], &plan.clips[1]);
    // A root track's volume is its mixer strip's fader, not folded into the clip; mute folds into both.
    assert_eq!(
        (b.source_start, b.source_rate, b.volume_db, b.muted),
        (9, crate::time::Rate::new(25, 1), 0.0, true)
    );
    let strip = &plan.strips[b.strip];
    assert_eq!(
        (strip.id.as_str(), strip.volume_db, strip.muted),
        ("track-1", 1.5, true)
    );
    assert_eq!(
        (a.source_start, a.volume_db, a.muted, a.fade_in.frames),
        (4, -2.0, false, 12)
    );
    assert_eq!(plan.strips[a.strip].id, "track-0");
    assert_eq!(a.volume_keyframes.len(), 1);
    assert_eq!((plan.master_db, plan.duration_in_frames), (-3.0, 33));
    assert_eq!(plan.active().count(), 1);
}

#[test]
fn refuses_the_audio_it_does_not_mix() {
    let audio = |extra: &str| {
        format!(
            r#"{{"id": "a", "trackId": "track-0", "from": 0, "durationInFrames": 30, "type": "audio",
                    "mediaId": "m"{extra}}}"#
        )
    };
    for (extra, needle) in [
        (r#", "speedCurve": {"keys": []}"#, "speedCurve"),
        (r#", "sourceFrameOffset": {}"#, "sourceFrameOffset"),
        (r#", "sourceStart": -1"#, "negative source frame"),
    ] {
        let e = Project::parse(&project(&audio(extra), "")).unwrap_err();
        assert!(e.0.contains(needle), "{e} should name {needle}");
    }
    let extra_field = Project::parse(&project(&audio(r#", "effects": []"#), "")).unwrap();
    assert!(
        extra_field.warnings.iter().any(|w| w.contains("`effects`")),
        "warnings should name effects: {:?}",
        extra_field.warnings
    );
    let unlocked = Project::parse(&project(
        &audio(
            r#", "speed": 1.5, "isReversed": true, "audioPitchSemitones": 2, "audioPitchCents": 50, "audioEqEnabled": true, "audioEqLowGainDb": 3, "audioDucking": {"enabled": true, "targetGainDb": -9}, "sourceStart": 2.5"#,
        ),
        r#", "busAudioEq": {"enabled": true, "lowGainDb": 3}"#,
    ))
    .unwrap();
    assert!(unlocked.warnings.is_empty(), "{:?}", unlocked.warnings);
    assert!(unlocked.bus_audio_eq.as_ref().is_some_and(|eq| eq.enabled));
    let plan = unlocked.audio().unwrap();
    assert!(plan.bus_audio_eq.is_some());
    assert_eq!(plan.clips.len(), 1);
    let c = &plan.clips[0];
    assert_eq!(c.speed, 1.5);
    assert!(c.is_reversed);
    assert!((c.pitch_semitones - 2.5).abs() < 1e-6);
    assert!((c.source_start_exact - 2.5).abs() < 1e-6);
    assert!(c.eq.as_ref().is_some_and(|e| e.low_gain_db == 3.0));
    assert!(c.ducking.as_ref().is_some_and(|d| d.target_gain_db == -9.0));

    for fps_str in ["59.94", "29.97", "23.976"] {
        let ntsc = project(&audio(""), "")
            .replace(r#""fps": 24"#, &format!(r#""fps": {fps_str}"#))
            .replace(r#""durationInFrames": 30"#, r#""durationInFrames": 12"#);
        let plan = Project::parse(&ntsc).unwrap().audio().unwrap();
        assert_eq!(
            plan.duration_in_frames, 12,
            "short {fps_str} fps project should succeed with its exact integer frame count"
        );
    }
}

const VIDEO: &str = r#"{"id": "v", "trackId": "track-0", "from": 7, "durationInFrames": 40, "type": "video",
        "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180, "src": "blob:x", "sourceFps": 29.97,
        "trimStart": 11, "sourceEnd": 51, "sourceDuration": 90, "speed": 1, "volume": 0, "audioEqLowGainDb": 2}"#;

#[test]
fn reads_a_video_layer_with_both_of_its_source_starts() {
    let p = Project::parse(&project(VIDEO, "")).unwrap();
    let layer = &p.layers_at(7)[0];
    assert_eq!(layer.source_size, Some((320.0, 180.0)));
    let Content::Video {
        media_id,
        clip,
        speaks,
        ..
    } = &layer.content
    else {
        panic!("a video");
    };
    assert_eq!((media_id.as_str(), *speaks), ("m", true));
    assert_eq!(clip.timing.source_start, Some(11.0));
    assert_eq!(clip.span_source_start, 11.0);
    assert_eq!(
        (clip.from, clip.span_from, clip.duration_in_frames),
        (7, 7, 40.0)
    );
    assert_eq!(clip.timing.source_rate, Some(crate::time::to_rate(29.97)));
    assert_eq!(
        (clip.timing.source_end, clip.source_duration),
        (Some(51.0), Some(90.0))
    );
    let offset = VIDEO.replace(r#""trimStart": 11"#, r#""offset": 5"#);
    let p = Project::parse(&project(&offset, "")).unwrap();
    let Content::Video { clip, .. } = &p.layers_at(7)[0].content else {
        panic!("a video");
    };
    assert_eq!(clip.span_source_start, 5.0);
}

#[test]
fn refuses_the_audio_it_does_not_mix_and_invalid_video_stages() {
    let faded_video = Project::parse(&project(
        &VIDEO.replace("}", r#", "fadeIn": 0.5, "fadeOut": 1.25}"#),
        "",
    ))
    .unwrap();
    let video_layer = faded_video.layers_at(7)[0];
    assert_eq!(video_layer.fade_in_seconds, 0.5);
    assert_eq!(video_layer.fade_out_seconds, 1.25);

    for (extra, says) in [
        (r#", "motionBlur": {"shutter": 180}"#, "`motionBlur`"),
        (
            r#", "motionBlur": {"shutterDegrees": 420}"#,
            "shutterDegrees",
        ),
        (r#", "speedCurve": {}"#, "`keys` list"),
        (r#", "speedCurve": {"keys": []}"#, "`speedCurve` is invalid"),
        (
            r#", "speedCurve": {"keys": [{"frame": 0, "speed": 1.0, "ease": "smooth", "easeSlice": {"offset": 0, "length": 10, "from": 0.0, "to": 1.0}}, {"frame": 5, "speed": 2.0}]}"#,
            "easeSlice",
        ),
        (
            r#", "embeddedAudioMuted": false, "speedCurve": {"keys": [{"frame": 0, "speed": 2.0}, {"frame": 10, "speed": 0.5}]}"#,
            "unmuted audio",
        ),
        (
            r#", "sourceFrameOffset": {"num": 5, "den": 4}"#,
            "`sourceFrameOffset`",
        ),
        (
            r#", "isReversed": true, "embeddedAudioMuted": true, "speedCurve": {"keys": [{"frame": 0, "speed": 2.0}, {"frame": 10, "speed": 0.5}]}"#,
            "reversed",
        ),
        (
            r#", "isReversed": true, "motionBlur": {"shutterDegrees": 180}"#,
            "reversed",
        ),
        (r#", "fadeIn": -0.5"#, "not a non-negative number"),
        (r#", "fadeOut": -0.1"#, "not a non-negative number"),
        (r#", "speed": 0"#, "not a positive number"),
        (
            r#", "look": {"id": "bad", "cube": "NOT A VALID CUBE"}"#,
            "invalid `.cube`",
        ),
    ] {
        let json = project(
            &VIDEO
                .replace(r#", "speed": 1"#, "")
                .replace("}", &format!("{extra}}}")),
            "",
        );
        let e = Project::parse(&json).unwrap_err();
        assert!(e.0.contains(says), "{extra}: {e}");
    }

    let valid_smooth = project(
        &VIDEO.replace(
            "}",
            r#", "embeddedAudioMuted": true, "speedCurve": {"keys": [{"frame": 0, "speed": 4.0, "ease": "smooth"}, {"frame": 15, "speed": 0.45}, {"frame": 25, "speed": 0.45, "ease": "smooth"}, {"frame": 40, "speed": 4.0}]}, "motionBlur": {"shutterDegrees": 180, "smoothSlowMotion": "optical-flow", "flowDetail": "high", "flowEdges": "nearest"}}"#,
        ),
        "",
    );
    let parsed = Project::parse(&valid_smooth).expect("valid speedCurve and motionBlur parse");

    let valid_reversed = project(&VIDEO.replace("}", r#", "isReversed": true}"#), "");
    let rev_parsed = Project::parse(&valid_reversed).expect("reversed video parses");
    match &rev_parsed.timeline.layers()[0].content {
        Content::Video {
            clip,
            embedded_audio,
            ..
        } => {
            assert!(clip.timing.reversed);
            assert!(embedded_audio.is_reversed);
        }
        other => panic!("expected video layer, got {other:?}"),
    }
    let Content::Video {
        clip, motion_blur, ..
    } = &parsed.layers_at(7)[0].content
    else {
        panic!("expected video");
    };
    let curve = clip
        .timing
        .speed_curve
        .as_ref()
        .expect("speed curve parsed");
    assert_eq!(curve.keys.len(), 4);
    assert_eq!(curve.keys[0].speed, 4.0);
    assert_eq!(curve.keys[1].speed, 0.45);
    let mb = motion_blur.expect("motion blur parsed");
    assert_eq!(mb.shutter_degrees, 180.0);
    assert_eq!(
        mb.smooth_slow_motion,
        Some(crate::timeline::motion_blur::SmoothSlowMotion::OpticalFlow)
    );
    assert!(mb.high_detail);
    assert!(mb.nearest_edges);
    assert!(parsed.audio().unwrap().clips.is_empty());

    let remainder_and_blend = project(
        &VIDEO
            .replace(r#""volume": 0"#, r#""volume": -60"#)
            .replace(
                "}",
                r#", "sourceFrameOffset": {"num": 1, "den": 4}, "motionBlur": {"shutterDegrees": 90, "blendSlowMotion": true}}"#,
            ),
        r#","keyframes": [{"itemId": "v", "lanes": [{"property": "volume", "keyframes": [{"id": "vk0", "frame": 0, "value": 0, "easing": "linear"}]}]}]"#,
    );
    let parsed_rem =
        Project::parse(&remainder_and_blend).expect("sourceFrameOffset + blendSlowMotion + vol kf");
    let Content::Video {
        clip: rem_clip,
        motion_blur: rem_mb,
        ..
    } = &parsed_rem.layers_at(7)[0].content
    else {
        panic!("expected video");
    };
    assert_eq!(
        rem_clip.timing.remainder,
        Some(crate::timeline::position::Remainder { num: 1, den: 4 })
    );
    assert_eq!(
        rem_mb.unwrap().smooth_slow_motion,
        Some(crate::timeline::motion_blur::SmoothSlowMotion::Blend)
    );
    assert_eq!(parsed_rem.audio().unwrap().clips.len(), 1);

    let graded = VIDEO.replace(
        r#""volume": 0"#,
        r#""volume": 0, "inputColor": "dlog-m", "look": {"id": "teal", "intensity": 0.75}"#,
    );
    let parsed_graded = Project::parse(&project(&graded, "")).unwrap();
    let Content::Video {
        input_color, look, ..
    } = &parsed_graded.layers_at(7)[0].content
    else {
        panic!("a video");
    };
    assert_eq!(input_color.as_deref(), Some("dlog-m"));
    assert_eq!(
        look.as_ref().map(|l| (l.id.as_str(), l.intensity)),
        Some(("teal", 0.75))
    );
    let unknown_key_json = project(
        &VIDEO
            .replace(r#", "speed": 1"#, "")
            .replace("}", r#", "unknownFutureKey": []}"#),
        "",
    );
    let parsed = Project::parse(&unknown_key_json).unwrap();
    assert!(
        parsed
            .warnings
            .iter()
            .any(|w| w.contains("unknownFutureKey")),
        "warnings should name unknownFutureKey: {:?}",
        parsed.warnings
    );
    let none = VIDEO.replace(r#""volume": 0"#, r#""volume": 0, "inputColor": "none""#);
    assert!(Project::parse(&project(&none, "")).is_ok());
    let video_plan = Project::parse(&project(VIDEO, ""))
        .unwrap()
        .audio()
        .unwrap();
    assert_eq!(video_plan.clips.len(), 1);
    assert_eq!(video_plan.clips[0].id, "v");
    assert!(
        video_plan.clips[0]
            .eq
            .as_ref()
            .is_some_and(|e| e.low_gain_db == 2.0)
    );
    for silent in [
        VIDEO.replace(
            r#""volume": 0"#,
            r#""volume": 0, "embeddedAudioMuted": true"#,
        ),
        VIDEO.replace(r#""src": "blob:x", "#, ""),
    ] {
        assert!(
            Project::parse(&project(&silent, ""))
                .unwrap()
                .audio()
                .unwrap()
                .clips
                .is_empty()
        );
    }
}

#[test]
fn mixes_solo_tracks_subcompositions_and_audio_transitions() {
    let raw = r#"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 1920, "height": 1080, "fps": 24 },
        "timeline": {
            "masterBusDb": -1.5,
            "tracks": [
                { "id": "t0", "order": 0, "solo": true, "muted": false, "volume": 0 },
                { "id": "t1", "order": 1, "solo": false, "muted": false, "volume": 0 }
            ],
            "items": [
                { "id": "a1", "trackId": "t0", "from": 0, "durationInFrames": 30, "type": "audio", "mediaId": "m1" },
                { "id": "a2", "trackId": "t0", "from": 24, "durationInFrames": 30, "type": "audio", "mediaId": "m2" },
                { "id": "bg", "trackId": "t1", "from": 0, "durationInFrames": 48, "type": "audio", "mediaId": "m3" },
                { "id": "comp-clip", "trackId": "t0", "from": 10, "durationInFrames": 24, "type": "composition", "compositionId": "sub1", "compositionWidth": 1920, "compositionHeight": 1080 }
            ],
            "transitions": [
                { "id": "tr1", "type": "crossfade", "presentation": "fade", "leftClipId": "a1", "rightClipId": "a2", "trackId": "t0", "durationInFrames": 6, "timing": "linear", "alignment": 0.5 }
            ],
            "compositions": [
                {
                    "id": "sub1", "name": "Sub", "fps": 24, "width": 1920, "height": 1080, "durationInFrames": 24,
                    "tracks": [{ "id": "st0", "order": 0 }],
                    "items": [{ "id": "sa", "trackId": "st0", "from": 2, "durationInFrames": 20, "type": "audio", "mediaId": "m4" }]
                }
            ]
        }
    }"#;
    let p = Project::parse(raw).unwrap();
    let plan = p.audio().unwrap();
    assert_eq!(plan.clips.len(), 4);
    assert_eq!(plan.active().count(), 3);
    assert_eq!(plan.transitions.len(), 1);
    assert_eq!(plan.transitions[0].left_clip_id, "a1");
    assert!(
        plan.clips
            .iter()
            .any(|c| c.id == "comp-clip/sa" && c.from == 12)
    );
    assert!(plan.clips.iter().any(|c| c.id == "bg" && c.muted));
}

fn effect(body: &str) -> String {
    format!(
        r#""type": "image", "effects": [{{"id": "e", "enabled": true, "effect": {{"type": "gpu-effect", {body}}}}}]"#
    )
}

#[test]
fn adjustment_layers_emit_bottom_to_top_in_draws_at_and_effects_for_is_own_effects() {
    let fx = |id: &str, kind: &str, enabled: bool| {
        format!(
            r#"{{"id": "{id}", "enabled": {enabled}, "effect": {{"type": "gpu-effect", "gpuEffectType": "{kind}"}}}}"#
        )
    };
    let item = IMAGE
        .replace(r#""trackId": "track-0""#, r#""trackId": "track-2""#)
        .replace(
            r#""type": "image""#,
            &format!(
                r#""type": "image", "effects": [{}]"#,
                fx("own", "gpu-sepia", true)
            ),
        );
    let adjustment = |id: &str, track: &str, from: i64, effects: &str| {
        format!(
            r#"{{"id": "{id}", "trackId": "{track}", "from": {from}, "durationInFrames": 10, "type": "adjustment",
                    "effects": [{effects}]}}"#
        )
    };
    let items = [
        item,
        adjustment("lower", "track-1", 0, &fx("l", "gpu-invert", true)),
        adjustment(
            "upper",
            "track-0",
            0,
            &format!(
                "{}, {}",
                fx("u1", "gpu-grayscale", true),
                fx("off", "gpu-contrast", false)
            ),
        ),
        adjustment("later", "track-0", 20, &fx("z", "gpu-exposure", true)),
    ]
    .join(", ");
    let json = project(&items, "").replace(
            r#"{"id": "track-1", "kind": "video", "visible": true, "solo": false, "order": 1, "items": []}"#,
            r#"{"id": "track-1", "kind": "video", "visible": true, "solo": false, "order": 1, "items": []},
               {"id": "track-2", "kind": "video", "visible": true, "solo": false, "order": 2, "items": []}"#,
        );
    let p = Project::parse(&json).unwrap();
    let layer = &p.timeline.layers[0];
    let own_kinds = |frame| {
        p.timeline
            .effects_for(layer, frame)
            .into_iter()
            .map(|e| e.kind)
            .collect::<Vec<_>>()
    };
    assert_eq!(own_kinds(0), ["gpu-sepia"]);
    assert_eq!(own_kinds(10), ["gpu-sepia"]);
    assert_eq!(own_kinds(20), ["gpu-sepia"]);

    let draw_stack = |frame| -> Vec<String> {
        p.timeline
            .draws_at(frame)
            .into_iter()
            .map(|d| match d {
                Draw::Layer(l) => format!("layer:{}", l.id),
                Draw::Adjustment(a) => {
                    let ks: Vec<_> = p
                        .timeline
                        .adjustment_effects(a, frame)
                        .into_iter()
                        .map(|e| e.kind)
                        .collect();
                    format!("adj:{}:{}", a.id, ks.join("+"))
                }
                Draw::Transition(t) => format!("tr:{}", t.transition.id),
            })
            .collect()
    };
    assert_eq!(
        draw_stack(0),
        ["layer:a", "adj:lower:gpu-invert", "adj:upper:gpu-grayscale"]
    );
    assert_eq!(
        draw_stack(9),
        ["layer:a", "adj:lower:gpu-invert", "adj:upper:gpu-grayscale"]
    );
    assert_eq!(draw_stack(10), ["layer:a"]);
    assert_eq!(draw_stack(20), ["layer:a", "adj:later:gpu-exposure"]);
}

const TEXT: &str = r##"{"id": "t", "trackId": "track-0", "from": 0, "durationInFrames": 48, "type": "text",
        "text": "Hi", "fontFamily": "Inter", "fontSize": 32, "fontWeight": "semibold", "color": "#ff8000",
        "textAlign": "left", "textRole": "title", "transform": {"x": 0, "y": 0, "width": 200, "height": 60}}"##;

#[test]
fn reads_a_text_with_0_1_11_s_defaults() {
    let p = Project::parse(&project(TEXT, "")).unwrap();
    let Content::Text(style) = &p.layers_at(0)[0].content else {
        panic!("a text layer");
    };
    assert_eq!(
        (style.font_weight, style.color, style.align, style.vertical),
        (600, [0xff, 0x80, 0x00], HAlign::Left, VAlign::Middle)
    );
    assert_eq!(
        (
            style.line_height,
            style.padding,
            style.letter_spacing,
            style.background
        ),
        (1.2, 16.0, 0.0, None)
    );
}

#[test]
fn reads_a_text_s_stroke_and_underline() {
    let item = TEXT.replace(
        r##""text": "Hi""##,
        r##""text": "Hi", "underline": true, "stroke": {"width": 2.5, "color": "#102030"},
                "backgroundRadius": 6"##,
    );
    let p = Project::parse(&project(&item, "")).unwrap();
    let Content::Text(style) = &p.layers_at(0)[0].content else {
        panic!("a text layer");
    };
    assert_eq!(
        (style.underline, style.stroke, style.background_radius),
        (true, Some((2.5, [0x10, 0x20, 0x30])), 6.0)
    );
    let item = TEXT.replace(
        r##""text": "Hi""##,
        r##""text": "Hi", "stroke": {"width": 0, "color": "#102030"}"##,
    );
    let p = Project::parse(&project(&item, "")).unwrap();
    let Content::Text(style) = &p.layers_at(0)[0].content else {
        panic!("a text layer");
    };
    assert_eq!(style.stroke, None);
}

#[test]
fn reads_a_text_s_spans_over_its_style() {
    let item = TEXT.replace(
            r##""text": "Hi""##,
            r##""text": "Hi", "spanLayout": "inline", "textStylePresetId": "lower-third", "textStyleScale": 1.5,
                "textSpans": [{"text": "Big", "fontSize": 40, "fontWeight": "bold"},
                              {"text": "small", "color": "#00ff00", "underline": true, "letterSpacing": 2},
                              {"fontSize": 99}]"##,
        );
    let p = Project::parse(&project(&item, "")).unwrap();
    let Content::Text(style) = &p.layers_at(0)[0].content else {
        panic!("a text layer");
    };
    assert!(style.inline);
    assert_eq!(style.spans.len(), 2);
    let (a, b) = (&style.spans[0], &style.spans[1]);
    assert_eq!(
        (a.text.as_str(), &a.font, a.color, a.underline),
        (
            "Big",
            &Font {
                family: "Inter".to_owned(),
                size: 40.0,
                weight: 700,
                italic: false
            },
            [0xff, 0x80, 0x00],
            false
        )
    );
    assert_eq!(
        (&b.font, b.color, b.underline, b.letter_spacing),
        (
            &Font {
                family: "Inter".to_owned(),
                size: 32.0,
                weight: 600,
                italic: false
            },
            [0, 0xff, 0],
            true,
            2.0
        )
    );
    let p = Project::parse(&project(TEXT, "")).unwrap();
    let Content::Text(style) = &p.layers_at(0)[0].content else {
        panic!("a text layer");
    };
    assert_eq!(
        (
            style.spans.len(),
            style.spans[0].text.as_str(),
            style.inline
        ),
        (1, "Hi", false)
    );
    for (span, needle) in [
        (
            r##"{"text": "x", "fontStyle": "oblique"}"##,
            "fontStyle: oblique",
        ),
        (r##"{"text": "x", "fontSize": 0}"##, "is 0 px"),
        (r##"{"text": "x", "color": "red"}"##, "colour"),
        (
            r##"{"text": "x", "fontWeight": "black"}"##,
            "fontWeight: black",
        ),
    ] {
        let item = TEXT.replace(
            r##""text": "Hi""##,
            &format!(r##""text": "Hi", "textSpans": [{span}]"##),
        );
        let e = Project::parse(&project(&item, "")).unwrap_err();
        assert!(e.0.contains(needle), "{e} should name {needle}");
    }
    let span_sys = TEXT.replace(
        r##""text": "Hi""##,
        r##""text": "Hi", "textSpans": [{"text": "x", "fontFamily": "Comic Sans MS"}]"##,
    );
    let p_sys = Project::parse(&project(&span_sys, "")).expect("OS/custom span family parses");
    let Content::Text(sys_style) = &p_sys.layers_at(0)[0].content else {
        panic!("a text layer");
    };
    assert_eq!(sys_style.spans[0].font.family, "Comic Sans MS");
    let span_unknown = TEXT.replace(
        r##""text": "Hi""##,
        r##""text": "Hi", "textSpans": [{"text": "x", "shadow": 1}]"##,
    );
    let p_warn = Project::parse(&project(&span_unknown, "")).unwrap();
    assert!(
        p_warn.warnings.iter().any(|w| w.contains("`shadow`")),
        "warnings should name shadow: {:?}",
        p_warn.warnings
    );
    let item = TEXT.replace(
        r##""text": "Hi""##,
        r##""text": "Hi", "fontStyle": "italic",
                "textSpans": [{"text": "a"}, {"text": "b", "fontStyle": "normal"}]"##,
    );
    let p = Project::parse(&project(&item, "")).unwrap();
    let Content::Text(style) = &p.layers_at(0)[0].content else {
        panic!("a text layer");
    };
    let slanted: Vec<bool> = style.spans.iter().map(|s| s.font.italic).collect();
    assert_eq!(slanted, [true, false]);
    let item = TEXT.replace(
        r##""text": "Hi""##,
        r##""text": "Hi", "spanLayout": "grid""##,
    );
    assert!(
        Project::parse(&project(&item, ""))
            .unwrap_err()
            .0
            .contains("spanLayout: grid")
    );
}

#[test]
fn reads_a_text_s_shadow() {
    let item = TEXT.replace(
            r##""text": "Hi""##,
            r##""text": "Hi", "textShadow": {"offsetX": 1.5, "offsetY": -2.25, "blur": 6, "color": "#ff000080"}"##,
        );
    let p = Project::parse(&project(&item, "")).unwrap();
    let Content::Text(style) = &p.layers_at(0)[0].content else {
        panic!("a text layer");
    };
    assert_eq!(
        style.shadow,
        Some(TextShadow {
            offset_x: 1.5,
            offset_y: -2.25,
            blur: 6.0,
            color: [255, 0, 0, 128]
        })
    );
}

#[test]
fn reads_the_css_colours_caption_styles_write_and_writes_hex_back() {
    // The caption presets give a translucent box and shadow as CSS `rgba()`.
    let subtitle = r##"{"id": "cap", "trackId": "track-0", "from": 0, "durationInFrames": 48, "type": "subtitle",
        "cues": [{"id": "c0", "startSeconds": 0, "endSeconds": 1, "text": "Hello"}],
        "fontFamily": "Inter", "fontSize": 32, "color": "#ffffff", "backgroundColor": "rgba(0, 0, 0, 0.55)",
        "textShadow": {"offsetX": 0, "offsetY": 3, "blur": 10, "color": "rgba(0, 0, 0, 0.75)"},
        "transform": {"x": 0, "y": 0, "width": 200, "height": 60}}"##;
    let opaque = TEXT.replace(r##""track-0""##, r##""track-1""##).replace(
        r##""text": "Hi""##,
        r##""text": "Hi", "backgroundColor": "rgb(17, 34, 51)""##,
    );
    let p = Project::parse(&project(&format!("{subtitle}, {opaque}"), "")).unwrap();
    let layers = p.layers_at(0);
    let Content::Subtitle(sub) = &layers.iter().find(|l| l.id == "cap").unwrap().content else {
        panic!("a subtitle layer");
    };
    assert_eq!(sub.background, Some([0, 0, 0, 140]));
    assert_eq!(sub.shadow.map(|s| s.color), Some([0, 0, 0, 191]));
    let Content::Text(text) = &layers.iter().find(|l| l.id == "t").unwrap().content else {
        panic!("a text layer");
    };
    assert_eq!(text.background, Some([17, 34, 51, 255]));

    let json = p.to_json().unwrap();
    for written in ["#0000008c", "#000000bf", "#112233"] {
        assert!(json.contains(written), "{written}");
    }
    assert!(!json.contains("rgb"));
    let reread = Project::parse(&json).unwrap();
    assert_eq!(reread.layers_at(0).len(), 2);
    assert!(reread.layers_at(0).iter().any(
        |l| matches!(&l.content, Content::Subtitle(s) if s.background == Some([0, 0, 0, 140]))
    ));
}

#[test]
fn subtitle_segment_round_trips_source_label_and_cue_ids() {
    let subtitle = r##"{"id": "cap", "trackId": "track-0", "from": 0, "durationInFrames": 48, "type": "subtitle",
        "source": {"type": "transcript", "mediaId": "m-1", "clipId": "v-1"},
        "sourceLabel": "Transcript",
        "cues": [{"id": "cue-1", "startSeconds": 0, "endSeconds": 1.25, "text": "Hello"}],
        "fontFamily": "Inter", "fontSize": 32, "color": "#ffffff",
        "transform": {"x": 0, "y": 0, "width": 200, "height": 60}}"##;
    let parsed = Project::parse(&project(subtitle, "")).unwrap();
    let json = parsed.to_json().unwrap();
    let reread = Project::parse(&json).unwrap();
    let Content::Subtitle(sub) = &reread.timeline.layers[0].content else {
        panic!("expected subtitle layer");
    };
    assert_eq!(sub.source_label.as_deref(), Some("Transcript"));
    assert_eq!(sub.cues.len(), 1);
    assert_eq!(sub.cues[0].id.as_deref(), Some("cue-1"));
    assert_eq!(
        sub.source,
        Some(MetadataValue::Object(
            [
                ("clipId".to_owned(), MetadataValue::String("v-1".into())),
                ("mediaId".to_owned(), MetadataValue::String("m-1".into())),
                (
                    "type".to_owned(),
                    MetadataValue::String("transcript".into())
                ),
            ]
            .into_iter()
            .collect()
        ))
    );
    assert!(json.contains("\"sourceLabel\""));
    assert!(json.contains("\"cue-1\""));
}

#[test]
fn rejects_invalid_css_colours_in_background() {
    for bad in [
        "rgba(0, 0, 0, 2)",
        "rgb(300, 0, 0)",
        "rgba(0, 0, 0, 0.5, 1)",
        "rgb(0, 0)",
        "black",
    ] {
        let item = TEXT.replace(
            r##""text": "Hi""##,
            &format!(r##""text": "Hi", "backgroundColor": "{bad}""##),
        );
        assert!(
            Project::parse(&project(&item, ""))
                .unwrap_err()
                .0
                .contains("backgroundColor"),
            "{bad}"
        );
    }
}

#[test]
fn refuses_the_text_it_does_not_draw() {
    let cases = [
        (r##""fontSize": 32"##, r##""fontSize": 0"##, "is 0 px"),
        (
            r##""text": "Hi""##,
            r##""text": "Hi", "stroke": {"width": 2, "color": "black"}"##,
            "stroke's colour",
        ),
        (
            r##""text": "Hi""##,
            r##""text": "Hi", "textShadow": {"offsetX": 1, "offsetY": 1, "blur": 2, "color": "black"}"##,
            "shadow's colour",
        ),
        (
            r##""text": "Hi""##,
            r##""text": "Hi", "textShadow": {"offsetX": 1, "offsetY": 1, "blur": -2, "color": "#000000"}"##,
            "shadow blur",
        ),
        (
            r##""color": "#ff8000""##,
            r##""color": "red""##,
            "is not #rrggbb",
        ),
        (
            r##""textAlign": "left""##,
            r##""textAlign": "justify""##,
            "`textAlign: justify`",
        ),
        (
            r##""fontWeight": "semibold""##,
            r##""fontWeight": 950"##,
            "`fontWeight: 950`",
        ),
    ];
    for (from, to, needle) in cases {
        let item = TEXT.replace(from, to);
        assert_ne!(item, TEXT, "{from} is in the text item");
        let e = Project::parse(&project(&item, "")).unwrap_err();
        assert!(e.0.contains(needle), "{e} should name {needle}");
    }
}

const LOTTIE: &str = r##"{"id": "l", "trackId": "track-0", "from": 0, "durationInFrames": 48, "type": "lottie",
        "mediaId": "anim", "frameRate": 30, "totalFrames": 90, "src": "blob:x"}"##;

#[test]
fn reads_a_lottie_with_0_1_11_s_defaults() {
    let p = Project::parse(&project(LOTTIE, "")).unwrap();
    let layer = &p.layers_at(0)[0];
    let Content::Lottie { media_id, timing } = &layer.content else {
        panic!("a Lottie layer");
    };
    assert_eq!(media_id, "anim");
    assert_eq!(
        (
            timing.speed,
            timing.looped,
            timing.reversed,
            timing.loop_mode
        ),
        (1.0, true, false, LoopMode::Loop)
    );
    assert_eq!(
        layer.source_size,
        Some((512.0, 512.0)),
        "512 when no size is stored"
    );
}

#[test]
fn refuses_the_lottie_it_does_not_draw() {
    let cases = [
        (r#""src""#, r#""themeId": "dark", "src""#, "`themeId`"),
        (
            r#""src""#,
            r##""colorOverrides": {"a": "#00ff00"}, "src""##,
            "`colorOverrides`",
        ),
        (
            r#""src""#,
            r#""loopMode": "bounce", "src""#,
            "`loopMode: \"bounce\"`",
        ),
        (r#""totalFrames": 90, "#, "", "without `totalFrames`"),
        (
            r#""src""#,
            r#""sourceWidth": 100.5, "src""#,
            "drawn at 100.5x512",
        ),
    ];
    for (from, to, needle) in cases {
        let item = LOTTIE.replace(from, to);
        assert_ne!(item, LOTTIE, "{from} is in the Lottie item");
        let e = Project::parse(&project(&item, "")).unwrap_err();
        assert!(e.0.contains(needle), "{e} should name {needle}");
    }
    let empty = LOTTIE.replace(r#""src""#, r#""textOverrides": {}, "src""#);
    assert!(
        Project::parse(&project(&empty, "")).is_ok(),
        "empty overrides draw as none"
    );
}

const PAIR: &str = r#"{"id": "a", "trackId": "track-1", "from": 0, "durationInFrames": 30, "type": "image",
        "mediaId": "m"}, {"id": "b", "trackId": "track-1", "from": 30, "durationInFrames": 30, "type": "image",
        "mediaId": "m"}, {"id": "top", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "image",
        "mediaId": "m"}"#;
const FADE: &str = r#"{"id": "t", "type": "crossfade", "presentation": "fade", "timing": "linear",
        "leftClipId": "a", "rightClipId": "b", "trackId": "track-1", "durationInFrames": 10, "alignment": 0.5}"#;

fn with_transition(transition: &str) -> String {
    project(PAIR, "").replace(
        r#""transitions": []"#,
        &format!(r#""transitions": [{transition}]"#),
    )
}

#[test]
fn a_transition_draws_its_clips_over_its_window() {
    let p = Project::parse(&with_transition(FADE)).unwrap();
    let ids = |frame| -> Vec<String> {
        p.timeline
            .draws_at(frame)
            .iter()
            .map(|d| match d {
                Draw::Layer(l) => l.id.clone(),
                Draw::Transition(t) => format!(
                    "{}:{}>{}({}>{})@{:.4}",
                    t.transition.id,
                    t.left.from,
                    t.right.from,
                    t.left_span.0,
                    t.right_span.0,
                    t.progress
                ),
                Draw::Adjustment(a) => a.id.clone(),
            })
            .collect()
    };
    assert_eq!(ids(24), ["a", "top"]);
    assert_eq!(ids(25), ["t:0>30(0>25)@0.0000", "top"]);
    assert_eq!(ids(30), ["t:0>30(0>25)@0.5556", "top"]);
    assert_eq!(ids(34), ["t:0>30(0>25)@1.0000", "top"]);
    assert_eq!(ids(35), ["b", "top"]);
}

#[test]
fn refuses_the_transitions_it_does_not_draw() {
    let cases = [
        (
            r#""presentation": "fade""#,
            r#""presentation": "notARealTransition""#,
            "unknown transition",
        ),
        (
            r#""alignment": 0.5"#,
            r#""alignment": 0.5, "direction": "sideways""#,
            "`direction: \"sideways\"`",
        ),
        (
            r#""alignment": 0.5"#,
            r#""alignment": 0.5, "properties": {"edgeSoftness": "soft"}"#,
            "the property",
        ),
        (
            r#""timing": "linear""#,
            r#""timing": "bounce""#,
            "`timing: \"bounce\"`",
        ),
    ];
    for (from, to, needle) in cases {
        let t = FADE.replace(from, to);
        assert_ne!(t, FADE, "{from} is in the transition");
        let e = Project::parse(&with_transition(&t)).unwrap_err();
        assert!(e.0.contains(needle), "{e} should name {needle}");
    }
    let blended = with_transition(FADE).replacen(
        r#""type": "image""#,
        r#""type": "image", "blendMode": "multiply""#,
        1,
    );
    assert!(
        Project::parse(&blended).is_ok(),
        "transition participants with blend modes are unlocked in D24"
    );
    let spring = FADE.replace(r#""timing": "linear""#, r#""timing": "spring""#);
    assert!(
        Project::parse(&with_transition(&spring)).is_ok(),
        "spring is drawn linear"
    );
}

#[test]
fn blend_modes_are_read_by_their_index() {
    let with = |mode: &str| {
        IMAGE.replace(
            r#""type": "image""#,
            &format!(r#""type": "image", "blendMode": "{mode}""#),
        )
    };
    let read = |items: &str| Project::parse(&project(items, "")).unwrap().layers()[0].blend_mode;
    assert_eq!(read(IMAGE), 0);
    assert_eq!(read(&with("normal")), 0);
    assert_eq!(read(&with("multiply")), 3);
    assert_eq!(read(&with("difference")), 17);
}

#[test]
fn reads_per_clip_metadata_and_embedded_native_media_map() {
    let raw = r#"{
        "schemaVersion": "2.1",
        "metadata": {"width": 1920, "height": 1080, "fps": 30},
        "media": {
            "m0": "/Volumes/SSD/clip0.mp4",
            "m1": {"path": "media/clip1.mp4"},
            "m2": {"filePath": "/tmp/clip2.png"},
            "web": "blob:https://example.com/123"
        },
        "timeline": {
            "tracks": [
                {"id": "t0", "kind": "video", "order": 0},
                {"id": "t1", "kind": "audio", "order": 1}
            ],
            "items": [
                {
                    "id": "v0", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m0", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 60, "metadata": {"gyroOffsetMs": 12.5, "highlightScore": 0.9}
                },
                {
                    "id": "a0", "trackId": "t1", "from": 0, "durationInFrames": 30,
                    "type": "audio", "mediaId": "m1", "metadata": {"lufs": -14.0}
                }
            ],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"#;
    let parsed = Project::parse(raw).unwrap();
    assert!(
        parsed.warnings.is_empty(),
        "unexpected warnings: {:?}",
        parsed.warnings
    );
    assert_eq!(
        parsed.media.get("m0").map(String::as_str),
        Some("/Volumes/SSD/clip0.mp4")
    );
    assert_eq!(
        parsed.media.get("m1").map(String::as_str),
        Some("media/clip1.mp4")
    );
    assert_eq!(
        parsed.media.get("m2").map(String::as_str),
        Some("/tmp/clip2.png")
    );
    assert!(!parsed.media.contains_key("web"));
    assert_eq!(
        parsed.layers()[0]
            .metadata
            .as_ref()
            .and_then(|m| m.get("gyroOffsetMs"))
            .and_then(|v| v.as_f64()),
        Some(12.5)
    );
}

#[test]
fn parses_stabilization_and_shadow_pieces_on_video() {
    let raw = project(
        r#"{
            "id": "v0", "trackId": "track-0", "from": 0, "durationInFrames": 30,
            "type": "video", "mediaId": "m0", "sourceWidth": 3840, "sourceHeight": 2160,
            "stabilization": {
                "enabled": true,
                "method": "Default",
                "params": {"smoothness": 0.5, "use_gravity": true},
                "fov": 1.1,
                "horizonLockPercent": 25.0,
                "horizonLockRoll": 1.5,
                "adaptiveZoomSeconds": 4.0,
                "framingX": -0.25,
                "framingY": 0.1
            },
            "shadowRemoval": {
                "mark": {"x": 100, "y": 100, "sourceFrame": 0, "radius": 24},
                "ranges": [{"startFrame": 10, "endFrame": 40, "credits": 1, "jobId": "j1", "passJobId": "p1"}],
                "pieces": [{"jobId": "j1", "path": "media/m0/shadow/10_30.mp4", "startFrame": 10, "frames": 30}],
                "pending": []
            }
        }"#,
        "",
    );
    let parsed = Project::parse(&raw).expect("parse video with stabilization & shadowRemoval");
    let Content::Video {
        stabilization,
        shadow_pieces,
        shadow_ranges,
        ..
    } = &parsed.layers()[0].content
    else {
        panic!("expected video");
    };
    let stab = stabilization.as_deref().expect("stabilization present");
    assert!(stab.enabled);
    assert_eq!(stab.method, "Default");
    assert_eq!(stab.params.get("smoothness"), Some(&0.5));
    assert_eq!(stab.params.get("use_gravity"), Some(&1.0));
    assert_eq!(stab.fov, 1.1);
    assert_eq!(stab.horizon_lock_percent, 25.0);
    assert_eq!(stab.framing_x, Some(-0.25));
    assert_eq!(shadow_pieces.len(), 1);
    assert_eq!(shadow_pieces[0].job_id, "j1");
    assert_eq!(shadow_pieces[0].start_frame, 10);
    assert_eq!(shadow_pieces[0].frames, 30);
    assert_eq!(
        shadow_pieces[0].path.as_deref(),
        Some("media/m0/shadow/10_30.mp4")
    );
    assert_eq!(shadow_ranges.len(), 1);
    assert_eq!(shadow_ranges[0].job_id, "j1");
    assert_eq!(shadow_ranges[0].start_frame, 10);
    assert_eq!(shadow_ranges[0].end_frame, 40);
}

#[test]
fn visual_frame_hashes_ignore_audio_and_scope_edits_to_overlapping_frames() {
    let base_json = r#"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 1080, "height": 1920, "fps": 30 },
        "timeline": {
            "masterBusDb": 0,
            "tracks": [
                { "id": "v0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] },
                { "id": "a0", "kind": "audio", "visible": true, "solo": false, "order": 1, "items": [] }
            ],
            "items": [
                { "id": "c1", "trackId": "v0", "from": 0, "durationInFrames": 20, "type": "image", "mediaId": "m1", "transform": { "opacity": 1 } },
                { "id": "c2", "trackId": "v0", "from": 20, "durationInFrames": 20, "type": "image", "mediaId": "m2", "transform": { "opacity": 1 } },
                { "id": "aud", "trackId": "a0", "from": 0, "durationInFrames": 40, "type": "audio", "mediaId": "ma", "volume": -3 }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"#;
    let audio_edit_json = base_json
        .replace("\"masterBusDb\": 0", "\"masterBusDb\": -6")
        .replace("\"volume\": -3", "\"volume\": 2");
    let clip2_edit_json = base_json.replace(
        "\"id\": \"c2\", \"trackId\": \"v0\", \"from\": 20, \"durationInFrames\": 20, \"type\": \"image\", \"mediaId\": \"m2\", \"transform\": { \"opacity\": 1 }",
        "\"id\": \"c2\", \"trackId\": \"v0\", \"from\": 20, \"durationInFrames\": 20, \"type\": \"image\", \"mediaId\": \"m2\", \"transform\": { \"opacity\": 0.5 }",
    );

    let p_base = Project::parse(base_json).unwrap();
    let p_audio = Project::parse(&audio_edit_json).unwrap();
    let p_clip2 = Project::parse(&clip2_edit_json).unwrap();

    let h_base = p_base.visual_frame_hashes((270, 480), &HashMap::new());
    let h_audio = p_audio.visual_frame_hashes((270, 480), &HashMap::new());
    let h_clip2 = p_clip2.visual_frame_hashes((270, 480), &HashMap::new());
    let h_resized = p_base.visual_frame_hashes((540, 960), &HashMap::new());
    let proxies = HashMap::from([(
        "m2".to_string(),
        std::path::PathBuf::from("/tmp/m2_proxy.mp4"),
    )]);
    let h_proxied = p_base.visual_frame_hashes((270, 480), &proxies);

    assert_eq!(h_base.len(), 40);
    assert_eq!(
        h_base, h_audio,
        "audio edits must not invalidate video hashes"
    );
    assert_eq!(
        h_base[0..20],
        h_clip2[0..20],
        "c1 range unchanged when editing c2"
    );
    assert_ne!(h_base[20..40], h_clip2[20..40], "c2 range must change");
    assert_ne!(h_base, h_resized, "render_size change invalidates frames");
    assert_eq!(h_base[0..20], h_proxied[0..20], "m1 unaffected by m2 proxy");
    assert_ne!(h_base[20..40], h_proxied[20..40], "m2 proxy invalidates c2");
}

#[test]
fn visual_frame_hashes_invalidate_transition_overlap_when_participating_clip_changes() {
    let make = |c1_opacity: f64| {
        format!(
            r#"{{
                "schemaVersion": "2.1",
                "id": "p",
                "name": "p",
                "metadata": {{ "width": 1080, "height": 1920, "fps": 30 }},
                "timeline": {{
                    "masterBusDb": 0,
                    "tracks": [
                        {{ "id": "v0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }}
                    ],
                    "items": [
                        {{ "id": "c1", "trackId": "v0", "from": 0, "durationInFrames": 20, "type": "image", "mediaId": "m1", "transform": {{ "opacity": {c1_opacity} }} }},
                        {{ "id": "c2", "trackId": "v0", "from": 20, "durationInFrames": 20, "type": "image", "mediaId": "m2", "transform": {{ "opacity": 1 }} }}
                    ],
                    "transitions": [
                        {{ "id": "t1", "type": "visual", "presentation": "fade", "timing": "linear", "leftClipId": "c1", "rightClipId": "c2", "trackId": "v0", "durationInFrames": 10 }}
                    ],
                    "keyframes": [],
                    "compositions": []
                }}
            }}"#
        )
    };
    let h1 = Project::parse(&make(1.0))
        .unwrap()
        .visual_frame_hashes((270, 480), &HashMap::new());
    let h2 = Project::parse(&make(0.4))
        .unwrap()
        .visual_frame_hashes((270, 480), &HashMap::new());
    assert_ne!(h1[15..25], h2[15..25]);
    assert_eq!(h1[25..40], h2[25..40]);
}

#[test]
fn upcoming_video_clips_sorts_filters_hidden_and_prerolls_motion_blur() {
    let json = r##"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 1080, "height": 1920, "fps": 60 },
        "timeline": {
            "tracks": [
                { "id": "t-vis", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] },
                { "id": "t-hid", "kind": "video", "visible": false, "solo": false, "order": 1, "items": [] }
            ],
            "items": [
                { "id": "c-past", "trackId": "t-vis", "from": 0, "durationInFrames": 30, "type": "video", "mediaId": "m0", "sourceStart": 0 },
                { "id": "c-hidden", "trackId": "t-hid", "from": 40, "durationInFrames": 30, "type": "video", "mediaId": "m_hid", "sourceStart": 0 },
                { "id": "c-second", "trackId": "t-vis", "from": 90, "durationInFrames": 30, "type": "video", "mediaId": "m2", "sourceStart": 300, "sourceFps": 60 },
                {
                    "id": "c-first-mb", "trackId": "t-vis", "from": 60, "durationInFrames": 30, "type": "video", "mediaId": "m1",
                    "sourceStart": 100, "sourceFps": 60,
                    "motionBlur": { "shutterDegrees": 180, "smoothSlowMotion": "optical-flow" }
                },
                { "id": "c-far", "trackId": "t-vis", "from": 400, "durationInFrames": 30, "type": "video", "mediaId": "m3", "sourceStart": 0 }
            ]
        }
    }"##;
    let project = Project::parse(json).expect("parse");
    let upcoming = project.upcoming_video_clips(10, 180, 2);
    assert_eq!(upcoming.len(), 2);
    assert_eq!(upcoming[0].layer_id, "c-first-mb");
    assert_eq!(upcoming[0].media_id, "m1");
    assert_eq!(upcoming[0].from_frame, 60);
    assert!((upcoming[0].start_seconds - 99.0 / 60.0).abs() < 1e-6);

    assert_eq!(upcoming[1].layer_id, "c-second");
    assert_eq!(upcoming[1].media_id, "m2");
    assert!((upcoming[1].start_seconds - 300.0 / 60.0).abs() < 1e-6);
}

#[test]
fn upcoming_video_clips_descends_into_nested_compositions_and_detects_shadow_pieces() {
    let json = r##"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 1080, "height": 1920, "fps": 60 },
        "timeline": {
            "tracks": [
                { "id": "t-vis", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }
            ],
            "items": [
                { "id": "comp-layer-active", "trackId": "t-vis", "from": 0, "durationInFrames": 100, "type": "composition", "compositionId": "comp-active", "sourceStart": 0, "compositionWidth": 1080, "compositionHeight": 1920 },
                { "id": "comp-layer-upcoming", "trackId": "t-vis", "from": 100, "durationInFrames": 120, "type": "composition", "compositionId": "comp-upcoming", "sourceStart": 0, "compositionWidth": 1080, "compositionHeight": 1920 }
            ],
            "compositions": [
                {
                    "id": "comp-active",
                    "name": "Active Nested",
                    "width": 1080,
                    "height": 1920,
                    "fps": 60,
                    "durationInFrames": 240,
                    "tracks": [
                        { "id": "ct-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }
                    ],
                    "items": [
                        { "id": "nested-now", "trackId": "ct-0", "from": 0, "durationInFrames": 50, "type": "video", "mediaId": "m_now", "sourceStart": 0 },
                        {
                            "id": "nested-next", "trackId": "ct-0", "from": 50, "durationInFrames": 100, "type": "video", "mediaId": "m_clean",
                            "sourceStart": 120, "sourceFps": 60,
                            "shadowRemoval": {
                                "pieces": [
                                    { "jobId": "job-7", "startFrame": 100, "frames": 60, "path": "shadow/clean-7.mp4" }
                                ],
                                "ranges": [
                                    { "jobId": "job-7", "startFrame": 100, "endFrame": 160 }
                                ]
                            }
                        }
                    ]
                },
                {
                    "id": "comp-upcoming",
                    "name": "Upcoming Nested",
                    "width": 1080,
                    "height": 1920,
                    "fps": 60,
                    "durationInFrames": 120,
                    "tracks": [
                        { "id": "ut-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }
                    ],
                    "items": [
                        { "id": "upcoming-child", "trackId": "ut-0", "from": 0, "durationInFrames": 120, "type": "video", "mediaId": "m_up", "sourceStart": 30, "sourceFps": 60 }
                    ]
                }
            ]
        }
    }"##;
    let project = Project::parse(json).expect("parse");
    let upcoming = project.upcoming_video_clips(20, 180, 4);
    assert_eq!(upcoming.len(), 2);
    assert_eq!(upcoming[0].layer_id, "nested-next");
    assert_eq!(upcoming[0].media_id, "m_clean");
    assert_eq!(upcoming[0].from_frame, 50);
    assert_eq!(
        upcoming[0].shadow_piece.as_ref().map(|p| p.job_id.as_str()),
        Some("job-7")
    );
    assert_eq!(upcoming[1].layer_id, "upcoming-child");
    assert_eq!(upcoming[1].media_id, "m_up");
    assert_eq!(upcoming[1].from_frame, 100);
    assert!((upcoming[1].start_seconds - 30.0 / 60.0).abs() < 1e-6);
}

#[test]
fn stabilized_clips_from_prioritizes_active_and_upcoming_before_passed() {
    let json = r##"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 1080, "height": 1920, "fps": 60 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }],
            "items": [
                {
                    "id": "c0", "trackId": "t0", "from": 0, "durationInFrames": 100, "type": "video", "mediaId": "m0",
                    "stabilization": { "enabled": true, "method": "Default" }
                },
                {
                    "id": "c1", "trackId": "t0", "from": 100, "durationInFrames": 100, "type": "video", "mediaId": "m1",
                    "stabilization": { "enabled": true, "method": "Default" }
                },
                {
                    "id": "c2", "trackId": "t0", "from": 200, "durationInFrames": 100, "type": "video", "mediaId": "m2",
                    "stabilization": { "enabled": true, "method": "Default" }
                }
            ]
        }
    }"##;
    let project = Project::parse(json).expect("parse");
    let ordered: Vec<String> = project
        .stabilized_clips_from(150)
        .into_iter()
        .map(|(id, ..)| id)
        .collect();
    assert_eq!(ordered, vec!["m1", "m2", "m0"]);
}

#[test]
fn xform5_hidden_mask_and_adjustment_tracks_are_ignored() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "timeline": {
            "tracks": [
                { "id": "t-mask-hidden", "kind": "video", "visible": false, "order": 0, "items": [] },
                { "id": "t-adj-hidden", "kind": "video", "visible": false, "order": 1, "items": [] },
                { "id": "t-vid", "kind": "video", "visible": true, "order": 2, "items": [] }
            ],
            "items": [
                { "id": "m1", "trackId": "t-mask-hidden", "from": 0, "durationInFrames": 30,
                  "type": "shape", "isMask": true, "shapeType": "rectangle",
                  "transform": { "x": 0, "y": 0, "width": 100, "height": 100 } },
                { "id": "adj1", "trackId": "t-adj-hidden", "from": 0, "durationInFrames": 30,
                  "type": "adjustment",
                  "effects": [{ "id": "e1", "enabled": true, "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-invert" } }] },
                { "id": "v1", "trackId": "t-vid", "from": 0, "durationInFrames": 30,
                  "type": "image", "mediaId": "m" }
            ],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"##;
    let p = Project::parse(raw).unwrap();
    let v1 = p.timeline.layer("v1").unwrap();
    assert!(
        p.masks_over(v1, 5).is_empty(),
        "masks on hidden tracks must not apply"
    );
    assert!(
        p.timeline.effects_for(v1, 5).is_empty(),
        "adjustments on hidden tracks must not apply"
    );
    assert_eq!(
        p.timeline.draws_at(5).len(),
        1,
        "only the visible video layer should be emitted by draws_at"
    );
}

#[test]
fn play6_xform6_transition_keeps_participant_from_intact_so_keyframes_do_not_jump() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [
                { "id": "a", "trackId": "t0", "from": 0, "durationInFrames": 30, "type": "image", "mediaId": "m",
                  "sourceWidth": 320, "sourceHeight": 180 },
                { "id": "b", "trackId": "t0", "from": 30, "durationInFrames": 30, "type": "image", "mediaId": "m",
                  "sourceWidth": 320, "sourceHeight": 180,
                  "transform": { "x": 0, "y": 0, "width": 160, "height": 90 } }
            ],
            "transitions": [{
                "id": "tr", "type": "crossfade", "presentation": "fade", "timing": "linear",
                "leftClipId": "a", "rightClipId": "b", "trackId": "t0", "durationInFrames": 10, "alignment": 0.5
            }],
            "keyframes": [{
                "itemId": "b",
                "lanes": [{
                    "property": "x",
                    "keyframes": [
                        { "id": "k0", "frame": 0, "value": 0, "easing": "linear" },
                        { "id": "k1", "frame": 10, "value": 100, "easing": "linear" }
                    ]
                }]
            }],
            "compositions": []
        }
    }"##;
    let p = Project::parse(raw).unwrap();
    let draws34 = p.timeline.draws_at(34);
    let Draw::Transition(t) = &draws34[0] else {
        panic!("expected transition at frame 34");
    };
    assert_eq!(
        t.right.from, 30,
        "transition must not mutate participant layer.from (was shifted to 25)"
    );
    let scene = crate::compose::Scene::root(&p);
    let placed_in_trans = crate::compose::layer_placement(&scene, &t.right, (320, 180), 34)
        .unwrap()
        .unwrap();
    let b_after = p.timeline.layer("b").unwrap();
    let placed_after = crate::compose::layer_placement(&scene, b_after, (320, 180), 35)
        .unwrap()
        .unwrap();
    // At frame 34 (rel=4): x = 40 -> media.x = 160 + 40 - 80 = 120
    // At frame 35 (rel=5): x = 50 -> media.x = 160 + 50 - 80 = 130
    assert!(
        (placed_in_trans.media[0] - 120.0).abs() < 1e-3,
        "at frame 34 media.x must be 120.0 (rel=4 -> x=40), got {}",
        placed_in_trans.media[0]
    );
    assert!(
        (placed_after.media[0] - 130.0).abs() < 1e-3,
        "at frame 35 media.x must be 130.0 (rel=5 -> x=50), got {}",
        placed_after.media[0]
    );
}

#[test]
fn v21_null_layer_parents_child_without_emitting_placement() {
    let null_item = r#"{"id": "null-layer", "trackId": "track-0", "from": 0, "durationInFrames": 48, "type": "null",
        "transform": {"x": 40, "y": 25, "width": 100, "height": 100, "rotation": 0}}"#;
    let child = IMAGE.replace(
        r#""type": "image""#,
        r#""type": "image", "transformParent": {"parentItemId": "null-layer",
            "parentReference": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0},
            "childLocalReference": {"x": 0, "y": 0, "width": 320, "height": 180, "rotation": 0},
            "childWorldReference": {"x": 0, "y": 0, "width": 320, "height": 180, "rotation": 0}}"#,
    );
    let p = Project::parse(&project(&format!("{null_item}, {child}"), "")).unwrap();
    let scene = crate::compose::Scene::root(&p);
    let null_layer = p.timeline.layer("null-layer").unwrap();
    assert!(matches!(null_layer.content, Content::Null));
    assert!(
        crate::compose::layer_placement(&scene, null_layer, (320, 180), 0)
            .unwrap()
            .is_none(),
        "Content::Null must emit no draw placement"
    );
    let world_child = crate::graph::world(&scene, "a", 0.0, 24.0).unwrap();
    assert!((world_child.x - 40.0).abs() < 1e-6);
    assert!((world_child.y - 25.0).abs() < 1e-6);
}

#[test]
fn v21_guide_layer_renders_in_preview_but_is_omitted_on_export() {
    let guide = IMAGE
        .replace(r#""id": "a""#, r#""id": "guide""#)
        .replace(r#""type": "image""#, r#""type": "image", "isGuide": true"#);
    let main_layer = IMAGE.replace(r#""id": "a""#, r#""id": "main""#);
    let p = Project::parse(&project(&format!("{guide}, {main_layer}"), "")).unwrap();
    assert_eq!(p.timeline.draws_at(0).len(), 2);
    let exported = p.timeline.draws_for_export(0);
    assert_eq!(exported.len(), 1);
    match &exported[0] {
        Draw::Layer(l) => assert_eq!(l.id, "main"),
        _ => panic!("expected main layer"),
    }
}

#[test]
fn v21_rejects_legacy_keyframe_keys_and_fuzz_malformed_inputs_never_panic() {
    for bad_kf in [
        r#","keyframes": [{"itemId": "a", "properties": []}]"#,
        r#","keyframes": [{"itemId": "a", "lanes": [], "vectorProperties": []}]"#,
        r#","keyframes": [{"itemId": "a", "lanes": [], "propertyLinks": []}]"#,
        r#","keyframes": [{"itemId": "a", "lanes": [], "separatedVectorProperties": []}]"#,
    ] {
        assert!(
            Project::parse(&project(IMAGE, bad_kf)).is_err(),
            "legacy keyframe shape must be rejected: {bad_kf}"
        );
    }

    // Deterministic fuzz smoke corpus matching fuzz/fuzz_targets/project_v21.rs
    let corpus = [
        "",
        "{}",
        "null",
        "[]",
        r#"{"schemaVersion":"2.1"}"#,
        r#"{"schemaVersion":"2.1","metadata":{"width":0,"height":0,"fps":0},"timeline":{}}"#,
        r#"{"schemaVersion":"2.1","metadata":{"width":1920,"height":1080,"fps":1e99},"timeline":{"tracks":"bad"}}"#,
        r#"{"schemaVersion":"2.1","metadata":{"width":320,"height":180,"fps":24},"timeline":{"tracks":[{"id":"t","order":0}],"items":[{"id":"x","trackId":"t","from":-5,"durationInFrames":0,"type":"unknown"}],"keyframes":[{"itemId":"x","lanes":[{"property":"effect:nonexistent:id:k","keyframes":[{"frame":0,"value":"NaN"}]}]}]}}"#,
    ];
    for s in corpus {
        let _ = Project::parse(s);
    }
}

#[test]
fn v21_perf_1000_frames_20_animated_properties() {
    let mut lane_strs = Vec::new();
    let props = [
        "x",
        "y",
        "width",
        "height",
        "anchorX",
        "anchorY",
        "rotation",
        "opacity",
        "cornerRadius",
        "cropLeft",
        "cropRight",
        "cropTop",
        "cropBottom",
        "cropSoftness",
        "volume",
        "effect:gpu-exposure:e5:exposure",
        "effect:gpu-brightness:e1:amount",
        "effect:gpu-contrast:e2:amount",
        "effect:gpu-saturation:e3:amount",
        "effect:gpu-gaussian-blur:e4:samples",
    ];
    for prop in props {
        lane_strs.push(format!(
            r#"{{"property":"{prop}","keyframes":[{{"id":"k0","frame":0,"value":0.1,"easing":"ease-in-out"}},{{"id":"k1","frame":500,"value":0.9,"easing":"cubic-bezier","easingConfig":{{"type":"cubic-bezier","x1":0.25,"y1":0.1,"x2":0.25,"y2":1.0}}}},{{"id":"k2","frame":999,"value":0.3,"easing":"linear"}}]}}"#
        ));
    }
    let raw = format!(
        r#"{{"schemaVersion":"2.1","metadata":{{"width":1920,"height":1080,"fps":60}},"timeline":{{"tracks":[{{"id":"t0","kind":"video","visible":true,"order":0}}],"items":[{{"id":"item-1","trackId":"t0","from":0,"durationInFrames":1000,"type":"image","mediaId":"m0","sourceWidth":1920,"sourceHeight":1080,"effects":[{{"id":"e1","enabled":true,"effect":{{"type":"gpu-effect","gpuEffectType":"gpu-brightness","params":{{"amount":0}}}}}},{{"id":"e2","enabled":true,"effect":{{"type":"gpu-effect","gpuEffectType":"gpu-contrast","params":{{"amount":1}}}}}},{{"id":"e3","enabled":true,"effect":{{"type":"gpu-effect","gpuEffectType":"gpu-saturation","params":{{"amount":1}}}}}},{{"id":"e4","enabled":true,"effect":{{"type":"gpu-effect","gpuEffectType":"gpu-gaussian-blur","params":{{"samples":12}}}}}},{{"id":"e5","enabled":true,"effect":{{"type":"gpu-effect","gpuEffectType":"gpu-exposure","params":{{"exposure":0}}}}}}]}}],"transitions":[],"keyframes":[{{"itemId":"item-1","lanes":[{}]}}],"compositions":[]}}}}"#,
        lane_strs.join(",")
    );
    let p = Project::parse(&raw).expect("perf project");
    let kf = p.timeline.keyframes("item-1").expect("item keyframes");
    let base_effects = &p.timeline.layer("item-1").unwrap().effects;
    let base_tf = crate::transforms::resolve_transform(None, (1920.0, 1080.0), None);

    let mut samples_us = Vec::with_capacity(5);
    for _ in 0..5 {
        let t0 = std::time::Instant::now();
        let mut acc = 0.0_f64;
        for f in 0..1000 {
            let ff = f as f64;
            let tf = kf.transform(&base_tf, ff, 60.0);
            let ef = crate::effects::resolve_animated_effects(base_effects, Some(kf), ff);
            acc += tf.x + tf.rotation + ef.len() as f64;
        }
        std::hint::black_box(acc);
        samples_us.push(t0.elapsed().as_secs_f64() * 1e6);
    }
    samples_us.sort_by(f64::total_cmp);
    let median_us = samples_us[samples_us.len() / 2];
    println!(
        "v21_perf_1000_frames_20_animated_properties median: {median_us:.1} us (samples: {samples_us:?})"
    );
}

#[test]
fn project_for_viewport_promotes_subcomposition_without_mutating_root() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "metadata": { "width": 1920, "height": 1080, "fps": 60, "backgroundColor": "#112233" },
        "media": { "m0": "clip.mp4" },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{ "id": "root-item", "trackId": "t0", "from": 0, "durationInFrames": 30, "type": "image", "mediaId": "m0" }],
            "transitions": [],
            "keyframes": [],
            "compositions": [
                {
                    "id": "comp-1",
                    "fps": 24,
                    "width": 720,
                    "height": 1280,
                    "durationInFrames": 48,
                    "tracks": [{ "id": "ct0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                    "items": [{ "id": "sub-item", "trackId": "ct0", "from": 0, "durationInFrames": 24, "type": "shape", "shapeType": "rectangle" }],
                    "transitions": [],
                    "keyframes": []
                }
            ]
        }
    }"##;

    let project = Project::parse(raw).expect("parse");
    let root_view = project.project_for_viewport(None).expect("root view");
    assert_eq!(
        (root_view.width, root_view.height, root_view.fps),
        (1920, 1080, 60.0)
    );
    assert!(root_view.timeline.layer("root-item").is_some());

    let sub_view = project
        .project_for_viewport(Some("comp-1"))
        .expect("subcomp view");
    assert_eq!(
        (sub_view.width, sub_view.height, sub_view.fps),
        (720, 1280, 24.0)
    );
    assert_eq!(sub_view.length_in_frames(), 48);
    assert!(sub_view.timeline.layer("sub-item").is_some());
    assert!(sub_view.timeline.layer("root-item").is_none());
    assert_eq!(
        sub_view.media.get("m0").map(String::as_str),
        Some("clip.mp4")
    );
    assert!(sub_view.compositions.contains_key("comp-1"));

    assert!(project.project_for_viewport(Some("missing")).is_err());
}

#[test]
fn project_for_viewport_applies_composition_background_and_bus_audio_eq() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "metadata": { "width": 1920, "height": 1080, "fps": 30, "backgroundColor": "#112233" },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [],
            "transitions": [],
            "keyframes": [],
            "compositions": [
                {
                    "id": "comp-bg",
                    "fps": 30,
                    "width": 1080,
                    "height": 1920,
                    "durationInFrames": 60,
                    "backgroundColor": "#445566",
                    "busAudioEq": { "enabled": true, "lowGainDb": 3.5 },
                    "tracks": [{ "id": "ct0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                    "items": [],
                    "transitions": [],
                    "keyframes": []
                },
                {
                    "id": "comp-fallback",
                    "fps": 30,
                    "width": 800,
                    "height": 600,
                    "durationInFrames": 60,
                    "tracks": [{ "id": "ct1", "kind": "video", "visible": true, "order": 0, "items": [] }],
                    "items": [],
                    "transitions": [],
                    "keyframes": []
                }
            ]
        }
    }"##;

    let project = Project::parse(raw).expect("parse");
    let custom = project
        .project_for_viewport(Some("comp-bg"))
        .expect("custom");
    assert_eq!(custom.background, [0x44, 0x55, 0x66]);
    assert!(
        custom
            .bus_audio_eq
            .as_ref()
            .is_some_and(|eq| eq.enabled && (eq.low_gain_db - 3.5).abs() < 1e-6)
    );

    let fallback = project
        .project_for_viewport(Some("comp-fallback"))
        .expect("fallback");
    assert_eq!(fallback.background, [0x11, 0x22, 0x33]);
    assert!(fallback.bus_audio_eq.is_none());

    let roundtrip = Project::parse(&project.to_json().expect("serialize")).expect("reparse");
    assert_eq!(
        roundtrip.compositions["comp-bg"].background,
        Some([0x44, 0x55, 0x66])
    );
    assert!(roundtrip.compositions["comp-bg"].bus_audio_eq.is_some());
}

#[test]
fn mixer_routing_buses_and_channel_maps_survive_a_round_trip() {
    let items = r#"{"id": "a", "trackId": "track-0", "from": 0, "durationInFrames": 48, "type": "audio",
            "mediaId": "m", "audioChannelMap": [2, 3]},
        {"id": "v", "trackId": "track-1", "from": 0, "durationInFrames": 48, "type": "video",
            "mediaId": "mv", "src": "x.mov", "audioChannelMap": [0]}"#;
    let buses = r#", "audioBuses": [
            {"id": "dialogue", "name": "Dialogue", "volume": -3, "muted": false, "outputBusId": "stems",
             "sends": [{"busId": "verb", "levelDb": -12, "preFader": true}]},
            {"id": "stems", "name": "Stems", "volume": 0, "pan": -0.25},
            {"id": "verb", "name": "Verb", "volume": -6, "muted": true, "outputBusId": "stems"}]"#;
    let json = project(items, buses).replace(
        r#""order": 0, "items": []}"#,
        r#""order": 0, "items": [], "volume": -2, "pan": 0.5, "outputBusId": "dialogue",
            "sends": [{"busId": "verb", "levelDb": -6}],
            "automation": {"volume": [{"frame": 0, "value": -10, "easing": "linear"},
                                      {"frame": 24, "value": 0, "easing": "linear"}]}}"#,
    );
    let p = Project::parse(&json).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let again = Project::parse(&p.to_json().unwrap()).unwrap();
    assert_eq!(again.timeline.audio_buses, p.timeline.audio_buses);
    assert_eq!(again.timeline.tracks, p.timeline.tracks);
    let track = &again.timeline.tracks[0];
    assert_eq!(track.routing.pan, 0.5);
    assert_eq!(track.routing.output.as_deref(), Some("dialogue"));
    assert_eq!(track.routing.sends[0].bus_id, "verb");
    assert!(!track.routing.sends[0].pre_fader);
    assert_eq!(track.routing.automation.volume.len(), 2);
    assert!(
        track.routing.automation.pan.is_empty(),
        "a missing lane reads as empty"
    );
    assert_eq!(again.timeline.audio[0].channel_map, Some(vec![2, 3]));
    let embedded = again.timeline.layers.iter().find_map(|l| match &l.content {
        crate::project::types::Content::Video { embedded_audio, .. } => {
            embedded_audio.channel_map.clone()
        }
        _ => None,
    });
    assert_eq!(embedded, Some(vec![0]));

    let plan = again.audio().unwrap();
    let ids: Vec<&str> = plan.strips.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["track-0", "track-1", "dialogue", "verb", "stems"]);
    assert_eq!(plan.strips[0].output, Some(2));
    assert_eq!(plan.strips[2].sends[0].target, 3);
    assert!(plan.strips[2].sends[0].pre_fader);
    assert_eq!(plan.strips[3].output, Some(4));
    assert!(plan.strips[3].muted);
}

#[test]
fn routing_that_cannot_be_honoured_is_a_warning() {
    let json = project(
        "",
        r#", "audioBuses": [{"id": "a", "outputBusId": "b"}, {"id": "b", "outputBusId": "a"}]"#,
    )
    .replace(
        r#""order": 0, "items": []}"#,
        r#""order": 0, "items": [], "outputBusId": "ghost"}"#,
    );
    let p = Project::parse(&json).unwrap();
    // The loop, the edge it drops to break it, and the unknown bus.
    assert_eq!(p.warnings.len(), 3, "{:?}", p.warnings);
    assert!(p.warnings.iter().any(|w| w.contains("in a loop")));
    assert!(p.warnings.iter().any(|w| w.contains("`ghost`")));
    let plan = p.audio().unwrap();
    assert!(
        plan.strips
            .iter()
            .all(|s| s.output.is_none_or(|o| o < plan.strips.len()))
    );
    let dup = project("", r#", "audioBuses": [{"id": "track-0"}]"#);
    assert!(
        Project::parse(&dup)
            .unwrap_err()
            .0
            .contains("two mixer strips")
    );
}

#[test]
fn the_working_format_round_trips_and_stays_the_engines() {
    let float32 = project("", "").replace(
        r##""backgroundColor": "#202020""##,
        r##""backgroundColor": "#202020", "workingFormat": "float32""##,
    );
    let p = Project::parse(&float32).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert_eq!(p.working_format, WorkingFormat::Float32);
    assert_eq!(Project::parse(&p.to_json().unwrap()).unwrap(), p);

    let default = Project::parse(&project("", "")).unwrap();
    assert_eq!(default.working_format, WorkingFormat::Float16);

    let bad = project("", "").replace(
        r##""backgroundColor": "#202020""##,
        r##""backgroundColor": "#202020", "workingFormat": "float64""##,
    );
    assert!(
        Project::parse(&bad)
            .unwrap_err()
            .0
            .contains("workingFormat")
    );

    // A document patch sets metadata whole; the working format survives it and cannot be set by it.
    let patch = r##"{"ops": [{"op": "set", "key": "metadata",
        "value": {"width": 640, "height": 360, "fps": 24, "backgroundColor": "#202020"}}]}"##;
    let (patched, _) = io::apply_compat_json_patch(&p, None, patch).unwrap();
    assert_eq!(
        (patched.width, patched.working_format),
        (640, WorkingFormat::Float32)
    );
    let sneaky = r##"{"ops": [{"op": "set", "key": "metadata",
        "value": {"width": 640, "height": 360, "fps": 24, "workingFormat": "float32"}}]}"##;
    let (patched, _) = io::apply_compat_json_patch(&default, None, sneaky).unwrap();
    assert_eq!(patched.working_format, WorkingFormat::Float16);

    // The preview's RAM cache keys frames on the working format, so switching it redraws them; float16 keeps the
    // keys it had.
    let half = Project::parse(&project(IMAGE, "")).unwrap();
    let mut switched = half.clone();
    switched.working_format = WorkingFormat::Float32;
    let none = HashMap::new();
    let (half_keys, float_keys) = (
        half.visual_frame_hashes((64, 36), &none),
        switched.visual_frame_hashes((64, 36), &none),
    );
    assert_eq!(half_keys.len(), 48);
    assert!(half_keys.iter().zip(&float_keys).all(|(a, b)| a != b));
}

#[test]
fn colour_management_round_trips_hashes_and_stays_the_engines() {
    let managed = project("", "").replace(
        r##""backgroundColor": "#202020""##,
        r##""backgroundColor": "#202020", "workingFormat": "float32", "colorManagement": {
            "config": "ocio://studio-config-v4.0.0_aces-v2.0_ocio-v2.5", "workingSpace": "ACEScg",
            "display": "sRGB - Display", "view": "ACES 2.0 - SDR 100 nits (Rec.709)",
            "hdrView": "ACES 2.0 - HDR 1000 nits (P3 D65)"}"##,
    );
    let p = Project::parse(&managed).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    assert_eq!(p.color_management, Some(ColorManagement::aces()));
    assert_eq!(Project::parse(&p.to_json().unwrap()).unwrap(), p);

    // Absent, the project is not colour managed and the frame keys are those it had.
    let plain = Project::parse(&project(IMAGE, "")).unwrap();
    assert_eq!(plain.color_management, None);
    let mut switched = plain.clone();
    switched.working_format = WorkingFormat::Float32;
    let float_keys = switched.visual_frame_hashes((64, 36), &HashMap::new());
    switched.color_management = Some(ColorManagement::aces());
    let managed_keys = switched.visual_frame_hashes((64, 36), &HashMap::new());
    assert!(float_keys.iter().zip(&managed_keys).all(|(a, b)| a != b));

    for (bad, why) in [
        (r#""config": "ocio://default""#, "not pinned"),
        (r#""config": "relative/config.ocio""#, "absolute"),
        (r#""workingSpace": " ""#, "empty"),
    ] {
        let key = bad.split(':').next().unwrap();
        let doc = managed.replace(
            &managed[managed.find(key).unwrap()..]
                .split([',', '}'])
                .next()
                .unwrap()
                .to_string(),
            bad,
        );
        let err = Project::parse(&doc).unwrap_err().0;
        assert!(err.contains(why), "{bad}: {err}");
    }

    // A document patch keeps the engine's colour management and cannot set it.
    let patch = r##"{"ops": [{"op": "set", "key": "metadata",
        "value": {"width": 640, "height": 360, "fps": 24, "backgroundColor": "#202020"}}]}"##;
    let (patched, _) = io::apply_compat_json_patch(&p, None, patch).unwrap();
    assert_eq!(patched.color_management, Some(ColorManagement::aces()));
    let default = Project::parse(&project("", "")).unwrap();
    let sneaky = r##"{"ops": [{"op": "set", "key": "metadata", "value": {"width": 640, "height": 360,
        "fps": 24, "colorManagement": {"config": "ocio://cg-config-v4.0.0_aces-v2.0_ocio-v2.5",
        "workingSpace": "ACEScg", "display": "sRGB - Display", "view": "Raw", "hdrView": "Raw"}}}]}"##;
    let (patched, _) = io::apply_compat_json_patch(&default, None, sneaky).unwrap();
    assert_eq!(patched.color_management, None);
}

#[test]
fn reversed_video_split_preserves_source_bounds_audio_and_undo() {
    use crate::commands::Command;
    use crate::project::Content;
    use crate::session::Session;

    let item = r#"{
        "id": "v1", "trackId": "track-0", "from": 0, "durationInFrames": 60,
        "type": "video", "mediaId": "m1", "src": "file:///a.mp4",
        "sourceStart": 10, "sourceEnd": 70, "sourceFps": 24, "isReversed": true
    }"#;
    let p = Project::parse(&project(item, "")).unwrap();
    let mut session = Session::new(p, 0);
    session
        .apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "v1".into(),
                split_frame: 20,
                new_item_id: "v2".into(),
            },
            None,
        )
        .unwrap();

    // Left piece (frames 0..20) plays reversed source frames 69..50 -> [50, 70]
    let left = session
        .project()
        .timeline
        .layers
        .iter()
        .find(|l| l.id == "v1")
        .unwrap();
    let right = session
        .project()
        .timeline
        .layers
        .iter()
        .find(|l| l.id == "v2")
        .unwrap();
    if let Content::Video {
        clip,
        embedded_audio,
        ..
    } = &left.content
    {
        assert_eq!(clip.timing.source_start, Some(50.0));
        assert_eq!(clip.timing.source_end, Some(70.0));
        assert_eq!(embedded_audio.source_start_exact, 50.0);
    } else {
        panic!("expected left video");
    }
    // Right piece (frames 20..60) plays reversed source frames 49..10 -> [10, 50]
    if let Content::Video {
        clip,
        embedded_audio,
        ..
    } = &right.content
    {
        assert_eq!(clip.timing.source_start, Some(10.0));
        assert_eq!(clip.timing.source_end, Some(50.0));
        assert_eq!(embedded_audio.source_start_exact, 10.0);
    } else {
        panic!("expected right video");
    }

    // Undo restores original bounds [10, 70] and embedded audio start 10
    session.undo(None).unwrap();
    assert_eq!(session.project().timeline.layers.len(), 1);
    let restored = &session.project().timeline.layers[0];
    assert_eq!(restored.duration_in_frames, 60);
    if let Content::Video {
        clip,
        embedded_audio,
        ..
    } = &restored.content
    {
        assert_eq!(clip.timing.source_start, Some(10.0));
        assert_eq!(clip.timing.source_end, Some(70.0));
        assert_eq!(embedded_audio.source_start_exact, 10.0);
    } else {
        panic!("expected restored video");
    }
}

#[test]
fn reversed_video_embedded_audio_anchors_at_source_end() {
    // Video has sourceStart=0, sourceEnd=60, duration=30 -> video renders 59..30,
    // so embedded audio must anchor its reversed window at [30..60], not [0..30].
    let item = r#"{
        "id": "v1", "trackId": "track-0", "from": 0, "durationInFrames": 30,
        "type": "video", "mediaId": "m1", "src": "file:///a.mp4",
        "sourceStart": 0, "sourceEnd": 60, "sourceFps": 24, "isReversed": true
    }"#;
    let p = Project::parse(&project(item, "")).unwrap();
    let audio = p.audio().unwrap().clips;
    assert_eq!(audio.len(), 1);
    assert!(audio[0].is_reversed);
    assert!((audio[0].source_start_exact - 30.0).abs() < 1e-6);
    assert_eq!(audio[0].source_start, 30);
}

#[test]
fn accepts_css_numeric_font_weights_in_projects_and_commands() {
    use crate::commands::Command;
    use crate::session::Session;

    let cases: &[(&str, u16, &str)] = &[
        ("100", 400, "normal"),
        ("200", 400, "normal"),
        ("300", 400, "normal"),
        ("400", 400, "normal"),
        ("500", 500, "medium"),
        ("600", 600, "semibold"),
        ("700", 700, "bold"),
        ("800", 700, "bold"),
        ("900", 700, "bold"),
        ("\"100\"", 400, "normal"),
        ("\"400\"", 400, "normal"),
        ("\"500\"", 500, "medium"),
        ("\"600\"", 600, "semibold"),
        ("\"700\"", 700, "bold"),
        ("\"900\"", 700, "bold"),
    ];
    for &(raw, expected_weight, expected_name) in cases {
        let item = TEXT.replace(
            r##""fontWeight": "semibold""##,
            &format!(r##""fontWeight": {raw}"##),
        );
        let p = Project::parse(&project(&item, ""))
            .unwrap_or_else(|e| panic!("fontWeight {raw} should parse: {e}"));
        let Content::Text(style) = &p.layers_at(0)[0].content else {
            panic!("expected text layer");
        };
        assert_eq!(style.font_weight, expected_weight, "top-level {raw}");
        let saved = p.to_json().unwrap();
        assert!(
            saved.contains(&format!(r#""fontWeight":"{expected_name}""#)),
            "saved JSON for {raw} should map to {expected_name}: {saved}"
        );
        let reloaded = Project::parse(&saved).unwrap();
        let Content::Text(reloaded_style) = &reloaded.layers_at(0)[0].content else {
            panic!("expected reloaded text layer");
        };
        assert_eq!(reloaded_style.font_weight, expected_weight);
    }

    // Text spans and subtitles accept numeric weights too.
    let spanned = TEXT.replace(
        r##""text": "Hi""##,
        r##""text": "Hi", "textSpans": [{"text": "A", "fontWeight": 600}, {"text": "B", "fontWeight": "800"}]"##,
    );
    let p = Project::parse(&project(&spanned, "")).expect("span numeric weights");
    let Content::Text(style) = &p.layers_at(0)[0].content else {
        panic!("expected text layer");
    };
    assert_eq!(style.spans[0].font.weight, 600);
    assert_eq!(style.spans[1].font.weight, 700);

    let subtitle = r##"{"id": "cap", "trackId": "track-0", "from": 0, "durationInFrames": 48, "type": "subtitle",
        "cues": [{"id": "c0", "startSeconds": 0, "endSeconds": 1, "text": "Hello"}],
        "fontFamily": "Inter", "fontSize": 32, "fontWeight": 600, "color": "#ffffff",
        "transform": {"x": 0, "y": 0, "width": 200, "height": 60}}"##;
    let sub_p = Project::parse(&project(subtitle, "")).expect("subtitle numeric weight");
    let Content::Subtitle(sub) = &sub_p.layers_at(0)[0].content else {
        panic!("expected subtitle layer");
    };
    assert_eq!(sub.font_weight, 600);

    // Commands (`insertItems` and `patchItems`) accept numeric weights and persist mapped names.
    let mut session = Session::from_json(&project("", ""), 1).unwrap();
    session
        .apply(
            Command::InsertItems {
                composition_id: None,
                items_json: r##"[{"id": "t1", "trackId": "track-0", "from": 0, "durationInFrames": 30, "type": "text", "text": "Hello", "fontWeight": 600, "color": "#ffffff"}]"##.into(),
                repair_transitions: false,
            },
            Some(1),
        )
        .expect("insertItems with fontWeight: 600");
    let Content::Text(t1) = &session.project().timeline.layer("t1").unwrap().content else {
        panic!("expected text layer");
    };
    assert_eq!(t1.font_weight, 600);

    session
        .apply(
            Command::PatchItems {
                composition_id: None,
                patches_json: r##"[{"id": "t1", "fontWeight": "900"}]"##.into(),
                repair_transitions: false,
            },
            Some(2),
        )
        .expect("patchItems with fontWeight: \"900\"");
    let Content::Text(t1_after) = &session.project().timeline.layer("t1").unwrap().content else {
        panic!("expected text layer");
    };
    assert_eq!(t1_after.font_weight, 700);
}

#[test]
fn enum_validation_errors_name_field_and_allowed_values_without_0_1_11() {
    let text_cases: &[(&str, &str, &str, &str)] = &[
        (
            r##""fontWeight": "semibold""##,
            r##""fontWeight": 950"##,
            "fontWeight",
            "semibold",
        ),
        (
            r##""fontWeight": "semibold""##,
            r##""fontWeight": "black""##,
            "fontWeight",
            "bold",
        ),
        (
            r##""text": "Hi""##,
            r##""text": "Hi", "fontStyle": "oblique""##,
            "fontStyle",
            "italic",
        ),
        (
            r##""textAlign": "left""##,
            r##""textAlign": "justify""##,
            "textAlign",
            "center",
        ),
        (
            r##""text": "Hi""##,
            r##""text": "Hi", "verticalAlign": "baseline""##,
            "verticalAlign",
            "middle",
        ),
        (
            r##""text": "Hi""##,
            r##""text": "Hi", "spanLayout": "grid""##,
            "spanLayout",
            "inline",
        ),
    ];
    for &(from, to, field, allowed_sample) in text_cases {
        let item = TEXT.replace(from, to);
        let err = Project::parse(&project(&item, "")).unwrap_err().0;
        assert!(err.contains(field), "missing field `{field}` in: {err}");
        assert!(
            err.contains(allowed_sample),
            "missing allowed value `{allowed_sample}` in: {err}"
        );
        assert!(
            !err.contains("0.1.11"),
            "misleading 0.1.11 reference still present in: {err}"
        );
    }

    let other_cases: &[(&str, &str, &str)] = &[
        (
            &LOTTIE.replace(r#""src""#, r#""loopMode": "bounce", "src""#),
            "loopMode",
            "pingpong",
        ),
        (
            r#"{"id": "n", "trackId": "track-1", "from": 0, "durationInFrames": 48, "type": "controller", "controllerKind": "spline"}"#,
            "controllerKind",
            "null",
        ),
        (
            &IMAGE.replace(
                r#""type": "image""#,
                r#""type": "image", "blendMode": "plus-lighter""#,
            ),
            "blendMode",
            "multiply",
        ),
        (
            &IMAGE.replace(
                r#""type": "image""#,
                r#""type": "image", "effects": [{"id": "e", "enabled": true, "effect": {"type": "css-filter"}}]"#,
            ),
            "effect.type",
            "gpu-effect",
        ),
    ];
    for &(items, field, allowed_sample) in other_cases {
        let err = Project::parse(&project(items, "")).unwrap_err().0;
        assert!(err.contains(field), "missing field `{field}` in: {err}");
        assert!(
            err.contains(allowed_sample),
            "missing allowed value `{allowed_sample}` in: {err}"
        );
        assert!(
            !err.contains("0.1.11"),
            "misleading 0.1.11 reference still present in: {err}"
        );
    }

    let tr_timing_err = Project::parse(&with_transition(
        &FADE.replace(r#""timing": "linear""#, r#""timing": "bounce""#),
    ))
    .unwrap_err()
    .0;
    assert!(tr_timing_err.contains("timing") && tr_timing_err.contains("ease-in-out"));
    assert!(!tr_timing_err.contains("0.1.11"), "{tr_timing_err}");

    let tr_dir_err = Project::parse(&with_transition(&FADE.replace(
        r#""alignment": 0.5"#,
        r#""alignment": 0.5, "direction": "sideways""#,
    )))
    .unwrap_err()
    .0;
    assert!(tr_dir_err.contains("direction") && tr_dir_err.contains("from-left"));
    assert!(!tr_dir_err.contains("0.1.11"), "{tr_dir_err}");
}

#[test]
fn mapped_css_font_weights_emit_project_warnings_while_exact_weights_do_not() {
    for &(raw, expected_target) in &[
        ("100", "normal (400)"),
        ("200", "normal (400)"),
        ("300", "normal (400)"),
        ("\"300\"", "normal (400)"),
        ("800", "bold (700)"),
        ("900", "bold (700)"),
        ("\"900\"", "bold (700)"),
    ] {
        let item = TEXT.replace(
            r##""fontWeight": "semibold""##,
            &format!(r##""fontWeight": {raw}"##),
        );
        let p = Project::parse(&project(&item, "")).expect("mapped numeric weight parses");
        assert!(
            p.warnings
                .iter()
                .any(|w| w.contains("fontWeight") && w.contains(expected_target)),
            "expected warning mentioning `{expected_target}` for fontWeight {raw}, got: {:?}",
            p.warnings
        );
    }

    for raw in ["400", "500", "600", "700", "\"600\"", "\"semibold\""] {
        let item = TEXT.replace(
            r##""fontWeight": "semibold""##,
            &format!(r##""fontWeight": {raw}"##),
        );
        let p = Project::parse(&project(&item, "")).expect("exact weight parses");
        assert!(
            p.warnings.is_empty(),
            "exact fontWeight {raw} must not warn, got: {:?}",
            p.warnings
        );
    }
}

#[test]
fn patch_items_and_insert_items_surface_parse_warnings_in_session_delta() {
    use crate::commands::Command;
    use crate::session::Session;

    let mut session = Session::from_json(&project("", ""), 1).expect("empty session");

    let insert_delta = session
        .apply(
            Command::InsertItems {
                composition_id: None,
                items_json: r##"[{"id":"t1","type":"text","trackId":"track-0","from":0,"durationInFrames":30,"text":"Hi","fontWeight":200}]"##.into(),
                repair_transitions: false,
            },
            Some(1),
        )
        .expect("insertItems with fontWeight 200");
    let insert_json = serde_json::to_value(&insert_delta).expect("serialize insert delta");
    let insert_warns = insert_json["warnings"]
        .as_array()
        .expect("insertItems delta must carry warnings");
    assert!(
        insert_warns.iter().any(|w| {
            let s = w.as_str().unwrap_or("");
            s.contains("fontWeight") && s.contains("200") && s.contains("normal (400)")
        }),
        "expected fontWeight 200 warning in insertItems delta, got: {insert_json}"
    );

    let patch_delta = session
        .apply(
            Command::PatchItems {
                composition_id: None,
                patches_json: r##"[{"id":"t1","fontWeight":900}]"##.into(),
                repair_transitions: false,
            },
            Some(2),
        )
        .expect("patchItems with fontWeight 900");
    let patch_json = serde_json::to_value(&patch_delta).expect("serialize patch delta");
    let patch_warns = patch_json["warnings"]
        .as_array()
        .expect("patchItems delta must carry warnings");
    assert!(
        patch_warns.iter().any(|w| {
            let s = w.as_str().unwrap_or("");
            s.contains("fontWeight") && s.contains("900") && s.contains("bold (700)")
        }),
        "expected fontWeight 900 warning in patchItems delta, got: {patch_json}"
    );

    let batch_delta = session
        .apply(
            Command::Batch {
                composition_id: None,
                cross_scope: false,
                commands: vec![Command::PatchItems {
                    composition_id: None,
                    patches_json: r##"[{"id":"t1","fontWeight":100}]"##.into(),
                    repair_transitions: false,
                }],
            },
            Some(3),
        )
        .expect("batch patchItems with fontWeight 100");
    let batch_json = serde_json::to_value(&batch_delta).expect("serialize batch delta");
    let batch_warns = batch_json["warnings"]
        .as_array()
        .expect("batch delta must preserve sub-command warnings");
    assert!(
        batch_warns.iter().any(|w| {
            let s = w.as_str().unwrap_or("");
            s.contains("fontWeight") && s.contains("100") && s.contains("normal (400)")
        }),
        "expected fontWeight 100 warning in batch delta, got: {batch_json}"
    );

    let clean_delta = session
        .apply(
            Command::PatchItems {
                composition_id: None,
                patches_json: r##"[{"id":"t1","fontWeight":600}]"##.into(),
                repair_transitions: false,
            },
            Some(4),
        )
        .expect("patchItems with exact fontWeight 600");
    let clean_json = serde_json::to_value(&clean_delta).expect("serialize clean delta");
    assert!(
        clean_json.get("warnings").is_none(),
        "exact fontWeight 600 must omit empty warnings field, got: {clean_json}"
    );
}
