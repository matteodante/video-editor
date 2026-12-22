//! GPU 2D displacement-field Liquify brush warp renderer.
//!
//! Uploads a baked `(du, dv)` displacement grid into a pooled `Rg32Float` texture and warps
//! the source picture with smooth bilinear or Catmull-Rom bicubic sampling and clean edge clamp.
//! Zero unpooled texture allocations; supports `Rgba16Float` and `Rgba32Float` targets.

use crate::compositing::Picture;
use crate::pool::{PooledTexture, TexturePool};
use crate::working::{self, WorkingFormat};
use wgpu::util::DeviceExt;

pub const LIQUIFY_WGSL: &str = include_str!("wgsl/liquify.wgsl");
pub const LIQUIFY_UNIFORM_BYTES: u64 = 32;

/// Filter mode for Liquify source resampling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LiquifyFilterMode {
    #[default]
    Bilinear,
    Bicubic,
}

/// GPU-ready Liquify displacement field upload payload.
pub struct LiquifyGpuField<'a> {
    pub width: u32,
    pub height: u32,
    pub offsets: &'a [[f32; 2]],
    pub distortion_scale: f32,
    pub filter: LiquifyFilterMode,
}

pub struct LiquifyRenderer {
    format: wgpu::TextureFormat,
    pool: TexturePool,
    /// Non-recycling pool for `upload_field()` textures populated via `queue.write_texture`:
    /// dropping a field handle before the caller submits its command encoder must never hand
    /// that texture back to a subsequent `upload_field()` call on the same frame.
    upload_pool: TexturePool,
    bgl: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

impl LiquifyRenderer {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
        pool: TexturePool,
    ) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("liquify-shader"),
            source: wgpu::ShaderSource::Wgsl(working::shader_source(working, LIQUIFY_WGSL)),
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("liquify-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(LIQUIFY_UNIFORM_BYTES),
                    },
                    count: None,
                },
            ],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("liquify-layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("liquify-pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_liquify"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        Self {
            format,
            pool,
            upload_pool: TexturePool::with_limits(0, 0),
            bgl,
            pipeline,
        }
    }

    /// Uploads a baked Liquify displacement field into an owned `Rg32Float` texture for reuse across frames.
    pub fn upload_field(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        offsets: &[[f32; 2]],
    ) -> Result<PooledTexture, String> {
        let gw = width.max(1);
        let gh = height.max(1);
        let expected = (gw as usize) * (gh as usize);
        if offsets.len() < expected {
            return Err(format!(
                "liquify field too small: got {}, expected {expected}",
                offsets.len()
            ));
        }

        let disp_tex = self.upload_pool.take(
            device,
            "liquify-displacement",
            (gw, gh),
            wgpu::TextureFormat::Rg32Float,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );

        let mut raw = Vec::with_capacity(expected * 8);
        for o in offsets.iter().take(expected) {
            let x = if o[0].is_finite() { o[0] } else { 0.0 };
            let y = if o[1].is_finite() { o[1] } else { 0.0 };
            raw.extend_from_slice(&x.to_le_bytes());
            raw.extend_from_slice(&y.to_le_bytes());
        }
        queue.write_texture(
            disp_tex.texture().as_image_copy(),
            &raw,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(gw * 8),
                rows_per_image: Some(gh),
            },
            disp_tex.texture().size(),
        );
        Ok(disp_tex)
    }

    /// Runs the GPU Liquify warp pass using a pre-uploaded `Rg32Float` displacement texture.
    #[allow(clippy::too_many_arguments)]
    pub fn render_with_field_texture(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        displacement: &PooledTexture,
        output_size: (u32, u32),
        distortion_scale: f32,
        filter: LiquifyFilterMode,
    ) -> PooledTexture {
        let w = output_size.0.max(1);
        let h = output_size.1.max(1);
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let out_tex = self
            .pool
            .take(device, "liquify-out", (w, h), self.format, usage);

        let scale = if distortion_scale.is_finite() {
            distortion_scale
        } else {
            1.0
        };
        let words: [f32; 8] = [
            scale,
            if filter == LiquifyFilterMode::Bicubic {
                1.0
            } else {
                0.0
            },
            0.0,
            0.0,
            w as f32,
            h as f32,
            displacement.texture().width() as f32,
            displacement.texture().height() as f32,
        ];
        let mut bytes = [0u8; LIQUIFY_UNIFORM_BYTES as usize];
        for (i, word) in words.iter().enumerate() {
            bytes[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        let _ = queue;
        let uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("liquify-uniforms"),
            contents: &bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });

        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("liquify-bg"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source.level(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(displacement.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform_buf.as_entire_binding(),
                },
            ],
        });

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("liquify-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: out_tex.view(),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.draw(0..3, 0..1);

        out_tex
    }

    /// Uploads `field` in command-encoder order and renders the GPU Liquify warp pass into a pooled output texture.
    pub fn render(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        output_size: (u32, u32),
        field: &LiquifyGpuField<'_>,
    ) -> Result<PooledTexture, String> {
        let gw = field.width.max(1);
        let gh = field.height.max(1);
        let expected = (gw as usize).saturating_mul(gh as usize);
        if field.offsets.len() < expected {
            return Err(format!(
                "liquify displacement field needs {expected} offsets ({gw}x{gh}), got {}",
                field.offsets.len()
            ));
        }
        let disp_tex = self.pool.take(
            device,
            "liquify-displacement",
            (gw, gh),
            wgpu::TextureFormat::Rg32Float,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        let unpadded_row = (gw as usize) * 8;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
        let padded_row = unpadded_row.div_ceil(align) * align;
        let mut raw = vec![0u8; padded_row * (gh as usize)];
        for row in 0..(gh as usize) {
            let dst_off = row * padded_row;
            let src_start = row * (gw as usize);
            for col in 0..(gw as usize) {
                let o = field.offsets[src_start + col];
                let x = if o[0].is_finite() { o[0] } else { 0.0 };
                let y = if o[1].is_finite() { o[1] } else { 0.0 };
                let p = dst_off + col * 8;
                raw[p..p + 4].copy_from_slice(&x.to_le_bytes());
                raw[p + 4..p + 8].copy_from_slice(&y.to_le_bytes());
            }
        }
        let staging = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("liquify-displacement-staging"),
            contents: &raw,
            usage: wgpu::BufferUsages::COPY_SRC,
        });
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row as u32),
                    rows_per_image: Some(gh),
                },
            },
            disp_tex.texture().as_image_copy(),
            disp_tex.texture().size(),
        );
        Ok(self.render_with_field_texture(
            device,
            queue,
            encoder,
            source,
            &disp_tex,
            output_size,
            field.distortion_scale,
            field.filter,
        ))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::device::Gpu;
    use crate::working::pictures::{read_picture_rgba32f, upload_rgba32f_picture};

    #[test]
    fn gpu_08_liquify_two_draws_in_one_encoder_do_not_alias() {
        let gpu = Gpu::new(true).expect("GPU");
        let renderer = LiquifyRenderer::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
            TexturePool::default(),
        );
        let (w, h) = (16u32, 16u32);
        let mut pixels = vec![[0.0f32; 4]; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                pixels[(y * w + x) as usize] = if x < w / 2 {
                    [1.0, 0.0, 0.0, 1.0]
                } else {
                    [0.0, 1.0, 0.0, 1.0]
                };
            }
        }
        let (_, src) = upload_rgba32f_picture(&gpu.device, &gpu.queue, w, h, &pixels);
        let shift_left = vec![[-0.35_f32, 0.0_f32]; 16];
        let shift_right = vec![[0.35_f32, 0.0_f32]; 16];
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let out_a = renderer
            .render(
                &gpu.device,
                &gpu.queue,
                &mut enc,
                &src,
                (w, h),
                &LiquifyGpuField {
                    width: 4,
                    height: 4,
                    offsets: &shift_left,
                    distortion_scale: 1.0,
                    filter: LiquifyFilterMode::Bilinear,
                },
            )
            .expect("liquify A");
        let out_b = renderer
            .render(
                &gpu.device,
                &gpu.queue,
                &mut enc,
                &src,
                (w, h),
                &LiquifyGpuField {
                    width: 4,
                    height: 4,
                    offsets: &shift_right,
                    distortion_scale: 1.0,
                    filter: LiquifyFilterMode::Bilinear,
                },
            )
            .expect("liquify B");
        gpu.queue.submit([enc.finish()]);
        let pa = read_picture_rgba32f(&gpu, &Picture::from_pooled(out_a), w, h);
        let pb = read_picture_rgba32f(&gpu, &Picture::from_pooled(out_b), w, h);
        let ca = pa[(h as usize / 2) * (w as usize) + (w as usize / 2)];
        let cb = pb[(h as usize / 2) * (w as usize) + (w as usize / 2)];
        assert!(ca[0] > 0.8, "liquify A aliased with B: {ca:?}");
        assert!(cb[1] > 0.8, "liquify B mismatch: {cb:?}");
    }
}
