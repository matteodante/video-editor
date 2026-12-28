//! Native 2.5D and 3D render-graph bin executor with 3D lights, pooled shadow maps,
//! watertight extruded 3D text & vector shapes, and glTF 2.0 / GLB PBR + IBL models.
//!
//! When a scene contains no 3D layers (`!scene_has_3d`), the caller stays on the 2D `RenderGraph`
//! executor with zero overhead. When 3D layers are present, this module splits the scene via
//! AE-style 2D/3D bin splitting (`split_render_bins`), renders each contiguous 3D bin through
//! [`Scene3dRenderer`] with a pooled `Depth32Float` buffer, optional 3D lights/shadows/PBR passes,
//! and optional GPU bokeh Depth of Field.

use crate::render_graph::particles::{
    ParticlePass, SceneParticleEmitter, collect_scene_particle_emitters,
    has_scene_particle_emitters,
};
use crate::render_graph::scene3d_assets::{
    BoundedExtrusionCache, BoundedGltfCache, CachedExtrusionGpu, CachedGltfGpu,
};
use crate::render_graph::scene3d_cache::{
    MippedPictureCache, StaticLayerPictureCache, required_3d_mip_levels,
};
use crate::render_graph::scene3d_color::{
    SubframeEncode, convert_gltf_tint, decode_extrusion_material_srgb, prepare_lights_for_color,
    prepare_shading_and_sky,
};
use crate::render_graph::scene3d_layers::{
    build_view_wireframe, compute_scene_3d_bounds, extract_extrusion_contours, extrusion_cache_key,
    finish_barrier_layer, full_canvas_placement, last_non_barrier_3d_bin_index, lookup_extrusion,
    quad_pbr_material, resolve_bin_item_scene, resolve_media_file, scene_bins,
    upload_rgba8_on_encoder,
};
use crate::render_graph::scene3d_motion::{
    Scene3dSampleScratch, check_scene_3d_memory_budget, draw_lit_bin_pass, draw_particle_only_bin,
    draw_unlit_bin_pass, motion_blur_batch_size, submit_motion_blur_batch,
};
use crate::render_graph::{PersistentScenePasses, RenderGraphDiagnostics};
use crate::scene::{FrameDrawer, LayerFinishOptions, MatteInput, PlacedLayer, Source};
use editor_core::compose::Scene;
use editor_core::project::{
    CameraViewPreset, Content, CustomCameraOrbit, Draw, ExtrusionSettings, LayerMaterial3D,
    Scene3dCameraState,
};
use editor_core::scene3d::{Bin3DItem, RenderBin, scene_has_3d};
use editor_core::scene3d_camera::resolve_camera_state;
use editor_core::scene3d_lights::{ShadowFitContext, resolve_active_lights_with_fit};
use editor_gpu::compositing::{LayerPlacement, Picture};
use editor_gpu::pool::PooledTexture;
use editor_gpu::scene3d::{
    GpuMesh, PbrDrawItem, PbrMaterialParams, ResolvedLight3D, Scene3dQuad, Scene3dRenderer,
    Scene3dShadingOptions, Scene3dWireVertex, SkyPassInput, extrude_contours,
    jitter_camera_for_dof,
};
use glam::{Mat4, Vec3, Vec4};
use std::rc::Rc;
use std::sync::Arc;

/// Optional viewport overlay controls when rendering a 3D scene from a camera view.
#[derive(Clone, Copy, Debug, Default)]
pub struct Scene3dViewOptions {
    pub view_preset: CameraViewPreset,
    pub custom_orbit: Option<CustomCameraOrbit>,
    /// When true and viewing from a non-ActiveCamera preset (Top/Front/Custom), renders the
    /// ActiveCamera's wireframe frustum, light cones, and world origin axes into the 3D pass.
    pub show_camera_wireframe: bool,
}

/// Reusable bounded GPU asset cache for glTF models (keyed by file identity), extruded 3D
/// text/shapes, a single shared unit lit-quad mesh, and hardware-mipmapped 3D layer textures.
/// Dropping this cache releases every GPU buffer and pooled mipmap texture immediately with zero leaks.
#[derive(Default)]
pub struct Scene3dAssetCache {
    gltf_models: BoundedGltfCache,
    extrusions: BoundedExtrusionCache,
    unit_lit_quad: Option<GpuMesh>,
    mipped_pictures: MippedPictureCache,
    static_layers: StaticLayerPictureCache,
}

impl Scene3dAssetCache {
    pub fn clear(&mut self) {
        self.gltf_models.clear();
        self.extrusions.clear();
        self.unit_lit_quad = None;
        self.mipped_pictures.clear();
        self.static_layers.clear();
    }

    pub fn cached_gltf_count(&self) -> usize {
        self.gltf_models.len()
    }

    pub fn cached_gltf_bytes(&self) -> u64 {
        self.gltf_models.total_bytes()
    }

    pub fn cached_extrusion_count(&self) -> usize {
        self.extrusions.len()
    }

    pub fn cached_extrusion_bytes(&self) -> u64 {
        self.extrusions.total_bytes()
    }

    pub fn cached_lit_quad_count(&self) -> usize {
        usize::from(self.unit_lit_quad.is_some())
    }

    pub fn cached_mip_count(&self) -> usize {
        self.mipped_pictures.len()
    }

    pub fn cached_mip_bytes(&self) -> u64 {
        self.mipped_pictures.cached_bytes()
    }

    /// Returns `(hits, misses)` recorded by the 3D mipmapped-picture cache.
    pub fn mip_cache_stats(&self) -> (u64, u64) {
        self.mipped_pictures.stats()
    }

    /// Returns `(hits, misses)` recorded by the 3D static-layer picture cache.
    pub fn static_layer_cache_stats(&self) -> (u64, u64) {
        self.static_layers.stats()
    }

    /// Returns total GPU bytes held by the 3D static-layer picture cache.
    pub fn static_layer_cache_bytes(&self) -> u64 {
        self.static_layers.cached_bytes()
    }

    fn unit_lit_quad(&mut self, device: &wgpu::Device) -> &GpuMesh {
        self.unit_lit_quad
            .get_or_insert_with(|| GpuMesh::quad(device, 1.0, 1.0))
    }

    fn ensure_mipped(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        renderer: &Scene3dRenderer,
        source: Rc<Picture>,
        cacheable: bool,
        needed_levels: u32,
    ) -> Rc<Picture> {
        self.mipped_pictures.get_or_generate(
            device,
            encoder,
            renderer,
            source,
            cacheable,
            needed_levels,
        )
    }
}

/// Returns `true` when `scene` has any active 3D layer or 3D particle emitter at `frame`.
pub(crate) fn scene_needs_3d(
    project: &editor_core::project::Project,
    scene: &Scene<'_>,
    frame: i64,
    omit_guide_layers: bool,
) -> bool {
    scene_has_3d(project, scene, frame, omit_guide_layers)
        || has_scene_particle_emitters(scene, frame, omit_guide_layers)
}

/// Returns `true` when `drawer.project` has any active 3D layer or 3D particle emitter at `frame`.
pub fn has_3d_layers(
    drawer: &FrameDrawer<'_, '_>,
    frame: i64,
    size: (u32, u32),
    omit_guide_layers: bool,
) -> bool {
    let measurer = drawer
        .text
        .map(|kit| kit as &dyn editor_core::text::Measurer);
    let root_scene = Scene::root_at(drawer.project, size).measured(measurer);
    scene_needs_3d(drawer.project, &root_scene, frame, omit_guide_layers)
}

#[allow(clippy::too_many_arguments)]
fn execute_scene_3d_for_scene(
    drawer: &FrameDrawer<'_, '_>,
    encoder: &mut wgpu::CommandEncoder,
    scene: &Scene<'_>,
    frame: i64,
    size: (u32, u32),
    omit_guide_layers: bool,
    options: Scene3dViewOptions,
    passes: Option<&PersistentScenePasses>,
) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
    let emitters = collect_scene_particle_emitters(scene, frame, omit_guide_layers);
    if let Some(p) = passes {
        p.with_scene3d(
            drawer.device,
            !emitters.is_empty(),
            |renderer, cache, particle_pass| {
                execute_scene_3d_inner(
                    drawer,
                    renderer,
                    cache,
                    particle_pass,
                    Some(p),
                    encoder,
                    scene,
                    frame,
                    size,
                    omit_guide_layers,
                    options,
                    &emitters,
                )
            },
        )
    } else {
        let renderer = Scene3dRenderer::new(
            drawer.device,
            drawer.format,
            drawer.compositor.working(),
            drawer.compositor.pool().clone(),
        );
        let mut cache = Scene3dAssetCache::default();
        let mut ppass = (!emitters.is_empty()).then(|| {
            ParticlePass::new(
                drawer.device,
                drawer.format,
                drawer.compositor.working(),
                drawer.compositor.pool().clone(),
            )
        });
        execute_scene_3d_inner(
            drawer,
            &renderer,
            &mut cache,
            ppass.as_mut(),
            None,
            encoder,
            scene,
            frame,
            size,
            omit_guide_layers,
            options,
            &emitters,
        )
    }
}

/// Executes a 3D-capable scene reusing optional [`PersistentScenePasses`] (zero per-frame shader
/// recompilation, zero glTF/extrusion re-upload, and integrated 3D GPU particle passes).
pub fn execute_scene_3d_with_passes(
    drawer: &FrameDrawer<'_, '_>,
    encoder: &mut wgpu::CommandEncoder,
    frame: i64,
    size: (u32, u32),
    omit_guide_layers: bool,
    options: Scene3dViewOptions,
    passes: Option<&PersistentScenePasses>,
) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
    let measurer = drawer
        .text
        .map(|kit| kit as &dyn editor_core::text::Measurer);
    let root_scene = Scene::root_at(drawer.project, size).measured(measurer);
    execute_scene_3d_for_scene(
        drawer,
        encoder,
        &root_scene,
        frame,
        size,
        omit_guide_layers,
        options,
        passes,
    )
}

/// Executes a non-collapsed nested composition's own 3D scene (honoring that composition's own
/// `cameras`, `lights`, and `scene3d` settings) while reusing persistent 3D passes and caches.
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_nested_scene_3d(
    drawer: &FrameDrawer<'_, '_>,
    encoder: &mut wgpu::CommandEncoder,
    scene: &Scene<'_>,
    frame: i64,
    size: (u32, u32),
    omit_guide_layers: bool,
    passes: Option<&PersistentScenePasses>,
) -> Result<Vec<PlacedLayer>, String> {
    let measurer = drawer
        .text
        .map(|kit| kit as &dyn editor_core::text::Measurer);
    let nested_scene = Scene {
        canvas: (f64::from(size.0), f64::from(size.1)),
        measurer: scene.measurer.or(measurer),
        ..*scene
    };
    let (placed, _) = execute_scene_3d_for_scene(
        drawer,
        encoder,
        &nested_scene,
        frame,
        size,
        omit_guide_layers,
        Scene3dViewOptions::default(),
        passes,
    )?;
    Ok(placed)
}

/// Executes a 3D-capable scene at `(frame, size)` using a fresh [`Scene3dRenderer`] backed by the
/// compositor's shared [`editor_gpu::pool::TexturePool`].
pub fn execute_scene_3d(
    drawer: &FrameDrawer<'_, '_>,
    encoder: &mut wgpu::CommandEncoder,
    frame: i64,
    size: (u32, u32),
    omit_guide_layers: bool,
    options: Scene3dViewOptions,
) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
    execute_scene_3d_with_passes(
        drawer,
        encoder,
        frame,
        size,
        omit_guide_layers,
        options,
        None,
    )
}

/// Executes a 3D-capable scene reusing a caller-owned [`Scene3dRenderer`] across frames.
pub fn execute_scene_3d_with_renderer(
    drawer: &FrameDrawer<'_, '_>,
    renderer: &Scene3dRenderer,
    encoder: &mut wgpu::CommandEncoder,
    frame: i64,
    size: (u32, u32),
    omit_guide_layers: bool,
    options: Scene3dViewOptions,
) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
    let mut ephemeral_cache = Scene3dAssetCache::default();
    execute_scene_3d_with_cache(
        drawer,
        renderer,
        &mut ephemeral_cache,
        encoder,
        frame,
        size,
        omit_guide_layers,
        options,
    )
}

/// Executes a 3D-capable scene reusing caller-owned [`Scene3dRenderer`] AND [`Scene3dAssetCache`]
/// across frames (zero pipeline recompilation and zero per-frame mesh/glTF re-upload in interactive
/// playback and release benchmarks).
#[allow(clippy::too_many_arguments)]
pub fn execute_scene_3d_with_cache(
    drawer: &FrameDrawer<'_, '_>,
    renderer: &Scene3dRenderer,
    cache: &mut Scene3dAssetCache,
    encoder: &mut wgpu::CommandEncoder,
    frame: i64,
    size: (u32, u32),
    omit_guide_layers: bool,
    options: Scene3dViewOptions,
) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
    let measurer = drawer
        .text
        .map(|kit| kit as &dyn editor_core::text::Measurer);
    let root_scene = Scene::root_at(drawer.project, size).measured(measurer);
    let emitters = collect_scene_particle_emitters(&root_scene, frame, omit_guide_layers);
    let mut ppass = (!emitters.is_empty()).then(|| {
        ParticlePass::new(
            drawer.device,
            drawer.format,
            drawer.compositor.working(),
            drawer.compositor.pool().clone(),
        )
    });
    execute_scene_3d_inner(
        drawer,
        renderer,
        cache,
        ppass.as_mut(),
        None,
        encoder,
        &root_scene,
        frame,
        size,
        omit_guide_layers,
        options,
        &emitters,
    )
}

#[allow(clippy::too_many_arguments)]
fn execute_scene_3d_inner(
    drawer: &FrameDrawer<'_, '_>,
    renderer: &Scene3dRenderer,
    cache: &mut Scene3dAssetCache,
    mut particle_pass: Option<&mut ParticlePass>,
    passes: Option<&PersistentScenePasses>,
    encoder: &mut wgpu::CommandEncoder,
    base_scene: &Scene<'_>,
    frame: i64,
    size: (u32, u32),
    omit_guide_layers: bool,
    options: Scene3dViewOptions,
    emitters: &[SceneParticleEmitter],
) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
    // Nested 3D compositions inside a parent that is already sampling evaluate once per parent
    // sample at the parent's exact fractional sub-frame time (never multiplying N * M samples).
    let active_mb = (!base_scene.parent_sampling_motion_blur)
        .then_some(base_scene.timeline.scene_3d().motion_blur)
        .flatten()
        .and_then(|mb| {
            let sample_count = if omit_guide_layers {
                mb.samples.clamp(2, 64)
            } else {
                mb.preview_samples.clamp(1, 64)
            };
            let cam_has_dof = !options.view_preset.is_orthographic()
                && resolve_camera_state(
                    base_scene,
                    frame,
                    options.view_preset,
                    options.custom_orbit,
                )
                .dof_enabled;
            (sample_count >= 2 && (mb.shutter_degrees > 0.0 || (mb.accumulate_dof && cam_has_dof)))
                .then_some((mb, sample_count))
        });

    let effective_samples = active_mb.map_or(1, |(_, n)| n);
    // Bin membership follows integer timeline frames. Evaluate the first sample once
    // for the budget and reuse its bins, then recompute transforms at each sample time.
    let sample = |k: u32| {
        let scene = if let Some((mb, count)) = active_mb {
            let offset = base_scene.subframe_offset
                + (mb.shutter_phase / 360.0)
                + ((f64::from(k) + 0.5) / f64::from(count)) * (mb.shutter_degrees / 360.0);
            base_scene
                .with_parent_sampling_motion_blur(true)
                .with_subframe(offset)
        } else {
            *base_scene
        };
        (scene, scene_bins(&scene, frame, omit_guide_layers))
    };
    let (first_scene, first_bins) = sample(0);
    let per_sample_bytes = check_scene_3d_memory_budget(
        drawer.device,
        renderer,
        base_scene,
        frame,
        size,
        effective_samples,
        &first_bins,
        !emitters.is_empty(),
    )?;

    if let Some((mb, sample_count)) = active_mb {
        let accum_pass = renderer.accum(drawer.device);
        let mut accum = accum_pass.begin(drawer.device, renderer.pool(), size);
        let mut scratch = Scene3dSampleScratch::default();
        let submit_queue = drawer_queue(drawer);
        let batch_size = motion_blur_batch_size(per_sample_bytes, &first_bins);
        let mut prev_submission: Option<wgpu::SubmissionIndex> = None;
        let convert_srgb = drawer.color.is_none();
        let mut diag = RenderGraphDiagnostics::default();

        let samples =
            std::iter::once((first_scene, first_bins)).chain((1..sample_count).map(sample));
        for (k, (scene, bins)) in (0..sample_count).zip(samples) {
            scratch.begin_sample();
            let dof_jitter = mb.accumulate_dof.then_some((k, sample_count));
            let (raw, sample_diag, sample_is_linear) = execute_scene_3d_sample(
                drawer,
                renderer,
                cache,
                particle_pass.as_deref_mut(),
                passes,
                encoder,
                scene,
                frame,
                bins,
                dof_jitter,
                true,
                size,
                omit_guide_layers,
                options,
                emitters,
                Some(&mut scratch),
            )?;
            diag = sample_diag;
            let sub_pic = drawer.flush_layers_into_scratch(
                encoder,
                &raw,
                size,
                &mut scratch.sample_composite,
            )?;
            accum_pass.accumulate(
                drawer.device,
                encoder,
                &mut accum,
                &sub_pic,
                k,
                convert_srgb && !sample_is_linear,
            );
            drop(sub_pic);
            drop(raw);
            if let Some(q) = submit_queue
                && (k + 1) % batch_size == 0
                && k + 1 < sample_count
            {
                submit_motion_blur_batch(
                    drawer.device,
                    q,
                    encoder,
                    drawer.text,
                    &mut prev_submission,
                );
            }
        }
        let reuse_out = scratch.take_resolve_target();
        let final_pic = accum_pass.resolve_into(
            drawer.device,
            encoder,
            renderer.pool(),
            accum,
            sample_count,
            convert_srgb,
            reuse_out,
        );
        return Ok((
            vec![PlacedLayer {
                placement: full_canvas_placement(size, 0),
                source: Source::Drawn(Rc::new(final_pic)),
                mask: None,
            }],
            diag,
        ));
    }

    let (raw, diag, _) = execute_scene_3d_sample(
        drawer,
        renderer,
        cache,
        particle_pass,
        passes,
        encoder,
        first_scene,
        frame,
        first_bins,
        None,
        false,
        size,
        omit_guide_layers,
        options,
        emitters,
        None,
    )?;
    let placed = raw
        .into_iter()
        .map(|(placement, source)| {
            let mask = drawer.rasterize_mask(&placement.masks, size)?;
            Ok(PlacedLayer {
                placement,
                source,
                mask,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok((placed, diag))
}

type SampleRenderOutput = (Vec<(LayerPlacement, Source)>, RenderGraphDiagnostics, bool);

#[allow(clippy::too_many_arguments)]
fn execute_scene_3d_sample(
    drawer: &FrameDrawer<'_, '_>,
    renderer: &Scene3dRenderer,
    cache: &mut Scene3dAssetCache,
    mut particle_pass: Option<&mut ParticlePass>,
    passes: Option<&PersistentScenePasses>,
    encoder: &mut wgpu::CommandEncoder,
    root_scene: Scene<'_>,
    frame: i64,
    bins: Vec<RenderBin<'_>>,
    dof_jitter: Option<(u32, u32)>,
    accumulating_motion_blur: bool,
    size: (u32, u32),
    omit_guide_layers: bool,
    options: Scene3dViewOptions,
    emitters: &[SceneParticleEmitter],
    mut scratch: Option<&mut Scene3dSampleScratch>,
) -> Result<SampleRenderOutput, String> {
    if let Some(p) = passes {
        p.record_scene3d_sample();
    }
    let bins_have_2d = bins.iter().any(|b| matches!(b, RenderBin::Pass2D { .. }));
    let subframe_encode = SubframeEncode::resolve(
        accumulating_motion_blur,
        root_scene.timeline.scene_3d().linear_shading,
        drawer.color.is_some(),
        bins_have_2d,
    );
    let mut camera = resolve_camera_state(
        &root_scene,
        frame,
        options.view_preset,
        options.custom_orbit,
    );
    if let Some((sample_idx, total_samples)) = dof_jitter {
        camera = jitter_camera_for_dof(&camera, sample_idx, total_samples);
    }
    let shadow_extent = (root_scene.logical.0.max(root_scene.logical.1) as f32).max(256.0);
    let shadow_fit = root_scene
        .timeline
        .lights()
        .iter()
        .any(|l| l.enabled && l.casts_shadows && l.shadow_fit_camera)
        .then(|| ShadowFitContext {
            camera: &camera,
            scene_bounds: compute_scene_3d_bounds(drawer.project, &bins),
        });
    let lights = resolve_active_lights_with_fit(
        &root_scene,
        root_scene.frame_time(frame),
        shadow_extent,
        shadow_fit.as_ref(),
    );
    let active_camera = (options.show_camera_wireframe
        && options.view_preset != CameraViewPreset::ActiveCamera)
        .then(|| resolve_camera_state(&root_scene, frame, CameraViewPreset::ActiveCamera, None));

    let draws = if omit_guide_layers {
        root_scene.timeline.draws_for_export(frame)
    } else {
        root_scene.timeline.draws_at(frame)
    };

    let mut diag = RenderGraphDiagnostics {
        total_nodes: bins.len(),
        rendered_nodes: bins.len(),
        ..RenderGraphDiagnostics::default()
    };

    let mut raw: Vec<(LayerPlacement, Source)> = Vec::new();
    let total_bins = bins.len();
    let first_3d_bin_idx = bins
        .iter()
        .position(|b| matches!(b, RenderBin::Bin3D { .. }));
    let last_3d_bin_idx = last_non_barrier_3d_bin_index(&bins);
    let mut particles_rendered = false;

    for (bin_idx, bin) in bins.into_iter().enumerate() {
        match bin {
            RenderBin::Pass2D {
                draw_index,
                comp_id,
                frame: pass_frame,
                subframe_offset: pass_subframe,
            } => {
                let (pass_scene, owned_draws) = if comp_id.as_deref() != root_scene.comp {
                    if let Some(cid) = comp_id.as_deref() {
                        let Some(mut inner) =
                            Scene::composition(drawer.project, cid, root_scene.measurer)
                        else {
                            continue;
                        };
                        inner.canvas = root_scene.canvas;
                        inner.subframe_offset = pass_subframe;
                        inner.parent_sampling_motion_blur = root_scene.parent_sampling_motion_blur;
                        let d = if omit_guide_layers {
                            inner.timeline.draws_for_export(pass_frame)
                        } else {
                            inner.timeline.draws_at(pass_frame)
                        };
                        (inner, Some(d))
                    } else {
                        (root_scene, None)
                    }
                } else {
                    (root_scene, None)
                };
                let draw_slice = owned_draws.as_deref().unwrap_or(&draws);
                let Some(draw) = draw_slice.get(draw_index) else {
                    continue;
                };
                match draw {
                    Draw::Layer(layer) => {
                        let mut drawn = Vec::new();
                        drawer.draw_layer_with_passes(
                            encoder,
                            &pass_scene,
                            layer,
                            pass_frame,
                            omit_guide_layers,
                            &mut drawn,
                            passes,
                        )?;
                        raw.extend(drawer.finish_layer_with_passes(
                            encoder,
                            &pass_scene,
                            layer,
                            drawn,
                            MatteInput::OnDemand,
                            LayerFinishOptions {
                                frame: pass_frame,
                                omit_guide_layers,
                                strip_masks_and_blend: false,
                            },
                            None,
                            passes,
                        )?);
                    }
                    Draw::Transition(t) => {
                        raw.push(drawer.transition(
                            encoder,
                            &pass_scene,
                            t,
                            pass_frame,
                            omit_guide_layers,
                        )?);
                    }
                    Draw::Adjustment(adj) => {
                        let effects = pass_scene.timeline.adjustment_effects(adj, pass_frame);
                        if effects.is_empty() || raw.is_empty() {
                            continue;
                        }
                        let below_pic = drawer.flush_layers_to_picture(encoder, &raw, size)?;
                        raw.clear();
                        let result = drawer.run_effect_chain_with_passes(
                            encoder,
                            &pass_scene,
                            &adj.id,
                            &below_pic,
                            &effects,
                            (pass_frame, omit_guide_layers),
                            passes,
                        )?;
                        raw.push((
                            full_canvas_placement(size, 0),
                            Source::Drawn(Rc::new(result)),
                        ));
                    }
                }
            }
            RenderBin::Bin3D {
                items,
                isolated_barrier,
            } => {
                let wireframe = if bin_idx + 1 == total_bins {
                    build_view_wireframe(active_camera.as_ref(), &root_scene, &lights)
                } else {
                    Vec::new()
                };
                let bin_emitters = if last_3d_bin_idx == Some(bin_idx) && !emitters.is_empty() {
                    particles_rendered = true;
                    emitters
                } else {
                    &[][..]
                };
                let bin_pic = render_3d_bin(
                    drawer,
                    renderer,
                    cache,
                    particle_pass.as_deref_mut(),
                    passes,
                    encoder,
                    &root_scene,
                    size,
                    &camera,
                    if items.is_empty() { &[] } else { &lights },
                    &items,
                    isolated_barrier,
                    &wireframe,
                    bin_emitters,
                    frame,
                    omit_guide_layers,
                    first_3d_bin_idx == Some(bin_idx),
                    subframe_encode,
                    scratch.as_deref_mut(),
                )?;
                if isolated_barrier && items.len() == 1 {
                    let barrier = items[0].layer;
                    let barrier_placement = full_canvas_placement(size, barrier.blend_mode);
                    let finished = finish_barrier_layer(
                        drawer,
                        encoder,
                        &root_scene,
                        barrier,
                        (barrier_placement, Source::Drawn(bin_pic)),
                        frame,
                        omit_guide_layers,
                        passes,
                    )?;
                    raw.extend(finished);
                } else {
                    raw.push((full_canvas_placement(size, 0), Source::Drawn(bin_pic)));
                }
            }
        }
    }

    if !emitters.is_empty()
        && !particles_rendered
        && let (Some(ppass), Some(queue)) = (particle_pass, drawer_queue(drawer))
    {
        let pic = draw_particle_only_bin(
            drawer,
            renderer,
            ppass,
            queue,
            encoder,
            size,
            &camera,
            emitters,
            frame,
            root_scene.fps as f32,
            scratch,
        );
        raw.push((full_canvas_placement(size, 0), Source::Drawn(pic)));
    }

    if let Some(node_cache) = drawer.node_cache {
        let (vram_bytes, ssd_bytes) = node_cache.snapshot_sizes();
        diag.vram_bytes = vram_bytes;
        diag.ssd_bytes = ssd_bytes;
    }

    Ok((raw, diag, subframe_encode == SubframeEncode::DeferLinear))
}

fn drawer_queue<'a>(drawer: &'a FrameDrawer<'_, '_>) -> Option<&'a wgpu::Queue> {
    drawer
        .queue
        .or_else(|| drawer.video.and_then(|v| v.queue))
        .or_else(|| drawer.text.map(|t| t.queue))
}

fn ensure_gltf_cached(
    cache: &mut Scene3dAssetCache,
    device: &wgpu::Device,
    drawer: &FrameDrawer<'_, '_>,
    media_id: &str,
) -> Result<Arc<CachedGltfGpu>, String> {
    let path = resolve_media_file(drawer, media_id)?;
    cache
        .gltf_models
        .get_or_load(device, drawer_queue(drawer), media_id, &path)
}

#[allow(clippy::too_many_arguments)]
fn render_3d_bin(
    drawer: &FrameDrawer<'_, '_>,
    renderer: &Scene3dRenderer,
    cache: &mut Scene3dAssetCache,
    particle_pass: Option<&mut ParticlePass>,
    passes: Option<&PersistentScenePasses>,
    encoder: &mut wgpu::CommandEncoder,
    root_scene: &Scene<'_>,
    canvas_size: (u32, u32),
    camera: &Scene3dCameraState,
    lights: &[ResolvedLight3D],
    items: &[Bin3DItem<'_>],
    isolated_barrier: bool,
    wireframe: &[Scene3dWireVertex],
    emitters: &[SceneParticleEmitter],
    frame: i64,
    omit_guide_layers: bool,
    draw_sky: bool,
    subframe_encode: SubframeEncode,
    mut scratch: Option<&mut Scene3dSampleScratch>,
) -> Result<Rc<Picture>, String> {
    let scene_3d = root_scene.timeline.scene_3d();
    let (mut shading, prepared_sky) = prepare_shading_and_sky(
        drawer,
        renderer,
        encoder,
        scene_3d,
        draw_sky,
        subframe_encode,
        scratch.as_deref_mut().map(|s| &mut s.working_sky),
    )?;
    if camera.view_preset != CameraViewPreset::ActiveCamera {
        // The inspection views look from far away, where the film's fog would hide the scene.
        shading.fog_mode = Scene3dShadingOptions::default().fog_mode;
    }
    let sky_input = prepared_sky.as_ref().map(|s| s.as_input(drawer));
    let lights = prepare_lights_for_color(drawer.color, lights)?;
    let lights: &[ResolvedLight3D] = &lights;
    let has_lights = !lights.is_empty();
    let has_pbr_items = items.iter().any(|item| {
        matches!(item.layer.content, Content::GltfModel(_))
            || item.layer.material_3d.is_some()
            || lookup_extrusion(drawer.project, item).is_some()
    });

    // Zero-overhead PR-28 path when no lights, no extrusions, and no glTF models are active.
    if !has_lights && !has_pbr_items {
        return render_3d_bin_unlit(
            drawer,
            renderer,
            cache,
            particle_pass,
            passes,
            encoder,
            root_scene,
            canvas_size,
            camera,
            items,
            isolated_barrier,
            wireframe,
            emitters,
            frame,
            omit_guide_layers,
            shading,
            sky_input,
            scratch,
        );
    }

    struct PreparedQuad {
        picture: Option<Rc<Picture>>,
        world_matrix: Mat4,
        size: (f32, f32),
        opacity: f32,
        blend_mode: u32,
        is_transparent: bool,
        material_3d: Option<LayerMaterial3D>,
    }

    struct PendingExtrusion {
        crop: editor_gpu::scene3d::gltf_pbr::MeshCrop,
        cached: Arc<CachedExtrusionGpu>,
        world_matrix: Mat4,
        opacity: f32,
        settings: ExtrusionSettings,
    }

    struct PendingGltf<'a> {
        cached: Arc<CachedGltfGpu>,
        world_matrix: Mat4,
        opacity: f32,
        model: &'a editor_core::project::GltfModelRef,
    }

    let mut prepared_quads: Vec<PreparedQuad> = Vec::new();
    let mut pending_extrusions: Vec<PendingExtrusion> = Vec::new();
    let mut pending_gltfs: Vec<PendingGltf<'_>> = Vec::new();
    let mut temp_pooled_textures: Vec<PooledTexture> = Vec::new();
    let mut needs_unit_lit_quad = false;
    let camera_vp = Mat4::from_cols_array(&camera.view_proj);
    let ndc_margin = if camera.dof_enabled { 0.35 } else { 0.02 };
    let shadow_vps: Vec<Mat4> = lights
        .iter()
        .filter(|l| l.casts_shadows && l.kind.supports_shadows() && l.intensity > 1e-5)
        .map(|l| Mat4::from_cols_array(&l.shadow_view_proj))
        .collect();

    for item in items {
        let opacity = item.opacity.clamp(0.0, 1.0);
        if opacity <= 1.0e-5 {
            continue;
        }
        let item_scene = resolve_bin_item_scene(drawer.project, root_scene, item)?;

        if let Content::GltfModel(model_ref) = &item.layer.content {
            let cached = ensure_gltf_cached(cache, drawer.device, drawer, &model_ref.media_id)?;
            pending_gltfs.push(PendingGltf {
                cached,
                world_matrix: item.world_matrix,
                opacity,
                model: model_ref,
            });
            continue;
        }

        if let Some(ext) = lookup_extrusion(drawer.project, item)
            && matches!(item.layer.content, Content::Text(_) | Content::Shape(_))
        {
            let contours =
                extract_extrusion_contours(drawer, &item_scene, item.layer, item.size, item.frame);
            if !contours.is_empty() {
                let key = extrusion_cache_key(item.layer, item.size, ext, &contours);
                let cached_ext = if let Some(hit) = cache.extrusions.get(key) {
                    Some(hit)
                } else {
                    let mesh_cpu = extrude_contours(
                        &contours,
                        [(item.size.0 * 0.5) as f32, (item.size.1 * 0.5) as f32],
                        ext,
                    );
                    if mesh_cpu.is_empty() {
                        None
                    } else {
                        let v_len = mesh_cpu.vertices.len();
                        let i_len = mesh_cpu.indices.len();
                        let gpu = GpuMesh::upload(
                            drawer.device,
                            &format!("scene3d extrude {}", item.layer.id),
                            &mesh_cpu.vertices,
                            &mesh_cpu.indices,
                        );
                        Some(cache.extrusions.insert(
                            key,
                            v_len,
                            i_len,
                            CachedExtrusionGpu {
                                mesh: gpu,
                                front_range: mesh_cpu.front_range,
                                bevel_range: mesh_cpu.bevel_range,
                                side_range: mesh_cpu.side_range,
                            },
                        ))
                    }
                };
                if let Some(cached) = cached_ext {
                    pending_extrusions.push(PendingExtrusion {
                        crop: super::scene3d_layers::extrusion_crop(
                            &item_scene,
                            item.layer,
                            item.size,
                            item.frame,
                        ),
                        cached,
                        world_matrix: item.world_matrix,
                        opacity,
                        settings: *ext,
                    });
                    continue;
                }
            }
        }

        let quad_size = (item.size.0 as f32, item.size.1 as f32);
        if !isolated_barrier
            && !quad_intersects_frustum(item.world_matrix, quad_size, camera_vp, ndc_margin)
        {
            let casts = item.layer.material_3d.map(|m| m.casts_shadows);
            let in_shadow = opacity > 1e-3
                && casts != Some(false)
                && shadow_vps
                    .iter()
                    .any(|&svp| quad_intersects_frustum(item.world_matrix, quad_size, svp, 0.02));
            if !in_shadow {
                continue;
            }
            if casts == Some(true) {
                needs_unit_lit_quad = true;
                prepared_quads.push(PreparedQuad {
                    picture: None,
                    world_matrix: item.world_matrix,
                    size: quad_size,
                    opacity,
                    blend_mode: item.blend_mode,
                    is_transparent: opacity < 0.999 || item.blend_mode != 0,
                    material_3d: item.layer.material_3d,
                });
                continue;
            }
        }

        let Some((pic, is_transparent)) = prepare_3d_quad_picture(
            drawer,
            renderer,
            cache,
            encoder,
            &item_scene,
            item,
            camera,
            canvas_size,
            omit_guide_layers,
            passes,
        )?
        else {
            continue;
        };
        let use_pbr_quad = has_lights
            || item.layer.material_3d.is_some()
            || (has_pbr_items && item.blend_mode == 0);
        needs_unit_lit_quad |= use_pbr_quad;
        let transparent = is_transparent || opacity < 0.999 || item.blend_mode != 0;
        prepared_quads.push(PreparedQuad {
            picture: Some(pic),
            world_matrix: item.world_matrix,
            size: quad_size,
            opacity,
            blend_mode: item.blend_mode,
            is_transparent: transparent,
            material_3d: item.layer.material_3d,
        });
    }

    // Upload staging textures on encoder only when a glTF model was cached without a queue.
    let mut gltf_tex_indices: Vec<Vec<Option<usize>>> = Vec::with_capacity(pending_gltfs.len());
    for g in &pending_gltfs {
        let mut per_prim = Vec::with_capacity(g.cached.primitives.len());
        for prim in &g.cached.primitives {
            if prim.base_color_pic.is_some() {
                per_prim.push(None);
            } else if let Some((tw, th, rgba)) = &prim.material.base_color_rgba {
                let tex = upload_rgba8_on_encoder(
                    drawer.device,
                    encoder,
                    renderer.pool(),
                    "scene3d gltf baseColor",
                    (*tw, *th),
                    rgba,
                );
                let idx = temp_pooled_textures.len();
                temp_pooled_textures.push(tex);
                per_prim.push(Some(idx));
            } else {
                per_prim.push(None);
            }
        }
        gltf_tex_indices.push(per_prim);
    }

    let unit_quad_mesh = needs_unit_lit_quad.then(|| cache.unit_lit_quad(drawer.device));
    let mut unlit_quads: Vec<Scene3dQuad<'_>> = Vec::new();
    let mut pbr_draws: Vec<PbrDrawItem<'_>> = Vec::new();

    for q in &prepared_quads {
        let route_pbr =
            has_lights || q.material_3d.is_some() || (has_pbr_items && q.blend_mode == 0);
        if route_pbr && let Some(mesh) = unit_quad_mesh {
            let size_scale = Mat4::from_scale(Vec3::new(q.size.0, q.size.1, 1.0));
            pbr_draws.push(PbrDrawItem {
                mesh,
                index_range: 0..mesh.index_count,
                world_matrix: q.world_matrix * size_scale,
                material: quad_pbr_material(q.material_3d, has_lights, q.opacity, q.is_transparent),
                base_color_view: q.picture.as_ref().map(|p| p.sampled_view()),
                clamp_uv: true,
                crop: Default::default(),
            });
        } else if let Some(picture) = q.picture.as_deref() {
            unlit_quads.push(Scene3dQuad {
                picture,
                world_matrix: q.world_matrix,
                size: q.size,
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                opacity: q.opacity,
                blend_mode: q.blend_mode,
                alpha_cutoff: 1.0e-4,
                is_transparent: q.is_transparent,
            });
        }
    }

    for ext in &pending_extrusions {
        let cached = &ext.cached;
        for (range, mat) in [
            (&cached.front_range, &ext.settings.front_material),
            (&cached.bevel_range, &ext.settings.bevel_material),
            (&cached.side_range, &ext.settings.side_material),
        ] {
            if range.is_empty() {
                continue;
            }
            let mut params = PbrMaterialParams::from(mat);
            decode_extrusion_material_srgb(&mut params, shading.decode_srgb_input);
            params.opacity *= ext.opacity;
            pbr_draws.push(PbrDrawItem {
                mesh: &cached.mesh,
                index_range: range.clone(),
                world_matrix: ext.world_matrix,
                material: params,
                base_color_view: None,
                clamp_uv: false,
                crop: ext.crop,
            });
        }
    }

    for (gi, g) in pending_gltfs.iter().enumerate() {
        let cached = &g.cached;
        let m = g.model;
        let scale_mat = Mat4::from_scale(Vec3::splat((m.scale as f32).max(1e-4)));
        let raw_tint = m.base_color_tint.map(|v| v as f32);
        for (pi, prim) in cached.primitives.iter().enumerate() {
            let tex_view = prim
                .base_color_pic
                .as_ref()
                .map(|p| p.sampled_view())
                .or_else(|| {
                    gltf_tex_indices
                        .get(gi)
                        .and_then(|v| v.get(pi))
                        .and_then(|opt| *opt)
                        .map(|idx| temp_pooled_textures[idx].view())
                });
            let tint = convert_gltf_tint(drawer.color, shading.decode_srgb_input, raw_tint)?;
            let base_color = [
                prim.material.base_color_factor[0] * tint[0],
                prim.material.base_color_factor[1] * tint[1],
                prim.material.base_color_factor[2] * tint[2],
                prim.material.base_color_factor[3] * tint[3],
            ];
            pbr_draws.push(PbrDrawItem {
                mesh: &prim.mesh,
                index_range: 0..prim.mesh.index_count,
                world_matrix: g.world_matrix * scale_mat * prim.node_matrix,
                material: PbrMaterialParams {
                    base_color,
                    metallic: m
                        .metallic_override
                        .map_or(prim.material.metallic_factor, |v| v as f32),
                    roughness: m
                        .roughness_override
                        .map_or(prim.material.roughness_factor, |v| v as f32),
                    ibl_intensity: m.ibl_intensity as f32,
                    opacity: g.opacity,
                    emissive: prim.material.emissive_factor,
                    alpha_cutoff: prim.material.alpha_cutoff,
                    casts_shadows: m.casts_shadows,
                    receives_shadows: m.receives_shadows,
                    shadow_strength: 1.0,
                    reflection: 0.0,
                    fresnel_glass: false,
                    double_sided: prim.material.double_sided,
                    unlit: false,
                    has_alpha: base_color[3] < 0.999 || prim.tex_has_alpha,
                },
                base_color_view: tex_view,
                clamp_uv: false,
                crop: Default::default(),
            });
        }
    }

    let global_ibl = if has_lights { 0.35 } else { 1.0 };
    let out = draw_lit_bin_pass(
        drawer,
        renderer,
        particle_pass,
        encoder,
        canvas_size,
        camera,
        lights,
        &unlit_quads,
        &pbr_draws,
        wireframe,
        emitters,
        frame,
        root_scene.fps as f32,
        global_ibl,
        shading,
        sky_input,
        scratch,
    );
    drop(pbr_draws);
    drop(temp_pooled_textures);
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn render_3d_bin_unlit(
    drawer: &FrameDrawer<'_, '_>,
    renderer: &Scene3dRenderer,
    cache: &mut Scene3dAssetCache,
    particle_pass: Option<&mut ParticlePass>,
    passes: Option<&PersistentScenePasses>,
    encoder: &mut wgpu::CommandEncoder,
    root_scene: &Scene<'_>,
    canvas_size: (u32, u32),
    camera: &Scene3dCameraState,
    items: &[Bin3DItem<'_>],
    isolated_barrier: bool,
    wireframe: &[Scene3dWireVertex],
    emitters: &[SceneParticleEmitter],
    frame: i64,
    omit_guide_layers: bool,
    shading: Scene3dShadingOptions,
    sky_input: Option<SkyPassInput<'_>>,
    scratch: Option<&mut Scene3dSampleScratch>,
) -> Result<Rc<Picture>, String> {
    let mut prepared = Vec::with_capacity(items.len());
    let camera_vp = Mat4::from_cols_array(&camera.view_proj);
    let ndc_margin = if camera.dof_enabled { 0.35 } else { 0.02 };

    for item in items {
        let opacity = item.opacity.clamp(0.0, 1.0);
        if opacity <= 1.0e-5 {
            continue;
        }
        let quad_size = (item.size.0 as f32, item.size.1 as f32);
        if !isolated_barrier
            && !quad_intersects_frustum(item.world_matrix, quad_size, camera_vp, ndc_margin)
        {
            continue;
        }
        let item_scene = resolve_bin_item_scene(drawer.project, root_scene, item)?;
        let Some((pic, is_transparent)) = prepare_3d_quad_picture(
            drawer,
            renderer,
            cache,
            encoder,
            &item_scene,
            item,
            camera,
            canvas_size,
            omit_guide_layers,
            passes,
        )?
        else {
            continue;
        };
        let transparent = is_transparent || opacity < 0.999 || item.blend_mode != 0;
        prepared.push((
            pic,
            item.world_matrix,
            quad_size,
            opacity,
            item.blend_mode,
            transparent,
        ));
    }

    let quads: Vec<Scene3dQuad<'_>> = prepared
        .iter()
        .map(
            |(picture, world_matrix, size, opacity, blend_mode, is_transparent)| Scene3dQuad {
                picture: picture.as_ref(),
                world_matrix: *world_matrix,
                size: *size,
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                opacity: *opacity,
                blend_mode: *blend_mode,
                alpha_cutoff: 1.0e-4,
                is_transparent: *is_transparent,
            },
        )
        .collect();

    Ok(draw_unlit_bin_pass(
        drawer,
        renderer,
        particle_pass,
        encoder,
        canvas_size,
        camera,
        &quads,
        wireframe,
        emitters,
        frame,
        root_scene.fps as f32,
        shading,
        sky_input,
        scratch,
    ))
}

#[allow(clippy::too_many_arguments)]
fn prepare_3d_quad_picture(
    drawer: &FrameDrawer<'_, '_>,
    renderer: &Scene3dRenderer,
    cache: &mut Scene3dAssetCache,
    encoder: &mut wgpu::CommandEncoder,
    item_scene: &Scene<'_>,
    item: &Bin3DItem<'_>,
    camera: &Scene3dCameraState,
    canvas_size: (u32, u32),
    omit_guide_layers: bool,
    passes: Option<&PersistentScenePasses>,
) -> Result<Option<(Rc<Picture>, bool)>, String> {
    let Some((pic, is_transparent, mip_handled)) = cache.static_layers.prepare_or_get(
        drawer,
        renderer,
        encoder,
        item_scene,
        item.layer,
        item.size,
        item.world_matrix,
        camera,
        canvas_size,
        item.frame,
        omit_guide_layers,
        passes,
    )?
    else {
        return Ok(None);
    };
    let pic = if mip_handled {
        pic
    } else {
        let needed = required_3d_mip_levels(
            item.world_matrix,
            (item.size.0 as f32, item.size.1 as f32),
            pic.dimensions(),
            camera,
            canvas_size,
        );
        let cacheable = matches!(item.layer.content, Content::Image { .. }) && !pic.is_pooled();
        cache.ensure_mipped(drawer.device, encoder, renderer, pic, cacheable, needed)
    };
    Ok(Some((pic, is_transparent)))
}

/// Conservative 6-plane homogeneous frustum test for a centered 3D quad (`wgpu` Z in `[0, 1]`).
pub(crate) fn quad_intersects_frustum(
    world_matrix: Mat4,
    (w, h): (f32, f32),
    vp: Mat4,
    ndc_margin: f32,
) -> bool {
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return true;
    }
    let (hw, hh, m, mvp) = (
        w * 0.5,
        h * 0.5,
        1.0 + ndc_margin.max(0.0),
        vp * world_matrix,
    );
    let cs =
        [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)].map(|(x, y)| mvp * Vec4::new(x, y, 0.0, 1.0));
    if cs.iter().any(|c| !c.is_finite()) {
        return true;
    }
    !(cs.iter().all(|c| c.x + m * c.w < 0.0)
        || cs.iter().all(|c| m * c.w - c.x < 0.0)
        || cs.iter().all(|c| c.y + m * c.w < 0.0)
        || cs.iter().all(|c| m * c.w - c.y < 0.0)
        || cs.iter().all(|c| c.z < 0.0)
        || cs.iter().all(|c| c.w - c.z < 0.0))
}

/// Computes the camera-space depth of a world point (useful for verifying Z-order and focus planes).
pub fn camera_space_depth(camera: &Scene3dCameraState, world_pos: Vec3) -> f32 {
    let view = Mat4::from_cols_array(&camera.view);
    view.transform_point3(world_pos).z
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::render_graph::scene3d_assets::gltf_texture_has_alpha;

    #[test]
    fn gltf_texture_has_alpha_distinguishes_opaque_and_translucent_textures() {
        assert!(!gltf_texture_has_alpha(None));
        let opaque = (2u32, 1u32, vec![255, 0, 0, 255, 0, 255, 0, 255]);
        assert!(!gltf_texture_has_alpha(Some(&opaque)));
        let translucent = (2u32, 1u32, vec![255, 0, 0, 255, 0, 255, 0, 128]);
        assert!(gltf_texture_has_alpha(Some(&translucent)));
    }

    #[test]
    fn last_non_barrier_3d_bin_index_skips_isolated_barrier_bins() {
        let project = editor_core::project::Project::parse(
            r##"{"schemaVersion":"2.1","id":"p","name":"p","metadata":{"width":64,"height":36,"fps":30},"timeline":{"tracks":[{"id":"t1","name":"V1","kind":"video","order":0,"visible":true,"muted":false,"solo":false,"volume":0,"items":[]}],"items":[{"id":"s1","type":"shape","trackId":"t1","from":0,"durationInFrames":10,"shapeType":"rectangle","fillColor":"#ff0000","transform3d":{"is3d":true,"position":[0,0,0]}}],"transitions":[],"keyframes":[],"compositions":[]}}"##,
        )
        .expect("project");
        let item = Bin3DItem {
            draw_index: 0,
            layer: &project.timeline.layers()[0],
            comp_id: None,
            frame: 0,
            subframe_offset: 0.0,
            world_matrix: Mat4::IDENTITY,
            size: (16.0, 16.0),
            opacity: 1.0,
            blend_mode: 0,
        };
        let bin = |isolated_barrier| RenderBin::Bin3D {
            items: vec![item.clone()],
            isolated_barrier,
        };
        assert_eq!(last_non_barrier_3d_bin_index(&[bin(true)]), None);
        assert_eq!(
            last_non_barrier_3d_bin_index(&[bin(false), bin(true)]),
            Some(0)
        );
    }
}
