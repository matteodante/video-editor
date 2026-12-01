//! Project JSON reader (`SCHEMA_VERSION` 15).
//!
//! Parses project metadata, tracks, items, compositions, transitions, masks, and keyframes into
//! [`Project`]. Unknown extra UI fields emit non-fatal warnings in [`Project::warnings`] instead
//! of breaking parsing (D24), while genuinely unimplemented product features still fail clearly.

mod audio;
mod items;
mod parse;
mod shape;
#[cfg(test)]
mod tests;
mod text;
mod timeline;
mod types;

pub use types::{
    AdjustmentLayer, ClipLook, Composition, Content, Controller, Draw, Layer, MaskLayer,
    MaskShapeKind, MaskVertex, MotionBlurSpec, Project, ReadMemo, ShadowPiece, ShadowRange,
    StabilizationSettings, Timeline, TransitionDraw, TriangleDirection,
};

use parse::{
    METADATA_KEYS, TIMELINE_KEYS, hex_colour, number, object, required_number, warn_unknown_keys,
};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;
use timeline::{composition, timeline_body};

/// The project schema this reader reads.
pub const SCHEMA_VERSION: u64 = 15;

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectError(pub String);

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProjectError {}

pub(super) fn refuse(message: impl Into<String>) -> ProjectError {
    ProjectError(message.into())
}

impl Project {
    /// Reads a project file's JSON.
    pub fn parse(json: &str) -> Result<Self, ProjectError> {
        let root: Value =
            serde_json::from_str(json).map_err(|e| refuse(format!("not JSON: {e}")))?;
        Self::from_value(&root)
    }

    /// A project file already read as JSON (`crate::document` keeps one and patches it).
    pub fn from_value(root: &Value) -> Result<Self, ProjectError> {
        Self::read(root, None)
    }

    /// Keeps each root item and keyframe record read in `memo` and re-reads only changed records.
    pub fn from_value_memo(root: &Value, memo: &mut ReadMemo) -> Result<Self, ProjectError> {
        Self::read(root, Some(memo))
    }

    fn read(root: &Value, memo: Option<&mut ReadMemo>) -> Result<Self, ProjectError> {
        let mut warnings = Vec::new();
        let root = object(root, "the project")?;
        let schema = root
            .get("schemaVersion")
            .and_then(Value::as_u64)
            .ok_or_else(|| refuse("the project has no schemaVersion"))?;
        if schema != SCHEMA_VERSION {
            return Err(refuse(format!(
                "the project is at schema {schema}; v2 reads {SCHEMA_VERSION} (older files must be migrated first)"
            )));
        }
        let metadata = object(
            root.get("metadata")
                .ok_or_else(|| refuse("the project has no metadata"))?,
            "the metadata",
        )?;
        warn_unknown_keys(metadata, METADATA_KEYS, "the metadata", &mut warnings);
        let size = |key: &str| -> Result<u32, ProjectError> {
            let v = required_number(metadata, key, "the metadata")?;
            if v.fract() != 0.0 || v < 1.0 || v > 16384.0 {
                return Err(refuse(format!(
                    "the metadata's `{key}` is not a canvas size"
                )));
            }
            Ok(v as u32)
        };
        let background = match metadata.get("backgroundColor") {
            None | Some(Value::Null) => [0, 0, 0],
            Some(v) => v.as_str().and_then(hex_colour).ok_or_else(|| {
                refuse(format!(
                    "the background colour {v} is not #rrggbb, which v2 does not read yet"
                ))
            })?,
        };
        let timeline = object(
            root.get("timeline")
                .ok_or_else(|| refuse("the project has no timeline"))?,
            "the timeline",
        )?;
        let bus_audio_eq = timeline
            .get("busAudioEq")
            .filter(|v| !v.is_null())
            .and_then(crate::audio_dsp::AudioEqSettings::from_value);
        warn_unknown_keys(timeline, TIMELINE_KEYS, "the timeline", &mut warnings);
        let body = timeline_body(timeline, "the timeline", false, memo, &mut warnings)?;
        let mut compositions = HashMap::new();
        if let Some(list) = timeline.get("compositions").filter(|v| !v.is_null()) {
            for value in list
                .as_array()
                .ok_or_else(|| refuse("the timeline's `compositions` is not a list"))?
            {
                let (id, c) = composition(value, &mut warnings)?;
                compositions.insert(id, c);
            }
        }
        let media = parse_native_media_map(root);
        let project = Self {
            width: size("width")?,
            height: size("height")?,
            fps: required_number(metadata, "fps", "the metadata")?,
            master_bus_db: number(timeline, "masterBusDb", "the timeline")?.unwrap_or(0.0),
            bus_audio_eq,
            background,
            timeline: body,
            compositions,
            media,
            warnings,
        };
        project.refuse_cycles()?;
        Ok(project)
    }

    fn refuse_cycles(&self) -> Result<(), ProjectError> {
        fn visit<'a>(
            project: &'a Project,
            id: &'a str,
            path: &mut Vec<&'a str>,
        ) -> Result<(), ProjectError> {
            if path.contains(&id) {
                return Err(refuse(format!(
                    "the composition `{id}` plays itself ({} -> {id})",
                    path.join(" -> ")
                )));
            }
            let Some(c) = project.compositions.get(id) else {
                return Ok(());
            };
            path.push(id);
            for layer in &c.timeline.layers {
                if let Content::Composition { id: inner, .. } = &layer.content {
                    visit(project, inner, path)?;
                }
            }
            path.pop();
            Ok(())
        }
        for id in self.compositions.keys() {
            visit(self, id, &mut Vec::new())?;
        }
        Ok(())
    }
}

fn parse_native_media_map(root: &serde_json::Map<String, Value>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(Value::Object(map)) = root.get("media") else {
        return out;
    };
    for (id, entry) in map {
        let candidate = match entry {
            Value::String(s) => Some(s.as_str()),
            Value::Object(obj) => obj
                .get("path")
                .or_else(|| obj.get("filePath"))
                .and_then(Value::as_str),
            _ => None,
        };
        if let Some(p) = candidate {
            let trimmed = p.trim();
            if !trimmed.is_empty()
                && !trimmed.starts_with("blob:")
                && !trimmed.starts_with("http://")
                && !trimmed.starts_with("https://")
                && !trimmed.starts_with("data:")
            {
                out.insert(id.clone(), trimmed.to_owned());
            }
        }
    }
    out
}
