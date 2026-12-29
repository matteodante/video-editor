#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use editor_core::project::Project;
use editor_engine::playback::{Delivered, Playback, ProjectSetup, live_threads};
use editor_engine::schedule::Request;
use editor_gpu::device::{Gpu, allocated_bytes};
use editor_gpu::interop::{live_leases, poll_and_trim_after_close};
use editor_media::decode::live_decoders;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;
use support::SlotPresenter;

const WAIT: Duration = Duration::from_secs(10);

const PROJECT: &str = r##"{"schemaVersion": "2.1", "id": "p", "name": "p",
  "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
  "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
    "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
      "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
      "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}},
      {"id": "w", "trackId": "track-0", "from": 60, "durationInFrames": 30, "type": "video", "mediaId": "m",
      "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 10, "sourceDuration": 50, "speed": 1}],
    "transitions": [], "keyframes": [], "compositions": []}}"##;

/// Opens, plays and closes the project as the app does: the GPU gives the last frames back once it is done with them.
fn open_play_close(clip: &Path) {
    let gpu = Gpu::new(false).expect("the GPU");
    let device = gpu.device.clone();
    let slots = SlotPresenter::new(&gpu, (256, 144), wgpu::TextureFormat::Rgba8Unorm, 3);
    let (tx, frames) = mpsc::channel::<Delivered<(usize, u64)>>();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project: Project::parse(PROJECT).expect("the project"),
            files: HashMap::from([("m".into(), clip.to_path_buf())]),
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
    assert_eq!(live_threads(), 2, "two threads while it is open");
    playback.request(Request::Play { from: 50 }).expect("play");
    for _ in 0..20 {
        let f = frames.recv_timeout(WAIT).expect("a frame");
        playback.release(f.frame.0, f.frame.1);
    }
    playback.request(Request::Seek(5)).expect("seek");
    let f = frames.recv_timeout(WAIT).expect("the still");
    playback.release(f.frame.0, f.frame.1);
    assert_eq!(playback.failure(), None);
    playback
        .request(Request::Play { from: 0 })
        .expect("play again");
    std::thread::sleep(Duration::from_millis(50));
    drop(playback);
    poll_and_trim_after_close(Some(device));
}

#[test]
fn a_closed_project_leaves_nothing_behind() {
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let watcher = Gpu::new(false).expect("the GPU");
    let leases = live_leases();
    let mut memory = Vec::new();
    for round in 0..5 {
        open_play_close(&clip);
        assert_eq!(live_threads(), 0, "round {round}: the threads joined");
        assert_eq!(live_decoders(), 0, "round {round}: the decoders closed");
        assert_eq!(live_leases(), leases, "round {round}: every lease back");
        watcher
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        if let Some(bytes) = allocated_bytes(&watcher.device) {
            memory.push(bytes);
        }
    }
    if let (Some(first), Some(last)) = (memory.first(), memory.last()) {
        assert!(
            *last <= first + (8 << 20),
            "GPU memory after each close: {memory:?}"
        );
    }
}

#[test]
fn api_journal_records_undo_and_repairs_truncated_tail() {
    use editor_core::commands::{Command, TransformPatch};
    use editor_engine::api::EngineApi;
    use std::io::Write;

    let base = r##"{
        "schemaVersion": "2.1",
        "id": "j-undo-api",
        "name": "Journal Undo API",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{ "id": "s0", "trackId": "t0", "from": 0, "durationInFrames": 30, "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff" }],
            "transitions": [], "keyframes": [], "compositions": []
        }
    }"##;
    let dir = std::env::temp_dir().join(format!("ve-api-journal-undo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let jpath = dir.join("session.journal.ndjson");

    let mut api = EngineApi::open_with_journal(base, &jpath, HashMap::new()).expect("open");
    api.apply(
        Command::SetTransform {
            composition_id: None,
            item_id: "s0".into(),
            transform: TransformPatch {
                x: Some(42.0),
                y: None,
                width: None,
                height: None,
                anchor_x: None,
                anchor_y: None,
                rotation: None,
                flip_horizontal: None,
                flip_vertical: None,
                opacity: None,
                corner_radius: None,
                aspect_ratio_locked: None,
            },
        },
        Some(1),
    )
    .expect("move x=42");
    api.undo(None).expect("undo move");

    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&jpath)
        .unwrap();
    write!(f, "deadbeef\t{{\"kind\":\"entry\"").unwrap();
    drop(f);

    let mut recovered = EngineApi::recover_from_journal(&jpath, HashMap::new()).expect("recover");
    assert_eq!(
        recovered.project().timeline.layers()[0]
            .transform
            .and_then(|t| t.x),
        None
    );
    recovered
        .apply(
            Command::SetGuide {
                composition_id: None,
                item_id: "s0".into(),
                is_guide: true,
            },
            None,
        )
        .expect("post-recovery apply");
    let recovered2 = EngineApi::recover_from_journal(&jpath, HashMap::new()).expect("recover2");
    assert!(recovered2.project().timeline.layers()[0].is_guide);
    let _ = std::fs::remove_dir_all(&dir);
}
