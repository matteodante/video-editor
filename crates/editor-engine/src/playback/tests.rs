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
    slots: Vec<(wgpu::Texture, u64, bool)>,
}

impl BgraDummyPresenter {
    fn new(gpu: &Gpu, count: usize) -> Self {
        let slots = (0..count)
            .map(|_| {
                let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("bgra test presenter"),
                    size: wgpu::Extent3d {
                        width: 16,
                        height: 16,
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
        Self { slots }
    }
}

impl FramePresenter for BgraDummyPresenter {
    type Delivery = (usize, u64);

    fn format(&self) -> wgpu::TextureFormat {
        wgpu::TextureFormat::Bgra8Unorm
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
