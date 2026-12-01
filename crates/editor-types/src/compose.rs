//! What the compositor (`editor_gpu::compositing`) is told about a layer: computed from a project by
//! `editor_core::compose`, drawn by the compositor, so neither knows the other.

/// Where one layer is drawn, as the canvas sees it: `to_layer` maps a canvas point to the layer's own space (the
/// inverse of the layer's Canvas 2D matrix), `[a, c, e, b, d, f]` for `x' = a x + c y + e`, `y' = b x + d y + f`;
/// `media` and `viewport` are `[x, y, width, height]` in the layer's space, whose distances are canvas pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerPlacement {
    pub to_layer: [f32; 6],
    pub media: [f32; 4],
    pub viewport: [f32; 4],
    /// The layer's opacity; drawn as Chrome draws it, rounded to a byte.
    pub opacity: f32,
    /// The layer's blend mode, its index in [`crate::blend::BLEND_MODES`] (0 normal).
    pub blend_mode: u32,
    /// The rounded corners' clip, when the layer has a corner radius and its media leaves the rounded rectangle
    /// somewhere (Chrome skips a clip that contains the drawing).
    pub rounded: Option<RoundedClip>,
    /// The picture's mip level the layer is drawn from: 0 at half its size or more (`editor_core::compose::mip_level`).
    pub mip_level: u32,
    /// The soft crop edges' widths in the layer's space, `[left, right, top, bottom]` (0.1.11's `featherPixels`; all 0:
    /// a hard crop): the coverage ramps from 0 on the viewport's edge to 1 a width in (`editor_gpu::compositing`).
    pub feather: [f32; 4],
    /// The masks that cut this layer (those on tracks above it), multiplied together.
    pub masks: MaskSet,
}

/// The most masks a layer may be cut by at once (`editor_core::compose` refuses more by name).
pub const MAX_MASKS: usize = 8;

/// The masks that cut a layer: the first `count` of `masks`, their outlines in `segments`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MaskSet {
    pub masks: [MaskShape; MAX_MASKS],
    pub count: u32,
    /// Every outline's straight segments, `[ax, ay, bx, by]` in canvas pixels, each mask's a run of them
    /// (`MaskShape::outline`); each closed polygon's last segment joins its first point.
    pub segments: Vec<[f32; 4]>,
}

/// How a mask's coverage is made (D20: v2's own rules; `editor_gpu::compositing`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MaskCoverage {
    /// A clip whose outline is an axis-aligned rectangle: the pixel's exact share inside it, each axis apart.
    #[default]
    Rect,
    /// A clip of any other outline, or an inverted one: half a pixel plus the distance to the outline inside it, minus
    /// it outside (D20: v2's own rule); inside where the outline winds round the pixel's centre (nonzero), or, inverted,
    /// where it winds an even number of times (0.1.11 clips by the canvas's rectangle and the outline together).
    Outline,
    /// An alpha mask (or a clip at an opacity under 1) whose outline is an axis-aligned rectangle: its exact share,
    /// inverted as one minus it, then times the opacity.
    FillRect,
    /// An alpha mask (or a clip at an opacity under 1) of any other outline: its share by [`Self::Outline`]'s rule
    /// (nonzero), inverted as one minus it, then times the opacity.
    FillOutline,
}

/// One mask, in the canvas's terms.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct MaskShape {
    pub coverage: MaskCoverage,
    /// `HardRect` and `FillRect`: the rectangle, `[left, top, right, bottom]` in canvas pixels; the others: the
    /// outline's bounds (no sample outside them is inside it).
    pub rect: [f32; 4],
    /// The outline's segments in `MaskSet::segments`: the first and how many.
    pub outline: [u32; 2],
    /// Show what lies outside the shape instead.
    pub invert: bool,
    /// The mask's opacity (`FillRect` and `FillSamples` only; the other two are drawn only at opacity 1).
    pub opacity: f32,
    /// An alpha mask's feather: σ of the Gaussian blur of its fill, in canvas pixels (0.1.11's CSS `blur(px)`); 0 none.
    pub feather: f32,
}

/// A layer's rounded corners: the transform's box with circular corners, in the layer's space, covered by the pixel's
/// share inside the arc (D20; `editor_gpu::compositing`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundedClip {
    /// The box, `[x, y, width, height]`.
    pub rect: [f32; 4],
    /// The corners' radius, already limited to half the box's shorter side.
    pub radius: f32,
}

/// A corner-pinned picture drawn via single-quad inverse homography (`editor_gpu::compositing::pin`):
/// maps `src_rect` inside the source texture onto `quad` (within target coordinates anchored at `origin`).
#[derive(Clone, Debug, PartialEq)]
pub struct PinMesh {
    /// The unpinned box size in target coordinates (`[width, height]`).
    pub size: [f32; 2],
    /// Where the unpinned box's top-left corner lies in target coordinates.
    pub origin: [f32; 2],
    /// Source rectangle in the input texture pixels (`[x, y, width, height]`) corresponding to `[0..size]`.
    pub src_rect: [f32; 4],
    /// `H`'s inverse (row-major), mapping `(p - origin)` into `[0..size.0, 0..size.1]`.
    pub inverse: [f32; 9],
    /// The pinned quad's corners in target coordinates (top-left, top-right, bottom-right, bottom-left).
    pub quad: [[f32; 2]; 4],
}
