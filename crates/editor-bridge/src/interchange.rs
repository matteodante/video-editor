//! Editorial timeline interchange N-API exports for OTIO, FCPXML 1.10, CMX 3600 EDL,
//! and audio-stem AAF.

use std::path::Path;

use editor_core::interchange::{
    InterchangeFormat, InterchangeOptions, InterchangeWarning, WarningSeverity,
    export_project_json, import_project_bytes, imported_project_to_json,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;

fn reason(e: impl std::fmt::Display) -> Error {
    Error::new(Status::GenericFailure, e.to_string())
}

fn format_of(format: &str) -> Result<InterchangeFormat> {
    InterchangeFormat::from_extension(format).ok_or_else(|| {
        reason(format!(
            "unknown interchange format `{format}` (otio, fcpxml, edl, aaf, aebridge)"
        ))
    })
}

fn format_from_path_or_opt(path: &Path, explicit: Option<&str>) -> Result<InterchangeFormat> {
    if let Some(ext) = explicit {
        return format_of(ext);
    }
    InterchangeFormat::from_path(path).ok_or_else(|| {
        let label = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        reason(format!(
            "unknown interchange format `{label}` (otio, fcpxml, edl, aaf, aebridge)"
        ))
    })
}

#[napi(object)]
#[derive(Clone)]
pub struct InterchangeWarningJs {
    pub code: String,
    pub severity: String,
    pub track_id: Option<String>,
    pub clip_id: Option<String>,
    pub message: String,
}

impl From<InterchangeWarning> for InterchangeWarningJs {
    fn from(w: InterchangeWarning) -> Self {
        Self {
            code: w.code,
            severity: match w.severity {
                WarningSeverity::Info => "info".to_owned(),
                WarningSeverity::Warning => "warning".to_owned(),
            },
            track_id: w.track_id,
            clip_id: w.clip_id,
            message: w.message,
        }
    }
}

#[napi(object)]
#[derive(Clone, Default)]
pub struct InterchangeOptionsJs {
    pub name: Option<String>,
    pub default_width: Option<u32>,
    pub default_height: Option<u32>,
    pub default_fps: Option<f64>,
    pub drop_frame: Option<bool>,
    pub sample_rate: Option<u32>,
    pub include_embedded_audio: Option<bool>,
}

fn to_options(opts: Option<InterchangeOptionsJs>) -> InterchangeOptions {
    let Some(o) = opts else {
        return InterchangeOptions::default();
    };
    InterchangeOptions {
        name: o.name,
        markers: Vec::new(),
        default_width: o.default_width,
        default_height: o.default_height,
        default_fps: o.default_fps,
        drop_frame: o.drop_frame.unwrap_or(false),
        sample_rate: o.sample_rate,
        include_embedded_audio: o.include_embedded_audio.unwrap_or(true),
    }
}

#[napi(object)]
pub struct InterchangeExportResultJs {
    pub format: String,
    pub bytes: Buffer,
    pub warnings: Vec<InterchangeWarningJs>,
}

#[napi(object)]
pub struct InterchangeImportResultJs {
    pub format: String,
    pub name: String,
    pub project_json: String,
    pub warnings: Vec<InterchangeWarningJs>,
}

/// Serializes a schema `2.1` project JSON into OTIO, FCPXML 1.10, CMX 3600 EDL, or audio-stem AAF bytes.
#[napi(js_name = "interchangeExport")]
pub fn interchange_export(
    project_json: String,
    format: String,
    options: Option<InterchangeOptionsJs>,
) -> Result<InterchangeExportResultJs> {
    let fmt = format_of(&format)?;
    let opts = to_options(options);
    let res = export_project_json(&project_json, fmt, &opts).map_err(reason)?;
    Ok(InterchangeExportResultJs {
        format: fmt.as_str().to_owned(),
        bytes: Buffer::from(res.value),
        warnings: res
            .warnings
            .into_iter()
            .map(InterchangeWarningJs::from)
            .collect(),
    })
}

/// Parses OTIO, FCPXML 1.10, CMX 3600 EDL, or audio-stem AAF bytes into a schema `2.1` project JSON.
#[napi(js_name = "interchangeImport")]
pub fn interchange_import(
    bytes: Buffer,
    format: String,
    options: Option<InterchangeOptionsJs>,
) -> Result<InterchangeImportResultJs> {
    let fmt = format_of(&format)?;
    let opts = to_options(options);
    let res = import_project_bytes(bytes.as_ref(), fmt, &opts).map_err(reason)?;
    let project_json = imported_project_to_json(&res.value, fmt).map_err(reason)?;
    Ok(InterchangeImportResultJs {
        format: fmt.as_str().to_owned(),
        name: res.value.name,
        project_json,
        warnings: res
            .warnings
            .into_iter()
            .map(InterchangeWarningJs::from)
            .collect(),
    })
}

/// Exports a schema `2.1` project JSON directly to an interchange file on disk.
#[napi(js_name = "interchangeExportFile")]
pub fn interchange_export_file(
    project_json: String,
    out_path: String,
    format: Option<String>,
    options: Option<InterchangeOptionsJs>,
) -> Result<Vec<InterchangeWarningJs>> {
    let path = Path::new(&out_path);
    let fmt = format_from_path_or_opt(path, format.as_deref())?;
    let opts = to_options(options);
    let res = export_project_json(&project_json, fmt, &opts).map_err(reason)?;
    std::fs::write(path, &res.value).map_err(reason)?;
    Ok(res
        .warnings
        .into_iter()
        .map(InterchangeWarningJs::from)
        .collect())
}

/// Reads an interchange file from disk and imports it as a schema `2.1` project JSON.
#[napi(js_name = "interchangeImportFile")]
pub fn interchange_import_file(
    in_path: String,
    format: Option<String>,
    options: Option<InterchangeOptionsJs>,
) -> Result<InterchangeImportResultJs> {
    let path = Path::new(&in_path);
    let fmt = format_from_path_or_opt(path, format.as_deref())?;
    let opts = to_options(options);
    let bytes = std::fs::read(path).map_err(reason)?;
    let res = import_project_bytes(&bytes, fmt, &opts).map_err(reason)?;
    let project_json = imported_project_to_json(&res.value, fmt).map_err(reason)?;
    Ok(InterchangeImportResultJs {
        format: fmt.as_str().to_owned(),
        name: res.value.name,
        project_json,
        warnings: res
            .warnings
            .into_iter()
            .map(InterchangeWarningJs::from)
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_resolves_aebridge_json_compound_extension() {
        assert_eq!(
            format_from_path_or_opt(Path::new("scene.aebridge.json"), None).expect("aebridge"),
            InterchangeFormat::AeBridge
        );
        assert_eq!(
            format_from_path_or_opt(Path::new("cut.otio"), None).expect("otio"),
            InterchangeFormat::Otio
        );
    }
}
