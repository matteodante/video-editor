#[cfg(test)]
use super::delivery::{DeliveryTarget, handle_delivery};
use super::kits::ProjectKits;
use super::maker::ProjectMaker;
use super::producer::{Gone, Producer};
use super::*;
use crate::color_kit::OutputTarget;
use crate::lottie::LottieKit;
use crate::player::{EngineError, PICTURE, texture};
use crate::ram_cache::RamPreviewState;
use crate::render_graph::{Scene3dViewOptions, TwoTierNodeCache};
use crate::schedule::{Request, Span};
use crate::video::Videos;
use editor_core::project::Project;
use editor_gpu::color::{ColorSpaceRegistry, YuvToLinear};
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_gpu::scopes::ScopeMode;
use editor_gpu::viewport::{FramePresenter, PresentError, Target};
use editor_gpu::working::WorkingFormat;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

pub(super) struct DummyPresenter {
    slots: Vec<(wgpu::Texture, u64, bool)>,
    fail_deliver: bool,
}

impl DummyPresenter {
    pub(super) fn new(gpu: &Gpu, count: usize) -> Self {
        let slots = (0..count)
            .map(|_| {
                let t = texture(
                    gpu,
                    (16, 16),
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                );
                (t, 0, false)
            })
            .collect();
        Self {
            slots,
            fail_deliver: false,
        }
    }
}

impl FramePresenter for DummyPresenter {
    type Delivery = (usize, u64);

    fn format(&self) -> wgpu::TextureFormat {
        PICTURE
    }

    fn size(&self) -> (u32, u32) {
        (16, 16)
    }

    fn acquire(&mut self) -> Option<Target> {
        let slot = self.slots.iter().position(|s| !s.2)?;
        let s = &mut self.slots[slot];
        s.1 += 1;
        s.2 = true;
        Some(Target {
            slot,
            generation: s.1,
            texture: s.0.clone(),
        })
    }

    fn deliver(
        &mut self,
        _device: &wgpu::Device,
        slot: usize,
        _after: wgpu::SubmissionIndex,
    ) -> Result<Self::Delivery, PresentError> {
        if self.fail_deliver {
            return Err(PresentError("deliver failed".into()));
        }
        Ok((slot, self.slots[slot].1))
    }

    fn release(&mut self, slot: usize, generation: u64) -> Result<(), PresentError> {
        let s = &mut self.slots[slot];
        if s.1 != generation || !s.2 {
            return Err(PresentError("not out".into()));
        }
        s.2 = false;
        Ok(())
    }

    fn cancel(&mut self, slot: usize) -> Result<(), PresentError> {
        self.slots[slot].2 = false;
        Ok(())
    }

    fn held(&self) -> usize {
        self.slots.iter().filter(|s| s.2).count()
    }
}

struct FailingMaker;

impl Maker for FailingMaker {
    fn render(
        &mut self,
        _encoder: &mut wgpu::CommandEncoder,
        n: usize,
        _picture: &wgpu::Texture,
    ) -> Result<(), EngineError> {
        Err(EngineError(format!("boom at {n}")))
    }

    fn submitted(&mut self, _queue: &wgpu::Queue) {}
    fn abandoned(&mut self, _queue: &wgpu::Queue) {}
    fn reseeks(&self) -> usize {
        0
    }
}

fn dummy_submission(gpu: &Gpu) -> wgpu::SubmissionIndex {
    let enc = gpu.device.create_command_encoder(&Default::default());
    gpu.queue.submit([enc.finish()])
}

#[test]
fn delivery_errors_handle_video_deadlock_and_keep_scope_nonfatal() {
    let gpu = Gpu::new(false).expect("gpu");
    let presenter = Mutex::new(DummyPresenter::new(&gpu, 1));
    let scope_presenter = Mutex::new(DummyPresenter::new(&gpu, 1));
    let shared = Shared::default();

    let scope_target = scope_presenter.lock().unwrap().acquire().unwrap();
    let mut frames = Vec::new();
    let mut scopes = Vec::new();
    {
        let mut ctx = DeliveryTarget {
            device: &gpu.device,
            presenter: &presenter,
            scope_presenter: Some(&scope_presenter),
            shared: &shared,
            ram_cache: None,
            ram_state: None,
            readback_pool: None,
            ram_worker: None,
            on_frame: |f: Delivered<(usize, u64)>| frames.push(f.n),
            on_scope: |s: ScopeDelivered<(usize, u64)>| scopes.push(s.mode),
        };
        let keep = handle_delivery(
            Delivery::Scope {
                mode: ScopeMode::Parade,
                slot: scope_target.slot,
                submission: dummy_submission(&gpu),
            },
            &mut ctx,
            |_dev, _sub| Err("scope poll error".into()),
        );
        assert!(keep, "scope poll error must not stop video delivery");
        assert_eq!(scope_presenter.lock().unwrap().held(), 0);
        assert!(!shared.delivery_dead.load(Ordering::Acquire));

        let video_target = presenter.lock().unwrap().acquire().unwrap();
        let keep2 = handle_delivery(
            Delivery::Video {
                n: 3,
                tick: 0,
                revision: 0,
                request: 1,
                slot: video_target.slot,
                submission: dummy_submission(&gpu),
                from_cache: false,
                readback: None,
            },
            &mut ctx,
            |_dev, _sub| Ok(()),
        );
        assert!(keep2);
        presenter
            .lock()
            .unwrap()
            .release(video_target.slot, video_target.generation)
            .unwrap();
    }
    assert_eq!(frames, vec![3]);

    let t2 = presenter.lock().unwrap().acquire().unwrap();
    let mut ctx2 = DeliveryTarget {
        device: &gpu.device,
        presenter: &presenter,
        scope_presenter: Some(&scope_presenter),
        shared: &shared,
        ram_cache: None,
        ram_state: None,
        readback_pool: None,
        ram_worker: None,
        on_frame: |_: Delivered<(usize, u64)>| {},
        on_scope: |_: ScopeDelivered<(usize, u64)>| {},
    };
    let keep3 = handle_delivery(
        Delivery::Video {
            n: 4,
            tick: 1,
            revision: 0,
            request: 1,
            slot: t2.slot,
            submission: dummy_submission(&gpu),
            from_cache: false,
            readback: None,
        },
        &mut ctx2,
        |_dev, _sub| Err("device lost".into()),
    );
    assert!(!keep3);
    assert_eq!(presenter.lock().unwrap().held(), 0);
    assert!(shared.delivery_dead.load(Ordering::Acquire));

    let _held = presenter.lock().unwrap().acquire().unwrap();
    let importer = Importer::new(&gpu).unwrap();
    let to_code = YuvToLinear::new(&gpu.device, WorkingFormat::Float16);
    let (_msg_tx, msg_rx) = mpsc::channel();
    let (del_tx, _del_rx) = mpsc::channel();
    let mut producer = Producer::new(
        &gpu,
        &importer,
        &to_code,
        Box::new(FailingMaker),
        (16, 16),
        10,
        &presenter,
        msg_rx,
        del_tx,
        &shared,
    );
    assert!(matches!(producer.acquire(), Err(Gone)));
}

#[test]
fn speculative_ahead_failure_does_not_fail_playback() {
    let gpu = Gpu::new(false).expect("gpu");
    let presenter = Mutex::new(DummyPresenter::new(&gpu, 2));
    let shared = Shared::default();
    let importer = Importer::new(&gpu).unwrap();
    let to_code = YuvToLinear::new(&gpu.device, WorkingFormat::Float16);
    let (_msg_tx, msg_rx) = mpsc::channel();
    let (del_tx, _del_rx) = mpsc::channel();
    let mut producer = Producer::new(
        &gpu,
        &importer,
        &to_code,
        Box::new(FailingMaker),
        (16, 16),
        10,
        &presenter,
        msg_rx,
        del_tx,
        &shared,
    );

    producer.ahead(5);
    assert_eq!(*shared.failure.lock().unwrap(), None);

    let _ = producer.still(5);
    assert!(shared.failure.lock().unwrap().is_some());
}

#[test]
fn request_validation_checks_bounds_and_numbering_before_audio() {
    let gpu = Gpu::new(false).expect("gpu");
    let presenter = DummyPresenter::new(&gpu, 2);
    let json = r#"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 16, "height": 16, "fps": 24 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "audio", "order": 0, "muted": false, "solo": false, "items": [] }],
            "items": [{
                "id": "a0", "trackId": "t0", "from": 0, "durationInFrames": 48,
                "type": "audio", "mediaId": "m0", "volume": 0
            }]
        }
    }"#;
    let project = Project::parse(json).expect("parse project");
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project,
            files: HashMap::new(),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
            disk_cache: None,
        },
        presenter,
        |_| {},
    )
    .expect("spawn project");

    assert!(
        playback
            .request(Request::PlaySpan(Span {
                from: 9999,
                ..Span::from(9999)
            }))
            .is_err()
    );
    assert!(!playback.audio_telemetry().playing);

    assert!(playback.request_numbered(Request::Seek(0), 5).is_ok());
    assert!(
        playback
            .request_numbered(Request::Play { from: 0 }, 5)
            .is_err()
    );
    std::thread::sleep(Duration::from_millis(20));
    assert!(
        !playback.audio_telemetry().playing,
        "rejected request number must not start audio"
    );
}

#[test]
fn project_maker_caches_unchanged_png_paths_and_prunes_removed_ids() {
    let dir = std::env::temp_dir().join(format!(
        "dcs_pm_png_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let png_a = dir.join("a.png");
    let png_b = dir.join("b.png");

    let write_png = |path: &std::path::Path, rgba: [u8; 4]| {
        let data: Vec<u8> = rgba.into_iter().cycle().take(2 * 2 * 4).collect();
        editor_media::picture::write_rgba8_png(path, 2, 2, &data).unwrap();
    };
    write_png(&png_a, [255, 0, 0, 255]);
    write_png(&png_b, [0, 255, 0, 255]);

    let gpu = Gpu::new(false).expect("gpu");
    let importer = Importer::new(&gpu).expect("importer");
    let color_spaces = Arc::new(ColorSpaceRegistry::with_defaults());
    let kits = ProjectKits::compile(&gpu, color_spaces.clone(), WorkingFormat::Float16).unwrap();
    let offline_slate = crate::scene::offline_slate_picture(&gpu.device, &gpu.queue);
    let videos = Videos::new(&gpu.device, &gpu.queue, &importer, HashMap::new());
    let project = Project::parse(
        r#"{"schemaVersion":"2.1","id":"p","name":"p","metadata":{"width":16,"height":16,"fps":30},"timeline":{"tracks":[],"items":[]}}"#,
    )
    .unwrap();

    let mut maker = ProjectMaker {
        gpu: &gpu,
        device: &gpu.device,
        queue: &gpu.queue,
        kits: &kits,
        switched: None,
        color_spaces,
        texture_pool_bytes: 64 * 1024 * 1024,
        videos: &videos,
        retime: crate::retime::RetimePasses::for_preview(WorkingFormat::Float16),
        node_cache: TwoTierNodeCache::with_vram_budget(64 * 1024 * 1024),
        lotties: LottieKit::new(HashMap::new()),
        stage_provider: None,
        last_prewarms: Vec::new(),
        last_prewarm_playhead: 0,
        project: project.clone().into_render(),
        revision: 0,
        pictures: HashMap::new(),
        picture_paths: HashMap::new(),
        picture_svg_targets: HashMap::new(),
        svg_cache: crate::svg_targets::SvgRasterCache::new(),
        offline_slate,
        size: (16, 16),
        color: None,
        failed_color: None,
        shared: None,
        camera_view: Scene3dViewOptions::default(),
        multicam_layout: None,
        playing_mode: false,
        output: OutputTarget::Sdr,
        hdr_view: false,
    };

    maker
        .update(
            1,
            project.clone().into_render(),
            HashMap::from([("img".into(), png_a.clone())]),
        )
        .unwrap();
    assert!(maker.pictures.contains_key("img"));
    assert_eq!(maker.picture_paths.get("img"), Some(&png_a));

    std::fs::write(&png_a, b"not a png").unwrap();
    maker
        .update(
            2,
            project.clone().into_render(),
            HashMap::from([("img".into(), png_a.clone())]),
        )
        .unwrap();
    assert!(
        maker.pictures.contains_key("img"),
        "unchanged path must not re-read disk"
    );

    maker
        .update(
            3,
            project.clone().into_render(),
            HashMap::from([("img".into(), png_b.clone())]),
        )
        .unwrap();
    assert!(maker.pictures.contains_key("img"));
    assert_eq!(maker.picture_paths.get("img"), Some(&png_b));

    maker
        .update(4, project.clone().into_render(), HashMap::new())
        .unwrap();
    assert!(!maker.pictures.contains_key("img"));
    assert!(!maker.picture_paths.contains_key("img"));

    // Switching the project to float32 compiles float32 kits next to the opened ones and draws with them on the
    // same half-float canvas; switching back drops them.
    let mut float32 = project.clone();
    float32.working_format = WorkingFormat::Float32;
    maker
        .update(5, float32.into_render(), HashMap::new())
        .unwrap();
    assert_eq!(maker.kits().working, WorkingFormat::Float32);
    assert_eq!(maker.kits().compositor.working(), WorkingFormat::Float32);
    assert_eq!(videos.working_format(), WorkingFormat::Float32);
    let picture = texture(
        &gpu,
        (16, 16),
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    maker.render(&mut encoder, 0, &picture).unwrap();
    gpu.queue.submit([encoder.finish()]);
    maker.submitted(&gpu.queue);
    maker
        .update(6, project.into_render(), HashMap::new())
        .unwrap();
    assert!(maker.switched.is_none());
    assert_eq!(videos.working_format(), WorkingFormat::Float16);
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();

    let _ = std::fs::remove_dir_all(&dir);
}

struct BgraDummyPresenter {
    size: (u32, u32),
    slots: Vec<(wgpu::Texture, u64, bool)>,
}

impl BgraDummyPresenter {
    fn new(gpu: &Gpu, count: usize) -> Self {
        Self::new_sized(gpu, count, (16, 16))
    }

    fn new_sized(gpu: &Gpu, count: usize, size: (u32, u32)) -> Self {
        let slots = (0..count)
            .map(|_| {
                let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("bgra test presenter"),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Bgra8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                (t, 0, false)
            })
            .collect();
        Self { size, slots }
    }
}

impl FramePresenter for BgraDummyPresenter {
    type Delivery = (usize, u64);

    fn format(&self) -> wgpu::TextureFormat {
        wgpu::TextureFormat::Bgra8Unorm
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn acquire(&mut self) -> Option<Target> {
        let slot = self.slots.iter().position(|s| !s.2)?;
        let s = &mut self.slots[slot];
        s.1 += 1;
        s.2 = true;
        Some(Target {
            slot,
            generation: s.1,
            texture: s.0.clone(),
        })
    }

    fn deliver(
        &mut self,
        _device: &wgpu::Device,
        slot: usize,
        _after: wgpu::SubmissionIndex,
    ) -> Result<Self::Delivery, PresentError> {
        Ok((slot, self.slots[slot].1))
    }

    fn release(&mut self, slot: usize, generation: u64) -> Result<(), PresentError> {
        let s = &mut self.slots[slot];
        if s.1 != generation || !s.2 {
            return Err(PresentError("not out".into()));
        }
        s.2 = false;
        Ok(())
    }

    fn cancel(&mut self, slot: usize) -> Result<(), PresentError> {
        self.slots[slot].2 = false;
        Ok(())
    }

    fn held(&self) -> usize {
        self.slots.iter().filter(|s| s.2).count()
    }
}

#[test]
fn ram_preview_caches_frames_and_deferred_audio_waits_for_matching_request() {
    let gpu = Gpu::new(false).expect("gpu");
    let presenter = BgraDummyPresenter::new(&gpu, 4);
    let json = r##"{
        "schemaVersion": "2.1",
        "id": "p",
        "name": "p",
        "metadata": { "width": 16, "height": 16, "fps": 24, "backgroundColor": "#204060" },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "audio", "order": 0, "muted": false, "solo": false, "items": [] }],
            "items": [{
                "id": "a0", "trackId": "t0", "from": 0, "durationInFrames": 24,
                "type": "audio", "mediaId": "m0", "volume": 0
            }]
        }
    }"##;
    let project = Project::parse(json).expect("parse project");
    let (tx, rx) = mpsc::channel();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project,
            files: HashMap::new(),
            pictures: HashMap::new(),
            size: Some((16, 16)),
            stage_provider: None,
            disk_cache: None,
        },
        presenter,
        move |d| {
            let _ = tx.send((d.n, d.request, d.from_cache, d.frame));
        },
    )
    .expect("spawn project");
    playback.set_audio_sync_deferred(true);

    playback
        .request(Request::RamPreview {
            from: 0,
            end: Some(3),
        })
        .expect("ram preview");
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if playback.cache_status().ram_preview_state == RamPreviewState::Done {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        rx.try_recv().is_err(),
        "ram preview must not deliver frames to presenter"
    );
    assert_eq!(
        playback.held(),
        0,
        "ram preview must hold zero presenter slots"
    );
    let st = playback.cache_status();
    assert_eq!(st.ram_preview_state, RamPreviewState::Done);
    assert_eq!(st.ranges, vec![(0, 3)]);

    let play_req = playback
        .request(Request::PlaySpan(Span {
            from: 0,
            end: Some(3),
            rate: (1, 1),
            repeat: None,
        }))
        .expect("play");
    assert!(!playback.audio_telemetry().playing);
    playback.start_audio_for_request(play_req + 99, None);
    assert!(!playback.audio_telemetry().playing);

    let mut cached_flags = Vec::new();
    for _ in 0..3 {
        let (_, req, from_cache, (slot, generation)) =
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(req, play_req);
        cached_flags.push(from_cache);
        playback.release(slot, generation);
    }
    assert_eq!(cached_flags, vec![true, true, true]);
}

#[test]
fn ram_preview_completes_contiguously_without_dropped_readbacks() {
    let gpu = Gpu::new(false).expect("gpu");
    let presenter = BgraDummyPresenter::new(&gpu, 16);
    let json = r##"{
        "schemaVersion": "2.1",
        "id": "p-contig",
        "name": "p-contig",
        "metadata": { "width": 16, "height": 16, "fps": 30, "backgroundColor": "#102030" },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "muted": false, "solo": false, "items": [] }],
            "items": [{
                "id": "txt0", "trackId": "t0", "from": 0, "durationInFrames": 90,
                "type": "text", "text": "RAM CONTIG", "color": "#ffff00", "fontSize": 8,
                "fontFamily": "Inter", "fontWeight": "bold"
            }]
        }
    }"##;
    let project = Project::parse(json).expect("parse project");
    let (tx, rx) = mpsc::channel();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project,
            files: HashMap::new(),
            pictures: HashMap::new(),
            size: Some((16, 16)),
            stage_provider: None,
            disk_cache: None,
        },
        presenter,
        move |d| {
            let _ = tx.send((d.n, d.request, d.from_cache, d.frame));
        },
    )
    .expect("spawn project");

    for round in 0..3 {
        playback
            .request(Request::RamPreview {
                from: 0,
                end: Some(90),
            })
            .expect("ram preview");
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if playback.cache_status().ram_preview_state == RamPreviewState::Done {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            rx.try_recv().is_err(),
            "round {round} ram preview delivered unexpected presenter frames"
        );
        assert_eq!(
            playback.held(),
            0,
            "round {round} ram preview held presenter slots"
        );
        let st = playback.cache_status();
        assert_eq!(
            st.ram_preview_state,
            RamPreviewState::Done,
            "round {round} did not reach Done"
        );
        assert_eq!(
            st.ranges,
            vec![(0, 90)],
            "round {round} had non-contiguous cached ranges: {:?}",
            st.ranges
        );
        playback.clear_ram_cache();
    }
}

#[test]
fn audio_plan_error_surfaces_on_spawn_and_update() {
    let gpu = Gpu::new(false).expect("gpu");
    let json = r##"{
        "schemaVersion": "2.1",
        "id": "p-audio-err",
        "name": "p-audio-err",
        "metadata": { "width": 16, "height": 16, "fps": 30, "backgroundColor": "#102030" },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "muted": false, "solo": false, "items": [] }],
            "items": [{
                "id": "txt0", "trackId": "t0", "from": 0, "durationInFrames": 30,
                "type": "text", "text": "AUDIO ERR", "color": "#ffff00", "fontSize": 8,
                "fontFamily": "Inter", "fontWeight": "bold"
            }]
        }
    }"##;
    let valid_project = Project::parse(json).expect("parse project");
    let mut bad_project = valid_project.clone();
    bad_project.fps = 0.0;

    let spawn_err = Playback::spawn_project(
        gpu.clone(),
        ProjectSetup {
            project: bad_project.clone(),
            files: HashMap::new(),
            pictures: HashMap::new(),
            size: Some((16, 16)),
            stage_provider: None,
            disk_cache: None,
        },
        BgraDummyPresenter::new(&gpu, 16),
        |_| {},
    )
    .err()
    .expect("spawn_project must reject invalid audio plan instead of falling back to silence");
    assert!(
        spawn_err.to_string().contains("audio plan"),
        "unexpected spawn error: {spawn_err}"
    );

    let playback = Playback::spawn_project(
        gpu.clone(),
        ProjectSetup {
            project: valid_project,
            files: HashMap::new(),
            pictures: HashMap::new(),
            size: Some((16, 16)),
            stage_provider: None,
            disk_cache: None,
        },
        BgraDummyPresenter::new(&gpu, 16),
        |_| {},
    )
    .expect("spawn valid project");

    let update_err = playback
        .update(2, bad_project, HashMap::new())
        .expect_err("update must reject invalid audio plan instead of silently muting");
    assert!(
        update_err.to_string().contains("audio plan"),
        "unexpected update error: {update_err}"
    );
}

#[test]
fn update_rejects_canvas_size_change_synchronously_without_poisoning_producer() {
    let gpu = Gpu::new(false).expect("gpu");
    let json = r##"{
        "schemaVersion": "2.1",
        "metadata": { "width": 640, "height": 360, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{
                "id": "rect0", "trackId": "t0", "from": 0, "durationInFrames": 30,
                "type": "shape", "shapeType": "rectangle", "fillColor": "#33aa55"
            }]
        }
    }"##;
    let initial = Project::parse(json).expect("parse initial project");
    let mut resized = initial.clone();
    resized.width = 360;
    resized.height = 640;

    let playback = Playback::spawn_project(
        gpu.clone(),
        ProjectSetup {
            project: initial.clone(),
            files: HashMap::new(),
            pictures: HashMap::new(),
            size: Some((16, 16)),
            stage_provider: None,
            disk_cache: None,
        },
        BgraDummyPresenter::new(&gpu, 16),
        |_| {},
    )
    .expect("spawn initial project");

    let err = playback
        .update(2, resized, HashMap::new())
        .expect_err("size change must fail synchronously");
    assert!(
        err.to_string()
            .contains("size changed from 640x360 to 360x640"),
        "unexpected error: {err}"
    );
    assert!(
        playback.failure().is_none(),
        "synchronous size rejection must not poison the producer: {:?}",
        playback.failure()
    );
    playback
        .update(3, initial, HashMap::new())
        .expect("subsequent same-size update must still succeed");
    assert!(playback.failure().is_none());
}

#[test]
fn release_immediately_before_stop_leaves_zero_held_slots() {
    let gpu = Gpu::new(false).expect("gpu");
    let json = r##"{
        "schemaVersion": "2.1",
        "id": "p-release-stop",
        "name": "p-release-stop",
        "metadata": { "width": 64, "height": 64, "fps": 30, "backgroundColor": "#102030" },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "muted": false, "solo": false, "items": [] }],
            "items": [{
                "id": "rect0", "trackId": "t0", "from": 0, "durationInFrames": 60,
                "type": "shape", "shapeType": "rectangle", "fillColor": "#33aa55"
            }]
        }
    }"##;
    let project = Project::parse(json).expect("parse project");
    let (tx, rx) = mpsc::channel();
    let mut playback = Playback::spawn_project(
        gpu.clone(),
        ProjectSetup {
            project,
            files: HashMap::new(),
            pictures: HashMap::new(),
            size: Some((16, 16)),
            stage_provider: None,
            disk_cache: None,
        },
        BgraDummyPresenter::new(&gpu, 4),
        move |d| {
            let _ = tx.send(d.frame);
        },
    )
    .expect("spawn project");

    playback.request(Request::Play { from: 0 }).expect("play");
    let mut delivered = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    while delivered.len() < 4 && Instant::now() < deadline {
        if let Ok(frame) = rx.recv_timeout(Duration::from_millis(200)) {
            delivered.push(frame);
        }
    }
    assert_eq!(delivered.len(), 4, "expected ring to fill with 4 frames");
    assert_eq!(playback.held(), 4);

    for (slot, generation) in delivered {
        playback.release(slot, generation);
    }
    playback.stop();

    assert_eq!(
        playback.held(),
        0,
        "direct release + immediate stop must leave zero held slots"
    );
    assert_eq!(playback.release_errors(), 0);
}

#[test]
fn finale_13_video_layers_sharing_6_sources_zero_decoder_thrash() {
    let gpu = Gpu::new(false).expect("gpu");
    let importer = Importer::new(&gpu).expect("importer");
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let clips = [
        fixtures.join("testsrc2-256x144-30fps.mp4"),
        fixtures.join("scenes-320x180-30fps.mp4"),
        fixtures.join("testsrc2-256x144-30fps-bframes.mp4"),
        fixtures.join("testsrc2-256x144-30fps.mp4"),
        fixtures.join("scenes-320x180-30fps.mp4"),
        fixtures.join("testsrc2-256x144-30fps-bframes.mp4"),
    ];
    let files: HashMap<String, PathBuf> = clips
        .iter()
        .enumerate()
        .map(|(i, p)| (format!("src_{i}"), p.clone()))
        .collect();

    // Case 1: 13 simultaneous layers sharing 6 source files with max_decoders = 6 and zero frame
    // cache (worst case: relies purely on held-frame & cursor pooling across layers).
    let videos_nocache = Videos::new(&gpu.device, &gpu.queue, &importer, files.clone())
        .with_max_decoders(6)
        .with_frame_cache_bytes(0)
        .with_retain_previous(false);

    for frame in 0..30usize {
        let t = frame as f64 / 30.0;
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        for layer_idx in 0..13usize {
            let media_id = format!("src_{}", layer_idx % 6);
            let layer_id = format!("thumb_{layer_idx}");
            let vf = videos_nocache
                .frame(&mut enc, &layer_id, &media_id, t)
                .expect("decode")
                .expect("frame");
            assert!(vf.size.0 > 0 && vf.size.1 > 0);
        }
        gpu.queue.submit([enc.finish()]);
        videos_nocache.retire(&gpu.queue);
        assert!(
            videos_nocache.open_decoder_count() <= 6,
            "decoder pool exceeded cap: {}",
            videos_nocache.open_decoder_count()
        );
    }
    assert_eq!(
        videos_nocache.seeks(),
        6,
        "13 layers on 6 sources across 30 frames must only seek once per source (got {})",
        videos_nocache.seeks()
    );

    // Case 2: 13 simultaneous layers on 6 sources with staggered timestamps (each duplicate layer
    // starts at a different offset) under realistic playback decoder budget + frame cache.
    let videos_staggered = Videos::new(&gpu.device, &gpu.queue, &importer, files)
        .with_max_decoders(13)
        .with_frame_cache_bytes(32 * 1024 * 1024)
        .with_retain_previous(false);
    for frame in 0..30usize {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        for layer_idx in 0..13usize {
            let media_id = format!("src_{}", layer_idx % 6);
            let layer_id = format!("stagger_{layer_idx}");
            let offset = (layer_idx / 6) as f64 * 0.25;
            let t = offset + frame as f64 / 30.0;
            let vf = videos_staggered
                .frame(&mut enc, &layer_id, &media_id, t)
                .expect("decode")
                .expect("frame");
            assert!(vf.size.0 > 0 && vf.size.1 > 0);
        }
        gpu.queue.submit([enc.finish()]);
        videos_staggered.retire(&gpu.queue);
    }
    assert!(
        videos_staggered.seeks() <= 13,
        "staggered 13 layers across 30 frames must not thrash (got {} seeks)",
        videos_staggered.seeks()
    );
}

#[test]
fn play_thumbnail_reduction_downscales_during_play_and_upgrades_on_pause() {
    let gpu = Gpu::new(false).expect("gpu");
    let importer = Importer::new(&gpu).expect("importer");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scenes-320x180-30fps.mp4");
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("thumb".into(), clip)]),
    )
    .with_preview_size((320, 180))
    .with_frame_cache_bytes(16 * 1024 * 1024)
    .with_retain_previous(false);

    // During Play, a tiny thumbnail target (80x45) reduces the decoded working texture.
    videos.set_play_target_sizes(HashMap::from([("thumb".into(), (80, 45))]));
    let play_dims = {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let vf = videos
            .frame(&mut enc, "l1", "thumb", 0.1)
            .expect("play decode")
            .expect("play frame");
        let dims = vf.picture.dimensions();
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);
        dims
    };
    assert!(
        play_dims.0 < 320 && play_dims.1 < 180,
        "expected reduced Play texture for 80x45 thumbnail, got {play_dims:?}"
    );

    // On Pause / Export (cleared play targets), requesting the exact same timestamp upgrades to full quality.
    videos.clear_play_target_sizes();
    let pause_dims = {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let vf = videos
            .frame(&mut enc, "l1", "thumb", 0.1)
            .expect("pause decode")
            .expect("pause frame");
        let dims = vf.picture.dimensions();
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);
        dims
    };
    assert_eq!(
        pause_dims,
        (320, 180),
        "paused frame must upgrade from reduced Play cache entry to full resolution"
    );

    // Target-size collector keeps small thumbnails reduced while keeping stabilized clips at full preview size.
    let project = Project::parse(
        r##"{
            "schemaVersion": "2.1",
            "metadata": { "width": 1920, "height": 1080, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                "items": [
                    {
                        "id": "v_small", "trackId": "t0", "from": 0, "durationInFrames": 30,
                        "type": "video", "mediaId": "m_thumb", "sourceWidth": 1920, "sourceHeight": 1080,
                        "sourceDuration": 60, "sourceFps": 30, "fit": "cover",
                        "transform": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0, "opacity": 1 }
                    },
                    {
                        "id": "v_stab", "trackId": "t0", "from": 0, "durationInFrames": 30,
                        "type": "video", "mediaId": "m_stab", "sourceWidth": 1920, "sourceHeight": 1080,
                        "sourceDuration": 60, "sourceFps": 30,
                        "stabilization": { "enabled": true, "smoothness": 0.5 },
                        "transform": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0, "opacity": 1 }
                    }
                ]
            }
        }"##,
    )
    .expect("parse project")
    .into_render();
    let targets = collect_play_video_target_sizes(&project, 0, (1920, 1080));
    let thumb_target = targets.get("m_thumb").copied().expect("thumb target");
    assert!(
        thumb_target.0 < 400 && thumb_target.1 < 250,
        "thumbnail target should stay small with 2x safety margin, got {thumb_target:?}"
    );
    assert_eq!(
        targets.get("m_stab").copied(),
        Some((1920, 1080)),
        "stabilized video must always stay at full preview size"
    );
}

#[test]
fn scene3d_frustum_culling_skips_off_camera_quad_without_decoding_video() {
    use crate::render_graph::scene3d::{execute_scene_3d, quad_intersects_frustum};
    use crate::scene::{FrameDrawer, VideoKit, place};
    use editor_core::scene3d::{look_at_view_matrix, perspective_projection_wgpu};
    use glam::{Mat4, Vec3};

    let view = look_at_view_matrix(Vec3::new(0.0, 0.0, -1000.0), Vec3::ZERO, Vec3::NEG_Y);
    let proj = perspective_projection_wgpu(45.0f32.to_radians(), 16.0 / 9.0, 10.0, 5000.0);
    let vp = proj * view;

    assert!(quad_intersects_frustum(
        Mat4::IDENTITY,
        (200.0, 200.0),
        vp,
        0.02
    ));
    assert!(quad_intersects_frustum(
        Mat4::IDENTITY,
        (10000.0, 10000.0),
        vp,
        0.02
    ));
    assert!(!quad_intersects_frustum(
        Mat4::from_translation(Vec3::new(5000.0, 0.0, 0.0)),
        (200.0, 200.0),
        vp,
        0.02
    ));
    assert!(!quad_intersects_frustum(
        Mat4::from_translation(Vec3::new(0.0, 0.0, -1500.0)),
        (200.0, 200.0),
        vp,
        0.02
    ));
    assert!(!quad_intersects_frustum(
        Mat4::from_translation(Vec3::new(0.0, 0.0, 6000.0)),
        (200.0, 200.0),
        vp,
        0.02
    ));

    // Real 3D render with 2 non-shadow-casting 3D video quads: one on-camera, one far off-camera.
    let gpu = Gpu::new(false).expect("gpu");
    let importer = Importer::new(&gpu).expect("importer");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("on_cam".into(), clip.clone()), ("off_cam".into(), clip)]),
    )
    .with_frame_cache_bytes(0);

    let project = Project::parse(
        r##"{
            "schemaVersion": "2.1",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                "items": [
                    {
                        "id": "v_on", "trackId": "t0", "from": 0, "durationInFrames": 30,
                        "type": "video", "mediaId": "on_cam", "sourceWidth": 256, "sourceHeight": 144,
                        "sourceDuration": 30, "sourceFps": 30,
                        "transform": { "x": 0, "y": 0, "width": 160, "height": 90, "rotation": 0, "opacity": 1 },
                        "transform3d": { "is3d": true, "position": [0, 0, 0] },
                        "material3d": { "acceptsLights": false, "castsShadows": false, "receivesShadows": false }
                    },
                    {
                        "id": "v_off", "trackId": "t0", "from": 0, "durationInFrames": 30,
                        "type": "video", "mediaId": "off_cam", "sourceWidth": 256, "sourceHeight": 144,
                        "sourceDuration": 30, "sourceFps": 30,
                        "transform": { "x": 0, "y": 0, "width": 160, "height": 90, "rotation": 0, "opacity": 1 },
                        "transform3d": { "is3d": true, "position": [9000, 0, 0] },
                        "material3d": { "acceptsLights": false, "castsShadows": false, "receivesShadows": false }
                    }
                ]
            }
        }"##,
    )
    .expect("parse 3d project");

    let compositor =
        editor_gpu::compositing::Compositor::new(&gpu.device, PICTURE, WorkingFormat::Float16);
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: None,
        original_path: None,
        resolved_path: None,
        stages: None,
        queue: Some(&gpu.queue),
        retime: None,
        require_providers: false,
    };
    let no_pic = |_: &str| None;
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format: PICTURE,
        project: &project,
        pictures: &no_pic,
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
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let _ = execute_scene_3d(
        &drawer,
        &mut enc,
        0,
        (320, 180),
        false,
        Scene3dViewOptions::default(),
    )
    .expect("render 3d");
    gpu.queue.submit([enc.finish()]);
    videos.retire(&gpu.queue);
    assert_eq!(
        videos.open_decoder_count(),
        1,
        "off-camera 3D video layer must be frustum-culled without opening a decoder"
    );
    assert_eq!(videos.seeks(), 1);
}

#[test]
fn producer_wakes_immediately_on_ring_release_and_delivery_presents_before_readback() {
    use super::delivery::RamReadbackWorker;

    let gpu = Gpu::new(false).expect("gpu");

    // Part A: Condvar wakeup on ring-slot release wakes Producer::acquire immediately (not 20ms poll).
    // A1: Direct long-timeout wait proves Shared::wait_producer wakes on notify_producer (not timeout).
    let shared = Arc::new(Shared::default());
    {
        let seq = shared.wake_seq();
        let shared_w = Arc::clone(&shared);
        let (parked_tx, parked_rx) = mpsc::channel();
        let waiter = std::thread::spawn(move || {
            let _ = parked_tx.send(());
            shared_w.wait_producer(seq, Duration::from_secs(2));
            Instant::now()
        });
        parked_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("waiter started");
        std::thread::sleep(Duration::from_millis(5));
        let notify_at = Instant::now();
        shared.notify_producer();
        let woke_at = waiter.join().expect("waiter join");
        let wait_ms = woke_at.saturating_duration_since(notify_at).as_millis();
        assert!(
            wait_ms < 200,
            "Shared::wait_producer must wake on notify_producer instead of 2s timeout (got {wait_ms} ms)"
        );
    }

    // A2: 5 consecutive ring-full -> release cycles on Producer::acquire() prove << 20ms latency.
    let presenter = Arc::new(Mutex::new(DummyPresenter::new(&gpu, 1)));
    let mut held_target = presenter.lock().unwrap().acquire().expect("fill ring");
    let (ready_tx, ready_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let (next_tx, next_rx) = mpsc::channel::<()>();
    let gpu_t = gpu.clone();
    let presenter_t = Arc::clone(&presenter);
    let shared_t = Arc::clone(&shared);
    let thread = std::thread::spawn(move || {
        let importer = Importer::new(&gpu_t).expect("importer");
        let to_code = YuvToLinear::new(&gpu_t.device, WorkingFormat::Float16);
        let (_msg_tx, msg_rx) = mpsc::channel();
        let (del_tx, _del_rx) = mpsc::channel();
        let mut producer = Producer::new(
            &gpu_t,
            &importer,
            &to_code,
            Box::new(FailingMaker),
            (16, 16),
            10,
            &presenter_t,
            msg_rx,
            del_tx,
            &shared_t,
        );
        for _ in 0..5 {
            let _ = ready_tx.send(());
            let target = producer.acquire().ok().flatten();
            let woke_at = Instant::now();
            let slot_gen = target.map(|t| (t.slot, t.generation));
            let _ = done_tx.send((slot_gen, woke_at));
            if next_rx.recv().is_err() {
                break;
            }
        }
    });

    let mut wakeup_samples_us = Vec::with_capacity(5);
    for cycle in 0..5 {
        ready_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("producer ready");
        std::thread::sleep(Duration::from_millis(3));
        let release_at = Instant::now();
        presenter
            .lock()
            .unwrap()
            .release(held_target.slot, held_target.generation)
            .expect("release");
        shared.notify_producer();
        let (slot_gen, woke_at) = done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("producer woke");
        let (slot, generation) = slot_gen.expect("producer must acquire released slot");
        held_target.slot = slot;
        held_target.generation = generation;
        wakeup_samples_us.push(woke_at.saturating_duration_since(release_at).as_micros());
        if cycle < 4 {
            let _ = next_tx.send(());
        }
    }
    drop(next_tx);
    thread.join().expect("join");
    wakeup_samples_us.sort_unstable();
    let median_us = wakeup_samples_us[wakeup_samples_us.len() / 2];
    assert!(
        median_us < 5_000,
        "ring release must wake producer immediately via condvar (median={median_us} us, samples={wakeup_samples_us:?} us; old 20ms poll median ~17_000 us)"
    );

    // Part B: Delivery::Video calls presenter.deliver() + on_frame BEFORE RAM-cache readback/encode.
    let bgra_presenter = Mutex::new(BgraDummyPresenter::new(&gpu, 2));
    let target = bgra_presenter.lock().unwrap().acquire().expect("slot");
    let ram_cache = Arc::new(Mutex::new(PreviewRamCache::new(16 * 1024 * 1024)));
    ram_cache.lock().unwrap().configure(16, 16, vec![0xABCD; 4]);
    let ram_state = Arc::new(Mutex::new(RamPreviewTracker::default()));
    let readback_pool = Arc::new(Mutex::new(Vec::<wgpu::Buffer>::new()));
    let worker = RamReadbackWorker::spawn(
        Arc::clone(&ram_cache),
        Arc::clone(&ram_state),
        Arc::clone(&readback_pool),
        Arc::clone(&shared),
    )
    .expect("spawn ram worker");

    let bytes_per_row = 256usize;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test delivery order readback"),
        size: (bytes_per_row * 16) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        target.texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row as u32),
                rows_per_image: Some(16),
            },
        },
        wgpu::Extent3d {
            width: 16,
            height: 16,
            depth_or_array_layers: 1,
        },
    );
    let submission = gpu.queue.submit([enc.finish()]);
    let cached_during_present = Arc::new(AtomicBool::new(true));
    let cached_during_present_cb = Arc::clone(&cached_during_present);
    let cache_for_cb = Arc::clone(&ram_cache);
    let mut ctx = DeliveryTarget {
        device: &gpu.device,
        presenter: &bgra_presenter,
        scope_presenter: None,
        shared: &shared,
        ram_cache: Some(&ram_cache),
        ram_state: Some(&ram_state),
        readback_pool: Some(&readback_pool),
        ram_worker: Some(&worker),
        on_frame: move |_: Delivered<(usize, u64)>| {
            cached_during_present_cb
                .store(cache_for_cb.lock().unwrap().is_cached(0), Ordering::Release);
        },
        on_scope: |_: ScopeDelivered<(usize, u64)>| {},
    };
    let ok = handle_delivery(
        Delivery::Video {
            n: 0,
            tick: 0,
            revision: 0,
            request: 1,
            slot: target.slot,
            submission,
            from_cache: false,
            readback: Some(ReadbackJob {
                n: 0,
                hash: 0xABCD,
                buf,
                width: 16,
                height: 16,
                bytes_per_row,
                evict: EvictPolicy::Lru,
            }),
        },
        &mut ctx,
        |dev, sub| {
            dev.poll(wgpu::PollType::Wait {
                submission_index: Some(sub.clone()),
                timeout: None,
            })
            .map(|_| ())
            .map_err(|e| e.to_string())
        },
    );
    assert!(ok);
    assert!(
        !cached_during_present.load(Ordering::Acquire),
        "presenter.deliver() / on_frame must execute BEFORE RAM-cache readback & YCbCr420 encoding"
    );
    worker.flush();
    assert!(
        ram_cache.lock().unwrap().is_cached(0),
        "background RamReadbackWorker must populate RAM cache after delivery"
    );
}

#[test]
fn reverse_playback_across_30_frame_gop_caches_gop_without_per_frame_reseek() {
    let gpu = Gpu::new(false).expect("gpu");
    let importer = Importer::new(&gpu).expect("importer");
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");

    // Part A: 30-frame single-GOP clip (`scenes-320x180-30fps.mp4`, keyframe at frame 0 only).
    // Stepping backward across all 30 frames must seek at most twice (initial open at frame 29 +
    // one backward GOP decode at frame 28; frames 27..=0 are pure cache hits, vs 30 seeks before).
    let single_gop = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("rev30".into(), fixtures.join("scenes-320x180-30fps.mp4"))]),
    )
    .with_frame_cache_bytes(32 * 1024 * 1024)
    .with_retain_previous(false)
    .with_lookahead(false);

    for frame in (0..30usize).rev() {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let vf = single_gop
            .frame(&mut enc, "rev_layer", "rev30", frame as f64 / 30.0)
            .expect("reverse decode 30")
            .expect("reverse frame 30");
        assert_eq!(vf.size, (320, 180));
        gpu.queue.submit([enc.finish()]);
        single_gop.retire(&gpu.queue);
    }
    assert!(
        single_gop.seeks() <= 2,
        "30 reversed frames in one GOP must seek <= 2 times (got {} seeks)",
        single_gop.seeks()
    );
    assert!(
        single_gop.cache_hits() >= 28,
        "frames 27..=0 must hit GOP cache (got {} hits)",
        single_gop.cache_hits()
    );

    // Part B: 60 frames across six 10-frame GOPs (`testsrc2-256x144-30fps.mp4`, keyframes at
    // 0, 10, 20, 30, 40, 50). Optimal backward GOP caching does 1 initial open + 6 GOP decodes = 7
    // seeks (vs 60 per-frame reseeks before).
    let multi_gop = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("rev60".into(), fixtures.join("testsrc2-256x144-30fps.mp4"))]),
    )
    .with_frame_cache_bytes(32 * 1024 * 1024)
    .with_retain_previous(false)
    .with_lookahead(false);

    for frame in (0..60usize).rev() {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let vf = multi_gop
            .frame(&mut enc, "rev_layer", "rev60", frame as f64 / 30.0)
            .expect("reverse decode 60")
            .expect("reverse frame 60");
        assert_eq!(vf.size, (256, 144));
        gpu.queue.submit([enc.finish()]);
        multi_gop.retire(&gpu.queue);
    }
    assert!(
        multi_gop.seeks() <= 7,
        "60 reversed frames across six 10-frame GOPs must seek <= 7 times (got {} seeks)",
        multi_gop.seeks()
    );
    assert!(
        multi_gop.cache_hits() >= 53,
        "all in-GOP reversed frames must hit cache (got {} hits)",
        multi_gop.cache_hits()
    );
}

#[test]
fn preview_reduction_factor_scales_4k_for_preview_and_preserves_full() {
    use crate::video::preview_reduction_factor;
    assert_eq!(preview_reduction_factor((3840, 2880), (270, 480)), 4);
    assert_eq!(preview_reduction_factor((3840, 2880), (540, 960)), 2);
    assert_eq!(preview_reduction_factor((3840, 2880), (1080, 1920)), 1);
    assert_eq!(preview_reduction_factor((3840, 2160), (960, 540)), 4);
    assert_eq!(preview_reduction_factor((1920, 1080), (1920, 1080)), 1);
}

#[test]
fn idle_close_drops_a_finished_clips_decoder() {
    let gpu = Gpu::new(false).expect("GPU");
    let importer = Importer::new(&gpu).expect("importer");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("m".into(), clip)]),
    )
    .with_idle_close(2)
    .with_frame_cache_bytes(0);

    let draw = |layers: &[(&str, f64)], frame: usize| {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        for &(layer, offset) in layers {
            let f = videos
                .frame(&mut enc, layer, "m", offset + frame as f64 / 30.0)
                .expect("frame")
                .expect("some frame");
            drop(f);
        }
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);
        videos.open_decoder_count()
    };
    assert_eq!(draw(&[("a", 0.0), ("b", 0.5)], 0), 2);
    assert_eq!(draw(&[("a", 0.0), ("b", 0.5)], 1), 2);
    assert_eq!(draw(&[("b", 0.5)], 2), 2);
    assert_eq!(draw(&[("b", 0.5)], 3), 1);
    assert_eq!(draw(&[("b", 0.5)], 4), 1);
}

#[test]
fn lookahead_prewarms_upcoming_clips_on_one_device() {
    let gpu = Gpu::new(false).expect("GPU");
    let importer = Importer::new(&gpu).expect("importer");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("m_next".into(), clip)]),
    )
    .with_lookahead(true)
    .with_frame_cache_bytes(0);

    let layers = [("layer-a", 0.2), ("layer-b", 0.5)];
    let upcoming: Vec<_> = layers
        .iter()
        .map(|&(l, t)| (l.to_string(), "m_next".to_string(), t))
        .collect();
    videos.prewarm_upcoming(&upcoming);
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if layers
            .iter()
            .all(|&(l, _)| videos.prewarm_ready(l, "m_next"))
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    for &(layer, t) in layers.iter().chain([("layer-c", 0.9)].iter()) {
        let f = videos
            .frame(&mut enc, layer, "m_next", t)
            .expect("frame")
            .expect("some frame");
        drop(f);
    }
    gpu.queue.submit([enc.finish()]);
    videos.retire(&gpu.queue);
    let stats = videos.prewarm_stats();
    assert_eq!(videos.prewarm_hits(), 2);
    assert_eq!(stats.hits, 2);
    assert_eq!(stats.misses, 1);
    assert_eq!(videos.open_decoder_count(), 3);
}

#[test]
fn prewarm_requests_support_shadow_piece_cache_keys_and_paths() {
    let gpu = Gpu::new(false).expect("GPU");
    let importer = Importer::new(&gpu).expect("importer");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let videos = Videos::new(&gpu.device, &gpu.queue, &importer, HashMap::new())
        .with_lookahead(true)
        .with_frame_cache_bytes(0);

    let shadow_key = "shadow:m1:job-42:10:30";
    videos.prewarm_requests(&[crate::video::PrewarmRequest {
        layer_id: "layer-shadow".into(),
        cache_key: shadow_key.into(),
        path: clip.clone(),
        start_seconds: 0.25,
    }]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if videos.prewarm_ready("layer-shadow", shadow_key) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(videos.prewarm_ready("layer-shadow", shadow_key));
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    assert!(
        videos
            .frame_from_path(&mut enc, "layer-shadow", shadow_key, &clip, 0.25)
            .expect("shadow frame")
            .is_some()
    );
    gpu.queue.submit([enc.finish()]);
    videos.retire(&gpu.queue);
    assert_eq!(videos.prewarm_stats().hits, 1);
    assert_eq!(videos.prewarm_stats().misses, 0);
}

#[test]
fn cache_hits_close_idle_decoders_after_idle_window() {
    let gpu = Gpu::new(false).expect("GPU");
    let importer = Importer::new(&gpu).expect("importer");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("m".into(), clip)]),
    )
    .with_idle_close(1)
    .with_frame_cache_bytes(1024 * 1024);

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    assert!(
        videos
            .frame(&mut enc, "layer-1", "m", 0.0)
            .expect("decode")
            .is_some()
    );
    gpu.queue.submit([enc.finish()]);
    videos.retire(&gpu.queue);
    assert_eq!(videos.open_decoder_count(), 1);

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    assert!(
        videos
            .frame(&mut enc, "layer-1", "m", 0.0)
            .expect("cache hit 1")
            .is_some()
    );
    videos.retire(&gpu.queue);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    assert!(
        videos
            .frame(&mut enc, "layer-1", "m", 0.0)
            .expect("cache hit 2")
            .is_some()
    );
    assert_eq!(videos.cache_hits(), 2);
    assert_eq!(videos.open_decoder_count(), 0);
    drop(enc);
}

#[test]
fn parallel_multitrack_prefetch_handles_cancel_respects_max_decoders_and_touches_lru() {
    use crate::video::{PrefetchLayer, PrefetchOutcome};
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let gpu = Gpu::new(false).expect("gpu");
    let importer = Importer::new(&gpu).expect("importer");
    let files = HashMap::from([
        ("m1".into(), clip.clone()),
        ("m2".into(), clip.clone()),
        ("m3".into(), clip.clone()),
    ]);
    let videos = Videos::new(&gpu.device, &gpu.queue, &importer, files)
        .with_max_decoders(3)
        .with_frame_cache_bytes(8 * 1024 * 1024);

    let batch = vec![
        PrefetchLayer {
            layer_id: "bg1".into(),
            cache_key: "m1".into(),
            path: clip.clone(),
            seconds: 0.4,
        },
        PrefetchLayer {
            layer_id: "mid".into(),
            cache_key: "m2".into(),
            path: clip.clone(),
            seconds: 1.1,
        },
        PrefetchLayer {
            layer_id: "top".into(),
            cache_key: "m3".into(),
            path: clip.clone(),
            seconds: 1.8,
        },
    ];

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    assert_eq!(
        videos.prefetch_layers(&mut enc, &batch, &|| true),
        PrefetchOutcome::Cancelled
    );
    drop(enc);
    videos.abandon();
    assert!(!videos.is_offline("m1"));
    assert!(!videos.is_offline("m2"));
    assert!(!videos.is_offline("m3"));

    let cancel = AtomicBool::new(false);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    assert_eq!(
        videos.prefetch_layers(&mut enc, &batch, &|| cancel.load(Ordering::Acquire)),
        PrefetchOutcome::Done
    );
    assert!(videos.open_decoder_count() <= 3);
    let hits_before = videos.cache_hits();
    for layer in &batch {
        let f = videos
            .frame(&mut enc, &layer.layer_id, &layer.cache_key, layer.seconds)
            .expect("cached frame")
            .expect("some frame");
        assert!(!f.offline);
    }
    assert_eq!(
        videos.cache_hits(),
        hits_before + 3,
        "all 3 prefetched layers must hit frame_cache without re-decoding"
    );
    gpu.queue.submit([enc.finish()]);
    videos.retire(&gpu.queue);
    assert!(videos.has_cached("m1", 0.4));
}

fn readback_video_frame_bgra(
    gpu: &Gpu,
    blit: &mut editor_gpu::viewport::Blit,
    vf: &crate::video::VideoFrame,
) -> Vec<u8> {
    let (w, h) = vf.size;
    let tex = vf.texture.as_ref().expect("video frame texture");
    let dst = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test video readback"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Bgra8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let bpr = ((w as usize * 4) + 255) & !255;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test video readback buf"),
        size: (bpr * h as usize) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    blit.encode(
        &gpu.device,
        &mut enc,
        tex,
        &dst,
        editor_gpu::viewport::Presentation::Sdr,
    )
    .expect("blit");
    enc.copy_texture_to_buffer(
        dst.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bpr as u32),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    let sub = gpu.queue.submit([enc.finish()]);
    let slice = buf.slice(..);
    let (tx, rx) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    gpu.device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(sub),
            timeout: None,
        })
        .expect("poll");
    rx.recv().expect("map recv").expect("map ok");
    let mapped = slice.get_mapped_range().expect("mapped");
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for row in 0..h as usize {
        out.extend_from_slice(&mapped[row * bpr..row * bpr + w as usize * 4]);
    }
    drop(mapped);
    buf.unmap();
    out
}

#[test]
fn decode_backward_gop_then_forward_step_returns_next_frame_not_duplicate() {
    let gpu = Gpu::new(false).expect("gpu");
    let importer = Importer::new(&gpu).expect("importer");
    let mut blit = editor_gpu::viewport::Blit::new(&gpu.device, wgpu::TextureFormat::Bgra8Unorm);
    let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/testsrc2-256x144-30fps-bframes.mp4");
    let n = 20usize;
    let t_n = n as f64 / 30.0;
    let t_n1 = (n + 1) as f64 / 30.0;
    let t_n2 = (n + 2) as f64 / 30.0;

    // Ground-truth pixels for frame N and frame N+1 from cold decodes.
    let mut render_ref = |t: f64| {
        let v = Videos::new(
            &gpu.device,
            &gpu.queue,
            &importer,
            HashMap::from([("m".into(), clip.clone())]),
        )
        .with_frame_cache_bytes(0);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let vf = v.frame(&mut enc, "l", "m", t).expect("ref").expect("frame");
        gpu.queue.submit([enc.finish()]);
        let px = readback_video_frame_bgra(&gpu, &mut blit, &vf);
        v.retire(&gpu.queue);
        px
    };
    let ref_n = render_ref(t_n);
    let ref_n1 = render_ref(t_n1);
    assert_ne!(ref_n, ref_n1, "reference frames N and N+1 must differ");

    // Scrub backward from N+2 to N (triggers decode_backward_gop), ensure N+1 is absent from
    // cache, then step forward to N+1 and verify pixels match N+1 (never duplicate N).
    let frame_bytes = 256 * 144 * 8;
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("m".into(), clip)]),
    )
    .with_frame_cache_bytes(4 * frame_bytes)
    .with_retain_previous(false)
    .with_lookahead(false);

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let _ = videos
        .frame(&mut enc, "l", "m", t_n2)
        .expect("open N+2")
        .expect("frame N+2");
    gpu.queue.submit([enc.finish()]);
    videos.retire(&gpu.queue);

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let vf_n = videos
        .frame(&mut enc, "l", "m", t_n)
        .expect("backward N")
        .expect("frame N");
    gpu.queue.submit([enc.finish()]);
    let px_n = readback_video_frame_bgra(&gpu, &mut blit, &vf_n);
    videos.retire(&gpu.queue);
    assert_eq!(px_n, ref_n, "backward GOP frame N must match reference N");
    assert!(
        !videos.has_cached("m", t_n1),
        "N+1 must be a cache miss after backward GOP to N"
    );
    let seeks_before_step = videos.seeks();

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let vf_n1 = videos
        .frame(&mut enc, "l", "m", t_n1)
        .expect("forward N+1")
        .expect("frame N+1");
    gpu.queue.submit([enc.finish()]);
    let px_n1 = readback_video_frame_bgra(&gpu, &mut blit, &vf_n1);
    videos.retire(&gpu.queue);
    assert_eq!(
        px_n1, ref_n1,
        "first forward step after decode_backward_gop must return N+1, not duplicate N"
    );
    assert_eq!(
        videos.seeks(),
        seeks_before_step,
        "stepping forward to N+1 must use retained ahead frame without reseeking"
    );
}

#[test]
fn decode_backward_gop_caps_peak_live_textures_to_cache_budget() {
    let gpu = Gpu::new(false).expect("gpu");
    let importer = Importer::new(&gpu).expect("importer");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scenes-320x180-30fps.mp4");
    let frame_bytes = 320 * 180 * 8;
    for max_frames in [4usize, 1usize] {
        let videos = Videos::new(
            &gpu.device,
            &gpu.queue,
            &importer,
            HashMap::from([("gop30".into(), clip.clone())]),
        )
        .with_frame_cache_bytes(max_frames * frame_bytes)
        .with_retain_previous(false)
        .with_lookahead(false);

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let _ = videos
            .frame(&mut enc, "l", "gop30", 29.0 / 30.0)
            .expect("open 29")
            .expect("frame 29");
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);

        let alloc_before = videos.allocated_textures();
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let vf28 = videos
            .frame(&mut enc, "l", "gop30", 28.0 / 30.0)
            .expect("backward gop 28")
            .expect("frame 28");
        assert_eq!(vf28.size, (320, 180));
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);

        let alloc_delta = videos.allocated_textures() - alloc_before;
        assert!(
            alloc_delta <= max_frames,
            "decode_backward_gop allocated {alloc_delta} textures across 29-frame GOP, exceeding budget cap of {max_frames}"
        );
        if max_frames > 1 {
            let seeks_after = videos.seeks();
            let hits_before = videos.cache_hits();
            for f in (28 - (max_frames - 1)..28).rev() {
                let mut enc = gpu.device.create_command_encoder(&Default::default());
                let _ = videos
                    .frame(&mut enc, "l", "gop30", f as f64 / 30.0)
                    .expect("cached trailing frame")
                    .expect("frame");
                gpu.queue.submit([enc.finish()]);
                videos.retire(&gpu.queue);
            }
            assert_eq!(videos.seeks(), seeks_after);
            assert_eq!(videos.cache_hits(), hits_before + max_frames - 1);
        }
    }
}

#[test]
fn collect_play_video_target_sizes_keeps_full_res_for_all_guarded_layers() {
    let raw = r##"{
        "schemaVersion": "2.1",
        "metadata": { "width": 1920, "height": 1080, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [
                {
                    "id": "v_plain", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_plain", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 60, "sourceFps": 30,
                    "transform": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "v_disabled_fx", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_disabled_fx", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 60, "sourceFps": 30,
                    "effects": [{
                        "id": "fx-off", "enabled": false,
                        "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-brightness", "params": { "amount": 0.2 } }
                    }],
                    "transform": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "v_crop", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_crop", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 60, "sourceFps": 30,
                    "crop": { "left": 0.25 },
                    "transform": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "v_parent", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_parent", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 60, "sourceFps": 30,
                    "transformParent": {
                        "parentItemId": "v_plain",
                        "parentReference": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0 },
                        "childLocalReference": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0 },
                        "childWorldReference": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0 }
                    },
                    "transform": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "v_3d", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_3d", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 60, "sourceFps": 30,
                    "transform3d": { "is3d": true },
                    "transform": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "v_motion_layer", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_motion_layer", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 60, "sourceFps": 30,
                    "motionLayers": [{
                        "id": "ml-1", "name": "Zoom", "enabled": true,
                        "tracks": [{
                            "property": "width", "blend": "add",
                            "keyframes": [{ "id": "ml-k1", "frame": 0, "value": 100.0, "easing": "linear" }]
                        }]
                    }],
                    "transform": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "v_motion_mod", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_motion_mod", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 60, "sourceFps": 30,
                    "motionModifiers": [{
                        "version": 2, "id": "mm-1", "type": "sway", "enabled": true,
                        "amplitude": 1.25, "frequency": 0.5, "phaseFrames": 0.0, "seed": 3.0
                    }],
                    "transform": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "v_fx", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_fx", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 60, "sourceFps": 30,
                    "effects": [{
                        "id": "fx-on", "enabled": true,
                        "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-brightness", "params": { "amount": 0.2 } }
                    }],
                    "transform": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "v_live_fx", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_live_fx", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 60, "sourceFps": 30,
                    "livePreview": {
                        "effects": [{
                            "id": "live-fx-on", "enabled": true,
                            "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-brightness", "params": { "amount": 0.2 } }
                        }]
                    },
                    "transform": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "comp_kf", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "composition", "compositionId": "sub_kf", "sourceStart": 0,
                    "compositionWidth": 1920, "compositionHeight": 1080,
                    "transform": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "comp_collapse", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "composition", "compositionId": "sub_collapse", "sourceStart": 0,
                    "compositionWidth": 1920, "compositionHeight": 1080,
                    "collapseTransformations": true,
                    "transform": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "v_matte_thumb", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_matte_shared", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 60, "sourceFps": 30,
                    "transform": { "x": 0, "y": 0, "width": 102, "height": 52, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "v_matte_src", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_matte_shared", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 60, "sourceFps": 30,
                    "transform": { "x": 0, "y": 0, "width": 1920, "height": 1080, "rotation": 0, "opacity": 1 }
                },
                {
                    "id": "v_matted", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_matted", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 60, "sourceFps": 30,
                    "trackMatte": { "layerId": "v_matte_src", "mode": "luma" },
                    "transform": { "x": 0, "y": 0, "width": 1920, "height": 1080, "rotation": 0, "opacity": 1 }
                }
            ],
            "keyframes": [
                {
                    "itemId": "comp_kf",
                    "lanes": [
                        {
                            "property": "width",
                            "keyframes": [
                                { "frame": 0, "value": 102, "easing": "linear" },
                                { "frame": 29, "value": 1920, "easing": "linear" }
                            ]
                        }
                    ]
                }
            ],
            "compositions": [
                {
                    "id": "sub_kf", "name": "kf", "fps": 30, "width": 1920, "height": 1080, "durationInFrames": 30,
                    "tracks": [{ "id": "st0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                    "items": [{
                        "id": "sub_v_kf", "trackId": "st0", "from": 0, "durationInFrames": 30,
                        "type": "video", "mediaId": "m_comp_kf", "sourceWidth": 1920, "sourceHeight": 1080,
                        "sourceDuration": 60, "sourceFps": 30,
                        "transform": { "x": 0, "y": 0, "width": 1920, "height": 1080, "rotation": 0, "opacity": 1 }
                    }]
                },
                {
                    "id": "sub_collapse", "name": "col", "fps": 30, "width": 1920, "height": 1080, "durationInFrames": 30,
                    "tracks": [{ "id": "st1", "kind": "video", "visible": true, "order": 0, "items": [] }],
                    "items": [{
                        "id": "sub_v_col", "trackId": "st1", "from": 0, "durationInFrames": 30,
                        "type": "video", "mediaId": "m_comp_collapse", "sourceWidth": 1920, "sourceHeight": 1080,
                        "sourceDuration": 60, "sourceFps": 30,
                        "transform": { "x": 0, "y": 0, "width": 1920, "height": 1080, "rotation": 0, "opacity": 1 }
                    }]
                }
            ]
        }
    }"##;
    let render = Project::parse(raw).expect("parse").into_render();
    let targets = collect_play_video_target_sizes(&render, 0, (1920, 1080));
    for small_id in ["m_plain", "m_disabled_fx"] {
        let sz = targets.get(small_id).copied().expect(small_id);
        assert!(
            sz.0 < 400 && sz.1 < 250,
            "{small_id} should downscale during Play, got {sz:?}"
        );
    }
    for full_id in [
        "m_crop",
        "m_parent",
        "m_3d",
        "m_motion_layer",
        "m_motion_mod",
        "m_fx",
        "m_live_fx",
        "m_comp_kf",
        "m_comp_collapse",
        "m_matte_shared",
    ] {
        assert_eq!(
            targets.get(full_id).copied(),
            Some((1920, 1080)),
            "{full_id} must stay full preview size during Play"
        );
    }
}

#[test]
fn play_downscale_skips_ram_cache_and_pause_and_multicam_clear_play_targets() {
    let gpu = Gpu::new(false).expect("gpu");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scenes-320x180-30fps.mp4");
    let json = r##"{
        "schemaVersion": "2.1",
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "media": { "thumb": "scenes.mp4" },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{
                "id": "v_small", "trackId": "t0", "from": 0, "durationInFrames": 30,
                "type": "video", "mediaId": "thumb", "sourceWidth": 320, "sourceHeight": 180,
                "sourceDuration": 30, "sourceFps": 30,
                "transform": { "x": 0, "y": 0, "width": 40, "height": 22, "rotation": 0, "opacity": 1 }
            }]
        }
    }"##;
    let project = Project::parse(json).expect("parse");
    let (tx, rx) = mpsc::channel();
    let presenter = BgraDummyPresenter::new_sized(&gpu, 4, (320, 180));
    let mut playback = Playback::spawn_project_with_budget(
        gpu.clone(),
        ProjectSetup {
            project: project.clone(),
            files: HashMap::from([("thumb".into(), clip.clone())]),
            pictures: HashMap::new(),
            size: Some((320, 180)),
            stage_provider: None,
            disk_cache: None,
        },
        presenter,
        MemoryBudget::for_host_bytes(Some(16 * 1024 * 1024 * 1024), None),
        move |d| {
            let _ = tx.send(d);
        },
    )
    .expect("spawn");

    let play_req = playback.request(Request::Play { from: 0 }).expect("play");
    let mut played_frames = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while played_frames.len() < 3 && Instant::now() < deadline {
        if let Ok(d) = rx.recv_timeout(Duration::from_millis(200)) {
            playback.release(d.frame.0, d.frame.1);
            if d.request == play_req {
                played_frames.push(d.n);
            }
        }
    }
    assert!(
        !played_frames.is_empty(),
        "expected Play to deliver downscaled thumbnail frames"
    );
    let ram_handle = playback.ram_cache_handle().expect("ram cache");
    for &n in &played_frames {
        assert!(
            !ram_handle.lock().unwrap().is_cached(n),
            "Play-downscaled frame {n} must NOT be written into PreviewRamCache"
        );
    }

    // Pausing on a previously played frame must render a fresh full-res still (not from RAM cache).
    let target_n = played_frames[0];
    let seek_req = playback
        .request(Request::Seek(target_n))
        .expect("pause seek");
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut paused_still = None;
    while Instant::now() < deadline {
        if let Ok(d) = rx.recv_timeout(Duration::from_millis(200)) {
            playback.release(d.frame.0, d.frame.1);
            if d.request == seek_req && d.n == target_n {
                paused_still = Some(d);
                break;
            }
        }
    }
    let still = paused_still.expect("paused still delivered");
    assert!(
        !still.from_cache,
        "paused still after downscaled Play must render full-res instead of hitting RAM cache"
    );
    playback.stop();

    // Switching to multicam and pausing must clear stale Play targets BEFORE try_render_multicam.
    let importer = Importer::new(&gpu).expect("importer");
    let color_spaces = Arc::new(ColorSpaceRegistry::with_defaults());
    let kits = ProjectKits::compile(&gpu, color_spaces.clone(), WorkingFormat::Float16).unwrap();
    let offline_slate = crate::scene::offline_slate_picture(&gpu.device, &gpu.queue);
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("thumb".into(), clip)]),
    )
    .with_preview_size((320, 180));
    let mut maker = ProjectMaker {
        gpu: &gpu,
        device: &gpu.device,
        queue: &gpu.queue,
        kits: &kits,
        switched: None,
        color_spaces,
        texture_pool_bytes: 64 * 1024 * 1024,
        videos: &videos,
        retime: crate::retime::RetimePasses::for_preview(WorkingFormat::Float16),
        node_cache: TwoTierNodeCache::with_vram_budget(64 * 1024 * 1024),
        lotties: LottieKit::new(HashMap::new()),
        stage_provider: None,
        last_prewarms: Vec::new(),
        last_prewarm_playhead: 0,
        project: project.into_render(),
        revision: 0,
        pictures: HashMap::new(),
        picture_paths: HashMap::new(),
        picture_svg_targets: HashMap::new(),
        svg_cache: crate::svg_targets::SvgRasterCache::new(),
        offline_slate,
        size: (320, 180),
        color: None,
        failed_color: None,
        shared: None,
        camera_view: Scene3dViewOptions::default(),
        multicam_layout: None,
        playing_mode: false,
        output: OutputTarget::Sdr,
        hdr_view: false,
    };
    let pic = texture(
        &gpu,
        (320, 180),
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    maker.set_play_mode(true);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    maker.render(&mut enc, 0, &pic).expect("play render");
    gpu.queue.submit([enc.finish()]);
    maker.submitted(&gpu.queue);
    assert!(maker.used_play_downscale());

    maker.set_multicam_view(Some(MulticamGridLayout::Grid2x2));
    maker.set_play_mode(false);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    maker
        .render(&mut enc, 0, &pic)
        .expect("paused multicam render");
    gpu.queue.submit([enc.finish()]);
    maker.submitted(&gpu.queue);
    assert!(
        !maker.used_play_downscale(),
        "multicam pause must clear stale Play targets before multicam rendering"
    );
}

#[test]
fn weighted_decoder_pool_keeps_13_small_layers_zero_thrash_and_strictly_caps_4k() {
    let gpu = Gpu::new(false).expect("gpu");
    let importer = Importer::new(&gpu).expect("importer");
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let clips = [
        fixtures.join("testsrc2-256x144-30fps.mp4"),
        fixtures.join("scenes-320x180-30fps.mp4"),
        fixtures.join("testsrc2-256x144-30fps-bframes.mp4"),
        fixtures.join("testsrc2-256x144-30fps.mp4"),
        fixtures.join("scenes-320x180-30fps.mp4"),
        fixtures.join("testsrc2-256x144-30fps-bframes.mp4"),
    ];
    let files: HashMap<String, PathBuf> = clips
        .iter()
        .enumerate()
        .map(|(i, p)| (format!("src_{i}"), p.clone()))
        .collect();

    // Part A: Mid-tier budget (max_decoders = 4, weighted ceiling = 16, idle_close = 20).
    // 13 simultaneous small layers sharing 6 sources stay at zero thrash for both same-timestamp
    // (<= 6 seeks) and staggered offsets (<= 13 seeks), and excess decoders close rapidly when idle.
    let same_ts = Videos::new(&gpu.device, &gpu.queue, &importer, files.clone())
        .with_max_decoders(4)
        .with_weighted_decoder_ceiling(16)
        .with_frame_cache_bytes(0)
        .with_retain_previous(false);
    for frame in 0..30usize {
        let t = frame as f64 / 30.0;
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        for layer_idx in 0..13usize {
            let media_id = format!("src_{}", layer_idx % 6);
            let layer_id = format!("thumb_{layer_idx}");
            let _ = same_ts
                .frame(&mut enc, &layer_id, &media_id, t)
                .expect("decode")
                .expect("frame");
        }
        gpu.queue.submit([enc.finish()]);
        same_ts.retire(&gpu.queue);
    }
    assert!(
        same_ts.seeks() <= 6,
        "13 same-timestamp small layers on 6 sources must seek <= 6 (got {})",
        same_ts.seeks()
    );

    let staggered = Videos::new(&gpu.device, &gpu.queue, &importer, files)
        .with_max_decoders(4)
        .with_weighted_decoder_ceiling(16)
        .with_idle_close(20)
        .with_frame_cache_bytes(0)
        .with_retain_previous(false);
    for frame in 0..30usize {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        for layer_idx in 0..13usize {
            let media_id = format!("src_{}", layer_idx % 6);
            let layer_id = format!("stagger_{layer_idx}");
            let offset = (layer_idx / 6) as f64 * 0.25;
            let t = offset + frame as f64 / 30.0;
            let _ = staggered
                .frame(&mut enc, &layer_id, &media_id, t)
                .expect("decode")
                .expect("frame");
        }
        gpu.queue.submit([enc.finish()]);
        staggered.retire(&gpu.queue);
    }
    assert!(
        staggered.seeks() <= 13,
        "13 staggered small layers under max_decoders=4 weighted budget must seek <= 13 (got {})",
        staggered.seeks()
    );
    assert_eq!(staggered.open_decoder_count(), 13);

    // Leaving the 13-layer section tightens idle close when open_decoder_count > max_decoders.
    for frame in 30..36usize {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let _ = staggered
            .frame(&mut enc, "stagger_0", "src_0", frame as f64 / 30.0)
            .expect("single active")
            .expect("frame");
        gpu.queue.submit([enc.finish()]);
        staggered.retire(&gpu.queue);
    }
    assert!(
        staggered.open_decoder_count() <= 4,
        "excess decoders above max_decoders must close within tightened idle window (got {})",
        staggered.open_decoder_count()
    );

    // Part B: Real 4K (3840x2160) streams strictly respect budget.max_decoders (never exceeding
    // max_decoders even when weighted_decoder_ceiling is 16).
    let dir = std::env::temp_dir().join(format!(
        "editor_4k_cap_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let clip_4k = dir.join("solid-4k.mp4");
    let empty_4k = Project::parse(
        r##"{"schemaVersion":"2.1","metadata":{"width":3840,"height":2160,"fps":30,"backgroundColor":"#406080"},"timeline":{"tracks":[],"items":[]}}"##,
    )
    .expect("parse 4k")
    .into_render();
    crate::export::export_project(
        &gpu,
        &empty_4k,
        HashMap::new(),
        0..2,
        &clip_4k,
        0.3,
        None,
        |_| {},
    )
    .expect("export 2-frame 4k clip");

    let mut files_4k = HashMap::new();
    for i in 0..6usize {
        let copy_path = dir.join(format!("uhd_{i}.mp4"));
        std::fs::hard_link(&clip_4k, &copy_path)
            .or_else(|_| std::fs::copy(&clip_4k, &copy_path).map(|_| ()))
            .expect("link 4k clip");
        files_4k.insert(format!("uhd_{i}"), copy_path);
    }

    for max_decoders in [2usize, 4usize] {
        let videos_4k = Videos::new(&gpu.device, &gpu.queue, &importer, files_4k.clone())
            .with_max_decoders(max_decoders)
            .with_weighted_decoder_ceiling(max_decoders.saturating_mul(4).min(16))
            .with_frame_cache_bytes(0)
            .with_retain_previous(false);
        for i in 0..6usize {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let id = format!("uhd_{i}");
            let vf = videos_4k
                .frame(&mut enc, &format!("l_{i}"), &id, 0.0)
                .expect("decode 4k")
                .expect("4k frame");
            assert_eq!(vf.size, (3840, 2160));
            gpu.queue.submit([enc.finish()]);
            videos_4k.retire(&gpu.queue);
            assert!(
                videos_4k.open_decoder_count() <= max_decoders,
                "4K decoders must strictly respect max_decoders={max_decoders} (got {})",
                videos_4k.open_decoder_count()
            );
        }
        assert_eq!(videos_4k.open_decoder_count(), max_decoders);

        // Parallel prefetch on 4K streams must also respect max_decoders strictly.
        let batch: Vec<crate::video::PrefetchLayer> = (0..6usize)
            .map(|i| crate::video::PrefetchLayer {
                layer_id: format!("pf_{i}"),
                cache_key: format!("uhd_{i}"),
                path: files_4k[&format!("uhd_{i}")].clone(),
                seconds: 0.0,
            })
            .collect();
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        assert_eq!(
            videos_4k.prefetch_layers(&mut enc, &batch, &|| false),
            crate::video::PrefetchOutcome::Done
        );
        gpu.queue.submit([enc.finish()]);
        videos_4k.retire(&gpu.queue);
        assert!(
            videos_4k.open_decoder_count() <= max_decoders,
            "4K prefetch must strictly respect max_decoders={max_decoders} (got {})",
            videos_4k.open_decoder_count()
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn play_video_targets_handle_cyclic_track_matte_and_enabled_layer_styles() {
    let json = r##"{
        "schemaVersion": "2.1",
        "metadata": { "width": 1920, "height": 1080, "fps": 30 },
        "media": { "m_style": "s.mp4", "m_a": "a.mp4", "m_b": "b.mp4", "m_c": "c.mp4" },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [
                {
                    "id": "v_styled", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_style", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 30, "sourceFps": 30,
                    "transform": { "x": 0, "y": 0, "width": 120, "height": 68, "rotation": 0, "opacity": 1 },
                    "layerStyles": [{ "id": "ls1", "kind": "dropShadow", "enabled": true, "opacity": 0.8 }]
                },
                {
                    "id": "v_a", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_a", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 30, "sourceFps": 30,
                    "transform": { "x": 0, "y": 0, "width": 120, "height": 68, "rotation": 0, "opacity": 1 },
                    "trackMatte": { "layerId": "v_b", "mode": "alpha" }
                },
                {
                    "id": "v_b", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_b", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 30, "sourceFps": 30,
                    "transform": { "x": 0, "y": 0, "width": 120, "height": 68, "rotation": 0, "opacity": 1 },
                    "trackMatte": { "layerId": "v_a", "mode": "alpha" }
                },
                {
                    "id": "v_c", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "type": "video", "mediaId": "m_c", "sourceWidth": 1920, "sourceHeight": 1080,
                    "sourceDuration": 30, "sourceFps": 30,
                    "transform": { "x": 0, "y": 0, "width": 120, "height": 68, "rotation": 0, "opacity": 1 },
                    "trackMatte": { "layerId": "v_a", "mode": "alpha" }
                }
            ]
        }
    }"##;
    let render = Project::parse(json).expect("parse").into_render();
    let targets = collect_play_video_target_sizes(&render, 0, (1920, 1080));
    assert_eq!(
        targets.get("m_style").copied(),
        Some((1920, 1080)),
        "enabled layer_styles must stay full preview size during Play"
    );
    assert_eq!(
        targets.get("m_a").copied(),
        Some((1920, 1080)),
        "cyclic trackMatte must terminate without stack overflow and keep matte source full-res"
    );
}

#[test]
fn play_downscale_does_not_poison_two_tier_node_cache_vram_or_ssd() {
    let gpu = Gpu::new(false).expect("gpu");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scenes-320x180-30fps.mp4");
    let cache_dir = std::env::temp_dir().join(format!(
        "dc-play-node-cache-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let json = r##"{
        "schemaVersion": "2.1",
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "media": { "thumb": "scenes.mp4" },
        "compositions": [{
            "id": "sub", "name": "Sub", "width": 320, "height": 180, "fps": 30, "durationInFrames": 30,
            "tracks": [{ "id": "st0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{
                "id": "sv0", "trackId": "st0", "from": 0, "durationInFrames": 30,
                "type": "video", "mediaId": "thumb", "sourceWidth": 320, "sourceHeight": 180,
                "sourceDuration": 30, "sourceFps": 30,
                "transform": { "x": 0, "y": 0, "width": 320, "height": 180, "rotation": 0, "opacity": 1 }
            }]
        }],
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
            "items": [{
                "id": "c_small", "trackId": "t0", "from": 0, "durationInFrames": 30,
                "type": "composition", "compositionId": "sub",
                "compositionWidth": 320, "compositionHeight": 180,
                "transform": { "x": 0, "y": 0, "width": 40, "height": 22, "rotation": 0, "opacity": 1 }
            }]
        }
    }"##;
    let project = Project::parse(json).expect("parse");
    let disk_cfg = crate::disk_cache::DiskCacheConfig {
        dir: cache_dir.clone(),
        max_bytes: 32 * 1024 * 1024,
    };
    let (tx, rx) = mpsc::channel();
    let presenter = BgraDummyPresenter::new_sized(&gpu, 4, (320, 180));
    let playback = Playback::spawn_project_with_budget(
        gpu.clone(),
        ProjectSetup {
            project,
            files: HashMap::from([("thumb".into(), clip)]),
            pictures: HashMap::new(),
            size: Some((320, 180)),
            stage_provider: None,
            disk_cache: Some(disk_cfg.clone()),
        },
        presenter,
        MemoryBudget::for_host_bytes(Some(16 * 1024 * 1024 * 1024), None),
        move |d| {
            let _ = tx.send(d);
        },
    )
    .expect("spawn");

    let play_req = playback.request(Request::Play { from: 0 }).expect("play");
    let mut got = 0;
    let deadline = Instant::now() + Duration::from_secs(10);
    while got < 3 && Instant::now() < deadline {
        if let Ok(d) = rx.recv_timeout(Duration::from_millis(200)) {
            playback.release(d.frame.0, d.frame.1);
            if d.request == play_req {
                got += 1;
            }
        }
    }
    assert!(got >= 1, "expected Play to deliver frames");
    drop(playback);

    let disk = crate::disk_cache::DiskCache::open(disk_cfg).expect("open disk cache");
    assert_eq!(
        disk.stats().entries,
        0,
        "Play-downscaled nested composition must NOT write blurred textures into SSD DiskCache"
    );
    drop(disk);
    let _ = std::fs::remove_dir_all(&cache_dir);
}
