#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! A media viewer end to end on the testsrc2 fixture: frame identity with the program path, seek, play, reverse play,
//! and teardown back to the engine's baseline counts.

use editor_core::project::Project;
use editor_core::time::Rate;
use editor_engine::api::EngineApi;
use editor_engine::playback::{Delivered, Playback, ProjectSetup};
use editor_engine::ram_cache::MemoryBudget;
use editor_engine::schedule::Request;
use editor_engine::viewer::MediaViewerSpec;
use editor_gpu::color::ColorSpaceRegistry;
use editor_gpu::device::Gpu;
use editor_gpu::viewport::{FramePresenter, PresentError, Target};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once, mpsc};
use std::time::{Duration, Instant};

const W: u32 = 256;
const H: u32 = 144;
const FRAMES: usize = 60;
const RING: usize = 3;
const WAIT: Duration = Duration::from_secs(10);
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The engine's live counters are process-wide: the tests here take turns.
static SERIAL: Mutex<()> = Mutex::new(());
static HEADLESS: Once = Once::new();

fn headless_audio() {
    // SAFETY: set once, before any test of this binary opens an output stream.
    HEADLESS.call_once(|| unsafe { std::env::set_var("EDITOR_AUDIO_HEADLESS", "1") });
}

fn clip() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4")
}

fn bframes_clip() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/testsrc2-256x144-30fps-bframes.mp4")
}

const PROGRAM: &str = r##"{"schemaVersion": "2.1", "id": "p", "name": "p",
  "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
  "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
    "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
      "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
      "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}}],
    "transitions": [], "keyframes": [], "compositions": []}}"##;

#[derive(Clone, Copy, PartialEq)]
enum State {
    Free,
    Drawing,
    Held,
}

struct Readback {
    slots: Vec<(wgpu::Texture, u64, State)>,
    queue: wgpu::Queue,
    size: (u32, u32),
}

impl Readback {
    fn new(gpu: &Gpu) -> Self {
        Self::sized(gpu, (W, H))
    }

    fn sized(gpu: &Gpu, (width, height): (u32, u32)) -> Self {
        let slots = (0..RING)
            .map(|_| {
                let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("readback slot"),
                    size: wgpu::Extent3d {
                        width,
                        height,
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
            size: (width, height),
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
        self.size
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
        let (width, height) = self.size;
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(row * height),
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
                    rows_per_image: Some(height),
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
                "slot {slot} is not held at generation {generation}"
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

struct Rig {
    playback: Playback<Readback>,
    frames: mpsc::Receiver<Delivered<Read>>,
}

impl Rig {
    /// The next frame delivered for `request` (earlier requests' frames are released and skipped).
    fn next(&self, request: u64) -> Delivered<Read> {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let d = self.frames.recv_timeout(left).unwrap_or_else(|_| {
                panic!(
                    "no frame for request {request}: {:?}",
                    self.playback.failure()
                )
            });
            self.playback.release(d.frame.slot, d.frame.generation);
            if d.request == request {
                return d;
            }
        }
    }
}

fn spec(has_audio: bool, path: PathBuf) -> MediaViewerSpec {
    MediaViewerSpec {
        media_id: "m".into(),
        path,
        frames: FRAMES,
        rate: Rate::new(30, 1),
        size: (W, H),
        has_audio,
        render_size: (W, H),
    }
}

fn viewer(gpu: &Gpu, spec: &MediaViewerSpec) -> Rig {
    let (tx, frames) = mpsc::channel();
    let playback = EngineApi::spawn_media_viewer(
        gpu.clone(),
        spec,
        Readback::sized(gpu, spec.render_size()),
        Arc::new(ColorSpaceRegistry::with_defaults()),
        None,
        move |d| {
            let _ = tx.send(d);
        },
    )
    .expect("the viewer opens");
    Rig { playback, frames }
}

fn viewer_with_budget(gpu: &Gpu, spec: &MediaViewerSpec, budget: MemoryBudget) -> Rig {
    let (tx, frames) = mpsc::channel();
    let project = spec.project().expect("viewer project");
    let playback = Playback::spawn_media_viewer(
        gpu.clone(),
        ProjectSetup {
            project,
            files: spec.files(),
            pictures: HashMap::new(),
            size: Some(spec.render_size()),
            stage_provider: None,
            disk_cache: None,
        },
        Readback::sized(gpu, spec.render_size()),
        Arc::new(ColorSpaceRegistry::with_defaults()),
        budget,
        spec.has_audio,
        move |d| {
            let _ = tx.send(d);
        },
    )
    .expect("the bounded viewer opens");
    Rig { playback, frames }
}

/// Waits for the reverse audio mixer thread to render at least one audible chunk while the
/// deterministic reverse gate holds the playhead open (preventing any race with wall-clock EOF).
fn wait_reverse_peak(playback: &Playback<Readback>, min_peak: f32) -> f32 {
    let deadline = Instant::now() + WAIT;
    loop {
        let peak = playback.audio_telemetry().peak_l;
        if peak > min_peak {
            return peak;
        }
        assert!(
            Instant::now() < deadline,
            "reverse audio never reached peak > {min_peak} (last peak {peak})"
        );
        std::thread::yield_now();
    }
}

fn program(gpu: &Gpu) -> Rig {
    let (tx, frames) = mpsc::channel();
    let playback = Playback::spawn_project(
        gpu.clone(),
        ProjectSetup {
            project: Project::parse(PROGRAM).expect("project"),
            files: HashMap::from([("m".to_string(), clip())]),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
            disk_cache: None,
        },
        Readback::new(gpu),
        move |d| {
            let _ = tx.send(d);
        },
    )
    .expect("the program opens");
    Rig { playback, frames }
}

fn counts() -> (usize, usize, usize) {
    (
        editor_engine::playback::live_threads(),
        editor_media::decode::live_decoders(),
        editor_gpu::interop::live_leases(),
    )
}

fn wait_for_counts(baseline: (usize, usize, usize)) {
    let deadline = Instant::now() + WAIT;
    while counts() != baseline {
        assert!(
            Instant::now() < deadline,
            "counts {:?} never returned to {baseline:?}",
            counts()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn gpu_a_viewer_draws_source_frame_n_like_the_program_and_closes_to_baseline() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    headless_audio();
    let gpu = Gpu::new(false).expect("gpu");
    let baseline = counts();
    let rig = viewer(&gpu, &spec(false, clip()));
    let reference = program(&gpu);
    let mut previous: Option<Vec<u8>> = None;
    let mut frame_17: Option<Vec<u8>> = None;
    let mut frame_30: Option<Vec<u8>> = None;
    for n in [0_usize, 1, 17, 59, 30] {
        let request = rig.playback.request(Request::Seek(n)).expect("seek");
        let got = rig.next(request);
        assert_eq!(got.n, n);
        let want_request = reference.playback.request(Request::Seek(n)).expect("seek");
        let want = reference.next(want_request);
        assert!(
            got.frame.pixels == want.frame.pixels,
            "viewer frame {n} is the program's frame {n}"
        );
        if let Some(prev) = &previous {
            assert!(
                prev != &got.frame.pixels,
                "the fixture's frames differ, so the comparison means something"
            );
        }
        if n == 17 {
            frame_17 = Some(got.frame.pixels.clone());
        } else if n == 30 {
            frame_30 = Some(got.frame.pixels.clone());
        }
        previous = Some(got.frame.pixels);
    }
    drop(reference);
    // Guard against the stale `stream.before` regression: seeking directly to 30 on a fresh
    // program must match the `17 -> 59 -> 30` backward-seeked frame 30, and differ from frame 17.
    let direct = program(&gpu);
    let direct_req = direct.playback.request(Request::Seek(30)).expect("seek 30");
    let direct_30 = direct.next(direct_req).frame.pixels;
    drop(direct);
    assert!(
        frame_30.as_ref() == Some(&direct_30),
        "backward-seeked frame 30 after 17 -> 59 -> 30 must match a fresh direct seek to frame 30"
    );
    assert!(
        frame_30 != frame_17,
        "backward-seeked frame 30 must not be stale frame 17"
    );
    let request = rig
        .playback
        .request(Request::Play { from: 50 })
        .expect("play");
    let played: Vec<usize> = (0..10).map(|_| rig.next(request).n).collect();
    assert_eq!(played, (50..60).collect::<Vec<_>>());
    drop(rig);
    wait_for_counts(baseline);
}

#[test]
fn gpu_a_viewer_plays_backwards_to_frame_zero_and_any_request_ends_it() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    headless_audio();
    let gpu = Gpu::new(false).expect("gpu");
    let baseline = counts();
    let rig = viewer(&gpu, &spec(false, clip()));
    rig.playback.enable_deterministic_reverse();
    for speed in [1_u32, 2, 4] {
        let request = rig
            .playback
            .request(Request::Reverse { from: 20, speed })
            .expect("reverse");
        assert!(rig.playback.reverse_active());
        let mut seen = vec![rig.next(request).n];
        assert_eq!(seen[0], 20, "a reverse play shows its first frame at once");
        let mut f = 20_usize;
        while f > 0 {
            f = f.saturating_sub(speed as usize);
            rig.playback.step_reverse(Some(f));
            seen.push(rig.next(request).n);
        }
        assert_eq!(*seen.last().unwrap(), 0);
        assert!(
            seen.windows(2).all(|w| w[1] < w[0]),
            "speed {speed}: {seen:?} only goes back"
        );
        rig.playback.step_reverse(None);
        assert!(
            rig.playback.wait_reverse_stopped(WAIT),
            "the reverse play never ended"
        );
        let telemetry = rig.playback.audio_telemetry();
        assert!(!telemetry.playing);
    }
    let request = rig
        .playback
        .request(Request::Reverse { from: 59, speed: 1 })
        .expect("reverse");
    assert_eq!(rig.next(request).n, 59);
    let reverse = rig.playback.audio_telemetry();
    assert!(
        reverse.playing && reverse.headless,
        "the telemetry follows the reverse clock"
    );
    let seek = rig.playback.request(Request::Seek(40)).expect("seek");
    assert!(
        !rig.playback.reverse_active(),
        "a seek ends the reverse play"
    );
    assert_eq!(rig.next(seek).n, 40);
    assert!(
        rig.playback
            .request(Request::Reverse { from: 10, speed: 3 })
            .is_err()
    );
    assert!(
        rig.playback
            .request(Request::Reverse { from: 60, speed: 1 })
            .is_err()
    );
    drop(rig);
    wait_for_counts(baseline);
}

#[test]
fn gpu_viewers_take_parked_kit_sets_and_park_them_back_up_to_one_per_viewer_key() {
    let _turn = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    headless_audio();
    let gpu = Gpu::new(false).expect("gpu");
    let parked = || editor_engine::playback::parked_project_kits(&gpu);
    let settled = || {
        let deadline = Instant::now() + WAIT;
        loop {
            let (ready, warming) = parked();
            if !warming {
                return ready;
            }
            assert!(
                Instant::now() < deadline,
                "a kit set never finished compiling"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let color_spaces = || Arc::new(ColorSpaceRegistry::with_defaults());
    editor_engine::playback::prewarm_project_kits(&gpu, color_spaces()).expect("prewarm");
    assert_eq!(parked(), (1, false));

    let spec = spec(false, clip());
    let mut open = Vec::new();
    for _ in 0..3 {
        open.push(viewer(&gpu, &spec));
        assert_eq!(
            settled(),
            1,
            "taking the last set compiles the next in the background"
        );
    }
    drop(open);
    assert_eq!(settled(), 3, "closing parks them back, one per viewer key");
    let fourth = viewer(&gpu, &spec);
    assert_eq!(
        parked(),
        (2, false),
        "a parked set is taken, nothing compiles"
    );
    drop(fourth);
    assert_eq!(parked(), (3, false));

    let other = Gpu::new(false).expect("a second device");
    editor_engine::playback::prewarm_project_kits(&other, color_spaces()).expect("prewarm");
    assert_eq!(
        editor_engine::playback::parked_project_kits(&other),
        (1, false)
    );
    assert_eq!(parked(), (0, false), "another device's sets are dropped");
}

fn tone(dir: &std::path::Path) -> PathBuf {
    let path = dir.join("tone.wav");
    let rate = 48_000_u32;
    let frames = 2 * rate as usize;
    let bytes = (frames * 4) as u32;
    let mut data = Vec::with_capacity(44 + frames * 4);
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&(36 + bytes).to_le_bytes());
    data.extend_from_slice(b"WAVEfmt ");
    data.extend_from_slice(&16_u32.to_le_bytes());
    data.extend_from_slice(&1_u16.to_le_bytes());
    data.extend_from_slice(&2_u16.to_le_bytes());
    data.extend_from_slice(&rate.to_le_bytes());
    data.extend_from_slice(&(rate * 4).to_le_bytes());
    data.extend_from_slice(&4_u16.to_le_bytes());
    data.extend_from_slice(&16_u16.to_le_bytes());
    data.extend_from_slice(b"data");
    data.extend_from_slice(&bytes.to_le_bytes());
    for i in 0..frames {
        let v =
            ((i as f64 * 440.0 * std::f64::consts::TAU / 48_000.0).sin() * 0.5 * 32767.0) as i16;
        data.extend_from_slice(&v.to_le_bytes());
        data.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(&path, data).expect("wav");
    path
}

/// The program project with the 440 Hz tone on an audio track under the testsrc2 picture.
fn program_with_tone() -> Project {
    let mut json: serde_json::Value = serde_json::from_str(PROGRAM).expect("json");
    json["timeline"]["tracks"]
        .as_array_mut()
        .expect("tracks")
        .push(serde_json::json!({"id": "a", "kind": "audio", "visible": true, "muted": false, "solo": false,
            "volume": 0, "order": 1, "items": []}));
    json["timeline"]["items"]
        .as_array_mut()
        .expect("items")
        .push(serde_json::json!({"id": "t", "trackId": "a", "from": 0, "durationInFrames": 60, "type": "audio",
            "mediaId": "tone", "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1, "volume": 0}));
    Project::parse(&json.to_string()).expect("project")
}

/// A media viewer on a file that carries both picture and sound mixes the file's own audio stream when it plays
/// backwards; the file is written by the engine's exporter from testsrc2 and the tone.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn gpu_a_viewer_with_audio_plays_its_file_backwards_with_sound_and_closes_to_baseline_at_once() {
    use editor_engine::export::{
        ExportAudioCodec, ExportCodec, ExportOptions, export_project_with_options,
    };
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    headless_audio();
    let gpu = Gpu::new(false).expect("gpu");
    let dir = std::env::temp_dir().join(format!("media-viewer-av-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let audio = tone(&dir);
    let av = dir.join("av.mp4");
    let options = ExportOptions {
        codec: ExportCodec::H264,
        audio_codec: ExportAudioCodec::Aac,
        bits_per_pixel: 0.25,
        bit_rate: None,
        audio_bit_rate: 192_000,
        size: None,
        hdr: None,
        no_edit_list: false,
    };
    export_project_with_options(
        &gpu,
        &program_with_tone().into_render(),
        HashMap::from([("m".to_string(), clip()), ("tone".to_string(), audio)]),
        0..FRAMES as i64,
        &av,
        &options,
        &std::sync::atomic::AtomicBool::new(false),
        |_| {},
    )
    .expect("the exporter writes the picture and sound file");
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    let baseline = counts();
    let rig = viewer(&gpu, &spec(true, av));
    rig.playback.enable_deterministic_reverse();
    let request = rig
        .playback
        .request(Request::Reverse { from: 45, speed: 2 })
        .expect("reverse");
    assert_eq!(rig.next(request).n, 45);
    let mut peak = wait_reverse_peak(&rig.playback, 0.1);
    for f in [43_usize, 41, 39, 37] {
        rig.playback.step_reverse(Some(f));
        assert_eq!(rig.next(request).n, f);
        peak = peak.max(rig.playback.audio_telemetry().peak_l);
    }
    rig.playback.step_reverse(None);
    assert!(
        rig.playback.wait_reverse_stopped(WAIT),
        "the reverse play never ended"
    );
    assert!(
        peak > 0.1,
        "the viewer's reverse play mixed the file's own sound (peak {peak})"
    );
    drop(rig);
    assert_eq!(
        counts(),
        baseline,
        "closing a viewer joins its threads and frees its decoders before it returns"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// An audio-only file (the WAV tone) on a media viewer: no picture, no video decoder, a cleared 2x2 frame per tick so
/// the presenter keeps its clock; forward play sounds, and J at 1x, 2x and 4x plays the sound backwards.
#[test]
fn gpu_an_audio_only_viewer_plays_its_sound_forward_and_backwards_and_closes_to_baseline() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    headless_audio();
    let gpu = Gpu::new(false).expect("gpu");
    let dir = std::env::temp_dir().join(format!("media-viewer-audio-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let audio_only = MediaViewerSpec {
        size: (0, 0),
        ..spec(true, tone(&dir))
    };
    let baseline = counts();
    let rig = viewer(&gpu, &audio_only);
    assert_eq!(rig.playback.size(), (2, 2));
    assert_eq!(
        counts().1,
        baseline.1,
        "an audio-only viewer opens no video decoder"
    );

    let seek = rig.playback.request(Request::Seek(0)).expect("seek");
    let still = rig.next(seek);
    assert_eq!(still.n, 0);
    assert!(
        still.frame.pixels[..8]
            .chunks(4)
            .all(|px| px[..3] == [0, 0, 0]),
        "the picture is the cleared canvas: {:?}",
        &still.frame.pixels[..8]
    );

    let play = rig
        .playback
        .request(Request::Play { from: 0 })
        .expect("play");
    let played: Vec<usize> = (0..15).map(|_| rig.next(play).n).collect();
    assert_eq!(played, (0..15).collect::<Vec<_>>());
    // The producer draws ahead of the clock; the audio clock runs in real time.
    let deadline = Instant::now() + WAIT;
    let mut forward_peak = 0.0_f32;
    let mut forward_clock = Vec::new();
    while forward_clock.last().is_none_or(|&frame| frame < 15) {
        let telemetry = rig.playback.audio_telemetry();
        forward_peak = forward_peak.max(telemetry.peak_l);
        if telemetry.playing {
            forward_clock.push(telemetry.frame);
        }
        while let Ok(d) = rig.frames.try_recv() {
            rig.playback.release(d.frame.slot, d.frame.generation);
        }
        assert!(
            Instant::now() < deadline,
            "the forward audio clock never reached frame 15"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        forward_clock.windows(2).all(|w| w[1] >= w[0]),
        "the forward audio clock only goes forward: {forward_clock:?}"
    );
    assert!(
        forward_peak > 0.1,
        "forward play sounds the tone (peak {forward_peak})"
    );
    rig.playback.request(Request::Stop).expect("stop");
    rig.playback.enable_deterministic_reverse();

    for speed in [1_u32, 2, 4] {
        let request = rig
            .playback
            .request(Request::Reverse { from: 45, speed })
            .expect("reverse");
        let mut shown = vec![rig.next(request).n];
        assert_eq!(shown[0], 45);
        let mut peak = wait_reverse_peak(&rig.playback, 0.1);
        let first_telemetry = rig.playback.audio_telemetry();
        assert!(first_telemetry.playing);
        let mut clock = vec![first_telemetry.frame];
        for step in 1_usize..=5 {
            let f = 45_usize.saturating_sub(step * speed as usize);
            rig.playback.step_reverse(Some(f));
            shown.push(rig.next(request).n);
            let telemetry = rig.playback.audio_telemetry();
            assert!(telemetry.playing);
            peak = peak.max(telemetry.peak_l);
            clock.push(telemetry.frame);
        }
        rig.playback.step_reverse(None);
        assert!(
            rig.playback.wait_reverse_stopped(WAIT),
            "speed {speed}: the reverse play never ended"
        );
        assert!(
            peak > 0.1,
            "speed {speed}: the reverse play sounds the tone (peak {peak})"
        );
        assert!(
            clock.windows(2).all(|w| w[1] <= w[0]) && clock.first() > clock.last(),
            "speed {speed}: the reverse audio clock only goes back: {clock:?}"
        );
        assert!(
            shown.windows(2).all(|w| w[1] < w[0]) && shown.len() > 2,
            "speed {speed}: the presented frames follow it back: {shown:?}"
        );
    }
    drop(rig);
    assert_eq!(
        counts(),
        baseline,
        "closing an audio-only viewer joins its threads before it returns"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn gpu_the_program_meters_its_reverse_audio_and_its_thread_ends_with_it() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    headless_audio();
    let gpu = Gpu::new(false).expect("gpu");
    let dir = std::env::temp_dir().join(format!("media-viewer-tone-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let audio = tone(&dir);
    let baseline = counts();
    let (tx, frames) = mpsc::channel();
    let playback = Playback::spawn_project(
        gpu.clone(),
        ProjectSetup {
            project: program_with_tone(),
            files: HashMap::from([("m".to_string(), clip()), ("tone".to_string(), audio)]),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
            disk_cache: None,
        },
        Readback::new(&gpu),
        move |d| {
            let _ = tx.send(d);
        },
    )
    .expect("the program opens");
    let rig = Rig { playback, frames };
    rig.playback.enable_deterministic_reverse();
    let request = rig
        .playback
        .request(Request::Reverse { from: 45, speed: 2 })
        .expect("reverse");
    assert_eq!(rig.next(request).n, 45);
    let peak = wait_reverse_peak(&rig.playback, 0.1);
    rig.playback.step_reverse(Some(43));
    assert_eq!(rig.next(request).n, 43);
    rig.playback.step_reverse(None);
    assert!(
        rig.playback.wait_reverse_stopped(WAIT),
        "the reverse play never ended"
    );
    assert!(peak > 0.1, "the reverse play mixed the tone (peak {peak})");
    assert_eq!(
        counts().0,
        baseline.0 + 3,
        "producer, delivery and reverse threads while open"
    );
    drop(rig);
    wait_for_counts(baseline);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn gpu_viewer_gop_cache_reuses_decoded_gops_on_backward_step_and_respects_memory_budget() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    headless_audio();
    let gpu = Gpu::new(false).expect("gpu");
    let baseline = counts();

    // Part 1: Full-clip backward step across 6 GOPs (keyframe every 10 frames) hits the GOP cache
    // instead of re-decoding O(GOP^2) frames, and prefetches the previous GOP in the background
    // once stepping crosses the midpoint of the current cached GOP.
    let rig = viewer(&gpu, &spec(false, clip()));
    for n in (54..FRAMES).rev() {
        let req = rig.playback.request(Request::Seek(n)).expect("seek");
        assert_eq!(rig.next(req).n, n);
    }
    // Frame 54 crosses the first half of GOP [50..=58], queueing background prefetch of GOP [40..=49].
    let prefetch_deadline = Instant::now() + WAIT;
    while rig.playback.gop_cache_stats().prefetched_gops < 1 {
        assert!(
            Instant::now() < prefetch_deadline,
            "crossing the GOP midpoint never prefetched the previous GOP: {:?}",
            rig.playback.gop_cache_stats()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let before_boundary = rig.playback.gop_cache_stats();
    for n in (48..54).rev() {
        let req = rig.playback.request(Request::Seek(n)).expect("seek");
        assert_eq!(rig.next(req).n, n);
    }
    let after_boundary = rig.playback.gop_cache_stats();
    assert_eq!(
        after_boundary.misses, before_boundary.misses,
        "crossing GOP boundary 50 -> 49 hit the prefetched GOP without a foreground miss: before={before_boundary:?} after={after_boundary:?}"
    );
    for n in (0..48).rev() {
        let req = rig.playback.request(Request::Seek(n)).expect("seek");
        assert_eq!(rig.next(req).n, n);
    }
    let stats = rig.playback.gop_cache_stats();
    assert!(
        stats.hits >= 50,
        "backward stepping 60 frames across 10-frame GOPs should hit cache >=50 times: {stats:?}"
    );
    assert!(
        stats.decoded_frames <= 80,
        "GOP cache should decode ~1x frames instead of O(GOP^2) (~330): {stats:?}"
    );
    assert!(
        stats.prefetched_gops >= 1,
        "stepping past GOP midpoints should prefetch previous GOPs: {stats:?}"
    );
    drop(rig);
    wait_for_counts(baseline);

    // Part 2: Tight MemoryBudget caps resident GOP cache bytes at or below `video_frame_cache_bytes`.
    let frame_bytes = (W as usize) * (H as usize) * 4;
    let max_cached_frames = 12;
    let tight = MemoryBudget {
        video_frame_cache_bytes: frame_bytes * max_cached_frames,
        ..MemoryBudget::for_gpu(&gpu)
    };
    let bounded = viewer_with_budget(&gpu, &spec(false, clip()), tight);
    for n in (0..FRAMES).rev() {
        let req = bounded.playback.request(Request::Seek(n)).expect("seek");
        assert_eq!(bounded.next(req).n, n);
        let st = bounded.playback.gop_cache_stats();
        assert!(
            st.cached_bytes <= tight.video_frame_cache_bytes,
            "frame {n}: cached_bytes {} exceeded budget {}",
            st.cached_bytes,
            tight.video_frame_cache_bytes
        );
        assert!(
            st.cached_frames <= max_cached_frames,
            "frame {n}: cached_frames {} exceeded {max_cached_frames}",
            st.cached_frames
        );
    }
    let final_stats = bounded.playback.gop_cache_stats();
    assert!(
        final_stats.hits >= 45,
        "even a 12-frame budget keeps the active 10-frame GOP resident: {final_stats:?}"
    );
    drop(bounded);
    wait_for_counts(baseline);
}

#[test]
fn gpu_two_up_trim_viewers_step_backward_with_exact_frame_accuracy() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    headless_audio();
    let gpu = Gpu::new(false).expect("gpu");
    let baseline = counts();

    // Two concurrent trim viewers at reduced render size (2-up trim preview): left uses the
    // closed-GOP clip and right uses the open-GOP B-frame clip.
    let render_size = (128, 72);
    let left_spec = MediaViewerSpec {
        render_size,
        ..spec(false, clip())
    };
    let right_spec = MediaViewerSpec {
        render_size,
        ..spec(false, bframes_clip())
    };

    // Reference forward decode at render_size for both clips.
    let forward_pixels = |s: &MediaViewerSpec| -> Vec<Vec<u8>> {
        let r = viewer(&gpu, s);
        let mut frames = Vec::with_capacity(FRAMES);
        for n in 0..FRAMES {
            let req = r.playback.request(Request::Seek(n)).expect("forward seek");
            let got = r.next(req);
            assert_eq!(got.n, n);
            frames.push(got.frame.pixels);
        }
        frames
    };
    let left_forward = forward_pixels(&left_spec);
    let right_forward = forward_pixels(&right_spec);
    wait_for_counts(baseline);

    // Step both 2-up viewers backward concurrently across multiple GOP boundaries (frames 42 -> 18).
    let left = viewer(&gpu, &left_spec);
    let right = viewer(&gpu, &right_spec);
    for n in (18_usize..=42).rev() {
        let lr = left.playback.request(Request::Seek(n)).expect("left seek");
        let rr = right
            .playback
            .request(Request::Seek(n))
            .expect("right seek");
        let lg = left.next(lr);
        let rg = right.next(rr);
        assert_eq!(lg.n, n);
        assert_eq!(rg.n, n);
        assert!(
            lg.frame.pixels == left_forward[n],
            "left 2-up viewer backward frame {n} must match forward decode bit-for-bit"
        );
        assert!(
            rg.frame.pixels == right_forward[n],
            "right B-frame 2-up viewer backward frame {n} must match forward decode bit-for-bit"
        );
    }
    let left_stats = left.playback.gop_cache_stats();
    let right_stats = right.playback.gop_cache_stats();
    assert!(
        left_stats.hits >= 15 && right_stats.hits >= 15,
        "both 2-up trim viewers hit their GOP caches on backward stepping: left={left_stats:?} right={right_stats:?}"
    );
    drop(left);
    drop(right);
    wait_for_counts(baseline);
}
