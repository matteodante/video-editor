//! Shared GPU, presenter, and 3D scene rendering helpers for `editor-engine` integration tests.
#![allow(dead_code, unused_imports)]

use editor_core::project::Project;
use editor_engine::color_kit::OutputTarget;
use editor_engine::gltf_loader::procedural_cube;
use editor_engine::kits::Texts;
use editor_engine::render_graph::{
    Scene3dAssetCache, Scene3dViewOptions, execute_scene_3d_with_cache,
};
use editor_engine::scene::{FrameDrawer, place};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::scene3d::Scene3dRenderer;
pub use editor_gpu::test_support::{
    ReadbackDelivery, ReadbackPresenter, SlotPresenter, f16_bytes_to_f32, f16_to_f32, f32_to_f16,
    identity_placement, make_render_target, make_texture, readback_bytes, readback_picture_f32,
    readback_picture_rgba8, readback_rgba_f32, readback_rgba8, solid_picture, upload_float_picture,
    upload_float_texture, upload_pooled_float_picture, upload_unmipped_rgba8,
};
use editor_gpu::working::WorkingFormat;
use std::collections::HashMap;
use std::path::PathBuf;

/// Renders one frame of a 3D `project` into `Rgba16Float` and reads back linear/sRGB `f32` RGBA pixels.
pub fn render_scene3d_f32(
    gpu: &Gpu,
    project: &Project,
    media: &HashMap<String, (Picture, (u32, u32))>,
    frame: i64,
    omit_guide_layers: bool,
    with_text: bool,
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
    let texts = with_text.then(|| Texts::new(&gpu.device, format));
    let text_kit = texts.as_ref().map(|t| t.kit(&gpu.queue));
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
        text: text_kit.as_ref(),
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
    let target = make_render_target(&gpu.device, "scene3d test target", size, format);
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
    .expect("execute_scene_3d_with_cache");
    let resolved = drawer.resolve(&placed).expect("resolve 3d frame");
    drawer
        .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
        .expect("composite 3d frame");
    gpu.queue.submit([enc.finish()]);
    let px = readback_rgba_f32(gpu, &target);
    drop(resolved);
    drop(placed);
    cache.clear();
    assert_eq!(compositor.pool().live_bytes(), 0, "pool leak");
    px
}

/// Renders one or more frames of a 3D `project` into `Rgba16Float`, returning `(frames_rgba8, pool_live_bytes)`.
#[allow(clippy::too_many_arguments)]
pub fn render_scene3d_frames_rgba8(
    gpu: &Gpu,
    project: &Project,
    media: &HashMap<String, (Picture, (u32, u32))>,
    media_paths: Option<&HashMap<String, PathBuf>>,
    frames: &[i64],
    options: Scene3dViewOptions,
    with_text: bool,
) -> (Vec<Vec<u8>>, u64) {
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let mut cache = Scene3dAssetCache::default();
    let texts = with_text.then(|| Texts::new(&gpu.device, format));
    let text_kit = texts.as_ref().map(|t| t.kit(&gpu.queue));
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
        text: text_kit.as_ref(),
        lottie: None,
        transitions: None,
        effects: None,
        pin: None,
        video: None,
        media_paths,
        node_cache: None,
        color: None,
        svg_cache: None,
    };
    let target = make_render_target(&gpu.device, "scene3d test rgba8 target", size, format);
    let mut out = Vec::with_capacity(frames.len());
    for &frame in frames {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (placed, _) = execute_scene_3d_with_cache(
            &drawer, &renderer, &mut cache, &mut enc, frame, size, false, options,
        )
        .expect("execute_scene_3d_with_cache");
        let resolved = drawer.resolve(&placed).expect("resolve 3d frame");
        drawer
            .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
            .expect("composite 3d frame");
        gpu.queue.submit([enc.finish()]);
        out.push(readback_rgba8(gpu, &target));
    }
    drop(cache);
    let live = compositor.pool().live_bytes();
    (out, live)
}

/// Maximum per-channel absolute difference across two `f32` RGBA pixel buffers.
pub fn max_abs_diff_f32(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter()
        .zip(b.iter())
        .flat_map(|(pa, pb)| (0..4).map(move |c| (pa[c] - pb[c]).abs()))
        .fold(0.0f32, f32::max)
}

/// Rec.709 luminance of an 8-bit RGBA pixel.
pub fn luma_rgba8(px: [u8; 4]) -> f64 {
    0.2126 * f64::from(px[0]) + 0.7152 * f64::from(px[1]) + 0.0722 * f64::from(px[2])
}

/// Builds a spec-compliant GLB 2.0 binary cube with an embedded solid-color RGBA PNG baseColorTexture.
pub fn build_solid_cube_glb(
    half: f32,
    rgba: [u8; 4],
    (tw, th): (u32, u32),
    extra_pad_bytes: usize,
) -> Vec<u8> {
    let (vertices, indices) = procedural_cube(half);
    let mut png_bytes = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png_bytes, tw, th);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("png header");
        let px: Vec<u8> = (0..(tw * th)).flat_map(|_| rgba).collect();
        writer.write_image_data(&px).expect("png data");
    }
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
    let png_off = bin.len();
    bin.extend_from_slice(&png_bytes);
    let png_len = bin.len() - png_off;
    bin.resize(bin.len() + extra_pad_bytes, 0);
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2}},"indices":3,"material":0}}]}}],"images":[{{"bufferView":4,"mimeType":"image/png"}}],"textures":[{{"source":0}}],"materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[1,1,1,1],"baseColorTexture":{{"index":0}},"metallicFactor":0.0,"roughnessFactor":0.9}}}}],"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":{},"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":{},"type":"VEC3","min":[{},{},{}],"max":[{},{},{}]}},{{"bufferView":1,"componentType":5126,"count":{},"type":"VEC3"}},{{"bufferView":2,"componentType":5126,"count":{},"type":"VEC2"}},{{"bufferView":3,"componentType":5125,"count":{},"type":"SCALAR"}}]}}"#,
        bin.len(),
        pos_off,
        pos_len,
        norm_off,
        norm_len,
        uv_off,
        uv_len,
        idx_off,
        idx_len,
        png_off,
        png_len,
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
