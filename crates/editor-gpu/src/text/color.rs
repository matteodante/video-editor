//! `TextShape::Color`: a flattened `COLR` glyph drawn through vello.
//!
//! Clips are vello clip paths and composite layers are isolated blend layers, the calls vello's own `COLR` renderer
//! makes. Every [`ColorComposite`] has its own vello blend mode, so none falls back. Vello panics on an unbalanced
//! clip or layer stack, so the walk drops a pop with nothing matching open and closes what is left open. A glyph with
//! a composite layer, or one that fades with more than one fill, is drawn inside one isolated layer clipped to its
//! fills, which carries the draw's alpha: a destructive composite then reaches only the glyph's own paint, and
//! overlapping fills fade as one picture rather than showing through each other.

use super::{color, path, polyline};
use editor_types::text::{ColorBrush, ColorComposite, ColorExtend, ColorOp, PathVerb};
use vello_gpu::kurbo::{Affine, Point, Rect, Shape as _};
use vello_gpu::peniko::{BlendMode, Compose, Extend, Fill, Gradient, Mix};

enum Step<'a> {
    PushClip(&'a [PathVerb]),
    PopClip,
    PushLayer(ColorComposite),
    PopLayer,
    Fill(&'a ColorBrush),
}

enum Open {
    /// A clip, with the area the clips outside it left (`None` for no clip)
    Clip(Option<Rect>),
    Layer,
}

/// The control box of `verbs`, which holds the outline they draw.
pub(super) fn verbs_box(verbs: &[PathVerb]) -> Option<Rect> {
    let mut points = verbs.iter().flat_map(|verb| match *verb {
        PathVerb::Move(a) | PathVerb::Line(a) => vec![a],
        PathVerb::Quad(a, b) => vec![a, b],
        PathVerb::Cubic(a, b, c) => vec![a, b, c],
        PathVerb::Close => Vec::new(),
    });
    let first = points.next()?;
    let mut area = Rect::from_points(pt(first), pt(first));
    for p in points {
        area = area.union_pt(pt(p));
    }
    (area.x0.is_finite() && area.y0.is_finite() && area.x1.is_finite() && area.y1.is_finite())
        .then_some(area)
}

/// Walks `ops` with balanced clips and layers. `visit` gets each op that survives with the area the clips around it
/// leave (`canvas` when none).
fn walk<'a>(ops: &'a [ColorOp], canvas: Rect, mut visit: impl FnMut(Step<'a>, Rect)) {
    let mut open: Vec<Open> = Vec::new();
    let mut area: Option<Rect> = None;
    for op in ops {
        match op {
            ColorOp::PushClip(verbs) => {
                open.push(Open::Clip(area));
                let clip = verbs_box(verbs).unwrap_or(Rect::ZERO);
                let inside = area.map_or(clip, |a| a.intersect(clip));
                area = Some(inside);
                visit(Step::PushClip(verbs), inside);
            }
            ColorOp::PopClip => {
                if let Some(Open::Clip(outer)) = open.last() {
                    area = *outer;
                    open.pop();
                    visit(Step::PopClip, area.unwrap_or(canvas));
                }
            }
            ColorOp::PushLayer(mode) => {
                open.push(Open::Layer);
                visit(Step::PushLayer(*mode), area.unwrap_or(canvas));
            }
            ColorOp::PopLayer => {
                if matches!(open.last(), Some(Open::Layer)) {
                    open.pop();
                    visit(Step::PopLayer, area.unwrap_or(canvas));
                }
            }
            ColorOp::Fill(brush) => visit(Step::Fill(brush), area.unwrap_or(canvas)),
        }
    }
    while let Some(entry) = open.pop() {
        match entry {
            Open::Clip(outer) => {
                area = outer;
                visit(Step::PopClip, area.unwrap_or(canvas));
            }
            Open::Layer => visit(Step::PopLayer, area.unwrap_or(canvas)),
        }
    }
}

/// The area the glyph's fills cover in canvas pixels, `None` when it fills nothing.
pub(super) fn bounds(ops: &[ColorOp], canvas: Rect) -> Option<Rect> {
    let mut covered: Option<Rect> = None;
    walk(ops, canvas, |step, area| {
        if matches!(step, Step::Fill(_)) && area.width() > 0.0 && area.height() > 0.0 {
            covered = Some(covered.map_or(area, |c| c.union(area)));
        }
    });
    covered
}

fn pt([x, y]: [f32; 2]) -> Point {
    Point::new(f64::from(x), f64::from(y))
}

fn affine(m: &[f32; 6]) -> Affine {
    Affine::new(m.map(f64::from))
}

fn blend_mode(mode: ColorComposite) -> BlendMode {
    let compose = |c| BlendMode::new(Mix::Normal, c);
    let mix = |m| BlendMode::new(m, Compose::SrcOver);
    match mode {
        ColorComposite::Clear => compose(Compose::Clear),
        ColorComposite::Src => compose(Compose::Copy),
        ColorComposite::Dest => compose(Compose::Dest),
        ColorComposite::SrcOver => compose(Compose::SrcOver),
        ColorComposite::DestOver => compose(Compose::DestOver),
        ColorComposite::SrcIn => compose(Compose::SrcIn),
        ColorComposite::DestIn => compose(Compose::DestIn),
        ColorComposite::SrcOut => compose(Compose::SrcOut),
        ColorComposite::DestOut => compose(Compose::DestOut),
        ColorComposite::SrcAtop => compose(Compose::SrcAtop),
        ColorComposite::DestAtop => compose(Compose::DestAtop),
        ColorComposite::Xor => compose(Compose::Xor),
        ColorComposite::Plus => compose(Compose::Plus),
        ColorComposite::Screen => mix(Mix::Screen),
        ColorComposite::Overlay => mix(Mix::Overlay),
        ColorComposite::Darken => mix(Mix::Darken),
        ColorComposite::Lighten => mix(Mix::Lighten),
        ColorComposite::ColorDodge => mix(Mix::ColorDodge),
        ColorComposite::ColorBurn => mix(Mix::ColorBurn),
        ColorComposite::HardLight => mix(Mix::HardLight),
        ColorComposite::SoftLight => mix(Mix::SoftLight),
        ColorComposite::Difference => mix(Mix::Difference),
        ColorComposite::Exclusion => mix(Mix::Exclusion),
        ColorComposite::Multiply => mix(Mix::Multiply),
        ColorComposite::Hue => mix(Mix::Hue),
        ColorComposite::Saturation => mix(Mix::Saturation),
        ColorComposite::Color => mix(Mix::Color),
        ColorComposite::Luminosity => mix(Mix::Luminosity),
    }
}

fn finite(values: &[f32]) -> bool {
    values.iter().all(|v| v.is_finite())
}

/// Sets the paint for `brush` with its colours' alpha times `alpha`; false when it paints nothing (or its geometry is
/// not finite).
fn set_brush(scene: &mut vello_gpu::Scene, brush: &ColorBrush, alpha: f32) -> bool {
    let geometry = match brush {
        ColorBrush::Solid(_) => true,
        ColorBrush::Linear {
            p0, p1, transform, ..
        } => finite(p0) && finite(p1) && finite(transform),
        ColorBrush::Radial {
            c0,
            r0,
            c1,
            r1,
            transform,
            ..
        } => finite(c0) && finite(c1) && finite(&[*r0, *r1]) && finite(transform),
        ColorBrush::Sweep {
            center,
            start_angle,
            end_angle,
            transform,
            ..
        } => finite(center) && finite(&[*start_angle, *end_angle]) && finite(transform),
    };
    if !geometry {
        return false;
    }
    let (gradient, stops, extend, transform, reversed) = match brush {
        ColorBrush::Solid([r, g, b, a]) => {
            scene.reset_paint_transform();
            scene.set_paint(color([*r, *g, *b, a * alpha]));
            return a * alpha > 0.0;
        }
        ColorBrush::Linear {
            p0,
            p1,
            stops,
            extend,
            transform,
        } => (
            Gradient::new_linear(pt(*p0), pt(*p1)),
            stops,
            extend,
            transform,
            false,
        ),
        ColorBrush::Radial {
            c0,
            r0,
            c1,
            r1,
            stops,
            extend,
            transform,
        } => (
            Gradient::new_two_point_radial(pt(*c0), r0.max(0.0), pt(*c1), r1.max(0.0)),
            stops,
            extend,
            transform,
            false,
        ),
        ColorBrush::Sweep {
            center,
            start_angle,
            end_angle,
            stops,
            extend,
            transform,
        } => {
            // vello sweeps only from a smaller angle to a larger one: a sweep the other way is the same sweep with
            // its stops mirrored
            let reversed = end_angle < start_angle;
            let (from, to) = if reversed {
                (*end_angle, *start_angle)
            } else {
                (*start_angle, *end_angle)
            };
            (
                Gradient::new_sweep(pt(*center), from.to_radians(), to.to_radians()),
                stops,
                extend,
                transform,
                reversed,
            )
        }
    };
    let mut ramp: Vec<vello_gpu::peniko::ColorStop> = stops
        .iter()
        .filter(|s| s.offset.is_finite())
        .map(|s| {
            let offset = if reversed { 1.0 - s.offset } else { s.offset };
            let [r, g, b, a] = s.color;
            vello_gpu::peniko::ColorStop::from((
                offset.clamp(0.0, 1.0),
                color([r, g, b, a * alpha]),
            ))
        })
        .collect();
    if ramp.is_empty() {
        return false;
    }
    if reversed {
        ramp.reverse();
    }
    ramp.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    let extend = match extend {
        ColorExtend::Pad => Extend::Pad,
        ColorExtend::Repeat => Extend::Repeat,
        ColorExtend::Reflect => Extend::Reflect,
    };
    scene.set_paint_transform(affine(transform));
    scene.set_paint(gradient.with_stops(&ramp[..]).with_extend(extend));
    true
}

/// Draws the glyph `ops` at `alpha` into `scene` under its current transform; `canvas` is the area a fill with no
/// clip around it covers, `flatten` as [`super::fill_path`]'s. The scene's paint, paint transform and fill rule are
/// as they were afterwards.
pub(super) fn draw(
    scene: &mut vello_gpu::Scene,
    ops: &[ColorOp],
    alpha: f32,
    canvas: Rect,
    flatten: Option<f64>,
) {
    if alpha.is_nan() || alpha <= 0.0 {
        return;
    }
    let Some(area) = bounds(ops, canvas) else {
        return;
    };
    let fills = ops
        .iter()
        .filter(|op| matches!(op, ColorOp::Fill(_)))
        .count();
    let layered = ops.iter().any(|op| matches!(op, ColorOp::PushLayer(_)));
    let alpha = alpha.min(1.0);
    let grouped = layered || (alpha < 1.0 && fills > 1);
    let state = scene.save_current_state();
    scene.set_fill_rule(Fill::NonZero);
    if grouped {
        scene.push_layer(
            Some(&area.to_path(0.1)),
            None,
            (alpha < 1.0).then_some(alpha),
            None,
            None,
        );
    }
    let brush_alpha = if grouped { 1.0 } else { alpha };
    walk(ops, canvas, |step, area| match step {
        Step::PushClip(verbs) => {
            let outline = path(verbs);
            match flatten {
                Some(tolerance) => scene.push_clip_path(&polyline(&outline, tolerance)),
                None => scene.push_clip_path(&outline),
            }
        }
        Step::PopClip => scene.pop_clip(),
        Step::PushLayer(mode) => scene.push_blend_layer(blend_mode(mode)),
        Step::PopLayer => scene.pop_layer(),
        Step::Fill(brush) => {
            if area.width() > 0.0 && area.height() > 0.0 && set_brush(scene, brush, brush_alpha) {
                scene.fill_rect(&area);
            }
        }
    });
    if grouped {
        scene.pop_layer();
    }
    scene.restore_state(state);
}
