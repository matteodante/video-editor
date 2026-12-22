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

fn srgb_to_linear(c: f32) -> f32 {
    let x = c.max(0.0);
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn readback_rgba_f32(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<[f32; 4]> {
    let w = texture.width();
    let h = texture.height();
    let bpp = match texture.format() {
        wgpu::TextureFormat::Rgba16Float => 8u32,
        wgpu::TextureFormat::Rgba32Float => 16u32,
        other => panic!("unsupported readback format {other:?}"),
    };
    let row_bytes = (w * bpp) as usize;
    let padded = row_bytes.div_ceil(256) * 256;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("scene3d linear readback"),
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
            if bpp == 8 {
                let src = y * padded + x * 8;
                let mut px = [0.0f32; 4];
                for (c, slot) in px.iter_mut().enumerate() {
                    let bits = u16::from_le_bytes([mapped[src + c * 2], mapped[src + c * 2 + 1]]);
                    *slot = f16_to_f32(bits);
                }
                out.push(px);
            } else {
                let src = y * padded + x * 16;
                let mut px = [0.0f32; 4];
                for (c, slot) in px.iter_mut().enumerate() {
                    let off = src + c * 4;
                    *slot = f32::from_le_bytes([
                        mapped[off],
                        mapped[off + 1],
                        mapped[off + 2],
                        mapped[off + 3],
                    ]);
                }
                out.push(px);
            }
        }
    }
    out
}

fn solid_picture(gpu: &Gpu, rgba: [u8; 4], size: (u32, u32)) -> Picture {
    let pixels: Vec<u8> = (0..(size.0 * size.1)).flat_map(|_| rgba).collect();
    Picture::upload(&gpu.device, &gpu.queue, &pixels, size)
}

fn make_target(gpu: &Gpu, size: (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene3d linear target"),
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

fn render_center_px(
    gpu: &Gpu,
    project: &Project,
    media: &HashMap<String, (Picture, (u32, u32))>,
) -> [f32; 4] {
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
    .expect("3D execute");
    let resolved = drawer.resolve(&placed).expect("resolve");
    drawer
        .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
        .expect("composite");
    gpu.queue.submit([enc.finish()]);
    let px = readback_rgba_f32(gpu, &target);
    drop(resolved);
    drop(placed);
    cache.clear();
    assert_eq!(compositor.pool().live_bytes(), 0, "pool must leak 0 bytes");
    px[((size.1 / 2) * size.0 + (size.0 / 2)) as usize]
}

fn make_lit_quad_project(linear_shading: Option<bool>, light_intensities: &[f64]) -> Project {
    let scene3d_field = match linear_shading {
        Some(flag) => format!(r#","scene3d": {{"linearShading": {flag}}}"#),
        None => String::new(),
    };
    let lights_json: Vec<String> = light_intensities
        .iter()
        .enumerate()
        .map(|(i, intensity)| {
            format!(
                r#"{{
                    "id": "light-{i}",
                    "name": "Dir {i}",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "kind": "directional",
                    "color": [1.0, 1.0, 1.0],
                    "intensity": {intensity},
                    "direction": [0.0, 0.0, 1.0],
                    "castsShadows": false
                }}"#
            )
        })
        .collect();
    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 128, "height": 128, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [
                    {{
                        "id": "card",
                        "type": "image",
                        "mediaId": "m-card",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 128, "height": 128, "opacity": 1.0}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 0]}}
                    }}
                ],
                "lights": [{}],
                "transitions": [],
                "keyframes": []
                {scene3d_field}
            }}
        }}"##,
        lights_json.join(",")
    );
    Project::parse(&json).expect("parse lit quad project")
}

#[test]
fn linear_shading_two_equal_lights_add_linearly_and_srgb_albedo_decodes() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut white_media = HashMap::new();
    white_media.insert(
        "m-card".to_owned(),
        (
            solid_picture(&gpu, [255, 255, 255, 255], (32, 32)),
            (32, 32),
        ),
    );
    let mut gray_media = HashMap::new();
    gray_media.insert(
        "m-card".to_owned(),
        (
            solid_picture(&gpu, [128, 128, 128, 255], (32, 32)),
            (32, 32),
        ),
    );

    let p0 = make_lit_quad_project(Some(true), &[0.0]);
    assert!(
        p0.warnings.is_empty(),
        "scene3d.linearShading must parse cleanly without warnings: {:?}",
        p0.warnings
    );
    let p1 = make_lit_quad_project(Some(true), &[0.8]);
    let p2 = make_lit_quad_project(Some(true), &[0.8, 0.8]);

    let c0 = render_center_px(&gpu, &p0, &white_media)[0];
    let c1 = render_center_px(&gpu, &p1, &white_media)[0];
    let c2 = render_center_px(&gpu, &p2, &white_media)[0];

    let l0 = srgb_to_linear(c0);
    let l1 = srgb_to_linear(c1);
    let l2 = srgb_to_linear(c2);
    let contrib1 = l1 - l0;
    let contrib2 = l2 - l0;
    let ratio = contrib2 / contrib1.max(1e-6);

    assert!(
        (ratio - 2.0).abs() < 0.03,
        "two equal lights in linearShading must add to 2x linear light: \
         c0={c0:.4} (l0={l0:.4}), c1={c1:.4} (l1={l1:.4}), c2={c2:.4} (l2={l2:.4}), ratio={ratio:.4}"
    );

    // Mid-gray sRGB texture (128/255 = 0.502 sRGB -> ~0.2159 linear reflectance) should
    // reflect ~0.2159x of white diffuse light rather than ~0.502x.
    let g0 = render_center_px(&gpu, &p0, &gray_media)[0];
    let g1 = render_center_px(&gpu, &p1, &gray_media)[0];
    let gray_contrib = srgb_to_linear(g1) - srgb_to_linear(g0);
    let albedo_ratio = gray_contrib / contrib1.max(1e-6);
    let expected_albedo = srgb_to_linear(128.0 / 255.0);
    assert!(
        (albedo_ratio - expected_albedo).abs() < 0.04,
        "sRGB mid-gray albedo should decode to linear reflectance (~{expected_albedo:.4}), got ratio {albedo_ratio:.4} \
         (g0={g0:.4}, g1={g1:.4}, c0={c0:.4}, c1={c1:.4})"
    );

    // Unlit 3D quad (no lights) under linearShading must round-trip sRGB -> linear -> sRGB accurately.
    let p_unlit = make_lit_quad_project(Some(true), &[]);
    let u = render_center_px(&gpu, &p_unlit, &gray_media)[0];
    let expected_srgb = 128.0 / 255.0;
    assert!(
        (u - expected_srgb).abs() < 0.01,
        "unlit quad must round-trip sRGB cleanly in linearShading: expected {expected_srgb:.4}, got {u:.4}"
    );
}

#[test]
fn linear_shading_point_light_falloff_is_linear_in_physical_light() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut white_media = HashMap::new();
    white_media.insert(
        "m-card".to_owned(),
        (
            solid_picture(&gpu, [255, 255, 255, 255], (32, 32)),
            (32, 32),
        ),
    );
    let build = |z: f64, intensity: f64| -> Project {
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 128, "height": 128, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [
                        {{
                            "id": "card",
                            "type": "image",
                            "mediaId": "m-card",
                            "trackId": "t0",
                            "from": 0,
                            "durationInFrames": 30,
                            "transform": {{"x": 0, "y": 0, "width": 128, "height": 128, "opacity": 1.0}},
                            "transform3d": {{"is3d": true, "position": [0, 0, 0]}}
                        }}
                    ],
                    "lights": [
                        {{
                            "id": "pt",
                            "name": "Point",
                            "trackId": "t0",
                            "from": 0,
                            "durationInFrames": 30,
                            "kind": "point",
                            "color": [1.0, 1.0, 1.0],
                            "intensity": {intensity},
                            "falloff": "smooth",
                            "radius": 100.0,
                            "falloffDistance": 300.0,
                            "position": [0.0, 0.0, {z}],
                            "castsShadows": false
                        }}
                    ],
                    "transitions": [],
                    "keyframes": [],
                    "scene3d": {{"linearShading": true}}
                }}
            }}"##
        );
        Project::parse(&json).expect("parse point light project")
    };
    let c0 = render_center_px(&gpu, &build(-100.0, 0.0), &white_media)[0];
    // At dist = 100 (radius), smooth falloff = 1.0. At dist = 200 (midpoint), smoothstep(0.5) = 0.5.
    let c_full = render_center_px(&gpu, &build(-100.0, 1.0), &white_media)[0];
    let c_half = render_center_px(&gpu, &build(-200.0, 1.0), &white_media)[0];
    let l0 = srgb_to_linear(c0);
    let l_full = srgb_to_linear(c_full) - l0;
    let l_half = srgb_to_linear(c_half) - l0;
    let ratio = l_half / l_full.max(1e-6);
    assert!(
        (ratio - 0.5).abs() < 0.03,
        "point light smooth falloff at midpoint must yield 0.5x linear light: \
         c_full={c_full:.4}, c_half={c_half:.4}, ratio={ratio:.4}"
    );
}

#[test]
fn legacy_project_without_linear_shading_keeps_display_encoded_math_unchanged() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut white_media = HashMap::new();
    white_media.insert(
        "m-card".to_owned(),
        (
            solid_picture(&gpu, [255, 255, 255, 255], (32, 32)),
            (32, 32),
        ),
    );

    let p_omitted = make_lit_quad_project(None, &[0.8]);
    let p_false = make_lit_quad_project(Some(false), &[0.8]);
    let c_omitted = render_center_px(&gpu, &p_omitted, &white_media);
    let c_false = render_center_px(&gpu, &p_false, &white_media);
    assert_eq!(
        c_omitted, c_false,
        "omitted linearShading must match linearShading:false identically"
    );

    // In legacy display-encoded mode, two equal lights double the display-encoded value directly
    // (c2 - c0 ~= 2 * (c1 - c0) before sRGB decode).
    let p0 = make_lit_quad_project(None, &[0.0]);
    let p2 = make_lit_quad_project(None, &[0.8, 0.8]);
    let c0 = render_center_px(&gpu, &p0, &white_media)[0];
    let c1 = c_omitted[0];
    let c2 = render_center_px(&gpu, &p2, &white_media)[0];
    let display_ratio = (c2 - c0) / (c1 - c0).max(1e-6);
    assert!(
        (display_ratio - 2.0).abs() < 0.02,
        "legacy display-encoded project must keep exact additive display-space math: \
         c0={c0:.4}, c1={c1:.4}, c2={c2:.4}, display_ratio={display_ratio:.4}"
    );
}

#[test]
fn linear_shading_1080p_20_layers_cost_measurement() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-card".to_owned(),
        (
            solid_picture(&gpu, [200, 180, 160, 255], (256, 256)),
            (256, 256),
        ),
    );

    let build_20 = |linear: bool| -> Project {
        let mut items = Vec::new();
        for i in 0..20 {
            let x = ((i % 5) as f64 - 2.0) * 320.0;
            let y = ((i / 5) as f64 - 1.5) * 220.0;
            let z = (i as f64) * 35.0;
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
        let scene3d = if linear {
            r#","scene3d": {"linearShading": true}"#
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
                    "lights": [
                        {{
                            "id": "key",
                            "name": "Key",
                            "trackId": "t0",
                            "from": 0,
                            "durationInFrames": 30,
                            "kind": "directional",
                            "color": [1.0, 0.96, 0.9],
                            "intensity": 1.2,
                            "direction": [0.2, 0.4, 0.85],
                            "castsShadows": false
                        }}
                    ],
                    "transitions": [],
                    "keyframes": []
                    {scene3d}
                }}
            }}"##,
            items.join(",")
        );
        Project::parse(&json).expect("parse 20-layer project")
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

    let legacy_ms = measure(&build_20(false));
    let linear_ms = measure(&build_20(true));
    eprintln!(
        "[bench] 1080p 20-layer 3D scene: legacy={legacy_ms:.2} ms/frame, linear={linear_ms:.2} ms/frame"
    );
    assert!(legacy_ms.is_finite() && linear_ms.is_finite());
}
