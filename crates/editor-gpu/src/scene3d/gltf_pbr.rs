//! Cook-Torrance GGX PBR + studio IBL + shadow-atlas mesh renderer for extruded 3D text/shapes,
//! glTF 2.0 / GLB models, and lit 3D quads sharing [`crate::scene3d::Scene3dBinTarget`].

use crate::pool::TexturePool;
use crate::scene3d::extrude::{PbrVertex, compute_bounds};
use crate::scene3d::lights::{
    Scene3dShadingOptions, ShadowCaster, ShadowRenderer, pack_scene_light_uniforms,
};
use crate::scene3d::{Scene3dBinTarget, Scene3dCamera};
use crate::working::{self, WorkingFormat};
use editor_types::scene3d::{ExtrusionMaterial, ResolvedLight3D};
use glam::{Mat3, Mat4};
use std::ops::Range;
use wgpu::util::DeviceExt;

const PBR_LIT_WGSL: &str = include_str!("shaders/pbr_lit.wgsl");

/// GPU-resident vertex and index buffers for a triangle mesh (extruded vector/text, glTF primitive, or lit quad).
pub struct GpuMesh {
    pub vertex_buffer: wgpu::Buffer,
    pub index_buffer: wgpu::Buffer,
    pub index_count: u32,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
}

impl GpuMesh {
    pub fn upload(
        device: &wgpu::Device,
        label: &str,
        vertices: &[PbrVertex],
        indices: &[u32],
    ) -> Self {
        let vbytes = PbrVertex::pack_slice(vertices);
        let mut ibytes = Vec::with_capacity(indices.len() * 4);
        for &idx in indices {
            ibytes.extend_from_slice(&idx.to_le_bytes());
        }
        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: if vbytes.is_empty() {
                &[0u8; 48]
            } else {
                &vbytes
            },
            usage: wgpu::BufferUsages::VERTEX,
        });
        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: if ibytes.is_empty() {
                &[0u8; 12]
            } else {
                &ibytes
            },
            usage: wgpu::BufferUsages::INDEX,
        });
        let (bounds_min, bounds_max) = compute_bounds(vertices);
        Self {
            vertex_buffer,
            index_buffer,
            index_count: indices.len() as u32,
            bounds_min,
            bounds_max,
        }
    }

    /// Builds a 2-triangle quad centered at local origin `(0, 0, 0)` of dimensions `(width, height)`
    /// with outward normal `(0, 0, -1)` (facing default camera) and `[0, 1]^2` UVs.
    pub fn quad(device: &wgpu::Device, width: f32, height: f32) -> Self {
        let hw = width * 0.5;
        let hh = height * 0.5;
        let n = [0.0, 0.0, -1.0];
        let c = [1.0, 1.0, 1.0, 1.0];
        let verts = [
            PbrVertex {
                position: [-hw, -hh, 0.0],
                normal: n,
                uv: [0.0, 0.0],
                color: c,
            },
            PbrVertex {
                position: [hw, -hh, 0.0],
                normal: n,
                uv: [1.0, 0.0],
                color: c,
            },
            PbrVertex {
                position: [hw, hh, 0.0],
                normal: n,
                uv: [1.0, 1.0],
                color: c,
            },
            PbrVertex {
                position: [-hw, hh, 0.0],
                normal: n,
                uv: [0.0, 1.0],
                color: c,
            },
        ];
        let indices = [0u32, 3, 2, 0, 2, 1];
        Self::upload(device, "scene3d lit quad", &verts, &indices)
    }
}

/// PBR material properties for one mesh draw call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PbrMaterialParams {
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub ibl_intensity: f32,
    pub opacity: f32,
    pub emissive: [f32; 3],
    pub alpha_cutoff: f32,
    pub casts_shadows: bool,
    pub receives_shadows: bool,
    pub shadow_strength: f32,
    pub reflection: f32,
    pub fresnel_glass: bool,
    pub double_sided: bool,
    pub unlit: bool,
    /// True when the bound base-color texture (or source picture) can have alpha < 1.0.
    pub has_alpha: bool,
}

impl Default for PbrMaterialParams {
    fn default() -> Self {
        Self {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 0.0,
            roughness: 0.65,
            ibl_intensity: 0.35,
            opacity: 1.0,
            emissive: [0.0, 0.0, 0.0],
            alpha_cutoff: 1.0e-4,
            casts_shadows: true,
            receives_shadows: true,
            shadow_strength: 1.0,
            reflection: 0.0,
            fresnel_glass: false,
            double_sided: false,
            unlit: false,
            has_alpha: false,
        }
    }
}

impl From<&ExtrusionMaterial> for PbrMaterialParams {
    fn from(m: &ExtrusionMaterial) -> Self {
        let reflection = m.reflection.clamp(0.0, 4.0) as f32;
        Self {
            base_color: [
                m.base_color[0] as f32,
                m.base_color[1] as f32,
                m.base_color[2] as f32,
                m.base_color[3] as f32,
            ],
            metallic: m.metallic.clamp(0.0, 1.0) as f32,
            roughness: m.roughness.clamp(0.04, 1.0) as f32,
            ibl_intensity: if m.accepts_lights { 0.4 } else { 0.0 },
            opacity: 1.0,
            emissive: [
                m.emissive[0] as f32,
                m.emissive[1] as f32,
                m.emissive[2] as f32,
            ],
            alpha_cutoff: 1.0e-4,
            casts_shadows: m.casts_shadows,
            receives_shadows: m.receives_shadows,
            shadow_strength: m.shadow_strength.clamp(0.0, 1.0) as f32,
            reflection,
            fresnel_glass: reflection > 1e-5 && m.base_color[3] < 0.999,
            double_sided: false,
            unlit: !m.accepts_lights,
            has_alpha: m.base_color[3] < 0.999,
        }
    }
}

/// One mesh sub-range draw submitted to [`PbrMeshRenderer`].
pub struct PbrDrawItem<'a> {
    pub mesh: &'a GpuMesh,
    pub index_range: Range<u32>,
    pub world_matrix: Mat4,
    pub material: PbrMaterialParams,
    /// Optional base-color texture view (`None` binds a pooled 1x1 white texel).
    pub base_color_view: Option<&'a wgpu::TextureView>,
    /// Use `ClampToEdge` addressing (for 3D layer quads) instead of `Repeat` (for tiled glTF UVs).
    pub clamp_uv: bool,
}

/// Computes the inverse-transpose normal matrix (packed in a 4x4) for transforming local normals
/// into world space even under non-uniform scaling.
pub fn normal_matrix_from_model(model: Mat4) -> Mat4 {
    let m3 = Mat3::from_mat4(model);
    let det = m3.determinant();
    let n3 = if det.abs() > 1e-8 {
        m3.inverse().transpose()
    } else {
        Mat3::IDENTITY
    };
    Mat4::from_mat3(n3)
}

fn pack_draw_uniforms(world_matrix: Mat4, mat: &PbrMaterialParams) -> Vec<u8> {
    let normal_mat = normal_matrix_from_model(world_matrix);
    let mut out = Vec::with_capacity(208);
    let push = |buf: &mut Vec<u8>, vals: &[f32]| {
        for &v in vals {
            buf.extend_from_slice(&v.to_le_bytes());
        }
    };
    push(&mut out, &world_matrix.to_cols_array());
    push(&mut out, &normal_mat.to_cols_array());
    push(&mut out, &mat.base_color);
    push(
        &mut out,
        &[mat.metallic, mat.roughness, mat.ibl_intensity, mat.opacity],
    );
    push(
        &mut out,
        &[
            mat.emissive[0],
            mat.emissive[1],
            mat.emissive[2],
            mat.alpha_cutoff,
        ],
    );
    push(
        &mut out,
        &[
            if mat.receives_shadows { 1.0 } else { 0.0 },
            if mat.double_sided { 1.0 } else { 0.0 },
            if mat.unlit { 1.0 } else { 0.0 },
            mat.shadow_strength.clamp(0.0, 1.0),
        ],
    );
    push(
        &mut out,
        &[
            mat.reflection.clamp(0.0, 4.0),
            if mat.fresnel_glass { 1.0 } else { 0.0 },
            0.0,
            0.0,
        ],
    );
    debug_assert_eq!(out.len(), 208);
    out
}

/// GPU Cook-Torrance GGX PBR + IBL + 3x3 PCF shadow-atlas renderer.
/// Uses [`TexturePool`] exclusively for all temporary shadow maps and fallback textures (zero `.create_texture(` calls).
pub struct PbrMeshRenderer {
    format: wgpu::TextureFormat,
    shadow_renderer: ShadowRenderer,
    scene_bgl: wgpu::BindGroupLayout,
    draw_bgl: wgpu::BindGroupLayout,
    blend_bgl: wgpu::BindGroupLayout,
    texture_sampler: wgpu::Sampler,
    clamp_sampler: wgpu::Sampler,
    opaque_pipeline: wgpu::RenderPipeline,
    transparent_hw_pipeline: Option<wgpu::RenderPipeline>,
    transparent_blend_pipeline: wgpu::RenderPipeline,
}

impl PbrMeshRenderer {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, working: WorkingFormat) -> Self {
        let shadow_renderer = ShadowRenderer::new(device);
        let supports_hw_blend = working::blends(device, format);

        let texture_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("scene3d pbr base color repeat sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 16,
            ..Default::default()
        });
        let clamp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("scene3d pbr base color clamp sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 16,
            ..Default::default()
        });

        let scene_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene3d pbr scene bgl"),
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
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });

        let draw_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene3d pbr draw bgl"),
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

        let blend_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene3d pbr blend bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene3d pbr_lit"),
            source: wgpu::ShaderSource::Wgsl(working::shader_source(working, PBR_LIT_WGSL)),
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene3d pbr layout"),
            bind_group_layouts: &[Some(&scene_bgl), Some(&draw_bgl)],
            immediate_size: 0,
        });
        let blend_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene3d pbr blend layout"),
            bind_group_layouts: &[Some(&scene_bgl), Some(&draw_bgl), Some(&blend_bgl)],
            immediate_size: 0,
        });

        let opaque_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("scene3d pbr opaque"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(PbrVertex::vertex_buffer_layout())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_pbr"),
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
                label: Some("scene3d pbr transparent hw"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(PbrVertex::vertex_buffer_layout())],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_pbr"),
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

        let transparent_blend_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("scene3d pbr transparent shader blend"),
                layout: Some(&blend_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(PbrVertex::vertex_buffer_layout())],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_pbr_blend"),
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
            shadow_renderer,
            scene_bgl,
            draw_bgl,
            blend_bgl,
            texture_sampler,
            clamp_sampler,
            opaque_pipeline,
            transparent_hw_pipeline,
            transparent_blend_pipeline,
        }
    }

    /// Renders shadow maps (into a pooled `Depth32Float` shadow atlas) and then draws all
    /// `draws` into `target` with Cook-Torrance GGX PBR + IBL + 3x3 PCF shadow sampling.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_meshes_into(
        &self,
        device: &wgpu::Device,
        queue: Option<&wgpu::Queue>,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        target: &mut Scene3dBinTarget,
        clear_target: bool,
        camera: &Scene3dCamera,
        lights: &[ResolvedLight3D],
        draws: &[PbrDrawItem<'_>],
        global_ibl_scale: f32,
    ) {
        self.draw_meshes_into_with_options(
            device,
            queue,
            encoder,
            pool,
            target,
            clear_target,
            camera,
            lights,
            draws,
            global_ibl_scale,
            Scene3dShadingOptions::legacy(),
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_meshes_into_with_options(
        &self,
        device: &wgpu::Device,
        _queue: Option<&wgpu::Queue>,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        target: &mut Scene3dBinTarget,
        clear_target: bool,
        camera: &Scene3dCamera,
        lights: &[ResolvedLight3D],
        draws: &[PbrDrawItem<'_>],
        global_ibl_scale: f32,
        shading: Scene3dShadingOptions,
    ) {
        if draws.is_empty() {
            if clear_target {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("scene3d pbr empty clear"),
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
            }
            return;
        }

        // 1. Render pooled shadow atlas for all shadow-casting meshes.
        let casters: Vec<ShadowCaster<'_>> = draws
            .iter()
            .filter(|d| {
                d.material.casts_shadows && d.material.opacity > 1e-3 && !d.index_range.is_empty()
            })
            .map(|d| ShadowCaster {
                vertex_buffer: &d.mesh.vertex_buffer,
                index_buffer: &d.mesh.index_buffer,
                index_range: d.index_range.clone(),
                world_matrix: d.world_matrix,
            })
            .collect();

        let (atlas, shadow_slots) = self
            .shadow_renderer
            .render_shadow_atlas(device, encoder, pool, lights, &casters);

        // 2. Pack scene light uniforms & bind group.
        let scene_bytes = pack_scene_light_uniforms(
            camera,
            lights,
            &shadow_slots,
            &atlas,
            global_ibl_scale,
            shading,
        );
        let scene_ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("scene3d pbr scene uniform"),
            contents: &scene_bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let scene_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene3d pbr scene bg"),
            layout: &self.scene_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: scene_ubuf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(atlas.depth.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(
                        self.shadow_renderer.comparison_sampler(),
                    ),
                },
            ],
        });

        // 3. Pooled 1x1 white texture for untextured materials (zero direct `.create_texture(` calls).
        // Always initialise via a render-pass clear on `encoder` (never `queue.write_texture`) so
        // recycling a 1x1 pooled texture within the same unsubmitted command buffer stays ordered.
        let needs_white = draws.iter().any(|d| d.base_color_view.is_none());
        let white_tex = needs_white.then(|| {
            let tex = pool.take(
                device,
                "scene3d pbr white 1x1",
                (1, 1),
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            );
            let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene3d pbr white 1x1 clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: tex.view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            tex
        });

        let mut opaque_draws: Vec<(usize, wgpu::BindGroup)> = Vec::new();
        let mut trans_draws: Vec<(usize, wgpu::BindGroup)> = Vec::new();

        for (idx, d) in draws.iter().enumerate() {
            if d.index_range.is_empty() || d.material.opacity <= 1e-5 {
                continue;
            }
            let view = match d.base_color_view {
                Some(v) => v,
                None => match white_tex.as_ref() {
                    Some(wt) => wt.view(),
                    None => continue,
                },
            };
            let ubytes = pack_draw_uniforms(d.world_matrix, &d.material);
            let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("scene3d pbr draw uniform"),
                contents: &ubytes,
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("scene3d pbr draw bg"),
                layout: &self.draw_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: ubuf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(if d.clamp_uv {
                            &self.clamp_sampler
                        } else {
                            &self.texture_sampler
                        }),
                    },
                ],
            });
            let is_opaque = !d.material.has_alpha
                && d.material.opacity >= 0.999
                && d.material.base_color[3] >= 0.999;
            if is_opaque {
                opaque_draws.push((idx, bg));
            } else {
                trans_draws.push((idx, bg));
            }
        }

        let color_load = if clear_target {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            wgpu::LoadOp::Load
        };
        let depth_load = if clear_target {
            wgpu::LoadOp::Clear(1.0)
        } else {
            wgpu::LoadOp::Load
        };

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene3d pbr opaque pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target.color.view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: color_load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: target.depth.view(),
                    depth_ops: Some(wgpu::Operations {
                        load: depth_load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.opaque_pipeline);
            pass.set_bind_group(0, &scene_bg, &[]);
            for &(idx, ref bg) in &opaque_draws {
                let d = &draws[idx];
                pass.set_bind_group(1, bg, &[]);
                pass.set_vertex_buffer(0, d.mesh.vertex_buffer.slice(..));
                pass.set_index_buffer(d.mesh.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(d.index_range.clone(), 0, 0..1);
            }
        }

        if !trans_draws.is_empty() {
            // Sort transparent draws back-to-front in camera view space.
            let view_mat = Mat4::from_cols_array(&camera.view);
            trans_draws.sort_by(|a, b| {
                let da = &draws[a.0];
                let db = &draws[b.0];
                let ca = glam::Vec3::new(
                    (da.mesh.bounds_min[0] + da.mesh.bounds_max[0]) * 0.5,
                    (da.mesh.bounds_min[1] + da.mesh.bounds_max[1]) * 0.5,
                    (da.mesh.bounds_min[2] + da.mesh.bounds_max[2]) * 0.5,
                );
                let cb = glam::Vec3::new(
                    (db.mesh.bounds_min[0] + db.mesh.bounds_max[0]) * 0.5,
                    (db.mesh.bounds_min[1] + db.mesh.bounds_max[1]) * 0.5,
                    (db.mesh.bounds_min[2] + db.mesh.bounds_max[2]) * 0.5,
                );
                let za = view_mat
                    .transform_point3(da.world_matrix.transform_point3(ca))
                    .z;
                let zb = view_mat
                    .transform_point3(db.world_matrix.transform_point3(cb))
                    .z;
                zb.total_cmp(&za).then_with(|| a.0.cmp(&b.0))
            });

            if let Some(ref trans_pipe) = self.transparent_hw_pipeline {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("scene3d pbr transparent pass"),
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
                pass.set_bind_group(0, &scene_bg, &[]);
                for &(idx, ref bg) in &trans_draws {
                    let d = &draws[idx];
                    pass.set_bind_group(1, bg, &[]);
                    pass.set_vertex_buffer(0, d.mesh.vertex_buffer.slice(..));
                    pass.set_index_buffer(d.mesh.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(d.index_range.clone(), 0, 0..1);
                }
            } else {
                // Shader-blend ping-pong fallback when fixed-function blending is unavailable
                // (e.g. Rgba32Float without FLOAT32_BLENDABLE).
                let color_usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST;
                for &(idx, ref bg) in &trans_draws {
                    let d = &draws[idx];
                    let next_color = pool.take(
                        device,
                        "scene3d pbr blend pingpong",
                        target.size,
                        self.format,
                        color_usage,
                    );
                    encoder.copy_texture_to_texture(
                        target.color.texture().as_image_copy(),
                        next_color.texture().as_image_copy(),
                        target.color.texture().size(),
                    );
                    let blend_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("scene3d pbr blend bg"),
                        layout: &self.blend_bgl,
                        entries: &[wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(target.color.view()),
                        }],
                    });
                    {
                        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("scene3d pbr shader blend pass"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: next_color.view(),
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Load,
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            depth_stencil_attachment: Some(
                                wgpu::RenderPassDepthStencilAttachment {
                                    view: target.depth.view(),
                                    depth_ops: Some(wgpu::Operations {
                                        load: wgpu::LoadOp::Load,
                                        store: wgpu::StoreOp::Store,
                                    }),
                                    stencil_ops: None,
                                },
                            ),
                            ..Default::default()
                        });
                        pass.set_pipeline(&self.transparent_blend_pipeline);
                        pass.set_bind_group(0, &scene_bg, &[]);
                        pass.set_bind_group(1, bg, &[]);
                        pass.set_bind_group(2, &blend_bg, &[]);
                        pass.set_vertex_buffer(0, d.mesh.vertex_buffer.slice(..));
                        pass.set_index_buffer(
                            d.mesh.index_buffer.slice(..),
                            wgpu::IndexFormat::Uint32,
                        );
                        pass.draw_indexed(d.index_range.clone(), 0, 0..1);
                    }
                    target.color = next_color;
                }
            }
        }

        // Explicitly drop pooled textures so TexturePool returns to 0 live bytes immediately.
        drop(white_tex);
        drop(atlas);
    }
}
