use super::*;
use crate::outline::Tessellation;
use crate::project::{MaskBooleanMode, ProjectError};
use editor_types::compose::{LayerPlacement, MaskCoverage};

fn project(transform: &str, crop: &str) -> Project {
    Project::parse(&format!(
        r##"{{"schemaVersion": "2.1",
          "metadata": {{"width": 320, "height": 180, "fps": 24}},
          "timeline": {{"tracks": [{{"id": "t", "kind": "video", "order": 0, "items": []}}],
            "items": [{{"id": "a", "trackId": "t", "from": 0, "durationInFrames": 1, "type": "image",
              "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180{transform}{crop}}}],
            "transitions": [], "keyframes": [], "compositions": []}}}}"##
    ))
    .unwrap()
}

fn place(transform: &str, crop: &str) -> Result<LayerPlacement, ProjectError> {
    let p = project(transform, crop);
    Ok(layer_placement(&Scene::root(&p), &p.layers()[0], (320, 180), 0)?.expect("a layer drawn"))
}

#[test]
fn an_editor_holding_an_item_replaces_its_resolved_transform_after_the_keyframes() {
    let p = |live: &str| {
        Project::parse(&format!(
            r##"{{"schemaVersion": "2.1", "metadata": {{"width": 320, "height": 180, "fps": 24}},
              "timeline": {{"tracks": [{{"id": "t", "kind": "video", "order": 0, "items": []}}],
                "items": [{{"id": "a", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image", "mediaId": "m",
                  "sourceWidth": 320, "sourceHeight": 180, "transform": {{"x": 0, "y": 0, "width": 160, "height": 90}}{live}}},
                  {{"id": "b", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image", "mediaId": "m",
                  "sourceWidth": 320, "sourceHeight": 180, "transform": {{"x": 20, "y": 0, "width": 160, "height": 90}},
                  "transformParent": {{"parentItemId": "a", "parentReference": {{"x": 0, "y": 0, "width": 160, "height": 90, "rotation": 0}}, "childLocalReference": {{"x": 20, "y": 0, "width": 160, "height": 90, "rotation": 0}}, "childWorldReference": {{"x": 20, "y": 0, "width": 160, "height": 90, "rotation": 0}}}}}}],
                "transitions": [],
                "keyframes": [{{"itemId": "a", "lanes": [{{"property": "x", "keyframes": [{{"id": "k0", "frame": 0, "value": 0, "easing": "linear"}}, {{"id": "k1", "frame": 10, "value": 100, "easing": "linear"}}]}}]}}],
                "compositions": []}}}}"##
        ))
        .unwrap()
    };
    let plain = p("");
    let x_at = |project: &Project, id: &str, frame: f64| {
        graph::world(&Scene::root(project), id, frame, 24.0)
            .expect("the item")
            .x
    };
    assert_eq!(x_at(&plain, "a", 5.0), 50.0);
    let held = p(r#", "livePreview": {"transform": {"x": 300}}"#);
    for frame in [0.0, 5.0, 9.0] {
        assert_eq!(x_at(&held, "a", frame), 300.0);
    }
    assert_eq!(
        x_at(&held, "b", 5.0) - x_at(&plain, "b", 5.0),
        300.0 - 50.0,
        "the child follows the held parent"
    );
    let wide = p(r#", "livePreview": {"transform": {"width": 200}}"#);
    assert_eq!(x_at(&wide, "a", 5.0), 50.0);
}

#[test]
fn unlocked_aspect_ratio_stretches_media_to_fill_box() {
    let project = Project::parse(
        r##"{"schemaVersion": "2.1", "metadata": {"width": 1080, "height": 1920, "fps": 30},
          "timeline": {"tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}],
            "items": [
              {"id": "locked", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image",
               "mediaId": "m", "sourceWidth": 1920, "sourceHeight": 1080,
               "transform": {"width": 500, "height": 1000}},
              {"id": "stretched", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image",
               "mediaId": "m", "sourceWidth": 1920, "sourceHeight": 1080,
               "transform": {"width": 500, "height": 1000, "aspectRatioLocked": false}},
              {"id": "live_stretched", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image",
               "mediaId": "m", "sourceWidth": 1920, "sourceHeight": 1080,
               "transform": {"width": 500, "height": 1000},
               "livePreview": {"transform": {"width": 500, "height": 1000, "aspectRatioLocked": false}}}
            ]}}"##,
    )
    .unwrap();
    let scene = Scene::root(&project);
    let layers = project.layers();
    let locked = layer_placement(&scene, &layers[0], (1920, 1080), 0)
        .unwrap()
        .unwrap();
    let stretched = layer_placement(&scene, &layers[1], (1920, 1080), 0)
        .unwrap()
        .unwrap();
    let live_stretched = layer_placement(&scene, &layers[2], (1920, 1080), 0)
        .unwrap()
        .unwrap();
    assert!(locked.media[3] < 300.0);
    assert_eq!(&stretched.media[2..], &[500.0, 1000.0]);
    assert_eq!(&live_stretched.media[2..], &[500.0, 1000.0]);
}

#[test]
fn a_composition_fills_its_box_and_plays_its_own_frames() {
    let p = Project::parse(
        r##"{"schemaVersion": "2.1", "metadata": {"width": 320, "height": 180, "fps": 24},
          "timeline": {"tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}],
            "items": [{"id": "k", "trackId": "t", "from": 4, "durationInFrames": 40, "type": "composition",
              "compositionId": "S", "compositionWidth": 160, "compositionHeight": 90, "sourceStart": 2,
              "transform": {"width": 200, "height": 60}}],
            "transitions": [], "keyframes": [],
            "compositions": [{"id": "S", "fps": 30, "width": 640, "height": 360, "durationInFrames": 10,
              "tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}], "items": [],
              "transitions": [], "keyframes": []}]}}"##,
    )
    .unwrap();
    let root = Scene::root(&p);
    let layer = &p.layers()[0];
    let placed = layer_placement(&root, layer, (160, 90), 4)
        .unwrap()
        .unwrap();
    assert_eq!(placed.media, placed.viewport);
    assert_eq!(&placed.media[2..], &[200.0, 60.0]);
    let (inner, local) = root.inside(&p, layer, 4).unwrap();
    assert_eq!((inner.canvas, inner.fps, local), ((640.0, 360.0), 30.0, 2));
    assert_eq!(root.inside(&p, layer, 8).unwrap().1, 2 + 5);
    assert!(root.inside(&p, layer, 11).is_none());
}

#[test]
fn crops_are_normalized_as_0_1_11_draws_them() {
    let t = r#", "transform": {"width": 160, "height": 90}"#;
    let plain = place(t, r#", "crop": {"left": 0.2, "right": 0.1}"#).unwrap();
    let refit = place(t, r#", "crop": {"left": 0.2, "right": 0.1, "refit": true}"#).unwrap();
    assert_eq!(refit, plain);
    let soft = place(t, r#", "crop": {"softness": 0.1}"#).unwrap();
    assert_eq!(soft, place(t, "").unwrap());
    assert_eq!(soft.feather, [0.0; 4]);
}

#[test]
fn a_picture_under_half_its_size_takes_a_mip_level() {
    let pic = (320, 180);
    for (scale, level) in [
        (1.0, 0),
        (0.6, 0),
        (0.5, 1),
        (0.45, 1),
        (0.3, 1),
        (0.27, 1),
        (0.25, 2),
        (0.2, 2),
        (0.125, 3),
    ] {
        assert_eq!(
            mip_level(pic, (320.0 * scale, 180.0 * scale)),
            level,
            "scale {scale}"
        );
    }
    assert_eq!(mip_level(pic, (100.0, 180.0)), 0);
    assert_eq!(mip_level(pic, (0.0, 0.0)), 0);
}

#[test]
fn a_masks_mode_and_keyframed_expansion_reach_the_mask_set_in_canvas_pixels() {
    let p = |keyframes: &str| {
        Project::parse(&format!(
            r##"{{"schemaVersion": "2.1", "metadata": {{"width": 320, "height": 180, "fps": 24}},
              "timeline": {{"tracks": [{{"id": "m", "kind": "video", "order": 0, "items": []}},
                                      {{"id": "t", "kind": "video", "order": 1, "items": []}}],
                "items": [{{"id": "a", "trackId": "t", "from": 0, "durationInFrames": 20, "type": "image",
                    "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180}},
                  {{"id": "k", "trackId": "m", "from": 0, "durationInFrames": 20, "type": "shape",
                    "shapeType": "ellipse", "fillColor": "#ffffff", "isMask": true, "maskType": "alpha",
                    "maskMode": "subtract", "maskExpansion": 4,
                    "transform": {{"x": 0, "y": 0, "width": 100, "height": 60, "rotation": 0, "opacity": 1}}}}],
                "transitions": [], "keyframes": [{keyframes}], "compositions": []}}}}"##
        ))
        .unwrap()
    };
    let at = |p: &Project, size: (u32, u32), frame: i64| {
        let set = mask_set(&Scene::root_at(p, size), &p.layers()[0], frame).unwrap();
        (set.masks[0].mode, set.masks[0].expansion)
    };
    let animated = p(
        r#"{"itemId": "k", "lanes": [{"property": "maskExpansion", "keyframes": [
        {"id": "e0", "frame": 0, "value": -12, "easing": "linear"},
        {"id": "e1", "frame": 10, "value": 12, "easing": "linear"}]}]}"#,
    );
    let full = (320, 180);
    assert_eq!(at(&animated, full, 0), (MaskBooleanMode::Subtract, -12.0));
    assert_eq!(at(&animated, full, 5), (MaskBooleanMode::Subtract, 0.0));
    assert_eq!(at(&animated, full, 15), (MaskBooleanMode::Subtract, 12.0));
    assert_eq!(
        at(&animated, (160, 90), 0).1,
        -6.0,
        "it scales with the canvas"
    );
    assert_eq!(at(&p(""), full, 0).1, 4.0, "no lane: the base value");
}

#[test]
fn masks_take_the_coverage_0_1_11_gives_them() {
    use crate::project::{MaskLayer, MaskShapeKind};
    use crate::transforms::TransformProperties;
    let m = |shape, rotation: f64, clip: bool, invert: bool, opacity: f64| MaskLayer {
        id: "m".into(),
        track_id: "t".into(),
        from: 0,
        duration_in_frames: 1,
        shape,
        transform: Some(TransformProperties {
            width: Some(100.0),
            height: Some(60.0),
            rotation: Some(rotation),
            ..Default::default()
        }),
        clip,
        boolean_mode: Default::default(),
        expansion: 0.0,
        invert,
        opacity,
        feather: 0.0,
        corner_radius: 0.0,
        aspect_locked: true,
        parent: None,
        motion_layers: Vec::new(),
        motion_modifiers: Vec::new(),
        live: None,
        live_path_vertices: None,
        enabled: true,
    };
    let canvas = (320.0, 180.0);
    let rect = || MaskShapeKind::Rectangle;
    let place = |l: MaskLayer| {
        let mut segments = Vec::new();
        let resolved = resolve_transform(l.transform.as_ref(), canvas, None);
        let shape = mask_shape(&l, &resolved, canvas, Tessellation::Standard, &mut segments);
        (shape, segments)
    };
    let shape = |l: MaskLayer| place(l).0.coverage;
    assert_eq!(shape(m(rect(), 0.0, true, false, 1.0)), MaskCoverage::Rect);
    assert_eq!(shape(m(rect(), 90.0, true, false, 1.0)), MaskCoverage::Rect);
    assert_eq!(
        shape(m(rect(), 10.0, true, false, 1.0)),
        MaskCoverage::Outline
    );
    assert_eq!(
        shape(m(rect(), 0.0, true, true, 1.0)),
        MaskCoverage::Outline
    );
    assert_eq!(
        shape(m(MaskShapeKind::Ellipse, 0.0, true, false, 1.0)),
        MaskCoverage::Outline
    );
    assert_eq!(
        shape(m(rect(), 0.0, true, false, 0.5)),
        MaskCoverage::FillRect
    );
    assert_eq!(
        shape(m(rect(), 0.0, false, false, 1.0)),
        MaskCoverage::FillRect
    );
    assert_eq!(
        shape(m(MaskShapeKind::Heart, 0.0, false, false, 1.0)),
        MaskCoverage::FillOutline
    );
    let (hard, segments) = place(m(rect(), 0.0, true, false, 1.0));
    assert_eq!(hard.rect, [110.0, 60.0, 210.0, 120.0]);
    assert_eq!((hard.outline, segments.len()), ([0, 4], 4));
    let (ellipse, segments) = place(m(MaskShapeKind::Ellipse, 0.0, true, false, 1.0));
    let n = ellipse.outline[1] as usize;
    assert!(n >= 4 * 8 && n.is_multiple_of(4), "{n} chords");
    assert_eq!(segments[n - 1][2..], segments[0][..2]);
    assert_eq!(ellipse.rect, [110.0, 60.0, 210.0, 120.0]);
    let (empty, _) = place(m(MaskShapeKind::Path(Vec::new()), 0.0, true, false, 1.0));
    assert_eq!(empty.outline, [0, 0]);
}

#[test]
fn rounded_corners_clip_only_what_leaves_them() {
    let full = place(
        r#", "transform": {"width": 160, "height": 90, "cornerRadius": 12}"#,
        "",
    )
    .unwrap();
    let clip = full.rounded.expect("a clip");
    assert_eq!((clip.rect, clip.radius), ([80.0, 45.0, 160.0, 90.0], 12.0));
    let big = place(
        r#", "transform": {"width": 160, "height": 90, "cornerRadius": 70}"#,
        "",
    )
    .unwrap();
    assert_eq!(big.rounded.unwrap().radius, 45.0);
    let odd = place(
        r#", "transform": {"x": 0.3, "y": 0.2, "width": 160.4, "height": 90.2, "cornerRadius": 50}"#,
        "",
    );
    assert!(odd.unwrap().rounded.is_some());
    let narrow = place(
        r#", "transform": {"width": 400, "height": 90, "cornerRadius": 12}"#,
        "",
    )
    .unwrap();
    assert_eq!(narrow.rounded, None);
    let cropped_rounded = place(
        r#", "transform": {"cornerRadius": 12}"#,
        r#", "crop": {"left": 0.1}"#,
    )
    .unwrap();
    let rounded = cropped_rounded
        .rounded
        .expect("cropped layer keeps rounded clip");
    assert!((rounded.rect[0] - 32.0).abs() < 1e-3 && (rounded.rect[2] - 288.0).abs() < 1e-3);
}

#[test]
fn refuses_what_the_compositor_does_not_draw() {
    let crop = r#", "crop": {"left": 0.1}"#;
    assert!(place("", crop).is_ok());
    assert!(place(r#", "transform": {"rotation": 180}"#, crop).is_ok());
    assert!(place(r#", "transform": {"rotation": 12}"#, crop).is_ok());
    let soft = place("", r#", "crop": {"left": 0.1, "softness": 0.1}"#).unwrap();
    assert_eq!(soft.feather, [18.0, 0.0, 0.0, 0.0]);
}

#[test]
fn an_untouched_layer_maps_pixels_to_themselves() {
    let p = place("", "").unwrap();
    assert_eq!(p.to_layer, [1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    assert_eq!(p.media, [0.0, 0.0, 320.0, 180.0]);
    assert_eq!(p.viewport, [0.0, 0.0, 320.0, 180.0]);
    assert_eq!((p.opacity, p.blend_mode), (1.0, 0));
}

#[test]
fn xform6_lottie1_subcomp_and_lottie_under_half_size_clamp_mip_to_zero() {
    let p = Project::parse(
        r##"{"schemaVersion": "2.1", "metadata": {"width": 640, "height": 360, "fps": 30},
          "timeline": {"tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}],
            "items": [
              {"id": "comp", "trackId": "t", "from": 0, "durationInFrames": 30, "type": "composition",
               "compositionId": "S", "compositionWidth": 640, "compositionHeight": 360,
               "transform": {"width": 160, "height": 90}},
              {"id": "lot", "trackId": "t", "from": 0, "durationInFrames": 30, "type": "lottie",
               "mediaId": "l1", "sourceWidth": 512, "sourceHeight": 512, "totalFrames": 30, "frameRate": 30,
               "transform": {"width": 128, "height": 128}}
            ],
            "transitions": [], "keyframes": [],
            "compositions": [{"id": "S", "fps": 30, "width": 640, "height": 360, "durationInFrames": 30,
              "tracks": [{"id": "st", "kind": "video", "order": 0, "items": []}], "items": [],
              "transitions": [], "keyframes": []}]}}"##,
    )
    .unwrap();
    let scene = Scene::root(&p);
    let comp = p.timeline.layer("comp").unwrap();
    let comp_placed = layer_placement(&scene, comp, (640, 360), 0)
        .expect("sub-comp under half size must not error")
        .expect("sub-comp placed");
    assert_eq!(comp_placed.mip_level, 0);

    let lot = p.timeline.layer("lot").unwrap();
    let lot_placed = layer_placement(&scene, lot, (512, 512), 0)
        .expect("lottie under half size must not error")
        .expect("lottie placed");
    assert_eq!(lot_placed.mip_level, 0);
}

struct FixedMeasurer;
impl Measurer for FixedMeasurer {
    fn measure(&self, font: &crate::text::Font, text: &str, letter_spacing: f64) -> f64 {
        let count = text.chars().count() as f64;
        count * font.size * 0.6 + (count - 1.0).max(0.0) * letter_spacing
    }
    fn metrics(&self, font: &crate::text::Font) -> (f64, f64) {
        (font.size * 0.8, font.size * 0.2)
    }
}

#[test]
fn text1_text3_group_opacity_full_canvas_viewport_and_fitted_pivot() {
    let p = Project::parse(
        r##"{"schemaVersion": "2.1", "metadata": {"width": 320, "height": 180, "fps": 30},
          "timeline": {"tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}],
            "items": [
              {"id": "txt", "trackId": "t", "from": 0, "durationInFrames": 30, "type": "text",
               "text": "One two three four five six seven eight nine ten",
               "fontFamily": "Inter", "fontSize": 24, "color": "#ffffff",
               "transform": {"x": 10, "y": -5, "width": 100, "height": 30, "rotation": 45, "opacity": 0.5}},
              {"id": "slide", "trackId": "t", "from": 0, "durationInFrames": 30, "type": "text",
               "text": "Hi", "fontFamily": "Inter", "fontSize": 24, "color": "#ffffff",
               "textMotion": {"in": {"presetId": "slide-mask", "durationFrames": 12, "staggerFrames": 0, "intensity": 1, "order": "forward", "easing": "linear", "seed": 0}},
               "transform": {"x": 0, "y": 0, "width": 100, "height": 40, "rotation": 0, "opacity": 0.5}},
              {"id": "shp", "trackId": "t", "from": 0, "durationInFrames": 30, "type": "shape",
               "shapeType": "rectangle", "isMask": false, "fillEnabled": true, "fillColor": "#ff0000",
               "strokeEnabled": true, "strokeColor": "#00ff00", "strokeWidth": 6,
               "transform": {"x": 0, "y": 0, "width": 100, "height": 60, "opacity": 0.5}}
            ]}}"##,
    )
    .unwrap();
    let scene = Scene::root(&p);
    let txt_layer = p.timeline.layer("txt").unwrap();
    let Content::Text(txt_style) = &txt_layer.content else {
        panic!("text");
    };
    let tf = text_frame(&scene, txt_layer, txt_style, 0, &FixedMeasurer)
        .unwrap()
        .unwrap();
    assert_eq!(
        tf.opacity, 1.0,
        "TextFrame.opacity must be 1.0 for group opacity"
    );
    assert!(
        (tf.placement.opacity - 0.5).abs() < 1e-6,
        "placement.opacity must carry layer opacity 0.5, got {}",
        tf.placement.opacity
    );
    assert_eq!(
        tf.placement.viewport,
        [0.0, 0.0, 320.0, 180.0],
        "non-SlideMask text must not clip viewport to text box"
    );
    assert_eq!(
        tf.placement.masks.count, 0,
        "non-SlideMask rotated text must not inject a clip mask quad"
    );
    assert!(
        tf.box_size.1 > 60.0,
        "wrapped text should expand fitted_height"
    );
    let turn = tf.turn.expect("rotated text has turn");
    assert!(
        (turn.cy - (90.0 - 5.0)).abs() < 1e-6,
        "default anchor cy must stay centered on expanded fitted_height: got {}, expected 85.0",
        turn.cy
    );

    let slide_layer = p.timeline.layer("slide").unwrap();
    let Content::Text(slide_style) = &slide_layer.content else {
        panic!("slide text");
    };
    let sf = text_frame(&scene, slide_layer, slide_style, 2, &FixedMeasurer)
        .unwrap()
        .unwrap();
    assert_ne!(
        sf.placement.viewport,
        [0.0, 0.0, 320.0, 180.0],
        "active SlideMask must clip viewport instead of full canvas"
    );
    assert!(
        (sf.placement.viewport[0] - sf.origin.0 as f32).abs() < 1e-3
            && (sf.placement.viewport[1] - sf.origin.1 as f32).abs() < 1e-3
            && (sf.placement.viewport[2] - sf.box_size.0 as f32).abs() < 1e-3
            && (sf.placement.viewport[3] - sf.box_size.1 as f32).abs() < 1e-3,
        "active SlideMask must clip viewport to text box, got {:?} vs origin {:?} size {:?}",
        sf.placement.viewport,
        sf.origin,
        sf.box_size
    );

    let shp_layer = p.timeline.layer("shp").unwrap();
    let Content::Shape(shp_style) = &shp_layer.content else {
        panic!("shape");
    };
    let (sp, paint) = shape_frame(&scene, shp_layer, shp_style, 0)
        .unwrap()
        .unwrap();
    assert!(
        (sp.opacity - 0.5).abs() < 1e-6,
        "shape placement.opacity must carry layer opacity 0.5, got {}",
        sp.opacity
    );
    for d in &paint.draws {
        assert!(
            (d.color[3] - 1.0).abs() < 1e-6,
            "shape paint draw alpha must be 1.0 for group opacity, got {}",
            d.color[3]
        );
    }
}

#[test]
fn xform3_masks_and_shapes_respect_anchor_flip_and_zero_size_mask_guard() {
    let p = Project::parse(
        r##"{"schemaVersion": "2.1", "metadata": {"width": 320, "height": 180, "fps": 30},
          "timeline": {"tracks": [
              {"id": "m", "kind": "video", "order": 0, "items": []},
              {"id": "v", "kind": "video", "order": 1, "items": []}
            ],
            "items": [
              {"id": "mask_flip", "trackId": "m", "from": 0, "durationInFrames": 10, "type": "shape",
               "isMask": true, "shapeType": "triangle", "direction": "right",
               "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "flipHorizontal": true}},
              {"id": "mask_zero_inv", "trackId": "m", "from": 10, "durationInFrames": 10, "type": "shape",
               "isMask": true, "shapeType": "ellipse", "maskInvert": true,
               "transform": {"x": 0, "y": 0, "width": 0, "height": 100}},
              {"id": "shp_flip", "trackId": "v", "from": 0, "durationInFrames": 20, "type": "shape",
               "isMask": false, "shapeType": "triangle", "direction": "right",
               "fillEnabled": true, "fillColor": "#ffffff",
               "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "flipHorizontal": true}}
            ]}}"##,
    )
    .unwrap();
    let scene = Scene::root(&p);
    let shp = p.timeline.layer("shp_flip").unwrap();

    // Check mask_flip: triangle pointing right, flipped horizontally -> apex must be on the left (min_x)
    let ms = mask_set(&scene, shp, 0).unwrap();
    assert_eq!(ms.count, 1);
    let segs = &ms.segments;
    let min_x = segs.iter().map(|s| s[0]).fold(f32::MAX, f32::min);
    let max_x = segs.iter().map(|s| s[0]).fold(f32::MIN, f32::max);
    let left_vertices = segs.iter().filter(|s| (s[0] - min_x).abs() < 1e-2).count();
    let right_vertices = segs.iter().filter(|s| (s[0] - max_x).abs() < 1e-2).count();
    assert!(
        left_vertices == 1 && right_vertices == 2,
        "horizontally flipped right-pointing triangle mask must have 1 apex on left and 2 base vertices on right, got left={left_vertices} right={right_vertices}"
    );

    // Check zero-size inverted mask at frame 10
    let ms0 = mask_set(&scene, shp, 10).unwrap();
    assert_eq!(ms0.count, 1);
    assert_eq!(ms0.segments.len(), 0, "zero-size mask must emit 0 segments");
    assert!(
        ms0.masks[0].invert,
        "inverted zero-size mask keeps invert=true"
    );
    assert_eq!(
        ms0.masks[0].coverage,
        MaskCoverage::FillRect,
        "inverted zero-size mask must use FillRect so 1 - rect_cover([0;4]) = 1.0 full-canvas"
    );

    // Check shp_flip: shape triangle pointing right, flipped horizontally -> apex on left
    let Content::Shape(style) = &shp.content else {
        panic!("shape");
    };
    let (_, paint) = shape_frame(&scene, shp, style, 0).unwrap().unwrap();
    let editor_types::text::TextShape::Fill(verbs) = &paint.draws[0].shape else {
        panic!("fill");
    };
    let xs: Vec<f32> = verbs
        .iter()
        .filter_map(|v| match *v {
            editor_types::text::PathVerb::Move(p) | editor_types::text::PathVerb::Line(p) => {
                Some(p[0])
            }
            _ => None,
        })
        .collect();
    let smin = xs.iter().copied().fold(f32::MAX, f32::min);
    let smax = xs.iter().copied().fold(f32::MIN, f32::max);
    let sleft = xs.iter().filter(|&&x| (x - smin).abs() < 1e-2).count();
    let sright = xs.iter().filter(|&&x| (x - smax).abs() < 1e-2).count();
    assert!(
        sleft == 1 && sright == 2,
        "horizontally flipped right-pointing triangle shape must have 1 apex on left and 2 base vertices on right, got left={sleft} right={sright}"
    );
}

#[test]
fn xform2_parent_non_uniform_scale_preserves_child_2d_shear_in_compose() {
    let p = Project::parse(
        r##"{"schemaVersion": "2.1", "metadata": {"width": 320, "height": 180, "fps": 30},
          "timeline": {"tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}],
            "items": [
              {"id": "parent", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "controller",
               "controllerKind": "null",
               "transform": {"x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0}},
              {"id": "child", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image",
               "mediaId": "m", "sourceWidth": 100, "sourceHeight": 100,
               "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 45},
               "transformParent": {
                 "parentItemId": "parent",
                 "parentReference": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0},
                 "childLocalReference": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 45},
                 "childWorldReference": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 45}
               }}
            ]}}"##,
    )
    .unwrap();
    let scene = Scene::root(&p);
    let child = p.timeline.layer("child").unwrap();
    let placed = layer_placement(&scene, child, (100, 100), 0)
        .unwrap()
        .unwrap();
    // Invert to_layer ([a, c, e, b, d, f]) back to forward canvas matrix
    let inv = Affine {
        a: f64::from(placed.to_layer[0]),
        c: f64::from(placed.to_layer[1]),
        e: f64::from(placed.to_layer[2]),
        b: f64::from(placed.to_layer[3]),
        d: f64::from(placed.to_layer[4]),
        f: f64::from(placed.to_layer[5]),
    };
    let fwd = inv.inverse().unwrap();
    // Non-uniform parent scale (2, 1) applied to 45-degree rotated child produces non-orthogonal columns!
    let dot = fwd.a * fwd.c + fwd.b * fwd.d;
    assert!(
        dot.abs() > 0.1,
        "sheared child forward matrix columns must be non-orthogonal, got dot={dot} (fwd={fwd:?})"
    );
}

#[test]
fn xform7_corner_pin_uses_media_rect_animated_crop_preview_scale_and_composed_turn() {
    let p = Project::parse(
        r##"{"schemaVersion": "2.1", "metadata": {"width": 320, "height": 180, "fps": 30},
          "timeline": {"tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}],
            "items": [
              {"id": "letterbox", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image",
               "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180,
               "transform": {"x": 0, "y": 0, "width": 160, "height": 160, "rotation": 90},
               "cornerPin": {"topLeft": [20, 10], "topRight": [0, 0], "bottomRight": [0, 0], "bottomLeft": [0, 0]}},
              {"id": "animcrop", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image",
               "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180,
               "transform": {"x": 0, "y": 0, "width": 320, "height": 180},
               "cornerPin": {"topLeft": [10, 0], "topRight": [0, 0], "bottomRight": [0, 0], "bottomLeft": [0, 0]}}
            ],
            "keyframes": [
              {"itemId": "animcrop", "lanes": [
                {"property": "cropLeft", "keyframes": [{"id": "k0", "frame": 0, "value": 64, "easing": "linear"}]}
              ]}
            ]}}"##,
    )
    .unwrap();
    let full = Scene::root(&p);
    let half = Scene::root_at(&p, (160, 90));
    let lb = p.timeline.layer("letterbox").unwrap();

    // 1. Target rect must be contained media_rect (160x90) instead of outer letterbox (160x160)
    let pin_full = pin_layer(&full, lb, Some((320, 180)), None, 0)
        .unwrap()
        .unwrap();
    assert_eq!(
        pin_full.mesh.size,
        [160.0, 90.0],
        "corner pin must target contained mediaRect 160x90, not outer 160x160 box"
    );
    assert!(
        !pin_full.needs_pre_bake,
        "uncropped unrounded letterboxed image with mediaRect pin can warp directly"
    );
    // 4. Turn must be composed into homography so placement.to_layer is identity
    assert_eq!(
        pin_full.placement.to_layer,
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        "Turn must be composed into pin homography so placement.to_layer is identity"
    );

    // 3. Unreferenced corner pin offsets must scale by scene.scale() at 1/2-res preview
    let pin_half = pin_layer(&half, lb, Some((320, 180)), None, 0)
        .unwrap()
        .unwrap();
    for k in 0..4 {
        assert!(
            (pin_half.mesh.quad[k][0] - pin_full.mesh.quad[k][0] * 0.5).abs() < 1e-3
                && (pin_half.mesh.quad[k][1] - pin_full.mesh.quad[k][1] * 0.5).abs() < 1e-3,
            "half-res pinned quad corner {k} ({:?}) must be exactly 0.5x full-res ({:?})",
            pin_half.mesh.quad[k],
            pin_full.mesh.quad[k]
        );
    }

    // 2. Animated crop with no static layer.crop must trigger needs_pre_bake
    let ac = p.timeline.layer("animcrop").unwrap();
    let pin_ac = pin_layer(&full, ac, Some((320, 180)), None, 0)
        .unwrap()
        .unwrap();
    assert!(
        pin_ac.needs_pre_bake,
        "animated crop must set needs_pre_bake=true on pinned layer"
    );
}

#[test]
fn video_and_composition_fades_scale_opacity_and_pin_layers() {
    let p = Project::parse(
        r##"{"schemaVersion": "2.1", "metadata": {"width": 320, "height": 180, "fps": 10},
          "timeline": {"tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}],
            "items": [
              {"id": "v", "trackId": "t", "from": 10, "durationInFrames": 20, "type": "video",
               "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180,
               "fadeIn": 1.0, "fadeOut": 1.0,
               "transform": {"x": 0, "y": 0, "width": 320, "height": 180, "opacity": 0.8}},
              {"id": "c", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "composition",
               "compositionId": "sub", "compositionWidth": 320, "compositionHeight": 180,
               "fadeIn": 0.4, "fadeOut": 0.4,
               "transform": {"x": 0, "y": 0, "width": 320, "height": 180}},
              {"id": "p", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "video",
               "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180,
               "fadeIn": 0.5,
               "transform": {"x": 0, "y": 0, "width": 320, "height": 180},
               "cornerPin": {"topLeft": [10, 0], "topRight": [0, 0], "bottomRight": [0, 0], "bottomLeft": [0, 0]}}
            ]},
          "compositions": [{"id": "sub", "width": 320, "height": 180, "fps": 10, "durationInFrames": 10,
            "tracks": [{"id": "st", "kind": "video", "order": 0, "items": []}],
            "items": [{"id": "si", "trackId": "st", "from": 0, "durationInFrames": 10, "type": "image", "mediaId": "m"}]}]
          }"##,
    )
    .unwrap();
    let scene = Scene::root(&p);
    let video = p.timeline.layer("v").unwrap();
    let at_start = layer_placement(&scene, video, (320, 180), 10)
        .unwrap()
        .unwrap();
    let at_mid = layer_placement(&scene, video, (320, 180), 15)
        .unwrap()
        .unwrap();
    let at_peak = layer_placement(&scene, video, (320, 180), 20)
        .unwrap()
        .unwrap();
    let at_fade_out = layer_placement(&scene, video, (320, 180), 25)
        .unwrap()
        .unwrap();
    let at_end = layer_placement(&scene, video, (320, 180), 30)
        .unwrap()
        .unwrap();
    assert!((at_start.opacity - 0.0).abs() < 1e-6);
    assert!((at_mid.opacity - 0.4).abs() < 1e-6);
    assert!((at_peak.opacity - 0.8).abs() < 1e-6);
    assert!((at_fade_out.opacity - 0.4).abs() < 1e-6);
    assert!((at_end.opacity - 0.0).abs() < 1e-6);

    let comp = p.timeline.layer("c").unwrap();
    assert!(
        (layer_placement(&scene, comp, (320, 180), 2)
            .unwrap()
            .unwrap()
            .opacity
            - 0.5)
            .abs()
            < 1e-6
    );
    assert!(
        (layer_placement(&scene, comp, (320, 180), 8)
            .unwrap()
            .unwrap()
            .opacity
            - 0.5)
            .abs()
            < 1e-6
    );

    let pinned = p.timeline.layer("p").unwrap();
    assert!(
        pin_layer(&scene, pinned, Some((320, 180)), None, 0)
            .unwrap()
            .is_none()
    );
    let pinned_half = pin_layer(&scene, pinned, Some((320, 180)), None, 2)
        .unwrap()
        .unwrap();
    assert!((pinned_half.placement.opacity - 0.4).abs() < 1e-6);
}

#[test]
fn graph_property_value_matches_renderer_for_crop_framing_and_time_remap() {
    use editor_types::property::{PropertyId, PropertyValue};

    let p = Project::parse(
        r##"{
          "schemaVersion": "2.1",
          "metadata": { "width": 320, "height": 180, "fps": 30 },
          "timeline": {
            "tracks": [{ "id": "t", "kind": "video", "order": 0, "items": [] }],
            "items": [
              {
                "id": "v",
                "trackId": "t",
                "from": 10,
                "durationInFrames": 40,
                "type": "video",
                "mediaId": "m",
                "sourceWidth": 640,
                "sourceHeight": 360,
                "crop": { "left": 0.0, "right": 0.25, "top": 0.1 },
                "stabilization": {
                  "enabled": true,
                  "framingX": 0.1,
                  "framingY": -0.25
                }
              },
              {
                "id": "c",
                "trackId": "t",
                "from": 5,
                "durationInFrames": 30,
                "type": "composition",
                "compositionId": "sub",
                "compositionWidth": 320,
                "compositionHeight": 180,
                "sourceStart": 0,
                "speed": 1.0
              },
              {
                "id": "c2",
                "trackId": "t",
                "from": 0,
                "durationInFrames": 30,
                "type": "composition",
                "compositionId": "sub",
                "compositionWidth": 320,
                "compositionHeight": 180,
                "sourceStart": 15,
                "speed": 1.0
              }
            ],
            "transitions": [],
            "keyframes": [
              {
                "itemId": "v",
                "lanes": [
                  {
                    "property": "cropLeft",
                    "keyframes": [
                      { "id": "cl0", "frame": 0, "value": 0, "easing": "ease-in" },
                      { "id": "cl1", "frame": 20, "value": 160, "easing": "linear" }
                    ]
                  },
                  {
                    "property": "framingX",
                    "keyframes": [
                      { "id": "fx0", "frame": 0, "value": -0.5, "easing": "ease-in-out" },
                      { "id": "fx1", "frame": 20, "value": 0.5, "easing": "linear" }
                    ]
                  }
                ]
              },
              {
                "itemId": "c",
                "lanes": [
                  {
                    "property": "timeRemap",
                    "keyframes": [
                      { "id": "tr0", "frame": 0, "value": 0.0, "easing": "ease-in" },
                      { "id": "tr1", "frame": 20, "value": 2.0, "easing": "linear" }
                    ]
                  }
                ]
              }
            ],
            "compositions": [
              {
                "id": "sub",
                "name": "Sub",
                "width": 320,
                "height": 180,
                "fps": 30,
                "durationInFrames": 90,
                "tracks": [],
                "items": []
              }
            ]
          }
        }"##,
    )
    .expect("project");

    let scene = Scene::root(&p);
    let video = p.timeline.layer("v").expect("video layer");
    let comp_layer = p.timeline.layer("c").expect("comp layer");
    let sub = p.compositions.get("sub").expect("sub comp");

    let scalar = |id: &str, prop: PropertyId, frame: f64| match graph::property_value(
        &scene, id, &prop, frame, p.fps,
    )
    .expect("property value")
    {
        PropertyValue::Scalar(v) => v,
        other => panic!("expected scalar for {prop:?}, got {other:?}"),
    };

    // Keyframed CropLeft at global frame 20 (relative 10) must match layer_placement's cropped viewport edge.
    let eval_crop_left = scalar("v", PropertyId::CropLeft, 20.0);
    let placed = layer_placement(&scene, video, (640, 360), 20)
        .expect("placement")
        .expect("visible");
    let rendered_left_ratio =
        f64::from(placed.viewport[0] - placed.media[0]) / f64::from(placed.media[2]);
    assert!((eval_crop_left / 640.0 - rendered_left_ratio).abs() < 1e-6);

    // Static CropRight (0.25 of 640 = 160 px) and static CropTop (0.1 of 360 = 36 px) with no keyframes.
    assert!((scalar("v", PropertyId::CropRight, 20.0) - 160.0).abs() < 1e-6);
    assert!((scalar("v", PropertyId::CropTop, 20.0) - 36.0).abs() < 1e-6);

    // Keyframed eased FramingX at relative frame 10 matches crate::keyframes::interpolate.
    let expected_fx = crate::keyframes::interpolate(
        p.timeline
            .keyframes("v")
            .unwrap()
            .lane(&PropertyId::FramingX),
        10.0,
        0.1,
    );
    assert!((scalar("v", PropertyId::FramingX, 20.0) - expected_fx).abs() < 1e-6);

    // Static FramingY (-0.25) with no keyframes.
    assert!((scalar("v", PropertyId::FramingY, 20.0) - -0.25).abs() < 1e-6);

    // Keyframed eased TimeRemap at global frame 15 (relative 10) matches precomp::nested_frame.
    let eval_tr = scalar("c", PropertyId::TimeRemap, 15.0);
    let nested =
        crate::timeline::precomp::nested_frame(&scene, comp_layer, sub, 15).expect("nested frame");
    assert_eq!((eval_tr * sub.fps).floor() as i64, nested);

    // Unkeyframed composition TimeRemap falls back to natural nested time (sourceStart=15 + frame=15 = 30 -> 1.0s).
    assert!((scalar("c2", PropertyId::TimeRemap, 15.0) - 1.0).abs() < 1e-6);
}
