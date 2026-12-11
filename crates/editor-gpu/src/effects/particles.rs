//! Deterministic WGSL compute-shader 3D GPU particle engine and instanced billboard renderer.
//!
//! - Compute pass (`particles_sim.wgsl`): stateless, frame-indexed PCG32 spawn + fixed-step
//!   gravity, drag, and divergence-free 3D curl-noise turbulence into a 16-byte-aligned
//!   [`ParticleStateGpu`] storage buffer.
//! - Render pass (`particles_render.wgsl`): instanced camera-facing billboards with
//!   velocity-aligned vector motion blur, procedural sprites (`SoftCircle`, `Spark`, `Smoke`,
//!   `Star`) plus optional custom sprite textures, integrated directly with [`Scene3dCamera`]
//!   and optional `Depth32Float` depth buffers across both `Rgba16Float` and `Rgba32Float` targets.

use crate::compositing::Picture;
use crate::pool::{PooledTexture, TexturePool};
use crate::scene3d::Scene3dCamera;
use crate::working::{self, WorkingFormat};
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

pub const PARTICLES_SIM_WGSL: &str = include_str!("wgsl/particles_sim.wgsl");
pub const PARTICLES_RENDER_WGSL: &str = include_str!("wgsl/particles_render.wgsl");
pub const PARTICLES_COMPOSITE_WGSL: &str = include_str!("wgsl/particles_composite.wgsl");

/// Hard upper bound on particle instances per GPU emitter buffer.
pub const MAX_GPU_PARTICLES: u32 = 100_000;

/// GPU storage element matching `ParticleState` in `particles_sim.wgsl` and `particles_render.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ParticleStateGpu {
    pub pos_size: [f32; 4],
    pub vel_age: [f32; 4],
    pub color: [f32; 4],
    pub attrs: [f32; 4],
}

/// Uniform block matching `ParticleSimUniforms` in `particles_sim.wgsl` (592 bytes, 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParticleSimUniforms {
    /// `x: max_particles, y: seed, z: shape_kind, w: sprite_kind`
    pub counts_and_seed: [u32; 4],
    /// `x: size_stop_count, y: color_stop_count, z: max_sim_steps, w: flags`
    pub curve_counts: [u32; 4],
    /// `x: time_sec, y: birth_rate, z: lifetime_sec, w: lifetime_randomness`
    pub timing: [f32; 4],
    /// `x: sim_dt, y: initial_speed, z: speed_randomness, w: spread_rad`
    pub sim_params: [f32; 4],
    pub emitter_origin: [f32; 4],
    pub emitter_dir: [f32; 4],
    pub shape_extents: [f32; 4],
    pub gravity_drag: [f32; 4],
    pub turbulence: [f32; 4],
    pub size_stops: [[f32; 4]; 8],
    pub color_times: [[f32; 4]; 4],
    pub color_values: [[f32; 4]; 16],
}

impl ParticleSimUniforms {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(std::mem::size_of::<Self>());
        for v in self.counts_and_seed {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in self.curve_counts {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for slice in [
            self.timing,
            self.sim_params,
            self.emitter_origin,
            self.emitter_dir,
            self.shape_extents,
            self.gravity_drag,
            self.turbulence,
        ] {
            for v in slice {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        for row in self.size_stops {
            for v in row {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        for row in self.color_times {
            for v in row {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        for row in self.color_values {
            for v in row {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out
    }
}

/// Uniform block matching `ParticleRenderUniforms` in `particles_render.wgsl` (128 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParticleRenderUniforms {
    pub view_proj: [[f32; 4]; 4],
    /// `xyz: camera right vector, w: fps`
    pub cam_right: [f32; 4],
    /// `xyz: camera up vector, w: motion_blur_stretch`
    pub cam_up: [f32; 4],
    /// `x: blend_mode (0=Alpha, 1=Additive), y: sprite_kind, z: opacity_scale, w: alpha_cutoff`
    pub render_params: [f32; 4],
    /// `x: width, y: height, z: near_plane, w: far_plane`
    pub viewport: [f32; 4],
}

impl ParticleRenderUniforms {
    pub fn from_camera(
        camera: &Scene3dCamera,
        viewport: (u32, u32),
        fps: f32,
        motion_blur_stretch: f32,
        blend_mode: ParticleBlendGpu,
        sprite_kind: u32,
        opacity_scale: f32,
    ) -> Self {
        let view = Mat4::from_cols_array(&camera.view);
        // Look-at view matrix stores camera basis vectors in its rows.
        let right = Vec3::new(view.x_axis.x, view.y_axis.x, view.z_axis.x).normalize_or(Vec3::X);
        let up = Vec3::new(view.x_axis.y, view.y_axis.y, view.z_axis.y).normalize_or(Vec3::Y);
        let vp = Mat4::from_cols_array(&camera.view_proj).to_cols_array_2d();
        Self {
            view_proj: vp,
            cam_right: [right.x, right.y, right.z, fps.max(1.0)],
            cam_up: [up.x, up.y, up.z, motion_blur_stretch.max(0.0)],
            render_params: [
                blend_mode.as_f32(),
                sprite_kind as f32,
                opacity_scale.clamp(0.0, 1.0),
                1.0e-4,
            ],
            viewport: [
                viewport.0 as f32,
                viewport.1 as f32,
                camera.near_plane,
                camera.far_plane,
            ],
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(std::mem::size_of::<Self>());
        for col in self.view_proj {
            for v in col {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        for slice in [
            self.cam_right,
            self.cam_up,
            self.render_params,
            self.viewport,
        ] {
            for v in slice {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out
    }
}

/// Uniform block matching `ParticleCompositeUniforms` in `particles_composite.wgsl` (16 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParticleCompositeUniforms {
    pub params: [f32; 4],
}

impl ParticleCompositeUniforms {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(std::mem::size_of::<Self>());
        for v in self.params {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }
}

/// Blend mode selector for GPU particle rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParticleBlendGpu {
    Alpha,
    Additive,
}

impl ParticleBlendGpu {
    pub const fn as_f32(self) -> f32 {
        match self {
            Self::Alpha => 0.0,
            Self::Additive => 1.0,
        }
    }

    fn wgpu_blend_state(self) -> wgpu::BlendState {
        match self {
            Self::Alpha => wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            Self::Additive => wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
            },
        }
    }
}

/// Parameters for one GPU particle render call.
#[derive(Clone, Copy)]
pub struct ParticleDrawRequest<'a> {
    pub sim: ParticleSimUniforms,
    pub camera: &'a Scene3dCamera,
    pub fps: f32,
    pub motion_blur_stretch: f32,
    pub blend_mode: ParticleBlendGpu,
    pub opacity_scale: f32,
    pub custom_sprite: Option<&'a Picture>,
}

struct PipelinePair {
    with_depth: wgpu::RenderPipeline,
    no_depth: wgpu::RenderPipeline,
}

impl PipelinePair {
    fn select(&self, has_depth: bool) -> &wgpu::RenderPipeline {
        if has_depth {
            &self.with_depth
        } else {
            &self.no_depth
        }
    }
}

/// Reusable WGSL compute + instanced billboard 3D particle renderer.
///
/// Owns zero persistent textures (all intermediate targets come from the shared [`TexturePool`])
/// and automatically releases its reusable storage and uniform buffers on drop.
pub struct ParticleRenderer {
    format: wgpu::TextureFormat,
    working: WorkingFormat,
    pool: TexturePool,
    supports_hw_blend: bool,
    sampler: wgpu::Sampler,
    sim_bgl: wgpu::BindGroupLayout,
    sim_pipeline: wgpu::ComputePipeline,
    render_bgl: wgpu::BindGroupLayout,
    sprite_bgl: wgpu::BindGroupLayout,
    alpha_proc: PipelinePair,
    additive_proc: PipelinePair,
    alpha_tex: PipelinePair,
    additive_tex: PipelinePair,
    composite_bgl: wgpu::BindGroupLayout,
    composite_pipeline: wgpu::RenderPipeline,
    /// Last simulated GPU particle storage buffer (retained for readback/metrics).
    particle_buf: Option<wgpu::Buffer>,
    particle_capacity: u32,
}

impl ParticleRenderer {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
        pool: TexturePool,
    ) -> Self {
        let supports_hw_blend = working::blends(device, format);
        // When `format` lacks fixed-function blending (e.g. Rgba32Float without FLOAT32_BLENDABLE),
        // particles accumulate into a pooled Rgba16Float buffer with hardware blending + shared
        // Depth32Float depth testing, then composite in-shader onto the Rgba32Float target.
        let particle_target_format = if supports_hw_blend {
            format
        } else {
            wgpu::TextureFormat::Rgba16Float
        };

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("particles sprite sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let sim_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particles sim bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let render_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particles render bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let sprite_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particles sprite bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let composite_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particles composite bgl"),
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

        let sim_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("particles_sim"),
            source: wgpu::ShaderSource::Wgsl(PARTICLES_SIM_WGSL.into()),
        });
        let render_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("particles_render"),
            source: wgpu::ShaderSource::Wgsl(working::shader_source(
                working,
                PARTICLES_RENDER_WGSL,
            )),
        });
        let composite_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("particles_composite"),
            source: wgpu::ShaderSource::Wgsl(working::shader_source(
                working,
                PARTICLES_COMPOSITE_WGSL,
            )),
        });

        let sim_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("particles sim layout"),
            bind_group_layouts: &[Some(&sim_bgl)],
            immediate_size: 0,
        });
        let sim_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("particles sim compute"),
            layout: Some(&sim_layout),
            module: &sim_module,
            entry_point: Some("cs_simulate"),
            compilation_options: Default::default(),
            cache: None,
        });

        let proc_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("particles procedural render layout"),
            bind_group_layouts: &[Some(&render_bgl)],
            immediate_size: 0,
        });
        let tex_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("particles textured render layout"),
            bind_group_layouts: &[Some(&render_bgl), Some(&sprite_bgl)],
            immediate_size: 0,
        });

        let make_pair = |label: &str,
                         layout: &wgpu::PipelineLayout,
                         frag_entry: &str,
                         blend: ParticleBlendGpu|
         -> PipelinePair {
            let build = |with_depth: bool| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(layout),
                    vertex: wgpu::VertexState {
                        module: &render_module,
                        entry_point: Some("vs_billboard"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        cull_mode: None,
                        ..Default::default()
                    },
                    depth_stencil: with_depth.then_some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(false),
                        depth_compare: Some(wgpu::CompareFunction::LessEqual),
                        stencil: wgpu::StencilState::default(),
                        bias: wgpu::DepthBiasState::default(),
                    }),
                    multisample: wgpu::MultisampleState::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &render_module,
                        entry_point: Some(frag_entry),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: particle_target_format,
                            blend: Some(blend.wgpu_blend_state()),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            };
            PipelinePair {
                with_depth: build(true),
                no_depth: build(false),
            }
        };

        let alpha_proc = make_pair(
            "particles alpha procedural",
            &proc_layout,
            "fs_procedural",
            ParticleBlendGpu::Alpha,
        );
        let additive_proc = make_pair(
            "particles additive procedural",
            &proc_layout,
            "fs_procedural",
            ParticleBlendGpu::Additive,
        );
        let alpha_tex = make_pair(
            "particles alpha textured",
            &tex_layout,
            "fs_textured",
            ParticleBlendGpu::Alpha,
        );
        let additive_tex = make_pair(
            "particles additive textured",
            &tex_layout,
            "fs_textured",
            ParticleBlendGpu::Additive,
        );

        let composite_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("particles composite layout"),
            bind_group_layouts: &[Some(&composite_bgl)],
            immediate_size: 0,
        });
        let composite_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("particles composite"),
            layout: Some(&composite_layout),
            vertex: wgpu::VertexState {
                module: &composite_module,
                entry_point: Some("vs_fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &composite_module,
                entry_point: Some("fs_composite"),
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
            format,
            working,
            pool,
            supports_hw_blend,
            sampler,
            sim_bgl,
            sim_pipeline,
            render_bgl,
            sprite_bgl,
            alpha_proc,
            additive_proc,
            alpha_tex,
            additive_tex,
            composite_bgl,
            composite_pipeline,
            particle_buf: None,
            particle_capacity: 0,
        }
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub fn working(&self) -> WorkingFormat {
        self.working
    }

    pub fn pool(&self) -> &TexturePool {
        &self.pool
    }

    /// Bytes currently allocated in the last simulated particle state storage buffer.
    pub fn particle_buffer_bytes(&self) -> u64 {
        u64::from(self.particle_capacity) * (std::mem::size_of::<ParticleStateGpu>() as u64)
    }

    /// Dispatches the deterministic WGSL compute simulation for `sim` into a fresh GPU buffer
    /// (avoiding `queue.write_buffer` aliasing across multiple emitters in one `CommandEncoder`).
    /// Returns the number of particle slots dispatched (`0..=MAX_GPU_PARTICLES`).
    pub fn encode_simulate(
        &mut self,
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        sim: &ParticleSimUniforms,
    ) -> u32 {
        let (count, pbuf) = self.encode_simulate_into_new_buffer(device, encoder, sim);
        if let Some(buf) = pbuf {
            self.particle_capacity = count.clamp(1, MAX_GPU_PARTICLES);
            self.particle_buf = Some(buf);
        }
        count
    }

    fn encode_simulate_into_new_buffer(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sim: &ParticleSimUniforms,
    ) -> (u32, Option<wgpu::Buffer>) {
        let count = sim.counts_and_seed[0].min(MAX_GPU_PARTICLES);
        if count == 0 {
            return (0, None);
        }
        let mut sim_clamped = *sim;
        sim_clamped.counts_and_seed[0] = count;
        let sim_uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("particles sim uniform"),
            contents: &sim_clamped.to_bytes(),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let byte_size = u64::from(count) * (std::mem::size_of::<ParticleStateGpu>() as u64);
        let pbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particles state storage"),
            size: byte_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });

        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("particles sim bg"),
            layout: &self.sim_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: sim_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: pbuf.as_entire_binding(),
                },
            ],
        });

        let workgroups = count.div_ceil(256);
        let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("particles compute simulate"),
            timestamp_writes: None,
        });
        cpass.set_pipeline(&self.sim_pipeline);
        cpass.set_bind_group(0, &bg, &[]);
        cpass.dispatch_workgroups(workgroups, 1, 1);
        (count, Some(pbuf))
    }

    /// Simulates and renders particles into `color_target` (premultiplied RGBA) with optional
    /// `Depth32Float` depth testing against `depth_view`.
    ///
    /// When `self.format` lacks fixed-function blending (`Rgba32Float` without `FLOAT32_BLENDABLE`),
    /// renders into a pooled `Rgba16Float` buffer sharing `depth_view` and composites onto a fresh
    /// pooled `Rgba32Float` texture, swapping `color_target` cleanly.
    #[allow(
        clippy::too_many_arguments,
        reason = "GPU pass requires device, queue, encoder, color/depth targets, size, and draw request"
    )]
    pub fn simulate_and_render_into(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        color_target: &mut PooledTexture,
        depth_view: Option<&wgpu::TextureView>,
        size: (u32, u32),
        request: &ParticleDrawRequest<'_>,
    ) {
        let count = self.encode_simulate(device, queue, encoder, &request.sim);
        if count == 0 {
            return;
        }
        let render_uniforms = ParticleRenderUniforms::from_camera(
            request.camera,
            size,
            request.fps,
            request.motion_blur_stretch,
            request.blend_mode,
            request.sim.counts_and_seed[3],
            request.opacity_scale,
        );
        let render_uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("particles render uniform"),
            contents: &render_uniforms.to_bytes(),
            usage: wgpu::BufferUsages::UNIFORM,
        });

        let Some(pbuf) = self.particle_buf.as_ref() else {
            return;
        };
        let render_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("particles render bg"),
            layout: &self.render_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: render_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: pbuf.as_entire_binding(),
                },
            ],
        });

        let use_textured = request.sim.counts_and_seed[3] == 4 && request.custom_sprite.is_some();
        let sprite_bg = if use_textured && let Some(pic) = request.custom_sprite {
            Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("particles sprite bg"),
                layout: &self.sprite_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(pic.level(0)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            }))
        } else {
            None
        };

        let has_depth = depth_view.is_some();
        let pipeline = match (request.blend_mode, sprite_bg.is_some()) {
            (ParticleBlendGpu::Alpha, false) => self.alpha_proc.select(has_depth),
            (ParticleBlendGpu::Additive, false) => self.additive_proc.select(has_depth),
            (ParticleBlendGpu::Alpha, true) => self.alpha_tex.select(has_depth),
            (ParticleBlendGpu::Additive, true) => self.additive_tex.select(has_depth),
        };

        if self.supports_hw_blend {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("particles 3d render pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color_target.view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: depth_view.map(|dv| {
                    wgpu::RenderPassDepthStencilAttachment {
                        view: dv,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }
                }),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &render_bg, &[]);
            if let Some(ref sbg) = sprite_bg {
                pass.set_bind_group(1, sbg, &[]);
            }
            pass.draw(0..6, 0..count);
            return;
        }

        // Software-blend fallback for formats without `FLOAT32_BLENDABLE`:
        // 1) Accumulate particles into a pooled Rgba16Float buffer with hardware blending + Depth32Float test.
        let accum_usage =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let accum = self.pool.take(
            device,
            "particles fp32 fallback accum",
            size,
            wgpu::TextureFormat::Rgba16Float,
            accum_usage,
        );
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("particles 3d accum pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: accum.view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: depth_view.map(|dv| {
                    wgpu::RenderPassDepthStencilAttachment {
                        view: dv,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }
                }),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &render_bg, &[]);
            if let Some(ref sbg) = sprite_bg {
                pass.set_bind_group(1, sbg, &[]);
            }
            pass.draw(0..6, 0..count);
        }

        // 2) Composite accumulated particles over `color_target` into a fresh pooled target.
        let out_usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        let next_color = self.pool.take(
            device,
            "particles fp32 composite out",
            size,
            self.format,
            out_usage,
        );
        let comp_u = ParticleCompositeUniforms {
            params: [request.blend_mode.as_f32(), 0.0, 0.0, 0.0],
        };
        let comp_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("particles composite uniform"),
            contents: &comp_u.to_bytes(),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let comp_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("particles composite bg"),
            layout: &self.composite_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(color_target.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(accum.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: comp_buf.as_entire_binding(),
                },
            ],
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("particles fp32 composite pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: next_color.view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.composite_pipeline);
            pass.set_bind_group(0, &comp_bg, &[]);
            pass.draw(0..3, 0..1);
        }
        *color_target = next_color;
    }

    /// Reads back the last simulated `count` GPU particle states for CPU-vs-GPU oracle testing.
    pub fn readback_particles(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        count: u32,
    ) -> Result<Vec<ParticleStateGpu>, String> {
        let count = count.min(self.particle_capacity);
        if count == 0 {
            return Ok(Vec::new());
        }
        let Some(pbuf) = self.particle_buf.as_ref() else {
            return Ok(Vec::new());
        };
        let elem_size = std::mem::size_of::<ParticleStateGpu>();
        let byte_len = (count as usize * elem_size) as u64;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particles readback staging"),
            size: byte_len,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(pbuf, 0, &staging, 0, byte_len);
        queue.submit([enc.finish()]);

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("GPU poll failed: {e:?}"))?;
        rx.recv()
            .map_err(|e| format!("particle readback channel closed: {e}"))?
            .map_err(|e| format!("particle readback map failed: {e:?}"))?;

        let data = slice
            .get_mapped_range()
            .map_err(|e| format!("particle readback range failed: {e:?}"))?;
        let mut out = Vec::with_capacity(count as usize);
        let f32_at = |offset: usize| -> f32 {
            let mut b = [0u8; 4];
            b.copy_from_slice(&data[offset..offset + 4]);
            f32::from_le_bytes(b)
        };
        for i in 0..count as usize {
            let base = i * elem_size;
            out.push(ParticleStateGpu {
                pos_size: [
                    f32_at(base),
                    f32_at(base + 4),
                    f32_at(base + 8),
                    f32_at(base + 12),
                ],
                vel_age: [
                    f32_at(base + 16),
                    f32_at(base + 20),
                    f32_at(base + 24),
                    f32_at(base + 28),
                ],
                color: [
                    f32_at(base + 32),
                    f32_at(base + 36),
                    f32_at(base + 40),
                    f32_at(base + 44),
                ],
                attrs: [
                    f32_at(base + 48),
                    f32_at(base + 52),
                    f32_at(base + 56),
                    f32_at(base + 60),
                ],
            });
        }
        drop(data);
        staging.unmap();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Gpu;

    #[test]
    fn particle_renderer_builds_on_float16_and_float32_without_float32_blendable() {
        let gpu = Gpu::new(true).expect("GPU");
        let _r16 = ParticleRenderer::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
            TexturePool::default(),
        );

        let no_blend = Gpu::without_features(true, wgpu::Features::FLOAT32_BLENDABLE)
            .expect("GPU without FLOAT32_BLENDABLE");
        let r32 = ParticleRenderer::new(
            &no_blend.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
            TexturePool::default(),
        );
        assert_eq!(r32.pool().live_bytes(), 0);
        assert_eq!(r32.particle_buffer_bytes(), 0);
    }

    #[test]
    fn gpu_08_particles_two_emitters_in_one_encoder_do_not_alias() {
        use crate::working::pictures::read_picture_rgba32f;
        use editor_types::scene3d::CameraViewPreset;
        let gpu = Gpu::new(true).expect("GPU");
        let pool = TexturePool::default();
        let mut renderer = ParticleRenderer::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
            pool.clone(),
        );
        let (w, h) = (32u32, 32u32);
        let cam = Scene3dCamera {
            view: glam::Mat4::IDENTITY.to_cols_array(),
            projection: glam::Mat4::IDENTITY.to_cols_array(),
            view_proj: glam::Mat4::IDENTITY.to_cols_array(),
            eye_world: [0.0, 0.0, -5.0],
            near_plane: 0.1,
            far_plane: 100.0,
            focal_length_px: 100.0,
            dof_enabled: false,
            focus_distance: 5.0,
            aperture: 0.0,
            blur_level: 0.0,
            f_stop: 2.8,
            is_orthographic: true,
            view_preset: CameraViewPreset::ActiveCamera,
        };
        let mk_sim = |color: [f32; 4]| ParticleSimUniforms {
            counts_and_seed: [64, 7, 0, 0],
            curve_counts: [1, 1, 8, 0],
            timing: [1.0, 60.0, 2.0, 0.0],
            sim_params: [1.0 / 30.0, 0.0, 0.0, 0.0],
            emitter_origin: [0.0, 0.0, 0.0, 0.0],
            emitter_dir: [0.0, 0.0, 1.0, 0.0],
            shape_extents: [0.0, 0.0, 0.0, 0.0],
            gravity_drag: [0.0, 0.0, 0.0, 0.0],
            turbulence: [0.0, 0.0, 0.0, 0.0],
            size_stops: [[0.0, 12.0, 0.0, 0.0]; 8],
            color_times: [[0.0; 4]; 4],
            color_values: [color; 16],
        };
        let target_usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        let mut target_a = pool.take(
            &gpu.device,
            "particle test a",
            (w, h),
            wgpu::TextureFormat::Rgba32Float,
            target_usage,
        );
        let mut target_b = pool.take(
            &gpu.device,
            "particle test b",
            (w, h),
            wgpu::TextureFormat::Rgba32Float,
            target_usage,
        );
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        for t in [&target_a, &target_b] {
            let _ = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: t.view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        let req_a = ParticleDrawRequest {
            sim: mk_sim([1.0, 0.0, 0.0, 1.0]),
            camera: &cam,
            fps: 30.0,
            motion_blur_stretch: 0.0,
            blend_mode: ParticleBlendGpu::Alpha,
            opacity_scale: 1.0,
            custom_sprite: None,
        };
        let req_b = ParticleDrawRequest {
            sim: mk_sim([0.0, 1.0, 0.0, 1.0]),
            ..req_a
        };
        renderer.simulate_and_render_into(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &mut target_a,
            None,
            (w, h),
            &req_a,
        );
        renderer.simulate_and_render_into(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &mut target_b,
            None,
            (w, h),
            &req_b,
        );
        gpu.queue.submit([enc.finish()]);
        let pa = read_picture_rgba32f(&gpu, &Picture::from_pooled(target_a), w, h);
        let pb = read_picture_rgba32f(&gpu, &Picture::from_pooled(target_b), w, h);
        let max_red_a = pa.iter().map(|p| p[0]).fold(0.0_f32, f32::max);
        let max_green_a = pa.iter().map(|p| p[1]).fold(0.0_f32, f32::max);
        let max_green_b = pb.iter().map(|p| p[1]).fold(0.0_f32, f32::max);
        assert!(
            max_red_a > 0.5 && max_green_a < 0.05,
            "emitter A aliased with emitter B: max_r={max_red_a} max_g={max_green_a}"
        );
        assert!(
            max_green_b > 0.5,
            "emitter B did not render green: {max_green_b}"
        );
    }
}
