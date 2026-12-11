//! The working format: the precision of every intermediate picture, and the shader variants it selects.
//!
//! A WGSL line that reads differently in `Float32` carries its `Float32` code after a marker:
//! `<code> // float32: <code in Float32>`. `Float16` compiles the source as written, so its shaders are the
//! shaders the engine always had (the markers are comments). `Float32` compiles the source with every marked line
//! replaced, which lifts the colour clamps above 1.0 and switches storage textures to `rgba32float`.

use std::borrow::Cow;

pub use editor_types::WorkingFormat;

pub const FLOAT32_MARKER: &str = "// float32:";

pub fn texture_format(working: WorkingFormat) -> wgpu::TextureFormat {
    match working {
        WorkingFormat::Float16 => wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float32 => wgpu::TextureFormat::Rgba32Float,
    }
}

pub fn shader_source(working: WorkingFormat, source: &str) -> Cow<'_, str> {
    if working == WorkingFormat::Float16 || !source.contains(FLOAT32_MARKER) {
        return Cow::Borrowed(source);
    }
    let lines: Vec<String> = source
        .lines()
        .map(|line| match line.split_once(FLOAT32_MARKER) {
            Some((code, float32)) => {
                let indent = &code[..code.len() - code.trim_start().len()];
                format!("{indent}{}", float32.trim())
            }
            None => line.to_owned(),
        })
        .collect();
    Cow::Owned(lines.join("\n"))
}

/// Whether `device` can keep its working pictures in `working`. The effect chain, the transitions, the vector blur and
/// the scaler sample working pictures through linear filters, which `Rgba32Float` allows only with
/// `FLOAT32_FILTERABLE`. Blending is not needed: the passes that blend fall back to blending in the shader.
pub fn supported(device: &wgpu::Device, working: WorkingFormat) -> bool {
    match working {
        WorkingFormat::Float16 => true,
        WorkingFormat::Float32 => device
            .features()
            .contains(wgpu::Features::FLOAT32_FILTERABLE),
    }
}

/// `requested` when `device` supports it, otherwise `Float16` and the reason.
pub fn resolve(device: &wgpu::Device, requested: WorkingFormat) -> (WorkingFormat, Option<String>) {
    if supported(device, requested) {
        (requested, None)
    } else {
        (
            WorkingFormat::Float16,
            Some(format!(
                "the GPU does not filter 32-bit float textures, so the {} project renders in float16",
                requested.as_str()
            )),
        )
    }
}

/// Whether `device` blends into `format` in fixed function. `Rgba16Float` always blends; `Rgba32Float` only with
/// `FLOAT32_BLENDABLE`.
pub fn blends(device: &wgpu::Device, format: wgpu::TextureFormat) -> bool {
    format != wgpu::TextureFormat::Rgba32Float
        || device
            .features()
            .contains(wgpu::Features::FLOAT32_BLENDABLE)
}

/// Pictures for the float32 tests: uploaded and read back as `Rgba32Float`, without half-float rounding.
#[cfg(test)]
pub(crate) mod pictures {
    use super::WorkingFormat;
    use crate::compositing::{Compositor, LayerPlacement, Picture};
    use crate::device::Gpu;

    pub(crate) fn upload_rgba32f_picture(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        w: u32,
        h: u32,
        pixels: &[[f32; 4]],
    ) -> (wgpu::Texture, Picture) {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test float32 src"),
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
        let raw: Vec<u8> = pixels
            .iter()
            .flat_map(|p| p.iter().flat_map(|v| v.to_le_bytes()))
            .collect();
        queue.write_texture(
            tex.as_image_copy(),
            &raw,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 16),
                rows_per_image: Some(h),
            },
            tex.size(),
        );
        let pic = Picture::from_view(tex.create_view(&Default::default()));
        (tex, pic)
    }

    /// `pic` placed on an `Rgba32Float` canvas by a float32 compositor, read back as stored (no half-float rounding).
    pub(crate) fn read_picture_rgba32f(gpu: &Gpu, pic: &Picture, w: u32, h: u32) -> Vec<[f32; 4]> {
        let format = wgpu::TextureFormat::Rgba32Float;
        let comp = Compositor::new(&gpu.device, format, WorkingFormat::Float32);
        let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test float32 out"),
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
        let placement = LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, w as f32, h as f32],
            viewport: [0.0, 0.0, w as f32, h as f32],
            opacity: 1.0,
            blend_mode: 0,
            rounded: None,
            mip_level: 0,
            feather: [0.0; 4],
            masks: Default::default(),
        };
        let row_bytes = (w as usize) * 16;
        let padded = row_bytes.div_ceil(256) * 256;
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test float32 readback"),
            size: (padded * h as usize) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        comp.encode_picture(&gpu.device, &mut enc, &out_tex, &[(placement, pic)]);
        enc.copy_texture_to_buffer(
            out_tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: Some(h),
                },
            },
            out_tex.size(),
        );
        gpu.queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let mapped = slice.get_mapped_range().unwrap();
        let word = |at: usize| f32::from_le_bytes(mapped[at..at + 4].try_into().unwrap());
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let at = y * padded + x * 16;
                out.push([word(at), word(at + 4), word(at + 8), word(at + 12)]);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float16_compiles_the_source_as_written() {
        let source =
            "let a = clamp(c, vec3f(0.0), vec3f(1.0)); // float32: let a = max(c, vec3f(0.0));\n";
        assert!(matches!(
            shader_source(WorkingFormat::Float16, source),
            Cow::Borrowed(s) if s == source
        ));
    }

    #[test]
    fn float32_replaces_each_marked_line_and_keeps_its_indent() {
        let source = "fn f(c: vec3f) -> vec3f {\r\n    let a = clamp(c, vec3f(0.0), vec3f(1.0)); // float32: let a = max(c, vec3f(0.0));\r\n    return a;\r\n}";
        assert_eq!(
            shader_source(WorkingFormat::Float32, source),
            "fn f(c: vec3f) -> vec3f {\n    let a = max(c, vec3f(0.0));\n    return a;\n}"
        );
        let unmarked = "fn g() {}";
        assert!(matches!(
            shader_source(WorkingFormat::Float32, unmarked),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn every_float32_shader_variant_compiles_on_a_validation_device() {
        use crate::effects::blur::VectorBlur;
        use crate::effects::flow::{FlowDetail, FlowSize, OpticalFlow};
        let gpu = crate::device::Gpu::new(true).expect("the GPU");
        assert!(
            supported(&gpu.device, WorkingFormat::Float32),
            "{} does not filter Rgba32Float",
            gpu.adapter_name
        );
        let canvas = wgpu::TextureFormat::Rgba32Float;
        let float32 = WorkingFormat::Float32;
        let chain = crate::effect_chain::EffectChain::new(&gpu.device, canvas, float32)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(
            crate::effect_chain::EFFECT_SHADERS
                .iter()
                .all(|s| chain.has(s.id))
        );
        crate::transitions::TransitionPainter::new(&gpu.device, canvas, float32)
            .unwrap_or_else(|e| panic!("{e}"));
        crate::compositing::Compositor::new(&gpu.device, canvas, float32);
        crate::color::YuvToLinear::new(&gpu.device, float32);
        crate::input_color::InputColorPass::new(&gpu.device, float32);
        let size = FlowSize {
            width: 64,
            height: 48,
        };
        let flow = OpticalFlow::new(&gpu.device, float32, size, FlowDetail::Normal);
        VectorBlur::new(&gpu.device, float32, size, flow.flow_size);
        let no_blending =
            crate::device::Gpu::without_features(true, wgpu::Features::FLOAT32_BLENDABLE)
                .expect("a device without FLOAT32_BLENDABLE");
        VectorBlur::new(&no_blending.device, float32, size, flow.flow_size);
        VectorBlur::new(
            &no_blending.device,
            WorkingFormat::Float16,
            size,
            flow.flow_size,
        );
        // 2.1.0 renderers compile and initialize cleanly in Float32 without FLOAT32_BLENDABLE.
        let pool = crate::pool::TexturePool::default();
        crate::scene3d::Scene3dRenderer::new(&no_blending.device, canvas, float32, pool.clone());
        crate::effects::particles::ParticleRenderer::new(
            &no_blending.device,
            canvas,
            float32,
            pool.clone(),
        );
        crate::effects::puppet::PuppetRenderer::new(
            &no_blending.device,
            canvas,
            float32,
            pool.clone(),
        );
        crate::effects::mesh_warp::MeshWarpRenderer::new(
            &no_blending.device,
            canvas,
            float32,
            pool.clone(),
        );
        crate::effects::liquify::LiquifyRenderer::new(&no_blending.device, canvas, float32, pool);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the device");
    }

    #[test]
    fn a_float32_canvas_needs_no_float32_blending() {
        use crate::pool::TexturePool;
        use pictures::{read_picture_rgba32f, upload_rgba32f_picture};
        let no_blending =
            crate::device::Gpu::without_features(true, wgpu::Features::FLOAT32_BLENDABLE)
                .expect("a device without FLOAT32_BLENDABLE");
        let device = &no_blending.device;
        assert!(supported(device, WorkingFormat::Float32));
        assert!(!blends(device, wgpu::TextureFormat::Rgba32Float));
        // Every pass a float32 export draws onto its Rgba32Float canvas builds without the feature.
        let canvas = wgpu::TextureFormat::Rgba32Float;
        let float32 = WorkingFormat::Float32;
        crate::effect_chain::EffectChain::new(device, canvas, float32)
            .unwrap_or_else(|e| panic!("{e}"));
        crate::styles::LayerStyler::new(device, canvas, TexturePool::default())
            .unwrap_or_else(|e| panic!("{e}"));
        crate::text::TextPainter::new(device, canvas);
        crate::compositing::pin::PinWarper::with_pool(device, canvas, TexturePool::default());
        crate::transitions::TransitionPainter::new(device, canvas, float32)
            .unwrap_or_else(|e| panic!("{e}"));
        // And its compositor draws a super-white frame there exactly as a device that blends Rgba32Float does.
        let super_white = 4.0 + 1.0 / 1024.0;
        let (w, h) = (16u32, 8u32);
        let pixels: Vec<[f32; 4]> = (0..w * h)
            .map(|i| {
                let v = if i % w < w / 2 { super_white } else { 0.25 };
                [v, v * 0.5, v, 1.0]
            })
            .collect();
        let draw = |gpu: &crate::device::Gpu| {
            let (_tex, pic) = upload_rgba32f_picture(&gpu.device, &gpu.queue, w, h, &pixels);
            read_picture_rgba32f(gpu, &pic, w, h)
        };
        let in_the_shader = draw(&no_blending);
        assert_eq!(
            in_the_shader[0],
            [super_white, super_white * 0.5, super_white, 1.0]
        );
        let gpu = crate::device::Gpu::new(true).expect("the GPU");
        assert_eq!(in_the_shader, draw(&gpu));
    }

    #[test]
    fn float32_falls_back_to_float16_without_float32_filtering() {
        let no_filtering =
            crate::device::Gpu::without_features(true, wgpu::Features::FLOAT32_FILTERABLE)
                .expect("a device without FLOAT32_FILTERABLE");
        let (working, reason) = resolve(&no_filtering.device, WorkingFormat::Float32);
        assert_eq!(working, WorkingFormat::Float16);
        assert!(reason.is_some_and(|r| r.contains("renders in float16")));
        assert_eq!(
            resolve(&no_filtering.device, WorkingFormat::Float16),
            (WorkingFormat::Float16, None)
        );
    }
}
