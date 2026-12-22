//! Native 2.5D and 3D render-graph bin executor with 3D lights, pooled shadow maps,
//! watertight extruded 3D text & vector shapes, and glTF 2.0 / GLB PBR + IBL models.
//!
//! When a scene contains no 3D layers (`!scene_has_3d`), the caller stays on the 2D `RenderGraph`
//! executor with zero overhead. When 3D layers are present, this module splits the scene via
//! AE-style 2D/3D bin splitting (`split_render_bins`), renders each contiguous 3D bin through
//! [`Scene3dRenderer`] with a pooled `Depth32Float` buffer, optional 3D lights/shadows/PBR passes,
//! and optional GPU bokeh Depth of Field.

use crate::gltf_loader::{GltfMaterialData, load_gltf_file};
use crate::render_graph::particles::{ParticlePass, collect_scene_particle_emitters};
use crate::render_graph::scene3d_cache::{
    MippedPictureCache, StaticLayerPictureCache, required_3d_mip_levels,
};
use crate::render_graph::scene3d_layers::{
    build_view_wireframe, compute_scene_3d_bounds, extract_extrusion_contours, extrusion_cache_key,
    finish_barrier_layer, first_non_barrier_3d_bin_index, full_canvas_placement,
    last_non_barrier_3d_bin_index, lookup_extrusion, quad_pbr_material, resolve_media_file,
    upload_rgba8_on_encoder,
};
use crate::render_graph::{PersistentScenePasses, RenderGraphDiagnostics};
use crate::scene::{FrameDrawer, LayerFinishOptions, MatteInput, PlacedLayer, Source};
use editor_core::compose::Scene;
use editor_core::project::{
    CameraViewPreset, Content, CustomCameraOrbit, Draw, ExtrusionSettings, LayerMaterial3D,
    Scene3dCameraState,
};
use editor_core::scene3d::{
    Bin3DItem, RenderBin, resolve_camera_state, scene_has_3d, split_render_bins,
};
use editor_core::scene3d_lights::{ShadowFitContext, resolve_active_lights_with_fit};
use editor_gpu::compositing::{LayerPlacement, Picture};
use editor_gpu::pool::PooledTexture;
use editor_gpu::scene3d::{
    GpuMesh, PbrDrawItem, PbrMaterialParams, ResolvedLight3D, Scene3dQuad, Scene3dRenderer,
    Scene3dShadingOptions, Scene3dWireVertex, SkyPassInput, extrude_contours,
    jitter_camera_for_dof,
};
use editor_types::scene3d::srgb_to_linear_f32;
use glam::{Mat4, Vec3};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

/// Optional viewport overlay controls when rendering a 3D scene from a camera view.
#[derive(Clone, Copy, Debug, Default)]
pub struct Scene3dViewOptions {
    pub view_preset: CameraViewPreset,
    pub custom_orbit: Option<CustomCameraOrbit>,
    /// When true and viewing from a non-ActiveCamera preset (Top/Front/Custom), renders the
    /// ActiveCamera's wireframe frustum, light cones, and world origin axes into the 3D pass.
    pub show_camera_wireframe: bool,
}

struct CachedGltfPrimitiveGpu {
    mesh: GpuMesh,
    node_matrix: Mat4,
    material: GltfMaterialData,
    base_color_pic: Option<Picture>,
    tex_has_alpha: bool,
}

fn gltf_texture_has_alpha(base_color_rgba: Option<&(u32, u32, Vec<u8>)>) -> bool {
    base_color_rgba.is_some_and(|(_, _, px)| px.as_chunks::<4>().0.iter().any(|c| c[3] < 255))
}

struct CachedGltfGpu {
    primitives: Vec<CachedGltfPrimitiveGpu>,
}

struct CachedExtrusionGpu {
    mesh: GpuMesh,
    front_range: Range<u32>,
    bevel_range: Range<u32>,
    side_range: Range<u32>,
}

/// Reusable GPU asset cache for glTF models, extruded 3D text/shapes, lit 3D quads, and
/// hardware-mipmapped 3D layer textures across frames.
/// Dropping this cache releases every GPU buffer and pooled mipmap texture immediately with zero leaks.
#[derive(Default)]
pub struct Scene3dAssetCache {
    gltf_models: HashMap<String, CachedGltfGpu>,
    extrusions: HashMap<u64, CachedExtrusionGpu>,
    lit_quads: HashMap<(u32, u32), GpuMesh>,
    mipped_pictures: MippedPictureCache,
    static_layers: StaticLayerPictureCache,
}

impl Scene3dAssetCache {
    pub fn clear(&mut self) {
        self.gltf_models.clear();
        self.extrusions.clear();
        self.lit_quads.clear();
        self.mipped_pictures.clear();
        self.static_layers.clear();
    }

    pub fn cached_gltf_count(&self) -> usize {
        self.gltf_models.len()
    }

    pub fn cached_extrusion_count(&self) -> usize {
        self.extrusions.len()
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
    scene_has_3d(drawer.project, &root_scene, frame, omit_guide_layers)
        || !collect_scene_particle_emitters(&root_scene, frame, omit_guide_layers).is_empty()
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
    let emitters = collect_scene_particle_emitters(&root_scene, frame, omit_guide_layers);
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
                    &root_scene,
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
            &root_scene,
            frame,
            size,
            omit_guide_layers,
            options,
            &emitters,
        )
    }
}

/// Executes a non-collapsed nested composition's own 3D scene (honoring that composition's own
/// `cameras`, `lights`, and `scene3d` settings).
pub(crate) fn execute_nested_scene_3d(
    drawer: &FrameDrawer<'_, '_>,
    encoder: &mut wgpu::CommandEncoder,
    scene: &Scene<'_>,
    frame: i64,
    size: (u32, u32),
    omit_guide_layers: bool,
) -> Result<Vec<PlacedLayer>, String> {
    let measurer = drawer
        .text
        .map(|kit| kit as &dyn editor_core::text::Measurer);
    let nested_scene = Scene {
        canvas: (f64::from(size.0), f64::from(size.1)),
        measurer: scene.measurer.or(measurer),
        ..*scene
    };
    let emitters = collect_scene_particle_emitters(&nested_scene, frame, omit_guide_layers);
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
    let (placed, _) = execute_scene_3d_inner(
        drawer,
        &renderer,
        &mut cache,
        ppass.as_mut(),
        None,
        encoder,
        &nested_scene,
        frame,
        size,
        omit_guide_layers,
        Scene3dViewOptions::default(),
        &emitters,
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
    let renderer = Scene3dRenderer::new(
        drawer.device,
        drawer.format,
        drawer.compositor.working(),
        drawer.compositor.pool().clone(),
    );
    execute_scene_3d_with_renderer(
        drawer,
        &renderer,
        encoder,
        frame,
        size,
        omit_guide_layers,
        options,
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
    emitters: &[(String, editor_core::particles::ParticleSystemSpec, f32)],
) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
    if let Some(mb) = base_scene.timeline.scene_3d().motion_blur {
        let sample_count = if omit_guide_layers {
            mb.samples.clamp(2, 64)
        } else {
            mb.preview_samples.clamp(1, 64)
        };
        let cam_has_dof = !options.view_preset.is_orthographic()
            && resolve_camera_state(base_scene, frame, options.view_preset, options.custom_orbit)
                .dof_enabled;
        if sample_count >= 2 && (mb.shutter_degrees > 0.0 || (mb.accumulate_dof && cam_has_dof)) {
            let accum_pass = renderer.accum(drawer.device);
            let mut accum = accum_pass.begin(drawer.device, renderer.pool(), size);
            let convert_srgb = drawer.color.is_none();
            let mut diag = RenderGraphDiagnostics::default();
            for k in 0..sample_count {
                let subframe_offset = base_scene.subframe_offset
                    + (mb.shutter_phase / 360.0)
                    + ((f64::from(k) + 0.5) / f64::from(sample_count))
                        * (mb.shutter_degrees / 360.0);
                let dof_jitter = mb.accumulate_dof.then_some((k, sample_count));
                let (raw, sample_diag) = execute_scene_3d_sample(
                    drawer,
                    renderer,
                    cache,
                    particle_pass.as_deref_mut(),
                    passes,
                    encoder,
                    base_scene,
                    frame,
                    subframe_offset,
                    dof_jitter,
                    size,
                    omit_guide_layers,
                    options,
                    emitters,
                )?;
                diag = sample_diag;
                let sub_pic = drawer.flush_layers_to_picture(encoder, &raw, size)?;
                accum_pass.accumulate(
                    drawer.device,
                    encoder,
                    &mut accum,
                    &sub_pic,
                    k,
                    convert_srgb,
                );
            }
            let final_pic = accum_pass.resolve(
                drawer.device,
                encoder,
                renderer.pool(),
                accum,
                sample_count,
                convert_srgb,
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
    }

    let (raw, diag) = execute_scene_3d_sample(
        drawer,
        renderer,
        cache,
        particle_pass,
        passes,
        encoder,
        base_scene,
        frame,
        base_scene.subframe_offset,
        None,
        size,
        omit_guide_layers,
        options,
        emitters,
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

#[allow(clippy::too_many_arguments)]
fn execute_scene_3d_sample(
    drawer: &FrameDrawer<'_, '_>,
    renderer: &Scene3dRenderer,
    cache: &mut Scene3dAssetCache,
    mut particle_pass: Option<&mut ParticlePass>,
    passes: Option<&PersistentScenePasses>,
    encoder: &mut wgpu::CommandEncoder,
    base_scene: &Scene<'_>,
    frame: i64,
    subframe_offset: f64,
    dof_jitter: Option<(u32, u32)>,
    size: (u32, u32),
    omit_guide_layers: bool,
    options: Scene3dViewOptions,
    emitters: &[(String, editor_core::particles::ParticleSystemSpec, f32)],
) -> Result<(Vec<(LayerPlacement, Source)>, RenderGraphDiagnostics), String> {
    let root_scene = base_scene.with_subframe(subframe_offset);
    let bins = split_render_bins(drawer.project, &root_scene, frame, omit_guide_layers);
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
    let first_3d_bin_idx = first_non_barrier_3d_bin_index(&bins);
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
                        drawer.draw_layer(
                            encoder,
                            &pass_scene,
                            layer,
                            pass_frame,
                            omit_guide_layers,
                            &mut drawn,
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
                if items.is_empty() {
                    continue;
                }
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
                    &lights,
                    &items,
                    &wireframe,
                    bin_emitters,
                    frame,
                    omit_guide_layers,
                    first_3d_bin_idx == Some(bin_idx),
                )?;
                if isolated_barrier && items.len() == 1 {
                    let barrier = items[0].layer;
                    let barrier_placement = full_canvas_placement(size, barrier.blend_mode);
                    let finished = finish_barrier_layer(
                        drawer,
                        encoder,
                        &root_scene,
                        barrier,
                        (barrier_placement, Source::Drawn(Rc::new(bin_pic))),
                        frame,
                        omit_guide_layers,
                        passes,
                    )?;
                    raw.extend(finished);
                } else {
                    raw.push((
                        full_canvas_placement(size, 0),
                        Source::Drawn(Rc::new(bin_pic)),
                    ));
                }
            }
        }
    }

    if !emitters.is_empty()
        && !particles_rendered
        && let (Some(ppass), Some(queue)) = (
            particle_pass,
            drawer
                .queue
                .or_else(|| drawer.video.and_then(|v| v.queue))
                .or_else(|| drawer.text.map(|t| t.queue)),
        )
    {
        let mut target = renderer.begin_bin(drawer.device, size);
        renderer.draw_quads_into(drawer.device, encoder, &mut target, &camera, &[]);
        for (_, spec, opacity) in emitters {
            ppass.render_into_bin(
                drawer.device,
                queue,
                encoder,
                &mut target,
                &camera,
                spec,
                frame,
                root_scene.fps as f32,
                *opacity,
                None,
            );
        }
        let pic = renderer.finalize_bin(drawer.device, encoder, target, &camera);
        raw.push((full_canvas_placement(size, 0), Source::Drawn(Rc::new(pic))));
    }

    if let Some(node_cache) = drawer.node_cache {
        let (vram_bytes, ssd_bytes) = node_cache.snapshot_sizes();
        diag.vram_bytes = vram_bytes;
        diag.ssd_bytes = ssd_bytes;
    }

    Ok((raw, diag))
}

fn ensure_gltf_cached(
    cache: &mut Scene3dAssetCache,
    device: &wgpu::Device,
    drawer: &FrameDrawer<'_, '_>,
    media_id: &str,
) -> Result<String, String> {
    let path = resolve_media_file(drawer, media_id)?;
    let key = path.to_string_lossy().into_owned();
    let queue = drawer
        .queue
        .or_else(|| drawer.video.and_then(|v| v.queue))
        .or_else(|| drawer.text.map(|t| t.queue));
    if !cache.gltf_models.contains_key(&key) {
        let loaded = load_gltf_file(&path)?;
        let mut prims = Vec::with_capacity(loaded.primitives.len());
        for (i, prim) in loaded.primitives.into_iter().enumerate() {
            let mesh = GpuMesh::upload(
                device,
                &format!("scene3d gltf {media_id}#{i}"),
                &prim.vertices,
                &prim.indices,
            );
            let tex_has_alpha = gltf_texture_has_alpha(prim.material.base_color_rgba.as_ref());
            let base_color_pic = match (&prim.material.base_color_rgba, queue) {
                (Some((tw, th, rgba)), Some(q)) => {
                    Some(Picture::upload(device, q, rgba, (*tw, *th)))
                }
                _ => None,
            };
            prims.push(CachedGltfPrimitiveGpu {
                mesh,
                node_matrix: prim.node_matrix,
                material: prim.material,
                base_color_pic,
                tex_has_alpha,
            });
        }
        cache
            .gltf_models
            .insert(key.clone(), CachedGltfGpu { primitives: prims });
    } else if let Some(q) = queue
        && let Some(cached) = cache.gltf_models.get_mut(&key)
    {
        for prim in &mut cached.primitives {
            if prim.base_color_pic.is_none()
                && let Some((tw, th, rgba)) = &prim.material.base_color_rgba
            {
                prim.base_color_pic = Some(Picture::upload(device, q, rgba, (*tw, *th)));
            }
        }
    }
    Ok(key)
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
    wireframe: &[Scene3dWireVertex],
    emitters: &[(String, editor_core::particles::ParticleSystemSpec, f32)],
    frame: i64,
    omit_guide_layers: bool,
    draw_sky: bool,
) -> Result<Picture, String> {
    let scene_3d = root_scene.timeline.scene_3d();
    let shading = Scene3dShadingOptions::for_scene(scene_3d.linear_shading, drawer.color.is_some())
        .with_fog(scene_3d.fog.as_ref());
    let sky_input = draw_sky
        .then_some(scene_3d.sky.as_ref())
        .flatten()
        .map(|settings| SkyPassInput {
            settings,
            image_view: settings
                .media_id
                .as_deref()
                .and_then(|mid| (drawer.pictures)(mid).map(|(p, _)| p.sampled_view())),
        });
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
            wireframe,
            emitters,
            frame,
            omit_guide_layers,
            shading,
            sky_input,
        );
    }

    struct PreparedQuad {
        picture: Rc<Picture>,
        world_matrix: Mat4,
        size: (f32, f32),
        quad_key: (u32, u32),
        opacity: f32,
        blend_mode: u32,
        is_transparent: bool,
        material_3d: Option<LayerMaterial3D>,
    }

    struct PendingExtrusion {
        cache_key: u64,
        world_matrix: Mat4,
        opacity: f32,
        settings: ExtrusionSettings,
    }

    struct PendingGltf {
        cache_key: String,
        world_matrix: Mat4,
        opacity: f32,
        scale: f32,
        ibl_intensity: f32,
        casts_shadows: bool,
        receives_shadows: bool,
        metallic_override: Option<f32>,
        roughness_override: Option<f32>,
        base_color_tint: [f32; 4],
    }

    let mut prepared_quads: Vec<PreparedQuad> = Vec::new();
    let mut pending_extrusions: Vec<PendingExtrusion> = Vec::new();
    let mut pending_gltfs: Vec<PendingGltf> = Vec::new();
    let mut temp_pooled_textures: Vec<PooledTexture> = Vec::new();

    for item in items {
        let opacity = item.opacity.clamp(0.0, 1.0);
        if opacity <= 1.0e-5 {
            continue;
        }
        let item_scene = if item.comp_id.as_deref() == root_scene.comp {
            root_scene.with_subframe(item.subframe_offset)
        } else {
            match item.comp_id.as_deref() {
                None => root_scene.with_subframe(item.subframe_offset),
                Some(cid) => Scene::composition(drawer.project, cid, root_scene.measurer)
                    .map(|s| s.with_subframe(item.subframe_offset))
                    .ok_or_else(|| format!("missing composition `{cid}` in 3D bin"))?,
            }
        };

        if let Content::GltfModel(model_ref) = &item.layer.content {
            let cache_key = ensure_gltf_cached(cache, drawer.device, drawer, &model_ref.media_id)?;
            pending_gltfs.push(PendingGltf {
                cache_key,
                world_matrix: item.world_matrix,
                opacity,
                scale: model_ref.scale as f32,
                ibl_intensity: model_ref.ibl_intensity as f32,
                casts_shadows: model_ref.casts_shadows,
                receives_shadows: model_ref.receives_shadows,
                metallic_override: model_ref.metallic_override.map(|v| v as f32),
                roughness_override: model_ref.roughness_override.map(|v| v as f32),
                base_color_tint: [
                    model_ref.base_color_tint[0] as f32,
                    model_ref.base_color_tint[1] as f32,
                    model_ref.base_color_tint[2] as f32,
                    model_ref.base_color_tint[3] as f32,
                ],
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
                if let std::collections::hash_map::Entry::Vacant(slot) = cache.extrusions.entry(key)
                {
                    let mesh_cpu = extrude_contours(
                        &contours,
                        [(item.size.0 * 0.5) as f32, (item.size.1 * 0.5) as f32],
                        ext,
                    );
                    if !mesh_cpu.is_empty() {
                        let gpu = GpuMesh::upload(
                            drawer.device,
                            &format!("scene3d extrude {}", item.layer.id),
                            &mesh_cpu.vertices,
                            &mesh_cpu.indices,
                        );
                        slot.insert(CachedExtrusionGpu {
                            mesh: gpu,
                            front_range: mesh_cpu.front_range,
                            bevel_range: mesh_cpu.bevel_range,
                            side_range: mesh_cpu.side_range,
                        });
                    }
                }
                if cache.extrusions.contains_key(&key) {
                    pending_extrusions.push(PendingExtrusion {
                        cache_key: key,
                        world_matrix: item.world_matrix,
                        opacity,
                        settings: *ext,
                    });
                    continue;
                }
            }
        }

        let Some((pic, is_transparent, mip_handled)) = cache.static_layers.prepare_or_get(
            drawer,
            renderer,
            encoder,
            &item_scene,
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
            continue;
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
        let w = (item.size.0.round() as u32).max(1);
        let h = (item.size.1.round() as u32).max(1);
        let quad_key = (w, h);
        let use_pbr_quad = has_lights
            || item.layer.material_3d.is_some()
            || (has_pbr_items && item.blend_mode == 0);
        if use_pbr_quad {
            cache.lit_quads.entry(quad_key).or_insert_with(|| {
                GpuMesh::quad(drawer.device, item.size.0 as f32, item.size.1 as f32)
            });
        }
        let transparent = is_transparent || opacity < 0.999 || item.blend_mode != 0;
        prepared_quads.push(PreparedQuad {
            picture: pic,
            world_matrix: item.world_matrix,
            size: (item.size.0 as f32, item.size.1 as f32),
            quad_key,
            opacity,
            blend_mode: item.blend_mode,
            is_transparent: transparent,
            material_3d: item.layer.material_3d,
        });
    }

    // Ensure cached glTF textures have hardware mip chains (generated once per primitive), and
    // only fall back to encoder-ordered staging copies if cached without a queue.
    let mut gltf_tex_indices: Vec<Vec<Option<usize>>> = Vec::with_capacity(pending_gltfs.len());
    for g in &pending_gltfs {
        let mut per_prim = Vec::new();
        if let Some(cached) = cache.gltf_models.get_mut(&g.cache_key) {
            for prim in &mut cached.primitives {
                if let Some(pic) = &prim.base_color_pic {
                    if !pic.has_hardware_mips() {
                        prim.base_color_pic = Some(renderer.mip_generator().generate(
                            drawer.device,
                            encoder,
                            renderer.pool(),
                            pic,
                        ));
                    }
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
        }
        gltf_tex_indices.push(per_prim);
    }

    let mut unlit_quads: Vec<Scene3dQuad<'_>> = Vec::new();
    let mut pbr_draws: Vec<PbrDrawItem<'_>> = Vec::new();

    for q in &prepared_quads {
        let route_pbr =
            has_lights || q.material_3d.is_some() || (has_pbr_items && q.blend_mode == 0);
        if route_pbr && let Some(mesh) = cache.lit_quads.get(&q.quad_key) {
            pbr_draws.push(PbrDrawItem {
                mesh,
                index_range: 0..mesh.index_count,
                world_matrix: q.world_matrix,
                material: quad_pbr_material(q.material_3d, has_lights, q.opacity, q.is_transparent),
                base_color_view: Some(q.picture.sampled_view()),
                clamp_uv: true,
            });
        } else {
            unlit_quads.push(Scene3dQuad {
                picture: q.picture.as_ref(),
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
        if let Some(cached) = cache.extrusions.get(&ext.cache_key) {
            for (range, mat) in [
                (&cached.front_range, &ext.settings.front_material),
                (&cached.bevel_range, &ext.settings.bevel_material),
                (&cached.side_range, &ext.settings.side_material),
            ] {
                if range.is_empty() {
                    continue;
                }
                let mut params = PbrMaterialParams::from(mat);
                if shading.decode_srgb_input {
                    params.base_color = [
                        srgb_to_linear_f32(params.base_color[0]),
                        srgb_to_linear_f32(params.base_color[1]),
                        srgb_to_linear_f32(params.base_color[2]),
                        params.base_color[3],
                    ];
                    params.emissive = [
                        srgb_to_linear_f32(params.emissive[0]),
                        srgb_to_linear_f32(params.emissive[1]),
                        srgb_to_linear_f32(params.emissive[2]),
                    ];
                }
                params.opacity *= ext.opacity;
                pbr_draws.push(PbrDrawItem {
                    mesh: &cached.mesh,
                    index_range: range.clone(),
                    world_matrix: ext.world_matrix,
                    material: params,
                    base_color_view: None,
                    clamp_uv: false,
                });
            }
        }
    }

    for (gi, g) in pending_gltfs.iter().enumerate() {
        if let Some(cached) = cache.gltf_models.get(&g.cache_key) {
            let scale_mat = Mat4::from_scale(Vec3::splat(g.scale.max(1e-4)));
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
                let base_color = [
                    prim.material.base_color_factor[0] * g.base_color_tint[0],
                    prim.material.base_color_factor[1] * g.base_color_tint[1],
                    prim.material.base_color_factor[2] * g.base_color_tint[2],
                    prim.material.base_color_factor[3] * g.base_color_tint[3],
                ];
                pbr_draws.push(PbrDrawItem {
                    mesh: &prim.mesh,
                    index_range: 0..prim.mesh.index_count,
                    world_matrix: g.world_matrix * scale_mat * prim.node_matrix,
                    material: PbrMaterialParams {
                        base_color,
                        metallic: g.metallic_override.unwrap_or(prim.material.metallic_factor),
                        roughness: g
                            .roughness_override
                            .unwrap_or(prim.material.roughness_factor),
                        ibl_intensity: g.ibl_intensity,
                        opacity: g.opacity,
                        emissive: prim.material.emissive_factor,
                        alpha_cutoff: prim.material.alpha_cutoff,
                        casts_shadows: g.casts_shadows,
                        receives_shadows: g.receives_shadows,
                        shadow_strength: 1.0,
                        reflection: 0.0,
                        fresnel_glass: false,
                        double_sided: prim.material.double_sided,
                        unlit: false,
                        has_alpha: base_color[3] < 0.999 || prim.tex_has_alpha,
                    },
                    base_color_view: tex_view,
                    clamp_uv: false,
                });
            }
        }
    }

    let global_ibl = if has_lights { 0.35 } else { 1.0 };
    let out = if emitters.is_empty() {
        renderer.render_lit_bin_with_sky(
            drawer.device,
            drawer.queue,
            encoder,
            canvas_size,
            camera,
            lights,
            &unlit_quads,
            &pbr_draws,
            wireframe,
            global_ibl,
            shading,
            sky_input,
        )
    } else {
        let mut target = renderer.begin_bin(drawer.device, canvas_size);
        let mut cleared = false;
        if let Some(s) = sky_input {
            renderer.draw_sky_into(drawer.device, encoder, &target, camera, s, shading);
            cleared = true;
        }
        if !unlit_quads.is_empty() {
            renderer.draw_quads_into_with_clear(
                drawer.device,
                encoder,
                &mut target,
                camera,
                &unlit_quads,
                shading,
                !cleared,
            );
            cleared = true;
        }
        renderer.pbr().draw_meshes_into_with_options(
            drawer.device,
            drawer.queue,
            encoder,
            renderer.pool(),
            &mut target,
            !cleared,
            camera,
            lights,
            &pbr_draws,
            global_ibl,
            shading,
        );
        if let (Some(ppass), Some(queue)) = (
            particle_pass,
            drawer
                .queue
                .or_else(|| drawer.video.and_then(|v| v.queue))
                .or_else(|| drawer.text.map(|t| t.queue)),
        ) {
            for (_, spec, opacity) in emitters {
                ppass.render_into_bin(
                    drawer.device,
                    queue,
                    encoder,
                    &mut target,
                    camera,
                    spec,
                    frame,
                    root_scene.fps as f32,
                    *opacity,
                    None,
                );
            }
        }
        if !wireframe.is_empty() {
            renderer.draw_wireframe_into(drawer.device, encoder, &target, camera, wireframe);
        }
        renderer.finalize_bin_with_options(drawer.device, encoder, target, camera, shading)
    };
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
    wireframe: &[Scene3dWireVertex],
    emitters: &[(String, editor_core::particles::ParticleSystemSpec, f32)],
    frame: i64,
    omit_guide_layers: bool,
    shading: Scene3dShadingOptions,
    sky_input: Option<SkyPassInput<'_>>,
) -> Result<Picture, String> {
    struct PreparedQuad {
        picture: Rc<Picture>,
        world_matrix: Mat4,
        size: (f32, f32),
        opacity: f32,
        blend_mode: u32,
        is_transparent: bool,
    }

    let mut prepared: Vec<PreparedQuad> = Vec::with_capacity(items.len());

    for item in items {
        let opacity = item.opacity.clamp(0.0, 1.0);
        if opacity <= 1.0e-5 {
            continue;
        }
        let item_scene = if item.comp_id.as_deref() == root_scene.comp {
            root_scene.with_subframe(item.subframe_offset)
        } else {
            match item.comp_id.as_deref() {
                None => root_scene.with_subframe(item.subframe_offset),
                Some(cid) => Scene::composition(drawer.project, cid, root_scene.measurer)
                    .map(|s| s.with_subframe(item.subframe_offset))
                    .ok_or_else(|| format!("missing composition `{cid}` in 3D bin"))?,
            }
        };
        let Some((pic, is_transparent, mip_handled)) = cache.static_layers.prepare_or_get(
            drawer,
            renderer,
            encoder,
            &item_scene,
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
            continue;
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
        let transparent = is_transparent || opacity < 0.999 || item.blend_mode != 0;
        prepared.push(PreparedQuad {
            picture: pic,
            world_matrix: item.world_matrix,
            size: (item.size.0 as f32, item.size.1 as f32),
            opacity,
            blend_mode: item.blend_mode,
            is_transparent: transparent,
        });
    }

    let quads: Vec<Scene3dQuad<'_>> = prepared
        .iter()
        .map(|q| Scene3dQuad {
            picture: q.picture.as_ref(),
            world_matrix: q.world_matrix,
            size: q.size,
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            opacity: q.opacity,
            blend_mode: q.blend_mode,
            alpha_cutoff: 1.0e-4,
            is_transparent: q.is_transparent,
        })
        .collect();

    if emitters.is_empty() {
        return Ok(renderer.render_bin_with_sky(
            drawer.device,
            encoder,
            canvas_size,
            camera,
            &quads,
            wireframe,
            shading,
            sky_input,
        ));
    }
    let mut target = renderer.begin_bin(drawer.device, canvas_size);
    let clear = if let Some(s) = sky_input {
        renderer.draw_sky_into(drawer.device, encoder, &target, camera, s, shading);
        false
    } else {
        true
    };
    renderer.draw_quads_into_with_clear(
        drawer.device,
        encoder,
        &mut target,
        camera,
        &quads,
        shading,
        clear,
    );
    if let (Some(ppass), Some(queue)) = (
        particle_pass,
        drawer
            .queue
            .or_else(|| drawer.video.and_then(|v| v.queue))
            .or_else(|| drawer.text.map(|t| t.queue)),
    ) {
        for (_, spec, opacity) in emitters {
            ppass.render_into_bin(
                drawer.device,
                queue,
                encoder,
                &mut target,
                camera,
                spec,
                frame,
                root_scene.fps as f32,
                *opacity,
                None,
            );
        }
    }
    if !wireframe.is_empty() {
        renderer.draw_wireframe_into(drawer.device, encoder, &target, camera, wireframe);
    }
    Ok(renderer.finalize_bin_with_options(drawer.device, encoder, target, camera, shading))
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
        let layer = &project.timeline.layers()[0];
        let item = Bin3DItem {
            draw_index: 0,
            layer,
            comp_id: None,
            frame: 0,
            subframe_offset: 0.0,
            world_matrix: Mat4::IDENTITY,
            size: (16.0, 16.0),
            opacity: 1.0,
            blend_mode: 0,
        };
        let barrier_only = vec![RenderBin::Bin3D {
            items: vec![item.clone()],
            isolated_barrier: true,
        }];
        assert_eq!(last_non_barrier_3d_bin_index(&barrier_only), None);

        let mixed = vec![
            RenderBin::Bin3D {
                items: vec![item.clone()],
                isolated_barrier: false,
            },
            RenderBin::Bin3D {
                items: vec![item],
                isolated_barrier: true,
            },
        ];
        assert_eq!(last_non_barrier_3d_bin_index(&mixed), Some(0));
    }
}
