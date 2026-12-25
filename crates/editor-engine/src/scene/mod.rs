mod draw;
mod effects;
mod kits;
pub(crate) mod look;
mod shadow;
mod slate;
#[cfg(test)]
mod tests;
mod transitions;

pub use kits::{
    AnimateText, ClipStageProvider, EffectKit, FontMeasurer, LottieFrames, PathLookupFn,
    PathVideoFrames, Pictures, Place, PlaceText, PlanEffects, StageOutput, TextKit, TransitionKit,
    VideoFrames, VideoKit, VideoStagePrewarm, VideoStageRequest, place, place_text,
};
pub(crate) use shadow::{
    describe_shadow_piece, fetch_video_source_frame, resolve_shadow_piece_index,
    resolve_shadow_piece_path, shadow_piece_at, shadow_piece_cache_key,
};
pub use slate::offline_slate_picture;

use crate::color_kit::{ColorKit, OutputTarget, Signal};
use crate::render_graph::{PersistentScenePasses, RenderGraphDiagnostics, TwoTierNodeCache};
use editor_core::compose::{Scene, needs_effect_pass};
use editor_core::project::{Draw, Layer, Project, TrackMatteMode};
use editor_core::timeline::layer_styles::any_enabled;
use editor_gpu::compositing::pin::PinWarper;
use editor_gpu::compositing::{
    CompositeSource, Compositor, LayerPlacement, Picture, StyledPicture,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

#[derive(Clone)]
pub enum Source {
    Media(String),
    Drawn(Rc<Picture>),
    /// A layer with layer styles, left for the compositor to style as it draws it ([`StyledPicture`]): its underlying
    /// texture is inaccessible outside `editor-gpu`, so only the compositor's layer passes can read it via
    /// [`CompositeSource`].
    Styled(Rc<StyledPicture>),
}

/// How [`FrameDrawer::finish_layer`] obtains a layer's track matte picture.
pub(crate) enum MatteInput<'m> {
    /// Resolve the track matte on demand from `scene.timeline` (outside the render graph).
    OnDemand,
    /// Use a pre-evaluated track matte picture (`None` = empty matte) with `mode`.
    Resolved(Option<&'m Picture>, TrackMatteMode),
    /// Do not apply a track matte.
    None,
}

/// Callback invoked with the concrete pre-style canvas picture (after effects, before style
/// deferral) so the render-graph node cache can store it.
pub(crate) type PreStyleCanvasHook<'a> = &'a mut dyn FnMut(&mut wgpu::CommandEncoder, &Picture);

/// Options controlling the shared per-layer pipeline in [`FrameDrawer::finish_layer`].
#[derive(Clone, Copy)]
pub(crate) struct LayerFinishOptions {
    pub frame: i64,
    pub omit_guide_layers: bool,
    /// Strip layer masks and reset blend mode to Normal (for transition participants).
    pub strip_masks_and_blend: bool,
}

pub struct FrameDrawer<'a, 'k> {
    pub device: &'a wgpu::Device,
    pub queue: Option<&'a wgpu::Queue>,
    pub compositor: &'a Compositor,
    pub format: wgpu::TextureFormat,
    pub project: &'a Project,
    pub pictures: &'a Pictures<'a>,
    pub place: &'a Place<'a>,
    pub text: Option<&'a TextKit<'k>>,
    pub lottie: Option<&'a LottieFrames<'a>>,
    pub transitions: Option<&'a TransitionKit<'a>>,
    pub effects: Option<&'a EffectKit<'a>>,
    pub pin: Option<&'a PinWarper>,
    pub video: Option<&'a VideoKit<'a>>,
    pub media_paths: Option<&'a HashMap<String, PathBuf>>,
    pub node_cache: Option<&'a TwoTierNodeCache>,
    pub svg_cache: Option<&'a crate::svg_targets::SvgRasterCache>,
    /// The project's colour management (`None` for a project without it): each leaf layer enters its working space
    /// and [`FrameDrawer::composite_frame`] renders the frame for its target.
    pub color: Option<&'a ColorKit>,
}

pub type ResolvedLayer<'b> = (LayerPlacement, CompositeSource<'b>, Option<&'b Picture>);

#[derive(Clone)]
pub struct PlacedLayer {
    pub placement: LayerPlacement,
    pub source: Source,
    pub mask: Option<Rc<Picture>>,
}

impl<'a, 'k> FrameDrawer<'a, 'k> {
    pub fn layers(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: i64,
    ) -> Result<Vec<PlacedLayer>, String> {
        let size = (self.project.width, self.project.height);
        Ok(self.layers_with_diagnostics(encoder, frame, size, false)?.0)
    }

    pub fn layers_at(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: i64,
        size: (u32, u32),
    ) -> Result<Vec<PlacedLayer>, String> {
        Ok(self.layers_with_diagnostics(encoder, frame, size, false)?.0)
    }

    pub fn layers_with_diagnostics(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: i64,
        size: (u32, u32),
        omit_guide_layers: bool,
    ) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
        crate::render_graph::execute_scene(self, encoder, frame, size, omit_guide_layers)
    }

    /// Evaluates the scene reusing caller-owned [`PersistentScenePasses`] (3D renderer/cache,
    /// particles, warps, OFX/WASM plugin pools) with optional 3D camera view options.
    pub fn layers_with_passes(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: i64,
        size: (u32, u32),
        omit_guide_layers: bool,
        view_options: crate::render_graph::Scene3dViewOptions,
        passes: Option<&PersistentScenePasses>,
    ) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
        crate::render_graph::execute_scene_with_passes(
            self,
            encoder,
            frame,
            size,
            omit_guide_layers,
            view_options,
            passes,
        )
    }

    /// Renders the scene from a specific 3D multi-camera view (`ActiveCamera`, `Top`, `Front`,
    /// `Left`, `Right`, `CustomView1`..`CustomView3`) with optional wireframe/frustum overlays.
    pub fn layers_for_camera_view(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: i64,
        size: (u32, u32),
        omit_guide_layers: bool,
        options: crate::render_graph::Scene3dViewOptions,
    ) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
        self.layers_with_passes(encoder, frame, size, omit_guide_layers, options, None)
    }

    /// A leaf layer's picture (`size` texels holding `signal`) in a colour-managed project's working space; the
    /// picture itself in a project without colour management, or where `signal` is `None` (already there).
    pub(super) fn picture_in_working_space(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        picture: Rc<Picture>,
        size: (u32, u32),
        signal: Option<Signal>,
    ) -> Result<Rc<Picture>, String> {
        let (Some(kit), Some(signal)) = (self.color, signal) else {
            return Ok(picture);
        };
        let queue = self
            .queue
            .ok_or("a colour-managed project, with no GPU queue to bake its transforms")?;
        Ok(Rc::new(kit.to_working(
            self.device,
            queue,
            encoder,
            self.compositor.pool(),
            &picture,
            size,
            self.format,
            signal,
        )?))
    }

    /// Composites `layers` over `background` (display codes; in a colour-managed project, brought into the working
    /// space) onto `canvas`, without an output transform: a frame still in the working space.
    pub fn composite_over_background(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        canvas: &wgpu::Texture,
        background: [u8; 3],
        layers: &[ResolvedLayer<'_>],
    ) -> Result<(), String> {
        match self.color {
            None => {
                self.compositor
                    .encode_layers(self.device, encoder, canvas, background, layers);
            }
            Some(kit) => self.compositor.encode_layers_over(
                self.device,
                encoder,
                canvas,
                kit.background(background)?,
                layers,
            ),
        }
        Ok(())
    }

    /// The finished frame: `layers` composited over the project background onto `canvas`. A colour-managed project
    /// composites in its working space and renders the result for `target` through its output transform; a project
    /// without colour management draws exactly as [`Compositor::encode_layers`] does and ignores `target`.
    pub fn composite_frame(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        canvas: &wgpu::Texture,
        layers: &[ResolvedLayer<'_>],
        target: OutputTarget,
    ) -> Result<(), String> {
        let background = self.project.background;
        let Some(kit) = self.color else {
            return self.composite_over_background(encoder, canvas, background, layers);
        };
        let queue = self
            .queue
            .ok_or("a colour-managed project, with no GPU queue to bake its transforms")?;
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let working = self.compositor.pool().take(
            self.device,
            "working-space frame",
            (canvas.width(), canvas.height()),
            self.format,
            usage,
        );
        self.composite_over_background(encoder, working.texture(), background, layers)?;
        let view = working.texture().create_view(&Default::default());
        kit.to_target(self.device, queue, encoder, &view, canvas, target)
    }

    pub(crate) fn rasterize_mask(
        &self,
        masks: &editor_types::compose::MaskSet,
        size: (u32, u32),
    ) -> Result<Option<Rc<Picture>>, String> {
        if masks.count == 0 {
            return Ok(None);
        }
        let Some(kit) = self.text else {
            return Ok(None);
        };
        let pic = kit
            .painter
            .borrow_mut()
            .rasterize_masks(self.device, kit.queue, masks, size)?;
        Ok(pic.map(Rc::new))
    }

    /// One drawn layer alone on a canvas-size picture, straight colour, in one pass (its blend mode not applied); a
    /// layer that already covers the canvas exactly is that picture.
    pub(crate) fn place_on_canvas(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        drawn: &(LayerPlacement, Source),
        size: (u32, u32),
    ) -> Result<Rc<Picture>, String> {
        if let Some(picture) = Self::covering(std::slice::from_ref(drawn), size) {
            return Ok(picture);
        }
        let (placement, source) = drawn;
        if let Some(picture) = self.covering_picture((placement, source), size) {
            return Ok(Rc::new(picture));
        }
        let mask = self.rasterize_mask(&placement.masks, size)?;
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let target =
            self.compositor
                .pool()
                .take(self.device, "placed layer", size, self.format, usage);
        self.compositor.encode_placed(
            self.device,
            encoder,
            target.texture(),
            (placement, self.resolve_source(source)?, mask.as_deref()),
        );
        Ok(Rc::new(Picture::from_pooled(target)))
    }

    /// Returns the direct picture when `layers` holds a single untouched, unmasked full-canvas
    /// [`Source::Drawn`] layer of `size`, avoiding a redundant full-screen blit pass.
    pub(crate) fn covering_placed(layers: &[PlacedLayer], size: (u32, u32)) -> Option<Picture> {
        if layers.len() == 1
            && layers[0].mask.is_none()
            && layers[0].placement.mip_level == 0
            && untouched(&layers[0].placement, size)
            && let Source::Drawn(pic) = &layers[0].source
            && pic.dimensions() == size
        {
            return Some(Picture::clone(pic));
        }
        None
    }

    /// The picture of `raw`'s one layer when it is drawn at the canvas's exact size and place, untouched.
    fn covering(raw: &[(LayerPlacement, Source)], size: (u32, u32)) -> Option<Rc<Picture>> {
        if raw.len() == 1
            && let (p, Source::Drawn(pic)) = &raw[0]
            && untouched(p, size)
        {
            return Some(Rc::clone(pic));
        }
        None
    }

    /// The picture of a layer drawn untouched at the canvas's exact size and place from a picture of exactly the
    /// canvas's size: the same pixels a placement pass would write, without the pass.
    pub(super) fn covering_picture(
        &self,
        (placement, source): (&LayerPlacement, &Source),
        size: (u32, u32),
    ) -> Option<Picture> {
        if !untouched(placement, size) || placement.mip_level != 0 {
            return None;
        }
        match source {
            Source::Media(id) => {
                let (picture, dims) = (self.pictures)(id)?;
                (dims == size).then(|| picture.clone())
            }
            Source::Drawn(picture) => picture
                .texture()
                .is_some_and(|t| (t.width(), t.height()) == size)
                .then(|| Picture::clone(picture)),
            Source::Styled(_) => None,
        }
    }

    pub(crate) fn flush_layers_to_picture(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        raw: &[(LayerPlacement, Source)],
        size: (u32, u32),
    ) -> Result<Rc<Picture>, String> {
        let mut scratch = None;
        self.flush_layers_into_scratch(encoder, raw, size, &mut scratch)
    }

    /// Like [`Self::flush_layers_to_picture`], reusing `scratch_target` across sub-frame samples
    /// when `raw` requires compositing multiple layers or masks.
    pub(crate) fn flush_layers_into_scratch(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        raw: &[(LayerPlacement, Source)],
        size: (u32, u32),
        scratch_target: &mut Option<Rc<Picture>>,
    ) -> Result<Rc<Picture>, String> {
        if let Some(picture) = Self::covering(raw, size) {
            return Ok(picture);
        }
        let mut prepared = Vec::with_capacity(raw.len());
        for (placement, source) in raw {
            let mask = self.rasterize_mask(&placement.masks, size)?;
            prepared.push((placement.clone(), source, mask));
        }
        let resolved: Vec<ResolvedLayer<'_>> = prepared
            .iter()
            .map(|(p, s, m)| Ok((p.clone(), self.resolve_source(s)?, m.as_deref())))
            .collect::<Result<_, String>>()?;
        let needs_new = scratch_target
            .as_ref()
            .is_none_or(|p| p.dimensions() != size || p.format() != self.format);
        if needs_new {
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let target = self.compositor.pool().take(
                self.device,
                "adjustment composite",
                size,
                self.format,
                usage,
            );
            *scratch_target = Some(Rc::new(Picture::from_pooled(target)));
        }
        let target_pic = scratch_target
            .as_ref()
            .ok_or_else(|| "missing scratch composite target".to_owned())?;
        let target_tex = target_pic
            .texture()
            .ok_or_else(|| "scratch composite target missing backing texture".to_owned())?;
        self.compositor
            .encode_picture_layers(self.device, encoder, target_tex, &resolved);
        Ok(Rc::clone(target_pic))
    }

    pub(super) fn scene_layers_mode_with_passes(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        frame: i64,
        omit_guide_layers: bool,
        passes: Option<&PersistentScenePasses>,
    ) -> Result<Vec<PlacedLayer>, String> {
        let mut raw = Vec::new();
        let draws = if omit_guide_layers {
            scene.timeline.draws_for_export(frame)
        } else {
            scene.timeline.draws_at(frame)
        };
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        for draw in &draws {
            match draw {
                Draw::Layer(layer) => {
                    let mut drawn = Vec::new();
                    self.draw_layer_with_passes(
                        encoder,
                        scene,
                        layer,
                        frame,
                        omit_guide_layers,
                        &mut drawn,
                        passes,
                    )?;
                    raw.extend(self.finish_layer_with_passes(
                        encoder,
                        scene,
                        layer,
                        drawn,
                        MatteInput::OnDemand,
                        LayerFinishOptions {
                            frame,
                            omit_guide_layers,
                            strip_masks_and_blend: false,
                        },
                        None,
                        passes,
                    )?);
                }
                Draw::Transition(t) => {
                    raw.push(self.transition(encoder, scene, t, frame, omit_guide_layers)?);
                }
                Draw::Adjustment(adj) => {
                    let effects = scene.timeline.adjustment_effects(adj, frame);
                    if effects.is_empty() || raw.is_empty() {
                        continue;
                    }
                    let below_pic = self.flush_layers_to_picture(encoder, &raw, size)?;
                    raw.clear();
                    let result = self.run_effect_chain_with_passes(
                        encoder,
                        scene,
                        &adj.id,
                        &below_pic,
                        &effects,
                        (frame, omit_guide_layers),
                        passes,
                    )?;
                    let (w, h) = (scene.canvas.0 as f32, scene.canvas.1 as f32);
                    let placement = LayerPlacement {
                        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                        media: [0.0, 0.0, w, h],
                        viewport: [0.0, 0.0, w, h],
                        opacity: 1.0,
                        blend_mode: 0,
                        rounded: None,
                        mip_level: 0,
                        feather: [0.0; 4],
                        masks: Default::default(),
                    };
                    raw.push((placement, Source::Drawn(Rc::new(result))));
                }
            }
        }
        raw.into_iter()
            .map(|(placement, source)| {
                let mask = self.rasterize_mask(&placement.masks, size)?;
                Ok(PlacedLayer {
                    placement,
                    source,
                    mask,
                })
            })
            .collect()
    }

    /// Shared per-layer finishing sequence: optional mask/blend stripping, track matte, effects,
    /// optional pre-style canvas caching hook, and deferred layer styles.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finish_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        raw: Vec<(LayerPlacement, Source)>,
        matte: MatteInput<'_>,
        options: LayerFinishOptions,
        on_pre_style_canvas: Option<PreStyleCanvasHook<'_>>,
    ) -> Result<Vec<(LayerPlacement, Source)>, String> {
        self.finish_layer_with_passes(
            encoder,
            scene,
            layer,
            raw,
            matte,
            options,
            on_pre_style_canvas,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finish_layer_with_passes(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        mut raw: Vec<(LayerPlacement, Source)>,
        matte: MatteInput<'_>,
        options: LayerFinishOptions,
        on_pre_style_canvas: Option<PreStyleCanvasHook<'_>>,
        passes: Option<&PersistentScenePasses>,
    ) -> Result<Vec<(LayerPlacement, Source)>, String> {
        if raw.is_empty() {
            return Ok(raw);
        }
        if options.strip_masks_and_blend {
            for (p, _) in &mut raw {
                p.masks = Default::default();
            }
        }
        let effects = self.layer_effects(scene, layer, options.frame);
        let effects_follow = needs_effect_pass(layer, &effects);
        let has_styles = any_enabled(&layer.layer_styles);
        // When styles are enabled, hold the layer's opacity out through matte/effects so the
        // pre-style canvas is always at full opacity (matching the node cache contract) and
        // `LayerStyler::defer` scales the styled result uniformly by `styled_opacity`.
        let styled_opacity = if has_styles {
            let opacity = raw.last().map_or(1.0, |(p, _)| p.opacity);
            for (p, _) in &mut raw {
                p.opacity = 1.0;
            }
            opacity
        } else {
            1.0
        };
        raw = match matte {
            MatteInput::OnDemand => self.track_matted_now(
                encoder,
                scene,
                layer,
                raw,
                (options.frame, options.omit_guide_layers, effects_follow),
            )?,
            MatteInput::Resolved(picture, mode) => {
                self.apply_track_matte(encoder, scene, layer, raw, picture, mode, effects_follow)?
            }
            MatteInput::None => raw,
        };
        if effects_follow && let Some(drawn) = raw.pop() {
            let mut effected = self.finish_effects_and_styles_with_passes(
                encoder,
                scene,
                layer,
                drawn,
                &effects,
                styled_opacity,
                options.frame,
                options.omit_guide_layers,
                on_pre_style_canvas,
                passes,
            )?;
            if options.strip_masks_and_blend {
                effected.0.masks = Default::default();
                effected.0.blend_mode = 0;
            }
            raw.push(effected);
        }
        Ok(raw)
    }

    pub(crate) fn resolve_source<'b>(
        &'b self,
        source: &'b Source,
    ) -> Result<CompositeSource<'b>, String> {
        match source {
            Source::Media(id) => Ok(CompositeSource::Picture(
                (self.pictures)(id)
                    .ok_or_else(|| format!("the media `{id}` is not loaded"))?
                    .0,
            )),
            Source::Drawn(p) => Ok(CompositeSource::Picture(p)),
            Source::Styled(s) => Ok(CompositeSource::Styled(s)),
        }
    }

    pub(crate) fn resolve_picture<'b>(&'b self, source: &'b Source) -> Result<&'b Picture, String> {
        match source {
            Source::Media(id) => Ok((self.pictures)(id)
                .ok_or_else(|| format!("the media `{id}` is not loaded"))?
                .0),
            Source::Drawn(p) => Ok(p),
            Source::Styled(_) => Err("a styled picture can only be read by the compositor".into()),
        }
    }

    pub fn resolve<'b>(
        &'b self,
        layers: &'b [PlacedLayer],
    ) -> Result<Vec<ResolvedLayer<'b>>, String> {
        layers
            .iter()
            .map(|l| {
                let picture = self.resolve_source(&l.source)?;
                Ok((l.placement.clone(), picture, l.mask.as_deref()))
            })
            .collect()
    }
}

/// A placement that draws its picture at the canvas's exact size and place with nothing applied: no turn, scale,
/// crop, opacity, blend mode, rounding, feather or mask.
fn untouched(p: &LayerPlacement, size: (u32, u32)) -> bool {
    p.to_layer == [1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
        && p.media == [0.0, 0.0, size.0 as f32, size.1 as f32]
        && p.viewport == [0.0, 0.0, size.0 as f32, size.1 as f32]
        && p.opacity == 1.0
        && p.blend_mode == 0
        && p.rounded.is_none()
        && p.feather == [0.0; 4]
        && p.masks.count == 0
}

#[cfg(test)]
mod covering_placed_tests {
    use super::*;
    use editor_gpu::device::Gpu;
    use editor_gpu::pool::TexturePool;

    #[test]
    fn covering_placed_requires_mip_level_zero() {
        let gpu = Gpu::new(false).expect("GPU");
        let pool = TexturePool::with_budget_bytes(8 * 1024 * 1024);
        let size = (64u32, 64u32);
        let tex = pool.take(
            &gpu.device,
            "covering-mip-check",
            size,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let pic = Rc::new(Picture::from_pooled(tex));
        let mut placement = LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, size.0 as f32, size.1 as f32],
            viewport: [0.0, 0.0, size.0 as f32, size.1 as f32],
            opacity: 1.0,
            blend_mode: 0,
            rounded: None,
            feather: [0.0; 4],
            masks: Default::default(),
            mip_level: 0,
        };
        let layer_ok = PlacedLayer {
            placement: placement.clone(),
            source: Source::Drawn(Rc::clone(&pic)),
            mask: None,
        };
        assert!(FrameDrawer::covering_placed(&[layer_ok], size).is_some());

        placement.mip_level = 1;
        let layer_mip = PlacedLayer {
            placement,
            source: Source::Drawn(pic),
            mask: None,
        };
        assert!(FrameDrawer::covering_placed(&[layer_mip], size).is_none());
    }
}
