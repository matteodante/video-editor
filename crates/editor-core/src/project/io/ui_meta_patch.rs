use std::collections::HashSet;

use serde_json::{Map, Value};

use super::ui_meta_io::{
    extract_composition_meta, extract_item_meta, extract_timeline_collections, parse_timestamp,
    value_to_i64,
};
use crate::commands::SessionError;
use crate::project::Project;
use crate::ui_meta::{
    ExtensionOverlayMap, ItemDisplayMeta, OverlayEntry, ProjectEnvelopeMeta, SessionUiMeta,
    TimelineInOutMeta, TrackDisplayMeta, item_exists_in_project, track_exists_in_project,
};

pub(crate) fn update_ui_meta_from_tracks_json(
    ui_meta: &mut SessionUiMeta,
    comp_id: Option<&str>,
    tracks_json: &str,
) {
    let Ok(val) = serde_json::from_str::<Value>(tracks_json) else {
        return;
    };
    let Some(list) = val.as_array() else {
        return;
    };
    let scope = comp_id.map(str::to_owned);
    for entry in list {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str) else {
            continue;
        };
        let key = (scope.clone(), id.to_owned());
        let existing = ui_meta.tracks.entry(key.clone()).or_default();
        replace_track_meta_from_obj(existing, obj);
        if existing.is_empty() {
            ui_meta.tracks.remove(&key);
        }
    }
}

pub(crate) fn update_ui_meta_from_insert_items_json(
    ui_meta: &mut SessionUiMeta,
    comp_id: Option<&str>,
    items_json: &str,
) {
    let Ok(val) = serde_json::from_str::<Value>(items_json) else {
        return;
    };
    let Some(list) = val.as_array() else {
        return;
    };
    let scope = comp_id.map(str::to_owned);
    for entry in list {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str) else {
            continue;
        };
        let key = (scope.clone(), id.to_owned());
        let imeta = extract_item_meta(obj);
        if imeta.is_empty() {
            ui_meta.items.remove(&key);
        } else {
            ui_meta.items.insert(key, imeta);
        }
    }
}

pub(crate) fn update_ui_meta_from_patch_items_json(
    ui_meta: &mut SessionUiMeta,
    overlays: &mut ExtensionOverlayMap,
    comp_id: Option<&str>,
    patches_json: &str,
) {
    let Ok(val) = serde_json::from_str::<Value>(patches_json) else {
        return;
    };
    let Some(list) = val.as_array() else {
        return;
    };
    let scope = comp_id.map(str::to_owned);
    for entry in list {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str) else {
            continue;
        };
        let key = (scope.clone(), id.to_owned());
        if obj.contains_key("label")
            || obj.contains_key("sourceDuration")
            || obj.contains_key("transcriptCaptions")
        {
            let existing = ui_meta.items.entry(key.clone()).or_default();
            patch_item_meta_from_obj(existing, obj);
            if existing.is_empty() {
                ui_meta.items.remove(&key);
            }
        }
        if let Some(sr_val) = obj.get("shadowRemoval") {
            if sr_val.is_null() {
                overlays.clear_prefix(comp_id, id, "shadowRemoval");
            } else {
                prune_settled_shadow_pending_overlay(overlays, comp_id, id, sr_val);
            }
        }
    }
}

fn prune_settled_shadow_pending_overlay(
    overlays: &mut ExtensionOverlayMap,
    comp_id: Option<&str>,
    item_id: &str,
    sr_val: &Value,
) {
    let Some(pieces) = sr_val.get("pieces").and_then(Value::as_array) else {
        return;
    };
    let settled: HashSet<&str> = pieces
        .iter()
        .filter_map(|p| p.get("jobId").and_then(Value::as_str))
        .collect();
    if settled.is_empty() {
        return;
    }
    let current = overlays
        .overlays_for_item(comp_id, item_id)
        .into_iter()
        .find_map(|(k, entry)| {
            if k == "shadowRemoval.pending"
                && let OverlayEntry::Set(raw) = entry
            {
                Some(raw.clone())
            } else {
                None
            }
        });
    let Some(raw) = current else {
        return;
    };
    let Ok(mut val) = serde_json::from_str::<Value>(&raw) else {
        return;
    };
    let Some(arr) = val.as_array_mut() else {
        return;
    };
    let before_len = arr.len();
    arr.retain(|entry| {
        entry
            .get("jobId")
            .and_then(Value::as_str)
            .is_none_or(|jid| !settled.contains(jid))
    });
    if arr.len() == before_len {
        return;
    }
    if arr.is_empty() {
        overlays.set(comp_id, item_id, "shadowRemoval.pending", None);
    } else if let Ok(next) = serde_json::to_string(&val) {
        overlays.set(comp_id, item_id, "shadowRemoval.pending", Some(next));
    }
}

pub(crate) fn update_ui_meta_from_imported_template(
    ui_meta: &mut SessionUiMeta,
    package_json: &str,
    imported_ids: &[String],
) {
    let Ok(val) = serde_json::from_str::<Value>(package_json) else {
        return;
    };
    let Some(root_obj) = val.as_object() else {
        return;
    };
    let pkg_name = root_obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let pkg_root = root_obj.get("root").and_then(Value::as_str);
    let Some(comps) = root_obj.get("compositions").and_then(Value::as_array) else {
        return;
    };
    let mut ordered: Vec<(&str, &Map<String, Value>)> = comps
        .iter()
        .filter_map(|entry| {
            let obj = entry.as_object()?;
            let id = obj.get("id").and_then(Value::as_str)?;
            Some((id, obj))
        })
        .collect();
    ordered.sort_by(|a, b| a.0.cmp(b.0));
    for ((orig_id, obj), fresh_id) in ordered.into_iter().zip(imported_ids.iter()) {
        let mut cmeta = extract_composition_meta(obj);
        cmeta.editor_kind = Some(
            cmeta
                .editor_kind
                .unwrap_or_else(|| "composite-2d".to_owned()),
        );
        if pkg_root == Some(orig_id)
            && let Some(name) = pkg_name
        {
            cmeta.name = Some(name.to_owned());
        }
        ui_meta.compositions.insert(fresh_id.clone(), cmeta);
        extract_timeline_collections(obj, Some(fresh_id), ui_meta);
    }
}

pub(crate) fn update_ui_meta_from_composition_json(
    ui_meta: &mut SessionUiMeta,
    composition_json: &str,
) {
    let Ok(val) = serde_json::from_str::<Value>(composition_json) else {
        return;
    };
    let Some(obj) = val.as_object() else {
        return;
    };
    let Some(cid) = obj.get("id").and_then(Value::as_str) else {
        return;
    };
    let cmeta = extract_composition_meta(obj);
    if cmeta.is_empty() {
        ui_meta.compositions.remove(cid);
    } else {
        ui_meta.compositions.insert(cid.to_owned(), cmeta);
    }
    ui_meta.tracks.retain(|(c, _), _| c.as_deref() != Some(cid));
    ui_meta.items.retain(|(c, _), _| c.as_deref() != Some(cid));
    ui_meta
        .separated_vector_properties
        .retain(|(c, _), _| c.as_deref() != Some(cid));
    extract_timeline_collections(obj, Some(cid), ui_meta);
}

pub(crate) fn update_ui_meta_from_item_keyframes_json(
    ui_meta: &mut SessionUiMeta,
    comp_id: Option<&str>,
    item_id: &str,
    keyframes_json: Option<&str>,
) {
    let Some(raw) = keyframes_json else {
        return;
    };
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    let Some(lanes) = val.get("lanes").and_then(Value::as_object) else {
        return;
    };
    for vec_prop in ["position", "scale", "anchor"] {
        if lanes.contains_key(vec_prop) {
            ui_meta.clear_separated_vector_property(comp_id, item_id, vec_prop);
        }
    }
}

pub(crate) fn validate_set_ui_meta(
    project: &Project,
    comp_id: Option<&str>,
    tracks_json: Option<&str>,
    items_json: Option<&str>,
    composition_json: Option<&str>,
    separated_vector_properties_json: Option<&str>,
) -> Result<Vec<String>, SessionError> {
    if tracks_json.is_none()
        && items_json.is_none()
        && composition_json.is_none()
        && separated_vector_properties_json.is_none()
    {
        return Err(SessionError::Invalid {
            reason: "setUiMeta requires at least one metadata section".into(),
        });
    }
    let mut affected = Vec::new();
    if let Some(raw) = tracks_json {
        let entries = parse_keyed_patch_entries(raw, "tracksJson")?;
        for (id, obj) in entries {
            if !track_exists_in_project(project, comp_id, &id) {
                return Err(SessionError::NotFound {
                    what: format!("track `{id}`"),
                });
            }
            validate_track_patch_obj(&obj, &id)?;
            affected.push(id);
        }
    }
    if let Some(raw) = items_json {
        let entries = parse_keyed_patch_entries(raw, "itemsJson")?;
        for (id, obj) in entries {
            if !item_exists_in_project(project, comp_id, &id) {
                return Err(SessionError::NotFound {
                    what: format!("item `{id}`"),
                });
            }
            validate_item_patch_obj(&obj, &id)?;
            affected.push(id);
        }
    }
    if let Some(raw) = composition_json {
        let val: Value = serde_json::from_str(raw).map_err(|e| SessionError::Parse {
            reason: format!("compositionJson is not valid JSON: {e}"),
        })?;
        let obj = val.as_object().ok_or_else(|| SessionError::Invalid {
            reason: "compositionJson must be a JSON object".into(),
        })?;
        validate_comp_patch_obj(obj, comp_id.is_none())?;
        if let Some(cid) = comp_id {
            affected.push(cid.to_owned());
        }
    }
    if let Some(raw) = separated_vector_properties_json {
        let entries = parse_separated_entries(raw)?;
        for (item_id, _) in entries {
            if !item_exists_in_project(project, comp_id, &item_id) {
                return Err(SessionError::NotFound {
                    what: format!("item `{item_id}`"),
                });
            }
            if !affected.contains(&item_id) {
                affected.push(item_id);
            }
        }
    }
    Ok(affected)
}

pub(crate) fn apply_set_ui_meta(
    ui_meta: &mut SessionUiMeta,
    comp_id: Option<&str>,
    tracks_json: Option<&str>,
    items_json: Option<&str>,
    composition_json: Option<&str>,
    separated_vector_properties_json: Option<&str>,
) {
    let scope = comp_id.map(str::to_owned);
    if let Some(raw) = tracks_json
        && let Ok(entries) = parse_keyed_patch_entries(raw, "tracksJson")
    {
        for (id, obj) in entries {
            let key = (scope.clone(), id);
            let existing = ui_meta.tracks.entry(key.clone()).or_default();
            patch_track_meta_from_obj(existing, &obj);
            if existing.is_empty() {
                ui_meta.tracks.remove(&key);
            }
        }
    }
    if let Some(raw) = items_json
        && let Ok(entries) = parse_keyed_patch_entries(raw, "itemsJson")
    {
        for (id, obj) in entries {
            let key = (scope.clone(), id);
            let existing = ui_meta.items.entry(key.clone()).or_default();
            patch_item_meta_from_obj(existing, &obj);
            if existing.is_empty() {
                ui_meta.items.remove(&key);
            }
        }
    }
    if let Some(raw) = composition_json
        && let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(raw)
    {
        match comp_id {
            None => {
                patch_envelope_from_obj(&mut ui_meta.envelope, &obj);
                patch_in_out_from_obj(&mut ui_meta.root_in_out, &obj);
            }
            Some(cid) => {
                let entry = ui_meta.compositions.entry(cid.to_owned()).or_default();
                if let Some(v) = obj.get("name") {
                    entry.name = v.as_str().map(str::to_owned);
                }
                if let Some(v) = obj.get("editorKind") {
                    entry.editor_kind = v.as_str().map(str::to_owned);
                }
                patch_in_out_from_obj(&mut entry.in_out, &obj);
                if entry.is_empty() {
                    ui_meta.compositions.remove(cid);
                }
            }
        }
    }
    if let Some(raw) = separated_vector_properties_json
        && let Ok(entries) = parse_separated_entries(raw)
    {
        for (item_id, props) in entries {
            ui_meta.set_separated_vector_properties(comp_id, &item_id, props);
        }
    }
}

type KeyedPatchEntry = (String, Map<String, Value>);

fn parse_keyed_patch_entries(raw: &str, field: &str) -> Result<Vec<KeyedPatchEntry>, SessionError> {
    let val: Value = serde_json::from_str(raw).map_err(|e| SessionError::Parse {
        reason: format!("{field} is not valid JSON: {e}"),
    })?;
    let mut out = Vec::new();
    match val {
        Value::Array(arr) => {
            for (idx, item) in arr.into_iter().enumerate() {
                let Value::Object(obj) = item else {
                    return Err(SessionError::Invalid {
                        reason: format!("{field}[{idx}] must be an object"),
                    });
                };
                let id = obj
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| SessionError::Invalid {
                        reason: format!("{field}[{idx}].id must be a non-empty string"),
                    })?
                    .to_owned();
                out.push((id, obj));
            }
        }
        Value::Object(map) => {
            for (id, entry) in map {
                if id.is_empty() {
                    return Err(SessionError::Invalid {
                        reason: format!("{field} keys must be non-empty strings"),
                    });
                }
                let Value::Object(obj) = entry else {
                    return Err(SessionError::Invalid {
                        reason: format!("{field}[{id}] must be an object"),
                    });
                };
                out.push((id, obj));
            }
        }
        _ => {
            return Err(SessionError::Invalid {
                reason: format!("{field} must be a JSON array or object"),
            });
        }
    }
    Ok(out)
}

fn parse_separated_entries(raw: &str) -> Result<Vec<(String, Vec<String>)>, SessionError> {
    let val: Value = serde_json::from_str(raw).map_err(|e| SessionError::Parse {
        reason: format!("separatedVectorPropertiesJson is not valid JSON: {e}"),
    })?;
    let mut out = Vec::new();
    match val {
        Value::Object(map) => {
            for (item_id, entry) in map {
                if item_id.is_empty() {
                    return Err(SessionError::Invalid {
                        reason: "separatedVectorPropertiesJson keys must be non-empty strings"
                            .into(),
                    });
                }
                let props = parse_separated_prop_list(&entry, &item_id)?;
                out.push((item_id, props));
            }
        }
        Value::Array(arr) => {
            for (idx, entry) in arr.into_iter().enumerate() {
                let Some(obj) = entry.as_object() else {
                    return Err(SessionError::Invalid {
                        reason: format!("separatedVectorPropertiesJson[{idx}] must be an object"),
                    });
                };
                let item_id = obj
                    .get("itemId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| SessionError::Invalid {
                        reason: format!(
                            "separatedVectorPropertiesJson[{idx}].itemId must be a non-empty string"
                        ),
                    })?
                    .to_owned();
                let props = match obj.get("properties") {
                    Some(v) => parse_separated_prop_list(v, &item_id)?,
                    None => Vec::new(),
                };
                out.push((item_id, props));
            }
        }
        _ => {
            return Err(SessionError::Invalid {
                reason: "separatedVectorPropertiesJson must be a JSON object or array".into(),
            });
        }
    }
    Ok(out)
}

fn parse_separated_prop_list(val: &Value, item_id: &str) -> Result<Vec<String>, SessionError> {
    if val.is_null() {
        return Ok(Vec::new());
    }
    let arr = val.as_array().ok_or_else(|| SessionError::Invalid {
        reason: format!("separatedVectorProperties for `{item_id}` must be an array or null"),
    })?;
    let mut props = Vec::with_capacity(arr.len());
    for entry in arr {
        let s = entry
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| SessionError::Invalid {
                reason: format!(
                    "separatedVectorProperties for `{item_id}` must contain non-empty strings"
                ),
            })?;
        props.push(s.to_owned());
    }
    Ok(props)
}

fn validate_track_patch_obj(obj: &Map<String, Value>, id: &str) -> Result<(), SessionError> {
    for key in ["name", "kind", "color", "parentTrackId"] {
        if let Some(v) = obj.get(key)
            && !v.is_null()
            && !v.is_string()
        {
            return Err(SessionError::Invalid {
                reason: format!("track `{id}`.{key} must be a string or null"),
            });
        }
    }
    if let Some(v) = obj.get("height")
        && !v.is_null()
        && !v.as_f64().is_some_and(|n| n.is_finite() && n > 0.0)
    {
        return Err(SessionError::Invalid {
            reason: format!("track `{id}`.height must be a finite positive number or null"),
        });
    }
    for key in ["isGroup", "isCollapsed"] {
        if let Some(v) = obj.get(key)
            && !v.is_null()
            && !v.is_boolean()
        {
            return Err(SessionError::Invalid {
                reason: format!("track `{id}`.{key} must be a boolean or null"),
            });
        }
    }
    Ok(())
}

fn validate_item_patch_obj(obj: &Map<String, Value>, id: &str) -> Result<(), SessionError> {
    if let Some(v) = obj.get("label")
        && !v.is_null()
        && !v.is_string()
    {
        return Err(SessionError::Invalid {
            reason: format!("item `{id}`.label must be a string or null"),
        });
    }
    if let Some(v) = obj.get("sourceDuration")
        && !v.is_null()
        && !v.as_f64().is_some_and(|n| n.is_finite() && n >= 0.0)
    {
        return Err(SessionError::Invalid {
            reason: format!(
                "item `{id}`.sourceDuration must be a finite non-negative number or null"
            ),
        });
    }
    Ok(())
}

fn validate_comp_patch_obj(obj: &Map<String, Value>, is_root: bool) -> Result<(), SessionError> {
    let str_keys: &[&str] = if is_root {
        &["id", "name", "description", "thumbnailId"]
    } else {
        &["name", "editorKind"]
    };
    for key in str_keys {
        if let Some(v) = obj.get(*key)
            && !v.is_null()
            && !v.is_string()
        {
            return Err(SessionError::Invalid {
                reason: format!("compositionJson.{key} must be a string or null"),
            });
        }
    }
    if is_root {
        for key in ["createdAt", "updatedAt"] {
            if let Some(v) = obj.get(key)
                && !v.is_null()
                && parse_timestamp(v).is_none()
            {
                return Err(SessionError::Invalid {
                    reason: format!("compositionJson.{key} must be an integer, string, or null"),
                });
            }
        }
        if let Some(v) = obj.get("duration")
            && !v.is_null()
            && !v.as_f64().is_some_and(|n| n.is_finite() && n >= 0.0)
        {
            return Err(SessionError::Invalid {
                reason: "compositionJson.duration must be a finite non-negative number or null"
                    .into(),
            });
        }
    }
    let in_pt = validate_opt_in_out_frame(obj.get("inPoint"), "inPoint")?;
    let out_pt = validate_opt_in_out_frame(obj.get("outPoint"), "outPoint")?;
    if let (Some(i), Some(o)) = (in_pt, out_pt)
        && i >= o
    {
        return Err(SessionError::Invalid {
            reason: "inPoint must be less than outPoint".into(),
        });
    }
    if let Some(v) = obj.get("autoMark")
        && !v.is_null()
        && !matches!(v.as_str(), Some("in" | "out"))
    {
        return Err(SessionError::Invalid {
            reason: "autoMark must be \"in\", \"out\", or null".into(),
        });
    }
    Ok(())
}

fn validate_opt_in_out_frame(val: Option<&Value>, key: &str) -> Result<Option<i64>, SessionError> {
    let Some(v) = val else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(None);
    }
    let frame = value_to_i64(v).ok_or_else(|| SessionError::Invalid {
        reason: format!("{key} must be an integer >= 0 or null"),
    })?;
    if frame < 0 {
        return Err(SessionError::Invalid {
            reason: format!("{key} must be >= 0"),
        });
    }
    Ok(Some(frame))
}

fn replace_track_meta_from_obj(meta: &mut TrackDisplayMeta, obj: &Map<String, Value>) {
    if let Some(v) = obj.get("name") {
        meta.name = v.as_str().map(str::to_owned);
    }
    if let Some(v) = obj.get("kind") {
        meta.kind = v.as_str().map(str::to_owned);
    }
    if let Some(v) = obj.get("height") {
        meta.height = v.as_f64().filter(|n| n.is_finite() && *n > 0.0);
    }
    meta.color = obj.get("color").and_then(Value::as_str).map(str::to_owned);
    meta.is_group = obj.get("isGroup").and_then(Value::as_bool);
    meta.is_collapsed = obj.get("isCollapsed").and_then(Value::as_bool);
    meta.parent_track_id = obj
        .get("parentTrackId")
        .and_then(Value::as_str)
        .map(str::to_owned);
}

fn patch_track_meta_from_obj(meta: &mut TrackDisplayMeta, obj: &Map<String, Value>) {
    if let Some(v) = obj.get("name") {
        meta.name = v.as_str().map(str::to_owned);
    }
    if let Some(v) = obj.get("kind") {
        meta.kind = v.as_str().map(str::to_owned);
    }
    if let Some(v) = obj.get("height") {
        meta.height = v.as_f64().filter(|n| n.is_finite() && *n > 0.0);
    }
    if let Some(v) = obj.get("color") {
        meta.color = v.as_str().map(str::to_owned);
    }
    if let Some(v) = obj.get("isGroup") {
        meta.is_group = v.as_bool();
    }
    if let Some(v) = obj.get("isCollapsed") {
        meta.is_collapsed = v.as_bool();
    }
    if let Some(v) = obj.get("parentTrackId") {
        meta.parent_track_id = v.as_str().map(str::to_owned);
    }
}

fn patch_item_meta_from_obj(meta: &mut ItemDisplayMeta, obj: &Map<String, Value>) {
    if let Some(v) = obj.get("label") {
        meta.label = v.as_str().map(str::to_owned);
    }
    if let Some(v) = obj.get("sourceDuration") {
        let kind = obj.get("type").and_then(Value::as_str);
        if kind.is_none() || matches!(kind, Some("audio" | "composition")) {
            meta.source_duration = v.as_f64().filter(|n| n.is_finite() && *n >= 0.0);
        }
    }
    if let Some(v) = obj.get("transcriptCaptions") {
        meta.transcript_captions_json = if v.is_null() {
            None
        } else {
            serde_json::to_string(v).ok()
        };
    }
}

fn patch_envelope_from_obj(env: &mut ProjectEnvelopeMeta, obj: &Map<String, Value>) {
    if let Some(v) = obj.get("id") {
        env.id = v.as_str().map(str::to_owned);
    }
    if let Some(v) = obj.get("name") {
        env.name = v.as_str().map(str::to_owned);
    }
    if let Some(v) = obj.get("description") {
        env.description = v.as_str().map(str::to_owned);
    }
    if let Some(v) = obj.get("createdAt") {
        env.created_at = if v.is_null() {
            None
        } else {
            parse_timestamp(v)
        };
    }
    if let Some(v) = obj.get("updatedAt") {
        env.updated_at = if v.is_null() {
            None
        } else {
            parse_timestamp(v)
        };
    }
    if let Some(v) = obj.get("duration") {
        env.duration = v.as_f64().filter(|n| n.is_finite() && *n >= 0.0);
    }
    if let Some(v) = obj.get("thumbnailId") {
        env.thumbnail_id = v.as_str().map(str::to_owned);
    }
}

fn patch_in_out_from_obj(in_out: &mut TimelineInOutMeta, obj: &Map<String, Value>) {
    if let Some(v) = obj.get("inPoint") {
        in_out.in_point = if v.is_null() { None } else { value_to_i64(v) };
    }
    if let Some(v) = obj.get("outPoint") {
        in_out.out_point = if v.is_null() { None } else { value_to_i64(v) };
    }
    if let Some(v) = obj.get("autoMark") {
        in_out.auto_mark = v
            .as_str()
            .filter(|s| *s == "in" || *s == "out")
            .map(str::to_owned);
    }
}
