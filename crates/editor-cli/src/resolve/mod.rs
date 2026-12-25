//! Smart command-JSON resolution and scope-aware error hints for `editor apply`.
//!
//! Runs in `editor-cli` before `normalize_command_json` / `serde_json::from_value` so `editor-core`
//! stays free of file I/O and the core `Command` schema stays unchanged.

mod scope_refs;

pub use scope_refs::{ScopedIdRef, command_id_refs, find_not_found_scope_hint};

use editor_core::commands::SessionError;
use editor_core::project::Project;
use editor_media::probe::{MediaProbe, probe_media};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

/// Per-invocation cache of `probe_media` results so batches touching one file probe it once.
#[derive(Default)]
pub struct MediaProbeCache {
    entries: HashMap<PathBuf, Result<MediaProbe, String>>,
}

impl MediaProbeCache {
    fn probe(&mut self, path: &Path) -> Result<&MediaProbe, &str> {
        let key = path.to_path_buf();
        let entry = self
            .entries
            .entry(key)
            .or_insert_with(|| probe_media(path).map_err(|e| e.to_string()));
        match entry {
            Ok(mp) => Ok(mp),
            Err(msg) => Err(msg.as_str()),
        }
    }
}

/// Resolves a top-level command JSON value against `project`, tracking temporary media and
/// composition FPS changes across subcommands inside a `batch`.
pub fn resolve_project_command_json(
    val: Value,
    project: &Project,
    project_dir: &Path,
    probe_cache: &mut MediaProbeCache,
    warnings: &mut Vec<String>,
) -> Result<Value, SessionError> {
    let mut media = project.media.clone();
    let mut comp_fps: HashMap<String, f64> = project
        .compositions
        .iter()
        .map(|(id, c)| (id.clone(), c.fps))
        .collect();
    resolve_command_json(
        val,
        project,
        project_dir,
        &mut media,
        &mut comp_fps,
        probe_cache,
        warnings,
        None,
    )
}

/// Resolves `source.path` and fills missing source facts (`sourceFps`, `sourceSize`,
/// `sourceDuration`, `hasAudio`) on `insertEdit` / `overwriteEdit` (including inside `batch`).
#[allow(clippy::too_many_arguments)]
pub fn resolve_command_json(
    mut val: Value,
    project: &Project,
    project_dir: &Path,
    media: &mut HashMap<String, String>,
    comp_fps: &mut HashMap<String, f64>,
    probe_cache: &mut MediaProbeCache,
    warnings: &mut Vec<String>,
    inherited_comp_id: Option<&str>,
) -> Result<Value, SessionError> {
    let Some(obj) = val.as_object_mut() else {
        return Ok(val);
    };
    let Some(op) = obj.get("op").and_then(Value::as_str).map(str::to_owned) else {
        return Ok(val);
    };

    match op.as_str() {
        "setMediaPath" => {
            if let (Some(id), Some(path)) = (
                get_non_empty_str(obj, "mediaId", "media_id"),
                obj.get("path").and_then(Value::as_str),
            ) {
                media.insert(id.to_owned(), path.to_owned());
            }
            Ok(val)
        }
        "removeMediaPath" => {
            if let Some(id) = get_non_empty_str(obj, "mediaId", "media_id") {
                media.remove(id);
            }
            Ok(val)
        }
        "createComposition" | "updateComposition" => {
            if let (Some(id), Some(fps)) = (
                get_non_empty_str(obj, "id", "id"),
                get_positive_f64(obj, "fps", "fps"),
            ) {
                comp_fps.insert(id.to_owned(), fps);
            }
            Ok(val)
        }
        "upsertComposition" => {
            if let Some(raw_json) = get_non_empty_str(obj, "compositionJson", "composition_json")
                && let Ok(Value::Object(comp_obj)) = serde_json::from_str::<Value>(raw_json)
                && let (Some(id), Some(fps)) = (
                    get_non_empty_str(&comp_obj, "id", "id"),
                    get_positive_f64(&comp_obj, "fps", "fps"),
                )
            {
                comp_fps.insert(id.to_owned(), fps);
            }
            Ok(val)
        }
        "deleteComposition" => {
            if let Some(id) = get_non_empty_str(obj, "id", "id") {
                comp_fps.remove(id);
            }
            Ok(val)
        }
        "batch" => {
            let batch_comp = get_non_empty_str(obj, "compositionId", "composition_id")
                .map(str::to_owned)
                .or_else(|| inherited_comp_id.map(str::to_owned));
            if let Some(Value::Array(sub_cmds)) = obj.get_mut("commands") {
                for sub in sub_cmds.iter_mut() {
                    let owned = std::mem::replace(sub, Value::Null);
                    *sub = resolve_command_json(
                        owned,
                        project,
                        project_dir,
                        media,
                        comp_fps,
                        probe_cache,
                        warnings,
                        batch_comp.as_deref(),
                    )?;
                }
            }
            Ok(val)
        }
        "insertEdit" | "overwriteEdit" => {
            let target_comp = get_non_empty_str(obj, "compositionId", "composition_id")
                .map(str::to_owned)
                .or_else(|| inherited_comp_id.map(str::to_owned));
            let target_fps = target_comp
                .as_deref()
                .and_then(|cid| {
                    comp_fps
                        .get(cid)
                        .copied()
                        .or_else(|| project.compositions.get(cid).map(|c| c.fps))
                })
                .unwrap_or(project.fps);
            if let Some(source) = obj.get_mut("source").and_then(Value::as_object_mut) {
                resolve_edit_source(
                    source,
                    target_fps,
                    project_dir,
                    media,
                    probe_cache,
                    warnings,
                )?;
            }
            Ok(val)
        }
        _ => Ok(val),
    }
}

fn resolve_edit_source(
    source: &mut Map<String, Value>,
    target_fps: f64,
    project_dir: &Path,
    media: &HashMap<String, String>,
    probe_cache: &mut MediaProbeCache,
    warnings: &mut Vec<String>,
) -> Result<(), SessionError> {
    if let Some(path_val) = source.remove("path")
        && !path_val.is_null()
    {
        let raw_path = path_val.as_str().ok_or_else(|| SessionError::Invalid {
            reason: "source.path must be a string".into(),
        })?;
        if raw_path.is_empty() {
            return Err(SessionError::Invalid {
                reason: "source.path must not be empty".into(),
            });
        }
        if get_non_empty_str(source, "mediaId", "media_id").is_none() {
            let matched = find_media_id_by_path(media, raw_path, project_dir).ok_or_else(|| {
                SessionError::NotFound {
                    what: format!(
                        "media path `{raw_path}` is not linked to this project; call `import_media` first"
                    ),
                }
            })?;
            source.remove("media_id");
            source.insert("mediaId".into(), Value::String(matched));
        }
    }

    let Some(kind) = source
        .get("kind")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return Ok(());
    };
    if !matches!(kind.as_str(), "video" | "audio" | "image") {
        return Ok(());
    }

    let has_fps = has_non_null(source, "sourceFps", "source_fps");
    let has_size = has_non_null(source, "sourceSize", "source_size");
    let has_dur = has_non_null(source, "sourceDuration", "source_duration");
    let has_audio_flag = has_non_null(source, "hasAudio", "has_audio");

    let needs_probe = match kind.as_str() {
        "video" => !has_fps || !has_size || !has_dur || !has_audio_flag,
        "audio" => !has_fps || !has_dur,
        "image" => !has_size,
        _ => false,
    };
    if !needs_probe {
        return Ok(());
    }

    let Some(media_id) = get_non_empty_str(source, "mediaId", "media_id").map(str::to_owned) else {
        return Ok(());
    };
    let Some(raw_media_path) = media.get(&media_id) else {
        push_unique(
            warnings,
            format!(
                "media `{media_id}` has no path in project.media; missing source facts were left unset"
            ),
        );
        return Ok(());
    };

    let resolved_path = resolve_against_dir(raw_media_path, project_dir);
    let mp = match probe_cache.probe(&resolved_path) {
        Ok(mp) => mp,
        Err(err) => {
            push_unique(
                warnings,
                format!(
                    "could not probe media `{media_id}` ({}): {err}; missing source facts were left unset",
                    resolved_path.display()
                ),
            );
            return Ok(());
        }
    };

    if kind == "video" || kind == "audio" {
        // Audio-only files probe as fps 0: never fill sourceFps with 0.
        if !has_fps
            && mp.fps.is_finite()
            && mp.fps > 0.0
            && let Some(num) = serde_json::Number::from_f64(mp.fps)
        {
            source.remove("source_fps");
            source.insert("sourceFps".into(), Value::Number(num));
        }

        let effective_fps = get_positive_f64(source, "sourceFps", "source_fps")
            .or_else(|| (mp.fps.is_finite() && mp.fps > 0.0).then_some(mp.fps))
            .unwrap_or_else(|| {
                if target_fps.is_finite() && target_fps > 0.0 {
                    target_fps
                } else {
                    30.0
                }
            });

        if !has_dur
            && mp.duration.is_finite()
            && mp.duration > 0.0
            && effective_fps.is_finite()
            && effective_fps > 0.0
        {
            let frames = (mp.duration * effective_fps).round().max(1.0);
            if let Some(num) = serde_json::Number::from_f64(frames) {
                source.remove("source_duration");
                source.insert("sourceDuration".into(), Value::Number(num));
            }
        }
    }

    if (kind == "video" || kind == "image") && !has_size && mp.width > 0 && mp.height > 0 {
        source.remove("source_size");
        source.insert(
            "sourceSize".into(),
            Value::Array(vec![Value::from(mp.width), Value::from(mp.height)]),
        );
    }

    if kind == "video" && !has_audio_flag {
        source.remove("has_audio");
        source.insert("hasAudio".into(), Value::Bool(mp.audio_codec.is_some()));
    }

    Ok(())
}

/// Formats `err` as structured JSON, enriching `SessionError::NotFound` with a cross-scope hint
/// and `compositionId` field when a referenced ID lives in another scope of `project`.
pub fn format_session_error_json(
    err: SessionError,
    id_refs: &[ScopedIdRef],
    project: &Project,
) -> Result<String, String> {
    let (final_err, hint_comp) = match err {
        SessionError::NotFound { what } => {
            if let Some(hint) = find_not_found_scope_hint(&what, id_refs, project) {
                (
                    SessionError::NotFound {
                        what: format!("{what} ({})", hint.message_suffix),
                    },
                    Some(hint.composition_id),
                )
            } else {
                (SessionError::NotFound { what }, None)
            }
        }
        other => (other, None),
    };
    let message = final_err.to_string();
    match serde_json::to_value(&final_err) {
        Ok(mut val) => {
            if let Some(obj) = val.as_object_mut() {
                obj.insert("message".into(), Value::String(message));
                if let Some(comp_id) = hint_comp {
                    obj.insert(
                        "compositionId".into(),
                        comp_id.map_or(Value::Null, Value::String),
                    );
                }
            }
            Ok(val.to_string())
        }
        Err(_) => Err(message),
    }
}

fn find_media_id_by_path(
    media: &HashMap<String, String>,
    raw_path: &str,
    project_dir: &Path,
) -> Option<String> {
    let mut keys: Vec<&String> = media.keys().collect();
    keys.sort();
    for key in keys {
        if let Some(stored) = media.get(key)
            && same_fs_path(stored, raw_path, project_dir)
        {
            return Some(key.clone());
        }
    }
    None
}

/// Port of `sameFsPath` from `mcp-server/src/library.mjs`, also resolving paths relative to the
/// project folder and normalizing separators / `.` / `..` segments.
pub fn same_fs_path(a: &str, b: &str, project_dir: &Path) -> bool {
    if same_raw_string(a, b) {
        return true;
    }
    let pa = lexical_normalize(&resolve_against_dir(a, project_dir));
    let pb = lexical_normalize(&resolve_against_dir(b, project_dir));
    if same_path_buf(&pa, &pb) {
        return true;
    }
    if let (Ok(ca), Ok(cb)) = (std::fs::canonicalize(&pa), std::fs::canonicalize(&pb)) {
        return same_path_buf(&ca, &cb);
    }
    false
}

fn same_raw_string(a: &str, b: &str) -> bool {
    #[cfg(windows)]
    {
        a.replace('\\', "/")
            .eq_ignore_ascii_case(&b.replace('\\', "/"))
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn same_path_buf(a: &Path, b: &Path) -> bool {
    same_raw_string(&a.to_string_lossy(), &b.to_string_lossy())
}

fn resolve_against_dir(raw: &str, dir: &Path) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        dir.join(p)
    }
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn has_non_null(obj: &Map<String, Value>, camel: &str, snake: &str) -> bool {
    obj.get(camel).is_some_and(|v| !v.is_null()) || obj.get(snake).is_some_and(|v| !v.is_null())
}

fn get_non_empty_str<'a>(obj: &'a Map<String, Value>, camel: &str, snake: &str) -> Option<&'a str> {
    obj.get(camel)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            obj.get(snake)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
}

fn get_positive_f64(obj: &Map<String, Value>, camel: &str, snake: &str) -> Option<f64> {
    obj.get(camel)
        .and_then(Value::as_f64)
        .or_else(|| obj.get(snake).and_then(Value::as_f64))
        .filter(|v| v.is_finite() && *v > 0.0)
}

fn push_unique(warnings: &mut Vec<String>, msg: String) {
    if !warnings.contains(&msg) {
        warnings.push(msg);
    }
}
