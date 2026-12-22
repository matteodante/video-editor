#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::api::EngineApi;
use editor_engine::color_kit::OutputTarget;
use editor_engine::gltf_loader::{
    build_procedural_glb, load_glb_bytes, load_gltf_file, procedural_cube, procedural_uv_sphere,
};
use editor_engine::render_graph::{
    Scene3dAssetCache, Scene3dViewOptions, execute_scene_3d_with_cache,
};
use editor_engine::scene::{FrameDrawer, place};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::scene3d::Scene3dRenderer;
use editor_gpu::working::WorkingFormat;
use std::collections::HashMap;
use std::path::PathBuf;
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
        label: Some("scene3d_lights readback"),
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

fn solid_picture(gpu: &Gpu, rgba: [u8; 4], size: (u32, u32)) -> Picture {
    let pixels: Vec<u8> = (0..(size.0 * size.1)).flat_map(|_| rgba).collect();
    Picture::upload(&gpu.device, &gpu.queue, &pixels, size)
}

fn pixel(rgba: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

fn luma(px: [u8; 4]) -> f64 {
    0.2126 * f64::from(px[0]) + 0.7152 * f64::from(px[1]) + 0.0722 * f64::from(px[2])
}

fn temp_glb_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("editor_pr29_{name}_{}.glb", std::process::id()))
}

fn render_lit_scene(
    gpu: &Gpu,
    project: &Project,
    media_pics: &HashMap<String, (Picture, (u32, u32))>,
    media_paths: &HashMap<String, PathBuf>,
    frame: i64,
) -> (Vec<u8>, u64) {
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
    let pictures = |id: &str| media_pics.get(id).map(|(p, sz)| (p, *sz));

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
        media_paths: Some(media_paths),
        node_cache: None,
        svg_cache: None,
        color: None,
    };

    let target_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene3d_lights golden target"),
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
    });

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let (placed, _) = execute_scene_3d_with_cache(
        &drawer,
        &renderer,
        &mut cache,
        &mut enc,
        frame,
        size,
        false,
        Scene3dViewOptions::default(),
    )
    .expect("execute lit 3D scene");
    let resolved = drawer.resolve(&placed).expect("resolve placed");
    drawer
        .composite_frame(&mut enc, &target_tex, &resolved, OutputTarget::Sdr)
        .expect("composite frame");
    gpu.queue.submit([enc.finish()]);
    let rgba = readback_rgba8(gpu, &target_tex);

    drop(resolved);
    drop(placed);
    drop(cache);
    let live_after = compositor.pool().live_bytes();
    (rgba, live_after)
}

#[test]
fn spotlight_casts_clean_shadows_from_extruded_title_and_glb_onto_floor_without_acne() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (320u32, 180u32);

    // Write procedural GLB cube to temp file.
    let glb_path = temp_glb_path("shadow_cube");
    let (cube_v, cube_i) = procedural_cube(30.0);
    let glb_bytes = build_procedural_glb(&cube_v, &cube_i, [0.9, 0.35, 0.2, 1.0], 0.35, 0.3);
    std::fs::write(&glb_path, &glb_bytes).expect("write temp glb");

    let build_project = |casts_shadows: bool| {
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": {w}, "height": {h}, "fps": 30, "backgroundColor": "#080a0e"}},
                "timeline": {{
                    "tracks": [
                        {{"id": "t2", "name": "GLB", "kind": "video", "order": 0, "items": []}},
                        {{"id": "t1", "name": "Title3D", "kind": "video", "order": 1, "items": []}},
                        {{"id": "t0", "name": "Floor", "kind": "video", "order": 2, "items": []}}
                    ],
                    "items": [
                        {{
                            "id": "floor", "type": "image", "mediaId": "white_floor", "trackId": "t0",
                            "from": 0, "durationInFrames": 30,
                            "transform": {{"x": 0, "y": 0, "width": 520, "height": 520, "rotation": 0, "opacity": 1}},
                            "transform3d": {{"is3d": true, "position": [0, 65, 60], "rotation": [-90, 0, 0]}}
                        }},
                        {{
                            "id": "hero_title", "type": "text", "trackId": "t1",
                            "from": 0, "durationInFrames": 30,
                            "text": "3D",
                            "fontSize": 64,
                            "fontFamily": "Inter",
                            "transform": {{"x": 0, "y": 0, "width": 120, "height": 64, "rotation": 0, "opacity": 1}},
                            "transform3d": {{"is3d": true, "position": [-70, 5, -10], "rotation": [0, 12, 0]}},
                            "extrusion": {{
                                "depth": 28,
                                "bevelStyle": "convex",
                                "bevelDepth": 3,
                                "bevelSegments": 4,
                                "frontMaterial": {{"baseColor": [0.95, 0.85, 0.35, 1.0], "metallic": 0.25, "roughness": 0.35}},
                                "bevelMaterial": {{"baseColor": [0.9, 0.75, 0.25, 1.0], "metallic": 0.5, "roughness": 0.3}},
                                "sideMaterial": {{"baseColor": [0.55, 0.45, 0.2, 1.0], "metallic": 0.3, "roughness": 0.5}}
                            }}
                        }},
                        {{
                            "id": "hero_cube", "type": "gltf", "mediaId": "cube_glb", "trackId": "t2",
                            "from": 0, "durationInFrames": 30,
                            "scale": 1.0,
                            "iblIntensity": 0.5,
                            "castsShadows": true,
                            "receivesShadows": true,
                            "transform3d": {{"is3d": true, "position": [75, 5, -10], "rotation": [12, -25, 0]}}
                        }}
                    ],
                    "cameras": [
                        {{
                            "id": "cam", "name": "Hero Cam", "trackId": "t2", "from": 0, "durationInFrames": 30,
                            "mode": "twoNode",
                            "position": [0, -170, -420],
                            "pointOfInterest": [0, 45, 40],
                            "focalLengthMm": 45,
                            "filmSizeMm": 36
                        }}
                    ],
                    "lights": [
                        {{
                            "id": "key_spot", "name": "Key Spot", "trackId": "t2",
                            "from": 0, "durationInFrames": 30,
                            "kind": "spot",
                            "color": [1.0, 1.0, 1.0],
                            "intensity": 3.5,
                            "falloff": "none",
                            "coneAngleDeg": 80,
                            "coneFeather": 0.15,
                            "castsShadows": {casts_shadows},
                            "shadowDarkness": 0.92,
                            "shadowDiffusion": 1.5,
                            "shadowBias": 0.002,
                            "position": [0, -340, -160],
                            "target": [0, 65, 50]
                        }},
                        {{
                            "id": "fill_amb", "name": "Ambient Fill", "trackId": "t2",
                            "from": 0, "durationInFrames": 30,
                            "kind": "ambient",
                            "color": [1.0, 1.0, 1.0],
                            "intensity": 0.06,
                            "castsShadows": false
                        }}
                    ],
                    "transitions": [],
                    "keyframes": []
                }}
            }}"##
        );
        Project::parse(&json).expect("parse lit scene")
    };

    let proj_shadow = build_project(true);
    let proj_unshadow = build_project(false);

    let mut media_pics = HashMap::new();
    media_pics.insert(
        "white_floor".into(),
        (
            solid_picture(&gpu, [240, 240, 240, 255], (32, 32)),
            (32, 32),
        ),
    );
    let mut media_paths = HashMap::new();
    media_paths.insert("cube_glb".into(), glb_path.clone());

    let (rgba_shadow, live_s) = render_lit_scene(&gpu, &proj_shadow, &media_pics, &media_paths, 0);
    let (rgba_unshadow, live_u) =
        render_lit_scene(&gpu, &proj_unshadow, &media_pics, &media_paths, 0);
    assert_eq!(live_s, 0, "shadow pass must leak zero pooled textures");
    assert_eq!(live_u, 0, "unshadowed pass must leak zero pooled textures");

    let _ = std::fs::remove_file(&glb_path);

    // Measure floor shadow contrast by comparing shadowed vs unshadowed renders across the floor region.
    // The spotlight is at (0, -340, -160) shining down-and-back (+Y, +Z), so both the left extruded title
    // and right GLB cube cast distinct shadows onto the floor behind them (upper-mid of the floor).
    let mut left_shadow_pixels = 0usize;
    let mut right_shadow_pixels = 0usize;
    let mut lit_floor_lumas: Vec<f64> = Vec::new();
    let mut max_shadow_drop = 0.0f64;

    for y in 20..(h - 15) {
        for x in 20..(w - 20) {
            let l_sh = luma(pixel(&rgba_shadow, w, x, y));
            let l_un = luma(pixel(&rgba_unshadow, w, x, y));
            let drop_val = l_un - l_sh;
            if drop_val > max_shadow_drop {
                max_shadow_drop = drop_val;
            }
            if l_un > 90.0 && drop_val > 40.0 {
                if x < w / 2 {
                    left_shadow_pixels += 1;
                } else {
                    right_shadow_pixels += 1;
                }
            }
        }
    }

    // Center strip of the floor between the left title and right cube is unoccluded lit floor.
    for y in (h / 2 + 15)..(h - 20) {
        for x in (w / 2 - 14)..(w / 2 + 14) {
            lit_floor_lumas.push(luma(pixel(&rgba_shadow, w, x, y)));
        }
    }
    let lit_mean = lit_floor_lumas.iter().sum::<f64>() / lit_floor_lumas.len().max(1) as f64;
    let lit_acne_dips = lit_floor_lumas
        .iter()
        .filter(|&&l| l < lit_mean * 0.65)
        .count();

    assert!(
        max_shadow_drop > 65.0,
        "expected strong shadow luminance contrast (>65), got max_drop={max_shadow_drop:.1}"
    );
    assert!(
        left_shadow_pixels >= 25,
        "extruded 3D title must cast a clear shadow on the left floor (got {left_shadow_pixels} shadowed px)"
    );
    assert!(
        right_shadow_pixels >= 25,
        "procedural GLB cube must cast a clear shadow on the right floor (got {right_shadow_pixels} shadowed px)"
    );
    assert!(
        lit_mean > 110.0,
        "unoccluded center floor under spotlight must be brightly lit (mean={lit_mean:.1})"
    );
    assert_eq!(
        lit_acne_dips, 0,
        "unoccluded lit floor must have zero shadow-acne dark speckles (dips={lit_acne_dips}, mean={lit_mean:.1})"
    );
}

#[test]
fn malformed_truncated_and_fuzzed_glb_inputs_fail_safely_with_zero_panics() {
    // Deterministic xorshift64 pseudo-random fuzz corpus across 200 inputs.
    let mut seed: u64 = 0x5EED_C0DE_1234_5678;
    let mut next_byte = || -> u8 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed & 0xFF) as u8
    };

    for case in 0..200usize {
        let len = (case * 37) % 1024;
        let mut bytes: Vec<u8> = (0..len).map(|_| next_byte()).collect();
        if case % 3 == 0 && bytes.len() >= 12 {
            // Prefix valid GLB magic + version 2 to stress deeper chunk/JSON parsing.
            bytes[0..4].copy_from_slice(&0x4654_6C67u32.to_le_bytes());
            bytes[4..8].copy_from_slice(&2u32.to_le_bytes());
        }
        assert!(
            load_glb_bytes(&bytes).is_err(),
            "random/malformed fuzz input {case} should return Err, not Ok or panic"
        );
    }

    // Nonexistent path returns Err cleanly.
    assert!(load_gltf_file(std::path::Path::new("/nonexistent/missing_asset.glb")).is_err());
}

#[test]
fn project_close_releases_all_gpu_textures_and_buffers_with_zero_leaks() {
    let gpu = Gpu::new(true).expect("GPU");
    let glb_path = temp_glb_path("leak_check");
    let (v, i) = procedural_uv_sphere(35.0, 24, 24);
    std::fs::write(
        &glb_path,
        build_procedural_glb(&v, &i, [0.4, 0.75, 0.95, 1.0], 0.8, 0.2),
    )
    .expect("write glb");

    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 256, "height": 144, "fps": 30, "backgroundColor": "#05070a"}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [
                    {{
                        "id": "sphere", "type": "gltf", "mediaId": "m_sphere", "trackId": "t0",
                        "from": 0, "durationInFrames": 30,
                        "scale": 1.0, "iblIntensity": 1.0,
                        "transform3d": {{"is3d": true, "position": [0, 0, 20]}}
                    }}
                ],
                "lights": [
                    {{
                        "id": "dir", "name": "Sun", "trackId": "t0", "from": 0, "durationInFrames": 30,
                        "kind": "directional", "intensity": 2.2, "castsShadows": true,
                        "direction": [0.3, 0.7, 0.6]
                    }}
                ],
                "transitions": [],
                "keyframes": []
            }}
        }}"##
    );

    let mut media = HashMap::new();
    media.insert("m_sphere".into(), glb_path.clone());
    let api = EngineApi::open(&json, media).expect("open gltf project");
    let (w, h, rgba) = api
        .render_frame_rgba(&gpu, 0, false)
        .expect("render gltf via EngineApi");
    assert_eq!((w, h), (256, 144));
    let center = pixel(&rgba, w, w / 2, h / 2);
    let mut peak_luma = 0.0f64;
    for y in (h / 2 - 24)..(h / 2 + 24) {
        for x in (w / 2 - 24)..(w / 2 + 24) {
            peak_luma = peak_luma.max(luma(pixel(&rgba, w, x, y)));
        }
    }
    assert!(
        peak_luma > 80.0 && luma(center) > luma([5, 7, 10, 255]) + 4.0,
        "lit PBR glTF sphere should be visible with bright specular highlight via EngineApi (center={center:?}, peak_luma={peak_luma:.1})"
    );
    drop(api);

    // Also verify repeated cache-backed rendering drops to 0 live TexturePool bytes.
    let project = Project::parse(&json).expect("parse");
    let mut paths = HashMap::new();
    paths.insert("m_sphere".into(), glb_path.clone());
    let empty_pics = HashMap::new();
    let (_, live_bytes) = render_lit_scene(&gpu, &project, &empty_pics, &paths, 0);
    assert_eq!(
        live_bytes, 0,
        "TexturePool live_bytes must be 0 after close"
    );

    let _ = std::fs::remove_file(&glb_path);
}

#[test]
#[ignore = "needs --release and an uncontended GPU"]
fn perf_1080p_and_4k_two_shadow_lights_extruded_text_and_50k_tri_gltf() {
    let gpu = Gpu::new(true).expect("GPU");

    // Build a 51,200-triangle procedural glTF 2.0 .glb sphere once on disk.
    let glb_path = temp_glb_path("bench_50k");
    let (sph_v, sph_i) = procedural_uv_sphere(160.0, 160, 160);
    let tri_count = sph_i.len() / 3;
    assert!(
        tri_count >= 50_000,
        "benchmark mesh must have >= 50k triangles, got {tri_count}"
    );
    std::fs::write(
        &glb_path,
        build_procedural_glb(&sph_v, &sph_i, [0.85, 0.72, 0.35, 1.0], 0.75, 0.25),
    )
    .expect("write 50k glb");

    let run_bench = |w: u32, h: u32, label: &str| -> f64 {
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": {w}, "height": {h}, "fps": 30, "backgroundColor": "#080b10"}},
                "timeline": {{
                    "tracks": [
                        {{"id": "t2", "name": "GLB", "kind": "video", "order": 0, "items": []}},
                        {{"id": "t1", "name": "Title", "kind": "video", "order": 1, "items": []}},
                        {{"id": "t0", "name": "Floor", "kind": "video", "order": 2, "items": []}}
                    ],
                    "items": [
                        {{
                            "id": "floor", "type": "image", "mediaId": "floor_tex", "trackId": "t0",
                            "from": 0, "durationInFrames": 120,
                            "transform": {{"x": 0, "y": 0, "width": 1600, "height": 1600, "rotation": 0, "opacity": 1}},
                            "transform3d": {{"is3d": true, "position": [0, 260, 200], "rotation": [-90, 0, 0]}}
                        }},
                        {{
                            "id": "title3d", "type": "text", "trackId": "t1",
                            "from": 0, "durationInFrames": 120,
                            "text": "STUDIO 3D",
                            "fontSize": 96,
                            "fontFamily": "Inter",
                            "transform": {{"x": 0, "y": 0, "width": 640, "height": 160, "rotation": 0, "opacity": 1}},
                            "transform3d": {{"is3d": true, "position": [-260, -20, 0], "rotation": [0, 15, 0]}},
                            "extrusion": {{
                                "depth": 48,
                                "bevelStyle": "convex",
                                "bevelDepth": 5,
                                "bevelSegments": 4
                            }}
                        }},
                        {{
                            "id": "sphere50k", "type": "gltf", "mediaId": "m_50k", "trackId": "t2",
                            "from": 0, "durationInFrames": 120,
                            "scale": 1.0, "iblIntensity": 0.9,
                            "castsShadows": true, "receivesShadows": true,
                            "transform3d": {{"is3d": true, "position": [240, 0, 0], "rotation": [10, -20, 0]}}
                        }}
                    ],
                    "lights": [
                        {{
                            "id": "spot_key", "name": "Key Spot", "trackId": "t2",
                            "from": 0, "durationInFrames": 120,
                            "kind": "spot", "color": [1.0, 0.96, 0.9], "intensity": 3.0,
                            "coneAngleDeg": 70, "coneFeather": 0.25, "castsShadows": true,
                            "shadowDarkness": 0.88, "shadowDiffusion": 1.5, "shadowBias": 0.002,
                            "position": [-200, -700, -500], "target": [0, 80, 50]
                        }},
                        {{
                            "id": "dir_rim", "name": "Rim Sun", "trackId": "t2",
                            "from": 0, "durationInFrames": 120,
                            "kind": "directional", "color": [0.7, 0.85, 1.0], "intensity": 1.6,
                            "castsShadows": true, "shadowDarkness": 0.75, "shadowDiffusion": 1.2,
                            "shadowBias": 0.002, "direction": [0.5, 0.7, 0.5], "target": [0, 80, 50]
                        }},
                        {{
                            "id": "amb", "name": "Ambient", "trackId": "t2",
                            "from": 0, "durationInFrames": 120,
                            "kind": "ambient", "color": [1.0, 1.0, 1.0], "intensity": 0.12,
                            "castsShadows": false
                        }}
                    ],
                    "transitions": [],
                    "keyframes": []
                }}
            }}"##
        );
        let project = Project::parse(&json).expect("parse bench project");
        let format = wgpu::TextureFormat::Rgba16Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let renderer = Scene3dRenderer::new(
            &gpu.device,
            format,
            WorkingFormat::Float16,
            compositor.pool().clone(),
        );
        let mut cache = Scene3dAssetCache::default();

        let mut media_pics: HashMap<String, (Picture, (u32, u32))> = HashMap::new();
        media_pics.insert(
            "floor_tex".into(),
            (
                solid_picture(&gpu, [210, 215, 225, 255], (64, 64)),
                (64, 64),
            ),
        );
        let mut media_paths = HashMap::new();
        media_paths.insert("m_50k".into(), glb_path.clone());
        let pictures = |id: &str| media_pics.get(id).map(|(p, sz)| (p, *sz));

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
            media_paths: Some(&media_paths),
            node_cache: None,
            svg_cache: None,
            color: None,
        };

        let target_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene3d_lights bench target"),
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

        // Warmup 5 frames (populates cache & pipelines).
        for f in 0..5 {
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

        const FRAMES: i64 = 40;
        let started = Instant::now();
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
            .expect("bench frame");
            let resolved = drawer.resolve(&placed).unwrap();
            drawer
                .composite_frame(&mut enc, &target_tex, &resolved, OutputTarget::Sdr)
                .unwrap();
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        }
        let elapsed = started.elapsed();
        let avg_ms = elapsed.as_secs_f64() * 1000.0 / FRAMES as f64;
        let fps = 1000.0 / avg_ms;
        println!(
            "PR-29 {label} ({w}x{h}, 2 shadow lights + extruded text + {tri_count} tris GLB, {}): {avg_ms:.2} ms/frame ({fps:.1} fps over {FRAMES} frames)",
            gpu.adapter_name
        );
        drop(cache);
        assert_eq!(compositor.pool().live_bytes(), 0);
        avg_ms
    };

    let ms_1080p = run_bench(1920, 1080, "1080p");
    let ms_4k = run_bench(3840, 2160, "4K");

    let _ = std::fs::remove_file(&glb_path);

    assert!(
        ms_1080p <= 12.0,
        "PR-29 1080p frame time {ms_1080p:.2} ms exceeded 12.0 ms target (4K was {ms_4k:.2} ms)"
    );
}

#[test]
fn extruded_3d_text_with_keyframed_position_does_not_apply_keyframes_twice() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (640u32, 360u32);
    let book = editor_engine::fonts::BundledFontBook::shared();
    let font_family = [
        "Inter",
        "Helvetica",
        "Helvetica Neue",
        "Arial",
        "DejaVu Sans",
    ]
    .into_iter()
    .find(|fam| {
        let font = editor_core::text::Font {
            family: (*fam).to_owned(),
            weight: 400,
            size: 64.0,
            italic: false,
        };
        editor_engine::text::face_for(book, &font).is_ok()
    })
    .expect("a bundled or system sans-serif font face must be available");
    // Extruded 3D text with keyframed x=+120, lit by ambient light.
    // With double-applied keyframes in `extract_extrusion_contours`, `text_frame` shifts glyphs
    // by +120 inside the local box and `world_matrix_3d` shifts them by +120 again -> cx~+240.
    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": {w}, "height": {h}, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "Title3D", "kind": "video", "order": 0, "items": []}}],
                "items": [
                    {{
                        "id": "ext_title", "type": "text", "trackId": "t0",
                        "from": 0, "durationInFrames": 30,
                        "text": "H",
                        "fontFamily": "{font_family}",
                        "fontSize": 64,
                        "textAlign": "center",
                        "transform": {{"x": 0, "y": 0, "width": 120, "height": 80, "rotation": 0, "opacity": 1}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 0]}},
                        "extrusion": {{
                            "depth": 20,
                            "bevelStyle": "none",
                            "bevelDepth": 0,
                            "bevelSegments": 1,
                            "frontMaterial": {{"baseColor": [1.0, 0.2, 0.2, 1.0], "metallic": 0.0, "roughness": 0.5}},
                            "sideMaterial": {{"baseColor": [0.8, 0.1, 0.1, 1.0], "metallic": 0.0, "roughness": 0.5}}
                        }}
                    }}
                ],
                "lights": [
                    {{
                        "id": "amb", "name": "Ambient", "trackId": "t0",
                        "from": 0, "durationInFrames": 30,
                        "kind": "ambient",
                        "color": [1.0, 1.0, 1.0],
                        "intensity": 1.5,
                        "castsShadows": false
                    }}
                ],
                "transitions": [],
                "keyframes": [
                    {{
                        "itemId": "ext_title",
                        "lanes": [
                            {{"property": "x", "keyframes": [{{"frame": 0, "value": 120, "easing": "linear"}}]}}
                        ],
                        "links": [],
                        "expressions": []
                    }}
                ]
            }}
        }}"##
    );
    let api = EngineApi::open(&json, HashMap::new()).expect("open extruded keyframed text");
    let (rw, rh, rgba) = api.render_frame_rgba(&gpu, 5, false).expect("render");
    let mut sum_x = 0.0;
    let mut count = 0usize;
    for y in 0..rh {
        for x in 0..rw {
            let p = pixel(&rgba, rw, x, y);
            if p[0] > 80 && p[0] > p[1] + 40 {
                sum_x += f64::from(x);
                count += 1;
            }
        }
    }
    assert!(
        count >= 80,
        "extruded 3D text with keyframed x=120 must be visible (got {count} red pixels)"
    );
    let cx = sum_x / count as f64 - f64::from(rw) * 0.5;
    assert!(
        (cx - 120.0).abs() < 18.0,
        "extruded 3D text center should be near x=+120, got cx={cx:.1} (count={count})"
    );
}
