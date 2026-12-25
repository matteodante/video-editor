//! RenderGraph pass wiring [`ParticleSystemSpec`] into the WGSL compute-shader 3D GPU particle
//! engine and [`Scene3dRenderer`]'s shared `Depth32Float` 3D bin targets.

use editor_core::compose::Scene;
use editor_core::particles::{
    MAX_CURVE_STOPS, MAX_SIM_STEPS, ParticleBlendMode, ParticleSystemSpec,
};
use editor_core::particles_animated::{has_animated_particle_lanes, simulate_animated_particles};
use editor_core::project::Scene3dCameraState;
use editor_core::scene3d::world_matrix_3d;
use editor_gpu::compositing::Picture;
use editor_gpu::effects::particles::{
    MAX_GPU_PARTICLES, ParticleBlendGpu, ParticleDrawRequest, ParticleRenderer,
    ParticleSimUniforms, ParticleStateGpu,
};
use editor_gpu::pool::TexturePool;
use editor_gpu::scene3d::{Scene3dBinTarget, Scene3dQuad, Scene3dRenderer};
use editor_gpu::working::WorkingFormat;
use glam::Vec3;

/// One 3D particle emitter submitted to [`ParticlePass::render_bin_with_particles`].
#[derive(Clone, Copy)]
pub struct ParticleLayerInput<'a> {
    pub spec: &'a ParticleSystemSpec,
    pub opacity: f32,
    pub custom_sprite: Option<&'a Picture>,
}

impl<'a> ParticleLayerInput<'a> {
    pub fn new(spec: &'a ParticleSystemSpec) -> Self {
        Self {
            spec,
            opacity: 1.0,
            custom_sprite: None,
        }
    }
}

/// Converts a core [`ParticleSystemSpec`] at `(frame, fps)` into GPU uniform bytes matching
/// `particles_sim.wgsl`.
pub fn build_sim_uniforms(spec: &ParticleSystemSpec, frame: i64, fps: f32) -> ParticleSimUniforms {
    let s = spec.sanitized();
    let fps_safe = if fps.is_finite() { fps.max(1.0) } else { 30.0 };
    let time_sec = if frame < 0 {
        -1.0
    } else {
        (frame as f32) / fps_safe
    };
    let sim_dt = s.sim_step_dt(fps_safe);

    let mut size_stops = [[0.0_f32; 4]; 8];
    let size_count = s.visual.size_over_life.len().clamp(1, MAX_CURVE_STOPS);
    for (idx, &(t, sz)) in s.visual.size_over_life.iter().take(size_count).enumerate() {
        let slot = idx / 2;
        if idx % 2 == 0 {
            size_stops[slot][0] = t;
            size_stops[slot][1] = sz;
        } else {
            size_stops[slot][2] = t;
            size_stops[slot][3] = sz;
        }
    }

    let mut color_times = [[0.0_f32; 4]; 4];
    let mut color_values = [[1.0_f32; 4]; 16];
    let color_count = s.visual.color_over_life.len().clamp(1, MAX_CURVE_STOPS);
    for (idx, &(t, rgba)) in s
        .visual
        .color_over_life
        .iter()
        .take(color_count)
        .enumerate()
    {
        color_times[idx / 4][idx % 4] = t;
        color_values[idx] = rgba;
    }

    let raw_dir = Vec3::from_array(s.emitter_direction);
    let dir = if raw_dir.length_squared() > 1.0e-8 {
        raw_dir.normalize()
    } else {
        Vec3::NEG_Y
    };
    let extents = s.emitter_shape.gpu_extents();

    ParticleSimUniforms {
        counts_and_seed: [
            s.max_particles.min(MAX_GPU_PARTICLES),
            s.seed,
            s.emitter_shape.gpu_tag(),
            s.visual.sprite_kind.gpu_tag(),
        ],
        curve_counts: [size_count as u32, color_count as u32, MAX_SIM_STEPS, 0],
        timing: [
            time_sec,
            s.birth_rate,
            s.lifetime_sec,
            s.lifetime_randomness,
        ],
        sim_params: [
            sim_dt,
            s.initial_speed,
            s.speed_randomness,
            s.emitter_spread_deg.to_radians(),
        ],
        emitter_origin: [
            s.emitter_origin[0],
            s.emitter_origin[1],
            s.emitter_origin[2],
            0.0,
        ],
        emitter_dir: [dir.x, dir.y, dir.z, 0.0],
        shape_extents: [extents[0], extents[1], extents[2], 0.0],
        gravity_drag: [
            s.physics.gravity[0],
            s.physics.gravity[1],
            s.physics.gravity[2],
            s.physics.drag,
        ],
        turbulence: [
            s.physics.turbulence_strength,
            s.physics.turbulence_scale,
            s.physics.turbulence_speed,
            0.0,
        ],
        size_stops,
        color_times,
        color_values,
    }
}

/// Converts a core [`ParticleBlendMode`] into the GPU blend selector.
pub const fn to_gpu_blend(mode: ParticleBlendMode) -> ParticleBlendGpu {
    match mode {
        ParticleBlendMode::Alpha => ParticleBlendGpu::Alpha,
        ParticleBlendMode::Additive => ParticleBlendGpu::Additive,
    }
}

/// One active scene particle emitter, with optional deterministically integrated GPU particle
/// states when any `PropertyId::Particle*` lane is animated.
#[derive(Clone, Debug)]
pub struct SceneParticleEmitter {
    pub layer_id: String,
    pub spec: ParticleSystemSpec,
    pub opacity: f32,
    pub precomputed: Option<Vec<ParticleStateGpu>>,
}

/// Fast check for whether `scene` contains any active particle emitters at `frame` without running
/// particle simulation.
pub fn has_scene_particle_emitters(scene: &Scene<'_>, frame: i64, omit_guide_layers: bool) -> bool {
    let draws = if omit_guide_layers {
        scene.timeline.draws_for_export(frame)
    } else {
        scene.timeline.draws_at(frame)
    };
    draws.into_iter().any(|draw| {
        let editor_core::project::Draw::Layer(layer) = draw else {
            return false;
        };
        ParticleSystemSpec::from_layer(layer).is_some()
    })
}

/// Extracts active particle emitters embedded in layer metadata within `scene` at `frame`,
/// translating each emitter's origin by its evaluated 3D world matrix and evaluating animated
/// `PropertyId::Particle*` lanes deterministically from clip start when present.
pub fn collect_scene_particle_emitters(
    scene: &Scene<'_>,
    frame: i64,
    omit_guide_layers: bool,
) -> Vec<SceneParticleEmitter> {
    let draws = if omit_guide_layers {
        scene.timeline.draws_for_export(frame)
    } else {
        scene.timeline.draws_at(frame)
    };
    let mut out = Vec::new();
    for draw in draws {
        let editor_core::project::Draw::Layer(layer) = draw else {
            continue;
        };
        let Some(mut spec) = ParticleSystemSpec::from_layer(layer) else {
            continue;
        };
        let opacity = editor_core::compose::layer_opacity(scene, layer, frame);
        let precomputed = if has_animated_particle_lanes(scene, &layer.id) {
            let samples = simulate_animated_particles(scene, layer, &spec, frame, scene.fps as f32);
            let sprite_tag = spec.visual.sprite_kind.gpu_tag() as f32;
            Some(
                samples
                    .into_iter()
                    .map(|p| ParticleStateGpu {
                        pos_size: [p.position[0], p.position[1], p.position[2], p.size],
                        vel_age: [
                            p.velocity[0],
                            p.velocity[1],
                            p.velocity[2],
                            p.normalized_age,
                        ],
                        color: p.color,
                        attrs: [p.rotation_rad, sprite_tag, 1.0, p.seed_phase],
                    })
                    .collect(),
            )
        } else {
            let world = world_matrix_3d(scene, &layer.id, frame);
            let origin = world.transform_point3(Vec3::from_array(spec.emitter_origin));
            spec.emitter_origin = origin.to_array();
            None
        };
        out.push(SceneParticleEmitter {
            layer_id: layer.id.clone(),
            spec,
            opacity,
            precomputed,
        });
    }
    out
}

/// RenderGraph pass owning a reusable [`ParticleRenderer`] for deterministic 3D GPU particle
/// simulation and compositing inside `Scene3dBinTarget` passes.
pub struct ParticlePass {
    renderer: ParticleRenderer,
}

impl ParticlePass {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
        pool: TexturePool,
    ) -> Self {
        Self {
            renderer: ParticleRenderer::new(device, format, working, pool),
        }
    }

    pub fn renderer(&self) -> &ParticleRenderer {
        &self.renderer
    }

    pub fn renderer_mut(&mut self) -> &mut ParticleRenderer {
        &mut self.renderer
    }

    /// Simulates and draws one emitter directly into an active [`Scene3dBinTarget`], depth-testing
    /// against `target.depth` (`Depth32Float`) without overwriting opaque depth values.
    #[allow(
        clippy::too_many_arguments,
        reason = "RenderGraph 3D pass forwards device, queue, encoder, bin target, camera, and emitter params"
    )]
    pub fn render_into_bin(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &mut Scene3dBinTarget,
        camera: &Scene3dCameraState,
        spec: &ParticleSystemSpec,
        frame: i64,
        fps: f32,
        opacity: f32,
        custom_sprite: Option<&Picture>,
    ) {
        let sim = build_sim_uniforms(spec, frame, fps);
        let req = ParticleDrawRequest {
            sim,
            camera,
            fps: fps.max(1.0),
            motion_blur_stretch: spec.visual.motion_blur_stretch,
            blend_mode: to_gpu_blend(spec.visual.blend_mode),
            opacity_scale: opacity.clamp(0.0, 1.0),
            custom_sprite,
            precomputed: None,
        };
        let depth_view = target.depth.view();
        self.renderer.simulate_and_render_into(
            device,
            queue,
            encoder,
            &mut target.color,
            Some(depth_view),
            target.size,
            &req,
        );
    }

    /// Renders a [`SceneParticleEmitter`] into `target`, using its pre-integrated GPU particle
    /// buffer when particle keyframe lanes are animated or the stateless compute shader otherwise.
    #[allow(
        clippy::too_many_arguments,
        reason = "RenderGraph 3D pass forwards device, queue, encoder, bin target, camera, and emitter"
    )]
    pub fn render_emitter_into_bin(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &mut Scene3dBinTarget,
        camera: &Scene3dCameraState,
        emitter: &SceneParticleEmitter,
        frame: i64,
        fps: f32,
    ) {
        let sim = build_sim_uniforms(&emitter.spec, frame, fps);
        let req = ParticleDrawRequest {
            sim,
            camera,
            fps: fps.max(1.0),
            motion_blur_stretch: emitter.spec.visual.motion_blur_stretch,
            blend_mode: to_gpu_blend(emitter.spec.visual.blend_mode),
            opacity_scale: emitter.opacity.clamp(0.0, 1.0),
            custom_sprite: None,
            precomputed: emitter.precomputed.as_deref(),
        };
        let depth_view = target.depth.view();
        self.renderer.simulate_and_render_into(
            device,
            queue,
            encoder,
            &mut target.color,
            Some(depth_view),
            target.size,
            &req,
        );
    }

    /// Renders 3D quads and 3D particle emitters together inside one shared `Depth32Float` 3D bin,
    /// finalizing through `scene3d.finalize_bin` (including DoF when enabled on `camera`).
    #[allow(
        clippy::too_many_arguments,
        reason = "RenderGraph 3D pass forwards device, queue, encoder, bin target, camera, and emitter params"
    )]
    pub fn render_bin_with_particles(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene3d: &Scene3dRenderer,
        size: (u32, u32),
        camera: &Scene3dCameraState,
        quads: &[Scene3dQuad<'_>],
        emitters: &[ParticleLayerInput<'_>],
        frame: i64,
        fps: f32,
    ) -> Picture {
        let mut target = scene3d.begin_bin(device, size);
        scene3d.draw_quads_into(device, encoder, &mut target, camera, quads);
        for emitter in emitters {
            self.render_into_bin(
                device,
                queue,
                encoder,
                &mut target,
                camera,
                emitter.spec,
                frame,
                fps,
                emitter.opacity,
                emitter.custom_sprite,
            );
        }
        scene3d.finalize_bin(device, encoder, target, camera)
    }

    /// Renders a standalone 3D particle emitter without background 3D planes into a straight-alpha
    /// [`Picture`] backed by the shared [`TexturePool`].
    #[allow(
        clippy::too_many_arguments,
        reason = "RenderGraph 3D pass forwards device, queue, encoder, bin target, camera, and emitter params"
    )]
    pub fn render_standalone(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene3d: &Scene3dRenderer,
        size: (u32, u32),
        camera: &Scene3dCameraState,
        spec: &ParticleSystemSpec,
        frame: i64,
        fps: f32,
        custom_sprite: Option<&Picture>,
    ) -> Picture {
        let emitter = ParticleLayerInput {
            spec,
            opacity: 1.0,
            custom_sprite,
        };
        self.render_bin_with_particles(
            device,
            queue,
            encoder,
            scene3d,
            size,
            camera,
            &[],
            &[emitter],
            frame,
            fps,
        )
    }
}
