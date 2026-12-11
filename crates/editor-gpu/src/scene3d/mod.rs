//! Native `wgpu` 2.5D and 3D compositor: perspective-correct textured quads with hardware
//! `Depth32Float` depth-testing, depth-sorted transparency handling, physically-motivated GPU
//! bokeh Depth of Field, and 3D camera/gizmo wireframe overlay rendering.
//!
//! Designed so downstream 3D passes (lights/shadows/glTF in PR-29, GPU 3D particles in PR-30,
//! and mesh/puppet deformation in PR-31) render directly into the same [`Scene3dBinTarget`]
//! color and `Depth32Float` attachments before [`Scene3dRenderer::finalize_bin`] applies DoF.

pub mod extrude;
pub mod gltf_pbr;
pub mod lights;

use crate::compositing::Picture;
use crate::pool::{PooledTexture, TexturePool};
use crate::working::{self, WorkingFormat};
pub use editor_types::scene3d::{ResolvedLight3D, Scene3dCameraState as Scene3dCamera};
pub use extrude::{
    ExtrudedMesh, PbrVertex, extrude_contours, flatten_path_verbs, verify_watertight,
};
use glam::{Mat4, Vec3};
pub use gltf_pbr::{GpuMesh, PbrDrawItem, PbrMaterialParams, PbrMeshRenderer};
pub use lights::{
    MAX_GPU_LIGHTS, MAX_SHADOW_MAPS, SHADOW_ATLAS_SIZE, ShadowAtlas, ShadowCaster, ShadowRenderer,
    light_gizmo_wireframe,
};
use wgpu::util::DeviceExt;

const QUAD3D_WGSL: &str = include_str!("shaders/quad3d.wgsl");
const QUAD3D_BLEND_WGSL: &str = include_str!("shaders/quad3d_blend.wgsl");
const DOF_BOKEH_WGSL: &str = include_str!("shaders/dof_bokeh.wgsl");
const WIREFRAME3D_WGSL: &str = include_str!("shaders/wireframe3d.wgsl");

/// One textured 3D plane submitted to [`Scene3dRenderer`].
#[derive(Clone, Copy)]
pub struct Scene3dQuad<'a> {
    pub picture: &'a Picture,
    /// Local-to-world model matrix (`glam::Mat4`).
    pub world_matrix: Mat4,
    /// Unscaled local quad width and height in composition pixels.
    pub size: (f32, f32),
    /// Normalized source UV rectangle `[u0, v0, u1, v1]` (typically `[0, 0, 1, 1]`).
    pub uv_rect: [f32; 4],
    /// Layer opacity in `[0, 1]`.
    pub opacity: f32,
    /// Compositing blend mode index (`0` = Normal).
    pub blend_mode: u32,
    /// Fragments with effective alpha <= `alpha_cutoff` are discarded before depth write.
    pub alpha_cutoff: f32,
    /// True when the quad's texture may contain semi-transparent interior pixels (`opacity < 1` or translucent content).
    pub is_transparent: bool,
}

impl<'a> Scene3dQuad<'a> {
    pub fn opaque(picture: &'a Picture, world_matrix: Mat4, size: (f32, f32)) -> Self {
        Self {
            picture,
            world_matrix,
            size,
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            opacity: 1.0,
            blend_mode: 0,
            alpha_cutoff: 1.0e-4,
            is_transparent: false,
        }
    }
}

/// One vertex of a 3D wireframe / camera frustum / axis gizmo line segment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scene3dWireVertex {
    pub position: [f32; 3],
    pub color: [f32; 4],
}

/// Shared color + `Depth32Float` attachments for a single 3D render bin.
/// Exposed so PR-29 (Lights/Shadows/glTF), PR-30 (3D Particles), and PR-31 (Puppet/Mesh)
/// can render additional geometry into the same depth buffer prior to DoF finalization.
pub struct Scene3dBinTarget {
    pub color: PooledTexture,
    pub depth: PooledTexture,
    pub size: (u32, u32),
}

pub struct Scene3dRenderer {
    format: wgpu::TextureFormat,
    working: WorkingFormat,
    pool: TexturePool,
    supports_hw_blend: bool,
    sampler: wgpu::Sampler,
    quad_bgl: wgpu::BindGroupLayout,
    quad_blend_bgl: wgpu::BindGroupLayout,
    dof_bgl: wgpu::BindGroupLayout,
    wire_bgl: wgpu::BindGroupLayout,
    opaque_pipeline: wgpu::RenderPipeline,
    transparent_hw_pipeline: Option<wgpu::RenderPipeline>,
    blend_shader_pipeline: wgpu::RenderPipeline,
    dof_pipeline: wgpu::RenderPipeline,
    unpremul_pipeline: wgpu::RenderPipeline,
    wire_pipeline: wgpu::RenderPipeline,
    pbr: PbrMeshRenderer,
}

impl Scene3dRenderer {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
        pool: TexturePool,
    ) -> Self {
        let supports_hw_blend = working::blends(device, format);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("scene3d linear sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let quad_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene3d quad bgl"),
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
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let quad_blend_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene3d quad blend bgl"),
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
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });

        let dof_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene3d dof bgl"),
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
                        sample_type: wgpu::TextureSampleType::Depth,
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

        let wire_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene3d wireframe bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let quad_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene3d quad3d"),
            source: wgpu::ShaderSource::Wgsl(working::shader_source(working, QUAD3D_WGSL)),
        });
        let quad_blend_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene3d quad3d_blend"),
            source: wgpu::ShaderSource::Wgsl(working::shader_source(working, QUAD3D_BLEND_WGSL)),
        });
        let dof_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene3d dof_bokeh"),
            source: wgpu::ShaderSource::Wgsl(working::shader_source(working, DOF_BOKEH_WGSL)),
        });
        let wire_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene3d wireframe3d"),
            source: wgpu::ShaderSource::Wgsl(working::shader_source(working, WIREFRAME3D_WGSL)),
        });

        let quad_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene3d quad layout"),
            bind_group_layouts: &[Some(&quad_bgl)],
            immediate_size: 0,
        });
        let quad_blend_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene3d quad blend layout"),
            bind_group_layouts: &[Some(&quad_blend_bgl)],
            immediate_size: 0,
        });
        let dof_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene3d dof layout"),
            bind_group_layouts: &[Some(&dof_bgl)],
            immediate_size: 0,
        });
        let wire_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene3d wireframe layout"),
            bind_group_layouts: &[Some(&wire_bgl)],
            immediate_size: 0,
        });

        let depth_opaque = wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        };
        let depth_transparent = wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        };

        let opaque_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("scene3d opaque quad"),
            layout: Some(&quad_layout),
            vertex: wgpu::VertexState {
                module: &quad_module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(depth_opaque),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &quad_module,
                entry_point: Some("fs_premul"),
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

        let transparent_hw_pipeline = supports_hw_blend.then(|| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("scene3d transparent hw quad"),
                layout: Some(&quad_layout),
                vertex: wgpu::VertexState {
                    module: &quad_module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(depth_transparent.clone()),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &quad_module,
                    entry_point: Some("fs_premul"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        });

        let blend_shader_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("scene3d shader blend quad"),
                layout: Some(&quad_blend_layout),
                vertex: wgpu::VertexState {
                    module: &quad_blend_module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(depth_transparent.clone()),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &quad_blend_module,
                    entry_point: Some("fs_blend"),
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

        let make_post = |label: &str, entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&dof_layout),
                vertex: wgpu::VertexState {
                    module: &dof_module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &dof_module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let dof_pipeline = make_post("scene3d dof bokeh", "fs_dof");
        let unpremul_pipeline = make_post("scene3d unpremultiply", "fs_unpremultiply");

        let wire_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("scene3d wireframe"),
            layout: Some(&wire_layout),
            vertex: wgpu::VertexState {
                module: &wire_module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 28,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x3,
                            offset: 0,
                            shader_location: 0,
                        },
                        wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x4,
                            offset: 12,
                            shader_location: 1,
                        },
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                ..Default::default()
            },
            depth_stencil: Some(depth_transparent),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &wire_module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: supports_hw_blend
                        .then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let pbr = PbrMeshRenderer::new(device, format, working);

        Self {
            format,
            working,
            pool,
            supports_hw_blend,
            sampler,
            quad_bgl,
            quad_blend_bgl,
            dof_bgl,
            wire_bgl,
            opaque_pipeline,
            transparent_hw_pipeline,
            blend_shader_pipeline,
            dof_pipeline,
            unpremul_pipeline,
            wire_pipeline,
            pbr,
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

    pub fn pbr(&self) -> &PbrMeshRenderer {
        &self.pbr
    }

    /// Renders a lit 3D bin combining optional unlit quads (when `lights.is_empty()`), PBR meshes
    /// (extruded 3D text/shapes, glTF models, and lit 3D quads), shadow maps, wireframes, and DoF.
    #[allow(clippy::too_many_arguments)]
    pub fn render_lit_bin(
        &self,
        device: &wgpu::Device,
        queue: Option<&wgpu::Queue>,
        encoder: &mut wgpu::CommandEncoder,
        size: (u32, u32),
        camera: &Scene3dCamera,
        lights: &[ResolvedLight3D],
        unlit_quads: &[Scene3dQuad<'_>],
        pbr_draws: &[PbrDrawItem<'_>],
        wireframe: &[Scene3dWireVertex],
        global_ibl_scale: f32,
    ) -> Picture {
        let mut target = self.begin_bin(device, size);
        let cleared_by_quads = !unlit_quads.is_empty();
        if cleared_by_quads {
            self.draw_quads_into(device, encoder, &mut target, camera, unlit_quads);
        }
        self.pbr.draw_meshes_into(
            device,
            queue,
            encoder,
            &self.pool,
            &mut target,
            !cleared_by_quads,
            camera,
            lights,
            pbr_draws,
            global_ibl_scale,
        );
        if !wireframe.is_empty() {
            self.draw_wireframe_into(device, encoder, &target, camera, wireframe);
        }
        self.finalize_bin(device, encoder, target, camera)
    }

    /// Acquires pooled color + `Depth32Float` targets for a 3D render bin.
    pub fn begin_bin(&self, device: &wgpu::Device, size: (u32, u32)) -> Scene3dBinTarget {
        let color_usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        let depth_usage =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let color = self
            .pool
            .take(device, "scene3d bin color", size, self.format, color_usage);
        let depth = self.pool.take(
            device,
            "scene3d bin depth",
            size,
            wgpu::TextureFormat::Depth32Float,
            depth_usage,
        );
        Scene3dBinTarget { color, depth, size }
    }

    /// Renders a batch of 3D quads (opaque depth-writing pass first, then depth-sorted transparent
    /// and blended passes) and optional 3D wireframes into `target`, then runs GPU DoF (when enabled)
    /// and unpremultiplication to produce a straight-alpha [`Picture`] ready for 2D compositing.
    pub fn render_bin(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        size: (u32, u32),
        camera: &Scene3dCamera,
        quads: &[Scene3dQuad<'_>],
        wireframe: &[Scene3dWireVertex],
    ) -> Picture {
        let mut target = self.begin_bin(device, size);
        self.draw_quads_into(device, encoder, &mut target, camera, quads);
        if !wireframe.is_empty() {
            self.draw_wireframe_into(device, encoder, &target, camera, wireframe);
        }
        self.finalize_bin(device, encoder, target, camera)
    }

    /// Draws `quads` into `target` (clearing color to transparent and depth to `1.0`).
    /// Opaque quads render first with `depth_write = true` so intersecting 3D planes clip cleanly
    /// along their true 3D intersection line; semi-transparent / blended quads sort back-to-front
    /// in camera space and depth-test against the opaque depth buffer.
    pub fn draw_quads_into(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &mut Scene3dBinTarget,
        camera: &Scene3dCamera,
        quads: &[Scene3dQuad<'_>],
    ) {
        let view = Mat4::from_cols_array(&camera.view);
        let view_proj = Mat4::from_cols_array(&camera.view_proj);

        let mut opaque_indices = Vec::new();
        let mut transparent_entries: Vec<(f32, usize)> = Vec::new();

        for (idx, q) in quads.iter().enumerate() {
            if q.opacity <= 1.0e-5 || q.size.0 <= 0.0 || q.size.1 <= 0.0 {
                continue;
            }
            if !q.is_transparent && q.opacity >= 0.999 && q.blend_mode == 0 {
                opaque_indices.push(idx);
            } else {
                let center_world = q.world_matrix.transform_point3(Vec3::ZERO);
                let center_view = view.transform_point3(center_world);
                transparent_entries.push((center_view.z, idx));
            }
        }

        // Back-to-front painter's order for transparent planes (largest positive view-space Z first).
        transparent_entries.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

        let opaque_bgs: Vec<wgpu::BindGroup> = opaque_indices
            .iter()
            .map(|&idx| self.quad_bind_group(device, view_proj, &quads[idx]))
            .collect();

        // Pass 1: clear color & depth, render all opaque quads with hardware depth test + depth write.
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene3d opaque pass"),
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
            pass.set_pipeline(&self.opaque_pipeline);
            for bg in &opaque_bgs {
                pass.set_bind_group(0, bg, &[]);
                pass.draw(0..6, 0..1);
            }
        }

        if transparent_entries.is_empty() {
            return;
        }

        // Fast path: every transparent quad uses Normal blend and the GPU supports fixed-function blending.
        let all_hw_blendable = self.supports_hw_blend
            && transparent_entries
                .iter()
                .all(|&(_, idx)| quads[idx].blend_mode == 0);
        if all_hw_blendable && let Some(ref trans_pipe) = self.transparent_hw_pipeline {
            let trans_bgs: Vec<wgpu::BindGroup> = transparent_entries
                .iter()
                .map(|&(_, idx)| self.quad_bind_group(device, view_proj, &quads[idx]))
                .collect();
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene3d transparent hw pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target.color.view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: target.depth.view(),
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(trans_pipe);
            for bg in &trans_bgs {
                pass.set_bind_group(0, bg, &[]);
                pass.draw(0..6, 0..1);
            }
            return;
        }

        // General path: shader-blended ping-pong preserving the shared Depth32Float buffer.
        let color_usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        for &(_, idx) in &transparent_entries {
            let q = &quads[idx];
            let next_color = self.pool.take(
                device,
                "scene3d blend pingpong",
                target.size,
                self.format,
                color_usage,
            );
            // Copy current accumulator into next_color first so pixels untouched by the quad remain intact.
            encoder.copy_texture_to_texture(
                target.color.texture().as_image_copy(),
                next_color.texture().as_image_copy(),
                target.color.texture().size(),
            );
            let bg = self.quad_blend_bind_group(device, view_proj, q, target.color.view());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("scene3d shader blend pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: next_color.view(),
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: target.depth.view(),
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                pass.set_pipeline(&self.blend_shader_pipeline);
                pass.set_bind_group(0, &bg, &[]);
                pass.draw(0..6, 0..1);
            }
            target.color = next_color;
        }
    }

    /// Draws 3D line-list wireframes (camera frustums, 3D axis gizmos, light cones) into `target`.
    pub fn draw_wireframe_into(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &Scene3dBinTarget,
        camera: &Scene3dCamera,
        vertices: &[Scene3dWireVertex],
    ) {
        if vertices.is_empty() {
            return;
        }
        let mut uniform_bytes = Vec::with_capacity(64);
        for v in camera.view_proj {
            uniform_bytes.extend_from_slice(&v.to_le_bytes());
        }
        let uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("scene3d wireframe uniform"),
            contents: &uniform_bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene3d wireframe bg"),
            layout: &self.wire_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buf.as_entire_binding(),
            }],
        });

        let mut vbytes = Vec::with_capacity(vertices.len() * 28);
        for v in vertices {
            for p in v.position {
                vbytes.extend_from_slice(&p.to_le_bytes());
            }
            for c in v.color {
                vbytes.extend_from_slice(&c.to_le_bytes());
            }
        }
        let vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("scene3d wireframe verts"),
            contents: &vbytes,
            usage: wgpu::BufferUsages::VERTEX,
        });

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("scene3d wireframe pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target.color.view(),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: target.depth.view(),
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&self.wire_pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.set_vertex_buffer(0, vbuf.slice(..));
        pass.draw(0..vertices.len() as u32, 0..1);
    }

    /// Finalizes `target` into a straight-alpha [`Picture`]: runs GPU bokeh DoF when
    /// `camera.dof_enabled` is true, or a lightweight unpremultiply pass when DoF is disabled.
    /// Releases `target.color` and `target.depth` back into the shared [`TexturePool`].
    pub fn finalize_bin(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: Scene3dBinTarget,
        camera: &Scene3dCamera,
    ) -> Picture {
        let out_usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let out_tex = self.pool.take(
            device,
            "scene3d bin final",
            target.size,
            self.format,
            out_usage,
        );

        let params: [f32; 12] = [
            target.size.0 as f32,
            target.size.1 as f32,
            camera.near_plane,
            camera.far_plane,
            camera.focus_distance,
            camera.aperture,
            camera.blur_level,
            camera.focal_length_px,
            if camera.is_orthographic { 1.0 } else { 0.0 },
            24.0,
            1.0, // unpremultiply_out = true -> straight-alpha Picture for Compositor
            0.0,
        ];
        let mut pbytes = Vec::with_capacity(48);
        for v in params {
            pbytes.extend_from_slice(&v.to_le_bytes());
        }
        let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("scene3d dof uniform"),
            contents: &pbytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene3d dof bg"),
            layout: &self.dof_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(target.color.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(target.depth.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: ubuf.as_entire_binding(),
                },
            ],
        });

        let pipeline = if camera.dof_enabled {
            &self.dof_pipeline
        } else {
            &self.unpremul_pipeline
        };
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(if camera.dof_enabled {
                    "scene3d dof bokeh pass"
                } else {
                    "scene3d finalize pass"
                }),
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
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        }
        // `target.color` and `target.depth` drop here, returning immediately to `TexturePool`.
        drop(target);
        Picture::from_pooled(out_tex)
    }

    fn quad_uniform_buffer(
        &self,
        device: &wgpu::Device,
        view_proj: Mat4,
        q: &Scene3dQuad<'_>,
    ) -> wgpu::Buffer {
        let mvp = view_proj * q.world_matrix;
        let mut bytes = Vec::with_capacity(112);
        for v in mvp.to_cols_array() {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        for v in q.uv_rect {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let params = [q.size.0 * 0.5, q.size.1 * 0.5, q.opacity, q.alpha_cutoff];
        for v in params {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let flags = [q.blend_mode as f32, 0.0, 0.0, 0.0];
        for v in flags {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("scene3d quad uniform"),
            contents: &bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        })
    }

    fn quad_bind_group(
        &self,
        device: &wgpu::Device,
        view_proj: Mat4,
        q: &Scene3dQuad<'_>,
    ) -> wgpu::BindGroup {
        let ubuf = self.quad_uniform_buffer(device, view_proj, q);
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene3d quad bg"),
            layout: &self.quad_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(q.picture.level(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: ubuf.as_entire_binding(),
                },
            ],
        })
    }

    fn quad_blend_bind_group(
        &self,
        device: &wgpu::Device,
        view_proj: Mat4,
        q: &Scene3dQuad<'_>,
        base_view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let ubuf = self.quad_uniform_buffer(device, view_proj, q);
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene3d quad blend bg"),
            layout: &self.quad_blend_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(q.picture.level(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: ubuf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(base_view),
                },
            ],
        })
    }
}

/// Builds RGB 3D axis gizmo line vertices (X red, Y green, Z blue) at `world_matrix`.
pub fn axis_gizmo_wireframe(world_matrix: Mat4, axis_len: f32) -> Vec<Scene3dWireVertex> {
    let o = world_matrix.transform_point3(Vec3::ZERO).to_array();
    let x = world_matrix
        .transform_point3(Vec3::new(axis_len, 0.0, 0.0))
        .to_array();
    let y = world_matrix
        .transform_point3(Vec3::new(0.0, axis_len, 0.0))
        .to_array();
    let z = world_matrix
        .transform_point3(Vec3::new(0.0, 0.0, axis_len))
        .to_array();
    let red = [1.0, 0.25, 0.25, 1.0];
    let green = [0.25, 1.0, 0.35, 1.0];
    let blue = [0.25, 0.55, 1.0, 1.0];
    vec![
        Scene3dWireVertex {
            position: o,
            color: red,
        },
        Scene3dWireVertex {
            position: x,
            color: red,
        },
        Scene3dWireVertex {
            position: o,
            color: green,
        },
        Scene3dWireVertex {
            position: y,
            color: green,
        },
        Scene3dWireVertex {
            position: o,
            color: blue,
        },
        Scene3dWireVertex {
            position: z,
            color: blue,
        },
    ]
}

/// Builds a camera frustum wireframe in world space for inspecting the active camera from Top/Front/Custom views.
pub fn camera_frustum_wireframe(
    active_camera: &Scene3dCamera,
    frustum_depth: f32,
    color: [f32; 4],
) -> Vec<Scene3dWireVertex> {
    let inv_vp = Mat4::from_cols_array(&active_camera.view_proj).inverse();
    let unproject = |nx: f32, ny: f32, nz: f32| -> Vec3 {
        let p = inv_vp * glam::Vec4::new(nx, ny, nz, 1.0);
        if p.w.abs() > 1e-6 {
            p.truncate() / p.w
        } else {
            Vec3::ZERO
        }
    };
    let eye = Vec3::from_array(active_camera.eye_world);
    let far_corners = [
        unproject(-1.0, 1.0, 0.5),
        unproject(1.0, 1.0, 0.5),
        unproject(1.0, -1.0, 0.5),
        unproject(-1.0, -1.0, 0.5),
    ];
    let scaled: [Vec3; 4] = far_corners.map(|c| {
        let dir = (c - eye).normalize_or(Vec3::Z);
        eye + dir * frustum_depth
    });
    let mut out = Vec::with_capacity(16);
    for i in 0..4 {
        let next = (i + 1) % 4;
        out.push(Scene3dWireVertex {
            position: eye.to_array(),
            color,
        });
        out.push(Scene3dWireVertex {
            position: scaled[i].to_array(),
            color,
        });
        out.push(Scene3dWireVertex {
            position: scaled[i].to_array(),
            color,
        });
        out.push(Scene3dWireVertex {
            position: scaled[next].to_array(),
            color,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Gpu;
    use crate::working::WorkingFormat;
    use editor_types::scene3d::CameraViewPreset;

    fn solid_picture(gpu: &Gpu, rgba: [u8; 4], size: (u32, u32)) -> Picture {
        let pixels: Vec<u8> = (0..(size.0 * size.1)).flat_map(|_| rgba).collect();
        Picture::upload(&gpu.device, &gpu.queue, &pixels, size)
    }

    #[test]
    fn scene3d_renderer_builds_on_float16_and_float32_without_float32_blendable() {
        let gpu = Gpu::new(true).expect("GPU");
        let pool = TexturePool::default();
        let _r16 = Scene3dRenderer::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
            pool.clone(),
        );
        let no_blend = Gpu::without_features(true, wgpu::Features::FLOAT32_BLENDABLE)
            .expect("GPU without FLOAT32_BLENDABLE");
        let _r32 = Scene3dRenderer::new(
            &no_blend.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
            TexturePool::default(),
        );
        let pic = solid_picture(&gpu, [255, 64, 32, 255], (16, 16));
        let cam = Scene3dCamera {
            view: Mat4::IDENTITY.to_cols_array(),
            projection: Mat4::IDENTITY.to_cols_array(),
            view_proj: Mat4::IDENTITY.to_cols_array(),
            eye_world: [0.0, 0.0, -10.0],
            near_plane: 1.0,
            far_plane: 1000.0,
            focal_length_px: 100.0,
            dof_enabled: false,
            focus_distance: 100.0,
            aperture: 0.0,
            blur_level: 0.0,
            f_stop: 2.8,
            is_orthographic: false,
            view_preset: CameraViewPreset::ActiveCamera,
        };
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let out = _r16.render_bin(
            &gpu.device,
            &mut enc,
            (32, 32),
            &cam,
            &[Scene3dQuad::opaque(&pic, Mat4::IDENTITY, (2.0, 2.0))],
            &axis_gizmo_wireframe(Mat4::IDENTITY, 0.5),
        );
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        drop(out);
        assert_eq!(pool.live_bytes(), 0, "pool must leak zero textures");
    }

    #[test]
    fn gpu_01_and_gpu_10_scene3d_shader_blend_non_normal_and_hdr_without_float32_blendable() {
        use crate::working::pictures::{read_picture_rgba32f, upload_rgba32f_picture};
        let gpu = Gpu::without_features(true, wgpu::Features::FLOAT32_BLENDABLE)
            .expect("GPU without FLOAT32_BLENDABLE");
        let pool = TexturePool::default();
        let renderer = Scene3dRenderer::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
            pool.clone(),
        );
        let (w, h) = (16u32, 16u32);
        let (_, base_pic) = upload_rgba32f_picture(
            &gpu.device,
            &gpu.queue,
            w,
            h,
            &vec![[4.0, 2.0, 0.5, 1.0]; (w * h) as usize],
        );
        let (_, top_pic) = upload_rgba32f_picture(
            &gpu.device,
            &gpu.queue,
            w,
            h,
            &vec![[4.0, 0.5, 0.5, 1.0]; (w * h) as usize],
        );
        let cam = Scene3dCamera {
            view: Mat4::IDENTITY.to_cols_array(),
            projection: Mat4::IDENTITY.to_cols_array(),
            view_proj: Mat4::IDENTITY.to_cols_array(),
            eye_world: [0.0, 0.0, -10.0],
            near_plane: 0.1,
            far_plane: 100.0,
            focal_length_px: 100.0,
            dof_enabled: false,
            focus_distance: 10.0,
            aperture: 0.0,
            blur_level: 0.0,
            f_stop: 2.8,
            is_orthographic: true,
            view_preset: CameraViewPreset::ActiveCamera,
        };
        let render_pair = |blend_mode: u32, top_opacity: f32| -> [f32; 4] {
            let mut top = Scene3dQuad::opaque(
                &top_pic,
                Mat4::from_translation(glam::Vec3::Z * 0.2),
                (2.0, 2.0),
            );
            top.blend_mode = blend_mode;
            top.opacity = top_opacity;
            top.is_transparent = blend_mode != 0 || top_opacity < 1.0;
            let quads = [
                Scene3dQuad::opaque(
                    &base_pic,
                    Mat4::from_translation(glam::Vec3::Z * 0.5),
                    (2.0, 2.0),
                ),
                top,
            ];
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let out = renderer.render_bin(&gpu.device, &mut enc, (w, h), &cam, &quads, &[]);
            gpu.queue.submit([enc.finish()]);
            let px = read_picture_rgba32f(&gpu, &out, w, h);
            px[(h as usize / 2) * (w as usize) + (w as usize / 2)]
        };

        // Normal semi-transparent quad exercises COPY_DST + shader-blend ping-pong on !FLOAT32_BLENDABLE.
        let normal = render_pair(0, 0.5);
        assert!(
            (normal[0] - 4.0).abs() < 1e-3 && (normal[1] - 1.25).abs() < 1e-3,
            "normal shader-blend mismatch: {normal:?}"
        );
        // Screen (7): HDR > 1.0 must stay positive (>= max(base, src)), never invert to -8.0.
        let screen = render_pair(7, 1.0);
        assert!(
            screen[0] >= 4.0 && screen[1] >= 2.0 && screen[0].is_finite(),
            "HDR screen inverted or went negative: {screen:?}"
        );
        // Overlay (10): HDR > 1.0 must remain non-negative.
        let overlay = render_pair(10, 1.0);
        assert!(
            overlay[0] >= 0.0 && overlay[1] >= 0.0 && overlay[2] >= 0.0,
            "HDR overlay went negative: {overlay:?}"
        );
        // LinearDodge (9): additive > 1.0 preserved in Float32 (4.0 + 4.0 = 8.0).
        let add = render_pair(9, 1.0);
        assert!(
            (add[0] - 8.0).abs() < 1e-2,
            "Float32 LinearDodge must preserve > 1.0 HDR sum: {add:?}"
        );
        // Multiply (3): 2.0 * 0.5 = 1.0 on green, 0.5 * 0.5 = 0.25 on blue.
        let mul = render_pair(3, 1.0);
        assert!(
            (mul[1] - 1.0).abs() < 1e-2 && (mul[2] - 0.25).abs() < 1e-2,
            "Multiply blend mismatch: {mul:?}"
        );
        assert_eq!(pool.live_bytes(), 0, "pool must leak zero textures");
    }

    #[test]
    fn gpu_07_pbr_transparent_mesh_shader_blends_without_float32_blendable() {
        use crate::scene3d::gltf_pbr::{GpuMesh, PbrDrawItem, PbrMaterialParams};
        use crate::working::pictures::{read_picture_rgba32f, upload_rgba32f_picture};
        let gpu = Gpu::without_features(true, wgpu::Features::FLOAT32_BLENDABLE)
            .expect("GPU without FLOAT32_BLENDABLE");
        let pool = TexturePool::default();
        let renderer = Scene3dRenderer::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
            pool.clone(),
        );
        let (w, h) = (16u32, 16u32);
        let (_, bg_pic) = upload_rgba32f_picture(
            &gpu.device,
            &gpu.queue,
            w,
            h,
            &vec![[0.0, 1.0, 0.0, 1.0]; (w * h) as usize],
        );
        let cam = Scene3dCamera {
            view: Mat4::IDENTITY.to_cols_array(),
            projection: Mat4::IDENTITY.to_cols_array(),
            view_proj: Mat4::IDENTITY.to_cols_array(),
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
        let mesh = GpuMesh::quad(&gpu.device, 2.0, 2.0);
        let draw = PbrDrawItem {
            mesh: &mesh,
            index_range: 0..mesh.index_count,
            world_matrix: Mat4::from_translation(glam::Vec3::Z * 0.2),
            material: PbrMaterialParams {
                base_color: [1.0, 0.0, 0.0, 0.5],
                emissive: [1.0, 0.0, 0.0],
                metallic: 0.0,
                roughness: 1.0,
                opacity: 1.0,
                has_alpha: true,
                double_sided: true,
                unlit: true,
                casts_shadows: false,
                receives_shadows: false,
                ..Default::default()
            },
            base_color_view: None,
        };
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let mut target = renderer.begin_bin(&gpu.device, (w, h));
        renderer.draw_quads_into(
            &gpu.device,
            &mut enc,
            &mut target,
            &cam,
            &[Scene3dQuad::opaque(
                &bg_pic,
                Mat4::from_translation(glam::Vec3::Z * 0.5),
                (2.0, 2.0),
            )],
        );
        renderer.pbr.draw_meshes_into(
            &gpu.device,
            Some(&gpu.queue),
            &mut enc,
            &pool,
            &mut target,
            false,
            &cam,
            &[],
            &[draw],
            1.0,
        );
        let out = renderer.finalize_bin(&gpu.device, &mut enc, target, &cam);
        gpu.queue.submit([enc.finish()]);
        let px = read_picture_rgba32f(&gpu, &out, w, h);
        let c = px[(h as usize / 2) * (w as usize) + (w as usize / 2)];
        assert!(
            c[0] > 0.3 && c[1] > 0.3,
            "semi-transparent PBR mesh must blend over green background without FLOAT32_BLENDABLE: {c:?}"
        );
        drop(out);
        assert_eq!(pool.live_bytes(), 0);
    }
}
