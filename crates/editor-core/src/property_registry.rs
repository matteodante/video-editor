#[path = "property_descriptors.rs"]
mod property_descriptors;

use crate::effects::{self, EffectParamMeta};
use editor_types::layer::LayerStyleKind;
use editor_types::property::{
    ExpressionControlKind, PropertyDescriptor, PropertyDomain, PropertyId, PropertyKind,
};
pub use property_descriptors::STATIC_DESCRIPTORS;

#[derive(Clone, Debug, PartialEq)]
pub struct StaticPropertyEntry {
    pub descriptor: PropertyDescriptor,
    pub id: PropertyId,
    pub evaluated_for_links: bool,
}

pub struct PropertyRegistry;

impl PropertyRegistry {
    pub fn descriptor_by_name(name: &str) -> Option<&'static PropertyDescriptor> {
        STATIC_DESCRIPTORS.iter().find(|d| d.key == name)
    }

    pub fn parse_id(name: &str) -> Option<PropertyId> {
        if let Some(id) = parse_static_id(name) {
            return Some(id);
        }
        if let Some(id) = parse_path_vertex_id(name) {
            return Some(id);
        }
        if let Some(id) = parse_layer_style_id(name) {
            return Some(id);
        }
        if let Some(id) = parse_control_id(name) {
            return Some(id);
        }
        if let Some(id) = parse_text_animator_id(name) {
            return Some(id);
        }
        if let Some(id) = parse_text_selector_id(name) {
            return Some(id);
        }
        parse_effect_id(name)
    }

    pub fn canonical_key(id: &PropertyId) -> String {
        match id {
            PropertyId::X => "x".into(),
            PropertyId::Y => "y".into(),
            PropertyId::Z => "z".into(),
            PropertyId::Position => "position".into(),
            PropertyId::Width => "width".into(),
            PropertyId::Height => "height".into(),
            PropertyId::Scale => "scale".into(),
            PropertyId::ScaleX => "scaleX".into(),
            PropertyId::ScaleY => "scaleY".into(),
            PropertyId::ScaleZ => "scaleZ".into(),
            PropertyId::Anchor => "anchor".into(),
            PropertyId::AnchorX => "anchorX".into(),
            PropertyId::AnchorY => "anchorY".into(),
            PropertyId::AnchorZ => "anchorZ".into(),
            PropertyId::Rotation => "rotation".into(),
            PropertyId::RotationX => "rotationX".into(),
            PropertyId::RotationY => "rotationY".into(),
            PropertyId::RotationZ => "rotationZ".into(),
            PropertyId::Orientation => "orientation".into(),
            PropertyId::Opacity => "opacity".into(),
            PropertyId::CornerRadius => "cornerRadius".into(),
            PropertyId::CropLeft => "cropLeft".into(),
            PropertyId::CropRight => "cropRight".into(),
            PropertyId::CropTop => "cropTop".into(),
            PropertyId::CropBottom => "cropBottom".into(),
            PropertyId::CropSoftness => "cropSoftness".into(),
            PropertyId::Volume => "volume".into(),
            PropertyId::TimeRemap => "timeRemap".into(),
            PropertyId::Speed => "speed".into(),
            PropertyId::TextStyleScale => "textStyleScale".into(),
            PropertyId::FontSize => "fontSize".into(),
            PropertyId::LineHeight => "lineHeight".into(),
            PropertyId::TextPadding => "textPadding".into(),
            PropertyId::BackgroundRadius => "backgroundRadius".into(),
            PropertyId::TextShadowOffsetX => "textShadowOffsetX".into(),
            PropertyId::TextShadowOffsetY => "textShadowOffsetY".into(),
            PropertyId::TextShadowBlur => "textShadowBlur".into(),
            PropertyId::TextPathFirstMargin => "textPathFirstMargin".into(),
            PropertyId::TextPathLastMargin => "textPathLastMargin".into(),
            PropertyId::TextAnimator { animator_id, prop } => {
                format!("textAnimator:{animator_id}:{prop}")
            }
            PropertyId::TextSelector {
                animator_id,
                selector_id,
                param,
            } => format!("textSelector:{animator_id}:{selector_id}:{param}"),
            PropertyId::StrokeWidth => "strokeWidth".into(),
            PropertyId::TrimPathStart => "trimPathStart".into(),
            PropertyId::TrimPathEnd => "trimPathEnd".into(),
            PropertyId::TrimPathOffset => "trimPathOffset".into(),
            PropertyId::TaperStartWidth => "taperStartWidth".into(),
            PropertyId::TaperEndWidth => "taperEndWidth".into(),
            PropertyId::TaperStartLength => "taperStartLength".into(),
            PropertyId::TaperEndLength => "taperEndLength".into(),
            PropertyId::FramingX => "framingX".into(),
            PropertyId::FramingY => "framingY".into(),
            PropertyId::MaskOpacity => "maskOpacity".into(),
            PropertyId::MaskFeather => "maskFeather".into(),
            PropertyId::MaskExpansion => "maskExpansion".into(),
            PropertyId::MaskPath => "maskPath".into(),
            PropertyId::MaskVertexPositionX(i) => format!("pathVertex:{i}:positionX"),
            PropertyId::MaskVertexPositionY(i) => format!("pathVertex:{i}:positionY"),
            PropertyId::MaskVertexInX(i) => format!("pathVertex:{i}:inX"),
            PropertyId::MaskVertexInY(i) => format!("pathVertex:{i}:inY"),
            PropertyId::MaskVertexOutX(i) => format!("pathVertex:{i}:outX"),
            PropertyId::MaskVertexOutY(i) => format!("pathVertex:{i}:outY"),
            PropertyId::LayerStyle {
                style_id,
                kind,
                param,
            } => {
                if style_id == "default" {
                    format!("{}.{param}", kind.as_str())
                } else {
                    format!("layerStyle:{}:{style_id}:{param}", kind.as_str())
                }
            }
            PropertyId::CameraZoom => "cameraZoom".into(),
            PropertyId::CameraFocusDistance => "cameraFocusDistance".into(),
            PropertyId::CameraAperture => "cameraAperture".into(),
            PropertyId::CameraBlurLevel => "cameraBlurLevel".into(),
            PropertyId::PointOfInterestX => "pointOfInterestX".into(),
            PropertyId::PointOfInterestY => "pointOfInterestY".into(),
            PropertyId::PointOfInterestZ => "pointOfInterestZ".into(),
            PropertyId::LightIntensity => "lightIntensity".into(),
            PropertyId::LightColor => "lightColor".into(),
            PropertyId::LightConeAngle => "lightConeAngle".into(),
            PropertyId::LightConeFeather => "lightConeFeather".into(),
            PropertyId::LightPosition => "lightPosition".into(),
            PropertyId::LightTarget => "lightTarget".into(),
            PropertyId::LightTargetX => "lightTargetX".into(),
            PropertyId::LightTargetY => "lightTargetY".into(),
            PropertyId::LightTargetZ => "lightTargetZ".into(),
            PropertyId::LightDirection => "lightDirection".into(),
            PropertyId::LightDirectionX => "lightDirectionX".into(),
            PropertyId::LightDirectionY => "lightDirectionY".into(),
            PropertyId::LightDirectionZ => "lightDirectionZ".into(),
            PropertyId::ParticleBirthRate => "particleBirthRate".into(),
            PropertyId::ParticleLongevity => "particleLongevity".into(),
            PropertyId::ParticleVelocity => "particleVelocity".into(),
            PropertyId::ParticleGravity => "particleGravity".into(),
            PropertyId::ParticleSize => "particleSize".into(),
            PropertyId::ParticleColor => "particleColor".into(),
            PropertyId::ParticleSeed => "particleSeed".into(),
            PropertyId::Effect {
                gpu_effect_type,
                effect_id,
                param_key,
            } => {
                format!("effect:{gpu_effect_type}:{effect_id}:{param_key}")
            }
            PropertyId::SourceText => "sourceText".into(),
            PropertyId::TextColor => "textColor".into(),
            PropertyId::FillColor => "fillColor".into(),
            PropertyId::StrokeColor => "strokeColor".into(),
            PropertyId::ExpressionControl { kind, control_id } => {
                format!("control:{}:{control_id}", kind.key())
            }
        }
    }

    pub fn kind_of_name(name: &str) -> Option<PropertyKind> {
        Self::parse_id(name).map(|id| id.kind())
    }

    pub fn is_vector_property(name: &str) -> bool {
        Self::kind_of_name(name) == Some(PropertyKind::Vec2)
    }

    pub fn is_linkable(name: &str) -> bool {
        if let Some(d) = Self::descriptor_by_name(name) {
            return d.linkable;
        }
        Self::parse_id(name).is_some_and(|id| match &id {
            PropertyId::LayerStyle { param, .. } => !matches!(
                param.as_str(),
                "enabled"
                    | "color"
                    | "secondaryColor"
                    | "highlightColor"
                    | "shadowColor"
                    | "position"
            ),
            PropertyId::Effect {
                gpu_effect_type,
                param_key,
                ..
            } => effects::is_animatable_number_param(gpu_effect_type, param_key),
            PropertyId::TextAnimator { prop, .. } => {
                !matches!(prop.as_str(), "fillColor" | "strokeColor")
            }
            PropertyId::TextSelector { .. } => true,
            _ => false,
        })
    }

    pub fn is_evaluated_transform_linkable(id: &PropertyId) -> bool {
        matches!(
            id,
            PropertyId::X
                | PropertyId::Y
                | PropertyId::Width
                | PropertyId::Height
                | PropertyId::AnchorX
                | PropertyId::AnchorY
                | PropertyId::Rotation
                | PropertyId::Opacity
                | PropertyId::CornerRadius
                | PropertyId::Position
                | PropertyId::Scale
                | PropertyId::Anchor
        )
    }

    pub fn is_shape_property(name: &str) -> bool {
        Self::descriptor_by_name(name)
            .is_some_and(|d| d.domain == PropertyDomain::Shape && d.linkable)
    }

    pub fn effect_parameters() -> Vec<EffectParamMeta> {
        effects::all_param_metadata()
    }
}

fn parse_static_id(name: &str) -> Option<PropertyId> {
    Some(match name {
        "x" => PropertyId::X,
        "y" => PropertyId::Y,
        "z" => PropertyId::Z,
        "position" => PropertyId::Position,
        "width" => PropertyId::Width,
        "height" => PropertyId::Height,
        "scale" => PropertyId::Scale,
        "scaleX" => PropertyId::ScaleX,
        "scaleY" => PropertyId::ScaleY,
        "scaleZ" => PropertyId::ScaleZ,
        "anchor" => PropertyId::Anchor,
        "anchorX" => PropertyId::AnchorX,
        "anchorY" => PropertyId::AnchorY,
        "anchorZ" => PropertyId::AnchorZ,
        "rotation" => PropertyId::Rotation,
        "rotationX" => PropertyId::RotationX,
        "rotationY" => PropertyId::RotationY,
        "rotationZ" => PropertyId::RotationZ,
        "orientation" => PropertyId::Orientation,
        "opacity" => PropertyId::Opacity,
        "cornerRadius" => PropertyId::CornerRadius,
        "cropLeft" => PropertyId::CropLeft,
        "cropRight" => PropertyId::CropRight,
        "cropTop" => PropertyId::CropTop,
        "cropBottom" => PropertyId::CropBottom,
        "cropSoftness" => PropertyId::CropSoftness,
        "volume" => PropertyId::Volume,
        "timeRemap" => PropertyId::TimeRemap,
        "speed" => PropertyId::Speed,
        "textStyleScale" => PropertyId::TextStyleScale,
        "fontSize" => PropertyId::FontSize,
        "lineHeight" => PropertyId::LineHeight,
        "textPadding" => PropertyId::TextPadding,
        "backgroundRadius" => PropertyId::BackgroundRadius,
        "textShadowOffsetX" => PropertyId::TextShadowOffsetX,
        "textShadowOffsetY" => PropertyId::TextShadowOffsetY,
        "textShadowBlur" => PropertyId::TextShadowBlur,
        "textPathFirstMargin" => PropertyId::TextPathFirstMargin,
        "textPathLastMargin" => PropertyId::TextPathLastMargin,
        "strokeWidth" => PropertyId::StrokeWidth,
        "trimPathStart" => PropertyId::TrimPathStart,
        "trimPathEnd" => PropertyId::TrimPathEnd,
        "trimPathOffset" => PropertyId::TrimPathOffset,
        "taperStartWidth" => PropertyId::TaperStartWidth,
        "taperEndWidth" => PropertyId::TaperEndWidth,
        "taperStartLength" => PropertyId::TaperStartLength,
        "taperEndLength" => PropertyId::TaperEndLength,
        "framingX" => PropertyId::FramingX,
        "framingY" => PropertyId::FramingY,
        "maskOpacity" => PropertyId::MaskOpacity,
        "maskFeather" => PropertyId::MaskFeather,
        "maskExpansion" => PropertyId::MaskExpansion,
        "maskPath" => PropertyId::MaskPath,
        "cameraZoom" => PropertyId::CameraZoom,
        "cameraFocusDistance" => PropertyId::CameraFocusDistance,
        "cameraAperture" => PropertyId::CameraAperture,
        "cameraBlurLevel" => PropertyId::CameraBlurLevel,
        "pointOfInterestX" => PropertyId::PointOfInterestX,
        "pointOfInterestY" => PropertyId::PointOfInterestY,
        "pointOfInterestZ" => PropertyId::PointOfInterestZ,
        "lightIntensity" => PropertyId::LightIntensity,
        "lightColor" => PropertyId::LightColor,
        "lightConeAngle" => PropertyId::LightConeAngle,
        "lightConeFeather" => PropertyId::LightConeFeather,
        "lightPosition" => PropertyId::LightPosition,
        "lightTarget" => PropertyId::LightTarget,
        "lightTargetX" => PropertyId::LightTargetX,
        "lightTargetY" => PropertyId::LightTargetY,
        "lightTargetZ" => PropertyId::LightTargetZ,
        "lightDirection" => PropertyId::LightDirection,
        "lightDirectionX" => PropertyId::LightDirectionX,
        "lightDirectionY" => PropertyId::LightDirectionY,
        "lightDirectionZ" => PropertyId::LightDirectionZ,
        "particleBirthRate" => PropertyId::ParticleBirthRate,
        "particleLongevity" => PropertyId::ParticleLongevity,
        "particleVelocity" => PropertyId::ParticleVelocity,
        "particleGravity" => PropertyId::ParticleGravity,
        "particleSize" => PropertyId::ParticleSize,
        "particleColor" => PropertyId::ParticleColor,
        "particleSeed" => PropertyId::ParticleSeed,
        "sourceText" => PropertyId::SourceText,
        "textColor" => PropertyId::TextColor,
        "fillColor" => PropertyId::FillColor,
        "strokeColor" => PropertyId::StrokeColor,
        _ => return None,
    })
}

fn parse_path_vertex_id(name: &str) -> Option<PropertyId> {
    let rest = name.strip_prefix("pathVertex:")?;
    let (idx_str, comp_str) = rest.split_once(':')?;
    if idx_str.is_empty() || !idx_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let idx: usize = idx_str.parse().ok()?;
    Some(match comp_str {
        "positionX" => PropertyId::MaskVertexPositionX(idx),
        "positionY" => PropertyId::MaskVertexPositionY(idx),
        "inX" => PropertyId::MaskVertexInX(idx),
        "inY" => PropertyId::MaskVertexInY(idx),
        "outX" => PropertyId::MaskVertexOutX(idx),
        "outY" => PropertyId::MaskVertexOutY(idx),
        _ => return None,
    })
}

fn parse_layer_style_id(name: &str) -> Option<PropertyId> {
    if let Some(rest) = name.strip_prefix("layerStyle:") {
        let mut parts = rest.split(':');
        let kind_str = parts.next()?;
        let style_id = parts.next()?;
        let param = parts.next()?;
        if parts.next().is_some() || style_id.is_empty() || param.is_empty() {
            return None;
        }
        let kind = LayerStyleKind::from_str_id(kind_str)?;
        return Some(PropertyId::LayerStyle {
            style_id: style_id.to_owned(),
            kind,
            param: param.to_owned(),
        });
    }
    let (kind_str, param) = name.split_once('.')?;
    let kind = LayerStyleKind::from_str_id(kind_str)?;
    if STATIC_DESCRIPTORS
        .iter()
        .any(|d| d.domain == PropertyDomain::LayerStyle && d.key == name)
    {
        return Some(PropertyId::LayerStyle {
            style_id: "default".to_owned(),
            kind,
            param: param.to_owned(),
        });
    }
    None
}

fn parse_effect_id(name: &str) -> Option<PropertyId> {
    let rest = name.strip_prefix("effect:")?;
    let mut parts = rest.split(':');
    let gpu_effect_type = parts.next()?;
    let effect_id = parts.next()?;
    let param_key = parts.next()?;
    if parts.next().is_some()
        || gpu_effect_type.is_empty()
        || effect_id.is_empty()
        || param_key.is_empty()
    {
        return None;
    }
    Some(PropertyId::Effect {
        gpu_effect_type: gpu_effect_type.to_owned(),
        effect_id: effect_id.to_owned(),
        param_key: param_key.to_owned(),
    })
}

/// `control:<kind>:<id>`: an Expression Control's value (`control:color:accent`).
fn parse_control_id(name: &str) -> Option<PropertyId> {
    let rest = name.strip_prefix("control:")?;
    let (kind, control_id) = rest.split_once(':')?;
    if control_id.is_empty() {
        return None;
    }
    Some(PropertyId::ExpressionControl {
        kind: ExpressionControlKind::from_key(kind)?,
        control_id: control_id.to_owned(),
    })
}

fn is_text_animator_prop(prop: &str) -> bool {
    matches!(
        prop,
        "position"
            | "positionX"
            | "positionY"
            | "scale"
            | "scaleX"
            | "scaleY"
            | "rotation"
            | "skew"
            | "skewAxis"
            | "tracking"
            | "fillColor"
            | "strokeColor"
            | "opacity"
            | "blur"
    )
}

fn is_text_selector_param(param: &str) -> bool {
    matches!(
        param,
        "start"
            | "end"
            | "offset"
            | "smoothness"
            | "easeHigh"
            | "easeLow"
            | "amount"
            | "maxAmount"
            | "minAmount"
            | "wigglesPerSecond"
            | "correlation"
            | "temporalPhase"
            | "spatialPhase"
    )
}

/// `textAnimator:<animator_id>:<prop>`: a text animator's animated property.
fn parse_text_animator_id(name: &str) -> Option<PropertyId> {
    let rest = name.strip_prefix("textAnimator:")?;
    let (animator_id, prop) = rest.split_once(':')?;
    if animator_id.is_empty() || prop.contains(':') || !is_text_animator_prop(prop) {
        return None;
    }
    Some(PropertyId::TextAnimator {
        animator_id: animator_id.to_owned(),
        prop: prop.to_owned(),
    })
}

/// `textSelector:<animator_id>:<selector_id>:<param>`: a text selector's animated parameter.
fn parse_text_selector_id(name: &str) -> Option<PropertyId> {
    let rest = name.strip_prefix("textSelector:")?;
    let mut parts = rest.split(':');
    let animator_id = parts.next()?;
    let selector_id = parts.next()?;
    let param = parts.next()?;
    if parts.next().is_some()
        || animator_id.is_empty()
        || selector_id.is_empty()
        || !is_text_selector_param(param)
    {
        return None;
    }
    Some(PropertyId::TextSelector {
        animator_id: animator_id.to_owned(),
        selector_id: selector_id.to_owned(),
        param: param.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::EFFECTS;
    use std::collections::HashSet;

    #[test]
    fn expression_control_keys_roundtrip_for_every_kind() {
        for kind in ExpressionControlKind::ALL {
            let key = format!("control:{}:accent", kind.key());
            let id = PropertyRegistry::parse_id(&key).expect("control key parses");
            assert_eq!(id.kind(), kind.value_kind());
            assert_eq!(PropertyRegistry::canonical_key(&id), key);
        }
        assert_eq!(PropertyRegistry::parse_id("control:slider:"), None);
        assert_eq!(PropertyRegistry::parse_id("control:dial:x"), None);
    }

    #[test]
    fn registry_covers_all_domains_and_all_built_in_effects() {
        let mut keys = HashSet::new();
        let mut domains = HashSet::new();
        for desc in STATIC_DESCRIPTORS {
            assert!(keys.insert(desc.key), "duplicate descriptor {}", desc.key);
            domains.insert(desc.domain);
            let parsed = PropertyRegistry::parse_id(desc.key)
                .unwrap_or_else(|| panic!("static descriptor `{}` did not parse", desc.key));
            assert_eq!(parsed.kind(), desc.kind, "kind mismatch for {}", desc.key);
            assert_eq!(PropertyRegistry::canonical_key(&parsed), desc.key);
        }
        for required in [
            PropertyDomain::Transform2D,
            PropertyDomain::Transform3D,
            PropertyDomain::Crop,
            PropertyDomain::Mask,
            PropertyDomain::LayerStyle,
            PropertyDomain::Shape,
            PropertyDomain::Text,
            PropertyDomain::Time,
            PropertyDomain::Audio,
            PropertyDomain::Camera3D,
            PropertyDomain::Light3D,
            PropertyDomain::Particle,
            PropertyDomain::Stabilization,
        ] {
            assert!(domains.contains(&required), "missing domain {required:?}");
        }

        let effect_params = PropertyRegistry::effect_parameters();
        assert!(!effect_params.is_empty());
        let covered_effects: HashSet<&str> = effect_params.iter().map(|m| m.effect_type).collect();
        for effect_id in EFFECTS {
            if *effect_id == "gpu-invert" {
                continue;
            }
            assert!(
                covered_effects.contains(effect_id),
                "effect `{effect_id}` has no registry parameter metadata"
            );
        }
        for meta in &effect_params {
            let full = format!("effect:{}:e1:{}", meta.effect_type, meta.param_key);
            let parsed = PropertyRegistry::parse_id(&full).expect("effect param parses");
            assert_eq!(PropertyRegistry::canonical_key(&parsed), full);
        }
    }

    #[test]
    fn layer_style_and_path_vertex_roundtrip() {
        for key in [
            "pathVertex:3:positionX",
            "pathVertex:0:outY",
            "layerStyle:dropShadow:ds1:distance",
            "dropShadow.distance",
            "bevel.depth",
            "maskExpansion",
            "timeRemap",
            "textPathFirstMargin",
            "textPathLastMargin",
            "textAnimator:a1:positionX",
            "textAnimator:a1:position",
            "textAnimator:a1:fillColor",
            "textAnimator:a1:blur",
            "textSelector:a1:r1:start",
            "textSelector:a1:r1:offset",
            "textSelector:a1:w1:wigglesPerSecond",
        ] {
            let id = PropertyRegistry::parse_id(key).unwrap_or_else(|| panic!("parse {key}"));
            assert_eq!(PropertyRegistry::canonical_key(&id), key);
        }
        assert_eq!(PropertyRegistry::parse_id("textAnimator:a1:unknown"), None);
        assert_eq!(PropertyRegistry::parse_id("textSelector:a1:r1:bogus"), None);
    }
}
