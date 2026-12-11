#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathVerb {
    Move([f32; 2]),
    Line([f32; 2]),
    Quad([f32; 2], [f32; 2]),
    Cubic([f32; 2], [f32; 2], [f32; 2]),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeCap {
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeJoin {
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TextShape {
    Fill(Vec<PathVerb>),
    FillEvenOdd(Vec<PathVerb>),
    LinearGradientFill {
        path: Vec<PathVerb>,
        start: [f32; 2],
        end: [f32; 2],
        start_color: [f32; 4],
        end_color: [f32; 4],
    },
    Stroke {
        path: Vec<PathVerb>,
        width: f32,
    },
    VectorStroke {
        path: Vec<PathVerb>,
        width: f32,
        cap: StrokeCap,
        join: StrokeJoin,
        miter_limit: f32,
        dash: Option<([f32; 2], f32)>,
    },
    Rect {
        rect: [f32; 4],
        radius: f32,
    },
    Bold {
        path: Vec<PathVerb>,
        width: f32,
    },
    /// A colour glyph (`COLR` v0 or v1): its paint operations in canvas space, run in order. The draw's alpha
    /// multiplies every operation's colours; its RGB is unused (the foreground colour is resolved into the brushes).
    Color(Vec<ColorOp>),
    /// A bitmap glyph (`CBDT` or `sbix`): premultiplied RGBA8 pixels drawn through `transform`, which maps image
    /// pixels (origin at the image's top-left corner) to canvas pixels. The draw's alpha multiplies the pixels.
    Image {
        image: std::sync::Arc<TextImage>,
        transform: [f32; 6],
    },
    /// Draws rendered together, then blurred by a Gaussian whose standard deviation is `radius / 2` (a shadow's blur
    /// scale), and composited in their place. The draw's alpha multiplies the blurred result; its RGB is unused.
    Blur {
        radius: f32,
        draws: Vec<TextDraw>,
    },
}

/// An affine map `[a, b, c, d, e, f]`: `x' = a·x + c·y + e`, `y' = b·x + d·y + f`.
pub type Affine = [f32; 6];

/// One step of a colour glyph's paint graph, flattened by the font reader into canvas space.
#[derive(Clone, Debug, PartialEq)]
pub enum ColorOp {
    /// Clips what follows to a glyph outline (non-zero winding), until the matching `PopClip`.
    PushClip(Vec<PathVerb>),
    PopClip,
    /// Starts an isolated group composited onto what is below it with `ColorComposite`, at its `PopLayer`.
    PushLayer(ColorComposite),
    PopLayer,
    /// Fills the current clip with the brush.
    Fill(ColorBrush),
}

/// A colour glyph's brush. Points and radii are in brush space, which `transform` maps to canvas pixels; colours are
/// straight (not premultiplied) RGBA in [0, 1].
#[derive(Clone, Debug, PartialEq)]
pub enum ColorBrush {
    Solid([f32; 4]),
    Linear {
        p0: [f32; 2],
        p1: [f32; 2],
        stops: Vec<ColorStop>,
        extend: ColorExtend,
        transform: Affine,
    },
    Radial {
        c0: [f32; 2],
        r0: f32,
        c1: [f32; 2],
        r1: f32,
        stops: Vec<ColorStop>,
        extend: ColorExtend,
        transform: Affine,
    },
    /// Angles in degrees, counter-clockwise from the positive x axis in the font's y-up space.
    Sweep {
        center: [f32; 2],
        start_angle: f32,
        end_angle: f32,
        stops: Vec<ColorStop>,
        extend: ColorExtend,
        transform: Affine,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorStop {
    pub offset: f32,
    pub color: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorExtend {
    Pad,
    Repeat,
    Reflect,
}

/// `COLR` v1's composite modes (`PaintComposite`), in the specification's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorComposite {
    Clear,
    Src,
    Dest,
    SrcOver,
    DestOver,
    SrcIn,
    DestIn,
    SrcOut,
    DestOut,
    SrcAtop,
    DestAtop,
    Xor,
    Plus,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Multiply,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

/// Premultiplied RGBA8 pixels, row by row from the top. `id` is a hash of the pixels, the key a GPU texture is cached
/// under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextImage {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextDraw {
    pub shape: TextShape,
    pub color: [f32; 4],
    pub shadow: Option<Shadow>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub blur: f32,
    pub offset: [f32; 2],
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TextPaint {
    pub draws: Vec<TextDraw>,
}
