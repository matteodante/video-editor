#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Command, Output};

/// 3 seconds still, a hard cut, then 3 seconds sliding by 18.75 % of the width a second.
const STILL_THEN_PAN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../editor-engine/tests/fixtures/scenes-320x180-30fps.mp4"
);

fn scenes(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_editor"))
        .arg("scenes")
        .args(args)
        .output()
        .expect("run editor")
}

fn report(args: &[&str]) -> Value {
    let output = scenes(args);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    serde_json::from_slice(&output.stdout).expect("stdout is one JSON object")
}

/// The error of a run that has to fail with exit code 1 and print no report.
fn refusal(args: &[&str]) -> String {
    let output = scenes(args);
    assert_eq!(output.status.code(), Some(1), "{args:?}");
    assert_eq!(output.stdout, b"", "{args:?}");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn number(value: &Value) -> f64 {
    value.as_f64().expect("a number")
}

#[test]
fn a_file_is_reported_as_segments_cuts_and_its_best_window() {
    let report = report(&[STILL_THEN_PAN, "--clip", "2", "--count", "1"]);
    assert_eq!(report["durationSeconds"], json!(6.0));
    assert_eq!(report["fps"], json!(30.0));

    let cuts = report["cuts"].as_array().expect("cuts");
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert_eq!(cuts[0]["atSeconds"], json!(3.0));
    assert!((0.5..=1.0).contains(&number(&cuts[0]["confidence"])));

    let segments = report["segments"].as_array().expect("segments");
    let spans: Vec<Value> = segments
        .iter()
        .map(|s| json!([s["kind"], s["startSeconds"], s["endSeconds"]]))
        .collect();
    assert_eq!(
        spans,
        [json!(["still", 0.0, 3.0]), json!(["moving", 3.0, 6.0])]
    );
    let motion = number(&segments[1]["motion"]);
    assert!((motion - 18.75).abs() < 1.0, "{motion}");
    assert!(number(&segments[0]["motion"]) < 0.5);
    for measure in ["sharpness", "brightness"] {
        assert!((0.0..=1.0).contains(&number(&segments[0][measure])));
    }

    let best = report["best"].as_array().expect("best");
    assert_eq!(best.len(), 1);
    let (start, end) = (
        number(&best[0]["startSeconds"]),
        number(&best[0]["endSeconds"]),
    );
    assert!(start >= 3.0 && end <= 6.0 && (end - start - 2.0).abs() < 1e-9);
    for measure in ["score", "motion", "sharpness"] {
        assert!(best[0][measure].is_number(), "{measure}");
    }
}

#[test]
fn the_options_change_what_counts_as_dead_time_and_what_fits() {
    let report = report(&[STILL_THEN_PAN, "--min-still", "4"]);
    let kinds: Vec<&Value> = report["segments"]
        .as_array()
        .expect("segments")
        .iter()
        .map(|s| &s["kind"])
        .collect();
    assert_eq!(kinds, ["moving", "moving"]);
    // Neither 3-second shot holds one of the default 6-second windows.
    assert_eq!(report["best"], json!([]));
}

#[test]
fn a_file_without_video_is_refused_with_its_reason() {
    let dir = std::env::temp_dir().join(format!("editor-scenes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let file = |name: &str, bytes: &[u8]| -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, bytes).expect("write file");
        path
    };
    let audio = file("tone.wav", &wav());
    let text = file("notes.mp4", b"not a video");
    let refused = |path: PathBuf| refusal(&[path.to_str().expect("path")]);

    let audio = refused(audio);
    assert!(audio.contains("it is an audio file"), "{audio}");
    let text = refused(text);
    assert!(text.contains("Invalid data"), "{text}");
    let missing_path = dir.join("missing.mp4");
    let os_missing = std::fs::File::open(&missing_path)
        .expect_err("missing file should not open")
        .to_string();
    let missing = refused(missing_path);
    assert!(
        missing.contains("missing.mp4")
            && (missing.contains(&os_missing) || missing.contains("No such file")),
        "{missing}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_wrong_option_is_refused_before_the_file_is_read() {
    for (args, reason) in [
        (["--clip", "0"], "--clip wants seconds above 0"),
        (["--min-still", "soon"], "--min-still wants seconds above 0"),
        (["--count", "-1"], "--count wants a whole number"),
        (["--clips", "6"], "does not know \"--clips\""),
    ] {
        let stderr = refusal(&["missing.mp4", args[0], args[1]]);
        assert!(stderr.contains(reason), "{stderr}");
    }
    assert!(refusal(&["missing.mp4", "--clip"]).contains("--clip wants a value"));
    assert!(refusal(&["--clip", "6"]).contains("needs a video file"));
}

/// A tenth of a second of silence: 16-bit mono at 8 kHz.
fn wav() -> Vec<u8> {
    let data = vec![0u8; 1600];
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + data.len() as u32).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(8000u32.to_le_bytes());
    bytes.extend(16000u32.to_le_bytes());
    bytes.extend(2u16.to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend((data.len() as u32).to_le_bytes());
    bytes.extend(data);
    bytes
}
