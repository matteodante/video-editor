use editor_types::property::PropertyKind;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectParamMeta {
    pub effect_type: &'static str,
    pub param_key: &'static str,
    pub kind: PropertyKind,
    pub animatable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Param {
    Number(f64),
    Bool(bool),
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub id: String,
    pub kind: String,
    pub params: BTreeMap<String, Param>,
}

pub fn is_animatable_number_param(gpu_effect_type: &str, param_key: &str) -> bool {
    !matches!(
        (gpu_effect_type, param_key),
        ("gpu-gaussian-blur", "samples")
            | ("gpu-motion-blur", "samples")
            | ("gpu-radial-blur", "samples")
            | ("gpu-zoom-blur", "samples")
            | ("gpu-grain", "speed")
            | ("gpu-glow", "rings" | "samplesPerRing")
            | ("gpu-scanlines", "speed")
            | ("gpu-color-glitch", "speed")
            | ("gpu-block-glitch", "speed")
            | ("gpu-pixel-sort", "length")
    )
}

pub fn resolve_animated_effects(
    effects: &[Effect],
    keyframes: Option<&crate::keyframes::ItemKeyframes>,
    relative_frame: f64,
) -> Vec<Effect> {
    let Some(k) = keyframes.filter(|k| k.has_effect_lanes()) else {
        return effects.to_vec();
    };
    effects
        .iter()
        .map(|effect| {
            let mut next = effect.clone();
            for (param_key, param) in &mut next.params {
                let Param::Number(base) = param else {
                    continue;
                };
                if !is_animatable_number_param(&effect.kind, param_key) {
                    continue;
                }
                let lane = k.effect_param_lane(&effect.kind, &effect.id, param_key);
                if !lane.is_empty() {
                    *base = crate::keyframes::interpolate(lane, relative_frame, *base);
                }
            }
            next
        })
        .collect()
}

/// Optional display-to-working-space colour conversion applied to effect colour parameters and
/// gradient-map stops when planning GPU passes in a colour-managed project.
pub struct EffectColorConvert<'a> {
    /// Cache-key suffix distinguishing this colour conversion from unmanaged and other configs.
    pub cache_key: &'a str,
    /// Converts a display-referred straight sRGB triple in `0..1` into the project's working space.
    pub convert_rgb: &'a dyn Fn([f32; 3]) -> [f32; 3],
}

#[derive(Clone, Copy)]
enum Slot {
    Num(&'static str, f64),
    Div(&'static str, f64, f64),
    Const(f64),
    Width,
    Height,
    Aspect,
    Time,
    VhsTime,
    Zero,
    Truthy(&'static str),
    NotFalse(&'static str),
    IsTrue(&'static str),
    IsEq(&'static str, &'static str),
    Mapped(&'static str, &'static [(&'static str, f64)], f64),
    Key(usize),
    HexRgba(&'static str, [f32; 4], usize),
    DitherPalette(usize, usize),
    Margin(&'static str),
    HalftoneSize,
    HalftoneRadius,
    HalftoneInverted,
    HalftoneType,
    AsciiGlyphCount,
    PixelSortDir(usize),
    PixelSortOrder,
    LutSize,
    MotionShutterAngle,
}

use Slot::{
    AsciiGlyphCount, Aspect, Const, DitherPalette, Div, HalftoneInverted, HalftoneRadius,
    HalftoneSize, HalftoneType, Height, HexRgba, IsEq, IsTrue, Key, LutSize, Mapped, Margin,
    MotionShutterAngle, NotFalse, Num, PixelSortDir, PixelSortOrder, Time, Truthy, VhsTime, Width,
    Zero,
};

#[derive(Clone, Copy)]
enum DataKind {
    Curves,
    GradientMap,
    Lut3d,
    AsciiAtlas,
    /// Another layer of the same composition, named by the `layer` param (see [`Pass::Layer`]).
    Layer,
}

const SKY_DEFAULT_COLOR: [f32; 4] = [
    0x4a as f32 / 255.0,
    0x7f as f32 / 255.0,
    0xb5 as f32 / 255.0,
    1.0,
];
const HORIZON_DEFAULT_COLOR: [f32; 4] = [
    0xc9 as f32 / 255.0,
    0xd6 as f32 / 255.0,
    0xe2 as f32 / 255.0,
    1.0,
];
const TRIGGER_WAVE_GLOW: [f32; 4] = [0.18, 0.42, 0.55, 1.0];
const BLACK_OPAQUE: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const WHITE_OPAQUE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const TRANSPARENT_BLACK: [f32; 4] = [0.0, 0.0, 0.0, 0.0];
const HALFTONE_FRONT: [f32; 4] = [43.0 / 255.0, 43.0 / 255.0, 43.0 / 255.0, 1.0];
const HALFTONE_BACK: [f32; 4] = [242.0 / 255.0, 241.0 / 255.0, 232.0 / 255.0, 1.0];
const ASCII_BG: [f32; 4] = [10.0 / 255.0, 10.0 / 255.0, 15.0 / 255.0, 1.0];
const INK_DEFAULT: [f32; 4] = [0.08, 0.08, 0.08, 1.0];
const PAPER_DEFAULT: [f32; 4] = [0.96, 0.95, 0.91, 1.0];

const FLUTED_GRID_SHAPE: &[(&str, f64)] = &[
    ("lines", 1.0),
    ("linesIrregular", 2.0),
    ("wave", 3.0),
    ("zigzag", 4.0),
    ("pattern", 5.0),
];
const FLUTED_DISTORT_SHAPE: &[(&str, f64)] = &[
    ("prism", 1.0),
    ("lens", 2.0),
    ("contour", 3.0),
    ("cascade", 4.0),
    ("flat", 5.0),
];
const HALFTONE_GRID: &[(&str, f64)] = &[("square", 0.0), ("hex", 1.0)];
const DITHER_PATTERN: &[(&str, f64)] = &[
    ("bayer2", 0.0),
    ("bayer4", 1.0),
    ("bayer8", 2.0),
    ("halftone", 3.0),
    ("lines", 4.0),
    ("crosses", 5.0),
    ("dots", 6.0),
    ("grid", 7.0),
    ("scales", 8.0),
];
const DITHER_MODE: &[(&str, f64)] = &[("image", 0.0), ("linear", 1.0), ("radial", 2.0)];
const DITHER_STYLE: &[(&str, f64)] = &[("threshold", 0.0), ("scaled", 1.0)];
const DITHER_SHAPE: &[(&str, f64)] = &[("circle", 0.0), ("square", 1.0), ("diamond", 2.0)];
const DITHER_PALETTE: &[(&str, f64)] =
    &[("bw", 0.0), ("gameboy", 1.0), ("cga", 2.0), ("sepia", 3.0)];
const DITHER_PALETTE_COLORS: [[[f32; 3]; 4]; 4] = [
    // bw
    [
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
        [1.0, 1.0, 1.0],
        [1.0, 1.0, 1.0],
    ],
    // gameboy
    [
        [0.0588, 0.2196, 0.0588],
        [0.1882, 0.3843, 0.1882],
        [0.5451, 0.6745, 0.0588],
        [0.6078, 0.7373, 0.0588],
    ],
    // cga
    [
        [0.0, 0.0, 0.0],
        [0.3333, 1.0, 1.0],
        [1.0, 0.3333, 1.0],
        [1.0, 1.0, 1.0],
    ],
    // sepia
    [
        [0.1686, 0.1137, 0.0549],
        [0.4196, 0.2588, 0.1490],
        [0.7686, 0.5843, 0.4157],
        [0.9608, 0.9020, 0.7843],
    ],
];
const ASCII_CHARSET: &[(&str, f64)] = &[
    ("standard", 0.0),
    ("simple", 1.0),
    ("blocks", 2.0),
    ("dots", 3.0),
    ("minimal", 4.0),
];
const POWER_WINDOW_SHAPE: &[(&str, f64)] = &[("ellipse", 0.0), ("rectangle", 1.0)];
const DISPLACE_SOURCE: &[(&str, f64)] = &[
    ("luminance", 0.0),
    ("red", 1.0),
    ("green", 2.0),
    ("blue", 3.0),
    ("alpha", 4.0),
    ("off", 5.0),
];
const MATTE_CHANNEL: &[(&str, f64)] = &[
    ("alpha", 0.0),
    ("luminance", 1.0),
    ("red", 2.0),
    ("green", 3.0),
    ("blue", 4.0),
];
const CALCULATIONS_MODE: &[(&str, f64)] = &[
    ("normal", 0.0),
    ("add", 1.0),
    ("multiply", 2.0),
    ("screen", 3.0),
    ("overlay", 4.0),
    ("difference", 5.0),
    ("lighten", 6.0),
    ("darken", 7.0),
    ("subtract", 8.0),
];

/// The param of a cross-layer effect that names the other layer (an item id of the same composition).
pub const LAYER_PARAM: &str = "layer";

const fn layer_input(id: &'static str, slots: &'static [Slot]) -> Def {
    Def {
        id,
        batch_kind: 0,
        slots: Some(slots),
        data: Some(DataKind::Layer),
        compute: false,
    }
}

struct Def {
    id: &'static str,
    batch_kind: u32,
    slots: Option<&'static [Slot]>,
    data: Option<DataKind>,
    compute: bool,
}

const fn simple(id: &'static str, batch_kind: u32, slots: Option<&'static [Slot]>) -> Def {
    Def {
        id,
        batch_kind,
        slots,
        data: None,
        compute: false,
    }
}

const DEFS: &[Def] = &[
    simple(
        "gpu-brightness",
        1,
        Some(&[Num("amount", 0.0), Zero, Zero, Zero]),
    ),
    simple(
        "gpu-contrast",
        2,
        Some(&[Num("amount", 1.0), Zero, Zero, Zero]),
    ),
    simple(
        "gpu-exposure",
        3,
        Some(&[
            Num("exposure", 0.0),
            Num("offset", 0.0),
            Num("gamma", 1.0),
            Zero,
        ]),
    ),
    simple(
        "gpu-hue-shift",
        4,
        Some(&[Num("shift", 0.0), Num("span", 1.0), Num("flow", 0.0), Time]),
    ),
    simple("gpu-invert", 5, None),
    simple(
        "gpu-levels",
        6,
        Some(&[
            Num("inputBlack", 0.0),
            Num("inputWhite", 1.0),
            Num("gamma", 1.0),
            Num("outputBlack", 0.0),
            Num("outputWhite", 1.0),
            Zero,
            Zero,
            Zero,
        ]),
    ),
    simple(
        "gpu-saturation",
        7,
        Some(&[Num("amount", 1.0), Zero, Zero, Zero]),
    ),
    simple(
        "gpu-temperature",
        8,
        Some(&[Num("temperature", 0.0), Num("tint", 0.0), Zero, Zero]),
    ),
    simple(
        "gpu-grayscale",
        9,
        Some(&[Num("amount", 1.0), Zero, Zero, Zero]),
    ),
    simple(
        "gpu-sepia",
        10,
        Some(&[Num("amount", 1.0), Zero, Zero, Zero]),
    ),
    simple(
        "gpu-vibrance",
        11,
        Some(&[Num("amount", 0.0), Zero, Zero, Zero]),
    ),
    simple(
        "gpu-posterize",
        12,
        Some(&[Num("levels", 6.0), Zero, Zero, Zero]),
    ),
    simple(
        "gpu-threshold",
        13,
        Some(&[Num("level", 0.5), Zero, Zero, Zero]),
    ),
    Def {
        id: "gpu-curves",
        batch_kind: 0,
        slots: None,
        data: Some(DataKind::Curves),
        compute: false,
    },
    simple(
        "gpu-color-wheels",
        0,
        Some(&[
            Num("shadowsHue", 0.0),
            Num("shadowsAmount", 0.0),
            Num("midtonesHue", 0.0),
            Num("midtonesAmount", 0.0),
            Num("highlightsHue", 0.0),
            Num("highlightsAmount", 0.0),
            Num("temperature", 0.0),
            Num("tint", 0.0),
            Num("saturation", 0.0),
            Num("exposure", 0.0),
            Num("contrast", 1.0),
            Num("pivot", 0.5),
            Num("lift", 0.0),
            Num("gamma", 1.0),
            Num("gain", 1.0),
            Num("offset", 0.0),
            Num("blackPoint", 0.0),
            Num("whitePoint", 1.0),
            Num("offsetHue", 0.0),
            Num("offsetAmount", 0.0),
            Num("midDetail", 0.0),
            Num("colorBoost", 0.0),
            Num("shadows", 0.0),
            Num("highlights", 0.0),
            Num("hue", 50.0),
            Num("lumMix", 100.0),
            Zero,
            Zero,
        ]),
    ),
    simple(
        "gpu-secondary-qualifier",
        0,
        Some(&[
            Num("hueCenter", 0.0),
            Num("hueWidth", 35.0),
            Num("hueSoftness", 20.0),
            Num("satLow", 0.0),
            Num("satHigh", 1.0),
            Num("satSoftness", 0.1),
            Num("lumaLow", 0.0),
            Num("lumaHigh", 1.0),
            Num("lumaSoftness", 0.1),
            Truthy("invertMask"),
            Truthy("showMask"),
            Num("exposure", 0.0),
            Num("saturation", 0.0),
            Num("temperature", 0.0),
            Num("tint", 0.0),
            Num("strength", 1.0),
        ]),
    ),
    simple(
        "gpu-power-window",
        0,
        Some(&[
            Mapped("shape", POWER_WINDOW_SHAPE, 0.0),
            Num("centerX", 0.5),
            Num("centerY", 0.5),
            Num("sizeX", 0.5),
            Num("sizeY", 0.5),
            Num("rotation", 0.0),
            Num("feather", 0.3),
            IsTrue("invertMask"),
            IsTrue("showMask"),
            Num("exposure", 0.3),
            Num("saturation", 0.0),
            Num("temperature", 0.0),
            Num("tint", 0.0),
            Num("strength", 1.0),
            Width,
            Height,
        ]),
    ),
    Def {
        id: "gpu-gradient-map",
        batch_kind: 0,
        slots: Some(&[Num("mix", 1.0), Zero, Zero, Zero]),
        data: Some(DataKind::GradientMap),
        compute: false,
    },
    Def {
        id: "gpu-lut",
        batch_kind: 0,
        slots: Some(&[Num("intensity", 1.0), LutSize, Zero, Zero]),
        data: Some(DataKind::Lut3d),
        compute: false,
    },
    simple(
        "gpu-sky",
        0,
        Some(&[
            HexRgba("skyColor", SKY_DEFAULT_COLOR, 0),
            HexRgba("skyColor", SKY_DEFAULT_COLOR, 1),
            HexRgba("skyColor", SKY_DEFAULT_COLOR, 2),
            Num("horizon", 0.5),
            HexRgba("horizonColor", HORIZON_DEFAULT_COLOR, 0),
            HexRgba("horizonColor", HORIZON_DEFAULT_COLOR, 1),
            HexRgba("horizonColor", HORIZON_DEFAULT_COLOR, 2),
            Num("angle", 0.0),
            Num("softness", 0.3),
            Num("strength", 0.8),
            Num("density", 0.6),
            Num("lumaThreshold", 0.55),
            Num("satLimit", 0.3),
            Num("protection", 0.85),
            IsTrue("showMask"),
            Aspect,
        ]),
    ),
    simple(
        "gpu-gaussian-blur",
        0,
        Some(&[Num("radius", 10.0), Width, Height, Num("samples", 5.0)]),
    ),
    simple(
        "gpu-box-blur",
        0,
        Some(&[Num("radius", 5.0), Width, Height, Zero]),
    ),
    simple(
        "gpu-motion-blur",
        0,
        Some(&[
            Num("amount", 0.05),
            Num("angle", 0.0),
            MotionShutterAngle,
            Num("samples", 16.0),
            Const(0.2),
            Zero,
            Zero,
            Zero,
        ]),
    ),
    simple(
        "gpu-radial-blur",
        0,
        Some(&[
            Num("amount", 0.5),
            Num("centerX", 0.5),
            Num("centerY", 0.5),
            Num("samples", 32.0),
        ]),
    ),
    simple(
        "gpu-zoom-blur",
        0,
        Some(&[
            Num("amount", 0.3),
            Num("centerX", 0.5),
            Num("centerY", 0.5),
            Num("samples", 16.0),
        ]),
    ),
    simple(
        "gpu-glow",
        0,
        Some(&[
            Num("amount", 1.0),
            Num("threshold", 0.6),
            Num("radius", 20.0),
            Num("softness", 0.5),
            Width,
            Height,
            Num("rings", 4.0),
            Num("samplesPerRing", 16.0),
        ]),
    ),
    simple(
        "gpu-vignette",
        0,
        Some(&[
            Num("amount", 0.5),
            Num("size", 0.5),
            Num("softness", 0.5),
            Num("roundness", 1.0),
        ]),
    ),
    simple(
        "gpu-sharpen",
        0,
        Some(&[Num("amount", 1.0), Num("radius", 1.0), Width, Height]),
    ),
    simple(
        "gpu-edge-detect",
        0,
        Some(&[Num("strength", 1.0), Width, Height, Truthy("invert")]),
    ),
    simple(
        "gpu-grain",
        0,
        Some(&[
            Num("amount", 0.1),
            Num("size", 1.0),
            Num("speed", 1.0),
            Time,
        ]),
    ),
    simple(
        "gpu-scanlines",
        0,
        Some(&[
            Num("density", 5.0),
            Num("opacity", 0.3),
            Num("speed", 0.0),
            Time,
        ]),
    ),
    simple(
        "gpu-pixelate",
        0,
        Some(&[Num("size", 8.0), Width, Height, Zero]),
    ),
    simple(
        "gpu-rgb-split",
        0,
        Some(&[Num("amount", 0.01), Num("angle", 0.0), Zero, Zero]),
    ),
    simple(
        "gpu-twirl",
        0,
        Some(&[
            Num("amount", 1.0),
            Num("radius", 0.5),
            Num("centerX", 0.5),
            Num("centerY", 0.5),
        ]),
    ),
    simple(
        "gpu-wave",
        0,
        Some(&[
            Num("amplitudeX", 0.02),
            Num("amplitudeY", 0.02),
            Num("frequencyX", 5.0),
            Num("frequencyY", 5.0),
        ]),
    ),
    simple(
        "gpu-bulge",
        0,
        Some(&[
            Num("amount", 0.5),
            Num("radius", 0.5),
            Num("centerX", 0.5),
            Num("centerY", 0.5),
        ]),
    ),
    simple(
        "gpu-kaleidoscope",
        0,
        Some(&[Num("segments", 6.0), Num("rotation", 0.0), Zero, Zero]),
    ),
    simple(
        "gpu-mirror",
        0,
        Some(&[NotFalse("horizontal"), IsTrue("vertical"), Zero, Zero]),
    ),
    simple(
        "gpu-chroma-key",
        0,
        Some(&[
            Key(0),
            Key(1),
            Key(2),
            Num("tolerance", 0.2),
            Num("softness", 0.1),
            Num("spillSuppression", 0.5),
            Zero,
            Zero,
        ]),
    ),
    simple(
        "gpu-trigger-wave",
        0,
        Some(&[
            Num("strength", 0.035),
            Num("radius", 0.85),
            Num("frequency", 18.0),
            Num("decay", 0.08),
            Num("centerX", 0.5),
            Num("centerY", 0.5),
            Num("phase", 0.0),
            Num("speed", 1.0),
            Num("chroma", 0.006),
            Num("scanlineMix", 0.18),
            Time,
            Aspect,
            HexRgba("glowColor", TRIGGER_WAVE_GLOW, 0),
            HexRgba("glowColor", TRIGGER_WAVE_GLOW, 1),
            HexRgba("glowColor", TRIGGER_WAVE_GLOW, 2),
            HexRgba("glowColor", TRIGGER_WAVE_GLOW, 3),
        ]),
    ),
    simple(
        "gpu-fluted-glass",
        0,
        Some(&[
            HexRgba("colorBack", TRANSPARENT_BLACK, 0),
            HexRgba("colorBack", TRANSPARENT_BLACK, 1),
            HexRgba("colorBack", TRANSPARENT_BLACK, 2),
            HexRgba("colorBack", TRANSPARENT_BLACK, 3),
            HexRgba("colorShadow", BLACK_OPAQUE, 0),
            HexRgba("colorShadow", BLACK_OPAQUE, 1),
            HexRgba("colorShadow", BLACK_OPAQUE, 2),
            HexRgba("colorShadow", BLACK_OPAQUE, 3),
            HexRgba("colorHighlight", WHITE_OPAQUE, 0),
            HexRgba("colorHighlight", WHITE_OPAQUE, 1),
            HexRgba("colorHighlight", WHITE_OPAQUE, 2),
            HexRgba("colorHighlight", WHITE_OPAQUE, 3),
            Num("size", 0.5),
            Num("shadows", 0.25),
            Num("angle", 0.0),
            Num("stretch", 0.0),
            Mapped("shape", FLUTED_GRID_SHAPE, 1.0),
            Num("distortion", 0.5),
            Num("highlights", 0.1),
            Mapped("distortionShape", FLUTED_DISTORT_SHAPE, 1.0),
            Num("shift", 0.0),
            Num("blur", 0.0),
            Num("edges", 0.25),
            Num("grainMixer", 0.0),
            Num("grainOverlay", 0.0),
            Width,
            Height,
            Aspect,
            Margin("marginLeft"),
            Margin("marginTop"),
            Margin("marginRight"),
            Margin("marginBottom"),
        ]),
    ),
    simple(
        "gpu-ripple-glass",
        0,
        Some(&[
            HexRgba("colorShadow", BLACK_OPAQUE, 0),
            HexRgba("colorShadow", BLACK_OPAQUE, 1),
            HexRgba("colorShadow", BLACK_OPAQUE, 2),
            HexRgba("colorShadow", BLACK_OPAQUE, 3),
            HexRgba("colorHighlight", WHITE_OPAQUE, 0),
            HexRgba("colorHighlight", WHITE_OPAQUE, 1),
            HexRgba("colorHighlight", WHITE_OPAQUE, 2),
            HexRgba("colorHighlight", WHITE_OPAQUE, 3),
            Num("amount", 0.5),
            Num("rings", 14.0),
            Num("shadows", 0.25),
            Num("highlights", 0.1),
            Num("originX", 0.5),
            Num("originY", 0.5),
            Num("phase", 0.0),
            Num("falloff", 0.35),
            Num("aberration", 0.0),
            Width,
            Height,
            Aspect,
        ]),
    ),
    simple(
        "gpu-glass-mosaic",
        0,
        Some(&[
            HexRgba("colorShadow", BLACK_OPAQUE, 0),
            HexRgba("colorShadow", BLACK_OPAQUE, 1),
            HexRgba("colorShadow", BLACK_OPAQUE, 2),
            HexRgba("colorShadow", BLACK_OPAQUE, 3),
            HexRgba("colorHighlight", WHITE_OPAQUE, 0),
            HexRgba("colorHighlight", WHITE_OPAQUE, 1),
            HexRgba("colorHighlight", WHITE_OPAQUE, 2),
            HexRgba("colorHighlight", WHITE_OPAQUE, 3),
            Num("amount", 0.55),
            Num("cells", 18.0),
            Num("shadows", 0.3),
            Num("highlights", 0.12),
            Num("aberration", 0.0),
            Width,
            Height,
            Aspect,
        ]),
    ),
    simple(
        "gpu-blocks",
        0,
        Some(&[
            Num("size", 24.0),
            Num("depth", 0.5),
            Num("studSize", 0.55),
            Num("gap", 0.06),
            Width,
            Height,
            Zero,
            Zero,
        ]),
    ),
    simple(
        "gpu-droste",
        0,
        Some(&[
            Num("strength", 1.0),
            Num("scale", 2.0),
            Num("centerX", 0.5),
            Num("centerY", 0.5),
            Num("spin", 0.0),
            Width,
            Height,
            Zero,
        ]),
    ),
    simple(
        "gpu-color-glitch",
        0,
        Some(&[Num("intensity", 0.5), Num("speed", 1.0), Time, Zero]),
    ),
    simple(
        "gpu-block-glitch",
        0,
        Some(&[
            Num("coverage", 0.3),
            Num("intensity", 0.6),
            Num("blockSize", 40.0),
            Num("speed", 1.0),
            Time,
            Width,
            Height,
            Zero,
        ]),
    ),
    simple(
        "gpu-crt",
        0,
        Some(&[
            Num("curvature", 0.3),
            Num("scanlines", 0.3),
            Num("vignette", 0.3),
            Num("chroma", 0.4),
            Width,
            Height,
            Zero,
            Zero,
        ]),
    ),
    simple(
        "gpu-halftone",
        0,
        Some(&[
            HexRgba("colorFront", HALFTONE_FRONT, 0),
            HexRgba("colorFront", HALFTONE_FRONT, 1),
            HexRgba("colorFront", HALFTONE_FRONT, 2),
            HexRgba("colorFront", HALFTONE_FRONT, 3),
            HexRgba("colorBack", HALFTONE_BACK, 0),
            HexRgba("colorBack", HALFTONE_BACK, 1),
            HexRgba("colorBack", HALFTONE_BACK, 2),
            HexRgba("colorBack", HALFTONE_BACK, 3),
            HalftoneSize,
            HalftoneRadius,
            Num("contrast", 0.4),
            Aspect,
            IsTrue("originalColors"),
            HalftoneInverted,
            Num("grainMixer", 0.2),
            Num("grainOverlay", 0.2),
            Num("grainSize", 0.5),
            Mapped("grid", HALFTONE_GRID, 1.0),
            HalftoneType,
            Zero,
        ]),
    ),
    simple(
        "gpu-dither",
        0,
        Some(&[
            Num("cellSize", 8.0),
            Num("angle", 45.0),
            Num("scale", 100.0),
            Width,
            Height,
            Num("offsetX", 0.0),
            Num("offsetY", 0.0),
            Mapped("pattern", DITHER_PATTERN, 1.0),
            Mapped("mode", DITHER_MODE, 0.0),
            Mapped("style", DITHER_STYLE, 0.0),
            Mapped("shape", DITHER_SHAPE, 1.0),
            Mapped("palette", DITHER_PALETTE, 1.0),
            DitherPalette(0, 0),
            DitherPalette(0, 1),
            DitherPalette(0, 2),
            Zero,
            DitherPalette(1, 0),
            DitherPalette(1, 1),
            DitherPalette(1, 2),
            Zero,
            DitherPalette(2, 0),
            DitherPalette(2, 1),
            DitherPalette(2, 2),
            Zero,
            DitherPalette(3, 0),
            DitherPalette(3, 1),
            DitherPalette(3, 2),
            Zero,
        ]),
    ),
    Def {
        id: "gpu-ascii",
        batch_kind: 0,
        slots: Some(&[
            Num("fontSize", 8.0),
            Num("letterSpacing", 0.0),
            Num("lineHeight", 1.0),
            Mapped("charSet", ASCII_CHARSET, 0.0),
            NotFalse("matchSourceColor"),
            IsTrue("invert"),
            Div("asciiOpacity", 100.0, 100.0),
            Div("originalOpacity", 0.0, 100.0),
            Div("contrast", 100.0, 100.0),
            Div("brightness", 0.0, 255.0),
            Div("colorSaturation", 100.0, 100.0),
            Width,
            Height,
            IsTrue("transparentBg"),
            IsTrue("edgeDetect"),
            AsciiGlyphCount,
            HexRgba("textColor", WHITE_OPAQUE, 0),
            HexRgba("textColor", WHITE_OPAQUE, 1),
            HexRgba("textColor", WHITE_OPAQUE, 2),
            HexRgba("textColor", WHITE_OPAQUE, 3),
            HexRgba("bgColor", ASCII_BG, 0),
            HexRgba("bgColor", ASCII_BG, 1),
            HexRgba("bgColor", ASCII_BG, 2),
            HexRgba("bgColor", ASCII_BG, 3),
        ]),
        data: Some(DataKind::AsciiAtlas),
        compute: false,
    },
    simple(
        "gpu-vhs",
        0,
        Some(&[
            Num("bleed", 0.4),
            Num("waviness", 0.3),
            Num("noise", 0.25),
            Num("scanline", 0.35),
            VhsTime,
            Width,
            Height,
            Zero,
        ]),
    ),
    simple(
        "gpu-ink",
        0,
        Some(&[
            Num("strength", 1.0),
            Num("spacing", 6.0),
            Num("thickness", 1.2),
            Num("edgeStrength", 1.5),
            Num("tone", 1.0),
            Width,
            Height,
            Zero,
            HexRgba("inkColor", INK_DEFAULT, 0),
            HexRgba("inkColor", INK_DEFAULT, 1),
            HexRgba("inkColor", INK_DEFAULT, 2),
            HexRgba("paperColor", PAPER_DEFAULT, 0),
            HexRgba("paperColor", PAPER_DEFAULT, 1),
            HexRgba("paperColor", PAPER_DEFAULT, 2),
            Zero,
            Zero,
        ]),
    ),
    simple(
        "gpu-pixel-sort",
        0,
        Some(&[
            PixelSortDir(0),
            PixelSortDir(1),
            Num("low", 0.25),
            Num("high", 1.0),
            Num("length", 60.0),
            PixelSortOrder,
            Width,
            Height,
        ]),
    ),
    Def {
        id: "gpu-pixel-sort-hq",
        batch_kind: 0,
        slots: Some(&[
            Num("low", 0.25),
            Num("high", 0.9),
            IsEq("orientation", "vertical"),
            IsEq("order", "descending"),
            Width,
            Height,
            Zero,
            Zero,
        ]),
        data: None,
        compute: true,
    },
    layer_input(
        "gpu-displacement-map",
        &[
            Mapped("horizontalSource", DISPLACE_SOURCE, 0.0),
            Mapped("verticalSource", DISPLACE_SOURCE, 0.0),
            Num("maxHorizontal", 20.0),
            Num("maxVertical", 20.0),
            Width,
            Height,
            IsTrue("wrap"),
            Zero,
        ],
    ),
    layer_input(
        "gpu-set-matte",
        &[
            Mapped("channel", MATTE_CHANNEL, 0.0),
            IsTrue("invert"),
            Zero,
            Zero,
        ],
    ),
    layer_input(
        "gpu-compound-blur",
        &[Num("maxBlur", 20.0), Width, Height, IsTrue("invert")],
    ),
    layer_input(
        "gpu-calculations",
        &[
            Mapped("mode", CALCULATIONS_MODE, 0.0),
            Num("opacity", 1.0),
            IsTrue("preserveTransparency"),
            Zero,
        ],
    ),
];

pub const EFFECTS: &[&str] = &[
    "gpu-brightness",
    "gpu-contrast",
    "gpu-exposure",
    "gpu-hue-shift",
    "gpu-invert",
    "gpu-levels",
    "gpu-saturation",
    "gpu-temperature",
    "gpu-grayscale",
    "gpu-sepia",
    "gpu-vibrance",
    "gpu-posterize",
    "gpu-threshold",
    "gpu-curves",
    "gpu-color-wheels",
    "gpu-secondary-qualifier",
    "gpu-power-window",
    "gpu-gradient-map",
    "gpu-lut",
    "gpu-sky",
    "gpu-gaussian-blur",
    "gpu-box-blur",
    "gpu-motion-blur",
    "gpu-radial-blur",
    "gpu-zoom-blur",
    "gpu-glow",
    "gpu-vignette",
    "gpu-sharpen",
    "gpu-edge-detect",
    "gpu-grain",
    "gpu-scanlines",
    "gpu-pixelate",
    "gpu-rgb-split",
    "gpu-twirl",
    "gpu-wave",
    "gpu-bulge",
    "gpu-kaleidoscope",
    "gpu-mirror",
    "gpu-chroma-key",
    "gpu-trigger-wave",
    "gpu-fluted-glass",
    "gpu-ripple-glass",
    "gpu-glass-mosaic",
    "gpu-blocks",
    "gpu-droste",
    "gpu-color-glitch",
    "gpu-block-glitch",
    "gpu-crt",
    "gpu-halftone",
    "gpu-dither",
    "gpu-ascii",
    "gpu-vhs",
    "gpu-ink",
    "gpu-pixel-sort",
    "gpu-pixel-sort-hq",
    "gpu-displacement-map",
    "gpu-set-matte",
    "gpu-compound-blur",
    "gpu-calculations",
];

fn def(kind: &str) -> Option<&'static Def> {
    DEFS.iter().find(|d| d.id == kind)
}

fn truthy(p: Option<&Param>) -> bool {
    match p {
        None => false,
        Some(Param::Bool(b)) => *b,
        Some(Param::Number(n)) => *n != 0.0 && !n.is_nan(),
        Some(Param::Text(t)) => !t.is_empty(),
    }
}

/// Default display RGBA for an effect's hex colour parameter, or `None` when `(effect_kind, param_key)`
/// is not a colour parameter.
pub fn color_param_default(effect_kind: &str, param_key: &str) -> Option<[f32; 4]> {
    let slots = def(effect_kind)?.slots?;
    for slot in slots {
        if let HexRgba(name, fallback, _) = *slot
            && name == param_key
        {
            return Some(fallback);
        }
    }
    None
}

pub fn uniforms(effect: &Effect, width: f64, height: f64, time: f64) -> Option<Option<Vec<f32>>> {
    uniforms_with_color(effect, width, height, time, None)
}

pub fn uniforms_with_color(
    effect: &Effect,
    width: f64,
    height: f64,
    time: f64,
    color: Option<&EffectColorConvert<'_>>,
) -> Option<Option<Vec<f32>>> {
    let d = def(&effect.kind)?;
    let Some(slots) = d.slots else {
        return Some(None);
    };
    let p = |name: &str| effect.params.get(name);
    let convert = |rgb: [f32; 3]| match color {
        Some(c) => (c.convert_rgb)(rgb),
        None => rgb,
    };
    let key_rgb = {
        let base = match p("keyColor") {
            Some(Param::Text(t)) if t == "blue" => [0.0f32, 0.0, 1.0],
            Some(Param::Text(t)) if t.starts_with('#') => {
                crate::cube::parse_hex_color_rgb(t, [0.0, 1.0, 0.0])
            }
            _ => [0.0f32, 1.0, 0.0],
        };
        convert(base)
    };
    let dither_palette_idx = match p("palette") {
        Some(Param::Text(s)) => DITHER_PALETTE
            .iter()
            .find(|(k, _)| *k == s)
            .map(|(_, v)| *v as usize)
            .unwrap_or(1),
        _ => 1,
    }
    .min(DITHER_PALETTE_COLORS.len() - 1);
    Some(Some(
        slots
            .iter()
            .map(|slot| {
                (match *slot {
                    Num(name, default) => match p(name) {
                        Some(Param::Number(v)) => *v,
                        _ => default,
                    },
                    Div(name, default, div_by) => {
                        let raw = match p(name) {
                            Some(Param::Number(v)) => *v,
                            _ => default,
                        };
                        raw / div_by
                    }
                    Const(v) => v,
                    Width => width,
                    Height => height,
                    Aspect => width / height.max(1.0),
                    Time => time,
                    VhsTime => {
                        let speed = match p("speed") {
                            Some(Param::Number(v)) => *v,
                            _ => 1.0,
                        };
                        time * speed
                    }
                    Zero => 0.0,
                    Truthy(name) => f64::from(u8::from(truthy(p(name)))),
                    NotFalse(name) => f64::from(u8::from(p(name) != Some(&Param::Bool(false)))),
                    IsTrue(name) => f64::from(u8::from(p(name) == Some(&Param::Bool(true)))),
                    IsEq(name, expected) => {
                        if matches!(p(name), Some(Param::Text(t)) if t == expected) {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    Mapped(name, table, default) => match p(name) {
                        Some(Param::Text(s)) => table
                            .iter()
                            .find(|(k, _)| *k == s)
                            .map(|(_, v)| *v)
                            .unwrap_or(default),
                        _ => default,
                    },
                    Key(i) => f64::from(key_rgb[i]),
                    HexRgba(name, fallback, i) => {
                        let rgba = match p(name) {
                            Some(Param::Text(hex)) => {
                                crate::cube::parse_hex_color_rgba(hex, fallback)
                            }
                            _ => fallback,
                        };
                        if i < 3 {
                            let rgb = convert([rgba[0], rgba[1], rgba[2]]);
                            f64::from(rgb[i])
                        } else {
                            f64::from(rgba[3])
                        }
                    }
                    DitherPalette(swatch, i) => {
                        let rgb = convert(DITHER_PALETTE_COLORS[dither_palette_idx][swatch]);
                        f64::from(rgb[i])
                    }
                    Margin(name) => match p(name).or_else(|| p("margin")) {
                        Some(Param::Number(v)) => *v,
                        _ => 0.0,
                    },
                    HalftoneSize => match p("size") {
                        Some(Param::Number(v)) => *v,
                        _ => match p("spacing") {
                            Some(Param::Number(sp)) if sp.is_finite() && *sp > 0.0 => {
                                let cells = (height / *sp).clamp(7.0, 300.0);
                                let norm = ((300.0 - cells) / 293.0).clamp(0.0, 1.0);
                                norm.powf(1.0 / 0.7)
                            }
                            _ => 0.5,
                        },
                    },
                    HalftoneRadius => match p("radius") {
                        Some(Param::Number(v)) => *v,
                        _ => match (p("dotSize"), p("spacing")) {
                            (Some(Param::Number(ds)), Some(Param::Number(sp))) if *sp > 0.0 => {
                                ((*ds / *sp) * 2.0).clamp(0.0, 2.0)
                            }
                            _ => 1.25,
                        },
                    },
                    HalftoneInverted => {
                        let inv = p("inverted").or_else(|| p("invert"));
                        f64::from(u8::from(inv == Some(&Param::Bool(true))))
                    }
                    HalftoneType => {
                        let raw = match p("type").or_else(|| p("dotStyle")) {
                            Some(Param::Text(s)) => s.as_str(),
                            _ => "gooey",
                        };
                        match raw {
                            "classic" => 0.0,
                            "holes" => 2.0,
                            "soft" => 3.0,
                            _ => 1.0,
                        }
                    }
                    AsciiGlyphCount => crate::cube::ascii_glyph_count(&effect.params) as f64,
                    PixelSortDir(axis) => {
                        let dir = match p("direction") {
                            Some(Param::Text(s)) => s.as_str(),
                            _ => "right",
                        };
                        let xy = match dir {
                            "left" => [-1.0, 0.0],
                            "down" => [0.0, 1.0],
                            "up" => [0.0, -1.0],
                            _ => [1.0, 0.0],
                        };
                        xy[axis]
                    }
                    PixelSortOrder => {
                        if matches!(p("order"), Some(Param::Text(s)) if s == "dark") {
                            0.0
                        } else {
                            1.0
                        }
                    }
                    LutSize => f64::from(crate::cube::read_lut_size(&effect.params)),
                    MotionShutterAngle => match p("shutterAngle") {
                        Some(Param::Number(v)) => *v,
                        _ if effect.params.is_empty() => 180.0,
                        _ => 360.0,
                    },
                }) as f32
            })
            .collect(),
    ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataTextureKind {
    Tex2dRgba16F,
    Tex3dRgba16F,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DataTexture {
    pub kind: DataTextureKind,
    pub key: String,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub rgba16f: Vec<u16>,
}

fn build_data_texture(
    kind: DataKind,
    effect: &Effect,
    color: Option<&EffectColorConvert<'_>>,
) -> DataTexture {
    match kind {
        DataKind::Curves => {
            let (key, rgba16f) = crate::cube::build_curves_lut(&effect.params);
            DataTexture {
                kind: DataTextureKind::Tex2dRgba16F,
                key,
                width: crate::cube::CURVES_LUT_WIDTH,
                height: 1,
                depth: 1,
                rgba16f,
            }
        }
        DataKind::GradientMap => {
            let (key, rgba16f) = crate::cube::build_gradient_map_lut_with_color(
                &effect.params,
                color.map(|c| c.cache_key),
                color.map(|c| c.convert_rgb),
            );
            DataTexture {
                kind: DataTextureKind::Tex2dRgba16F,
                key,
                width: 256,
                height: 1,
                depth: 1,
                rgba16f,
            }
        }
        DataKind::Lut3d => {
            let (key, size, rgba16f) = crate::cube::build_inline_lut_3d(&effect.params);
            DataTexture {
                kind: DataTextureKind::Tex3dRgba16F,
                key,
                width: size,
                height: size,
                depth: size,
                rgba16f,
            }
        }
        DataKind::AsciiAtlas => {
            let (key, width, height, rgba16f) = crate::cube::build_ascii_atlas(&effect.params);
            DataTexture {
                kind: DataTextureKind::Tex2dRgba16F,
                key,
                width,
                height,
                depth: 1,
                rgba16f,
            }
        }
        // `passes` turns a layer input into `Pass::Layer` before it reaches here; no texture is built for it.
        DataKind::Layer => DataTexture {
            kind: DataTextureKind::Tex2dRgba16F,
            key: String::new(),
            width: 0,
            height: 0,
            depth: 0,
            rgba16f: Vec::new(),
        },
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pass {
    Single {
        kind: String,
        uniforms: Vec<u8>,
    },
    Batch {
        uniforms: Vec<u8>,
    },
    Data {
        kind: String,
        uniforms: Vec<u8>,
        data: DataTexture,
    },
    Compute {
        kind: String,
        uniforms: Vec<u8>,
    },
    /// An effect that reads another layer of the same composition, `layer_id`, as it appears on the canvas at the
    /// same frame (its transform, masks, effects and styles applied, at full opacity of its own).
    Layer {
        kind: String,
        uniforms: Vec<u8>,
        layer_id: String,
    },
}

pub const MAX_BATCH: usize = 12;
pub const BATCH_UNIFORM_SIZE: usize = 16 + MAX_BATCH * 48;

fn words(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

pub fn passes(effects: &[Effect], width: f64, height: f64, time: f64) -> Option<Vec<Pass>> {
    passes_with_color(effects, width, height, time, None)
}

pub fn passes_with_color(
    effects: &[Effect],
    width: f64,
    height: f64,
    time: f64,
    color: Option<&EffectColorConvert<'_>>,
) -> Option<Vec<Pass>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < effects.len() {
        let d = def(&effects[i].kind)?;
        if d.batch_kind == 0 {
            let u = uniforms_with_color(&effects[i], width, height, time, color)?;
            let uniform_bytes = u.as_deref().map(words).unwrap_or_default();
            if d.compute {
                out.push(Pass::Compute {
                    kind: effects[i].kind.clone(),
                    uniforms: uniform_bytes,
                });
            } else if matches!(d.data, Some(DataKind::Layer)) {
                // No layer chosen yet: the effect leaves the picture as it is.
                if let Some(layer_id) = layer_ref(&effects[i]) {
                    out.push(Pass::Layer {
                        kind: effects[i].kind.clone(),
                        uniforms: uniform_bytes,
                        layer_id: layer_id.to_owned(),
                    });
                }
            } else if let Some(data_kind) = d.data {
                out.push(Pass::Data {
                    kind: effects[i].kind.clone(),
                    uniforms: uniform_bytes,
                    data: build_data_texture(data_kind, &effects[i], color),
                });
            } else {
                out.push(Pass::Single {
                    kind: effects[i].kind.clone(),
                    uniforms: uniform_bytes,
                });
            }
            i += 1;
            continue;
        }
        let start = i;
        while i < effects.len()
            && i - start < MAX_BATCH
            && def(&effects[i].kind).is_some_and(|d| d.batch_kind != 0)
        {
            i += 1;
        }
        let run = &effects[start..i];
        if run.len() == 1 {
            let u = uniforms_with_color(&run[0], width, height, time, color)?;
            out.push(Pass::Single {
                kind: run[0].kind.clone(),
                uniforms: u.as_deref().map(words).unwrap_or_default(),
            });
            continue;
        }
        let mut bytes = vec![0u8; BATCH_UNIFORM_SIZE];
        bytes[0..4].copy_from_slice(&(run.len() as u32).to_le_bytes());
        for (op, e) in run.iter().enumerate() {
            let at = 16 + op * 48;
            bytes[at..at + 4].copy_from_slice(&def(&e.kind)?.batch_kind.to_le_bytes());
            if let Some(values) = uniforms_with_color(e, width, height, time, color)? {
                let taken: Vec<f32> = values.into_iter().take(8).collect();
                let w = words(&taken);
                bytes[at + 16..at + 16 + w.len()].copy_from_slice(&w);
            }
        }
        out.push(Pass::Batch { uniforms: bytes });
    }
    Some(out)
}

/// The other layer a cross-layer effect reads (its `layer` param), when it is one and names a layer.
pub fn layer_ref(effect: &Effect) -> Option<&str> {
    if !matches!(def(&effect.kind)?.data, Some(DataKind::Layer)) {
        return None;
    }
    match effect.params.get(LAYER_PARAM) {
        Some(Param::Text(id)) if !id.is_empty() => Some(id),
        _ => None,
    }
}

/// Returns `true` for effects whose WGSL shader indexes directly into actual canvas
/// texel coordinates (`textureLoad` / `input.position.xy` / compute dimensions) rather
/// than UV-space `1 / width` steps.
pub fn uses_canvas_texels(kind: &str) -> bool {
    matches!(
        kind,
        "gpu-pixel-sort-hq" | "gpu-dither" | "gpu-ascii" | "gpu-fluted-glass"
    )
}

/// Scales pixel-unit parameters of texel-space effects so preview/scaled-export visual
/// density matches full logical resolution while keeping texture coordinates in bounds.
pub fn scale_texel_effect(effect: &Effect, scale: f64) -> Effect {
    if (scale - 1.0).abs() <= 1e-9 || !scale.is_finite() || scale <= 0.0 {
        return effect.clone();
    }
    let mut out = effect.clone();
    match effect.kind.as_str() {
        "gpu-dither" => {
            let base = match effect.params.get("cellSize") {
                Some(Param::Number(v)) => *v,
                _ => 8.0,
            };
            out.params
                .insert("cellSize".into(), Param::Number((base * scale).max(1.0)));
        }
        "gpu-ascii" => {
            let base = match effect.params.get("fontSize") {
                Some(Param::Number(v)) => *v,
                _ => 8.0,
            };
            out.params
                .insert("fontSize".into(), Param::Number((base * scale).max(1.0)));
        }
        "gpu-fluted-glass" => {
            if let Some(Param::Number(base)) = effect.params.get("blur") {
                out.params
                    .insert("blur".into(), Param::Number((base * scale).clamp(0.0, 1.0)));
            }
        }
        _ => {}
    }
    out
}

/// Plans GPU effect passes for a render target of `canvas` pixels representing a `logical`
/// composition size, keeping pixel-unit shaders resolution-independent across preview and export.
pub fn passes_scaled(
    effects: &[Effect],
    canvas: (f64, f64),
    logical: (f64, f64),
    time: f64,
) -> Option<Vec<Pass>> {
    if canvas == logical {
        return passes(effects, canvas.0, canvas.1, time);
    }
    let sx = canvas.0 / logical.0.max(1.0);
    let sy = canvas.1 / logical.1.max(1.0);
    let scale = sx.min(sy);
    let mut out = Vec::new();
    let mut i = 0;
    while i < effects.len() {
        if uses_canvas_texels(&effects[i].kind) {
            let scaled = scale_texel_effect(&effects[i], scale);
            out.extend(passes(&[scaled], canvas.0, canvas.1, time)?);
            i += 1;
        } else {
            let start = i;
            while i < effects.len() && !uses_canvas_texels(&effects[i].kind) {
                i += 1;
            }
            out.extend(passes(&effects[start..i], logical.0, logical.1, time)?);
        }
    }
    Some(out)
}

pub fn all_param_metadata() -> Vec<EffectParamMeta> {
    let mut out = Vec::new();
    let mut push_unique =
        |effect_type: &'static str, param_key: &'static str, kind: PropertyKind| {
            if out
                .iter()
                .any(|m: &EffectParamMeta| m.effect_type == effect_type && m.param_key == param_key)
            {
                return;
            }
            let animatable = matches!(kind, PropertyKind::Scalar)
                && is_animatable_number_param(effect_type, param_key);
            out.push(EffectParamMeta {
                effect_type,
                param_key,
                kind,
                animatable,
            });
        };
    for d in DEFS {
        if let Some(slots) = d.slots {
            for slot in slots {
                match *slot {
                    Num(name, _) | Div(name, _, _) | Margin(name) => {
                        push_unique(d.id, name, PropertyKind::Scalar);
                        if matches!(slot, Margin(_)) {
                            push_unique(d.id, "margin", PropertyKind::Scalar);
                        }
                    }
                    Truthy(name) | NotFalse(name) | IsTrue(name) => {
                        push_unique(d.id, name, PropertyKind::Bool);
                    }
                    IsEq(name, _) | Mapped(name, _, _) => {
                        push_unique(d.id, name, PropertyKind::Enum);
                    }
                    HexRgba(name, _, _) => {
                        push_unique(d.id, name, PropertyKind::ColorRgba);
                    }
                    Key(_) => push_unique(d.id, "keyColor", PropertyKind::Enum),
                    HalftoneSize => {
                        push_unique(d.id, "size", PropertyKind::Scalar);
                        push_unique(d.id, "spacing", PropertyKind::Scalar);
                    }
                    HalftoneRadius => {
                        push_unique(d.id, "radius", PropertyKind::Scalar);
                        push_unique(d.id, "dotSize", PropertyKind::Scalar);
                    }
                    HalftoneInverted => {
                        push_unique(d.id, "inverted", PropertyKind::Bool);
                        push_unique(d.id, "invert", PropertyKind::Bool);
                    }
                    HalftoneType => {
                        push_unique(d.id, "type", PropertyKind::Enum);
                        push_unique(d.id, "dotStyle", PropertyKind::Enum);
                    }
                    PixelSortDir(_) => push_unique(d.id, "direction", PropertyKind::Enum),
                    PixelSortOrder => push_unique(d.id, "order", PropertyKind::Enum),
                    MotionShutterAngle => push_unique(d.id, "shutterAngle", PropertyKind::Scalar),
                    VhsTime => push_unique(d.id, "speed", PropertyKind::Scalar),
                    Const(_)
                    | Width
                    | Height
                    | Aspect
                    | Time
                    | Zero
                    | AsciiGlyphCount
                    | LutSize
                    | DitherPalette(_, _) => {}
                }
            }
        }
        if let Some(data) = d.data {
            match data {
                DataKind::Curves => push_unique(d.id, "curves", PropertyKind::Enum),
                DataKind::GradientMap => push_unique(d.id, "stops", PropertyKind::Enum),
                DataKind::Lut3d => push_unique(d.id, "cube", PropertyKind::Enum),
                DataKind::AsciiAtlas => push_unique(d.id, "font", PropertyKind::Enum),
                DataKind::Layer => push_unique(d.id, LAYER_PARAM, PropertyKind::Enum),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_f32s(bytes: &[u8]) -> Vec<f32> {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| f32::from_le_bytes(c))
            .collect()
    }

    #[test]
    fn play2_passes_scaled_keeps_logical_for_uv_and_canvas_for_texel_shaders() {
        let mut blur_params = BTreeMap::new();
        blur_params.insert("radius".into(), Param::Number(24.0));
        let mut dither_params = BTreeMap::new();
        dither_params.insert("cellSize".into(), Param::Number(8.0));
        let fx = vec![
            Effect {
                id: "b".into(),
                kind: "gpu-gaussian-blur".into(),
                params: blur_params,
            },
            Effect {
                id: "d".into(),
                kind: "gpu-dither".into(),
                params: dither_params,
            },
            Effect {
                id: "s".into(),
                kind: "gpu-pixel-sort-hq".into(),
                params: BTreeMap::new(),
            },
        ];
        let ps = passes_scaled(&fx, (960.0, 540.0), (1920.0, 1080.0), 0.0).unwrap();
        assert_eq!(ps.len(), 3);
        let Pass::Single { uniforms: bu, .. } = &ps[0] else {
            panic!("blur pass");
        };
        let bf = read_f32s(bu);
        assert_eq!((bf[0], bf[1], bf[2]), (24.0, 1920.0, 1080.0));

        let Pass::Single { uniforms: du, .. } = &ps[1] else {
            panic!("dither pass");
        };
        let df = read_f32s(du);
        assert_eq!((df[0], df[3], df[4]), (4.0, 960.0, 540.0));

        let Pass::Compute { uniforms: su, .. } = &ps[2] else {
            panic!("sort pass");
        };
        let sf = read_f32s(su);
        assert_eq!((sf[4], sf[5]), (960.0, 540.0));
    }

    #[test]
    fn passes_with_color_converts_all_effect_colours_and_keeps_alpha() {
        let double_rgb = |rgb: [f32; 3]| [rgb[0] * 0.5, rgb[1] * 0.25, rgb[2] * 0.75];
        let conv = EffectColorConvert {
            cache_key: "test-aces",
            convert_rgb: &double_rgb,
        };
        type EffectColorCase<'a> = (&'a str, &'a [(&'a str, Param)], usize, Option<usize>);
        let cases: &[EffectColorCase<'_>] = &[
            (
                "gpu-sky",
                &[("skyColor", Param::Text("#804020".into()))],
                0,
                None,
            ),
            (
                "gpu-fluted-glass",
                &[("colorBack", Param::Text("#80402080".into()))],
                0,
                Some(3),
            ),
            (
                "gpu-glass-mosaic",
                &[("colorShadow", Param::Text("#80402080".into()))],
                0,
                Some(3),
            ),
            (
                "gpu-ripple-glass",
                &[("colorShadow", Param::Text("#80402080".into()))],
                0,
                Some(3),
            ),
            (
                "gpu-halftone",
                &[("colorFront", Param::Text("#80402080".into()))],
                0,
                Some(3),
            ),
            (
                "gpu-ink",
                &[("inkColor", Param::Text("#804020".into()))],
                8,
                None,
            ),
            (
                "gpu-trigger-wave",
                &[("glowColor", Param::Text("#80402080".into()))],
                12,
                Some(15),
            ),
            (
                "gpu-dither",
                &[("palette", Param::Text("sepia".into()))],
                12,
                None,
            ),
            (
                "gpu-ascii",
                &[("textColor", Param::Text("#80402080".into()))],
                16,
                Some(19),
            ),
            (
                "gpu-chroma-key",
                &[("keyColor", Param::Text("green".into()))],
                0,
                None,
            ),
        ];
        for (kind, entries, rgb_off, alpha_off) in cases {
            let mut params = BTreeMap::new();
            for (k, v) in *entries {
                params.insert((*k).to_owned(), v.clone());
            }
            let fx = Effect {
                id: "fx".into(),
                kind: (*kind).to_owned(),
                params,
            };
            let plain = uniforms(&fx, 100.0, 100.0, 0.0).unwrap().unwrap();
            let converted = uniforms_with_color(&fx, 100.0, 100.0, 0.0, Some(&conv))
                .unwrap()
                .unwrap();
            let want = double_rgb([plain[*rgb_off], plain[*rgb_off + 1], plain[*rgb_off + 2]]);
            for c in 0..3 {
                assert!(
                    (converted[*rgb_off + c] - want[c]).abs() < 1e-6,
                    "{kind} channel {c}: got {}, want {}",
                    converted[*rgb_off + c],
                    want[c]
                );
            }
            if let Some(a) = alpha_off {
                assert_eq!(converted[*a], plain[*a], "{kind} alpha must stay untouched");
            }
        }

        // Gradient map LUT stops are converted and its cache key carries the colour tag.
        let mut grad_params = BTreeMap::new();
        grad_params.insert("preset".into(), Param::Text("custom".into()));
        grad_params.insert("customStops".into(), Param::Text("#804020,#804020".into()));
        let grad = Effect {
            id: "g".into(),
            kind: "gpu-gradient-map".into(),
            params: grad_params,
        };
        let plain_pass = passes(std::slice::from_ref(&grad), 100.0, 100.0, 0.0).unwrap();
        let managed_pass =
            passes_with_color(std::slice::from_ref(&grad), 100.0, 100.0, 0.0, Some(&conv)).unwrap();
        let (Pass::Data { data: pd, .. }, Pass::Data { data: md, .. }) =
            (&plain_pass[0], &managed_pass[0])
        else {
            panic!("expected gradient map data pass");
        };
        assert_ne!(pd.key, md.key);
        assert!(md.key.ends_with("@cm:test-aces"));
        assert_ne!(pd.rgba16f, md.rgba16f);
    }
}
