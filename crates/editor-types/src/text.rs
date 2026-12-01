//! What the compositor is told about a text layer: its glyphs' outlines and its background, placed in canvas pixels
//! (`editor_engine::scene` lays them out, `editor_gpu::text` rasterizes them).

/// A verb of a path in canvas pixels (y down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathVerb {
    Move([f32; 2]),
    Line([f32; 2]),
    Quad([f32; 2], [f32; 2]),
    Cubic([f32; 2], [f32; 2], [f32; 2]),
    Close,
}

/// Line cap for vector strokes (`CanvasLineCap`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeCap {
    Butt,
    Round,
    Square,
}

/// Line join for vector strokes (`CanvasLineJoin`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeJoin {
    Miter,
    Round,
    Bevel,
}

/// What one draw of a text or vector layer covers, in canvas pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum TextShape {
    /// A path filled by the nonzero rule (a line's glyphs: `fillText`, or a filled vector shape).
    Fill(Vec<PathVerb>),
    /// A path filled by the even-odd rule (aperture masks for iris/shape transitions).
    FillEvenOdd(Vec<PathVerb>),
    /// A path filled with a linear gradient between `start` and `end` in canvas pixels (nonzero rule).
    LinearGradientFill {
        path: Vec<PathVerb>,
        start: [f32; 2],
        end: [f32; 2],
        start_color: [f32; 4],
        end_color: [f32; 4],
    },
    /// A path stroked `width` px wide with round joins (a line's glyphs: `strokeText`, whose `lineWidth` is twice the
    /// text's stroke width, so half of it shows outside the fill drawn over it).
    Stroke { path: Vec<PathVerb>, width: f32 },
    /// A vector stroke with full cap/join/miter and optional dash pattern `[on, off]` + `offset` (for trimPath/taper).
    VectorStroke {
        path: Vec<PathVerb>,
        width: f32,
        cap: StrokeCap,
        join: StrokeJoin,
        miter_limit: f32,
        dash: Option<([f32; 2], f32)>,
    },
    /// `[x, y, width, height]` with a corner radius (0 square): the background behind the block.
    Rect { rect: [f32; 4], radius: f32 },
    /// A path filled and stroked `width` px wide (miter joins, limit 4) as one shape: a weight Chrome emboldens itself,
    /// Skia's fake bold (a stroke-and-fill of the glyphs' outline).
    Bold { path: Vec<PathVerb>, width: f32 },
}

/// One draw: what it covers and its colour, straight, with the layer's opacity as alpha. With a shadow, the draw is the
/// shadow of its shape instead (Chrome casts one before each draw after the background: its coverage blurred, moved and
/// laid in the shadow's colour).
#[derive(Clone, Debug, PartialEq)]
pub struct TextDraw {
    pub shape: TextShape,
    pub color: [f32; 4],
    pub shadow: Option<Shadow>,
}

/// A text shadow: `blur` (blur radius in pixels, σ = blur / 2 via 2-pass separable Gaussian) and
/// `[offset_x, offset_y]` in pixels (fractional offsets supported).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub blur: f32,
    pub offset: [f32; 2],
}

/// A text layer's draws in drawing order, each blended over the ones before at the layer's opacity:
/// the background, then for each line its stroke, its glyphs and its underline.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TextPaint {
    pub draws: Vec<TextDraw>,
}
