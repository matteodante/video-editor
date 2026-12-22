//! Camera-tied 3D sky background renderer (solid color, vertical sky dome gradient, or
//! equirectangular image) writing into [`super::Scene3dBinTarget`] before 3D geometry passes.

use crate::pool::TexturePool;
use crate::scene3d::lights::Scene3dShadingOptions;
use crate::scene3d::{Scene3dBinTarget, Scene3dCamera};
use crate::working::{self, WorkingFormat};
use editor_types::scene3d::{Sky3dKind, Sky3dSettings};
use glam::Mat4;
use wgpu::util::DeviceExt;

pub const SKY3D_WGSL: &str = include_str!("shaders/sky3d.wgsl");
pub const SKY_UNIFORM_BYTES: u64 = 128;

/// Input descriptor for rendering a camera-tied 3D sky background into a 3D bin.
#[derive(Clone, Copy)]
pub struct SkyPassInput<'a> {
    pub settings: &'a Sky3dSettings,
    /// Optional equirectangular environment texture view when `settings.kind == Sky3dKind::Image`.
    pub image_view: Option<&'a wgpu::TextureView>,
}

/// Pooled GPU renderer for camera-tied 3D sky backgrounds (zero direct `.create_texture(` calls).
pub struct SkyRenderer {
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    pipeline: wgpu::RenderPipeline,
}

impl SkyRenderer {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, working: WorkingFormat) -> Self {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("scene3d sky sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene3d sky bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene3d sky3d"),
            source: wgpu::ShaderSource::Wgsl(working::shader_source(working, SKY3D_WGSL)),
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene3d sky layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("scene3d sky pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_sky"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        Self {
            bgl,
            sampler,
            pipeline,
        }
    }

    /// Clears `target.depth` to `1.0` and fills `target.color` with the camera-tied sky background.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_into(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        target: &Scene3dBinTarget,
        camera: &Scene3dCamera,
        sky: SkyPassInput<'_>,
        shading: Scene3dShadingOptions,
    ) {
        let vp = Mat4::from_cols_array(&camera.view_proj);
        let inv_vp = if vp.determinant().abs() > 1e-10 {
            vp.inverse()
        } else {
            Mat4::IDENTITY
        };
        let eff_kind = if sky.settings.kind == Sky3dKind::Image && sky.image_view.is_none() {
            Sky3dKind::Solid
        } else {
            sky.settings.kind
        };

        let mut bytes = Vec::with_capacity(SKY_UNIFORM_BYTES as usize);
        let push = |buf: &mut Vec<u8>, vals: &[f32]| {
            for &v in vals {
                buf.extend_from_slice(&v.to_le_bytes());
            }
        };
        push(&mut bytes, &inv_vp.to_cols_array());
        push(
            &mut bytes,
            &[
                sky.settings.color[0] as f32,
                sky.settings.color[1] as f32,
                sky.settings.color[2] as f32,
                eff_kind.gpu_id() as f32,
            ],
        );
        push(
            &mut bytes,
            &[
                sky.settings.top_color[0] as f32,
                sky.settings.top_color[1] as f32,
                sky.settings.top_color[2] as f32,
                sky.settings.intensity.clamp(0.0, 8.0) as f32,
            ],
        );
        push(
            &mut bytes,
            &[
                sky.settings.bottom_color[0] as f32,
                sky.settings.bottom_color[1] as f32,
                sky.settings.bottom_color[2] as f32,
                (sky.settings.rotation_deg as f32).to_radians(),
            ],
        );
        push(
            &mut bytes,
            &[
                if shading.decode_srgb_input { 1.0 } else { 0.0 },
                if shading.linear_shading { 1.0 } else { 0.0 },
                0.0,
                0.0,
            ],
        );
        debug_assert_eq!(bytes.len(), SKY_UNIFORM_BYTES as usize);

        let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("scene3d sky uniform"),
            contents: &bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });

        let dummy = sky.image_view.is_none().then(|| {
            let tex = pool.take(
                device,
                "scene3d sky dummy 1x1",
                (1, 1),
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            );
            let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene3d sky dummy clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: tex.view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            tex
        });
        let tex_view = match sky.image_view {
            Some(v) => v,
            None => match dummy.as_ref() {
                Some(d) => d.view(),
                None => return,
            },
        };

        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene3d sky bg"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: ubuf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(tex_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene3d sky pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target.color.view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: target.depth.view(),
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        }
        drop(dummy);
    }
}
