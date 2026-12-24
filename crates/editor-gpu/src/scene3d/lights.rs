//! Shadow-map rendering (2x2 pooled `Depth32Float` shadow atlas with slope/depth bias)
//! and GPU light uniform packing for Point, Spot, Directional, and Ambient 3D lights.

use crate::pool::{PooledTexture, TexturePool};
use crate::scene3d::extrude::PbrVertex;
use crate::scene3d::{Scene3dCamera, Scene3dWireVertex};
use editor_types::scene3d::{
    ExtrusionMaterial, Fog3dSettings, Light3DKind, ResolvedLight3D, srgb_to_linear_f32,
};
use glam::{Mat3, Mat4, Vec3};
use std::ops::Range;
use wgpu::util::DeviceExt;

pub const SHADOW_MAP_WGSL: &str = include_str!("shaders/shadow_map.wgsl");

pub const SHADOW_UNIFORM_BYTES: u64 = 80;
pub const LIGHT_ENTRY_BYTES: u64 = 160;
pub const SCENE_LIGHT_UNIFORM_BYTES: u64 = 1424;
pub const DRAW_UNIFORM_BYTES: u64 = 240;

/// Maximum active 3D lights uploaded to the PBR fragment shader per 3D bin.
pub const MAX_GPU_LIGHTS: usize = 8;

/// Maximum simultaneous shadow-casting Spot/Directional lights packed into the 2x2 shadow atlas.
pub const MAX_SHADOW_MAPS: usize = 4;

/// Resolution of the pooled 2x2 shadow atlas (`1024x1024` per quadrant).
pub const SHADOW_ATLAS_SIZE: u32 = 2048;

/// Per-bin shading, color-space, and distance-fog controls for [`crate::scene3d::Scene3dRenderer`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scene3dShadingOptions {
    /// Compute lighting, blending, sky, fog, and DoF in unclamped linear light inside the 3D bin.
    pub linear_shading: bool,
    /// Decode sRGB input textures to linear inside 3D shaders (`linear_shading && !color_managed`).
    pub decode_srgb_input: bool,
    /// Encode linear bin output back to sRGB during finalization (`linear_shading && !color_managed`).
    pub encode_srgb_output: bool,
    /// When `encode_srgb_output` is true during mixed 2D+3D sub-frame motion blur, keep highlights
    /// above 1.0 unclamped through extended sRGB so `accum3d` recovers full linear HDR values.
    pub encode_srgb_unclamped: bool,
    /// Distance fog mode (`0` = off, `1` = linear, `2` = exponential).
    pub fog_mode: u32,
    /// Fog RGB color in the active shading space (decoded to linear when `decode_srgb_input`).
    pub fog_color: [f32; 3],
    /// Distance from camera where fog begins.
    pub fog_start: f32,
    /// Distance from camera where linear fog reaches 100% (or ~95% for exponential).
    pub fog_end: f32,
    /// Exponential fog density `k` (`1 - exp(-k * max(dist - start, 0))`).
    pub fog_density: f32,
}

impl Scene3dShadingOptions {
    pub fn legacy() -> Self {
        Self::default()
    }

    pub fn linear_srgb() -> Self {
        Self {
            linear_shading: true,
            decode_srgb_input: true,
            encode_srgb_output: true,
            ..Self::default()
        }
    }

    pub fn for_scene(linear_shading: bool, color_managed: bool) -> Self {
        if color_managed {
            // Colour-managed projects (e.g. ACEScg) are already scene-referred linear:
            // never apply sRGB decode/encode and never clamp HDR values above 1.0.
            Self {
                linear_shading: true,
                decode_srgb_input: false,
                encode_srgb_output: false,
                ..Self::default()
            }
        } else if linear_shading {
            Self::linear_srgb()
        } else {
            Self::legacy()
        }
    }

    pub fn with_fog(mut self, fog: Option<&Fog3dSettings>) -> Self {
        let Some(f) = fog else {
            return self;
        };
        let mut col = [f.color[0] as f32, f.color[1] as f32, f.color[2] as f32];
        if self.decode_srgb_input {
            col = [
                srgb_to_linear_f32(col[0]),
                srgb_to_linear_f32(col[1]),
                srgb_to_linear_f32(col[2]),
            ];
        }
        let start = f.start.max(0.0) as f32;
        let end = (f.end.max(f.start + 1.0)) as f32;
        let density = f
            .density
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(|d| d as f32)
            .unwrap_or_else(|| 3.0 / (end - start).max(1.0));
        self.fog_mode = f.mode.gpu_id();
        self.fog_color = col;
        self.fog_start = start;
        self.fog_end = end;
        self.fog_density = density;
        self
    }
}

/// Per-light pooled `Depth32Float` shadow maps returned to [`TexturePool`] immediately on drop.
/// Each active shadow slot is allocated at the exact resolution requested by its light (clamped to
/// adapter limits); unused binding slots reuse slot 0 (or a single shared 4x4 dummy when no
/// shadow-casting lights are active) so zero dummy clears run on normal shadow-lit frames.
pub struct ShadowAtlas {
    maps: Vec<PooledTexture>,
    pub slot_sizes: [(u32, u32); MAX_SHADOW_MAPS],
    pub total_bytes: u64,
    pub shadow_count: u32,
}

impl ShadowAtlas {
    pub fn slot_view(&self, slot: usize) -> &wgpu::TextureView {
        self.maps.get(slot).unwrap_or(&self.maps[0]).view()
    }

    fn matches_resolutions(&self, expected: &[u32]) -> bool {
        self.maps.len() == expected.len()
            && self
                .maps
                .iter()
                .zip(expected.iter())
                .all(|(m, &res)| m.texture().width() == res && m.texture().height() == res)
    }
}

/// One mesh draw submitted to the depth-only shadow-map pass.
pub struct ShadowCaster<'a> {
    pub vertex_buffer: &'a wgpu::Buffer,
    pub index_buffer: &'a wgpu::Buffer,
    pub index_range: Range<u32>,
    pub world_matrix: Mat4,
    pub crop_bounds: [f32; 4],
}

/// Depth-only shadow-atlas pass renderer backed exclusively by [`TexturePool`].
pub struct ShadowRenderer {
    shadow_bgl: wgpu::BindGroupLayout,
    shadow_pipeline: wgpu::RenderPipeline,
    comparison_sampler: wgpu::Sampler,
}

impl ShadowRenderer {
    pub fn new(device: &wgpu::Device) -> Self {
        let shadow_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene3d shadow bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("scene3d shadow_map"),
            source: wgpu::ShaderSource::Wgsl(SHADOW_MAP_WGSL.into()),
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene3d shadow layout"),
            bind_group_layouts: &[Some(&shadow_bgl)],
            immediate_size: 0,
        });

        let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("scene3d shadow depth pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(PbrVertex::shadow_vertex_buffer_layout())],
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
                bias: wgpu::DepthBiasState {
                    constant: 2,
                    slope_scale: 2.0,
                    clamp: 0.0,
                },
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            multiview_mask: None,
            cache: None,
        });

        let comparison_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("scene3d shadow pcf sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });

        Self {
            shadow_bgl,
            shadow_pipeline,
            comparison_sampler,
        }
    }

    pub fn comparison_sampler(&self) -> &wgpu::Sampler {
        &self.comparison_sampler
    }

    /// Renders up to [`MAX_SHADOW_MAPS`] shadow-casting Spot/Directional lights into per-light
    /// pooled `Depth32Float` 2D textures at each light's requested resolution (up to 4096, clamped
    /// to adapter limits) so one high-resolution light does not multiply VRAM for other lights.
    pub fn render_shadow_atlas(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        lights: &[ResolvedLight3D],
        casters: &[ShadowCaster<'_>],
    ) -> (ShadowAtlas, [i32; MAX_GPU_LIGHTS]) {
        self.render_shadow_atlas_reusing(device, encoder, pool, lights, casters, None)
    }

    /// Like [`Self::render_shadow_atlas`], reusing an existing [`ShadowAtlas`] in place whenever
    /// its slot count and per-slot resolutions match (avoiding pool eviction across sub-frame
    /// motion-blur samples).
    pub fn render_shadow_atlas_reusing(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        lights: &[ResolvedLight3D],
        casters: &[ShadowCaster<'_>],
        reuse: Option<ShadowAtlas>,
    ) -> (ShadowAtlas, [i32; MAX_GPU_LIGHTS]) {
        let mut slots = [-1i32; MAX_GPU_LIGHTS];
        let mut shadow_lights: Vec<(usize, Mat4, u32)> = Vec::new();

        for (i, light) in lights.iter().take(MAX_GPU_LIGHTS).enumerate() {
            if light.casts_shadows
                && light.kind.supports_shadows()
                && light.intensity > 1e-5
                && shadow_lights.len() < MAX_SHADOW_MAPS
            {
                let slot = shadow_lights.len() as i32;
                slots[i] = slot;
                shadow_lights.push((
                    i,
                    Mat4::from_cols_array(&light.shadow_view_proj),
                    light.shadow_resolution,
                ));
            }
        }

        let depth_usage =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;

        if shadow_lights.is_empty() || casters.is_empty() {
            let maps = match reuse {
                Some(prev) if prev.matches_resolutions(&[4]) => prev.maps,
                _ => vec![pool.take(
                    device,
                    "scene3d shadow dummy",
                    (4, 4),
                    wgpu::TextureFormat::Depth32Float,
                    depth_usage,
                )],
            };
            {
                let _clear_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("scene3d shadow dummy clear"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: maps[0].view(),
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
            }
            return (
                ShadowAtlas {
                    maps,
                    slot_sizes: [(4, 4); MAX_SHADOW_MAPS],
                    total_bytes: 0,
                    shadow_count: 0,
                },
                [-1i32; MAX_GPU_LIGHTS],
            );
        }

        let adapter_max = device.limits().max_texture_dimension_2d.clamp(256, 4096);
        let mut slot_sizes = [(4u32, 4u32); MAX_SHADOW_MAPS];
        let mut required_res = Vec::with_capacity(shadow_lights.len());
        let mut total_bytes = 0u64;
        for (slot_idx, &(_, _, req_res)) in shadow_lights.iter().enumerate() {
            let res = req_res.clamp(256, adapter_max);
            slot_sizes[slot_idx] = (res, res);
            required_res.push(res);
            total_bytes += u64::from(res) * u64::from(res) * 4;
        }
        let maps = match reuse {
            Some(prev) if prev.matches_resolutions(&required_res) => prev.maps,
            _ => required_res
                .iter()
                .map(|&res| {
                    pool.take(
                        device,
                        "scene3d shadow map",
                        (res, res),
                        wgpu::TextureFormat::Depth32Float,
                        depth_usage,
                    )
                })
                .collect(),
        };

        let mut draw_bgs: Vec<Vec<wgpu::BindGroup>> = Vec::with_capacity(shadow_lights.len());
        for &(_, light_vp, _) in &shadow_lights {
            let mut per_light = Vec::with_capacity(casters.len());
            for caster in casters {
                let mvp = light_vp * caster.world_matrix;
                let mut bytes = Vec::with_capacity(SHADOW_UNIFORM_BYTES as usize);
                for f in mvp.to_cols_array().into_iter().chain(caster.crop_bounds) {
                    bytes.extend_from_slice(&f.to_le_bytes());
                }
                let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("scene3d shadow mvp"),
                    contents: &bytes,
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("scene3d shadow bg"),
                    layout: &self.shadow_bgl,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: ubuf.as_entire_binding(),
                    }],
                });
                per_light.push(bg);
            }
            draw_bgs.push(per_light);
        }

        for (slot_idx, per_light) in draw_bgs.iter().enumerate() {
            let res = slot_sizes[slot_idx].0;
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene3d shadow layer pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: maps[slot_idx].view(),
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.shadow_pipeline);
            pass.set_viewport(0.0, 0.0, res as f32, res as f32, 0.0, 1.0);
            pass.set_scissor_rect(0, 0, res, res);

            for (caster, bg) in casters.iter().zip(per_light.iter()) {
                if caster.index_range.is_empty() {
                    continue;
                }
                pass.set_bind_group(0, bg, &[]);
                pass.set_vertex_buffer(0, caster.vertex_buffer.slice(..));
                pass.set_index_buffer(caster.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(caster.index_range.clone(), 0, 0..1);
            }
        }

        (
            ShadowAtlas {
                maps,
                slot_sizes,
                total_bytes,
                shadow_count: shadow_lights.len() as u32,
            },
            slots,
        )
    }
}

/// Returns the `[u_offset, v_offset, u_scale, v_scale]` rect inside the 2x2 shadow atlas for `slot`.
pub fn shadow_atlas_quadrant_rect(slot: i32) -> [f32; 4] {
    match slot {
        0 => [0.0, 0.0, 0.5, 0.5],
        1 => [0.5, 0.0, 0.5, 0.5],
        2 => [0.0, 0.5, 0.5, 0.5],
        3 => [0.5, 0.5, 0.5, 0.5],
        _ => [0.0, 0.0, 1.0, 1.0],
    }
}

/// Packs `SceneLightUniforms` (1424 bytes, 16-byte aligned) matching `shaders/pbr_lit.wgsl`.
pub fn pack_scene_light_uniforms(
    camera: &Scene3dCamera,
    lights: &[ResolvedLight3D],
    shadow_slots: &[i32; MAX_GPU_LIGHTS],
    atlas: &ShadowAtlas,
    global_ibl_scale: f32,
    shading: Scene3dShadingOptions,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(SCENE_LIGHT_UNIFORM_BYTES as usize);
    let push_f32s = |buf: &mut Vec<u8>, vals: &[f32]| {
        for &v in vals {
            buf.extend_from_slice(&v.to_le_bytes());
        }
    };

    // view_proj (64 bytes)
    push_f32s(&mut out, &camera.view_proj);
    // eye_and_ibl (16 bytes)
    push_f32s(
        &mut out,
        &[
            camera.eye_world[0],
            camera.eye_world[1],
            camera.eye_world[2],
            global_ibl_scale.max(0.0),
        ],
    );
    // counts_and_atlas (16 bytes)
    let active_count = lights.len().min(MAX_GPU_LIGHTS) as f32;
    let inv_w = 1.0 / (atlas.slot_sizes[0].0.max(1) as f32);
    let inv_h = 1.0 / (atlas.slot_sizes[0].1.max(1) as f32);
    let has_atlas = if atlas.shadow_count > 0 { 1.0 } else { 0.0 };
    push_f32s(&mut out, &[active_count, inv_w, inv_h, has_atlas]);
    // shading_flags (16 bytes)
    push_f32s(
        &mut out,
        &[
            if shading.decode_srgb_input { 1.0 } else { 0.0 },
            if shading.linear_shading { 1.0 } else { 0.0 },
            0.0,
            0.0,
        ],
    );
    // fog_color_mode (16 bytes)
    push_f32s(
        &mut out,
        &[
            shading.fog_color[0],
            shading.fog_color[1],
            shading.fog_color[2],
            shading.fog_mode as f32,
        ],
    );
    // fog_params (16 bytes)
    push_f32s(
        &mut out,
        &[shading.fog_start, shading.fog_end, shading.fog_density, 0.0],
    );

    // 8 x LightEntry (8 * 160 = 1280 bytes)
    for (i, &slot) in shadow_slots.iter().enumerate().take(MAX_GPU_LIGHTS) {
        if let Some(l) = lights.get(i) {
            let slot_inv_res = if slot >= 0 && (slot as usize) < MAX_SHADOW_MAPS {
                1.0 / (atlas.slot_sizes[slot as usize].0.max(1) as f32)
            } else {
                inv_w
            };
            let pcss = [
                l.shadow_pcss_light_size_uv,
                l.shadow_near,
                l.shadow_far,
                slot_inv_res,
            ];
            push_f32s(
                &mut out,
                &[
                    l.position[0],
                    l.position[1],
                    l.position[2],
                    l.kind.gpu_id() as f32,
                ],
            );
            push_f32s(
                &mut out,
                &[l.direction[0], l.direction[1], l.direction[2], l.intensity],
            );
            let light_rgb = if shading.decode_srgb_input {
                [
                    srgb_to_linear_f32(l.color[0]),
                    srgb_to_linear_f32(l.color[1]),
                    srgb_to_linear_f32(l.color[2]),
                ]
            } else {
                l.color
            };
            push_f32s(
                &mut out,
                &[
                    light_rgb[0],
                    light_rgb[1],
                    light_rgb[2],
                    l.falloff.gpu_id() as f32,
                ],
            );
            push_f32s(
                &mut out,
                &[
                    l.radius,
                    l.falloff_distance,
                    l.cone_cos_inner,
                    l.cone_cos_outer,
                ],
            );
            push_f32s(
                &mut out,
                &[
                    slot as f32,
                    l.shadow_darkness,
                    l.shadow_diffusion,
                    l.shadow_bias,
                ],
            );
            push_f32s(&mut out, &pcss);
            push_f32s(&mut out, &l.shadow_view_proj);
        } else {
            let zero = [0.0f32; 40];
            push_f32s(&mut out, &zero);
        }
    }

    debug_assert_eq!(out.len(), SCENE_LIGHT_UNIFORM_BYTES as usize);
    out
}

/// Caller-owned scratch slots held across sub-frame samples to avoid per-sample pool eviction.
pub struct PbrReuseScratch<'a> {
    pub shadow_atlas: &'a mut Option<ShadowAtlas>,
    pub white_tex: &'a mut Option<PooledTexture>,
}

impl From<&ExtrusionMaterial> for crate::scene3d::gltf_pbr::PbrMaterialParams {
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

/// Packs `DrawUniforms` (208 bytes, 16-byte aligned) matching `shaders/pbr_lit.wgsl`.
pub(super) fn pack_draw_uniforms(
    world_matrix: Mat4,
    mat: &crate::scene3d::gltf_pbr::PbrMaterialParams,
    crop: super::gltf_pbr::MeshCrop,
) -> Vec<u8> {
    let normal_mat = crate::scene3d::gltf_pbr::normal_matrix_from_model(world_matrix);
    let mut out = Vec::with_capacity(DRAW_UNIFORM_BYTES as usize);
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
    push(&mut out, &crop.bounds);
    push(&mut out, &crop.feather);
    debug_assert_eq!(out.len(), DRAW_UNIFORM_BYTES as usize);
    out
}

/// Builds wireframe preview lines for a 3D light gizmo (cone for Spot, rays for Directional/Point).
pub fn light_gizmo_wireframe(light: &ResolvedLight3D, length: f32) -> Vec<Scene3dWireVertex> {
    let origin = Vec3::from_array(light.position);
    let col = [
        light.color[0].clamp(0.2, 1.0),
        light.color[1].clamp(0.2, 1.0),
        light.color[2].clamp(0.2, 1.0),
        0.9,
    ];
    let mut out = Vec::new();
    match light.kind {
        Light3DKind::Spot => {
            let dir = Vec3::from_array(light.direction).normalize_or(Vec3::Z);
            let up_ref = if dir.y.abs() > 0.95 {
                Vec3::X
            } else {
                Vec3::NEG_Y
            };
            let right = dir.cross(up_ref).normalize_or(Vec3::X);
            let up = right.cross(dir).normalize_or(Vec3::NEG_Y);
            let half_angle = light.cone_cos_outer.clamp(-1.0, 1.0).acos();
            let radius = length * half_angle.tan().clamp(0.05, 2.0);
            let center = origin + dir * length;
            let segments = 12usize;
            for i in 0..segments {
                let a0 = (i as f32 / segments as f32) * std::f32::consts::TAU;
                let a1 = ((i + 1) as f32 / segments as f32) * std::f32::consts::TAU;
                let p0 = center + (right * a0.cos() + up * a0.sin()) * radius;
                let p1 = center + (right * a1.cos() + up * a1.sin()) * radius;
                out.push(Scene3dWireVertex {
                    position: p0.to_array(),
                    color: col,
                });
                out.push(Scene3dWireVertex {
                    position: p1.to_array(),
                    color: col,
                });
                if i % 3 == 0 {
                    out.push(Scene3dWireVertex {
                        position: origin.to_array(),
                        color: col,
                    });
                    out.push(Scene3dWireVertex {
                        position: p0.to_array(),
                        color: col,
                    });
                }
            }
        }
        Light3DKind::Directional => {
            // It has a direction and no place, so it is drawn on its way to the target.
            let tip = Vec3::from_array(light.target);
            let start = tip - Vec3::from_array(light.direction).normalize_or(Vec3::Z) * length;
            out.push(Scene3dWireVertex {
                position: start.to_array(),
                color: col,
            });
            out.push(Scene3dWireVertex {
                position: tip.to_array(),
                color: col,
            });
        }
        Light3DKind::Point => {
            let r = length * 0.15;
            for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                out.push(Scene3dWireVertex {
                    position: (origin - axis * r).to_array(),
                    color: col,
                });
                out.push(Scene3dWireVertex {
                    position: (origin + axis * r).to_array(),
                    color: col,
                });
            }
        }
        Light3DKind::Ambient => {}
    }
    out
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
