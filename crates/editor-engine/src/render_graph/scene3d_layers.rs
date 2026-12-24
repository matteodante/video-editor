//! Per-layer 3D picture rasterisation, extrusion contour extraction, and isolated 3D barrier
//! post-processing helpers split from [`super::scene3d`].
//!
//! Each 3D layer's own picture (or extruded text contour space) is rendered in a local
//! [`Scene::for_3d_layer_picture`] whose spatial transform and opacity are held neutral for the
//! target layer so keyframes, expressions, property links, parenting, motion layers/modifiers,
//! live preview overrides, and clip fades are applied once by the 3D pass — never twice — while
//! masks, crop, corner radius, effects, text animators, shape animators, and nested compositions
//! continue to evaluate normally inside the local picture.

use crate::render_graph::PersistentScenePasses;
use crate::scene::{FrameDrawer, LayerFinishOptions, MatteInput, Source};
use crate::text::{face_for, paint as paint_text};
use editor_core::compose::{Scene, layer_corner_radius, text_frame};
use editor_core::outline::{self, ShapeBox, Tessellation};
use editor_core::project::{
    Content, ExtrusionSettings, Layer, LayerMaterial3D, MaskShapeKind, MediaFit, Project,
    Scene3dCameraState,
};
use editor_core::scene3d::{Bin3DItem, RenderBin};
use editor_core::scene3d_handles::LIGHT_REACH;
use editor_core::scene3d_lights::DirectionalShadowBounds;
use editor_core::shape::{animated_shape, shape_modifiers_from_metadata};
use editor_core::timeline::layer_styles::any_enabled;
use editor_core::transforms::TransformProperties;
use editor_gpu::compositing::{LayerPlacement, Picture};
use editor_gpu::pool::PooledTexture;
use editor_gpu::scene3d::{
    PbrMaterialParams, ResolvedLight3D, Scene3dWireVertex, axis_gizmo_wireframe,
    camera_frustum_wireframe, flatten_path_verbs, light_gizmo_wireframe,
};
use editor_types::property::PropertyId;
use editor_types::text::TextShape;
use glam::{Mat4, Vec3};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;

const MAX_3D_LAYER_DIM: f64 = 4096.0;

pub(super) fn has_crop_keyframes(scene: &Scene<'_>, layer: &Layer) -> bool {
    const CROP_PROPS: &[PropertyId] = &[
        PropertyId::CropLeft,
        PropertyId::CropRight,
        PropertyId::CropTop,
        PropertyId::CropBottom,
        PropertyId::CropSoftness,
    ];
    scene.timeline.keyframes(&layer.id).is_some_and(|k| {
        CROP_PROPS.iter().any(|p| !k.lane(p).is_empty())
            || k.links
                .iter()
                .any(|l| l.enabled && CROP_PROPS.contains(&l.target))
            || k.expressions
                .iter()
                .any(|e| e.enabled && CROP_PROPS.contains(&e.target))
    })
}

/// Builds deterministic geometric 2D contours for text when no `FontBook` is attached (e.g. headless
/// tests) or when a glyph set yields empty fill verbs, ensuring extruded 3D text always has
/// watertight geometry.
pub(super) fn fallback_text_contours(text: &str, w: f32, h: f32) -> Vec<Vec<[f32; 2]>> {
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

/// Match the neutral local picture's box crop. Keep crop out of the mesh cache key so
/// animated edges do not trigger repeated tessellation or GPU uploads.
pub(super) fn extrusion_crop(
    scene: &Scene<'_>,
    layer: &Layer,
    size: (f64, f64),
    frame: i64,
) -> editor_gpu::scene3d::gltf_pbr::MeshCrop {
    use editor_core::keyframes::animated_crop;
    use editor_core::transforms::{FitMode, media_crop_layout};
    use editor_gpu::scene3d::gltf_pbr::MeshCrop;
    let Some(crop) = animated_crop(
        layer.crop.as_ref(),
        scene.timeline.keyframes(&layer.id),
        scene.frame_time(frame) - layer.from as f64,
        layer.source_size.unwrap_or(size),
    ) else {
        return MeshCrop::default();
    };
    let layout = media_crop_layout(size, size, Some(&crop), FitMode::Fill);
    let rect = layout.viewport_rect;
    let x = rect.x - size.0 * 0.5;
    let y = rect.y - size.1 * 0.5;
    let f = layout.feather_pixels;
    MeshCrop {
        bounds: [x, y, x + rect.width, y + rect.height].map(|v| v as f32),
        feather: [f.left, f.top, f.right, f.bottom].map(|v| v as f32),
    }
}

pub(super) fn extract_extrusion_contours(
    drawer: &FrameDrawer<'_, '_>,
    scene: &Scene<'_>,
    layer: &Layer,
    size: (f64, f64),
    frame: i64,
) -> Vec<Vec<[f32; 2]>> {
    if !size.0.is_finite() || !size.1.is_finite() || size.0 <= 0.0 || size.1 <= 0.0 {
        return Vec::new();
    }
    let (w, h) = (size.0.max(2.0), size.1.max(2.0));
    match &layer.content {
        Content::Shape(style) => {
            let rel = scene.frame_time(frame) - layer.from as f64;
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
                flat.fade_in_seconds = 0.0;
                flat.fade_out_seconds = 0.0;
                flat.transform = Some(TransformProperties {
                    x: Some(0.0),
                    y: Some(0.0),
                    width: Some(w),
                    height: Some(h),
                    anchor_x: Some(w * 0.5),
                    anchor_y: Some(h * 0.5),
                    rotation: Some(0.0),
                    flip_horizontal: false,
                    flip_vertical: false,
                    opacity: Some(1.0),
                    corner_radius: None,
                    aspect_ratio_locked: None,
                });
                let local_scene = scene.for_3d_layer_picture(&layer.id, (w, h), (w, h), 0.0);
                let animated_style = (kit.animate)(&local_scene, &flat, style, frame)
                    .unwrap_or_else(|_| style.clone());
                if let Ok(Some(tf)) = text_frame(&local_scene, &flat, &animated_style, frame, kit)
                    && let Ok(painted) =
                        paint_text(&tf, &animated_style, &|font| face_for(kit.fonts, font).ok())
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
pub(super) fn prepare_3d_layer_picture(
    drawer: &FrameDrawer<'_, '_>,
    encoder: &mut wgpu::CommandEncoder,
    scene: &Scene<'_>,
    layer: &Layer,
    local_size: (f64, f64),
    frame: i64,
    omit_guide_layers: bool,
    passes: Option<&PersistentScenePasses>,
) -> Result<Option<(Rc<Picture>, bool)>, String> {
    if !local_size.0.is_finite()
        || !local_size.1.is_finite()
        || local_size.0 <= 0.0
        || local_size.1 <= 0.0
    {
        return Ok(None);
    }

    let max_dim = local_size.0.max(local_size.1);
    let downscale = if max_dim > MAX_3D_LAYER_DIM {
        MAX_3D_LAYER_DIM / max_dim
    } else {
        1.0
    };
    let w = (local_size.0 * downscale)
        .round()
        .clamp(1.0, MAX_3D_LAYER_DIM) as u32;
    let h = (local_size.1 * downscale)
        .round()
        .clamp(1.0, MAX_3D_LAYER_DIM) as u32;

    let corner_radius = layer_corner_radius(scene, layer, frame);
    let has_effects = !drawer.layer_effects(scene, layer, frame).is_empty();
    let has_masks = !scene.timeline.masks_over(layer, frame).is_empty();
    let has_crop = layer.crop.is_some() || has_crop_keyframes(scene, layer);
    let has_corner_radius = corner_radius > 0.0;
    let has_pin = layer.pin.is_some();

    if !has_effects
        && !has_masks
        && !has_crop
        && !has_corner_radius
        && !has_pin
        && layer.media_fit().is_none()
        && drawer.color.is_none()
        && let Content::Image { media_id, .. } = &layer.content
        && let Some((pic, _)) = (drawer.pictures)(media_id)
    {
        let may_have_alpha = pic.has_alpha().unwrap_or(false);
        return Ok(Some((Rc::new(pic.clone()), may_have_alpha)));
    }

    let aspect_ratio_locked = layer
        .live
        .as_ref()
        .and_then(|l| l.aspect_ratio_locked)
        .or_else(|| layer.transform.and_then(|t| t.aspect_ratio_locked));

    let mut flat = layer.clone();
    flat.transform_3d.is_3d = false;
    flat.parent = None;
    flat.live = None;
    flat.blend_mode = 0;
    flat.fade_in_seconds = 0.0;
    flat.fade_out_seconds = 0.0;
    flat.layer_styles.clear();
    flat.track_matte = None;
    flat.transform = Some(TransformProperties {
        x: Some(0.0),
        y: Some(0.0),
        width: Some(local_size.0),
        height: Some(local_size.1),
        anchor_x: Some(local_size.0 * 0.5),
        anchor_y: Some(local_size.1 * 0.5),
        rotation: Some(0.0),
        flip_horizontal: false,
        flip_vertical: false,
        opacity: Some(1.0),
        corner_radius: has_corner_radius.then_some(corner_radius),
        aspect_ratio_locked,
    });

    let local_scene = scene.for_3d_layer_picture(
        &layer.id,
        local_size,
        (f64::from(w), f64::from(h)),
        corner_radius,
    );

    let mut drawn = Vec::new();
    drawer.draw_layer_with_passes(
        encoder,
        &local_scene,
        &flat,
        frame,
        omit_guide_layers,
        &mut drawn,
        passes,
    )?;
    if drawn.is_empty() {
        return Ok(None);
    }

    let finished = drawer.finish_layer_with_passes(
        encoder,
        &local_scene,
        &flat,
        drawn,
        MatteInput::None,
        LayerFinishOptions {
            frame,
            omit_guide_layers,
            strip_masks_and_blend: false,
        },
        None,
        passes,
    )?;
    if finished.is_empty() {
        return Ok(None);
    }

    let pic = if finished.len() == 1 {
        drawer.place_on_canvas(encoder, &finished[0], (w, h))?
    } else {
        drawer.flush_layers_to_picture(encoder, &finished, (w, h))?
    };

    let may_have_alpha = slow_path_may_have_alpha(
        drawer,
        scene,
        layer,
        local_size,
        frame,
        has_effects || has_masks || has_crop || has_corner_radius || has_pin,
        aspect_ratio_locked,
    );
    Ok(Some((pic, may_have_alpha)))
}

fn aspects_differ(a: (f64, f64), b: (f64, f64)) -> bool {
    if a.0 <= 0.0 || a.1 <= 0.0 || b.0 <= 0.0 || b.1 <= 0.0 {
        return false;
    }
    ((a.0 / a.1) - (b.0 / b.1)).abs() > 1e-3
}

fn slow_path_may_have_alpha(
    drawer: &FrameDrawer<'_, '_>,
    scene: &Scene<'_>,
    layer: &Layer,
    local_size: (f64, f64),
    frame: i64,
    cut_or_effected: bool,
    aspect_ratio_locked: Option<bool>,
) -> bool {
    if cut_or_effected {
        return true;
    }
    let contain_fit = match layer.media_fit() {
        Some(MediaFit::Contain) => true,
        Some(MediaFit::Cover | MediaFit::Stretch) => false,
        None => aspect_ratio_locked != Some(false),
    };
    match &layer.content {
        Content::Text(_)
        | Content::Subtitle(_)
        | Content::Lottie { .. }
        | Content::Composition { .. } => true,
        Content::Image { media_id, .. } => match (drawer.pictures)(media_id) {
            Some((pic, src_size)) => {
                pic.has_alpha().unwrap_or(false)
                    || (contain_fit
                        && aspects_differ(
                            (f64::from(src_size.0), f64::from(src_size.1)),
                            local_size,
                        ))
            }
            None => true,
        },
        Content::Video { .. } => {
            contain_fit
                && layer
                    .source_size
                    .is_some_and(|src| aspects_differ(src, local_size))
        }
        Content::Shape(style) => {
            let rel = scene.frame_time(frame) - layer.from as f64;
            let anim = animated_shape(style, scene.timeline.keyframes(&layer.id), rel);
            let full_opaque_rect = matches!(anim.shape, MaskShapeKind::Rectangle)
                && anim.corner_radius <= 0.0
                && anim.fill_enabled
                && (anim.fill_color.is_some() || anim.fill_gradient.is_some())
                && shape_modifiers_from_metadata(layer.metadata.as_ref()).is_empty()
                && (!anim.aspect_locked || (local_size.0 - local_size.1).abs() < 1e-3);
            !full_opaque_rect
        }
        Content::Null | Content::GltfModel(_) => false,
    }
}

pub(super) fn compute_scene_3d_bounds(
    project: &Project,
    bins: &[RenderBin<'_>],
) -> Option<DirectionalShadowBounds> {
    let mut world_min = Vec3::splat(f32::INFINITY);
    let mut world_max = Vec3::splat(f32::NEG_INFINITY);
    let mut any = false;

    for bin in bins {
        let RenderBin::Bin3D { items, .. } = bin else {
            continue;
        };
        for item in items {
            if item.opacity <= 1e-5 {
                continue;
            }
            let (hw, hh, hz) = match &item.layer.content {
                Content::GltfModel(m) => {
                    let s = (m.scale as f32).max(1.0) * 1.5;
                    (s, s, s)
                }
                _ => {
                    let tl = match item.comp_id.as_deref() {
                        None => &project.timeline,
                        Some(cid) => match project.compositions.get(cid) {
                            Some(c) => &c.timeline,
                            None => &project.timeline,
                        },
                    };
                    let ext_z = tl
                        .extrusion(&item.layer.id)
                        .map_or(1.0, |e| (e.depth as f32).max(1.0));
                    (
                        (item.size.0 * 0.5) as f32,
                        (item.size.1 * 0.5) as f32,
                        ext_z,
                    )
                }
            };
            for &sx in &[-hw, hw] {
                for &sy in &[-hh, hh] {
                    for &sz in &[-hz, hz] {
                        let wp = item.world_matrix.transform_point3(Vec3::new(sx, sy, sz));
                        world_min = world_min.min(wp);
                        world_max = world_max.max(wp);
                        any = true;
                    }
                }
            }
        }
    }

    any.then_some(DirectionalShadowBounds {
        world_min,
        world_max,
    })
}

pub(super) fn quad_pbr_material(
    material_3d: Option<LayerMaterial3D>,
    has_lights: bool,
    opacity: f32,
    is_transparent: bool,
) -> PbrMaterialParams {
    match material_3d {
        Some(mat) => {
            let reflection = mat.reflection.clamp(0.0, 4.0) as f32;
            PbrMaterialParams {
                base_color: [1.0, 1.0, 1.0, 1.0],
                metallic: mat.metallic.clamp(0.0, 1.0) as f32,
                roughness: mat.roughness.clamp(0.04, 1.0) as f32,
                ibl_intensity: if mat.accepts_lights { 0.15 } else { 0.0 },
                opacity,
                emissive: [0.0, 0.0, 0.0],
                alpha_cutoff: 1.0e-4,
                casts_shadows: mat.casts_shadows,
                receives_shadows: mat.receives_shadows,
                shadow_strength: mat.shadow_strength.clamp(0.0, 1.0) as f32,
                reflection,
                fresnel_glass: reflection > 1e-5 && (opacity < 0.999 || is_transparent),
                double_sided: true,
                unlit: !mat.accepts_lights,
                has_alpha: is_transparent,
            }
        }
        None if has_lights => PbrMaterialParams {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 0.0,
            roughness: 0.85,
            ibl_intensity: 0.15,
            opacity,
            emissive: [0.0, 0.0, 0.0],
            alpha_cutoff: 1.0e-4,
            casts_shadows: !is_transparent,
            receives_shadows: true,
            shadow_strength: 1.0,
            reflection: 0.0,
            fresnel_glass: false,
            double_sided: true,
            unlit: false,
            has_alpha: is_transparent,
        },
        None => PbrMaterialParams {
            base_color: [1.0, 1.0, 1.0, 1.0],
            metallic: 0.0,
            roughness: 0.85,
            ibl_intensity: 0.0,
            opacity,
            emissive: [0.0, 0.0, 0.0],
            alpha_cutoff: 1.0e-4,
            casts_shadows: false,
            receives_shadows: false,
            shadow_strength: 0.0,
            reflection: 0.0,
            fresnel_glass: false,
            double_sided: true,
            unlit: true,
            has_alpha: is_transparent,
        },
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn finish_barrier_layer(
    drawer: &FrameDrawer<'_, '_>,
    encoder: &mut wgpu::CommandEncoder,
    scene: &Scene<'_>,
    layer: &Layer,
    projected: (LayerPlacement, Source),
    frame: i64,
    omit_guide_layers: bool,
    passes: Option<&PersistentScenePasses>,
) -> Result<Vec<(LayerPlacement, Source)>, String> {
    let mut raw = vec![projected];
    if layer.track_matte.is_some() {
        // Effects were already applied inside `prepare_3d_layer_picture`; strip them here so a
        // 3D barrier layer with both a track matte and effects does not run its effect stack twice.
        let mut barrier_layer = layer.clone();
        barrier_layer.effects.clear();
        raw = drawer.finish_layer_with_passes(
            encoder,
            scene,
            &barrier_layer,
            raw,
            MatteInput::OnDemand,
            LayerFinishOptions {
                frame,
                omit_guide_layers,
                strip_masks_and_blend: false,
            },
            None,
            passes,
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

/// Keep the sky at the back of the first 3D group, above any preceding 2D passes.
/// An isolated layer's style or matte must only see the projected layer, so give the
/// sky its own empty bin in that case. Particle placement still skips empty bins.
pub(super) fn scene_bins<'a>(
    scene: &Scene<'a>,
    frame: i64,
    omit_guide_layers: bool,
) -> Vec<RenderBin<'a>> {
    let mut bins =
        editor_core::scene3d::split_render_bins(scene.project, scene, frame, omit_guide_layers);
    if scene.timeline.scene_3d().sky.is_some()
        && let Some(idx) = bins
            .iter()
            .position(|b| matches!(b, RenderBin::Bin3D { .. }))
        && matches!(
            bins[idx],
            RenderBin::Bin3D {
                isolated_barrier: true,
                ..
            }
        )
    {
        bins.insert(
            idx,
            RenderBin::Bin3D {
                items: Vec::new(),
                isolated_barrier: false,
            },
        );
    }
    bins
}

pub(super) fn last_non_barrier_3d_bin_index(bins: &[RenderBin<'_>]) -> Option<usize> {
    bins.iter().rposition(|b| {
        matches!(
            b,
            RenderBin::Bin3D {
                items,
                isolated_barrier: false,
            } if !items.is_empty()
        )
    })
}

pub(super) fn build_view_wireframe(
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
        verts.extend(light_gizmo_wireframe(light, span * LIGHT_REACH as f32));
    }
    verts
}

pub(super) fn full_canvas_placement(canvas: (u32, u32), blend_mode: u32) -> LayerPlacement {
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

pub(super) fn resolve_bin_item_scene<'a>(
    project: &'a Project,
    root_scene: &Scene<'a>,
    item: &Bin3DItem<'_>,
) -> Result<Scene<'a>, String> {
    if item.comp_id.as_deref() == root_scene.comp {
        return Ok(root_scene.with_subframe(item.subframe_offset));
    }
    match item.comp_id.as_deref() {
        None => Ok(root_scene.with_subframe(item.subframe_offset)),
        Some(cid) => Scene::composition(project, cid, root_scene.measurer)
            .map(|s| {
                s.with_subframe(item.subframe_offset)
                    .with_parent_sampling_motion_blur(root_scene.parent_sampling_motion_blur)
            })
            .ok_or_else(|| format!("missing composition `{cid}` in 3D bin")),
    }
}

pub(super) fn lookup_extrusion<'a>(
    project: &'a Project,
    item: &Bin3DItem<'_>,
) -> Option<&'a ExtrusionSettings> {
    let tl = match item.comp_id.as_deref() {
        None => &project.timeline,
        Some(cid) => &project.compositions.get(cid)?.timeline,
    };
    tl.extrusion(&item.layer.id).filter(|ext| ext.depth > 0.0)
}

pub(super) fn resolve_media_file(
    drawer: &FrameDrawer<'_, '_>,
    media_id: &str,
) -> Result<PathBuf, String> {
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

pub(super) fn upload_rgba8_on_encoder(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    pool: &editor_gpu::pool::TexturePool,
    label: &str,
    (tw, th): (u32, u32),
    rgba: &[u8],
) -> PooledTexture {
    let tex = pool.take(
        device,
        label,
        (tw, th),
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
    );
    let tight_row = (tw * 4) as usize;
    let padded_row = tight_row.div_ceil(256) * 256;
    let mut padded = vec![0u8; padded_row.saturating_mul(th as usize)];
    for y in 0..th as usize {
        let src = y * tight_row;
        let dst = y * padded_row;
        if let Some(row) = rgba.get(src..src + tight_row) {
            padded[dst..dst + tight_row].copy_from_slice(row);
        }
    }
    let staging = wgpu::util::DeviceExt::create_buffer_init(
        device,
        &wgpu::util::BufferInitDescriptor {
            label: Some("scene3d gltf staging"),
            contents: &padded,
            usage: wgpu::BufferUsages::COPY_SRC,
        },
    );
    encoder.copy_buffer_to_texture(
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row as u32),
                rows_per_image: Some(th),
            },
        },
        tex.texture().as_image_copy(),
        wgpu::Extent3d {
            width: tw,
            height: th,
            depth_or_array_layers: 1,
        },
    );
    tex
}

pub(super) fn extrusion_cache_key(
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
