use super::catalog::{MCP_CLI_ALLOWLIST, catalog_json_value};
use super::*;
use editor_core::commands::COMMAND_CATALOG;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "editor-cli-{prefix}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sample_v21_project() -> String {
    r##"{
  "schemaVersion": "2.1",
  "id": "proj-1",
  "name": "CLI Test Project",
  "metadata": {
    "width": 1280,
    "height": 720,
    "fps": 30,
    "backgroundColor": "#000000"
  },
  "media": {
    "m0": "clip.mp4"
  },
  "timeline": {
    "tracks": [
      { "id": "t0", "kind": "video", "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }
    ],
    "items": [
      {
        "id": "clip-0",
        "trackId": "t0",
        "from": 0,
        "durationInFrames": 90,
        "type": "image",
        "mediaId": "m0",
        "sourceWidth": 1280,
        "sourceHeight": 720
      }
    ],
    "transitions": [],
    "keyframes": [],
    "compositions": [],
    "markers": [
      { "id": "mk-0", "frame": 10, "label": "Start", "color": "#ffffff" }
    ]
  }
}"##
        .to_owned()
}

/// A 997 Hz sine at -20 dBFS in both channels of a 48 kHz 24-bit WAV reads -20.0 LUFS (BS.1770-5:
/// 0 dBFS in one front channel is -3.01 LKFS, so two channels add 3.01 dB) and a -20 dBTP true-peak.
#[test]
fn loudness_reads_a_reference_tone_file_within_a_tenth_of_a_unit() {
    let tmp = TempDir::new("loudness");
    let path = tmp.0.join("tone.wav");
    let rate = 48_000_u32;
    let frames = rate as usize * 10;
    let amp = 10f64.powf(-20.0 / 20.0);
    let mut data = Vec::with_capacity(frames * 6);
    for i in 0..frames {
        let v = amp * (2.0 * std::f64::consts::PI * 997.0 * i as f64 / f64::from(rate)).sin();
        let q = (v * 8_388_607.0).round() as i32;
        for _ in 0..2 {
            data.extend_from_slice(&q.to_le_bytes()[..3]);
        }
    }
    let mut wav = Vec::with_capacity(44 + data.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 6).to_le_bytes());
    wav.extend_from_slice(&6_u16.to_le_bytes());
    wav.extend_from_slice(&24_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    std::fs::write(&path, wav).expect("write tone");

    let (meter, read) = audio::measure_loudness(&path, 0, None).expect("measure");
    assert_eq!(read, frames as u64);
    assert!(
        (meter.integrated() + 20.0).abs() < 0.1,
        "integrated {}",
        meter.integrated()
    );
    assert!(
        (meter.true_peak_db() + 20.0).abs() < 0.1,
        "true-peak {}",
        meter.true_peak_db()
    );
}

#[test]
fn catalog_json_matches_command_catalog() {
    let val = catalog_json_value();
    assert_eq!(val["schemaVersion"], "2.1");
    let commands = val["commands"].as_array().expect("commands array");
    assert_eq!(commands.len(), COMMAND_CATALOG.len());
    for (entry, meta) in commands.iter().zip(COMMAND_CATALOG.iter()) {
        assert_eq!(entry["name"], meta.name);
        assert_eq!(entry["domain"], meta.domain);
        assert_eq!(entry["description"], meta.description);
        assert_eq!(entry["params"], meta.params);
        assert!(
            !meta.params.is_empty(),
            "command `{}` must declare parameter metadata",
            meta.name
        );
        assert_eq!(entry["mutatesTimeline"], meta.mutates_timeline);
    }
    let effects = val["effects"].as_array().expect("effects array");
    assert!(effects.len() >= 65, "expected 65+ GPU & warp effects");
    assert!(effects.iter().any(|e| e["kind"] == "gpu-invert"));
    assert!(effects.iter().any(|e| e["kind"] == "gpu-hue-curves"));
    assert!(effects.iter().any(|e| e["kind"] == "gpu-liquify"));
    let layer_styles = val["layerStyles"].as_array().expect("layerStyles array");
    assert_eq!(layer_styles.len(), 6);
    let gpu_tr = val["transitions"]["gpu"]
        .as_array()
        .expect("gpu transitions");
    let mask_tr = val["transitions"]["mask"]
        .as_array()
        .expect("mask transitions");
    assert!(gpu_tr.len() >= 20 && mask_tr.len() >= 20);
    assert!(commands.iter().any(|c| c["name"] == "setMarkers"));
    assert!(commands.iter().any(|c| c["name"] == "insertItems"));
    assert!(!commands.iter().any(|c| c["name"] == "applyJsonPatch"));
    assert!(!commands.iter().any(|c| c["name"] == "upsertItems"));
    let cli_only = val["cliOnlyCommands"].as_array().expect("cliOnlyCommands");
    assert!(cli_only.is_empty());
    let cli_subs = val["cliSubcommands"].as_array().expect("cliSubcommands");
    assert_eq!(cli_subs.len(), MCP_CLI_ALLOWLIST.len());
    for expected in [
        "interchange",
        "loudness",
        "transcribe",
        "captions",
        "subtitles",
        "template",
        "render-queue",
        "proxy",
        "thumbnail",
        "filmstrip",
        "scenes",
        "waveform",
        "frame",
    ] {
        assert!(
            cli_subs.iter().any(|s| s["name"] == expected),
            "missing `{expected}` in cliSubcommands"
        );
    }
    for excluded in ["apply", "render", "export"] {
        assert!(
            !cli_subs.iter().any(|s| s["name"] == excluded),
            "`{excluded}` must use its dedicated MCP tool, not cliSubcommands"
        );
    }
}

#[test]
fn apply_single_and_batch_commands_updates_atomically_and_preserves_fields() {
    let tmp = TempDir::new("apply");
    let project_path = tmp.0.join("project.json");
    std::fs::write(&project_path, sample_v21_project()).expect("write project");

    let single_cmd =
        r#"{"op":"setTransform","itemId":"clip-0","transform":{"x":120,"y":45,"opacity":0.8}}"#;
    let out = apply_commands_to_file(&project_path, single_cmd, Some(1), ApplyTarget::InPlace)
        .expect("single apply");
    assert_eq!(out.revision, 2);
    assert_eq!(out.delta.command, "setTransform");
    assert!(out.written);

    let cmd_file = tmp.0.join("batch.json");
    std::fs::write(
            &cmd_file,
            r#"[
              {"op":"addEffect","itemId":"clip-0","effectId":"fx-1","kind":"gpu-brightness","params":{"amount":0.25}},
              {"op":"setGuide","itemId":"clip-0","isGuide":true}
            ]"#,
        )
        .expect("write batch file");

    let out_copy = tmp.0.join("project.out.json");
    let batch_spec = format!("@{}", cmd_file.display());
    let batch_out = apply_commands_to_file(
        &project_path,
        &batch_spec,
        Some(2),
        ApplyTarget::Out(&out_copy),
    )
    .expect("batch apply");
    assert_eq!(batch_out.revision, 4);
    assert_eq!(batch_out.deltas.as_ref().map(Vec::len), Some(2));
    assert!(batch_out.written);

    let updated: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out_copy).expect("read out"))
            .expect("parse out");
    assert_eq!(updated["schemaVersion"], "2.1");
    assert_eq!(updated["id"], "proj-1");
    assert_eq!(updated["name"], "CLI Test Project");
    assert_eq!(updated["revision"], 4);
    assert_eq!(updated["timeline"]["markers"][0]["id"], "mk-0");
    assert_eq!(updated["timeline"]["items"][0]["isGuide"], true);
    assert_eq!(
        updated["timeline"]["items"][0]["effects"][0]["effect"]["gpuEffectType"],
        "gpu-brightness"
    );
}

#[test]
fn apply_rejects_stale_base_revision_and_v15_schema_without_writing() {
    let tmp = TempDir::new("conflict");
    let project_path = tmp.0.join("project.json");
    let initial = sample_v21_project();
    std::fs::write(&project_path, &initial).expect("write project");

    let err = match apply_commands_to_file(
        &project_path,
        r#"{"op":"setGuide","itemId":"clip-0","isGuide":true}"#,
        Some(99),
        ApplyTarget::InPlace,
    ) {
        Ok(_) => panic!("expected revision conflict"),
        Err(e) => e,
    };
    let CliError::Structured(json_err) = err else {
        panic!("expected structured error");
    };
    let parsed: serde_json::Value = serde_json::from_str(&json_err).expect("json error");
    assert_eq!(parsed["error"], "revisionConflict");
    assert_eq!(parsed["expected"], 99);
    assert_eq!(parsed["actual"], 1);
    assert_eq!(
        std::fs::read_to_string(&project_path).expect("read unchanged"),
        initial
    );

    let v15_path = tmp.0.join("v15.json");
    std::fs::write(
            &v15_path,
            r#"{"schemaVersion":15,"metadata":{"width":1280,"height":720,"fps":30},"timeline":{"tracks":[],"items":[],"transitions":[],"keyframes":[]}}"#,
        )
        .expect("write v15");
    let v15_err = apply_commands_to_file(
        &v15_path,
        r#"{"op":"setProjectMetadata","width":1920}"#,
        None,
        ApplyTarget::InPlace,
    );
    assert!(v15_err.is_err());
}

#[test]
fn apply_set_markers_enforces_revision_and_sorts_markers() {
    let tmp = TempDir::new("markers");
    let project_path = tmp.0.join("project.json");
    std::fs::write(&project_path, sample_v21_project()).expect("write project");

    let res = apply_commands_to_file(
            &project_path,
            r##"{"op":"setMarkers","markers":[{"id":"b","frame":30,"label":"Beat 2"},{"id":"a","frame":15,"label":"Beat 1","color":"#ff5500"}]}"##,
            Some(1),
            ApplyTarget::InPlace,
        )
        .expect("setMarkers");
    assert_eq!(res.revision, 2);
    assert_eq!(res.delta.command, "setMarkers");

    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&project_path).expect("read")).expect("json");
    assert_eq!(saved["revision"], 2);
    assert_eq!(saved["timeline"]["markers"][0]["id"], "a");
    assert_eq!(saved["timeline"]["markers"][1]["id"], "b");

    let cleared = apply_commands_to_file(
        &project_path,
        r#"{"op":"setMarkers","markers":[]}"#,
        Some(2),
        ApplyTarget::InPlace,
    )
    .expect("clear markers");
    assert_eq!(cleared.revision, 3);
    let after_clear: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&project_path).expect("read cleared"))
            .expect("json cleared");
    assert!(
        after_clear["timeline"].get("markers").is_none(),
        "clearing markers via setMarkers([]) must not resurrect prior markers from disk"
    );
    assert!(
        apply_commands_to_file(
            &project_path,
            r#"{"op":"setMarkers","markers":[{"id":"","frame":5}]}"#,
            Some(3),
            ApplyTarget::InPlace,
        )
        .is_err()
    );
    assert!(
        apply_commands_to_file(
            &project_path,
            r#"{"op":"setMarkers","markers":[{"id":"neg","frame":-1}]}"#,
            Some(3),
            ApplyTarget::InPlace,
        )
        .is_err()
    );
}

#[test]
fn apply_in_place_concurrent_same_base_revision_allows_only_one_winner() {
    let tmp = TempDir::new("concurrent-lock");
    let project_path = tmp.0.join("project.json");
    std::fs::write(&project_path, sample_v21_project()).expect("write project");

    let barrier = std::sync::Barrier::new(4);
    let results: Vec<Result<ApplyResult, CliError>> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let barrier = &barrier;
                let project_path = &project_path;
                s.spawn(move || {
                    barrier.wait();
                    apply_commands_to_file(
                        project_path,
                        r#"{"op":"setProjectMetadata","width":1920}"#,
                        Some(1),
                        ApplyTarget::InPlace,
                    )
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("thread join"))
            .collect()
    });

    let winners = results.iter().filter(|r| r.is_ok()).count();
    let conflicts = results
        .iter()
        .filter(|r| match r {
            Err(CliError::Structured(json_err)) => {
                serde_json::from_str::<serde_json::Value>(json_err)
                    .is_ok_and(|v| v["error"] == "revisionConflict")
            }
            _ => false,
        })
        .count();
    assert_eq!(winners, 1, "expected exactly 1 writer to succeed");
    assert_eq!(conflicts, 3, "expected 3 writers to hit revisionConflict");

    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&project_path).expect("read saved"))
            .expect("valid json after concurrent apply");
    assert_eq!(saved["revision"], 2);
    assert_eq!(saved["metadata"]["width"], 1920);
}

#[test]
fn apply_in_place_preserves_ui_metadata_fields() {
    let tmp = TempDir::new("ui-meta");
    let project_path = tmp.0.join("project.json");
    let with_ui = r##"{
  "schemaVersion": "2.1",
  "id": "proj-ui",
  "name": "UI Project",
  "description": "Keep this description",
  "createdAt": 1700000000000,
  "thumbnailId": "project:proj-ui:cover",
  "metadata": { "width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000" },
  "media": { "m0": "clip.mp4" },
  "timeline": {
    "zoomLevel": 1.5,
    "tracks": [
      { "id": "t0", "name": "V1", "kind": "video", "height": 80, "visible": true, "solo": false, "muted": false, "order": 0, "items": [] },
      { "id": "t1", "name": "A1", "kind": "audio", "height": 64, "visible": true, "solo": false, "muted": false, "order": 1, "items": [] }
    ],
    "items": [
      { "id": "clip-0", "trackId": "t0", "from": 0, "durationInFrames": 90, "type": "image", "mediaId": "m0", "label": "Clip Hero", "sourceWidth": 1280, "sourceHeight": 720 }
    ],
    "transitions": [],
    "keyframes": [],
    "compositions": []
  }
}"##;
    std::fs::write(&project_path, with_ui).expect("write");

    let res = apply_commands_to_file(
        &project_path,
        r#"{"op":"setProjectMetadata","width":1920}"#,
        Some(1),
        ApplyTarget::InPlace,
    )
    .expect("apply");
    assert_eq!(res.revision, 2);

    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&project_path).expect("read")).expect("json");
    assert_eq!(saved["id"], "proj-ui");
    assert_eq!(saved["name"], "UI Project");
    assert_eq!(saved["description"], "Keep this description");
    assert_eq!(saved["createdAt"], 1700000000000i64);
    assert_eq!(saved["thumbnailId"], "project:proj-ui:cover");
    assert_eq!(saved["timeline"]["zoomLevel"], 1.5);
    assert_eq!(saved["timeline"]["tracks"][0]["name"], "V1");
    assert_eq!(saved["timeline"]["tracks"][0]["height"], 80);
    assert_eq!(saved["timeline"]["tracks"][1]["kind"], "audio");
    assert_eq!(saved["timeline"]["items"][0]["label"], "Clip Hero");
    assert_eq!(saved["metadata"]["width"], 1920);
}

#[test]
fn apply_checks_color_management_config_and_scene_linear_working_space() {
    let tmp = TempDir::new("color-mgmt-apply");
    let project_path = tmp.0.join("project.json");
    let original = sample_v21_project();
    std::fs::write(&project_path, &original).expect("write");

    // Reject missing custom .ocio file.
    let missing_cmd = serde_json::json!({
        "op": "setProjectMetadata",
        "colorManagement": {
            "config": "/nonexistent/does-not-exist.ocio",
            "workingSpace": "ACEScg",
            "display": "sRGB - Display",
            "view": "ACES 2.0 - SDR 100 nits (Rec.709)",
            "hdrView": "ACES 2.0 - HDR 1000 nits (P3 D65)"
        }
    })
    .to_string();
    assert!(
        apply_commands_to_file(&project_path, &missing_cmd, Some(1), ApplyTarget::InPlace).is_err(),
        "missing .ocio file must be rejected by editor apply"
    );

    // Reject non-scene-linear log working space (ACEScct).
    let log_ws_cmd = serde_json::json!({
        "op": "setProjectMetadata",
        "colorManagement": {
            "config": editor_core::project::ColorManagement::STUDIO_CONFIG,
            "workingSpace": "ACEScct",
            "display": "sRGB - Display",
            "view": "ACES 2.0 - SDR 100 nits (Rec.709)",
            "hdrView": "ACES 2.0 - HDR 1000 nits (P3 D65)"
        }
    })
    .to_string();
    let err =
        match apply_commands_to_file(&project_path, &log_ws_cmd, Some(1), ApplyTarget::InPlace) {
            Ok(_) => panic!("ACEScct working space must be rejected by editor apply"),
            Err(e) => e,
        };
    let err_text = match err {
        CliError::Structured(s) | CliError::Message(s) => s,
    };
    assert!(
        err_text.contains("scene-linear"),
        "ACEScct rejection must mention scene-linear: {err_text}"
    );

    // Reject unsafe UNC path.
    let unc_cmd = serde_json::json!({
        "op": "setProjectMetadata",
        "colorManagement": {
            "config": r"\\server\share\evil.ocio",
            "workingSpace": "ACEScg",
            "display": "sRGB - Display",
            "view": "ACES 2.0 - SDR 100 nits (Rec.709)",
            "hdrView": "ACES 2.0 - HDR 1000 nits (P3 D65)"
        }
    })
    .to_string();
    assert!(
        apply_commands_to_file(&project_path, &unc_cmd, Some(1), ApplyTarget::InPlace).is_err(),
        "UNC path must be rejected by editor apply"
    );

    // File must remain untouched after all rejected commands.
    assert_eq!(std::fs::read_to_string(&project_path).unwrap(), original);

    // Valid ACEScg configuration succeeds.
    let valid_cmd = serde_json::json!({
        "op": "setProjectMetadata",
        "colorManagement": {
            "config": editor_core::project::ColorManagement::STUDIO_CONFIG,
            "workingSpace": "ACEScg",
            "display": "sRGB - Display",
            "view": "ACES 2.0 - SDR 100 nits (Rec.709)",
            "hdrView": "ACES 2.0 - HDR 1000 nits (P3 D65)"
        }
    })
    .to_string();
    let res = apply_commands_to_file(&project_path, &valid_cmd, Some(1), ApplyTarget::InPlace)
        .expect("valid ACEScg config must succeed");
    assert_eq!(res.revision, 2);
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&project_path).unwrap()).unwrap();
    assert_eq!(
        saved["metadata"]["colorManagement"]["workingSpace"],
        "ACEScg"
    );
}

#[test]
fn cli_render_queue_enqueue_cancel_retry_and_clear_roundtrip() {
    let dir = std::env::temp_dir().join(format!(
        "editor-cli-render-queue-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let proj = dir.join("project.json");
    let store = dir.join("render-queue.json");
    let out = dir.join("plate.mov");
    let doc = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "cli-rq",
        "name": "CLI Queue Test",
        "metadata": { "width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000" },
        "media": {},
        "timeline": {
            "tracks": [{ "id": "v1", "name": "V1", "kind": "video", "order": 0, "items": [] }],
            "items": [],
            "transitions": [],
            "keyframes": [],
            "compositions": [],
            "markers": []
        }
    });
    std::fs::write(&proj, serde_json::to_string(&doc).unwrap()).unwrap();

    let args = |items: &[&str]| -> Vec<String> { items.iter().map(|s| (*s).to_string()).collect() };
    let store_s = store.to_string_lossy().into_owned();
    let proj_s = proj.to_string_lossy().into_owned();
    let out_s = out.to_string_lossy().into_owned();

    run_render_queue(&args(&[
        "enqueue",
        &proj_s,
        "--store",
        &store_s,
        "--out",
        &out_s,
        "--codec",
        "prores_4444",
        "--alpha",
        "straight",
        "--audio-codec",
        "none",
    ]))
    .unwrap();

    let q = editor_engine::render_queue::RenderQueue::open_with_executor(
        &store,
        std::sync::Arc::new(editor_engine::render_queue::DefaultExportExecutor::default()),
        false,
    )
    .unwrap();
    let snap = q.snapshot();
    assert_eq!(snap.jobs.len(), 1);
    assert_eq!(snap.jobs[0].spec.codec, "prores_4444");
    assert_eq!(snap.jobs[0].spec.alpha_mode, "straight");
    let job_id = snap.jobs[0].id.clone();
    drop(q);

    run_render_queue(&args(&["cancel", "--store", &store_s, "--id", &job_id])).unwrap();
    run_render_queue(&args(&["retry", "--store", &store_s, "--id", &job_id])).unwrap();
    run_render_queue(&args(&["cancel", "--store", &store_s, "--id", &job_id])).unwrap();
    run_render_queue(&args(&["clear-completed", "--store", &store_s])).unwrap();

    let q2 = editor_engine::render_queue::RenderQueue::open_with_executor(
        &store,
        std::sync::Arc::new(editor_engine::render_queue::DefaultExportExecutor::default()),
        false,
    )
    .unwrap();
    assert!(q2.snapshot().jobs.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_apply_and_session_eval_run_cleanly_from_1_mib_thread() {
    let handle = std::thread::Builder::new()
            .name("test-1mib-stack".into())
            .stack_size(1024 * 1024)
            .spawn(|| {
                let tmp = TempDir::new("stack-1mib");
                let project_path = tmp.0.join("project.json");
                std::fs::write(&project_path, sample_v21_project()).expect("write project");

                // 1. Verify CLI's 8 MiB stack trampoline executes a complex command batch from a 1 MiB caller.
                let batch_path = project_path.clone();
                let batch_res = run_with_cli_stack(move || {
                    let batch = serde_json::json!([
                        {
                            "op": "setTransform",
                            "itemId": "clip-0",
                            "transform": { "x": 120, "y": 40, "rotation": 15 }
                        },
                        {
                            "op": "setKeyframe",
                            "itemId": "clip-0",
                            "property": "x",
                            "frame": 0,
                            "value": 100.0,
                            "easing": "linear"
                        },
                        {
                            "op": "setKeyframe",
                            "itemId": "clip-0",
                            "property": "x",
                            "frame": 30,
                            "value": 300.0,
                            "easing": "linear"
                        },
                        {
                            "op": "setPropertyExpression",
                            "itemId": "clip-0",
                            "target_property": "x",
                            "source": "value + 25",
                            "enabled": true
                        },
                        {
                            "op": "insertEdit",
                            "source": { "mediaId": "m0", "kind": "image", "sourceIn": 0, "sourceOut": 30 },
                            "record_in": 30,
                            "video_track_id": "v2",
                            "video_item_id": "clip-1",
                            "new_tracks": [
                                { "id": "v2", "order": 1.0, "visible": true, "solo": false, "muted": false, "volume": 0.0 }
                            ]
                        }
                    ])
                    .to_string();
                    apply_commands_to_file(&batch_path, &batch, Some(1), ApplyTarget::InPlace)
                })
                .expect("trampolined apply on 1 MiB caller");
                assert_eq!(batch_res.revision, 6);

                // 2. Verify synchronous Session parsing, command application, undo/redo, and expression
                // evaluation also fit directly inside a 1 MiB stack without overflowing.
                let updated_json = std::fs::read_to_string(&project_path).expect("read updated");
                let mut session = Session::from_json(&updated_json, 6).expect("session from_json");
                let render_project =
                    Project::parse_for_render(&updated_json).expect("parse_for_render");
                let scene = editor_core::compose::Scene::root(&render_project);
                let evaluated = editor_core::graph::world(&scene, "clip-0", 15.0, scene.fps)
                    .expect("world transform");
                assert!(
                    (evaluated.x - 225.0).abs() < 1e-6,
                    "expected post-expression x=225.0, got {}",
                    evaluated.x
                );
                let prop = editor_core::graph::property_value(
                    &scene,
                    "clip-0",
                    &editor_types::property::PropertyId::X,
                    15.0,
                    scene.fps,
                )
                .expect("property_value");
                assert_eq!(prop, editor_types::property::PropertyValue::Scalar(225.0));

                session
                    .apply(
                        Command::SetGuide {
                            composition_id: None,
                            item_id: "clip-0".into(),
                            is_guide: true,
                        },
                        Some(6),
                    )
                    .expect("apply on 1 MiB stack");
                session.undo(None).expect("undo on 1 MiB stack");
                session.redo(None).expect("redo on 1 MiB stack");
            })
            .expect("spawn 1 MiB thread");
    handle.join().expect("1 MiB stack thread completed cleanly");
}

#[test]
fn apply_worker_reuses_session_detects_external_edits_and_rolls_back_dry_run_and_failures() {
    let dir = std::env::temp_dir().join(format!("editor-cli-worker-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let project_path = dir.join("project.json");
    let initial = r##"{
      "schemaVersion": "2.1",
      "revision": 1,
      "id": "worker-test",
      "name": "Worker Test",
      "metadata": { "width": 1280, "height": 720, "fps": 30 },
      "timeline": {
        "zoomLevel": 1.5,
        "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "height": 72, "visible": true, "order": 0, "items": [] }],
        "items": [{ "id": "s0", "trackId": "t0", "from": 0, "durationInFrames": 60, "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff", "transform": { "x": 0, "y": 0, "width": 100, "height": 100, "opacity": 0.9 } }],
        "transitions": [], "keyframes": [], "compositions": []
      }
    }"##;
    std::fs::write(&project_path, initial).expect("write initial");

    let mut worker = apply_worker::ApplyWorkerState::default();
    let call =
        |w: &mut apply_worker::ApplyWorkerState, req: serde_json::Value| -> serde_json::Value {
            let out = w.handle_line_for_test(&req.to_string());
            serde_json::from_str(&out).expect("valid worker response JSON")
        };

    // 1. Sequential edits reuse cached session and preserve prior non-engine metadata.
    let r1 = call(
        &mut worker,
        serde_json::json!({
            "id": 1,
            "projectPath": project_path,
            "command": { "op": "setTransform", "itemId": "s0", "transform": { "opacity": 0.5 } },
            "baseRevision": 1
        }),
    );
    assert_eq!(r1["ok"], true, "{r1}");
    assert_eq!(r1["result"]["revision"], 2);
    assert_eq!(r1["result"]["written"], true);

    let r2 = call(
        &mut worker,
        serde_json::json!({
            "id": 2,
            "projectPath": project_path,
            "command": { "op": "setTransform", "itemId": "s0", "transform": { "opacity": 0.3 } },
            "baseRevision": 2,
            "summary": true
        }),
    );
    assert_eq!(r2["ok"], true, "{r2}");
    assert_eq!(r2["result"]["revision"], 3);
    assert_eq!(r2["result"]["commandsApplied"], 1);

    let on_disk: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&project_path).expect("read")).expect("json");
    assert_eq!(on_disk["revision"], 3);
    assert_eq!(on_disk["timeline"]["zoomLevel"], 1.5);
    assert_eq!(on_disk["timeline"]["items"][0]["transform"]["opacity"], 0.3);

    // 2. Dry-run and failed batch roll back cleanly without polluting cached session revision.
    let dry = call(
        &mut worker,
        serde_json::json!({
            "id": 3,
            "projectPath": project_path,
            "command": { "op": "setTransform", "itemId": "s0", "transform": { "opacity": 0.1 } },
            "baseRevision": 3,
            "dryRun": true
        }),
    );
    assert_eq!(dry["ok"], true);
    assert_eq!(dry["result"]["revision"], 4);
    assert_eq!(dry["result"]["written"], false);

    let failed_batch = call(
        &mut worker,
        serde_json::json!({
            "id": 4,
            "projectPath": project_path,
            "command": [
                { "op": "setTransform", "itemId": "s0", "transform": { "opacity": 0.2 } },
                { "op": "setTransform", "itemId": "missing-item", "transform": { "opacity": 0.1 } }
            ],
            "baseRevision": 3
        }),
    );
    assert_eq!(failed_batch["ok"], false);
    assert_eq!(failed_batch["error"]["error"], "notFound");

    // Revision on cached session must still be 3 after both dryRun and failed batch.
    let stale = call(
        &mut worker,
        serde_json::json!({
            "id": 5,
            "projectPath": project_path,
            "command": { "op": "setTransform", "itemId": "s0", "transform": { "opacity": 0.7 } },
            "baseRevision": 2
        }),
    );
    assert_eq!(stale["ok"], false);
    assert_eq!(stale["error"]["error"], "revisionConflict");

    // 3. External atomic rewrite on disk invalidates worker cache immediately.
    let external = on_disk
        .to_string()
        .replace("\"revision\": 3", "\"revision\": 9")
        .replace("\"revision\":3", "\"revision\":9");
    editor_engine::api::atomic_write(&project_path, external.as_bytes()).expect("external write");
    let r6 = call(
        &mut worker,
        serde_json::json!({
            "id": 6,
            "projectPath": project_path,
            "command": { "op": "setTransform", "itemId": "s0", "transform": { "opacity": 0.8 } },
            "baseRevision": 9
        }),
    );
    assert_eq!(r6["ok"], true, "{r6}");
    assert_eq!(r6["result"]["revision"], 10);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn apply_worker_invalidates_cache_on_same_len_same_mtime_in_place_edit_and_prunes_removed_meta() {
    use std::io::Write as _;

    let tmp = TempDir::new("worker-inplace");
    let project_path = tmp.0.join("project.json");
    let initial = r##"{
      "schemaVersion": "2.1",
      "revision": 1,
      "id": "worker-inplace",
      "name": "Worker InPlace",
      "metadata": { "width": 1280, "height": 720, "fps": 30 },
      "timeline": {
        "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "height": 72, "visible": true, "order": 0, "items": [] }],
        "items": [{ "id": "s0", "trackId": "t0", "from": 0, "durationInFrames": 60, "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff", "customDeadField": "stale-value" }],
        "transitions": [], "keyframes": [], "compositions": []
      }
    }"##;
    std::fs::write(&project_path, initial).expect("write initial");

    let mut worker = apply_worker::ApplyWorkerState::default();
    let call =
        |w: &mut apply_worker::ApplyWorkerState, req: serde_json::Value| -> serde_json::Value {
            let out = w.handle_line_for_test(&req.to_string());
            serde_json::from_str(&out).expect("valid worker response JSON")
        };

    // 1. Prime cache at revision 2.
    let r1 = call(
        &mut worker,
        serde_json::json!({
            "id": 1,
            "projectPath": project_path,
            "command": { "op": "setTransform", "itemId": "s0", "transform": { "opacity": 0.5 } },
            "baseRevision": 1
        }),
    );
    assert_eq!(r1["ok"], true, "{r1}");
    assert_eq!(r1["result"]["revision"], 2);

    // 2. Overwrite file IN PLACE with exact same byte length, inode, and preserved mtime.
    let meta_before = std::fs::metadata(&project_path).expect("meta before");
    let mtime_before = meta_before.modified().expect("mtime before");
    let raw_before = std::fs::read_to_string(&project_path).expect("read before");
    let raw_mutated = if raw_before.contains("\"revision\": 2") {
        raw_before.replacen("\"revision\": 2", "\"revision\": 8", 1)
    } else {
        raw_before.replacen("\"revision\":2", "\"revision\":8", 1)
    };
    assert_eq!(
        raw_mutated.len(),
        raw_before.len(),
        "in-place mutation must have identical byte length"
    );
    assert_ne!(raw_mutated, raw_before);
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .truncate(false)
            .open(&project_path)
            .expect("open in-place");
        f.write_all(raw_mutated.as_bytes()).expect("write in-place");
        f.set_modified(mtime_before).expect("preserve mtime");
    }
    let meta_after = std::fs::metadata(&project_path).expect("meta after");
    assert_eq!(meta_after.len(), meta_before.len());
    assert_eq!(meta_after.modified().expect("mtime after"), mtime_before);

    // Worker must detect the external content change and reject stale baseRevision 2.
    let conflict = call(
        &mut worker,
        serde_json::json!({
            "id": 2,
            "projectPath": project_path,
            "command": { "op": "setTransform", "itemId": "s0", "transform": { "opacity": 0.6 } },
            "baseRevision": 2
        }),
    );
    assert_eq!(conflict["ok"], false, "{conflict}");
    assert_eq!(conflict["error"]["error"], "revisionConflict");
    assert_eq!(conflict["error"]["actual"], 8);

    // 3. Remove s0 and re-insert a fresh s0: deleted non-engine `customDeadField` must NOT resurrect.
    let rm = call(
        &mut worker,
        serde_json::json!({
            "id": 3,
            "projectPath": project_path,
            "command": { "op": "removeItem", "itemId": "s0" },
            "baseRevision": 8
        }),
    );
    assert_eq!(rm["ok"], true, "{rm}");
    let reinsert = call(
        &mut worker,
        serde_json::json!({
            "id": 4,
            "projectPath": project_path,
            "command": {
                "op": "insertItems",
                "itemsJson": r##"[{"id":"s0","trackId":"t0","from":0,"durationInFrames":30,"type":"shape","shapeType":"rectangle","fillColor":"#00ff00"}]"##
            },
            "baseRevision": 9
        }),
    );
    assert_eq!(reinsert["ok"], true, "{reinsert}");
    let disk: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&project_path).expect("read disk"))
            .expect("parse disk");
    assert!(
        disk["timeline"]["items"][0]
            .get("customDeadField")
            .is_none(),
        "re-inserting a deleted item id must not resurrect old non-engine metadata: {disk}"
    );
}
