use std::collections::HashSet;

use serde_json::{Map, Value, json};

use super::patch::{
    ShadowRemovalMap, finalize_saved_project_json, merge_non_engine_metadata,
    merge_non_engine_metadata_overlay,
};
use super::read::from_value;
use super::write::project_to_value;
use crate::commands::SessionError;
use crate::project::{Project, ProjectError, refuse};
use crate::ui_meta::{
    CompositionDisplayMeta, EnvelopeTimestamp, ExtensionOverlayMap, ItemDisplayMeta, OverlayEntry,
    ProjectEnvelopeMeta, SessionUiMeta, TimelineInOutMeta, TrackDisplayMeta,
};

const ENGINE_CORE_ITEM_ROOT_KEYS: &[&str] = &[
    "id",
    "type",
    "trackId",
    "from",
    "durationInFrames",
    "mediaId",
    "sourceWidth",
    "sourceHeight",
    "transform",
    "transform3d",
    "extrusion",
    "collapseTransformations",
    "crop",
    "blendMode",
    "effects",
    "layerStyles",
    "isGuide",
    "enabled",
    "autoOrient",
    "timeRemap",
    "transformParent",
    "motionLayers",
    "motionModifiers",
    "cornerPin",
    "trackMatte",
    "sourceStart",
    "sourceEnd",
    "sourceFps",
    "trimStart",
    "trimEnd",
    "offset",
    "speed",
    "speedCurve",
    "sourceFrameOffset",
    "isReversed",
    "embeddedAudioMuted",
    "fadeIn",
    "fadeOut",
    "volume",
    "audioFadeIn",
    "audioFadeOut",
    "audioFadeInCurve",
    "audioFadeOutCurve",
    "audioFadeInCurveX",
    "audioFadeOutCurveX",
    "audioPitchSemitones",
    "audioPitchCents",
    "audioDucking",
    "audioEq",
    "audioChannelMap",
    "inputColor",
    "look",
    "stabilization",
    "motionBlur",
    "originId",
    "linkedGroupId",
    "compositionId",
    "compositionWidth",
    "compositionHeight",
    "compositionControlOverrides",
    "text",
    "textSpans",
    "textMotion",
    "textAnimators",
    "textPath",
    "shapeType",
    "isMask",
    "maskType",
    "maskMode",
    "metadata",
];

/// A parsed schema 2.1 JSON document kept opaque so callers outside `project::io` can parse
/// `project.json` once and reuse the DOM for `revision`, `Project`, `ShadowRemovalMap`,
/// `SessionUiMeta`, and `saved_project_json` without re-parsing raw JSON text.
pub struct ParsedProjectDocument(Value);

impl ParsedProjectDocument {
    pub fn parse(json: &str) -> Result<Self, ProjectError> {
        let root: Value =
            serde_json::from_str(json).map_err(|e| refuse(format!("not JSON: {e}")))?;
        Ok(Self(root))
    }

    pub fn revision(&self) -> Option<u64> {
        self.0.get("revision").and_then(Value::as_u64)
    }

    pub(crate) fn parse_project(&self) -> Result<Project, ProjectError> {
        from_value(&self.0)
    }

    pub(crate) fn extract_shadow_removals(&self) -> ShadowRemovalMap {
        ShadowRemovalMap::from_value(&self.0)
    }

    pub(crate) fn extract_ui_meta(&self) -> SessionUiMeta {
        extract_ui_meta_from_value(&self.0)
    }

    pub(crate) fn as_value(&self) -> &Value {
        &self.0
    }
}

pub(crate) fn extract_ui_meta_from_value(root: &Value) -> SessionUiMeta {
    let Some(root_obj) = root.as_object() else {
        return SessionUiMeta::default();
    };
    let mut meta = SessionUiMeta {
        envelope: extract_envelope(root_obj),
        ..SessionUiMeta::default()
    };
    if let Some(tl) = root_obj.get("timeline").and_then(Value::as_object) {
        meta.root_in_out = extract_in_out(tl);
        extract_timeline_collections(tl, None, &mut meta);
        if let Some(comps) = tl.get("compositions").and_then(Value::as_array) {
            for comp in comps {
                let Some(comp_obj) = comp.as_object() else {
                    continue;
                };
                let Some(cid) = comp_obj.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let comp_meta = extract_composition_meta(comp_obj);
                if !comp_meta.is_empty() {
                    meta.compositions.insert(cid.to_owned(), comp_meta);
                }
                extract_timeline_collections(comp_obj, Some(cid), &mut meta);
            }
        }
    }
    meta
}

fn extract_envelope(obj: &Map<String, Value>) -> ProjectEnvelopeMeta {
    ProjectEnvelopeMeta {
        id: opt_str(obj, "id"),
        name: opt_str(obj, "name"),
        description: opt_str(obj, "description"),
        created_at: obj.get("createdAt").and_then(parse_timestamp),
        updated_at: obj.get("updatedAt").and_then(parse_timestamp),
        duration: opt_f64(obj, "duration"),
        thumbnail_id: opt_str(obj, "thumbnailId"),
    }
}

pub(super) fn parse_timestamp(val: &Value) -> Option<EnvelopeTimestamp> {
    if let Some(n) = value_to_i64(val) {
        return Some(EnvelopeTimestamp::Int(n));
    }
    val.as_str().map(|s| EnvelopeTimestamp::Text(s.to_owned()))
}

fn extract_in_out(obj: &Map<String, Value>) -> TimelineInOutMeta {
    TimelineInOutMeta {
        in_point: opt_i64(obj, "inPoint"),
        out_point: opt_i64(obj, "outPoint"),
        auto_mark: opt_str(obj, "autoMark").filter(|s| s == "in" || s == "out"),
    }
}

pub(super) fn extract_composition_meta(obj: &Map<String, Value>) -> CompositionDisplayMeta {
    CompositionDisplayMeta {
        name: opt_str(obj, "name"),
        editor_kind: opt_str(obj, "editorKind"),
        in_out: extract_in_out(obj),
    }
}

fn extract_track_meta(obj: &Map<String, Value>) -> TrackDisplayMeta {
    TrackDisplayMeta {
        name: opt_str(obj, "name"),
        kind: opt_str(obj, "kind"),
        height: opt_f64(obj, "height"),
        color: opt_str(obj, "color"),
        is_group: opt_bool(obj, "isGroup"),
        is_collapsed: opt_bool(obj, "isCollapsed"),
        parent_track_id: opt_str(obj, "parentTrackId"),
    }
}

pub(super) fn extract_item_meta(obj: &Map<String, Value>) -> ItemDisplayMeta {
    let kind = obj.get("type").and_then(Value::as_str);
    let source_duration = if matches!(kind, Some("audio" | "composition")) {
        opt_f64(obj, "sourceDuration")
    } else {
        None
    };
    let transcript_captions_json = obj
        .get("transcriptCaptions")
        .filter(|v| !v.is_null())
        .and_then(|v| serde_json::to_string(v).ok());
    ItemDisplayMeta {
        label: opt_str(obj, "label"),
        source_duration,
        transcript_captions_json,
    }
}

pub(super) fn extract_timeline_collections(
    tl: &Map<String, Value>,
    comp_id: Option<&str>,
    meta: &mut SessionUiMeta,
) {
    let scope = comp_id.map(str::to_owned);
    if let Some(tracks) = tl.get("tracks").and_then(Value::as_array) {
        for track in tracks {
            let Some(obj) = track.as_object() else {
                continue;
            };
            let Some(id) = obj.get("id").and_then(Value::as_str) else {
                continue;
            };
            let tmeta = extract_track_meta(obj);
            if !tmeta.is_empty() {
                meta.tracks.insert((scope.clone(), id.to_owned()), tmeta);
            }
        }
    }
    if let Some(items) = tl.get("items").and_then(Value::as_array) {
        for item in items {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let Some(id) = obj.get("id").and_then(Value::as_str) else {
                continue;
            };
            let imeta = extract_item_meta(obj);
            if !imeta.is_empty() {
                meta.items.insert((scope.clone(), id.to_owned()), imeta);
            }
        }
    }
    if let Some(sep_obj) = tl
        .get("separatedVectorProperties")
        .and_then(Value::as_object)
    {
        for (item_id, val) in sep_obj {
            if let Some(arr) = val.as_array() {
                let props: Vec<String> = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
                meta.set_separated_vector_properties(comp_id, item_id, props);
            }
        }
    }
}

pub(crate) fn serialize_session_project(
    project: &Project,
    shadow_removals: &ShadowRemovalMap,
    ui_meta: &SessionUiMeta,
    overlays: &ExtensionOverlayMap,
) -> Result<String, String> {
    if shadow_removals.is_empty() && ui_meta.is_empty() && overlays.is_empty() {
        return project.to_json().map_err(|e| e.0);
    }
    let root = serialize_session_project_value(project, shadow_removals, ui_meta, overlays);
    serde_json::to_string(&root).map_err(|e| format!("serialize project: {e}"))
}

pub(crate) fn save_session_project_json(
    project: &Project,
    shadow_removals: &ShadowRemovalMap,
    ui_meta: &SessionUiMeta,
    overlays: &ExtensionOverlayMap,
    prior: Option<&str>,
    editor: Option<&str>,
    revision: u64,
) -> Result<String, String> {
    let prior_parsed = prior.and_then(|text| serde_json::from_str::<Value>(text).ok());
    save_session_project_json_with_prior_value(
        project,
        shadow_removals,
        ui_meta,
        overlays,
        prior_parsed.as_ref(),
        editor,
        revision,
    )
}

pub(crate) fn save_session_project_json_with_prior_value(
    project: &Project,
    shadow_removals: &ShadowRemovalMap,
    ui_meta: &SessionUiMeta,
    overlays: &ExtensionOverlayMap,
    prior_val: Option<&Value>,
    editor: Option<&str>,
    revision: u64,
) -> Result<String, String> {
    let mut out = serialize_session_project_value(project, shadow_removals, ui_meta, overlays);
    if let Some(prior_val) = prior_val {
        merge_non_engine_metadata(&mut out, prior_val);
        apply_ui_meta(&mut out, ui_meta, true);
        apply_extension_overlays(&mut out, overlays);
    }
    if let Some(editor_str) = editor {
        let mut editor_val: Value =
            serde_json::from_str(editor_str).map_err(|e| format!("parse ui metadata json: {e}"))?;
        strip_session_owned_overlay_fields(&mut editor_val);
        merge_non_engine_metadata_overlay(&mut out, &editor_val);
        apply_session_owned_ui_meta(&mut out, ui_meta, true);
        apply_extension_overlays(&mut out, overlays);
    }
    finalize_saved_project_json(out, revision)
}

fn strip_session_owned_overlay_fields(editor_val: &mut Value) {
    let Some(tl) = editor_val
        .get_mut("timeline")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    strip_session_owned_timeline_fields(tl, false);
    if let Some(comps) = tl.get_mut("compositions").and_then(Value::as_array_mut) {
        for comp in comps {
            if let Some(comp_obj) = comp.as_object_mut() {
                strip_session_owned_timeline_fields(comp_obj, true);
            }
        }
    }
}

fn strip_session_owned_timeline_fields(obj: &mut Map<String, Value>, is_composition: bool) {
    for key in [
        "markers",
        "inPoint",
        "outPoint",
        "autoMark",
        "separatedVectorProperties",
    ] {
        obj.remove(key);
    }
    if is_composition {
        obj.remove("name");
        obj.remove("editorKind");
    }
    if let Some(tracks) = obj.get_mut("tracks").and_then(Value::as_array_mut) {
        for track in tracks {
            if let Some(track_obj) = track.as_object_mut() {
                for key in [
                    "name",
                    "kind",
                    "height",
                    "color",
                    "isGroup",
                    "isCollapsed",
                    "parentTrackId",
                ] {
                    track_obj.remove(key);
                }
            }
        }
    }
    if let Some(items) = obj.get_mut("items").and_then(Value::as_array_mut) {
        for item in items {
            if let Some(item_obj) = item.as_object_mut() {
                for key in [
                    "label",
                    "sourceDuration",
                    "transcriptCaptions",
                    "shadowRemoval",
                ] {
                    item_obj.remove(key);
                }
            }
        }
    }
}

fn serialize_session_project_value(
    project: &Project,
    shadow_removals: &ShadowRemovalMap,
    ui_meta: &SessionUiMeta,
    overlays: &ExtensionOverlayMap,
) -> Value {
    let mut root = project_to_value(project);
    shadow_removals.apply_to_value(&mut root);
    apply_ui_meta(&mut root, ui_meta, false);
    apply_extension_overlays(&mut root, overlays);
    root
}

fn apply_ui_meta(root: &mut Value, ui_meta: &SessionUiMeta, remove_absent: bool) {
    let Some(root_obj) = root.as_object_mut() else {
        return;
    };
    apply_envelope(root_obj, &ui_meta.envelope);
    apply_session_owned_ui_meta_on_root(root_obj, ui_meta, remove_absent);
}

fn apply_session_owned_ui_meta(root: &mut Value, ui_meta: &SessionUiMeta, remove_absent: bool) {
    let Some(root_obj) = root.as_object_mut() else {
        return;
    };
    apply_session_owned_ui_meta_on_root(root_obj, ui_meta, remove_absent);
}

fn apply_session_owned_ui_meta_on_root(
    root_obj: &mut Map<String, Value>,
    ui_meta: &SessionUiMeta,
    remove_absent: bool,
) {
    if let Some(tl) = root_obj.get_mut("timeline").and_then(Value::as_object_mut) {
        apply_in_out(tl, &ui_meta.root_in_out, remove_absent);
        if remove_absent {
            enforce_separated_vector_properties(tl, None, ui_meta);
        }
        apply_timeline_meta(tl, None, ui_meta, remove_absent);
        if let Some(comps) = tl.get_mut("compositions").and_then(Value::as_array_mut) {
            let empty_in_out = TimelineInOutMeta::default();
            for comp in comps {
                let Some(comp_obj) = comp.as_object_mut() else {
                    continue;
                };
                let Some(cid) = comp_obj
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                else {
                    continue;
                };
                if let Some(cmeta) = ui_meta.compositions.get(&cid) {
                    if let Some(name) = &cmeta.name {
                        comp_obj.insert("name".into(), Value::String(name.clone()));
                    }
                    if let Some(kind) = &cmeta.editor_kind {
                        comp_obj.insert("editorKind".into(), Value::String(kind.clone()));
                    }
                    apply_in_out(comp_obj, &cmeta.in_out, remove_absent);
                } else if remove_absent {
                    apply_in_out(comp_obj, &empty_in_out, true);
                }
                if remove_absent {
                    enforce_separated_vector_properties(comp_obj, Some(&cid), ui_meta);
                }
                apply_timeline_meta(comp_obj, Some(&cid), ui_meta, remove_absent);
            }
        }
    }
}

fn apply_envelope(root_obj: &mut Map<String, Value>, env: &ProjectEnvelopeMeta) {
    if let Some(id) = &env.id {
        root_obj.insert("id".into(), Value::String(id.clone()));
    }
    if let Some(name) = &env.name {
        root_obj.insert("name".into(), Value::String(name.clone()));
    }
    if let Some(desc) = &env.description {
        root_obj.insert("description".into(), Value::String(desc.clone()));
    }
    if let Some(ts) = &env.created_at {
        root_obj.insert("createdAt".into(), timestamp_to_value(ts));
    }
    if let Some(ts) = &env.updated_at {
        root_obj.insert("updatedAt".into(), timestamp_to_value(ts));
    }
    if let Some(dur) = env.duration {
        root_obj.insert("duration".into(), f64_to_json_number(dur));
    }
    if let Some(thumb) = &env.thumbnail_id {
        root_obj.insert("thumbnailId".into(), Value::String(thumb.clone()));
    }
}

fn timestamp_to_value(ts: &EnvelopeTimestamp) -> Value {
    match ts {
        EnvelopeTimestamp::Int(n) => json!(n),
        EnvelopeTimestamp::Text(s) => Value::String(s.clone()),
    }
}

fn apply_opt_field(
    obj: &mut Map<String, Value>,
    key: &str,
    value: Option<Value>,
    remove_absent: bool,
) {
    match value {
        Some(v) => {
            obj.insert(key.into(), v);
        }
        None if remove_absent => {
            obj.remove(key);
        }
        None => {}
    }
}

fn apply_in_out(obj: &mut Map<String, Value>, in_out: &TimelineInOutMeta, remove_absent: bool) {
    apply_opt_field(
        obj,
        "inPoint",
        in_out.in_point.map(|v| json!(v)),
        remove_absent,
    );
    apply_opt_field(
        obj,
        "outPoint",
        in_out.out_point.map(|v| json!(v)),
        remove_absent,
    );
    apply_opt_field(
        obj,
        "autoMark",
        in_out.auto_mark.clone().map(Value::String),
        remove_absent,
    );
}

fn apply_timeline_meta(
    tl: &mut Map<String, Value>,
    comp_id: Option<&str>,
    ui_meta: &SessionUiMeta,
    remove_absent: bool,
) {
    let scope = comp_id.map(str::to_owned);
    if let Some(tracks) = tl.get_mut("tracks").and_then(Value::as_array_mut) {
        let empty_track = TrackDisplayMeta::default();
        for track in tracks {
            let Some(obj) = track.as_object_mut() else {
                continue;
            };
            let Some(id) = obj.get("id").and_then(Value::as_str).map(str::to_owned) else {
                continue;
            };
            let tmeta = match ui_meta.tracks.get(&(scope.clone(), id)) {
                Some(m) => m,
                None if remove_absent => &empty_track,
                None => continue,
            };
            if let Some(name) = &tmeta.name {
                obj.insert("name".into(), Value::String(name.clone()));
            }
            if let Some(kind) = &tmeta.kind {
                obj.insert("kind".into(), Value::String(kind.clone()));
            }
            if let Some(height) = tmeta.height {
                obj.insert("height".into(), f64_to_json_number(height));
            }
            apply_opt_field(
                obj,
                "color",
                tmeta.color.clone().map(Value::String),
                remove_absent,
            );
            apply_opt_field(
                obj,
                "isGroup",
                tmeta.is_group.map(Value::Bool),
                remove_absent,
            );
            apply_opt_field(
                obj,
                "isCollapsed",
                tmeta.is_collapsed.map(Value::Bool),
                remove_absent,
            );
            apply_opt_field(
                obj,
                "parentTrackId",
                tmeta.parent_track_id.clone().map(Value::String),
                remove_absent,
            );
        }
    }
    let mut item_ids: HashSet<String> = HashSet::new();
    if let Some(items) = tl.get_mut("items").and_then(Value::as_array_mut) {
        for item in items {
            let Some(obj) = item.as_object_mut() else {
                continue;
            };
            let Some(id) = obj.get("id").and_then(Value::as_str).map(str::to_owned) else {
                continue;
            };
            item_ids.insert(id.clone());
            apply_single_item_ui_meta(obj, comp_id, &id, ui_meta);
        }
    }
    let mut sep_map = Map::new();
    for ((cid, item_id), props) in &ui_meta.separated_vector_properties {
        if cid.as_deref() == comp_id && !props.is_empty() && item_ids.contains(item_id) {
            sep_map.insert(
                item_id.clone(),
                Value::Array(props.iter().cloned().map(Value::String).collect()),
            );
        }
    }
    if !sep_map.is_empty() {
        tl.insert("separatedVectorProperties".into(), Value::Object(sep_map));
    }
}

fn enforce_separated_vector_properties(
    tl: &mut Map<String, Value>,
    comp_id: Option<&str>,
    ui_meta: &SessionUiMeta,
) {
    let has_any = ui_meta
        .separated_vector_properties
        .iter()
        .any(|((cid, _), props)| cid.as_deref() == comp_id && !props.is_empty());
    if !has_any {
        tl.remove("separatedVectorProperties");
    }
}

fn apply_extension_overlays(root: &mut Value, overlays: &ExtensionOverlayMap) {
    if overlays.is_empty() {
        return;
    }
    let Some(tl) = root.get_mut("timeline") else {
        return;
    };
    apply_timeline_extension_overlays(tl, None, overlays);
    if let Some(comps) = tl.get_mut("compositions").and_then(Value::as_array_mut) {
        for comp in comps {
            let cid = comp.get("id").and_then(Value::as_str).map(str::to_owned);
            if let Some(cid) = cid {
                apply_timeline_extension_overlays(comp, Some(&cid), overlays);
            }
        }
    }
}

fn apply_timeline_extension_overlays(
    tl: &mut Value,
    comp_id: Option<&str>,
    overlays: &ExtensionOverlayMap,
) {
    let Some(items) = tl.get_mut("items").and_then(Value::as_array_mut) else {
        return;
    };
    for item in items {
        let Some(obj) = item.as_object_mut() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        apply_single_item_extension_overlays(obj, comp_id, &id, overlays);
    }
}

pub(super) fn apply_single_item_ui_meta(
    obj: &mut Map<String, Value>,
    comp_id: Option<&str>,
    id: &str,
    ui_meta: &SessionUiMeta,
) {
    let Some(imeta) = ui_meta
        .items
        .get(&(comp_id.map(str::to_owned), id.to_owned()))
    else {
        return;
    };
    if let Some(label) = &imeta.label {
        obj.insert("label".into(), Value::String(label.clone()));
    }
    if let Some(dur) = imeta.source_duration
        && !obj.contains_key("sourceDuration")
        && matches!(
            obj.get("type").and_then(Value::as_str),
            Some("audio" | "composition")
        )
    {
        obj.insert("sourceDuration".into(), f64_to_json_number(dur));
    }
    if let Some(raw_caps) = &imeta.transcript_captions_json
        && let Ok(parsed) = serde_json::from_str::<Value>(raw_caps)
    {
        obj.insert("transcriptCaptions".into(), parsed);
    }
}

pub(super) fn apply_single_item_extension_overlays(
    obj: &mut Map<String, Value>,
    comp_id: Option<&str>,
    id: &str,
    overlays: &ExtensionOverlayMap,
) {
    if overlays.is_empty() {
        return;
    }
    for (key, entry) in overlays.overlays_for_item(comp_id, id) {
        let path: Vec<&str> = key.split('.').collect();
        match entry {
            OverlayEntry::Cleared => {
                remove_nested_path(obj, &path);
            }
            OverlayEntry::Set(raw_json) => {
                let Ok(mut val) = serde_json::from_str::<Value>(raw_json) else {
                    continue;
                };
                if key == "shadowRemoval.pending"
                    && let Some(arr) = val.as_array_mut()
                {
                    let settled = settled_shadow_job_ids(obj);
                    if !settled.is_empty() {
                        arr.retain(|entry| {
                            entry
                                .get("jobId")
                                .and_then(Value::as_str)
                                .is_none_or(|jid| !settled.contains(jid))
                        });
                    }
                    if arr.is_empty() {
                        remove_nested_path(obj, &path);
                        continue;
                    }
                }
                set_nested_path(obj, &path, val);
            }
        }
    }
}

fn settled_shadow_job_ids(item_obj: &Map<String, Value>) -> HashSet<String> {
    let mut out = HashSet::new();
    let Some(pieces) = item_obj
        .get("shadowRemoval")
        .and_then(Value::as_object)
        .and_then(|sr| sr.get("pieces"))
        .and_then(Value::as_array)
    else {
        return out;
    };
    for piece in pieces {
        if let Some(jid) = piece.get("jobId").and_then(Value::as_str) {
            out.insert(jid.to_owned());
        }
    }
    out
}

fn set_nested_path(obj: &mut Map<String, Value>, path: &[&str], value: Value) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        obj.insert((*first).to_owned(), value);
        return;
    }
    let child = obj
        .entry((*first).to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !child.is_object() {
        *child = Value::Object(Map::new());
    }
    if let Some(child_obj) = child.as_object_mut() {
        set_nested_path(child_obj, rest, value);
    }
}

fn remove_nested_path(obj: &mut Map<String, Value>, path: &[&str]) -> bool {
    let Some((first, rest)) = path.split_first() else {
        return false;
    };
    if rest.is_empty() {
        return obj.remove(*first).is_some();
    }
    let should_remove_parent = if let Some(Value::Object(child)) = obj.get_mut(*first) {
        remove_nested_path(child, rest);
        child.is_empty()
    } else {
        false
    };
    if should_remove_parent {
        obj.remove(*first);
    }
    true
}

pub(crate) fn validate_extension_overlay(
    key: &str,
    value_json: Option<&str>,
) -> Result<Option<String>, SessionError> {
    if key.is_empty() {
        return Err(SessionError::Invalid {
            reason: "extension overlay key must not be empty".into(),
        });
    }
    let segments: Vec<&str> = key.split('.').collect();
    for seg in &segments {
        if seg.is_empty()
            || seg
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == '/')
        {
            return Err(SessionError::Invalid {
                reason: format!("invalid extension overlay key `{key}`"),
            });
        }
    }
    let root_seg = segments[0];
    if ENGINE_CORE_ITEM_ROOT_KEYS.contains(&root_seg) {
        return Err(SessionError::Invalid {
            reason: format!("extension overlay key `{key}` targets an engine-owned field"),
        });
    }
    if root_seg == "shadowRemoval" && matches!(segments.get(1).copied(), Some("pieces" | "ranges"))
    {
        return Err(SessionError::Invalid {
            reason: format!("extension overlay key `{key}` targets an engine-owned field"),
        });
    }
    match value_json {
        None => Ok(None),
        Some(raw) => {
            let parsed: Value = serde_json::from_str(raw).map_err(|e| SessionError::Parse {
                reason: format!("extension overlay value is not valid JSON: {e}"),
            })?;
            if parsed.is_null() {
                return Ok(None);
            }
            let normalized = serde_json::to_string(&parsed).map_err(|e| SessionError::Parse {
                reason: format!("serialize extension overlay value: {e}"),
            })?;
            Ok(Some(normalized))
        }
    }
}

fn opt_str(obj: &Map<String, Value>, key: &str) -> Option<String> {
    obj.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn opt_bool(obj: &Map<String, Value>, key: &str) -> Option<bool> {
    obj.get(key).and_then(Value::as_bool)
}

fn opt_f64(obj: &Map<String, Value>, key: &str) -> Option<f64> {
    obj.get(key)
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
}

fn opt_i64(obj: &Map<String, Value>, key: &str) -> Option<i64> {
    obj.get(key).and_then(value_to_i64)
}

fn f64_to_json_number(n: f64) -> Value {
    if n.fract() == 0.0 && n >= i64::MIN as f64 && n <= i64::MAX as f64 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

pub(super) fn value_to_i64(v: &Value) -> Option<i64> {
    if let Some(n) = v.as_i64() {
        return Some(n);
    }
    if let Some(u) = v.as_u64() {
        return i64::try_from(u).ok();
    }
    if let Some(f) = v.as_f64()
        && f.is_finite()
        && f.fract() == 0.0
    {
        return Some(f as i64);
    }
    None
}
