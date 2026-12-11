//! GPU renderer for ARAP-deformed Puppet Pin triangle meshes with per-vertex Overlap Z-depth.
//!
//! Supports both `Rgba16Float` and `Rgba32Float` working targets through [`TexturePool`]
//! (zero unpooled texture allocations), hardware `Depth32Float` overlap depth testing,
//! back-to-front triangle sorting, and premultiplied-space edge sampling for fringe-free alpha.

use crate::compositing::Picture;
use crate::pool::{PooledTexture, TexturePool};
use crate::working::{self, WorkingFormat};
use std::sync::Mutex;

pub const PUPPET_MESH_WGSL: &str = include_str!("wgsl/puppet_mesh.wgsl");
pub const PUPPET_UNIFORM_BYTES: u64 = 32;

/// One deformed Puppet mesh vertex submitted to [`PuppetRenderer`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PuppetGpuVertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub overlap_z: f32,
}

/// Draw options for [`PuppetRenderer::render`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PuppetRenderOptions {
    pub opacity: f32,
    pub alpha_cutoff: f32,
}

impl Default for PuppetRenderOptions {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            alpha_cutoff: 1.0e-4,
        }
    }
}

struct BufferCache {
    vertex_buf: Option<wgpu::Buffer>,
    vertex_cap_bytes: u64,
    index_buf: Option<wgpu::Buffer>,
    index_cap_bytes: u64,
}

pub struct PuppetRenderer {
    format: wgpu::TextureFormat,
    pool: TexturePool,
    supports_hw_blend: bool,
    mesh_bgl: wgpu::BindGroupLayout,
    unpremul_bgl: wgpu::BindGroupLayout,
    mesh_pipeline_direct: wgpu::RenderPipeline,
    mesh_pipeline_blend: Option<wgpu::RenderPipeline>,
    unpremul_pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    cache: Mutex<BufferCache>,
}

impl PuppetRenderer {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
        pool: TexturePool,
    ) -> Self {
        let supports_hw_blend = working::blends(device, format);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("puppet-mesh-shader"),
            source: wgpu::ShaderSource::Wgsl(working::shader_source(working, PUPPET_MESH_WGSL)),
        });

        let mesh_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("puppet-mesh-bgl"),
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
                        min_binding_size: wgpu::BufferSize::new(PUPPET_UNIFORM_BYTES),
                    },
                    count: None,
                },
            ],
        });

        let unpremul_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("puppet-unpremul-bgl"),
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

        let vertex_attrs = [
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
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32,
                offset: 16,
                shader_location: 2,
            },
        ];

        let mesh_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("puppet-mesh-layout"),
            bind_group_layouts: &[Some(&mesh_bgl)],
            immediate_size: 0,
        });

        let make_mesh_pipeline = |label: &str, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&mesh_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_mesh"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: 20,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &vertex_attrs,
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_mesh"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };

        let mesh_pipeline_direct = make_mesh_pipeline("puppet-mesh-direct", None);
        let mesh_pipeline_blend = if supports_hw_blend {
            Some(make_mesh_pipeline(
                "puppet-mesh-blend",
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            ))
        } else {
            None
        };

        let unpremul_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("puppet-unpremul-layout"),
            bind_group_layouts: &[Some(&unpremul_bgl)],
            immediate_size: 0,
        });
        let unpremul_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("puppet-unpremul"),
            layout: Some(&unpremul_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_unpremul"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_unpremul"),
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
            label: Some("puppet-mesh-uniforms"),
            size: PUPPET_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            format,
            pool,
            supports_hw_blend,
            mesh_bgl,
            unpremul_bgl,
            mesh_pipeline_direct,
            mesh_pipeline_blend,
            unpremul_pipeline,
            uniform_buf,
            cache: Mutex::new(BufferCache {
                vertex_buf: None,
                vertex_cap_bytes: 0,
                index_buf: None,
                index_cap_bytes: 0,
            }),
        }
    }

    /// Renders a deformed Puppet triangle mesh into a pooled straight-RGBA target texture.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        output_size: (u32, u32),
        vertices: &[PuppetGpuVertex],
        triangles: &[[u32; 3]],
        options: PuppetRenderOptions,
    ) -> Result<PooledTexture, String> {
        let w = output_size.0.max(1);
        let h = output_size.1.max(1);
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;

        let out_tex = self
            .pool
            .take(device, "puppet-mesh-out", (w, h), self.format, usage);

        if vertices.is_empty() || triangles.is_empty() {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("puppet-mesh-clear"),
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
            return Ok(out_tex);
        }

        // Compute depth normalization range across all vertices.
        let mut min_z = f32::INFINITY;
        let mut max_z = f32::NEG_INFINITY;
        for v in vertices {
            let z = if v.overlap_z.is_finite() {
                v.overlap_z
            } else {
                0.0
            };
            min_z = min_z.min(z);
            max_z = max_z.max(z);
        }
        if !min_z.is_finite() || !max_z.is_finite() {
            min_z = 0.0;
            max_z = 0.0;
        }
        let span = max_z - min_z;
        let inv_span = if span > 1e-5 { 1.0 / span } else { 0.0 };

        // Sort triangles back-to-front by mean overlap_z (lowest Z drawn first, highest Z last).
        let mut sorted_tris: Vec<([u32; 3], f32)> = triangles
            .iter()
            .filter_map(|&t| {
                let v0 = vertices.get(t[0] as usize)?;
                let v1 = vertices.get(t[1] as usize)?;
                let v2 = vertices.get(t[2] as usize)?;
                let mean_z = (v0.overlap_z + v1.overlap_z + v2.overlap_z) / 3.0;
                Some((t, if mean_z.is_finite() { mean_z } else { 0.0 }))
            })
            .collect();
        sorted_tris.sort_by(|a, b| a.1.total_cmp(&b.1));

        let mut vertex_bytes = Vec::with_capacity(vertices.len() * 20);
        for v in vertices {
            vertex_bytes.extend_from_slice(&v.pos[0].to_le_bytes());
            vertex_bytes.extend_from_slice(&v.pos[1].to_le_bytes());
            vertex_bytes.extend_from_slice(&v.uv[0].to_le_bytes());
            vertex_bytes.extend_from_slice(&v.uv[1].to_le_bytes());
            let z = if v.overlap_z.is_finite() {
                v.overlap_z
            } else {
                0.0
            };
            vertex_bytes.extend_from_slice(&z.to_le_bytes());
        }

        let mut index_bytes = Vec::with_capacity(sorted_tris.len() * 12);
        for (tri, _) in &sorted_tris {
            index_bytes.extend_from_slice(&tri[0].to_le_bytes());
            index_bytes.extend_from_slice(&tri[1].to_le_bytes());
            index_bytes.extend_from_slice(&tri[2].to_le_bytes());
        }
        let index_count = (sorted_tris.len() * 3) as u32;

        let use_blend = self.supports_hw_blend && self.mesh_pipeline_blend.is_some();
        let uniform_words: [f32; 8] = [
            w as f32,
            h as f32,
            min_z,
            inv_span,
            options.opacity.clamp(0.0, 1.0),
            options.alpha_cutoff.clamp(0.0, 1.0),
            if use_blend { 1.0 } else { 0.0 },
            0.0,
        ];
        let mut uniform_bytes = [0u8; 32];
        for (i, word) in uniform_words.iter().enumerate() {
            uniform_bytes[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        queue.write_buffer(&self.uniform_buf, 0, &uniform_bytes);

        let depth_tex = self.pool.take(
            device,
            "puppet-mesh-depth",
            (w, h),
            wgpu::TextureFormat::Depth32Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );

        let premul_tex = if use_blend {
            Some(self.pool.take(
                device,
                "puppet-mesh-premul",
                (w, h),
                self.format,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            ))
        } else {
            None
        };

        let mesh_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("puppet-mesh-bg"),
            layout: &self.mesh_bgl,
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
        let vb_needed = (vertex_bytes.len() as u64).max(20);
        if cache.vertex_buf.is_none() || cache.vertex_cap_bytes < vb_needed {
            let cap = vb_needed.next_power_of_two().max(4096);
            cache.vertex_buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("puppet-mesh-vb"),
                size: cap,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            cache.vertex_cap_bytes = cap;
        }
        let ib_needed = (index_bytes.len() as u64).max(12);
        if cache.index_buf.is_none() || cache.index_cap_bytes < ib_needed {
            let cap = ib_needed.next_power_of_two().max(4096);
            cache.index_buf = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("puppet-mesh-ib"),
                size: cap,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            cache.index_cap_bytes = cap;
        }
        let Some(ref vb) = cache.vertex_buf else {
            return Err("puppet vertex buffer missing".to_string());
        };
        let Some(ref ib) = cache.index_buf else {
            return Err("puppet index buffer missing".to_string());
        };
        queue.write_buffer(vb, 0, &vertex_bytes);
        queue.write_buffer(ib, 0, &index_bytes);

        let color_view = match premul_tex.as_ref() {
            Some(tex) => tex.view(),
            None => out_tex.view(),
        };
        let pipeline = if use_blend {
            self.mesh_pipeline_blend
                .as_ref()
                .unwrap_or(&self.mesh_pipeline_direct)
        } else {
            &self.mesh_pipeline_direct
        };

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("puppet-mesh-draw"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_tex.view(),
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &mesh_bg, &[]);
            pass.set_vertex_buffer(0, vb.slice(0..vertex_bytes.len() as u64));
            pass.set_index_buffer(
                ib.slice(0..index_bytes.len() as u64),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..index_count, 0, 0..1);
        }
        drop(cache);

        if let Some(premul) = premul_tex {
            let unpremul_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("puppet-unpremul-bg"),
                layout: &self.unpremul_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(premul.view()),
                }],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("puppet-unpremul-pass"),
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
            pass.set_pipeline(&self.unpremul_pipeline);
            pass.set_bind_group(0, &unpremul_bg, &[]);
            pass.draw(0..3, 0..1);
        }

        Ok(out_tex)
    }
}
