#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Regression tests for Finding 3:
//! Colour-managed projects (e.g. ACEScg in `Float16`) and `Float32` projects must NEVER
//! clamp HDR RGB values to `[0, 1]` on any 3D PBR path (unlit plain quads, unlit Fresnel
//! glass, lit PBR surfaces, lit Fresnel glass, or sky).

use editor_core::project::{ColorManagement, Project, SCHEMA_VERSION};
use editor_engine::api::EngineApi;
use editor_engine::render_graph::{
    Scene3dAssetCache, Scene3dViewOptions, execute_scene_3d_with_cache,
};
use editor_engine::scene::{FrameDrawer, place};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::scene3d::Scene3dRenderer;
use editor_gpu::working::WorkingFormat;
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;

fn write_solid_png(path: &Path, w: u32, h: u32, rgba: [u8; 4]) {
    let f = std::fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    let px: Vec<u8> = (0..(w * h)).flat_map(|_| rgba).collect();
    writer.write_image_data(&px).unwrap();
}

fn read_rgba32f_center(gpu: &Gpu, tex: &wgpu::Texture) -> [f32; 4] {
    let w = tex.width();
    let h = tex.height();
    let row = (w * 16).next_multiple_of(256);
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("hdr readback"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        tex.size(),
    );
    gpu.queue.submit([enc.finish()]);
    let slice = buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let data = slice.get_mapped_range().unwrap();
    let off = (h as usize / 2) * row as usize + (w as usize / 2) * 16;
    let f = |i: usize| f32::from_le_bytes(data[off + i * 4..off + (i + 1) * 4].try_into().unwrap());
    [f(0), f(1), f(2), f(3)]
}

fn upload_hdr_picture(gpu: &Gpu, w: u32, h: u32, rgba: [f32; 4]) -> (wgpu::Texture, Picture) {
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("hdr src"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut bytes = Vec::with_capacity((w * h * 16) as usize);
    for _ in 0..(w * h) {
        for c in rgba {
            bytes.extend_from_slice(&c.to_le_bytes());
        }
    }
    gpu.queue.write_texture(
        tex.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 16),
            rows_per_image: Some(h),
        },
        tex.size(),
    );
    let view = tex.create_view(&Default::default());
    (tex, Picture::from_view(view))
}

#[test]
fn aces_float16_unlit_hdr_quad_next_to_extrusion_matches_quad3d_without_clamp() {
    let dir = std::env::temp_dir().join(format!("editor-aces-hdr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let white_path = dir.join("white.png");
    write_solid_png(&white_path, 32, 32, [255, 255, 255, 255]);

    let aces = ColorManagement::aces();
    let build = |with_extrusion: bool| -> String {
        let mut items = Vec::new();
        if with_extrusion {
            items.push(json!({
                "id": "ext", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 10,
                "shapeType": "rectangle", "fillColor": "#4466aa",
                "transform": { "x": 80, "y": 0, "width": 50, "height": 50, "opacity": 1.0 },
                "transform3d": { "is3d": true, "position": [80, 0, 0], "rotation": [0, 15, 0], "scale": [100, 100, 100] },
                "extrusion": {
                    "depth": 15, "bevelStyle": "none",
                    "frontMaterial": { "baseColor": [0.3, 0.4, 0.7, 1.0], "metallic": 0.0, "roughness": 0.5 }
                }
            }));
        }
        items.push(json!({
            "id": "hdr_card", "type": "image", "trackId": "t1", "mediaId": "white",
            "from": 0, "durationInFrames": 10,
            "transform": { "x": -60, "y": 0, "width": 100, "height": 100, "opacity": 1.0 },
            "transform3d": { "is3d": true, "position": [-60, 0, 0], "scale": [100, 100, 100] },
            "effects": [{
                "id": "e1", "enabled": true,
                "effect": {
                    "type": "gpu-effect",
                    "gpuEffectType": "gpu-exposure",
                    "params": { "exposure": 3.0 }
                }
            }]
        }));
        json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "aces-hdr",
            "name": "aces-hdr",
            "metadata": {
                "width": 320,
                "height": 180,
                "fps": 30,
                "backgroundColor": "#101218",
                "workingFormat": "float16",
                "colorManagement": aces
            },
            "media": { "white": white_path.to_string_lossy() },
            "timeline": {
                "tracks": [
                    { "id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] },
                    { "id": "t1", "name": "V2", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
                ],
                "items": items,
                "transitions": [], "keyframes": [], "compositions": []
            }
        })
        .to_string()
    };

    let gpu = Gpu::new(false).unwrap();
    let files: HashMap<String, std::path::PathBuf> = [("white".into(), white_path.clone())].into();

    let api_quad3d = EngineApi::open(&build(false), files.clone()).unwrap();
    let api_pbr = EngineApi::open(&build(true), files).unwrap();

    let (w, _h, px_quad3d) = api_quad3d.render_frame_rgba(&gpu, 0, true).unwrap();
    let (_, _, px_pbr) = api_pbr.render_frame_rgba(&gpu, 0, true).unwrap();

    // Sample center of hdr_card at (-60, 0) -> canvas pixel (160 - 60, 90) = (100, 90).
    let idx = (90 * w as usize + 100) * 4;
    let c_quad3d = [
        px_quad3d[idx],
        px_quad3d[idx + 1],
        px_quad3d[idx + 2],
        px_quad3d[idx + 3],
    ];
    let c_pbr = [
        px_pbr[idx],
        px_pbr[idx + 1],
        px_pbr[idx + 2],
        px_pbr[idx + 3],
    ];

    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        c_quad3d[0] > 215,
        "reference +3 EV ACES quad3d card should tone-map bright (>215), got {c_quad3d:?}"
    );
    let max_diff = (0..4)
        .map(|c| c_quad3d[c].abs_diff(c_pbr[c]))
        .max()
        .unwrap_or(0);
    assert!(
        max_diff <= 1,
        "ACES Float16 HDR card routed through PBR next to extrusion must match quad3d/main (quad3d={c_quad3d:?}, pbr={c_pbr:?}, diff={max_diff})"
    );
}

#[test]
fn aces_float16_all_pbr_paths_preserve_hdr_above_one() {
    let dir = std::env::temp_dir().join(format!("editor-aces-pbr-all-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let white_path = dir.join("white.png");
    write_solid_png(&white_path, 32, 32, [255, 255, 255, 255]);

    let aces = ColorManagement::aces();
    let gpu = Gpu::new(false).unwrap();
    let files: HashMap<String, std::path::PathBuf> = [("white".into(), white_path.clone())].into();

    // Measure what a clamped 1.0 white card tone-maps to under ACES 2.0 SDR (baseline <= ~195).
    let baseline_json = json!({
        "schemaVersion": SCHEMA_VERSION, "id": "b", "name": "b",
        "metadata": { "width": 160, "height": 90, "fps": 30, "workingFormat": "float16", "colorManagement": aces },
        "media": { "w": white_path.to_string_lossy() },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
            "items": [{
                "id": "card", "type": "image", "trackId": "t0", "mediaId": "w",
                "from": 0, "durationInFrames": 5,
                "transform": { "x": 0, "y": 0, "width": 100, "height": 60, "opacity": 1.0 },
                "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] }
            }],
            "transitions": [], "keyframes": [], "compositions": []
        }
    })
    .to_string();
    let (_, _, base_px) = EngineApi::open(&baseline_json, files.clone())
        .unwrap()
        .render_frame_rgba(&gpu, 0, true)
        .unwrap();
    let sdr_1_0 = base_px[(45 * 160 + 80) * 4];

    let cases: [(&str, serde_json::Value, f64, bool); 4] = [
        (
            "unlit",
            json!({ "acceptsLights": false, "reflection": 0.0 }),
            1.0,
            false,
        ),
        (
            "unlit_glass",
            json!({ "acceptsLights": false, "reflection": 0.6 }),
            0.5,
            false,
        ),
        (
            "lit",
            json!({ "acceptsLights": true, "metallic": 0.0, "roughness": 1.0, "reflection": 0.0 }),
            1.0,
            true,
        ),
        (
            "lit_glass",
            json!({ "acceptsLights": true, "metallic": 0.0, "roughness": 0.2, "reflection": 0.6 }),
            0.5,
            true,
        ),
    ];

    for (name, mat, opacity, with_light) in cases {
        let lights = if with_light {
            json!([{
                "id": "amb", "name": "Amb", "trackId": "t0", "from": 0, "durationInFrames": 5,
                "kind": "ambient", "color": [1.0, 1.0, 1.0], "intensity": 8.0
            }])
        } else {
            json!([])
        };
        let effects = if with_light {
            json!([])
        } else {
            json!([{
                "id": "e1", "enabled": true,
                "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-exposure", "params": { "exposure": 3.0 } }
            }])
        };
        let proj_json = json!({
            "schemaVersion": SCHEMA_VERSION, "id": name, "name": name,
            "metadata": {
                "width": 160, "height": 90, "fps": 30,
                "backgroundColor": "#000000",
                "workingFormat": "float16",
                "colorManagement": aces
            },
            "media": { "w": white_path.to_string_lossy() },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
                "items": [{
                    "id": "card", "type": "image", "trackId": "t0", "mediaId": "w",
                    "from": 0, "durationInFrames": 5,
                    "transform": { "x": 0, "y": 0, "width": 100, "height": 60, "opacity": opacity },
                    "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] },
                    "material3d": mat,
                    "effects": effects
                }],
                "lights": lights,
                "transitions": [], "keyframes": [], "compositions": []
            }
        })
        .to_string();
        let (_, _, rgba) = EngineApi::open(&proj_json, files.clone())
            .unwrap()
            .render_frame_rgba(&gpu, 0, true)
            .unwrap();
        let c = rgba[(45 * 160 + 80) * 4];
        assert!(
            c > sdr_1_0 + 20,
            "ACES Float16 PBR path `{name}` must stay unclamped above 1.0 (got R={c}, clamped 1.0 baseline={sdr_1_0})"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn float32_unmanaged_all_pbr_paths_preserve_raw_hdr_values_above_one() {
    let gpu = Gpu::new(false).unwrap();
    if !editor_gpu::working::supported(&gpu.device, WorkingFormat::Float32) {
        return;
    }
    let format = wgpu::TextureFormat::Rgba32Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float32);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float32,
        compositor.pool().clone(),
    );
    let (_hdr_tex, hdr_pic) = upload_hdr_picture(&gpu, 16, 16, [5.0, 5.0, 5.0, 1.0]);
    let (_white_tex, white_pic) = upload_hdr_picture(&gpu, 16, 16, [1.0, 1.0, 1.0, 1.0]);

    let cases: [(&str, serde_json::Value, f64, bool); 4] = [
        (
            "unlit",
            json!({ "acceptsLights": false, "reflection": 0.0 }),
            1.0,
            false,
        ),
        (
            "unlit_glass",
            json!({ "acceptsLights": false, "reflection": 0.6 }),
            0.5,
            false,
        ),
        (
            "lit",
            json!({ "acceptsLights": true, "metallic": 0.0, "roughness": 1.0, "reflection": 0.0 }),
            1.0,
            true,
        ),
        (
            "lit_glass",
            json!({ "acceptsLights": true, "metallic": 0.0, "roughness": 0.2, "reflection": 0.6 }),
            0.5,
            true,
        ),
    ];

    for (name, mat, opacity, with_light) in cases {
        let lights = if with_light {
            json!([{
                "id": "amb", "name": "Amb", "trackId": "t0", "from": 0, "durationInFrames": 5,
                "kind": "ambient", "color": [1.0, 1.0, 1.0], "intensity": 5.0
            }])
        } else {
            json!([])
        };
        let proj = Project::parse(
            &json!({
                "schemaVersion": SCHEMA_VERSION, "id": name, "name": name,
                "metadata": { "width": 160, "height": 90, "fps": 30, "workingFormat": "float32" },
                "media": { "src": "src.png" },
                "timeline": {
                    "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
                    "items": [{
                        "id": "card", "type": "image", "trackId": "t0", "mediaId": "src",
                        "from": 0, "durationInFrames": 5,
                        "transform": { "x": 0, "y": 0, "width": 120, "height": 70, "opacity": opacity },
                        "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] },
                        "material3d": mat
                    }],
                    "lights": lights,
                    "transitions": [], "keyframes": [], "compositions": []
                }
            })
            .to_string(),
        )
        .unwrap();

        let src_pic = if with_light { &white_pic } else { &hdr_pic };
        let lookup = |_: &str| Some((src_pic, (16, 16)));
        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project: &proj,
            pictures: &lookup,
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
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hdr target"),
            size: wgpu::Extent3d {
                width: 160,
                height: 90,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let mut cache = Scene3dAssetCache::default();
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (placed, _) = execute_scene_3d_with_cache(
            &drawer,
            &renderer,
            &mut cache,
            &mut enc,
            0,
            (160, 90),
            true,
            Scene3dViewOptions::default(),
        )
        .unwrap();
        let resolved = drawer.resolve(&placed).unwrap();
        drawer
            .composite_frame(
                &mut enc,
                &target,
                &resolved,
                editor_engine::color_kit::OutputTarget::Sdr,
            )
            .unwrap();
        gpu.queue.submit([enc.finish()]);
        let center = read_rgba32f_center(&gpu, &target);
        // For opacity=1.0 -> ~5.0; for glass opacity=0.5 over transparent black -> ~2.5 (clamped would be <= 0.55).
        let min_expected = if opacity < 0.99 { 2.0 } else { 4.0 };
        assert!(
            center[0] > min_expected,
            "Float32 PBR path `{name}` must preserve raw HDR > {min_expected} without clamping to 1.0, got {center:?}"
        );
    }
}
