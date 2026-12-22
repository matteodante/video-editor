use super::box_crop::apply_box_crop;
use super::placement::{anchor_y_explicit, faded_opacity, mask_set};
use super::{Scene, layer_node};
use crate::graph;
use crate::keyframes::ItemKeyframes;
use crate::project::{Layer, MaskBooleanMode, MaskShapeKind, ProjectError};
use crate::shape::{ShapeStyle, shape_paint_with_flip};
use crate::text::{Measurer, TextLayout, TextShadow, TextStyle, fitted_height, layout};
use crate::transforms::Affine;
use editor_types::compose::{LayerPlacement, MAX_MASKS, MaskCoverage, MaskSet, MaskShape};
use editor_types::property::PropertyId;

#[derive(Clone, Debug, PartialEq)]
pub struct TextFrame {
    pub layout: TextLayout,
    pub origin: (f64, f64),
    pub opacity: f64,
    pub placement: LayerPlacement,
    pub turn: Option<Turn>,
    pub box_size: (f64, f64),
    pub relative_frame: f64,
    pub duration_in_frames: f64,
    pub fps: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub cx: f64,
    pub cy: f64,
    pub degrees: f64,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Turn {
    pub fn matrix(&self) -> [f64; 6] {
        let mut t = Affine::IDENTITY.translate(self.cx, self.cy);
        if self.degrees != 0.0 {
            t = t.rotate(self.degrees * std::f64::consts::PI / 180.0);
        }
        let t = t
            .scale(
                if self.flip_h { -1.0 } else { 1.0 },
                if self.flip_v { -1.0 } else { 1.0 },
            )
            .translate(-self.cx, -self.cy);
        [t.a, t.b, t.c, t.d, t.e, t.f]
    }
}

/// The text style a layer draws at `frame`: keyframes, then expressions on its text properties.
pub fn text_style_at(
    scene: &Scene,
    layer: &Layer,
    style: &TextStyle,
    frame: i64,
) -> Result<TextStyle, String> {
    graph::text_style(scene, layer, style, scene.frame_time(frame), scene.fps)
}

/// `sourceRectAtTime()` of a text layer: the laid-out lines' bounds in the text box, from its
/// top-left corner, `[left, top, width, height]`, in logical (composition) units.
pub fn text_rect(style: &TextStyle, width: f64, height: f64, m: &dyn Measurer) -> [f64; 4] {
    let height = fitted_height(style, width, height, m);
    let laid = layout(style, width, height, m);
    let (Some(first), Some(last)) = (laid.lines.first(), laid.lines.last()) else {
        return [0.0, 0.0, 0.0, 0.0];
    };
    let top = first.top;
    let bottom = last.top + last.line_height;
    let inked = laid.lines.iter().filter(|l| l.width > 0.0);
    let left = inked
        .clone()
        .map(|l| l.start_x)
        .fold(f64::INFINITY, f64::min);
    let right = inked
        .map(|l| l.start_x + l.width)
        .fold(f64::NEG_INFINITY, f64::max);
    if left.is_finite() && right.is_finite() {
        [left, top, right - left, bottom - top]
    } else {
        [first.start_x, top, 0.0, bottom - top]
    }
}

pub fn animated_text(
    style: &TextStyle,
    keyframes: Option<&ItemKeyframes>,
    frame: f64,
) -> Result<TextStyle, String> {
    let Some(k) = keyframes else {
        return Ok(style.clone());
    };
    let lane = |p: PropertyId| k.lane(&p);
    let value = |p: PropertyId, base: f64, minimum: f64| {
        let keyframes = lane(p);
        (!keyframes.is_empty())
            .then(|| crate::keyframes::interpolate(keyframes, frame, base).max(minimum))
    };
    if style.preset && !lane(PropertyId::TextStyleScale).is_empty() {
        return Err("animates its style preset's scale, which v2 does not draw yet".into());
    }
    let mut out = style.clone();
    if let Some(size) = value(PropertyId::FontSize, style.font_size, 1.0) {
        out.font_size = size;
        for span in &mut out.spans {
            if !span.own_size {
                span.font.size = size;
            }
        }
    }
    if let Some(v) = value(PropertyId::LineHeight, style.line_height, 0.1) {
        out.line_height = v;
    }
    if let Some(v) = value(PropertyId::TextPadding, style.padding, 0.0) {
        out.padding = v;
    }
    if let Some(v) = value(PropertyId::BackgroundRadius, style.background_radius, 0.0) {
        out.background_radius = v;
    }
    let base = style.shadow.unwrap_or(TextShadow {
        offset_x: 0.0,
        offset_y: 0.0,
        blur: 0.0,
        color: [0, 0, 0, 255],
    });
    let (ox, oy, blur) = (
        value(
            PropertyId::TextShadowOffsetX,
            base.offset_x,
            f64::NEG_INFINITY,
        ),
        value(
            PropertyId::TextShadowOffsetY,
            base.offset_y,
            f64::NEG_INFINITY,
        ),
        value(PropertyId::TextShadowBlur, base.blur, 0.0),
    );
    if ox.is_some() || oy.is_some() || blur.is_some() {
        let shadow = TextShadow {
            offset_x: ox.unwrap_or(base.offset_x),
            offset_y: oy.unwrap_or(base.offset_y),
            blur: blur.unwrap_or(base.blur),
            color: base.color,
        };
        out.shadow = (shadow.offset_x != 0.0 || shadow.offset_y != 0.0 || shadow.blur != 0.0)
            .then_some(shadow);
    }
    if let Some(width) = value(
        PropertyId::StrokeWidth,
        style.stroke.map_or(0.0, |s| s.0),
        0.0,
    ) {
        let colour = style.stroke.map_or([0x11, 0x18, 0x27], |s| s.1);
        out.stroke = (width > 0.0).then_some((width, colour));
    }
    if let Some(tp) = &mut out.path {
        if let Some(v) = value(
            PropertyId::TextPathFirstMargin,
            tp.first_margin,
            f64::NEG_INFINITY,
        ) {
            tp.first_margin = v;
        }
        if let Some(v) = value(
            PropertyId::TextPathLastMargin,
            tp.last_margin,
            f64::NEG_INFINITY,
        ) {
            tp.last_margin = v;
        }
    }
    for anim in &mut out.animators {
        let anim_id = anim.id.clone();
        let ap = &mut anim.properties;
        let eval_anim = |prop: &str, base: f64| -> Option<f64> {
            let kfs = lane(PropertyId::TextAnimator {
                animator_id: anim_id.clone(),
                prop: prop.to_owned(),
            });
            (!kfs.is_empty()).then(|| crate::keyframes::interpolate(kfs, frame, base))
        };
        if let Some(px) = eval_anim("positionX", ap.position.map_or(0.0, |p| p[0])) {
            let cur = ap.position.unwrap_or([0.0, 0.0]);
            ap.position = Some([px, cur[1]]);
        }
        if let Some(py) = eval_anim("positionY", ap.position.map_or(0.0, |p| p[1])) {
            let cur = ap.position.unwrap_or([0.0, 0.0]);
            ap.position = Some([cur[0], py]);
        }
        if let Some(sx) = eval_anim("scaleX", ap.scale.map_or(100.0, |s| s[0])) {
            let cur = ap.scale.unwrap_or([100.0, 100.0]);
            ap.scale = Some([sx, cur[1]]);
        }
        if let Some(sy) = eval_anim("scaleY", ap.scale.map_or(100.0, |s| s[1])) {
            let cur = ap.scale.unwrap_or([100.0, 100.0]);
            ap.scale = Some([cur[0], sy]);
        }
        if let Some(rot) = eval_anim("rotation", ap.rotation.unwrap_or(0.0)) {
            ap.rotation = Some(rot);
        }
        if let Some(sk) = eval_anim("skew", ap.skew.unwrap_or(0.0)) {
            ap.skew = Some(sk.clamp(-85.0, 85.0));
        }
        if let Some(sa) = eval_anim("skewAxis", ap.skew_axis.unwrap_or(0.0)) {
            ap.skew_axis = Some(sa);
        }
        if let Some(tr) = eval_anim("tracking", ap.tracking.unwrap_or(0.0)) {
            ap.tracking = Some(tr);
        }
        if let Some(op) = eval_anim("opacity", ap.opacity.unwrap_or(100.0)) {
            ap.opacity = Some(op.clamp(0.0, 100.0));
        }
        if let Some(bl) = eval_anim("blur", ap.blur.unwrap_or(0.0)) {
            ap.blur = Some(bl.max(0.0));
        }
        for sel in &mut anim.selectors {
            let sel_id = sel.id().to_owned();
            let eval_sel = |param: &str, base: f64| -> Option<f64> {
                let kfs = lane(PropertyId::TextSelector {
                    animator_id: anim_id.clone(),
                    selector_id: sel_id.clone(),
                    param: param.to_owned(),
                });
                (!kfs.is_empty()).then(|| crate::keyframes::interpolate(kfs, frame, base))
            };
            match sel {
                crate::text_animator::TextSelector::Range(r) => {
                    if let Some(v) = eval_sel("start", r.start) {
                        r.start = v;
                    }
                    if let Some(v) = eval_sel("end", r.end) {
                        r.end = v;
                    }
                    if let Some(v) = eval_sel("offset", r.offset) {
                        r.offset = v;
                    }
                    if let Some(v) = eval_sel("smoothness", r.smoothness) {
                        r.smoothness = v.clamp(0.0, 100.0);
                    }
                    if let Some(v) = eval_sel("easeHigh", r.ease_high) {
                        r.ease_high = v.clamp(-100.0, 100.0);
                    }
                    if let Some(v) = eval_sel("easeLow", r.ease_low) {
                        r.ease_low = v.clamp(-100.0, 100.0);
                    }
                    if let Some(v) = eval_sel("amount", r.amount) {
                        r.amount = v.clamp(-100.0, 100.0);
                    }
                }
                crate::text_animator::TextSelector::Wiggly(w) => {
                    if let Some(v) = eval_sel("maxAmount", w.max_amount) {
                        w.max_amount = v.clamp(-100.0, 100.0);
                    }
                    if let Some(v) = eval_sel("minAmount", w.min_amount) {
                        w.min_amount = v.clamp(-100.0, 100.0);
                    }
                    if let Some(v) = eval_sel("wigglesPerSecond", w.wiggles_per_second) {
                        w.wiggles_per_second = v;
                    }
                    if let Some(v) = eval_sel("correlation", w.correlation) {
                        w.correlation = v.clamp(0.0, 100.0);
                    }
                    if let Some(v) = eval_sel("temporalPhase", w.temporal_phase) {
                        w.temporal_phase = v;
                    }
                    if let Some(v) = eval_sel("spatialPhase", w.spatial_phase) {
                        w.spatial_phase = v;
                    }
                }
            }
        }
    }
    Ok(out)
}

pub fn text_frame(
    scene: &Scene,
    layer: &Layer,
    style: &TextStyle,
    frame: i64,
    m: &dyn Measurer,
) -> Result<Option<TextFrame>, ProjectError> {
    text_frame_inner(scene, layer, style, frame, m, false)
}

pub fn pre_pin_text_frame(
    scene: &Scene,
    layer: &Layer,
    style: &TextStyle,
    frame: i64,
    m: &dyn Measurer,
) -> Result<Option<TextFrame>, ProjectError> {
    text_frame_inner(scene, layer, style, frame, m, true)
}

fn text_frame_inner(
    scene: &Scene,
    layer: &Layer,
    style: &TextStyle,
    frame: i64,
    m: &dyn Measurer,
    strip_transform: bool,
) -> Result<Option<TextFrame>, ProjectError> {
    let refuse = |what: &str| {
        ProjectError(format!(
            "the text `{}` {what}, which v2 does not draw yet",
            layer.id
        ))
    };
    let canvas = scene.canvas;
    let (sx, sy, _) = scene.scale();
    let scaled_style;
    let style = if scene.unscaled() {
        style
    } else {
        scaled_style = style.scaled(sx, sy);
        &scaled_style
    };
    let (mut resolved, neutral) = match scene.neutral_transform(&layer.id) {
        Some(t) => (t, true),
        None => (
            graph::world_of(
                scene,
                &layer.id,
                layer_node(scene, layer),
                scene.frame_time(frame),
                scene.fps,
            ),
            false,
        ),
    };
    scene.to_canvas(&mut resolved);
    if !neutral && resolved.corner_radius > 0.0 {
        return Err(refuse("has rounded corners from its keyframes"));
    }
    if resolved.width.is_nan() || resolved.width <= 0.0 {
        return Err(refuse("has a box of no width"));
    }
    let mut opacity = if neutral {
        1.0
    } else {
        let op = if (0.0..=1.0).contains(&resolved.opacity) {
            resolved.opacity
        } else {
            1.0
        };
        faded_opacity(scene, layer, frame, op)
    };
    if opacity == 0.0 {
        return Ok(None);
    }
    let width = resolved.width;
    let height = fitted_height(style, width, resolved.height, m);
    if height.is_nan() || height <= 0.0 {
        return Err(refuse("has a box of no height"));
    }
    let (left, top) = if strip_transform {
        (0.0, 0.0)
    } else {
        (
            canvas.0 / 2.0 + resolved.x - width / 2.0,
            canvas.1 / 2.0 + resolved.y - height / 2.0,
        )
    };
    let (flip_h, flip_v) = if strip_transform {
        opacity = 1.0;
        resolved.rotation = 0.0;
        (false, false)
    } else {
        (resolved.flip_horizontal, resolved.flip_vertical)
    };
    let anchor_y = if !anchor_y_explicit(scene, layer) {
        height / 2.0
    } else {
        resolved.anchor_y
    };
    let turn = (resolved.rotation != 0.0 || flip_h || flip_v).then_some(Turn {
        cx: left + resolved.anchor_x,
        cy: top + anchor_y,
        degrees: resolved.rotation,
        flip_h,
        flip_v,
    });
    let matrix = turn.map(|t| {
        let [a, b, c, d, e, f] = t.matrix();
        Affine { a, b, c, d, e, f }
    });
    let snap = |v: f64| ((v * 1e9).round() / 1e9) as f32;
    let (w, h) = if strip_transform {
        (width as f32, height as f32)
    } else {
        (canvas.0 as f32, canvas.1 as f32)
    };
    let mut masks = if strip_transform {
        MaskSet::default()
    } else {
        mask_set(scene, layer, frame)?
    };
    let laid = layout(style, width, height, m);
    let relative_frame = scene.frame_time(frame) - layer.from as f64;
    let duration_in_frames = layer.duration_in_frames as f64;
    let slide_mask_active = style.motion.as_ref().is_some_and(|spec| {
        let line_texts: Vec<&str> = laid.lines.iter().map(|l| l.text.as_str()).collect();
        crate::text_motion::get_active_slot(spec, relative_frame, duration_in_frames, &line_texts)
            .is_some_and(|(_, eff)| {
                eff.preset_id == crate::text_motion::TextMotionPresetId::SlideMask
            })
    });
    let mut clip = if !slide_mask_active {
        [0.0, 0.0, w, h]
    } else {
        let corners = [
            (left, top),
            (left + width, top),
            (left + width, top + height),
            (left, top + height),
        ]
        .map(|(x, y)| matrix.map_or((x, y), |t| t.apply(x, y)));
        let axis_aligned =
            matrix.is_none_or(|t| (t.b == 0.0 && t.c == 0.0) || (t.a == 0.0 && t.d == 0.0));
        if axis_aligned {
            let xs = corners.map(|c| c.0);
            let ys = corners.map(|c| c.1);
            [
                snap(xs.iter().copied().fold(f64::MAX, f64::min)),
                snap(ys.iter().copied().fold(f64::MAX, f64::min)),
                snap(xs.iter().copied().fold(f64::MIN, f64::max)),
                snap(ys.iter().copied().fold(f64::MIN, f64::max)),
            ]
        } else {
            if masks.count as usize >= MAX_MASKS {
                return Err(refuse(&format!(
                    "is cut by {MAX_MASKS} masks and its turned box"
                )));
            }
            let first = masks.segments.len();
            for k in 0..4 {
                let (a, b) = (corners[k], corners[(k + 1) % 4]);
                masks
                    .segments
                    .push([a.0 as f32, a.1 as f32, b.0 as f32, b.1 as f32]);
            }
            let xs = corners.map(|c| c.0 as f32);
            let ys = corners.map(|c| c.1 as f32);
            masks.masks[masks.count as usize] = MaskShape {
                coverage: MaskCoverage::Outline,
                rect: [
                    xs.iter().copied().fold(f32::MAX, f32::min),
                    ys.iter().copied().fold(f32::MAX, f32::min),
                    xs.iter().copied().fold(f32::MIN, f32::max),
                    ys.iter().copied().fold(f32::MIN, f32::max),
                ],
                outline: [first as u32, 4],
                invert: false,
                opacity: 1.0,
                feather: 0.0,
                mode: MaskBooleanMode::Intersect,
                expansion: 0.0,
            };
            masks.count += 1;
            [0.0, 0.0, w, h]
        }
    };
    let mut feather = [0.0f32; 4];
    let box_top = top + (height - resolved.height) / 2.0;
    if !apply_box_crop(
        scene,
        layer,
        relative_frame,
        (left, box_top, width, resolved.height),
        matrix,
        &mut clip,
        &mut feather,
        &mut masks,
        "text",
    )? {
        return Ok(None);
    }
    Ok(Some(TextFrame {
        layout: laid,
        origin: (left, top),
        opacity: 1.0,
        placement: LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, w, h],
            viewport: [clip[0], clip[1], clip[2] - clip[0], clip[3] - clip[1]],
            opacity: opacity as f32,
            blend_mode: if strip_transform { 0 } else { layer.blend_mode },
            rounded: None,
            mip_level: 0,
            feather,
            masks,
        },
        turn,
        box_size: (width, height),
        relative_frame,
        duration_in_frames,
        fps: scene.fps,
    }))
}

/// Builds a cropped `LayerPlacement` for a vector shape layer painted onto `paint_canvas`.
#[allow(clippy::too_many_arguments)]
fn cropped_shape_placement(
    scene: &Scene,
    layer: &Layer,
    resolved: &crate::transforms::ResolvedTransform,
    paint_canvas: (f64, f64),
    flip_h: bool,
    flip_v: bool,
    opacity: f64,
    blend_mode: u32,
    mut masks: MaskSet,
    frame: i64,
) -> Result<Option<LayerPlacement>, ProjectError> {
    let (w, h) = (paint_canvas.0 as f32, paint_canvas.1 as f32);
    let mut clip = [0.0, 0.0, w, h];
    let mut feather = [0.0f32; 4];
    let left = paint_canvas.0 / 2.0 + resolved.x - resolved.width / 2.0;
    let top = paint_canvas.1 / 2.0 + resolved.y - resolved.height / 2.0;
    let matrix = (resolved.rotation != 0.0 || flip_h || flip_v).then(|| {
        let [a, b, c, d, e, f] = Turn {
            cx: left + resolved.anchor_x,
            cy: top + resolved.anchor_y,
            degrees: resolved.rotation,
            flip_h,
            flip_v,
        }
        .matrix();
        Affine { a, b, c, d, e, f }
    });
    let relative_frame = scene.frame_time(frame) - layer.from as f64;
    if !apply_box_crop(
        scene,
        layer,
        relative_frame,
        (left, top, resolved.width, resolved.height),
        matrix,
        &mut clip,
        &mut feather,
        &mut masks,
        "shape",
    )? {
        return Ok(None);
    }
    Ok(Some(LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, w, h],
        viewport: [clip[0], clip[1], clip[2] - clip[0], clip[3] - clip[1]],
        opacity: opacity as f32,
        blend_mode,
        rounded: None,
        mip_level: 0,
        feather,
        masks,
    }))
}

pub fn shape_frame(
    scene: &Scene,
    layer: &Layer,
    style: &ShapeStyle,
    frame: i64,
) -> Result<Option<(LayerPlacement, editor_types::text::TextPaint)>, ProjectError> {
    shape_frame_inner(scene, layer, style, frame, false)
}

/// Compose a shape layer with a stack of procedural shape operators and optional Auto-Orient Along Path.
pub fn shape_frame_with_modifiers(
    scene: &Scene,
    layer: &Layer,
    style: &ShapeStyle,
    extra_shapes: &[(&MaskShapeKind, f64, f64, f64, f64)],
    modifiers: &[crate::shape_ops::ShapeModifier],
    auto_orient: crate::auto_orient::AutoOrientMode,
    frame: i64,
) -> Result<Option<(LayerPlacement, editor_types::text::TextPaint)>, ProjectError> {
    let (mut resolved, neutral) = match scene.neutral_transform(&layer.id) {
        Some(t) => (t, true),
        None => {
            let node = layer_node(scene, layer);
            let frame_f = scene.frame_time(frame);
            let mut r = graph::world_of(scene, &layer.id, node, frame_f, scene.fps);
            if layer.auto_orient != auto_orient
                && auto_orient == crate::auto_orient::AutoOrientMode::AlongPath
            {
                r = crate::auto_orient::apply_auto_orient(
                    r,
                    node.keyframes,
                    frame_f - node.from,
                    scene.fps,
                    auto_orient,
                );
            }
            (r, false)
        }
    };
    scene.to_canvas(&mut resolved);
    if resolved.width.is_nan()
        || resolved.height.is_nan()
        || resolved.width <= 0.0
        || resolved.height <= 0.0
    {
        return Ok(None);
    }
    let opacity = if neutral {
        1.0
    } else {
        let op = if (0.0..=1.0).contains(&resolved.opacity) {
            resolved.opacity
        } else {
            1.0
        };
        faded_opacity(scene, layer, frame, op)
    };
    if opacity == 0.0 {
        return Ok(None);
    }
    let (_, _, uniform) = scene.scale();
    let animated = graph::shape_style(scene, layer, style, scene.frame_time(frame), scene.fps);
    let time_seconds = (scene.frame_time(frame) - layer.from as f64) / scene.fps.max(1.0);
    let paint = crate::shape::shape_paint_stack(
        &animated,
        extra_shapes,
        modifiers,
        &resolved,
        scene.canvas,
        uniform,
        1.0,
        resolved.flip_horizontal,
        resolved.flip_vertical,
        time_seconds,
    );
    if paint.draws.is_empty() {
        return Ok(None);
    }
    let masks = mask_set(scene, layer, frame)?;
    let Some(placement) = cropped_shape_placement(
        scene,
        layer,
        &resolved,
        scene.canvas,
        resolved.flip_horizontal,
        resolved.flip_vertical,
        opacity,
        layer.blend_mode,
        masks,
        frame,
    )?
    else {
        return Ok(None);
    };
    Ok(Some((placement, paint)))
}

pub fn pre_pin_shape_frame(
    scene: &Scene,
    layer: &Layer,
    style: &ShapeStyle,
    frame: i64,
) -> Result<Option<(LayerPlacement, editor_types::text::TextPaint)>, ProjectError> {
    shape_frame_inner(scene, layer, style, frame, true)
}

fn shape_frame_inner(
    scene: &Scene,
    layer: &Layer,
    style: &ShapeStyle,
    frame: i64,
    strip_transform: bool,
) -> Result<Option<(LayerPlacement, editor_types::text::TextPaint)>, ProjectError> {
    let (mut resolved, neutral) = match scene.neutral_transform(&layer.id) {
        Some(t) => (t, true),
        None => (
            graph::world_of(
                scene,
                &layer.id,
                layer_node(scene, layer),
                scene.frame_time(frame),
                scene.fps,
            ),
            false,
        ),
    };
    scene.to_canvas(&mut resolved);
    if resolved.width.is_nan()
        || resolved.height.is_nan()
        || resolved.width <= 0.0
        || resolved.height <= 0.0
    {
        return Ok(None);
    }
    let mut opacity = if neutral {
        1.0
    } else {
        let op = if (0.0..=1.0).contains(&resolved.opacity) {
            resolved.opacity
        } else {
            1.0
        };
        faded_opacity(scene, layer, frame, op)
    };
    if opacity == 0.0 {
        return Ok(None);
    }
    let (paint_canvas, flip_h, flip_v) = if strip_transform {
        resolved.x = 0.0;
        resolved.y = 0.0;
        resolved.rotation = 0.0;
        opacity = 1.0;
        ((resolved.width, resolved.height), false, false)
    } else {
        (
            scene.canvas,
            resolved.flip_horizontal,
            resolved.flip_vertical,
        )
    };
    let (_, _, uniform) = scene.scale();
    let animated = graph::shape_style(scene, layer, style, scene.frame_time(frame), scene.fps);
    let modifiers = crate::shape::shape_modifiers_from_metadata(layer.metadata.as_ref());
    let paint = if modifiers.is_empty() {
        shape_paint_with_flip(
            &animated,
            &resolved,
            paint_canvas,
            uniform,
            1.0,
            flip_h,
            flip_v,
        )
    } else {
        let time_seconds = (scene.frame_time(frame) - layer.from as f64) / scene.fps.max(1.0);
        crate::shape::shape_paint_stack(
            &animated,
            &[],
            &modifiers,
            &resolved,
            paint_canvas,
            uniform,
            1.0,
            flip_h,
            flip_v,
            time_seconds,
        )
    };
    if paint.draws.is_empty() {
        return Ok(None);
    }
    let masks = if strip_transform {
        MaskSet::default()
    } else {
        mask_set(scene, layer, frame)?
    };
    let Some(placement) = cropped_shape_placement(
        scene,
        layer,
        &resolved,
        paint_canvas,
        flip_h,
        flip_v,
        opacity,
        if strip_transform { 0 } else { layer.blend_mode },
        masks,
        frame,
    )?
    else {
        return Ok(None);
    };
    Ok(Some((placement, paint)))
}
