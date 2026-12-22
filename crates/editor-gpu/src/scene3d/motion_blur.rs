//! Linear-light 32-bit float accumulation pass for 3D sub-frame motion blur and thin-lens
//! camera jitter for accumulation Depth of Field.

use crate::compositing::Picture;
use crate::pool::{PooledTexture, TexturePool};
use crate::working::{self, WorkingFormat};
use editor_types::scene3d::Scene3dCameraState;
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

pub const ACCUM3D_WGSL: &str = include_str!("shaders/accum3d.wgsl");
pub const ACCUM3D_UNIFORM_BYTES: u64 = 16;

/// Linear-light `Rgba32Float` accumulation state for one 3D frame.
/// Uses a single in-place additive texture when `FLOAT32_BLENDABLE` is supported (`b == None`),
/// falling back to ping-pong textures `a` and `b` on adapters without float32 blending.
pub struct Accum3dState {
    a: PooledTexture,
    b: Option<PooledTexture>,
    /// When `false`, the latest running sum lives in `a`; when `true`, in `b`.
    latest_is_b: bool,
    size: (u32, u32),
}

/// GPU pipelines for linear-light `Rgba32Float` sub-frame accumulation and resolve.
pub struct MotionBlurAccumulator {
    output_format: wgpu::TextureFormat,
    bgl: wgpu::BindGroupLayout,
    add_pipeline: wgpu::RenderPipeline,
    add_blend_pipeline: Option<wgpu::RenderPipeline>,
    resolve_pipeline: wgpu::RenderPipeline,
}

impl MotionBlurAccumulator {
    pub fn new(
        device: &wgpu::Device,
        output_format: wgpu::TextureFormat,
        working: WorkingFormat,
    ) -> Self {
        let src = working::shader_source(working, ACCUM3D_WGSL);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene3d accum3d wgsl"),
            source: wgpu::ShaderSource::Wgsl(src),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene3d accum3d bgl"),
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
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene3d accum3d layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let make = |label: &str,
                    entry: &str,
                    format: wgpu::TextureFormat,
                    blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let add_pipeline = make(
            "scene3d accum add",
            "fs_add",
            wgpu::TextureFormat::Rgba32Float,
            None,
        );
        let add_blend_pipeline = device
            .features()
            .contains(wgpu::Features::FLOAT32_BLENDABLE)
            .then(|| {
                let additive = wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                };
                make(
                    "scene3d accum add blend",
                    "fs_add",
                    wgpu::TextureFormat::Rgba32Float,
                    Some(wgpu::BlendState {
                        color: additive,
                        alpha: additive,
                    }),
                )
            });
        let resolve_pipeline = make("scene3d accum resolve", "fs_resolve", output_format, None);
        Self {
            output_format,
            bgl,
            add_pipeline,
            add_blend_pipeline,
            resolve_pipeline,
        }
    }

    /// Number of full-canvas `Rgba32Float` textures held simultaneously during accumulation
    /// (`1` with hardware `FLOAT32_BLENDABLE` additive blending, `2` for ping-pong fallback).
    pub fn accum_target_count(&self) -> u64 {
        if self.add_blend_pipeline.is_some() {
            1
        } else {
            2
        }
    }

    /// Allocates pooled `Rgba32Float` target(s) for linear-light accumulation.
    pub fn begin(
        &self,
        device: &wgpu::Device,
        pool: &TexturePool,
        size: (u32, u32),
    ) -> Accum3dState {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let a = pool.take(
            device,
            "scene3d accum A",
            size,
            wgpu::TextureFormat::Rgba32Float,
            usage,
        );
        let b = self.add_blend_pipeline.is_none().then(|| {
            pool.take(
                device,
                "scene3d accum B",
                size,
                wgpu::TextureFormat::Rgba32Float,
                usage,
            )
        });
        Accum3dState {
            a,
            b,
            latest_is_b: false,
            size,
        }
    }

    /// Adds one sub-frame `sample` into `state` in linear-light premultiplied `Rgba32Float`.
    pub fn accumulate(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        state: &mut Accum3dState,
        sample: &Picture,
        sample_index: u32,
        convert_srgb: bool,
    ) {
        if let (Some(blend_pipe), None) = (&self.add_blend_pipeline, &state.b) {
            let params: [f32; 4] = [1.0, if convert_srgb { 1.0 } else { 0.0 }, 1.0, 0.0];
            let mut bytes = [0u8; 16];
            for (i, &v) in params.iter().enumerate() {
                bytes[i * 4..(i + 1) * 4].copy_from_slice(&v.to_le_bytes());
            }
            let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("scene3d accum add blend uniform"),
                contents: &bytes,
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("scene3d accum add blend bg"),
                layout: &self.bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(sample.sampled_view()),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(sample.sampled_view()),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: ubuf.as_entire_binding(),
                    },
                ],
            });
            let load = if sample_index == 0 {
                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
            } else {
                wgpu::LoadOp::Load
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene3d accum add blend pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: state.a.view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            pass.set_pipeline(blend_pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
            state.latest_is_b = false;
            return;
        }

        let Some(ref b_tex) = state.b else {
            return;
        };
        let (prev_tex, dst_tex, next_is_b) = if sample_index == 0 {
            (b_tex, &state.a, false)
        } else if !state.latest_is_b {
            (&state.a, b_tex, true)
        } else {
            (b_tex, &state.a, false)
        };
        let params: [f32; 4] = [
            1.0,
            if convert_srgb { 1.0 } else { 0.0 },
            if sample_index == 0 { 1.0 } else { 0.0 },
            0.0,
        ];
        let mut bytes = [0u8; 16];
        for (i, &v) in params.iter().enumerate() {
            bytes[i * 4..(i + 1) * 4].copy_from_slice(&v.to_le_bytes());
        }
        let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("scene3d accum add uniform"),
            contents: &bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene3d accum add bg"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(prev_tex.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(sample.sampled_view()),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: ubuf.as_entire_binding(),
                },
            ],
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene3d accum add pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: dst_tex.view(),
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
            pass.set_pipeline(&self.add_pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        }
        state.latest_is_b = next_is_b;
    }

    /// Divides the accumulated linear-light sum by `total_samples`, unpremultiplies, optionally
    /// encodes back to sRGB, and releases accumulation targets back to `pool`.
    pub fn resolve(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        state: Accum3dState,
        total_samples: u32,
        convert_srgb: bool,
    ) -> Picture {
        self.resolve_into(
            device,
            encoder,
            pool,
            state,
            total_samples,
            convert_srgb,
            None,
        )
    }

    /// Like [`Self::resolve`], optionally writing into an already-allocated `reuse_out` picture
    /// (with matching size and format) to avoid an extra full-canvas allocation at peak memory.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve_into(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        state: Accum3dState,
        total_samples: u32,
        convert_srgb: bool,
        reuse_out: Option<Picture>,
    ) -> Picture {
        let out_pic = match reuse_out {
            Some(pic) if pic.dimensions() == state.size && pic.format() == self.output_format => {
                pic
            }
            _ => {
                let out_tex = pool.take(
                    device,
                    "scene3d accum resolved",
                    state.size,
                    self.output_format,
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                );
                Picture::from_pooled(out_tex)
            }
        };
        let (sum_tex, other_tex) = match (&state.b, state.latest_is_b) {
            (Some(b), true) => (b, &state.a),
            (Some(b), false) => (&state.a, b),
            (None, _) => (&state.a, &state.a),
        };
        let params: [f32; 4] = [
            1.0 / (total_samples.max(1) as f32),
            if convert_srgb { 1.0 } else { 0.0 },
            0.0,
            0.0,
        ];
        let mut bytes = [0u8; 16];
        for (i, &v) in params.iter().enumerate() {
            bytes[i * 4..(i + 1) * 4].copy_from_slice(&v.to_le_bytes());
        }
        let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("scene3d accum resolve uniform"),
            contents: &bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene3d accum resolve bg"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(sum_tex.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(other_tex.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: ubuf.as_entire_binding(),
                },
            ],
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene3d accum resolve pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: out_pic.level(0),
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
            pass.set_pipeline(&self.resolve_pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        }
        drop(state);
        out_pic
    }
}

fn radical_inverse_2(mut bits: u32) -> f32 {
    bits = bits.reverse_bits();
    (bits as f32) * 2.3283064e-10
}

/// Applies thin-lens aperture jitter to `camera` for sample `sample_index` of `total_samples`
/// using a decorrelated Van-der-Corput / golden-angle disk while shearing the projection frustum
/// so the plane at `camera.focus_distance` remains strictly stationary.
///
/// Disables post-pass `dof_enabled` on the returned sub-frame camera since bokeh is integrated
/// directly across the accumulated sub-frame renders.
pub fn jitter_camera_for_dof(
    camera: &Scene3dCameraState,
    sample_index: u32,
    total_samples: u32,
) -> Scene3dCameraState {
    if !camera.dof_enabled || camera.is_orthographic || total_samples < 2 {
        return *camera;
    }
    let focus = camera.focus_distance.max(1.0);
    let lens_radius = (camera.aperture * camera.blur_level).clamp(0.0, focus * 0.25);
    if lens_radius <= 1e-4 {
        let mut out = *camera;
        out.dof_enabled = false;
        return out;
    }
    // Van der Corput radius decorrelates aperture radial position from sequential shutter time;
    // golden-angle azimuth distributes samples evenly around the lens disc.
    let u_rad = (radical_inverse_2(sample_index.wrapping_add(1)) + 0.5 / total_samples as f32)
        .clamp(0.0, 1.0);
    let r = u_rad.sqrt() * lens_radius;
    let theta = (sample_index as f32 + 0.5) * 2.399_963_1;
    let ox = r * theta.cos();
    let oy = r * theta.sin();

    let view = Mat4::from_cols_array(&camera.view);
    let mut proj = Mat4::from_cols_array(&camera.projection);
    let fx = proj.x_axis.x;
    let fy = proj.y_axis.y;

    let view_k = Mat4::from_translation(Vec3::new(-ox, -oy, 0.0)) * view;
    proj.z_axis.x += fx * ox / focus;
    proj.z_axis.y += fy * oy / focus;
    let view_proj_k = proj * view_k;

    let right = Vec3::new(view.x_axis.x, view.y_axis.x, view.z_axis.x);
    let up = Vec3::new(view.x_axis.y, view.y_axis.y, view.z_axis.y);
    let eye_world_k = Vec3::from_array(camera.eye_world) + right * ox + up * oy;

    let mut out = *camera;
    out.view = view_k.to_cols_array();
    out.projection = proj.to_cols_array();
    out.view_proj = view_proj_k.to_cols_array();
    out.eye_world = eye_world_k.to_array();
    out.dof_enabled = false;
    out
}
