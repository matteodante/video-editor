//! Editorial timeline interchange for OpenTimelineIO (`.otio`), Final Cut Pro XML 1.10 (`.fcpxml`),
//! CMX 3600 EDL (`.edl`), and audio-stem AAF (`.aaf`).
//!
//! Every parser and writer is pure, deterministic, and non-panicking: unsupported third-party
//! effects, clamped speed rates, and missing media references are surfaced as structured
//! non-fatal [`InterchangeWarning`]s rather than crashing or failing silently.

pub mod aaf;
pub mod ae_bridge;
pub mod edl;
pub mod fcpxml;
pub mod otio;

pub use ae_bridge::{
    AE_BRIDGE_VERSION, AeImportOutput, AeImportReport, AeUnsupportedEffect, import_ae_bridge_json,
};

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::path::Path;

use crate::audio::mixer::Routing;
use crate::project::types::{AudioItem, Content, EmbeddedAudio, Layer, Project, Timeline, Track};
use crate::project::{ProjectError, WorkingFormat};
use crate::time::{Rate, to_rate};
use crate::timeline::position::ClipTiming;
use crate::timeline::video::VideoClip;
use crate::transitions::{Timing, Transition, is_supported_transition, resolve_windows};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Supported editorial timeline interchange formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InterchangeFormat {
    Otio,
    Fcpxml,
    Edl,
    Aaf,
    AeBridge,
}

impl InterchangeFormat {
    /// Resolves a format from a file extension or short name (with or without leading dot).
    pub fn from_extension(extension: &str) -> Option<Self> {
        let ext = extension
            .trim()
            .strip_prefix('.')
            .unwrap_or(extension.trim());
        match ext.to_ascii_lowercase().as_str() {
            "otio" => Some(Self::Otio),
            "fcpxml" | "xml" => Some(Self::Fcpxml),
            "edl" => Some(Self::Edl),
            "aaf" => Some(Self::Aaf),
            "aebridge" | "aejson" | "ae-bridge" => Some(Self::AeBridge),
            _ => None,
        }
    }

    /// Resolves a format from a file path, supporting compound suffixes like `.aebridge.json`.
    pub fn from_path(path: &Path) -> Option<Self> {
        let file_name = path.file_name().and_then(|n| n.to_str()).map(str::trim)?;
        let lower = file_name.to_ascii_lowercase();
        if lower.ends_with(".aebridge.json") || lower.ends_with(".ae-bridge.json") {
            return Some(Self::AeBridge);
        }
        path.extension()
            .and_then(|e| e.to_str())
            .and_then(Self::from_extension)
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Otio => "otio",
            Self::Fcpxml => "fcpxml",
            Self::Edl => "edl",
            Self::Aaf => "aaf",
            Self::AeBridge => "aebridge",
        }
    }

    pub fn as_str(self) -> &'static str {
        self.extension()
    }

    pub fn is_binary(self) -> bool {
        matches!(self, Self::Aaf)
    }
}

impl fmt::Display for InterchangeFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Severity of a non-fatal interchange diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WarningSeverity {
    Info,
    Warning,
}

/// Structured non-fatal warning emitted during timeline import or export.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterchangeWarning {
    pub code: String,
    pub severity: WarningSeverity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip_id: Option<String>,
    pub message: String,
}

impl InterchangeWarning {
    pub fn warning(
        code: impl Into<String>,
        track_id: Option<String>,
        clip_id: Option<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            severity: WarningSeverity::Warning,
            track_id,
            clip_id,
            message: message.into(),
        }
    }

    pub fn info(
        code: impl Into<String>,
        track_id: Option<String>,
        clip_id: Option<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            severity: WarningSeverity::Info,
            track_id,
            clip_id,
            message: message.into(),
        }
    }
}

/// Output of an interchange import or export operation paired with non-fatal structured warnings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterchangeResult<T> {
    pub value: T,
    pub warnings: Vec<InterchangeWarning>,
}

impl<T> InterchangeResult<T> {
    pub fn new(value: T, warnings: Vec<InterchangeWarning>) -> Self {
        Self { value, warnings }
    }
}

/// Fatal interchange error when input bytes cannot be parsed or serialized.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterchangeError {
    pub format: InterchangeFormat,
    pub message: String,
}

impl InterchangeError {
    pub fn new(format: InterchangeFormat, message: impl Into<String>) -> Self {
        Self {
            format,
            message: message.into(),
        }
    }
}

impl fmt::Display for InterchangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} interchange error: {}", self.format, self.message)
    }
}

impl std::error::Error for InterchangeError {}

/// Editorial marker positioned in project timeline frames.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineMarker {
    pub id: String,
    pub frame: i64,
    #[serde(default)]
    pub duration: i64,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub comment: String,
}

fn default_true() -> bool {
    true
}

/// Options controlling timeline import and export behavior.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterchangeOptions {
    /// Sequence/project title override on export or fallback on import.
    #[serde(default)]
    pub name: Option<String>,
    /// Editorial markers to export alongside the project timeline.
    #[serde(default)]
    pub markers: Vec<TimelineMarker>,
    /// Default canvas width when importing formats that omit frame dimensions (EDL, audio-stem AAF).
    #[serde(default)]
    pub default_width: Option<u32>,
    /// Default canvas height when importing formats that omit frame dimensions.
    #[serde(default)]
    pub default_height: Option<u32>,
    /// Default timeline frame rate when importing formats that omit FPS (EDL, some AAF files).
    #[serde(default)]
    pub default_fps: Option<f64>,
    /// Use SMPTE drop-frame timecode (`;`) when writing 29.97 / 59.94 fps EDLs.
    #[serde(default)]
    pub drop_frame: bool,
    /// Audio sample rate (Hz) used when writing audio-stem AAF files (default 48000).
    #[serde(default)]
    pub sample_rate: Option<u32>,
    /// Include unmuted embedded audio from video clips when exporting audio-stem AAF.
    #[serde(default = "default_true")]
    pub include_embedded_audio: bool,
}

impl Default for InterchangeOptions {
    fn default() -> Self {
        Self {
            name: None,
            markers: Vec::new(),
            default_width: None,
            default_height: None,
            default_fps: None,
            drop_frame: false,
            sample_rate: None,
            include_embedded_audio: true,
        }
    }
}

/// Decoded timeline project, sequence name, and markers returned by format importers.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedProject {
    pub name: String,
    pub project: Project,
    pub markers: Vec<TimelineMarker>,
}

/// Maximum input payload accepted by interchange parsers (64 MiB) to prevent OOM on adversarial inputs.
pub(crate) const MAX_INTERCHANGE_INPUT_BYTES: usize = 64 * 1024 * 1024;
/// Minimum/maximum supported clip speed rate.
pub(crate) const MIN_INTERCHANGE_SPEED: f64 = 0.1;
pub(crate) const MAX_INTERCHANGE_SPEED: f64 = 16.0;
pub(crate) const DEFAULT_WIDTH: u32 = 1920;
pub(crate) const DEFAULT_HEIGHT: u32 = 1080;
pub(crate) const DEFAULT_FPS: f64 = 30.0;
pub(crate) const DEFAULT_SAMPLE_RATE: u32 = 48_000;

/// Exports a parsed [`Project`] to the requested interchange format bytes.
pub fn export_project_bytes(
    project: &Project,
    format: InterchangeFormat,
    options: &InterchangeOptions,
) -> Result<InterchangeResult<Vec<u8>>, InterchangeError> {
    match format {
        InterchangeFormat::Otio => {
            let res = otio::export_otio(project, options)?;
            Ok(InterchangeResult::new(res.value.into_bytes(), res.warnings))
        }
        InterchangeFormat::Fcpxml => {
            let res = fcpxml::export_fcpxml(project, options)?;
            Ok(InterchangeResult::new(res.value.into_bytes(), res.warnings))
        }
        InterchangeFormat::Edl => {
            let res = edl::export_edl(project, options)?;
            Ok(InterchangeResult::new(res.value.into_bytes(), res.warnings))
        }
        InterchangeFormat::Aaf => aaf::export_aaf(project, options),
        InterchangeFormat::AeBridge => Err(InterchangeError::new(
            InterchangeFormat::AeBridge,
            "AE bridge format is import-only (generated by scripts/ae-export-bridge.jsx)",
        )),
    }
}

/// Imports interchange format bytes into an [`ImportedProject`].
pub fn import_project_bytes(
    bytes: &[u8],
    format: InterchangeFormat,
    options: &InterchangeOptions,
) -> Result<InterchangeResult<ImportedProject>, InterchangeError> {
    if bytes.len() > MAX_INTERCHANGE_INPUT_BYTES {
        return Err(InterchangeError::new(
            format,
            format!(
                "input size {} exceeds maximum allowed {} bytes",
                bytes.len(),
                MAX_INTERCHANGE_INPUT_BYTES
            ),
        ));
    }
    match format {
        InterchangeFormat::Otio => {
            let text = std::str::from_utf8(bytes)
                .map_err(|e| InterchangeError::new(format, format!("invalid UTF-8: {e}")))?;
            otio::import_otio(text, options)
        }
        InterchangeFormat::Fcpxml => {
            let text = std::str::from_utf8(bytes)
                .map_err(|e| InterchangeError::new(format, format!("invalid UTF-8: {e}")))?;
            fcpxml::import_fcpxml(text, options)
        }
        InterchangeFormat::Edl => {
            let text = std::str::from_utf8(bytes)
                .map_err(|e| InterchangeError::new(format, format!("invalid UTF-8: {e}")))?;
            edl::import_edl(text, options)
        }
        InterchangeFormat::Aaf => aaf::import_aaf(bytes, options),
        InterchangeFormat::AeBridge => {
            let text = std::str::from_utf8(bytes)
                .map_err(|e| InterchangeError::new(format, format!("invalid UTF-8: {e}")))?;
            ae_bridge::import_ae_bridge(text, options)
        }
    }
}

/// Parses a schema `2.1` project JSON string (preserving `name` and `timeline.markers` when present)
/// and exports it to the requested interchange format bytes.
pub fn export_project_json(
    project_json: &str,
    format: InterchangeFormat,
    options: &InterchangeOptions,
) -> Result<InterchangeResult<Vec<u8>>, InterchangeError> {
    let project = Project::parse(project_json)
        .map_err(|e: ProjectError| InterchangeError::new(format, format!("parse project: {e}")))?;
    let mut merged = options.clone();
    if let Ok(root) = serde_json::from_str::<Value>(project_json) {
        if merged.name.is_none()
            && let Some(name) = root.get("name").and_then(Value::as_str)
            && !name.trim().is_empty()
        {
            merged.name = Some(name.to_owned());
        }
        if merged.markers.is_empty()
            && let Some(arr) = root
                .get("timeline")
                .and_then(|tl| tl.get("markers"))
                .and_then(Value::as_array)
        {
            for (idx, entry) in arr.iter().enumerate() {
                let Some(obj) = entry.as_object() else {
                    continue;
                };
                let Some(frame) = obj.get("frame").and_then(Value::as_f64) else {
                    continue;
                };
                if !frame.is_finite() {
                    continue;
                }
                let id = obj
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("marker-{}", idx + 1));
                let label = obj
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let color = obj
                    .get("color")
                    .and_then(Value::as_str)
                    .unwrap_or("#3b82f6")
                    .to_owned();
                let comment = obj
                    .get("comment")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let duration = obj
                    .get("duration")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    .max(0);
                merged.markers.push(TimelineMarker {
                    id,
                    frame: frame.round() as i64,
                    duration,
                    label,
                    color,
                    comment,
                });
            }
        }
    }
    export_project_bytes(&project, format, &merged)
}

/// Serializes an [`ImportedProject`] to a schema `2.1` JSON string, injecting `name` and
/// `timeline.markers`.
pub fn imported_project_to_json(
    imported: &ImportedProject,
    format: InterchangeFormat,
) -> Result<String, InterchangeError> {
    let base_json = imported
        .project
        .to_json()
        .map_err(|e| InterchangeError::new(format, format!("serialize imported project: {e}")))?;
    let mut root: Value = serde_json::from_str(&base_json)
        .map_err(|e| InterchangeError::new(format, format!("re-parse serialized project: {e}")))?;
    if let Some(obj) = root.as_object_mut() {
        if !imported.name.trim().is_empty() {
            obj.insert("name".into(), Value::String(imported.name.clone()));
        }
        if !imported.markers.is_empty()
            && let Some(tl) = obj.get_mut("timeline").and_then(Value::as_object_mut)
        {
            let markers: Vec<Value> = imported
                .markers
                .iter()
                .map(|m| {
                    let mut map = Map::new();
                    map.insert("id".into(), Value::String(m.id.clone()));
                    map.insert("frame".into(), json!(m.frame));
                    if m.duration > 0 {
                        map.insert("duration".into(), json!(m.duration));
                    }
                    if !m.label.is_empty() {
                        map.insert("label".into(), Value::String(m.label.clone()));
                    }
                    let color = if m.color.is_empty() {
                        "#3b82f6"
                    } else {
                        m.color.as_str()
                    };
                    map.insert("color".into(), Value::String(color.to_owned()));
                    if !m.comment.is_empty() {
                        map.insert("comment".into(), Value::String(m.comment.clone()));
                    }
                    Value::Object(map)
                })
                .collect();
            tl.insert("markers".into(), Value::Array(markers));
        }
    }
    serde_json::to_string(&root)
        .map_err(|e| InterchangeError::new(format, format!("encode project json: {e}")))
}

// ---------------------------------------------------------------------------
// Shared internal helpers used by otio, fcpxml, edl, and aaf
// ---------------------------------------------------------------------------

pub(crate) fn sanitize_fps(fps: f64) -> f64 {
    if fps.is_finite() && (1.0..=240.0).contains(&fps) {
        fps
    } else {
        DEFAULT_FPS
    }
}

pub(crate) fn rate_to_f64(rate: Rate) -> f64 {
    let r = rate.normalized();
    if r.den == 0 {
        DEFAULT_FPS
    } else {
        r.num as f64 / r.den as f64
    }
}

/// Converts a rational frame count `(value, rate)` into frames at `target_fps`, rounded to the
/// nearest integer frame. Supports arbitrary finite positive rates (including audio sample rates
/// like 44.1 kHz / 48 kHz / 96 kHz).
pub(crate) fn rational_to_frames(value: f64, source_rate: f64, target_fps: f64) -> i64 {
    if !value.is_finite() || !source_rate.is_finite() || source_rate <= 0.0 {
        return 0;
    }
    let dst = to_rate(sanitize_fps(target_fps));
    if source_rate <= 240.0 {
        let src = to_rate(source_rate);
        if src == dst {
            return value.round().clamp(i64::MIN as f64, i64::MAX as f64) as i64;
        }
        // frames_dst = value * (src.den / src.num) * (dst.num / dst.den)
        let num = value * (src.den as f64) * (dst.num as f64);
        let den = (src.num as f64) * (dst.den as f64);
        if den == 0.0 || !num.is_finite() {
            return 0;
        }
        let res = num / den;
        if !res.is_finite() {
            0
        } else {
            res.round().clamp(i64::MIN as f64, i64::MAX as f64) as i64
        }
    } else {
        let sec = value / source_rate;
        let res = sec * (dst.num as f64) / (dst.den as f64);
        if !res.is_finite() {
            0
        } else {
            res.round().clamp(i64::MIN as f64, i64::MAX as f64) as i64
        }
    }
}

/// Clamps an imported speed scalar into the engine's supported range, recording a non-fatal warning
/// if clamping or sign correction was required.
pub(crate) fn clamp_speed_with_warning(
    raw: f64,
    track_id: Option<&str>,
    clip_id: Option<&str>,
    warnings: &mut Vec<InterchangeWarning>,
) -> f64 {
    if !raw.is_finite() || raw <= 0.0 {
        warnings.push(InterchangeWarning::warning(
            "clamped_speed_rate",
            track_id.map(str::to_owned),
            clip_id.map(str::to_owned),
            format!("speed rate {raw} is non-positive or non-finite; defaulted to 1.0x"),
        ));
        return 1.0;
    }
    if !(MIN_INTERCHANGE_SPEED..=MAX_INTERCHANGE_SPEED).contains(&raw) {
        let clamped = raw.clamp(MIN_INTERCHANGE_SPEED, MAX_INTERCHANGE_SPEED);
        warnings.push(InterchangeWarning::warning(
            "clamped_speed_rate",
            track_id.map(str::to_owned),
            clip_id.map(str::to_owned),
            format!(
                "speed rate {raw:.4}x is outside [{MIN_INTERCHANGE_SPEED}, {MAX_INTERCHANGE_SPEED}]; clamped to {clamped:.4}x"
            ),
        ));
        return clamped;
    }
    raw
}

fn is_windows_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'/')
}

fn has_uri_scheme(s: &str) -> bool {
    (s.len() >= 7 && s[..7].eq_ignore_ascii_case("file://"))
        || (s.len() >= 7 && s[..7].eq_ignore_ascii_case("http://"))
        || (s.len() >= 8 && s[..8].eq_ignore_ascii_case("https://"))
}

/// Converts a local path or URL into an RFC 8089 `file://` URL suitable for OTIO/FCPXML/AAF
/// locators. Relative paths (such as collected `media/clip.mp4`) are preserved as-is so they are
/// not falsely promoted into root-relative `/media/clip.mp4` URLs.
pub(crate) fn path_to_file_url(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() || has_uri_scheme(trimmed) {
        return trimmed.to_owned();
    }
    let normalized = trimmed.replace('\\', "/");
    if let Some(unc_rest) = normalized.strip_prefix("//") {
        // UNC path (`\\server\share\clip.mp4` or `//server/share/clip.mp4`) -> `file://server/share/clip.mp4`
        let encoded = percent_encode_path(unc_rest);
        format!("file://{encoded}")
    } else if normalized.starts_with('/') {
        let encoded = percent_encode_path(&normalized);
        format!("file://{encoded}")
    } else if is_windows_drive_path(&normalized) {
        let encoded = percent_encode_path(&normalized);
        format!("file:///{encoded}")
    } else {
        // Relative path: do not fabricate `file:///` root prefix.
        normalized
    }
}

fn strip_leading_slash_for_win_drive(decoded: String) -> String {
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        decoded[1..].to_owned()
    } else {
        decoded
    }
}

/// Converts an RFC 8089 `file://` URL back into a clean filesystem path string, preserving
/// Windows UNC hosts (`file://server/share/...` -> `//server/share/...`) and handling
/// case-insensitive `localhost` authority.
pub(crate) fn file_url_to_path(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.len() < 7 || !trimmed[..7].eq_ignore_ascii_case("file://") {
        return trimmed.to_owned();
    }
    let after_scheme = &trimmed[7..];
    if after_scheme.starts_with('/') {
        // Empty authority: `file:///Volumes/SSD/clip.mp4` or `file:///C:/clip.mp4`
        let decoded = percent_decode(after_scheme);
        return strip_leading_slash_for_win_drive(decoded);
    }
    if let Some(slash) = after_scheme.find('/') {
        let authority = &after_scheme[..slash];
        let path_part = &after_scheme[slash..];
        if authority.eq_ignore_ascii_case("localhost") {
            let decoded = percent_decode(path_part);
            return strip_leading_slash_for_win_drive(decoded);
        }
        let host = percent_decode(authority);
        let decoded_path = percent_decode(path_part);
        format!("//{host}{decoded_path}")
    } else if after_scheme.eq_ignore_ascii_case("localhost") {
        "/".to_owned()
    } else {
        format!("//{}", percent_decode(after_scheme))
    }
}

fn percent_encode_path(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        let keep =
            b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~' | b':');
        if keep {
            out.push(char::from(b));
        } else {
            out.push('%');
            let hi = hex_nibble(b >> 4);
            let lo = hex_nibble(b & 0x0f);
            out.push(hi);
            out.push(lo);
        }
    }
    out
}

fn hex_nibble(n: u8) -> char {
    match n {
        0..=9 => char::from(b'0' + n),
        10..=15 => char::from(b'A' + (n - 10)),
        _ => '0',
    }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// Extracts the base filename (stem + extension) from a path or URL.
pub(crate) fn basename_of(path: &str) -> String {
    let cleaned = file_url_to_path(path);
    cleaned
        .rsplit(['/', '\\'])
        .find(|s| !s.is_empty())
        .unwrap_or(cleaned.as_str())
        .to_owned()
}

/// Collects non-fatal warnings for project features that editorial interchange formats cannot express
/// (GPU effects, layer styles, color looks, stabilization, audio EQ/ducking, non-video generators).
pub(crate) fn warn_unrepresented_project_features(
    project: &Project,
    format: InterchangeFormat,
    warnings: &mut Vec<InterchangeWarning>,
) {
    for layer in &project.timeline.layers {
        for eff in &layer.effects {
            warnings.push(InterchangeWarning::warning(
                "unsupported_effect",
                Some(layer.track_id.clone()),
                Some(layer.id.clone()),
                format!(
                    "{format} export does not represent GPU effect `{}` on clip `{}`",
                    eff.kind, layer.id
                ),
            ));
        }
        if !layer.layer_styles.is_empty() {
            warnings.push(InterchangeWarning::warning(
                "unsupported_effect",
                Some(layer.track_id.clone()),
                Some(layer.id.clone()),
                format!(
                    "{format} export omits {} layer style(s) on clip `{}`",
                    layer.layer_styles.len(),
                    layer.id
                ),
            ));
        }
        if !layer.motion_layers.is_empty() || !layer.motion_modifiers.is_empty() {
            warnings.push(InterchangeWarning::info(
                "unsupported_effect",
                Some(layer.track_id.clone()),
                Some(layer.id.clone()),
                format!(
                    "{format} export omits procedural motion layers/modifiers on clip `{}`",
                    layer.id
                ),
            ));
        }
        match &layer.content {
            Content::Video {
                look,
                stabilization,
                motion_blur,
                ..
            } => {
                if let Some(lk) = look {
                    warnings.push(InterchangeWarning::info(
                        "unsupported_effect",
                        Some(layer.track_id.clone()),
                        Some(layer.id.clone()),
                        format!(
                            "{format} export omits color look `{}` on clip `{}`",
                            lk.id, layer.id
                        ),
                    ));
                }
                if stabilization.as_ref().is_some_and(|s| s.enabled) {
                    warnings.push(InterchangeWarning::info(
                        "unsupported_effect",
                        Some(layer.track_id.clone()),
                        Some(layer.id.clone()),
                        format!(
                            "{format} export omits stabilization metadata on clip `{}`",
                            layer.id
                        ),
                    ));
                }
                if motion_blur.is_some() {
                    warnings.push(InterchangeWarning::info(
                        "unsupported_effect",
                        Some(layer.track_id.clone()),
                        Some(layer.id.clone()),
                        format!("{format} export omits motion blur on clip `{}`", layer.id),
                    ));
                }
            }
            Content::Image { .. } => {}
            other => {
                let kind_name = match other {
                    Content::Text(_) => "text",
                    Content::Shape(_) => "shape",
                    Content::Lottie { .. } => "lottie",
                    Content::Subtitle(_) => "subtitle",
                    Content::Composition { .. } => "nested composition",
                    Content::GltfModel(_) => "3D model",
                    Content::Null => "null",
                    Content::Video { .. } | Content::Image { .. } => unreachable!(),
                };
                warnings.push(InterchangeWarning::warning(
                    "unsupported_layer_kind",
                    Some(layer.track_id.clone()),
                    Some(layer.id.clone()),
                    format!("{format} export omits {kind_name} layer `{}`", layer.id),
                ));
            }
        }
    }
    if !project.timeline.masks.is_empty() {
        warnings.push(InterchangeWarning::info(
            "unsupported_feature",
            None,
            None,
            format!(
                "{format} export omits {} mask layer(s)",
                project.timeline.masks.len()
            ),
        ));
    }
    if !project.timeline.adjustments.is_empty() {
        warnings.push(InterchangeWarning::info(
            "unsupported_feature",
            None,
            None,
            format!(
                "{format} export omits {} adjustment layer(s)",
                project.timeline.adjustments.len()
            ),
        ));
    }
    if !project.timeline.cameras.is_empty() || !project.timeline.lights.is_empty() {
        warnings.push(InterchangeWarning::info(
            "unsupported_feature",
            None,
            None,
            format!(
                "{format} export omits 3D scene items ({} camera(s), {} light(s))",
                project.timeline.cameras.len(),
                project.timeline.lights.len()
            ),
        ));
    }
    if !project.timeline.extrusions.is_empty() {
        warnings.push(InterchangeWarning::info(
            "unsupported_feature",
            None,
            None,
            format!(
                "{format} export omits {} 3D extrusion(s)",
                project.timeline.extrusions.len()
            ),
        ));
    }
    for audio in &project.timeline.audio {
        if audio.eq.as_ref().is_some_and(|e| e.enabled) {
            warnings.push(InterchangeWarning::info(
                "unsupported_effect",
                Some(audio.track_id.clone()),
                Some(audio.id.clone()),
                format!(
                    "{format} export omits parametric EQ on audio clip `{}`",
                    audio.id
                ),
            ));
        }
        if audio.ducking.as_ref().is_some_and(|d| d.enabled) {
            warnings.push(InterchangeWarning::info(
                "unsupported_effect",
                Some(audio.track_id.clone()),
                Some(audio.id.clone()),
                format!(
                    "{format} export omits audio ducking on audio clip `{}`",
                    audio.id
                ),
            ));
        }
    }
}

/// Maps a foreign transition name/type into a supported engine transition presentation, emitting a
/// warning if falling back to `"dissolve"`.
pub(crate) fn map_transition_presentation(
    raw: &str,
    track_id: Option<&str>,
    warnings: &mut Vec<InterchangeWarning>,
) -> String {
    let trimmed = raw.trim();
    if is_supported_transition(trimmed) {
        return trimmed.to_owned();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.is_empty()
        || lower.contains("dissolve")
        || lower.contains("cross")
        || lower == "smpte_dissolve"
    {
        return "dissolve".to_owned();
    }
    if lower.contains("dip") {
        return "dipToColorDissolve".to_owned();
    }
    if lower.contains("fade") {
        return "fade".to_owned();
    }
    if lower.contains("wipe") {
        return "wipe".to_owned();
    }
    if lower.contains("slide") || lower.contains("push") {
        return "slide".to_owned();
    }
    if lower.contains("iris") {
        return "iris".to_owned();
    }
    warnings.push(InterchangeWarning::warning(
        "unsupported_transition",
        track_id.map(str::to_owned),
        None,
        format!("unsupported transition `{trimmed}` mapped to `dissolve`"),
    ));
    "dissolve".to_owned()
}

/// Mutable builder that assembles a validated [`ImportedProject`].
pub(crate) struct ProjectBuilder {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub tracks: Vec<Track>,
    pub layers: Vec<Layer>,
    pub audio: Vec<AudioItem>,
    pub transitions: Vec<Transition>,
    pub media: HashMap<String, String>,
    pub markers: Vec<TimelineMarker>,
    media_by_path: BTreeMap<String, String>,
    used_clip_ids: HashSet<String>,
    next_media_seq: usize,
    next_clip_seq: usize,
    next_transition_seq: usize,
}

impl ProjectBuilder {
    pub fn new(name: String, width: u32, height: u32, fps: f64) -> Self {
        Self {
            name,
            width: width.clamp(1, 16384),
            height: height.clamp(1, 16384),
            fps: sanitize_fps(fps),
            tracks: Vec::new(),
            layers: Vec::new(),
            audio: Vec::new(),
            transitions: Vec::new(),
            media: HashMap::new(),
            markers: Vec::new(),
            media_by_path: BTreeMap::new(),
            used_clip_ids: HashSet::new(),
            next_media_seq: 1,
            next_clip_seq: 1,
            next_transition_seq: 1,
        }
    }

    pub fn ensure_track(&mut self, id: &str, order: f64) -> String {
        if !self.tracks.iter().any(|t| t.id == id) {
            self.tracks.push(Track {
                id: id.to_owned(),
                order,
                visible: true,
                solo: false,
                muted: false,
                volume: 0.0,
                locked: false,
                sync_locked: true,
                routing: Routing::default(),
                audio_eq: None,
            });
        }
        id.to_owned()
    }

    pub fn register_media(&mut self, path: &str, preferred_id: Option<&str>) -> String {
        let normalized = file_url_to_path(path);
        if let Some(existing) = self.media_by_path.get(&normalized) {
            return existing.clone();
        }
        let id = match preferred_id {
            Some(p) if !p.is_empty() && !self.media.contains_key(p) => p.to_owned(),
            _ => {
                let mut candidate = format!("media-{}", self.next_media_seq);
                self.next_media_seq += 1;
                while self.media.contains_key(&candidate) {
                    candidate = format!("media-{}", self.next_media_seq);
                    self.next_media_seq += 1;
                }
                candidate
            }
        };
        if !normalized.is_empty() {
            self.media.insert(id.clone(), normalized.clone());
            self.media_by_path.insert(normalized, id.clone());
        }
        id
    }

    pub fn next_clip_id(&mut self, prefix: &str) -> String {
        loop {
            let id = format!("{prefix}-{}", self.next_clip_seq);
            self.next_clip_seq += 1;
            if self.used_clip_ids.insert(id.clone()) {
                return id;
            }
        }
    }

    /// Deduplicates a preferred clip name across both video `layers` and `audio` items,
    /// returning a unique ID suitable for `Layer::id` or `AudioItem::id`.
    pub fn unique_clip_id(&mut self, preferred: Option<&str>, fallback_prefix: &str) -> String {
        if let Some(raw) = preferred.map(str::trim).filter(|s| !s.is_empty()) {
            if self.used_clip_ids.insert(raw.to_owned()) {
                return raw.to_owned();
            }
            let mut suffix = 2usize;
            loop {
                let candidate = format!("{raw}-{suffix}");
                if self.used_clip_ids.insert(candidate.clone()) {
                    return candidate;
                }
                suffix += 1;
            }
        }
        self.next_clip_id(fallback_prefix)
    }

    pub fn next_transition_id(&mut self) -> String {
        let id = format!("tr-{}", self.next_transition_seq);
        self.next_transition_seq += 1;
        id
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_video_clip(
        &mut self,
        id: String,
        track_id: String,
        media_id: String,
        from: i64,
        duration_in_frames: i64,
        source_start: f64,
        source_fps: Option<f64>,
        source_duration: Option<f64>,
        speed: f64,
        volume_db: f64,
        fade_in_sec: f64,
        fade_out_sec: f64,
        embedded_muted: bool,
    ) {
        let dur = duration_in_frames.max(1);
        let src_start = if source_start.is_finite() && source_start >= 0.0 {
            source_start
        } else {
            0.0
        };
        let speed_val = if speed.is_finite() && speed > 0.0 {
            speed
        } else {
            1.0
        };
        let clip = VideoClip {
            timing: ClipTiming {
                curve_kind: true,
                source_start: Some(src_start),
                source_end: None,
                source_rate: source_fps.map(to_rate),
                speed: Some(speed_val),
                speed_curve: None,
                remainder: None,
                reversed: false,
                duration_in_frames: Some(dur as f64),
            },
            from,
            span_from: from,
            span_source_start: src_start,
            duration_in_frames: dur as f64,
            source_fps,
            source_duration,
        };
        let embedded_audio = EmbeddedAudio {
            muted: embedded_muted,
            has_src: !embedded_muted,
            volume: volume_db,
            fade_in: (fade_in_sec.max(0.0), 0.0, 0.52),
            fade_out: (fade_out_sec.max(0.0), 0.0, 0.52),
            speed: speed_val,
            is_reversed: false,
            pitch_semitones: 0.0,
            pitch_cents: 0.0,
            source_start_exact: src_start,
            source_fps,
            eq: None,
            ducking: None,
            channel_map: None,
        };
        self.used_clip_ids.insert(id.clone());
        self.layers.push(Layer {
            id,
            track_id,
            from,
            duration_in_frames: dur,
            content: Content::Video {
                media_id,
                clip,
                speaks: !embedded_muted && volume_db > -59.9,
                embedded_audio: Box::new(embedded_audio),
                input_color: None,
                look: None,
                stabilization: None,
                motion_blur: None,
                shadow_pieces: Vec::new(),
                shadow_ranges: Vec::new(),
            },
            source_size: None,
            transform: None,
            transform_3d: Default::default(),
            crop: None,
            blend_mode: 0,
            effects: Vec::new(),
            layer_styles: Vec::new(),
            is_guide: false,
            collapse_transformations: false,
            auto_orient: Default::default(),
            time_remap: None,
            parent: None,
            motion_layers: Vec::new(),
            motion_modifiers: Vec::new(),
            pin: None,
            live: None,
            live_effects: None,
            fade_in_seconds: 0.0,
            fade_out_seconds: 0.0,
            metadata: None,
            track_matte: None,
            control_overrides: BTreeMap::new(),
            linked_group_id: None,
            origin_id: None,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_audio_clip(
        &mut self,
        id: String,
        track_id: String,
        media_id: String,
        from: i64,
        duration_in_frames: i64,
        source_start: f64,
        source_fps: Option<f64>,
        speed: f64,
        volume_db: f64,
        fade_in_sec: f64,
        fade_out_sec: f64,
    ) {
        let dur = duration_in_frames.max(1);
        let src_start = if source_start.is_finite() && source_start >= 0.0 {
            source_start
        } else {
            0.0
        };
        let speed_val = if speed.is_finite() && speed > 0.0 {
            speed
        } else {
            1.0
        };
        self.used_clip_ids.insert(id.clone());
        self.audio.push(AudioItem {
            id,
            track_id,
            media_id,
            composition_id: None,
            from,
            duration_in_frames: dur,
            source_start: src_start.floor() as i64,
            source_start_exact: src_start,
            source_fps,
            volume: volume_db,
            fade_in: (fade_in_sec.max(0.0), 0.0, 0.52),
            fade_out: (fade_out_sec.max(0.0), 0.0, 0.52),
            speed: speed_val,
            is_reversed: false,
            pitch_semitones: 0.0,
            pitch_cents: 0.0,
            eq: None,
            ducking: None,
            metadata: None,
            channel_map: None,
            linked_group_id: None,
            origin_id: None,
        });
    }

    pub fn push_transition(
        &mut self,
        presentation: String,
        track_id: String,
        left_clip_id: String,
        right_clip_id: String,
        duration_in_frames: f64,
        alignment: Option<f64>,
    ) {
        let id = self.next_transition_id();
        self.transitions.push(Transition {
            id,
            presentation,
            timing: Timing::Linear,
            left_clip_id,
            right_clip_id,
            track_id,
            duration_in_frames: duration_in_frames.max(1.0),
            direction: 0,
            alignment,
            properties: BTreeMap::new(),
        });
    }

    pub fn finish(mut self) -> ImportedProject {
        if self.tracks.is_empty() {
            self.ensure_track("track-v1", 0.0);
        }
        let mut last_end = 0i64;
        for l in &self.layers {
            last_end = last_end.max(l.from.saturating_add(l.duration_in_frames));
        }
        for a in &self.audio {
            last_end = last_end.max(a.from.saturating_add(a.duration_in_frames));
        }
        let windows = resolve_windows(&self.transitions, &|id| {
            self.layers
                .iter()
                .find(|l| l.id == id)
                .map(|l| (l.from as f64, l.duration_in_frames as f64))
                .or_else(|| {
                    self.audio
                        .iter()
                        .find(|a| a.id == id)
                        .map(|a| (a.from as f64, a.duration_in_frames as f64))
                })
        });
        self.markers.sort_by_key(|m| m.frame);
        let timeline = Timeline {
            tracks: self.tracks,
            layers: self.layers,
            masks: Vec::new(),
            controllers: Vec::new(),
            keyframes: HashMap::new(),
            transitions: self.transitions,
            windows,
            adjustments: Vec::new(),
            audio: self.audio,
            last_end,
            audio_buses: Vec::new(),
            cameras: Vec::new(),
            lights: Vec::new(),
            extrusions: BTreeMap::new(),
        };
        let project = Project {
            width: self.width,
            height: self.height,
            fps: self.fps,
            master_bus_db: 0.0,
            bus_audio_eq: None,
            background: [0, 0, 0],
            working_format: WorkingFormat::Float16,
            color_management: None,
            timeline,
            compositions: HashMap::new(),
            media: self.media,
            warnings: Vec::new(),
        };
        ImportedProject {
            name: self.name,
            project,
            markers: self.markers,
        }
    }
}

/// Groups a project's tracks into sorted video tracks and audio tracks for interchange export.
pub(crate) fn partition_project_tracks(project: &Project) -> (Vec<&Track>, Vec<&Track>) {
    let mut tracks: Vec<&Track> = project.timeline.tracks.iter().collect();
    tracks.sort_by(|a, b| a.order.total_cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
    let mut video_tracks = Vec::new();
    let mut audio_tracks = Vec::new();
    for t in tracks {
        let has_video = project.timeline.layers.iter().any(|l| {
            l.track_id == t.id && matches!(l.content, Content::Video { .. } | Content::Image { .. })
        });
        let has_audio = project.timeline.audio.iter().any(|a| a.track_id == t.id);
        if has_video {
            video_tracks.push(t);
        }
        if has_audio {
            audio_tracks.push(t);
        }
        if !has_video && !has_audio {
            video_tracks.push(t);
        }
    }
    (video_tracks, audio_tracks)
}

/// Converts linear amplitude ratio to decibels, floored at -60 dB.
pub(crate) fn gain_to_db(gain: f64) -> f64 {
    if !gain.is_finite() || gain <= 1e-3 {
        -60.0
    } else {
        (20.0 * gain.log10()).clamp(-60.0, 24.0)
    }
}
