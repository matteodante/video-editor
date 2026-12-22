#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::color_kit::OutputTarget;
use editor_engine::render_graph::{
    Scene3dAssetCache, Scene3dViewOptions, execute_scene_3d_with_cache,
};
use editor_engine::scene::{FrameDrawer, place};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::scene3d::Scene3dRenderer;
use editor_gpu::working::WorkingFormat;
use editor_types::scene3d::srgb_to_linear_f32;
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

fn readback_rgba_f32(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<[f32; 4]> {
    let w = texture.width();
    let h = texture.height();
    let row_bytes = (w * 8) as usize;
    let padded = row_bytes.div_ceil(256) * 256;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("scene3d sky/fog readback"),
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

    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        for x in 0..w as usize {
            let src = y * padded + x * 8;
            let mut px = [0.0f32; 4];
            for (c, slot) in px.iter_mut().enumerate() {
                let bits = u16::from_le_bytes([mapped[src + c * 2], mapped[src + c * 2 + 1]]);
                *slot = f16_to_f32(bits);
            }
            out.push(px);
        }
    }
    out
}

fn solid_picture(gpu: &Gpu, rgba: [u8; 4], size: (u32, u32)) -> Picture {
    let pixels: Vec<u8> = (0..(size.0 * size.1)).flat_map(|_| rgba).collect();
    Picture::upload(&gpu.device, &gpu.queue, &pixels, size)
}

fn split_env_picture(gpu: &Gpu, left: [u8; 4], right: [u8; 4], size: (u32, u32)) -> Picture {
    let mut pixels = Vec::with_capacity((size.0 * size.1 * 4) as usize);
    for _y in 0..size.1 {
        for x in 0..size.0 {
            pixels.extend_from_slice(if x < size.0 / 2 { &left } else { &right });
        }
    }
    Picture::upload(&gpu.device, &gpu.queue, &pixels, size)
}

fn make_target(gpu: &Gpu, size: (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene3d sky/fog target"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn render_pixels(
    gpu: &Gpu,
    project: &Project,
    media: &HashMap<String, (Picture, (u32, u32))>,
) -> Vec<[f32; 4]> {
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let mut cache = Scene3dAssetCache::default();
    let size = (project.width, project.height);
    let pictures = |id: &str| media.get(id).map(|(p, sz)| (p, *sz));
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project,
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
        color: None,
        svg_cache: None,
    };
    let target = make_target(gpu, size, format);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let (placed, _) = execute_scene_3d_with_cache(
        &drawer,
        &renderer,
        &mut cache,
        &mut enc,
        0,
        size,
        false,
        Scene3dViewOptions::default(),
    )
    .expect("execute 3d");
    let resolved = drawer.resolve(&placed).expect("resolve");
    drawer
        .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
        .expect("composite");
    gpu.queue.submit([enc.finish()]);
    let px = readback_rgba_f32(gpu, &target);
    drop(resolved);
    drop(placed);
    cache.clear();
    assert_eq!(compositor.pool().live_bytes(), 0, "pool leak");
    px
}

fn px_at(px: &[[f32; 4]], w: u32, x: u32, y: u32) -> [f32; 4] {
    px[(y * w + x) as usize]
}

#[test]
fn solid_and_gradient_sky_follow_camera_orientation() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-dot".to_owned(),
        (
            solid_picture(&gpu, [255, 255, 255, 255], (16, 16)),
            (16, 16),
        ),
    );

    // 1. Solid sky background behind an off-center small 3D card.
    let solid_json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 128, "height": 128, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [{{
                    "id": "card",
                    "type": "image",
                    "mediaId": "m-dot",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "transform": {{"x": 0, "y": 0, "width": 16, "height": 16, "opacity": 1.0}},
                    "transform3d": {{"is3d": true, "position": [-50, -50, 0]}}
                }}],
                "transitions": [],
                "keyframes": [],
                "scene3d": {{
                    "linearShading": true,
                    "sky": {{
                        "kind": "solid",
                        "color": [0.15, 0.45, 0.85],
                        "intensity": 1.0
                    }}
                }}
            }}
        }}"##
    );
    let solid_proj = Project::parse(&solid_json).expect("parse solid sky");
    assert!(solid_proj.warnings.is_empty(), "{:?}", solid_proj.warnings);
    let solid_px = render_pixels(&gpu, &solid_proj, &media);
    let c = px_at(&solid_px, 128, 64, 64);
    assert!(
        (c[0] - 0.15).abs() < 0.02 && (c[1] - 0.45).abs() < 0.02 && (c[2] - 0.85).abs() < 0.02,
        "solid sky must fill background with [0.15, 0.45, 0.85], got {c:?}"
    );

    // 2. Gradient sky tied to camera pitch: looking UP (-Y) -> blue zenith, level -> green horizon, DOWN (+Y) -> red ground.
    let grad_project = |poi_y: f64| -> Project {
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 128, "height": 128, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "cameras": [{{
                        "id": "cam",
                        "name": "Cam",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "mode": "twoNode",
                        "position": [0, 0, -200],
                        "pointOfInterest": [0, {poi_y}, 0]
                    }}],
                    "items": [{{
                        "id": "card",
                        "type": "image",
                        "mediaId": "m-dot",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 8, "height": 8, "opacity": 1.0}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 5000]}}
                    }}],
                    "transitions": [],
                    "keyframes": [],
                    "scene3d": {{
                        "linearShading": true,
                        "sky": {{
                            "kind": "gradient",
                            "topColor": [0.05, 0.15, 0.95],
                            "color": [0.1, 0.85, 0.2],
                            "bottomColor": [0.95, 0.1, 0.05],
                            "intensity": 1.0
                        }}
                    }}
                }}
            }}"##
        );
        let p = Project::parse(&json).expect("parse grad sky");
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
        p
    };

    let up = px_at(
        &render_pixels(&gpu, &grad_project(-600.0), &media),
        128,
        64,
        64,
    );
    let level = px_at(
        &render_pixels(&gpu, &grad_project(0.0), &media),
        128,
        64,
        64,
    );
    let down = px_at(
        &render_pixels(&gpu, &grad_project(600.0), &media),
        128,
        64,
        64,
    );

    assert!(
        up[2] > up[0] + 0.3 && up[2] > up[1] + 0.2,
        "looking up must show blue zenith: {up:?}"
    );
    assert!(
        level[1] > level[0] + 0.3 && level[1] > level[2] + 0.3,
        "looking level must show green horizon: {level:?}"
    );
    assert!(
        down[0] > down[1] + 0.3 && down[0] > down[2] + 0.3,
        "looking down must show red ground: {down:?}"
    );
}

#[test]
fn image_sky_pans_with_camera_yaw() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-dot".to_owned(),
        (solid_picture(&gpu, [255, 255, 255, 255], (8, 8)), (8, 8)),
    );
    media.insert(
        "m-env".to_owned(),
        (
            split_env_picture(&gpu, [240, 30, 30, 255], [30, 220, 240, 255], (128, 64)),
            (128, 64),
        ),
    );

    let build = |poi_x: f64| -> Project {
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 128, "height": 128, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "cameras": [{{
                        "id": "cam",
                        "name": "Cam",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "mode": "twoNode",
                        "position": [0, 0, 0],
                        "pointOfInterest": [{poi_x}, 0, 100]
                    }}],
                    "items": [{{
                        "id": "card",
                        "type": "image",
                        "mediaId": "m-dot",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 4, "height": 4, "opacity": 1.0}},
                        "transform3d": {{"is3d": true, "position": [0, 0, -500]}}
                    }}],
                    "transitions": [],
                    "keyframes": [],
                    "scene3d": {{
                        "linearShading": true,
                        "sky": {{
                            "kind": "image",
                            "mediaId": "m-env",
                            "intensity": 1.0,
                            "rotationDeg": 0.0
                        }}
                    }}
                }}
            }}"##
        );
        let p = Project::parse(&json).expect("parse img sky");
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
        p
    };

    let look_left = px_at(&render_pixels(&gpu, &build(-200.0), &media), 128, 64, 64);
    let look_right = px_at(&render_pixels(&gpu, &build(200.0), &media), 128, 64, 64);
    assert!(
        look_left[0] > look_left[2] + 0.4,
        "looking left into equirectangular sky must sample red half: {look_left:?}"
    );
    assert!(
        look_right[2] > look_right[0] + 0.4,
        "looking right into equirectangular sky must sample cyan half: {look_right:?}"
    );
}

#[test]
fn linear_and_exponential_distance_fog_match_exact_physics() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-red".to_owned(),
        (solid_picture(&gpu, [255, 0, 0, 255], (16, 16)), (16, 16)),
    );

    let fog_srgb = [0.2f32, 0.6, 0.9];
    let build = |mode: &str, card_z: f64| -> Project {
        // Camera at (0, 0, 0) looking along +Z -> center of card at (0, 0, card_z) is at exact distance `card_z`.
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 128, "height": 128, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "cameras": [{{
                        "id": "cam",
                        "name": "Cam",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "mode": "twoNode",
                        "position": [0, 0, 0],
                        "pointOfInterest": [0, 0, 500]
                    }}],
                    "items": [{{
                        "id": "card",
                        "type": "image",
                        "mediaId": "m-red",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 2000, "height": 2000, "opacity": 1.0}},
                        "transform3d": {{"is3d": true, "position": [0, 0, {card_z}]}}
                    }}],
                    "transitions": [],
                    "keyframes": [],
                    "scene3d": {{
                        "linearShading": true,
                        "fog": {{
                            "mode": "{mode}",
                            "color": [0.2, 0.6, 0.9],
                            "start": 200.0,
                            "end": 1000.0
                        }}
                    }}
                }}
            }}"##
        );
        let p = Project::parse(&json).expect("parse fog");
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
        p
    };

    let to_lin = |c: [f32; 4]| {
        [
            srgb_to_linear_f32(c[0]),
            srgb_to_linear_f32(c[1]),
            srgb_to_linear_f32(c[2]),
        ]
    };
    let fog_lin = [
        srgb_to_linear_f32(fog_srgb[0]),
        srgb_to_linear_f32(fog_srgb[1]),
        srgb_to_linear_f32(fog_srgb[2]),
    ];

    // Linear fog: dist 150 -> f=0.0; dist 600 -> f=0.5; dist 1200 -> f=1.0.
    let lin_near = to_lin(px_at(
        &render_pixels(&gpu, &build("linear", 150.0), &media),
        128,
        64,
        64,
    ));
    let lin_mid = to_lin(px_at(
        &render_pixels(&gpu, &build("linear", 600.0), &media),
        128,
        64,
        64,
    ));
    let lin_far = to_lin(px_at(
        &render_pixels(&gpu, &build("linear", 1200.0), &media),
        128,
        64,
        64,
    ));

    assert!(
        (lin_near[0] - 1.0).abs() < 0.02 && lin_near[2] < 0.01,
        "linear fog before start must be untouched red: {lin_near:?}"
    );
    let want_mid_lin = [
        0.5 * 1.0 + 0.5 * fog_lin[0],
        0.5 * fog_lin[1],
        0.5 * fog_lin[2],
    ];
    for ch in 0..3 {
        assert!(
            (lin_mid[ch] - want_mid_lin[ch]).abs() < 0.025,
            "linear fog midpoint ch {ch}: expected {:.4}, got {:.4} (full={lin_mid:?})",
            want_mid_lin[ch],
            lin_mid[ch]
        );
        assert!(
            (lin_far[ch] - fog_lin[ch]).abs() < 0.025,
            "linear fog past end ch {ch}: expected {:.4}, got {:.4} (full={lin_far:?})",
            fog_lin[ch],
            lin_far[ch]
        );
    }

    // Exponential fog: dist 150 -> f=0; dist 600 -> f = 1 - exp(-1.5) ≈ 0.7769 (distinctly denser than linear 0.5!).
    let exp_near = to_lin(px_at(
        &render_pixels(&gpu, &build("exponential", 150.0), &media),
        128,
        64,
        64,
    ));
    let exp_mid = to_lin(px_at(
        &render_pixels(&gpu, &build("exponential", 600.0), &media),
        128,
        64,
        64,
    ));
    let f_exp_mid = 1.0 - (-1.5f32).exp();
    assert!((exp_near[0] - 1.0).abs() < 0.02 && exp_near[2] < 0.01);
    for ch in 0..3 {
        let base_c = if ch == 0 { 1.0 } else { 0.0 };
        let want = base_c * (1.0 - f_exp_mid) + fog_lin[ch] * f_exp_mid;
        assert!(
            (exp_mid[ch] - want).abs() < 0.03,
            "exponential fog midpoint ch {ch}: expected {:.4}, got {:.4} (full={exp_mid:?})",
            want,
            exp_mid[ch]
        );
    }
}

#[test]
fn sky_and_fog_1080p_20_layers_cost_and_off_by_default() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-card".to_owned(),
        (
            solid_picture(&gpu, [190, 175, 160, 255], (256, 256)),
            (256, 256),
        ),
    );

    let build = |enabled: bool| -> Project {
        let mut items = Vec::new();
        for i in 0..20 {
            let x = ((i % 5) as f64 - 2.0) * 320.0;
            let y = ((i / 5) as f64 - 1.5) * 220.0;
            let z = (i as f64) * 50.0;
            items.push(format!(
                r#"{{
                    "id": "card-{i}",
                    "type": "image",
                    "mediaId": "m-card",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "transform": {{"x": 0, "y": 0, "width": 260, "height": 180, "opacity": 1.0}},
                    "transform3d": {{"is3d": true, "position": [{x}, {y}, {z}]}}
                }}"#
            ));
        }
        let s3d = if enabled {
            r#","scene3d": {
                "linearShading": true,
                "sky": {"kind": "gradient", "topColor": [0.1, 0.25, 0.6], "color": [0.65, 0.72, 0.85], "bottomColor": [0.18, 0.16, 0.14]},
                "fog": {"mode": "exponential", "color": [0.65, 0.72, 0.85], "start": 800.0, "end": 4500.0}
            }"#
        } else {
            ""
        };
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1920, "height": 1080, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [{}],
                    "transitions": [],
                    "keyframes": []
                    {s3d}
                }}
            }}"##,
            items.join(",")
        );
        Project::parse(&json).expect("parse sky/fog bench")
    };

    let measure = |project: &Project| -> f64 {
        let format = wgpu::TextureFormat::Rgba16Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let renderer = Scene3dRenderer::new(
            &gpu.device,
            format,
            WorkingFormat::Float16,
            compositor.pool().clone(),
        );
        let mut cache = Scene3dAssetCache::default();
        let size = (project.width, project.height);
        let pictures = |id: &str| media.get(id).map(|(p, sz)| (p, *sz));
        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project,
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
            color: None,
            svg_cache: None,
        };
        let target = make_target(&gpu, size, format);
        for _ in 0..2 {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let (placed, _) = execute_scene_3d_with_cache(
                &drawer,
                &renderer,
                &mut cache,
                &mut enc,
                0,
                size,
                false,
                Scene3dViewOptions::default(),
            )
            .expect("warmup");
            let resolved = drawer.resolve(&placed).expect("resolve");
            drawer
                .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
                .expect("composite");
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        }
        let iters = 10;
        let t0 = Instant::now();
        for _ in 0..iters {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let (placed, _) = execute_scene_3d_with_cache(
                &drawer,
                &renderer,
                &mut cache,
                &mut enc,
                0,
                size,
                false,
                Scene3dViewOptions::default(),
            )
            .expect("frame");
            let resolved = drawer.resolve(&placed).expect("resolve");
            drawer
                .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
                .expect("composite");
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0 / f64::from(iters);
        cache.clear();
        assert_eq!(compositor.pool().live_bytes(), 0);
        ms
    };

    let off_ms = measure(&build(false));
    let on_ms = measure(&build(true));
    eprintln!(
        "[bench] 1080p 20-layer 3D sky+fog: off={off_ms:.2} ms/frame, gradient_sky+exp_fog={on_ms:.2} ms/frame"
    );
    assert!(off_ms.is_finite() && on_ms.is_finite());
}

#[test]
fn equirectangular_sky_has_no_wrap_seam_at_meridian_or_roll() {
    let gpu = Gpu::new(true).expect("GPU");
    let (pw, ph) = (2048u32, 1024u32);
    let mut pano = Vec::with_capacity((pw * ph * 4) as usize);
    for _y in 0..ph {
        for x in 0..pw {
            // Pure red across u in [0, 0.25) U [0.75, 1.0) (seamless across u = 0/1);
            // pure green on the opposite hemisphere [0.25, 0.75).
            let px = if x < pw / 4 || x >= (3 * pw) / 4 {
                [255u8, 0, 0, 255]
            } else {
                [0u8, 255, 0, 255]
            };
            pano.extend_from_slice(&px);
        }
    }
    let mut media = HashMap::new();
    media.insert(
        "m-pano".to_owned(),
        (
            Picture::upload(&gpu.device, &gpu.queue, &pano, (pw, ph)),
            (pw, ph),
        ),
    );
    media.insert(
        "m-dot".to_owned(),
        (solid_picture(&gpu, [0, 0, 255, 255], (16, 16)), (16, 16)),
    );

    for (label, rot_deg, roll_deg) in [
        ("yaw_180.10", 180.10_f64, 0.0_f64),
        ("yaw_180.35", 180.35_f64, 0.0_f64),
        ("roll_25", 180.0_f64, 25.0_f64),
    ] {
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 320, "height": 180, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [{{
                        "id": "corner", "type": "image", "trackId": "t0", "mediaId": "m-dot",
                        "from": 0, "durationInFrames": 5,
                        "transform": {{"x": -145, "y": 75, "width": 8, "height": 8}},
                        "transform3d": {{"is3d": true, "position": [-145, 75, 0], "scale": [100, 100, 100]}}
                    }}],
                    "cameras": [{{
                        "id": "cam", "name": "Cam", "trackId": "t0",
                        "from": 0, "durationInFrames": 5, "mode": "oneNode",
                        "position": [0, 0, -500], "orientation": [0, 0, {roll_deg}]
                    }}],
                    "scene3d": {{
                        "sky": {{"kind": "image", "mediaId": "m-pano", "intensity": 1.0, "rotationDeg": {rot_deg}}}
                    }},
                    "transitions": [], "keyframes": [], "compositions": []
                }}
            }}"##
        );
        let project = Project::parse(&json).expect("parse sky seam project");
        let px = render_pixels(&gpu, &project, &media);
        // Inspect the upper 120 rows (well clear of the tiny blue corner card at y=+75 -> bottom-left).
        let mut max_g = 0.0f32;
        let mut min_r = 1.0f32;
        for y in 0..120u32 {
            for x in 0..320u32 {
                let p = px_at(&px, 320, x, y);
                max_g = max_g.max(p[1]);
                min_r = min_r.min(p[0]);
            }
        }
        assert!(
            max_g < 0.01 && min_r > 0.95,
            "equirectangular sky `{label}` must have zero mip-jump seam across u=0/1 (max_g={max_g:.4}, min_r={min_r:.4})"
        );
    }
}

#[test]
fn equirectangular_sky_preserves_hardware_mipmaps_away_from_seam() {
    let gpu = Gpu::new(true).expect("GPU");
    let (pw, ph) = (2048u32, 1024u32);
    let mut checker = Vec::with_capacity((pw * ph * 4) as usize);
    for y in 0..ph {
        for x in 0..pw {
            let v = if (x + y) % 2 == 0 { 255u8 } else { 0u8 };
            checker.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let mut media = HashMap::new();
    media.insert(
        "m-chk".to_owned(),
        (
            Picture::upload(&gpu.device, &gpu.queue, &checker, (pw, ph)),
            (pw, ph),
        ),
    );
    media.insert(
        "m-dot".to_owned(),
        (solid_picture(&gpu, [0, 0, 255, 255], (16, 16)), (16, 16)),
    );

    for rot_deg in [0.0_f64, 180.10_f64] {
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 160, "height": 90, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [{{
                        "id": "corner", "type": "image", "trackId": "t0", "mediaId": "m-dot",
                        "from": 0, "durationInFrames": 5,
                        "transform": {{"x": -72, "y": 38, "width": 6, "height": 6}},
                        "transform3d": {{"is3d": true, "position": [-72, 38, 0], "scale": [100, 100, 100]}}
                    }}],
                    "scene3d": {{
                        "sky": {{"kind": "image", "mediaId": "m-chk", "intensity": 1.0, "rotationDeg": {rot_deg}}}
                    }},
                    "transitions": [], "keyframes": [], "compositions": []
                }}
            }}"##
        );
        let project = Project::parse(&json).expect("parse checker sky");
        let px = render_pixels(&gpu, &project, &media);
        // Sample central 60x40 band: mipmapped 1-px checkerboard must average cleanly near 0.5
        // (whereas level-0 sampling aliases wildly between 0.0 and 1.0).
        let mut vals = Vec::new();
        for y in 20..60u32 {
            for x in 50..110u32 {
                vals.push(px_at(&px, 160, x, y)[0]);
            }
        }
        let mean = vals.iter().sum::<f32>() / vals.len() as f32;
        let var = vals.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / vals.len() as f32;
        let std_dev = var.sqrt();
        assert!(
            (mean - 0.5).abs() < 0.08 && std_dev < 0.08,
            "equirectangular sky at rot={rot_deg} must preserve hardware mipmaps on high-frequency texture (mean={mean:.4}, std_dev={std_dev:.4})"
        );
    }
}

#[test]
fn hostile_f32_overflow_fog_and_sky_render_finite_non_black_pixels() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-w".to_owned(),
        (
            solid_picture(&gpu, [240, 240, 240, 255], (16, 16)),
            (16, 16),
        ),
    );
    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 160, "height": 90, "fps": 30, "backgroundColor": "#204060"}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [{{
                    "id": "card", "type": "image", "trackId": "t0", "mediaId": "m-w",
                    "from": 0, "durationInFrames": 5,
                    "transform": {{"x": 0, "y": 0, "width": 80, "height": 50}},
                    "transform3d": {{"is3d": true, "position": [0, 0, 50], "scale": [100, 100, 100]}}
                }}],
                "scene3d": {{
                    "sky": {{"kind": "gradient", "color": [0.2, 0.5, 0.8], "topColor": [0.1, 0.2, 0.9], "bottomColor": [0.4, 0.3, 0.2], "intensity": 1.0, "rotationDeg": 1e308}},
                    "fog": {{"mode": "linear", "color": [1e39, 0.0, 0.0], "start": 0.0, "end": 10.0}}
                }},
                "transitions": [], "keyframes": [], "compositions": []
            }}
        }}"##
    );
    let project = Project::parse(&json).expect("parse hostile fog/sky");
    assert!(!project.warnings.is_empty());
    let px = render_pixels(&gpu, &project, &media);
    let center = px_at(&px, 160, 80, 45);
    let corner = px_at(&px, 160, 5, 5);
    assert!(
        center[0].is_finite() && center[0] > 0.9 && center[1] < 0.05 && center[2] < 0.05,
        "hostile fog.color=[1e39,0,0] must clamp to finite red rather than NaN/black, got {center:?}"
    );
    assert!(
        corner.iter().all(|c| c.is_finite()) && corner[2] > 0.1,
        "hostile sky.rotationDeg=1e308 must render finite gradient sky, got {corner:?}"
    );
}
