//! A project's layer turned into what the compositor draws (`editor_types::compose::LayerPlacement`), or refused when
//! it needs what v2 does not draw yet: the transform resolved and the media placed by 0.1.11's arithmetic
//! (`crate::transforms`), the inverse matrix the compositor maps canvas pixels with, and the antialiasing decision
//! Chrome makes, read from 0.1.11 by a probe (`v2/gates/c1-layer/README.md`).

use std::borrow::Cow;

use crate::graph;
use crate::keyframes::{ItemKeyframes, PathVertexComponent, Property, animated_crop, interpolate};
use crate::outline::{self, ShapeBox, Tessellation};
use crate::project::{
    Composition, Content, Layer, MaskLayer, MaskShapeKind, Project, ProjectError, Timeline,
    TransitionDraw,
};
use crate::shape::{ShapeStyle, animated_shape, shape_paint};
use crate::text::{Measurer, TextLayout, TextShadow, TextStyle, fitted_height, layout};
use crate::time::timeline_to_source_frames;
use crate::transforms::{
    Affine, FitMode, Rect, ResolvedTransform, place_media, resolve_crop, resolve_transform,
};
use editor_types::compose::{
    LayerPlacement, MAX_MASKS, MaskCoverage, MaskSet, MaskShape, PinMesh, RoundedClip,
};

/// `mask` as the compositor cuts with it, at the canvas `canvas` (0.1.11's `buildPreparedMask` and `applyMasks`,
/// probed: `v2/gates/c1-layer/README.md`, "Masks" and "Mask shapes"): its outline (`crate::outline`) appended to
/// `segments`, and how its coverage is made: an axis-aligned rectangle by its exact share, any other outline by its
/// distance (D20; `editor_types::compose::MaskCoverage`).
pub fn mask_shape(
    mask: &MaskLayer,
    resolved: &ResolvedTransform,
    canvas: (f64, f64),
    tessellation: Tessellation,
    segments: &mut Vec<[f32; 4]>,
) -> MaskShape {
    mask_shape_scaled(mask, resolved, canvas, 1.0, tessellation, segments)
}

/// [`mask_shape`] drawn at a scale (`uniform`, the smaller of the scene's two: `scaleShapeItemForCanvas` scales a
/// mask's corner radius and feather by it; its transform comes already scaled).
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
    let Some(k) = keyframes.filter(|k| !k.path_vertices.is_empty()) else {
        return Cow::Borrowed(&mask.shape);
    };
    let mut vertices = base.clone();
    let mut changed = false;
    for (idx, vertex) in vertices.iter_mut().enumerate() {
        for comp in [
            PathVertexComponent::PositionX,
            PathVertexComponent::PositionY,
            PathVertexComponent::InX,
            PathVertexComponent::InY,
            PathVertexComponent::OutX,
            PathVertexComponent::OutY,
        ] {
            let lane = k.path_vertex_lane(idx, comp);
            if lane.is_empty() {
                continue;
            }
            let slot = match comp {
                PathVertexComponent::PositionX => &mut vertex.position[0],
                PathVertexComponent::PositionY => &mut vertex.position[1],
                PathVertexComponent::InX => &mut vertex.in_handle[0],
                PathVertexComponent::InY => &mut vertex.in_handle[1],
                PathVertexComponent::OutX => &mut vertex.out_handle[0],
                PathVertexComponent::OutY => &mut vertex.out_handle[1],
            };
            *slot = interpolate(lane, relative_frame, *slot);
            changed = true;
        }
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
    let path = outline::mask_path(&ShapeBox {
        shape,
        left: canvas.0 / 2.0 + resolved.x - w / 2.0,
        top: canvas.1 / 2.0 + resolved.y - h / 2.0,
        width: w,
        height: h,
        rotation: resolved.rotation,
        corner_radius: mask.corner_radius * uniform,
        aspect_locked: mask.aspect_locked,
    });
    let opacity = mask.opacity * resolved.opacity.clamp(0.0, 1.0);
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
    }
}

/// Where a timeline is drawn: the project's own (its canvas and frame rate), or a sub-composition's (the composition
/// layer's own `compositionWidth` × `compositionHeight` and the sub-composition's frame rate, as 0.1.11's
/// `renderCompositionItem` lays it out). Frames given with a scene are the scene's own.
#[derive(Clone, Copy, Debug)]
pub struct Scene<'a> {
    pub timeline: &'a Timeline,
    /// The size drawn at, in pixels.
    pub canvas: (f64, f64),
    /// The size the scene's items are authored in (0.1.11's `logicalWidth` and `logicalHeight`): the canvas's, but in a
    /// preview drawn at another size (`crate::preview`), where every item's transform is resolved in it and then scaled
    /// to the canvas (`canvas-render-scale.ts`).
    pub logical: (f64, f64),
    pub fps: f64,
}

/// What a layer's default transform fits (`getSourceDimensions`): a composition's instance size, a picture's, a video's or a
/// Lottie's recorded size (a Lottie's raster is placed as a picture of its `sourceWidth` × `sourceHeight`:
/// `renderLottieItem` draws it through `drawContainedMediaSource`, as images), nothing for a text.
fn layer_source(layer: &Layer) -> Option<(f64, f64)> {
    match layer.content {
        Content::Composition { width, height, .. } => Some((width, height)),
        Content::Text(_) | Content::Shape(_) | Content::Subtitle(_) => None,
        Content::Image { .. } | Content::Lottie { .. } | Content::Video { .. } => layer.source_size,
    }
}

/// `layer` as the transform graph reads it, from the layer given (a transition's participant: its stretched start).
fn layer_node<'s>(scene: &'s Scene, layer: &'s Layer) -> graph::Node<'s> {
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

/// The scene's items as its transform graph reads them (0.1.11's `getExpressionItem` over the composition's tracks):
/// its layers, masks and nulls.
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
}

impl<'a> Scene<'a> {
    /// The project's own timeline.
    pub fn root(project: &'a Project) -> Self {
        let size = (f64::from(project.width), f64::from(project.height));
        Scene {
            timeline: &project.timeline,
            canvas: size,
            logical: size,
            fps: project.fps,
        }
    }

    /// The project's own timeline drawn at `size` pixels (a preview, `crate::preview`), its items authored in the
    /// project's size.
    pub fn root_at(project: &'a Project, size: (u32, u32)) -> Self {
        Scene {
            canvas: (f64::from(size.0), f64::from(size.1)),
            ..Self::root(project)
        }
    }

    /// The canvas over the logical size, each way, and the smaller of the two (`getCanvasRenderScale`).
    pub fn scale(&self) -> (f64, f64, f64) {
        let x = self.canvas.0 / self.logical.0.max(1.0);
        let y = self.canvas.1 / self.logical.1.max(1.0);
        (x, y, x.min(y))
    }

    /// Whether the scene is drawn at its logical size.
    pub fn unscaled(&self) -> bool {
        self.canvas == self.logical
    }

    /// `transform` resolved in the logical size, scaled to the canvas (`scaleResolvedTransformForCanvas`).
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

    /// The sub-composition a composition `layer` of this scene plays at the scene's `frame`, and the sub-composition's
    /// own frame then (0.1.11's `resolveCompositionSourceFrame`: its start plus the layer's frames converted at its
    /// speed, from this scene's rate to its source rate); `None` when the layer plays no composition the project has, or
    /// when that frame falls outside the sub-composition (0.1.11 draws nothing, no hold).
    pub fn inside(
        &self,
        project: &'a Project,
        layer: &Layer,
        frame: i64,
    ) -> Option<(Scene<'a>, i64)> {
        let Content::Composition {
            id,
            width,
            height,
            source_start,
            speed,
            source_fps,
        } = &layer.content
        else {
            return None;
        };
        let composition: &Composition = project.compositions.get(id)?;
        let local = composition_frame(
            *source_start,
            frame - layer.from,
            *speed,
            self.fps,
            source_fps.unwrap_or(composition.fps),
        );
        if local < 0 || local >= composition.duration_in_frames {
            return None;
        }
        // drawn at the composition's size times the scene's scale, at least two pixels each way (`renderCompositionItem`)
        let (sx, sy, _) = self.scale();
        let canvas = if self.unscaled() {
            (*width, *height)
        } else {
            (
                (width * sx).round().max(2.0),
                (height * sy).round().max(2.0),
            )
        };
        Some((
            Scene {
                timeline: &composition.timeline,
                canvas,
                logical: (*width, *height),
                fps: composition.fps,
            },
            local,
        ))
    }
}

/// A composition layer's frame of its sub-composition: `start + timelineToSourceFrames(frames, speed, ...)`.
pub fn composition_frame(start: i64, frames: i64, speed: f64, fps: f64, source_fps: f64) -> i64 {
    start + timeline_to_source_frames(frames as f64, speed, fps, source_fps) as i64
}

/// The masks that cut `layer` at `frame` (those on tracks above it in its scene), refused past [`MAX_MASKS`].
pub fn mask_set(scene: &Scene, layer: &Layer, frame: i64) -> Result<MaskSet, ProjectError> {
    mask_set_tessellated(scene, layer, frame, Tessellation::Standard)
}

/// [`mask_set`] with its curves cut by `tessellation` (anything but Skia's only for a check's mutation).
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
        // its keyframes at its own frame, its links, expressions, motion behaviors and parents (`crate::graph`)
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
        let shape = resolve_mask_shape(mask, keyframes, (frame - mask.from) as f64);
        *slot = mask_shape_with_shape(
            mask,
            &shape,
            &resolved,
            canvas,
            scene.scale().2,
            tessellation,
            &mut set.segments,
        );
    }
    set.count = over.len() as u32;
    Ok(set)
}

/// The mip level of a picture of `picture` texels drawn over a media rectangle of `media` canvas pixels: the whole
/// number of halvings in its smaller ratio, as 0.1.11 draws an image the first time it meets it (probed: level 1 between
/// 0.27 and 0.45 of its size, level 2 from 0.15 to 0.25, each within one level, `editor_gpu::compositing::mip_chain`).
/// 0.1.11 keeps an image at the level of its first draw, so a later draw at another size can come from another level:
/// v2 takes the first-draw rule every time (a decision, P8 in the parity matrix).
pub fn mip_level(picture: (u32, u32), media: (f64, f64)) -> u32 {
    let ratio = (f64::from(picture.0) / media.0.abs()).min(f64::from(picture.1) / media.1.abs());
    if !ratio.is_finite() || ratio < 2.0 {
        return 0;
    }
    // a power of two exactly is the level it names (a rounding below it would take the one before)
    (ratio.log2() + 1e-9).floor() as u32
}

/// Whether the rectangle `r` (`[left, top, right, bottom]`) lies inside the box `b` with corners of radius `radius`,
/// edges included: Skia's test before it applies a clip (`SkRRect::contains`), probed (a media narrower than its
/// rounded box is drawn unclipped).
fn inside_rounded(r: [f64; 4], b: [f64; 4], radius: f64) -> bool {
    let corner_inside = |x: f64, y: f64| {
        if x < b[0] || x > b[2] || y < b[1] || y > b[3] {
            return false;
        }
        // the corners' centres; a radius of half a side meets in the middle, a rounding either side of it
        let cx = x.clamp(b[0] + radius, (b[2] - radius).max(b[0] + radius));
        let cy = y.clamp(b[1] + radius, (b[3] - radius).max(b[1] + radius));
        (x - cx).powi(2) + (y - cy).powi(2) <= radius * radius
    };
    [(r[0], r[1]), (r[2], r[1]), (r[0], r[3]), (r[2], r[3])]
        .into_iter()
        .all(|(x, y)| corner_inside(x, y))
}

/// Same as [`layer_placement`] unless `layer` is corner-pinned (then use [`pin_layer`]).
pub fn layer_placement(
    scene: &Scene,
    layer: &Layer,
    picture_size: (u32, u32),
    frame: i64,
) -> Result<Option<LayerPlacement>, ProjectError> {
    layer_placement_inner(scene, layer, picture_size, frame, false)
}

/// Unpinned, unrotated, unflipped, opaque placement with empty masks and normal blend mode for
/// baking a cropped/rounded/contained layer into canvas space before corner-pin warping.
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
        // drawn by `text_frame` / `shape_frame`, never placed as a picture of the library
        Content::Text(_) | Content::Subtitle(_) => {
            return Err(refuse("is a text, which is drawn by `text_frame`"));
        }
        Content::Shape(_) => return Err(refuse("is a shape, which is drawn by `shape_frame`")),
    };
    // its keyframes at its own frame, its links, expressions and parents (`crate::graph`)
    let mut resolved = graph::world_of(
        scene,
        &layer.id,
        layer_node(scene, layer),
        frame as f64,
        scene.fps,
    );
    if !(resolved.width > 0.0 && resolved.height > 0.0) {
        return Ok(None);
    }
    // Canvas ignores a `globalAlpha` outside 0..1 and keeps drawing opaque (probed: an opacity lane overshooting to
    // 1.31 or to -0.31 draws the layer whole)
    if !(0.0..=1.0).contains(&resolved.opacity) {
        resolved.opacity = 1.0;
    }
    if strip_transform {
        resolved.rotation = 0.0;
        resolved.opacity = 1.0;
    }
    // resolved in the logical size, drawn at the canvas's
    scene.to_canvas(&mut resolved);
    // normalized on every frame as 0.1.11's canvas path does (no `refit`, no softness alone), animated by the crop lanes
    // against the source's size (`getCropSourceDimensions`: its recorded size, or the transform's, or the canvas's)
    let dims = match composition {
        // `max(1, compositionWidth)`, `max(1, compositionHeight)`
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
        layer
            .transform
            .map_or((false, false), |t| (t.flip_horizontal, t.flip_vertical))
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
    let inv = placed
        .matrix
        .inverse()
        .ok_or_else(|| refuse("is flattened to a line"))?;
    let rect = |r: Rect| [r.x as f32, r.y as f32, r.width as f32, r.height as f32];
    let level = mip_level(
        picture_size,
        (placed.media_rect.width, placed.media_rect.height),
    );
    // a sub-composition is a canvas source, not a decoded image: how Chrome shrinks it below half is not read yet
    if composition.is_some() && level > 0 {
        return Err(refuse("is a composition drawn under half its size"));
    }
    // a Lottie's raster is a canvas too (an `OffscreenCanvas` the player draws into)
    if matches!(layer.content, Content::Lottie { .. }) && level > 0 {
        return Err(refuse("is a Lottie drawn under half its size"));
    }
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

/// Output of [`pin_layer`]: the single-quad projective warp mesh, the final layer placement
/// (carrying rotation/flips, opacity, blend mode, and masks), and whether the unpinned source
/// must be pre-baked at box orientation before warping.
#[derive(Clone, Debug, PartialEq)]
pub struct PinnedLayer {
    pub mesh: PinMesh,
    pub placement: LayerPlacement,
    pub needs_pre_bake: bool,
}

/// Resolve corner-pin mesh and final [`LayerPlacement`] for any visual layer (image, video,
/// composition, lottie, text, subtitle, shape) at `scene.canvas` resolution, supporting crop,
/// rounded corners, masks, effects, and blend modes.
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
    let mut resolved = graph::world_of(
        scene,
        &layer.id,
        layer_node(scene, layer),
        frame as f64,
        scene.fps,
    );
    scene.to_canvas(&mut resolved);
    let (bw, bh) = box_override.unwrap_or((resolved.width, resolved.height));
    if !(bw > 0.0 && bh > 0.0) {
        return Ok(None);
    }
    if !(0.0..=1.0).contains(&resolved.opacity) {
        resolved.opacity = 1.0;
    }
    if resolved.opacity == 0.0 {
        return Ok(None);
    }
    let canvas = scene.canvas;
    let left = canvas.0 / 2.0 + resolved.x - bw / 2.0;
    let top = canvas.1 / 2.0 + resolved.y - bh / 2.0;
    let direct_media = if let Some((pw, ph)) = picture_size {
        let has_crop = layer
            .crop
            .as_ref()
            .is_some_and(|c| resolve_crop(Some(c)) != resolve_crop(None));
        let is_comp = matches!(layer.content, Content::Composition { .. });
        let same_aspect =
            is_comp || (f64::from(pw) * bh - f64::from(ph) * bw).abs() <= 1e-3 * bw.max(bh);
        !has_crop && resolved.corner_radius <= 0.0 && same_aspect
    } else {
        false
    };
    let mut mesh =
        crate::pin::mesh(bw, bh, &pin.for_size(bw, bh), (left, top)).map_err(|e| refuse(&e))?;
    if let Some((pw, ph)) = picture_size.filter(|_| direct_media) {
        mesh.src_rect = [0.0, 0.0, pw as f32, ph as f32];
    } else {
        mesh.src_rect = [left as f32, top as f32, bw as f32, bh as f32];
    }
    let (flip_h, flip_v) = layer
        .transform
        .map_or((false, false), |t| (t.flip_horizontal, t.flip_vertical));
    let turn = Turn {
        cx: left + resolved.anchor_x,
        cy: top + resolved.anchor_y,
        degrees: resolved.rotation,
        flip_h,
        flip_v,
    };
    let [a, b, c, d, e, f] = turn.matrix();
    let forward = Affine { a, b, c, d, e, f };
    let inv = forward
        .inverse()
        .ok_or_else(|| refuse("and flattened to a line"))?;
    let (cw, ch) = (canvas.0 as f32, canvas.1 as f32);
    Ok(Some(PinnedLayer {
        mesh,
        placement: LayerPlacement {
            to_layer: [
                inv.a as f32,
                inv.c as f32,
                inv.e as f32,
                inv.b as f32,
                inv.d as f32,
                inv.f as f32,
            ],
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

/// Where a transition's result is laid (`frame-compositing.ts`: a task of its own, drawn source-over at opacity 1, blend
/// normal): the canvas-sized picture unmoved, cut by the masks over the transition's track
/// (`applyTrackScopedMasks` over the whole result; its participants are drawn without them).
pub fn transition_placement(
    scene: &Scene,
    draw: &TransitionDraw,
    frame: i64,
) -> Result<LayerPlacement, ProjectError> {
    // the masks of a layer on the transition's own track
    let mut on_track = draw.left.clone();
    on_track.track_id.clone_from(&draw.transition.track_id);
    canvas_placement(scene, &on_track, frame)
}

/// A canvas-sized picture laid unmoved at opacity 1, blend normal, cut by the masks over `layer`'s track: a transition's
/// result, or a layer's canvas after its effects (0.1.11's 2D compositing applies a task's track masks to whatever the
/// task drew, `applyTrackScopedMasks`).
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

/// A text layer at one frame, as 0.1.11's export draws it (`renderItem`, then `renderTextItem` outside preview): its
/// transform animated by its keyframes, its box grown to fit the wrapped text (`expandTextTransformToFitContent`, the
/// centre kept), the block laid out in that box (`crate::text::layout`), every element drawn at the layer's opacity, the
/// whole cut by the box (the export's `ctx.rect` clip, hard) and the masks.
#[derive(Clone, Debug, PartialEq)]
pub struct TextFrame {
    /// The block laid out in its box, in the box's own coordinates.
    pub layout: TextLayout,
    /// The box's top-left corner on the canvas (`canvas / 2 + x - width / 2`, likewise for y).
    pub origin: (f64, f64),
    /// The layer's opacity, rounded to a byte as Chrome rounds `globalAlpha`: each element (background, then each line)
    /// is drawn at it, so where they overlap the background shows through (probed), and the text's picture is drawn with
    /// it already applied.
    pub opacity: f64,
    /// Where the text's picture, the size of the canvas with the glyphs already at their places on it, is laid: unmoved,
    /// at opacity 1, clipped by the box (its viewport), cut by the masks above it; a turned box cut by its outline as one
    /// more mask.
    pub placement: LayerPlacement,
    /// A turned or flipped text's turn (`applyItemTransformToContext`: about the box's anchor, rotated, then flipped);
    /// `None` upright. 0.1.11 draws such a text straight onto its canvas under that matrix (no picture turned after).
    pub turn: Option<Turn>,
    /// Box dimensions `(width, height)` in canvas pixels (used by `textMotion` e.g. `slide-mask`).
    pub box_size: (f64, f64),
    /// Clip-relative frame (`frame - layer.from`), duration and project fps (used by `textMotion`).
    pub relative_frame: f64,
    pub duration_in_frames: f64,
    pub fps: f64,
}

/// A text's turn and flips about its anchor, as 0.1.11 sets them on its canvas: `translate(cx, cy)`, `rotate`,
/// `scale(±1, ±1)`, `translate(-cx, -cy)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub cx: f64,
    pub cy: f64,
    pub degrees: f64,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Turn {
    /// The matrix from the box's own canvas coordinates to the canvas, `[a, b, c, d, e, f]` for
    /// `(a x + c y + e, b x + d y + f)`.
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

/// `style` at `frame` (relative to the item's start) under the item's keyframes, as 0.1.11's `resolveAnimatedTextItem`
/// resolves it before laying a text out: each of the nine text lanes with a keyframe overrides its property (the font
/// size at least 1, the line height 0.1, the padding, the background's radius, the shadow's blur and the stroke's width
/// 0; the shadow's offsets unlimited), the font size reaching only the spans without their own; the shadow rebuilt from
/// its offsets and blur (gone when all three are 0, made in black by an animation onto a text without one), the stroke
/// gone at a width of 0 or under (made in `#111827` by an animation onto a text without one). A `textStyleScale` lane
/// does nothing without a style preset; with one it rebuilds the preset's style at that scale, refused by name.
pub fn animated_text(
    style: &TextStyle,
    keyframes: Option<&ItemKeyframes>,
    frame: f64,
) -> Result<TextStyle, String> {
    let Some(k) = keyframes else {
        return Ok(style.clone());
    };
    let lane = |p: Property| k.lane(p);
    let value = |p: Property, base: f64, minimum: f64| {
        let keyframes = lane(p);
        (!keyframes.is_empty())
            .then(|| crate::keyframes::interpolate(keyframes, frame, base).max(minimum))
    };
    if style.preset && !lane(Property::TextStyleScale).is_empty() {
        return Err("animates its style preset's scale, which v2 does not draw yet".into());
    }
    let mut out = style.clone();
    if let Some(size) = value(Property::FontSize, style.font_size, 1.0) {
        out.font_size = size;
        for span in &mut out.spans {
            if !span.own_size {
                span.font.size = size;
            }
        }
    }
    if let Some(v) = value(Property::LineHeight, style.line_height, 0.1) {
        out.line_height = v;
    }
    if let Some(v) = value(Property::TextPadding, style.padding, 0.0) {
        out.padding = v;
    }
    if let Some(v) = value(Property::BackgroundRadius, style.background_radius, 0.0) {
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
            Property::TextShadowOffsetX,
            base.offset_x,
            f64::NEG_INFINITY,
        ),
        value(
            Property::TextShadowOffsetY,
            base.offset_y,
            f64::NEG_INFINITY,
        ),
        value(Property::TextShadowBlur, base.blur, 0.0),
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
        Property::StrokeWidth,
        style.stroke.map_or(0.0, |s| s.0),
        0.0,
    ) {
        let colour = style.stroke.map_or([0x11, 0x18, 0x27], |s| s.1);
        out.stroke = (width > 0.0).then_some((width, colour));
    }
    Ok(out)
}

/// `layer` (a text, of `style`) at `frame` of `scene`, measured by `m`.
pub fn text_frame(
    scene: &Scene,
    layer: &Layer,
    style: &TextStyle,
    frame: i64,
    m: &dyn Measurer,
) -> Result<Option<TextFrame>, ProjectError> {
    text_frame_inner(scene, layer, style, frame, m, false)
}

/// Unrotated, unflipped, opaque text frame with empty masks and normal blend mode for baking
/// before corner-pin warping.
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
    // its keyframes at its own frame, motion layers/modifiers, links, expressions, and parent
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
    // a box of no width clips everything away, a negative one is a rectangle drawn leftward: neither is read yet
    if resolved.width.is_nan() || resolved.width <= 0.0 {
        return Err(refuse("has a box of no width"));
    }
    // Canvas ignores a `globalAlpha` outside 0..1 (as for every layer)
    let mut opacity = if (0.0..=1.0).contains(&resolved.opacity) {
        resolved.opacity
    } else {
        1.0
    };
    if opacity == 0.0 {
        return Ok(None);
    }
    let width = resolved.width;
    let height = fitted_height(style, width, resolved.height, m);
    if height.is_nan() || height <= 0.0 {
        return Err(refuse("has a box of no height"));
    }
    let left = canvas.0 / 2.0 + resolved.x - width / 2.0;
    let top = canvas.1 / 2.0 + resolved.y - height / 2.0;
    let (flip_h, flip_v) = if strip_transform {
        opacity = 1.0;
        resolved.rotation = 0.0;
        (false, false)
    } else {
        layer
            .transform
            .map_or((false, false), |t| (t.flip_horizontal, t.flip_vertical))
    };
    let turn = (resolved.rotation != 0.0 || flip_h || flip_v).then_some(Turn {
        cx: left + resolved.anchor_x,
        cy: top + resolved.anchor_y,
        degrees: resolved.rotation,
        flip_h,
        flip_v,
    });
    let matrix = turn.map(|t| {
        let [a, b, c, d, e, f] = t.matrix();
        Affine { a, b, c, d, e, f }
    });
    let snap = |v: f64| ((v * 1e9).round() / 1e9) as f32;
    let (w, h) = (canvas.0 as f32, canvas.1 as f32);
    let mut masks = if strip_transform {
        MaskSet::default()
    } else {
        mask_set(scene, layer, frame)?
    };
    let corners = [
        (left, top),
        (left + width, top),
        (left + width, top + height),
        (left, top + height),
    ]
    .map(|(x, y)| matrix.map_or((x, y), |t| t.apply(x, y)));
    let axis_aligned =
        matrix.is_none_or(|t| (t.b == 0.0 && t.c == 0.0) || (t.a == 0.0 && t.d == 0.0));
    let clip = if axis_aligned {
        let xs = corners.map(|c| c.0);
        let ys = corners.map(|c| c.1);
        [
            snap(xs.iter().copied().fold(f64::MAX, f64::min)),
            snap(ys.iter().copied().fold(f64::MAX, f64::min)),
            snap(xs.iter().copied().fold(f64::MIN, f64::max)),
            snap(ys.iter().copied().fold(f64::MIN, f64::max)),
        ]
    } else {
        // the turned box clips by its outline, as one more mask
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
        };
        masks.count += 1;
        [0.0, 0.0, w, h]
    };
    Ok(Some(TextFrame {
        layout: layout(style, width, height, m),
        origin: (left, top),
        opacity,
        placement: LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, w, h],
            // the box clips the text (the layer's space is the canvas's): its viewport
            viewport: [clip[0], clip[1], clip[2] - clip[0], clip[3] - clip[1]],
            opacity: 1.0,
            blend_mode: if strip_transform { 0 } else { layer.blend_mode },
            rounded: None,
            mip_level: 0,
            feather: [0.0; 4],
            masks,
        },
        turn,
        box_size: (width, height),
        relative_frame: (frame - layer.from) as f64,
        duration_in_frames: layer.duration_in_frames as f64,
        fps: scene.fps,
    }))
}

/// Drawn vector shape (`type: 'shape'`, `isMask: false`, M6) resolved at `frame` of `scene`.
pub fn shape_frame(
    scene: &Scene,
    layer: &Layer,
    style: &ShapeStyle,
    frame: i64,
) -> Result<Option<(LayerPlacement, editor_types::text::TextPaint)>, ProjectError> {
    shape_frame_inner(scene, layer, style, frame, false)
}

/// Unrotated, opaque shape frame with empty masks and normal blend mode for baking before
/// corner-pin warping.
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
    if opacity == 0.0 {
        return Ok(None);
    }
    if strip_transform {
        resolved.rotation = 0.0;
        opacity = 1.0;
    }
    let (_, _, uniform) = scene.scale();
    let animated = animated_shape(
        style,
        scene.timeline.keyframes(&layer.id),
        (frame - layer.from) as f64,
    );
    let paint = shape_paint(&animated, &resolved, scene.canvas, uniform, opacity);
    if paint.draws.is_empty() {
        return Ok(None);
    }
    let (w, h) = (scene.canvas.0 as f32, scene.canvas.1 as f32);
    let masks = if strip_transform {
        MaskSet::default()
    } else {
        mask_set(scene, layer, frame)?
    };
    let placement = LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, w, h],
        viewport: [0.0, 0.0, w, h],
        opacity: 1.0,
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
            r##"{{"schemaVersion": 15,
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
        // an item animated from x = 0 to x = 100 over its 10 frames, a child of it 20 px to its right
        let p = |live: &str| {
            Project::parse(&format!(
                r##"{{"schemaVersion": 15, "metadata": {{"width": 320, "height": 180, "fps": 24}},
                  "timeline": {{"tracks": [{{"id": "t", "kind": "video", "order": 0, "items": []}}],
                    "items": [{{"id": "a", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image", "mediaId": "m",
                      "sourceWidth": 320, "sourceHeight": 180, "transform": {{"x": 0, "y": 0, "width": 160, "height": 90}}{live}}},
                      {{"id": "b", "trackId": "t", "from": 0, "durationInFrames": 10, "type": "image", "mediaId": "m",
                      "sourceWidth": 320, "sourceHeight": 180, "transform": {{"x": 20, "y": 0, "width": 160, "height": 90}},
                      "transformParent": {{"parentItemId": "a", "parentReference": {{"x": 0, "y": 0, "width": 160, "height": 90, "rotation": 0}}, "childLocalReference": {{"x": 20, "y": 0, "width": 160, "height": 90, "rotation": 0}}, "childWorldReference": {{"x": 20, "y": 0, "width": 160, "height": 90, "rotation": 0}}}}}}],
                    "transitions": [],
                    "keyframes": [{{"itemId": "a", "properties": [{{"property": "x", "keyframes": [{{"id": "k0", "frame": 0, "value": 0, "easing": "linear"}}, {{"id": "k1", "frame": 10, "value": 100, "easing": "linear"}}]}}]}}],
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
        // held by the gizmo at x = 300: the keyframes no longer move it, at any frame, and its child follows
        let held = p(r#", "livePreview": {"transform": {"x": 300}}"#);
        for frame in [0.0, 5.0, 9.0] {
            assert_eq!(x_at(&held, "a", frame), 300.0);
        }
        assert_eq!(
            x_at(&held, "b", 5.0) - x_at(&plain, "b", 5.0),
            300.0 - 50.0,
            "the child follows the held parent"
        );
        // a value not given keeps the resolved one
        let wide = p(r#", "livePreview": {"transform": {"width": 200}}"#);
        assert_eq!(x_at(&wide, "a", 5.0), 50.0);
    }

    #[test]
    fn unlocked_aspect_ratio_stretches_media_to_fill_box() {
        let project = Project::parse(
            r##"{"schemaVersion": 15, "metadata": {"width": 1080, "height": 1920, "fps": 30},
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
        // Locked maintains 16:9 inside 500x1000 (~500x281).
        assert!(locked.media[3] < 300.0);
        // Stretched fills the full 500x1000 box.
        assert_eq!(&stretched.media[2..], &[500.0, 1000.0]);
        assert_eq!(&live_stretched.media[2..], &[500.0, 1000.0]);
    }

    #[test]
    fn a_composition_fills_its_box_and_plays_its_own_frames() {
        let p = Project::parse(
            r##"{"schemaVersion": 15, "metadata": {"width": 320, "height": 180, "fps": 24},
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
        // stretched to its box (fill), not fitted inside it
        let placed = layer_placement(&root, layer, (160, 90), 4)
            .unwrap()
            .unwrap();
        assert_eq!(placed.media, placed.viewport);
        assert_eq!(&placed.media[2..], &[200.0, 60.0]);
        // laid out at its instance size, its frames from its start, converted from 24 to 30 frames a second
        let (inner, local) = root.inside(&p, layer, 4).unwrap();
        assert_eq!((inner.canvas, inner.fps, local), ((160.0, 90.0), 30.0, 2));
        assert_eq!(root.inside(&p, layer, 8).unwrap().1, 2 + 5);
        // past the sub-composition's ten frames it draws nothing
        assert!(root.inside(&p, layer, 11).is_none());
    }

    #[test]
    fn crops_are_normalized_as_0_1_11_draws_them() {
        let t = r#", "transform": {"width": 160, "height": 90}"#;
        // `refit` never reaches 0.1.11's drawing: a refit crop places the media as a plain one
        let plain = place(t, r#", "crop": {"left": 0.2, "right": 0.1}"#).unwrap();
        let refit = place(t, r#", "crop": {"left": 0.2, "right": 0.1, "refit": true}"#).unwrap();
        assert_eq!(refit, plain);
        // a crop of softness alone is no crop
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
            // at half size exactly both levels give the same picture (level 1's texels are level 0's bilinear samples
            // at the same points); not measured in 0.1.11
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
        // the smaller ratio decides: squeezed in one axis only, no level
        assert_eq!(mip_level(pic, (100.0, 180.0)), 0);
        assert_eq!(mip_level(pic, (0.0, 0.0)), 0);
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
        // a clip under opacity 1 takes the alpha path, as an alpha mask does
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
        // the hard rectangle in canvas space: a 100x60 box centred on 320x180, its outline the four sides
        let (hard, segments) = place(m(rect(), 0.0, true, false, 1.0));
        assert_eq!(hard.rect, [110.0, 60.0, 210.0, 120.0]);
        assert_eq!((hard.outline, segments.len()), ([0, 4], 4));
        // an ellipse's quarters cut by v2's tolerance (D20), closed, its bounds the box
        let (ellipse, segments) = place(m(MaskShapeKind::Ellipse, 0.0, true, false, 1.0));
        let n = ellipse.outline[1] as usize;
        assert!(n >= 4 * 8 && n.is_multiple_of(4), "{n} chords");
        assert_eq!(segments[n - 1][2..], segments[0][..2]);
        assert_eq!(ellipse.rect, [110.0, 60.0, 210.0, 120.0]);
        // an empty path covers nothing
        let (empty, _) = place(m(MaskShapeKind::Path(Vec::new()), 0.0, true, false, 1.0));
        assert_eq!(empty.outline, [0, 0]);
    }

    #[test]
    fn rounded_corners_clip_only_what_leaves_them() {
        // a picture filling its box: the corners cut it
        let full = place(
            r#", "transform": {"width": 160, "height": 90, "cornerRadius": 12}"#,
            "",
        )
        .unwrap();
        let clip = full.rounded.expect("a clip");
        assert_eq!((clip.rect, clip.radius), ([80.0, 45.0, 160.0, 90.0], 12.0));
        // a radius over half the short side is limited to it (and half a side of 90.2 is not split by a rounding)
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
        // a picture narrower than its box, clear of the corners: no clip (320x180 in a 400x90 box is 160x90)
        let narrow = place(
            r#", "transform": {"width": 400, "height": 90, "cornerRadius": 12}"#,
            "",
        )
        .unwrap();
        assert_eq!(narrow.rounded, None);
        // crop + rounded corners now combine cleanly on the visible cropped viewport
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
        // a crop is drawn unrotated, under a quarter turn and under rotation (its edges then antialiased)
        let crop = r#", "crop": {"left": 0.1}"#;
        assert!(place("", crop).is_ok());
        assert!(place(r#", "transform": {"rotation": 180}"#, crop).is_ok());
        assert!(place(r#", "transform": {"rotation": 12}"#, crop).is_ok());
        // soft crop edges are drawn, their widths passed on (softness 0.1 of the media's shorter side, 180)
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
}
