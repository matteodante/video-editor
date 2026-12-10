//! Track mattes: a layer shown only through another layer of its composition, by that layer's alpha or luma, as is
//! or inverted ([`TrackMatteMode`]).
//!
//! The matte is a [`RenderNodeKind::MatteSource`] node the layer's node depends on: the matte layer drawn alone in its
//! own place on a canvas-size picture, with its masks, effects and styles, no blend mode and no track matte of its own
//! (mattes never chain), cached under its own hash. The layer is drawn and baked on a canvas the same size, masks
//! included, and the matte scales its alpha there, before the layer's effects and styles run (they see the matted
//! layer). A matte layer that draws nothing at the frame (outside its time, or a null) is an empty matte: the layer
//! vanishes under an alpha or luma matte and shows whole under an inverted one. The matte layer itself is not drawn
//! ([`editor_core::project::Timeline::track_matte_ids`]). Drawing without the graph (a nested composition drawn as a
//! cross-layer input, a transition's sides) draws the matte on demand by the same rules.

use crate::render_graph::executor::ExecContext;
use crate::scene::{FrameDrawer, Source};
use editor_core::compose::Scene;
use editor_core::project::{Layer, TrackMatteMode};
use editor_core::render_plan::{ContentHash, RenderNodeId, RenderNodeKind};
use editor_core::timeline::layer_styles::any_enabled;
use editor_gpu::compositing::{LayerPlacement, Picture};
use std::rc::Rc;

/// A placement that draws a canvas-size picture where it is, with `blend_mode`.
fn on_canvas((w, h): (u32, u32), blend_mode: u32) -> LayerPlacement {
    let (w, h) = (w as f32, h as f32);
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

impl FrameDrawer<'_, '_> {
    /// The layer `source` drawn as a track matte on `scene` at `frame`; `None` when it draws nothing.
    pub(crate) fn matte_source(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        source: &Layer,
        frame: i64,
        omit_guide_layers: bool,
    ) -> Result<Option<Rc<Picture>>, String> {
        if frame < source.from || frame >= source.from + source.duration_in_frames {
            return Ok(None);
        }
        let mut raw = Vec::new();
        self.draw_layer(encoder, scene, source, frame, omit_guide_layers, &mut raw)?;
        self.matte_picture(encoder, scene, source, raw, frame, omit_guide_layers)
    }

    /// `raw`, what the matte layer `source` drew, finished with its effects and styles and baked on a canvas-size
    /// picture with no blend mode; `None` when it drew nothing.
    pub(crate) fn matte_picture(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        source: &Layer,
        mut raw: Vec<(LayerPlacement, Source)>,
        frame: i64,
        omit_guide_layers: bool,
    ) -> Result<Option<Rc<Picture>>, String> {
        if raw.is_empty() {
            return Ok(None);
        }
        let effects = match self.effects {
            Some(kit) => (kit.effects_for)(scene.timeline, source, frame),
            None => scene.timeline.effects_for(source, frame),
        };
        if (!effects.is_empty() || any_enabled(&source.layer_styles))
            && let Some(drawn) = raw.pop()
        {
            raw.push(self.finished(
                encoder,
                scene,
                source,
                drawn,
                &effects,
                frame,
                omit_guide_layers,
            )?);
        }
        for (placement, _) in &mut raw {
            placement.blend_mode = 0;
        }
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        Ok(Some(match raw.as_slice() {
            [drawn] => self.place_on_canvas(encoder, drawn, size)?,
            _ => self.flush_layers_to_picture(encoder, &raw, size)?,
        }))
    }

    /// `raw`, what `layer` drew before its effects, shown through `matte` (its track matte's picture; `None` an empty
    /// matte) by `mode`: one canvas-size picture with the layer's blend mode. `effects_follow` when the layer's
    /// effects or styles run next: masks that apply after them are left to them.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apply_track_matte(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        mut raw: Vec<(LayerPlacement, Source)>,
        matte: Option<&Picture>,
        mode: TrackMatteMode,
        effects_follow: bool,
    ) -> Result<Vec<(LayerPlacement, Source)>, String> {
        if raw.is_empty() {
            return Ok(raw);
        }
        let Some(matte) = matte else {
            return Ok(match mode {
                TrackMatteMode::Alpha | TrackMatteMode::Luma => Vec::new(),
                TrackMatteMode::AlphaInverted | TrackMatteMode::LumaInverted => raw,
            });
        };
        let masks_after = effects_follow && !self.effects.is_some_and(|kit| kit.masks_before);
        for (placement, _) in &mut raw {
            placement.blend_mode = 0;
            if masks_after {
                placement.masks = Default::default();
            }
        }
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        let baked = match raw.as_slice() {
            [drawn] => self.place_on_canvas(encoder, drawn, size)?,
            _ => self.flush_layers_to_picture(encoder, &raw, size)?,
        };
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let target =
            self.compositor
                .pool()
                .take(self.device, "track matted", size, self.format, usage);
        self.compositor.encode_track_matte(
            self.device,
            encoder,
            target.texture(),
            (&baked, matte),
            mode,
        );
        Ok(vec![(
            on_canvas(size, layer.blend_mode),
            Source::Drawn(Rc::new(Picture::from_pooled(target))),
        )])
    }

    /// [`FrameDrawer::apply_track_matte`] with the matte drawn on demand, when `layer` has one: for drawing outside
    /// the render graph.
    pub(crate) fn track_matted_now(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        raw: Vec<(LayerPlacement, Source)>,
        (frame, omit_guide_layers, effects_follow): (i64, bool, bool),
    ) -> Result<Vec<(LayerPlacement, Source)>, String> {
        let Some((source, mode)) = scene.timeline.track_matte_of(layer) else {
            return Ok(raw);
        };
        if raw.is_empty() {
            return Ok(raw);
        }
        let matte = self.matte_source(encoder, scene, source, frame, omit_guide_layers)?;
        self.apply_track_matte(
            encoder,
            scene,
            layer,
            raw,
            matte.as_deref(),
            mode,
            effects_follow,
        )
    }
}

impl<'a> ExecContext<'_, 'a, '_, '_> {
    /// The track matte node among a layer node's `deps`.
    pub(super) fn matte_of(&self, deps: &[RenderNodeId]) -> Option<RenderNodeId> {
        deps.iter().copied().find(|&d| {
            self.graph
                .node(d)
                .is_some_and(|n| matches!(n.kind, RenderNodeKind::MatteSource { .. }))
        })
    }

    /// A [`RenderNodeKind::MatteSource`] node: its picture on the canvas, from the node cache or drawn (and cached
    /// when `cacheable`); no layers for an empty matte.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn eval_matte_source(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        (hash, cacheable): (ContentHash, bool),
        comp_id: Option<&str>,
        layer_id: &str,
        frame: i64,
        subcomp_root: Option<RenderNodeId>,
        drawn: bool,
    ) -> Result<Vec<(LayerPlacement, Source)>, String> {
        if !drawn {
            return Ok(Vec::new());
        }
        let scene = self.scene_for_comp(comp_id)?;
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        if cacheable && let Some(cached) = self.lookup_cached(hash) {
            return Ok(vec![(on_canvas(size, 0), Source::Drawn(Rc::new(cached)))]);
        }
        let layer: &'a Layer = scene
            .timeline
            .layer(layer_id)
            .ok_or_else(|| format!("the track matte `{layer_id}` is not a layer"))?;
        self.diag.rendered_nodes = self.diag.rendered_nodes.saturating_add(1);
        let raw = self.draw_raw(encoder, &scene, layer, frame, subcomp_root)?;
        let Some(picture) = self.drawer.matte_picture(
            encoder,
            &scene,
            layer,
            raw,
            frame,
            self.omit_guide_layers,
        )?
        else {
            return Ok(Vec::new());
        };
        if cacheable {
            self.store_cached(encoder, hash, &picture, size);
        }
        Ok(vec![(on_canvas(size, 0), Source::Drawn(picture))])
    }

    /// `raw`, what `layer` drew, shown through its track matte node `matte`.
    pub(super) fn track_matted(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene<'a>,
        layer: &Layer,
        raw: Vec<(LayerPlacement, Source)>,
        matte: RenderNodeId,
        effects_follow: bool,
    ) -> Result<Vec<(LayerPlacement, Source)>, String> {
        let Some(mode) = layer.track_matte.as_ref().map(|m| m.mode) else {
            return Ok(raw);
        };
        if raw.is_empty() {
            return Ok(raw);
        }
        let matte = self.eval_raw(encoder, matte)?;
        let picture = match matte.first() {
            Some((_, source)) => Some(self.drawer.resolve_source(source)?),
            None => None,
        };
        self.drawer
            .apply_track_matte(encoder, scene, layer, raw, picture, mode, effects_follow)
    }
}
