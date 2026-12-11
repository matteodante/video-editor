//! RenderGraph Warp pass integrating Puppet Pin ARAP mesh deformation,
//! bicubic Mesh Warp, 12-point Bezier Warp, and GPU displacement-field Liquify.
//!
//! All intermediate and output targets come from the shared [`TexturePool`] with zero
//! unpooled texture allocations and full `Rgba16Float` / `Rgba32Float` parity.

use editor_core::puppet::{
    BezierWarpSpec, LiquifyField, LiquifySpec, MeshWarpGrid, PuppetArapSolver, PuppetDeformedMesh,
    PuppetMesh, PuppetPin, bake_liquify_field, solve_puppet_arap,
};
use editor_gpu::compositing::Picture;
use editor_gpu::effects::liquify::{LiquifyFilterMode, LiquifyGpuField, LiquifyRenderer};
use editor_gpu::effects::mesh_warp::{BezierWarpGpuParams, MeshWarpGpuVertex, MeshWarpRenderer};
use editor_gpu::effects::puppet::{PuppetGpuVertex, PuppetRenderOptions, PuppetRenderer};
use editor_gpu::pool::{PooledTexture, TexturePool};
use editor_gpu::working::WorkingFormat;

/// One distortion operation executed inside [`WarpPass`].
#[derive(Clone, Debug)]
pub enum WarpOp {
    /// Solve ARAP deformation for `(mesh, pins)` and render the deformed triangle mesh.
    Puppet {
        mesh: PuppetMesh,
        pins: Vec<PuppetPin>,
        arap_iterations: u32,
        options: PuppetRenderOptions,
    },
    /// Render an already-solved [`PuppetDeformedMesh`].
    PuppetDeformed {
        deformed: PuppetDeformedMesh,
        options: PuppetRenderOptions,
    },
    /// Bicubic Coons/Catmull-Rom `rows x cols` control grid warp.
    MeshWarp {
        grid: MeshWarpGrid,
        subdivisions_per_cell: u32,
        opacity: f32,
    },
    /// 12-point bicubic boundary Bezier Warp.
    BezierWarp {
        spec: BezierWarpSpec,
        subdivisions: u32,
        opacity: f32,
    },
    /// Bake and apply a deterministic Liquify stroke stack.
    Liquify {
        spec: LiquifySpec,
        filter: LiquifyFilterMode,
    },
    /// Apply a pre-baked [`LiquifyField`].
    LiquifyBaked {
        field: LiquifyField,
        filter: LiquifyFilterMode,
    },
}

/// Reusable GPU pass combining Puppet Pin, Mesh Warp, Bezier Warp, and Liquify renderers.
pub struct WarpPass {
    format: wgpu::TextureFormat,
    working: WorkingFormat,
    pool: TexturePool,
    puppet: PuppetRenderer,
    mesh_warp: MeshWarpRenderer,
    liquify: LiquifyRenderer,
}

impl WarpPass {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
        pool: TexturePool,
    ) -> Self {
        Self {
            format,
            working,
            puppet: PuppetRenderer::new(device, format, working, pool.clone()),
            mesh_warp: MeshWarpRenderer::new(device, format, working, pool.clone()),
            liquify: LiquifyRenderer::new(device, format, working, pool.clone()),
            pool,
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

    /// Renders a pre-deformed Puppet mesh into a pooled target texture.
    #[allow(clippy::too_many_arguments)]
    pub fn render_puppet_deformed(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        output_size: (u32, u32),
        deformed: &PuppetDeformedMesh,
        options: PuppetRenderOptions,
    ) -> Result<PooledTexture, String> {
        let sx = if deformed.width > 0 {
            (output_size.0.max(1) as f32) / (deformed.width as f32)
        } else {
            1.0
        };
        let sy = if deformed.height > 0 {
            (output_size.1.max(1) as f32) / (deformed.height as f32)
        } else {
            1.0
        };
        let gpu_verts: Vec<PuppetGpuVertex> = deformed
            .vertices
            .iter()
            .map(|v| PuppetGpuVertex {
                pos: [v.pos[0] * sx, v.pos[1] * sy],
                uv: v.uv,
                overlap_z: v.overlap_z,
            })
            .collect();
        self.puppet.render(
            device,
            queue,
            encoder,
            source,
            output_size,
            &gpu_verts,
            &deformed.triangles,
            options,
        )
    }

    /// Solves ARAP deformation using a persistent pre-factored [`PuppetArapSolver`] and renders on GPU.
    #[allow(clippy::too_many_arguments)]
    pub fn render_puppet_with_solver(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        output_size: (u32, u32),
        solver: &mut PuppetArapSolver,
        pins: &[PuppetPin],
        arap_iterations: u32,
        options: PuppetRenderOptions,
    ) -> Result<(PooledTexture, PuppetDeformedMesh), String> {
        let deformed = solver.solve(pins, arap_iterations);
        let tex = self.render_puppet_deformed(
            device,
            queue,
            encoder,
            source,
            output_size,
            &deformed,
            options,
        )?;
        Ok((tex, deformed))
    }

    /// Tessellates and renders a bicubic [`MeshWarpGrid`].
    #[allow(clippy::too_many_arguments)]
    pub fn render_mesh_warp(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        output_size: (u32, u32),
        grid: &MeshWarpGrid,
        subdivisions_per_cell: u32,
        opacity: f32,
    ) -> Result<PooledTexture, String> {
        let is_id = grid.is_identity();
        let tess = grid.tessellate(subdivisions_per_cell);
        let gpu_verts: Vec<MeshWarpGpuVertex> = tess
            .vertices
            .into_iter()
            .map(|v| MeshWarpGpuVertex {
                dst_pos: v.dst_pos,
                src_uv: v.src_uv,
            })
            .collect();
        self.mesh_warp.render_mesh(
            device,
            queue,
            encoder,
            source,
            output_size,
            &gpu_verts,
            &tess.indices,
            opacity,
            is_id,
        )
    }

    /// Evaluates and renders a 12-point [`BezierWarpSpec`] directly in the GPU vertex shader.
    #[allow(clippy::too_many_arguments)]
    pub fn render_bezier_warp(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        output_size: (u32, u32),
        spec: &BezierWarpSpec,
        subdivisions: u32,
        opacity: f32,
    ) -> Result<PooledTexture, String> {
        let params = BezierWarpGpuParams {
            points: [
                spec.top_left,
                spec.top_tangent_left,
                spec.top_tangent_right,
                spec.top_right,
                spec.right_tangent_top,
                spec.right_tangent_bottom,
                spec.bottom_right,
                spec.bottom_tangent_right,
                spec.bottom_tangent_left,
                spec.bottom_left,
                spec.left_tangent_bottom,
                spec.left_tangent_top,
            ],
            opacity,
            is_identity: spec.is_identity(),
            subdivisions,
        };
        self.mesh_warp
            .render_bezier(device, queue, encoder, source, output_size, &params)
    }

    /// Uploads a baked [`LiquifyField`] to a pooled `Rg32Float` GPU texture for multi-frame reuse.
    pub fn upload_liquify_field(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        field: &LiquifyField,
    ) -> Result<PooledTexture, String> {
        self.liquify
            .upload_field(device, queue, field.width, field.height, &field.offsets)
    }

    /// Renders a GPU Liquify warp pass from an already-uploaded displacement texture.
    #[allow(clippy::too_many_arguments)]
    pub fn render_liquify_with_field_texture(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        displacement: &PooledTexture,
        output_size: (u32, u32),
        distortion_scale: f32,
        filter: LiquifyFilterMode,
    ) -> PooledTexture {
        self.liquify.render_with_field_texture(
            device,
            queue,
            encoder,
            source,
            displacement,
            output_size,
            distortion_scale,
            filter,
        )
    }

    /// Uploads `field` and executes the GPU Liquify warp pass.
    #[allow(clippy::too_many_arguments)]
    pub fn render_liquify(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        output_size: (u32, u32),
        field: &LiquifyField,
        filter: LiquifyFilterMode,
    ) -> Result<PooledTexture, String> {
        let gpu_field = LiquifyGpuField {
            width: field.width,
            height: field.height,
            offsets: &field.offsets,
            distortion_scale: field.distortion_scale,
            filter,
        };
        self.liquify
            .render(device, queue, encoder, source, output_size, &gpu_field)
    }

    /// Executes an ordered stack of [`WarpOp`]s via pooled ping-pong pictures.
    /// Returns `Ok(None)` if `ops` is empty.
    pub fn execute_stack(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &Picture,
        output_size: (u32, u32),
        ops: &[WarpOp],
    ) -> Result<Option<PooledTexture>, String> {
        if ops.is_empty() {
            return Ok(None);
        }
        let aspect = (output_size.0.max(1) as f32) / (output_size.1.max(1) as f32);
        let mut current_pic: Option<Picture> = None;
        let mut final_tex: Option<PooledTexture> = None;

        for (idx, op) in ops.iter().enumerate() {
            let input = current_pic.as_ref().unwrap_or(source);
            let out_tex = match op {
                WarpOp::Puppet {
                    mesh,
                    pins,
                    arap_iterations,
                    options,
                } => {
                    let deformed = solve_puppet_arap(mesh, pins, *arap_iterations);
                    self.render_puppet_deformed(
                        device,
                        queue,
                        encoder,
                        input,
                        output_size,
                        &deformed,
                        *options,
                    )?
                }
                WarpOp::PuppetDeformed { deformed, options } => self.render_puppet_deformed(
                    device,
                    queue,
                    encoder,
                    input,
                    output_size,
                    deformed,
                    *options,
                )?,
                WarpOp::MeshWarp {
                    grid,
                    subdivisions_per_cell,
                    opacity,
                } => self.render_mesh_warp(
                    device,
                    queue,
                    encoder,
                    input,
                    output_size,
                    grid,
                    *subdivisions_per_cell,
                    *opacity,
                )?,
                WarpOp::BezierWarp {
                    spec,
                    subdivisions,
                    opacity,
                } => self.render_bezier_warp(
                    device,
                    queue,
                    encoder,
                    input,
                    output_size,
                    spec,
                    *subdivisions,
                    *opacity,
                )?,
                WarpOp::Liquify { spec, filter } => {
                    let field = bake_liquify_field(spec, aspect);
                    self.render_liquify(
                        device,
                        queue,
                        encoder,
                        input,
                        output_size,
                        &field,
                        *filter,
                    )?
                }
                WarpOp::LiquifyBaked { field, filter } => {
                    self.render_liquify(device, queue, encoder, input, output_size, field, *filter)?
                }
            };

            if idx + 1 == ops.len() {
                final_tex = Some(out_tex);
            } else {
                current_pic = Some(Picture::from_pooled(out_tex));
            }
        }

        Ok(final_tex)
    }
}
