#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::Project;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Command, Output};

const CLIP: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4"
);

struct Scratch(PathBuf);
impl Scratch {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("editor-{name}-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn editor(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_editor"))
        .args(args)
        .output()
        .unwrap()
}

fn success(args: &[&str]) -> String {
    let output = editor(args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn json(args: &[&str]) -> Value {
    serde_json::from_str(&success(args)).unwrap()
}

#[test]
fn help_and_version_need_no_input_or_installed_models() {
    let version = success(&["--version"]);
    assert_eq!(version, success(&["-V"]));
    let package: Value = serde_json::from_str(include_str!(
        "../../../desktop/apps/standalone/package.json"
    ))
    .unwrap();
    assert_eq!(
        version.trim(),
        format!("editor {}", package["version"].as_str().unwrap())
    );
    for name in [
        "apply",
        "run",
        "catalog",
        "search",
        "probe",
        "beats",
        "render",
        "export",
        "interchange",
        "template",
        "render-queue",
        "transcribe",
        "captions",
        "subtitles",
        "loudness",
        "thumbnail",
        "filmstrip",
        "proxy",
        "frame",
        "waveform",
        "scenes",
    ] {
        let help = success(&[name, "--help"]);
        assert_eq!(help, success(&[name, "-h"]));
        assert!(
            help.starts_with(&format!("usage: editor {name} "))
                && help.contains("Example: editor "),
            "{help}"
        );
    }
    assert!(success(&["loudness", CLIP, "--help"]).contains("--from"));
    let loudness_help = success(&["help", "loudness"]);
    assert_eq!(success(&["--help", "loudness"]), loudness_help);
    assert_eq!(success(&["-h", "loudness"]), loudness_help);
    assert_eq!(json(&["search", "--", "-h"])["results"], json!([]));
    assert_eq!(json(&["probe", "--record", CLIP])["width"], 256);

    // Option values like `--name -h` must never trigger help.
    let scratch = Scratch::new("template-dash-h");
    let proj_path = scratch.0.join("proj.json");
    let tpl_path = scratch.0.join("tpl.json");
    let doc = json!({
        "schemaVersion": "2.1",
        "id": "p-tpl",
        "name": "Template Host",
        "revision": 1,
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "media": {},
        "timeline": {
            "tracks": [],
            "items": [],
            "compositions": [{
                "id": "c1",
                "name": "Intro",
                "width": 320,
                "height": 180,
                "fps": 30,
                "durationInFrames": 30,
                "tracks": [],
                "items": []
            }]
        }
    });
    std::fs::write(&proj_path, doc.to_string()).unwrap();
    let tpl_out = success(&[
        "template",
        proj_path.to_str().unwrap(),
        "--composition",
        "c1",
        "--name",
        "-h",
        "--out",
        tpl_path.to_str().unwrap(),
    ]);
    assert!(!tpl_out.starts_with("usage:"), "{tpl_out}");
    let tpl_doc: Value =
        serde_json::from_str(&std::fs::read_to_string(&tpl_path).unwrap()).unwrap();
    assert_eq!(tpl_doc["name"], "-h");
}

#[test]
fn catalog_example_runs_and_misspellings_are_atomic() {
    let scratch = Scratch::new("rack");
    let path = scratch.0.join("project.json");
    let file = path.to_str().unwrap();
    let doc = json!({"schemaVersion":"2.1","id":"p","name":"Test","revision":1,
        "metadata":{"width":256,"height":144,"fps":30},"media":{"m":CLIP},
        "timeline":{"tracks":[{"id":"voice","kind":"audio","order":0,"visible":true,"solo":false,"muted":false,"items":[]}],"items":[]}});
    std::fs::write(&path, doc.to_string()).unwrap();
    for query in ["relink", "missing media", "moved files"] {
        assert!(
            json(&["search", query])["results"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["name"] == "setMediaPath")
        );
    }
    let catalog = json(&["catalog", "--json"]);
    let entry = catalog["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "updateStripDsp")
        .unwrap();
    let params = entry["params"].as_str().unwrap();
    assert!(success(&["catalog"]).contains("freqHz"));
    assert_eq!(json(&["search", "freqHz"])["results"][0], *entry);
    let example = params.split_once("Example: ").unwrap().1;
    let input = example
        .replace("high-pass", "highPass")
        .replace("peaking", "bandPass");
    let result = json(&[
        "run",
        file,
        "--command",
        &input,
        "--in-place",
        "--base-revision",
        "1",
    ]);
    assert_eq!(result["written"], true);
    let stored = std::fs::read_to_string(&path).unwrap();
    Project::parse(&stored).unwrap();
    assert!(stored.contains("high-pass") && stored.contains("band-pass"));
    for typo in ["treshold", "compresor"] {
        let bad = example.replace(
            if typo == "treshold" {
                "thresholdDb"
            } else {
                "compressor"
            },
            typo,
        );
        let output = editor(&["run", file, "--command", &bad, "--in-place"]);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains("unknown field") && error.contains(typo),
            "{error}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), stored);
    }
}

#[test]
fn missing_whisper_names_download_files_destination_and_captions_dependency() {
    let scratch = Scratch::new("whisper");
    let out = scratch.0.join("transcript.json");
    let result = Command::new(env!("CARGO_BIN_EXE_editor"))
        .env("EDITOR_MODELS_DIR", &scratch.0)
        .env_remove("EDITOR_ONNXRUNTIME_PATH")
        .args(["transcribe", CLIP, "--out"])
        .arg(&out)
        .output()
        .unwrap();
    let message = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success() && !out.exists());
    for term in [
        "whisper-base",
        "encoder_model.onnx",
        "https://",
        "--models",
        "captions",
        scratch.0.to_str().unwrap(),
    ] {
        assert!(message.contains(term), "{message}");
    }
}

#[test]
fn loudness_meters_only_the_selected_samples_and_reports_actual_bounds() {
    let scratch = Scratch::new("slice");
    let path = scratch.0.join("tone.wav");
    let file = path.to_str().unwrap();
    // Two seconds of stereo PCM, with a 20 dB step halfway through.
    let bytes = 96_000u32 * 4;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + bytes).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    wav.extend(48000u32.to_le_bytes());
    wav.extend(192000u32.to_le_bytes());
    wav.extend(b"\x04\0\x10\0data");
    wav.extend(bytes.to_le_bytes());
    for i in 0..96_000 {
        let amplitude = if i < 48_000 { 300.0 } else { 3000.0 };
        let sample = (amplitude * (std::f64::consts::TAU * 997.0 * f64::from(i) / 48000.0).sin())
            .round() as i16;
        wav.extend(sample.to_le_bytes());
        wav.extend(sample.to_le_bytes());
    }
    std::fs::write(path.as_path(), wav).unwrap();
    let quiet = json(&["loudness", file, "--to", "1"]);
    let quiet_flags_first = json(&["loudness", "--from", "0", "--to", "1", file]);
    assert_eq!(quiet_flags_first, quiet);
    let dash_file = scratch.0.join("-tone.wav");
    std::fs::copy(path.as_path(), &dash_file).unwrap();
    let dash_quiet = json(&[
        "loudness",
        "--from",
        "0",
        "--to",
        "1",
        "--",
        dash_file.to_str().unwrap(),
    ]);
    assert_eq!(dash_quiet, quiet);
    let loud = json(&["loudness", file, "--from", "1"]);
    for key in ["integrated", "truePeakDb", "momentaryMax"] {
        let difference = loud[key].as_f64().unwrap() - quiet[key].as_f64().unwrap();
        assert!((difference - 20.0).abs() < 0.1, "{key}: {quiet} {loud}");
    }
    let slice = json(&["loudness", file, "--from", "0.125", "--to", "0.876"]);
    assert_eq!(slice["frames"], 36_048);
    assert_eq!(slice["from"], 0.125);
    assert_eq!(slice["to"], 0.876);
    assert_eq!(slice["seconds"], 0.751);
    assert_eq!(
        json(&["loudness", file, "--from", "1", "--to", "5"])["to"],
        2.0
    );
    for args in [
        "--from -1",
        "--from NaN",
        "--from 1000000001",
        "--to inf",
        "--to 1e12",
        "--to 0",
        "--from 1 --to 1",
        "--from 2 --to 1",
        "--from 3",
        "--to",
        "--from 0 --from 1",
    ] {
        let mut command = vec!["loudness", file];
        command.extend(args.split_whitespace());
        assert!(!editor(&command).status.success(), "{args}");
    }
    // This fixture is video-only. The CLI must report the missing stream.
    assert!(
        !editor(&["loudness", CLIP, "--from", "0.25", "--to", "1.5"])
            .status
            .success()
    );
}
