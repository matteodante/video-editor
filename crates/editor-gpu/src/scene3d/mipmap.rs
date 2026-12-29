//! Hardware mipmap chain generator for 3D scene layers and glTF textures.
//!
//! Allocates pooled multi-mip textures through [`TexturePool::take_mipped`] so every mip level's
//! GPU memory is tracked under the shared pool budget, with zero direct `.create_texture(` calls.
//! Preserves 8-bit `Rgba8Unorm` sources in `Rgba8Unorm` (4x less VRAM than `Rgba32Float`, 2x less
//! than `Rgba16Float`) and float working-space pictures in the renderer's working format.

use crate::compositing::Picture;
use crate::pool::{TexturePool, mip_level_count_for};
use crate::wgpu_util;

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
                wgpu_util::bgl_texture_2d(0, wgpu::ShaderStages::FRAGMENT, false),
                wgpu_util::bgl_uniform(1, wgpu::ShaderStages::FRAGMENT, Some(16)),
            ],
        });
        let layout = wgpu_util::single_group_layout(device, "scene3d mip layout", &bgl);
        let module = wgpu_util::wgsl_module(device, "scene3d mip downsample", MIP_DOWNSAMPLE_WGSL);
        let build = |label: &str, format: wgpu::TextureFormat| {
            wgpu_util::fullscreen_pipeline(
                device,
                label,
                Some(&layout),
                &module,
                "vs",
                "fs",
                wgpu_util::plain_color_target(format),
            )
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
            let ubuf = wgpu_util::uniform_buffer_f32(
                device,
                "scene3d mip uniform",
                &[dw as f32, dh as f32, 0.0, 0.0],
            );
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("scene3d mip bg"),
                layout: &self.bgl,
                entries: &[
                    wgpu_util::bg_view(0, src_view),
                    wgpu_util::bg_buffer(1, &ubuf),
                ],
            });
            wgpu_util::draw_fullscreen(
                encoder,
                Some("scene3d mip pass"),
                dst_view,
                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                pipeline,
                &bg,
            );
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
