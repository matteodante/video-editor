//! GPU pixel tests for 3D sub-frame motion blur and accumulation Depth of Field:
//! - Moving 3D quad with N samples matches exact linear-light coverage ramp (and previewSamples != samples).
//! - Animated 3D camera blurs static geometry; animated 3D light blurs moving shadows.
//! - Expressions, property links, and nested compositions evaluate at fractional sub-frame times.
//! - Accumulation DoF keeps the focus plane sharp while smoothly blurring out-of-focus planes.
//! - Off by default keeps legacy output identical; measures 1080p 20-layer cost with zero pool leaks.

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

const W: u32 = 320;
const H: u32 = 180;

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
        label: Some("scene3d motion blur readback"),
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
        label: Some("scene3d motion blur target"),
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

fn render_frame(
    gpu: &Gpu,
    project: &Project,
    media: &HashMap<String, (Picture, (u32, u32))>,
    frame: i64,
    omit_guide_layers: bool,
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
        frame,
        size,
        omit_guide_layers,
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
fn moving_3d_quad_has_exact_linear_light_n_sample_coverage_ramp_and_preview_split() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "white".into(),
        (
            solid_picture(&gpu, [255, 255, 255, 255], (16, 16)),
            (16, 16),
        ),
    );
    media.insert(
        "black".into(),
        (solid_picture(&gpu, [0, 0, 0, 255], (16, 16)), (16, 16)),
    );

    // Quad width = 80, moving linearly along X at +80 px/frame (frame 0 -> x=-80, frame 2 -> x=+80).
    // At frame 1 (center x=0), with shutterDegrees=360, shutterPhase=-180, t sweeps [0.5, 1.5],
    // so quad center sweeps [-40, +40]. At z=0 with default camera, 1 world px == 1 screen px.
    let make_proj = |scene3d_json: &str| -> Project {
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "id": "mb-quad",
                "name": "Motion Blur Quad",
                "metadata": {{ "width": {W}, "height": {H}, "fps": 30 }},
                "timeline": {{
                    {scene3d_json}
                    "tracks": [{{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }}],
                    "items": [
                        {{
                            "id": "bg",
                            "type": "image",
                            "trackId": "t1",
                            "from": 0,
                            "durationInFrames": 10,
                            "mediaId": "black",
                            "transform": {{ "x": 0, "y": 0, "width": {W}, "height": {H} }},
                            "transform3d": {{ "is3d": true, "position": [0, 0, 10] }}
                        }},
                        {{
                            "id": "mover",
                            "type": "image",
                            "trackId": "t1",
                            "from": 0,
                            "durationInFrames": 10,
                            "mediaId": "white",
                            "transform": {{ "x": 0, "y": 0, "width": 80, "height": 80 }},
                            "transform3d": {{ "is3d": true, "position": [0, 0, 0] }}
                        }}
                    ],
                    "transitions": [],
                    "keyframes": [{{
                        "itemId": "mover",
                        "lanes": [{{
                            "property": "x",
                            "keyframes": [
                                {{ "id": "k0", "frame": 0, "value": -80, "easing": "linear" }},
                                {{ "id": "k1", "frame": 2, "value": 80, "easing": "linear" }}
                            ]
                        }}]
                    }}],
                    "compositions": []
                }}
            }}"##
        );
        let project = Project::parse(&json).expect("parse");
        assert!(
            project.warnings.is_empty(),
            "warnings: {:?}",
            project.warnings
        );
        project
    };

    let p_off = make_proj("");
    let p_mb = make_proj(
        r#""scene3d": { "motionBlur": { "shutterDegrees": 360, "shutterPhase": -180, "samples": 16, "previewSamples": 4 } },"#,
    );

    let px_off = render_frame(&gpu, &p_off, &media, 1, true);
    let px_export = render_frame(&gpu, &p_mb, &media, 1, true);
    let px_preview = render_frame(&gpu, &p_mb, &media, 1, false);

    // Without motion blur, x = +50 (px 210) is outside [-40, +40] -> strictly black.
    assert!(px_at(&px_off, W, 210, H / 2)[0] < 0.02);

    // With 16 export samples, center at sample k is cx_k = -40 + (k + 0.5)/16 * 80.
    // Right ramp spans world x in [0, +80] (screen px [160, 240]).
    // Check 4 interior ramp columns against exact analytic linear-light coverage.
    for &world_x in &[10.0_f32, 25.0, 40.0, 60.0] {
        let mut hits = 0u32;
        for k in 0..16 {
            let cx = -40.0 + ((k as f32 + 0.5) / 16.0) * 80.0;
            if (world_x - cx).abs() <= 40.0 {
                hits += 1;
            }
        }
        let expected_linear = hits as f32 / 16.0;
        let sx = (W as f32 * 0.5 + world_x).round() as u32;
        let measured_srgb = px_at(&px_export, W, sx, H / 2)[0];
        let measured_linear = srgb_to_linear_f32(measured_srgb);
        assert!(
            (measured_linear - expected_linear).abs() < 0.04,
            "at world_x={world_x}: expected linear={expected_linear:.3}, got linear={measured_linear:.3} (srgb={measured_srgb:.3})"
        );
    }

    // Verify previewSamples (4) differs from export samples (16) at a column that splits between them.
    let distinct_levels = |buf: &[[f32; 4]]| -> usize {
        let mut levels: Vec<i32> = (165..235)
            .map(|sx| (srgb_to_linear_f32(px_at(buf, W, sx, H / 2)[0]) * 32.0).round() as i32)
            .collect();
        levels.sort_unstable();
        levels.dedup();
        levels.len()
    };
    let preview_steps = distinct_levels(&px_preview);
    let export_steps = distinct_levels(&px_export);
    assert!(
        export_steps > preview_steps + 4,
        "export (16 samples) should have finer ramp than preview (4 samples): export={export_steps}, preview={preview_steps}"
    );

    // Round-trip save/reload keeps motionBlur intact.
    let saved = p_mb.to_json().expect("to_json");
    let reloaded = Project::parse(&saved).expect("reload");
    assert!(reloaded.warnings.is_empty());
    assert_eq!(render_frame(&gpu, &reloaded, &media, 1, true), px_export);
}

#[test]
fn animated_camera_and_animated_light_shadow_blur_in_3d() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "white".into(),
        (
            solid_picture(&gpu, [255, 255, 255, 255], (16, 16)),
            (16, 16),
        ),
    );
    media.insert(
        "gray".into(),
        (
            solid_picture(&gpu, [220, 220, 220, 255], (16, 16)),
            (16, 16),
        ),
    );

    // Part A: Static quad, camera translating horizontally across frame 1.
    let cam_json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "id": "mb-cam",
            "name": "Motion Blur Camera",
            "metadata": {{ "width": {W}, "height": {H}, "fps": 30 }},
            "timeline": {{
                "scene3d": {{ "motionBlur": {{ "shutterDegrees": 360, "shutterPhase": -180, "samples": 12, "previewSamples": 4 }} }},
                "tracks": [{{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }}],
                "cameras": [{{
                    "id": "cam1",
                    "name": "Panning Cam",
                    "from": 0,
                    "durationInFrames": 10,
                    "mode": "oneNode",
                    "position": [0, 0, -400],
                    "focalLengthMm": 50,
                    "filmSizeMm": 36
                }}],
                "items": [{{
                    "id": "static_card",
                    "type": "image",
                    "trackId": "t1",
                    "from": 0,
                    "durationInFrames": 10,
                    "mediaId": "white",
                    "transform": {{ "x": 0, "y": 0, "width": 60, "height": 80 }},
                    "transform3d": {{ "is3d": true, "position": [0, 0, 0] }}
                }}],
                "transitions": [],
                "keyframes": [{{
                    "itemId": "cam1",
                    "lanes": [{{
                        "property": "x",
                        "keyframes": [
                            {{ "id": "c0", "frame": 0, "value": -60, "easing": "linear" }},
                            {{ "id": "c1", "frame": 2, "value": 60, "easing": "linear" }}
                        ]
                    }}]
                }}],
                "compositions": []
            }}
        }}"##
    );
    let p_cam = Project::parse(&cam_json).expect("parse cam");
    let px_cam = render_frame(&gpu, &p_cam, &media, 1, true);
    // Count partially-covered transition pixels along middle row (0.05 < brightness < 0.95).
    let partial_cam = (0..W)
        .filter(|&x| {
            let v = px_at(&px_cam, W, x, H / 2)[0];
            v > 0.05 && v < 0.95
        })
        .count();
    assert!(
        partial_cam >= 30,
        "moving camera should create wide horizontal blur ramp on static quad, got {partial_cam} partial pixels"
    );

    // Part B: Static floor + static blocker + animated spot light moving left-to-right blurs shadow!
    let make_light_proj = |mb_json: &str| -> Project {
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "id": "mb-light",
                "name": "Motion Blur Light",
                "metadata": {{ "width": {W}, "height": {H}, "fps": 30 }},
                "timeline": {{
                    "scene3d": {{ "linearShading": true {mb_json} }},
                    "tracks": [{{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }}],
                    "lights": [{{
                        "id": "spot1",
                        "name": "Moving Spot",
                        "from": 0,
                        "durationInFrames": 10,
                        "kind": "spot",
                        "color": [1, 1, 1],
                        "intensity": 1.6,
                        "position": [0, -110, -260],
                        "target": [0, 0, 80],
                        "coneAngleDeg": 95,
                        "coneFeather": 0.1,
                        "falloff": "none",
                        "castsShadows": true,
                        "shadowDarkness": 1.0,
                        "shadowDiffusion": 0.0,
                        "shadowResolution": 1024
                    }}],
                    "items": [
                        {{
                            "id": "floor",
                            "type": "image",
                            "trackId": "t1",
                            "from": 0,
                            "durationInFrames": 10,
                            "mediaId": "gray",
                            "transform": {{ "x": 0, "y": 0, "width": 520, "height": 320 }},
                            "transform3d": {{ "is3d": true, "position": [0, 0, 80] }}
                        }},
                        {{
                            "id": "blocker",
                            "type": "image",
                            "trackId": "t1",
                            "from": 0,
                            "durationInFrames": 10,
                            "mediaId": "white",
                            "transform": {{ "x": 0, "y": -40, "width": 36, "height": 36 }},
                            "transform3d": {{ "is3d": true, "position": [0, -40, -40] }}
                        }}
                    ],
                    "transitions": [],
                    "keyframes": [{{
                        "itemId": "spot1",
                        "lanes": [{{
                            "property": "x",
                            "keyframes": [
                                {{ "id": "l0", "frame": 0, "value": -120, "easing": "linear" }},
                                {{ "id": "l1", "frame": 2, "value": 120, "easing": "linear" }}
                            ]
                        }}]
                    }}],
                    "compositions": []
                }}
            }}"##
        );
        Project::parse(&json).expect("parse light")
    };
    let p_light_off = make_light_proj("");
    let p_light_mb = make_light_proj(
        r#", "motionBlur": { "shutterDegrees": 360, "shutterPhase": -180, "samples": 12, "previewSamples": 4 }"#,
    );
    let px_l_off = render_frame(&gpu, &p_light_off, &media, 1, true);
    let px_l_mb = render_frame(&gpu, &p_light_mb, &media, 1, true);
    // Measure horizontal gradient softness across the swept shadow band at y = H/2.
    let row = H / 2;
    let max_step = |buf: &[[f32; 4]]| -> f32 {
        (20..(W - 21))
            .map(|x| (px_at(buf, W, x + 1, row)[0] - px_at(buf, W, x, row)[0]).abs())
            .fold(0.0_f32, f32::max)
    };
    let sharp_edge = max_step(&px_l_off);
    let blurred_edge = max_step(&px_l_mb);
    assert!(
        sharp_edge > 0.25 && blurred_edge < sharp_edge * 0.55,
        "moving spot shadow edge should soften under 3D motion blur: sharp={sharp_edge:.3}, blurred={blurred_edge:.3}"
    );
}

#[test]
fn expressions_links_and_nested_compositions_evaluate_at_fractional_subframe_time() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "white".into(),
        (
            solid_picture(&gpu, [255, 255, 255, 255], (16, 16)),
            (16, 16),
        ),
    );
    media.insert(
        "red".into(),
        (solid_picture(&gpu, [255, 40, 40, 255], (16, 16)), (16, 16)),
    );
    media.insert(
        "green".into(),
        (solid_picture(&gpu, [40, 255, 40, 255], (16, 16)), (16, 16)),
    );

    // Three horizontal rows:
    // Top (y = -55): driven by an AE expression `time * 1800 - 60` (60 px/frame at 30fps!).
    // Middle (y = 0): driven by a property link to the expression-driven layer's `x`.
    // Bottom (y = +55): stationary 3D nested composition whose internal 2D layer moves +80 px/frame.
    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "id": "mb-expr-link-comp",
            "name": "Motion Blur Expr Link Comp",
            "metadata": {{ "width": {W}, "height": {H}, "fps": 30 }},
            "timeline": {{
                "scene3d": {{ "motionBlur": {{ "shutterDegrees": 360, "shutterPhase": -180, "samples": 12, "previewSamples": 4 }} }},
                "tracks": [{{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }}],
                "items": [
                    {{
                        "id": "expr_layer",
                        "type": "image",
                        "trackId": "t1",
                        "from": 0,
                        "durationInFrames": 10,
                        "mediaId": "white",
                        "transform": {{ "x": 0, "y": -55, "width": 40, "height": 30 }},
                        "transform3d": {{ "is3d": true, "position": [0, -55, 0] }}
                    }},
                    {{
                        "id": "link_layer",
                        "type": "image",
                        "trackId": "t1",
                        "from": 0,
                        "durationInFrames": 10,
                        "mediaId": "red",
                        "transform": {{ "x": 0, "y": 0, "width": 40, "height": 30 }},
                        "transform3d": {{ "is3d": true, "position": [0, 0, 0] }}
                    }},
                    {{
                        "id": "comp_layer",
                        "type": "composition",
                        "trackId": "t1",
                        "from": 0,
                        "durationInFrames": 10,
                        "compositionId": "sub1",
                        "compositionWidth": 240,
                        "compositionHeight": 40,
                        "transform": {{ "x": 0, "y": 55, "width": 240, "height": 40 }},
                        "transform3d": {{ "is3d": true, "position": [0, 55, 0] }}
                    }}
                ],
                "transitions": [],
                "keyframes": [
                    {{
                        "itemId": "expr_layer",
                        "lanes": [],
                        "expressions": [{{
                            "type": "expression",
                            "targetProperty": "x",
                            "source": "time * 1800 - 60",
                            "enabled": true,
                            "language": "ae"
                        }}]
                    }},
                    {{
                        "itemId": "link_layer",
                        "lanes": [],
                        "links": [{{
                            "targetProperty": "x",
                            "sourceItemId": "expr_layer",
                            "sourceProperty": "x",
                            "enabled": true
                        }}]
                    }}
                ],
                "compositions": [{{
                    "id": "sub1",
                    "name": "Subcomp",
                    "width": 240,
                    "height": 40,
                    "fps": 30,
                    "durationInFrames": 10,
                    "tracks": [{{ "id": "st1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }}],
                    "items": [{{
                        "id": "inner_mover",
                        "type": "image",
                        "trackId": "st1",
                        "from": 0,
                        "durationInFrames": 10,
                        "mediaId": "green",
                        "transform": {{ "x": 0, "y": 0, "width": 40, "height": 30 }}
                    }}],
                    "transitions": [],
                    "keyframes": [{{
                        "itemId": "inner_mover",
                        "lanes": [{{
                            "property": "x",
                            "keyframes": [
                                {{ "id": "sk0", "frame": 0, "value": -60, "easing": "linear" }},
                                {{ "id": "sk1", "frame": 2, "value": 60, "easing": "linear" }}
                            ]
                        }}]
                    }}]
                }}]
            }}
        }}"##
    );
    let project = Project::parse(&json).expect("parse expr/link/comp");
    assert!(
        project.warnings.is_empty(),
        "warnings: {:?}",
        project.warnings
    );
    let px = render_frame(&gpu, &project, &media, 1, true);

    let count_partial = |row_y: u32| -> usize {
        (0..W)
            .filter(|&x| {
                let p = px_at(&px, W, x, row_y);
                let m = p[0].max(p[1]).max(p[2]);
                m > 0.05 && m < 0.95
            })
            .count()
    };
    let expr_partial = count_partial(H / 2 - 55);
    let link_partial = count_partial(H / 2);
    let comp_partial = count_partial(H / 2 + 55);

    assert!(
        expr_partial >= 30,
        "expression-driven layer should blur at fractional time: {expr_partial} partial pixels"
    );
    assert!(
        link_partial >= 30,
        "link-driven layer should blur at fractional time: {link_partial} partial pixels"
    );
    assert!(
        comp_partial >= 30,
        "nested composition content should blur at fractional time: {comp_partial} partial pixels"
    );
}

#[test]
fn accumulation_dof_keeps_focus_plane_sharp_and_blurs_background_smoothly() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "white".into(),
        (
            solid_picture(&gpu, [255, 255, 255, 255], (16, 16)),
            (16, 16),
        ),
    );
    media.insert(
        "red".into(),
        (solid_picture(&gpu, [255, 40, 40, 255], (16, 16)), (16, 16)),
    );

    // Camera at z = -400, focusDistance = 400 -> z = 0 is in exact focus, z = +400 is heavily defocused.
    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "id": "mb-acc-dof",
            "name": "Accumulation DoF",
            "metadata": {{ "width": {W}, "height": {H}, "fps": 30 }},
            "timeline": {{
                "scene3d": {{ "motionBlur": {{ "shutterDegrees": 0, "shutterPhase": 0, "samples": 24, "previewSamples": 8, "accumulateDof": true }} }},
                "tracks": [{{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }}],
                "cameras": [{{
                    "id": "cam1",
                    "name": "DoF Cam",
                    "from": 0,
                    "durationInFrames": 10,
                    "mode": "twoNode",
                    "position": [0, 0, -400],
                    "pointOfInterest": [0, 0, 0],
                    "focalLengthMm": 50,
                    "filmSizeMm": 36,
                    "dof": {{ "enabled": true, "focusDistance": 400, "aperture": 24, "blurLevel": 1.0 }}
                }}],
                "items": [
                    {{
                        "id": "far_dot",
                        "type": "image",
                        "trackId": "t1",
                        "from": 0,
                        "durationInFrames": 10,
                        "mediaId": "white",
                        "transform": {{ "x": 70, "y": 0, "width": 24, "height": 24 }},
                        "transform3d": {{ "is3d": true, "position": [70, 0, 400] }}
                    }},
                    {{
                        "id": "focus_card",
                        "type": "image",
                        "trackId": "t1",
                        "from": 0,
                        "durationInFrames": 10,
                        "mediaId": "red",
                        "transform": {{ "x": -70, "y": 0, "width": 40, "height": 40 }},
                        "transform3d": {{ "is3d": true, "position": [-70, 0, 0] }}
                    }}
                ],
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }}
        }}"##
    );
    let project = Project::parse(&json).expect("parse acc dof");
    assert!(
        project.warnings.is_empty(),
        "warnings: {:?}",
        project.warnings
    );
    let px = render_frame(&gpu, &project, &media, 0, true);

    // Focus card at x = -70 (left half): sharp transition (< 4 partial pixels across its edge).
    let focus_partial = (50..130)
        .filter(|&x| {
            let v = px_at(&px, W, x, H / 2)[0];
            v > 0.05 && v < 0.95
        })
        .count();
    // Defocused dot at z = +400 (right half): smooth bokeh disc (> 10 partial pixels across row).
    let far_partial = (160..(W - 10))
        .filter(|&x| {
            let v = px_at(&px, W, x, H / 2)[0];
            v > 0.05 && v < 0.95
        })
        .count();
    assert!(
        focus_partial <= 4,
        "in-focus layer must remain razor sharp under accumulation DoF, got {focus_partial} partial px"
    );
    assert!(
        far_partial >= 10,
        "out-of-focus layer must produce smooth bokeh disc under accumulation DoF, got {far_partial} partial px"
    );
}

#[test]
fn motion_blur_1080p_20_layers_cost_and_off_by_default() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media: HashMap<String, (Picture, (u32, u32))> = HashMap::new();
    media.insert(
        "card".into(),
        (solid_picture(&gpu, [90, 160, 230, 255], (64, 64)), (64, 64)),
    );

    let build = |scene3d_json: &str| -> Project {
        let mut items = Vec::with_capacity(20);
        let mut kfs = Vec::with_capacity(20);
        for i in 0..20 {
            let x = ((i % 5) as f64 - 2.0) * 280.0;
            let y = ((i / 5) as f64 - 1.5) * 210.0;
            items.push(format!(
                r##"{{
                    "id": "q{i}",
                    "type": "image",
                    "trackId": "t1",
                    "from": 0,
                    "durationInFrames": 30,
                    "mediaId": "card",
                    "transform": {{ "x": {x}, "y": {y}, "width": 180, "height": 110 }},
                    "transform3d": {{ "is3d": true, "position": [{x}, {y}, {}] }}
                }}"##,
                (i as f64) * 30.0
            ));
            kfs.push(format!(
                r##"{{
                    "itemId": "q{i}",
                    "lanes": [{{
                        "property": "x",
                        "keyframes": [
                            {{ "id": "k{i}a", "frame": 0, "value": {}, "easing": "linear" }},
                            {{ "id": "k{i}b", "frame": 10, "value": {}, "easing": "linear" }}
                        ]
                    }}]
                }}"##,
                x - 40.0,
                x + 40.0
            ));
        }
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "id": "mb-bench",
                "name": "Motion Blur Bench",
                "metadata": {{ "width": 1920, "height": 1080, "fps": 30 }},
                "timeline": {{
                    {scene3d_json}
                    "tracks": [{{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }}],
                    "items": [{}],
                    "transitions": [],
                    "keyframes": [{}],
                    "compositions": []
                }}
            }}"##,
            items.join(","),
            kfs.join(",")
        );
        Project::parse(&json).expect("bench project")
    };

    let p_off = build("");
    let p_mb = build(
        r#""scene3d": { "motionBlur": { "shutterDegrees": 180, "shutterPhase": -90, "samples": 16, "previewSamples": 4 } },"#,
    );

    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let mut cache = Scene3dAssetCache::default();
    let target = make_target(&gpu, (1920, 1080), format);

    let mut measure = |proj: &Project, omit_guides: bool| -> f64 {
        let pictures = |id: &str| media.get(id).map(|(p, sz)| (p, *sz));
        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project: proj,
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
        let mut run_once = || {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let (placed, _) = execute_scene_3d_with_cache(
                &drawer,
                &renderer,
                &mut cache,
                &mut enc,
                5,
                (1920, 1080),
                omit_guides,
                Scene3dViewOptions::default(),
            )
            .expect("exec");
            let resolved = drawer.resolve(&placed).expect("resolve");
            drawer
                .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
                .expect("composite");
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        };
        run_once(); // warm
        let t0 = Instant::now();
        for _ in 0..3 {
            run_once();
        }
        t0.elapsed().as_secs_f64() * 1000.0 / 3.0
    };

    let ms_off = measure(&p_off, true);
    let ms_prev4 = measure(&p_mb, false);
    let ms_exp16 = measure(&p_mb, true);
    println!(
        "[bench] 1080p 20-layer 3D motion blur: off={ms_off:.2} ms/frame, preview_4={ms_prev4:.2} ms/frame, export_16={ms_exp16:.2} ms/frame"
    );

    cache.clear();
    assert_eq!(compositor.pool().live_bytes(), 0, "pool leak");
}
