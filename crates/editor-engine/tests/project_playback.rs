#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::Project;
use editor_engine::playback::{Delivered, Playback, ProjectSetup, ScopeDelivered};
use editor_engine::schedule::{Request, Span};
use editor_gpu::device::Gpu;
use editor_gpu::scopes::{ScopeConfig, ScopeMode};
use editor_gpu::viewport::{FramePresenter, PresentError, Target};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;

const FRAMES: usize = 60;
const RING: usize = 3;
const WAIT: Duration = Duration::from_secs(10);

const PROJECT: &str = r##"{"schemaVersion": "2.1", "id": "p", "name": "p",
  "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
  "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
    "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
      "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
      "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}}],
    "transitions": [], "keyframes": [], "compositions": []}}"##;

struct Readback {
    slots: Vec<(wgpu::Texture, u64, State)>,
    queue: wgpu::Queue,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Free,
    Drawing,
    Held,
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

impl Readback {
    fn new(gpu: &Gpu) -> Self {
        let slots = (0..RING)
            .map(|_| {
                let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("readback slot"),
                    size: wgpu::Extent3d {
                        width: 256,
                        height: 144,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                (t, 0, State::Free)
            })
            .collect();
        Self {
            slots,
            queue: gpu.queue.clone(),
        }
    }
}

struct Read {
    slot: usize,
    generation: u64,
    pixels: Vec<u8>,
}

impl FramePresenter for Readback {
    type Delivery = Read;

    fn format(&self) -> wgpu::TextureFormat {
        FORMAT
    }

    fn size(&self) -> (u32, u32) {
        (256, 144)
    }

    fn acquire(&mut self) -> Option<Target> {
        let slot = self.slots.iter().position(|s| s.2 == State::Free)?;
        let s = &mut self.slots[slot];
        s.1 += 1;
        s.2 = State::Drawing;
        Some(Target {
            slot,
            generation: s.1,
            texture: s.0.clone(),
        })
    }

    fn deliver(
        &mut self,
        device: &wgpu::Device,
        slot: usize,
        _after: wgpu::SubmissionIndex,
    ) -> Result<Read, PresentError> {
        let texture = &self.slots[slot].0;
        let row = 256 * 4;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (row * 144) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(144),
                },
            },
            texture.size(),
        );
        self.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| PresentError(e.to_string()))?;
        let pixels = slice.get_mapped_range().expect("mapped").to_vec();
        self.slots[slot].2 = State::Held;
        Ok(Read {
            slot,
            generation: self.slots[slot].1,
            pixels,
        })
    }

    fn release(&mut self, slot: usize, generation: u64) -> Result<(), PresentError> {
        let s = &mut self.slots[slot];
        if s.1 != generation || s.2 != State::Held {
            return Err(PresentError(format!(
                "slot {slot} round {generation} not held"
            )));
        }
        s.2 = State::Free;
        Ok(())
    }

    fn cancel(&mut self, slot: usize) -> Result<(), PresentError> {
        self.slots[slot].2 = State::Free;
        Ok(())
    }

    fn held(&self) -> usize {
        self.slots.iter().filter(|s| s.2 == State::Held).count()
    }
}

#[test]
fn a_project_plays_every_frame_in_order_each_the_frame_a_seek_shows() {
    let gpu = Gpu::new(false).expect("the GPU");
    let presenter = Readback::new(&gpu);
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let (tx, frames) = mpsc::channel::<Delivered<Read>>();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project: Project::parse(PROJECT).expect("the project"),
            files: HashMap::from([("m".into(), clip)]),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
            disk_cache: None,
        },
        presenter,
        move |frame| {
            let _ = tx.send(frame);
        },
    )
    .expect("the playback");
    assert_eq!(playback.frames(), FRAMES);
    let next = || {
        frames
            .recv_timeout(WAIT)
            .unwrap_or_else(|_| panic!("no frame within {WAIT:?}: {:?}", playback.failure()))
    };
    let release = |f: &Delivered<Read>| playback.release(f.frame.slot, f.frame.generation);

    playback.request(Request::Play { from: 0 }).expect("play");
    let mut played = Vec::new();
    for n in 0..FRAMES {
        let f = next();
        assert_eq!(f.n, n);
        played.push(f.frame.pixels.clone());
        release(&f);
    }
    assert_eq!(
        playback.reseeks(),
        1,
        "a play reads forward after its first seek"
    );

    for n in [0, 1, 29, 30, 59, 7] {
        playback.request(Request::Seek(n)).expect("seek");
        let f = next();
        assert_eq!(f.n, n);
        assert!(
            f.frame.pixels == played[n],
            "frame {n}: the seek's picture is the play's"
        );
        release(&f);
    }
    assert!(played[0] != played[30]);
    assert_eq!(playback.failure(), None);
    assert_eq!(playback.release_errors(), 0);
}

#[test]
fn a_span_plays_at_its_rate_to_its_out_point_and_loops() {
    let gpu = Gpu::new(false).expect("the GPU");
    let presenter = Readback::new(&gpu);
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let (tx, frames) = mpsc::channel::<Delivered<Read>>();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project: Project::parse(PROJECT).expect("the project"),
            files: HashMap::from([("m".into(), clip)]),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
            disk_cache: None,
        },
        presenter,
        move |frame| {
            let _ = tx.send(frame);
        },
    )
    .expect("the playback");
    let take = |count: usize| -> Vec<(usize, u64)> {
        (0..count)
            .map(|_| {
                let f = frames.recv_timeout(WAIT).unwrap_or_else(|_| {
                    panic!("no frame within {WAIT:?}: {:?}", playback.failure())
                });
                playback.release(f.frame.slot, f.frame.generation);
                (f.n, f.tick)
            })
            .collect()
    };
    playback
        .request(Request::PlaySpan(Span {
            end: Some(20),
            rate: (2, 1),
            ..Span::from(10)
        }))
        .expect("play");
    assert_eq!(
        take(5),
        (0..5).map(|k| (10 + 2 * k as usize, k)).collect::<Vec<_>>()
    );
    playback
        .request(Request::PlaySpan(Span {
            end: Some(43),
            repeat: Some(40),
            ..Span::from(40)
        }))
        .expect("loop");
    assert_eq!(
        take(6),
        vec![(40, 0), (41, 1), (42, 2), (40, 3), (41, 4), (42, 5)]
    );
    playback.request(Request::Stop).expect("stop");
    assert_eq!(playback.failure(), None);
}

#[test]
fn offline_media_renders_slate_and_recovers_on_relink() {
    let gpu = Gpu::new(false).expect("the GPU");
    let presenter = Readback::new(&gpu);
    let (tx, frames) = mpsc::channel::<Delivered<Read>>();
    let project = Project::parse(PROJECT).expect("the project");
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project: project.clone(),
            files: HashMap::from([("m".into(), PathBuf::from("/nonexistent/missing.mp4"))]),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
            disk_cache: None,
        },
        presenter,
        move |frame| {
            let _ = tx.send(frame);
        },
    )
    .expect("playback opens even with missing media");
    playback.request(Request::Seek(0)).expect("seek offline");
    let offline_frame = frames.recv_timeout(WAIT).expect("offline slate frame");
    assert_eq!(playback.failure(), None);
    let crimson_pixels = offline_frame
        .frame
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] > 140 && px[1] < 80 && px[2] < 80)
        .count();
    assert!(
        crimson_pixels > 50,
        "expected crimson Media Offline slate pixels, found {crimson_pixels}"
    );
    playback.release(offline_frame.frame.slot, offline_frame.frame.generation);

    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    playback
        .update(1, project, HashMap::from([("m".into(), clip)]))
        .expect("relink update");
    playback.request(Request::Seek(5)).expect("seek relinked");
    let recovered = frames.recv_timeout(WAIT).expect("recovered frame");
    assert_eq!(playback.failure(), None);
    assert_ne!(
        recovered.frame.pixels, offline_frame.frame.pixels,
        "relinked frame should replace offline slate with real video pixels"
    );
    playback.release(recovered.frame.slot, recovered.frame.generation);
}

#[test]
fn decoder_lru_caps_open_decoders_across_many_clips() {
    let gpu = Gpu::new(false).expect("the GPU");
    let importer = editor_gpu::interop::Importer::new(&gpu).expect("importer");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let files: HashMap<String, PathBuf> =
        (0..12).map(|i| (format!("m{i}"), clip.clone())).collect();
    let videos = editor_engine::video::Videos::new(&gpu.device, &gpu.queue, &importer, files)
        .with_max_decoders(4);
    for i in 0..12 {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let id = format!("m{i}");
        let f = videos
            .frame(&mut enc, "layer0", &id, 0.1)
            .expect("decode")
            .expect("frame");
        assert_eq!(f.size, (256, 144));
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);
        assert!(videos.open_decoder_count() <= 4);
    }
    assert_eq!(videos.open_decoder_count(), 4);
    assert_eq!(videos.pending(), 0);
}

#[test]
fn decoded_frame_cache_hits_without_reseek() {
    let gpu = Gpu::new(false).expect("the GPU");
    let importer = editor_gpu::interop::Importer::new(&gpu).expect("importer");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let videos = editor_engine::video::Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("m".into(), clip)]),
    );
    for idx in 0..4 {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let t = f64::from(idx) / 30.0;
        let _ = videos.frame(&mut enc, "l0", "m", t).expect("frame");
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);
    }
    let seeks_before = videos.seeks();
    let hits_before = videos.cache_hits();
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let cached = videos
        .frame(&mut enc, "l0", "m", 1.0 / 30.0)
        .expect("cached lookup")
        .expect("frame");
    gpu.queue.submit([enc.finish()]);
    videos.retire(&gpu.queue);
    assert_eq!(cached.size, (256, 144));
    assert!(videos.cache_hits() > hits_before);
    assert_eq!(videos.seeks(), seeks_before);
}

#[cfg(target_os = "macos")]
#[test]
fn proxy_swaps_preview_while_export_uses_original() {
    use std::sync::atomic::AtomicBool;
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let proxy_out = std::env::temp_dir().join(format!(
        "editor-engine-m8b-proxy-{}.mp4",
        std::process::id()
    ));
    let export_out = std::env::temp_dir().join(format!(
        "editor-engine-m8b-export-{}.mp4",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&proxy_out);
    let _ = std::fs::remove_file(&export_out);

    let cancel = AtomicBool::new(false);
    let summary = editor_engine::proxy::generate_proxy(
        &clip,
        &proxy_out,
        &editor_engine::proxy::ProxyOptions {
            max_width: 128,
            max_height: 72,
            bit_rate: 1_000_000,
            gop_size: 10,
        },
        &cancel,
        |_| {},
    )
    .expect("generate proxy");
    assert_eq!((summary.width, summary.height), (128, 72));

    let gpu = Gpu::new(false).expect("the GPU");
    let importer = editor_gpu::interop::Importer::new(&gpu).expect("importer");
    let videos = editor_engine::video::Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("m".into(), clip.clone())]),
    );
    videos.set_proxies(HashMap::from([("m".into(), proxy_out.clone())]));
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let f_proxy = videos
        .frame(&mut enc, "l0", "m", 0.0)
        .expect("proxy frame")
        .expect("frame");
    gpu.queue.submit([enc.finish()]);
    videos.retire(&gpu.queue);
    assert_eq!(f_proxy.size, (128, 72));

    let project = Project::parse(PROJECT).expect("project").into_render();
    let exported = editor_engine::export::export_project(
        &gpu,
        &project,
        HashMap::from([("m".into(), clip)]),
        0..5,
        &export_out,
        0.3,
        None,
        |_| {},
    )
    .expect("export original");
    let probed = editor_media::probe::probe_media(&export_out).expect("probe export");
    let _ = std::fs::remove_file(&proxy_out);
    let _ = std::fs::remove_file(&export_out);
    assert_eq!(exported.size, (256, 144));
    assert_eq!((probed.width, probed.height), (256, 144));
}

#[test]
fn single_frame_loop_and_paused_scope_or_proxy_updates_work_cleanly() {
    let gpu = Gpu::new(false).expect("the GPU");
    let presenter = Readback::new(&gpu);
    let scope_presenter = Readback::new(&gpu);
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let (tx, frames) = mpsc::channel::<Delivered<Read>>();
    let (stx, scopes) = mpsc::channel::<ScopeDelivered<Read>>();
    let playback = Playback::spawn_project_with_scopes(
        gpu,
        ProjectSetup {
            project: Project::parse(PROJECT).expect("the project"),
            files: HashMap::from([("m".into(), clip)]),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
            disk_cache: None,
        },
        presenter,
        Arc::new(editor_gpu::color::ColorSpaceRegistry::with_defaults()),
        Some(scope_presenter),
        move |frame| {
            let _ = tx.send(frame);
        },
        move |scope| {
            let _ = stx.send(scope);
        },
    )
    .expect("spawn with scopes");

    playback.request(Request::Play { from: 0 }).expect("play");
    let mut last_n = 0;
    for _ in 0..4 {
        let f = frames.recv_timeout(WAIT).expect("play frame");
        last_n = f.n;
        playback.release(f.frame.slot, f.frame.generation);
    }
    playback.request(Request::Stop).expect("stop");
    while let Ok(f) = frames.recv_timeout(Duration::from_millis(80)) {
        last_n = f.n;
        playback.release(f.frame.slot, f.frame.generation);
    }

    playback.configure_scopes(ScopeConfig {
        enabled: true,
        mode: ScopeMode::Parade,
        intensity: 1.0,
        bt2020: false,
    });
    let s = scopes.recv_timeout(WAIT).expect("scope frame after pause");
    playback.release_scope(s.frame.slot, s.frame.generation);

    playback.set_proxies(HashMap::new()).expect("set_proxies");
    let redrawn = frames
        .recv_timeout(WAIT)
        .expect("redrawn frame on proxy toggle");
    assert_eq!(redrawn.n, last_n);
    playback.release(redrawn.frame.slot, redrawn.frame.generation);
    let s2 = scopes
        .recv_timeout(WAIT)
        .expect("re-emitted scope on proxy toggle");
    playback.release_scope(s2.frame.slot, s2.frame.generation);

    playback
        .request(Request::PlaySpan(Span {
            from: 5,
            end: Some(6),
            rate: (1, 1),
            repeat: Some(5),
        }))
        .expect("single frame loop");
    let f5 = frames.recv_timeout(WAIT).expect("frame 5");
    assert_eq!(f5.n, 5);
    playback.release(f5.frame.slot, f5.frame.generation);
    assert_eq!(playback.failure(), None);
    drop(playback);
}

#[test]
fn multitrack_bidirectional_scrub_burst_lands_exact_composited_final_frame() {
    let gpu = Gpu::new(false).expect("the GPU");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let json = r##"{
        "schemaVersion": "2.1",
        "id": "multitrack-scrub",
        "name": "Multitrack scrub",
        "metadata": { "width": 256, "height": 144, "fps": 30, "backgroundColor": "#101820" },
        "timeline": {
            "tracks": [
                { "id": "V3", "kind": "video", "visible": true, "order": 0, "muted": false, "solo": false, "items": [] },
                { "id": "V2", "kind": "video", "visible": true, "order": 1, "muted": false, "solo": false, "items": [] },
                { "id": "V1", "kind": "video", "visible": true, "order": 2, "muted": false, "solo": false, "items": [] }
            ],
            "items": [
                {
                    "id": "bg", "type": "video", "trackId": "V1",
                    "from": 0, "durationInFrames": 90,
                    "mediaId": "m1", "sourceStart": 0, "sourceFps": 30,
                    "sourceWidth": 256, "sourceHeight": 144,
                    "transform": { "x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "mid", "type": "video", "trackId": "V2",
                    "from": 10, "durationInFrames": 75,
                    "mediaId": "m2", "sourceStart": 12, "sourceFps": 30,
                    "sourceWidth": 256, "sourceHeight": 144,
                    "transform": { "x": -48, "y": 20, "width": 112, "height": 63, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "top", "type": "video", "trackId": "V3",
                    "from": 20, "durationInFrames": 60,
                    "mediaId": "m3", "sourceStart": 24, "sourceFps": 30,
                    "sourceWidth": 256, "sourceHeight": 144,
                    "transform": { "x": 44, "y": -18, "width": 96, "height": 54, "rotation": 0, "opacity": 1 }
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    }"##;
    let project = Project::parse(json).expect("multitrack project");
    let files = HashMap::from([
        ("m1".into(), clip.clone()),
        ("m2".into(), clip.clone()),
        ("m3".into(), clip),
    ]);

    let presenter = Readback::new(&gpu);
    let (tx, frames) = mpsc::channel::<Delivered<Read>>();
    let playback = Playback::spawn_project(
        gpu.clone(),
        ProjectSetup {
            project: project.clone(),
            files: files.clone(),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
            disk_cache: None,
        },
        presenter,
        move |f| {
            let _ = tx.send(f);
        },
    )
    .expect("spawn multitrack playback");

    // Warm baseline at frame 54, then fire a rapid bidirectional scrub burst ending at 42.
    let warm_req = playback.request(Request::Seek(54)).expect("seek 54");
    loop {
        let f = frames.recv_timeout(WAIT).expect("warm frame 54");
        let done = f.request == warm_req && f.n == 54;
        playback.release(f.frame.slot, f.frame.generation);
        if done {
            break;
        }
    }

    for target in [25, 72, 30, 68, 48, 60] {
        playback.request(Request::Seek(target)).expect("burst seek");
    }
    let final_req = playback.request(Request::Seek(42)).expect("final seek 42");

    let mut final_pixels = None;
    let deadline = std::time::Instant::now() + WAIT;
    while std::time::Instant::now() < deadline {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let f = frames
            .recv_timeout(left)
            .expect("final multitrack scrub frame");
        let is_final = f.request == final_req;
        let n = f.n;
        let px = f.frame.pixels.clone();
        playback.release(f.frame.slot, f.frame.generation);
        if is_final {
            assert_eq!(n, 42, "final request must present exact frame 42");
            final_pixels = Some(px);
            break;
        }
    }
    let scrub_pixels = final_pixels.expect("received final frame 42");
    assert_eq!(playback.failure(), None);
    assert_eq!(playback.held(), 0);
    drop(playback);

    // Compare against a clean cold single-frame seek at frame 42 (exact compositing parity).
    let ref_presenter = Readback::new(&gpu);
    let (rtx, rframes) = mpsc::channel::<Delivered<Read>>();
    let ref_pb = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project,
            files,
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
            disk_cache: None,
        },
        ref_presenter,
        move |f| {
            let _ = rtx.send(f);
        },
    )
    .expect("spawn ref playback");
    ref_pb.request(Request::Seek(42)).expect("ref seek 42");
    let ref_frame = rframes.recv_timeout(WAIT).expect("ref frame 42");
    assert_eq!(ref_frame.n, 42);
    let ref_pixels = ref_frame.frame.pixels.clone();
    ref_pb.release(ref_frame.frame.slot, ref_frame.frame.generation);
    assert_eq!(ref_pb.failure(), None);
    drop(ref_pb);

    assert_eq!(
        scrub_pixels, ref_pixels,
        "multitrack scrub burst final frame must be pixel-identical to cold reference render"
    );
}
