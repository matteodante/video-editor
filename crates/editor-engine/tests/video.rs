#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::Project;
use editor_engine::scene::{FrameDrawer, VideoKit, place};
use editor_engine::video::Videos;
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::interop::{Importer, live_leases};
use editor_gpu::working::WorkingFormat;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

static VIDEO_TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn interrupted_scrubs_match_sequential_decode_in_both_directions() {
    use editor_engine::source::{Advance, Decoder, Forward};
    use editor_media::decode::SoftwareDecoder;
    use std::sync::atomic::{AtomicUsize, Ordering};

    for fixture in [
        "testsrc2-256x144-30fps.mp4",
        "testsrc2-256x144-30fps-bframes.mp4",
        "testsrc2-256x144-vfr.mp4",
    ] {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(fixture);
        let mut reference = SoftwareDecoder::open(&path).unwrap();
        let mut frames = Vec::new();
        while let Some(frame) = reference.next_frame().unwrap() {
            frames.push(frame);
        }
        let seconds = |i: usize| {
            let info = &frames[i].info;
            info.pts as f64 * info.time_base.as_f64()
        };
        let mut cursor = Forward::new(Decoder::Software {
            decoder: SoftwareDecoder::open(&path).unwrap(),
            refusal: "software parity test".into(),
        });
        assert!(matches!(
            cursor.advance(seconds(0)).unwrap(),
            Advance::New(_)
        ));
        // Interrupt a forward decode after consuming the lookahead. Both the
        // timing and the pixels must recover, even on a repeated source frame.
        let checks = AtomicUsize::new(0);
        let stop = || checks.fetch_add(1, Ordering::Relaxed) >= 3;
        assert!(matches!(
            cursor.advance_cancelable(seconds(8), &stop).unwrap(),
            Advance::Cancelled
        ));
        let mut previous = None;
        for i in [3, 8, 9, 22, 23, 24, 11, 12, 12, frames.len() - 1, 0, 7] {
            let t = seconds(i);
            match cursor.advance(t).unwrap() {
                Advance::New(frame) => {
                    assert_eq!(frame.info().pts, frames[i].info.pts, "{fixture} frame {i}");
                    assert!(
                        frame.planes().unwrap() == frames[i].planes,
                        "{fixture} frame {i}"
                    );
                }
                Advance::Same => assert_eq!(previous, Some(i), "{fixture} frame {i}"),
                Advance::Nothing | Advance::Cancelled => panic!("missing {fixture} frame {i}"),
            }
            previous = Some(i);
        }
    }
}

/// Waits for the lookahead worker instead of sleeping a fixed time: its decode thread shares the machine with the
/// rest of the suite.
fn wait_for_prewarm(videos: &Videos, layer: &str, media: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !videos.prewarm_ready(layer, media) {
        assert!(
            std::time::Instant::now() < deadline,
            "lookahead prewarm for {layer} was not ready within 10 s"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

const PROJECT: &str = r##"{"schemaVersion": "2.1", "id": "p", "name": "p",
  "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
  "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
    "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
      "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
      "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}}],
    "transitions": [], "keyframes": [], "compositions": []}}"##;

#[test]
fn a_video_frame_s_lease_lives_until_its_work_has_run() {
    let _guard = VIDEO_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = Gpu::new(false).expect("the GPU");
    let importer = Importer::new(&gpu).expect("the importer");
    let project = Project::parse(PROJECT).expect("the project");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("m".into(), clip)]),
    );
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, s: f64| videos.frame(e, l, m, s);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: None,
        original_path: None,
        resolved_path: None,
        stages: None,
        queue: None,
        retime: None,
        require_providers: false,
    };
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project: &project,
        pictures: &|_| None,
        place: &place,
        text: None,
        lottie: None,
        transitions: None,
        effects: None,
        pin: None,
        video: Some(&kit),
        media_paths: None,
        node_cache: None,
        svg_cache: None,
        color: None,
    };
    let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("canvas"),
        size: wgpu::Extent3d {
            width: 256,
            height: 144,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let before = live_leases();
    let poll = || {
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll")
    };
    let draw = |frame: i64| {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let placed = drawer.layers(&mut encoder, frame).expect("the frame");
        assert_eq!(placed.len(), 1);
        let layers = drawer.resolve(&placed).expect("resolved");
        compositor.encode_layers(&gpu.device, &mut encoder, &canvas, [0, 0, 0], &layers);
        drop(layers);
        encoder
    };

    let encoder = draw(10);
    assert_eq!((videos.pending(), live_leases() - before), (1, 1));
    gpu.queue.submit([encoder.finish()]);
    videos.retire(&gpu.queue);
    poll();
    assert_eq!(live_leases() - before, 0, "released after GPU conversion");

    let encoder = draw(11);
    assert_eq!((videos.pending(), live_leases() - before), (1, 1));
    gpu.queue.submit([encoder.finish()]);
    videos.retire(&gpu.queue);
    poll();
    assert_eq!(live_leases() - before, 0, "released after frame 11 submit");

    let seeks = videos.seeks();
    for n in [11, 10, 11] {
        let encoder = draw(n);
        assert_eq!(
            (videos.pending(), live_leases() - before),
            (0, 0),
            "frame {n}"
        );
        gpu.queue.submit([encoder.finish()]);
        videos.retire(&gpu.queue);
    }
    assert_eq!(videos.seeks(), seeks, "back one frame without a seek");

    let encoder = draw(20);
    assert_eq!((videos.pending(), live_leases() - before), (1, 1));
    drop(encoder);
    videos.abandon();
    poll();
    assert_eq!(live_leases(), before);
    let seeks = videos.seeks();
    let encoder = draw(20);
    assert_eq!(videos.seeks(), seeks + 1);
    gpu.queue.submit([encoder.finish()]);
    videos.retire(&gpu.queue);
    drop(videos);
    poll();
    assert_eq!(
        live_leases(),
        before,
        "every lease given back when the frames are let go"
    );
}

#[test]
fn vfr_60fps_burst_frames_are_not_dropped_by_frame_cache() {
    let _guard = VIDEO_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = Gpu::new(false).expect("gpu");
    let importer = Importer::new(&gpu).expect("importer");
    let vfr =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-vfr.mp4");
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("m".into(), vfr)]),
    );

    let fetch = |t: f64| {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let frame = videos
            .frame(&mut enc, "v", "m", t)
            .expect("decode")
            .expect("frame present");
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);
        frame
    };

    // Frames 20..40 of testsrc2-256x144-vfr.mp4 are at 60 fps (16.67 ms apart),
    // while avg_frame_rate is ~32.7 fps (30.5 ms). Fetching t0 then t0 + 1/60s must NOT
    // return a stale cache hit from t0.
    let t0 = 20.0 / 30.0;
    let t1 = t0 + 1.0 / 60.0;
    let f0 = fetch(t0);
    let hits_before = videos.cache_hits();
    let f1 = fetch(t1);
    assert_eq!(
        videos.cache_hits(),
        hits_before,
        "60 fps VFR frame at {t1:.4}s was falsely served from t0={t0:.4}s cache entry"
    );
    assert!(
        !std::rc::Rc::ptr_eq(
            f0.texture.as_ref().expect("f0 tex"),
            f1.texture.as_ref().expect("f1 tex")
        ),
        "t1 must return a distinct decoded frame texture"
    );

    // A timestamp strictly inside [t0, t1) should legitimately hit the cache.
    let _f0_again = fetch(t0 + 0.005);
    assert_eq!(
        videos.cache_hits(),
        hits_before + 1,
        "timestamp within actual [pts, next_pts) interval should hit cache"
    );
    drop(f0);
    drop(f1);
    drop(_f0_again);
    drop(videos);
}

#[test]
fn lookahead_prewarm_mismatch_does_not_poison_clip_offline() {
    let _guard = VIDEO_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = Gpu::new(false).expect("gpu");
    let importer = Importer::new(&gpu).expect("importer");
    let vfr =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-vfr.mp4");

    let slate_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offline slate"),
        size: wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let slate = std::rc::Rc::new(editor_gpu::compositing::Picture::from_view(
        slate_tex.create_view(&Default::default()),
    ));

    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("m".into(), vfr)]),
    )
    .with_lookahead(true)
    .with_offline_slate(Some((slate, (4, 4))));

    // Case 1: Prewarm at 1.00s (24 fps section, next frame at 1.04167s), then request 1.035s.
    // Old code dropped first_frame on !matches_start, then advance(1.035) returned Advance::Same
    // with held == None, permanently poisoning media "m" as offline!
    videos.prewarm_upcoming(&[("layer1".into(), "m".into(), 1.0)]);
    wait_for_prewarm(&videos, "layer1", "m");

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let f1 = videos
        .frame(&mut enc, "layer1", "m", 1.035)
        .expect("frame ok")
        .expect("frame some");
    gpu.queue.submit([enc.finish()]);
    videos.retire(&gpu.queue);
    assert!(
        videos.prewarm_hits() >= 1,
        "expected lookahead prewarm to be consumed"
    );
    assert!(
        !f1.offline,
        "prewarm mismatch at 1.035s poisoned clip as MEDIA OFFLINE"
    );

    // Case 2: Prewarm at 1.0s, then request an EARLIER timestamp 0.5s.
    videos.prewarm_upcoming(&[("layer2".into(), "m".into(), 1.0)]);
    wait_for_prewarm(&videos, "layer2", "m");
    let mut enc2 = gpu.device.create_command_encoder(&Default::default());
    let f2 = videos
        .frame(&mut enc2, "layer2", "m", 0.5)
        .expect("frame ok")
        .expect("frame some");
    gpu.queue.submit([enc2.finish()]);
    videos.retire(&gpu.queue);
    assert!(
        !f2.offline,
        "prewarm backward mismatch at 0.5s poisoned clip as MEDIA OFFLINE"
    );

    // Case 3: Prewarm at the last frame (1.80s, ahead == None), then request 1.82s.
    videos.prewarm_upcoming(&[("layer3".into(), "m".into(), 1.80)]);
    wait_for_prewarm(&videos, "layer3", "m");
    let mut enc3 = gpu.device.create_command_encoder(&Default::default());
    let f3 = videos
        .frame(&mut enc3, "layer3", "m", 1.82)
        .expect("frame ok")
        .expect("frame some");
    gpu.queue.submit([enc3.finish()]);
    videos.retire(&gpu.queue);
    assert!(
        !f3.offline,
        "prewarm EOF mismatch at 1.82s poisoned clip as MEDIA OFFLINE"
    );

    drop(f1);
    drop(f2);
    drop(f3);
    drop(videos);
}
