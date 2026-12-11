//! GPU 2D displacement-field Liquify brush warp renderer.
//!
//! Uploads a baked `(du, dv)` displacement grid into a pooled `Rg32Float` texture and warps
//! the source picture with smooth bilinear or Catmull-Rom bicubic sampling and clean edge clamp.
//! Zero unpooled texture allocations; supports `Rgba16Float` and `Rgba32Float` targets.

use crate::compositing::Picture;
use crate::pool::{PooledTexture, TexturePool};
use crate::working::{self, WorkingFormat};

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
    bgl: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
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

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("liquify-uniforms"),
            size: LIQUIFY_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            format,
            pool,
            bgl,
            pipeline,
            uniform_buf,
        }
    }

    /// Uploads a baked Liquify displacement field into a pooled `Rg32Float` texture for reuse across frames.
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

        let disp_tex = self.pool.take(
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
        queue.write_buffer(&self.uniform_buf, 0, &bytes);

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
                    resource: self.uniform_buf.as_entire_binding(),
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

    /// Uploads `field` and renders the GPU Liquify warp pass into a pooled output texture.
    pub fn render(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        output_size: (u32, u32),
        field: &LiquifyGpuField<'_>,
    ) -> Result<PooledTexture, String> {
        let disp_tex =
            self.upload_field(device, queue, field.width, field.height, field.offsets)?;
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
