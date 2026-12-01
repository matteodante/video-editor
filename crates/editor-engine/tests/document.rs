//! A project's document updated as the editor pushes it (M3, D21's condition, the engine's half): a project of 500
//! clips on 20 tracks, one clip moved by a pixel at a time through a patch (`editor_core::document`), the still at the
//! playhead made again from it; the time from the patch to that frame delivered, at its revision, held under one frame
//! at 60 (16 ms) in the optimized build.

use editor_core::document::Document;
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
        r##"{{"schemaVersion": 15, "id": "p", "name": "p",
          "metadata": {{"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"}},
          "timeline": {{"tracks": [{}], "items": [{}], "transitions": [], "keyframes": [], "compositions": []}}}}"##,
        tracks.join(","),
        items.join(",")
    )
}

/// Targets that are handed over and given back at once.
struct Slots {
    targets: Vec<(wgpu::Texture, u64, bool)>,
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
    let (mut doc, first) = Document::snapshot(&project(), 1).expect("the project");
    assert_eq!(first.layers().len(), CLIPS);
    let (tx, frames) = mpsc::channel::<Delivered<(usize, u64)>>();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project: first,
            files: files.clone(),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
        },
        Slots { targets },
        move |frame| {
            let _ = tx.send(frame);
        },
    )
    .expect("the playback");
    // the playhead where 20 clips are stacked: warm
    const AT: usize = 310;
    playback.request(Request::Seek(AT)).expect("seek");
    let f = frames.recv_timeout(WAIT).expect("the still");
    playback.release(f.frame.0, f.frame.1);
    let mut times = Vec::new();
    let mut applied = Vec::new();
    for revision in 2..42u64 {
        let started = Instant::now();
        // clip c200 (on the playhead) one pixel further right each time, as a drag sends it
        let patch = format!(
            r#"{{"ops": [{{"op": "upsert", "in": "items", "value": {}}}]}}"#,
            item(200, revision as i64)
        );
        let project = doc.apply(&patch, revision).expect("the patch");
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
    // a drag starts after a pause (M3 step 3, plan Appendix C 67): bursts of edits 8 ms apart after 300 ms of nothing,
    // the first edit of each burst timed apart
    let mut firsts = Vec::new();
    let mut revision = 42u64;
    for _burst in 0..4 {
        std::thread::sleep(Duration::from_millis(300));
        for k in 0..8 {
            let started = Instant::now();
            let patch = format!(
                r#"{{"ops": [{{"op": "upsert", "in": "items", "value": {}}}]}}"#,
                item(200, revision as i64)
            );
            let project = doc.apply(&patch, revision).expect("the patch");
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
    // the bound holds for the optimized build (`cargo test --release -p editor-engine --test document`); `cargo xtask
    // verify` runs the debug build, where only the revisions and frames are checked
    if !cfg!(debug_assertions) {
        assert!(p95 < 16.0, "an edit to its frame: p95 {p95:.2} ms");
    }
}

#[test]
fn document_update_syncs_scheduler_frames_and_toggles_audio_output() {
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let gpu = Gpu::new(false).expect("the GPU");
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

    // Start with a 30-frame (< 1s @ 59.94fps) project containing an active audio item -> project.audio() is Err.
    let short_json = r##"{
        "schemaVersion": 15,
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
    let (mut doc, first) = Document::snapshot(short_json, 1).expect("short snapshot");
    assert!(
        first.audio().is_err(),
        "sub-1s project with audio must fail audio()"
    );
    let (tx, frames) = mpsc::channel::<Delivered<(usize, u64)>>();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project: first,
            files: HashMap::from([("m".into(), clip.clone())]),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
        },
        Slots { targets },
        move |frame| {
            let _ = tx.send(frame);
        },
    )
    .expect("spawn short project");
    assert_eq!(playback.frames(), 30);

    // Patch project to extend to 120 frames (>= 1s): Scheduler.frames grows and AudioOutput spawns lazily.
    let long_patch = r##"{"ops":[
        {"op":"upsert","in":"items","value":{
            "id":"v0","trackId":"t0","from":0,"durationInFrames":120,"type":"video","mediaId":"m",
            "sourceWidth":256,"sourceHeight":144,"sourceFps":30,"sourceStart":0,"sourceDuration":60,"speed":1
        }},
        {"op":"upsert","in":"items","value":{
            "id":"a0","trackId":"t1","from":0,"durationInFrames":120,"type":"audio","mediaId":"m","volume":0
        }}
    ]}"##;
    let long_proj = doc.apply(long_patch, 2).expect("long patch");
    assert!(long_proj.audio().is_ok());
    playback
        .update(2, long_proj, HashMap::from([("m".into(), clip.clone())]))
        .expect("update long");
    assert_eq!(playback.frames(), 120);

    // Seek to frame 100 (previously clamped to 59 by stale Scheduler.frames).
    playback.request(Request::Seek(100)).expect("seek 100");
    let f = loop {
        let f = frames.recv_timeout(WAIT).expect("frame 100");
        playback.release(f.frame.0, f.frame.1);
        if f.revision == 2 {
            break f;
        }
    };
    assert_eq!(f.n, 100);

    // Play from frame 118 -> audio lazily initialized and plays; then shrinking back to <1s pauses audio.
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
        "lazily initialized audio should be playing"
    );

    let shrink_patch = r##"{"ops":[
        {"op":"upsert","in":"items","value":{
            "id":"v0","trackId":"t0","from":0,"durationInFrames":30,"type":"video","mediaId":"m",
            "sourceWidth":256,"sourceHeight":144,"sourceFps":30,"sourceStart":0,"sourceDuration":60,"speed":1
        }},
        {"op":"upsert","in":"items","value":{
            "id":"a0","trackId":"t1","from":0,"durationInFrames":30,"type":"audio","mediaId":"m","volume":0
        }}
    ]}"##;
    let short_again = doc.apply(shrink_patch, 3).expect("shrink patch");
    assert!(short_again.audio().is_err());
    playback
        .update(3, short_again, HashMap::from([("m".into(), clip)]))
        .expect("update short");
    std::thread::sleep(Duration::from_millis(40));
    assert!(
        !playback.audio_telemetry().playing,
        "audio should pause when project.audio() reverts to Err"
    );
}
