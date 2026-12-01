//! A project's playback (`Playback::spawn_project`, M2) on a real clip (`tests/fixtures`), the real GPU and a presenter
//! that reads each delivered frame back: every frame of a play in order, each the frame a seek shows alone, read forward
//! with one seek; a seek during a play stops it. Ordering never rests on timing: a full ring is the latch.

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

const PROJECT: &str = r##"{"schemaVersion": 15, "id": "p", "name": "p",
  "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
  "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
    "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
      "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
      "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}}],
    "transitions": [], "keyframes": [], "compositions": []}}"##;

/// A ring of targets whose frames are read back to memory when delivered.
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

/// A delivered frame: its slot, its round, its pixels.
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

    // a play: every frame in order, read forward after one seek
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

    // each frame shown alone by a seek is the frame the play made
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
    // frames differ from one another (the clip moves), so the comparison above can fail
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
    // twice as fast from 10 to the out point 20: frames 10, 12 ... 18, one a tick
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
    // a loop from the in point 40 to the out point 43, twice round: the ticks go on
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

    // Relink `m` live via update() to the real fixture clip and render frame 5.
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

    // 1. Force a tiny 128x72 proxy from the 256x144 source.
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

    // 2. Preview `Videos` uses proxy resolution once `set_proxies` is set, and reverts on empty map.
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

    // 3. Export takes original files directly and produces full 256x144 HEVC output.
    let project = Project::parse(PROJECT).expect("project");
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

    // 1. Play a few frames, then Stop -> paused on last_scope_frame which is NOT in stills.
    playback.request(Request::Play { from: 0 }).expect("play");
    let mut last_n = 0;
    for _ in 0..4 {
        let f = frames.recv_timeout(WAIT).expect("play frame");
        last_n = f.n;
        playback.release(f.frame.slot, f.frame.generation);
    }
    playback.request(Request::Stop).expect("stop");
    // Drain any already in-flight play frames.
    while let Ok(f) = frames.recv_timeout(Duration::from_millis(80)) {
        last_n = f.n;
        playback.release(f.frame.slot, f.frame.generation);
    }

    // 2. Enabling scopes while paused after Play must still emit a scope frame.
    playback.configure_scopes(ScopeConfig {
        enabled: true,
        mode: ScopeMode::Parade,
        intensity: 1.0,
    });
    let s = scopes.recv_timeout(WAIT).expect("scope frame after pause");
    playback.release_scope(s.frame.slot, s.frame.generation);

    // 3. Updating proxies while paused must trigger a redraw and re-emit scope.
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

    // 4. Single-frame PlaySpan loop must not hang producer or Drop::join().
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
