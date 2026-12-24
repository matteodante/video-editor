use crate::bridge_ops::{
    apply_command_json, discard_journal_file, format_session_error, merge_media_paths,
    parse_command_value, redo_to_json, session_history_depths, undo_to_json,
};
use crate::stack_guard;
use crate::{
    files_of, reason, registered_color_spaces, registered_stabilization_inspector,
    registered_stage_provider,
};
use editor_core::project::Project;
use editor_engine::api::EngineApi;
use napi::bindgen_prelude::*;
use napi_derive::napi;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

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
    pub(crate) api: Mutex<Option<EngineApi>>,
}

#[napi]
impl EngineSession {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            api: Mutex::new(None),
        }
    }

    #[napi]
    pub fn open(
        &self,
        project_json: String,
        media: Option<HashMap<String, String>>,
    ) -> Result<u32> {
        stack_guard::run_with_safe_stack(move || {
            let parsed = Project::parse(&project_json).map_err(|e| reason(e.0))?;
            let media_files = merge_media_paths(&parsed, media);
            let api = EngineApi::open(&project_json, media_files)
                .map_err(reason)?
                .with_color_spaces(registered_color_spaces())
                .with_stage_provider(registered_stage_provider())
                .with_stabilization_inspector(registered_stabilization_inspector());
            let rev = api.revision() as u32;
            let mut guard = self
                .api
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
        stack_guard::run_with_safe_stack(move || {
            let parsed = Project::parse(&project_json).map_err(|e| reason(e.0))?;
            let media_files = merge_media_paths(&parsed, media);
            let api = EngineApi::open_with_journal(&project_json, &journal_path, media_files)
                .map_err(reason)?
                .with_color_spaces(registered_color_spaces())
                .with_stage_provider(registered_stage_provider())
                .with_stabilization_inspector(registered_stabilization_inspector());
            let rev = api.revision() as u32;
            let mut guard = self
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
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
        stack_guard::run_with_safe_stack(move || {
            let api = EngineApi::recover_from_journal(&journal_path, files_of(media))
                .map_err(reason)?
                .with_color_spaces(registered_color_spaces())
                .with_stage_provider(registered_stage_provider())
                .with_stabilization_inspector(registered_stabilization_inspector());
            let rev = api.revision() as u32;
            let mut guard = self
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            *guard = Some(api);
            Ok(rev)
        })
    }

    #[napi]
    pub fn discard_journal(&self, journal_path: String) -> Result<bool> {
        discard_journal_file(Path::new(&journal_path)).map_err(reason)
    }

    #[napi]
    pub fn reset_journal(&self, journal_path: String) -> Result<bool> {
        discard_journal_file(Path::new(&journal_path)).map_err(reason)
    }

    #[napi]
    pub fn apply_command(
        &self,
        command_json: String,
        base_revision: Option<u32>,
        media: Option<HashMap<String, String>>,
    ) -> Result<String> {
        stack_guard::run_with_safe_stack(move || {
            let mut guard = self
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_mut()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            if let Some(extra) = media {
                api.extend_media_files(files_of(Some(extra)));
            }
            let (_, delta_json) =
                apply_command_json(api, &command_json, base_revision).map_err(reason)?;
            Ok(delta_json)
        })
    }

    #[napi]
    pub fn undo(&self, composition_id: Option<String>) -> Result<String> {
        stack_guard::run_with_safe_stack(move || {
            let mut guard = self
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_mut()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            let (_, delta_json) = undo_to_json(api, composition_id.as_deref()).map_err(reason)?;
            Ok(delta_json)
        })
    }

    #[napi]
    pub fn redo(&self, composition_id: Option<String>) -> Result<String> {
        stack_guard::run_with_safe_stack(move || {
            let mut guard = self
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_mut()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            let (_, delta_json) = redo_to_json(api, composition_id.as_deref()).map_err(reason)?;
            Ok(delta_json)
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
        stack_guard::run_with_safe_stack(|| {
            let guard = self
                .api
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
    /// `{ world, local, properties }` or `null`; `{ op: "scene3d", frame, view: { viewPreset,
    /// customOrbit? }, compositionId?, preview?: command }` -> the 3D scene as that view shows it; `{ op: "templatePackage", compositionId, name }`
    /// -> the package as a JSON string.
    #[napi]
    pub fn query_expression(&self, request_json: String) -> Result<String> {
        stack_guard::run_with_safe_stack(move || {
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
                    let guard = self
                        .api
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
                    use editor_core::graph::Items as _;
                    let preview = preview
                        .map(parse_command_value)
                        .transpose()
                        .map_err(reason)?;
                    let guard = self
                        .api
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
                            let world =
                                editor_core::graph::world(&scene, &item_id, frame, scene.fps)
                                    .map(|t| transform_json(&t));
                            let local = scene.node(&item_id).map(|node| {
                                transform_json(&editor_core::graph::local(
                                    &scene, &item_id, node, frame, scene.fps,
                                ))
                            });
                            let mut prop_values = serde_json::Map::new();
                            for raw_prop in &properties {
                                if let Some(prop_id) =
                                    editor_core::property_registry::PropertyRegistry::parse_id(
                                        raw_prop,
                                    )
                                    && let Ok(val) = editor_core::graph::property_value(
                                        &scene, &item_id, &prop_id, frame, scene.fps,
                                    )
                                {
                                    prop_values.insert(raw_prop.clone(), property_value_json(&val));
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
                    }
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
                    let guard = self
                        .api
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
                    let guard = self
                        .api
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
        stack_guard::run_with_safe_stack(move || {
            let mut guard = self
                .api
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
        stack_guard::run_with_safe_stack(move || {
            let mut guard = self
                .api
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
    }
}

impl Default for EngineSession {
    fn default() -> Self {
        Self::new()
    }
}
