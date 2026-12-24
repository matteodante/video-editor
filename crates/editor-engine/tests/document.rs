#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::commands::Command;
use editor_core::session::Session;
use editor_engine::api::EngineApi;
use editor_engine::playback::{Delivered, Playback, ProjectSetup};
use editor_engine::schedule::Request;
use editor_gpu::device::Gpu;
use editor_gpu::viewport::{FramePresenter, PresentError, Target};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);
const TRACKS: usize = 20;
const CLIPS: usize = 500;

fn item(i: usize, x: i64) -> String {
    let track = i % TRACKS;
    let from = (i / TRACKS) * 30;
    format!(
        r#"{{"id": "c{i}", "trackId": "t{track}", "from": {from}, "durationInFrames": 30, "type": "video", "mediaId": "m",
          "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
          "transform": {{"x": {x}, "y": {y}, "width": 128, "height": 72, "rotation": 0, "opacity": 0.9}}}}"#,
        y = track as i64 * 3 - 30
    )
}

fn project() -> String {
    let tracks: Vec<String> = (0..TRACKS)
        .map(|t| format!(r#"{{"id": "t{t}", "kind": "video", "visible": true, "solo": false, "order": {t}, "items": []}}"#))
        .collect();
    let items: Vec<String> = (0..CLIPS)
        .map(|i| item(i, (i % 7) as i64 * 4 - 12))
        .collect();
    format!(
        r##"{{"schemaVersion": "2.1", "id": "p", "name": "p",
          "metadata": {{"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"}},
          "timeline": {{"tracks": [{}], "items": [{}], "transitions": [], "keyframes": [], "compositions": []}}}}"##,
        tracks.join(","),
        items.join(",")
    )
}

struct Slots {
    targets: Vec<(wgpu::Texture, u64, bool)>,
}

impl Slots {
    fn new(gpu: &Gpu) -> Self {
        let targets = (0..3)
            .map(|_| {
                let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("slot"),
                    size: wgpu::Extent3d {
                        width: 256,
                        height: 144,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                });
                (t, 0, false)
            })
            .collect();
        Self { targets }
    }
}

impl FramePresenter for Slots {
    type Delivery = (usize, u64);

    fn format(&self) -> wgpu::TextureFormat {
        wgpu::TextureFormat::Rgba8Unorm
    }

    fn size(&self) -> (u32, u32) {
        (256, 144)
    }

    fn acquire(&mut self) -> Option<Target> {
        let slot = self.targets.iter().position(|t| !t.2)?;
        let t = &mut self.targets[slot];
        t.1 += 1;
        t.2 = true;
        Some(Target {
            slot,
            generation: t.1,
            texture: t.0.clone(),
        })
    }

    fn deliver(
        &mut self,
        _device: &wgpu::Device,
        slot: usize,
        _after: wgpu::SubmissionIndex,
    ) -> Result<(usize, u64), PresentError> {
        Ok((slot, self.targets[slot].1))
    }

    fn release(&mut self, slot: usize, generation: u64) -> Result<(), PresentError> {
        let t = &mut self.targets[slot];
        if t.1 != generation || !t.2 {
            return Err(PresentError(format!(
                "slot {slot} round {generation} not out"
            )));
        }
        t.2 = false;
        Ok(())
    }

    fn cancel(&mut self, slot: usize) -> Result<(), PresentError> {
        self.targets[slot].2 = false;
        Ok(())
    }

    fn held(&self) -> usize {
        self.targets.iter().filter(|t| t.2).count()
    }
}

#[test]
fn an_edit_reaches_the_picture_within_a_frame_on_a_large_project() {
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let files = HashMap::from([("m".to_string(), clip)]);
    let gpu = Gpu::new(false).expect("the GPU");
    let slots = Slots::new(&gpu);
    let mut doc = Session::from_json(&project(), 1).expect("the project");
    assert_eq!(doc.project().layers().len(), CLIPS);
    let (tx, frames) = mpsc::channel::<Delivered<(usize, u64)>>();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project: doc.project().clone(),
            files: files.clone(),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
            disk_cache: None,
        },
        slots,
        move |frame| {
            let _ = tx.send(frame);
        },
    )
    .expect("the playback");
    const AT: usize = 310;
    playback.request(Request::Seek(AT)).expect("seek");
    let f = frames.recv_timeout(WAIT).expect("the still");
    playback.release(f.frame.0, f.frame.1);
    let mut times = Vec::new();
    let mut applied = Vec::new();
    for revision in 2..42u64 {
        let started = Instant::now();
        let patches = format!("[{}]", item(200, revision as i64));
        doc.apply(
            Command::PatchItems {
                composition_id: None,
                patches_json: patches,
                repair_transitions: false,
            },
            None,
        )
        .expect("the patch");
        let project = doc.project().clone();
        applied.push(started.elapsed().as_secs_f64() * 1000.0);
        playback
            .update(revision, project, HashMap::new())
            .expect("the update");
        playback
            .request(Request::Seek(AT))
            .expect("the still again");
        let f = loop {
            let f = frames
                .recv_timeout(WAIT)
                .unwrap_or_else(|_| panic!("no frame: {:?}", playback.failure()));
            playback.release(f.frame.0, f.frame.1);
            if f.revision == revision {
                break f;
            }
        };
        assert_eq!(f.n, AT);
        times.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    eprintln!("each edit in order (ms): {times:.1?}; the patch applied and read: {applied:.2?}");
    times.sort_by(f64::total_cmp);
    let p50 = times[times.len() / 2];
    let p95 = times[times.len() * 95 / 100];
    eprintln!(
        "an edit to its frame on {CLIPS} clips: p50 {p50:.2} ms, p95 {p95:.2} ms, max {:.2} ms",
        times[times.len() - 1]
    );
    let mut firsts = Vec::new();
    let mut revision = 42u64;
    for _burst in 0..4 {
        std::thread::sleep(Duration::from_millis(300));
        for k in 0..8 {
            let started = Instant::now();
            let patches = format!("[{}]", item(200, revision as i64));
            doc.apply(
                Command::PatchItems {
                    composition_id: None,
                    patches_json: patches,
                    repair_transitions: false,
                },
                None,
            )
            .expect("the patch");
            let project = doc.project().clone();
            playback
                .update(revision, project, HashMap::new())
                .expect("the update");
            playback
                .request(Request::Seek(AT))
                .expect("the still again");
            loop {
                let f = frames
                    .recv_timeout(WAIT)
                    .unwrap_or_else(|_| panic!("no frame: {:?}", playback.failure()));
                playback.release(f.frame.0, f.frame.1);
                if f.revision == revision {
                    break;
                }
            }
            if k == 0 {
                firsts.push(started.elapsed().as_secs_f64() * 1000.0);
            }
            revision += 1;
            std::thread::sleep(Duration::from_millis(8));
        }
    }
    eprintln!("the first edit after 300 ms of nothing (ms): {firsts:.2?}");
    assert_eq!(playback.failure(), None);
    if !cfg!(debug_assertions) {
        let worst = firsts.iter().copied().fold(0.0, f64::max);
        assert!(worst < 16.0, "the first edit after a pause: {worst:.2} ms");
    }
    if !cfg!(debug_assertions) {
        assert!(p95 < 16.0, "an edit to its frame: p95 {p95:.2} ms");
    }
}

#[test]
fn a_redraw_draws_the_paused_frame_from_the_new_document() {
    let gpu = Gpu::new(false).expect("the GPU");
    let slots = Slots::new(&gpu);
    let json = r##"{
        "schemaVersion": "2.1",
        "metadata": { "width": 256, "height": 144, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{
                "id": "s0", "trackId": "t0", "from": 0, "durationInFrames": 30,
                "type": "shape", "shapeType": "rectangle", "fillColor": "#33aa55"
            }]
        }
    }"##;
    let doc = Session::from_json(json, 1).expect("the project");
    let (tx, frames) = mpsc::channel::<Delivered<(usize, u64)>>();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project: doc.project().clone(),
            files: HashMap::new(),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
            disk_cache: None,
        },
        slots,
        move |frame| {
            let _ = tx.send(frame);
        },
    )
    .expect("the playback");
    // Nothing is on the screen yet, so there is nothing to draw again.
    playback.redraw().expect("redraw");
    playback.request(Request::Seek(12)).expect("seek");
    let still = frames.recv_timeout(WAIT).expect("the still");
    playback.release(still.frame.0, still.frame.1);
    assert_eq!(still.n, 12);

    let moved = doc
        .preview(&Command::PatchItems {
            composition_id: None,
            patches_json: r##"[{"id": "s0", "fillColor": "#aa3355"}]"##.into(),
            repair_transitions: false,
        })
        .expect("the preview");
    playback.update(2, moved, HashMap::new()).expect("update");
    playback.redraw().expect("redraw");
    let again = frames.recv_timeout(WAIT).expect("the frame again");
    playback.release(again.frame.0, again.frame.1);
    assert_eq!((again.n, again.revision), (12, 2));
    assert_eq!(again.request, still.request);
}

#[test]
fn document_update_syncs_scheduler_frames_and_toggles_audio_output() {
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let gpu = Gpu::new(false).expect("the GPU");
    let slots = Slots::new(&gpu);

    let short_json = r##"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 256, "height": 144, "fps": 59.94005994005994, "backgroundColor": "#000000" },
        "timeline": {
            "tracks": [
                { "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] },
                { "id": "t1", "kind": "audio", "muted": false, "solo": false, "order": 1, "items": [] }
            ],
            "items": [
                {
                    "id": "v0", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m",
                    "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1
                },
                {
                    "id": "a0", "trackId": "t1", "from": 0, "durationInFrames": 30,
                    "type": "audio", "mediaId": "m", "volume": 0
                }
            ],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"##;
    let mut doc = Session::from_json(short_json, 1).expect("short snapshot");
    let first_audio = doc
        .project()
        .audio()
        .expect("sub-1s fractional-FPS project must succeed in audio()");
    assert_eq!(first_audio.duration_in_frames, 30);
    let (tx, frames) = mpsc::channel::<Delivered<(usize, u64)>>();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project: doc.project().clone(),
            files: HashMap::from([("m".into(), clip.clone())]),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
            disk_cache: None,
        },
        slots,
        move |frame| {
            let _ = tx.send(frame);
        },
    )
    .expect("spawn short project");
    assert_eq!(playback.frames(), 30);

    let long_patches = r#"[{"id":"v0","durationInFrames":120},{"id":"a0","durationInFrames":120}]"#;
    doc.apply(
        Command::PatchItems {
            composition_id: None,
            patches_json: long_patches.to_owned(),
            repair_transitions: false,
        },
        None,
    )
    .expect("long patch");
    let long_proj = doc.project().clone();
    assert!(long_proj.audio().is_ok());
    playback
        .update(2, long_proj, HashMap::from([("m".into(), clip.clone())]))
        .expect("update long");
    assert_eq!(playback.frames(), 120);

    playback.request(Request::Seek(100)).expect("seek 100");
    let f = loop {
        let f = frames.recv_timeout(WAIT).expect("frame 100");
        playback.release(f.frame.0, f.frame.1);
        if f.revision == 2 {
            break f;
        }
    };
    assert_eq!(f.n, 100);

    playback
        .request(Request::Play { from: 118 })
        .expect("play 118");
    let f118 = frames.recv_timeout(WAIT).expect("frame 118");
    assert_eq!(f118.n, 118);
    playback.release(f118.frame.0, f118.frame.1);
    let f119 = frames.recv_timeout(WAIT).expect("frame 119");
    assert_eq!(f119.n, 119);
    playback.release(f119.frame.0, f119.frame.1);
    std::thread::sleep(Duration::from_millis(40));
    assert!(
        playback.audio_telemetry().playing,
        "audio should be playing across document update"
    );

    let shrink_patches = r#"[{"id":"v0","durationInFrames":30},{"id":"a0","durationInFrames":30}]"#;
    doc.apply(
        Command::PatchItems {
            composition_id: None,
            patches_json: shrink_patches.to_owned(),
            repair_transitions: false,
        },
        None,
    )
    .expect("shrink patch");
    let short_again = doc.project().clone();
    let short_audio = short_again
        .audio()
        .expect("shrunk sub-1s fractional-FPS project must still succeed in audio()");
    assert_eq!(short_audio.duration_in_frames, 30);
    playback
        .update(3, short_again, HashMap::from([("m".into(), clip)]))
        .expect("update short");
    assert_eq!(playback.frames(), 30);
    playback.request(Request::Stop).expect("stop playback");
    std::thread::sleep(Duration::from_millis(40));
    assert!(
        !playback.audio_telemetry().playing,
        "audio should pause on stop after shrinking document"
    );
}

#[test]
fn engine_api_split_ripple_journal_recovery_and_double_undo_matches_frame_10() {
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let dir = std::env::temp_dir().join(format!("engine-api-pr02-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let journal = dir.join("session.journal");
    let raw = r##"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000" },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }],
            "items": [{
                "id": "c0", "trackId": "t0", "from": 0, "durationInFrames": 30,
                "type": "video", "mediaId": "m",
                "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1
            }],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"##;
    let files = HashMap::from([("m".to_string(), clip)]);
    let gpu = Gpu::new(false).expect("GPU");

    let mut api = EngineApi::open_with_journal(raw, &journal, files.clone()).expect("open journal");
    let (w0, h0, orig_frame10) = api
        .render_frame_rgba(&gpu, 10, false)
        .expect("render original frame 10");
    assert_eq!((w0, h0), (256, 144));

    api.apply(
        Command::SplitClip {
            composition_id: None,
            item_id: "c0".into(),
            split_frame: 15,
            new_item_id: "c1".into(),
        },
        Some(1),
    )
    .expect("split");
    api.apply(
        Command::RippleDelete {
            composition_id: None,
            item_id: "c1".into(),
        },
        Some(2),
    )
    .expect("ripple delete tail");
    // Drop api uncleanly without saving
    drop(api);

    let mut recovered =
        EngineApi::recover_from_journal(&journal, files).expect("recover from journal");
    assert_eq!(recovered.revision(), 3);
    recovered.undo(None).expect("undo ripple delete");
    recovered.undo(None).expect("undo split");

    let (w1, h1, restored_frame10) = recovered
        .render_frame_rgba(&gpu, 10, false)
        .expect("render restored frame 10");
    assert_eq!((w1, h1), (256, 144));
    assert_eq!(
        orig_frame10, restored_frame10,
        "recovered + double-undone frame 10 must match original pixels byte-for-byte"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_project_checked_keeps_authoritative_session_markers_over_stale_ui_overlay() {
    let dir = std::env::temp_dir().join(format!("engine-api-markers-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let dest = dir.join("project.json");
    let initial = r##"{
        "schemaVersion": "2.1",
        "revision": 1,
        "id": "p-ui-mk",
        "name": "UI Markers",
        "metadata": { "width": 1280, "height": 720, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    std::fs::write(&dest, initial).expect("write initial");

    let mut api = EngineApi::open(initial, HashMap::new()).expect("open");
    api.apply(
        editor_core::commands::Command::SetMarkers {
            composition_id: None,
            markers: vec![editor_core::project::TimelineMarker {
                id: "session-mk-1".into(),
                frame: 18,
                label: Some("Drop".into()),
                color: Some("#ff5500".into()),
            }],
        },
        Some(1),
    )
    .expect("set authoritative markers");

    let stale_ui_cleared_markers = r##"{
        "id": "p-ui-mk",
        "name": "UI Markers",
        "timeline": {
            "markers": []
        }
    }"##;
    api.save_project_checked(&dest, Some(1), Some(stale_ui_cleared_markers))
        .expect("save over stale empty markers overlay");
    let saved_text = std::fs::read_to_string(&dest).expect("read saved");
    let parsed = editor_core::project::Project::parse(&saved_text).expect("parse saved");
    assert_eq!(parsed.timeline.markers().len(), 1);
    assert_eq!(parsed.timeline.markers()[0].id, "session-mk-1");
    assert_eq!(parsed.timeline.markers()[0].frame, 18);

    api.apply(
        editor_core::commands::Command::SetMarkers {
            composition_id: None,
            markers: Vec::new(),
        },
        Some(2),
    )
    .expect("clear authoritative markers");

    let stale_ui_with_markers = r##"{
        "id": "p-ui-mk",
        "name": "UI Markers",
        "timeline": {
            "markers": [
                { "id": "stale-mk", "frame": 12, "label": "Stale", "color": "#00ff00" }
            ]
        }
    }"##;
    api.save_project_checked(&dest, Some(2), Some(stale_ui_with_markers))
        .expect("save over stale populated markers overlay");
    let cleared_text = std::fs::read_to_string(&dest).expect("read cleared");
    let reparsed = editor_core::project::Project::parse(&cleared_text).expect("parse cleared");
    assert!(reparsed.timeline.markers().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}
