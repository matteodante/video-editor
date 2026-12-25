mod box_crop;
mod placement;
mod properties;
mod text_shape;

#[cfg(test)]
mod tests;

pub use placement::{
    PinnedLayer, canvas_placement, layer_corner_radius, layer_opacity, layer_placement, mask_set,
    mask_set_tessellated, mask_shape, mask_shape_scaled, mip_level, needs_effect_pass, pin_layer,
    pre_pin_layer_placement, transition_placement,
};
pub(crate) use properties::rgb;
pub use properties::{
    express_effects, is_shape_property, is_text_property, set_shape_property, set_text_property,
    shape_property, static_property, text_property,
};
pub use text_shape::{
    TextFrame, Turn, animated_text, pre_pin_shape_frame, pre_pin_text_frame, shape_frame,
    shape_frame_with_modifiers, text_frame, text_rect, text_style_at,
};

use crate::graph;
use crate::project::{Composition, Content, Layer, Project, Timeline};
use crate::text::Measurer;
use crate::time::timeline_to_source_frames;
use crate::transforms::{Affine, ResolvedTransform, TransformProperties, resolve_transform};

/// Supplies local-space AABB bounds `(min, max)` for a loaded glTF model by `media_id`.
/// Implemented by `editor-engine` so `editor-core` stays free of file I/O.
pub trait ModelBoundsLookup: Send + Sync {
    fn model_bounds(&self, media_id: &str) -> Option<([f32; 3], [f32; 3])>;
}

/// Optional engine lookups passed into `Scene`, `Session` commands, and 3D layout queries.
#[derive(Clone, Copy, Default)]
pub struct SceneLookups<'a> {
    pub measurer: Option<&'a dyn Measurer>,
    pub model_bounds: Option<&'a dyn ModelBoundsLookup>,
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
    pub model_bounds: Option<&'a dyn ModelBoundsLookup>,
    /// When set, `layer_placement`, `pin_layer`, `text_frame`, `shape_frame`, `layer_opacity`,
    /// and `precomp::magnification` use this neutral transform for the named layer instead of
    /// re-evaluating its timeline keyframes, links, expressions, parenting, motion, live preview,
    /// and clip fades. Used while rasterising a 3D layer into its own local picture so the 3D pass
    /// applies the layer's spatial transform and opacity once.
    pub neutral_layer: Option<(&'a str, ResolvedTransform)>,
    /// Fractional sub-frame offset added to integer frame queries during 3D motion-blur
    /// accumulation (`0.0` outside sub-frame sampling).
    pub subframe_offset: f64,
    /// True when an enclosing composition is already executing a multi-sample 3D motion-blur loop
    /// so nested 3D compositions evaluate at the parent's exact sub-frame time without multiplying
    /// sample counts (`N * M`).
    pub parent_sampling_motion_blur: bool,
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

pub(crate) fn composition_dims(project: &Project, id: &str, fallback: (f64, f64)) -> (f64, f64) {
    project.compositions.get(id).map_or(fallback, |c| {
        if c.width.is_finite() && c.width > 0.0 && c.height.is_finite() && c.height > 0.0 {
            (c.width, c.height)
        } else {
            fallback
        }
    })
}

fn layer_source(project: &Project, layer: &Layer) -> Option<(f64, f64)> {
    match &layer.content {
        Content::Composition {
            id, width, height, ..
        } => Some(composition_dims(project, id, (*width, *height))),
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
        base: resolve_transform(
            layer.transform.as_ref(),
            scene.logical,
            layer_source(scene.project, layer),
        ),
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
        let camera_transform;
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
            } else if let Some(c) = t.controller(id) {
                if !c.enabled {
                    return None;
                }
                (
                    c.from,
                    c.transform.as_ref(),
                    c.motion_layers.as_slice(),
                    c.motion_modifiers.as_slice(),
                    c.parent.as_ref(),
                    c.live.as_ref(),
                )
            } else if let Some(cam) = t.camera(id) {
                camera_transform = TransformProperties {
                    x: Some(cam.position[0]),
                    y: Some(cam.position[1]),
                    ..TransformProperties::default()
                };
                (
                    cam.from,
                    Some(&camera_transform),
                    &[][..],
                    &[][..],
                    None,
                    None,
                )
            } else {
                let light = t.lights().iter().find(|l| l.id == id)?;
                camera_transform = TransformProperties {
                    x: Some(light.position[0]),
                    y: Some(light.position[1]),
                    ..TransformProperties::default()
                };
                (
                    light.from,
                    Some(&camera_transform),
                    &[][..],
                    &[][..],
                    None,
                    None,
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
            model_bounds: None,
            neutral_layer: None,
            subframe_offset: 0.0,
            parent_sampling_motion_blur: false,
        }
    }

    /// Fractional frame time (`frame as f64 + self.subframe_offset`) used by all animation,
    /// expression, link, and nested composition evaluators.
    #[inline]
    pub fn frame_time(&self, frame: i64) -> f64 {
        frame as f64 + self.subframe_offset
    }

    /// Returns a copy of this scene evaluating continuous animations at `subframe_offset`.
    #[inline]
    pub fn with_subframe(self, subframe_offset: f64) -> Self {
        Scene {
            subframe_offset,
            ..self
        }
    }

    /// Marks whether an enclosing composition is already running a multi-sample motion-blur loop.
    #[inline]
    pub fn with_parent_sampling_motion_blur(self, parent_sampling_motion_blur: bool) -> Self {
        Scene {
            parent_sampling_motion_blur,
            ..self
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
            model_bounds: None,
            neutral_layer: None,
            subframe_offset: 0.0,
            parent_sampling_motion_blur: false,
        })
    }

    /// Returns the neutral local-space transform when this scene is rasterising `layer_id` into
    /// its own 3D layer picture (or extruded text contour space).
    pub fn neutral_transform(&self, layer_id: &str) -> Option<ResolvedTransform> {
        self.neutral_layer
            .and_then(|(id, t)| (id == layer_id).then_some(t))
    }

    /// Builds a local scene for rasterising `layer_id` into its own picture (or contour box)
    /// before 3D placement. The layer's spatial transform and opacity are held neutral at
    /// `local_size` (preserving `corner_radius`), while `timeline` stays attached so masks, crop,
    /// effects, shape/text animators, and expressions keep animating normally.
    pub fn for_3d_layer_picture(
        &self,
        layer_id: &'a str,
        local_size: (f64, f64),
        canvas: (f64, f64),
        corner_radius: f64,
    ) -> Self {
        let (w, h) = (local_size.0.max(1.0), local_size.1.max(1.0));
        Scene {
            timeline: self.timeline,
            canvas,
            logical: (w, h),
            fps: self.fps,
            project: self.project,
            comp: self.comp,
            measurer: self.measurer,
            model_bounds: self.model_bounds,
            neutral_layer: Some((
                layer_id,
                ResolvedTransform {
                    x: 0.0,
                    y: 0.0,
                    width: w,
                    height: h,
                    anchor_x: w * 0.5,
                    anchor_y: h * 0.5,
                    rotation: 0.0,
                    flip_horizontal: false,
                    flip_vertical: false,
                    opacity: 1.0,
                    corner_radius: corner_radius.max(0.0),
                },
            )),
            subframe_offset: self.subframe_offset,
            parent_sampling_motion_blur: self.parent_sampling_motion_blur,
        }
    }

    /// This scene with a text measurer, so expressions can call `sourceRectAtTime()`.
    pub fn measured(self, measurer: Option<&'a dyn Measurer>) -> Self {
        Scene { measurer, ..self }
    }

    /// This scene with optional font measurer and 3D model-bounds lookups.
    pub fn with_lookups(self, lookups: SceneLookups<'a>) -> Self {
        Scene {
            measurer: lookups.measurer,
            model_bounds: lookups.model_bounds,
            ..self
        }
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
        let dims = composition_dims(project, id, (*width, *height));
        let local = crate::timeline::precomp::nested_frame(self, layer, composition, frame)?;
        let local_subframe = crate::timeline::precomp::nested_subframe_offset(
            self,
            layer,
            composition,
            frame,
            local,
        );
        let canvas =
            crate::timeline::precomp::nested_canvas(self, project, layer, composition, dims, frame);
        Some((
            Scene {
                timeline: &composition.timeline,
                canvas,
                logical: dims,
                fps: composition.fps,
                project,
                comp: Some(id.as_str()),
                measurer: self.measurer,
                model_bounds: self.model_bounds,
                neutral_layer: None,
                subframe_offset: local_subframe,
                parent_sampling_motion_blur: self.parent_sampling_motion_blur,
            },
            local,
        ))
    }
}

pub fn composition_frame(start: i64, frames: i64, speed: f64, fps: f64, source_fps: f64) -> i64 {
    start + timeline_to_source_frames(frames as f64, speed, fps, source_fps) as i64
}
