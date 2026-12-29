use crate::bridge_ops::{
    apply_command_json, discard_journal_file, format_session_error, merge_media_paths,
    parse_command_value, redo_to_json, session_history_depths, undo_to_json,
};
use crate::stack_guard;
use crate::{
    files_of, reason, registered_color_spaces, registered_stabilization_inspector,
    registered_stage_provider,
};
use editor_core::commands::SessionDelta;
use editor_core::session::Session;
use editor_engine::api::EngineApi;
use napi::bindgen_prelude::*;
use napi_derive::napi;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

fn attach_delta_patch(session: &Session, delta: &SessionDelta, mut delta_json: String) -> String {
    if delta_json.ends_with('}')
        && let Some(patch_json) = session.delta_patch_json(delta)
    {
        delta_json.pop();
        delta_json.push_str(",\"patch\":");
        delta_json.push_str(&patch_json);
        delta_json.push('}');
    }
    delta_json
}

#[derive(serde::Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum ExpressionQuery {
    Check {
        source: String,
    },
    Report {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        property: String,
        frame: f64,
    },
    EvaluateItem {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        frame: f64,
        #[serde(default)]
        properties: Vec<String>,
        /// Answers for the project as this command would leave it.
        #[serde(default)]
        preview: Option<serde_json::Value>,
    },
    EvaluateItems {
        #[serde(default)]
        composition_id: Option<String>,
        item_ids: Vec<String>,
        frame: f64,
        #[serde(default)]
        properties: Vec<String>,
        /// Answers for the project as this command would leave it.
        #[serde(default)]
        preview: Option<serde_json::Value>,
    },
    #[serde(rename = "scene3d")]
    Scene3d {
        #[serde(default)]
        composition_id: Option<String>,
        frame: i64,
        view: crate::playback::CameraViewOptionsDto,
        /// Answers for the project as this command would leave it.
        #[serde(default)]
        preview: Option<serde_json::Value>,
    },
    TemplatePackage {
        composition_id: String,
        name: String,
    },
}

fn transform_json(t: &editor_core::transforms::ResolvedTransform) -> serde_json::Value {
    serde_json::json!({
        "x": t.x,
        "y": t.y,
        "width": t.width,
        "height": t.height,
        "anchorX": t.anchor_x,
        "anchorY": t.anchor_y,
        "rotation": t.rotation,
        "flipHorizontal": t.flip_horizontal,
        "flipVertical": t.flip_vertical,
        "opacity": t.opacity,
        "cornerRadius": t.corner_radius,
    })
}

fn diagnostic_json(d: Option<&editor_core::expression::Diagnostic>) -> serde_json::Value {
    d.map_or(serde_json::Value::Null, |d| {
        serde_json::json!({
            "message": d.message,
            "line": d.line,
            "column": d.column,
            "start": d.start,
            "end": d.end,
        })
    })
}

fn property_value_json(v: &editor_types::property::PropertyValue) -> serde_json::Value {
    use editor_types::property::PropertyValue;
    match v {
        PropertyValue::Scalar(x) => serde_json::json!(x),
        PropertyValue::Vec2(p) => serde_json::json!(p),
        PropertyValue::Vec3(p) => serde_json::json!(p),
        PropertyValue::ColorRgba(c) => serde_json::json!(c),
        PropertyValue::Bool(b) => serde_json::json!(b),
        PropertyValue::Enum(t) | PropertyValue::Text(t) => serde_json::json!(t),
        PropertyValue::Path(_) => serde_json::Value::Null,
    }
}

fn evaluate_item_in_scene(
    scene: &editor_core::compose::Scene<'_>,
    item_id: &str,
    frame: f64,
    parsed_props: &[(&String, editor_types::property::PropertyId)],
) -> serde_json::Value {
    use editor_core::graph::Items as _;
    let world =
        editor_core::graph::world(scene, item_id, frame, scene.fps).map(|t| transform_json(&t));
    let local = scene.node(item_id).map(|node| {
        transform_json(&editor_core::graph::local(
            scene, item_id, node, frame, scene.fps,
        ))
    });
    let mut prop_values = serde_json::Map::new();
    for (raw_prop, prop_id) in parsed_props {
        if let Ok(val) =
            editor_core::graph::property_value(scene, item_id, prop_id, frame, scene.fps)
        {
            prop_values.insert((*raw_prop).clone(), property_value_json(&val));
        }
    }
    if world.is_none() && local.is_none() && prop_values.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::json!({
            "world": world,
            "local": local,
            "properties": prop_values,
        })
    }
}

#[napi(object)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompositionHistoryDepthJs {
    pub undo_depth: u32,
    pub redo_depth: u32,
}

#[napi(object)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalRecoveryNoticeJs {
    pub partial_recovery: bool,
    pub reason: Option<String>,
    pub quarantined_path: Option<String>,
}

#[napi]
pub struct EngineSession {
    pub(crate) api: Arc<Mutex<Option<EngineApi>>>,
    stack: stack_guard::LazyStackWorker,
}

#[napi]
impl EngineSession {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            api: Arc::new(Mutex::new(None)),
            stack: stack_guard::LazyStackWorker::new(),
        }
    }

    #[napi]
    pub fn open(
        &self,
        project_json: String,
        media: Option<HashMap<String, String>>,
    ) -> Result<u32> {
        let api_slot = Arc::clone(&self.api);
        self.stack.run_with_safe_stack(move || {
            let mut api = EngineApi::open(&project_json, HashMap::new())
                .map_err(reason)?
                .with_color_spaces(registered_color_spaces())
                .with_stage_provider(registered_stage_provider())
                .with_stabilization_inspector(registered_stabilization_inspector());
            let media_files = merge_media_paths(api.project(), media);
            api.extend_media_files(media_files);
            let rev = api.revision() as u32;
            let mut guard = api_slot
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            *guard = Some(api);
            Ok(rev)
        })
    }

    #[napi]
    pub fn open_with_journal(
        &self,
        project_json: String,
        journal_path: String,
        media: Option<HashMap<String, String>>,
    ) -> Result<u32> {
        let api_slot = Arc::clone(&self.api);
        self.stack.run_with_safe_stack(move || {
            let mut guard = api_slot
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            if let Some(existing) = guard.as_mut() {
                existing.close_journal_handle_for(Path::new(&journal_path), true);
            }
            let extra_media = media.clone();
            let mut api =
                EngineApi::open_with_journal(&project_json, &journal_path, files_of(media))
                    .map_err(reason)?
                    .with_color_spaces(registered_color_spaces())
                    .with_stage_provider(registered_stage_provider())
                    .with_stabilization_inspector(registered_stabilization_inspector());
            let media_files = merge_media_paths(api.project(), extra_media);
            api.extend_media_files(media_files);
            let rev = api.revision() as u32;
            *guard = Some(api);
            Ok(rev)
        })
    }

    #[napi]
    pub fn recover_journal(
        &self,
        journal_path: String,
        media: Option<HashMap<String, String>>,
    ) -> Result<u32> {
        let api_slot = Arc::clone(&self.api);
        self.stack.run_with_safe_stack(move || {
            let mut guard = api_slot
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            if let Some(existing) = guard.as_mut() {
                existing.close_journal_handle_for(Path::new(&journal_path), true);
            }
            let api = EngineApi::recover_from_journal(&journal_path, files_of(media))
                .map_err(reason)?
                .with_color_spaces(registered_color_spaces())
                .with_stage_provider(registered_stage_provider())
                .with_stabilization_inspector(registered_stabilization_inspector());
            let rev = api.revision() as u32;
            *guard = Some(api);
            Ok(rev)
        })
    }

    #[napi]
    pub fn discard_journal(&self, journal_path: String) -> Result<bool> {
        let mut guard = self
            .api
            .lock()
            .map_err(|_| Error::from_reason("session lock poisoned"))?;
        if let Some(existing) = guard.as_mut() {
            existing.close_journal_handle_for(Path::new(&journal_path), false);
        }
        discard_journal_file(Path::new(&journal_path)).map_err(reason)
    }

    #[napi]
    pub fn reset_journal(&self, journal_path: String) -> Result<bool> {
        let mut guard = self
            .api
            .lock()
            .map_err(|_| Error::from_reason("session lock poisoned"))?;
        if let Some(existing) = guard.as_mut() {
            existing.close_journal_handle_for(Path::new(&journal_path), false);
        }
        discard_journal_file(Path::new(&journal_path)).map_err(reason)
    }

    #[napi]
    pub fn apply_command(
        &self,
        command_json: String,
        base_revision: Option<u32>,
        media: Option<HashMap<String, String>>,
    ) -> Result<String> {
        let api_slot = Arc::clone(&self.api);
        self.stack.run_with_safe_stack(move || {
            let mut guard = api_slot
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_mut()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            if let Some(extra) = media {
                api.extend_media_files(files_of(Some(extra)));
            }
            let (delta, delta_json) =
                apply_command_json(api, &command_json, base_revision).map_err(reason)?;
            Ok(attach_delta_patch(api.session(), &delta, delta_json))
        })
    }

    #[napi]
    pub fn undo(&self, composition_id: Option<String>) -> Result<String> {
        let api_slot = Arc::clone(&self.api);
        self.stack.run_with_safe_stack(move || {
            let mut guard = api_slot
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_mut()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            let (delta, delta_json) =
                undo_to_json(api, composition_id.as_deref()).map_err(reason)?;
            Ok(attach_delta_patch(api.session(), &delta, delta_json))
        })
    }

    #[napi]
    pub fn redo(&self, composition_id: Option<String>) -> Result<String> {
        let api_slot = Arc::clone(&self.api);
        self.stack.run_with_safe_stack(move || {
            let mut guard = api_slot
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_mut()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            let (delta, delta_json) =
                redo_to_json(api, composition_id.as_deref()).map_err(reason)?;
            Ok(attach_delta_patch(api.session(), &delta, delta_json))
        })
    }

    #[napi]
    pub fn undo_depth(&self, composition_id: Option<String>) -> u32 {
        self.api
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .as_ref()
                    .map(|api| api.session().undo_depth(composition_id.as_deref()) as u32)
            })
            .unwrap_or(0)
    }

    #[napi]
    pub fn redo_depth(&self, composition_id: Option<String>) -> u32 {
        self.api
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .as_ref()
                    .map(|api| api.session().redo_depth(composition_id.as_deref()) as u32)
            })
            .unwrap_or(0)
    }

    #[napi]
    pub fn history_depths(&self) -> HashMap<String, CompositionHistoryDepthJs> {
        let Ok(guard) = self.api.lock() else {
            return HashMap::new();
        };
        let Some(api) = guard.as_ref() else {
            return HashMap::new();
        };
        session_history_depths(api)
            .into_iter()
            .map(|(comp_id, (undo_depth, redo_depth))| {
                (
                    comp_id,
                    CompositionHistoryDepthJs {
                        undo_depth,
                        redo_depth,
                    },
                )
            })
            .collect()
    }

    #[napi]
    pub fn last_recovery_notice(&self) -> Option<JournalRecoveryNoticeJs> {
        self.api.lock().ok().and_then(|guard| {
            guard.as_ref().and_then(|api| {
                api.last_journal_notice().map(|n| JournalRecoveryNoticeJs {
                    partial_recovery: n.partial_recovery,
                    reason: n.reason.clone(),
                    quarantined_path: n
                        .quarantined_path
                        .as_ref()
                        .map(|p| p.to_string_lossy().into_owned()),
                })
            })
        })
    }

    #[napi]
    pub fn revision(&self) -> u32 {
        self.api
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|api| api.revision() as u32))
            .unwrap_or(0)
    }

    #[napi]
    pub fn project_json(&self) -> Result<String> {
        let api_slot = Arc::clone(&self.api);
        self.stack.run_with_safe_stack(move || {
            let guard = api_slot
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_ref()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            api.session().to_json().map_err(reason)
        })
    }

    /// Answers a question about expressions, evaluated items, or templates without changing the
    /// session (JSON in, JSON out): `{ op: "check", source }` -> a diagnostic or `null`;
    /// `{ op: "report", itemId, property, frame, compositionId? }` -> `{ pre, value, error }` or
    /// `null`; `{ op: "evaluateItem", itemId, frame, properties?, compositionId? }` ->
    /// `{ world, local, properties }` or `null`; `{ op: "evaluateItems", itemIds, frame,
    /// properties?, compositionId? }` -> `{ [itemId]: { world, local, properties } | null }`;
    /// `{ op: "scene3d", frame, view: { viewPreset, customOrbit? }, compositionId?, preview?: command }`
    /// -> the 3D scene as that view shows it; `{ op: "templatePackage", compositionId, name }`
    /// -> the package as a JSON string.
    #[napi]
    pub fn query_expression(&self, request_json: String) -> Result<String> {
        let api_slot = Arc::clone(&self.api);
        self.stack.run_with_safe_stack(move || {
            let request: ExpressionQuery = serde_json::from_str(&request_json)
                .map_err(|e| Error::from_reason(format!("not an expression query: {e}")))?;
            let answer = match request {
                ExpressionQuery::Check { source } => diagnostic_json(
                    editor_core::expression::Program::compile(&source)
                        .err()
                        .as_ref(),
                ),
                ExpressionQuery::Report {
                    composition_id,
                    item_id,
                    property,
                    frame,
                } => {
                    let property =
                        editor_core::property_registry::PropertyRegistry::parse_id(&property)
                            .ok_or_else(|| {
                                Error::from_reason(format!("unknown property `{property}`"))
                            })?;
                    let guard = api_slot
                        .lock()
                        .map_err(|_| Error::from_reason("session lock poisoned"))?;
                    let api = guard.as_ref().ok_or_else(|| {
                        Error::from_reason("no session yet: open a project first")
                    })?;
                    match api.expression_report(
                        composition_id.as_deref(),
                        &item_id,
                        &property,
                        frame,
                    ) {
                        Some(report) => serde_json::json!({
                            "pre": property_value_json(&report.pre),
                            "value": property_value_json(&report.value),
                            "error": diagnostic_json(report.error.as_ref()),
                        }),
                        None => serde_json::Value::Null,
                    }
                }
                ExpressionQuery::EvaluateItem {
                    composition_id,
                    item_id,
                    frame,
                    properties,
                    preview,
                } => {
                    let preview = preview
                        .map(parse_command_value)
                        .transpose()
                        .map_err(reason)?;
                    let guard = api_slot
                        .lock()
                        .map_err(|_| Error::from_reason("session lock poisoned"))?;
                    let api = guard.as_ref().ok_or_else(|| {
                        Error::from_reason("no session yet: open a project first")
                    })?;
                    let measurer = editor_engine::scene::FontMeasurer(
                        editor_engine::fonts::BundledFontBook::shared(),
                    );
                    let previewed = preview
                        .map(|command| api.preview(&command))
                        .transpose()
                        .map_err(|e| reason(format_session_error(&e)))?;
                    let project = previewed.as_ref().unwrap_or_else(|| api.project());
                    let scene = match composition_id.as_deref() {
                        None => Some(
                            editor_core::compose::Scene::root(project).measured(Some(&measurer)),
                        ),
                        Some(id) => {
                            editor_core::compose::Scene::composition(project, id, Some(&measurer))
                        }
                    };
                    match scene {
                        None => serde_json::Value::Null,
                        Some(scene) => {
                            let parsed_props: Vec<_> = properties
                                .iter()
                                .filter_map(|raw| {
                                    editor_core::property_registry::PropertyRegistry::parse_id(raw)
                                        .map(|id| (raw, id))
                                })
                                .collect();
                            evaluate_item_in_scene(&scene, &item_id, frame, &parsed_props)
                        }
                    }
                }
                ExpressionQuery::EvaluateItems {
                    composition_id,
                    item_ids,
                    frame,
                    properties,
                    preview,
                } => {
                    let preview = preview
                        .map(parse_command_value)
                        .transpose()
                        .map_err(reason)?;
                    let guard = api_slot
                        .lock()
                        .map_err(|_| Error::from_reason("session lock poisoned"))?;
                    let api = guard.as_ref().ok_or_else(|| {
                        Error::from_reason("no session yet: open a project first")
                    })?;
                    let measurer = editor_engine::scene::FontMeasurer(
                        editor_engine::fonts::BundledFontBook::shared(),
                    );
                    let previewed = preview
                        .map(|command| api.preview(&command))
                        .transpose()
                        .map_err(|e| reason(format_session_error(&e)))?;
                    let project = previewed.as_ref().unwrap_or_else(|| api.project());
                    let scene = match composition_id.as_deref() {
                        None => Some(
                            editor_core::compose::Scene::root(project).measured(Some(&measurer)),
                        ),
                        Some(id) => {
                            editor_core::compose::Scene::composition(project, id, Some(&measurer))
                        }
                    };
                    let mut results = serde_json::Map::with_capacity(item_ids.len());
                    if let Some(scene) = scene {
                        let parsed_props: Vec<_> = properties
                            .iter()
                            .filter_map(|raw| {
                                editor_core::property_registry::PropertyRegistry::parse_id(raw)
                                    .map(|id| (raw, id))
                            })
                            .collect();
                        for item_id in &item_ids {
                            results.insert(
                                item_id.clone(),
                                evaluate_item_in_scene(&scene, item_id, frame, &parsed_props),
                            );
                        }
                    } else {
                        for item_id in &item_ids {
                            results.insert(item_id.clone(), serde_json::Value::Null);
                        }
                    }
                    serde_json::Value::Object(results)
                }
                ExpressionQuery::Scene3d {
                    composition_id,
                    frame,
                    view,
                    preview,
                } => {
                    let view = crate::playback::camera_view_options(view).map_err(reason)?;
                    let preview = preview
                        .map(parse_command_value)
                        .transpose()
                        .map_err(reason)?;
                    let guard = api_slot
                        .lock()
                        .map_err(|_| Error::from_reason("session lock poisoned"))?;
                    let api = guard.as_ref().ok_or_else(|| {
                        Error::from_reason("no session yet: open a project first")
                    })?;
                    let measurer = editor_engine::scene::FontMeasurer(
                        editor_engine::fonts::BundledFontBook::shared(),
                    );
                    let previewed = preview
                        .map(|command| api.preview(&command))
                        .transpose()
                        .map_err(|e| reason(format_session_error(&e)))?;
                    let project = previewed.as_ref().unwrap_or_else(|| api.project());
                    let model_bounds = api.model_bounds_lookup(project);
                    let lookups = editor_core::compose::SceneLookups {
                        measurer: Some(&measurer),
                        model_bounds: Some(&model_bounds),
                    };
                    let scene = match composition_id.as_deref() {
                        None => {
                            Some(editor_core::compose::Scene::root(project).with_lookups(lookups))
                        }
                        Some(id) => {
                            editor_core::compose::Scene::composition(project, id, Some(&measurer))
                                .map(|s| s.with_lookups(lookups))
                        }
                    };
                    let layout = scene.map(|scene| {
                        editor_core::scene3d_handles::scene_layout_3d(
                            project,
                            &scene,
                            frame,
                            view.view_preset,
                            view.custom_orbit,
                        )
                    });
                    serde_json::to_value(layout.unwrap_or_default()).map_err(reason)?
                }
                ExpressionQuery::TemplatePackage {
                    composition_id,
                    name,
                } => {
                    let guard = api_slot
                        .lock()
                        .map_err(|_| Error::from_reason("session lock poisoned"))?;
                    let api = guard.as_ref().ok_or_else(|| {
                        Error::from_reason("no session yet: open a project first")
                    })?;
                    let package = editor_core::project::io::template_package_to_json(
                        api.project(),
                        &composition_id,
                        &name,
                    )
                    .map_err(|e| reason(e.0))?;
                    serde_json::Value::String(package)
                }
            };
            serde_json::to_string(&answer).map_err(reason)
        })
    }

    #[napi]
    pub fn set_item_extension_overlay(
        &self,
        composition_id: Option<String>,
        item_id: String,
        key: String,
        value_json: Option<String>,
    ) -> Result<()> {
        let api_slot = Arc::clone(&self.api);
        self.stack.run_with_safe_stack(move || {
            let mut guard = api_slot
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_mut()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            api.set_item_extension_overlay(
                composition_id.as_deref(),
                &item_id,
                &key,
                value_json.as_deref(),
            )
            .map_err(reason)
        })
    }

    #[napi]
    pub fn save_project(
        &self,
        destination: String,
        ui_metadata_json: Option<String>,
        expected_base_revision: Option<u32>,
    ) -> Result<u32> {
        let api_slot = Arc::clone(&self.api);
        self.stack.run_with_safe_stack(move || {
            let mut guard = api_slot
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_mut()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            let expected = expected_base_revision
                .map(u64::from)
                .or_else(|| Some(api.last_persisted_revision()));
            let rev = api
                .save_project_checked(&destination, expected, ui_metadata_json.as_deref())
                .map_err(reason)?;
            Ok(rev as u32)
        })
    }

    #[napi]
    pub fn close(&self) {
        if let Ok(mut guard) = self.api.lock() {
            guard.take();
        }
        self.stack.shutdown();
    }
}

impl Default for EngineSession {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluate_items_batches_multiple_items_and_matches_single_item_queries() {
        let doc = r##"{
            "schemaVersion": "2.1",
            "id": "batch-eval",
            "name": "Batch Eval",
            "metadata": { "width": 1920, "height": 1080, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                "items": [
                    { "id": "a", "type": "shape", "shapeType": "rectangle", "trackId": "t0", "from": 0, "durationInFrames": 60, "fillColor": "#ff0000", "transform": { "x": 10, "y": 20, "width": 100, "height": 50, "opacity": 0.5 } },
                    { "id": "b", "type": "shape", "shapeType": "rectangle", "trackId": "t0", "from": 0, "durationInFrames": 60, "fillColor": "#00ff00", "transform": { "x": -30, "y": 40, "width": 200, "height": 80, "opacity": 0.8 } }
                ],
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }
        }"##;
        let session = EngineSession::new();
        session.open(doc.to_owned(), None).expect("open");

        let batch_raw = session
            .query_expression(
                r#"{"op":"evaluateItems","itemIds":["a","b","missing"],"frame":15,"properties":["opacity","x"]}"#
                    .to_owned(),
            )
            .expect("evaluateItems");
        let batch: serde_json::Value = serde_json::from_str(&batch_raw).expect("parse batch");

        for id in ["a", "b"] {
            let single_raw = session
                .query_expression(format!(
                    r#"{{"op":"evaluateItem","itemId":"{id}","frame":15,"properties":["opacity","x"]}}"#
                ))
                .expect("evaluateItem");
            let single: serde_json::Value = serde_json::from_str(&single_raw).expect("parse");
            assert_eq!(batch[id], single, "batched item {id} must match single");
        }
        assert!(batch["missing"].is_null(), "missing item must map to null");
        session.close();
    }

    #[test]
    fn incremental_delta_patch_emits_on_parametric_edits_and_matches_project_json() {
        let doc = r##"{
            "schemaVersion": "2.1",
            "id": "patch-test",
            "name": "Patch Test",
            "metadata": { "width": 1920, "height": 1080, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                "items": [
                    { "id": "a", "type": "shape", "shapeType": "rectangle", "trackId": "t0", "from": 0, "durationInFrames": 60, "fillColor": "#ff0000", "label": "Red Box", "transform": { "x": 10, "y": 20, "width": 100, "height": 50, "opacity": 0.5 } },
                    { "id": "b", "type": "shape", "shapeType": "rectangle", "trackId": "t0", "from": 60, "durationInFrames": 60, "fillColor": "#00ff00", "label": "Green Box", "transform": { "x": -30, "y": 40, "width": 200, "height": 80, "opacity": 0.8 } }
                ],
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }
        }"##;
        let session = EngineSession::new();
        session.open(doc.to_owned(), None).expect("open");

        let d1_raw = session
            .apply_command(
                r#"{"op":"setTransform","itemId":"a","transform":{"opacity":0.25}}"#.to_owned(),
                Some(1),
                None,
            )
            .expect("apply setTransform");
        let d1: serde_json::Value = serde_json::from_str(&d1_raw).expect("parse d1");
        let patch = d1.get("patch").expect("parametric edit emits patch");
        assert_eq!(patch["kind"], "items");
        assert_eq!(patch["expectedItemCount"], 2);
        let full: serde_json::Value =
            serde_json::from_str(&session.project_json().expect("project_json")).expect("full");
        let full_a = full["timeline"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|i| i["id"] == "a")
            .expect("item a");
        assert_eq!(&patch["items"]["a"], full_a);

        // Undo & redo also emit matching patches.
        let u1: serde_json::Value =
            serde_json::from_str(&session.undo(None).expect("undo")).expect("parse u1");
        assert_eq!(u1["patch"]["items"]["a"]["transform"]["opacity"], 0.5);
        let r1: serde_json::Value =
            serde_json::from_str(&session.redo(None).expect("redo")).expect("parse r1");
        assert_eq!(r1["patch"]["items"]["a"]["transform"]["opacity"], 0.25);

        // Structural insertItems omits patch so UI falls back to full projection.
        let d2_raw = session
            .apply_command(
                r##"{"op":"insertItems","itemsJson":"[{\"id\":\"c\",\"type\":\"shape\",\"shapeType\":\"rectangle\",\"trackId\":\"t0\",\"from\":120,\"durationInFrames\":30,\"fillColor\":\"#0000ff\"}]"}"##
                    .to_owned(),
                None,
                None,
            )
            .expect("insertItems");
        let d2: serde_json::Value = serde_json::from_str(&d2_raw).expect("parse d2");
        assert!(d2.get("patch").is_none(), "structural edit must omit patch");
        session.close();
    }

    #[test]
    fn journal_lifecycle_closes_handle_before_reopen_recover_and_discard() {
        let dir = std::env::temp_dir().join(format!(
            "bridge-session-jclose-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let jpath = dir.join("session.journal.ndjson");
        let jpath_s = jpath.to_string_lossy().into_owned();
        let doc = r##"{"schemaVersion":"2.1","revision":1,"id":"jc","name":"JC","metadata":{"width":1280,"height":720,"fps":30},"timeline":{"tracks":[{"id":"t0","kind":"video","visible":true,"order":0,"items":[]}],"items":[],"transitions":[],"keyframes":[],"compositions":[]}}"##;
        let session = EngineSession::new();
        session
            .open_with_journal(doc.to_owned(), jpath_s.clone(), None)
            .expect("open_with_journal");
        session
            .apply_command(
                r#"{"op":"setProjectMetadata","width":1920}"#.to_owned(),
                Some(1),
                None,
            )
            .expect("edit 1");
        assert_eq!(
            session
                .recover_journal(jpath_s.clone(), None)
                .expect("recover"),
            2
        );
        session
            .apply_command(
                r#"{"op":"setProjectMetadata","width":2560}"#.to_owned(),
                Some(2),
                None,
            )
            .expect("edit 2");
        assert_eq!(
            session
                .open_with_journal(doc.to_owned(), jpath_s.clone(), None)
                .expect("reopen"),
            1
        );
        assert!(session.discard_journal(jpath_s.clone()).expect("discard"));
        assert!(!session.reset_journal(jpath_s).expect("reset missing"));
        session.close();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
