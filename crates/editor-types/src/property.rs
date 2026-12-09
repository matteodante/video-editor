use crate::layer::{LayerStyleKind, PathVertex};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PropertyKind {
    Scalar,
    Vec2,
    Vec3,
    ColorRgba,
    Path,
    Bool,
    Enum,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PropertyDomain {
    Transform2D,
    Transform3D,
    Crop,
    Mask,
    LayerStyle,
    Shape,
    Text,
    Time,
    Audio,
    Camera3D,
    Light3D,
    Particle,
    Stabilization,
    Effect,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PropertyValue {
    Scalar(f64),
    Vec2([f64; 2]),
    Vec3([f64; 3]),
    ColorRgba([f32; 4]),
    Path(Vec<PathVertex>),
    Bool(bool),
    Enum(String),
}

impl PropertyValue {
    pub fn kind(&self) -> PropertyKind {
        match self {
            Self::Scalar(_) => PropertyKind::Scalar,
            Self::Vec2(_) => PropertyKind::Vec2,
            Self::Vec3(_) => PropertyKind::Vec3,
            Self::ColorRgba(_) => PropertyKind::ColorRgba,
            Self::Path(_) => PropertyKind::Path,
            Self::Bool(_) => PropertyKind::Bool,
            Self::Enum(_) => PropertyKind::Enum,
        }
    }

    pub fn as_scalar(&self) -> Option<f64> {
        match self {
            Self::Scalar(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_vec2(&self) -> Option<[f64; 2]> {
        match self {
            Self::Vec2(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_vec3(&self) -> Option<[f64; 3]> {
        match self {
            Self::Vec3(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_color_rgba(&self) -> Option<[f32; 4]> {
        match self {
            Self::ColorRgba(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_path(&self) -> Option<&[PathVertex]> {
        match self {
            Self::Path(v) => Some(v.as_slice()),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_enum(&self) -> Option<&str> {
        match self {
            Self::Enum(v) => Some(v.as_str()),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PropertyId {
    X,
    Y,
    Z,
    Position,
    Width,
    Height,
    Scale,
    ScaleX,
    ScaleY,
    ScaleZ,
    Anchor,
    AnchorX,
    AnchorY,
    AnchorZ,
    Rotation,
    RotationX,
    RotationY,
    RotationZ,
    Orientation,
    Opacity,
    CornerRadius,
    CropLeft,
    CropRight,
    CropTop,
    CropBottom,
    CropSoftness,
    Volume,
    TimeRemap,
    Speed,
    TextStyleScale,
    FontSize,
    LineHeight,
    TextPadding,
    BackgroundRadius,
    TextShadowOffsetX,
    TextShadowOffsetY,
    TextShadowBlur,
    StrokeWidth,
    TrimPathStart,
    TrimPathEnd,
    TrimPathOffset,
    TaperStartWidth,
    TaperEndWidth,
    TaperStartLength,
    TaperEndLength,
    FramingX,
    FramingY,
    MaskOpacity,
    MaskFeather,
    MaskExpansion,
    MaskPath,
    MaskVertexPositionX(usize),
    MaskVertexPositionY(usize),
    MaskVertexInX(usize),
    MaskVertexInY(usize),
    MaskVertexOutX(usize),
    MaskVertexOutY(usize),
    LayerStyle {
        style_id: String,
        kind: LayerStyleKind,
        param: String,
    },
    CameraZoom,
    CameraFocusDistance,
    CameraAperture,
    CameraBlurLevel,
    LightIntensity,
    LightColor,
    LightConeAngle,
    LightConeFeather,
    ParticleBirthRate,
    ParticleLongevity,
    ParticleVelocity,
    ParticleGravity,
    ParticleSize,
    ParticleColor,
    ParticleSeed,
    Effect {
        gpu_effect_type: String,
        effect_id: String,
        param_key: String,
    },
}

impl PropertyId {
    pub fn kind(&self) -> PropertyKind {
        match self {
            Self::Position | Self::Scale | Self::Anchor => PropertyKind::Vec2,
            Self::Orientation => PropertyKind::Vec3,
            Self::MaskPath => PropertyKind::Path,
            Self::LightColor | Self::ParticleColor => PropertyKind::ColorRgba,
            Self::LayerStyle { param, .. } => match param.as_str() {
                "color" | "secondaryColor" | "highlightColor" | "shadowColor" => {
                    PropertyKind::ColorRgba
                }
                "enabled" => PropertyKind::Bool,
                "position" => PropertyKind::Enum,
                _ => PropertyKind::Scalar,
            },
            _ => PropertyKind::Scalar,
        }
    }

    pub fn is_transform_scalar(&self) -> bool {
        matches!(
            self,
            Self::X
                | Self::Y
                | Self::Width
                | Self::Height
                | Self::AnchorX
                | Self::AnchorY
                | Self::Rotation
                | Self::Opacity
                | Self::CornerRadius
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PropertyDescriptor {
    pub key: &'static str,
    pub domain: PropertyDomain,
    pub kind: PropertyKind,
    pub linkable: bool,
    pub animatable: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
}
