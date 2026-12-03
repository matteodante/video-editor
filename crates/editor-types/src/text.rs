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
