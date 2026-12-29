#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::{Project, RenderProject, SCHEMA_VERSION};
use editor_core::render_plan::ContentHash;
use editor_engine::disk_cache::{DiskCache, DiskCacheConfig};
use editor_engine::export::{
    ExportAudioCodec, ExportCodec, ExportOptions, export_decoder_limits,
    export_project_with_options, shared_compositor_pool_stats,
};
use editor_engine::kits::Effects;
use editor_engine::playback::{Playback, ProjectSetup, prewarm_project_kits};
use editor_engine::player::PICTURE;
use editor_engine::ram_cache::MemoryBudget;
use editor_engine::render_graph::TwoTierNodeCache;
use editor_engine::render_graph::cache::StagingBufferPool;
use editor_engine::retime::RetimePasses;
use editor_engine::scene::{FrameDrawer, VideoKit, place};
use editor_engine::schedule::{Request, Span};
use editor_engine::video::Videos;
use editor_gpu::color::ColorSpaceRegistry;
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::effect_chain::{ChainPass, EffectChain, EffectChainPipelines};
use editor_gpu::effects::blur::{FlowPair, GatherStep, VectorBlur, VectorSample};
use editor_gpu::effects::flow::{FlowDetail, FlowSize, OpticalFlow};
use editor_gpu::interop::Importer;
use editor_gpu::pool::TexturePool;
use editor_gpu::text::{TextPainter, TextPainterPipelines};
use editor_gpu::transitions::{TransitionPainter, TransitionPipelines};
use editor_gpu::viewport::{FramePresenter, PresentError, Target};
use editor_gpu::working::WorkingFormat;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// Serializes tests in this integration binary that inspect or mutate the process-wide
/// device-keyed `PARKED_KITS` cache so distinct `Gpu::new(true)` devices do not evict each other.
static PARKED_KITS_TEST_LOCK: Mutex<()> = Mutex::new(());

struct TestPresenter {
    size: (u32, u32),
    format: wgpu::TextureFormat,
    textures: Vec<wgpu::Texture>,
    in_use: Vec<bool>,
}

impl TestPresenter {
    fn new(gpu: &Gpu, size: (u32, u32), slots: usize) -> Self {
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let textures = (0..slots)
            .map(|_| {
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("perf2-reg-presenter"),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                })
            })
            .collect();
        Self {
            size,
            format,
            textures,
            in_use: vec![false; slots],
        }
    }
}

impl FramePresenter for TestPresenter {
    type Delivery = usize;

    fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn acquire(&mut self) -> Option<Target> {
        let slot = self.in_use.iter().position(|u| !*u)?;
        self.in_use[slot] = true;
        Some(Target {
            slot,
            generation: 1,
            texture: self.textures[slot].clone(),
        })
    }

    fn deliver(
        &mut self,
        _device: &wgpu::Device,
        slot: usize,
        _after: wgpu::SubmissionIndex,
    ) -> Result<Self::Delivery, PresentError> {
        Ok(slot)
    }

    fn release(&mut self, slot: usize, _generation: u64) -> Result<(), PresentError> {
        self.in_use[slot] = false;
        Ok(())
    }

    fn cancel(&mut self, slot: usize) -> Result<(), PresentError> {
        self.in_use[slot] = false;
        Ok(())
    }

    fn held(&self) -> usize {
        self.in_use.iter().filter(|u| **u).count()
    }
}

#[test]
fn p2_1_vector_blur_with_pool_holds_zero_full_res_targets_when_idle_and_skips_linear_when_still() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (512u32, 288u32);
    let size = FlowSize {
        width: w,
        height: h,
    };
    let make_tex = |label: &str| {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
    };
    let t0 = make_tex("p21-reg-t0");
    let t1 = make_tex("p21-reg-t1");
    let out = make_tex("p21-reg-out");
    let out_view = out.create_view(&Default::default());

    let pool = TexturePool::with_budget_bytes(128 * 1024 * 1024);
    let flow = OpticalFlow::new(
        &gpu.device,
        WorkingFormat::Float16,
        size,
        FlowDetail::Normal,
    );
    let blur = VectorBlur::with_pool(
        &gpu.device,
        WorkingFormat::Float16,
        size,
        flow.flow_size,
        pool.clone(),
    );
    assert_eq!(
        pool.live_bytes(),
        0,
        "VectorBlur::with_pool must not pin full-res light/accumulator textures when idle"
    );

    // Still (`!moving`) Only pass must skip `record_linear` and allocate 0 pooled targets.
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    blur.pass(
        &gpu.device,
        &mut enc,
        &VectorSample {
            picture: &t0,
            before: None,
            after: None,
            extent: 1.0,
            weight: 1.0,
        },
        GatherStep::Only,
        Some(&out_view),
    )
    .expect("still pass");
    gpu.queue.submit([enc.finish()]);
    assert_eq!(
        pool.made(),
        0,
        "!moving GatherStep::Only must skip transient light checkout and linear pass"
    );
    assert_eq!(pool.live_bytes(), 0);

    // Multi-sample moving pass checks out transient light + accumulators and returns all on `Last`.
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let gap = flow.measure(&gpu.device, &mut enc, &t0, &t1);
    let pair = FlowPair::from(&gap);
    let sample = VectorSample {
        picture: &t0,
        before: Some(pair),
        after: Some(pair),
        extent: 0.5,
        weight: 0.5,
    };
    blur.pass(&gpu.device, &mut enc, &sample, GatherStep::First, None)
        .expect("first");
    assert!(
        pool.live_bytes() > 0,
        "accumulator should be checked out during multi-sample gather"
    );
    blur.pass(
        &gpu.device,
        &mut enc,
        &sample,
        GatherStep::Last,
        Some(&out_view),
    )
    .expect("last");
    gpu.queue.submit([enc.finish()]);
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    assert_eq!(
        pool.live_bytes(),
        0,
        "all transient light and accumulator textures must return to TexturePool after Last"
    );
}

#[test]
fn p2_1_retime_export_evicts_monotonic_staged_frames_between_frames() {
    let gpu = Gpu::new(true).expect("GPU");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let raw = format!(
        r##"{{
  "schemaVersion": "{SCHEMA_VERSION}",
  "id": "p21-retime-evict",
  "name": "p21-retime-evict",
  "metadata": {{ "width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000" }},
  "timeline": {{
    "tracks": [{{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }}],
    "items": [{{
      "id": "v0", "trackId": "t0", "from": 0, "durationInFrames": 30, "type": "video",
      "mediaId": "m", "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30,
      "sourceStart": 0, "sourceDuration": 60, "embeddedAudioMuted": true, "speed": 2.0,
      "inputColor": "rec709",
      "motionBlur": {{ "shutterDegrees": 180.0, "smoothSlowMotion": "optical-flow", "flowDetail": "normal", "flowEdges": "mix" }},
      "transform": {{ "x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1 }}
    }}],
    "transitions": [], "keyframes": [], "compositions": []
  }}
}}"##
    );
    let project = Project::parse(&raw).unwrap();
    let importer = Importer::new(&gpu).unwrap();
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("m".into(), clip)]),
    )
    .with_frame_cache_bytes(0);
    let pool = TexturePool::with_budget_bytes(64 * 1024 * 1024);
    let compositor = Compositor::with_pool(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
        pool.clone(),
    );
    let effects = Effects::with_pool(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
        pool.clone(),
    )
    .unwrap();
    let effect_kit = effects.kit();
    let retime = RetimePasses::new(WorkingFormat::Float16);
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, s: f64| videos.frame(e, l, m, s);
    let orig = |m: &str| videos.original_path(m);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: None,
        original_path: Some(&orig),
        resolved_path: None,
        stages: None,
        queue: Some(&gpu.queue),
        retime: Some(&retime),
        require_providers: false,
    };
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format: wgpu::TextureFormat::Rgba16Float,
        project: &project,
        pictures: &|_| None,
        place: &place,
        text: None,
        lottie: None,
        transitions: None,
        effects: Some(&effect_kit),
        pin: None,
        video: Some(&kit),
        media_paths: None,
        node_cache: None,
        svg_cache: None,
        color: None,
    };

    let frame_bytes = 256u64 * 144 * 8;
    let mut max_retained = 0u64;
    for f in 0..12i64 {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let placed = drawer
            .layers_with_passes(&mut enc, f, (256, 144), true, Default::default(), None)
            .unwrap()
            .0;
        drop(placed);
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);
        max_retained = max_retained.max(pool.live_bytes());
    }
    assert!(
        max_retained <= frame_bytes * 2,
        "monotonic export retained {} bytes ({:.1} frames), expected <= 2 frames",
        max_retained,
        max_retained as f64 / frame_bytes as f64
    );
}

#[test]
fn p2_2_shared_pipelines_lazy_effect_and_vello_pool_reuse() {
    let gpu = Gpu::new(true).expect("GPU");
    let pool = TexturePool::with_budget_bytes(64 * 1024 * 1024);
    let cs = Arc::new(ColorSpaceRegistry::with_defaults());

    let fx_pipes = Arc::new(EffectChainPipelines::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
    ));
    assert_eq!(
        fx_pipes.compiled_effect_count(),
        0,
        "EffectChainPipelines::new must compile 0 effect shaders eagerly"
    );
    assert!(EffectChainPipelines::has("gpu-invert"));

    let c1 = EffectChain::with_shared_pipelines(Arc::clone(&fx_pipes), pool.clone(), cs.clone());
    let c2 = EffectChain::with_shared_pipelines(Arc::clone(&fx_pipes), pool, cs);
    let src_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("p22-fx-src"),
        size: wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let src_pic = Picture::from_view(src_tex.create_view(&Default::default()));
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let out1 = c1
        .paint(
            &gpu.device,
            &mut enc,
            &src_pic,
            (64, 64),
            &[ChainPass::Single {
                kind: "gpu-invert",
                uniforms: &[],
            }],
        )
        .unwrap();
    assert!(
        out1.texture()
            .is_some_and(|t| t.usage().contains(wgpu::TextureUsages::COPY_SRC)),
        "EffectChain output must carry COPY_SRC for direct node-cache readback"
    );
    assert_eq!(fx_pipes.compiled_effect_count(), 1);
    let _out2 = c2
        .paint(
            &gpu.device,
            &mut enc,
            &src_pic,
            (64, 64),
            &[ChainPass::Single {
                kind: "gpu-invert",
                uniforms: &[],
            }],
        )
        .unwrap();
    assert_eq!(
        fx_pipes.compiled_effect_count(),
        1,
        "second EffectChain sharing EffectChainPipelines must reuse the compiled shader"
    );
    gpu.queue.submit([enc.finish()]);

    let text_pipes = Arc::new(TextPainterPipelines::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
    ));
    assert_eq!(text_pipes.pooled_vello_count(), 0);
    {
        let mut p1 = TextPainter::with_shared_pipelines(Arc::clone(&text_pipes));
        p1.warm(&gpu.device, &gpu.queue);
        assert_eq!(text_pipes.pooled_vello_count(), 0);
    }
    assert_eq!(
        text_pipes.pooled_vello_count(),
        1,
        "dropping TextPainter must return Vello renderer to shared pool"
    );
    {
        let mut p2 = TextPainter::with_shared_pipelines(Arc::clone(&text_pipes));
        p2.warm(&gpu.device, &gpu.queue);
        assert_eq!(
            text_pipes.pooled_vello_count(),
            0,
            "second TextPainter must check out pooled Vello renderer instead of compiling new"
        );
    }
    assert_eq!(text_pipes.pooled_vello_count(), 1);
}

#[test]
fn p2_2_export_decoder_limits_weighted_4k_and_1080p() {
    let budget_16g = MemoryBudget {
        max_decoders: 4,
        export_max_decoders: 12,
        ..MemoryBudget::for_host_bytes(Some(16 * 1024 * 1024 * 1024), None)
    };
    assert_eq!(export_decoder_limits(budget_16g), (4, 12));

    let budget_64g = MemoryBudget {
        max_decoders: 10,
        export_max_decoders: 16,
        ..MemoryBudget::for_host_bytes(Some(64 * 1024 * 1024 * 1024), None)
    };
    assert_eq!(export_decoder_limits(budget_64g), (6, 16));

    let tight = MemoryBudget {
        max_decoders: 2,
        export_max_decoders: 2,
        ..budget_16g
    };
    assert_eq!(export_decoder_limits(tight), (2, 2));
}

#[test]
fn p2_2_paused_idle_sweep_closes_decoders_and_releases_video_pool_and_stills() {
    let _parked_guard = PARKED_KITS_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let gpu = Gpu::new(true).expect("GPU");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");

    // Part A: Videos::idle_sweep directly closes open HW decoders and trims Videos::pool.
    let importer = Importer::new(&gpu).expect("importer");
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("m".into(), clip.clone())]),
    );
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let f0 = videos
        .frame(&mut enc, "v0", "m", 0.0)
        .expect("decode")
        .expect("frame");
    drop(f0);
    gpu.queue.submit([enc.finish()]);
    videos.retire(&gpu.queue);
    assert_eq!(videos.open_decoder_count(), 1);
    let sweep = videos.idle_sweep();
    assert_eq!(sweep.decoders_closed, 1);
    assert_eq!(videos.open_decoder_count(), 0);
    assert_eq!(videos.pooled_texture_count(), 0);

    // Part B: Playback::trigger_idle_sweep_and_wait completes cleanly and resumes playback.
    let raw = format!(
        r##"{{
  "schemaVersion": "{SCHEMA_VERSION}",
  "id": "p22-idle-sweep",
  "name": "p22-idle-sweep",
  "metadata": {{ "width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000" }},
  "timeline": {{
    "tracks": [{{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }}],
    "items": [{{
      "id": "v0", "trackId": "t0", "from": 0, "durationInFrames": 30, "type": "video",
      "mediaId": "m", "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30,
      "sourceStart": 0, "sourceDuration": 30, "embeddedAudioMuted": true, "speed": 1,
      "transform": {{ "x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1 }}
    }}],
    "transitions": [], "keyframes": [], "compositions": []
  }}
}}"##
    );
    let project = Project::parse(&raw).unwrap();
    let (tx, rx) = mpsc::channel();
    let pb = Playback::spawn_project_with_budget(
        gpu.clone(),
        ProjectSetup {
            project,
            files: HashMap::from([("m".into(), clip)]),
            pictures: HashMap::new(),
            size: Some((256, 144)),
            stage_provider: None,
            disk_cache: None,
        },
        TestPresenter::new(&gpu, (256, 144), 2),
        MemoryBudget::for_gpu(&gpu),
        move |d| {
            let _ = tx.send((d.n, d.frame));
        },
    )
    .expect("spawn playback");

    pb.request(Request::Seek(0)).expect("seek 0");
    let (n0, slot0) = rx.recv_timeout(Duration::from_secs(5)).expect("frame 0");
    assert_eq!(n0, 0);
    pb.release(slot0, 1);

    assert_eq!(pb.idle_sweep_count(), 0);
    assert!(
        pb.trigger_idle_sweep_and_wait(Duration::from_secs(5))
            .expect("trigger idle sweep"),
        "idle sweep must complete promptly"
    );
    assert_eq!(pb.idle_sweep_count(), 1);

    // Seeking after idle sweep transparently reopens decoder and delivers frame 5.
    pb.request(Request::Seek(5)).expect("seek 5");
    let (n5, slot5) = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("frame 5 after idle sweep");
    assert_eq!(n5, 5);
    pb.release(slot5, 1);
}

#[test]
fn p2_3_disk_cache_lock_free_io_wide_checksum_and_staging_pool_bounds() {
    let dir = std::env::temp_dir().join(format!("ve-p23-reg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let disk = DiskCache::open_shared(DiskCacheConfig::with_dir(&dir, 256 * 1024 * 1024)).unwrap();

    // 1. Lock-free I/O: concurrent stats() during 32 MiB put() must not wait for file I/O.
    let (w, h) = (2048u32, 2048u32);
    let payload = Arc::new(vec![0x5Au8; (w as usize) * (h as usize) * 8]);
    let disk_bg = Arc::clone(&disk);
    let p_bg = Arc::clone(&payload);
    let (tx, rx) = mpsc::channel();
    let writer = std::thread::spawn(move || {
        tx.send(()).unwrap();
        disk_bg
            .put(
                ContentHash([7u8; 32]),
                w,
                h,
                wgpu::TextureFormat::Rgba16Float,
                &p_bg,
            )
            .unwrap();
    });
    rx.recv().unwrap();
    std::thread::sleep(Duration::from_millis(2));
    let t = Instant::now();
    let _ = disk.stats();
    let wait_ms = t.elapsed().as_secs_f64() * 1000.0;
    writer.join().unwrap();
    assert!(
        wait_ms < 20.0,
        "stats() blocked behind disk put I/O ({wait_ms:.2} ms)"
    );

    // 2. Old VECF0001 magic files are rejected cleanly (format version bump safety).
    let legacy_hash = ContentHash([0xABu8; 32]);
    let legacy_path = disk.dir().join(format!("{}.rf", legacy_hash.to_hex()));
    let mut legacy_bytes = Vec::new();
    legacy_bytes.extend_from_slice(b"VECF0001");
    legacy_bytes.extend_from_slice(&[0u8; 64]);
    std::fs::write(&legacy_path, &legacy_bytes).unwrap();
    assert!(legacy_path.exists());
    assert!(
        disk.get(legacy_hash).is_none(),
        "VECF0001 entries must be rejected cleanly after VECF0002 bump"
    );
    assert!(
        !legacy_path.exists(),
        "rejected VECF0001 entry must be unlinked from disk"
    );

    // 3. Direct COPY_SRC readback (0 copy detours) + bounded reusable staging pool.
    let gpu = Gpu::new(true).expect("GPU");
    let pool = TexturePool::with_budget_bytes(128 * 1024 * 1024);
    let comp = Compositor::with_pool(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
        pool.clone(),
    );
    let chain = EffectChain::with_pool(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
        pool,
    )
    .unwrap();
    let src_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("p23-reg-src"),
        size: wgpu::Extent3d {
            width: 256,
            height: 256,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let src_pic = Picture::from_view(src_tex.create_view(&Default::default()));
    let cache = TwoTierNodeCache::with_shared_disk(32 * 1024 * 1024, Arc::clone(&disk));

    for round in 0..3u8 {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let fx_out = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_pic,
                (256, 256),
                &[ChainPass::Single {
                    kind: "gpu-invert",
                    uniforms: &[],
                }],
            )
            .unwrap();
        cache.store(
            &gpu.device,
            &mut enc,
            &comp,
            ContentHash([20 + round; 32]),
            &fx_out,
            256,
            256,
            wgpu::TextureFormat::Rgba16Float,
        );
        gpu.queue.submit([enc.finish()]);
        cache.flush_pending_disk_writes(&gpu.device).unwrap();
    }
    let st = cache.staging_stats();
    assert_eq!(
        cache.copy_detours(),
        0,
        "EffectChain output with COPY_SRC must bypass encode_picture detour"
    );
    assert!(
        st.reused >= 2,
        "staging pool must reuse buffers across consecutive frames: {st:?}"
    );
    assert!(st.idle_buffers <= 4, "idle staging buffers bounded: {st:?}");
    assert!(
        st.live_bytes + st.idle_bytes <= 256 * 1024 * 1024,
        "staging pool bytes bounded <= 256 MiB: {st:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p2_2_project_kits_sole_holder_lowers_budget_and_trim_idle_clears_shared_pool() {
    let _parked_guard = PARKED_KITS_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let gpu = Gpu::new(true).expect("GPU");
    let cs = Arc::new(ColorSpaceRegistry::with_defaults());
    prewarm_project_kits(&gpu, cs).expect("prewarm");

    let initial = shared_compositor_pool_stats(&gpu, PICTURE, WorkingFormat::Float16).unwrap();
    assert_eq!(
        initial.strong_count, 1,
        "only PARKED_KITS should hold SharedPipelines before playback spawns"
    );

    // Single-frame project with Gaussian blur so frame 0 populates `shared.compositor.pool()`
    // without `Action::Ahead(1)` advancing the pool epoch and trimming idle targets beforehand.
    let raw = format!(
        r##"{{
  "schemaVersion": "{SCHEMA_VERSION}",
  "id": "p22-sole-budget-trim",
  "name": "p22-sole-budget-trim",
  "metadata": {{ "width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000" }},
  "timeline": {{
    "tracks": [{{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }}],
    "items": [{{
      "id": "s0", "trackId": "t0", "from": 0, "durationInFrames": 1, "type": "shape",
      "shapeType": "rectangle", "fillColor": "#ff5500",
      "effects": [{{ "id": "fx0", "enabled": true, "effect": {{ "type": "gpu-effect", "gpuEffectType": "gpu-gaussian-blur", "params": {{ "radius": 8, "samples": 16 }} }} }}],
      "transform": {{ "x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0, "opacity": 1 }}
    }}],
    "transitions": [], "keyframes": [], "compositions": []
  }}
}}"##
    );
    let project = Project::parse(&raw).unwrap();
    let low_budget = 96 * 1024 * 1024;
    let budget = MemoryBudget {
        texture_pool_bytes: low_budget,
        ..MemoryBudget::for_gpu(&gpu)
    };
    let (tx, rx) = mpsc::channel();
    let pb = Playback::spawn_project_with_budget(
        gpu.clone(),
        ProjectSetup {
            project,
            files: HashMap::new(),
            pictures: HashMap::new(),
            size: Some((256, 144)),
            stage_provider: None,
            disk_cache: None,
        },
        TestPresenter::new(&gpu, (256, 144), 2),
        budget,
        move |d| {
            let _ = tx.send((d.n, d.frame));
        },
    )
    .expect("spawn playback");

    // Play a single-frame span [0, 1) so frame 0 populates `shared.compositor.pool()` and
    // playback stops immediately without subsequent empty frames advancing the pool epoch.
    pb.request(Request::PlaySpan(Span {
        from: 0,
        end: Some(1),
        rate: (1, 1),
        repeat: None,
    }))
    .expect("play span 0..1");
    let (n0, slot0) = rx.recv_timeout(Duration::from_secs(5)).expect("frame 0");
    assert_eq!(n0, 0);
    pb.release(slot0, 1);

    let active = shared_compositor_pool_stats(&gpu, PICTURE, WorkingFormat::Float16).unwrap();
    assert_eq!(
        active.strong_count, 2,
        "sole ProjectKits must yield strong_count == 2 (1 PARKED_KITS + 1 live ProjectKits)"
    );
    assert_eq!(
        active.budget_bytes, low_budget,
        "apply_pool_budget must lower shared.compositor.pool() budget when sole holder"
    );
    assert!(
        active.pooled_bytes > 0,
        "rendering frame 0 with an effect must populate shared.compositor.pool(): initial={initial:?} active={active:?} sweeps={} failure={:?}",
        pb.idle_sweep_count(),
        pb.failure(),
    );

    pb.request(Request::Stop).expect("stop");
    assert!(
        pb.trigger_idle_sweep_and_wait(Duration::from_secs(5))
            .expect("idle sweep"),
        "idle sweep must complete"
    );
    let after_sweep = shared_compositor_pool_stats(&gpu, PICTURE, WorkingFormat::Float16).unwrap();
    assert_eq!(
        after_sweep.pooled_bytes, 0,
        "trim_idle() must drop shared.compositor.pool().pooled_bytes() to 0 when sole holder"
    );
    assert_eq!(
        after_sweep.live_bytes, initial.live_bytes,
        "idle sweep must release node_cache live textures back to baseline"
    );
}

#[test]
fn p2_2_export_transition_uses_export_pool_and_leaves_shared_pool_empty() {
    let _parked_guard = PARKED_KITS_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let gpu = Gpu::new(true).expect("GPU");

    // Part A: TransitionPainter::with_shared_pipelines allocates exclusively from export_pool.
    let shared_pool = TexturePool::with_budget_bytes(64 * 1024 * 1024);
    let export_pool = TexturePool::with_budget_bytes(64 * 1024 * 1024);
    let pipes =
        Arc::new(TransitionPipelines::new(&gpu.device, PICTURE, WorkingFormat::Float16).unwrap());
    let export_painter = TransitionPainter::with_shared_pipelines(pipes, export_pool.clone());
    let make_pic = |label: &str| {
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PICTURE,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        Picture::from_view(tex.create_view(&Default::default()))
    };
    let a = make_pic("tr-a");
    let b = make_pic("tr-b");
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let out = export_painter
        .paint(
            &gpu.device,
            &mut enc,
            "dissolve",
            &[0.5, 0.0, 0.0, 0.0],
            [&a, &b],
            (64, 64),
        )
        .unwrap();
    gpu.queue.submit([enc.finish()]);
    drop(out);
    assert!(
        export_pool.made() > 0,
        "export TransitionPainter must allocate transition textures from export_pool"
    );
    assert_eq!(shared_pool.made(), 0);
    assert_eq!(shared_pool.pooled_bytes(), 0);

    // Part B: End-to-end export with a real dissolve transition (both HW MP4 and RGBA PNG paths)
    // must never allocate from shared.compositor.pool() and must leave pooled_bytes == 0.
    let cs = Arc::new(ColorSpaceRegistry::with_defaults());
    prewarm_project_kits(&gpu, cs).expect("prewarm");
    let before = shared_compositor_pool_stats(&gpu, PICTURE, WorkingFormat::Float16).unwrap();
    assert_eq!(before.pooled_bytes, 0);

    let raw = format!(
        r##"{{
  "schemaVersion": "{SCHEMA_VERSION}",
  "id": "p22-export-transition",
  "name": "p22-export-transition",
  "metadata": {{ "width": 128, "height": 72, "fps": 30, "backgroundColor": "#000000" }},
  "timeline": {{
    "tracks": [{{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }}],
    "items": [
      {{
        "id": "left", "trackId": "t0", "from": 0, "durationInFrames": 12, "type": "shape",
        "shapeType": "rectangle", "fillColor": "#ff2222",
        "transform": {{ "x": 0, "y": 0, "width": 128, "height": 72, "rotation": 0, "opacity": 1 }}
      }},
      {{
        "id": "right", "trackId": "t0", "from": 12, "durationInFrames": 12, "type": "shape",
        "shapeType": "rectangle", "fillColor": "#2222ff",
        "transform": {{ "x": 0, "y": 0, "width": 128, "height": 72, "rotation": 0, "opacity": 1 }}
      }}
    ],
    "transitions": [{{
      "id": "tr0", "type": "crossfade", "presentation": "dissolve", "timing": "linear",
      "leftClipId": "left", "rightClipId": "right", "trackId": "t0",
      "durationInFrames": 8, "alignment": 0.5
    }}],
    "keyframes": [], "compositions": []
  }}
}}"##
    );
    let project = RenderProject::from_project(Project::parse(&raw).unwrap());
    let out_dir = std::env::temp_dir().join(format!("ve-p22-tr-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).unwrap();
    let cancel = AtomicBool::new(false);

    // 1. Hardware MP4 export path (`export.rs`).
    let mp4_path = out_dir.join("transition.mp4");
    let mp4_opts = ExportOptions {
        codec: ExportCodec::H264,
        audio_codec: ExportAudioCodec::None,
        ..ExportOptions::default()
    };
    let summary = export_project_with_options(
        &gpu,
        &project,
        HashMap::new(),
        8..16,
        &mp4_path,
        &mp4_opts,
        &cancel,
        |_| {},
    )
    .expect("HW MP4 transition export");
    assert_eq!(summary.frames, 8);
    let after_mp4 = shared_compositor_pool_stats(&gpu, PICTURE, WorkingFormat::Float16).unwrap();
    assert_eq!(
        after_mp4.pooled_bytes, 0,
        "HW export transition leaked pooled bytes into shared.compositor.pool()"
    );
    assert_eq!(
        after_mp4.made, before.made,
        "HW export transition allocated from shared.compositor.pool() instead of export_pool"
    );

    // 2. RGBA pipeline export path (`export/rgba_pipeline.rs`).
    let seq_dir = out_dir.join("seq");
    let png_opts = ExportOptions {
        codec: ExportCodec::PngSequence8,
        audio_codec: ExportAudioCodec::None,
        ..ExportOptions::default()
    };
    let seq_summary = export_project_with_options(
        &gpu,
        &project,
        HashMap::new(),
        8..16,
        &seq_dir,
        &png_opts,
        &cancel,
        |_| {},
    )
    .expect("RGBA PNG transition export");
    assert_eq!(seq_summary.frames, 8);
    let after_png = shared_compositor_pool_stats(&gpu, PICTURE, WorkingFormat::Float16).unwrap();
    assert_eq!(
        after_png.pooled_bytes, 0,
        "RGBA export transition leaked pooled bytes into shared.compositor.pool()"
    );
    assert_eq!(
        after_png.made, before.made,
        "RGBA export transition allocated from shared.compositor.pool() instead of export_pool"
    );

    let _ = std::fs::remove_dir_all(&out_dir);
}

#[test]
fn p2_3_aborted_or_failed_staging_map_drops_buffer_instead_of_repooling() {
    let gpu = Gpu::new(true).expect("GPU");
    let spool = StagingBufferPool::default();

    // 1. Mapped buffer dropped without unmap (e.g. failed get_mapped_range / error early return).
    let mut mapped_buf = spool.acquire(&gpu.device, 4096).expect("acquire mapped");
    mapped_buf.begin_map();
    let (tx, rx) = mpsc::channel();
    mapped_buf
        .buffer()
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    assert!(rx.recv().unwrap().is_ok());
    drop(mapped_buf);

    let st1 = spool.stats();
    assert_eq!(st1.created, 1);
    assert_eq!(st1.reused, 0);
    assert_eq!(st1.live_buffers, 0);
    assert_eq!(st1.live_bytes, 0);
    assert_eq!(
        st1.idle_buffers, 0,
        "still-mapped staging buffer must be dropped, NOT re-pooled"
    );
    assert_eq!(st1.idle_bytes, 0);

    // 2. Pending-map buffer aborted before poll completes (e.g. clear_vram during map_async).
    let mut pending_buf = spool.acquire(&gpu.device, 4096).expect("acquire pending");
    pending_buf.begin_map();
    let (tx_p, _rx_p) = mpsc::channel();
    pending_buf
        .buffer()
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx_p.send(r);
        });
    drop(pending_buf);
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());

    let st2 = spool.stats();
    assert_eq!(st2.created, 2);
    assert_eq!(st2.reused, 0);
    assert_eq!(st2.live_buffers, 0);
    assert_eq!(st2.idle_buffers, 0);

    // 3. Next acquire() must allocate a fresh valid unmapped buffer usable in GPU copy + map + recycle.
    let mut fresh = spool.acquire(&gpu.device, 4096).expect("acquire fresh");
    assert_eq!(spool.stats().created, 3);
    assert_eq!(spool.stats().reused, 0);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.clear_buffer(fresh.buffer(), 0, None);
    gpu.queue.submit([enc.finish()]);
    fresh.begin_map();
    let (tx3, rx3) = mpsc::channel();
    fresh
        .buffer()
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx3.send(r);
        });
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    assert!(rx3.recv().unwrap().is_ok());
    fresh.unmap_and_recycle();

    let st3 = spool.stats();
    assert_eq!(st3.live_buffers, 0);
    assert_eq!(st3.idle_buffers, 1);
    let reused = spool.acquire(&gpu.device, 4096).expect("acquire reused");
    assert_eq!(spool.stats().reused, 1);
    drop(reused);

    // 4. Defensive COPY_SRC dimension check: mismatched texture size takes safe detour.
    let dir = std::env::temp_dir().join(format!("ve-p23-dim-detour-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let disk = DiskCache::open_shared(DiskCacheConfig::with_dir(&dir, 64 * 1024 * 1024)).unwrap();
    let pool = TexturePool::with_budget_bytes(32 * 1024 * 1024);
    let comp = Compositor::with_pool(&gpu.device, PICTURE, WorkingFormat::Float16, pool.clone());
    let big_pooled = pool.take(
        &gpu.device,
        "oversized-copy-src",
        (128, 128),
        PICTURE,
        wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC,
    );
    let big_pic = Picture::from_pooled(big_pooled);
    let cache = TwoTierNodeCache::with_shared_disk(16 * 1024 * 1024, disk);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    cache.store(
        &gpu.device,
        &mut enc,
        &comp,
        ContentHash([0xCC; 32]),
        &big_pic,
        64,
        64,
        PICTURE,
    );
    gpu.queue.submit([enc.finish()]);
    cache.flush_pending_disk_writes(&gpu.device).unwrap();
    assert_eq!(
        cache.copy_detours(),
        1,
        "mismatched COPY_SRC texture dimensions must fall back to compositor detour"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p2_2_idle_sweep_is_noop_while_cached_playback_is_active() {
    let _parked_guard = PARKED_KITS_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let gpu = Gpu::new(true).expect("GPU");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let raw = format!(
        r##"{{
  "schemaVersion": "{SCHEMA_VERSION}",
  "id": "p22-cached-idle-guard",
  "name": "p22-cached-idle-guard",
  "metadata": {{ "width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000" }},
  "timeline": {{
    "tracks": [{{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }}],
    "items": [{{
      "id": "v0", "trackId": "t0", "from": 0, "durationInFrames": 20, "type": "video",
      "mediaId": "m", "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30,
      "sourceStart": 0, "sourceDuration": 20, "embeddedAudioMuted": true, "speed": 1,
      "transform": {{ "x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1 }}
    }}],
    "transitions": [], "keyframes": [], "compositions": []
  }}
}}"##
    );
    let project = Project::parse(&raw).unwrap();
    let (tx, rx) = mpsc::channel();
    let pb = Playback::spawn_project_with_budget(
        gpu.clone(),
        ProjectSetup {
            project,
            files: HashMap::from([("m".into(), clip.clone())]),
            pictures: HashMap::new(),
            size: Some((256, 144)),
            stage_provider: None,
            disk_cache: None,
        },
        TestPresenter::new(&gpu, (256, 144), 1),
        MemoryBudget::for_gpu(&gpu),
        move |d| {
            let _ = tx.send((d.n, d.frame));
        },
    )
    .expect("spawn playback");

    // Start cached playback with 1 presenter slot so producer blocks in acquire() right after frame 0.
    pb.request(Request::Cached(clip)).expect("start cached");
    let (n0, slot0) = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("cached frame 0");
    assert_eq!(n0, 0);
    // Send IdleSweep while cached playback is actively waiting for the next slot.
    pb.trigger_idle_sweep().expect("trigger idle sweep");
    std::thread::sleep(Duration::from_millis(30));
    pb.release(slot0, 1);

    for expected in 1..6usize {
        let (n, slot) = rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|e| panic!("cached frame {expected} failed: {e}"));
        assert_eq!(n, expected);
        pb.release(slot, 1);
    }
    assert_eq!(
        pb.failure(),
        None,
        "IdleSweep during active Cached playback must not close pre-render stream or fail"
    );
    assert_eq!(
        pb.idle_sweep_count(),
        0,
        "IdleSweep while Cached playback is active must be a no-op"
    );
}
