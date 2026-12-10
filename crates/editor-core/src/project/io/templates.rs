use super::super::{ProjectError, refuse, types::Project};
use super::helpers::{object, string};
use super::read::composition;
use super::write::composition_to_value;
use serde_json::{Map, Value, json};

/// The `format` a Motion Graphics Template package declares.
pub const TEMPLATE_PACKAGE_FORMAT: &str = "video-editor-template";

/// `compositionControls`: `{ version: 1, controls: [{ id, name, targetItemId, property, kind,
/// defaultValue }] }`, the controls a Motion Graphics Template promotes.
pub(super) fn composition_controls(
    v: Option<&Value>,
    what: &str,
) -> Result<Vec<crate::template::PromotedControl>, ProjectError> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let map = v.as_object().ok_or_else(|| {
        refuse(format!(
            "{what} has template controls that are not a `{{ version, controls }}` object"
        ))
    })?;
    match map.get("version").and_then(Value::as_u64) {
        Some(1) => {}
        other => {
            return Err(refuse(format!(
                "{what} has controls of version {other:?}, which v2 does not read"
            )));
        }
    }
    let list = map
        .get("controls")
        .and_then(Value::as_array)
        .ok_or_else(|| refuse(format!("{what} has controls with no `controls` list")))?;
    let mut out: Vec<crate::template::PromotedControl> = Vec::new();
    for entry in list {
        let control = object(entry, what)?;
        let id = string(control, "id", what)?.to_string();
        let key = string(control, "property", what)?;
        let property = crate::template::parse_property(key).ok_or_else(|| {
            refuse(format!(
                "{what} promotes `{key}` in the control `{id}`, which a template cannot promote"
            ))
        })?;
        let kind = control
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if kind != crate::template::kind_key(&property) {
            return Err(refuse(format!(
                "{what}: the control `{id}` is of kind `{kind}`, not the kind of `{key}`"
            )));
        }
        let default_value = control
            .get("defaultValue")
            .and_then(control_value_of)
            .and_then(|v| v.to_property(property.kind()))
            .ok_or_else(|| {
                refuse(format!(
                    "{what}: the control `{id}` has a default that does not fit `{key}`"
                ))
            })?;
        if out.iter().any(|c| c.id == id) {
            return Err(refuse(format!("{what} has two controls `{id}`")));
        }
        out.push(crate::template::PromotedControl {
            id,
            name: control
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            target_item_id: string(control, "targetItemId", what)?.to_string(),
            property,
            default_value,
        });
    }
    Ok(out)
}

pub(super) fn composition_controls_to_value(
    controls: &[crate::template::PromotedControl],
) -> Value {
    let list: Vec<Value> = controls
        .iter()
        .map(|c| {
            json!({
                "id": c.id,
                "name": c.name,
                "targetItemId": c.target_item_id,
                "property": crate::template::property_key(&c.property).unwrap_or_default(),
                "kind": crate::template::kind_key(&c.property),
                "defaultValue": crate::template::ControlValue::from_property(&c.default_value)
                    .map_or(Value::Null, |v| control_value_to_json(&v)),
            })
        })
        .collect();
    json!({ "version": 1, "controls": list })
}

pub(super) fn control_value_of(v: &Value) -> Option<crate::template::ControlValue> {
    use crate::template::ControlValue;
    Some(match v {
        Value::String(s) => ControlValue::Text(s.clone()),
        Value::Bool(b) => ControlValue::Bool(*b),
        Value::Number(n) => ControlValue::Number(n.as_f64()?),
        Value::Array(list) => ControlValue::Numbers(
            list.iter()
                .map(Value::as_f64)
                .collect::<Option<Vec<f64>>>()?,
        ),
        _ => return None,
    })
}

pub(super) fn control_value_to_json(v: &crate::template::ControlValue) -> Value {
    use crate::template::ControlValue;
    match v {
        ControlValue::Text(s) => Value::String(s.clone()),
        ControlValue::Number(n) => json!(n),
        ControlValue::Bool(b) => Value::Bool(*b),
        ControlValue::Numbers(list) => json!(list),
    }
}

pub(super) fn control_overrides(
    map: &Map<String, Value>,
    what: &str,
) -> Result<std::collections::BTreeMap<String, crate::template::ControlValue>, ProjectError> {
    let mut out = std::collections::BTreeMap::new();
    let Some(v) = map
        .get("compositionControlOverrides")
        .filter(|v| !v.is_null())
    else {
        return Ok(out);
    };
    let entries = v.as_object().ok_or_else(|| {
        refuse(format!(
            "{what} has `compositionControlOverrides` that is not an object"
        ))
    })?;
    for (id, value) in entries {
        let value = control_value_of(value).ok_or_else(|| {
            refuse(format!(
                "{what} overrides the control `{id}` with {value}, which is not a control value"
            ))
        })?;
        out.insert(id.clone(), value);
    }
    Ok(out)
}

/// A Motion Graphics Template package: the template composition `root`, every composition it
/// nests, and the media they draw, as JSON. `name` is what template browsers list it as.
pub fn template_package_to_json(
    project: &Project,
    root: &str,
    name: &str,
) -> Result<String, ProjectError> {
    if !project.compositions.contains_key(root) {
        return Err(refuse(format!("the composition `{root}` is not there")));
    }
    let ids = crate::template::closure(project, root);
    let compositions: Vec<Value> = ids
        .iter()
        .filter_map(|id| {
            project
                .compositions
                .get(id)
                .map(|c| composition_to_value(id, c))
        })
        .collect();
    let media: Map<String, Value> = crate::template::media_of(project, &ids)
        .into_iter()
        .map(|(id, path)| (id, Value::String(path)))
        .collect();
    serde_json::to_string_pretty(&json!({
        "format": TEMPLATE_PACKAGE_FORMAT,
        "version": 1,
        "name": name,
        "root": root,
        "compositions": compositions,
        "media": media,
    }))
    .map_err(|e| refuse(format!("the template package did not serialize: {e}")))
}

pub fn parse_template_package(
    json: &str,
) -> Result<crate::template::TemplatePackage, ProjectError> {
    let value: Value = serde_json::from_str(json)
        .map_err(|e| refuse(format!("the template package is not JSON: {e}")))?;
    let what = "the template package";
    let map = object(&value, what)?;
    if map.get("format").and_then(Value::as_str) != Some(TEMPLATE_PACKAGE_FORMAT) {
        return Err(refuse(format!(
            "{what} is not a `{TEMPLATE_PACKAGE_FORMAT}` file"
        )));
    }
    if map.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(refuse(format!("{what} has a version v2 does not read")));
    }
    let name = string(map, "name", what)?.to_string();
    let root = string(map, "root", what)?.to_string();
    let mut warnings = Vec::new();
    let mut compositions = Vec::new();
    for entry in map
        .get("compositions")
        .and_then(Value::as_array)
        .ok_or_else(|| refuse(format!("{what} has no `compositions` list")))?
    {
        compositions.push(composition(entry, &mut warnings)?);
    }
    if !compositions.iter().any(|(id, _)| *id == root) {
        return Err(refuse(format!(
            "{what} does not hold its composition `{root}`"
        )));
    }
    let mut media = std::collections::BTreeMap::new();
    if let Some(entries) = map.get("media").and_then(Value::as_object) {
        for (id, path) in entries {
            let path = path
                .as_str()
                .ok_or_else(|| refuse(format!("{what} has a media path that is not a string")))?;
            media.insert(id.clone(), path.to_string());
        }
    }
    Ok(crate::template::TemplatePackage {
        name,
        root,
        compositions,
        media,
    })
}
