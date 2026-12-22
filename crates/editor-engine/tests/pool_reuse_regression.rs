#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::SCHEMA_VERSION;
use editor_core::render_plan::ContentHash;
use editor_engine::api::EngineApi;
use editor_engine::disk_cache::{DiskCache, DiskCacheConfig};
use editor_engine::gltf_loader::procedural_cube;
use editor_engine::render_graph::multicam::{
    MulticamAngleFrame, MulticamGridLayout, MulticamGridSpec, render_multicam_grid_pooled,
};
use editor_engine::render_graph::{RenderGraphDiagnostics, TwoTierNodeCache};
use editor_gpu::compositing::{Compositor, LayerPlacement, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::effects::liquify::{LiquifyFilterMode, LiquifyRenderer};
use editor_gpu::pool::TexturePool;
use editor_gpu::text::TextPainter;
use editor_gpu::working::WorkingFormat;
use editor_types::compose::{MAX_MASKS, MaskCoverage, MaskSet, MaskShape};
use editor_types::text::{TextDraw, TextPaint, TextShape};
use std::collections::HashMap;
use std::path::PathBuf;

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
        wgpu::TextureFormat::Rgba32Float => 16u32,
        other => panic!("unsupported readback format {other:?}"),
    };
    let row_bytes = (w * bpp) as usize;
    let padded = row_bytes.div_ceil(256) * 256;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pool reuse readback"),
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
            match bpp {
                4 => {
                    let src = y * padded + x * 4;
                    rgba[dst..dst + 4].copy_from_slice(&mapped[src..src + 4]);
                }
                8 => {
                    let src = y * padded + x * 8;
                    for c in 0..4 {
                        let bits =
                            u16::from_le_bytes([mapped[src + c * 2], mapped[src + c * 2 + 1]]);
                        rgba[dst + c] = (f16_to_f32(bits).clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                }
                _ => {
                    let src = y * padded + x * 16;
                    for c in 0..4 {
                        let bits = u32::from_le_bytes([
                            mapped[src + c * 4],
                            mapped[src + c * 4 + 1],
                            mapped[src + c * 4 + 2],
                            mapped[src + c * 4 + 3],
                        ]);
                        rgba[dst + c] =
                            (f32::from_bits(bits).clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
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

fn solid_rect_paint(w: f32, h: f32, rgba: [f32; 4]) -> TextPaint {
    TextPaint {
        draws: vec![TextDraw {
            shape: TextShape::Rect {
                rect: [0.0, 0.0, w, h],
                radius: 0.0,
            },
            color: rgba,
            shadow: None,
        }],
    }
}

fn full_placement(w: u32, h: u32) -> LayerPlacement {
    LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, w as f32, h as f32],
        viewport: [0.0, 0.0, w as f32, h as f32],
        opacity: 1.0,
        blend_mode: 0,
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks: MaskSet::default(),
    }
}

/// Builds a spec-compliant GLB 2.0 binary with a single embedded solid-color RGBA PNG baseColorTexture.
fn build_textured_cube_glb(half: f32, rgba: [u8; 4], tex_size: (u32, u32)) -> Vec<u8> {
    let (vertices, indices) = procedural_cube(half);

    // Encode solid RGBA PNG in memory.
    let mut png_bytes = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png_bytes, tex_size.0, tex_size.1);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("png header");
        let pixels: Vec<u8> = (0..(tex_size.0 * tex_size.1)).flat_map(|_| rgba).collect();
        writer.write_image_data(&pixels).expect("png pixels");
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
    let mut json_bytes = json.into_bytes();
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }
    let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total_len);
    glb.extend_from_slice(&0x4654_6C67u32.to_le_bytes());
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total_len as u32).to_le_bytes());
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    glb.extend_from_slice(&json_bytes);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    glb.extend_from_slice(&bin);
    glb
}

#[test]
fn text_painter_cache_eviction_does_not_overwrite_unsubmitted_encoder_read() {
    // Direct minimal proof of the exact `colour-leak.json` bug at Rgba16Float (8 bytes/px):
    // 1. Paint 10 distinct 960x540 pictures (~41.5 MiB). Encode picture #0 (dark charcoal) into
    //    `main_encoder`, then drop caller references to all 10 pictures (refcount=1 in TextPainter.cache).
    // 2. Paint one large 2048x1600 picture (~26.2 MiB): total ~67.7 MiB > 64 MiB MAX_CACHE_BYTES,
    //    evicting picture #0 from TextPainter.cache while `main_encoder` is still UNSUBMITTED.
    // 3. Paint a bright blue 960x540 picture (same TextureKey as picture #0): if picture #0's
    //    pooled texture was returned to `TextPainter::pool`, this call pops it and submits a GPU
    //    write of bright blue BEFORE `main_encoder` submits -> `target` reads bright blue instead of dark charcoal!
    let gpu = Gpu::new(true).expect("GPU");
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let mut painter = TextPainter::new(&gpu.device, format);

    let (w, h) = (960u32, 540u32);
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("text-painter-eviction-target"),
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

    let mut main_encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let bg = painter
            .paint(
                &gpu.device,
                &gpu.queue,
                &solid_rect_paint(w as f32, h as f32, [0.11, 0.11, 0.10, 1.0]),
                (w, h),
            )
            .expect("paint bg");
        compositor.encode_picture(
            &gpu.device,
            &mut main_encoder,
            &target,
            &[(full_placement(w, h), &bg)],
        );
        // Fill TextPainter cache with 9 more distinct 960x540 pictures so total is ~41.5 MiB.
        for i in 1..10u32 {
            let p = solid_rect_paint(w as f32, h as f32, [0.05 * i as f32, 0.1, 0.2, 1.0]);
            let _ = painter
                .paint(&gpu.device, &gpu.queue, &p, (w, h))
                .expect("paint filler");
        }
        // `bg` and fillers drop here while `main_encoder` is still UNSUBMITTED!
    }

    // Large 2048x1600 paint pushes cache over 64 MiB and evicts `bg` (entry 0).
    let _large = painter
        .paint(
            &gpu.device,
            &gpu.queue,
            &solid_rect_paint(2048.0, 1600.0, [0.37, 0.56, 0.75, 1.0]),
            (2048, 1600),
        )
        .expect("paint large");

    // Paint bright blue at exact same (960, 540) dimensions as evicted `bg`.
    let _blue = painter
        .paint(
            &gpu.device,
            &gpu.queue,
            &solid_rect_paint(w as f32, h as f32, [0.37, 0.56, 0.95, 1.0]),
            (w, h),
        )
        .expect("paint blue");

    // Now submit `main_encoder` AFTER the blue paint was submitted.
    gpu.queue.submit([main_encoder.finish()]);
    let rgba = readback_rgba8(&gpu, &target);
    let c = pixel(&rgba, w, w / 2, h / 2);
    assert!(
        c[0] < 45 && c[1] < 45 && c[2] < 45,
        "evicted TextPainter texture was overwritten by later blue paint before main encoder submit: got {c:?}"
    );
}

#[test]
fn engine_api_nested_comp_with_3d_glass_layers_does_not_leak_colour() {
    // End-to-end EngineApi reproduction of `colour-leak.json` (three 3D layers + one nested composition):
    // `term` (880x430 nested comp with dark charcoal `#1c1c19` bg + 6 other items) is drawn first,
    // then `audio-glass` (1680x1050) evicts `bg` from TextPainter cache, then `term-glass` (880x430,
    // bright blue `#5f8fc0`, opacity 0.075) paints into the same dimensions before EngineApi submits.
    let gpu = Gpu::new(true).expect("GPU");
    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 640, "height": 360, "fps": 60, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [
                    {{"id": "t-term-glass", "name": "term-glass", "kind": "video", "order": 0, "visible": true}},
                    {{"id": "t-audio-glass", "name": "audio-glass", "kind": "video", "order": 1, "visible": true}},
                    {{"id": "t-term", "name": "term", "kind": "video", "order": 2, "visible": true}}
                ],
                "items": [
                    {{
                        "id": "term", "trackId": "t-term", "from": 0, "durationInFrames": 300,
                        "type": "composition", "compositionId": "terminal",
                        "compositionWidth": 880, "compositionHeight": 430,
                        "sourceStart": 0, "speed": 1, "sourceFps": 60, "sourceDuration": 300,
                        "transform": {{"x": 0, "y": 0, "width": 880, "height": 430, "rotation": 0, "opacity": 1}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 500]}}
                    }},
                    {{
                        "id": "audio-glass", "trackId": "t-audio-glass", "from": 0, "durationInFrames": 300,
                        "type": "shape", "shapeType": "rectangle", "fillColor": "#5f8fc0",
                        "transform": {{"x": 0, "y": 0, "width": 1680, "height": 1050, "rotation": 0, "opacity": 0.075}},
                        "transform3d": {{"is3d": true, "position": [3000, 0, 500]}}
                    }},
                    {{
                        "id": "term-glass", "trackId": "t-term-glass", "from": 0, "durationInFrames": 300,
                        "type": "shape", "shapeType": "rectangle", "fillColor": "#5f8fc0",
                        "transform": {{"x": 0, "y": 0, "width": 880, "height": 430, "rotation": 0, "opacity": 0.075}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 498]}}
                    }}
                ],
                "transitions": [],
                "keyframes": [],
                "compositions": [{{
                    "id": "terminal", "name": "terminal", "fps": 60, "width": 880, "height": 430, "durationInFrames": 300,
                    "tracks": [
                        {{"id": "c6", "name": "c6", "kind": "video", "order": 0, "visible": true}},
                        {{"id": "c5", "name": "c5", "kind": "video", "order": 1, "visible": true}},
                        {{"id": "c4", "name": "c4", "kind": "video", "order": 2, "visible": true}},
                        {{"id": "c3", "name": "c3", "kind": "video", "order": 3, "visible": true}},
                        {{"id": "c2", "name": "c2", "kind": "video", "order": 4, "visible": true}},
                        {{"id": "c1", "name": "c1", "kind": "video", "order": 5, "visible": true}},
                        {{"id": "c0", "name": "c0", "kind": "video", "order": 6, "visible": true}}
                    ],
                    "items": [
                        {{"id": "bg", "trackId": "c0", "from": 0, "durationInFrames": 300, "type": "shape", "shapeType": "rectangle", "fillColor": "#1c1c19", "transform": {{"x": 0, "y": 0, "width": 880, "height": 430, "rotation": 0, "opacity": 1}}}},
                        {{"id": "bar", "trackId": "c1", "from": 0, "durationInFrames": 300, "type": "shape", "shapeType": "rectangle", "fillColor": "#26261f", "transform": {{"x": 0, "y": -189, "width": 880, "height": 52, "rotation": 0, "opacity": 1}}}},
                        {{"id": "d1", "trackId": "c2", "from": 0, "durationInFrames": 300, "type": "shape", "shapeType": "rectangle", "fillColor": "#f6f3e7", "transform": {{"x": -380, "y": -188, "width": 20, "height": 20, "rotation": 0, "opacity": 1}}}},
                        {{"id": "d2", "trackId": "c3", "from": 0, "durationInFrames": 300, "type": "shape", "shapeType": "rectangle", "fillColor": "#8d8b80", "transform": {{"x": -340, "y": -188, "width": 20, "height": 20, "rotation": 0, "opacity": 1}}}},
                        {{"id": "d3", "trackId": "c4", "from": 0, "durationInFrames": 300, "type": "shape", "shapeType": "rectangle", "fillColor": "#ffb28e", "transform": {{"x": -300, "y": -188, "width": 20, "height": 20, "rotation": 0, "opacity": 1}}}},
                        {{"id": "d4", "trackId": "c5", "from": 0, "durationInFrames": 300, "type": "shape", "shapeType": "rectangle", "fillColor": "#e0d8c0", "transform": {{"x": -260, "y": -188, "width": 20, "height": 20, "rotation": 0, "opacity": 1}}}},
                        {{"id": "d5", "trackId": "c6", "from": 0, "durationInFrames": 300, "type": "shape", "shapeType": "rectangle", "fillColor": "#d0c8b0", "transform": {{"x": -220, "y": -188, "width": 20, "height": 20, "rotation": 0, "opacity": 1}}}}
                    ],
                    "transitions": [],
                    "keyframes": []
                }}]
            }}
        }}"##
    );
    let api = EngineApi::open(&json, HashMap::new()).expect("open colour-leak synthetic");
    let (w, h, rgba) = api.render_frame_rgba(&gpu, 280, false).expect("render 280");
    // Center of `term` should be `#1c1c19` (~28,28,25) with 7.5% `#5f8fc0` glass tint (~33,37,38).
    // With the bug, `bg` gets overwritten with `#5f8fc0` -> B jumps to ~192!
    let c = pixel(&rgba, w, w / 2, h / 2);
    assert!(
        c[2] < 65 && c[0] < 55 && c[1] < 60,
        "term layer leaked blue colour from term-glass via evicted TextPainter texture: got {c:?}"
    );
}

#[test]
fn text_painter_mask_eviction_does_not_overwrite_unsubmitted_mask() {
    let gpu = Gpu::new(true).expect("GPU");
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let mut painter = TextPainter::new(&gpu.device, format);

    let (w, h) = (1024u32, 1024u32);
    let white = {
        let px: Vec<u8> = (0..(w * h)).flat_map(|_| [255u8, 255, 255, 255]).collect();
        Picture::upload(&gpu.device, &gpu.queue, &px, (w, h))
    };
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("mask-eviction-target"),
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

    let make_outline_mask = |x0: f32, x1: f32| -> MaskSet {
        let mut masks = [MaskShape::default(); MAX_MASKS];
        masks[0] = MaskShape {
            coverage: MaskCoverage::Outline,
            rect: [x0, 0.0, x1, h as f32],
            outline: [0, 4],
            invert: false,
            opacity: 1.0,
            feather: 0.0,
            mode: editor_types::layer::MaskBooleanMode::Add,
            expansion: 0.0,
        };
        MaskSet {
            count: 1,
            segments: vec![
                [x0, 0.0, x1, 0.0],
                [x1, 0.0, x1, h as f32],
                [x1, h as f32, x0, h as f32],
                [x0, h as f32, x0, 0.0],
            ],
            masks,
        }
    };

    let mask_left = make_outline_mask(0.0, 512.0);
    let mask_right = make_outline_mask(512.0, 1024.0);

    let mut main_encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let m0 = painter
            .rasterize_masks(&gpu.device, &gpu.queue, &mask_left, (w, h))
            .expect("mask_left")
            .expect("rasterized");
        let mut placement = full_placement(w, h);
        placement.masks = mask_left.clone();
        compositor.encode_placed(
            &gpu.device,
            &mut main_encoder,
            &target,
            (&placement, &white, Some(&m0)),
        );
        // Drop `m0` while `main_encoder` is unsubmitted.
    }

    // Evict `m0` (4 MiB) by inserting > 64 MiB of text pictures (each 2048x1600 @ 8 bpp = 26.2 MiB).
    for i in 0..3u32 {
        let _ = painter
            .paint(
                &gpu.device,
                &gpu.queue,
                &solid_rect_paint(2048.0, 1600.0, [0.1 * (i + 1) as f32, 0.2, 0.3, 1.0]),
                (2048, 1600),
            )
            .expect("evict mask");
    }

    // Now rasterize `mask_right` at the exact same (1024, 1024) R16Float key.
    let _m1 = painter
        .rasterize_masks(&gpu.device, &gpu.queue, &mask_right, (w, h))
        .expect("mask_right")
        .expect("rasterized");

    gpu.queue.submit([main_encoder.finish()]);
    let rgba = readback_rgba8(&gpu, &target);
    let left_px = pixel(&rgba, w, 256, 512);
    let right_px = pixel(&rgba, w, 768, 512);
    assert!(
        left_px[0] > 200 && right_px[0] < 20,
        "evicted mask texture was overwritten by mask_right before submit: left={left_px:?}, right={right_px:?}"
    );
}

#[test]
fn two_3d_bins_with_same_size_gltf_textures_do_not_alias() {
    let gpu = Gpu::new(true).expect("GPU");
    let pid = std::process::id();
    let red_path: PathBuf = std::env::temp_dir().join(format!("ve_gltf_red_{pid}.glb"));
    let blue_path: PathBuf = std::env::temp_dir().join(format!("ve_gltf_blue_{pid}.glb"));
    std::fs::write(
        &red_path,
        build_textured_cube_glb(45.0, [240, 20, 20, 255], (16, 16)),
    )
    .expect("write red glb");
    std::fs::write(
        &blue_path,
        build_textured_cube_glb(45.0, [20, 40, 240, 255], (16, 16)),
    )
    .expect("write blue glb");

    // Two 3D bins separated by a tiny 2D splitter: bin 0 draws the RED textured cube on the left,
    // bin 1 draws the BLUE textured cube on the right. Both embedded PNGs are 16x16 Rgba8Unorm.
    // If `render_3d_bin` uploads glTF textures with `queue.write_texture` into `renderer.pool()`
    // and drops them at bin end before the frame encoder submits, bin 1 overwrites bin 0's texture
    // and the left cube renders BLUE!
    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 320, "height": 180, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [
                    {{"id": "t2", "name": "Bin2", "kind": "video", "order": 0, "visible": true}},
                    {{"id": "t1", "name": "Split2D", "kind": "video", "order": 1, "visible": true}},
                    {{"id": "t0", "name": "Bin1", "kind": "video", "order": 2, "visible": true}}
                ],
                "items": [
                    {{
                        "id": "cube_red", "type": "gltf", "mediaId": "m_red", "trackId": "t0",
                        "from": 0, "durationInFrames": 30, "scale": 1.0, "iblIntensity": 0.2,
                        "castsShadows": false, "receivesShadows": false,
                        "transform3d": {{"is3d": true, "position": [-70, 0, 0]}}
                    }},
                    {{
                        "id": "split", "type": "shape", "shapeType": "rectangle", "fillColor": "#111111",
                        "trackId": "t1", "from": 0, "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 84, "width": 10, "height": 10, "rotation": 0, "opacity": 1}}
                    }},
                    {{
                        "id": "cube_blue", "type": "gltf", "mediaId": "m_blue", "trackId": "t2",
                        "from": 0, "durationInFrames": 30, "scale": 1.0, "iblIntensity": 0.2,
                        "castsShadows": false, "receivesShadows": false,
                        "transform3d": {{"is3d": true, "position": [70, 0, 0]}}
                    }}
                ],
                "lights": [
                    {{
                        "id": "amb", "name": "Ambient", "trackId": "t2", "from": 0, "durationInFrames": 30,
                        "kind": "ambient", "color": [1, 1, 1], "intensity": 1.5, "castsShadows": false
                    }}
                ],
                "transitions": [],
                "keyframes": []
            }}
        }}"##
    );

    let mut media = HashMap::new();
    media.insert("m_red".into(), red_path.clone());
    media.insert("m_blue".into(), blue_path.clone());
    let api = EngineApi::open(&json, media).expect("open 2-bin gltf");
    let (w, h, rgba) = api.render_frame_rgba(&gpu, 0, false).expect("render");
    let _ = std::fs::remove_file(&red_path);
    let _ = std::fs::remove_file(&blue_path);

    let left_px = pixel(&rgba, w, w / 2 - 70, h / 2);
    let right_px = pixel(&rgba, w, w / 2 + 70, h / 2);
    assert!(
        left_px[0] > 140 && left_px[2] < 60,
        "bin 0 glTF cube aliased bin 1 texture (expected RED, got {left_px:?})"
    );
    assert!(
        right_px[2] > 140 && right_px[0] < 60,
        "bin 1 glTF cube expected BLUE, got {right_px:?}"
    );
}

#[test]
fn multicam_two_draws_in_one_encoder_do_not_alias_swatch_colors() {
    let gpu = Gpu::new(true).expect("GPU");
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);

    let solid = |c: [u8; 4]| {
        let px: Vec<u8> = (0..(16 * 16)).flat_map(|_| c).collect();
        Picture::upload(&gpu.device, &gpu.queue, &px, (16, 16))
    };
    let p0 = solid([40, 40, 40, 255]);
    let frames = [MulticamAngleFrame {
        angle_index: 0,
        picture: &p0,
        source_size: (16, 16),
    }];

    let mut spec_red = MulticamGridSpec::new(MulticamGridLayout::Grid2x2, (160, 90), 0);
    spec_red.gutter_px = 4.0;
    spec_red.border_px = 6.0;
    spec_red.active_border_color = [255, 0, 0];

    let mut spec_green = spec_red.clone();
    spec_green.active_border_color = [0, 255, 0];

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let (target_a, cells_a) = render_multicam_grid_pooled(
        &gpu.device,
        &gpu.queue,
        &mut enc,
        &compositor,
        format,
        &spec_red,
        &frames,
    );
    let (target_b, cells_b) = render_multicam_grid_pooled(
        &gpu.device,
        &gpu.queue,
        &mut enc,
        &compositor,
        format,
        &spec_green,
        &frames,
    );
    gpu.queue.submit([enc.finish()]);

    let rgba_a = readback_rgba8(&gpu, target_a.texture());
    let rgba_b = readback_rgba8(&gpu, target_b.texture());
    let bx = (cells_a[0].outer_rect[0] + 2.0) as u32;
    let by = (cells_a[0].outer_rect[1] + 2.0) as u32;
    let pa = pixel(&rgba_a, 160, bx, by);
    let bx2 = (cells_b[0].outer_rect[0] + 2.0) as u32;
    let by2 = (cells_b[0].outer_rect[1] + 2.0) as u32;
    let pb = pixel(&rgba_b, 160, bx2, by2);

    assert!(
        pa[0] > 200 && pa[1] < 40,
        "first multicam grid tally border was overwritten by second grid: got {pa:?}"
    );
    assert!(
        pb[1] > 200 && pb[0] < 40,
        "second multicam grid tally border expected green, got {pb:?}"
    );
}

#[test]
fn liquify_upload_field_dropped_before_submit_does_not_alias_second_upload() {
    let gpu = Gpu::new(true).expect("GPU");
    let format = wgpu::TextureFormat::Rgba16Float;
    let renderer = LiquifyRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        TexturePool::default(),
    );

    let (w, h) = (16u32, 16u32);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for _y in 0..h {
        for x in 0..w {
            if x < w / 2 {
                px.extend_from_slice(&[240u8, 10, 10, 255]);
            } else {
                px.extend_from_slice(&[10u8, 240, 10, 255]);
            }
        }
    }
    let src = Picture::upload(&gpu.device, &gpu.queue, &px, (w, h));
    let shift_left = vec![[-0.35_f32, 0.0_f32]; 16];
    let shift_right = vec![[0.35_f32, 0.0_f32]; 16];

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let out_a = {
        let field_a = renderer
            .upload_field(&gpu.device, &gpu.queue, 4, 4, &shift_left)
            .expect("upload A");
        renderer.render_with_field_texture(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &src,
            &field_a,
            (w, h),
            1.0,
            LiquifyFilterMode::Bilinear,
        )
        // `field_a` drops here while `enc` is unsubmitted!
    };
    let out_b = {
        let field_b = renderer
            .upload_field(&gpu.device, &gpu.queue, 4, 4, &shift_right)
            .expect("upload B");
        renderer.render_with_field_texture(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &src,
            &field_b,
            (w, h),
            1.0,
            LiquifyFilterMode::Bilinear,
        )
    };
    gpu.queue.submit([enc.finish()]);

    let rgba_a = readback_rgba8(&gpu, out_a.texture());
    let rgba_b = readback_rgba8(&gpu, out_b.texture());
    let ca = pixel(&rgba_a, w, w / 2, h / 2);
    let cb = pixel(&rgba_b, w, w / 2, h / 2);
    assert!(
        ca[0] > 180 && ca[1] < 50,
        "liquify upload_field A aliased with B before submit: got {ca:?}"
    );
    assert!(
        cb[1] > 180 && cb[0] < 50,
        "liquify upload_field B expected green, got {cb:?}"
    );
}

#[test]
fn two_tier_node_cache_ssd_hits_in_one_encoder_do_not_alias() {
    let gpu = Gpu::new(true).expect("GPU");
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let (w, h) = (32u32, 32u32);

    let dir = std::env::temp_dir().join(format!("ve_ssd_alias_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut disk = DiskCache::open(DiskCacheConfig::with_dir(&dir, 4 * 1024 * 1024)).expect("disk");
    let hash_red = ContentHash([1u8; 32]);
    let hash_blue = ContentHash([2u8; 32]);
    let red_bytes: Vec<u8> = (0..(w * h)).flat_map(|_| [240u8, 20, 20, 255]).collect();
    let blue_bytes: Vec<u8> = (0..(w * h)).flat_map(|_| [20u8, 40, 240, 255]).collect();
    disk.put(hash_red, w, h, format, &red_bytes)
        .expect("put red");
    disk.put(hash_blue, w, h, format, &blue_bytes)
        .expect("put blue");

    // VRAM budget 0: SSD-hit Pictures drop back into `compositor.pool()` as soon as caller drops them.
    let cache = TwoTierNodeCache::with_disk(0, disk);
    let make_target = |label| {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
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
        })
    };
    let target_a = make_target("ssd-alias-a");
    let target_b = make_target("ssd-alias-b");
    let mut diag = RenderGraphDiagnostics::default();
    let mut enc = gpu.device.create_command_encoder(&Default::default());

    {
        let pic_red = cache
            .lookup(
                &gpu.device,
                &mut enc,
                compositor.pool(),
                hash_red,
                format,
                &mut diag,
            )
            .expect("ssd hit red");
        compositor.encode_picture(
            &gpu.device,
            &mut enc,
            &target_a,
            &[(full_placement(w, h), &pic_red)],
        );
        // `pic_red` drops here while `enc` is unsubmitted!
    }
    {
        let pic_blue = cache
            .lookup(
                &gpu.device,
                &mut enc,
                compositor.pool(),
                hash_blue,
                format,
                &mut diag,
            )
            .expect("ssd hit blue");
        compositor.encode_picture(
            &gpu.device,
            &mut enc,
            &target_b,
            &[(full_placement(w, h), &pic_blue)],
        );
    }

    gpu.queue.submit([enc.finish()]);
    let _ = std::fs::remove_dir_all(&dir);

    let rgba_a = readback_rgba8(&gpu, &target_a);
    let rgba_b = readback_rgba8(&gpu, &target_b);
    let pa = pixel(&rgba_a, w, w / 2, h / 2);
    let pb = pixel(&rgba_b, w, w / 2, h / 2);
    assert!(
        pa[0] > 200 && pa[2] < 50,
        "first SSD cache hit was overwritten by second SSD hit before submit: got {pa:?}"
    );
    assert!(
        pb[2] > 200 && pb[0] < 50,
        "second SSD cache hit expected blue, got {pb:?}"
    );
}

#[test]
fn text_painter_recycles_outputs_after_submit_without_pre_submit_overwrite() {
    let gpu = Gpu::new(true).expect("GPU");
    let format = wgpu::TextureFormat::Rgba16Float;
    let mut painter = TextPainter::new(&gpu.device, format);
    let (w, h) = (960u32, 540u32);

    // Frame 0: paint 20 distinct 960x540 rects (~82.9 MiB > 64 MiB cache cap, which holds 16),
    // evicting 4 earlier entries while still before `after_submit()`. Dropped outputs stay quarantined.
    for i in 0..20u32 {
        let _ = painter
            .paint(
                &gpu.device,
                &gpu.queue,
                &solid_rect_paint(w as f32, h as f32, [0.04 * i as f32, 0.2, 0.4, 1.0]),
                (w, h),
            )
            .expect("frame 0 paint");
    }
    assert_eq!(
        painter.output_pool().reused(),
        0,
        "dropped outputs must never be reused before caller submits and calls after_submit()"
    );
    assert!(painter.output_pool().waiting() > 0);

    // Caller finishes frame 0 submit -> quarantined outputs move to the reusable free list.
    painter.after_submit();
    let made_before_f1 = painter.output_pool().made();

    // Frame 1: paint new distinct 960x540 rects -> must recycle from output_pool without new allocs.
    for i in 20..24u32 {
        let _ = painter
            .paint(
                &gpu.device,
                &gpu.queue,
                &solid_rect_paint(w as f32, h as f32, [0.03 * i as f32, 0.6, 0.1, 1.0]),
                (w, h),
            )
            .expect("frame 1 paint");
    }
    assert!(
        painter.output_pool().reused() >= 4,
        "expected >= 4 recycled output textures after after_submit(), got reused={}",
        painter.output_pool().reused()
    );
    assert_eq!(
        painter.output_pool().made(),
        made_before_f1,
        "recycling after submit should avoid fresh GPU texture allocations"
    );
}
