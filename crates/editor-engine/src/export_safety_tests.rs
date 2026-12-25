use super::*;

#[test]
fn reserve_unique_queue_output_path_avoids_taken_and_existing_files() {
    let dir = std::env::temp_dir().join(format!(
        "editor-export-safety-unique-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let base = dir.join("clip.mp4");
    std::fs::write(&base, b"existing").unwrap();

    let p1 = reserve_unique_queue_output_path(&base, &[], false);
    assert_eq!(p1, dir.join("clip-2.mp4"));

    let p2 = reserve_unique_queue_output_path(&base, std::slice::from_ref(&p1), false);
    assert_eq!(p2, dir.join("clip-3.mp4"));

    let seq_base = dir.join("frames");
    let s1 = reserve_unique_queue_output_path(&seq_base, &[], true);
    assert_eq!(s1, seq_base);
    let s2 = reserve_unique_queue_output_path(&seq_base, std::slice::from_ref(&s1), true);
    assert_eq!(s2, dir.join("frames-2"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ensure_destination_not_input_source_refuses_direct_and_symlink_match() {
    let dir = std::env::temp_dir().join(format!("editor-export-safety-src-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("input.mp4");
    std::fs::write(&src, b"source-bytes").unwrap();
    let doc = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 64, "height": 64, "fps": 30 },
        "media": { "m1": src.to_string_lossy() },
        "timeline": { "tracks": [], "items": [] }
    })
    .to_string();
    let project = RenderProject::parse(&doc).unwrap();
    let mut files = HashMap::new();
    files.insert("m1".to_string(), src.clone());

    let err = ensure_destination_not_input_source(&src, &project, &files, false, "mp4", None)
        .unwrap_err();
    assert!(err.contains("refusing to overwrite input source"));

    let alt = dir.join(".").join("input.mp4");
    assert!(
        ensure_destination_not_input_source(&alt, &project, &files, false, "mp4", None).is_err()
    );

    #[cfg(unix)]
    {
        let link = dir.join("alias.mp4");
        std::os::unix::fs::symlink(&src, &link).unwrap();
        assert!(
            ensure_destination_not_input_source(&link, &project, &files, false, "mp4", None)
                .is_err()
        );
    }

    let safe = dir.join("output.mp4");
    assert!(
        ensure_destination_not_input_source(&safe, &project, &files, false, "mp4", None).is_ok()
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn render_queue_reserves_unique_paths_and_refuses_source_overwrite() {
    use crate::render_queue::{ExecutedJobOutput, RenderJobExecutor, RenderQueue};
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    struct NoopExec;
    impl RenderJobExecutor for NoopExec {
        fn execute(
            &self,
            spec: &RenderQueueJobSpec,
            _cancel: &AtomicBool,
            _on_progress: &mut dyn FnMut(crate::export::ExportProgress),
        ) -> Result<ExecutedJobOutput, String> {
            Ok(ExecutedJobOutput {
                path: spec.out_path.clone(),
                frames: 1,
                bytes: 1,
                elapsed_ms: 1,
            })
        }
    }

    let dir = std::env::temp_dir().join(format!("editor-export-safety-rq-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = dir.join("queue.json");
    let src = dir.join("source.mp4");
    std::fs::write(&src, b"source").unwrap();
    let target = dir.join("export.mp4");

    let queue = RenderQueue::open_with_executor(&store, Arc::new(NoopExec), false).unwrap();
    let make_spec = |out: PathBuf, media: HashMap<String, PathBuf>| RenderQueueJobSpec {
        name: "Job".into(),
        project_id: Some("p".into()),
        project_fps: None,
        project_json: "{}".into(),
        media_files: media,
        out_path: out,
        codec: "h264".into(),
        audio_codec: "aac".into(),
        alpha_mode: "none".into(),
        hdr: None,
        width: Some(64),
        height: Some(64),
        bits_per_pixel: 0.25,
        bit_rate: None,
        audio_bit_rate: 192_000,
        from_frame: Some(0),
        to_frame: Some(2),
        overwrite: true,
        no_edit_list: false,
    };

    let j1 = queue
        .enqueue(make_spec(target.clone(), HashMap::new()))
        .unwrap();
    let j2 = queue
        .enqueue(make_spec(target.clone(), HashMap::new()))
        .unwrap();
    let j3 = queue
        .enqueue(make_spec(target.clone(), HashMap::new()))
        .unwrap();
    assert_eq!(j1.spec.out_path, dir.join("export.mp4"));
    assert_eq!(j2.spec.out_path, dir.join("export-2.mp4"));
    assert_eq!(j3.spec.out_path, dir.join("export-3.mp4"));

    let mut media = HashMap::new();
    media.insert("m1".into(), src.clone());
    let refused = queue.enqueue(make_spec(src.clone(), media)).unwrap_err();
    assert!(refused.contains("refusing to overwrite input source"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn strict_audio_mixer_propagates_missing_and_corrupt_files_but_allows_video_without_audio() {
    use crate::audio_mixer::AudioMixer;
    use std::sync::Arc;

    let dir =
        std::env::temp_dir().join(format!("editor-export-safety-audio-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let missing = dir.join("missing.wav");
    let corrupt = dir.join("corrupt.wav");
    std::fs::write(&corrupt, b"not a real audio file at all").unwrap();

    let doc = |path: &Path| {
        serde_json::json!({
            "schemaVersion": "2.1",
            "id": "p",
            "name": "p",
            "metadata": { "width": 64, "height": 64, "fps": 30 },
            "media": { "a1": path.to_string_lossy() },
            "timeline": {
                "tracks": [{ "id": "t1", "name": "A1", "kind": "audio", "order": 0, "visible": true, "muted": false, "solo": false }],
                "items": [{ "id": "clip-audio", "type": "audio", "trackId": "t1", "mediaId": "a1", "from": 0, "durationInFrames": 30, "sourceStart": 0, "sourceEnd": 30, "volume": 0 }]
            }
        })
        .to_string()
    };

    let project = RenderProject::parse(&doc(&missing)).unwrap();
    let plan = Arc::new(project.audio().unwrap());
    let mut files = HashMap::new();
    files.insert("a1".to_string(), missing.clone());

    let mut preview = AudioMixer::new(Arc::clone(&plan), files.clone());
    let mut buf = vec![0.0_f32; 512 * 2];
    preview.mix_block(0, &mut buf, 1.0, false);
    assert!(preview.take_error().is_none());

    let mut strict = AudioMixer::new(Arc::clone(&plan), files);
    strict.set_strict_errors(true);
    strict.mix_block(0, &mut buf, 1.0, false);
    let err = strict
        .take_error()
        .expect("strict mixer must report missing audio file");
    assert!(err.contains("clip-audio"));

    let corrupt_proj = RenderProject::parse(&doc(&corrupt)).unwrap();
    let corrupt_plan = Arc::new(corrupt_proj.audio().unwrap());
    let mut corrupt_files = HashMap::new();
    corrupt_files.insert("a1".to_string(), corrupt.clone());
    let mut strict_corrupt = AudioMixer::new(corrupt_plan, corrupt_files);
    strict_corrupt.set_strict_errors(true);
    strict_corrupt.mix_block(0, &mut buf, 1.0, false);
    let corrupt_err = strict_corrupt
        .take_error()
        .expect("strict mixer must report corrupt audio file");
    assert!(corrupt_err.contains("clip-audio"));

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    if fixture.is_file() {
        let silent_video_doc = serde_json::json!({
            "schemaVersion": "2.1",
            "id": "p",
            "name": "p",
            "metadata": { "width": 64, "height": 64, "fps": 30 },
            "media": { "v1": fixture.to_string_lossy() },
            "timeline": {
                "tracks": [{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false }],
                "items": [{ "id": "clip-silent", "type": "video", "trackId": "t1", "mediaId": "v1", "from": 0, "durationInFrames": 15, "sourceStart": 0, "sourceEnd": 15, "sourceFps": 30 }]
            }
        })
        .to_string();
        let silent_proj = RenderProject::parse(&silent_video_doc).unwrap();
        let silent_plan = Arc::new(silent_proj.audio().unwrap());
        let mut silent_files = HashMap::new();
        silent_files.insert("v1".to_string(), fixture);
        let mut strict_silent = AudioMixer::new(silent_plan, silent_files);
        strict_silent.set_strict_errors(true);
        strict_silent.mix_block(0, &mut buf, 1.0, false);
        assert!(
            strict_silent.take_error().is_none(),
            "genuine video-only file without audio stream must not fail strict audio mix"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn strict_export_guards_providers_shadow_pieces_audio_and_preserves_existing_master() {
    use crate::export::{
        ExportAudioCodec, ExportCodec, ExportOptions, export_project_with_alpha_hooks,
    };
    use editor_gpu::device::Gpu;
    use std::sync::atomic::AtomicBool;

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    if !fixture.is_file() {
        return;
    }
    let Ok(gpu) = Gpu::new(true) else {
        return;
    };

    let dir = std::env::temp_dir().join(format!("editor-export-safety-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let master = dir.join("master.mp4");
    std::fs::write(&master, b"previous-good-master").unwrap();

    let opts = ExportOptions {
        codec: ExportCodec::Av1,
        audio_codec: ExportAudioCodec::None,
        bits_per_pixel: 0.2,
        bit_rate: Some(400_000),
        audio_bit_rate: 128_000,
        size: Some((64, 64)),
        hdr: None,
        no_edit_list: false,
    };
    let cancel = AtomicBool::new(false);
    let hooks = ExportHooks::default();

    let stab_doc = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 64, "height": 64, "fps": 30 },
        "media": { "v1": fixture.to_string_lossy() },
        "timeline": {
            "tracks": [{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false }],
            "items": [{
                "id": "clip-stab", "type": "video", "trackId": "t1", "mediaId": "v1",
                "from": 0, "durationInFrames": 4, "sourceStart": 0, "sourceEnd": 4, "sourceFps": 30,
                "stabilization": { "enabled": true, "method": "Default", "fov": 1.0 }
            }]
        }
    })
    .to_string();
    let stab_proj = RenderProject::parse(&stab_doc).unwrap();
    let mut files = HashMap::new();
    files.insert("v1".to_string(), fixture.clone());
    let err = export_project_with_alpha_hooks(
        &gpu,
        &stab_proj,
        files.clone(),
        0..2,
        &master,
        &opts,
        editor_types::AlphaMode::None,
        &hooks,
        &cancel,
        |_| {},
    )
    .unwrap_err();
    assert!(err.contains("clip-stab") && err.contains("stabilization"));
    assert_eq!(std::fs::read(&master).unwrap(), b"previous-good-master");

    let color_doc = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 64, "height": 64, "fps": 30 },
        "media": { "v1": fixture.to_string_lossy() },
        "timeline": {
            "tracks": [{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false }],
            "items": [{
                "id": "clip-color", "type": "video", "trackId": "t1", "mediaId": "v1",
                "from": 0, "durationInFrames": 4, "sourceStart": 0, "sourceEnd": 4, "sourceFps": 30,
                "inputColor": "custom-log-unregistered"
            }]
        }
    })
    .to_string();
    let color_proj = RenderProject::parse(&color_doc).unwrap();
    let err = export_project_with_alpha_hooks(
        &gpu,
        &color_proj,
        files.clone(),
        0..2,
        &master,
        &opts,
        editor_types::AlphaMode::None,
        &hooks,
        &cancel,
        |_| {},
    )
    .unwrap_err();
    assert!(err.contains("custom-log-unregistered"));
    assert_eq!(std::fs::read(&master).unwrap(), b"previous-good-master");

    let shadow_doc = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 64, "height": 64, "fps": 30 },
        "media": { "v1": fixture.to_string_lossy() },
        "timeline": {
            "tracks": [{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false }],
            "items": [{
                "id": "clip-shadow", "type": "video", "trackId": "t1", "mediaId": "v1",
                "from": 0, "durationInFrames": 4, "sourceStart": 0, "sourceEnd": 4, "sourceFps": 30,
                "shadowRemoval": {
                    "pieces": [{ "jobId": "job-missing", "startFrame": 0, "frames": 4, "path": "shadow/missing-clean.mp4" }],
                    "ranges": [{ "jobId": "job-missing", "startFrame": 0, "endFrame": 4 }]
                }
            }]
        }
    })
    .to_string();
    let shadow_proj = RenderProject::parse(&shadow_doc).unwrap();
    let err = export_project_with_alpha_hooks(
        &gpu,
        &shadow_proj,
        files.clone(),
        0..2,
        &master,
        &opts,
        editor_types::AlphaMode::None,
        &hooks,
        &cancel,
        |_| {},
    )
    .unwrap_err();
    assert!(err.contains("clip-shadow") && err.contains("missing-clean.mp4"));
    assert_eq!(std::fs::read(&master).unwrap(), b"previous-good-master");

    let preview_api = crate::api::EngineApi::open(&shadow_doc, files.clone()).unwrap();
    assert!(preview_api.render_frame_rgba(&gpu, 0, false).is_ok());
    let stab_api = crate::api::EngineApi::open(&stab_doc, files.clone()).unwrap();
    assert!(stab_api.render_frame_rgba(&gpu, 0, false).is_ok());

    let missing_wav = dir.join("gone.wav");
    let audio_doc = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 64, "height": 64, "fps": 30 },
        "media": { "v1": fixture.to_string_lossy(), "a1": missing_wav.to_string_lossy() },
        "timeline": {
            "tracks": [
                { "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false },
                { "id": "t2", "name": "A1", "kind": "audio", "order": 1, "visible": true, "muted": false, "solo": false }
            ],
            "items": [
                { "id": "clip-v", "type": "video", "trackId": "t1", "mediaId": "v1", "from": 0, "durationInFrames": 4, "sourceStart": 0, "sourceEnd": 4, "sourceFps": 30 },
                { "id": "clip-a", "type": "audio", "trackId": "t2", "mediaId": "a1", "from": 0, "durationInFrames": 4, "sourceStart": 0, "sourceEnd": 4 }
            ]
        }
    })
    .to_string();
    let audio_proj = RenderProject::parse(&audio_doc).unwrap();
    let mut audio_files = files.clone();
    audio_files.insert("a1".to_string(), missing_wav);
    let audio_opts = ExportOptions {
        audio_codec: ExportAudioCodec::Aac,
        ..opts.clone()
    };
    let err = export_project_with_alpha_hooks(
        &gpu,
        &audio_proj,
        audio_files,
        0..2,
        &master,
        &audio_opts,
        editor_types::AlphaMode::None,
        &hooks,
        &cancel,
        |_| {},
    )
    .unwrap_err();
    assert!(err.contains("clip-a"));
    assert_eq!(std::fs::read(&master).unwrap(), b"previous-good-master");

    let clean_doc = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 64, "height": 64, "fps": 30 },
        "media": { "v1": fixture.to_string_lossy() },
        "timeline": {
            "tracks": [{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false }],
            "items": [{
                "id": "clip-clean", "type": "video", "trackId": "t1", "mediaId": "v1",
                "from": 0, "durationInFrames": 4, "sourceStart": 0, "sourceEnd": 4, "sourceFps": 30,
                "inputColor": "rec709",
                "stabilization": { "enabled": false, "method": "Default", "fov": 1.0 }
            }]
        }
    })
    .to_string();
    let clean_proj = RenderProject::parse(&clean_doc).unwrap();
    let src_err = export_project_with_alpha_hooks(
        &gpu,
        &clean_proj,
        files.clone(),
        0..2,
        &fixture,
        &opts,
        editor_types::AlphaMode::None,
        &hooks,
        &cancel,
        |_| {},
    )
    .unwrap_err();
    assert!(src_err.contains("refusing to overwrite input source"));

    let cancel_mid = AtomicBool::new(false);
    let cancel_err = export_project_with_alpha_hooks(
        &gpu,
        &clean_proj,
        files.clone(),
        0..3,
        &master,
        &opts,
        editor_types::AlphaMode::None,
        &hooks,
        &cancel_mid,
        |p| {
            if p.done_frames >= 1 {
                cancel_mid.store(true, std::sync::atomic::Ordering::Release);
            }
        },
    )
    .unwrap_err();
    assert!(cancel_err.contains("cancelled"));
    assert_eq!(std::fs::read(&master).unwrap(), b"previous-good-master");

    let summary = export_project_with_alpha_hooks(
        &gpu,
        &clean_proj,
        files,
        0..2,
        &master,
        &opts,
        editor_types::AlphaMode::None,
        &hooks,
        &cancel,
        |_| {},
    )
    .unwrap();
    assert_eq!(summary.path, master);
    assert!(summary.bytes > 0);
    assert_ne!(std::fs::read(&master).unwrap(), b"previous-good-master");
    let left_tmps: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".export-tmp-"))
        .collect();
    assert!(left_tmps.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn png_sequence_export_refuses_to_overwrite_input_source_at_later_frame() {
    use crate::export::{
        ExportAudioCodec, ExportCodec, ExportOptions, export_project_with_alpha_hooks,
    };
    use editor_gpu::device::Gpu;
    use std::sync::atomic::AtomicBool;

    let Ok(gpu) = Gpu::new(true) else {
        return;
    };

    let dir = std::env::temp_dir().join(format!(
        "editor-export-safety-seq-overwrite-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let seq_dir = dir.join("seq");
    std::fs::create_dir_all(&seq_dir).unwrap();

    let src_frame3 = seq_dir.join("shot_000003.png");
    let mut png_bytes = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png_bytes, 2, 2);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(&[255u8; 16]).unwrap();
    }
    std::fs::write(&src_frame3, &png_bytes).unwrap();

    let doc = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 64, "height": 64, "fps": 30 },
        "media": { "img1": src_frame3.to_string_lossy() },
        "timeline": {
            "tracks": [{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false }],
            "items": [{
                "id": "clip-img", "type": "image", "trackId": "t1", "mediaId": "img1",
                "from": 0, "durationInFrames": 6
            }]
        }
    })
    .to_string();
    let project = RenderProject::parse(&doc).unwrap();
    let mut files = HashMap::new();
    files.insert("img1".to_string(), src_frame3.clone());

    let out = seq_dir.join("shot.png");
    assert!(
        ensure_destination_not_input_source(&out, &project, &files, true, "png", Some(2)).is_ok()
    );
    assert!(
        ensure_destination_not_input_source(&out, &project, &files, true, "png", Some(6)).is_err()
    );

    #[cfg(unix)]
    {
        let ext_src = dir.join("external.png");
        std::fs::write(&ext_src, &png_bytes).unwrap();
        let sym_frame2 = seq_dir.join("shot_000002.png");
        std::os::unix::fs::symlink(&ext_src, &sym_frame2).unwrap();
        let mut sym_files = HashMap::new();
        sym_files.insert("img1".to_string(), ext_src);
        let sym_doc = serde_json::json!({
            "schemaVersion": "2.1",
            "id": "p",
            "name": "p",
            "metadata": { "width": 64, "height": 64, "fps": 30 },
            "media": {},
            "timeline": { "tracks": [], "items": [] }
        })
        .to_string();
        let sym_proj = RenderProject::parse(&sym_doc).unwrap();
        assert!(
            ensure_destination_not_input_source(&out, &sym_proj, &sym_files, true, "png", Some(6))
                .is_err()
        );
    }

    let opts = ExportOptions {
        codec: ExportCodec::PngSequence8,
        audio_codec: ExportAudioCodec::None,
        bits_per_pixel: 0.2,
        bit_rate: None,
        audio_bit_rate: 128_000,
        size: Some((64, 64)),
        hdr: None,
        no_edit_list: false,
    };
    let cancel = AtomicBool::new(false);
    let hooks = ExportHooks::default();
    let err = export_project_with_alpha_hooks(
        &gpu,
        &project,
        files,
        0..6,
        &out,
        &opts,
        editor_types::AlphaMode::Straight,
        &hooks,
        &cancel,
        |_| {},
    )
    .unwrap_err();
    assert!(err.contains("refusing to overwrite input source"));
    assert_eq!(std::fs::read(&src_frame3).unwrap(), png_bytes);
    assert!(!seq_dir.join("shot_000000.png").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn motion_blur_strict_export_fails_on_unreadable_shadow_piece_while_preview_succeeds() {
    use crate::export::{
        ExportAudioCodec, ExportCodec, ExportOptions, export_project_with_alpha_hooks,
    };
    use editor_gpu::device::Gpu;
    use std::sync::atomic::AtomicBool;

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    if !fixture.is_file() {
        return;
    }
    let Ok(gpu) = Gpu::new(true) else {
        return;
    };

    let dir = std::env::temp_dir().join(format!(
        "editor-export-safety-mb-shadow-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let shadow_dir = dir.join("shadow");
    std::fs::create_dir_all(&shadow_dir).unwrap();
    let corrupt_piece = shadow_dir.join("corrupt-mb.mp4");
    std::fs::write(&corrupt_piece, b"not-a-valid-mp4-stream-at-all").unwrap();
    let master = dir.join("master.mp4");
    std::fs::write(&master, b"previous-good-master").unwrap();

    let mb_doc = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 64, "height": 64, "fps": 30 },
        "media": { "v1": fixture.to_string_lossy() },
        "timeline": {
            "tracks": [{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false }],
            "items": [{
                "id": "clip-mb-shadow", "type": "video", "trackId": "t1", "mediaId": "v1",
                "from": 0, "durationInFrames": 6, "sourceStart": 0, "sourceEnd": 6, "sourceFps": 30,
                "motionBlur": { "enabled": true, "shutterDegrees": 180, "samples": 4 },
                "shadowRemoval": {
                    "pieces": [{ "jobId": "job-corrupt", "startFrame": 0, "frames": 6, "path": "shadow/corrupt-mb.mp4" }],
                    "ranges": [{ "jobId": "job-corrupt", "startFrame": 0, "endFrame": 6 }]
                }
            }]
        }
    })
    .to_string();
    let project = RenderProject::parse(&mb_doc).unwrap();
    let mut files = HashMap::new();
    files.insert("v1".to_string(), fixture);
    files.insert("shadow/corrupt-mb.mp4".to_string(), corrupt_piece);

    let preview_api = crate::api::EngineApi::open(&mb_doc, files.clone()).unwrap();
    assert!(preview_api.render_frame_rgba(&gpu, 1, false).is_ok());

    let opts = ExportOptions {
        codec: ExportCodec::Av1,
        audio_codec: ExportAudioCodec::None,
        bits_per_pixel: 0.2,
        bit_rate: Some(400_000),
        audio_bit_rate: 128_000,
        size: Some((64, 64)),
        hdr: None,
        no_edit_list: false,
    };
    let cancel = AtomicBool::new(false);
    let hooks = ExportHooks::default();
    let err = export_project_with_alpha_hooks(
        &gpu,
        &project,
        files,
        0..3,
        &master,
        &opts,
        editor_types::AlphaMode::None,
        &hooks,
        &cancel,
        |_| {},
    )
    .unwrap_err();
    assert!(err.contains("clip-mb-shadow") && err.contains("shadow"));
    assert_eq!(std::fs::read(&master).unwrap(), b"previous-good-master");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn validate_strict_export_skips_disabled_track_matte_and_short_circuits_alpha_matted_inputs() {
    let hooks = ExportHooks::default();
    let files = HashMap::new();

    // 1. AlphaInverted mode with a disabled matte that has missing stabilization, unregistered
    //    inputColor, and missing shadow piece: the disabled matte is never drawn, so strict
    //    preflight succeeds.
    let inverted_doc = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "p-matte-inv",
        "name": "Disabled Matte Inverted",
        "metadata": { "width": 64, "height": 64, "fps": 30 },
        "media": { "v-matte": "matte.mp4" },
        "timeline": {
            "tracks": [
                { "id": "t-matte", "name": "Matte", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false },
                { "id": "t-fill", "name": "Fill", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false }
            ],
            "items": [
                {
                    "id": "matte-clip", "type": "video", "trackId": "t-matte", "mediaId": "v-matte",
                    "from": 0, "durationInFrames": 10, "sourceStart": 0, "sourceEnd": 10, "sourceFps": 30,
                    "enabled": false,
                    "inputColor": "unregistered-log",
                    "stabilization": { "enabled": true, "method": "Default", "fov": 1.0 },
                    "shadowRemoval": {
                        "pieces": [{ "jobId": "j-miss", "startFrame": 0, "frames": 10, "path": "shadow/missing.mp4" }],
                        "ranges": [{ "jobId": "j-miss", "startFrame": 0, "endFrame": 10 }]
                    }
                },
                {
                    "id": "fill-shape", "type": "shape", "trackId": "t-fill",
                    "shapeType": "rectangle", "fillColor": "#ffffff",
                    "from": 0, "durationInFrames": 10,
                    "trackMatte": { "layerId": "matte-clip", "mode": "alphaInverted" }
                }
            ]
        }
    })
    .to_string();
    let inverted_proj = RenderProject::parse(&inverted_doc).unwrap();
    validate_strict_export(&inverted_proj, 0..5, &files, &hooks)
        .expect("disabled matte must not block strict export");

    // 2. Alpha mode with a disabled matte AND a cross-layer effect on the matted layer pointing
    //    at a broken video source: because the matte is disabled, Alpha matte clips the layer to
    //    nothing and returns early without requiring the cross-layer effect input.
    let alpha_doc = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "p-matte-alpha",
        "name": "Disabled Matte Alpha",
        "metadata": { "width": 64, "height": 64, "fps": 30 },
        "media": { "v-matte": "matte.mp4", "v-disp": "disp.mp4" },
        "timeline": {
            "tracks": [
                { "id": "t-matte", "name": "Matte", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false },
                { "id": "t-fill", "name": "Fill", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false },
                { "id": "t-ref", "name": "Ref", "kind": "video", "order": 2, "visible": false, "muted": false, "solo": false }
            ],
            "items": [
                {
                    "id": "matte-clip", "type": "video", "trackId": "t-matte", "mediaId": "v-matte",
                    "from": 0, "durationInFrames": 10, "sourceStart": 0, "sourceEnd": 10, "sourceFps": 30,
                    "enabled": false,
                    "stabilization": { "enabled": true, "method": "Default", "fov": 1.0 }
                },
                {
                    "id": "fill-shape", "type": "shape", "trackId": "t-fill",
                    "shapeType": "rectangle", "fillColor": "#ffffff",
                    "from": 0, "durationInFrames": 10,
                    "trackMatte": { "layerId": "matte-clip", "mode": "alpha" },
                    "effects": [{
                        "id": "fx-disp", "enabled": true,
                        "effect": {
                            "type": "gpu-effect", "gpuEffectType": "gpu-displacement-map",
                            "params": { "layer": "disp-src", "maxHorizontal": 10, "maxVertical": 10 }
                        }
                    }]
                },
                {
                    "id": "disp-src", "type": "video", "trackId": "t-ref", "mediaId": "v-disp",
                    "from": 0, "durationInFrames": 10, "sourceStart": 0, "sourceEnd": 10, "sourceFps": 30,
                    "inputColor": "unregistered-log"
                }
            ]
        }
    })
    .to_string();
    let alpha_proj = RenderProject::parse(&alpha_doc).unwrap();
    validate_strict_export(&alpha_proj, 0..5, &files, &hooks)
        .expect("Alpha matte disabled must short-circuit cross-layer effect inputs");

    // Control: enabling the matte must fail strict export on the matte's missing stabilization.
    let enabled_alpha_doc = alpha_doc.replace("\"enabled\":false", "\"enabled\":true");
    let enabled_alpha_proj = RenderProject::parse(&enabled_alpha_doc).unwrap();
    let err = validate_strict_export(&enabled_alpha_proj, 0..5, &files, &hooks)
        .expect_err("enabled matte with missing stabilization must fail strict export");
    assert!(err.contains("matte-clip"));
}
