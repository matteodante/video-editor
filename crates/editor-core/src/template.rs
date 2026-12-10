//! Motion Graphics Templates.
//!
//! A template is a composition with promoted controls: chosen properties of its layers (a text's
//! string and colour, a shape's fill and stroke colour, and any Expression Control but a Layer
//! Control) that each instance of the composition sets on its own. An instance is a composition
//! layer whose `control_overrides` give a value per promoted control; a control it leaves out
//! keeps the template's own value.
//!
//! Rendering expands instances first ([`expand`], called by [`Project::for_render`]): an instance
//! with overrides draws its own copy of the composition with the values written in, so the render
//! graph, its caches, expressions and export all see ordinary compositions. A template travels
//! between projects as a package (`project::io::template_package_to_json` and
//! `parse_template_package`) holding its composition, the compositions it nests and the media they
//! use.

use std::collections::BTreeMap;

use editor_types::property::{ExpressionControlKind, PropertyId, PropertyKind, PropertyValue};

use crate::compose;
use crate::project::{Composition, Content, Project, Timeline};
use crate::property_registry::PropertyRegistry;

/// A property of a template's layer that each instance sets.
#[derive(Clone, Debug, PartialEq)]
pub struct PromotedControl {
    pub id: String,
    pub name: String,
    pub target_item_id: String,
    pub property: PropertyId,
    /// The value the property had when it was promoted; what an instance shows when its
    /// template no longer has the target.
    pub default_value: PropertyValue,
}

/// A control value as project JSON writes it: a string (text, or a colour as `#rrggbb`), a
/// number, a boolean, or a list of numbers (a point). Instances keep their values in this form
/// and type them against their template's controls when they draw, so a value survives its
/// template changing.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum ControlValue {
    Text(String),
    Number(f64),
    Bool(bool),
    Numbers(Vec<f64>),
}

impl ControlValue {
    /// The value as a property of `kind`, or `None` when it does not fit.
    pub fn to_property(&self, kind: PropertyKind) -> Option<PropertyValue> {
        Some(match (self, kind) {
            (Self::Text(text), PropertyKind::Text) => PropertyValue::Text(text.clone()),
            (Self::Text(hex), PropertyKind::ColorRgba) => PropertyValue::ColorRgba(parse_hex(hex)?),
            (Self::Numbers(n), PropertyKind::ColorRgba) if n.len() == 3 || n.len() == 4 => {
                let channel = |i: usize| n.get(i).copied().unwrap_or(1.0) as f32;
                PropertyValue::ColorRgba([channel(0), channel(1), channel(2), channel(3)])
            }
            (Self::Text(id), PropertyKind::Enum) => PropertyValue::Enum(id.clone()),
            (Self::Number(v), PropertyKind::Scalar) => PropertyValue::Scalar(*v),
            (Self::Bool(v), PropertyKind::Bool) => PropertyValue::Bool(*v),
            (Self::Number(v), PropertyKind::Bool) => PropertyValue::Bool(*v != 0.0),
            (Self::Numbers(n), PropertyKind::Vec2) if n.len() == 2 => {
                PropertyValue::Vec2([n.first().copied()?, n.get(1).copied()?])
            }
            (Self::Numbers(n), PropertyKind::Vec3) if n.len() == 3 => {
                PropertyValue::Vec3([n.first().copied()?, n.get(1).copied()?, n.get(2).copied()?])
            }
            _ => return None,
        })
    }

    /// The JSON form of a property value (colours as `#rrggbb`).
    pub fn from_property(value: &PropertyValue) -> Option<Self> {
        Some(match value {
            PropertyValue::Text(text) | PropertyValue::Enum(text) => Self::Text(text.clone()),
            PropertyValue::ColorRgba(_) => Self::Text(hex(compose::rgb(value)?)),
            PropertyValue::Scalar(v) => Self::Number(*v),
            PropertyValue::Bool(v) => Self::Bool(*v),
            PropertyValue::Vec2(v) => Self::Numbers(v.to_vec()),
            PropertyValue::Vec3(v) => Self::Numbers(v.to_vec()),
            PropertyValue::Path(_) => return None,
        })
    }
}

fn parse_hex(text: &str) -> Option<[f32; 4]> {
    let digits = text.strip_prefix('#').unwrap_or(text);
    if digits.len() != 6 || !digits.is_ascii() {
        return None;
    }
    let channel = |i: usize| {
        digits
            .get(i..i + 2)
            .and_then(|pair| u8::from_str_radix(pair, 16).ok())
            .map(|v| f32::from(v) / 255.0)
    };
    Some([channel(0)?, channel(2)?, channel(4)?, 1.0])
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// A template and what it needs, as a package carries it.
#[derive(Clone, Debug, PartialEq)]
pub struct TemplatePackage {
    pub name: String,
    /// The template's composition id; `compositions` holds it and every composition it nests.
    pub root: String,
    pub compositions: Vec<(String, Composition)>,
    pub media: BTreeMap<String, String>,
}

/// Whether a property can be promoted to a template control.
pub fn promotable(property: &PropertyId) -> bool {
    match property {
        PropertyId::SourceText
        | PropertyId::TextColor
        | PropertyId::FillColor
        | PropertyId::StrokeColor => true,
        PropertyId::ExpressionControl { kind, .. } => *kind != ExpressionControlKind::Layer,
        _ => false,
    }
}

/// The key a promoted property has in project JSON: `text.text`, `text.color`,
/// `shape.fillColor`, `shape.strokeColor`, or an Expression Control's registry key
/// (`control:slider:size`).
pub fn property_key(property: &PropertyId) -> Option<String> {
    if !promotable(property) {
        return None;
    }
    Some(match property {
        PropertyId::SourceText => "text.text".into(),
        PropertyId::TextColor => "text.color".into(),
        PropertyId::FillColor => "shape.fillColor".into(),
        PropertyId::StrokeColor => "shape.strokeColor".into(),
        other => PropertyRegistry::canonical_key(other),
    })
}

pub fn parse_property(key: &str) -> Option<PropertyId> {
    let property = match key {
        "text.text" => PropertyId::SourceText,
        "text.color" => PropertyId::TextColor,
        "shape.fillColor" => PropertyId::FillColor,
        "shape.strokeColor" => PropertyId::StrokeColor,
        other => PropertyRegistry::parse_id(other)?,
    };
    promotable(&property).then_some(property)
}

/// The kind the editor shows a promoted control as: `text`, `color`, or the Expression Control's
/// kind (`slider`, `angle`, `point`, `point3d`, `checkbox`).
pub fn kind_key(property: &PropertyId) -> &'static str {
    match property {
        PropertyId::ExpressionControl { kind, .. } => kind.key(),
        PropertyId::SourceText => "text",
        _ => "color",
    }
}

/// The value a promoted property has in a composition, or `None` when its target is gone.
pub fn read(composition: &Composition, control: &PromotedControl) -> Option<PropertyValue> {
    let timeline = &composition.timeline;
    if let PropertyId::ExpressionControl { control_id, .. } = &control.property {
        let k = timeline.keyframes.get(&control.target_item_id)?;
        return k
            .controls
            .iter()
            .find(|c| &c.id == control_id)
            .map(|c| c.value.clone());
    }
    let layer = timeline.layer(&control.target_item_id)?;
    match &layer.content {
        Content::Text(style) if compose::is_text_property(&control.property) => {
            compose::text_property(style, &control.property)
        }
        Content::Shape(style) if compose::is_shape_property(&control.property) => {
            compose::shape_property(style, &control.property)
        }
        _ => None,
    }
}

/// Writes an instance's value into its copy of the template; `false` when the target is gone.
/// A keyframed Expression Control stops animating: the instance's value holds.
pub fn write(
    composition: &mut Composition,
    control: &PromotedControl,
    value: &PropertyValue,
) -> bool {
    let timeline = &mut composition.timeline;
    if let PropertyId::ExpressionControl { control_id, .. } = &control.property {
        let Some(k) = timeline.keyframes.get_mut(&control.target_item_id) else {
            return false;
        };
        let Some(target) = k.controls.iter_mut().find(|c| &c.id == control_id) else {
            return false;
        };
        target.value = value.clone();
        k.lanes.retain(|lane| lane.property != control.property);
        return true;
    }
    let Some(layer) = timeline
        .layers
        .iter_mut()
        .find(|l| l.id == control.target_item_id)
    else {
        return false;
    };
    match &mut layer.content {
        Content::Text(style) if compose::is_text_property(&control.property) => {
            compose::set_text_property(style, &control.property, value);
            true
        }
        Content::Shape(style) if compose::is_shape_property(&control.property) => {
            compose::set_shape_property(style, &control.property, value);
            true
        }
        _ => false,
    }
}

/// Checks a promoted control against its template: the target exists and has the property,
/// and the default has the property's kind.
pub fn validate(composition: &Composition, control: &PromotedControl) -> Result<(), String> {
    if control.id.is_empty() {
        return Err("a template control has no id".into());
    }
    if !promotable(&control.property) {
        return Err(format!(
            "the template control `{}` promotes {}, which a template cannot promote",
            control.id,
            PropertyRegistry::canonical_key(&control.property)
        ));
    }
    if control.default_value.kind() != control.property.kind() {
        return Err(format!(
            "the template control `{}` has a default of the wrong kind",
            control.id
        ));
    }
    if read(composition, control).is_none() {
        return Err(format!(
            "the template control `{}` promotes {} of `{}`, which the composition does not have",
            control.id,
            property_key(&control.property).unwrap_or_default(),
            control.target_item_id
        ));
    }
    Ok(())
}

/// Instances nest at most this deep; project parsing refuses composition cycles, so this only
/// bounds work.
const MAX_NESTING: usize = 32;

/// The project with every instance that overrides controls drawing its own copy of its
/// template, or `None` when no layer overrides any control. A copy's id is
/// `<template id>#<owning timeline>/<instance layer id>` (the root timeline is empty), made
/// unique against the project's own compositions.
pub fn expand(project: &Project) -> Option<Project> {
    let instanced = |t: &Timeline| t.layers.iter().any(|l| !l.control_overrides.is_empty());
    if !instanced(&project.timeline)
        && !project
            .compositions
            .values()
            .any(|c| instanced(&c.timeline))
    {
        return None;
    }
    let mut made = BTreeMap::new();
    let mut out = project.clone();
    expand_timeline(&mut out.timeline, "", project, &mut made, 0);
    let mut ids: Vec<&String> = project.compositions.keys().collect();
    ids.sort();
    for id in ids {
        if let Some(comp) = out.compositions.get_mut(id) {
            expand_timeline(&mut comp.timeline, id, project, &mut made, 0);
        }
    }
    out.compositions.extend(made);
    Some(out)
}

fn expand_timeline(
    timeline: &mut Timeline,
    owner: &str,
    source: &Project,
    made: &mut BTreeMap<String, Composition>,
    depth: usize,
) {
    if depth > MAX_NESTING {
        return;
    }
    for layer in &mut timeline.layers {
        if layer.control_overrides.is_empty() {
            continue;
        }
        let Content::Composition { id, .. } = &mut layer.content else {
            continue;
        };
        let Some(template) = source.compositions.get(id.as_str()) else {
            continue;
        };
        let mut instance_id = format!("{id}#{owner}/{}", layer.id);
        while source.compositions.contains_key(&instance_id) || made.contains_key(&instance_id) {
            instance_id.push('~');
        }
        let mut instance = template.clone();
        for control in &template.controls {
            if let Some(value) = layer
                .control_overrides
                .get(&control.id)
                .and_then(|v| v.to_property(control.property.kind()))
            {
                write(&mut instance, control, &value);
            }
        }
        expand_timeline(
            &mut instance.timeline,
            &instance_id,
            source,
            made,
            depth + 1,
        );
        made.insert(instance_id.clone(), instance);
        *id = instance_id;
    }
}

/// The compositions a template needs: itself and every composition its layers nest, depth
/// first, each once.
pub fn closure(project: &Project, root: &str) -> Vec<String> {
    fn visit(project: &Project, id: &str, out: &mut Vec<String>) {
        if out.iter().any(|seen| seen == id) {
            return;
        }
        let Some(comp) = project.compositions.get(id) else {
            return;
        };
        out.push(id.to_string());
        for layer in comp.timeline.layers() {
            if let Content::Composition { id: nested, .. } = &layer.content {
                visit(project, nested, out);
            }
        }
    }
    let mut out = Vec::new();
    visit(project, root, &mut out);
    out
}

/// The media ids a template's compositions draw.
pub fn media_of(project: &Project, compositions: &[String]) -> BTreeMap<String, String> {
    let mut media = BTreeMap::new();
    for id in compositions {
        let Some(comp) = project.compositions.get(id) else {
            continue;
        };
        for media_id in comp.timeline.referenced_media_ids() {
            if let Some(path) = project.media.get(media_id) {
                media.insert(media_id.to_string(), path.clone());
            }
        }
    }
    media
}

/// What importing a package added to a project: the template's composition id (renamed when
/// the project already had it), every composition added, and the media entries added.
#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    pub root: String,
    pub compositions: Vec<String>,
    pub media: Vec<String>,
}

/// Adds a package's compositions and media to `project`. A composition whose id the project
/// already uses is renamed (`<id>-2`, `<id>-3`, ...) and the layers nesting it follow; a media id
/// the project maps to another file is refused, since layers name media by id.
pub fn import(project: &mut Project, package: &TemplatePackage) -> Result<Imported, String> {
    for (id, path) in &package.media {
        if project.media.get(id).is_some_and(|own| own != path) {
            return Err(format!(
                "the template's media `{id}` is a different file in this project"
            ));
        }
    }
    let mut renamed = BTreeMap::new();
    for (id, _) in &package.compositions {
        let mut fresh = id.clone();
        let mut n = 2;
        while project.compositions.contains_key(&fresh)
            || renamed.values().any(|taken: &String| *taken == fresh)
        {
            fresh = format!("{id}-{n}");
            n += 1;
        }
        renamed.insert(id.clone(), fresh);
    }
    let mut compositions = Vec::new();
    for (id, comp) in &package.compositions {
        let mut comp = comp.clone();
        for layer in &mut comp.timeline.layers {
            if let Content::Composition { id: nested, .. } = &mut layer.content
                && let Some(fresh) = renamed.get(nested.as_str())
            {
                nested.clone_from(fresh);
            }
        }
        let fresh = renamed.get(id).cloned().unwrap_or_else(|| id.clone());
        project.compositions.insert(fresh.clone(), comp);
        compositions.push(fresh);
    }
    let mut media = Vec::new();
    for (id, path) in &package.media {
        if !project.media.contains_key(id) {
            project.media.insert(id.clone(), path.clone());
            media.push(id.clone());
        }
    }
    let root = renamed
        .get(&package.root)
        .cloned()
        .unwrap_or_else(|| package.root.clone());
    Ok(Imported {
        root,
        compositions,
        media,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn promoted_property_keys_roundtrip() {
        for property in [
            PropertyId::SourceText,
            PropertyId::TextColor,
            PropertyId::FillColor,
            PropertyId::StrokeColor,
            PropertyId::ExpressionControl {
                kind: ExpressionControlKind::Slider,
                control_id: "size".into(),
            },
        ] {
            let key = property_key(&property).expect("promotable");
            assert_eq!(parse_property(&key), Some(property));
        }
        assert_eq!(parse_property("x"), None);
        assert_eq!(
            ControlValue::Text("#ff8000".into()).to_property(PropertyKind::ColorRgba),
            Some(PropertyValue::ColorRgba([1.0, 128.0 / 255.0, 0.0, 1.0]))
        );
        assert_eq!(
            ControlValue::from_property(&PropertyValue::ColorRgba([1.0, 128.0 / 255.0, 0.0, 1.0])),
            Some(ControlValue::Text("#ff8000".into()))
        );
        assert_eq!(
            ControlValue::Text("Hi".into()).to_property(PropertyKind::Scalar),
            None
        );
        assert_eq!(parse_property("control:layer:target"), None);
        assert_eq!(
            kind_key(&PropertyId::ExpressionControl {
                kind: ExpressionControlKind::Point3D,
                control_id: "p".into()
            }),
            "point3d"
        );
    }
}
