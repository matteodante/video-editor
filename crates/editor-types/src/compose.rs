use crate::layer::MaskBooleanMode;

#[derive(Clone, Debug, PartialEq)]
pub struct LayerPlacement {
    pub to_layer: [f32; 6],
    pub media: [f32; 4],
    pub viewport: [f32; 4],
    pub opacity: f32,
    pub blend_mode: u32,
    pub rounded: Option<RoundedClip>,
    pub mip_level: u32,
    pub feather: [f32; 4],
    pub masks: MaskSet,
}

pub const MAX_MASKS: usize = 8;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct MaskSet {
    pub masks: [MaskShape; MAX_MASKS],
    pub count: u32,
    pub segments: Vec<[f32; 4]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MaskCoverage {
    #[default]
    Rect,
    Outline,
    FillRect,
    FillOutline,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct MaskShape {
    pub coverage: MaskCoverage,
    pub rect: [f32; 4],
    pub outline: [u32; 2],
    pub invert: bool,
    pub opacity: f32,
    pub feather: f32,
    /// How this mask's coverage meets the masks above it ([`combine_mask`]).
    pub mode: MaskBooleanMode,
    /// Canvas pixels the shape's edge moves out (positive) or in (negative) before it is feathered.
    pub expansion: f32,
}

impl MaskShape {
    /// The coverage this mask brings to the stack from `cover`, its shape's own coverage (expanded and feathered):
    /// inverted when it is, then scaled by its opacity (a clip mask is opaque).
    pub fn own(&self, cover: f32) -> f32 {
        let c = if self.invert { 1.0 - cover } else { cover };
        match self.coverage {
            MaskCoverage::FillRect | MaskCoverage::FillOutline => c * self.opacity.clamp(0.0, 1.0),
            MaskCoverage::Rect | MaskCoverage::Outline => c,
        }
    }
}

/// `own`, one mask's coverage ([`MaskShape::own`]), met with `above`, what the masks above it left, by `mode`, as plain
/// coverage. The first mask meets nothing: it starts the stack at its own coverage, or at its outside for `Subtract`
/// (a first mask that subtracts cuts a hole in the whole layer).
pub fn combine_mask(above: Option<f32>, mode: MaskBooleanMode, own: f32) -> f32 {
    match (above, mode) {
        (None, MaskBooleanMode::Subtract) => 1.0 - own,
        (None, _) => own,
        (Some(c), MaskBooleanMode::Add) => (c + own).min(1.0),
        (Some(c), MaskBooleanMode::Subtract) => (c - own).max(0.0),
        (Some(c), MaskBooleanMode::Intersect) => c * own,
        (Some(c), MaskBooleanMode::Difference) => (c - own).abs(),
    }
}

impl MaskSet {
    pub fn active(&self) -> &[MaskShape] {
        &self.masks[..(self.count as usize).min(MAX_MASKS)]
    }

    /// Whether mask `k` is cut inline by the layer pass (an unfeathered, unexpanded rectangle in a stack that only
    /// multiplies) rather than drawn into the rasterized coverage. A stack multiplies when every mask after the
    /// first intersects and the first does not subtract; any other stack is rasterized whole.
    pub fn inline(&self, k: usize) -> bool {
        let active = self.active();
        let multiplies = active.iter().enumerate().all(|(i, m)| match i {
            0 => m.mode != MaskBooleanMode::Subtract,
            _ => m.mode == MaskBooleanMode::Intersect,
        });
        multiplies
            && active.get(k).is_some_and(|m| {
                matches!(m.coverage, MaskCoverage::Rect | MaskCoverage::FillRect)
                    && m.feather <= 0.0
                    && m.expansion == 0.0
            })
    }

    /// Whether any active mask is drawn into the rasterized coverage.
    pub fn rasterized(&self) -> bool {
        (0..self.active().len()).any(|k| !self.inline(k))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundedClip {
    pub rect: [f32; 4],
    pub radius: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PinMesh {
    pub size: [f32; 2],
    pub origin: [f32; 2],
    pub src_rect: [f32; 4],
    pub inverse: [f32; 9],
    pub quad: [[f32; 2]; 4],
}
