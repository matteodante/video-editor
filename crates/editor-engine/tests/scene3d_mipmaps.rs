#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::color_kit::OutputTarget;
use editor_engine::render_graph::{
    Scene3dAssetCache, Scene3dViewOptions, execute_scene_3d_with_cache,
};
use editor_engine::scene::{FrameDrawer, place};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::pool::{mip_level_count_for, texture_mip_bytes};
use editor_gpu::scene3d::Scene3dRenderer;
use editor_gpu::working::WorkingFormat;
use std::collections::HashMap;
use std::time::Instant;

fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h >> 15) & 1) as u32;
    let exp = ((h >> 10) & 0x1f) as u32;
    let frac = (h & 0x3ff) as u32;
    let bits = if exp == 0 {
        if frac == 0 {
            sign << 31
        } else {
            let mut e = -14i32;
            let mut m = frac;
            while (m & 0x400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x3ff;
            (sign << 31) | (((e + 127) as u32) << 23) | (m << 13)
        }
    } else if exp == 31 {
        (sign << 31) | (0xff << 23) | (frac << 13)
    } else {
        (sign << 31) | ((exp + 112) << 23) | (frac << 13)
    };
    f32::from_bits(bits)
}

fn readback_rgba8(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<u8> {
    let w = texture.width();
    let h = texture.height();
    let bpp = match texture.format() {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => 4u32,
        wgpu::TextureFormat::Rgba16Float => 8u32,
        other => panic!("unsupported readback format {other:?}"),
    };
    let row_bytes = (w * bpp) as usize;
    let padded = row_bytes.div_ceil(256) * 256;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("scene3d mipmap readback"),
        size: (padded * h as usize) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: Some(h),
            },
        },
        texture.size(),
    );
    gpu.queue.submit([enc.finish()]);
    let slice = buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mapped = slice.get_mapped_range().unwrap();

    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let dst = (y * w as usize + x) * 4;
            if bpp == 4 {
                let src = y * padded + x * 4;
                rgba[dst..dst + 4].copy_from_slice(&mapped[src..src + 4]);
            } else {
                let src = y * padded + x * 8;
                for c in 0..4 {
                    let bits = u16::from_le_bytes([mapped[src + c * 2], mapped[src + c * 2 + 1]]);
                    let f = f16_to_f32(bits).clamp(0.0, 1.0);
                    rgba[dst + c] = (f * 255.0).round() as u8;
                }
            }
        }
    }
    rgba
}

fn pixel(rgba: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

fn checkerboard_picture(gpu: &Gpu, size: (u32, u32)) -> Picture {
    let mut pixels = Vec::with_capacity((size.0 * size.1 * 4) as usize);
    for y in 0..size.1 {
        for x in 0..size.0 {
            let v = if (x + y).is_multiple_of(2) {
                255u8
            } else {
                0u8
            };
            pixels.extend_from_slice(&[v, v, v, 255]);
        }
    }
    Picture::upload(&gpu.device, &gpu.queue, &pixels, size)
}

#[test]
fn distant_oblique_3d_checkerboard_uses_mips_and_avoids_shimmer() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (320u32, 180u32);
    let mut media: HashMap<String, (Picture, (u32, u32))> = HashMap::new();
    media.insert(
        "checker".into(),
        (checkerboard_picture(&gpu, (256, 256)), (256, 256)),
    );

    for lit in [false, true] {
        let lights_json = if lit {
            r#"[{"id":"amb","name":"Ambient","trackId":"t0","from":0,"durationInFrames":30,"kind":"ambient","color":[1,1,1],"intensity":1.0,"castsShadows":false}]"#
        } else {
            "[]"
        };
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": {w}, "height": {h}, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "Floor", "kind": "video", "order": 0, "visible": true}}],
                    "items": [{{
                        "id": "card", "type": "image", "mediaId": "checker", "trackId": "t0",
                        "from": 0, "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 256, "height": 256, "rotation": 0, "opacity": 1}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 900], "rotation": [55, 0, 0]}}
                    }}],
                    "lights": {lights_json},
                    "transitions": [],
                    "keyframes": [{{
                        "itemId": "card",
                        "lanes": [{{
                            "property": "x",
                            "keyframes": [
                                {{"frame": 0, "value": 0.0, "easing": "linear"}},
                                {{"frame": 5, "value": 2.5, "easing": "linear"}}
                            ]
                        }}],
                        "links": [],
                        "expressions": []
                    }}]
                }}
            }}"##
        );
        let project = Project::parse(&json).expect("parse checkerboard 3D scene");
        let format = wgpu::TextureFormat::Rgba16Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let renderer = Scene3dRenderer::new(
            &gpu.device,
            format,
            WorkingFormat::Float16,
            compositor.pool().clone(),
        );
        let mut cache = Scene3dAssetCache::default();
        let pictures = |id: &str| media.get(id).map(|(p, sz)| (p, *sz));
        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project: &project,
            pictures: &pictures,
            place: &place,
            text: None,
            lottie: None,
            transitions: None,
            effects: None,
            pin: None,
            video: None,
            media_paths: None,
            node_cache: None,
            svg_cache: None,
            color: None,
        };
        let target_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene3d mipmap target"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });

        let mut frames = Vec::new();
        for f in 0..6 {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let (placed, _) = execute_scene_3d_with_cache(
                &drawer,
                &renderer,
                &mut cache,
                &mut enc,
                f,
                (w, h),
                false,
                Scene3dViewOptions::default(),
            )
            .expect("execute 3D scene");
            let resolved = drawer.resolve(&placed).expect("resolve");
            drawer
                .composite_frame(&mut enc, &target_tex, &resolved, OutputTarget::Sdr)
                .expect("composite");
            gpu.queue.submit([enc.finish()]);
            frames.push(readback_rgba8(&gpu, &target_tex));
        }

        // Still image mip chain must be built ONCE on frame 0 and reused on frames 1..5 (0 rebuilds).
        let (hits, misses) = cache.mip_cache_stats();
        assert_eq!(
            (hits, misses),
            (5, 1),
            "lit={lit}: expected 1 mip build + 5 cache hits across 6 frames, got hits={hits}, misses={misses}"
        );
        let expected_mip_bytes = texture_mip_bytes(
            256,
            256,
            mip_level_count_for(256, 256),
            wgpu::TextureFormat::Rgba8Unorm,
        );
        assert_eq!(cache.cached_mip_count(), 1);
        assert_eq!(cache.cached_mip_bytes(), expected_mip_bytes);
        assert_eq!(
            compositor.pool().live_bytes(),
            expected_mip_bytes,
            "pool live_bytes must account for the cached full mip chain"
        );
        drop(cache);
        assert_eq!(
            compositor.pool().live_bytes(),
            0,
            "zero pool leaks after cache drop"
        );

        let (x0, x1) = (w / 2 - 16, w / 2 + 16);
        let (y0, y1) = (h / 2 - 8, h / 2 + 8);
        let frame0 = &frames[0];
        let vals0: Vec<f64> = (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| f64::from(pixel(frame0, w, x, y)[0])))
            .collect();
        let mean0 = vals0.iter().sum::<f64>() / vals0.len() as f64;
        let std0 =
            (vals0.iter().map(|v| (v - mean0).powi(2)).sum::<f64>() / vals0.len() as f64).sqrt();

        let mut max_swing = 0.0f64;
        for y in y0..y1 {
            for x in x0..x1 {
                let mut lo = 255.0f64;
                let mut hi = 0.0f64;
                for frame in &frames {
                    let v = f64::from(pixel(frame, w, x, y)[0]);
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
                max_swing = max_swing.max(hi - lo);
            }
        }

        println!(
            "scene3d_mipmaps lit={lit}: mean={mean0:.2}, spatial_std={std0:.2}, temporal_max_swing={max_swing:.2}, hits={hits}, misses={misses}"
        );
        assert!(
            mean0 > 70.0 && mean0 < 190.0,
            "lit={lit}: expected mid-grey checkerboard interior, got mean={mean0:.1}"
        );
        assert!(
            std0 < 18.0,
            "lit={lit}: distant checkerboard aliased (expected spatial std < 18, got std={std0:.1}, mean={mean0:.1})"
        );
        assert!(
            max_swing < 22.0,
            "lit={lit}: distant checkerboard shimmered across sub-pixel motion (expected max_swing < 22, got {max_swing:.1})"
        );
    }
}

#[test]
fn lit_3d_quad_clamps_uv_edges_without_wrapping_opposite_side() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (320u32, 180u32);
    // Top half bright white, bottom half pure black: Repeat addressing under linear/anisotropic
    // filtering wraps black into the top edge of an oblique lit 3D quad.
    let mut pixels = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64u32 {
        let v = if y < 32 { 240u8 } else { 0u8 };
        for _ in 0..64u32 {
            pixels.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let split_pic = Picture::upload(&gpu.device, &gpu.queue, &pixels, (64, 64));
    let mut media: HashMap<String, (Picture, (u32, u32))> = HashMap::new();
    media.insert("split".into(), (split_pic, (64, 64)));

    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": {w}, "height": {h}, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "Floor", "kind": "video", "order": 0, "visible": true}}],
                "items": [{{
                    "id": "card", "type": "image", "mediaId": "split", "trackId": "t0",
                    "from": 0, "durationInFrames": 30,
                    "transform": {{"x": 0, "y": 0, "width": 520, "height": 520, "rotation": 0, "opacity": 1}},
                    "transform3d": {{"is3d": true, "position": [0, 62, 55], "rotation": [-90, 0, 0]}}
                }}],
                "cameras": [{{
                    "id": "cam", "name": "Cam", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "mode": "twoNode",
                    "position": [0, -165, -400],
                    "pointOfInterest": [0, 40, 35],
                    "focalLengthMm": 45,
                    "filmSizeMm": 36
                }}],
                "lights": [{{
                    "id": "amb", "name": "Ambient", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "kind": "ambient", "color": [1, 1, 1], "intensity": 1.0, "castsShadows": false
                }}],
                "transitions": [],
                "keyframes": []
            }}
        }}"##
    );
    let project = Project::parse(&json).expect("parse lit clamp test project");
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let mut cache = Scene3dAssetCache::default();
    let pictures = |id: &str| media.get(id).map(|(p, sz)| (p, *sz));
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project: &project,
        pictures: &pictures,
        place: &place,
        text: None,
        lottie: None,
        transitions: None,
        effects: None,
        pin: None,
        video: None,
        media_paths: None,
        node_cache: None,
        svg_cache: None,
        color: None,
    };
    let target_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene3d clamp target"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let (placed, _) = execute_scene_3d_with_cache(
        &drawer,
        &renderer,
        &mut cache,
        &mut enc,
        0,
        (w, h),
        false,
        Scene3dViewOptions::default(),
    )
    .expect("execute lit clamp scene");
    let resolved = drawer.resolve(&placed).expect("resolve");
    drawer
        .composite_frame(&mut enc, &target_tex, &resolved, OutputTarget::Sdr)
        .expect("composite");
    gpu.queue.submit([enc.finish()]);
    let rgba = readback_rgba8(&gpu, &target_tex);
    drop(resolved);
    drop(placed);
    drop(cache);
    assert_eq!(compositor.pool().live_bytes(), 0);

    // Find the first non-black row along x = w / 2 (the far edge of the quad, v ≈ 0, bright white).
    let cx = w / 2;
    let top_y = (0..h)
        .find(|&y| pixel(&rgba, w, cx, y)[0] > 10)
        .expect("expected lit quad to be visible at center x");
    let edge_luma = pixel(&rgba, w, cx, top_y)[0];
    let inner_luma = pixel(&rgba, w, cx, top_y + 4)[0];
    assert!(
        edge_luma.abs_diff(inner_luma) <= 8,
        "lit 3D quad far edge wrapped dark opposite side: edge={edge_luma}, inner={inner_luma} at y={top_y}"
    );
}

#[test]
#[ignore = "needs --release and an uncontended GPU"]
fn perf_20_layer_3d_1080p_mipmaps() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (1920u32, 1080u32);
    let mut tracks_json = Vec::new();
    let mut items_json = Vec::new();
    let mut media: HashMap<String, (Picture, (u32, u32))> = HashMap::new();

    for i in 0..20u32 {
        tracks_json.push(format!(
            r#"{{"id": "t{i}", "name": "V{i}", "kind": "video", "order": {order}, "visible": true}}"#,
            order = 19 - i
        ));
        let col = (i % 5) as f64;
        let row = (i / 5) as f64;
        let x = -600.0 + col * 300.0;
        let y = -300.0 + row * 200.0;
        let z = -150.0 + f64::from(i) * 45.0;
        let rx = 15.0 + (i % 3) as f64 * 12.0;
        let ry = -30.0 + col * 15.0;
        items_json.push(format!(
            r#"{{
                "id": "p{i}", "type": "image", "mediaId": "m{i}", "trackId": "t{i}",
                "from": 0, "durationInFrames": 120,
                "transform": {{"x": {x}, "y": {y}, "width": 640, "height": 360, "rotation": 0, "opacity": 1}},
                "transform3d": {{"is3d": true, "position": [{x}, {y}, {z}], "rotation": [{rx}, {ry}, 0]}}
            }}"#
        ));
        let mut pixels = Vec::with_capacity(640 * 360 * 4);
        for py in 0..360u32 {
            for px in 0..640u32 {
                let c = if ((px + py + i) & 1) == 0 {
                    [
                        ((i * 37 + 80) % 255) as u8,
                        ((i * 71 + 60) % 255) as u8,
                        ((i * 113 + 90) % 255) as u8,
                        255,
                    ]
                } else {
                    [20, 24, 30, 255]
                };
                pixels.extend_from_slice(&c);
            }
        }
        media.insert(
            format!("m{i}"),
            (
                Picture::upload(&gpu.device, &gpu.queue, &pixels, (640, 360)),
                (640, 360),
            ),
        );
    }

    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": {w}, "height": {h}, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [{}],
                "items": [{}],
                "transitions": [],
                "keyframes": []
            }}
        }}"##,
        tracks_json.join(","),
        items_json.join(",")
    );
    let project = Project::parse(&json).expect("parse 20-layer 3D 1080p project");
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let mut cache = Scene3dAssetCache::default();
    let pictures = |id: &str| media.get(id).map(|(p, sz)| (p, *sz));
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project: &project,
        pictures: &pictures,
        place: &place,
        text: None,
        lottie: None,
        transitions: None,
        effects: None,
        pin: None,
        video: None,
        media_paths: None,
        node_cache: None,
        svg_cache: None,
        color: None,
    };

    let target_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene3d 20-layer bench target"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });

    // Cold frame (includes first-time mip generation for all 20 layers).
    let cold_start = Instant::now();
    {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (placed, _) = execute_scene_3d_with_cache(
            &drawer,
            &renderer,
            &mut cache,
            &mut enc,
            0,
            (w, h),
            false,
            Scene3dViewOptions::default(),
        )
        .expect("cold frame");
        let resolved = drawer.resolve(&placed).unwrap();
        drawer
            .composite_frame(&mut enc, &target_tex, &resolved, OutputTarget::Sdr)
            .unwrap();
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
    }
    let cold_ms = cold_start.elapsed().as_secs_f64() * 1000.0;
    let cached_live_bytes = compositor.pool().live_bytes();
    let cached_pooled_bytes = compositor.pool().pooled_bytes();
    let cached_mip_bytes = cache.cached_mip_bytes();

    // Warmup 5 frames.
    for f in 1..6 {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (placed, _) = execute_scene_3d_with_cache(
            &drawer,
            &renderer,
            &mut cache,
            &mut enc,
            f,
            (w, h),
            false,
            Scene3dViewOptions::default(),
        )
        .expect("warmup");
        let resolved = drawer.resolve(&placed).unwrap();
        drawer
            .composite_frame(&mut enc, &target_tex, &resolved, OutputTarget::Sdr)
            .unwrap();
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
    }

    let (hits_before_steady, misses_before_steady) = cache.mip_cache_stats();

    // Steady-state cached stills: 60 frames.
    const FRAMES: i64 = 60;
    let steady_start = Instant::now();
    for f in 0..FRAMES {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (placed, _) = execute_scene_3d_with_cache(
            &drawer,
            &renderer,
            &mut cache,
            &mut enc,
            f,
            (w, h),
            false,
            Scene3dViewOptions::default(),
        )
        .expect("steady frame");
        let resolved = drawer.resolve(&placed).unwrap();
        drawer
            .composite_frame(&mut enc, &target_tex, &resolved, OutputTarget::Sdr)
            .unwrap();
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
    }
    let steady_ms = steady_start.elapsed().as_secs_f64() * 1000.0 / FRAMES as f64;
    let (hits_after_steady, misses_after_steady) = cache.mip_cache_stats();
    assert_eq!(
        misses_after_steady, misses_before_steady,
        "steady-state cached stills must perform 0 mip rebuilds"
    );
    assert_eq!(
        hits_after_steady - hits_before_steady,
        (FRAMES as u64) * 20,
        "every steady frame must hit all 20 cached mip chains"
    );

    // Worst-case uncached rebuilds (clearing cache every frame): 20 frames.
    const REBUILD_FRAMES: i64 = 20;
    let rebuild_start = Instant::now();
    for f in 0..REBUILD_FRAMES {
        cache.clear();
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (placed, _) = execute_scene_3d_with_cache(
            &drawer,
            &renderer,
            &mut cache,
            &mut enc,
            f,
            (w, h),
            false,
            Scene3dViewOptions::default(),
        )
        .expect("rebuild frame");
        let resolved = drawer.resolve(&placed).unwrap();
        drawer
            .composite_frame(&mut enc, &target_tex, &resolved, OutputTarget::Sdr)
            .unwrap();
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
    }
    let rebuild_ms = rebuild_start.elapsed().as_secs_f64() * 1000.0 / REBUILD_FRAMES as f64;

    println!(
        "20-layer 3D 1080p ({}): cold={cold_ms:.2} ms, steady_cached={steady_ms:.2} ms/frame ({:.1} fps), rebuild_all_20={rebuild_ms:.2} ms/frame, mip_cache={cached_mip_bytes} B, pool_live={cached_live_bytes} B, pool_idle={cached_pooled_bytes} B",
        gpu.adapter_name,
        1000.0 / steady_ms
    );

    drop(cache);
    assert_eq!(compositor.pool().live_bytes(), 0);
}
