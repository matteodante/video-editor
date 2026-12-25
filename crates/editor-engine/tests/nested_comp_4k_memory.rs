//! Regression tests for nested-composition 4K float32 export memory reuse and GPU wait ceilings.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::ram_cache::MemoryBudget;
use editor_engine::scene::{FrameDrawer, VideoKit, place};
use editor_engine::video::Videos;
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_gpu::pool::TexturePool;
use std::collections::HashMap;
use std::path::PathBuf;

fn make_nested_2560x1920_float32_project() -> Project {
    let raw = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "id": "nested-4k-mem",
            "name": "Nested 4K Memory Regression",
            "metadata": {{
                "width": 1080,
                "height": 1920,
                "fps": 30,
                "backgroundColor": "#000000",
                "workingFormat": "float32"
            }},
            "media": {{ "m0": "testsrc2-256x144-30fps.mp4" }},
            "timeline": {{
                "tracks": [
                    {{ "id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }}
                ],
                "items": [
                    {{
                        "id": "comp-layer",
                        "type": "composition",
                        "trackId": "t0",
                        "compositionId": "wide-comp",
                        "from": 0,
                        "durationInFrames": 30,
                        "sourceStart": 0,
                        "compositionWidth": 2560,
                        "compositionHeight": 1920,
                        "transform": {{ "x": 0, "y": 0, "width": 2560, "height": 1920, "rotation": 0, "opacity": 1 }}
                    }}
                ],
                "transitions": [],
                "keyframes": [],
                "compositions": [
                    {{
                        "id": "wide-comp",
                        "name": "Wide 4:3 Nested",
                        "fps": 30,
                        "width": 2560,
                        "height": 1920,
                        "durationInFrames": 30,
                        "tracks": [
                            {{ "id": "ct0", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }}
                        ],
                        "items": [
                            {{
                                "id": "v0",
                                "type": "video",
                                "trackId": "ct0",
                                "from": 0,
                                "durationInFrames": 30,
                                "mediaId": "m0",
                                "sourceWidth": 256,
                                "sourceHeight": 144,
                                "sourceFps": 30,
                                "sourceStart": 0,
                                "sourceDuration": 60,
                                "speed": 1,
                                "transform": {{ "x": 0, "y": 0, "width": 2560, "height": 1920, "rotation": 0, "opacity": 1 }}
                            }}
                        ],
                        "transitions": [],
                        "keyframes": []
                    }}
                ]
            }}
        }}"##
    );
    Project::parse(&raw).expect("parse nested float32 project")
}

#[test]
fn nested_2560x1920_float32_export_at_2160x3840_reuses_pool_without_churn() {
    let gpu = Gpu::new(false).expect("GPU");
    let project = make_nested_2560x1920_float32_project();
    let export_size = (2160, 3840);
    let working = editor_engine::kits::working_format_for(&gpu.device, project.working_format);
    let canvas_format = editor_gpu::working::texture_format(working);

    // Verify 16 GB host sizing lifts idle pool above 384 MiB to hold 5120x3840 target + 2 accumulators + root accumulators,
    // while keeping a strict 1536 MiB ceiling.
    let mid_budget = MemoryBudget::for_host_bytes(Some(16 * 1024 * 1024 * 1024), None);
    let (idle_budget, live_ceiling) = mid_budget.export_pool_budget_for_project(
        &project,
        export_size,
        canvas_format,
        Some(11 * 1024 * 1024 * 1024),
    );
    assert!(
        idle_budget > mid_budget.export_texture_pool_bytes,
        "export pool idle budget ({idle_budget}) must grow beyond default 384 MiB for 5120x3840 nested comp"
    );
    assert!(
        idle_budget <= 1536 * 1024 * 1024,
        "export pool idle budget ({idle_budget}) must stay within 1536 MiB cap on 16 GB hosts"
    );

    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let importer = Importer::new(&gpu).expect("importer");
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("m0".to_string(), clip.clone())]),
    )
    .with_frame_cache_bytes(0)
    .with_working_format(working);

    let pool = TexturePool::with_budget_bytes(idle_budget);
    pool.set_live_wait_ceiling(Some(live_ceiling));
    let compositor = Compositor::with_pool(&gpu.device, canvas_format, working, pool.clone());
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
    let orig = |m: &str| videos.original_path(m);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: None,
        original_path: Some(&orig),
        resolved_path: None,
        stages: None,
        queue: Some(&gpu.queue),
        retime: None,
        require_providers: false,
    };
    let empty_pics = |_: &str| None;
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format: canvas_format,
        project: &project,
        pictures: &empty_pics,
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
        label: Some("nested 4k export test canvas"),
        size: wgpu::Extent3d {
            width: export_size.0,
            height: export_size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: canvas_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });

    let mut made_after_warmup = 0usize;
    let mut peak_live_bytes = 0u64;
    for frame in 0..6i64 {
        pool.advance_frame();
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (placed, _) = drawer
            .layers_with_passes(&mut enc, frame, export_size, true, Default::default(), None)
            .expect("render nested 4k frame");
        peak_live_bytes = peak_live_bytes.max(pool.live_bytes());
        let layers = drawer.resolve(&placed).expect("resolve");
        drawer
            .composite_frame(
                &mut enc,
                &canvas,
                &layers,
                editor_engine::color_kit::OutputTarget::Sdr,
            )
            .expect("composite");
        peak_live_bytes = peak_live_bytes.max(pool.live_bytes());
        drop(layers);
        drop(placed);
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);
        pool.trim_stale(2);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("gpu poll");
        assert_eq!(pool.live_bytes(), 0, "frame {frame} leaked live pool bytes");
        assert!(
            pool.pooled_bytes() <= idle_budget,
            "pooled_bytes ({}) exceeded idle budget ({idle_budget})",
            pool.pooled_bytes()
        );
        if frame == 0 {
            made_after_warmup = pool.made();
        } else {
            assert_eq!(
                pool.made(),
                made_after_warmup,
                "frame {frame} allocated extra GPU textures (made={}, warmup={made_after_warmup})",
                pool.made()
            );
        }
    }
    assert!(
        peak_live_bytes <= live_ceiling,
        "peak live_bytes ({peak_live_bytes}) exceeded ceiling ({live_ceiling})"
    );
    assert!(
        pool.reused() > 0,
        "expected nested composition textures to be reused across frames"
    );
}

#[test]
fn texture_pool_waits_for_gpu_above_live_ceiling() {
    let gpu = Gpu::new(false).expect("GPU");
    let tex_bytes = editor_gpu::pool::texture_bytes(512, 512, wgpu::TextureFormat::Rgba32Float);
    let pool = TexturePool::with_budget_bytes(tex_bytes * 4);
    pool.set_live_wait_ceiling(Some(tex_bytes));
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;

    let t1 = pool.take(
        &gpu.device,
        "t1",
        (512, 512),
        wgpu::TextureFormat::Rgba32Float,
        usage,
    );
    assert_eq!(pool.gpu_waits(), 0);
    let t2 = pool.take(
        &gpu.device,
        "t2",
        (512, 512),
        wgpu::TextureFormat::Rgba32Float,
        usage,
    );
    assert_eq!(
        pool.gpu_waits(),
        1,
        "allocating above live_wait_ceiling must poll GPU first"
    );
    drop(t1);
    drop(t2);
    assert_eq!(pool.live_bytes(), 0);
}

#[test]
fn nested_2d_covering_placed_fast_path_skips_subcomp_blit_and_is_bit_identical() {
    let gpu = Gpu::new(false).expect("GPU");
    let raw = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "id": "nested-covering-fast",
            "name": "Nested 2D Covering Fast Path",
            "metadata": {{
                "width": 256,
                "height": 144,
                "fps": 30,
                "backgroundColor": "#000000",
                "workingFormat": "float16"
            }},
            "timeline": {{
                "tracks": [
                    {{ "id": "t-main", "name": "V1", "kind": "video", "visible": true, "muted": false, "locked": false, "solo": false, "volume": 0, "order": 0 }}
                ],
                "items": [
                    {{
                        "id": "outer-comp",
                        "type": "composition",
                        "trackId": "t-main",
                        "from": 0,
                        "durationInFrames": 30,
                        "label": "Nested",
                        "compositionId": "sub-1",
                        "compositionWidth": 256,
                        "compositionHeight": 144,
                        "sourceStart": 0,
                        "speed": 1,
                        "transform": {{ "x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1 }}
                    }}
                ],
                "transitions": [],
                "keyframes": [],
                "compositions": [
                    {{
                        "id": "sub-1",
                        "name": "Sub 256x144",
                        "width": 256,
                        "height": 144,
                        "fps": 30,
                        "durationInFrames": 30,
                        "tracks": [
                            {{ "id": "t-sub", "name": "V1", "kind": "video", "visible": true, "muted": false, "locked": false, "solo": false, "volume": 0, "order": 0 }}
                        ],
                        "items": [
                            {{
                                "id": "inner-clip",
                                "type": "video",
                                "trackId": "t-sub",
                                "from": 0,
                                "durationInFrames": 30,
                                "label": "Inner",
                                "mediaId": "m-1",
                                "sourceStart": 0,
                                "sourceDuration": 30,
                                "speed": 1,
                                "transform": {{ "x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1 }}
                            }}
                        ],
                        "transitions": [],
                        "keyframes": []
                    }}
                ]
            }}
        }}"##
    );
    let project = Project::parse(&raw).expect("parse nested project");
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let mut media_paths = HashMap::new();
    media_paths.insert("m-1".to_string(), fixture);

    let render_once = |with_cache: bool| -> (Vec<u8>, usize) {
        let working = editor_engine::kits::working_format_for(&gpu.device, project.working_format);
        let format = editor_gpu::working::texture_format(working);
        let pool = TexturePool::with_budget_bytes(64 * 1024 * 1024);
        let compositor = Compositor::with_pool(&gpu.device, format, working, pool.clone());
        let importer = Importer::new(&gpu).expect("importer");
        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, media_paths.clone())
            .with_frame_cache_bytes(0)
            .with_working_format(working);
        let node_cache = with_cache.then(|| {
            editor_engine::render_graph::TwoTierNodeCache::with_vram_budget(32 * 1024 * 1024)
        });
        let frames =
            |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
        let orig = |m: &str| videos.original_path(m);
        let kit = VideoKit {
            frames: &frames,
            frame_from_path: None,
            original_path: Some(&orig),
            resolved_path: None,
            stages: None,
            queue: Some(&gpu.queue),
            retime: None,
            require_providers: false,
        };
        let empty_pics = |_: &str| None;
        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project: &project,
            pictures: &empty_pics,
            place: &place,
            text: None,
            lottie: None,
            transitions: None,
            effects: None,
            pin: None,
            video: Some(&kit),
            media_paths: None,
            node_cache: node_cache.as_ref(),
            svg_cache: None,
            color: None,
        };

        let size = (256u32, 144u32);
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("covering-placed-check"),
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
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let bpp = editor_gpu::pool::bytes_per_texel(format) as u32;
        let row = (size.0 * bpp).div_ceil(256) * 256;
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("covering-placed-readback"),
            size: u64::from(row * size.1),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let (placed, _) = drawer
            .layers_with_passes(&mut enc, 5, size, true, Default::default(), None)
            .expect("layers_with_passes");
        let layers = drawer.resolve(&placed).expect("resolve");
        drawer
            .composite_frame(
                &mut enc,
                &target,
                &layers,
                editor_engine::color_kit::OutputTarget::Sdr,
            )
            .expect("composite");
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(size.1),
                },
            },
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
        let made = pool.made();
        drop(layers);
        drop(placed);
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let mapped = slice.get_mapped_range().expect("mapped");
        let mut raw_pixels = Vec::with_capacity((size.0 * size.1 * bpp) as usize);
        for y in 0..size.1 {
            let at = (y * row) as usize;
            raw_pixels.extend_from_slice(&mapped[at..at + (size.0 * bpp) as usize]);
        }
        drop(mapped);
        readback.unmap();
        (raw_pixels, made)
    };

    let (fast_rgba, fast_made) = render_once(false);
    let (cached_rgba, cached_made) = render_once(true);
    assert_eq!(
        fast_rgba, cached_rgba,
        "2D covering_placed fast path must produce bit-identical pixels"
    );
    assert!(
        fast_made < cached_made,
        "2D covering_placed fast path (made={fast_made}) must allocate fewer pool textures than composited path (made={cached_made})"
    );
}
