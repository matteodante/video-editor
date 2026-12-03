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
