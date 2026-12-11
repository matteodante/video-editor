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
    pub enabled: bool,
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
        return effects.iter().filter(|e| e.enabled).cloned().collect();
    };
    effects
        .iter()
        .filter(|effect| effect.enabled)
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
    ChromaSoftness,
    ChromaMatteClip,
    ChromaEdgeAndView,
    KeyerViewMode,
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
    AsciiGlyphCount, Aspect, ChromaEdgeAndView, ChromaMatteClip, ChromaSoftness, Const,
    DitherPalette, Div, HalftoneInverted, HalftoneRadius, HalftoneSize, HalftoneType, Height,
    HexRgba, IsEq, IsTrue, Key, KeyerViewMode, LutSize, Mapped, Margin, MotionShutterAngle,
    NotFalse, Num, PixelSortDir, PixelSortOrder, Time, Truthy, VhsTime, Width, Zero,
};

#[derive(Clone, Copy)]
enum DataKind {
    Curves,
    HueCurves,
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
    Def {
        id: "gpu-hue-curves",
        batch_kind: 0,
        slots: Some(&[Num("strength", 1.0), Zero, Zero, Zero]),
        data: Some(DataKind::HueCurves),
        compute: false,
    },
    simple(
        "gpu-color-match",
        0,
        Some(&[
            Num("slopeR", 1.0),
            Num("slopeG", 1.0),
            Num("slopeB", 1.0),
            Num("saturation", 1.0),
            Num("offsetR", 0.0),
            Num("offsetG", 0.0),
            Num("offsetB", 0.0),
            Num("lift", 0.0),
            Num("powerR", 1.0),
            Num("powerG", 1.0),
            Num("powerB", 1.0),
            Num("gamma", 1.0),
            Num("gain", 1.0),
            Num("strength", 1.0),
            Zero,
            Zero,
        ]),
    ),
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
            ChromaSoftness,
            Num("spillSuppression", 0.5),
            ChromaMatteClip,
            ChromaEdgeAndView,
        ]),
    ),
    simple(
        "gpu-luma-key",
        0,
        Some(&[
            Num("thresholdLow", 0.1),
            Num("thresholdHigh", 0.4),
            Num("softness", 0.1),
            Truthy("invert"),
            Num("clipBlack", 0.0),
            Num("clipWhite", 1.0),
            Num("edgeChoke", 0.0),
            KeyerViewMode,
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
    "gpu-hue-curves",
    "gpu-color-match",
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
    "gpu-luma-key",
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

/// Parses keyer inspection view mode (`0 = final`, `1 = screenMatte`, `2 = status`).
pub fn parse_keyer_view_mode(param: Option<&Param>) -> u32 {
    match param {
        Some(Param::Text(s)) => match s.as_str() {
            "screenMatte" | "screen_matte" | "matte" => 1,
            "status" => 2,
            _ => 0,
        },
        Some(Param::Number(n)) if n.is_finite() => (n.round() as i64).clamp(0, 2) as u32,
        _ => 0,
    }
}

/// Packs `clipBlack` (`0..=1`, default `0.0`) and `clipWhite` (`0..=1`, default `1.0`) into an
/// exact 24-bit integer stored in `f32` (`0.0f32` at defaults for backward-compatible 32-byte
/// `gpu-chroma-key` uniforms).
pub fn pack_chroma_key_matte_clip(clip_black: f64, clip_white: f64) -> f32 {
    let cb = if clip_black.is_finite() {
        clip_black.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cw = if clip_white.is_finite() {
        clip_white.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let cb_q = (cb * 4095.0).round() as u32 & 4095;
    let cw_inv_q = ((1.0 - cw) * 4095.0).round() as u32 & 4095;
    (cb_q | (cw_inv_q << 12)) as f32
}

/// Packs `edgeChoke` (`-1..=1`, default `0.0`) and `viewMode` (`0..=2`, default `0`) into an
/// exact integer stored in `f32` (`0.0f32` at defaults for backward-compatible 32-byte
/// `gpu-chroma-key` uniforms).
pub fn pack_chroma_key_edge_and_view(edge_choke: f64, view_mode: u32) -> f32 {
    let choke = if edge_choke.is_finite() {
        edge_choke.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let mag = (choke.abs() * 4095.0).round() as u32 & 4095;
    let neg = u32::from(choke < 0.0 && mag > 0);
    let vm = view_mode.min(2) & 3;
    (vm | (neg << 2) | (mag << 3)) as f32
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
                    ChromaSoftness => match p("screenSoftness").or_else(|| p("softness")) {
                        Some(Param::Number(v)) => *v,
                        _ => 0.1,
                    },
                    ChromaMatteClip => {
                        let clip_black = match p("clipBlack") {
                            Some(Param::Number(v)) => *v,
                            _ => 0.0,
                        };
                        let clip_white = match p("clipWhite") {
                            Some(Param::Number(v)) => *v,
                            _ => 1.0,
                        };
                        f64::from(pack_chroma_key_matte_clip(clip_black, clip_white))
                    }
                    ChromaEdgeAndView => {
                        let edge_choke = match p("edgeChoke") {
                            Some(Param::Number(v)) => *v,
                            _ => 0.0,
                        };
                        let view_mode = parse_keyer_view_mode(p("viewMode"));
                        f64::from(pack_chroma_key_edge_and_view(edge_choke, view_mode))
                    }
                    KeyerViewMode => f64::from(parse_keyer_view_mode(p("viewMode"))),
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
        DataKind::HueCurves => {
            let (key, rgba16f) = build_hue_curves_lut(&effect.params);
            DataTexture {
                kind: DataTextureKind::Tex2dRgba16F,
                key,
                width: HUE_CURVES_LUT_WIDTH,
                height: HUE_CURVES_LUT_HEIGHT,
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
    let active: Vec<&Effect> = effects.iter().filter(|e| e.enabled).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < active.len() {
        let d = def(&active[i].kind)?;
        if d.batch_kind == 0 {
            let u = uniforms_with_color(active[i], width, height, time, color)?;
            let uniform_bytes = u.as_deref().map(words).unwrap_or_default();
            if d.compute {
                out.push(Pass::Compute {
                    kind: active[i].kind.clone(),
                    uniforms: uniform_bytes,
                });
            } else if matches!(d.data, Some(DataKind::Layer)) {
                // No layer chosen yet: the effect leaves the picture as it is.
                if let Some(layer_id) = layer_ref(active[i]) {
                    out.push(Pass::Layer {
                        kind: active[i].kind.clone(),
                        uniforms: uniform_bytes,
                        layer_id: layer_id.to_owned(),
                    });
                }
            } else if let Some(data_kind) = d.data {
                out.push(Pass::Data {
                    kind: active[i].kind.clone(),
                    uniforms: uniform_bytes,
                    data: build_data_texture(data_kind, active[i], color),
                });
            } else {
                out.push(Pass::Single {
                    kind: active[i].kind.clone(),
                    uniforms: uniform_bytes,
                });
            }
            i += 1;
            continue;
        }
        let start = i;
        while i < active.len()
            && i - start < MAX_BATCH
            && def(&active[i].kind).is_some_and(|d| d.batch_kind != 0)
        {
            i += 1;
        }
        let run = &active[start..i];
        if run.len() == 1 {
            let u = uniforms_with_color(run[0], width, height, time, color)?;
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
    if !effect.enabled {
        return None;
    }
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

type WarpParamSpec = (&'static str, PropertyKind, bool);

const WARP_EFFECT_PARAMS: &[(&str, &[WarpParamSpec])] = &[
    (
        "gpu-puppet",
        &[
            ("pins", PropertyKind::Text, false),
            ("mesh", PropertyKind::Text, false),
            ("density", PropertyKind::Scalar, false),
            ("iterations", PropertyKind::Scalar, false),
            ("opacity", PropertyKind::Scalar, true),
        ],
    ),
    (
        "gpu-puppet-pin",
        &[
            ("pins", PropertyKind::Text, false),
            ("mesh", PropertyKind::Text, false),
            ("density", PropertyKind::Scalar, false),
            ("iterations", PropertyKind::Scalar, false),
            ("opacity", PropertyKind::Scalar, true),
        ],
    ),
    (
        "gpu-mesh-warp",
        &[
            ("grid", PropertyKind::Text, false),
            ("rows", PropertyKind::Scalar, false),
            ("cols", PropertyKind::Scalar, false),
            ("subdivisions", PropertyKind::Scalar, false),
            ("opacity", PropertyKind::Scalar, true),
        ],
    ),
    (
        "gpu-bezier-warp",
        &[
            ("spec", PropertyKind::Text, false),
            ("points", PropertyKind::Text, false),
            ("topLeftX", PropertyKind::Scalar, true),
            ("topLeftY", PropertyKind::Scalar, true),
            ("topRightX", PropertyKind::Scalar, true),
            ("topRightY", PropertyKind::Scalar, true),
            ("bottomRightX", PropertyKind::Scalar, true),
            ("bottomRightY", PropertyKind::Scalar, true),
            ("bottomLeftX", PropertyKind::Scalar, true),
            ("bottomLeftY", PropertyKind::Scalar, true),
            ("subdivisions", PropertyKind::Scalar, false),
            ("opacity", PropertyKind::Scalar, true),
        ],
    ),
    (
        "gpu-liquify",
        &[
            ("spec", PropertyKind::Text, false),
            ("strokes", PropertyKind::Text, false),
            ("gridWidth", PropertyKind::Scalar, false),
            ("gridHeight", PropertyKind::Scalar, false),
            ("distortionScale", PropertyKind::Scalar, true),
            ("distortionPct", PropertyKind::Scalar, true),
            ("filter", PropertyKind::Enum, false),
        ],
    ),
];

pub fn all_effect_ids() -> Vec<&'static str> {
    DEFS.iter()
        .map(|d| d.id)
        .chain(WARP_EFFECT_PARAMS.iter().map(|(id, _)| *id))
        .collect()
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
                    ChromaSoftness => {
                        push_unique(d.id, "softness", PropertyKind::Scalar);
                        push_unique(d.id, "screenSoftness", PropertyKind::Scalar);
                    }
                    ChromaMatteClip => {
                        push_unique(d.id, "clipBlack", PropertyKind::Scalar);
                        push_unique(d.id, "clipWhite", PropertyKind::Scalar);
                    }
                    ChromaEdgeAndView => {
                        push_unique(d.id, "edgeChoke", PropertyKind::Scalar);
                        push_unique(d.id, "viewMode", PropertyKind::Enum);
                    }
                    KeyerViewMode => push_unique(d.id, "viewMode", PropertyKind::Enum),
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
                DataKind::Curves => {
                    for key in ["masterPoints", "redPoints", "greenPoints", "bluePoints"] {
                        push_unique(d.id, key, PropertyKind::Text);
                    }
                    for key in [
                        "shadows",
                        "midtones",
                        "highlights",
                        "contrast",
                        "red",
                        "green",
                        "blue",
                    ] {
                        push_unique(d.id, key, PropertyKind::Scalar);
                    }
                }
                DataKind::HueCurves => {
                    push_unique(d.id, "hueVsSatPoints", PropertyKind::Enum);
                    push_unique(d.id, "hueVsHuePoints", PropertyKind::Enum);
                    push_unique(d.id, "hueVsLumaPoints", PropertyKind::Enum);
                    push_unique(d.id, "lumaVsSatPoints", PropertyKind::Enum);
                    push_unique(d.id, "satVsSatPoints", PropertyKind::Enum);
                }
                DataKind::GradientMap => {
                    push_unique(d.id, "preset", PropertyKind::Enum);
                    push_unique(d.id, "customStops", PropertyKind::Text);
                }
                DataKind::Lut3d => {
                    push_unique(d.id, "lutSize", PropertyKind::Scalar);
                    push_unique(d.id, "lutData", PropertyKind::Text);
                }
                DataKind::AsciiAtlas => push_unique(d.id, "customChars", PropertyKind::Text),
                DataKind::Layer => push_unique(d.id, LAYER_PARAM, PropertyKind::Enum),
            }
        }
    }
    for (effect_type, params) in WARP_EFFECT_PARAMS {
        for &(param_key, kind, animatable) in *params {
            if !out
                .iter()
                .any(|m| m.effect_type == *effect_type && m.param_key == param_key)
            {
                out.push(EffectParamMeta {
                    effect_type,
                    param_key,
                    kind,
                    animatable,
                });
            }
        }
    }
    out
}

pub const HUE_CURVES_LUT_WIDTH: u32 = 257;
pub const HUE_CURVES_LUT_HEIGHT: u32 = 2;
const HUE_CURVES_MAX_POINTS: usize = 24;
const HUE_CURVES_MIN_GAP: f64 = 0.015;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HueCurvePoint {
    pub x: f64,
    pub y: f64,
}

fn sanitize_hue_curve_points(points: Vec<HueCurvePoint>, periodic: bool) -> Vec<HueCurvePoint> {
    let mut cleaned: Vec<HueCurvePoint> = points
        .into_iter()
        .filter(|p| p.x.is_finite() && p.y.is_finite())
        .map(|p| {
            let x = if periodic {
                let wrapped = p.x.rem_euclid(1.0);
                if wrapped >= 1.0 - 1.0e-6 {
                    0.0
                } else {
                    wrapped
                }
            } else {
                p.x.clamp(0.0, 1.0)
            };
            HueCurvePoint {
                x,
                y: p.y.clamp(0.0, 1.0),
            }
        })
        .collect();
    cleaned.sort_by(|a, b| a.x.total_cmp(&b.x));
    cleaned.truncate(HUE_CURVES_MAX_POINTS);

    let mut result: Vec<HueCurvePoint> = Vec::with_capacity(cleaned.len());
    for pt in cleaned {
        if result
            .last()
            .is_some_and(|prev| (pt.x - prev.x).abs() < HUE_CURVES_MIN_GAP)
        {
            continue;
        }
        result.push(pt);
    }
    if periodic
        && result.len() >= 2
        && let (Some(first), Some(last)) = (result.first(), result.last())
        && (first.x + 1.0 - last.x) < HUE_CURVES_MIN_GAP
    {
        result.pop();
    }
    result
}

pub fn parse_hue_curve_points(raw: &str, periodic: bool) -> Vec<HueCurvePoint> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    let Ok(pairs) = serde_json::from_str::<Vec<[f64; 2]>>(raw) else {
        return Vec::new();
    };
    let pts: Vec<HueCurvePoint> = pairs
        .into_iter()
        .map(|[x, y]| HueCurvePoint { x, y })
        .collect();
    sanitize_hue_curve_points(pts, periodic)
}

/// Evaluates a smooth periodic Fritsch-Carlson monotone cubic Hermite spline over hue `h in [0, 1)`.
/// Neutral output is `0.5`. Wraps seamlessly across the red boundary (`0.0 == 1.0`).
pub fn evaluate_periodic_hue_curve(raw_points: &[HueCurvePoint], h: f64) -> f64 {
    let pts = sanitize_hue_curve_points(raw_points.to_vec(), true);
    let n = pts.len();
    if n == 0 {
        return 0.5;
    }
    if n == 1 {
        return pts[0].y.clamp(0.0, 1.0);
    }

    let mut dx = vec![0.0; n];
    let mut slopes = vec![0.0; n];
    for i in 0..n {
        let next = (i + 1) % n;
        let width = if next > i {
            pts[next].x - pts[i].x
        } else {
            (pts[0].x + 1.0) - pts[i].x
        }
        .max(1.0e-6);
        dx[i] = width;
        slopes[i] = (pts[next].y - pts[i].y) / width;
    }

    let mut tangents = vec![0.0; n];
    for i in 0..n {
        let prev = slopes[(i + n - 1) % n];
        let next = slopes[i];
        tangents[i] = if prev * next <= 0.0 {
            0.0
        } else {
            0.5 * (prev + next)
        };
    }

    for i in 0..n {
        let next = (i + 1) % n;
        let s = slopes[i];
        if s.abs() < 1.0e-9 {
            tangents[i] = 0.0;
            tangents[next] = 0.0;
            continue;
        }
        let a = tangents[i] / s;
        let b = tangents[next] / s;
        let mag2 = a * a + b * b;
        if mag2 > 9.0 {
            let scale = 3.0 / mag2.sqrt();
            tangents[i] = scale * a * s;
            tangents[next] = scale * b * s;
        }
    }

    let wrapped = h.rem_euclid(1.0);
    let (seg, dist) = if wrapped < pts[0].x || wrapped >= pts[n - 1].x {
        let d = if wrapped < pts[0].x {
            (wrapped + 1.0) - pts[n - 1].x
        } else {
            wrapped - pts[n - 1].x
        };
        (n - 1, d)
    } else {
        let mut found = 0;
        for i in 0..n - 1 {
            if wrapped >= pts[i].x && wrapped <= pts[i + 1].x {
                found = i;
                break;
            }
        }
        (found, wrapped - pts[found].x)
    };

    let next = (seg + 1) % n;
    let width = dx[seg];
    let t = (dist / width).clamp(0.0, 1.0);
    let t2 = t * t;
    let t3 = t2 * t;
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    let y = h00 * pts[seg].y
        + h10 * width * tangents[seg]
        + h01 * pts[next].y
        + h11 * width * tangents[next];
    y.clamp(0.0, 1.0)
}

/// Evaluates a smooth clamped Fritsch-Carlson monotone cubic Hermite spline over `x in [0, 1]`.
/// Neutral output is `0.5`. Flat-extends endpoints when they do not lie on `0.0` or `1.0`.
pub fn evaluate_clamped_vector_curve(raw_points: &[HueCurvePoint], x: f64) -> f64 {
    let mut pts = sanitize_hue_curve_points(raw_points.to_vec(), false);
    if pts.is_empty() {
        return 0.5;
    }
    if pts.len() == 1 {
        return pts[0].y.clamp(0.0, 1.0);
    }
    if pts[0].x > 1.0e-4 {
        let y0 = pts[0].y;
        pts.insert(0, HueCurvePoint { x: 0.0, y: y0 });
    } else {
        pts[0].x = 0.0;
    }
    if let Some(last) = pts.last().copied() {
        if last.x < 1.0 - 1.0e-4 {
            pts.push(HueCurvePoint { x: 1.0, y: last.y });
        } else if let Some(last_mut) = pts.last_mut() {
            last_mut.x = 1.0;
        }
    }

    let input = x.clamp(0.0, 1.0);
    let n = pts.len();
    let seg_count = n - 1;
    let mut slopes = vec![0.0; seg_count];
    for i in 0..seg_count {
        let w = (pts[i + 1].x - pts[i].x).max(1.0e-6);
        slopes[i] = (pts[i + 1].y - pts[i].y) / w;
    }
    let mut tangents = vec![0.0; n];
    tangents[0] = slopes[0];
    tangents[n - 1] = slopes[seg_count - 1];
    for i in 1..n - 1 {
        let prev = slopes[i - 1];
        let next = slopes[i];
        tangents[i] = if prev * next <= 0.0 {
            0.0
        } else {
            0.5 * (prev + next)
        };
    }
    for i in 0..seg_count {
        let s = slopes[i];
        if s.abs() < 1.0e-9 {
            tangents[i] = 0.0;
            tangents[i + 1] = 0.0;
            continue;
        }
        let a = tangents[i] / s;
        let b = tangents[i + 1] / s;
        let mag2 = a * a + b * b;
        if mag2 > 9.0 {
            let scale = 3.0 / mag2.sqrt();
            tangents[i] = scale * a * s;
            tangents[i + 1] = scale * b * s;
        }
    }

    let mut seg = seg_count - 1;
    for i in 0..seg_count {
        if input >= pts[i].x && input <= pts[i + 1].x {
            seg = i;
            break;
        }
    }
    let left = pts[seg];
    let right = pts[seg + 1];
    let width = (right.x - left.x).max(1.0e-6);
    let t = ((input - left.x) / width).clamp(0.0, 1.0);
    let t2 = t * t;
    let t3 = t2 * t;
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    let y = h00 * left.y
        + h10 * width * tangents[seg]
        + h01 * right.y
        + h11 * width * tangents[seg + 1];
    y.clamp(0.0, 1.0)
}

fn read_hue_curve_param(
    params: &BTreeMap<String, Param>,
    key: &str,
    periodic: bool,
) -> Vec<HueCurvePoint> {
    match params.get(key) {
        Some(Param::Text(raw)) => parse_hue_curve_points(raw, periodic),
        _ => Vec::new(),
    }
}

/// Bakes all five vector curves into a `257 x 2` `Rgba16Float` LUT storing signed deltas
/// `y - 0.5 in [-0.5, 0.5]` (maximizing half-float precision near neutral `0.0`):
/// - Row 0 (`y = 0`): periodic hue domain `i / 256.0` for `i = 0..=256` (texel 256 duplicates texel 0
///   so hardware linear sampling wraps seamlessly across red `0/1`) -> `(hueVsSat, hueVsHue, hueVsLuma, 1.0)`
/// - Row 1 (`y = 1`): clamped `[0, 1]` domain `i / 256.0` for `i = 0..=256` -> `(lumaVsSat, satVsSat, 0.0, 1.0)`
pub fn build_hue_curves_lut(params: &BTreeMap<String, Param>) -> (String, Vec<u16>) {
    let hue_vs_sat = read_hue_curve_param(params, "hueVsSatPoints", true);
    let hue_vs_hue = read_hue_curve_param(params, "hueVsHuePoints", true);
    let hue_vs_luma = read_hue_curve_param(params, "hueVsLumaPoints", true);
    let luma_vs_sat = read_hue_curve_param(params, "lumaVsSatPoints", false);
    let sat_vs_sat = read_hue_curve_param(params, "satVsSatPoints", false);

    let mut key = String::from("hue-curves:");
    for (tag, pts) in [
        ("hs", &hue_vs_sat),
        ("hh", &hue_vs_hue),
        ("hl", &hue_vs_luma),
        ("ls", &luma_vs_sat),
        ("ss", &sat_vs_sat),
    ] {
        key.push_str(tag);
        key.push(':');
        for p in pts {
            key.push_str(&format!("{:.4},{:.4};", p.x, p.y));
        }
    }

    let w = HUE_CURVES_LUT_WIDTH as usize;
    let steps = f64::from(HUE_CURVES_LUT_WIDTH - 1);
    let mut out = Vec::with_capacity(w * HUE_CURVES_LUT_HEIGHT as usize * 4);
    for i in 0..HUE_CURVES_LUT_WIDTH {
        let h = if i == HUE_CURVES_LUT_WIDTH - 1 {
            0.0
        } else {
            f64::from(i) / steps
        };
        let r = (evaluate_periodic_hue_curve(&hue_vs_sat, h) - 0.5) as f32;
        let g = (evaluate_periodic_hue_curve(&hue_vs_hue, h) - 0.5) as f32;
        let b = (evaluate_periodic_hue_curve(&hue_vs_luma, h) - 0.5) as f32;
        crate::cube::push_rgba16f(&mut out, r, g, b, 1.0);
    }
    for i in 0..HUE_CURVES_LUT_WIDTH {
        let x = f64::from(i) / steps;
        let r = (evaluate_clamped_vector_curve(&luma_vs_sat, x) - 0.5) as f32;
        let g = (evaluate_clamped_vector_curve(&sat_vs_sat, x) - 0.5) as f32;
        crate::cube::push_rgba16f(&mut out, r, g, 0.0, 1.0);
    }
    (key, out)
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
                enabled: true,
                params: blur_params,
            },
            Effect {
                id: "d".into(),
                kind: "gpu-dither".into(),
                enabled: true,
                params: dither_params,
            },
            Effect {
                id: "s".into(),
                kind: "gpu-pixel-sort-hq".into(),
                enabled: true,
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
                enabled: true,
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
            enabled: true,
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

    #[test]
    fn hue_curves_periodic_spline_wraps_smoothly_across_red() {
        let pts = vec![
            HueCurvePoint { x: 0.05, y: 0.85 },
            HueCurvePoint { x: 0.45, y: 0.5 },
            HueCurvePoint { x: 0.92, y: 0.8 },
        ];
        let left = evaluate_periodic_hue_curve(&pts, 0.999);
        let zero = evaluate_periodic_hue_curve(&pts, 0.0);
        let right = evaluate_periodic_hue_curve(&pts, 0.001);
        assert!((left - zero).abs() < 0.01, "left={left} zero={zero}");
        assert!((right - zero).abs() < 0.01, "right={right} zero={zero}");
        assert!(
            zero > 0.78 && zero < 0.86,
            "unexpected red-wrap value {zero}"
        );
        // Control points are interpolated accurately
        assert!((evaluate_periodic_hue_curve(&pts, 0.05) - 0.85).abs() < 1e-6);
        assert!((evaluate_periodic_hue_curve(&pts, 0.45) - 0.5).abs() < 1e-6);
        assert!((evaluate_periodic_hue_curve(&pts, 0.92) - 0.8).abs() < 1e-6);
    }

    #[test]
    fn hue_curves_and_color_match_register_passes_and_defaults() {
        let hue_fx = Effect {
            id: "hc".into(),
            kind: "gpu-hue-curves".into(),
            enabled: true,
            params: BTreeMap::new(),
        };
        let cm_fx = Effect {
            id: "cm".into(),
            kind: "gpu-color-match".into(),
            enabled: true,
            params: BTreeMap::new(),
        };
        let planned = passes(&[hue_fx, cm_fx], 1920.0, 1080.0, 0.0).unwrap();
        assert_eq!(planned.len(), 2);
        let Pass::Data {
            kind,
            uniforms: hu,
            data,
        } = &planned[0]
        else {
            panic!("expected Data pass for gpu-hue-curves");
        };
        assert_eq!(kind, "gpu-hue-curves");
        assert_eq!(hu.len(), 16);
        assert_eq!(read_f32s(hu)[0], 1.0);
        assert_eq!((data.width, data.height, data.depth), (257, 2, 1));
        assert_eq!(data.rgba16f.len(), 257 * 2 * 4);

        let Pass::Single {
            kind: cm_kind,
            uniforms: cu,
        } = &planned[1]
        else {
            panic!("expected Single pass for gpu-color-match");
        };
        assert_eq!(cm_kind, "gpu-color-match");
        assert_eq!(cu.len(), 64);
        let vals = read_f32s(cu);
        assert_eq!(
            vals,
            vec![
                1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0
            ]
        );
    }

    #[test]
    fn chroma_and_luma_key_defaults_and_upgraded_params_pack_cleanly() {
        // Legacy chroma-key defaults must produce exact 8-float zero-padded tail for 0.1.11 parity.
        let legacy_chroma = Effect {
            id: "ck0".into(),
            kind: "gpu-chroma-key".into(),
            enabled: true,
            params: BTreeMap::new(),
        };
        let u_legacy = uniforms(&legacy_chroma, 1920.0, 1080.0, 0.0)
            .unwrap()
            .unwrap();
        assert_eq!(u_legacy, vec![0.0, 1.0, 0.0, 0.2, 0.1, 0.5, 0.0, 0.0]);

        // Upgraded chroma-key parameters pack deterministically without expanding uniform size.
        let mut ck_params = BTreeMap::new();
        ck_params.insert("keyColor".into(), Param::Text("green".into()));
        ck_params.insert("tolerance".into(), Param::Number(0.25));
        ck_params.insert("screenSoftness".into(), Param::Number(0.15));
        ck_params.insert("spillSuppression".into(), Param::Number(0.8));
        ck_params.insert("clipBlack".into(), Param::Number(0.1));
        ck_params.insert("clipWhite".into(), Param::Number(0.9));
        ck_params.insert("edgeChoke".into(), Param::Number(0.5));
        ck_params.insert("viewMode".into(), Param::Text("status".into()));
        let upgraded = Effect {
            id: "ck1".into(),
            kind: "gpu-chroma-key".into(),
            enabled: true,
            params: ck_params,
        };
        let u_up = uniforms(&upgraded, 1920.0, 1080.0, 0.0).unwrap().unwrap();
        assert_eq!(u_up.len(), 8);
        assert!((u_up[4] - 0.15).abs() < 1e-6);
        assert_eq!(u_up[6], pack_chroma_key_matte_clip(0.1, 0.9));
        assert_eq!(u_up[7], pack_chroma_key_edge_and_view(0.5, 2));

        // Luma-key defaults and custom viewMode/invert packing.
        let luma_default = Effect {
            id: "lk0".into(),
            kind: "gpu-luma-key".into(),
            enabled: true,
            params: BTreeMap::new(),
        };
        let u_lk = uniforms(&luma_default, 1920.0, 1080.0, 0.0)
            .unwrap()
            .unwrap();
        assert_eq!(u_lk, vec![0.1, 0.4, 0.1, 0.0, 0.0, 1.0, 0.0, 0.0]);

        let mut lk_params = BTreeMap::new();
        lk_params.insert("thresholdLow".into(), Param::Number(0.2));
        lk_params.insert("thresholdHigh".into(), Param::Number(0.6));
        lk_params.insert("softness".into(), Param::Number(0.05));
        lk_params.insert("invert".into(), Param::Bool(true));
        lk_params.insert("viewMode".into(), Param::Text("screenMatte".into()));
        let luma_custom = Effect {
            id: "lk1".into(),
            kind: "gpu-luma-key".into(),
            enabled: true,
            params: lk_params,
        };
        let u_lk_custom = uniforms(&luma_custom, 1920.0, 1080.0, 0.0)
            .unwrap()
            .unwrap();
        assert_eq!(u_lk_custom, vec![0.2, 0.6, 0.05, 1.0, 0.0, 1.0, 0.0, 1.0]);

        // Metadata exposes all upgraded chroma and luma keyer parameters.
        let meta = all_param_metadata();
        for (fx, key) in [
            ("gpu-chroma-key", "clipBlack"),
            ("gpu-chroma-key", "clipWhite"),
            ("gpu-chroma-key", "screenSoftness"),
            ("gpu-chroma-key", "edgeChoke"),
            ("gpu-chroma-key", "viewMode"),
            ("gpu-luma-key", "thresholdLow"),
            ("gpu-luma-key", "thresholdHigh"),
            ("gpu-luma-key", "softness"),
            ("gpu-luma-key", "invert"),
            ("gpu-luma-key", "viewMode"),
        ] {
            assert!(
                meta.iter()
                    .any(|m| m.effect_type == fx && m.param_key == key),
                "missing param metadata {fx}.{key}"
            );
        }
    }
}
