#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataBinding {
    D2,
    D3,
    /// Another layer drawn on the effect's canvas, read texel for texel (it may be a non-filterable format).
    Layer,
}

pub struct EffectShader {
    pub id: &'static str,
    pub source: &'static str,
    pub entry: &'static str,
    pub uniform_size: u64,
    pub data: Option<DataBinding>,
    pub compute: bool,
}

const fn simple(
    id: &'static str,
    source: &'static str,
    entry: &'static str,
    uniform_size: u64,
) -> EffectShader {
    EffectShader {
        id,
        source,
        entry,
        uniform_size,
        data: None,
        compute: false,
    }
}

const fn data_fx(
    id: &'static str,
    source: &'static str,
    entry: &'static str,
    uniform_size: u64,
    data: DataBinding,
) -> EffectShader {
    EffectShader {
        id,
        source,
        entry,
        uniform_size,
        data: Some(data),
        compute: false,
    }
}

const fn compute_fx(
    id: &'static str,
    source: &'static str,
    entry: &'static str,
    uniform_size: u64,
) -> EffectShader {
    EffectShader {
        id,
        source,
        entry,
        uniform_size,
        data: None,
        compute: true,
    }
}

const fn layer_fx(
    id: &'static str,
    source: &'static str,
    entry: &'static str,
    uniform_size: u64,
) -> EffectShader {
    EffectShader {
        id,
        source,
        entry,
        uniform_size,
        data: Some(DataBinding::Layer),
        compute: false,
    }
}

macro_rules! effect_wgsl {
    ($body:expr) => {
        concat!(
            include_str!("wgsl/prelude_vertex.wgsl"),
            include_str!("wgsl/prelude_common.wgsl"),
            $body,
        )
    };
}

macro_rules! vertex_wgsl {
    ($body:expr) => {
        concat!(include_str!("wgsl/prelude_vertex.wgsl"), $body,)
    };
}

pub const EFFECT_SHADERS: &[EffectShader] = &[
    simple(
        "gpu-brightness",
        effect_wgsl!(include_str!("wgsl/gpu-brightness.wgsl")),
        "brightnessFragment",
        16,
    ),
    simple(
        "gpu-contrast",
        effect_wgsl!(include_str!("wgsl/gpu-contrast.wgsl")),
        "contrastFragment",
        16,
    ),
    simple(
        "gpu-exposure",
        effect_wgsl!(include_str!("wgsl/gpu-exposure.wgsl")),
        "exposureFragment",
        16,
    ),
    simple(
        "gpu-hue-shift",
        effect_wgsl!(include_str!("wgsl/gpu-hue-shift.wgsl")),
        "hueShiftFragment",
        16,
    ),
    simple(
        "gpu-invert",
        effect_wgsl!(include_str!("wgsl/gpu-invert.wgsl")),
        "invertFragment",
        0,
    ),
    simple(
        "gpu-levels",
        effect_wgsl!(include_str!("wgsl/gpu-levels.wgsl")),
        "levelsFragment",
        32,
    ),
    simple(
        "gpu-saturation",
        effect_wgsl!(include_str!("wgsl/gpu-saturation.wgsl")),
        "saturationFragment",
        16,
    ),
    simple(
        "gpu-temperature",
        effect_wgsl!(include_str!("wgsl/gpu-temperature.wgsl")),
        "temperatureFragment",
        16,
    ),
    simple(
        "gpu-grayscale",
        effect_wgsl!(include_str!("wgsl/gpu-grayscale.wgsl")),
        "grayscaleFragment",
        16,
    ),
    simple(
        "gpu-sepia",
        effect_wgsl!(include_str!("wgsl/gpu-sepia.wgsl")),
        "sepiaFragment",
        16,
    ),
    simple(
        "gpu-vibrance",
        effect_wgsl!(include_str!("wgsl/gpu-vibrance.wgsl")),
        "vibranceFragment",
        16,
    ),
    simple(
        "gpu-posterize",
        effect_wgsl!(include_str!("wgsl/gpu-posterize.wgsl")),
        "posterizeFragment",
        16,
    ),
    simple(
        "gpu-threshold",
        effect_wgsl!(include_str!("wgsl/gpu-threshold.wgsl")),
        "thresholdFragment",
        16,
    ),
    data_fx(
        "gpu-curves",
        effect_wgsl!(include_str!("wgsl/gpu-curves.wgsl")),
        "curvesFragment",
        0,
        DataBinding::D2,
    ),
    data_fx(
        "gpu-hue-curves",
        vertex_wgsl!(include_str!("wgsl/gpu-hue-curves.wgsl")),
        "hueCurvesFragment",
        16,
        DataBinding::D2,
    ),
    simple(
        "gpu-color-match",
        vertex_wgsl!(include_str!("wgsl/gpu-color-match.wgsl")),
        "colorMatchFragment",
        64,
    ),
    simple(
        "gpu-color-wheels",
        effect_wgsl!(include_str!("wgsl/gpu-color-wheels.wgsl")),
        "colorWheelsFragment",
        112,
    ),
    simple(
        "gpu-secondary-qualifier",
        effect_wgsl!(include_str!("wgsl/gpu-secondary-qualifier.wgsl")),
        "secondaryQualifierFragment",
        64,
    ),
    simple(
        "gpu-power-window",
        effect_wgsl!(include_str!("wgsl/gpu-power-window.wgsl")),
        "powerWindowFragment",
        64,
    ),
    data_fx(
        "gpu-gradient-map",
        effect_wgsl!(include_str!("wgsl/gpu-gradient-map.wgsl")),
        "gradientMapFragment",
        16,
        DataBinding::D2,
    ),
    data_fx(
        "gpu-lut",
        effect_wgsl!(include_str!("wgsl/gpu-lut.wgsl")),
        "lutFragment",
        16,
        DataBinding::D3,
    ),
    simple(
        "gpu-sky",
        effect_wgsl!(include_str!("wgsl/gpu-sky.wgsl")),
        "skyFragment",
        64,
    ),
    simple(
        "gpu-gaussian-blur",
        vertex_wgsl!(include_str!("wgsl/gpu-gaussian-blur.wgsl")),
        "gaussianBlurH",
        16,
    ),
    simple(
        "gpu-box-blur",
        vertex_wgsl!(include_str!("wgsl/gpu-box-blur.wgsl")),
        "boxBlurH",
        16,
    ),
    simple(
        "gpu-motion-blur",
        effect_wgsl!(include_str!("wgsl/gpu-motion-blur.wgsl")),
        "motionBlurFragment",
        32,
    ),
    simple(
        "gpu-radial-blur",
        effect_wgsl!(include_str!("wgsl/gpu-radial-blur.wgsl")),
        "radialBlurFragment",
        16,
    ),
    simple(
        "gpu-zoom-blur",
        effect_wgsl!(include_str!("wgsl/gpu-zoom-blur.wgsl")),
        "zoomBlurFragment",
        16,
    ),
    simple(
        "gpu-glow",
        vertex_wgsl!(include_str!("wgsl/gpu-glow.wgsl")),
        "glowExtract",
        32,
    ),
    simple(
        "gpu-vignette",
        effect_wgsl!(include_str!("wgsl/gpu-vignette.wgsl")),
        "vignetteFragment",
        16,
    ),
    simple(
        "gpu-sharpen",
        effect_wgsl!(include_str!("wgsl/gpu-sharpen.wgsl")),
        "sharpenFragment",
        16,
    ),
    simple(
        "gpu-edge-detect",
        effect_wgsl!(include_str!("wgsl/gpu-edge-detect.wgsl")),
        "edgeDetectFragment",
        16,
    ),
    simple(
        "gpu-grain",
        effect_wgsl!(include_str!("wgsl/gpu-grain.wgsl")),
        "grainFragment",
        16,
    ),
    simple(
        "gpu-scanlines",
        effect_wgsl!(include_str!("wgsl/gpu-scanlines.wgsl")),
        "scanlinesFragment",
        16,
    ),
    simple(
        "gpu-pixelate",
        effect_wgsl!(include_str!("wgsl/gpu-pixelate.wgsl")),
        "pixelateFragment",
        16,
    ),
    simple(
        "gpu-rgb-split",
        effect_wgsl!(include_str!("wgsl/gpu-rgb-split.wgsl")),
        "rgbSplitFragment",
        16,
    ),
    simple(
        "gpu-twirl",
        effect_wgsl!(include_str!("wgsl/gpu-twirl.wgsl")),
        "twirlFragment",
        16,
    ),
    simple(
        "gpu-wave",
        effect_wgsl!(include_str!("wgsl/gpu-wave.wgsl")),
        "waveFragment",
        16,
    ),
    simple(
        "gpu-bulge",
        effect_wgsl!(include_str!("wgsl/gpu-bulge.wgsl")),
        "bulgeFragment",
        16,
    ),
    simple(
        "gpu-kaleidoscope",
        effect_wgsl!(include_str!("wgsl/gpu-kaleidoscope.wgsl")),
        "kaleidoscopeFragment",
        16,
    ),
    simple(
        "gpu-mirror",
        effect_wgsl!(include_str!("wgsl/gpu-mirror.wgsl")),
        "mirrorFragment",
        16,
    ),
    simple(
        "gpu-chroma-key",
        vertex_wgsl!(include_str!("wgsl/gpu-chroma-key.wgsl")),
        "chromaKeyFragment",
        32,
    ),
    simple(
        "gpu-luma-key",
        vertex_wgsl!(include_str!("wgsl/gpu-luma-key.wgsl")),
        "lumaKeyFragment",
        32,
    ),
    simple(
        "gpu-trigger-wave",
        effect_wgsl!(include_str!("wgsl/gpu-trigger-wave.wgsl")),
        "triggerWaveFragment",
        64,
    ),
    simple(
        "gpu-fluted-glass",
        effect_wgsl!(include_str!("wgsl/gpu-fluted-glass.wgsl")),
        "flutedGlassFragment",
        128,
    ),
    simple(
        "gpu-ripple-glass",
        effect_wgsl!(include_str!("wgsl/gpu-ripple-glass.wgsl")),
        "rippleGlassFragment",
        80,
    ),
    simple(
        "gpu-glass-mosaic",
        effect_wgsl!(include_str!("wgsl/gpu-glass-mosaic.wgsl")),
        "glassMosaicFragment",
        64,
    ),
    simple(
        "gpu-blocks",
        effect_wgsl!(include_str!("wgsl/gpu-blocks.wgsl")),
        "blocksFragment",
        32,
    ),
    simple(
        "gpu-droste",
        effect_wgsl!(include_str!("wgsl/gpu-droste.wgsl")),
        "drosteFragment",
        32,
    ),
    simple(
        "gpu-color-glitch",
        effect_wgsl!(include_str!("wgsl/gpu-color-glitch.wgsl")),
        "colorGlitchFragment",
        16,
    ),
    simple(
        "gpu-block-glitch",
        effect_wgsl!(include_str!("wgsl/gpu-block-glitch.wgsl")),
        "blockGlitchFragment",
        32,
    ),
    simple(
        "gpu-crt",
        effect_wgsl!(include_str!("wgsl/gpu-crt.wgsl")),
        "crtFragment",
        32,
    ),
    simple(
        "gpu-halftone",
        effect_wgsl!(include_str!("wgsl/gpu-halftone.wgsl")),
        "halftoneFragment",
        80,
    ),
    simple(
        "gpu-dither",
        effect_wgsl!(include_str!("wgsl/gpu-dither.wgsl")),
        "ditherFragment",
        112,
    ),
    data_fx(
        "gpu-ascii",
        effect_wgsl!(include_str!("wgsl/gpu-ascii.wgsl")),
        "asciiFragment",
        96,
        DataBinding::D2,
    ),
    simple(
        "gpu-vhs",
        effect_wgsl!(include_str!("wgsl/gpu-vhs.wgsl")),
        "vhsFragment",
        32,
    ),
    simple(
        "gpu-ink",
        effect_wgsl!(include_str!("wgsl/gpu-ink.wgsl")),
        "inkFragment",
        64,
    ),
    simple(
        "gpu-pixel-sort",
        effect_wgsl!(include_str!("wgsl/gpu-pixel-sort.wgsl")),
        "pixelSortFragment",
        32,
    ),
    compute_fx(
        "gpu-pixel-sort-hq",
        include_str!("wgsl/gpu-pixel-sort-hq.wgsl"),
        "pixelSortHqMain",
        32,
    ),
    layer_fx(
        "gpu-displacement-map",
        vertex_wgsl!(include_str!("wgsl/gpu-displacement-map.wgsl")),
        "displacementMapFragment",
        32,
    ),
    layer_fx(
        "gpu-set-matte",
        vertex_wgsl!(include_str!("wgsl/gpu-set-matte.wgsl")),
        "setMatteFragment",
        16,
    ),
    layer_fx(
        "gpu-compound-blur",
        vertex_wgsl!(include_str!("wgsl/gpu-compound-blur.wgsl")),
        "compoundBlurFragment",
        16,
    ),
    layer_fx(
        "gpu-calculations",
        vertex_wgsl!(include_str!("wgsl/gpu-calculations.wgsl")),
        "calculationsFragment",
        16,
    ),
];
