use std::borrow::Cow;

use crate::graph;
use crate::keyframes::{ItemKeyframes, animated_crop, interpolate, interpolate_path};
use crate::outline::{self, ShapeBox, ShapeTransform, Tessellation};
use crate::project::{
    Composition, Content, Layer, MaskBooleanMode, MaskLayer, MaskShapeKind, Project, ProjectError,
    Timeline, TransitionDraw,
};
use crate::shape::{ShapeStyle, shape_paint_with_flip};
use crate::text::{Measurer, TextLayout, TextShadow, TextStyle, fitted_height, layout};
use crate::time::timeline_to_source_frames;
use crate::transforms::{
    Affine, FitMode, Rect, ResolvedTransform, layer_matrix_from_world_affine, media_crop_layout,
    place_media, resolve_crop, resolve_transform,
};
use editor_types::compose::{
    LayerPlacement, MAX_MASKS, MaskCoverage, MaskSet, MaskShape, PinMesh, RoundedClip,
};
use editor_types::property::{PropertyId, PropertyValue};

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

/// A composition's timeline as it draws: canvas pixels, logical size and frame rate, with the
/// project it belongs to (`comp: None` is the root timeline) and the measurer expressions lay
/// text out with for `sourceRectAtTime()`.
#[derive(Clone, Copy)]
pub struct Scene<'a> {
    pub timeline: &'a Timeline,
    pub canvas: (f64, f64),
    pub logical: (f64, f64),
    pub fps: f64,
    pub project: &'a Project,
    pub comp: Option<&'a str>,
    pub measurer: Option<&'a dyn Measurer>,
}

impl std::fmt::Debug for Scene<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scene")
            .field("comp", &self.comp)
            .field("canvas", &self.canvas)
            .field("logical", &self.logical)
            .field("fps", &self.fps)
            .field("measured", &self.measurer.is_some())
            .finish_non_exhaustive()
    }
}

fn layer_source(layer: &Layer) -> Option<(f64, f64)> {
    match layer.content {
        Content::Composition { width, height, .. } => Some((width, height)),
        Content::Text(_)
        | Content::Shape(_)
        | Content::Subtitle(_)
        | Content::GltfModel(_)
        | Content::Null => None,
        Content::Image { .. } | Content::Lottie { .. } | Content::Video { .. } => layer.source_size,
    }
}

pub(crate) fn layer_node<'s>(scene: &'s Scene, layer: &'s Layer) -> graph::Node<'s> {
    graph::Node {
        from: layer.from as f64,
        base: resolve_transform(layer.transform.as_ref(), scene.logical, layer_source(layer)),
        keyframes: scene.timeline.keyframes(&layer.id),
        motion_layers: &layer.motion_layers,
        motion_modifiers: &layer.motion_modifiers,
        canvas: scene.logical,
        binding: layer.parent.as_ref(),
        live: layer.live.as_ref(),
    }
}

impl graph::Items for Scene<'_> {
    fn node(&self, id: &str) -> Option<graph::Node<'_>> {
        let t = self.timeline;
        if let Some(layer) = t.layer(id) {
            return Some(layer_node(self, layer));
        }
        let (from, transform, motion_layers, motion_modifiers, binding, live) =
            if let Some(m) = t.mask(id) {
                (
                    m.from,
                    m.transform.as_ref(),
                    m.motion_layers.as_slice(),
                    m.motion_modifiers.as_slice(),
                    m.parent.as_ref(),
                    m.live.as_ref(),
                )
            } else {
                let c = t.controller(id)?;
                (
                    c.from,
                    c.transform.as_ref(),
                    c.motion_layers.as_slice(),
                    c.motion_modifiers.as_slice(),
                    c.parent.as_ref(),
                    c.live.as_ref(),
                )
            };
        Some(graph::Node {
            from: from as f64,
            base: resolve_transform(transform, self.logical, None),
            keyframes: t.keyframes(id),
            motion_layers,
            motion_modifiers,
            canvas: self.logical,
            binding,
            live,
        })
    }

    fn scope(&self) -> Option<graph::Scope<'_>> {
        Some(graph::Scope {
            project: self.project,
            comp: self.comp,
            timeline: self.timeline,
            logical: self.logical,
            measurer: self.measurer,
        })
    }
}

impl<'a> Scene<'a> {
    pub fn root(project: &'a Project) -> Self {
        let size = (f64::from(project.width), f64::from(project.height));
        Scene {
            timeline: &project.timeline,
            canvas: size,
            logical: size,
            fps: project.fps,
            project,
            comp: None,
            measurer: None,
        }
    }

    /// The composition `id` at its own size, as an expression in another composition reads it.
    pub fn composition(
        project: &'a Project,
        id: &str,
        measurer: Option<&'a dyn Measurer>,
    ) -> Option<Self> {
        let (id, composition) = project.compositions.get_key_value(id)?;
        let size = (composition.width, composition.height);
        Some(Scene {
            timeline: &composition.timeline,
            canvas: size,
            logical: size,
            fps: composition.fps,
            project,
            comp: Some(id.as_str()),
            measurer,
        })
    }

    /// This scene with a text measurer, so expressions can call `sourceRectAtTime()`.
    pub fn measured(self, measurer: Option<&'a dyn Measurer>) -> Self {
        Scene { measurer, ..self }
    }

    pub fn root_at(project: &'a Project, size: (u32, u32)) -> Self {
        Scene {
            canvas: (f64::from(size.0), f64::from(size.1)),
            ..Self::root(project)
        }
    }

    pub fn scale(&self) -> (f64, f64, f64) {
        let x = self.canvas.0 / self.logical.0.max(1.0);
        let y = self.canvas.1 / self.logical.1.max(1.0);
        (x, y, x.min(y))
    }

    pub fn unscaled(&self) -> bool {
        self.canvas == self.logical
    }

    pub fn to_canvas(&self, transform: &mut ResolvedTransform) {
        if self.unscaled() {
            return;
        }
        let (x, y, uniform) = self.scale();
        transform.x *= x;
        transform.y *= y;
        transform.width *= x;
        transform.height *= y;
        transform.anchor_x *= x;
        transform.anchor_y *= y;
        transform.corner_radius *= uniform;
    }

    pub fn affine_to_canvas(&self, affine: Affine) -> Affine {
        if self.unscaled() {
            return affine;
        }
        let (sx, sy, _) = self.scale();
        Affine {
            a: affine.a * sx,
            b: affine.b * sy,
            c: affine.c * sx,
            d: affine.d * sy,
            e: affine.e * sx,
            f: affine.f * sy,
        }
    }

    pub fn inside(
        &self,
        project: &'a Project,
        layer: &Layer,
        frame: i64,
    ) -> Option<(Scene<'a>, i64)> {
        let Content::Composition {
            id, width, height, ..
        } = &layer.content
        else {
            return None;
        };
        let (id, composition): (&'a String, &'a Composition) =
            project.compositions.get_key_value(id)?;
        let local = crate::timeline::precomp::nested_frame(self, layer, composition, frame)?;
        let canvas = crate::timeline::precomp::nested_canvas(
            self,
            project,
            layer,
            composition,
            (*width, *height),
            frame,
        );
        Some((
            Scene {
                timeline: &composition.timeline,
                canvas,
                logical: (*width, *height),
                fps: composition.fps,
                project,
                comp: Some(id.as_str()),
                measurer: self.measurer,
            },
            local,
        ))
    }
}

pub fn composition_frame(start: i64, frames: i64, speed: f64, fps: f64, source_fps: f64) -> i64 {
    start + timeline_to_source_frames(frames as f64, speed, fps, source_fps) as i64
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
        let mut resolved = graph::world_of(scene, &mask.id, node, frame as f64, scene.fps);
        scene.to_canvas(&mut resolved);
        let relative_frame = (frame - mask.from) as f64;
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

fn faded_opacity(scene: &Scene, layer: &Layer, frame: i64, opacity: f64) -> f64 {
    if layer.fade_in_seconds == 0.0 && layer.fade_out_seconds == 0.0 {
        return opacity;
    }
    // Transitions extend a participant's draw span. Its fades use the original clip span.
    let layer = scene.timeline.layer(&layer.id).unwrap_or(layer);
    let duration = layer.duration_in_frames as f64;
    let relative_frame = (frame - layer.from) as f64;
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
    let relative = (frame - layer.from) as f64;
    let composition = match layer.content {
        Content::Composition { width, height, .. } => Some((width, height)),
        Content::Image { .. } | Content::Lottie { .. } | Content::Video { .. } => None,
        Content::Null | Content::GltfModel(_) => return Ok(None),
        Content::Text(_) | Content::Subtitle(_) => {
            return Err(refuse("is a text, which is drawn by `text_frame`"));
        }
        Content::Shape(_) => return Err(refuse("is a shape, which is drawn by `shape_frame`")),
    };
    let world = graph::world_affine_of(
        scene,
        &layer.id,
        layer_node(scene, layer),
        frame as f64,
        scene.fps,
    );
    let mut resolved = world.resolved;
    if !(resolved.width > 0.0 && resolved.height > 0.0) {
        return Ok(None);
    }
    if !(0.0..=1.0).contains(&resolved.opacity) {
        resolved.opacity = 1.0;
    }
    if strip_transform {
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
    let (flip_h, flip_v) = if strip_transform {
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
        if composition.is_some() || stretch {
            FitMode::Fill
        } else {
            FitMode::Contain
        },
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
    } else if layer.parent.is_some() {
        layer_matrix_from_world_affine(&resolved, scene.affine_to_canvas(world.affine), canvas)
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

fn anchor_y_explicit(scene: &Scene, layer: &Layer) -> bool {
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
    let world = graph::world_affine_of(
        scene,
        &layer.id,
        layer_node(scene, layer),
        frame as f64,
        scene.fps,
    );
    let mut resolved = world.resolved;
    scene.to_canvas(&mut resolved);
    if !(resolved.width > 0.0 && resolved.height > 0.0) {
        return Ok(None);
    }
    if !(0.0..=1.0).contains(&resolved.opacity) {
        resolved.opacity = 1.0;
    }
    resolved.opacity = faded_opacity(scene, layer, frame, resolved.opacity);
    if resolved.opacity == 0.0 {
        return Ok(None);
    }
    let canvas = scene.canvas;
    let keyframes = scene.timeline.keyframes(&layer.id);
    let relative = (frame - layer.from) as f64;
    let is_comp = matches!(layer.content, Content::Composition { .. });
    let dims = match layer.content {
        Content::Composition { width, height, .. } => (width.max(1.0), height.max(1.0)),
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
    let fit = if is_comp || stretch {
        FitMode::Fill
    } else {
        FitMode::Contain
    };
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
            let mr = layout.media_rect;
            (ol, ot, ol + mr.x, ot + mr.y, mr.width, mr.height)
        } else {
            (ol, ot, ol, ot, resolved.width, resolved.height)
        }
    };
    if !(bw > 0.0 && bh > 0.0) {
        return Ok(None);
    }
    let direct_media = picture_size.is_some() && !has_crop && resolved.corner_radius <= 0.0;
    let (scene_sx, scene_sy, _) = scene.scale();
    let scaled_pin = pin.for_size_with_scale(bw, bh, (scene_sx, scene_sy));
    let affine = if layer.parent.is_some() && box_override.is_none() {
        let m =
            layer_matrix_from_world_affine(&resolved, scene.affine_to_canvas(world.affine), canvas);
        [m.a, m.b, m.c, m.d, m.e, m.f]
    } else {
        let anchor_y = if box_override.is_some() && !anchor_y_explicit(scene, layer) {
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

/// The resolved opacity of `layer` at `frame` (including keyframes, expressions, and fades),
/// matching what [`layer_placement`], [`pin_layer`], [`text_frame`], and [`shape_frame`] assign
/// to `placement.opacity`.
pub fn layer_opacity(scene: &Scene, layer: &Layer, frame: i64) -> f32 {
    let world = graph::world_affine_of(
        scene,
        &layer.id,
        layer_node(scene, layer),
        frame as f64,
        scene.fps,
    );
    let mut opacity = world.resolved.opacity;
    if !(0.0..=1.0).contains(&opacity) {
        opacity = 1.0;
    }
    faded_opacity(scene, layer, frame, opacity) as f32
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextFrame {
    pub layout: TextLayout,
    pub origin: (f64, f64),
    pub opacity: f64,
    pub placement: LayerPlacement,
    pub turn: Option<Turn>,
    pub box_size: (f64, f64),
    pub relative_frame: f64,
    pub duration_in_frames: f64,
    pub fps: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub cx: f64,
    pub cy: f64,
    pub degrees: f64,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Turn {
    pub fn matrix(&self) -> [f64; 6] {
        let mut t = Affine::IDENTITY.translate(self.cx, self.cy);
        if self.degrees != 0.0 {
            t = t.rotate(self.degrees * std::f64::consts::PI / 180.0);
        }
        let t = t
            .scale(
                if self.flip_h { -1.0 } else { 1.0 },
                if self.flip_v { -1.0 } else { 1.0 },
            )
            .translate(-self.cx, -self.cy);
        [t.a, t.b, t.c, t.d, t.e, t.f]
    }
}

/// The text style a layer draws at `frame`: keyframes, then expressions on its text properties.
pub fn text_style_at(
    scene: &Scene,
    layer: &Layer,
    style: &TextStyle,
    frame: i64,
) -> Result<TextStyle, String> {
    graph::text_style(scene, layer, style, frame as f64, scene.fps)
}

/// A layer's effects at `frame` with expressions applied to their parameters.
pub fn express_effects(
    scene: &Scene,
    layer: &Layer,
    effects: &mut [crate::effects::Effect],
    frame: i64,
) {
    graph::expressed_effects(scene, &layer.id, effects, frame as f64, scene.fps);
}

pub fn is_text_property(p: &PropertyId) -> bool {
    matches!(
        p,
        PropertyId::SourceText
            | PropertyId::TextColor
            | PropertyId::FontSize
            | PropertyId::LineHeight
            | PropertyId::TextPadding
            | PropertyId::BackgroundRadius
            | PropertyId::TextShadowOffsetX
            | PropertyId::TextShadowOffsetY
            | PropertyId::TextShadowBlur
            | PropertyId::TextPathFirstMargin
            | PropertyId::TextPathLastMargin
            | PropertyId::TextAnimator { .. }
            | PropertyId::TextSelector { .. }
            | PropertyId::StrokeWidth
    )
}

pub fn is_shape_property(p: &PropertyId) -> bool {
    matches!(
        p,
        PropertyId::FillColor
            | PropertyId::StrokeColor
            | PropertyId::StrokeWidth
            | PropertyId::TrimPathStart
            | PropertyId::TrimPathEnd
            | PropertyId::TrimPathOffset
            | PropertyId::TaperStartWidth
            | PropertyId::TaperEndWidth
            | PropertyId::TaperStartLength
            | PropertyId::TaperEndLength
    )
}

pub(crate) fn rgba([r, g, b]: [u8; 3]) -> PropertyValue {
    PropertyValue::ColorRgba([
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        1.0,
    ])
}

pub(crate) fn rgb(value: &PropertyValue) -> Option<[u8; 3]> {
    let [r, g, b, _] = value.as_color_rgba()?;
    let byte = |c: f32| (f64::from(c).clamp(0.0, 1.0) * 255.0).round() as u8;
    Some([byte(r), byte(g), byte(b)])
}

fn plain_text(style: &TextStyle) -> String {
    if style.spans.is_empty() {
        style.text.clone()
    } else {
        style.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

/// A text property's value in a style (the expression's value before it runs).
pub fn text_property(style: &TextStyle, p: &PropertyId) -> Option<PropertyValue> {
    let shadow = style.shadow.unwrap_or(TextShadow {
        offset_x: 0.0,
        offset_y: 0.0,
        blur: 0.0,
        color: [0, 0, 0, 255],
    });
    Some(match p {
        PropertyId::SourceText => PropertyValue::Text(plain_text(style)),
        PropertyId::TextColor => rgba(style.color),
        PropertyId::FontSize => PropertyValue::Scalar(style.font_size),
        PropertyId::LineHeight => PropertyValue::Scalar(style.line_height),
        PropertyId::TextPadding => PropertyValue::Scalar(style.padding),
        PropertyId::BackgroundRadius => PropertyValue::Scalar(style.background_radius),
        PropertyId::TextShadowOffsetX => PropertyValue::Scalar(shadow.offset_x),
        PropertyId::TextShadowOffsetY => PropertyValue::Scalar(shadow.offset_y),
        PropertyId::TextShadowBlur => PropertyValue::Scalar(shadow.blur),
        PropertyId::TextPathFirstMargin => {
            PropertyValue::Scalar(style.path.as_ref().map_or(0.0, |tp| tp.first_margin))
        }
        PropertyId::TextPathLastMargin => {
            PropertyValue::Scalar(style.path.as_ref().map_or(0.0, |tp| tp.last_margin))
        }
        PropertyId::TextAnimator { animator_id, prop } => {
            let anim = style.animators.iter().find(|a| &a.id == animator_id)?;
            let ap = &anim.properties;
            match prop.as_str() {
                "position" => PropertyValue::Vec2(ap.position.unwrap_or([0.0, 0.0])),
                "positionX" => PropertyValue::Scalar(ap.position.map_or(0.0, |p| p[0])),
                "positionY" => PropertyValue::Scalar(ap.position.map_or(0.0, |p| p[1])),
                "scale" => PropertyValue::Vec2(ap.scale.unwrap_or([100.0, 100.0])),
                "scaleX" => PropertyValue::Scalar(ap.scale.map_or(100.0, |s| s[0])),
                "scaleY" => PropertyValue::Scalar(ap.scale.map_or(100.0, |s| s[1])),
                "rotation" => PropertyValue::Scalar(ap.rotation.unwrap_or(0.0)),
                "skew" => PropertyValue::Scalar(ap.skew.unwrap_or(0.0)),
                "skewAxis" => PropertyValue::Scalar(ap.skew_axis.unwrap_or(0.0)),
                "tracking" => PropertyValue::Scalar(ap.tracking.unwrap_or(0.0)),
                "fillColor" => rgba(ap.fill_color.unwrap_or(style.color)),
                "strokeColor" => rgba(
                    ap.stroke_color
                        .unwrap_or_else(|| style.stroke.map_or([0, 0, 0], |s| s.1)),
                ),
                "opacity" => PropertyValue::Scalar(ap.opacity.unwrap_or(100.0)),
                "blur" => PropertyValue::Scalar(ap.blur.unwrap_or(0.0)),
                _ => return None,
            }
        }
        PropertyId::TextSelector {
            animator_id,
            selector_id,
            param,
        } => {
            let anim = style.animators.iter().find(|a| &a.id == animator_id)?;
            let sel = anim.selectors.iter().find(|s| s.id() == selector_id)?;
            match sel {
                crate::text_animator::TextSelector::Range(r) => {
                    PropertyValue::Scalar(match param.as_str() {
                        "start" => r.start,
                        "end" => r.end,
                        "offset" => r.offset,
                        "smoothness" => r.smoothness,
                        "easeHigh" => r.ease_high,
                        "easeLow" => r.ease_low,
                        "amount" => r.amount,
                        _ => return None,
                    })
                }
                crate::text_animator::TextSelector::Wiggly(w) => {
                    PropertyValue::Scalar(match param.as_str() {
                        "maxAmount" => w.max_amount,
                        "minAmount" => w.min_amount,
                        "wigglesPerSecond" => w.wiggles_per_second,
                        "correlation" => w.correlation,
                        "temporalPhase" => w.temporal_phase,
                        "spatialPhase" => w.spatial_phase,
                        _ => return None,
                    })
                }
            }
        }
        PropertyId::StrokeWidth => PropertyValue::Scalar(style.stroke.map_or(0.0, |s| s.0)),
        _ => return None,
    })
}

/// Writes an expression's result into a style, with the same limits keyframes keep.
pub fn set_text_property(style: &mut TextStyle, p: &PropertyId, value: &PropertyValue) {
    if let PropertyId::SourceText = p {
        if let Some(text) = value.as_text()
            && text != plain_text(style)
        {
            // One span in the first span's look: layout draws spans, so the text needs one.
            let look = style
                .spans
                .first()
                .cloned()
                .unwrap_or_else(|| crate::text::Span {
                    text: String::new(),
                    font: crate::text::Font {
                        family: style.font_family.clone(),
                        size: style.font_size,
                        weight: style.font_weight,
                        italic: false,
                    },
                    letter_spacing: style.letter_spacing,
                    color: style.color,
                    underline: style.underline,
                    own_size: false,
                });
            style.text = text.to_string();
            style.spans = vec![crate::text::Span {
                text: text.to_string(),
                ..look
            }];
        }
        return;
    }
    if let PropertyId::TextColor = p {
        if let Some(colour) = rgb(value) {
            style.color = colour;
            for span in &mut style.spans {
                span.color = colour;
            }
        }
        return;
    }
    if let PropertyId::TextAnimator { animator_id, prop } = p {
        let Some(anim) = style.animators.iter_mut().find(|a| &a.id == animator_id) else {
            return;
        };
        let ap = &mut anim.properties;
        match prop.as_str() {
            "position" => {
                if let Some(v) = value.as_vec2() {
                    ap.position = Some(v);
                }
            }
            "positionX" => {
                if let Some(v) = value.as_scalar() {
                    let cur = ap.position.unwrap_or([0.0, 0.0]);
                    ap.position = Some([v, cur[1]]);
                }
            }
            "positionY" => {
                if let Some(v) = value.as_scalar() {
                    let cur = ap.position.unwrap_or([0.0, 0.0]);
                    ap.position = Some([cur[0], v]);
                }
            }
            "scale" => {
                if let Some(v) = value.as_vec2() {
                    ap.scale = Some(v);
                }
            }
            "scaleX" => {
                if let Some(v) = value.as_scalar() {
                    let cur = ap.scale.unwrap_or([100.0, 100.0]);
                    ap.scale = Some([v, cur[1]]);
                }
            }
            "scaleY" => {
                if let Some(v) = value.as_scalar() {
                    let cur = ap.scale.unwrap_or([100.0, 100.0]);
                    ap.scale = Some([cur[0], v]);
                }
            }
            "rotation" => {
                if let Some(v) = value.as_scalar() {
                    ap.rotation = Some(v);
                }
            }
            "skew" => {
                if let Some(v) = value.as_scalar() {
                    ap.skew = Some(v.clamp(-85.0, 85.0));
                }
            }
            "skewAxis" => {
                if let Some(v) = value.as_scalar() {
                    ap.skew_axis = Some(v);
                }
            }
            "tracking" => {
                if let Some(v) = value.as_scalar() {
                    ap.tracking = Some(v);
                }
            }
            "fillColor" => {
                if let Some(c) = rgb(value) {
                    ap.fill_color = Some(c);
                }
            }
            "strokeColor" => {
                if let Some(c) = rgb(value) {
                    ap.stroke_color = Some(c);
                }
            }
            "opacity" => {
                if let Some(v) = value.as_scalar() {
                    ap.opacity = Some(v.clamp(0.0, 100.0));
                }
            }
            "blur" => {
                if let Some(v) = value.as_scalar() {
                    ap.blur = Some(v.max(0.0));
                }
            }
            _ => {}
        }
        return;
    }
    if let PropertyId::TextSelector {
        animator_id,
        selector_id,
        param,
    } = p
    {
        let Some(v) = value.as_scalar() else {
            return;
        };
        let Some(anim) = style.animators.iter_mut().find(|a| &a.id == animator_id) else {
            return;
        };
        let Some(sel) = anim.selectors.iter_mut().find(|s| s.id() == selector_id) else {
            return;
        };
        match sel {
            crate::text_animator::TextSelector::Range(r) => match param.as_str() {
                "start" => r.start = v,
                "end" => r.end = v,
                "offset" => r.offset = v,
                "smoothness" => r.smoothness = v.clamp(0.0, 100.0),
                "easeHigh" => r.ease_high = v.clamp(-100.0, 100.0),
                "easeLow" => r.ease_low = v.clamp(-100.0, 100.0),
                "amount" => r.amount = v.clamp(-100.0, 100.0),
                _ => {}
            },
            crate::text_animator::TextSelector::Wiggly(w) => match param.as_str() {
                "maxAmount" => w.max_amount = v.clamp(-100.0, 100.0),
                "minAmount" => w.min_amount = v.clamp(-100.0, 100.0),
                "wigglesPerSecond" => w.wiggles_per_second = v,
                "correlation" => w.correlation = v.clamp(0.0, 100.0),
                "temporalPhase" => w.temporal_phase = v,
                "spatialPhase" => w.spatial_phase = v,
                _ => {}
            },
        }
        return;
    }
    let Some(v) = value.as_scalar() else {
        return;
    };
    let mut shadow = style.shadow.unwrap_or(TextShadow {
        offset_x: 0.0,
        offset_y: 0.0,
        blur: 0.0,
        color: [0, 0, 0, 255],
    });
    match p {
        PropertyId::FontSize => {
            style.font_size = v.max(1.0);
            for span in &mut style.spans {
                if !span.own_size {
                    span.font.size = style.font_size;
                }
            }
        }
        PropertyId::LineHeight => style.line_height = v.max(0.1),
        PropertyId::TextPadding => style.padding = v.max(0.0),
        PropertyId::BackgroundRadius => style.background_radius = v.max(0.0),
        PropertyId::TextShadowOffsetX
        | PropertyId::TextShadowOffsetY
        | PropertyId::TextShadowBlur => {
            match p {
                PropertyId::TextShadowOffsetX => shadow.offset_x = v,
                PropertyId::TextShadowOffsetY => shadow.offset_y = v,
                _ => shadow.blur = v.max(0.0),
            }
            style.shadow = (shadow.offset_x != 0.0 || shadow.offset_y != 0.0 || shadow.blur != 0.0)
                .then_some(shadow);
        }
        PropertyId::TextPathFirstMargin => {
            if let Some(tp) = &mut style.path {
                tp.first_margin = v;
            }
        }
        PropertyId::TextPathLastMargin => {
            if let Some(tp) = &mut style.path {
                tp.last_margin = v;
            }
        }
        PropertyId::StrokeWidth => {
            let colour = style.stroke.map_or([0x11, 0x18, 0x27], |s| s.1);
            style.stroke = (v > 0.0).then_some((v, colour));
        }
        _ => {}
    }
}

/// A shape property's value in a style.
pub fn shape_property(style: &ShapeStyle, p: &PropertyId) -> Option<PropertyValue> {
    Some(match p {
        PropertyId::FillColor => rgba(style.fill_color.unwrap_or([255, 255, 255])),
        PropertyId::StrokeColor => rgba(style.stroke_color.unwrap_or([0, 0, 0])),
        PropertyId::StrokeWidth => PropertyValue::Scalar(style.stroke_width),
        PropertyId::TrimPathStart => PropertyValue::Scalar(style.trim_start),
        PropertyId::TrimPathEnd => PropertyValue::Scalar(style.trim_end),
        PropertyId::TrimPathOffset => PropertyValue::Scalar(style.trim_offset),
        PropertyId::TaperStartWidth => PropertyValue::Scalar(style.taper_start_width),
        PropertyId::TaperEndWidth => PropertyValue::Scalar(style.taper_end_width),
        PropertyId::TaperStartLength => PropertyValue::Scalar(style.taper_start_length),
        PropertyId::TaperEndLength => PropertyValue::Scalar(style.taper_end_length),
        _ => return None,
    })
}

pub fn set_shape_property(style: &mut ShapeStyle, p: &PropertyId, value: &PropertyValue) {
    match p {
        PropertyId::FillColor => {
            if let Some(colour) = rgb(value) {
                style.fill_color = Some(colour);
            }
        }
        PropertyId::StrokeColor => {
            if let Some(colour) = rgb(value) {
                style.stroke_color = Some(colour);
            }
        }
        _ => {
            let Some(v) = value.as_scalar() else {
                return;
            };
            match p {
                PropertyId::StrokeWidth => style.stroke_width = v.max(0.0),
                PropertyId::TrimPathStart => style.trim_start = v,
                PropertyId::TrimPathEnd => style.trim_end = v,
                PropertyId::TrimPathOffset => style.trim_offset = v,
                PropertyId::TaperStartWidth => style.taper_start_width = v,
                PropertyId::TaperEndWidth => style.taper_end_width = v,
                PropertyId::TaperStartLength => style.taper_start_length = v,
                PropertyId::TaperEndLength => style.taper_end_length = v,
                _ => {}
            }
        }
    }
}

/// A property of a layer's static settings (an effect parameter), before keyframes.
pub fn static_property(layer: &Layer, p: &PropertyId) -> Option<PropertyValue> {
    match p {
        PropertyId::Effect {
            effect_id,
            param_key,
            ..
        } => layer
            .effects
            .iter()
            .find(|e| &e.id == effect_id)
            .and_then(|e| {
                e.params
                    .get(param_key)
                    .and_then(|val| graph::effect_param_value_for(&e.kind, param_key, val))
                    .or_else(|| {
                        crate::effects::color_param_default(&e.kind, param_key)
                            .map(PropertyValue::ColorRgba)
                    })
            }),
        _ => None,
    }
}

/// `sourceRectAtTime()` of a text layer: the laid-out lines' bounds in the text box, from its
/// top-left corner, `[left, top, width, height]`, in logical (composition) units.
pub fn text_rect(style: &TextStyle, width: f64, height: f64, m: &dyn Measurer) -> [f64; 4] {
    let height = fitted_height(style, width, height, m);
    let laid = layout(style, width, height, m);
    let (Some(first), Some(last)) = (laid.lines.first(), laid.lines.last()) else {
        return [0.0, 0.0, 0.0, 0.0];
    };
    let top = first.top;
    let bottom = last.top + last.line_height;
    let inked = laid.lines.iter().filter(|l| l.width > 0.0);
    let left = inked
        .clone()
        .map(|l| l.start_x)
        .fold(f64::INFINITY, f64::min);
    let right = inked
        .map(|l| l.start_x + l.width)
        .fold(f64::NEG_INFINITY, f64::max);
    if left.is_finite() && right.is_finite() {
        [left, top, right - left, bottom - top]
    } else {
        [first.start_x, top, 0.0, bottom - top]
    }
}

pub fn animated_text(
    style: &TextStyle,
    keyframes: Option<&ItemKeyframes>,
    frame: f64,
) -> Result<TextStyle, String> {
    let Some(k) = keyframes else {
        return Ok(style.clone());
    };
    let lane = |p: PropertyId| k.lane(&p);
    let value = |p: PropertyId, base: f64, minimum: f64| {
        let keyframes = lane(p);
        (!keyframes.is_empty())
            .then(|| crate::keyframes::interpolate(keyframes, frame, base).max(minimum))
    };
    if style.preset && !lane(PropertyId::TextStyleScale).is_empty() {
        return Err("animates its style preset's scale, which v2 does not draw yet".into());
    }
    let mut out = style.clone();
    if let Some(size) = value(PropertyId::FontSize, style.font_size, 1.0) {
        out.font_size = size;
        for span in &mut out.spans {
            if !span.own_size {
                span.font.size = size;
            }
        }
    }
    if let Some(v) = value(PropertyId::LineHeight, style.line_height, 0.1) {
        out.line_height = v;
    }
    if let Some(v) = value(PropertyId::TextPadding, style.padding, 0.0) {
        out.padding = v;
    }
    if let Some(v) = value(PropertyId::BackgroundRadius, style.background_radius, 0.0) {
        out.background_radius = v;
    }
    let base = style.shadow.unwrap_or(TextShadow {
        offset_x: 0.0,
        offset_y: 0.0,
        blur: 0.0,
        color: [0, 0, 0, 255],
    });
    let (ox, oy, blur) = (
        value(
            PropertyId::TextShadowOffsetX,
            base.offset_x,
            f64::NEG_INFINITY,
        ),
        value(
            PropertyId::TextShadowOffsetY,
            base.offset_y,
            f64::NEG_INFINITY,
        ),
        value(PropertyId::TextShadowBlur, base.blur, 0.0),
    );
    if ox.is_some() || oy.is_some() || blur.is_some() {
        let shadow = TextShadow {
            offset_x: ox.unwrap_or(base.offset_x),
            offset_y: oy.unwrap_or(base.offset_y),
            blur: blur.unwrap_or(base.blur),
            color: base.color,
        };
        out.shadow = (shadow.offset_x != 0.0 || shadow.offset_y != 0.0 || shadow.blur != 0.0)
            .then_some(shadow);
    }
    if let Some(width) = value(
        PropertyId::StrokeWidth,
        style.stroke.map_or(0.0, |s| s.0),
        0.0,
    ) {
        let colour = style.stroke.map_or([0x11, 0x18, 0x27], |s| s.1);
        out.stroke = (width > 0.0).then_some((width, colour));
    }
    if let Some(tp) = &mut out.path {
        if let Some(v) = value(
            PropertyId::TextPathFirstMargin,
            tp.first_margin,
            f64::NEG_INFINITY,
        ) {
            tp.first_margin = v;
        }
        if let Some(v) = value(
            PropertyId::TextPathLastMargin,
            tp.last_margin,
            f64::NEG_INFINITY,
        ) {
            tp.last_margin = v;
        }
    }
    for anim in &mut out.animators {
        let anim_id = anim.id.clone();
        let ap = &mut anim.properties;
        let eval_anim = |prop: &str, base: f64| -> Option<f64> {
            let kfs = lane(PropertyId::TextAnimator {
                animator_id: anim_id.clone(),
                prop: prop.to_owned(),
            });
            (!kfs.is_empty()).then(|| crate::keyframes::interpolate(kfs, frame, base))
        };
        if let Some(px) = eval_anim("positionX", ap.position.map_or(0.0, |p| p[0])) {
            let cur = ap.position.unwrap_or([0.0, 0.0]);
            ap.position = Some([px, cur[1]]);
        }
        if let Some(py) = eval_anim("positionY", ap.position.map_or(0.0, |p| p[1])) {
            let cur = ap.position.unwrap_or([0.0, 0.0]);
            ap.position = Some([cur[0], py]);
        }
        if let Some(sx) = eval_anim("scaleX", ap.scale.map_or(100.0, |s| s[0])) {
            let cur = ap.scale.unwrap_or([100.0, 100.0]);
            ap.scale = Some([sx, cur[1]]);
        }
        if let Some(sy) = eval_anim("scaleY", ap.scale.map_or(100.0, |s| s[1])) {
            let cur = ap.scale.unwrap_or([100.0, 100.0]);
            ap.scale = Some([cur[0], sy]);
        }
        if let Some(rot) = eval_anim("rotation", ap.rotation.unwrap_or(0.0)) {
            ap.rotation = Some(rot);
        }
        if let Some(sk) = eval_anim("skew", ap.skew.unwrap_or(0.0)) {
            ap.skew = Some(sk.clamp(-85.0, 85.0));
        }
        if let Some(sa) = eval_anim("skewAxis", ap.skew_axis.unwrap_or(0.0)) {
            ap.skew_axis = Some(sa);
        }
        if let Some(tr) = eval_anim("tracking", ap.tracking.unwrap_or(0.0)) {
            ap.tracking = Some(tr);
        }
        if let Some(op) = eval_anim("opacity", ap.opacity.unwrap_or(100.0)) {
            ap.opacity = Some(op.clamp(0.0, 100.0));
        }
        if let Some(bl) = eval_anim("blur", ap.blur.unwrap_or(0.0)) {
            ap.blur = Some(bl.max(0.0));
        }
        for sel in &mut anim.selectors {
            let sel_id = sel.id().to_owned();
            let eval_sel = |param: &str, base: f64| -> Option<f64> {
                let kfs = lane(PropertyId::TextSelector {
                    animator_id: anim_id.clone(),
                    selector_id: sel_id.clone(),
                    param: param.to_owned(),
                });
                (!kfs.is_empty()).then(|| crate::keyframes::interpolate(kfs, frame, base))
            };
            match sel {
                crate::text_animator::TextSelector::Range(r) => {
                    if let Some(v) = eval_sel("start", r.start) {
                        r.start = v;
                    }
                    if let Some(v) = eval_sel("end", r.end) {
                        r.end = v;
                    }
                    if let Some(v) = eval_sel("offset", r.offset) {
                        r.offset = v;
                    }
                    if let Some(v) = eval_sel("smoothness", r.smoothness) {
                        r.smoothness = v.clamp(0.0, 100.0);
                    }
                    if let Some(v) = eval_sel("easeHigh", r.ease_high) {
                        r.ease_high = v.clamp(-100.0, 100.0);
                    }
                    if let Some(v) = eval_sel("easeLow", r.ease_low) {
                        r.ease_low = v.clamp(-100.0, 100.0);
                    }
                    if let Some(v) = eval_sel("amount", r.amount) {
                        r.amount = v.clamp(-100.0, 100.0);
                    }
                }
                crate::text_animator::TextSelector::Wiggly(w) => {
                    if let Some(v) = eval_sel("maxAmount", w.max_amount) {
                        w.max_amount = v.clamp(-100.0, 100.0);
                    }
                    if let Some(v) = eval_sel("minAmount", w.min_amount) {
                        w.min_amount = v.clamp(-100.0, 100.0);
                    }
                    if let Some(v) = eval_sel("wigglesPerSecond", w.wiggles_per_second) {
                        w.wiggles_per_second = v;
                    }
                    if let Some(v) = eval_sel("correlation", w.correlation) {
                        w.correlation = v.clamp(0.0, 100.0);
                    }
                    if let Some(v) = eval_sel("temporalPhase", w.temporal_phase) {
                        w.temporal_phase = v;
                    }
                    if let Some(v) = eval_sel("spatialPhase", w.spatial_phase) {
                        w.spatial_phase = v;
                    }
                }
            }
        }
    }
    Ok(out)
}

pub fn text_frame(
    scene: &Scene,
    layer: &Layer,
    style: &TextStyle,
    frame: i64,
    m: &dyn Measurer,
) -> Result<Option<TextFrame>, ProjectError> {
    text_frame_inner(scene, layer, style, frame, m, false)
}

pub fn pre_pin_text_frame(
    scene: &Scene,
    layer: &Layer,
    style: &TextStyle,
    frame: i64,
    m: &dyn Measurer,
) -> Result<Option<TextFrame>, ProjectError> {
    text_frame_inner(scene, layer, style, frame, m, true)
}

fn text_frame_inner(
    scene: &Scene,
    layer: &Layer,
    style: &TextStyle,
    frame: i64,
    m: &dyn Measurer,
    strip_transform: bool,
) -> Result<Option<TextFrame>, ProjectError> {
    let refuse = |what: &str| {
        ProjectError(format!(
            "the text `{}` {what}, which v2 does not draw yet",
            layer.id
        ))
    };
    let canvas = scene.canvas;
    let (sx, sy, _) = scene.scale();
    let scaled_style;
    let style = if scene.unscaled() {
        style
    } else {
        scaled_style = style.scaled(sx, sy);
        &scaled_style
    };
    let mut resolved = graph::world_of(
        scene,
        &layer.id,
        layer_node(scene, layer),
        frame as f64,
        scene.fps,
    );
    scene.to_canvas(&mut resolved);
    if resolved.corner_radius > 0.0 {
        return Err(refuse("has rounded corners from its keyframes"));
    }
    if resolved.width.is_nan() || resolved.width <= 0.0 {
        return Err(refuse("has a box of no width"));
    }
    let mut opacity = if (0.0..=1.0).contains(&resolved.opacity) {
        resolved.opacity
    } else {
        1.0
    };
    opacity = faded_opacity(scene, layer, frame, opacity);
    if opacity == 0.0 {
        return Ok(None);
    }
    let width = resolved.width;
    let height = fitted_height(style, width, resolved.height, m);
    if height.is_nan() || height <= 0.0 {
        return Err(refuse("has a box of no height"));
    }
    let (left, top) = if strip_transform {
        (0.0, 0.0)
    } else {
        (
            canvas.0 / 2.0 + resolved.x - width / 2.0,
            canvas.1 / 2.0 + resolved.y - height / 2.0,
        )
    };
    let (flip_h, flip_v) = if strip_transform {
        opacity = 1.0;
        resolved.rotation = 0.0;
        (false, false)
    } else {
        (resolved.flip_horizontal, resolved.flip_vertical)
    };
    let anchor_y = if !anchor_y_explicit(scene, layer) {
        height / 2.0
    } else {
        resolved.anchor_y
    };
    let turn = (resolved.rotation != 0.0 || flip_h || flip_v).then_some(Turn {
        cx: left + resolved.anchor_x,
        cy: top + anchor_y,
        degrees: resolved.rotation,
        flip_h,
        flip_v,
    });
    let matrix = turn.map(|t| {
        let [a, b, c, d, e, f] = t.matrix();
        Affine { a, b, c, d, e, f }
    });
    let snap = |v: f64| ((v * 1e9).round() / 1e9) as f32;
    let (w, h) = if strip_transform {
        (width as f32, height as f32)
    } else {
        (canvas.0 as f32, canvas.1 as f32)
    };
    let mut masks = if strip_transform {
        MaskSet::default()
    } else {
        mask_set(scene, layer, frame)?
    };
    let laid = layout(style, width, height, m);
    let relative_frame = (frame - layer.from) as f64;
    let duration_in_frames = layer.duration_in_frames as f64;
    let slide_mask_active = style.motion.as_ref().is_some_and(|spec| {
        let line_texts: Vec<&str> = laid.lines.iter().map(|l| l.text.as_str()).collect();
        crate::text_motion::get_active_slot(spec, relative_frame, duration_in_frames, &line_texts)
            .is_some_and(|(_, eff)| {
                eff.preset_id == crate::text_motion::TextMotionPresetId::SlideMask
            })
    });
    let clip = if !slide_mask_active {
        [0.0, 0.0, w, h]
    } else {
        let corners = [
            (left, top),
            (left + width, top),
            (left + width, top + height),
            (left, top + height),
        ]
        .map(|(x, y)| matrix.map_or((x, y), |t| t.apply(x, y)));
        let axis_aligned =
            matrix.is_none_or(|t| (t.b == 0.0 && t.c == 0.0) || (t.a == 0.0 && t.d == 0.0));
        if axis_aligned {
            let xs = corners.map(|c| c.0);
            let ys = corners.map(|c| c.1);
            [
                snap(xs.iter().copied().fold(f64::MAX, f64::min)),
                snap(ys.iter().copied().fold(f64::MAX, f64::min)),
                snap(xs.iter().copied().fold(f64::MIN, f64::max)),
                snap(ys.iter().copied().fold(f64::MIN, f64::max)),
            ]
        } else {
            if masks.count as usize >= MAX_MASKS {
                return Err(refuse(&format!(
                    "is cut by {MAX_MASKS} masks and its turned box"
                )));
            }
            let first = masks.segments.len();
            for k in 0..4 {
                let (a, b) = (corners[k], corners[(k + 1) % 4]);
                masks
                    .segments
                    .push([a.0 as f32, a.1 as f32, b.0 as f32, b.1 as f32]);
            }
            let xs = corners.map(|c| c.0 as f32);
            let ys = corners.map(|c| c.1 as f32);
            masks.masks[masks.count as usize] = MaskShape {
                coverage: MaskCoverage::Outline,
                rect: [
                    xs.iter().copied().fold(f32::MAX, f32::min),
                    ys.iter().copied().fold(f32::MAX, f32::min),
                    xs.iter().copied().fold(f32::MIN, f32::max),
                    ys.iter().copied().fold(f32::MIN, f32::max),
                ],
                outline: [first as u32, 4],
                invert: false,
                opacity: 1.0,
                feather: 0.0,
                mode: MaskBooleanMode::Intersect,
                expansion: 0.0,
            };
            masks.count += 1;
            [0.0, 0.0, w, h]
        }
    };
    Ok(Some(TextFrame {
        layout: laid,
        origin: (left, top),
        opacity: 1.0,
        placement: LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, w, h],
            viewport: [clip[0], clip[1], clip[2] - clip[0], clip[3] - clip[1]],
            opacity: opacity as f32,
            blend_mode: if strip_transform { 0 } else { layer.blend_mode },
            rounded: None,
            mip_level: 0,
            feather: [0.0; 4],
            masks,
        },
        turn,
        box_size: (width, height),
        relative_frame,
        duration_in_frames,
        fps: scene.fps,
    }))
}

pub fn shape_frame(
    scene: &Scene,
    layer: &Layer,
    style: &ShapeStyle,
    frame: i64,
) -> Result<Option<(LayerPlacement, editor_types::text::TextPaint)>, ProjectError> {
    shape_frame_inner(scene, layer, style, frame, false)
}

/// Compose a shape layer with a stack of procedural shape operators and optional Auto-Orient Along Path.
pub fn shape_frame_with_modifiers(
    scene: &Scene,
    layer: &Layer,
    style: &ShapeStyle,
    extra_shapes: &[(&MaskShapeKind, f64, f64, f64, f64)],
    modifiers: &[crate::shape_ops::ShapeModifier],
    auto_orient: crate::auto_orient::AutoOrientMode,
    frame: i64,
) -> Result<Option<(LayerPlacement, editor_types::text::TextPaint)>, ProjectError> {
    let node = layer_node(scene, layer);
    let mut resolved = graph::world_of(scene, &layer.id, node, frame as f64, scene.fps);
    if layer.auto_orient != auto_orient
        && auto_orient == crate::auto_orient::AutoOrientMode::AlongPath
    {
        resolved = crate::auto_orient::apply_auto_orient(
            resolved,
            node.keyframes,
            frame as f64 - node.from,
            scene.fps,
            auto_orient,
        );
    }
    scene.to_canvas(&mut resolved);
    if resolved.width.is_nan()
        || resolved.height.is_nan()
        || resolved.width <= 0.0
        || resolved.height <= 0.0
    {
        return Ok(None);
    }
    let mut opacity = if (0.0..=1.0).contains(&resolved.opacity) {
        resolved.opacity
    } else {
        1.0
    };
    opacity = faded_opacity(scene, layer, frame, opacity);
    if opacity == 0.0 {
        return Ok(None);
    }
    let (_, _, uniform) = scene.scale();
    let animated = graph::shape_style(scene, layer, style, frame as f64, scene.fps);
    let time_seconds = (frame - layer.from) as f64 / scene.fps.max(1.0);
    let paint = crate::shape::shape_paint_stack(
        &animated,
        extra_shapes,
        modifiers,
        &resolved,
        scene.canvas,
        uniform,
        1.0,
        resolved.flip_horizontal,
        resolved.flip_vertical,
        time_seconds,
    );
    if paint.draws.is_empty() {
        return Ok(None);
    }
    let (w, h) = (scene.canvas.0 as f32, scene.canvas.1 as f32);
    let masks = mask_set(scene, layer, frame)?;
    let placement = LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, w, h],
        viewport: [0.0, 0.0, w, h],
        opacity: opacity as f32,
        blend_mode: layer.blend_mode,
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks,
    };
    Ok(Some((placement, paint)))
}

pub fn pre_pin_shape_frame(
    scene: &Scene,
    layer: &Layer,
    style: &ShapeStyle,
    frame: i64,
) -> Result<Option<(LayerPlacement, editor_types::text::TextPaint)>, ProjectError> {
    shape_frame_inner(scene, layer, style, frame, true)
}

fn shape_frame_inner(
    scene: &Scene,
    layer: &Layer,
    style: &ShapeStyle,
    frame: i64,
    strip_transform: bool,
) -> Result<Option<(LayerPlacement, editor_types::text::TextPaint)>, ProjectError> {
    let mut resolved = graph::world_of(
        scene,
        &layer.id,
        layer_node(scene, layer),
        frame as f64,
        scene.fps,
    );
    scene.to_canvas(&mut resolved);
    if resolved.width.is_nan()
        || resolved.height.is_nan()
        || resolved.width <= 0.0
        || resolved.height <= 0.0
    {
        return Ok(None);
    }
    let mut opacity = if (0.0..=1.0).contains(&resolved.opacity) {
        resolved.opacity
    } else {
        1.0
    };
    opacity = faded_opacity(scene, layer, frame, opacity);
    if opacity == 0.0 {
        return Ok(None);
    }
    let (paint_canvas, flip_h, flip_v) = if strip_transform {
        resolved.x = 0.0;
        resolved.y = 0.0;
        resolved.rotation = 0.0;
        opacity = 1.0;
        ((resolved.width, resolved.height), false, false)
    } else {
        (
            scene.canvas,
            resolved.flip_horizontal,
            resolved.flip_vertical,
        )
    };
    let (_, _, uniform) = scene.scale();
    let animated = graph::shape_style(scene, layer, style, frame as f64, scene.fps);
    let modifiers = crate::shape::shape_modifiers_from_metadata(layer.metadata.as_ref());
    let paint = if modifiers.is_empty() {
        shape_paint_with_flip(
            &animated,
            &resolved,
            paint_canvas,
            uniform,
            1.0,
            flip_h,
            flip_v,
        )
    } else {
        let time_seconds = (frame - layer.from) as f64 / scene.fps.max(1.0);
        crate::shape::shape_paint_stack(
            &animated,
            &[],
            &modifiers,
            &resolved,
            paint_canvas,
            uniform,
            1.0,
            flip_h,
            flip_v,
            time_seconds,
        )
    };
    if paint.draws.is_empty() {
        return Ok(None);
    }
    let (w, h) = (paint_canvas.0 as f32, paint_canvas.1 as f32);
    let masks = if strip_transform {
        MaskSet::default()
    } else {
        mask_set(scene, layer, frame)?
    };
    let placement = LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, w, h],
        viewport: [0.0, 0.0, w, h],
        opacity: opacity as f32,
        blend_mode: if strip_transform { 0 } else { layer.blend_mode },
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks,
    };
    Ok(Some((placement, paint)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(transform: &str, crop: &str) -> Project {
        Project::parse(&format!(
            r##"{{"schemaVersion": "2.1",
              "metadata": {{"width": 320, "height": 180, "fps": 24}},
              "timeline": {{"tracks": [{{"id": "t", "kind": "video", "order": 0, "items": []}}],
                "items": [{{"id": "a", "trackId": "t", "from": 0, "durationInFrames": 1, "type": "image",
                  "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180{transform}{crop}}}],
                "transitions": [], "keyframes": [], "compositions": []}}}}"##
        ))
        .unwrap()
    }

    fn place(transform: &str, crop: &str) -> Result<LayerPlacement, ProjectError> {
        let p = project(transform, crop);
        Ok(
            layer_placement(&Scene::root(&p), &p.layers()[0], (320, 180), 0)?
                .expect("a layer drawn"),
        )
    }

    #[test]
    fn an_editor_holding_an_item_replaces_its_resolved_transform_after_the_keyframes() {
        let p = |live: &str| {
            Project::parse(&format!(
                r##"{{"schemaVersion": "2.1", "metadata": {{"width": 320, "height": 180, "fps": 24}},
                  "timeline": {{"tracks": [{{"id": "t", "kind": "video", "order": 0, "items": []}}],
                    "items": [{{"id": "a", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image", "mediaId": "m",
                      "sourceWidth": 320, "sourceHeight": 180, "transform": {{"x": 0, "y": 0, "width": 160, "height": 90}}{live}}},
                      {{"id": "b", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image", "mediaId": "m",
                      "sourceWidth": 320, "sourceHeight": 180, "transform": {{"x": 20, "y": 0, "width": 160, "height": 90}},
                      "transformParent": {{"parentItemId": "a", "parentReference": {{"x": 0, "y": 0, "width": 160, "height": 90, "rotation": 0}}, "childLocalReference": {{"x": 20, "y": 0, "width": 160, "height": 90, "rotation": 0}}, "childWorldReference": {{"x": 20, "y": 0, "width": 160, "height": 90, "rotation": 0}}}}}}],
                    "transitions": [],
                    "keyframes": [{{"itemId": "a", "lanes": [{{"property": "x", "keyframes": [{{"id": "k0", "frame": 0, "value": 0, "easing": "linear"}}, {{"id": "k1", "frame": 10, "value": 100, "easing": "linear"}}]}}]}}],
                    "compositions": []}}}}"##
            ))
            .unwrap()
        };
        let plain = p("");
        let x_at = |project: &Project, id: &str, frame: f64| {
            graph::world(&Scene::root(project), id, frame, 24.0)
                .expect("the item")
                .x
        };
        assert_eq!(x_at(&plain, "a", 5.0), 50.0);
        let held = p(r#", "livePreview": {"transform": {"x": 300}}"#);
        for frame in [0.0, 5.0, 9.0] {
            assert_eq!(x_at(&held, "a", frame), 300.0);
        }
        assert_eq!(
            x_at(&held, "b", 5.0) - x_at(&plain, "b", 5.0),
            300.0 - 50.0,
            "the child follows the held parent"
        );
        let wide = p(r#", "livePreview": {"transform": {"width": 200}}"#);
        assert_eq!(x_at(&wide, "a", 5.0), 50.0);
    }

    #[test]
    fn unlocked_aspect_ratio_stretches_media_to_fill_box() {
        let project = Project::parse(
            r##"{"schemaVersion": "2.1", "metadata": {"width": 1080, "height": 1920, "fps": 30},
              "timeline": {"tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}],
                "items": [
                  {"id": "locked", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image",
                   "mediaId": "m", "sourceWidth": 1920, "sourceHeight": 1080,
                   "transform": {"width": 500, "height": 1000}},
                  {"id": "stretched", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image",
                   "mediaId": "m", "sourceWidth": 1920, "sourceHeight": 1080,
                   "transform": {"width": 500, "height": 1000, "aspectRatioLocked": false}},
                  {"id": "live_stretched", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image",
                   "mediaId": "m", "sourceWidth": 1920, "sourceHeight": 1080,
                   "transform": {"width": 500, "height": 1000},
                   "livePreview": {"transform": {"width": 500, "height": 1000, "aspectRatioLocked": false}}}
                ]}}"##,
        )
        .unwrap();
        let scene = Scene::root(&project);
        let layers = project.layers();
        let locked = layer_placement(&scene, &layers[0], (1920, 1080), 0)
            .unwrap()
            .unwrap();
        let stretched = layer_placement(&scene, &layers[1], (1920, 1080), 0)
            .unwrap()
            .unwrap();
        let live_stretched = layer_placement(&scene, &layers[2], (1920, 1080), 0)
            .unwrap()
            .unwrap();
        assert!(locked.media[3] < 300.0);
        assert_eq!(&stretched.media[2..], &[500.0, 1000.0]);
        assert_eq!(&live_stretched.media[2..], &[500.0, 1000.0]);
    }

    #[test]
    fn a_composition_fills_its_box_and_plays_its_own_frames() {
        let p = Project::parse(
            r##"{"schemaVersion": "2.1", "metadata": {"width": 320, "height": 180, "fps": 24},
              "timeline": {"tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}],
                "items": [{"id": "k", "trackId": "t", "from": 4, "durationInFrames": 40, "type": "composition",
                  "compositionId": "S", "compositionWidth": 160, "compositionHeight": 90, "sourceStart": 2,
                  "transform": {"width": 200, "height": 60}}],
                "transitions": [], "keyframes": [],
                "compositions": [{"id": "S", "fps": 30, "width": 640, "height": 360, "durationInFrames": 10,
                  "tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}], "items": [],
                  "transitions": [], "keyframes": []}]}}"##,
        )
        .unwrap();
        let root = Scene::root(&p);
        let layer = &p.layers()[0];
        let placed = layer_placement(&root, layer, (160, 90), 4)
            .unwrap()
            .unwrap();
        assert_eq!(placed.media, placed.viewport);
        assert_eq!(&placed.media[2..], &[200.0, 60.0]);
        let (inner, local) = root.inside(&p, layer, 4).unwrap();
        assert_eq!((inner.canvas, inner.fps, local), ((160.0, 90.0), 30.0, 2));
        assert_eq!(root.inside(&p, layer, 8).unwrap().1, 2 + 5);
        assert!(root.inside(&p, layer, 11).is_none());
    }

    #[test]
    fn crops_are_normalized_as_0_1_11_draws_them() {
        let t = r#", "transform": {"width": 160, "height": 90}"#;
        let plain = place(t, r#", "crop": {"left": 0.2, "right": 0.1}"#).unwrap();
        let refit = place(t, r#", "crop": {"left": 0.2, "right": 0.1, "refit": true}"#).unwrap();
        assert_eq!(refit, plain);
        let soft = place(t, r#", "crop": {"softness": 0.1}"#).unwrap();
        assert_eq!(soft, place(t, "").unwrap());
        assert_eq!(soft.feather, [0.0; 4]);
    }

    #[test]
    fn a_picture_under_half_its_size_takes_a_mip_level() {
        let pic = (320, 180);
        for (scale, level) in [
            (1.0, 0),
            (0.6, 0),
            (0.5, 1),
            (0.45, 1),
            (0.3, 1),
            (0.27, 1),
            (0.25, 2),
            (0.2, 2),
            (0.125, 3),
        ] {
            assert_eq!(
                mip_level(pic, (320.0 * scale, 180.0 * scale)),
                level,
                "scale {scale}"
            );
        }
        assert_eq!(mip_level(pic, (100.0, 180.0)), 0);
        assert_eq!(mip_level(pic, (0.0, 0.0)), 0);
    }

    #[test]
    fn a_masks_mode_and_keyframed_expansion_reach_the_mask_set_in_canvas_pixels() {
        let p = |keyframes: &str| {
            Project::parse(&format!(
                r##"{{"schemaVersion": "2.1", "metadata": {{"width": 320, "height": 180, "fps": 24}},
                  "timeline": {{"tracks": [{{"id": "m", "kind": "video", "order": 0, "items": []}},
                                          {{"id": "t", "kind": "video", "order": 1, "items": []}}],
                    "items": [{{"id": "a", "trackId": "t", "from": 0, "durationInFrames": 20, "type": "image",
                        "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180}},
                      {{"id": "k", "trackId": "m", "from": 0, "durationInFrames": 20, "type": "shape",
                        "shapeType": "ellipse", "fillColor": "#ffffff", "isMask": true, "maskType": "alpha",
                        "maskMode": "subtract", "maskExpansion": 4,
                        "transform": {{"x": 0, "y": 0, "width": 100, "height": 60, "rotation": 0, "opacity": 1}}}}],
                    "transitions": [], "keyframes": [{keyframes}], "compositions": []}}}}"##
            ))
            .unwrap()
        };
        let at = |p: &Project, size: (u32, u32), frame: i64| {
            let set = mask_set(&Scene::root_at(p, size), &p.layers()[0], frame).unwrap();
            (set.masks[0].mode, set.masks[0].expansion)
        };
        let animated = p(
            r#"{"itemId": "k", "lanes": [{"property": "maskExpansion", "keyframes": [
            {"id": "e0", "frame": 0, "value": -12, "easing": "linear"},
            {"id": "e1", "frame": 10, "value": 12, "easing": "linear"}]}]}"#,
        );
        let full = (320, 180);
        assert_eq!(at(&animated, full, 0), (MaskBooleanMode::Subtract, -12.0));
        assert_eq!(at(&animated, full, 5), (MaskBooleanMode::Subtract, 0.0));
        assert_eq!(at(&animated, full, 15), (MaskBooleanMode::Subtract, 12.0));
        assert_eq!(
            at(&animated, (160, 90), 0).1,
            -6.0,
            "it scales with the canvas"
        );
        assert_eq!(at(&p(""), full, 0).1, 4.0, "no lane: the base value");
    }

    #[test]
    fn masks_take_the_coverage_0_1_11_gives_them() {
        use crate::project::{MaskLayer, MaskShapeKind};
        use crate::transforms::TransformProperties;
        let m = |shape, rotation: f64, clip: bool, invert: bool, opacity: f64| MaskLayer {
            id: "m".into(),
            track_id: "t".into(),
            from: 0,
            duration_in_frames: 1,
            shape,
            transform: Some(TransformProperties {
                width: Some(100.0),
                height: Some(60.0),
                rotation: Some(rotation),
                ..Default::default()
            }),
            clip,
            boolean_mode: Default::default(),
            expansion: 0.0,
            invert,
            opacity,
            feather: 0.0,
            corner_radius: 0.0,
            aspect_locked: true,
            parent: None,
            motion_layers: Vec::new(),
            motion_modifiers: Vec::new(),
            live: None,
            live_path_vertices: None,
        };
        let canvas = (320.0, 180.0);
        let rect = || MaskShapeKind::Rectangle;
        let place = |l: MaskLayer| {
            let mut segments = Vec::new();
            let resolved = resolve_transform(l.transform.as_ref(), canvas, None);
            let shape = mask_shape(&l, &resolved, canvas, Tessellation::Standard, &mut segments);
            (shape, segments)
        };
        let shape = |l: MaskLayer| place(l).0.coverage;
        assert_eq!(shape(m(rect(), 0.0, true, false, 1.0)), MaskCoverage::Rect);
        assert_eq!(shape(m(rect(), 90.0, true, false, 1.0)), MaskCoverage::Rect);
        assert_eq!(
            shape(m(rect(), 10.0, true, false, 1.0)),
            MaskCoverage::Outline
        );
        assert_eq!(
            shape(m(rect(), 0.0, true, true, 1.0)),
            MaskCoverage::Outline
        );
        assert_eq!(
            shape(m(MaskShapeKind::Ellipse, 0.0, true, false, 1.0)),
            MaskCoverage::Outline
        );
        assert_eq!(
            shape(m(rect(), 0.0, true, false, 0.5)),
            MaskCoverage::FillRect
        );
        assert_eq!(
            shape(m(rect(), 0.0, false, false, 1.0)),
            MaskCoverage::FillRect
        );
        assert_eq!(
            shape(m(MaskShapeKind::Heart, 0.0, false, false, 1.0)),
            MaskCoverage::FillOutline
        );
        let (hard, segments) = place(m(rect(), 0.0, true, false, 1.0));
        assert_eq!(hard.rect, [110.0, 60.0, 210.0, 120.0]);
        assert_eq!((hard.outline, segments.len()), ([0, 4], 4));
        let (ellipse, segments) = place(m(MaskShapeKind::Ellipse, 0.0, true, false, 1.0));
        let n = ellipse.outline[1] as usize;
        assert!(n >= 4 * 8 && n.is_multiple_of(4), "{n} chords");
        assert_eq!(segments[n - 1][2..], segments[0][..2]);
        assert_eq!(ellipse.rect, [110.0, 60.0, 210.0, 120.0]);
        let (empty, _) = place(m(MaskShapeKind::Path(Vec::new()), 0.0, true, false, 1.0));
        assert_eq!(empty.outline, [0, 0]);
    }

    #[test]
    fn rounded_corners_clip_only_what_leaves_them() {
        let full = place(
            r#", "transform": {"width": 160, "height": 90, "cornerRadius": 12}"#,
            "",
        )
        .unwrap();
        let clip = full.rounded.expect("a clip");
        assert_eq!((clip.rect, clip.radius), ([80.0, 45.0, 160.0, 90.0], 12.0));
        let big = place(
            r#", "transform": {"width": 160, "height": 90, "cornerRadius": 70}"#,
            "",
        )
        .unwrap();
        assert_eq!(big.rounded.unwrap().radius, 45.0);
        let odd = place(
            r#", "transform": {"x": 0.3, "y": 0.2, "width": 160.4, "height": 90.2, "cornerRadius": 50}"#,
            "",
        );
        assert!(odd.unwrap().rounded.is_some());
        let narrow = place(
            r#", "transform": {"width": 400, "height": 90, "cornerRadius": 12}"#,
            "",
        )
        .unwrap();
        assert_eq!(narrow.rounded, None);
        let cropped_rounded = place(
            r#", "transform": {"cornerRadius": 12}"#,
            r#", "crop": {"left": 0.1}"#,
        )
        .unwrap();
        let rounded = cropped_rounded
            .rounded
            .expect("cropped layer keeps rounded clip");
        assert!((rounded.rect[0] - 32.0).abs() < 1e-3 && (rounded.rect[2] - 288.0).abs() < 1e-3);
    }

    #[test]
    fn refuses_what_the_compositor_does_not_draw() {
        let crop = r#", "crop": {"left": 0.1}"#;
        assert!(place("", crop).is_ok());
        assert!(place(r#", "transform": {"rotation": 180}"#, crop).is_ok());
        assert!(place(r#", "transform": {"rotation": 12}"#, crop).is_ok());
        let soft = place("", r#", "crop": {"left": 0.1, "softness": 0.1}"#).unwrap();
        assert_eq!(soft.feather, [18.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn an_untouched_layer_maps_pixels_to_themselves() {
        let p = place("", "").unwrap();
        assert_eq!(p.to_layer, [1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        assert_eq!(p.media, [0.0, 0.0, 320.0, 180.0]);
        assert_eq!(p.viewport, [0.0, 0.0, 320.0, 180.0]);
        assert_eq!((p.opacity, p.blend_mode), (1.0, 0));
    }

    #[test]
    fn xform6_lottie1_subcomp_and_lottie_under_half_size_clamp_mip_to_zero() {
        let p = Project::parse(
            r##"{"schemaVersion": "2.1", "metadata": {"width": 640, "height": 360, "fps": 30},
              "timeline": {"tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}],
                "items": [
                  {"id": "comp", "trackId": "t", "from": 0, "durationInFrames": 30, "type": "composition",
                   "compositionId": "S", "compositionWidth": 640, "compositionHeight": 360,
                   "transform": {"width": 160, "height": 90}},
                  {"id": "lot", "trackId": "t", "from": 0, "durationInFrames": 30, "type": "lottie",
                   "mediaId": "l1", "sourceWidth": 512, "sourceHeight": 512, "totalFrames": 30, "frameRate": 30,
                   "transform": {"width": 128, "height": 128}}
                ],
                "transitions": [], "keyframes": [],
                "compositions": [{"id": "S", "fps": 30, "width": 640, "height": 360, "durationInFrames": 30,
                  "tracks": [{"id": "st", "kind": "video", "order": 0, "items": []}], "items": [],
                  "transitions": [], "keyframes": []}]}}"##,
        )
        .unwrap();
        let scene = Scene::root(&p);
        let comp = p.timeline.layer("comp").unwrap();
        let comp_placed = layer_placement(&scene, comp, (640, 360), 0)
            .expect("sub-comp under half size must not error")
            .expect("sub-comp placed");
        assert_eq!(comp_placed.mip_level, 0);

        let lot = p.timeline.layer("lot").unwrap();
        let lot_placed = layer_placement(&scene, lot, (512, 512), 0)
            .expect("lottie under half size must not error")
            .expect("lottie placed");
        assert_eq!(lot_placed.mip_level, 0);
    }

    struct FixedMeasurer;
    impl Measurer for FixedMeasurer {
        fn measure(&self, font: &crate::text::Font, text: &str, letter_spacing: f64) -> f64 {
            let count = text.chars().count() as f64;
            count * font.size * 0.6 + (count - 1.0).max(0.0) * letter_spacing
        }
        fn metrics(&self, font: &crate::text::Font) -> (f64, f64) {
            (font.size * 0.8, font.size * 0.2)
        }
    }

    #[test]
    fn text1_text3_group_opacity_full_canvas_viewport_and_fitted_pivot() {
        let p = Project::parse(
            r##"{"schemaVersion": "2.1", "metadata": {"width": 320, "height": 180, "fps": 30},
              "timeline": {"tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}],
                "items": [
                  {"id": "txt", "trackId": "t", "from": 0, "durationInFrames": 30, "type": "text",
                   "text": "One two three four five six seven eight nine ten",
                   "fontFamily": "Inter", "fontSize": 24, "color": "#ffffff",
                   "transform": {"x": 10, "y": -5, "width": 100, "height": 30, "rotation": 45, "opacity": 0.5}},
                  {"id": "slide", "trackId": "t", "from": 0, "durationInFrames": 30, "type": "text",
                   "text": "Hi", "fontFamily": "Inter", "fontSize": 24, "color": "#ffffff",
                   "textMotion": {"in": {"presetId": "slide-mask", "durationFrames": 12, "staggerFrames": 0, "intensity": 1, "order": "forward", "easing": "linear", "seed": 0}},
                   "transform": {"x": 0, "y": 0, "width": 100, "height": 40, "rotation": 0, "opacity": 0.5}},
                  {"id": "shp", "trackId": "t", "from": 0, "durationInFrames": 30, "type": "shape",
                   "shapeType": "rectangle", "isMask": false, "fillEnabled": true, "fillColor": "#ff0000",
                   "strokeEnabled": true, "strokeColor": "#00ff00", "strokeWidth": 6,
                   "transform": {"x": 0, "y": 0, "width": 100, "height": 60, "opacity": 0.5}}
                ]}}"##,
        )
        .unwrap();
        let scene = Scene::root(&p);
        let txt_layer = p.timeline.layer("txt").unwrap();
        let Content::Text(txt_style) = &txt_layer.content else {
            panic!("text");
        };
        let tf = text_frame(&scene, txt_layer, txt_style, 0, &FixedMeasurer)
            .unwrap()
            .unwrap();
        assert_eq!(
            tf.opacity, 1.0,
            "TextFrame.opacity must be 1.0 for group opacity"
        );
        assert!(
            (tf.placement.opacity - 0.5).abs() < 1e-6,
            "placement.opacity must carry layer opacity 0.5, got {}",
            tf.placement.opacity
        );
        assert_eq!(
            tf.placement.viewport,
            [0.0, 0.0, 320.0, 180.0],
            "non-SlideMask text must not clip viewport to text box"
        );
        assert_eq!(
            tf.placement.masks.count, 0,
            "non-SlideMask rotated text must not inject a clip mask quad"
        );
        assert!(
            tf.box_size.1 > 60.0,
            "wrapped text should expand fitted_height"
        );
        let turn = tf.turn.expect("rotated text has turn");
        assert!(
            (turn.cy - (90.0 - 5.0)).abs() < 1e-6,
            "default anchor cy must stay centered on expanded fitted_height: got {}, expected 85.0",
            turn.cy
        );

        let slide_layer = p.timeline.layer("slide").unwrap();
        let Content::Text(slide_style) = &slide_layer.content else {
            panic!("slide text");
        };
        let sf = text_frame(&scene, slide_layer, slide_style, 2, &FixedMeasurer)
            .unwrap()
            .unwrap();
        assert_ne!(
            sf.placement.viewport,
            [0.0, 0.0, 320.0, 180.0],
            "active SlideMask must clip viewport instead of full canvas"
        );
        assert!(
            (sf.placement.viewport[0] - sf.origin.0 as f32).abs() < 1e-3
                && (sf.placement.viewport[1] - sf.origin.1 as f32).abs() < 1e-3
                && (sf.placement.viewport[2] - sf.box_size.0 as f32).abs() < 1e-3
                && (sf.placement.viewport[3] - sf.box_size.1 as f32).abs() < 1e-3,
            "active SlideMask must clip viewport to text box, got {:?} vs origin {:?} size {:?}",
            sf.placement.viewport,
            sf.origin,
            sf.box_size
        );

        let shp_layer = p.timeline.layer("shp").unwrap();
        let Content::Shape(shp_style) = &shp_layer.content else {
            panic!("shape");
        };
        let (sp, paint) = shape_frame(&scene, shp_layer, shp_style, 0)
            .unwrap()
            .unwrap();
        assert!(
            (sp.opacity - 0.5).abs() < 1e-6,
            "shape placement.opacity must carry layer opacity 0.5, got {}",
            sp.opacity
        );
        for d in &paint.draws {
            assert!(
                (d.color[3] - 1.0).abs() < 1e-6,
                "shape paint draw alpha must be 1.0 for group opacity, got {}",
                d.color[3]
            );
        }
    }

    #[test]
    fn xform3_masks_and_shapes_respect_anchor_flip_and_zero_size_mask_guard() {
        let p = Project::parse(
            r##"{"schemaVersion": "2.1", "metadata": {"width": 320, "height": 180, "fps": 30},
              "timeline": {"tracks": [
                  {"id": "m", "kind": "video", "order": 0, "items": []},
                  {"id": "v", "kind": "video", "order": 1, "items": []}
                ],
                "items": [
                  {"id": "mask_flip", "trackId": "m", "from": 0, "durationInFrames": 10, "type": "shape",
                   "isMask": true, "shapeType": "triangle", "direction": "right",
                   "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "flipHorizontal": true}},
                  {"id": "mask_zero_inv", "trackId": "m", "from": 10, "durationInFrames": 10, "type": "shape",
                   "isMask": true, "shapeType": "ellipse", "maskInvert": true,
                   "transform": {"x": 0, "y": 0, "width": 0, "height": 100}},
                  {"id": "shp_flip", "trackId": "v", "from": 0, "durationInFrames": 20, "type": "shape",
                   "isMask": false, "shapeType": "triangle", "direction": "right",
                   "fillEnabled": true, "fillColor": "#ffffff",
                   "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "flipHorizontal": true}}
                ]}}"##,
        )
        .unwrap();
        let scene = Scene::root(&p);
        let shp = p.timeline.layer("shp_flip").unwrap();

        // Check mask_flip: triangle pointing right, flipped horizontally -> apex must be on the left (min_x)
        let ms = mask_set(&scene, shp, 0).unwrap();
        assert_eq!(ms.count, 1);
        let segs = &ms.segments;
        let min_x = segs.iter().map(|s| s[0]).fold(f32::MAX, f32::min);
        let max_x = segs.iter().map(|s| s[0]).fold(f32::MIN, f32::max);
        let left_vertices = segs.iter().filter(|s| (s[0] - min_x).abs() < 1e-2).count();
        let right_vertices = segs.iter().filter(|s| (s[0] - max_x).abs() < 1e-2).count();
        assert!(
            left_vertices == 1 && right_vertices == 2,
            "horizontally flipped right-pointing triangle mask must have 1 apex on left and 2 base vertices on right, got left={left_vertices} right={right_vertices}"
        );

        // Check zero-size inverted mask at frame 10
        let ms0 = mask_set(&scene, shp, 10).unwrap();
        assert_eq!(ms0.count, 1);
        assert_eq!(ms0.segments.len(), 0, "zero-size mask must emit 0 segments");
        assert!(
            ms0.masks[0].invert,
            "inverted zero-size mask keeps invert=true"
        );
        assert_eq!(
            ms0.masks[0].coverage,
            MaskCoverage::FillRect,
            "inverted zero-size mask must use FillRect so 1 - rect_cover([0;4]) = 1.0 full-canvas"
        );

        // Check shp_flip: shape triangle pointing right, flipped horizontally -> apex on left
        let Content::Shape(style) = &shp.content else {
            panic!("shape");
        };
        let (_, paint) = shape_frame(&scene, shp, style, 0).unwrap().unwrap();
        let editor_types::text::TextShape::Fill(verbs) = &paint.draws[0].shape else {
            panic!("fill");
        };
        let xs: Vec<f32> = verbs
            .iter()
            .filter_map(|v| match *v {
                editor_types::text::PathVerb::Move(p) | editor_types::text::PathVerb::Line(p) => {
                    Some(p[0])
                }
                _ => None,
            })
            .collect();
        let smin = xs.iter().copied().fold(f32::MAX, f32::min);
        let smax = xs.iter().copied().fold(f32::MIN, f32::max);
        let sleft = xs.iter().filter(|&&x| (x - smin).abs() < 1e-2).count();
        let sright = xs.iter().filter(|&&x| (x - smax).abs() < 1e-2).count();
        assert!(
            sleft == 1 && sright == 2,
            "horizontally flipped right-pointing triangle shape must have 1 apex on left and 2 base vertices on right, got left={sleft} right={sright}"
        );
    }

    #[test]
    fn xform2_parent_non_uniform_scale_preserves_child_2d_shear_in_compose() {
        let p = Project::parse(
            r##"{"schemaVersion": "2.1", "metadata": {"width": 320, "height": 180, "fps": 30},
              "timeline": {"tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}],
                "items": [
                  {"id": "parent", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "controller",
                   "controllerKind": "null",
                   "transform": {"x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0}},
                  {"id": "child", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image",
                   "mediaId": "m", "sourceWidth": 100, "sourceHeight": 100,
                   "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 45},
                   "transformParent": {
                     "parentItemId": "parent",
                     "parentReference": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0},
                     "childLocalReference": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 45},
                     "childWorldReference": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 45}
                   }}
                ]}}"##,
        )
        .unwrap();
        let scene = Scene::root(&p);
        let child = p.timeline.layer("child").unwrap();
        let placed = layer_placement(&scene, child, (100, 100), 0)
            .unwrap()
            .unwrap();
        // Invert to_layer ([a, c, e, b, d, f]) back to forward canvas matrix
        let inv = Affine {
            a: f64::from(placed.to_layer[0]),
            c: f64::from(placed.to_layer[1]),
            e: f64::from(placed.to_layer[2]),
            b: f64::from(placed.to_layer[3]),
            d: f64::from(placed.to_layer[4]),
            f: f64::from(placed.to_layer[5]),
        };
        let fwd = inv.inverse().unwrap();
        // Non-uniform parent scale (2, 1) applied to 45-degree rotated child produces non-orthogonal columns!
        let dot = fwd.a * fwd.c + fwd.b * fwd.d;
        assert!(
            dot.abs() > 0.1,
            "sheared child forward matrix columns must be non-orthogonal, got dot={dot} (fwd={fwd:?})"
        );
    }

    #[test]
    fn xform7_corner_pin_uses_media_rect_animated_crop_preview_scale_and_composed_turn() {
        let p = Project::parse(
            r##"{"schemaVersion": "2.1", "metadata": {"width": 320, "height": 180, "fps": 30},
              "timeline": {"tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}],
                "items": [
                  {"id": "letterbox", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image",
                   "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180,
                   "transform": {"x": 0, "y": 0, "width": 160, "height": 160, "rotation": 90},
                   "cornerPin": {"topLeft": [20, 10], "topRight": [0, 0], "bottomRight": [0, 0], "bottomLeft": [0, 0]}},
                  {"id": "animcrop", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image",
                   "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180,
                   "transform": {"x": 0, "y": 0, "width": 320, "height": 180},
                   "cornerPin": {"topLeft": [10, 0], "topRight": [0, 0], "bottomRight": [0, 0], "bottomLeft": [0, 0]}}
                ],
                "keyframes": [
                  {"itemId": "animcrop", "lanes": [
                    {"property": "cropLeft", "keyframes": [{"id": "k0", "frame": 0, "value": 64, "easing": "linear"}]}
                  ]}
                ]}}"##,
        )
        .unwrap();
        let full = Scene::root(&p);
        let half = Scene::root_at(&p, (160, 90));
        let lb = p.timeline.layer("letterbox").unwrap();

        // 1. Target rect must be contained media_rect (160x90) instead of outer letterbox (160x160)
        let pin_full = pin_layer(&full, lb, Some((320, 180)), None, 0)
            .unwrap()
            .unwrap();
        assert_eq!(
            pin_full.mesh.size,
            [160.0, 90.0],
            "corner pin must target contained mediaRect 160x90, not outer 160x160 box"
        );
        assert!(
            !pin_full.needs_pre_bake,
            "uncropped unrounded letterboxed image with mediaRect pin can warp directly"
        );
        // 4. Turn must be composed into homography so placement.to_layer is identity
        assert_eq!(
            pin_full.placement.to_layer,
            [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            "Turn must be composed into pin homography so placement.to_layer is identity"
        );

        // 3. Unreferenced corner pin offsets must scale by scene.scale() at 1/2-res preview
        let pin_half = pin_layer(&half, lb, Some((320, 180)), None, 0)
            .unwrap()
            .unwrap();
        for k in 0..4 {
            assert!(
                (pin_half.mesh.quad[k][0] - pin_full.mesh.quad[k][0] * 0.5).abs() < 1e-3
                    && (pin_half.mesh.quad[k][1] - pin_full.mesh.quad[k][1] * 0.5).abs() < 1e-3,
                "half-res pinned quad corner {k} ({:?}) must be exactly 0.5x full-res ({:?})",
                pin_half.mesh.quad[k],
                pin_full.mesh.quad[k]
            );
        }

        // 2. Animated crop with no static layer.crop must trigger needs_pre_bake
        let ac = p.timeline.layer("animcrop").unwrap();
        let pin_ac = pin_layer(&full, ac, Some((320, 180)), None, 0)
            .unwrap()
            .unwrap();
        assert!(
            pin_ac.needs_pre_bake,
            "animated crop must set needs_pre_bake=true on pinned layer"
        );
    }

    #[test]
    fn video_and_composition_fades_scale_opacity_and_pin_layers() {
        let p = Project::parse(
            r##"{"schemaVersion": "2.1", "metadata": {"width": 320, "height": 180, "fps": 10},
              "timeline": {"tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}],
                "items": [
                  {"id": "v", "trackId": "t", "from": 10, "durationInFrames": 20, "type": "video",
                   "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180,
                   "fadeIn": 1.0, "fadeOut": 1.0,
                   "transform": {"x": 0, "y": 0, "width": 320, "height": 180, "opacity": 0.8}},
                  {"id": "c", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "composition",
                   "compositionId": "sub", "compositionWidth": 320, "compositionHeight": 180,
                   "fadeIn": 0.4, "fadeOut": 0.4,
                   "transform": {"x": 0, "y": 0, "width": 320, "height": 180}},
                  {"id": "p", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "video",
                   "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180,
                   "fadeIn": 0.5,
                   "transform": {"x": 0, "y": 0, "width": 320, "height": 180},
                   "cornerPin": {"topLeft": [10, 0], "topRight": [0, 0], "bottomRight": [0, 0], "bottomLeft": [0, 0]}}
                ]},
              "compositions": [{"id": "sub", "width": 320, "height": 180, "fps": 10, "durationInFrames": 10,
                "tracks": [{"id": "st", "kind": "video", "order": 0, "items": []}],
                "items": [{"id": "si", "trackId": "st", "from": 0, "durationInFrames": 10, "type": "image", "mediaId": "m"}]}]
              }"##,
        )
        .unwrap();
        let scene = Scene::root(&p);
        let video = p.timeline.layer("v").unwrap();
        let at_start = layer_placement(&scene, video, (320, 180), 10)
            .unwrap()
            .unwrap();
        let at_mid = layer_placement(&scene, video, (320, 180), 15)
            .unwrap()
            .unwrap();
        let at_peak = layer_placement(&scene, video, (320, 180), 20)
            .unwrap()
            .unwrap();
        let at_fade_out = layer_placement(&scene, video, (320, 180), 25)
            .unwrap()
            .unwrap();
        let at_end = layer_placement(&scene, video, (320, 180), 30)
            .unwrap()
            .unwrap();
        assert!((at_start.opacity - 0.0).abs() < 1e-6);
        assert!((at_mid.opacity - 0.4).abs() < 1e-6);
        assert!((at_peak.opacity - 0.8).abs() < 1e-6);
        assert!((at_fade_out.opacity - 0.4).abs() < 1e-6);
        assert!((at_end.opacity - 0.0).abs() < 1e-6);

        let comp = p.timeline.layer("c").unwrap();
        assert!(
            (layer_placement(&scene, comp, (320, 180), 2)
                .unwrap()
                .unwrap()
                .opacity
                - 0.5)
                .abs()
                < 1e-6
        );
        assert!(
            (layer_placement(&scene, comp, (320, 180), 8)
                .unwrap()
                .unwrap()
                .opacity
                - 0.5)
                .abs()
                < 1e-6
        );

        let pinned = p.timeline.layer("p").unwrap();
        assert!(
            pin_layer(&scene, pinned, Some((320, 180)), None, 0)
                .unwrap()
                .is_none()
        );
        let pinned_half = pin_layer(&scene, pinned, Some((320, 180)), None, 2)
            .unwrap()
            .unwrap();
        assert!((pinned_half.placement.opacity - 0.4).abs() < 1e-6);
    }
}
