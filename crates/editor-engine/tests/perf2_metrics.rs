#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_core::render_plan::ContentHash;
use editor_engine::disk_cache::{DiskCache, DiskCacheConfig};
use editor_engine::kits::{Effects, Texts, Transitions};
use editor_engine::playback::{Playback, ProjectSetup};
use editor_engine::ram_cache::MemoryBudget;
use editor_engine::render_graph::TwoTierNodeCache;
use editor_engine::retime::RetimePasses;
use editor_engine::scene::{FrameDrawer, VideoKit, place};
use editor_engine::video::Videos;
use editor_gpu::color::{ColorSpaceRegistry, YuvToLinear};
use editor_gpu::compositing::pin::PinWarper;
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::{Gpu, allocated_bytes};
use editor_gpu::effect_chain::{ChainPass, EffectChain};
use editor_gpu::effects::blur::{FlowPair, GatherStep, VectorBlur, VectorSample};
use editor_gpu::effects::flow::{FlowDetail, FlowEdges, FlowSize, OpticalFlow};
use editor_gpu::interop::Importer;
use editor_gpu::pool::TexturePool;
use editor_gpu::viewport::{Blit, FramePresenter, PresentError, Target};
use editor_gpu::working::WorkingFormat;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

fn stats_ms(mut samples: Vec<f64>) -> (f64, f64, f64) {
    samples.sort_by(|a, b| a.total_cmp(b));
    let min = samples[0];
    let med = samples[samples.len() / 2];
    let max = samples[samples.len() - 1];
    (min, med, max)
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

struct DummyPresenter {
    size: (u32, u32),
    format: wgpu::TextureFormat,
    textures: Vec<wgpu::Texture>,
    in_use: Vec<bool>,
}

impl DummyPresenter {
    fn new(gpu: &Gpu, size: (u32, u32), slots: usize) -> Self {
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let textures = (0..slots)
            .map(|_| {
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("perf2-presenter"),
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

impl FramePresenter for DummyPresenter {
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
#[ignore = "PERF-2 benchmark; run explicitly with --ignored"]
fn perf2_baseline_p2_1_blur_flow_and_retime() {
    let gpu = Gpu::new(false).expect("GPU");
    let (w, h) = (3840u32, 2160u32);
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
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    };
    let t0 = make_tex("p21-t0");
    let t1 = make_tex("p21-t1");
    let out = make_tex("p21-out");
    let out_view = out.create_view(&Default::default());

    let blur_pool = TexturePool::with_budget_bytes(512 * 1024 * 1024);
    let before_flow = allocated_bytes(&gpu.device).unwrap_or(0);
    let flow = OpticalFlow::new(
        &gpu.device,
        WorkingFormat::Float16,
        size,
        FlowDetail::Normal,
    );
    let after_flow = allocated_bytes(&gpu.device).unwrap_or(0);
    let blur = VectorBlur::with_pool(
        &gpu.device,
        WorkingFormat::Float16,
        size,
        flow.flow_size,
        blur_pool.clone(),
    );
    let after_blur_new = allocated_bytes(&gpu.device).unwrap_or(0);

    // Measure flow gap once
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let gap = flow.measure(&gpu.device, &mut enc, &t0, &t1);
    gpu.queue.submit([enc.finish()]);
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();

    // Warm + 5 runs interpolate 4K
    for _ in 0..2 {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        flow.interpolate(
            &gpu.device,
            &mut enc,
            &t0,
            &t1,
            &gap,
            0.5,
            &out_view,
            FlowEdges::Mix,
        );
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
    }
    let mut interp_ms = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        flow.interpolate(
            &gpu.device,
            &mut enc,
            &t0,
            &t1,
            &gap,
            0.5,
            &out_view,
            FlowEdges::Mix,
        );
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        interp_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }

    // Multi-sample VectorBlur (First + Middle + Last) to trigger accumulators allocation
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let sample_still = VectorSample {
        picture: &t0,
        before: None,
        after: None,
        extent: 1.0,
        weight: 0.33,
    };
    blur.pass(
        &gpu.device,
        &mut enc,
        &sample_still,
        GatherStep::First,
        None,
    )
    .unwrap();
    blur.pass(
        &gpu.device,
        &mut enc,
        &sample_still,
        GatherStep::Middle,
        None,
    )
    .unwrap();
    blur.pass(
        &gpu.device,
        &mut enc,
        &sample_still,
        GatherStep::Last,
        Some(&out_view),
    )
    .unwrap();
    gpu.queue.submit([enc.finish()]);
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let blur_live_after_accum = blur_pool.live_bytes();
    blur_pool.clear();
    let after_blur_accum = allocated_bytes(&gpu.device).unwrap_or(0);

    // 5 runs VectorBlur (!moving)
    let mut blur_still_ms = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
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
        .unwrap();
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        blur_still_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }

    // 5 runs VectorBlur (moving)
    let pair = FlowPair::from(&gap);
    let mut blur_moving_ms = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        blur.pass(
            &gpu.device,
            &mut enc,
            &VectorSample {
                picture: &t0,
                before: Some(pair),
                after: Some(pair),
                extent: 1.0,
                weight: 1.0,
            },
            GatherStep::Only,
            Some(&out_view),
        )
        .unwrap();
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        blur_moving_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }

    // Measure RetimePasses staged retention during sequential export frames
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let raw = format!(
        r##"{{
  "schemaVersion": "{SCHEMA_VERSION}",
  "id": "retime-staged-bench",
  "name": "retime-staged-bench",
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
    let mut max_live_between_frames = 0u64;
    for f in 0..12i64 {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let placed = drawer
            .layers_with_passes(&mut enc, f, (256, 144), true, Default::default(), None)
            .unwrap()
            .0;
        drop(placed);
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);
        max_live_between_frames = max_live_between_frames.max(pool.live_bytes());
    }

    let (imin, imed, imax) = stats_ms(interp_ms);
    let (smin, smed, smax) = stats_ms(blur_still_ms);
    let (mmin, mmed, mmax) = stats_ms(blur_moving_ms);
    println!(
        "[P2.1] 4K flow_alloc={:.1} MiB blur_new_delta={:.1} MiB blur_after_accum_delta={:.1} MiB blur_pool_live_after_last={:.1} MiB",
        mib(after_flow.saturating_sub(before_flow)),
        mib(after_blur_new.saturating_sub(after_flow)),
        mib(after_blur_accum.saturating_sub(after_flow)),
        mib(blur_live_after_accum)
    );
    println!(
        "[P2.1] 4K interp(5x): min={imin:.2} med={imed:.2} max={imax:.2} ms | blur_still(5x): min={smin:.2} med={smed:.2} max={smax:.2} ms | blur_moving(5x): min={mmin:.2} med={mmed:.2} max={mmax:.2} ms"
    );
    println!(
        "[P2.1] retime sequential export live_bytes retained between frames: {} bytes ({:.1} frames @ 256x144 f16)",
        max_live_between_frames,
        max_live_between_frames as f64 / (256.0 * 144.0 * 8.0)
    );
}

#[test]
#[ignore = "PERF-2 benchmark; run explicitly with --ignored"]
fn perf2_baseline_p2_2_pipelines_and_playback_open() {
    let gpu = Gpu::new(false).expect("GPU");
    let cs = Arc::new(ColorSpaceRegistry::with_defaults());

    // Measure standalone export-like pipeline compilation (5 runs)
    let mut compile_ms = Vec::new();
    let before_3 = allocated_bytes(&gpu.device).unwrap_or(0);
    let mut held = Vec::new();
    for i in 0..5 {
        let t = Instant::now();
        let comp = Compositor::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        );
        let pool = comp.pool().clone();
        let pin = PinWarper::with_pool(&gpu.device, wgpu::TextureFormat::Rgba16Float, pool.clone());
        let fx = Effects::with_pool_and_color_spaces(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
            pool.clone(),
            cs.clone(),
        )
        .unwrap();
        let tr = Transitions::with_pool(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
            pool,
        )
        .unwrap();
        let tx = Texts::new(&gpu.device, wgpu::TextureFormat::Rgba16Float);
        tx.warm(&gpu.device, &gpu.queue);
        let yuv = YuvToLinear::new(&gpu.device, WorkingFormat::Float16);
        let blit = Blit::new(&gpu.device, wgpu::TextureFormat::Bgra8Unorm);
        compile_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        if i < 3 {
            held.push((comp, pin, fx, tr, tx, yuv, blit));
        }
    }
    let after_3 = allocated_bytes(&gpu.device).unwrap_or(0);
    drop(held);

    // Measure Playback::spawn_project cold open (3 sequential opens on a fresh device)
    let gpu2 = Gpu::new(false).expect("GPU2");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let raw = format!(
        r##"{{
  "schemaVersion": "{SCHEMA_VERSION}",
  "id": "p22-open",
  "name": "p22-open",
  "metadata": {{ "width": 1920, "height": 1080, "fps": 30, "backgroundColor": "#000000" }},
  "timeline": {{
    "tracks": [{{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }}],
    "items": [{{
      "id": "v0", "trackId": "t0", "from": 0, "durationInFrames": 30, "type": "video",
      "mediaId": "m", "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30,
      "sourceStart": 0, "sourceDuration": 30, "embeddedAudioMuted": true, "speed": 1,
      "transform": {{ "x": 0, "y": 0, "width": 1920, "height": 1080, "rotation": 0, "opacity": 1 }}
    }}],
    "transitions": [], "keyframes": [], "compositions": []
  }}
}}"##
    );
    let project = Project::parse(&raw).unwrap();
    let mut open_ms = Vec::new();
    let before_open = allocated_bytes(&gpu2.device).unwrap_or(0);
    let mut playbacks = Vec::new();
    for _ in 0..3 {
        let t = Instant::now();
        let pb = Playback::spawn_project_with_budget(
            gpu2.clone(),
            ProjectSetup {
                project: project.clone(),
                files: HashMap::from([("m".into(), clip.clone())]),
                pictures: HashMap::new(),
                size: Some((1920, 1080)),
                stage_provider: None,
                disk_cache: None,
            },
            DummyPresenter::new(&gpu2, (1920, 1080), 2),
            MemoryBudget::for_gpu(&gpu2),
            |_| {},
        )
        .unwrap();
        open_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        playbacks.push(pb);
    }
    let after_3_open = allocated_bytes(&gpu2.device).unwrap_or(0);
    // Measure paused idle sweep after rendering a frame on playback 0
    let (tx, rx) = mpsc::channel();
    let pb_sweep = Playback::spawn_project_with_budget(
        gpu2.clone(),
        ProjectSetup {
            project: project.clone(),
            files: HashMap::from([("m".into(), clip)]),
            pictures: HashMap::new(),
            size: Some((1920, 1080)),
            stage_provider: None,
            disk_cache: None,
        },
        DummyPresenter::new(&gpu2, (1920, 1080), 2),
        MemoryBudget::for_gpu(&gpu2),
        move |d| {
            let _ = tx.send((d.n, d.frame));
        },
    )
    .unwrap();
    pb_sweep
        .request(editor_engine::schedule::Request::Seek(0))
        .unwrap();
    let (_, slot) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    pb_sweep.release(slot, 1);
    let before_sweep = allocated_bytes(&gpu2.device).unwrap_or(0);
    assert!(
        pb_sweep
            .trigger_idle_sweep_and_wait(Duration::from_secs(5))
            .unwrap()
    );
    let after_sweep = allocated_bytes(&gpu2.device).unwrap_or(0);
    drop(pb_sweep);
    drop(playbacks);
    let after_close = allocated_bytes(&gpu2.device).unwrap_or(0);

    let (cmin, cmed, cmax) = stats_ms(compile_ms);
    println!(
        "[P2.2] kit_compile(5x): min={cmin:.2} med={cmed:.2} max={cmax:.2} ms | 3x kits GPU delta={:.1} MiB",
        mib(after_3.saturating_sub(before_3))
    );
    println!(
        "[P2.2] playback_open 3x (1920x1080): [{:.2}, {:.2}, {:.2}] ms | 3x open GPU delta={:.1} MiB | after close GPU delta={:.1} MiB | idle_sweep_freed={:.1} MiB",
        open_ms[0],
        open_ms[1],
        open_ms[2],
        mib(after_3_open.saturating_sub(before_open)),
        mib(after_close.saturating_sub(before_open)),
        mib(before_sweep.saturating_sub(after_sweep))
    );
}

#[test]
#[ignore = "PERF-2 benchmark; run explicitly with --ignored"]
fn perf2_baseline_p2_3_disk_cache_and_staging() {
    let dir = std::env::temp_dir().join(format!("ve-p23-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (w, h) = (3840u32, 2160u32);
    let payload_len = (w as usize) * (h as usize) * 8; // 66,355,200 bytes (4K Rgba16Float)
    let mut payload = vec![0u8; payload_len];
    for (i, b) in payload.iter_mut().enumerate() {
        *b = (i.wrapping_mul(31) ^ (i >> 8)) as u8;
    }

    let disk = DiskCache::open_shared(DiskCacheConfig::with_dir(&dir, 512 * 1024 * 1024)).unwrap();

    // 5x put + 5x get (66 MB 4K frame)
    let mut put_ms = Vec::new();
    let mut get_ms = Vec::new();
    for i in 0..5u8 {
        let hash = ContentHash([i + 1; 32]);
        let t = Instant::now();
        disk.put(hash, w, h, wgpu::TextureFormat::Rgba16Float, &payload)
            .unwrap();
        put_ms.push(t.elapsed().as_secs_f64() * 1000.0);

        let t = Instant::now();
        let got = disk.get(hash).unwrap();
        get_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(got.bytes.len(), payload_len);
    }

    // Lock contention check: measure how long a concurrent reader waits for stats() during a 66 MB put()
    let disk_bg = Arc::clone(&disk);
    let (tx_start, rx_start) = mpsc::channel();
    let payload_arc = Arc::new(payload);
    let p_bg = Arc::clone(&payload_arc);
    let handle = std::thread::spawn(move || {
        tx_start.send(()).unwrap();
        let hash = ContentHash([99u8; 32]);
        disk_bg
            .put(hash, w, h, wgpu::TextureFormat::Rgba16Float, &p_bg)
            .unwrap();
    });
    rx_start.recv().unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let t_wait = Instant::now();
    let _st = disk.stats();
    let lock_wait_ms = t_wait.elapsed().as_secs_f64() * 1000.0;
    handle.join().unwrap();

    // Check COPY_SRC on EffectChain output + TwoTierNodeCache staging allocations
    let gpu = Gpu::new(false).expect("GPU");
    let pool = TexturePool::with_budget_bytes(512 * 1024 * 1024);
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
        pool.clone(),
    )
    .unwrap();
    let src_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("p23-src"),
        size: wgpu::Extent3d {
            width: 1920,
            height: 1080,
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
    let fx_out = chain
        .paint(
            &gpu.device,
            &mut enc,
            &src_pic,
            (1920, 1080),
            &[ChainPass::Single {
                kind: "gpu-invert",
                uniforms: &[],
            }],
        )
        .unwrap();
    let fx_has_copy_src = fx_out
        .texture()
        .is_some_and(|t| t.usage().contains(wgpu::TextureUsages::COPY_SRC));
    let cache = TwoTierNodeCache::with_shared_disk(64 * 1024 * 1024, Arc::clone(&disk));
    let before_store_made = pool.made();
    let before_staging_bytes = allocated_bytes(&gpu.device).unwrap_or(0);
    for i in 0..8u8 {
        cache.store(
            &gpu.device,
            &mut enc,
            &comp,
            ContentHash([10 + i; 32]),
            &fx_out,
            1920,
            1080,
            wgpu::TextureFormat::Rgba16Float,
        );
    }
    let after_store_made = pool.made();
    let after_staging_bytes = allocated_bytes(&gpu.device).unwrap_or(0);
    gpu.queue.submit([enc.finish()]);
    cache.flush_pending_disk_writes(&gpu.device).unwrap();

    let staging_after_flush = cache.staging_stats();
    let (pmin, pmed, pmax) = stats_ms(put_ms);
    let (gmin, gmed, gmax) = stats_ms(get_ms);
    println!(
        "[P2.3] 66 MiB put(5x): min={pmin:.2} med={pmed:.2} max={pmax:.2} ms ({:.0} MB/s) | get(5x): min={gmin:.2} med={gmed:.2} max={gmax:.2} ms ({:.0} MB/s) | lock_wait_during_put={lock_wait_ms:.2} ms",
        66.3552 / (pmed / 1000.0),
        66.3552 / (gmed / 1000.0),
    );
    println!(
        "[P2.3] EffectChain COPY_SRC={fx_has_copy_src} | copy_detours={} | extra_pool_tex_on_8_stores={} | 8x1080p_staging_gpu_delta={:.1} MiB | staging_after_flush={:?}",
        cache.copy_detours(),
        after_store_made.saturating_sub(before_store_made),
        mib(after_staging_bytes.saturating_sub(before_staging_bytes)),
        staging_after_flush
    );

    let _ = std::fs::remove_dir_all(&dir);
}
