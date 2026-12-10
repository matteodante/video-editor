use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathVertex {
    pub position: [f64; 2],
    pub in_handle: [f64; 2],
    pub out_handle: [f64; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform3D {
    pub position: [f64; 3],
    pub scale: [f64; 3],
    pub anchor: [f64; 3],
    pub rotation: [f64; 3],
    pub orientation: [f64; 3],
    pub is_3d: bool,
}

impl Default for Transform3D {
    fn default() -> Self {
        Self {
            position: [0.0, 0.0, 0.0],
            scale: [100.0, 100.0, 100.0],
            anchor: [0.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0],
            orientation: [0.0, 0.0, 0.0],
            is_3d: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AutoOrientMode {
    #[default]
    Off,
    TowardsPointOfInterest,
    AlongPath,
    TowardsCamera,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MaskBooleanMode {
    #[default]
    Add,
    Subtract,
    Intersect,
    Difference,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LayerStyleKind {
    DropShadow,
    InnerShadow,
    OuterGlow,
    InnerGlow,
    Bevel,
    Stroke,
}

impl LayerStyleKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DropShadow => "dropShadow",
            Self::InnerShadow => "innerShadow",
            Self::OuterGlow => "outerGlow",
            Self::InnerGlow => "innerGlow",
            Self::Bevel => "bevel",
            Self::Stroke => "stroke",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        Some(match s {
            "dropShadow" => Self::DropShadow,
            "innerShadow" => Self::InnerShadow,
            "outerGlow" => Self::OuterGlow,
            "innerGlow" => Self::InnerGlow,
            "bevel" => Self::Bevel,
            "stroke" => Self::Stroke,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StrokePosition {
    #[default]
    Outside,
    Inside,
    Center,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayerStyle {
    pub id: String,
    pub kind: LayerStyleKind,
    pub enabled: bool,
    pub color: [u8; 4],
    pub secondary_color: [u8; 4],
    pub opacity: f64,
    pub angle_deg: f64,
    pub distance: f64,
    pub spread_or_choke: f64,
    pub size: f64,
    pub soften: f64,
    pub depth: f64,
    pub altitude_deg: f64,
    pub stroke_position: StrokePosition,
}

impl LayerStyle {
    pub fn with_defaults(id: impl Into<String>, kind: LayerStyleKind) -> Self {
        Self {
            id: id.into(),
            kind,
            enabled: true,
            color: match kind {
                LayerStyleKind::OuterGlow | LayerStyleKind::InnerGlow => [255, 255, 190, 255],
                LayerStyleKind::Bevel => [255, 255, 255, 255],
                LayerStyleKind::Stroke => [255, 255, 255, 255],
                LayerStyleKind::DropShadow | LayerStyleKind::InnerShadow => [0, 0, 0, 255],
            },
            secondary_color: [0, 0, 0, 255],
            opacity: 0.75,
            angle_deg: 120.0,
            distance: 5.0,
            spread_or_choke: 0.0,
            size: 5.0,
            soften: 0.0,
            depth: 100.0,
            altitude_deg: 30.0,
            stroke_position: StrokePosition::Outside,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MetadataValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<MetadataValue>),
    Object(BTreeMap<String, MetadataValue>),
}

impl MetadataValue {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&MetadataValue> {
        match self {
            Self::Object(map) => map.get(key),
            _ => None,
        }
    }
}

/// What a layer reads from its track matte ([`TrackMatte`]): the matte's alpha or its luma (Rec. 709 of its straight
/// colour, times its alpha), as is or inverted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrackMatteMode {
    Alpha,
    AlphaInverted,
    Luma,
    LumaInverted,
}

impl TrackMatteMode {
    pub const ALL: [Self; 4] = [
        Self::Alpha,
        Self::AlphaInverted,
        Self::Luma,
        Self::LumaInverted,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Alpha => "alpha",
            Self::AlphaInverted => "alphaInverted",
            Self::Luma => "luma",
            Self::LumaInverted => "lumaInverted",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.as_str() == s)
    }

    /// The share of the consumer a matte pixel lets through: `rgb` its straight colour, `alpha` its alpha.
    pub fn factor(self, rgb: [f32; 3], alpha: f32) -> f32 {
        let luma = || {
            (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]).clamp(0.0, 1.0)
                * alpha.clamp(0.0, 1.0)
        };
        match self {
            Self::Alpha => alpha.clamp(0.0, 1.0),
            Self::AlphaInverted => 1.0 - alpha.clamp(0.0, 1.0),
            Self::Luma => luma(),
            Self::LumaInverted => 1.0 - luma(),
        }
    }
}

/// A layer shown only through another layer of its composition, the matte, drawn in the matte's own place before the
/// layer's effects. The matte layer itself is not drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackMatte {
    pub layer_id: String,
    pub mode: TrackMatteMode,
}
