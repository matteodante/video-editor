//! Colour glyphs (`COLR` v1, else v0): the paint graph read through `PaintSink` with palette 0 and flattened into
//! canvas-space `ColorOp`s.

use crate::{Face, compose, glyph_to_canvas};
use editor_types::text::{
    Affine, ColorBrush, ColorComposite, ColorExtend, ColorOp, ColorStop, PathVerb,
};
use skrifa::raw::model::glyph::color::{
    Brush, Color, ColorStop as FontStop, CompositeMode, Extend, PaintSink,
};
use skrifa::raw::types::{BoundingBox, GlyphId, Matrix};

struct Sink<'a> {
    face: &'a Face,
    /// Font units of the glyph (y up) to the canvas.
    base: [f64; 6],
    /// The paint graph's transforms, innermost last.
    transforms: Vec<[f64; 6]>,
    palette: &'a [Color],
    foreground: [f32; 4],
    ops: Vec<ColorOp>,
}

fn affine_f32(m: [f64; 6]) -> Affine {
    m.map(|v| v as f32)
}

fn composite(mode: CompositeMode) -> ColorComposite {
    match mode {
        CompositeMode::Clear => ColorComposite::Clear,
        CompositeMode::Src => ColorComposite::Src,
        CompositeMode::Dest => ColorComposite::Dest,
        CompositeMode::DestOver => ColorComposite::DestOver,
        CompositeMode::SrcIn => ColorComposite::SrcIn,
        CompositeMode::DestIn => ColorComposite::DestIn,
        CompositeMode::SrcOut => ColorComposite::SrcOut,
        CompositeMode::DestOut => ColorComposite::DestOut,
        CompositeMode::SrcAtop => ColorComposite::SrcAtop,
        CompositeMode::DestAtop => ColorComposite::DestAtop,
        CompositeMode::Xor => ColorComposite::Xor,
        CompositeMode::Plus => ColorComposite::Plus,
        CompositeMode::Screen => ColorComposite::Screen,
        CompositeMode::Overlay => ColorComposite::Overlay,
        CompositeMode::Darken => ColorComposite::Darken,
        CompositeMode::Lighten => ColorComposite::Lighten,
        CompositeMode::ColorDodge => ColorComposite::ColorDodge,
        CompositeMode::ColorBurn => ColorComposite::ColorBurn,
        CompositeMode::HardLight => ColorComposite::HardLight,
        CompositeMode::SoftLight => ColorComposite::SoftLight,
        CompositeMode::Difference => ColorComposite::Difference,
        CompositeMode::Exclusion => ColorComposite::Exclusion,
        CompositeMode::Multiply => ColorComposite::Multiply,
        CompositeMode::HslHue => ColorComposite::Hue,
        CompositeMode::HslSaturation => ColorComposite::Saturation,
        CompositeMode::HslColor => ColorComposite::Color,
        CompositeMode::HslLuminosity => ColorComposite::Luminosity,
        _ => ColorComposite::SrcOver,
    }
}

fn extend(e: Extend) -> ColorExtend {
    match e {
        Extend::Repeat => ColorExtend::Repeat,
        Extend::Reflect => ColorExtend::Reflect,
        _ => ColorExtend::Pad,
    }
}

impl Sink<'_> {
    fn current(&self) -> [f64; 6] {
        self.transforms
            .iter()
            .fold(self.base, |m, t| compose(m, *t))
    }

    /// A palette entry (0xFFFF is the text's colour), its alpha multiplied by `alpha`; straight RGBA.
    fn color(&self, index: u16, alpha: f32) -> [f32; 4] {
        let [r, g, b, a] = if index == 0xFFFF {
            self.foreground
        } else {
            match self.palette.get(usize::from(index)) {
                Some(c) => [c.red, c.green, c.blue, c.alpha].map(|v| f32::from(v) / 255.0),
                None => [0.0; 4],
            }
        };
        [r, g, b, a * alpha]
    }

    fn stops(&self, stops: &[FontStop]) -> Vec<ColorStop> {
        stops
            .iter()
            .map(|s| ColorStop {
                offset: s.offset,
                color: self.color(s.palette_index, s.alpha),
            })
            .collect()
    }
}

impl PaintSink for Sink<'_> {
    fn push_transform(&mut self, t: Matrix<f32>) {
        self.transforms
            .push([t.xx, t.yx, t.xy, t.yy, t.dx, t.dy].map(f64::from));
    }

    fn pop_transform(&mut self) {
        self.transforms.pop();
    }

    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        let mut path = Vec::new();
        self.face
            .outline_mapped(glyph.to_u32(), self.current(), &mut path);
        self.ops.push(ColorOp::PushClip(path));
    }

    fn push_clip_box(&mut self, b: BoundingBox<f32>) {
        let [a, bb, c, d, e, f] = self.current();
        let at = |x: f32, y: f32| {
            let (x, y) = (f64::from(x), f64::from(y));
            [(a * x + c * y + e) as f32, (bb * x + d * y + f) as f32]
        };
        self.ops.push(ColorOp::PushClip(vec![
            PathVerb::Move(at(b.x_min, b.y_min)),
            PathVerb::Line(at(b.x_max, b.y_min)),
            PathVerb::Line(at(b.x_max, b.y_max)),
            PathVerb::Line(at(b.x_min, b.y_max)),
            PathVerb::Close,
        ]));
    }

    fn pop_clip(&mut self) {
        self.ops.push(ColorOp::PopClip);
    }

    fn fill(&mut self, brush: Brush<'_>) {
        let transform = affine_f32(self.current());
        let brush = match brush {
            Brush::Solid {
                palette_index,
                alpha,
            } => ColorBrush::Solid(self.color(palette_index, alpha)),
            Brush::LinearGradient {
                p0,
                p1,
                color_stops,
                extend: e,
            } => ColorBrush::Linear {
                p0: [p0.x, p0.y],
                p1: [p1.x, p1.y],
                stops: self.stops(color_stops),
                extend: extend(e),
                transform,
            },
            Brush::RadialGradient {
                c0,
                r0,
                c1,
                r1,
                color_stops,
                extend: e,
            } => ColorBrush::Radial {
                c0: [c0.x, c0.y],
                r0,
                c1: [c1.x, c1.y],
                r1,
                stops: self.stops(color_stops),
                extend: extend(e),
                transform,
            },
            // the font reader turns the table's counter-clockwise angles clockwise; `ColorBrush::Sweep` wants them
            // counter-clockwise again, with the stops as given
            Brush::SweepGradient {
                c0,
                start_angle,
                end_angle,
                color_stops,
                extend: e,
            } => ColorBrush::Sweep {
                center: [c0.x, c0.y],
                start_angle: 360.0 - start_angle,
                end_angle: 360.0 - end_angle,
                stops: self.stops(color_stops),
                extend: extend(e),
                transform,
            },
        };
        self.ops.push(ColorOp::Fill(brush));
    }

    fn push_layer(&mut self, mode: CompositeMode) {
        self.ops.push(ColorOp::PushLayer(composite(mode)));
    }

    fn pop_layer(&mut self) {
        self.ops.push(ColorOp::PopLayer);
    }
}

impl Face {
    /// Whether `glyph` is a colour glyph (`COLR`).
    pub fn has_color_glyph(&self, glyph: u32) -> bool {
        self.font.color_glyphs().get(GlyphId::new(glyph)).is_some()
    }

    /// The paint of colour glyph `glyph` (`COLR` v1, else v0) at `size` px, placed as [`Face::outline`] places an
    /// outline (`origin` the pen position on the baseline, `shape` the slant or turn), in canvas space. Palette 0;
    /// entry 0xFFFF is `foreground` (straight RGBA); every stop's alpha multiplies its colour's.
    pub fn color_glyph(
        &self,
        glyph: u32,
        size: f64,
        origin: (f64, f64),
        shape: [f64; 4],
        foreground: [f32; 4],
    ) -> Option<Vec<ColorOp>> {
        let colr = self.font.color_glyphs().get(GlyphId::new(glyph))?;
        let palettes = self.font.palettes();
        let palette = palettes.get(0).map_or(&[][..], |p| p.colors());
        let mut sink = Sink {
            face: self,
            base: glyph_to_canvas(self.units_per_em, size, origin, shape),
            transforms: Vec::new(),
            palette,
            foreground,
            ops: Vec::new(),
        };
        colr.paint(&mut sink).ok()?;
        Some(sink.ops)
    }
}
