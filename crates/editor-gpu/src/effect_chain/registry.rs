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

pub const EFFECT_SHADERS: &[EffectShader] = &[
    simple(
        "gpu-brightness",
        include_str!("wgsl/gpu-brightness.wgsl"),
        "brightnessFragment",
        16,
    ),
    simple(
        "gpu-contrast",
        include_str!("wgsl/gpu-contrast.wgsl"),
        "contrastFragment",
        16,
    ),
    simple(
        "gpu-exposure",
        include_str!("wgsl/gpu-exposure.wgsl"),
        "exposureFragment",
        16,
    ),
    simple(
        "gpu-hue-shift",
        include_str!("wgsl/gpu-hue-shift.wgsl"),
        "hueShiftFragment",
        16,
    ),
    simple(
        "gpu-invert",
        include_str!("wgsl/gpu-invert.wgsl"),
        "invertFragment",
        0,
    ),
    simple(
        "gpu-levels",
        include_str!("wgsl/gpu-levels.wgsl"),
        "levelsFragment",
        32,
    ),
    simple(
        "gpu-saturation",
        include_str!("wgsl/gpu-saturation.wgsl"),
        "saturationFragment",
        16,
    ),
    simple(
        "gpu-temperature",
        include_str!("wgsl/gpu-temperature.wgsl"),
        "temperatureFragment",
        16,
    ),
    simple(
        "gpu-grayscale",
        include_str!("wgsl/gpu-grayscale.wgsl"),
        "grayscaleFragment",
        16,
    ),
    simple(
        "gpu-sepia",
        include_str!("wgsl/gpu-sepia.wgsl"),
        "sepiaFragment",
        16,
    ),
    simple(
        "gpu-vibrance",
        include_str!("wgsl/gpu-vibrance.wgsl"),
        "vibranceFragment",
        16,
    ),
    simple(
        "gpu-posterize",
        include_str!("wgsl/gpu-posterize.wgsl"),
        "posterizeFragment",
        16,
    ),
    simple(
        "gpu-threshold",
        include_str!("wgsl/gpu-threshold.wgsl"),
        "thresholdFragment",
        16,
    ),
    data_fx(
        "gpu-curves",
        include_str!("wgsl/gpu-curves.wgsl"),
        "curvesFragment",
        0,
        DataBinding::D2,
    ),
    data_fx(
        "gpu-hue-curves",
        include_str!("wgsl/gpu-hue-curves.wgsl"),
        "hueCurvesFragment",
        16,
        DataBinding::D2,
    ),
    simple(
        "gpu-color-match",
        include_str!("wgsl/gpu-color-match.wgsl"),
        "colorMatchFragment",
        64,
    ),
    simple(
        "gpu-color-wheels",
        include_str!("wgsl/gpu-color-wheels.wgsl"),
        "colorWheelsFragment",
        112,
    ),
    simple(
        "gpu-secondary-qualifier",
        include_str!("wgsl/gpu-secondary-qualifier.wgsl"),
        "secondaryQualifierFragment",
        64,
    ),
    simple(
        "gpu-power-window",
        include_str!("wgsl/gpu-power-window.wgsl"),
        "powerWindowFragment",
        64,
    ),
    data_fx(
        "gpu-gradient-map",
        include_str!("wgsl/gpu-gradient-map.wgsl"),
        "gradientMapFragment",
        16,
        DataBinding::D2,
    ),
    data_fx(
        "gpu-lut",
        include_str!("wgsl/gpu-lut.wgsl"),
        "lutFragment",
        16,
        DataBinding::D3,
    ),
    simple(
        "gpu-sky",
        include_str!("wgsl/gpu-sky.wgsl"),
        "skyFragment",
        64,
    ),
    simple(
        "gpu-gaussian-blur",
        include_str!("wgsl/gpu-gaussian-blur.wgsl"),
        "gaussianBlurFragment",
        16,
    ),
    simple(
        "gpu-box-blur",
        include_str!("wgsl/gpu-box-blur.wgsl"),
        "boxBlurFragment",
        16,
    ),
    simple(
        "gpu-motion-blur",
        include_str!("wgsl/gpu-motion-blur.wgsl"),
        "motionBlurFragment",
        32,
    ),
    simple(
        "gpu-radial-blur",
        include_str!("wgsl/gpu-radial-blur.wgsl"),
        "radialBlurFragment",
        16,
    ),
    simple(
        "gpu-zoom-blur",
        include_str!("wgsl/gpu-zoom-blur.wgsl"),
        "zoomBlurFragment",
        16,
    ),
    simple(
        "gpu-glow",
        include_str!("wgsl/gpu-glow.wgsl"),
        "glowFragment",
        32,
    ),
    simple(
        "gpu-vignette",
        include_str!("wgsl/gpu-vignette.wgsl"),
        "vignetteFragment",
        16,
    ),
    simple(
        "gpu-sharpen",
        include_str!("wgsl/gpu-sharpen.wgsl"),
        "sharpenFragment",
        16,
    ),
    simple(
        "gpu-edge-detect",
        include_str!("wgsl/gpu-edge-detect.wgsl"),
        "edgeDetectFragment",
        16,
    ),
    simple(
        "gpu-grain",
        include_str!("wgsl/gpu-grain.wgsl"),
        "grainFragment",
        16,
    ),
    simple(
        "gpu-scanlines",
        include_str!("wgsl/gpu-scanlines.wgsl"),
        "scanlinesFragment",
        16,
    ),
    simple(
        "gpu-pixelate",
        include_str!("wgsl/gpu-pixelate.wgsl"),
        "pixelateFragment",
        16,
    ),
    simple(
        "gpu-rgb-split",
        include_str!("wgsl/gpu-rgb-split.wgsl"),
        "rgbSplitFragment",
        16,
    ),
    simple(
        "gpu-twirl",
        include_str!("wgsl/gpu-twirl.wgsl"),
        "twirlFragment",
        16,
    ),
    simple(
        "gpu-wave",
        include_str!("wgsl/gpu-wave.wgsl"),
        "waveFragment",
        16,
    ),
    simple(
        "gpu-bulge",
        include_str!("wgsl/gpu-bulge.wgsl"),
        "bulgeFragment",
        16,
    ),
    simple(
        "gpu-kaleidoscope",
        include_str!("wgsl/gpu-kaleidoscope.wgsl"),
        "kaleidoscopeFragment",
        16,
    ),
    simple(
        "gpu-mirror",
        include_str!("wgsl/gpu-mirror.wgsl"),
        "mirrorFragment",
        16,
    ),
    simple(
        "gpu-chroma-key",
        include_str!("wgsl/gpu-chroma-key.wgsl"),
        "chromaKeyFragment",
        32,
    ),
    simple(
        "gpu-luma-key",
        include_str!("wgsl/gpu-luma-key.wgsl"),
        "lumaKeyFragment",
        32,
    ),
    simple(
        "gpu-trigger-wave",
        include_str!("wgsl/gpu-trigger-wave.wgsl"),
        "triggerWaveFragment",
        64,
    ),
    simple(
        "gpu-fluted-glass",
        include_str!("wgsl/gpu-fluted-glass.wgsl"),
        "flutedGlassFragment",
        128,
    ),
    simple(
        "gpu-ripple-glass",
        include_str!("wgsl/gpu-ripple-glass.wgsl"),
        "rippleGlassFragment",
        80,
    ),
    simple(
        "gpu-glass-mosaic",
        include_str!("wgsl/gpu-glass-mosaic.wgsl"),
        "glassMosaicFragment",
        64,
    ),
    simple(
        "gpu-blocks",
        include_str!("wgsl/gpu-blocks.wgsl"),
        "blocksFragment",
        32,
    ),
    simple(
        "gpu-droste",
        include_str!("wgsl/gpu-droste.wgsl"),
        "drosteFragment",
        32,
    ),
    simple(
        "gpu-color-glitch",
        include_str!("wgsl/gpu-color-glitch.wgsl"),
        "colorGlitchFragment",
        16,
    ),
    simple(
        "gpu-block-glitch",
        include_str!("wgsl/gpu-block-glitch.wgsl"),
        "blockGlitchFragment",
        32,
    ),
    simple(
        "gpu-crt",
        include_str!("wgsl/gpu-crt.wgsl"),
        "crtFragment",
        32,
    ),
    simple(
        "gpu-halftone",
        include_str!("wgsl/gpu-halftone.wgsl"),
        "halftoneFragment",
        80,
    ),
    simple(
        "gpu-dither",
        include_str!("wgsl/gpu-dither.wgsl"),
        "ditherFragment",
        112,
    ),
    data_fx(
        "gpu-ascii",
        include_str!("wgsl/gpu-ascii.wgsl"),
        "asciiFragment",
        96,
        DataBinding::D2,
    ),
    simple(
        "gpu-vhs",
        include_str!("wgsl/gpu-vhs.wgsl"),
        "vhsFragment",
        32,
    ),
    simple(
        "gpu-ink",
        include_str!("wgsl/gpu-ink.wgsl"),
        "inkFragment",
        64,
    ),
    simple(
        "gpu-pixel-sort",
        include_str!("wgsl/gpu-pixel-sort.wgsl"),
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
        include_str!("wgsl/gpu-displacement-map.wgsl"),
        "displacementMapFragment",
        32,
    ),
    layer_fx(
        "gpu-set-matte",
        include_str!("wgsl/gpu-set-matte.wgsl"),
        "setMatteFragment",
        16,
    ),
    layer_fx(
        "gpu-compound-blur",
        include_str!("wgsl/gpu-compound-blur.wgsl"),
        "compoundBlurFragment",
        16,
    ),
    layer_fx(
        "gpu-calculations",
        include_str!("wgsl/gpu-calculations.wgsl"),
        "calculationsFragment",
        16,
    ),
];
