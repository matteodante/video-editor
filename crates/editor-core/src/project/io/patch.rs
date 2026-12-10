use super::super::{
    ProjectError, refuse,
    types::{Content, Project, Timeline},
};
use super::read::read_document;
use super::write::project_to_value;
use crate::audio::mixer::Routing;
use crate::keyframes::ItemKeyframes;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// Metadata keys only the engine changes (through `setProjectMetadata`) and writes only when they are not the
/// default: a document patch keeps the engine's copy, and a key's absence is a value.
const ENGINE_METADATA_KEYS: &[&str] = &["workingFormat", "colorManagement"];

/// Mixer fields the engine owns on tracks and items; a prior document's copy never overrides the engine's
/// (an absent key means "default", so merging an old value back would undo a reset).
const ENGINE_TRACK_MIX_KEYS: &[&str] = &["pan", "outputBusId", "sends", "automation"];
const ENGINE_ITEM_MIX_KEYS: &[&str] = &["audioChannelMap"];

pub fn apply_compat_json_patch(
    project: &Project,
    base_json: Option<&str>,
    patch_json: &str,
) -> Result<(Project, String), ProjectError> {
    let mut root: Value = match base_json {
        Some(raw) => serde_json::from_str(raw).map_err(|e| refuse(format!("not JSON: {e}")))?,
        None => project_to_value(project),
    };
    let patch: Value = serde_json::from_str(patch_json)
        .map_err(|e| refuse(format!("a patch that is not JSON: {e}")))?;
    let ops = patch["ops"]
        .as_array()
        .ok_or_else(|| refuse("a patch without `ops`"))?;
    for op in ops {
        apply_json_op(&mut root, op)?;
    }
    let mut next = read_document(&root, None)?;
    keep_engine_owned(project, &mut next);
    next.warn_routing();
    let next_json =
        serde_json::to_string(&root).map_err(|e| refuse(format!("serialize patch result: {e}")))?;
    Ok((next, next_json))
}

/// The parts of the project a JSON patch writes, read before it is applied so the session can keep them for undo.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct PatchTargets {
    pub(crate) metadata: bool,
    pub(crate) master_bus_db: bool,
    pub(crate) bus_audio_eq: bool,
    pub(crate) root_timeline: bool,
    pub(crate) compositions: std::collections::BTreeSet<String>,
}

/// Which parts of the project `patch_json` writes. Only its JSON syntax is checked here: [`apply_compat_json_patch`]
/// refuses the ops it cannot apply.
pub(crate) fn patch_targets(patch_json: &str) -> Result<PatchTargets, String> {
    let parsed: Value =
        serde_json::from_str(patch_json).map_err(|e| format!("invalid patch JSON: {e}"))?;
    let mut targets = PatchTargets::default();
    if let Some(ops) = parsed.get("ops").and_then(Value::as_array) {
        for op in ops {
            let kind = op.get("op").and_then(Value::as_str);
            if kind == Some("set") {
                match op.get("key").and_then(Value::as_str) {
                    Some("metadata") => targets.metadata = true,
                    Some("masterBusDb") => targets.master_bus_db = true,
                    Some("busAudioEq") => targets.bus_audio_eq = true,
                    _ => targets.root_timeline = true,
                }
            } else if let Some(cid) = op.get("composition").and_then(Value::as_str) {
                targets.compositions.insert(cid.to_owned());
            } else if op.get("in").and_then(Value::as_str) == Some("compositions") {
                if let Some(cid) = op
                    .get("id")
                    .or_else(|| op.get("value").and_then(|v| v.get("id")))
                    .and_then(Value::as_str)
                {
                    targets.compositions.insert(cid.to_owned());
                }
            } else {
                targets.root_timeline = true;
            }
        }
    }
    Ok(targets)
}

fn apply_json_op(root: &mut Value, op: &Value) -> Result<(), ProjectError> {
    let kind = op["op"]
        .as_str()
        .ok_or_else(|| refuse("an operation without `op`"))?;
    if kind == "set" {
        let key = op["key"]
            .as_str()
            .ok_or_else(|| refuse("a `set` without `key`"))?;
        let value = op
            .get("value")
            .cloned()
            .ok_or_else(|| refuse("a `set` without `value`"))?;
        let slot = match key {
            "metadata" => &mut root["metadata"],
            "tracks" => &mut root["timeline"]["tracks"],
            "masterBusDb" => &mut root["timeline"]["masterBusDb"],
            "busAudioEq" => &mut root["timeline"]["busAudioEq"],
            "audioBuses" => {
                return Err(refuse(
                    "a `set` of `audioBuses`: buses change only through the mixer commands (addAudioBus, \
                     removeAudioBus, updateMixerStrip, setAudioSend)",
                ));
            }
            other => {
                return Err(refuse(format!(
                    "a `set` of `{other}`: only metadata, tracks, masterBusDb, and busAudioEq are set whole"
                )));
            }
        };
        *slot = value;
        return Ok(());
    }
    let collection = op["in"]
        .as_str()
        .ok_or_else(|| refuse(format!("a `{kind}` without `in`")))?;
    if !matches!(
        collection,
        "items" | "tracks" | "transitions" | "keyframes" | "compositions"
    ) {
        return Err(refuse(format!(
            "the collection `{collection}` is not one a patch names"
        )));
    }
    let composition = op.get("composition").and_then(Value::as_str);
    if composition.is_some() && !matches!(collection, "items" | "keyframes" | "transitions") {
        return Err(refuse(format!(
            "a sub-composition has no `{collection}` a patch names"
        )));
    }
    let list_val = match composition {
        None => &mut root["timeline"][collection],
        Some(comp_id) => {
            let comps = root["timeline"]["compositions"]
                .as_array_mut()
                .ok_or_else(|| refuse("the project has no compositions list"))?;
            let comp = comps
                .iter_mut()
                .find(|c| c["id"] == comp_id)
                .ok_or_else(|| refuse(format!("the composition `{comp_id}` is not there")))?;
            &mut comp[collection]
        }
    };
    let list = list_val
        .as_array_mut()
        .ok_or_else(|| refuse(format!("`{collection}` is not a list")))?;
    let key = if collection == "keyframes" {
        "itemId"
    } else {
        "id"
    };
    match kind {
        "upsert" => {
            let value = op
                .get("value")
                .cloned()
                .ok_or_else(|| refuse("an `upsert` without `value`"))?;
            let id = value[key]
                .as_str()
                .ok_or_else(|| refuse(format!("an `upsert` into `{collection}` without `{key}`")))?
                .to_owned();
            if let Some(pos) = list.iter().position(|r| r[key] == id.as_str()) {
                list[pos] = value;
            } else {
                list.push(value);
            }
            Ok(())
        }
        "remove" => {
            let id = op["id"]
                .as_str()
                .ok_or_else(|| refuse("a `remove` without `id`"))?;
            list.retain(|r| r[key] != id);
            Ok(())
        }
        other => Err(refuse(format!("the operation `{other}`"))),
    }
}

/// What only the engine's commands change stays the engine's through a document patch, so a document that is missing
/// it or holds an older copy cannot undo them: the working format and colour management (`setProjectMetadata`), and on the root timeline and
/// each composition both projects have, the buses, each track's routing (pan, output bus, sends, automation), each
/// clip's channel map (the mixer commands) and each item's Expression Controls (`setExpressionControl`), for the
/// tracks and items both have. A track or item the patch adds keeps what the patch says.
fn keep_engine_owned(old: &Project, next: &mut Project) {
    next.working_format = old.working_format;
    next.color_management.clone_from(&old.color_management);
    keep_engine_owned_in(&old.timeline, &mut next.timeline);
    for (id, composition) in &mut next.compositions {
        if let Some(prev) = old.compositions.get(id) {
            keep_engine_owned_in(&prev.timeline, &mut composition.timeline);
        }
    }
}

fn keep_engine_owned_in(old: &Timeline, next: &mut Timeline) {
    next.audio_buses.clone_from(&old.audio_buses);
    let routing: HashMap<&str, &Routing> = old
        .tracks
        .iter()
        .map(|t| (t.id.as_str(), &t.routing))
        .collect();
    for track in &mut next.tracks {
        if let Some(prev) = routing.get(track.id.as_str()) {
            track.routing.clone_from(prev);
        }
    }
    let maps: HashMap<&str, &Option<Vec<u16>>> = old
        .audio
        .iter()
        .map(|a| (a.id.as_str(), &a.channel_map))
        .chain(old.layers.iter().filter_map(|l| match &l.content {
            Content::Video { embedded_audio, .. } => {
                Some((l.id.as_str(), &embedded_audio.channel_map))
            }
            _ => None,
        }))
        .collect();
    for clip in &mut next.audio {
        if let Some(prev) = maps.get(clip.id.as_str()) {
            clip.channel_map.clone_from(prev);
        }
    }
    for layer in &mut next.layers {
        if let Content::Video { embedded_audio, .. } = &mut layer.content
            && let Some(prev) = maps.get(layer.id.as_str())
        {
            embedded_audio.channel_map.clone_from(prev);
        }
    }
    let ids = |t: &Timeline| -> Vec<String> {
        let layers = t.layers.iter().map(|l| &l.id);
        let audio = t.audio.iter().map(|a| &a.id);
        let masks = t.masks.iter().map(|m| &m.id);
        let controllers = t.controllers.iter().map(|c| &c.id);
        let adjustments = t.adjustments.iter().map(|a| &a.id);
        layers
            .chain(audio)
            .chain(masks)
            .chain(controllers)
            .chain(adjustments)
            .cloned()
            .collect()
    };
    let before: std::collections::HashSet<String> = ids(old).into_iter().collect();
    for id in ids(next).into_iter().filter(|id| before.contains(id)) {
        let controls = old
            .keyframes
            .get(&id)
            .map(|k| k.controls.clone())
            .unwrap_or_default();
        match next.keyframes.get_mut(&id) {
            Some(k) => k.controls = controls,
            None if !controls.is_empty() => {
                next.keyframes.insert(
                    id,
                    ItemKeyframes {
                        controls,
                        ..ItemKeyframes::default()
                    },
                );
            }
            None => {}
        }
    }
}

/// Merge non-engine UI metadata from `prior` into an engine-serialized `2.1` project JSON value.
///
/// Engine-owned sections (`schemaVersion`, `metadata` core dimensions, `media`, `revision`, and
/// canonical track/item/transition/keyframe/composition geometry) remain authoritative on `out`,
/// while desktop UI fields (`id`, `name`, `description`, `createdAt`, `updatedAt`, `duration`,
/// `thumbnailId`, `markers`, `zoomLevel`, track heights/names/kinds, item labels, composition
/// display metadata) are preserved losslessly.
pub fn merge_non_engine_metadata(out: &mut Value, prior: &Value) {
    merge_metadata_with_mode(out, prior, false);
}

/// Overlay non-engine desktop UI metadata onto an engine-serialized `2.1` project JSON value.
///
/// Unlike [`merge_non_engine_metadata`], this updates UI-owned fields (project name, description,
/// thumbnail, markers, in/out points, viewport scroll/zoom, track names/heights/locks, item labels,
/// and composition display metadata) while still never overwriting engine-owned schema, timing,
/// transform, effect, or media sections.
pub fn merge_non_engine_metadata_overlay(out: &mut Value, overlay: &Value) {
    merge_metadata_with_mode(out, overlay, true);
}

/// The `revision` the project document `json` records, if it is JSON and records one.
pub fn document_revision(json: &str) -> Option<u64> {
    serde_json::from_str::<Value>(json)
        .ok()?
        .get("revision")
        .and_then(Value::as_u64)
}

/// The project file a save writes: the engine's document `engine_json` with the non-engine metadata of the file it
/// replaces (`prior`, skipped when it is not JSON) merged in, then the editor's own document (`editor`) overlaid,
/// stamped with `revision`, pretty-printed and ending in a newline.
pub fn saved_project_json(
    engine_json: &str,
    prior: Option<&str>,
    editor: Option<&str>,
    revision: u64,
) -> Result<String, String> {
    let mut out: Value =
        serde_json::from_str(engine_json).map_err(|e| format!("parse session json: {e}"))?;
    if let Some(prior) = prior.and_then(|text| serde_json::from_str::<Value>(text).ok()) {
        merge_non_engine_metadata(&mut out, &prior);
    }
    if let Some(editor) = editor {
        let editor: Value =
            serde_json::from_str(editor).map_err(|e| format!("parse ui metadata json: {e}"))?;
        merge_non_engine_metadata_overlay(&mut out, &editor);
    }
    if let Some(obj) = out.as_object_mut() {
        obj.insert("revision".into(), json!(revision));
    }
    let mut formatted =
        serde_json::to_string_pretty(&out).map_err(|e| format!("format project json: {e}"))?;
    formatted.push('\n');
    Ok(formatted)
}

fn merge_metadata_with_mode(out: &mut Value, prior: &Value, overwrite_ui: bool) {
    let (Some(out_obj), Some(prior_obj)) = (out.as_object_mut(), prior.as_object()) else {
        return;
    };

    for (key, val) in prior_obj {
        if matches!(
            key.as_str(),
            "schemaVersion" | "metadata" | "media" | "timeline" | "revision"
        ) {
            continue;
        }
        if overwrite_ui && val.is_null() {
            out_obj.remove(key);
        } else {
            out_obj.insert(key.clone(), val.clone());
        }
    }

    if let (Some(out_meta), Some(prior_meta)) = (
        out_obj.get_mut("metadata").and_then(Value::as_object_mut),
        prior_obj.get("metadata").and_then(Value::as_object),
    ) {
        for (key, val) in prior_meta {
            // The engine writes its keys only when they are not the default, so their absence is a value.
            if !ENGINE_METADATA_KEYS.contains(&key.as_str()) && !out_meta.contains_key(key) {
                out_meta.insert(key.clone(), val.clone());
            }
        }
    }

    if let (Some(out_tl), Some(prior_tl)) = (out_obj.get_mut("timeline"), prior_obj.get("timeline"))
    {
        merge_timeline_metadata(out_tl, prior_tl, overwrite_ui);
    }
}

fn merge_timeline_metadata(out_tl: &mut Value, prior_tl: &Value, overwrite_ui: bool) {
    let (Some(out_obj), Some(prior_obj)) = (out_tl.as_object_mut(), prior_tl.as_object()) else {
        return;
    };

    for (key, val) in prior_obj {
        if matches!(
            key.as_str(),
            "tracks"
                | "items"
                | "transitions"
                | "keyframes"
                | "compositions"
                | "masterBusDb"
                | "busAudioEq"
                | "audioBuses"
                | "id"
                | "fps"
                | "durationInFrames"
                | "width"
                | "height"
                | "backgroundColor"
        ) {
            continue;
        }
        if key == "name" {
            if val.is_string() {
                out_obj.insert(key.clone(), val.clone());
            }
            continue;
        }
        if overwrite_ui {
            if val.is_null() {
                out_obj.remove(key);
            } else {
                out_obj.insert(key.clone(), val.clone());
            }
        } else if !out_obj.contains_key(key) {
            out_obj.insert(key.clone(), val.clone());
        }
    }

    if let (Some(out_tracks), Some(prior_tracks)) = (
        out_obj.get_mut("tracks").and_then(Value::as_array_mut),
        prior_obj.get("tracks").and_then(Value::as_array),
    ) {
        merge_keyed_array(out_tracks, prior_tracks, true, overwrite_ui);
    }

    if let (Some(out_items), Some(prior_items)) = (
        out_obj.get_mut("items").and_then(Value::as_array_mut),
        prior_obj.get("items").and_then(Value::as_array),
    ) {
        merge_keyed_array(out_items, prior_items, false, overwrite_ui);
    }

    if let (Some(out_comps), Some(prior_comps)) = (
        out_obj
            .get_mut("compositions")
            .and_then(Value::as_array_mut),
        prior_obj.get("compositions").and_then(Value::as_array),
    ) {
        let mut by_id: HashMap<&str, &Value> = HashMap::new();
        for comp in prior_comps {
            if let Some(id) = comp.get("id").and_then(Value::as_str) {
                by_id.insert(id, comp);
            }
        }
        for out_comp in out_comps.iter_mut() {
            let Some(id) = out_comp
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_owned)
            else {
                continue;
            };
            if let Some(prior_comp) = by_id.get(id.as_str()) {
                merge_timeline_metadata(out_comp, prior_comp, overwrite_ui);
            }
        }
    }
}

fn is_ui_display_key(key: &str, is_track: bool) -> bool {
    if is_track {
        matches!(key, "name" | "kind" | "height" | "locked" | "syncLock")
    } else {
        matches!(
            key,
            "label" | "src" | "audioSrc" | "thumbnailUrl" | "originId" | "linkedGroupId"
        )
    }
}

/// Whether the engine reads an item's `linkedGroupId` (`linked_group`): a composition clip's and an audio item's.
fn engine_reads_link(item: &Map<String, Value>) -> bool {
    matches!(
        item.get("type").and_then(Value::as_str),
        Some("composition" | "audio")
    )
}

fn merge_keyed_array(
    out_list: &mut [Value],
    prior_list: &[Value],
    preserve_track_kind: bool,
    overwrite_ui: bool,
) {
    let mut by_id: HashMap<&str, &Map<String, Value>> = HashMap::new();
    for entry in prior_list {
        if let Some(obj) = entry.as_object()
            && let Some(id) = obj.get("id").and_then(Value::as_str)
        {
            by_id.insert(id, obj);
        }
    }

    for out_entry in out_list.iter_mut() {
        let Some(out_obj) = out_entry.as_object_mut() else {
            continue;
        };
        let Some(id) = out_obj.get("id").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        let Some(prior_obj) = by_id.get(id.as_str()) else {
            continue;
        };
        for (key, val) in *prior_obj {
            if preserve_track_kind && key == "items" {
                continue;
            }
            if preserve_track_kind && key == "kind" && val.is_string() {
                out_obj.insert(key.clone(), val.clone());
                continue;
            }
            let engine_mix_keys = if preserve_track_kind {
                ENGINE_TRACK_MIX_KEYS
            } else {
                ENGINE_ITEM_MIX_KEYS
            };
            if engine_mix_keys.contains(&key.as_str()) {
                continue;
            }
            // The engine's link stays, set or not, on an item it reads `linkedGroupId` for: the editor changes it
            // through patches, and the file being overwritten can still hold a link the editor removed.
            if !preserve_track_kind && key == "linkedGroupId" && engine_reads_link(out_obj) {
                continue;
            }
            if overwrite_ui && is_ui_display_key(key, preserve_track_kind) {
                if val.is_null() {
                    out_obj.remove(key);
                } else {
                    out_obj.insert(key.clone(), val.clone());
                }
                continue;
            }
            if !out_obj.contains_key(key) {
                out_obj.insert(key.clone(), val.clone());
            }
        }
    }
}
