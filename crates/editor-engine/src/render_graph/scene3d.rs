//! Native 2.5D and 3D render-graph bin executor.
//!
//! When a scene contains no 3D layers (`!scene_has_3d`), the caller stays on the 2D `RenderGraph`
//! executor with zero overhead. When 3D layers are present, this module splits the scene via
//! AE-style 2D/3D bin splitting (`split_render_bins`), renders each contiguous 3D bin through
//! [`Scene3dRenderer`] with a pooled `Depth32Float` buffer and optional GPU bokeh Depth of Field,
//! and composites the resulting bin pictures alongside intervening 2D layers, transitions, and
//! adjustment layers.

use crate::render_graph::RenderGraphDiagnostics;
use crate::scene::{FrameDrawer, LayerFinishOptions, MatteInput, PlacedLayer, Source};
use editor_core::compose::Scene;
use editor_core::project::{
    CameraViewPreset, Content, CustomCameraOrbit, Draw, Layer, Scene3dCameraState,
};
use editor_core::scene3d::{
    Bin3DItem, RenderBin, resolve_camera_state, scene_has_3d, split_render_bins,
};
use editor_core::timeline::layer_styles::any_enabled;
use editor_core::transforms::TransformProperties;
use editor_gpu::compositing::{LayerPlacement, Picture};
use editor_gpu::scene3d::{
    Scene3dQuad, Scene3dRenderer, Scene3dWireVertex, axis_gizmo_wireframe, camera_frustum_wireframe,
};
use glam::{Mat4, Vec3};
use std::rc::Rc;

/// Optional viewport overlay controls when rendering a 3D scene from a camera view.
#[derive(Clone, Copy, Debug, Default)]
pub struct Scene3dViewOptions {
    pub view_preset: CameraViewPreset,
    pub custom_orbit: Option<CustomCameraOrbit>,
    /// When true and viewing from a non-ActiveCamera preset (Top/Front/Custom), renders the
    /// ActiveCamera's wireframe frustum and world origin axes into the 3D pass.
    pub show_camera_wireframe: bool,
}

/// Returns `true` when `drawer.project` has any active 3D layer at `frame`.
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

/// Executes a 3D-capable scene reusing a caller-owned [`Scene3dRenderer`] across frames
/// (zero pipeline recompilation in interactive playback and release benchmarks).
#[allow(clippy::too_many_arguments)]
pub fn execute_scene_3d_with_renderer(
    drawer: &FrameDrawer<'_, '_>,
    renderer: &Scene3dRenderer,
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
    let bins = split_render_bins(drawer.project, &root_scene, frame, omit_guide_layers);
    let camera = resolve_camera_state(
        &root_scene,
        frame,
        options.view_preset,
        options.custom_orbit,
    );
    let active_camera =
        if options.show_camera_wireframe && options.view_preset != CameraViewPreset::ActiveCamera {
            Some(resolve_camera_state(
                &root_scene,
                frame,
                CameraViewPreset::ActiveCamera,
                None,
            ))
        } else {
            None
        };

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

    for (bin_idx, bin) in bins.into_iter().enumerate() {
        match bin {
            RenderBin::Pass2D { draw_index } => {
                let Some(draw) = draws.get(draw_index) else {
                    continue;
                };
                match draw {
                    Draw::Layer(layer) => {
                        let mut drawn = Vec::new();
                        drawer.draw_layer(
                            encoder,
                            &root_scene,
                            layer,
                            frame,
                            omit_guide_layers,
                            &mut drawn,
                        )?;
                        raw.extend(drawer.finish_layer(
                            encoder,
                            &root_scene,
                            layer,
                            drawn,
                            MatteInput::OnDemand,
                            LayerFinishOptions {
                                frame,
                                omit_guide_layers,
                                strip_masks_and_blend: false,
                            },
                            None,
                        )?);
                    }
                    Draw::Transition(t) => {
                        raw.push(drawer.transition(
                            encoder,
                            &root_scene,
                            t,
                            frame,
                            omit_guide_layers,
                        )?);
                    }
                    Draw::Adjustment(adj) => {
                        let effects = root_scene.timeline.adjustment_effects(adj, frame);
                        if effects.is_empty() || raw.is_empty() {
                            continue;
                        }
                        let below_pic = drawer.flush_layers_to_picture(encoder, &raw, size)?;
                        raw.clear();
                        let result = drawer.run_effect_chain(
                            encoder,
                            &root_scene,
                            &adj.id,
                            &below_pic,
                            &effects,
                            (frame, omit_guide_layers),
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
                    build_view_wireframe(active_camera.as_ref(), &root_scene)
                } else {
                    Vec::new()
                };
                let bin_pic = render_3d_bin(
                    drawer,
                    renderer,
                    encoder,
                    &root_scene,
                    size,
                    &camera,
                    &items,
                    &wireframe,
                    omit_guide_layers,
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

    if let Some(cache) = drawer.node_cache {
        let (vram_bytes, ssd_bytes) = cache.snapshot_sizes();
        diag.vram_bytes = vram_bytes;
        diag.ssd_bytes = ssd_bytes;
    }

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

fn build_view_wireframe(
    active_camera: Option<&Scene3dCameraState>,
    scene: &Scene<'_>,
) -> Vec<Scene3dWireVertex> {
    let Some(active) = active_camera else {
        return Vec::new();
    };
    let span = (scene.logical.0.max(scene.logical.1) as f32).max(64.0);
    let mut verts = axis_gizmo_wireframe(Mat4::IDENTITY, span * 0.25);
    verts.extend(camera_frustum_wireframe(
        active,
        span * 0.5,
        [0.95, 0.85, 0.25, 0.9],
    ));
    verts
}

#[allow(clippy::too_many_arguments)]
fn render_3d_bin(
    drawer: &FrameDrawer<'_, '_>,
    renderer: &Scene3dRenderer,
    encoder: &mut wgpu::CommandEncoder,
    root_scene: &Scene<'_>,
    canvas_size: (u32, u32),
    camera: &Scene3dCameraState,
    items: &[Bin3DItem<'_>],
    wireframe: &[Scene3dWireVertex],
    omit_guide_layers: bool,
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
        let item_scene = match item.comp_id.as_deref() {
            None => *root_scene,
            Some(cid) => Scene::composition(drawer.project, cid, root_scene.measurer)
                .ok_or_else(|| format!("missing composition `{cid}` in 3D bin"))?,
        };
        let Some((pic, is_transparent)) = prepare_3d_layer_picture(
            drawer,
            encoder,
            &item_scene,
            item.layer,
            item.size,
            item.frame,
            omit_guide_layers,
        )?
        else {
            continue;
        };
        let opacity = item.opacity.clamp(0.0, 1.0);
        if opacity <= 1.0e-5 {
            continue;
        }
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

    Ok(renderer.render_bin(
        drawer.device,
        encoder,
        canvas_size,
        camera,
        &quads,
        wireframe,
    ))
}

/// Produces the local untransformed straight-alpha [`Picture`] for a 3D layer.
///
/// Fast path: plain `Content::Image` with no effects, masks, crop, or colour conversion binds the
/// source media picture directly with zero extra GPU passes. Other layer types (Shape, Text,
/// Video, Lottie, Subtitle, non-collapsed Composition, or effected/masked images) render into a
/// local-sized pooled picture centered at `(0, 0)` with identity rotation/opacity so the 3D world
/// matrix handles all 3D placement and perspective.
fn prepare_3d_layer_picture(
    drawer: &FrameDrawer<'_, '_>,
    encoder: &mut wgpu::CommandEncoder,
    scene: &Scene<'_>,
    layer: &Layer,
    local_size: (f64, f64),
    frame: i64,
    omit_guide_layers: bool,
) -> Result<Option<(Rc<Picture>, bool)>, String> {
    let w = (local_size.0.round() as u32).clamp(2, 4096);
    let h = (local_size.1.round() as u32).clamp(2, 4096);

    let has_effects = !drawer.layer_effects(scene, layer, frame).is_empty();
    let has_masks = !scene.timeline.masks_over(layer, frame).is_empty();
    let has_crop = layer.crop.is_some();

    // Zero-copy fast path for plain images without colour conversion, crop, masks, or effects.
    if !has_effects
        && !has_masks
        && !has_crop
        && drawer.color.is_none()
        && let Content::Image { media_id } = &layer.content
        && let Some((pic, _)) = (drawer.pictures)(media_id)
    {
        return Ok(Some((Rc::new(pic.clone()), false)));
    }

    // Build a local-space clone placed flat at (0, 0) filling the (w, h) card at full opacity.
    let mut flat = layer.clone();
    flat.transform_3d.is_3d = false;
    flat.parent = None;
    flat.live = None;
    flat.blend_mode = 0;
    flat.layer_styles.clear();
    flat.track_matte = None;
    flat.transform = Some(TransformProperties {
        x: Some(0.0),
        y: Some(0.0),
        width: Some(f64::from(w)),
        height: Some(f64::from(h)),
        anchor_x: Some(0.0),
        anchor_y: Some(0.0),
        rotation: Some(0.0),
        flip_horizontal: false,
        flip_vertical: false,
        opacity: Some(1.0),
        corner_radius: layer.transform.as_ref().and_then(|t| t.corner_radius),
        aspect_ratio_locked: None,
    });

    let local_scene = Scene {
        timeline: scene.timeline,
        canvas: (f64::from(w), f64::from(h)),
        logical: (f64::from(w), f64::from(h)),
        fps: scene.fps,
        project: scene.project,
        comp: scene.comp,
        measurer: scene.measurer,
    };

    let mut drawn = Vec::new();
    drawer.draw_layer(
        encoder,
        &local_scene,
        &flat,
        frame,
        omit_guide_layers,
        &mut drawn,
    )?;
    if drawn.is_empty() {
        return Ok(None);
    }

    // Apply layer effects (if any) in local card space before 3D projection.
    let finished = drawer.finish_layer(
        encoder,
        &local_scene,
        &flat,
        drawn,
        MatteInput::None,
        LayerFinishOptions {
            frame,
            omit_guide_layers,
            strip_masks_and_blend: true,
        },
        None,
    )?;
    if finished.is_empty() {
        return Ok(None);
    }

    let pic = if finished.len() == 1 {
        drawer.place_on_canvas(encoder, &finished[0], (w, h))?
    } else {
        drawer.flush_layers_to_picture(encoder, &finished, (w, h))?
    };

    // Text, Subtitle, Lottie, and semi-transparent shapes may contain translucent alpha edges.
    let may_have_alpha = matches!(
        layer.content,
        Content::Text(_) | Content::Subtitle(_) | Content::Lottie { .. }
    );
    Ok(Some((pic, may_have_alpha)))
}

fn finish_barrier_layer(
    drawer: &FrameDrawer<'_, '_>,
    encoder: &mut wgpu::CommandEncoder,
    scene: &Scene<'_>,
    layer: &Layer,
    projected: (LayerPlacement, Source),
    frame: i64,
    omit_guide_layers: bool,
) -> Result<Vec<(LayerPlacement, Source)>, String> {
    let mut raw = vec![projected];
    if layer.track_matte.is_some() {
        raw = drawer.finish_layer(
            encoder,
            scene,
            layer,
            raw,
            MatteInput::OnDemand,
            LayerFinishOptions {
                frame,
                omit_guide_layers,
                strip_masks_and_blend: false,
            },
            None,
        )?;
        return Ok(raw);
    }
    if any_enabled(&layer.layer_styles)
        && let Some((placement, source)) = raw.pop()
    {
        let pic = drawer.resolve_picture(&source)?;
        let styled = drawer.defer_styles(encoder, scene, layer, pic, placement.opacity, frame)?;
        raw.push((placement, Source::Styled(Rc::new(styled))));
    }
    Ok(raw)
}

fn full_canvas_placement(canvas: (u32, u32), blend_mode: u32) -> LayerPlacement {
    let (w, h) = (canvas.0 as f32, canvas.1 as f32);
    LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, w, h],
        viewport: [0.0, 0.0, w, h],
        opacity: 1.0,
        blend_mode,
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks: Default::default(),
    }
}

/// Computes the camera-space depth of a world point (useful for verifying Z-order and focus planes).
pub fn camera_space_depth(camera: &Scene3dCameraState, world_pos: Vec3) -> f32 {
    let view = Mat4::from_cols_array(&camera.view);
    view.transform_point3(world_pos).z
}
