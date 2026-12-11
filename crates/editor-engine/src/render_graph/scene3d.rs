//! Native 2.5D and 3D render-graph bin executor with 3D lights, pooled shadow maps,
//! watertight extruded 3D text & vector shapes, and glTF 2.0 / GLB PBR + IBL models.
//!
//! When a scene contains no 3D layers (`!scene_has_3d`), the caller stays on the 2D `RenderGraph`
//! executor with zero overhead. When 3D layers are present, this module splits the scene via
//! AE-style 2D/3D bin splitting (`split_render_bins`), renders each contiguous 3D bin through
//! [`Scene3dRenderer`] with a pooled `Depth32Float` buffer, optional 3D lights/shadows/PBR passes,
//! and optional GPU bokeh Depth of Field.

use crate::gltf_loader::{GltfMaterialData, load_gltf_file};
use crate::render_graph::RenderGraphDiagnostics;
use crate::scene::{FrameDrawer, LayerFinishOptions, MatteInput, PlacedLayer, Source};
use crate::text::{face_for, paint as paint_text};
use editor_core::compose::{Scene, text_frame};
use editor_core::outline::{self, ShapeBox, Tessellation};
use editor_core::project::{
    CameraViewPreset, Content, CustomCameraOrbit, Draw, ExtrusionSettings, Layer,
    Scene3dCameraState,
};
use editor_core::scene3d::{
    Bin3DItem, RenderBin, resolve_camera_state, scene_has_3d, split_render_bins,
};
use editor_core::scene3d_lights::resolve_active_lights;
use editor_core::shape::animated_shape;
use editor_core::timeline::layer_styles::any_enabled;
use editor_core::transforms::TransformProperties;
use editor_gpu::compositing::{LayerPlacement, Picture};
use editor_gpu::pool::PooledTexture;
use editor_gpu::scene3d::{
    GpuMesh, PbrDrawItem, PbrMaterialParams, ResolvedLight3D, Scene3dQuad, Scene3dRenderer,
    Scene3dWireVertex, axis_gizmo_wireframe, camera_frustum_wireframe, extrude_contours,
    flatten_path_verbs, light_gizmo_wireframe,
};
use editor_types::text::TextShape;
use glam::{Mat4, Vec3};
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::PathBuf;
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

/// Reusable GPU mesh cache for glTF models, extruded 3D text/shapes, and lit 3D quads across frames.
/// Dropping this cache releases every GPU vertex/index buffer immediately with zero leaks.
#[derive(Default)]
pub struct Scene3dAssetCache {
    gltf_models: HashMap<String, CachedGltfGpu>,
    extrusions: HashMap<u64, CachedExtrusionGpu>,
    lit_quads: HashMap<(u32, u32), GpuMesh>,
}

impl Scene3dAssetCache {
    pub fn clear(&mut self) {
        self.gltf_models.clear();
        self.extrusions.clear();
        self.lit_quads.clear();
    }

    pub fn cached_gltf_count(&self) -> usize {
        self.gltf_models.len()
    }

    pub fn cached_extrusion_count(&self) -> usize {
        self.extrusions.len()
    }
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

/// Executes a 3D-capable scene reusing a caller-owned [`Scene3dRenderer`] across frames.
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
    let bins = split_render_bins(drawer.project, &root_scene, frame, omit_guide_layers);
    let camera = resolve_camera_state(
        &root_scene,
        frame,
        options.view_preset,
        options.custom_orbit,
    );
    let shadow_extent = (root_scene.logical.0.max(root_scene.logical.1) as f32).max(256.0);
    let lights = resolve_active_lights(&root_scene, frame, shadow_extent);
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
                    build_view_wireframe(active_camera.as_ref(), &root_scene, &lights)
                } else {
                    Vec::new()
                };
                let bin_pic = render_3d_bin(
                    drawer,
                    renderer,
                    cache,
                    encoder,
                    &root_scene,
                    size,
                    &camera,
                    &lights,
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

    if let Some(node_cache) = drawer.node_cache {
        let (vram_bytes, ssd_bytes) = node_cache.snapshot_sizes();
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
    lights: &[ResolvedLight3D],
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
    for light in lights {
        verts.extend(light_gizmo_wireframe(light, span * 0.3));
    }
    verts
}

fn lookup_extrusion<'a>(
    project: &'a editor_core::project::Project,
    item: &Bin3DItem<'_>,
) -> Option<&'a ExtrusionSettings> {
    let tl = match item.comp_id.as_deref() {
        None => &project.timeline,
        Some(cid) => &project.compositions.get(cid)?.timeline,
    };
    tl.extrusion(&item.layer.id).filter(|ext| ext.depth > 0.0)
}

fn resolve_media_file(drawer: &FrameDrawer<'_, '_>, media_id: &str) -> Result<PathBuf, String> {
    if let Some(paths) = drawer.media_paths
        && let Some(p) = paths.get(media_id)
    {
        return Ok(p.clone());
    }
    if let Some(raw) = drawer.project.media.get(media_id) {
        return Ok(PathBuf::from(raw));
    }
    Err(format!("glTF media `{media_id}` path not found"))
}

fn ensure_gltf_cached(
    cache: &mut Scene3dAssetCache,
    device: &wgpu::Device,
    drawer: &FrameDrawer<'_, '_>,
    media_id: &str,
) -> Result<String, String> {
    let path = resolve_media_file(drawer, media_id)?;
    let key = path.to_string_lossy().into_owned();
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
            prims.push(CachedGltfPrimitiveGpu {
                mesh,
                node_matrix: prim.node_matrix,
                material: prim.material,
            });
        }
        cache
            .gltf_models
            .insert(key.clone(), CachedGltfGpu { primitives: prims });
    }
    Ok(key)
}

fn extrusion_cache_key(
    layer: &Layer,
    size: (f64, f64),
    ext: &ExtrusionSettings,
    contours: &[Vec<[f32; 2]>],
) -> u64 {
    let mut h = DefaultHasher::new();
    layer.id.hash(&mut h);
    size.0.to_bits().hash(&mut h);
    size.1.to_bits().hash(&mut h);
    format!("{ext:?}").hash(&mut h);
    contours.len().hash(&mut h);
    for c in contours {
        c.len().hash(&mut h);
        for p in c {
            p[0].to_bits().hash(&mut h);
            p[1].to_bits().hash(&mut h);
        }
    }
    h.finish()
}

/// Builds deterministic geometric 2D contours for text when no `FontBook` is attached (e.g. headless
/// tests) or when a glyph set yields empty fill verbs, ensuring extruded 3D text always has
/// watertight geometry.
fn fallback_text_contours(text: &str, w: f32, h: f32) -> Vec<Vec<[f32; 2]>> {
    let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let count = chars.len().max(1);
    let pad_x = w * 0.08;
    let pad_y = h * 0.16;
    let inner_w = (w - pad_x * 2.0).max(8.0);
    let inner_h = (h - pad_y * 2.0).max(8.0);
    let gap = (inner_w * 0.04).min(12.0);
    let cell_w = ((inner_w - gap * (count.saturating_sub(1) as f32)) / count as f32).max(6.0);

    let mut contours = Vec::with_capacity(count * 2);
    for (idx, ch) in chars.into_iter().enumerate() {
        let x0 = pad_x + idx as f32 * (cell_w + gap);
        let x1 = x0 + cell_w;
        let y0 = pad_y;
        let y1 = pad_y + inner_h;
        contours.push(vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]);
        // Add an inner cutout hole for O/0/D/B/A-like glyphs to exercise hole extrusion too.
        if matches!(ch, 'O' | 'o' | '0' | 'D' | 'B' | 'A' | 'P' | 'R')
            && cell_w > 12.0
            && inner_h > 16.0
        {
            let inset_x = cell_w * 0.25;
            let inset_y = inner_h * 0.25;
            contours.push(vec![
                [x0 + inset_x, y0 + inset_y],
                [x1 - inset_x, y0 + inset_y],
                [x1 - inset_x, y1 - inset_y],
                [x0 + inset_x, y1 - inset_y],
            ]);
        }
    }
    contours
}

fn extract_extrusion_contours(
    drawer: &FrameDrawer<'_, '_>,
    scene: &Scene<'_>,
    layer: &Layer,
    size: (f64, f64),
    frame: i64,
) -> Vec<Vec<[f32; 2]>> {
    let (w, h) = (size.0.max(2.0), size.1.max(2.0));
    match &layer.content {
        Content::Shape(style) => {
            let rel = (frame - layer.from) as f64;
            let anim = animated_shape(style, scene.timeline.keyframes(&layer.id), rel);
            let sbox = ShapeBox {
                shape: &anim.shape,
                left: 0.0,
                top: 0.0,
                width: w,
                height: h,
                rotation: 0.0,
                corner_radius: anim.corner_radius,
                aspect_locked: anim.aspect_locked,
            };
            let path = outline::mask_path(&sbox);
            outline::flatten(&path, Tessellation::Standard)
        }
        Content::Text(style) => {
            if let Some(kit) = drawer.text {
                let mut flat = layer.clone();
                flat.transform_3d.is_3d = false;
                flat.parent = None;
                flat.live = None;
                flat.transform = Some(TransformProperties {
                    x: Some(0.0),
                    y: Some(0.0),
                    width: Some(w),
                    height: Some(h),
                    anchor_x: Some(0.0),
                    anchor_y: Some(0.0),
                    rotation: Some(0.0),
                    flip_horizontal: false,
                    flip_vertical: false,
                    opacity: Some(1.0),
                    corner_radius: None,
                    aspect_ratio_locked: None,
                });
                let local_scene = Scene {
                    timeline: scene.timeline,
                    canvas: (w, h),
                    logical: (w, h),
                    fps: scene.fps,
                    project: scene.project,
                    comp: scene.comp,
                    measurer: scene.measurer,
                };
                if let Ok(Some(tf)) = text_frame(&local_scene, &flat, style, frame, kit)
                    && let Ok(painted) =
                        paint_text(&tf, style, &|font| face_for(kit.fonts, font).ok())
                {
                    let mut contours = Vec::new();
                    for draw in &painted.draws {
                        match &draw.shape {
                            TextShape::Fill(verbs)
                            | TextShape::FillEvenOdd(verbs)
                            | TextShape::LinearGradientFill { path: verbs, .. }
                            | TextShape::Bold { path: verbs, .. } => {
                                contours.extend(flatten_path_verbs(verbs, 0.5));
                            }
                            _ => {}
                        }
                    }
                    if !contours.is_empty() {
                        return contours;
                    }
                }
            }
            fallback_text_contours(&style.text, w as f32, h as f32)
        }
        _ => Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_3d_bin(
    drawer: &FrameDrawer<'_, '_>,
    renderer: &Scene3dRenderer,
    cache: &mut Scene3dAssetCache,
    encoder: &mut wgpu::CommandEncoder,
    root_scene: &Scene<'_>,
    canvas_size: (u32, u32),
    camera: &Scene3dCameraState,
    lights: &[ResolvedLight3D],
    items: &[Bin3DItem<'_>],
    wireframe: &[Scene3dWireVertex],
    omit_guide_layers: bool,
) -> Result<Picture, String> {
    let has_lights = !lights.is_empty();
    let has_pbr_items = items.iter().any(|item| {
        matches!(item.layer.content, Content::GltfModel(_))
            || lookup_extrusion(drawer.project, item).is_some()
    });

    // Zero-overhead PR-28 path when no lights, no extrusions, and no glTF models are active.
    if !has_lights && !has_pbr_items {
        return render_3d_bin_unlit(
            drawer,
            renderer,
            encoder,
            root_scene,
            canvas_size,
            camera,
            items,
            wireframe,
            omit_guide_layers,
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
        let item_scene = match item.comp_id.as_deref() {
            None => *root_scene,
            Some(cid) => Scene::composition(drawer.project, cid, root_scene.measurer)
                .ok_or_else(|| format!("missing composition `{cid}` in 3D bin"))?,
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
        let w = (item.size.0.round() as u32).max(1);
        let h = (item.size.1.round() as u32).max(1);
        let quad_key = (w, h);
        if has_lights {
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
        });
    }

    // Upload any embedded glTF PNG base-color textures into pooled textures (dropped when bin ends).
    let mut gltf_tex_indices: Vec<Vec<Option<usize>>> = Vec::with_capacity(pending_gltfs.len());
    for g in &pending_gltfs {
        let mut per_prim = Vec::new();
        if let Some(cached) = cache.gltf_models.get(&g.cache_key) {
            for prim in &cached.primitives {
                if let (Some((tw, th, rgba)), Some(q)) =
                    (&prim.material.base_color_rgba, drawer.queue)
                {
                    let tex = renderer.pool().take(
                        drawer.device,
                        "scene3d gltf baseColor",
                        (*tw, *th),
                        wgpu::TextureFormat::Rgba8Unorm,
                        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    );
                    q.write_texture(
                        tex.texture().as_image_copy(),
                        rgba,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(tw * 4),
                            rows_per_image: Some(*th),
                        },
                        wgpu::Extent3d {
                            width: *tw,
                            height: *th,
                            depth_or_array_layers: 1,
                        },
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

    if has_lights {
        for q in &prepared_quads {
            if let Some(mesh) = cache.lit_quads.get(&q.quad_key) {
                pbr_draws.push(PbrDrawItem {
                    mesh,
                    index_range: 0..mesh.index_count,
                    world_matrix: q.world_matrix,
                    material: PbrMaterialParams {
                        base_color: [1.0, 1.0, 1.0, 1.0],
                        metallic: 0.0,
                        roughness: 0.85,
                        ibl_intensity: 0.15,
                        opacity: q.opacity,
                        emissive: [0.0, 0.0, 0.0],
                        alpha_cutoff: 1.0e-4,
                        casts_shadows: !q.is_transparent,
                        receives_shadows: true,
                        double_sided: true,
                        unlit: false,
                    },
                    base_color_view: Some(q.picture.level(0)),
                });
            }
        }
    } else {
        for q in &prepared_quads {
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
                params.opacity *= ext.opacity;
                pbr_draws.push(PbrDrawItem {
                    mesh: &cached.mesh,
                    index_range: range.clone(),
                    world_matrix: ext.world_matrix,
                    material: params,
                    base_color_view: None,
                });
            }
        }
    }

    for (gi, g) in pending_gltfs.iter().enumerate() {
        if let Some(cached) = cache.gltf_models.get(&g.cache_key) {
            let scale_mat = Mat4::from_scale(Vec3::splat(g.scale.max(1e-4)));
            for (pi, prim) in cached.primitives.iter().enumerate() {
                let tex_view = gltf_tex_indices
                    .get(gi)
                    .and_then(|v| v.get(pi))
                    .and_then(|opt| *opt)
                    .map(|idx| temp_pooled_textures[idx].view());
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
                        double_sided: prim.material.double_sided,
                        unlit: false,
                    },
                    base_color_view: tex_view,
                });
            }
        }
    }

    let global_ibl = if has_lights { 0.35 } else { 1.0 };
    let out = renderer.render_lit_bin(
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
    );
    drop(pbr_draws);
    drop(temp_pooled_textures);
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn render_3d_bin_unlit(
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

    if !has_effects
        && !has_masks
        && !has_crop
        && drawer.color.is_none()
        && let Content::Image { media_id } = &layer.content
        && let Some((pic, _)) = (drawer.pictures)(media_id)
    {
        return Ok(Some((Rc::new(pic.clone()), false)));
    }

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
