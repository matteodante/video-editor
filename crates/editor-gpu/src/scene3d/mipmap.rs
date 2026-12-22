//! Hardware mipmap chain generator for 3D scene layers and glTF textures.
//!
//! Allocates pooled multi-mip textures through [`TexturePool::take_mipped`] so every mip level's
//! GPU memory is tracked under the shared pool budget, with zero direct `.create_texture(` calls.
//! Preserves 8-bit `Rgba8Unorm` sources in `Rgba8Unorm` (4x less VRAM than `Rgba32Float`, 2x less
//! than `Rgba16Float`) and float working-space pictures in the renderer's working format.

use crate::compositing::Picture;
use crate::pool::{TexturePool, mip_level_count_for};
use wgpu::util::DeviceExt;

pub const MIP_DOWNSAMPLE_WGSL: &str = include_str!("shaders/mip_downsample.wgsl");
pub const MIP_UNIFORM_BYTES: u64 = 16;

/// Precompiled GPU mipmap generator owned by [`super::Scene3dRenderer`].
pub struct MipGenerator {
    working_format: wgpu::TextureFormat,
    bgl: wgpu::BindGroupLayout,
    rgba8_pipeline: wgpu::RenderPipeline,
    working_pipeline: wgpu::RenderPipeline,
}

impl MipGenerator {
    pub fn new(device: &wgpu::Device, working_format: wgpu::TextureFormat) -> Self {
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene3d mip bgl"),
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
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(16),
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene3d mip layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene3d mip downsample"),
            source: wgpu::ShaderSource::Wgsl(MIP_DOWNSAMPLE_WGSL.into()),
        });
        let build = |label: &str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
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
            })
        };
        let rgba8_pipeline = build("scene3d mip rgba8", wgpu::TextureFormat::Rgba8Unorm);
        let working_pipeline = if working_format == wgpu::TextureFormat::Rgba8Unorm {
            rgba8_pipeline.clone()
        } else {
            build("scene3d mip working", working_format)
        };
        Self {
            working_format,
            bgl,
            rgba8_pipeline,
            working_pipeline,
        }
    }

    /// Target GPU texture format used when generating hardware mips for a source of `src_format`.
    pub fn target_format_for(&self, src_format: wgpu::TextureFormat) -> wgpu::TextureFormat {
        if src_format == wgpu::TextureFormat::Rgba8Unorm {
            wgpu::TextureFormat::Rgba8Unorm
        } else {
            self.working_format
        }
    }

    /// Returns a [`Picture`] with a complete hardware mip chain ready for trilinear/anisotropic
    /// 3D sampling. If `source` already has hardware mips (e.g. a colour-managed still from
    /// [`crate::compositing::Compositor::build_mip_chain`] or an uploaded image) or is `1x1`,
    /// returns `source.clone()` with zero GPU work.
    pub fn generate(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        source: &Picture,
    ) -> Picture {
        let (w, h) = source.dimensions();
        self.generate_levels(device, encoder, pool, source, mip_level_count_for(w, h))
    }

    /// Returns a [`Picture`] with at most `requested_levels` hardware mip levels (clamped to the
    /// texture's full chain). When `requested_levels <= 1`, `source` already owns enough hardware
    /// mip levels, or `source` is `1x1`, returns `source.clone()` with zero allocations and zero
    /// GPU passes.
    pub fn generate_levels(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        source: &Picture,
        requested_levels: u32,
    ) -> Picture {
        let src_tex = source.level(0).texture();
        let (w, h) = (src_tex.width(), src_tex.height());
        let full_levels = mip_level_count_for(w, h);
        let mip_count = requested_levels.min(full_levels);
        if mip_count <= 1
            || (w <= 1 && h <= 1)
            || (source.has_hardware_mips() && source.mip_level_count() >= mip_count)
        {
            return source.clone();
        }
        let target_format = self.target_format_for(src_tex.format());
        let pipeline = if target_format == wgpu::TextureFormat::Rgba8Unorm {
            &self.rgba8_pipeline
        } else {
            &self.working_pipeline
        };
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST;
        let pooled = pool.take_mipped(
            device,
            "scene3d layer mips",
            (w, h),
            mip_count,
            target_format,
            usage,
        );
        let level_views: Vec<wgpu::TextureView> = (0..mip_count)
            .map(|level| {
                pooled.texture().create_view(&wgpu::TextureViewDescriptor {
                    label: Some("scene3d mip level"),
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let sampled_view = pooled.texture().create_view(&wgpu::TextureViewDescriptor {
            label: Some("scene3d mip sampled"),
            base_mip_level: 0,
            mip_level_count: None,
            ..Default::default()
        });

        let encode_step = |encoder: &mut wgpu::CommandEncoder,
                           src_view: &wgpu::TextureView,
                           dst_view: &wgpu::TextureView,
                           (dw, dh): (u32, u32)| {
            let params_vals = [dw as f32, dh as f32, 0.0f32, 0.0f32];
            let mut bytes = [0u8; 16];
            for (i, v) in params_vals.iter().enumerate() {
                bytes[i * 4..(i + 1) * 4].copy_from_slice(&v.to_le_bytes());
            }
            let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("scene3d mip uniform"),
                contents: &bytes,
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("scene3d mip bg"),
                layout: &self.bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(src_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: ubuf.as_entire_binding(),
                    },
                ],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene3d mip pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: dst_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        };

        // Level 0: direct texture-to-texture copy when formats match and source allows COPY_SRC,
        // otherwise exact 1:1 fullscreen load pass.
        if src_tex.format() == target_format
            && src_tex.usage().contains(wgpu::TextureUsages::COPY_SRC)
        {
            encoder.copy_texture_to_texture(
                src_tex.as_image_copy(),
                pooled.texture().as_image_copy(),
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        } else {
            encode_step(encoder, source.level(0), &level_views[0], (w, h));
        }

        for level in 1..mip_count as usize {
            let dw = (w >> level).max(1);
            let dh = (h >> level).max(1);
            encode_step(
                encoder,
                &level_views[level - 1],
                &level_views[level],
                (dw, dh),
            );
        }

        Picture::from_pooled_mipmapped(pooled, level_views, sampled_view)
            .with_has_alpha_opt(source.has_alpha())
    }
}
