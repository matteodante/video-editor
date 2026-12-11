//! `editor interchange export` and `editor interchange import` for OTIO, FCPXML 1.10,
//! CMX 3600 EDL, and audio-stem AAF.

use std::path::Path;

use editor_core::interchange::{
    InterchangeFormat, InterchangeOptions, export_project_json, import_project_bytes,
    imported_project_to_json,
};

fn resolve_format(path: &Path, explicit: Option<&str>) -> Result<InterchangeFormat, String> {
    if let Some(ext) = explicit {
        return InterchangeFormat::from_extension(ext).ok_or_else(|| {
            format!("unknown interchange format `{ext}` (otio, fcpxml, edl, aaf, aebridge)")
        });
    }
    InterchangeFormat::from_path(path).ok_or_else(|| {
        let label = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        format!("unknown interchange format `{label}` (otio, fcpxml, edl, aaf, aebridge)")
    })
}

pub fn run(args: &[String]) -> Result<(), String> {
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let sub = args.first().map(String::as_str).unwrap_or("");
    match sub {
        "export" => {
            let project_arg = args
                .get(1)
                .filter(|a| !a.starts_with("--"))
                .ok_or("interchange export needs <project.json>")?;
            let out_arg = flag("--out")
                .ok_or("interchange export needs --out <file.otio|.fcpxml|.edl|.aaf>")?;
            let project_path = Path::new(project_arg);
            let out_path = Path::new(&out_arg);
            let format = resolve_format(out_path, flag("--format").as_deref())?;
            let sample_rate = flag("--sample-rate")
                .map(|v| {
                    v.parse::<u32>()
                        .map_err(|_| format!("--sample-rate wants integer Hz, got {v:?}"))
                })
                .transpose()?;
            let options = InterchangeOptions {
                name: flag("--name"),
                drop_frame: args.iter().any(|a| a == "--drop-frame"),
                sample_rate,
                include_embedded_audio: !args.iter().any(|a| a == "--no-embedded-audio"),
                ..Default::default()
            };
            let result = export_file(project_path, out_path, format, &options)?;
            let summary = serde_json::json!({
                "format": format.as_str(),
                "bytes": result.0,
                "out": out_path.to_string_lossy(),
                "warnings": result.1,
            });
            let json = serde_json::to_string(&summary).map_err(|e| e.to_string())?;
            println!("{json}");
            Ok(())
        }
        "import" => {
            let in_arg = args
                .get(1)
                .filter(|a| !a.starts_with("--"))
                .ok_or("interchange import needs <file.otio|.fcpxml|.edl|.aaf>")?;
            let out_arg = flag("--out").ok_or("interchange import needs --out <project.json>")?;
            let in_path = Path::new(in_arg);
            let out_path = Path::new(&out_arg);
            let format = resolve_format(in_path, flag("--format").as_deref())?;
            let default_fps = flag("--fps")
                .map(|v| {
                    v.parse::<f64>()
                        .map_err(|_| format!("--fps wants number, got {v:?}"))
                })
                .transpose()?;
            let default_width = flag("--width")
                .map(|v| {
                    v.parse::<u32>()
                        .map_err(|_| format!("--width wants integer, got {v:?}"))
                })
                .transpose()?;
            let default_height = flag("--height")
                .map(|v| {
                    v.parse::<u32>()
                        .map_err(|_| format!("--height wants integer, got {v:?}"))
                })
                .transpose()?;
            let options = InterchangeOptions {
                name: flag("--name"),
                default_width,
                default_height,
                default_fps,
                drop_frame: args.iter().any(|a| a == "--drop-frame"),
                ..Default::default()
            };
            let summary = import_file(in_path, out_path, format, &options)?;
            let json = serde_json::to_string(&summary).map_err(|e| e.to_string())?;
            println!("{json}");
            Ok(())
        }
        other => Err(format!(
            "unknown interchange subcommand {other:?} (expected export or import)"
        )),
    }
}

pub fn export_file(
    project_path: &Path,
    out_path: &Path,
    format: InterchangeFormat,
    options: &InterchangeOptions,
) -> Result<(usize, Vec<editor_core::interchange::InterchangeWarning>), String> {
    let project_json = std::fs::read_to_string(project_path)
        .map_err(|e| format!("{}: {e}", project_path.display()))?;
    let res = export_project_json(&project_json, format, options).map_err(|e| e.to_string())?;
    let byte_len = res.value.len();
    std::fs::write(out_path, &res.value).map_err(|e| format!("{}: {e}", out_path.display()))?;
    Ok((byte_len, res.warnings))
}

pub fn import_file(
    in_path: &Path,
    out_path: &Path,
    format: InterchangeFormat,
    options: &InterchangeOptions,
) -> Result<serde_json::Value, String> {
    let bytes = std::fs::read(in_path).map_err(|e| format!("{}: {e}", in_path.display()))?;
    let res = import_project_bytes(&bytes, format, options).map_err(|e| e.to_string())?;
    let project_json = imported_project_to_json(&res.value, format).map_err(|e| e.to_string())?;
    std::fs::write(out_path, &project_json).map_err(|e| format!("{}: {e}", out_path.display()))?;
    Ok(serde_json::json!({
        "format": format.as_str(),
        "name": res.value.name,
        "layers": res.value.project.layers().len(),
        "markers": res.value.markers.len(),
        "out": out_path.to_string_lossy(),
        "warnings": res.warnings,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("editor-cli-interchange-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn cli_interchange_round_trips_all_four_formats() {
        let dir = temp_dir("roundtrip");
        let project_json = r##"{
            "schemaVersion": "2.1",
            "id": "p1",
            "name": "CLI Cut",
            "metadata": { "width": 1920, "height": 1080, "fps": 30, "backgroundColor": "#000000" },
            "media": {
                "m1": "/Volumes/SSD/clip0.mp4",
                "a1": "/Volumes/SSD/stem0.wav"
            },
            "timeline": {
                "tracks": [
                    { "id": "tv1", "kind": "video", "order": 0, "visible": true, "solo": false, "muted": false, "volume": 0, "items": [] },
                    { "id": "ta1", "kind": "audio", "order": 1, "visible": true, "solo": false, "muted": false, "volume": 0, "items": [] }
                ],
                "items": [
                    { "id": "v1", "type": "video", "trackId": "tv1", "from": 0, "durationInFrames": 60, "mediaId": "m1", "sourceStart": 10, "sourceFps": 30, "speed": 1, "embeddedAudioMuted": true, "volume": 0 },
                    { "id": "ac1", "type": "audio", "trackId": "ta1", "from": 0, "durationInFrames": 60, "mediaId": "a1", "sourceStart": 0, "sourceFps": 30, "speed": 1, "volume": -3, "audioFadeIn": 0.25 }
                ],
                "transitions": [],
                "keyframes": [],
                "markers": [
                    { "id": "mk1", "frame": 15, "label": "Mark 1", "color": "#ef4444" }
                ]
            }
        }"##;
        let proj_path = dir.join("project.json");
        std::fs::write(&proj_path, project_json).expect("write project.json");

        let opts = InterchangeOptions::default();
        for format in [
            InterchangeFormat::Otio,
            InterchangeFormat::Fcpxml,
            InterchangeFormat::Edl,
            InterchangeFormat::Aaf,
        ] {
            let exported_path = dir.join(format!("cut.{}", format.extension()));
            let reimported_path = dir.join(format!("reimported-{}.json", format.extension()));
            let (bytes, _warnings) =
                export_file(&proj_path, &exported_path, format, &opts).expect("export");
            assert!(bytes > 0, "exported bytes should be non-empty for {format}");
            let summary =
                import_file(&exported_path, &reimported_path, format, &opts).expect("import");
            assert_eq!(summary["format"], format.as_str());
            let back = std::fs::read_to_string(&reimported_path).expect("read reimported");
            editor_core::project::Project::parse(&back).expect("valid schema 2.1 project");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_interchange_imports_ae_bridge_json() {
        let dir = temp_dir("aebridge");
        let ae_json = r##"{
            "aeBridgeVersion": "1.0",
            "afterEffectsVersion": "25.0",
            "projectName": "CLI_AE_Comp.aep",
            "activeCompId": "c1",
            "compositions": [{
                "id": "c1",
                "name": "CLI Comp",
                "width": 1920,
                "height": 1080,
                "fps": 30,
                "duration": 3.0,
                "layers": [{
                    "id": "t1",
                    "index": 1,
                    "name": "Title",
                    "kind": "text",
                    "enabled": true,
                    "inPoint": 0.0,
                    "outPoint": 3.0,
                    "text": { "sourceText": { "text": "HELLO AE", "font": "Inter", "fontSize": 72 } },
                    "effects": [{ "name": "Element 3D", "matchName": "VIDEOCOPILOT 3DArray", "enabled": true }]
                }]
            }]
        }"##;
        let in_path = dir.join("comp.aebridge");
        let out_path = dir.join("project.json");
        std::fs::write(&in_path, ae_json).expect("write aebridge");

        let summary = import_file(
            &in_path,
            &out_path,
            InterchangeFormat::AeBridge,
            &InterchangeOptions::default(),
        )
        .expect("import aebridge");
        assert_eq!(summary["format"], "aebridge");
        assert_eq!(summary["layers"], 1);
        assert_eq!(summary["warnings"].as_array().map(Vec::len), Some(1));
        let back = std::fs::read_to_string(&out_path).expect("read imported project");
        editor_core::project::Project::parse(&back).expect("valid 2.1 project");

        // DATA-35: `.aebridge.json` compound extension resolves automatically without `--format`.
        let compound_path = dir.join("comp.aebridge.json");
        assert_eq!(
            resolve_format(&compound_path, None),
            Ok(InterchangeFormat::AeBridge)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
