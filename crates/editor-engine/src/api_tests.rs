use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

/// The fields of a saved project file these tests read back.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedFile {
    schema_version: String,
    revision: u64,
    id: Option<String>,
    name: Option<String>,
    description: Option<String>,
    #[serde(default)]
    media: HashMap<String, String>,
    metadata: SavedMetadata,
    timeline: SavedTimeline,
}

#[derive(serde::Deserialize)]
struct SavedMetadata {
    width: u32,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedTimeline {
    zoom_level: Option<f64>,
    tracks: Vec<SavedTrack>,
}

#[derive(serde::Deserialize)]
struct SavedTrack {
    name: Option<String>,
    height: Option<u32>,
}

fn read_saved(path: &Path) -> SavedFile {
    serde_json::from_str(&std::fs::read_to_string(path).expect("read saved"))
        .expect("a saved project file")
}

#[test]
fn save_project_preserves_existing_ui_metadata_and_writes_revision() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("editor-engine-save-meta-{nanos}"));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let dest = dir.join("project.json");
    let initial = r##"{
  "schemaVersion": "2.1",
  "id": "proj-save",
  "name": "Save Test",
  "description": "Preserve me",
  "createdAt": 1700000000000,
  "metadata": { "width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000" },
  "timeline": {
    "zoomLevel": 1.75,
    "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "height": 88, "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }],
    "items": [],
    "transitions": [],
    "keyframes": [],
    "compositions": []
  }
}"##;
    std::fs::write(&dest, initial).expect("write initial");

    let mut api = EngineApi::open(initial, HashMap::new()).expect("open");
    api.apply(
        Command::SetProjectMetadata {
            width: Some(1920),
            height: None,
            fps: None,
            background: None,
            master_bus_db: None,
            working_format: None,
            color_management: None,
        },
        None,
    )
    .expect("apply");
    api.save_project(&dest).expect("save");

    let saved = read_saved(&dest);
    assert_eq!(saved.schema_version, "2.1");
    assert_eq!(saved.revision, 2);
    assert_eq!(saved.id.as_deref(), Some("proj-save"));
    assert_eq!(saved.name.as_deref(), Some("Save Test"));
    assert_eq!(saved.description.as_deref(), Some("Preserve me"));
    assert_eq!(saved.timeline.zoom_level, Some(1.75));
    assert_eq!(saved.timeline.tracks[0].height, Some(88));
    assert_eq!(saved.metadata.width, 1920);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_and_open_with_journal_preserve_persisted_revision() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("editor-engine-rev-{nanos}"));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let jpath = dir.join("session.journal.ndjson");
    let raw = r##"{
  "schemaVersion": "2.1",
  "revision": 7,
  "metadata": { "width": 1280, "height": 720, "fps": 30 },
  "timeline": { "tracks": [], "items": [], "transitions": [], "keyframes": [], "compositions": [] }
}"##;
    let api1 = EngineApi::open(raw, HashMap::new()).expect("open");
    assert_eq!(api1.revision(), 7);
    assert_eq!(api1.last_persisted_revision(), 7);

    let api2 = EngineApi::open_with_journal(raw, &jpath, HashMap::new()).expect("open journal");
    assert_eq!(api2.revision(), 7);
    assert_eq!(api2.last_persisted_revision(), 7);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn extend_media_files_persists_new_media_on_save() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("editor-engine-media-{nanos}"));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let dest = dir.join("project.json");
    let initial = r##"{
  "schemaVersion": "2.1",
  "revision": 1,
  "metadata": { "width": 1280, "height": 720, "fps": 30 },
  "timeline": { "tracks": [], "items": [], "transitions": [], "keyframes": [], "compositions": [] }
}"##;
    std::fs::write(&dest, initial).expect("write");
    let mut api = EngineApi::open(initial, HashMap::new()).expect("open");
    let mut extra = HashMap::new();
    extra.insert("m-new".to_owned(), PathBuf::from("/tmp/new-clip.mp4"));
    api.extend_media_files(extra);
    api.save_project(&dest).expect("save");
    let saved = read_saved(&dest);
    assert_eq!(
        saved.media.get("m-new").map(String::as_str),
        Some("/tmp/new-clip.mp4")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn undo_after_save_checkpoint_is_recoverable_and_survives_subsequent_edits_and_redo() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("editor-engine-undo-ckpt-{nanos}"));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let dest = dir.join("project.json");
    let jpath = dir.join("session.journal.ndjson");
    let initial = r##"{
  "schemaVersion": "2.1",
  "revision": 1,
  "metadata": { "width": 1280, "height": 720, "fps": 30 },
  "timeline": {
    "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
    "items": [{ "id": "s0", "trackId": "t0", "from": 0, "durationInFrames": 30, "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff" }],
    "transitions": [], "keyframes": [], "compositions": []
  }
}"##;
    let mut api = EngineApi::open_with_journal(initial, &jpath, HashMap::new()).expect("open");
    api.apply(
        Command::SetProjectMetadata {
            width: Some(1920),
            height: None,
            fps: None,
            background: None,
            master_bus_db: None,
            working_format: None,
            color_management: None,
        },
        Some(1),
    )
    .expect("edit 1");
    api.save_project(&dest).expect("save checkpoint");

    // Undo pre-checkpoint edit, then apply a post-checkpoint edit, then undo that too.
    api.undo(None).expect("undo pre-checkpoint");
    assert_eq!(api.project().width, 1280);
    api.apply(
        Command::SetGuide {
            composition_id: None,
            item_id: "s0".into(),
            is_guide: true,
        },
        None,
    )
    .expect("post edit");
    api.undo(None).expect("undo post edit");

    let recovered = EngineApi::recover_from_journal(&jpath, HashMap::new()).expect("recover");
    assert_eq!(recovered.project().width, 1280);
    assert!(!recovered.project().timeline.layers()[0].is_guide);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_project_checked_rejects_stale_revision_after_concurrent_mcp_edit_and_merges_ui_metadata() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("editor-engine-checked-save-{nanos}"));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let dest = dir.join("project.json");
    let initial = r##"{
  "schemaVersion": "2.1",
  "revision": 2,
  "id": "p-chk",
  "name": "Initial",
  "metadata": { "width": 1280, "height": 720, "fps": 30 },
  "timeline": {
    "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "height": 72, "visible": true, "order": 0, "items": [] }],
    "items": [], "transitions": [], "keyframes": [], "compositions": []
  }
}"##;
    std::fs::write(&dest, initial).expect("write initial");

    let mut api = EngineApi::open(initial, HashMap::new()).expect("open");
    let ui_overlay = r##"{
  "id": "p-chk",
  "name": "Renamed UI",
  "updatedAt": 9999,
  "timeline": {
    "zoomLevel": 2.5,
    "tracks": [{ "id": "t0", "name": "Video 1", "height": 96 }]
  }
}"##;
    let saved_rev = api
        .save_project_checked(&dest, Some(2), Some(ui_overlay))
        .expect("checked save succeeds at matching rev 2");
    assert_eq!(saved_rev, 2);
    let saved = read_saved(&dest);
    assert_eq!(saved.name.as_deref(), Some("Renamed UI"));
    assert_eq!(saved.timeline.zoom_level, Some(2.5));
    assert_eq!(saved.timeline.tracks[0].name.as_deref(), Some("V1"));

    // Simulate external MCP bump on disk from revision 2 -> 3.
    let disk = std::fs::read_to_string(&dest).expect("read");
    let bumped = editor_core::project::io::saved_project_json(&disk, None, None, 3)
        .expect("the same document at revision 3");
    std::fs::write(&dest, bumped).expect("mcp bump");

    let conflict = api
        .save_project_checked(&dest, Some(api.last_persisted_revision()), Some(ui_overlay))
        .expect_err("stale save must fail");
    assert!(conflict.contains("revisionConflict"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn engine_api_accepts_injected_font_provider_without_desktop_scan() {
    let initial = r##"{
  "schemaVersion": "2.1",
  "revision": 1,
  "metadata": { "width": 640, "height": 360, "fps": 30 },
  "timeline": { "tracks": [], "items": [], "transitions": [], "keyframes": [], "compositions": [] }
}"##;
    let api = EngineApi::open(initial, HashMap::new())
        .expect("open")
        .with_font_provider(Arc::new(crate::fonts::NoopFontProvider));
    assert_eq!(api.font_book().family_count(), 0);
    assert!(api.font_book().available_families().is_empty());
}

#[test]
fn gpu_02_render_frame_rgba_succeeds_on_3d_scene_without_float32_filterable() {
    let gpu = Gpu::without_features(true, wgpu::Features::FLOAT32_FILTERABLE)
        .expect("GPU without FLOAT32_FILTERABLE");
    let project = r##"{
  "schemaVersion": "2.1",
  "id": "p-3d-no-f32",
  "name": "3D No F32",
  "metadata": { "width": 64, "height": 36, "fps": 30, "backgroundColor": "#101010" },
  "timeline": {
    "tracks": [{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }],
    "items": [{
      "id": "plane", "type": "shape", "trackId": "t1",
      "from": 0, "durationInFrames": 30,
      "shapeType": "rectangle", "fillColor": "#e04030",
      "transform": { "x": 0, "y": 0, "width": 40, "height": 24, "rotation": 0, "opacity": 1 },
      "transform3d": { "is3d": true, "position": [0, 0, 0], "rotation": [0, 25, 0] }
    }],
    "transitions": [], "keyframes": [], "compositions": []
  }
}"##;
    let api = EngineApi::open(project, HashMap::new()).expect("open");
    let (w, h, rgba) = api
        .render_frame_rgba(&gpu, 0, false)
        .expect("3D render must succeed on Rgba16Float fallback without FLOAT32_FILTERABLE");
    assert_eq!((w, h), (64, 36));
    assert!(
        rgba.as_chunks::<4>().0.iter().any(|px| px[0] > 180),
        "3D red plane must render visibly on Rgba16Float fallback"
    );
}

#[test]
fn gpu_03_live_frame_drawer_executes_warp_wasm_shape_modifiers_and_particles() {
    let gpu = Gpu::new(true).expect("GPU");
    let base_json = |extra_item: &str, extra_fx: &str, extra_meta: &str| -> String {
        format!(
            r##"{{
  "schemaVersion": "2.1",
  "id": "gpu03-live",
  "name": "GPU03 Live",
  "metadata": {{ "width": 64, "height": 36, "fps": 30, "backgroundColor": "#000000" }},
  "timeline": {{
    "tracks": [{{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }}],
    "items": [{{
      "id": "s1", "type": "shape", "trackId": "t1",
      "from": 0, "durationInFrames": 30,
      "shapeType": "rectangle", "fillColor": "#808080",
      "transform": {{ "x": -16, "y": 0, "width": 16, "height": 16, "rotation": 0, "opacity": 1 }}
      {extra_fx}
      {extra_meta}
    }} {extra_item}],
    "transitions": [], "keyframes": [], "compositions": []
  }}
}}"##
        )
    };
    let render = |json: &str| -> Vec<u8> {
        let api = EngineApi::open(json, HashMap::new()).expect("open");
        api.render_frame_rgba(&gpu, 10, false).expect("render").2
    };

    let baseline = render(&base_json("", "", ""));

    // 1. Shape modifiers (`repeater`) wired in live FrameDrawer (`scene/`).
    let repeated = render(&base_json(
        "",
        "",
        r##", "metadata": { "shapeModifiers": [{ "kind": "repeater", "copies": 3, "position": [16, 0] }] }"##,
    ));
    assert_ne!(
        repeated, baseline,
        "shapeModifiers repeater must alter live rendered pixels"
    );

    // 2. WarpPass (`gpu-bezier-warp`) wired in live FrameDrawer via Command::AddEffect.
    let mut warp_api = EngineApi::open(&base_json("", "", ""), HashMap::new()).expect("open");
    warp_api
        .session
        .apply(
            editor_core::commands::Command::AddEffect {
                composition_id: None,
                item_id: "s1".to_owned(),
                effect_id: "w1".to_owned(),
                kind: "gpu-bezier-warp".to_owned(),
                params: std::collections::BTreeMap::from([
                    ("topLeftX".to_owned(), 0.25.into()),
                    ("topLeftY".to_owned(), 0.25.into()),
                    ("bottomRightX".to_owned(), 0.75.into()),
                    ("bottomRightY".to_owned(), 0.75.into()),
                ]),
            },
            None,
        )
        .expect("add warp effect");
    let warped = warp_api
        .render_frame_rgba(&gpu, 10, false)
        .expect("render warp")
        .2;
    assert_ne!(
        warped, baseline,
        "gpu-bezier-warp must execute through WarpPass in live FrameDrawer"
    );

    // 3. WasmPluginPool (`wasm.org.editor.wasm.tint_gain`) wired in live FrameDrawer via Command::AddEffect.
    let mut wasm_api = EngineApi::open(&base_json("", "", ""), HashMap::new()).expect("open");
    wasm_api
        .session
        .apply(
            editor_core::commands::Command::AddEffect {
                composition_id: None,
                item_id: "s1".to_owned(),
                effect_id: "p1".to_owned(),
                kind: "wasm.org.editor.wasm.tint_gain".to_owned(),
                params: std::collections::BTreeMap::from([("gain".to_owned(), 1.8.into())]),
            },
            None,
        )
        .expect("add wasm effect");
    let wasm_tinted = wasm_api
        .render_frame_rgba(&gpu, 10, false)
        .expect("render wasm")
        .2;
    assert_ne!(
        wasm_tinted, baseline,
        "wasm.org.editor.wasm.tint_gain must execute through WasmPluginPool in live FrameDrawer"
    );

    // 4. ParticlePass wired into live 3D scene bin (`render_graph/scene3d.rs`).
    let mut pspec = editor_core::particles::ParticleSystemSpec {
        birth_rate: 200.0,
        max_particles: 128,
        initial_speed: 0.0,
        ..Default::default()
    };
    pspec.visual.size_over_life = vec![(0.0, 16.0), (1.0, 16.0)];
    pspec.visual.color_over_life = vec![(0.0, [1.0, 0.2, 0.1, 1.0]), (1.0, [1.0, 0.2, 0.1, 1.0])];
    let pspec_json = serde_json::to_string(&pspec).expect("serialize particleSystem");
    let particle_layer = format!(
        r##", {{
      "id": "em1", "type": "shape", "trackId": "t1",
      "from": 0, "durationInFrames": 30,
      "shapeType": "rectangle", "fillColor": "#000000",
      "transform": {{ "x": 0, "y": 0, "width": 2, "height": 2, "rotation": 0, "opacity": 1 }},
      "transform3d": {{ "is3d": true, "position": [0, 0, 0] }},
      "metadata": {{ "particleSystem": {pspec_json} }}
    }}"##
    );
    let with_particles = render(&base_json(&particle_layer, "", ""));
    assert!(
        with_particles
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[0] > 180 && px[2] < 80),
        "3D particleSystem must render orange-red particles through ParticlePass in live FrameDrawer"
    );
}

#[test]
fn batch_with_invalid_ocio_color_management_is_rejected_without_mutating_session() {
    let initial = r##"{
  "schemaVersion": "2.1",
  "revision": 1,
  "metadata": { "width": 1280, "height": 720, "fps": 30 },
  "timeline": { "tracks": [], "items": [], "transitions": [], "keyframes": [], "compositions": [] }
}"##;
    let mut api = EngineApi::open(initial, HashMap::new()).expect("open");
    let mut bad_cm = editor_core::project::ColorManagement::aces();
    bad_cm.view = "Nonexistent View That Fails OCIO".to_owned();

    let err = api
        .apply(
            Command::Batch {
                composition_id: None,
                cross_scope: false,
                commands: vec![
                    Command::SetProjectMetadata {
                        width: Some(1920),
                        height: None,
                        fps: None,
                        background: None,
                        master_bus_db: None,
                        working_format: None,
                        color_management: None,
                    },
                    Command::SetProjectMetadata {
                        width: None,
                        height: None,
                        fps: None,
                        background: None,
                        master_bus_db: None,
                        working_format: None,
                        color_management: Some(Some(bad_cm)),
                    },
                ],
            },
            Some(1),
        )
        .expect_err("invalid OCIO color management nested inside Batch must be rejected");
    assert!(matches!(err, SessionError::Invalid { .. }));
    assert_eq!(api.revision(), 1);
    assert_eq!(api.project().width, 1280);
    assert!(api.project().color_management.is_none());
}

#[test]
fn open_with_journal_preserves_divergent_journal_and_allows_recovery() {
    let dir = std::env::temp_dir().join(format!(
        "editor-engine-divergent-journal-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let jpath = dir.join("session.journal.ndjson");

    let v1 = r##"{
  "schemaVersion": "2.1",
  "revision": 1,
  "metadata": { "width": 1280, "height": 720, "fps": 30 },
  "timeline": { "tracks": [], "items": [], "transitions": [], "keyframes": [], "compositions": [] }
}"##;
    let mut api = EngineApi::open_with_journal(v1, &jpath, HashMap::new()).expect("open v1");
    api.apply(
        Command::SetProjectMetadata {
            width: Some(1920),
            height: Some(1080),
            fps: None,
            background: None,
            master_bus_db: None,
            working_format: None,
            color_management: None,
        },
        Some(1),
    )
    .expect("unsaved local edit");
    drop(api);
    let original_journal_bytes = std::fs::read(&jpath).expect("read original journal");

    // External tool advances project.json on disk to revision 5 before restart.
    let v5 = r##"{
  "schemaVersion": "2.1",
  "revision": 5,
  "metadata": { "width": 3840, "height": 2160, "fps": 30 },
  "timeline": { "tracks": [], "items": [], "transitions": [], "keyframes": [], "compositions": [] }
}"##;
    let reopened = EngineApi::open_with_journal(v5, &jpath, HashMap::new()).expect("open v5");
    assert_eq!(reopened.revision(), 5);
    assert_eq!(reopened.project().width, 3840);
    drop(reopened);

    let expected_backup = dir.join("session.journal.conflict-r1.ndjson");
    assert!(expected_backup.exists(), "divergent backup must be written");
    assert_eq!(
        std::fs::read(&expected_backup).expect("read backup"),
        original_journal_bytes
    );

    let found = find_divergent_journal_backup(&jpath).expect("backup discoverable");
    assert_eq!(found.0, expected_backup);
    assert_eq!(found.1, 1);
    assert_eq!(found.2, 1);

    let recovered =
        EngineApi::recover_from_journal(&expected_backup, HashMap::new()).expect("recover");
    assert_eq!(recovered.project().width, 1920);
    assert_eq!(recovered.project().height, 1080);

    // A second divergent journal at the same base revision must not clobber the first backup.
    let mut api2 = EngineApi::open_with_journal(v1, &jpath, HashMap::new()).expect("open v1 #2");
    api2.apply(
        Command::SetProjectMetadata {
            width: Some(2560),
            height: Some(1440),
            fps: None,
            background: None,
            master_bus_db: None,
            working_format: None,
            color_management: None,
        },
        Some(1),
    )
    .expect("unsaved local edit #2");
    drop(api2);
    let _ = EngineApi::open_with_journal(v5, &jpath, HashMap::new()).expect("open v5 #2");
    let second_backup = dir.join("session.journal.conflict-r1-2.ndjson");
    assert!(
        second_backup.exists(),
        "second backup must get unique suffix"
    );
    let recovered2 =
        EngineApi::recover_from_journal(&second_backup, HashMap::new()).expect("recover #2");
    assert_eq!(recovered2.project().width, 2560);
    let recovered1_still =
        EngineApi::recover_from_journal(&expected_backup, HashMap::new()).expect("recover #1");
    assert_eq!(recovered1_still.project().width, 1920);

    // Truncation mid-UTF-8 multi-byte character on the final line must still preserve and recover
    // all preceding valid journal edits.
    let mut truncated = original_journal_bytes.clone();
    truncated.extend_from_slice(b"deadbeef\t{\"kind\":\"entry\",\"partial\":\"caff");
    truncated.push(0xc3); // first byte of UTF-8 'è' truncated at EOF
    std::fs::write(&jpath, &truncated).expect("write mid-utf8 truncated journal");
    let _ = EngineApi::open_with_journal(v5, &jpath, HashMap::new()).expect("open v5 #3");
    let third_backup = dir.join("session.journal.conflict-r1-3.ndjson");
    assert!(
        third_backup.exists(),
        "mid-UTF-8 truncated divergent journal must still be preserved"
    );
    let recovered3 =
        EngineApi::recover_from_journal(&third_backup, HashMap::new()).expect("recover #3");
    assert_eq!(recovered3.project().width, 1920);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn write_project_json_checked_blocks_on_project_lock_and_rejects_stale_revision() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("editor-engine-checked-fallback-{nanos}"));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let dest = dir.join("project.json");
    let make_doc = |rev: u64, name: &str| {
        format!(
            r##"{{"schemaVersion":"2.1","revision":{rev},"id":"p-fallback","name":"{name}","metadata":{{"width":1280,"height":720,"fps":30}},"timeline":{{"tracks":[],"items":[],"transitions":[],"keyframes":[],"compositions":[]}}}}"##
        )
    };
    std::fs::write(&dest, make_doc(1, "Initial")).expect("write rev 1");

    let lock = acquire_project_lock(&dest).expect("acquire project lock");
    let finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let finished_clone = finished.clone();
    let dest_clone = dest.clone();
    let stale_payload = make_doc(1, "Stale Local Fallback");

    let handle = std::thread::spawn(move || {
        let result = write_project_json_checked(&dest_clone, &stale_payload, Some(1));
        finished_clone.store(true, std::sync::atomic::Ordering::SeqCst);
        result
    });

    std::thread::sleep(std::time::Duration::from_millis(60));
    assert!(
        !finished.load(std::sync::atomic::Ordering::SeqCst),
        "fallback checked write must block while project.json.lock is held"
    );

    atomic_write(&dest, make_doc(2, "External CLI Rev 2").as_bytes()).expect("write rev 2");
    drop(lock);

    let err = handle
        .join()
        .expect("worker thread join")
        .expect_err("stale fallback write must fail with revision conflict");
    assert!(
        err.contains("revision conflict: expected 1, found 2"),
        "unexpected error: {err}"
    );
    assert!(err.contains("\"code\":\"revisionConflict\""));

    let after_conflict = read_saved(&dest);
    assert_eq!(after_conflict.revision, 2);
    assert_eq!(after_conflict.name.as_deref(), Some("External CLI Rev 2"));

    let next_rev = write_project_json_checked(&dest, &make_doc(3, "Confirmed Rev 3"), Some(2))
        .expect("matching expected revision succeeds");
    assert_eq!(next_rev, 3);
    let after_ok = read_saved(&dest);
    assert_eq!(after_ok.revision, 3);
    assert_eq!(after_ok.name.as_deref(), Some("Confirmed Rev 3"));

    let _ = std::fs::remove_dir_all(&dir);
}
