#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Regression tests for Finding 11:
//! Unified colour space rule for 3D lights, glTF base_color_tint, sky colour/image,
//! and fog under `linearShading: true` and colour-managed (OCIO) projects, while
//! keeping `linearShading: false` (unmanaged) unchanged, plus unclamped linear-light
//! sub-frame motion-blur accumulation with zero intermediate sRGB round-trip.

use editor_core::project::{ColorManagement, Project, SCHEMA_VERSION};
use editor_engine::api::EngineApi;
use editor_engine::color_kit::OutputTarget;
use editor_engine::gltf_loader::procedural_cube;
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
use std::path::{Path, PathBuf};

fn write_solid_png(path: &Path, w: u32, h: u32, rgba: [u8; 4]) {
    let f = std::fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    let px: Vec<u8> = (0..(w * h)).flat_map(|_| rgba).collect();
    writer.write_image_data(&px).unwrap();
}

fn build_white_cube_glb() -> Vec<u8> {
    let (vertices, indices) = procedural_cube(60.0);
    let mut bin = Vec::new();
    let pos_off = bin.len();
    let mut min_p = [f32::INFINITY; 3];
    let mut max_p = [f32::NEG_INFINITY; 3];
    for v in &vertices {
        for k in 0..3 {
            min_p[k] = min_p[k].min(v.position[k]);
            max_p[k] = max_p[k].max(v.position[k]);
            bin.extend_from_slice(&v.position[k].to_le_bytes());
        }
    }
    let pos_len = bin.len() - pos_off;
    let norm_off = bin.len();
    for v in &vertices {
        for f in v.normal {
            bin.extend_from_slice(&f.to_le_bytes());
        }
    }
    let norm_len = bin.len() - norm_off;
    let uv_off = bin.len();
    for v in &vertices {
        for f in v.uv {
            bin.extend_from_slice(&f.to_le_bytes());
        }
    }
    let uv_len = bin.len() - uv_off;
    let idx_off = bin.len();
    for &idx in &indices {
        bin.extend_from_slice(&idx.to_le_bytes());
    }
    let idx_len = bin.len() - idx_off;
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2}},"indices":3,"material":0}}]}}],"materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[1,1,1,1],"metallicFactor":0.0,"roughnessFactor":1.0}}}}],"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":{},"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":{},"type":"VEC3","min":[{},{},{}],"max":[{},{},{}]}},{{"bufferView":1,"componentType":5126,"count":{},"type":"VEC3"}},{{"bufferView":2,"componentType":5126,"count":{},"type":"VEC2"}},{{"bufferView":3,"componentType":5125,"count":{},"type":"SCALAR"}}]}}"#,
        bin.len(),
        pos_off,
        pos_len,
        norm_off,
        norm_len,
        uv_off,
        uv_len,
        idx_off,
        idx_len,
        vertices.len(),
        min_p[0],
        min_p[1],
        min_p[2],
        max_p[0],
        max_p[1],
        max_p[2],
        vertices.len(),
        vertices.len(),
        indices.len()
    );
    let mut jb = json.into_bytes();
    while !jb.len().is_multiple_of(4) {
        jb.push(b' ');
    }
    let total = 12 + 8 + jb.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(&0x4654_6C67u32.to_le_bytes());
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(jb.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    glb.extend_from_slice(&jb);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    glb.extend_from_slice(&bin);
    glb
}

fn render_rgba8_center(
    gpu: &Gpu,
    project: &Project,
    pics: &HashMap<String, (Picture, (u32, u32))>,
    media_paths: Option<&HashMap<String, PathBuf>>,
    frame: i64,
) -> [u8; 4] {
    let (w, h) = (project.width, project.height);
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let mut cache = Scene3dAssetCache::default();
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("color consistency target"),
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
    let lookup = |id: &str| pics.get(id).map(|(p, s)| (p, *s));
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project,
        pictures: &lookup,
        place: &place,
        text: None,
        lottie: None,
        transitions: None,
        effects: None,
        pin: None,
        video: None,
        media_paths,
        node_cache: None,
        svg_cache: None,
        color: None,
    };
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let (placed, _) = execute_scene_3d_with_cache(
        &drawer,
        &renderer,
        &mut cache,
        &mut enc,
        frame,
        (w, h),
        true,
        Scene3dViewOptions::default(),
    )
    .unwrap();
    let resolved = drawer.resolve(&placed).unwrap();
    drawer
        .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
        .unwrap();
    let row = (w * 8).next_multiple_of(256);
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    enc.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        target.size(),
    );
    gpu.queue.submit([enc.finish()]);
    let sl = buf.slice(..);
    sl.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let m = sl.get_mapped_range().unwrap();
    let rgba_f32 = editor_engine::export::decode_rgba_readback_to_f32(format, &m, w, h, row);
    let off = ((h as usize / 2) * w as usize + (w as usize / 2)) * 4;
    let to_u8 = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    [
        to_u8(rgba_f32[off]),
        to_u8(rgba_f32[off + 1]),
        to_u8(rgba_f32[off + 2]),
        to_u8(rgba_f32[off + 3]),
    ]
}

#[test]
fn linear_shading_decodes_srgb_light_color_and_legacy_keeps_old_pixels() {
    let gpu = Gpu::new(false).unwrap();
    let white_px: Vec<u8> = (0..16 * 16).flat_map(|_| [255u8, 255, 255, 255]).collect();
    let white = Picture::upload(&gpu.device, &gpu.queue, &white_px, (16, 16));
    let mut pics = HashMap::new();
    pics.insert("w".to_owned(), (white, (16, 16)));

    let make = |linear_shading: bool| -> Project {
        Project::parse(
            &json!({
                "schemaVersion": SCHEMA_VERSION, "id": "lc", "name": "lc",
                "metadata": { "width": 160, "height": 90, "fps": 30 },
                "media": { "w": "w.png" },
                "timeline": {
                    "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
                    "items": [{
                        "id": "card", "type": "image", "trackId": "t0", "mediaId": "w",
                        "from": 0, "durationInFrames": 5,
                        "transform": { "x": 0, "y": 0, "width": 120, "height": 70 },
                        "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] },
                        "material3d": { "acceptsLights": true, "receivesShadows": false, "castsShadows": false, "metallic": 0.0, "roughness": 1.0 }
                    }],
                    "lights": [{
                        "id": "amb", "name": "A", "trackId": "t0", "from": 0, "durationInFrames": 5,
                        "kind": "ambient", "color": [0.5, 0.5, 0.5], "intensity": 1.0
                    }],
                    "scene3d": { "linearShading": linear_shading },
                    "transitions": [], "keyframes": [], "compositions": []
                }
            })
            .to_string(),
        )
        .unwrap()
    };

    let lin_px = render_rgba8_center(&gpu, &make(true), &pics, None, 0);
    assert!(
        lin_px[0].abs_diff(128) <= 3
            && lin_px[1].abs_diff(128) <= 3
            && lin_px[2].abs_diff(128) <= 3,
        "linearShading=true ambient sRGB [0.5,0.5,0.5] on white quad must decode sRGB->linear->sRGB to ~128, got {lin_px:?}"
    );

    // Legacy linearShading=false keeps display-encoded 0.5 directly (~128).
    let leg_px = render_rgba8_center(&gpu, &make(false), &pics, None, 0);
    assert!(
        leg_px[0].abs_diff(128) <= 3,
        "legacy linearShading=false must stay ~128, got {leg_px:?}"
    );
}

#[test]
fn linear_shading_decodes_srgb_gltf_base_color_tint() {
    let dir = std::env::temp_dir().join(format!("editor-gltf-tint-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let glb_path = dir.join("cube.glb");
    std::fs::write(&glb_path, build_white_cube_glb()).unwrap();

    let gpu = Gpu::new(false).unwrap();
    let files: HashMap<String, PathBuf> = [("m0".into(), glb_path.clone())].into();
    let pics = HashMap::new();

    let proj = Project::parse(
        &json!({
            "schemaVersion": SCHEMA_VERSION, "id": "gt", "name": "gt",
            "metadata": { "width": 160, "height": 90, "fps": 30 },
            "media": { "m0": glb_path.to_string_lossy() },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
                "items": [{
                    "id": "g0", "type": "gltf", "trackId": "t0", "mediaId": "m0",
                    "from": 0, "durationInFrames": 5,
                    "scale": 1.0, "iblIntensity": 0.0,
                    "baseColorTint": [0.5, 0.5, 0.5, 1.0],
                    "transform": { "x": 0, "y": 0, "width": 100, "height": 100 },
                    "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] }
                }],
                "lights": [{
                    "id": "amb", "name": "A", "trackId": "t0", "from": 0, "durationInFrames": 5,
                    "kind": "ambient", "color": [1.0, 1.0, 1.0], "intensity": 1.0
                }],
                "scene3d": { "linearShading": true },
                "transitions": [], "keyframes": [], "compositions": []
            }
        })
        .to_string(),
    )
    .unwrap();

    let px = render_rgba8_center(&gpu, &proj, &pics, Some(&files), 0);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        px[0].abs_diff(128) <= 4 && px[1].abs_diff(128) <= 4 && px[2].abs_diff(128) <= 4,
        "linearShading=true glTF sRGB baseColorTint [0.5,0.5,0.5] under white ambient 1.0 must decode to ~128, got {px:?}"
    );
}

#[test]
fn color_managed_aces_matches_light_sky_color_sky_image_and_fog_to_ocio_srgb_mid_grey() {
    let dir = std::env::temp_dir().join(format!("editor-aces-3d-color-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let white_path = dir.join("white.png");
    let grey_path = dir.join("grey.png");
    let sky_grey_path = dir.join("sky_grey.png");
    write_solid_png(&white_path, 32, 32, [255, 255, 255, 255]);
    write_solid_png(&grey_path, 32, 32, [128, 128, 128, 255]);
    write_solid_png(&sky_grey_path, 64, 32, [128, 128, 128, 255]);

    let aces = ColorManagement::aces();
    let gpu = Gpu::new(false).unwrap();
    let files: HashMap<String, PathBuf> = [
        ("white".into(), white_path.clone()),
        ("grey".into(), grey_path.clone()),
        ("sky_grey".into(), sky_grey_path.clone()),
    ]
    .into();

    let render_center = |timeline: serde_json::Value| -> [u8; 4] {
        let proj = json!({
            "schemaVersion": SCHEMA_VERSION, "id": "aces-col", "name": "aces-col",
            "metadata": {
                "width": 160, "height": 90, "fps": 30,
                "workingFormat": "float16",
                "colorManagement": aces
            },
            "media": {
                "white": white_path.to_string_lossy(),
                "grey": grey_path.to_string_lossy(),
                "sky_grey": sky_grey_path.to_string_lossy()
            },
            "timeline": timeline
        })
        .to_string();
        let (_, _, rgba) = EngineApi::open(&proj, files.clone())
            .unwrap()
            .render_frame_rgba(&gpu, 0, true)
            .unwrap();
        let off = (45 * 160 + 80) * 4;
        [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]]
    };

    // Reference: plain 3D mid-grey sRGB [128,128,128] image converted through OCIO to ACEScg.
    let ref_px = render_center(json!({
        "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
        "items": [{
            "id": "g", "type": "image", "trackId": "t0", "mediaId": "grey",
            "from": 0, "durationInFrames": 5,
            "transform": { "x": 0, "y": 0, "width": 120, "height": 70 },
            "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] }
        }],
        "transitions": [], "keyframes": [], "compositions": []
    }));

    // 1. Ambient light [0.5, 0.5, 0.5] on white quad in ACES.
    let light_px = render_center(json!({
        "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
        "items": [{
            "id": "w", "type": "image", "trackId": "t0", "mediaId": "white",
            "from": 0, "durationInFrames": 5,
            "transform": { "x": 0, "y": 0, "width": 120, "height": 70 },
            "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] },
            "material3d": { "acceptsLights": true, "receivesShadows": false, "castsShadows": false, "metallic": 0.0, "roughness": 1.0 }
        }],
        "lights": [{
            "id": "amb", "name": "A", "trackId": "t0", "from": 0, "durationInFrames": 5,
            "kind": "ambient", "color": [0.5, 0.5, 0.5], "intensity": 1.0
        }],
        "transitions": [], "keyframes": [], "compositions": []
    }));

    // 2. Solid sky [0.5, 0.5, 0.5] in ACES (off-center tiny card so center shows sky).
    let sky_solid_px = render_center(json!({
        "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
        "items": [{
            "id": "dot", "type": "image", "trackId": "t0", "mediaId": "white",
            "from": 0, "durationInFrames": 5,
            "transform": { "x": -70, "y": 35, "width": 8, "height": 8 },
            "transform3d": { "is3d": true, "position": [-70, 35, 0], "scale": [100, 100, 100] }
        }],
        "scene3d": { "sky": { "kind": "solid", "color": [0.5, 0.5, 0.5], "intensity": 1.0 } },
        "transitions": [], "keyframes": [], "compositions": []
    }));

    // 3. Equirectangular image sky [128, 128, 128] in ACES.
    let sky_img_px = render_center(json!({
        "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
        "items": [{
            "id": "dot", "type": "image", "trackId": "t0", "mediaId": "white",
            "from": 0, "durationInFrames": 5,
            "transform": { "x": -70, "y": 35, "width": 8, "height": 8 },
            "transform3d": { "is3d": true, "position": [-70, 35, 0], "scale": [100, 100, 100] }
        }],
        "scene3d": { "sky": { "kind": "image", "mediaId": "sky_grey", "intensity": 1.0 } },
        "transitions": [], "keyframes": [], "compositions": []
    }));

    // 4. Linear distance fog [0.5, 0.5, 0.5] at 100% fog coverage on white quad in ACES.
    let fog_px = render_center(json!({
        "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
        "items": [{
            "id": "w", "type": "image", "trackId": "t0", "mediaId": "white",
            "from": 0, "durationInFrames": 5,
            "transform": { "x": 0, "y": 0, "width": 120, "height": 70 },
            "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] }
        }],
        "scene3d": { "fog": { "mode": "linear", "color": [0.5, 0.5, 0.5], "start": 0.0, "end": 1.0 } },
        "transitions": [], "keyframes": [], "compositions": []
    }));

    let _ = std::fs::remove_dir_all(&dir);

    for (label, px) in [
        ("ambient_light", light_px),
        ("sky_solid", sky_solid_px),
        ("sky_image", sky_img_px),
        ("fog", fog_px),
    ] {
        let diff = (0..3).map(|c| px[c].abs_diff(ref_px[c])).max().unwrap_or(0);
        assert!(
            diff <= 3,
            "ACES colour-managed `{label}` sRGB 0.5 must match OCIO mid-grey reference {ref_px:?}, got {px:?} (diff={diff})"
        );
    }
}

#[test]
fn linear_shading_motion_blur_preserves_hdr_highlights_above_one_until_resolve() {
    let gpu = Gpu::new(false).unwrap();
    let white_px: Vec<u8> = (0..16 * 16).flat_map(|_| [255u8, 255, 255, 255]).collect();
    let white = Picture::upload(&gpu.device, &gpu.queue, &white_px, (16, 16));
    let mut pics = HashMap::new();
    pics.insert("w".to_owned(), (white, (16, 16)));

    // White card (width 40) sweeps linearly from x=-80 to x=+80 over frames 0..1 while lit
    // by ambient intensity 3.2 (linear RGB = 3.2 > 1.0). Center pixel x=0 is covered for
    // 40 / 160 = 25% of the shutter interval:
    //   - Unclamped linear average: 0.25 * 3.2 = 0.80 linear -> sRGB ~0.906 (~231/255).
    //   - Clamped-per-sample bug:   0.25 * 1.0 = 0.25 linear -> sRGB ~0.537 (~137/255).
    let proj = Project::parse(
        &json!({
            "schemaVersion": SCHEMA_VERSION, "id": "mb-hdr", "name": "mb-hdr",
            "metadata": { "width": 200, "height": 100, "fps": 30, "backgroundColor": "#000000" },
            "media": { "w": "w.png" },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
                "items": [{
                    "id": "mover", "type": "image", "trackId": "t0", "mediaId": "w",
                    "from": 0, "durationInFrames": 5,
                    "transform": { "x": -80, "y": 0, "width": 40, "height": 60 },
                    "transform3d": { "is3d": true, "position": [-80, 0, 0], "scale": [100, 100, 100] },
                    "material3d": { "acceptsLights": true, "receivesShadows": false, "castsShadows": false, "metallic": 0.0, "roughness": 1.0 }
                }],
                "lights": [{
                    "id": "amb", "name": "A", "trackId": "t0", "from": 0, "durationInFrames": 5,
                    "kind": "ambient", "color": [1.0, 1.0, 1.0], "intensity": 3.2
                }],
                "keyframes": [{
                    "itemId": "mover",
                    "lanes": [{
                        "property": "x",
                        "keyframes": [
                            { "id": "k0", "frame": 0, "value": -80.0, "easing": "linear" },
                            { "id": "k1", "frame": 1, "value": 80.0, "easing": "linear" }
                        ]
                    }]
                }],
                "scene3d": {
                    "linearShading": true,
                    "sky": { "kind": "solid", "color": [0.0, 0.0, 0.0], "intensity": 1.0 },
                    "motionBlur": { "shutterDegrees": 360.0, "shutterPhase": 0.0, "samples": 16 }
                },
                "transitions": [], "compositions": []
            }
        })
        .to_string(),
    )
    .unwrap();

    let center = render_rgba8_center(&gpu, &proj, &pics, None, 0);
    assert!(
        center[0] > 205,
        "linearShading motion blur must average unclamped HDR highlights (>1.0) without intermediate clamp/sRGB round-trip (expected >205, clamped bug gives ~137, got {center:?})"
    );
}
