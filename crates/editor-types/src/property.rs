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
    Text,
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
    ExpressionControl,
}

/// The seven After Effects Expression Controls. A control is a named, keyframable value on a
/// layer that expressions read with `effect("name")(1)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ExpressionControlKind {
    Slider,
    Point,
    Point3D,
    Angle,
    Checkbox,
    Color,
    Layer,
}

impl ExpressionControlKind {
    pub const ALL: [ExpressionControlKind; 7] = [
        Self::Slider,
        Self::Point,
        Self::Point3D,
        Self::Angle,
        Self::Checkbox,
        Self::Color,
        Self::Layer,
    ];

    /// The key used in project JSON and property keys (`control:color:accent`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Slider => "slider",
            Self::Point => "point",
            Self::Point3D => "point3d",
            Self::Angle => "angle",
            Self::Checkbox => "checkbox",
            Self::Color => "color",
            Self::Layer => "layer",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == key)
    }

    /// The parameter name After Effects gives the control's single value (`effect("x")("Slider")`).
    pub fn param_name(self) -> &'static str {
        match self {
            Self::Slider => "Slider",
            Self::Point => "Point",
            Self::Point3D => "3D Point",
            Self::Angle => "Angle",
            Self::Checkbox => "Checkbox",
            Self::Color => "Color",
            Self::Layer => "Layer",
        }
    }

    pub fn value_kind(self) -> PropertyKind {
        match self {
            Self::Slider | Self::Angle => PropertyKind::Scalar,
            Self::Point => PropertyKind::Vec2,
            Self::Point3D => PropertyKind::Vec3,
            Self::Checkbox => PropertyKind::Bool,
            Self::Color => PropertyKind::ColorRgba,
            Self::Layer => PropertyKind::Enum,
        }
    }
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
    Text(String),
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
            Self::Text(_) => PropertyKind::Text,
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

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(v) => Some(v.as_str()),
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
    TextPathFirstMargin,
    TextPathLastMargin,
    TextAnimator {
        animator_id: String,
        prop: String,
    },
    TextSelector {
        animator_id: String,
        selector_id: String,
        param: String,
    },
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
    PointOfInterestX,
    PointOfInterestY,
    PointOfInterestZ,
    LightIntensity,
    LightColor,
    LightConeAngle,
    LightConeFeather,
    LightPosition,
    LightTarget,
    LightTargetX,
    LightTargetY,
    LightTargetZ,
    LightDirection,
    LightDirectionX,
    LightDirectionY,
    LightDirectionZ,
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
    SourceText,
    TextColor,
    FillColor,
    StrokeColor,
    ExpressionControl {
        kind: ExpressionControlKind,
        control_id: String,
    },
}

impl PropertyId {
    pub fn kind(&self) -> PropertyKind {
        match self {
            Self::Position | Self::Scale | Self::Anchor => PropertyKind::Vec2,
            Self::Orientation | Self::LightPosition | Self::LightTarget | Self::LightDirection => {
                PropertyKind::Vec3
            }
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
            Self::SourceText => PropertyKind::Text,
            Self::TextColor | Self::FillColor | Self::StrokeColor => PropertyKind::ColorRgba,
            Self::TextAnimator { prop, .. } => match prop.as_str() {
                "position" | "scale" => PropertyKind::Vec2,
                "fillColor" | "strokeColor" => PropertyKind::ColorRgba,
                _ => PropertyKind::Scalar,
            },
            Self::ExpressionControl { kind, .. } => kind.value_kind(),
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
