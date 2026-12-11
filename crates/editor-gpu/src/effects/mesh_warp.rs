//! GPU tessellated bicubic Mesh Warp and 12-point Coons Bezier Warp renderer.
//!
//! Renders through [`TexturePool`] (zero unpooled texture allocations) supporting both
//! `Rgba16Float` and `Rgba32Float` targets, with exact 0-error pass-through on identity grids.

use crate::compositing::Picture;
use crate::pool::{PooledTexture, TexturePool};
use crate::working::{self, WorkingFormat};
use std::sync::Mutex;

pub const MESH_WARP_WGSL: &str = include_str!("wgsl/mesh_warp.wgsl");
pub const MESH_WARP_UNIFORM_BYTES: u64 = 112;

/// One vertex of a tessellated warp patch (`[0, 1] x [0, 1]` destination & source UV).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshWarpGpuVertex {
    pub dst_pos: [f32; 2],
    pub src_uv: [f32; 2],
}

/// 12-point Bezier Warp control points ordered around the boundary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BezierWarpGpuParams {
    pub points: [[f32; 2]; 12],
    pub opacity: f32,
    pub is_identity: bool,
    pub subdivisions: u32,
}

struct MeshWarpCache {
    vertex_buf: Option<wgpu::Buffer>,
    vertex_cap_bytes: u64,
    index_buf: Option<wgpu::Buffer>,
    index_cap_bytes: u64,
    bezier_grid_sub: u32,
    bezier_vb: Option<wgpu::Buffer>,
    bezier_ib: Option<wgpu::Buffer>,
    bezier_index_count: u32,
}

pub struct MeshWarpRenderer {
    format: wgpu::TextureFormat,
    pool: TexturePool,
    bgl: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    cache: Mutex<MeshWarpCache>,
}

impl MeshWarpRenderer {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
        pool: TexturePool,
    ) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mesh-warp-shader"),
            source: wgpu::ShaderSource::Wgsl(working::shader_source(working, MESH_WARP_WGSL)),
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mesh-warp-bgl"),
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
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(MESH_WARP_UNIFORM_BYTES),
                    },
                    count: None,
                },
            ],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh-warp-layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        let attrs = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 8,
                shader_location: 1,
            },
        ];

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mesh-warp-pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_warp"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 16,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attrs,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_warp"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mesh-warp-uniforms"),
            size: MESH_WARP_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            format,
            pool,
            bgl,
            pipeline,
            uniform_buf,
            cache: Mutex::new(MeshWarpCache {
                vertex_buf: None,
                vertex_cap_bytes: 0,
                index_buf: None,
                index_cap_bytes: 0,
                bezier_grid_sub: 0,
                bezier_vb: None,
                bezier_ib: None,
                bezier_index_count: 0,
            }),
        }
    }

    /// Renders a pre-tessellated bicubic Mesh Warp into a pooled target texture.
    #[allow(clippy::too_many_arguments)]
    pub fn render_mesh(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        output_size: (u32, u32),
        vertices: &[MeshWarpGpuVertex],
        indices: &[u32],
        opacity: f32,
        is_identity: bool,
    ) -> Result<PooledTexture, String> {
        let w = output_size.0.max(1);
        let h = output_size.1.max(1);
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let out_tex = self
            .pool
            .take(device, "mesh-warp-out", (w, h), self.format, usage);

        if vertices.is_empty() || indices.is_empty() {
            return Ok(out_tex);
        }

        let uniform_bytes = pack_uniforms(&[[0.0; 2]; 12], opacity, false, is_identity);
        queue.write_buffer(&self.uniform_buf, 0, &uniform_bytes);

        let mut vbytes = Vec::with_capacity(vertices.len() * 16);
        for v in vertices {
            vbytes.extend_from_slice(&v.dst_pos[0].to_le_bytes());
            vbytes.extend_from_slice(&v.dst_pos[1].to_le_bytes());
            vbytes.extend_from_slice(&v.src_uv[0].to_le_bytes());
            vbytes.extend_from_slice(&v.src_uv[1].to_le_bytes());
        }
        let mut ibytes = Vec::with_capacity(indices.len() * 4);
        for &idx in indices {
            ibytes.extend_from_slice(&idx.to_le_bytes());
        }

        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mesh-warp-bg"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source.level(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.uniform_buf.as_entire_binding(),
                },
            ],
        });

        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let vb_need = (vbytes.len() as u64).max(16);
        if cache.vertex_buf.is_none() || cache.vertex_cap_bytes < vb_need {
            let cap = vb_need.next_power_of_two().max(4096);
            cache.vertex_buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("mesh-warp-vb"),
                size: cap,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            cache.vertex_cap_bytes = cap;
        }
        let ib_need = (ibytes.len() as u64).max(12);
        if cache.index_buf.is_none() || cache.index_cap_bytes < ib_need {
            let cap = ib_need.next_power_of_two().max(4096);
            cache.index_buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("mesh-warp-ib"),
                size: cap,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            cache.index_cap_bytes = cap;
        }
        let Some(ref vb) = cache.vertex_buf else {
            return Err("mesh warp vertex buffer missing".to_string());
        };
        let Some(ref ib) = cache.index_buf else {
            return Err("mesh warp index buffer missing".to_string());
        };
        queue.write_buffer(vb, 0, &vbytes);
        queue.write_buffer(ib, 0, &ibytes);

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mesh-warp-pass"),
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
            pass.set_vertex_buffer(0, vb.slice(0..vbytes.len() as u64));
            pass.set_index_buffer(ib.slice(0..ibytes.len() as u64), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..indices.len() as u32, 0, 0..1);
        }

        Ok(out_tex)
    }

    /// Evaluates and renders a 12-point Bezier Warp directly on the GPU vertex shader
    /// using a cached unit-grid tessellation buffer.
    pub fn render_bezier(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        output_size: (u32, u32),
        params: &BezierWarpGpuParams,
    ) -> Result<PooledTexture, String> {
        let w = output_size.0.max(1);
        let h = output_size.1.max(1);
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let out_tex = self
            .pool
            .take(device, "bezier-warp-out", (w, h), self.format, usage);

        let sub = params.subdivisions.clamp(1, 128);
        let uniform_bytes = pack_uniforms(&params.points, params.opacity, true, params.is_identity);
        queue.write_buffer(&self.uniform_buf, 0, &uniform_bytes);

        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bezier-warp-bg"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source.level(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.uniform_buf.as_entire_binding(),
                },
            ],
        });

        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if cache.bezier_grid_sub != sub || cache.bezier_vb.is_none() || cache.bezier_ib.is_none() {
            let mut vbytes = Vec::with_capacity(((sub + 1) * (sub + 1) * 16) as usize);
            for iy in 0..=sub {
                let v = (iy as f32) / (sub as f32);
                for ix in 0..=sub {
                    let u = (ix as f32) / (sub as f32);
                    vbytes.extend_from_slice(&u.to_le_bytes());
                    vbytes.extend_from_slice(&v.to_le_bytes());
                    vbytes.extend_from_slice(&u.to_le_bytes());
                    vbytes.extend_from_slice(&v.to_le_bytes());
                }
            }
            let stride = sub + 1;
            let mut ibytes = Vec::with_capacity((sub * sub * 24) as usize);
            for iy in 0..sub {
                for ix in 0..sub {
                    let i00 = iy * stride + ix;
                    let i10 = i00 + 1;
                    let i01 = i00 + stride;
                    let i11 = i01 + 1;
                    for idx in [i00, i10, i11, i00, i11, i01] {
                        ibytes.extend_from_slice(&idx.to_le_bytes());
                    }
                }
            }
            let vb = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("bezier-warp-unit-vb"),
                size: vbytes.len() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let ib = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("bezier-warp-unit-ib"),
                size: ibytes.len() as u64,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&vb, 0, &vbytes);
            queue.write_buffer(&ib, 0, &ibytes);
            cache.bezier_vb = Some(vb);
            cache.bezier_ib = Some(ib);
            cache.bezier_grid_sub = sub;
            cache.bezier_index_count = sub * sub * 6;
        }

        let Some(ref vb) = cache.bezier_vb else {
            return Err("bezier warp vertex buffer missing".to_string());
        };
        let Some(ref ib) = cache.bezier_ib else {
            return Err("bezier warp index buffer missing".to_string());
        };

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("bezier-warp-pass"),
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
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..cache.bezier_index_count, 0, 0..1);

        Ok(out_tex)
    }
}

fn pack_uniforms(
    points: &[[f32; 2]; 12],
    opacity: f32,
    use_bezier: bool,
    is_identity: bool,
) -> [u8; MESH_WARP_UNIFORM_BYTES as usize] {
    let mut words = [0.0_f32; 28];
    for i in 0..12 {
        words[i * 2] = points[i][0];
        words[i * 2 + 1] = points[i][1];
    }
    words[24] = opacity.clamp(0.0, 1.0);
    words[25] = if use_bezier { 1.0 } else { 0.0 };
    words[26] = if is_identity { 1.0 } else { 0.0 };
    words[27] = 0.0;
    let mut bytes = [0u8; MESH_WARP_UNIFORM_BYTES as usize];
    for (i, w) in words.iter().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    bytes
}
