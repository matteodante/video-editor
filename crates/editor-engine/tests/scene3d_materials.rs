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

fn readback_rgba_f32(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<[f32; 4]> {
    let w = texture.width();
    let h = texture.height();
    let row_bytes = (w * 8) as usize;
    let padded = row_bytes.div_ceil(256) * 256;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("scene3d mat readback"),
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

fn make_target(gpu: &Gpu, size: (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene3d mat target"),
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
    let texts = editor_engine::kits::Texts::new(&gpu.device, format);
    let text_kit = texts.kit(&gpu.queue);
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
        text: Some(&text_kit),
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

fn center_px(px: &[[f32; 4]], w: u32, h: u32) -> [f32; 4] {
    px[((h / 2) * w + (w / 2)) as usize]
}

fn luma(px: [f32; 4]) -> f32 {
    0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]
}

#[test]
fn screen_material_accepts_lights_false_preserves_exact_picture_colors() {
    let gpu = Gpu::new(true).expect("GPU");
    let expected = [120u8, 180, 220, 255];
    let mut media = HashMap::new();
    media.insert(
        "m-screen".to_owned(),
        (solid_picture(&gpu, expected, (32, 32)), (32, 32)),
    );

    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 128, "height": 128, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [
                    {{
                        "id": "screen",
                        "type": "image",
                        "mediaId": "m-screen",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 128, "height": 128, "opacity": 1.0}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 0]}},
                        "material3d": {{
                            "acceptsLights": false,
                            "receivesShadows": false,
                            "castsShadows": false
                        }}
                    }}
                ],
                "lights": [
                    {{
                        "id": "sun",
                        "name": "Sun",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "kind": "directional",
                        "color": [1.0, 0.2, 0.1],
                        "intensity": 5.0,
                        "direction": [0.0, 0.0, 1.0],
                        "castsShadows": false
                    }}
                ],
                "transitions": [],
                "keyframes": [],
                "scene3d": {{"linearShading": true}}
            }}
        }}"##
    );
    let project = Project::parse(&json).expect("parse screen project");
    assert!(
        project.warnings.is_empty(),
        "material3d must parse without warnings: {:?}",
        project.warnings
    );

    let c = center_px(&render_pixels(&gpu, &project, &media), 128, 128);
    for ch in 0..3 {
        let want = f32::from(expected[ch]) / 255.0;
        assert!(
            (c[ch] - want).abs() < 0.015,
            "screen channel {ch} must keep own color under intense red light: expected {want:.4}, got {:.4} (full={c:?})",
            c[ch]
        );
    }
}

#[test]
fn material_casts_shadows_and_receives_shadows_with_strength() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-white".to_owned(),
        (
            solid_picture(&gpu, [255, 255, 255, 255], (32, 32)),
            (32, 32),
        ),
    );

    let build = |blocker_casts: bool, recv_shadows: bool, shadow_strength: f64| -> Project {
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 160, "height": 160, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [
                        {{
                            "id": "floor",
                            "type": "image",
                            "mediaId": "m-white",
                            "trackId": "t0",
                            "from": 0,
                            "durationInFrames": 30,
                            "transform": {{"x": 0, "y": 0, "width": 200, "height": 200, "opacity": 1.0}},
                            "transform3d": {{"is3d": true, "position": [0, 0, 120]}},
                            "material3d": {{
                                "acceptsLights": true,
                                "receivesShadows": {recv_shadows},
                                "shadowStrength": {shadow_strength},
                                "castsShadows": false,
                                "metallic": 0.0,
                                "roughness": 0.9
                            }}
                        }},
                        {{
                            "id": "blocker",
                            "type": "image",
                            "mediaId": "m-white",
                            "trackId": "t0",
                            "from": 0,
                            "durationInFrames": 30,
                            "transform": {{"x": 0, "y": 0, "width": 140, "height": 140, "opacity": 1.0}},
                            "transform3d": {{"is3d": true, "position": [-90, -90, 0]}},
                            "material3d": {{
                                "acceptsLights": true,
                                "receivesShadows": false,
                                "castsShadows": {blocker_casts}
                            }}
                        }}
                    ],
                    "lights": [
                        {{
                            "id": "dir",
                            "name": "Sun",
                            "trackId": "t0",
                            "from": 0,
                            "durationInFrames": 30,
                            "kind": "directional",
                            "color": [1.0, 1.0, 1.0],
                            "intensity": 2.0,
                            "direction": [0.55, 0.55, 0.63],
                            "target": [0.0, 0.0, 60.0],
                            "castsShadows": true,
                            "shadowDarkness": 1.0,
                            "shadowDiffusion": 0.5,
                            "shadowBias": 0.002
                        }}
                    ],
                    "transitions": [],
                    "keyframes": [],
                    "scene3d": {{"linearShading": true}}
                }}
            }}"##
        );
        Project::parse(&json).expect("parse shadow test")
    };

    let unshadowed = luma(center_px(
        &render_pixels(&gpu, &build(false, true, 1.0), &media),
        160,
        160,
    ));
    let no_recv = luma(center_px(
        &render_pixels(&gpu, &build(true, false, 1.0), &media),
        160,
        160,
    ));
    let strength_0 = luma(center_px(
        &render_pixels(&gpu, &build(true, true, 0.0), &media),
        160,
        160,
    ));
    let strength_half = luma(center_px(
        &render_pixels(&gpu, &build(true, true, 0.5), &media),
        160,
        160,
    ));
    let strength_full = luma(center_px(
        &render_pixels(&gpu, &build(true, true, 1.0), &media),
        160,
        160,
    ));

    assert!(
        (unshadowed - no_recv).abs() < 0.01 && (unshadowed - strength_0).abs() < 0.01,
        "castsShadows=false, receivesShadows=false, and shadowStrength=0 must all match unshadowed: \
         unshadowed={unshadowed:.4}, no_recv={no_recv:.4}, s0={strength_0:.4}"
    );
    assert!(
        unshadowed > strength_half + 0.05 && strength_half > strength_full + 0.05,
        "shadowStrength must monotonically darken shadow: unshadowed={unshadowed:.4}, half={strength_half:.4}, full={strength_full:.4}"
    );
}

#[test]
fn glass_panel_fresnel_reflection_brightens_at_grazing_angle_on_single_translucent_layer() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-glass".to_owned(),
        (solid_picture(&gpu, [40, 45, 55, 255], (32, 32)), (32, 32)),
    );

    let build = |rot_y: f64| -> Project {
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 160, "height": 160, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [
                        {{
                            "id": "glass",
                            "type": "image",
                            "mediaId": "m-glass",
                            "trackId": "t0",
                            "from": 0,
                            "durationInFrames": 30,
                            "transform": {{"x": 0, "y": 0, "width": 320, "height": 220, "opacity": 0.12}},
                            "transform3d": {{"is3d": true, "position": [0, 0, 0], "rotation": [0, {rot_y}, 0]}},
                            "material3d": {{
                                "acceptsLights": false,
                                "receivesShadows": false,
                                "castsShadows": false,
                                "metallic": 0.0,
                                "roughness": 0.05,
                                "reflection": 1.0
                            }}
                        }}
                    ],
                    "lights": [],
                    "transitions": [],
                    "keyframes": [],
                    "scene3d": {{"linearShading": true}}
                }}
            }}"##
        );
        Project::parse(&json).expect("parse glass project")
    };

    let head_on = center_px(&render_pixels(&gpu, &build(0.0), &media), 160, 160);
    let grazing = center_px(&render_pixels(&gpu, &build(74.0), &media), 160, 160);

    assert!(
        luma(grazing) > luma(head_on) * 1.8,
        "Fresnel reflection on translucent glass panel must be much stronger at grazing angle (74 deg) than head-on (0 deg): \
         head_on={head_on:?} (Y={:.4}), grazing={grazing:?} (Y={:.4})",
        luma(head_on),
        luma(grazing)
    );
}

#[test]
fn metallic_and_roughness_control_specular_response_on_flat_3d_quad() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-gold".to_owned(),
        (solid_picture(&gpu, [240, 190, 90, 255], (32, 32)), (32, 32)),
    );

    let build = |metallic: f64, roughness: f64| -> Project {
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 128, "height": 128, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [
                        {{
                            "id": "panel",
                            "type": "image",
                            "mediaId": "m-gold",
                            "trackId": "t0",
                            "from": 0,
                            "durationInFrames": 30,
                            "transform": {{"x": 0, "y": 0, "width": 128, "height": 128, "opacity": 1.0}},
                            "transform3d": {{"is3d": true, "position": [0, 0, 0]}},
                            "material3d": {{
                                "acceptsLights": true,
                                "receivesShadows": false,
                                "castsShadows": false,
                                "metallic": {metallic},
                                "roughness": {roughness},
                                "reflection": 0.0
                            }}
                        }}
                    ],
                    "lights": [
                        {{
                            "id": "key",
                            "name": "Key",
                            "trackId": "t0",
                            "from": 0,
                            "durationInFrames": 30,
                            "kind": "directional",
                            "color": [1.0, 1.0, 1.0],
                            "intensity": 1.2,
                            "direction": [0.0, 0.0, 1.0],
                            "castsShadows": false
                        }}
                    ],
                    "transitions": [],
                    "keyframes": [],
                    "scene3d": {{"linearShading": true}}
                }}
            }}"##
        );
        Project::parse(&json).expect("parse metal project")
    };

    // Directly facing camera + head-on directional light: N == V == L == H -> peak GGX lobe!
    // Smooth metal (roughness=0.15) produces a much brighter specular peak than rough matte (roughness=0.95).
    let matte = center_px(&render_pixels(&gpu, &build(0.0, 0.95), &media), 128, 128);
    let smooth_metal = center_px(&render_pixels(&gpu, &build(1.0, 0.15), &media), 128, 128);
    assert!(
        luma(smooth_metal) > luma(matte) + 0.15,
        "smooth metallic quad must show stronger specular reflection than rough matte quad: matte={matte:?}, metal={smooth_metal:?}"
    );
}

#[test]
fn material3d_1080p_20_layers_cost_and_unchanged_legacy_render() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-card".to_owned(),
        (
            solid_picture(&gpu, [200, 180, 160, 255], (256, 256)),
            (256, 256),
        ),
    );

    let build = |with_materials: bool| -> Project {
        let mut items = Vec::new();
        for i in 0..20 {
            let x = ((i % 5) as f64 - 2.0) * 320.0;
            let y = ((i / 5) as f64 - 1.5) * 220.0;
            let z = (i as f64) * 35.0;
            let mat = if with_materials {
                match i % 3 {
                    0 => {
                        r#","material3d": {"acceptsLights": false, "receivesShadows": false, "castsShadows": false}"#
                    }
                    1 => {
                        r#","material3d": {"acceptsLights": true, "metallic": 0.0, "roughness": 0.06, "reflection": 0.9}"#
                    }
                    _ => {
                        r#","material3d": {"acceptsLights": true, "metallic": 0.8, "roughness": 0.25, "shadowStrength": 0.6}"#
                    }
                }
            } else {
                ""
            };
            let op = if with_materials && i % 3 == 1 {
                0.2
            } else {
                1.0
            };
            items.push(format!(
                r#"{{
                    "id": "card-{i}",
                    "type": "image",
                    "mediaId": "m-card",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "transform": {{"x": 0, "y": 0, "width": 260, "height": 180, "opacity": {op}}},
                    "transform3d": {{"is3d": true, "position": [{x}, {y}, {z}]}}
                    {mat}
                }}"#
            ));
        }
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
                    "keyframes": [],
                    "scene3d": {{"linearShading": true}}
                }}
            }}"##,
            items.join(",")
        );
        Project::parse(&json).expect("parse 20-layer material project")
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

    let base_ms = measure(&build(false));
    let mat_ms = measure(&build(true));
    eprintln!(
        "[bench] 1080p 20-layer 3D materials: default={base_ms:.2} ms/frame, mixed_materials={mat_ms:.2} ms/frame"
    );
    assert!(base_ms.is_finite() && mat_ms.is_finite());

    // Verify flat 3D shape and nested composition layers also honor `material3d`.
    let shape_comp_json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 128, "height": 128, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [
                    {{
                        "id": "sh",
                        "type": "shape",
                        "shapeType": "rectangle",
                        "fillColor": "#3080d0",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "transform": {{"x": -32, "y": 0, "width": 64, "height": 128, "opacity": 1.0}},
                        "transform3d": {{"is3d": true, "position": [-32, 0, 0]}},
                        "material3d": {{"acceptsLights": false, "receivesShadows": false, "castsShadows": false}}
                    }},
                    {{
                        "id": "comp-layer",
                        "type": "composition",
                        "compositionId": "sub",
                        "compositionWidth": 64,
                        "compositionHeight": 128,
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "transform": {{"x": 32, "y": 0, "width": 64, "height": 128, "opacity": 1.0}},
                        "transform3d": {{"is3d": true, "position": [32, 0, 0]}},
                        "material3d": {{"acceptsLights": false, "receivesShadows": false, "castsShadows": false}}
                    }}
                ],
                "lights": [{{
                    "id": "red",
                    "name": "Red",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "kind": "directional",
                    "color": [1.0, 0.0, 0.0],
                    "intensity": 6.0,
                    "direction": [0.0, 0.0, 1.0],
                    "castsShadows": false
                }}],
                "transitions": [],
                "keyframes": [],
                "scene3d": {{"linearShading": true}},
                "compositions": [{{
                    "id": "sub",
                    "name": "Sub",
                    "width": 64,
                    "height": 128,
                    "fps": 30,
                    "durationInFrames": 30,
                    "tracks": [{{"id": "st0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [{{
                        "id": "sub-sh",
                        "type": "shape",
                        "shapeType": "rectangle",
                        "fillColor": "#30d070",
                        "trackId": "st0",
                        "from": 0,
                        "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 64, "height": 128, "opacity": 1.0}}
                    }}],
                    "transitions": [],
                    "keyframes": []
                }}]
            }}
        }}"##
    );
    let sc_proj = Project::parse(&shape_comp_json).expect("parse shape+comp");
    let sc_px = render_pixels(&gpu, &sc_proj, &media);
    let left = sc_px[(64 * 128 + 32) as usize];
    let right = sc_px[(64 * 128 + 96) as usize];
    assert!(
        (left[0] - 0x30 as f32 / 255.0).abs() < 0.02
            && (left[2] - 0xd0 as f32 / 255.0).abs() < 0.02,
        "3D shape with acceptsLights=false must keep own blue color under intense red light: {left:?}"
    );
    assert!(
        (right[0] - 0x30 as f32 / 255.0).abs() < 0.02
            && (right[1] - 0xd0 as f32 / 255.0).abs() < 0.02,
        "3D composition with acceptsLights=false must keep own green color under intense red light: {right:?}"
    );
}
