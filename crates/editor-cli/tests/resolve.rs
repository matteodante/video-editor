#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::Project;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

const FIXTURE_30FPS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4"
);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "editor-cli-resolve-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_wav(path: &Path, seconds: u32) {
    let rate = 48_000_u32;
    let frames = rate as usize * seconds as usize;
    let data = vec![0_u8; frames * 4];
    let mut wav = Vec::with_capacity(44 + data.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 4).to_le_bytes());
    wav.extend_from_slice(&4_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    std::fs::write(path, wav).expect("write wav");
}

fn run_apply(project: &Path, cmd: &Value) -> Output {
    let cmd_file = project.parent().expect("parent").join("cmd.json");
    std::fs::write(&cmd_file, serde_json::to_string(cmd).expect("json")).expect("write cmd");
    Command::new(env!("CARGO_BIN_EXE_editor"))
        .args(["apply", &project.to_string_lossy(), "--command"])
        .arg(format!("@{}", cmd_file.display()))
        .arg("--in-place")
        .output()
        .expect("run editor")
}

fn write_project(dir: &Path, fps: f64, media: Value, compositions: Value) -> PathBuf {
    let path = dir.join("project.json");
    let doc = json!({
        "schemaVersion": "2.1",
        "id": "p-resolve",
        "name": "Resolve Test",
        "revision": 1,
        "metadata": {
            "width": 1920,
            "height": 1080,
            "fps": fps,
            "backgroundColor": "#000000"
        },
        "media": media,
        "timeline": {
            "tracks": [
                { "id": "v1", "kind": "video", "visible": true, "solo": false, "muted": false, "order": 0, "items": [] },
                { "id": "a1", "kind": "audio", "visible": true, "solo": false, "muted": false, "order": 1, "items": [] }
            ],
            "items": [
                {
                    "id": "root-clip",
                    "trackId": "v1",
                    "from": 0,
                    "durationInFrames": 30,
                    "type": "shape",
                    "shapeType": "rectangle"
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": compositions,
            "markers": []
        }
    });
    std::fs::write(&path, serde_json::to_string_pretty(&doc).expect("json")).expect("write");
    path
}

#[test]
fn insert_edit_auto_probes_different_fps_video_and_preserves_caller_overrides() {
    let tmp = TempDir::new("autoprobe-video");
    let fixture = Path::new(FIXTURE_30FPS).canonicalize().expect("fixture");
    let probed = editor_media::probe::probe_media(&fixture).expect("probe fixture");
    assert!((probed.fps - 30.0).abs() < 0.01);

    // 60 fps project receiving a 30 fps clip: 30 source frames must span 60 timeline frames.
    let project_path = write_project(
        &tmp.0,
        60.0,
        json!({ "m1": fixture.to_string_lossy() }),
        json!([]),
    );
    let cmd = json!({
        "op": "insertEdit",
        "source": {
            "mediaId": "m1",
            "kind": "video",
            "sourceIn": 0,
            "sourceOut": 30
        },
        "recordIn": 100,
        "videoTrackId": "v1",
        "videoItemId": "vid-1"
    });
    let out = run_apply(&project_path, &cmd);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let saved_text = std::fs::read_to_string(&project_path).expect("read saved");
    let parsed_project = Project::parse(&saved_text).expect("Project::parse roundtrip");
    let layer = parsed_project
        .timeline
        .layer("vid-1")
        .expect("vid-1 present");
    assert_eq!(layer.from, 100);
    assert_eq!(
        layer.duration_in_frames, 60,
        "30 source frames at 30fps must last 60 timeline frames at 60fps"
    );

    let saved_json: Value = serde_json::from_str(&saved_text).expect("json");
    let item = saved_json["timeline"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["id"] == "vid-1")
        .expect("vid-1 json");
    assert_eq!(item["sourceFps"].as_f64(), Some(30.0));
    assert_eq!(item["sourceWidth"].as_f64(), Some(f64::from(probed.width)));
    assert_eq!(
        item["sourceHeight"].as_f64(),
        Some(f64::from(probed.height))
    );
    assert!(item["sourceDuration"].as_f64().unwrap_or(0.0) >= 1.0);

    // Caller-supplied values must win over probed values (snake_case aliases included).
    let override_cmd = json!({
        "op": "overwriteEdit",
        "source": {
            "media_id": "m1",
            "kind": "video",
            "source_in": 0,
            "source_out": 30,
            "source_fps": 60.0,
            "source_size": [640, 360]
        },
        "recordIn": 200,
        "videoTrackId": "v1",
        "videoItemId": "vid-2"
    });
    let out2 = run_apply(&project_path, &override_cmd);
    assert!(
        out2.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out2.stderr)
    );
    let saved_text2 = std::fs::read_to_string(&project_path).expect("read saved 2");
    let parsed2 = Project::parse(&saved_text2).expect("Project::parse 2");
    let layer2 = parsed2.timeline.layer("vid-2").expect("vid-2");
    assert_eq!(layer2.duration_in_frames, 30, "caller source_fps=60 wins");
    let saved_json2: Value = serde_json::from_str(&saved_text2).expect("json 2");
    let item2 = saved_json2["timeline"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["id"] == "vid-2")
        .expect("vid-2 json");
    assert_eq!(item2["sourceWidth"].as_f64(), Some(640.0));
    assert_eq!(item2["sourceHeight"].as_f64(), Some(360.0));
}

#[test]
fn batch_set_media_path_then_insert_edit_and_audio_only_and_missing_file_warning() {
    let tmp = TempDir::new("batch-audio-warn");
    let fixture = Path::new(FIXTURE_30FPS).canonicalize().expect("fixture");
    let wav_path = tmp.0.join("bed.wav");
    write_wav(&wav_path, 2);

    let project_path = write_project(
        &tmp.0,
        60.0,
        json!({
            "a0": wav_path.to_string_lossy(),
            "missing": tmp.0.join("does-not-exist.mp4").to_string_lossy()
        }),
        json!([]),
    );

    // 1. Inside a batch: setMediaPath followed by insertEdit resolves the newly bound path.
    let batch_cmd = json!({
        "op": "batch",
        "commands": [
            { "op": "setMediaPath", "mediaId": "m-late", "path": fixture.to_string_lossy() },
            {
                "op": "insertEdit",
                "source": { "mediaId": "m-late", "kind": "video", "sourceIn": 0, "sourceOut": 15 },
                "recordIn": 40,
                "videoTrackId": "v1",
                "videoItemId": "vid-batch"
            }
        ]
    });
    let out = run_apply(&project_path, &batch_cmd);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed =
        Project::parse(&std::fs::read_to_string(&project_path).expect("read")).expect("parse");
    assert_eq!(
        parsed
            .timeline
            .layer("vid-batch")
            .expect("vid-batch")
            .duration_in_frames,
        30
    );

    // 2. Audio-only file probes as fps 0 -> sourceFps must NOT be filled with 0.
    let audio_cmd = json!({
        "op": "insertEdit",
        "source": { "mediaId": "a0", "kind": "audio", "sourceIn": 0, "sourceOut": 60 },
        "recordIn": 0,
        "audioTrackId": "a1",
        "audioItemId": "aud-1"
    });
    let out_aud = run_apply(&project_path, &audio_cmd);
    assert!(
        out_aud.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_aud.stderr)
    );
    let saved_aud: Value =
        serde_json::from_str(&std::fs::read_to_string(&project_path).expect("read")).expect("json");
    let aud_item = saved_aud["timeline"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["id"] == "aud-1")
        .expect("aud-1");
    assert!(
        aud_item.get("sourceFps").is_none() || aud_item["sourceFps"].is_null(),
        "audio-only file must not fill sourceFps=0, got {aud_item}"
    );
    assert_eq!(aud_item["durationInFrames"], json!(60));

    // 3. Unreadable file emits a clear warning without crashing the command.
    let missing_cmd = json!({
        "op": "insertEdit",
        "source": { "mediaId": "missing", "kind": "video", "sourceIn": 0, "sourceOut": 10 },
        "recordIn": 300,
        "videoTrackId": "v1",
        "videoItemId": "vid-missing"
    });
    let out_miss = run_apply(&project_path, &missing_cmd);
    assert!(
        out_miss.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_miss.stderr)
    );
    let res_miss: Value = serde_json::from_slice(&out_miss.stdout).expect("stdout json");
    let warnings = res_miss["warnings"].as_array().expect("warnings array");
    assert!(
        warnings.iter().any(|w| w
            .as_str()
            .unwrap_or("")
            .contains("could not probe media `missing`")),
        "expected unreadable probe warning, got {warnings:?}"
    );
}

#[test]
fn source_path_resolves_linked_media_and_refuses_unlinked_naming_import_media() {
    let tmp = TempDir::new("source-path");
    let fixture = Path::new(FIXTURE_30FPS).canonicalize().expect("fixture");
    let project_path = write_project(
        &tmp.0,
        60.0,
        json!({ "m-linked": fixture.to_string_lossy() }),
        json!([]),
    );

    // Linked path resolves to m-linked and auto-probes missing source facts.
    let ok_cmd = json!({
        "op": "insertEdit",
        "source": { "path": fixture.to_string_lossy(), "kind": "video", "sourceIn": 0, "sourceOut": 15 },
        "recordIn": 50,
        "videoTrackId": "v1",
        "videoItemId": "vid-by-path"
    });
    let out = run_apply(&project_path, &ok_cmd);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let saved_text = std::fs::read_to_string(&project_path).expect("read");
    let parsed = Project::parse(&saved_text).expect("Project::parse");
    let layer = parsed.timeline.layer("vid-by-path").expect("vid-by-path");
    assert_eq!(layer.duration_in_frames, 30);

    // Unlinked path fails cleanly and names `import_media`.
    let bad_cmd = json!({
        "op": "insertEdit",
        "source": { "path": tmp.0.join("unlinked.mp4").to_string_lossy(), "kind": "video", "sourceIn": 0, "sourceOut": 10 },
        "recordIn": 100,
        "videoTrackId": "v1",
        "videoItemId": "vid-nope"
    });
    let out_bad = run_apply(&project_path, &bad_cmd);
    assert_eq!(out_bad.status.code(), Some(1));
    let err: Value = serde_json::from_slice(&out_bad.stderr).expect("structured stderr");
    assert_eq!(err["error"], json!("notFound"));
    assert!(
        err["message"]
            .as_str()
            .unwrap_or("")
            .contains("import_media"),
        "expected import_media hint, got {err}"
    );
}

#[test]
fn not_found_hints_composition_id_in_both_directions() {
    let tmp = TempDir::new("comp-hint");
    let project_path = write_project(
        &tmp.0,
        30.0,
        json!({}),
        json!([
            {
                "id": "comp-intro",
                "name": "Intro",
                "width": 1920,
                "height": 1080,
                "fps": 30,
                "durationInFrames": 90,
                "tracks": [
                    { "id": "cv1", "kind": "video", "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }
                ],
                "items": [
                    {
                        "id": "nested-clip",
                        "trackId": "cv1",
                        "from": 0,
                        "durationInFrames": 30,
                        "type": "shape",
                        "shapeType": "rectangle"
                    }
                ],
                "transitions": [],
                "keyframes": []
            }
        ]),
    );

    // 1. Omitting compositionId for a clip inside `comp-intro` hints `comp-intro`.
    let cmd_root = json!({
        "op": "setTransform",
        "itemId": "nested-clip",
        "transform": { "x": 10 }
    });
    let out1 = run_apply(&project_path, &cmd_root);
    assert_eq!(out1.status.code(), Some(1));
    let err1: Value = serde_json::from_slice(&out1.stderr).expect("structured stderr 1");
    assert_eq!(err1["error"], json!("notFound"));
    assert_eq!(err1["compositionId"], json!("comp-intro"));
    let msg1 = err1["message"].as_str().unwrap_or("");
    assert!(
        msg1.contains("it is in composition `comp-intro`: pass `compositionId`"),
        "unexpected message: {msg1}"
    );

    // 2. Passing compositionId for a clip on the main timeline hints omitting `compositionId`.
    let cmd_comp = json!({
        "op": "setTransform",
        "compositionId": "comp-intro",
        "itemId": "root-clip",
        "transform": { "x": 20 }
    });
    let out2 = run_apply(&project_path, &cmd_comp);
    assert_eq!(out2.status.code(), Some(1));
    let err2: Value = serde_json::from_slice(&out2.stderr).expect("structured stderr 2");
    assert_eq!(err2["error"], json!("notFound"));
    assert!(err2["compositionId"].is_null());
    let msg2 = err2["message"].as_str().unwrap_or("");
    assert!(
        msg2.contains("it is in the main timeline: omit `compositionId`"),
        "unexpected message: {msg2}"
    );
}

#[test]
fn insert_edit_auto_probes_has_audio_true_from_muxed_video_before_serde_default() {
    let tmp = TempDir::new("autoprobe-has-audio");
    let wav_path = tmp.0.join("tone.wav");
    write_wav(&wav_path, 1);

    // Export a real 1-second 24fps MP4 with both video and AAC audio via the native CLI.
    let src_proj = tmp.0.join("make-muxed.json");
    let src_doc = json!({
        "schemaVersion": "2.1",
        "id": "p-muxed",
        "name": "Muxed Fixture",
        "revision": 1,
        "metadata": { "width": 320, "height": 180, "fps": 24, "backgroundColor": "#204080" },
        "media": { "w0": wav_path.to_string_lossy() },
        "timeline": {
            "tracks": [
                { "id": "v1", "kind": "video", "visible": true, "solo": false, "muted": false, "order": 0, "items": [] },
                { "id": "a1", "kind": "audio", "visible": true, "solo": false, "muted": false, "order": 1, "items": [] }
            ],
            "items": [
                { "id": "bg", "trackId": "v1", "from": 0, "durationInFrames": 24, "type": "shape", "shapeType": "rectangle" },
                { "id": "au", "trackId": "a1", "from": 0, "durationInFrames": 24, "type": "audio", "mediaId": "w0", "sourceStart": 0, "sourceDuration": 24, "sourceFps": 24, "speed": 1 }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": [],
            "markers": []
        }
    });
    std::fs::write(&src_proj, serde_json::to_string(&src_doc).expect("json")).expect("write");
    let muxed_mp4 = tmp.0.join("muxed-24fps.mp4");
    let exp = Command::new(env!("CARGO_BIN_EXE_editor"))
        .args([
            "export",
            &src_proj.to_string_lossy(),
            "--out",
            &muxed_mp4.to_string_lossy(),
            "--codec",
            "h264",
        ])
        .output()
        .expect("run editor export");
    assert!(
        exp.status.success(),
        "export failed: {}",
        String::from_utf8_lossy(&exp.stderr)
    );

    // Insert into a 30fps project without specifying sourceFps or hasAudio.
    let dst_proj = write_project(
        &tmp.0,
        30.0,
        json!({ "m-av": muxed_mp4.to_string_lossy() }),
        json!([]),
    );
    let cmd = json!({
        "op": "insertEdit",
        "source": {
            "mediaId": "m-av",
            "kind": "video",
            "sourceIn": 0,
            "sourceOut": 24
        },
        "recordIn": 60,
        "videoTrackId": "v1",
        "videoItemId": "v-av",
        "audioTrackId": "a1",
        "audioItemId": "a-av"
    });
    let out = run_apply(&dst_proj, &cmd);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let saved_text = std::fs::read_to_string(&dst_proj).expect("read");
    let parsed = Project::parse(&saved_text).expect("Project::parse");
    let v_layer = parsed.timeline.layer("v-av").expect("v-av present");
    assert_eq!(
        v_layer.duration_in_frames, 30,
        "24 frames @ 24fps = 30 frames @ 30fps"
    );
    let saved_json: Value = serde_json::from_str(&saved_text).expect("json");
    let items = saved_json["timeline"]["items"].as_array().expect("items");
    assert!(
        items
            .iter()
            .any(|i| i["id"] == "a-av" && i["type"] == "audio"),
        "probed hasAudio=true must allow placing linked audio item `a-av`"
    );

    // Explicitly passing hasAudio: false must win over probed audio (causing plans.rs to refuse audioTrackId).
    let cmd_muted = json!({
        "op": "overwriteEdit",
        "source": {
            "mediaId": "m-av",
            "kind": "video",
            "sourceIn": 0,
            "sourceOut": 12,
            "hasAudio": false
        },
        "recordIn": 120,
        "videoTrackId": "v1",
        "videoItemId": "v-no-audio",
        "audioTrackId": "a1",
        "audioItemId": "a-should-not-exist"
    });
    let out_muted = run_apply(&dst_proj, &cmd_muted);
    assert_eq!(out_muted.status.code(), Some(1));
    let err_muted: Value = serde_json::from_slice(&out_muted.stderr).expect("structured stderr");
    assert!(
        err_muted["message"]
            .as_str()
            .unwrap_or("")
            .contains("has no audio"),
        "expected caller hasAudio=false to override probed audio, got {err_muted}"
    );
}

#[test]
fn snake_case_null_fields_and_normalized_source_paths_resolve_without_duplicate_errors() {
    let tmp = TempDir::new("snake-null-path");
    let sub = tmp.0.join("nested");
    std::fs::create_dir_all(&sub).expect("mkdir nested");
    let local_clip = sub.join("clip.mp4");
    std::fs::copy(FIXTURE_30FPS, &local_clip).expect("copy fixture");
    let canonical = local_clip.canonicalize().expect("canonical");

    let project_path = write_project(
        &tmp.0,
        60.0,
        json!({ "m-norm": canonical.to_string_lossy() }),
        json!([]),
    );

    // 1. Explicit snake_case `null` fields must be stripped before camelCase auto-probed fields are inserted.
    let null_cmd = json!({
        "op": "insertEdit",
        "source": {
            "media_id": "m-norm",
            "kind": "video",
            "source_in": 0,
            "source_out": 15,
            "source_fps": null,
            "source_duration": null,
            "source_size": null,
            "has_audio": null
        },
        "recordIn": 0,
        "videoTrackId": "v1",
        "videoItemId": "vid-snake-null"
    });
    let out1 = run_apply(&project_path, &null_cmd);
    assert!(
        out1.status.success(),
        "snake_case nulls must not cause serde duplicate field error: {}",
        String::from_utf8_lossy(&out1.stderr)
    );
    let parsed1 =
        Project::parse(&std::fs::read_to_string(&project_path).expect("read")).expect("parse");
    assert_eq!(
        parsed1
            .timeline
            .layer("vid-snake-null")
            .expect("vid-snake-null")
            .duration_in_frames,
        30,
        "probed 30fps into 60fps project doubles duration"
    );

    // 2. source.path with `..` traversal, alternate slashes, and Windows drive-letter/path case flips.
    let mut alt_path = tmp
        .0
        .join("nested")
        .join("..")
        .join("nested")
        .join("clip.mp4")
        .to_string_lossy()
        .replace('\\', "/");
    if cfg!(windows) {
        alt_path = alt_path.to_lowercase();
    }
    let path_cmd = json!({
        "op": "overwriteEdit",
        "source": {
            "path": alt_path,
            "kind": "video",
            "sourceIn": 0,
            "sourceOut": 15
        },
        "recordIn": 60,
        "videoTrackId": "v1",
        "videoItemId": "vid-alt-path"
    });
    let out2 = run_apply(&project_path, &path_cmd);
    assert!(
        out2.status.success(),
        "normalized source.path ({alt_path}) must match linked media: {}",
        String::from_utf8_lossy(&out2.stderr)
    );
    let parsed2 =
        Project::parse(&std::fs::read_to_string(&project_path).expect("read 2")).expect("parse 2");
    assert_eq!(
        parsed2
            .timeline
            .layer("vid-alt-path")
            .expect("vid-alt-path")
            .duration_in_frames,
        30
    );
}

#[test]
fn batch_tracks_comp_fps_across_create_update_and_upsert_for_subsequent_insert_edit() {
    let tmp = TempDir::new("batch-comp-fps");
    let wav_path = tmp.0.join("tone2s.wav");
    write_wav(&wav_path, 2);

    // Root project is 30 fps; batch creates a 60 fps comp, updates another to 24 fps,
    // and upserts a third at 48 fps, then inserts a 2s audio-only clip into each.
    let project_path = write_project(
        &tmp.0,
        30.0,
        json!({ "a0": wav_path.to_string_lossy() }),
        json!([
            {
                "id": "comp-upd",
                "name": "Upd",
                "width": 1280,
                "height": 720,
                "fps": 30,
                "durationInFrames": 90,
                "tracks": [
                    { "id": "ua1", "kind": "audio", "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }
                ],
                "items": [],
                "transitions": [],
                "keyframes": []
            }
        ]),
    );

    let upsert_json = json!({
        "id": "comp-ups",
        "name": "Ups",
        "width": 1280,
        "height": 720,
        "fps": 48,
        "durationInFrames": 200,
        "tracks": [
            { "id": "sa1", "kind": "audio", "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }
        ],
        "items": [],
        "transitions": [],
        "keyframes": []
    })
    .to_string();

    let batch_cmd = json!({
        "op": "batch",
        "crossScope": true,
        "commands": [
            {
                "op": "createComposition",
                "id": "comp-60",
                "fps": 60,
                "durationInFrames": 240,
                "width": 1280,
                "height": 720
            },
            {
                "op": "addTrack",
                "compositionId": "comp-60",
                "id": "ca1",
                "kind": "audio",
                "name": "A1",
                "order": 0,
                "visible": true,
                "solo": false,
                "muted": false,
                "volume": 0.0
            },
            {
                "op": "insertEdit",
                "compositionId": "comp-60",
                "source": { "mediaId": "a0", "kind": "audio", "sourceIn": 0, "sourceOut": 110 },
                "recordIn": 0,
                "audioTrackId": "ca1",
                "audioItemId": "aud-60"
            },
            {
                "op": "upsertComposition",
                "compositionJson": upsert_json
            },
            {
                "op": "insertEdit",
                "compositionId": "comp-ups",
                "source": { "mediaId": "a0", "kind": "audio", "sourceIn": 0, "sourceOut": 90 },
                "recordIn": 0,
                "audioTrackId": "sa1",
                "audioItemId": "aud-48"
            }
        ]
    });

    // 1. Both sourceOut=110 (comp-60, sourceDuration=120) and sourceOut=90 (comp-ups, sourceDuration=96)
    //    only succeed when comp_fps is tracked across createComposition/upsertComposition (at root 30fps
    //    sourceDuration would be 60 and both edits would be rejected).
    let out = run_apply(&project_path, &batch_cmd);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(&project_path).expect("read")).expect("json");
    let comps = saved["timeline"]["compositions"]
        .as_array()
        .expect("compositions");
    let find_dur = |cid: &str, item_id: &str| -> Option<i64> {
        comps
            .iter()
            .find(|c| c["id"] == cid)?
            .get("items")?
            .as_array()?
            .iter()
            .find(|i| i["id"] == item_id)?
            .get("durationInFrames")?
            .as_i64()
    };
    assert_eq!(find_dur("comp-60", "aud-60"), Some(110));
    assert_eq!(find_dur("comp-ups", "aud-48"), Some(90));

    // 2. Updating comp-upd from 30fps -> 24fps in a batch reduces the 2s wav's sourceDuration
    //    from 60 to 48, so sourceOut=55 must be rejected while sourceOut=48 succeeds.
    let bad_upd_batch = json!({
        "op": "batch",
        "crossScope": true,
        "commands": [
            { "op": "updateComposition", "id": "comp-upd", "fps": 24 },
            {
                "op": "insertEdit",
                "compositionId": "comp-upd",
                "source": { "mediaId": "a0", "kind": "audio", "sourceIn": 0, "sourceOut": 55 },
                "recordIn": 0,
                "audioTrackId": "ua1",
                "audioItemId": "aud-24-over"
            }
        ]
    });
    let out_bad = run_apply(&project_path, &bad_upd_batch);
    assert_eq!(
        out_bad.status.code(),
        Some(1),
        "sourceOut=55 must be rejected once updateComposition lowered comp-upd to 24fps (sourceDuration=48)"
    );

    let ok_upd_batch = json!({
        "op": "batch",
        "crossScope": true,
        "commands": [
            { "op": "updateComposition", "id": "comp-upd", "fps": 24 },
            {
                "op": "insertEdit",
                "compositionId": "comp-upd",
                "source": { "mediaId": "a0", "kind": "audio", "sourceIn": 0, "sourceOut": 48 },
                "recordIn": 0,
                "audioTrackId": "ua1",
                "audioItemId": "aud-24"
            }
        ]
    });
    let out_ok = run_apply(&project_path, &ok_upd_batch);
    assert!(
        out_ok.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out_ok.stderr)
    );
}
