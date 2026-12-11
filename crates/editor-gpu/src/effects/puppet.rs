//! GPU renderer for ARAP-deformed Puppet Pin triangle meshes with per-vertex Overlap Z-depth.
//!
//! Supports both `Rgba16Float` and `Rgba32Float` working targets through [`TexturePool`]
//! (zero unpooled texture allocations), hardware `Depth32Float` overlap depth testing,
//! back-to-front triangle sorting, and premultiplied-space edge sampling for fringe-free alpha.

use crate::compositing::Picture;
use crate::pool::{PooledTexture, TexturePool};
use crate::working::{self, WorkingFormat};
use wgpu::util::DeviceExt;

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

pub struct PuppetRenderer {
    format: wgpu::TextureFormat,
    pool: TexturePool,
    supports_hw_blend: bool,
    mesh_bgl: wgpu::BindGroupLayout,
    blend_bgl: wgpu::BindGroupLayout,
    unpremul_bgl: wgpu::BindGroupLayout,
    mesh_pipeline_blend: Option<wgpu::RenderPipeline>,
    mesh_pipeline_shader_blend: wgpu::RenderPipeline,
    unpremul_pipeline: wgpu::RenderPipeline,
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

        let blend_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("puppet-mesh-blend-bgl"),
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
        let mesh_shader_blend_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("puppet-mesh-shader-blend-layout"),
                bind_group_layouts: &[Some(&mesh_bgl), Some(&blend_bgl)],
                immediate_size: 0,
            });

        let mesh_pipeline_blend = if supports_hw_blend {
            Some(
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("puppet-mesh-blend"),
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
                            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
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
                }),
            )
        } else {
            None
        };

        let mesh_pipeline_shader_blend =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("puppet-mesh-shader-blend"),
                layout: Some(&mesh_shader_blend_layout),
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
                    entry_point: Some("fs_mesh_blend"),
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
            });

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

        Self {
            format,
            pool,
            supports_hw_blend,
            mesh_bgl,
            blend_bgl,
            unpremul_bgl,
            mesh_pipeline_blend,
            mesh_pipeline_shader_blend,
            unpremul_pipeline,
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

        let _ = queue;
        let use_hw_blend = self.supports_hw_blend && self.mesh_pipeline_blend.is_some();
        let uniform_words: [f32; 8] = [
            w as f32,
            h as f32,
            min_z,
            inv_span,
            options.opacity.clamp(0.0, 1.0),
            options.alpha_cutoff.clamp(0.0, 1.0),
            1.0,
            0.0,
        ];
        let mut uniform_bytes = [0u8; 32];
        for (i, word) in uniform_words.iter().enumerate() {
            uniform_bytes[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        let uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("puppet-mesh-uniforms"),
            contents: &uniform_bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });

        let depth_tex = self.pool.take(
            device,
            "puppet-mesh-depth",
            (w, h),
            wgpu::TextureFormat::Depth32Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );

        let premul_usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;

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
                    resource: uniform_buf.as_entire_binding(),
                },
            ],
        });

        let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("puppet-mesh-vb"),
            contents: &vertex_bytes,
            usage: wgpu::BufferUsages::VERTEX,
        });
        let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("puppet-mesh-ib"),
            contents: &index_bytes,
            usage: wgpu::BufferUsages::INDEX,
        });

        let premul = if use_hw_blend && let Some(ref pipeline) = self.mesh_pipeline_blend {
            let premul_tex = self.pool.take(
                device,
                "puppet-mesh-premul",
                (w, h),
                self.format,
                premul_usage,
            );
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("puppet-mesh-draw"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: premul_tex.view(),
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
            pass.set_vertex_buffer(0, vb.slice(..));
            pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..index_count, 0, 0..1);
            premul_tex
        } else {
            // Shader-blend fallback for targets without fixed-function blending (e.g. Rgba32Float
            // without FLOAT32_BLENDABLE): partition back-to-front triangles into non-overlapping
            // screen-space batches and ping-pong premultiplied accumulation while preserving Depth32Float.
            let batches = partition_non_overlapping_batches(vertices, &sorted_tris);
            let mut accum = self.pool.take(
                device,
                "puppet-mesh-premul-accum",
                (w, h),
                self.format,
                premul_usage,
            );
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("puppet-mesh-premul-clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: accum.view(),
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
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
            for (batch_idx, range) in batches.into_iter().enumerate() {
                let next = self.pool.take(
                    device,
                    "puppet-mesh-premul-next",
                    (w, h),
                    self.format,
                    premul_usage,
                );
                if batch_idx > 0 {
                    encoder.copy_texture_to_texture(
                        accum.texture().as_image_copy(),
                        next.texture().as_image_copy(),
                        accum.texture().size(),
                    );
                }
                let blend_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("puppet-mesh-blend-bg"),
                    layout: &self.blend_bgl,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(accum.view()),
                    }],
                });
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("puppet-mesh-shader-blend-pass"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: next.view(),
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: if batch_idx == 0 {
                                    wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                                } else {
                                    wgpu::LoadOp::Load
                                },
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: depth_tex.view(),
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Load,
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    pass.set_pipeline(&self.mesh_pipeline_shader_blend);
                    pass.set_bind_group(0, &mesh_bg, &[]);
                    pass.set_bind_group(1, &blend_bg, &[]);
                    pass.set_vertex_buffer(0, vb.slice(..));
                    pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(range, 0, 0..1);
                }
                accum = next;
            }
            accum
        };

        {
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

fn partition_non_overlapping_batches(
    vertices: &[PuppetGpuVertex],
    sorted_tris: &[([u32; 3], f32)],
) -> Vec<std::ops::Range<u32>> {
    let mut batches: Vec<std::ops::Range<u32>> = Vec::new();
    let mut current_aabbs: Vec<[f32; 4]> = Vec::new();
    let mut batch_start_tri = 0usize;

    let tri_aabb = |tri: [u32; 3]| -> [f32; 4] {
        let p0 = vertices[tri[0] as usize].pos;
        let p1 = vertices[tri[1] as usize].pos;
        let p2 = vertices[tri[2] as usize].pos;
        let min_x = p0[0].min(p1[0]).min(p2[0]);
        let min_y = p0[1].min(p1[1]).min(p2[1]);
        let max_x = p0[0].max(p1[0]).max(p2[0]);
        let max_y = p0[1].max(p1[1]).max(p2[1]);
        [min_x, min_y, max_x, max_y]
    };

    for (idx, &(tri, _)) in sorted_tris.iter().enumerate() {
        let b = tri_aabb(tri);
        // Shrink AABB slightly so shared-edge neighbors of a regular mesh do not trigger a split.
        let eps = 1e-2;
        let overlaps = current_aabbs.iter().any(|a| {
            a[0] + eps < b[2] && b[0] + eps < a[2] && a[1] + eps < b[3] && b[1] + eps < a[3]
        });
        if overlaps && idx > batch_start_tri {
            batches.push((batch_start_tri as u32 * 3)..(idx as u32 * 3));
            batch_start_tri = idx;
            current_aabbs.clear();
        }
        current_aabbs.push(b);
    }
    if batch_start_tri < sorted_tris.len() {
        batches.push((batch_start_tri as u32 * 3)..(sorted_tris.len() as u32 * 3));
    }
    batches
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::device::Gpu;
    use crate::working::pictures::{read_picture_rgba32f, upload_rgba32f_picture};

    #[test]
    fn gpu_10_puppet_shader_blend_blends_overlapping_semi_transparent_triangles_without_blendable()
    {
        let gpu = Gpu::without_features(true, wgpu::Features::FLOAT32_BLENDABLE)
            .expect("GPU without FLOAT32_BLENDABLE");
        let pool = TexturePool::default();
        let renderer = PuppetRenderer::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
            pool,
        );
        let (w, h) = (16u32, 16u32);
        let mut pixels = vec![[0.0f32; 4]; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                pixels[(y * w + x) as usize] = if x < w / 2 {
                    [1.0, 0.0, 0.0, 0.5]
                } else {
                    [0.0, 0.0, 1.0, 0.5]
                };
            }
        }
        let (_, src) = upload_rgba32f_picture(&gpu.device, &gpu.queue, w, h, &pixels);
        let vertices = vec![
            PuppetGpuVertex {
                pos: [0.0, 0.0],
                uv: [0.6, 0.1],
                overlap_z: 0.2,
            },
            PuppetGpuVertex {
                pos: [16.0, 0.0],
                uv: [0.9, 0.1],
                overlap_z: 0.2,
            },
            PuppetGpuVertex {
                pos: [16.0, 16.0],
                uv: [0.9, 0.9],
                overlap_z: 0.2,
            },
            PuppetGpuVertex {
                pos: [0.0, 16.0],
                uv: [0.6, 0.9],
                overlap_z: 0.2,
            },
            PuppetGpuVertex {
                pos: [0.0, 0.0],
                uv: [0.1, 0.1],
                overlap_z: 0.8,
            },
            PuppetGpuVertex {
                pos: [16.0, 0.0],
                uv: [0.4, 0.1],
                overlap_z: 0.8,
            },
            PuppetGpuVertex {
                pos: [16.0, 16.0],
                uv: [0.4, 0.9],
                overlap_z: 0.8,
            },
            PuppetGpuVertex {
                pos: [0.0, 16.0],
                uv: [0.1, 0.9],
                overlap_z: 0.8,
            },
        ];
        let triangles = vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]];
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let out = renderer
            .render(
                &gpu.device,
                &gpu.queue,
                &mut enc,
                &src,
                (w, h),
                &vertices,
                &triangles,
                PuppetRenderOptions::default(),
            )
            .expect("puppet render");
        gpu.queue.submit([enc.finish()]);
        let pic = Picture::from_pooled(out);
        let px = read_picture_rgba32f(&gpu, &pic, w, h);
        let c = px[(h as usize / 2) * (w as usize) + (w as usize / 2)];
        assert!(
            c[3] > 0.70 && c[0] > 0.55 && c[2] > 0.25,
            "overlapping semi-transparent puppet triangles must blend via shader fallback: {c:?}"
        );
    }

    #[test]
    fn gpu_08_puppet_two_draws_in_one_command_encoder_do_not_alias() {
        let gpu = Gpu::new(true).expect("GPU");
        let renderer = PuppetRenderer::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
            TexturePool::default(),
        );
        let (w, h) = (16u32, 16u32);
        let mut pixels = vec![[0.0f32; 4]; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                pixels[(y * w + x) as usize] = if x < w / 2 {
                    [1.0, 0.0, 0.0, 1.0]
                } else {
                    [0.0, 1.0, 0.0, 1.0]
                };
            }
        }
        let (_, src) = upload_rgba32f_picture(&gpu.device, &gpu.queue, w, h, &pixels);
        let quad_red = vec![
            PuppetGpuVertex {
                pos: [0.0, 0.0],
                uv: [0.1, 0.1],
                overlap_z: 0.5,
            },
            PuppetGpuVertex {
                pos: [16.0, 0.0],
                uv: [0.3, 0.1],
                overlap_z: 0.5,
            },
            PuppetGpuVertex {
                pos: [16.0, 16.0],
                uv: [0.3, 0.9],
                overlap_z: 0.5,
            },
            PuppetGpuVertex {
                pos: [0.0, 16.0],
                uv: [0.1, 0.9],
                overlap_z: 0.5,
            },
        ];
        let quad_green = vec![
            PuppetGpuVertex {
                pos: [0.0, 0.0],
                uv: [0.7, 0.1],
                overlap_z: 0.5,
            },
            PuppetGpuVertex {
                pos: [16.0, 0.0],
                uv: [0.9, 0.1],
                overlap_z: 0.5,
            },
            PuppetGpuVertex {
                pos: [16.0, 16.0],
                uv: [0.9, 0.9],
                overlap_z: 0.5,
            },
            PuppetGpuVertex {
                pos: [0.0, 16.0],
                uv: [0.7, 0.9],
                overlap_z: 0.5,
            },
        ];
        let tris = vec![[0, 1, 2], [0, 2, 3]];
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let out_a = renderer
            .render(
                &gpu.device,
                &gpu.queue,
                &mut enc,
                &src,
                (w, h),
                &quad_red,
                &tris,
                PuppetRenderOptions::default(),
            )
            .expect("draw A");
        let out_b = renderer
            .render(
                &gpu.device,
                &gpu.queue,
                &mut enc,
                &src,
                (w, h),
                &quad_green,
                &tris,
                PuppetRenderOptions::default(),
            )
            .expect("draw B");
        gpu.queue.submit([enc.finish()]);
        let pa = read_picture_rgba32f(&gpu, &Picture::from_pooled(out_a), w, h);
        let pb = read_picture_rgba32f(&gpu, &Picture::from_pooled(out_b), w, h);
        let ca = pa[(h as usize / 2) * (w as usize) + (w as usize / 2)];
        let cb = pb[(h as usize / 2) * (w as usize) + (w as usize / 2)];
        assert!(
            ca[0] > 0.9 && ca[1] < 0.1,
            "draw A aliased with draw B: {ca:?}"
        );
        assert!(cb[1] > 0.9 && cb[0] < 0.1, "draw B mismatch: {cb:?}");
    }
}
