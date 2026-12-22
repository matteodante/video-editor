use std::borrow::Cow;

use super::text_shape::Turn;
use super::{Scene, layer_node};
use crate::graph;
use crate::keyframes::{ItemKeyframes, animated_crop, interpolate, interpolate_path};
use crate::outline::{self, ShapeBox, ShapeTransform, Tessellation};
use crate::project::{
    Content, Layer, MaskLayer, MaskShapeKind, MediaFit, ProjectError, TransitionDraw,
};
use crate::transforms::{
    FitMode, Rect, ResolvedTransform, layer_matrix_from_world_affine, media_crop_layout,
    place_media, resolve_crop, resolve_transform,
};
use editor_types::compose::{
    LayerPlacement, MAX_MASKS, MaskCoverage, MaskSet, MaskShape, PinMesh, RoundedClip,
};
use editor_types::property::PropertyId;

pub fn mask_shape(
    mask: &MaskLayer,
    resolved: &ResolvedTransform,
    canvas: (f64, f64),
    tessellation: Tessellation,
    segments: &mut Vec<[f32; 4]>,
) -> MaskShape {
    mask_shape_scaled(mask, resolved, canvas, 1.0, tessellation, segments)
}

pub fn mask_shape_scaled(
    mask: &MaskLayer,
    resolved: &ResolvedTransform,
    canvas: (f64, f64),
    uniform: f64,
    tessellation: Tessellation,
    segments: &mut Vec<[f32; 4]>,
) -> MaskShape {
    mask_shape_with_shape(
        mask,
        &mask.shape,
        resolved,
        canvas,
        uniform,
        tessellation,
        segments,
    )
}

fn resolve_mask_shape<'a>(
    mask: &'a MaskLayer,
    keyframes: Option<&ItemKeyframes>,
    relative_frame: f64,
) -> Cow<'a, MaskShapeKind> {
    if let Some(live) = &mask.live_path_vertices {
        return Cow::Owned(MaskShapeKind::Path(live.clone()));
    }
    let MaskShapeKind::Path(base) = &mask.shape else {
        return Cow::Borrowed(&mask.shape);
    };
    let Some(k) = keyframes else {
        return Cow::Borrowed(&mask.shape);
    };
    let path_lane = k.lane(&PropertyId::MaskPath);
    if !path_lane.is_empty() {
        return Cow::Owned(MaskShapeKind::Path(interpolate_path(
            path_lane,
            relative_frame,
            base,
        )));
    }
    if !k.has_path_vertex_lanes() {
        return Cow::Borrowed(&mask.shape);
    }
    let mut vertices = base.clone();
    let mut changed = false;
    for (idx, vertex) in vertices.iter_mut().enumerate() {
        let mut eval_comp = |id: PropertyId, slot: &mut f64| {
            let lane = k.lane(&id);
            if !lane.is_empty() {
                *slot = interpolate(lane, relative_frame, *slot);
                changed = true;
            }
        };
        eval_comp(
            PropertyId::MaskVertexPositionX(idx),
            &mut vertex.position[0],
        );
        eval_comp(
            PropertyId::MaskVertexPositionY(idx),
            &mut vertex.position[1],
        );
        eval_comp(PropertyId::MaskVertexInX(idx), &mut vertex.in_handle[0]);
        eval_comp(PropertyId::MaskVertexInY(idx), &mut vertex.in_handle[1]);
        eval_comp(PropertyId::MaskVertexOutX(idx), &mut vertex.out_handle[0]);
        eval_comp(PropertyId::MaskVertexOutY(idx), &mut vertex.out_handle[1]);
    }
    if changed {
        Cow::Owned(MaskShapeKind::Path(vertices))
    } else {
        Cow::Borrowed(&mask.shape)
    }
}

fn mask_shape_with_shape(
    mask: &MaskLayer,
    shape: &MaskShapeKind,
    resolved: &ResolvedTransform,
    canvas: (f64, f64),
    uniform: f64,
    tessellation: Tessellation,
    segments: &mut Vec<[f32; 4]>,
) -> MaskShape {
    let (w, h) = (resolved.width, resolved.height);
    let opacity = mask.opacity * resolved.opacity.clamp(0.0, 1.0);
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        let coverage = if mask.clip && opacity >= 1.0 && !mask.invert {
            MaskCoverage::Rect
        } else {
            MaskCoverage::FillRect
        };
        return MaskShape {
            coverage,
            rect: [0.0; 4],
            outline: [segments.len() as u32, 0],
            invert: mask.invert,
            opacity: if mask.clip && opacity >= 1.0 {
                1.0
            } else {
                opacity as f32
            },
            feather: 0.0,
            mode: mask.boolean_mode,
            expansion: 0.0,
        };
    }
    let path = outline::mask_path_with_transform(
        &ShapeBox {
            shape,
            left: canvas.0 / 2.0 + resolved.x - w / 2.0,
            top: canvas.1 / 2.0 + resolved.y - h / 2.0,
            width: w,
            height: h,
            rotation: resolved.rotation,
            corner_radius: mask.corner_radius * uniform,
            aspect_locked: mask.aspect_locked,
        },
        ShapeTransform {
            anchor_x: resolved.anchor_x,
            anchor_y: resolved.anchor_y,
            flip_h: resolved.flip_horizontal,
            flip_v: resolved.flip_vertical,
        },
    );
    let rect = outline::as_rect(&path);
    let coverage = match (mask.clip && opacity >= 1.0, rect.is_some()) {
        (true, true) if !mask.invert => MaskCoverage::Rect,
        (true, _) => MaskCoverage::Outline,
        (false, true) => MaskCoverage::FillRect,
        (false, false) => MaskCoverage::FillOutline,
    };
    let first = segments.len();
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for contour in outline::flatten(&path, tessellation) {
        for (k, &a) in contour.iter().enumerate() {
            let b = contour[(k + 1) % contour.len()];
            segments.push([a[0], a[1], b[0], b[1]]);
            lo = [lo[0].min(a[0]), lo[1].min(a[1])];
            hi = [hi[0].max(a[0]), hi[1].max(a[1])];
        }
    }
    let count = segments.len() - first;
    MaskShape {
        coverage,
        rect: rect.unwrap_or(if count == 0 {
            [0.0; 4]
        } else {
            [lo[0], lo[1], hi[0], hi[1]]
        }),
        outline: [first as u32, count as u32],
        invert: mask.invert,
        opacity: opacity as f32,
        feather: (mask.feather * uniform) as f32,
        mode: mask.boolean_mode,
        expansion: (mask.expansion * uniform) as f32,
    }
}

pub fn mask_set(scene: &Scene, layer: &Layer, frame: i64) -> Result<MaskSet, ProjectError> {
    mask_set_tessellated(scene, layer, frame, Tessellation::Standard)
}

pub fn mask_set_tessellated(
    scene: &Scene,
    layer: &Layer,
    frame: i64,
    tessellation: Tessellation,
) -> Result<MaskSet, ProjectError> {
    let canvas = scene.canvas;
    let over = scene.timeline.masks_over(layer, frame);
    if over.len() > MAX_MASKS {
        return Err(ProjectError(format!(
            "the layer `{}` is cut by {} masks, more than v2 draws ({MAX_MASKS})",
            layer.id,
            over.len()
        )));
    }
    let mut set = MaskSet::default();
    for (slot, mask) in set.masks.iter_mut().zip(&over) {
        let keyframes = scene.timeline.keyframes(&mask.id);
        let node = graph::Node {
            from: mask.from as f64,
            base: resolve_transform(mask.transform.as_ref(), scene.logical, None),
            keyframes,
            motion_layers: &mask.motion_layers,
            motion_modifiers: &mask.motion_modifiers,
            canvas: scene.logical,
            binding: mask.parent.as_ref(),
            live: mask.live.as_ref(),
        };
        let mut resolved =
            graph::world_of(scene, &mask.id, node, scene.frame_time(frame), scene.fps);
        scene.to_canvas(&mut resolved);
        let relative_frame = scene.frame_time(frame) - mask.from as f64;
        let shape = resolve_mask_shape(mask, keyframes, relative_frame);
        *slot = mask_shape_with_shape(
            mask,
            &shape,
            &resolved,
            canvas,
            scene.scale().2,
            tessellation,
            &mut set.segments,
        );
        if let Some(lane) = keyframes
            .map(|k| k.lane(&PropertyId::MaskExpansion))
            .filter(|lane| !lane.is_empty())
        {
            let expansion = interpolate(lane, relative_frame, mask.expansion);
            slot.expansion = (expansion * scene.scale().2) as f32;
        }
    }
    set.count = over.len() as u32;
    Ok(set)
}

pub fn mip_level(picture: (u32, u32), media: (f64, f64)) -> u32 {
    let ratio = (f64::from(picture.0) / media.0.abs()).min(f64::from(picture.1) / media.1.abs());
    if !ratio.is_finite() || ratio < 2.0 {
        return 0;
    }
    (ratio.log2() + 1e-9).floor() as u32
}

fn inside_rounded(r: [f64; 4], b: [f64; 4], radius: f64) -> bool {
    let corner_inside = |x: f64, y: f64| {
        if x < b[0] || x > b[2] || y < b[1] || y > b[3] {
            return false;
        }
        let cx = x.clamp(b[0] + radius, (b[2] - radius).max(b[0] + radius));
        let cy = y.clamp(b[1] + radius, (b[3] - radius).max(b[1] + radius));
        (x - cx).powi(2) + (y - cy).powi(2) <= radius * radius
    };
    [(r[0], r[1]), (r[2], r[1]), (r[0], r[3]), (r[2], r[3])]
        .into_iter()
        .all(|(x, y)| corner_inside(x, y))
}

pub(super) fn faded_opacity(scene: &Scene, layer: &Layer, frame: i64, opacity: f64) -> f64 {
    if layer.fade_in_seconds == 0.0 && layer.fade_out_seconds == 0.0 {
        return opacity;
    }
    // Transitions extend a participant's draw span. Its fades use the original clip span.
    let layer = scene.timeline.layer(&layer.id).unwrap_or(layer);
    let duration = layer.duration_in_frames as f64;
    let relative_frame = scene.frame_time(frame) - layer.from as f64;
    let ramp = |seconds: f64, elapsed: f64| {
        let frames = (seconds * scene.fps).min(duration);
        if frames > 0.0 {
            (elapsed / frames).clamp(0.0, 1.0)
        } else {
            1.0
        }
    };
    let incoming = ramp(layer.fade_in_seconds, relative_frame);
    let outgoing = ramp(layer.fade_out_seconds, duration - relative_frame);
    opacity * incoming.min(outgoing)
}

fn resolved_fit_mode(layer: &Layer, is_comp: bool, stretch: bool) -> FitMode {
    if is_comp {
        return FitMode::Fill;
    }
    match layer.media_fit() {
        Some(MediaFit::Contain) => FitMode::Contain,
        Some(MediaFit::Cover) => FitMode::Cover,
        Some(MediaFit::Stretch) => FitMode::Fill,
        None if stretch => FitMode::Fill,
        None => FitMode::Contain,
    }
}

pub fn layer_placement(
    scene: &Scene,
    layer: &Layer,
    picture_size: (u32, u32),
    frame: i64,
) -> Result<Option<LayerPlacement>, ProjectError> {
    layer_placement_inner(scene, layer, picture_size, frame, false)
}

pub fn pre_pin_layer_placement(
    scene: &Scene,
    layer: &Layer,
    picture_size: (u32, u32),
    frame: i64,
) -> Result<Option<LayerPlacement>, ProjectError> {
    layer_placement_inner(scene, layer, picture_size, frame, true)
}

fn layer_placement_inner(
    scene: &Scene,
    layer: &Layer,
    picture_size: (u32, u32),
    frame: i64,
    strip_transform: bool,
) -> Result<Option<LayerPlacement>, ProjectError> {
    let refuse = |what: &str| {
        ProjectError(format!(
            "the layer `{}` {what}, which v2 does not draw yet",
            layer.id
        ))
    };
    if !strip_transform && layer.pin.is_some() {
        return Err(refuse("is corner-pinned, which `pin_layer` draws"));
    }
    let canvas = scene.canvas;
    let keyframes = scene.timeline.keyframes(&layer.id);
    let relative = scene.frame_time(frame) - layer.from as f64;
    let composition = match &layer.content {
        Content::Composition {
            id, width, height, ..
        } => Some(super::composition_dims(
            scene.project,
            id,
            (*width, *height),
        )),
        Content::Image { .. } | Content::Lottie { .. } | Content::Video { .. } => None,
        Content::Null | Content::GltfModel(_) => return Ok(None),
        Content::Text(_) | Content::Subtitle(_) => {
            return Err(refuse("is a text, which is drawn by `text_frame`"));
        }
        Content::Shape(_) => return Err(refuse("is a shape, which is drawn by `shape_frame`")),
    };
    let (mut resolved, world_affine, neutral) = match scene.neutral_transform(&layer.id) {
        Some(t) => (t, None, true),
        None => {
            let world = graph::world_affine_of(
                scene,
                &layer.id,
                layer_node(scene, layer),
                scene.frame_time(frame),
                scene.fps,
            );
            (world.resolved, Some(world.affine), false)
        }
    };
    if !(resolved.width > 0.0 && resolved.height > 0.0) {
        return Ok(None);
    }
    if !(0.0..=1.0).contains(&resolved.opacity) {
        resolved.opacity = 1.0;
    }
    if strip_transform || neutral {
        resolved.rotation = 0.0;
        resolved.opacity = 1.0;
    } else {
        resolved.opacity = faded_opacity(scene, layer, frame, resolved.opacity);
    }
    scene.to_canvas(&mut resolved);
    let dims = match composition {
        Some((w, h)) => (w.max(1.0), h.max(1.0)),
        None => (
            layer
                .source_size
                .map(|s| s.0)
                .or(layer.transform.and_then(|t| t.width))
                .unwrap_or(scene.logical.0)
                .max(1.0),
            layer
                .source_size
                .map(|s| s.1)
                .or(layer.transform.and_then(|t| t.height))
                .unwrap_or(scene.logical.1)
                .max(1.0),
        ),
    };
    let crop = animated_crop(layer.crop.as_ref(), keyframes, relative, dims);
    let (flip_h, flip_v) = if strip_transform || neutral {
        (false, false)
    } else {
        (resolved.flip_horizontal, resolved.flip_vertical)
    };
    let stretch = layer
        .live
        .as_ref()
        .and_then(|l| l.aspect_ratio_locked)
        .or_else(|| layer.transform.and_then(|t| t.aspect_ratio_locked))
        == Some(false);
    let placed = place_media(
        (f64::from(picture_size.0), f64::from(picture_size.1)),
        &resolved,
        flip_h,
        flip_v,
        canvas,
        crop.as_ref(),
        resolved_fit_mode(layer, composition.is_some(), stretch),
    );
    let rounded = if resolved.corner_radius > 0.0 {
        let is_cropped = resolve_crop(crop.as_ref()) != resolve_crop(None);
        let (rx, ry, rw, rh) = if is_cropped {
            let v = placed.viewport_rect;
            (v.x, v.y, v.width, v.height)
        } else {
            (
                canvas.0 / 2.0 + resolved.x - resolved.width / 2.0,
                canvas.1 / 2.0 + resolved.y - resolved.height / 2.0,
                resolved.width,
                resolved.height,
            )
        };
        let b = [rx, ry, rx + rw, ry + rh];
        let radius = resolved.corner_radius.min(rw / 2.0).min(rh / 2.0);
        let (m, v) = (placed.media_rect, placed.viewport_rect);
        let drawn = [
            m.x.max(v.x),
            m.y.max(v.y),
            (m.x + m.width).min(v.x + v.width),
            (m.y + m.height).min(v.y + v.height),
        ];
        (!inside_rounded(drawn, b, radius)).then_some(RoundedClip {
            rect: [rx as f32, ry as f32, rw as f32, rh as f32],
            radius: radius as f32,
        })
    } else {
        None
    };
    let f = placed.feather_pixels;
    let matrix = if strip_transform {
        placed.matrix
    } else if let Some(wa) = world_affine.filter(|_| layer.parent.is_some()) {
        layer_matrix_from_world_affine(&resolved, scene.affine_to_canvas(wa), canvas)
    } else {
        placed.matrix
    };
    let inv = matrix
        .inverse()
        .ok_or_else(|| refuse("is flattened to a line"))?;
    let rect = |r: Rect| [r.x as f32, r.y as f32, r.width as f32, r.height as f32];
    let level = if composition.is_some() || matches!(layer.content, Content::Lottie { .. }) {
        0
    } else {
        mip_level(
            picture_size,
            (placed.media_rect.width, placed.media_rect.height),
        )
    };
    Ok(Some(LayerPlacement {
        to_layer: [
            inv.a as f32,
            inv.c as f32,
            inv.e as f32,
            inv.b as f32,
            inv.d as f32,
            inv.f as f32,
        ],
        media: rect(placed.media_rect),
        viewport: rect(placed.viewport_rect),
        opacity: placed.opacity as f32,
        blend_mode: if strip_transform { 0 } else { layer.blend_mode },
        rounded,
        mip_level: level,
        feather: [f.left as f32, f.right as f32, f.top as f32, f.bottom as f32],
        masks: if strip_transform {
            MaskSet::default()
        } else {
            mask_set(scene, layer, frame)?
        },
    }))
}

#[derive(Clone, Debug, PartialEq)]
pub struct PinnedLayer {
    pub mesh: PinMesh,
    pub placement: LayerPlacement,
    pub needs_pre_bake: bool,
}

pub(super) fn anchor_y_explicit(scene: &Scene, layer: &Layer) -> bool {
    if layer.transform.and_then(|t| t.anchor_y).is_some()
        || layer.live.as_ref().and_then(|l| l.anchor_y).is_some()
    {
        return true;
    }
    scene.timeline.keyframes(&layer.id).is_some_and(|k| {
        !k.lane(&PropertyId::AnchorY).is_empty()
            || !k.lane(&PropertyId::Anchor).is_empty()
            || k.links
                .iter()
                .any(|l| l.enabled && matches!(l.target, PropertyId::AnchorY | PropertyId::Anchor))
            || k.expressions
                .iter()
                .any(|e| e.enabled && matches!(e.target, PropertyId::AnchorY | PropertyId::Anchor))
    })
}

pub fn pin_layer(
    scene: &Scene,
    layer: &Layer,
    picture_size: Option<(u32, u32)>,
    box_override: Option<(f64, f64)>,
    frame: i64,
) -> Result<Option<PinnedLayer>, ProjectError> {
    let refuse = |what: &str| {
        ProjectError(format!(
            "the layer `{}` is corner-pinned {what}, which v2 does not draw yet",
            layer.id
        ))
    };
    let pin = layer.pin.as_ref().ok_or_else(|| refuse("with no pin"))?;
    let (mut resolved, world_affine, neutral) = match scene.neutral_transform(&layer.id) {
        Some(t) => (t, None, true),
        None => {
            let world = graph::world_affine_of(
                scene,
                &layer.id,
                layer_node(scene, layer),
                scene.frame_time(frame),
                scene.fps,
            );
            (world.resolved, Some(world.affine), false)
        }
    };
    scene.to_canvas(&mut resolved);
    if !(resolved.width > 0.0 && resolved.height > 0.0) {
        return Ok(None);
    }
    if neutral {
        resolved.opacity = 1.0;
    } else {
        if !(0.0..=1.0).contains(&resolved.opacity) {
            resolved.opacity = 1.0;
        }
        resolved.opacity = faded_opacity(scene, layer, frame, resolved.opacity);
    }
    if resolved.opacity == 0.0 {
        return Ok(None);
    }
    let canvas = scene.canvas;
    let keyframes = scene.timeline.keyframes(&layer.id);
    let relative = scene.frame_time(frame) - layer.from as f64;
    let is_comp = matches!(layer.content, Content::Composition { .. });
    let dims = match &layer.content {
        Content::Composition {
            id, width, height, ..
        } => {
            let (cw, ch) = super::composition_dims(scene.project, id, (*width, *height));
            (cw.max(1.0), ch.max(1.0))
        }
        _ => (
            layer
                .source_size
                .map(|s| s.0)
                .or(layer.transform.and_then(|t| t.width))
                .unwrap_or(scene.logical.0)
                .max(1.0),
            layer
                .source_size
                .map(|s| s.1)
                .or(layer.transform.and_then(|t| t.height))
                .unwrap_or(scene.logical.1)
                .max(1.0),
        ),
    };
    let crop = animated_crop(layer.crop.as_ref(), keyframes, relative, dims);
    let has_crop = resolve_crop(crop.as_ref()) != resolve_crop(None);
    let stretch = layer
        .live
        .as_ref()
        .and_then(|l| l.aspect_ratio_locked)
        .or_else(|| layer.transform.and_then(|t| t.aspect_ratio_locked))
        == Some(false);
    let fit = resolved_fit_mode(layer, is_comp, stretch);
    let (outer_left, outer_top, left, top, bw, bh) = if let Some((ow, oh)) = box_override {
        let ol = canvas.0 / 2.0 + resolved.x - ow / 2.0;
        let ot = canvas.1 / 2.0 + resolved.y - oh / 2.0;
        (ol, ot, ol, ot, ow, oh)
    } else {
        let ol = canvas.0 / 2.0 + resolved.x - resolved.width / 2.0;
        let ot = canvas.1 / 2.0 + resolved.y - resolved.height / 2.0;
        if let Some((pw, ph)) = picture_size {
            let layout = media_crop_layout(
                (f64::from(pw), f64::from(ph)),
                (resolved.width, resolved.height),
                crop.as_ref(),
                fit,
            );
            let mr = if fit == FitMode::Cover {
                layout.viewport_rect
            } else {
                layout.media_rect
            };
            (ol, ot, ol + mr.x, ot + mr.y, mr.width, mr.height)
        } else {
            (ol, ot, ol, ot, resolved.width, resolved.height)
        }
    };
    if !(bw > 0.0 && bh > 0.0) {
        return Ok(None);
    }
    let direct_media = picture_size.is_some()
        && !has_crop
        && resolved.corner_radius <= 0.0
        && fit != FitMode::Cover;
    let (scene_sx, scene_sy, _) = scene.scale();
    let scaled_pin = pin.for_size_with_scale(bw, bh, (scene_sx, scene_sy));
    let affine = if let Some(wa) =
        world_affine.filter(|_| layer.parent.is_some() && box_override.is_none())
    {
        let m = layer_matrix_from_world_affine(&resolved, scene.affine_to_canvas(wa), canvas);
        [m.a, m.b, m.c, m.d, m.e, m.f]
    } else {
        let anchor_y = if box_override.is_some() && (neutral || !anchor_y_explicit(scene, layer)) {
            bh / 2.0
        } else {
            resolved.anchor_y
        };
        Turn {
            cx: outer_left + resolved.anchor_x,
            cy: outer_top + anchor_y,
            degrees: resolved.rotation,
            flip_h: resolved.flip_horizontal,
            flip_v: resolved.flip_vertical,
        }
        .matrix()
    };
    let mut mesh = crate::pin::mesh_with_affine(bw, bh, &scaled_pin, (left, top), affine)
        .map_err(|e| refuse(&e))?;
    if let Some((pw, ph)) = picture_size.filter(|_| direct_media) {
        mesh.src_rect = [0.0, 0.0, pw as f32, ph as f32];
    } else {
        mesh.src_rect = [0.0, 0.0, bw as f32, bh as f32];
    }
    let (cw, ch) = (canvas.0 as f32, canvas.1 as f32);
    Ok(Some(PinnedLayer {
        mesh,
        placement: LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, cw, ch],
            viewport: [0.0, 0.0, cw, ch],
            opacity: resolved.opacity as f32,
            blend_mode: layer.blend_mode,
            rounded: None,
            mip_level: 0,
            feather: [0.0; 4],
            masks: mask_set(scene, layer, frame)?,
        },
        needs_pre_bake: !direct_media,
    }))
}

pub fn transition_placement(
    scene: &Scene,
    draw: &TransitionDraw,
    frame: i64,
) -> Result<LayerPlacement, ProjectError> {
    let mut on_track = draw.left.clone();
    on_track.track_id.clone_from(&draw.transition.track_id);
    canvas_placement(scene, &on_track, frame)
}

pub fn canvas_placement(
    scene: &Scene,
    layer: &Layer,
    frame: i64,
) -> Result<LayerPlacement, ProjectError> {
    let (w, h) = (scene.canvas.0 as f32, scene.canvas.1 as f32);
    Ok(LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, w, h],
        viewport: [0.0, 0.0, w, h],
        opacity: 1.0,
        blend_mode: 0,
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks: mask_set(scene, layer, frame)?,
    })
}

/// Whether `layer` with its resolved `effects` needs the full-canvas effect/style pass.
pub fn needs_effect_pass(layer: &Layer, effects: &[crate::effects::Effect]) -> bool {
    !effects.is_empty() || crate::timeline::layer_styles::any_enabled(&layer.layer_styles)
}

/// The resolved corner radius of `layer` at `frame` in logical composition units (including
/// static transform, keyframes, links, expressions, and live overrides).
pub fn layer_corner_radius(scene: &Scene, layer: &Layer, frame: i64) -> f64 {
    let local = graph::local(
        scene,
        &layer.id,
        layer_node(scene, layer),
        scene.frame_time(frame),
        scene.fps,
    );
    if local.corner_radius.is_finite() {
        local.corner_radius.max(0.0)
    } else {
        0.0
    }
}

/// The resolved opacity of `layer` at `frame` (including keyframes, expressions, and fades),
/// matching what [`layer_placement`], [`pin_layer`], [`text_frame`](super::text_frame), and
/// [`shape_frame`](super::shape_frame) assign to `placement.opacity`.
pub fn layer_opacity(scene: &Scene, layer: &Layer, frame: i64) -> f32 {
    if let Some(t) = scene.neutral_transform(&layer.id) {
        return t.opacity as f32;
    }
    let world = graph::world_affine_of(
        scene,
        &layer.id,
        layer_node(scene, layer),
        scene.frame_time(frame),
        scene.fps,
    );
    let mut opacity = world.resolved.opacity;
    if !(0.0..=1.0).contains(&opacity) {
        opacity = 1.0;
    }
    faded_opacity(scene, layer, frame, opacity) as f32
}
