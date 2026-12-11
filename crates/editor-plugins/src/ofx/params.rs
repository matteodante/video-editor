//! Typed OpenFX 1.5 parameter descriptors and `PropertyRegistry` / `PropertyId::Effect` mapping.
//!
//! Every exposed OpenFX parameter (`Double`, `Int`, `Boolean`, `Rgba`, `Rgb`, `Double2D`,
//! `Choice`, `String`, `Group`) maps cleanly onto [`editor_types::property::PropertyId::Effect`]
//! so users, keyframe lanes, and expressions can animate any parameter exposed by an OpenFX plugin.

use editor_types::property::{PropertyDomain, PropertyId, PropertyKind, PropertyValue};
use serde::{Deserialize, Serialize};

/// Supported OpenFX 1.5 parameter types mapped to typed inspector controls & keyframe lanes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OfxParamType {
    Double,
    Int,
    Boolean,
    Rgba,
    Rgb,
    Double2D,
    Choice,
    String,
    Group,
}

impl OfxParamType {
    /// Parses an OpenFX `kOfxParamType*` string into a typed [`OfxParamType`].
    pub fn from_ofx_type(raw: &str) -> Option<Self> {
        match raw {
            "OfxParamTypeDouble" => Some(Self::Double),
            "OfxParamTypeInteger" => Some(Self::Int),
            "OfxParamTypeBoolean" => Some(Self::Boolean),
            "OfxParamTypeRGBA" => Some(Self::Rgba),
            "OfxParamTypeRGB" => Some(Self::Rgb),
            "OfxParamTypeDouble2D" | "OfxParamTypeInteger2D" => Some(Self::Double2D),
            "OfxParamTypeChoice" => Some(Self::Choice),
            "OfxParamTypeString" | "OfxParamTypeCustom" => Some(Self::String),
            "OfxParamTypeGroup" | "OfxParamTypePage" => Some(Self::Group),
            _ => None,
        }
    }

    pub fn as_ofx_type(self) -> &'static str {
        match self {
            Self::Double => "OfxParamTypeDouble",
            Self::Int => "OfxParamTypeInteger",
            Self::Boolean => "OfxParamTypeBoolean",
            Self::Rgba => "OfxParamTypeRGBA",
            Self::Rgb => "OfxParamTypeRGB",
            Self::Double2D => "OfxParamTypeDouble2D",
            Self::Choice => "OfxParamTypeChoice",
            Self::String => "OfxParamTypeString",
            Self::Group => "OfxParamTypeGroup",
        }
    }

    /// Maps the OpenFX parameter type onto `editor-types`'s [`PropertyKind`].
    pub fn property_kind(self) -> Option<PropertyKind> {
        match self {
            Self::Double | Self::Int => Some(PropertyKind::Scalar),
            Self::Boolean => Some(PropertyKind::Bool),
            Self::Rgba => Some(PropertyKind::ColorRgba),
            Self::Rgb => Some(PropertyKind::Vec3),
            Self::Double2D => Some(PropertyKind::Vec2),
            Self::Choice => Some(PropertyKind::Enum),
            Self::String => Some(PropertyKind::Text),
            Self::Group => None,
        }
    }
}

/// Typed runtime value for an OpenFX 1.5 parameter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum OfxParamValue {
    Double(f64),
    Int(i32),
    Boolean(bool),
    Rgba([f64; 4]),
    Rgb([f64; 3]),
    Double2D([f64; 2]),
    Choice(i32),
    String(String),
}

impl OfxParamValue {
    pub fn to_property_value(&self) -> PropertyValue {
        match self {
            Self::Double(v) => PropertyValue::Scalar(*v),
            Self::Int(v) => PropertyValue::Scalar(f64::from(*v)),
            Self::Boolean(v) => PropertyValue::Bool(*v),
            Self::Rgba(c) => {
                PropertyValue::ColorRgba([c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32])
            }
            Self::Rgb(c) => PropertyValue::Vec3(*c),
            Self::Double2D(v) => PropertyValue::Vec2(*v),
            Self::Choice(i) => PropertyValue::Enum(i.to_string()),
            Self::String(s) => PropertyValue::Text(s.clone()),
        }
    }

    pub fn from_property_value(param_type: OfxParamType, value: &PropertyValue) -> Option<Self> {
        match (param_type, value) {
            (OfxParamType::Double, PropertyValue::Scalar(v)) => Some(Self::Double(*v)),
            (OfxParamType::Int, PropertyValue::Scalar(v)) => Some(Self::Int(v.round() as i32)),
            (OfxParamType::Boolean, PropertyValue::Bool(v)) => Some(Self::Boolean(*v)),
            (OfxParamType::Boolean, PropertyValue::Scalar(v)) => Some(Self::Boolean(*v >= 0.5)),
            (OfxParamType::Rgba, PropertyValue::ColorRgba(c)) => Some(Self::Rgba([
                f64::from(c[0]),
                f64::from(c[1]),
                f64::from(c[2]),
                f64::from(c[3]),
            ])),
            (OfxParamType::Rgb, PropertyValue::Vec3(c)) => Some(Self::Rgb(*c)),
            (OfxParamType::Rgb, PropertyValue::ColorRgba(c)) => Some(Self::Rgb([
                f64::from(c[0]),
                f64::from(c[1]),
                f64::from(c[2]),
            ])),
            (OfxParamType::Double2D, PropertyValue::Vec2(v)) => Some(Self::Double2D(*v)),
            (OfxParamType::Choice, PropertyValue::Enum(s)) => {
                s.parse::<i32>().ok().map(Self::Choice)
            }
            (OfxParamType::Choice, PropertyValue::Scalar(v)) => {
                Some(Self::Choice(v.round() as i32))
            }
            (OfxParamType::String, PropertyValue::Text(s)) => Some(Self::String(s.clone())),
            _ => None,
        }
    }
}

/// Auto-generated typed parameter descriptor extracted during `OfxImageEffectActionDescribeInContext`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfxParamDescriptor {
    pub name: String,
    pub label: String,
    pub script_name: String,
    pub hint: String,
    pub param_type: OfxParamType,
    pub parent_group: Option<String>,
    pub default_value: Option<OfxParamValue>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub display_min: Option<f64>,
    pub display_max: Option<f64>,
    pub increment: Option<f64>,
    pub choices: Vec<String>,
    pub animatable: bool,
    pub secret: bool,
    pub enabled: bool,
}

/// Sanitizes an OpenFX plugin identifier into a colon-free `gpu_effect_type` segment compatible
/// with `PropertyRegistry::parse_id("effect:<gpu_effect_type>:<effect_id>:<param_key>")`.
pub fn ofx_effect_type_key(plugin_id: &str) -> String {
    let sanitized: String = plugin_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() {
        "ofx.unknown".to_owned()
    } else {
        format!("ofx.{sanitized}")
    }
}

/// Sanitizes an OpenFX parameter name into a colon-free `param_key` segment.
pub fn ofx_param_key(name: &str) -> String {
    let sanitized: String = name
        .chars()
        .map(|c| if c == ':' { '_' } else { c })
        .collect();
    if sanitized.is_empty() {
        "param".to_owned()
    } else {
        sanitized
    }
}

/// Mapping of an OpenFX parameter onto `PropertyRegistry` (`PropertyId::Effect`).
#[derive(Clone, Debug, PartialEq)]
pub struct OfxPropertyBinding {
    pub property_id: PropertyId,
    pub canonical_key: String,
    pub domain: PropertyDomain,
    pub kind: PropertyKind,
    pub animatable: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl OfxParamDescriptor {
    /// Builds the [`OfxPropertyBinding`] connecting this OpenFX parameter to
    /// [`PropertyId::Effect`] for keyframing and expression evaluation.
    ///
    /// Returns `None` for non-value layout containers such as [`OfxParamType::Group`].
    pub fn property_binding(&self, plugin_id: &str, effect_id: &str) -> Option<OfxPropertyBinding> {
        let kind = self.param_type.property_kind()?;
        let gpu_effect_type = ofx_effect_type_key(plugin_id);
        let clean_effect_id: String = effect_id
            .chars()
            .map(|c| if c == ':' { '_' } else { c })
            .collect();
        let param_key = ofx_param_key(&self.name);
        let canonical_key = format!("effect:{gpu_effect_type}:{clean_effect_id}:{param_key}");
        Some(OfxPropertyBinding {
            property_id: PropertyId::Effect {
                gpu_effect_type,
                effect_id: clean_effect_id,
                param_key,
            },
            canonical_key,
            domain: PropertyDomain::Effect,
            kind,
            animatable: self.animatable && !self.secret,
            min: self.min,
            max: self.max,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_all_ofx_param_types_to_property_bindings() {
        let cases = [
            (OfxParamType::Double, Some(PropertyKind::Scalar)),
            (OfxParamType::Int, Some(PropertyKind::Scalar)),
            (OfxParamType::Boolean, Some(PropertyKind::Bool)),
            (OfxParamType::Rgba, Some(PropertyKind::ColorRgba)),
            (OfxParamType::Rgb, Some(PropertyKind::Vec3)),
            (OfxParamType::Double2D, Some(PropertyKind::Vec2)),
            (OfxParamType::Choice, Some(PropertyKind::Enum)),
            (OfxParamType::String, Some(PropertyKind::Text)),
            (OfxParamType::Group, None),
        ];
        for (ty, expected) in cases {
            let desc = OfxParamDescriptor {
                name: "gain".into(),
                label: "Gain".into(),
                script_name: "gain".into(),
                hint: String::new(),
                param_type: ty,
                parent_group: None,
                default_value: None,
                min: Some(0.0),
                max: Some(4.0),
                display_min: Some(0.0),
                display_max: Some(4.0),
                increment: Some(0.01),
                choices: Vec::new(),
                animatable: true,
                secret: false,
                enabled: true,
            };
            let binding = desc.property_binding("org.editor.ofx.gain", "fx-1");
            assert_eq!(binding.as_ref().map(|b| b.kind), expected);
            if let Some(b) = binding {
                assert_eq!(b.canonical_key, "effect:ofx.org.editor.ofx.gain:fx-1:gain");
                assert_eq!(b.domain, PropertyDomain::Effect);
            }
        }
    }
}
