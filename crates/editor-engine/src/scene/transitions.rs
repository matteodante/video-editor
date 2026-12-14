use super::{FrameDrawer, LayerFinishOptions, MatteInput, ResolvedLayer, Source};
use editor_core::compose::{Scene, transition_placement};
use editor_core::project::TransitionDraw;
use editor_core::transitions::Property as TransitionProperty;
use editor_gpu::compositing::{LayerPlacement, Picture};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::rc::Rc;

impl<'a, 'k> FrameDrawer<'a, 'k> {
    /// A transition's properties with its picked `color` (display codes) in a colour-managed project's working
    /// space; the properties as they are without colour management or without a colour.
    fn transition_properties<'p>(
        &self,
        properties: &'p BTreeMap<String, TransitionProperty>,
    ) -> Result<Cow<'p, BTreeMap<String, TransitionProperty>>, String> {
        let (Some(kit), Some(TransitionProperty::List(list))) =
            (self.color, properties.get("color"))
        else {
            return Ok(Cow::Borrowed(properties));
        };
        let channel = |i: usize| list.get(i).copied().flatten().unwrap_or(0.0) as f32;
        let rgb = kit.picked([channel(0), channel(1), channel(2)])?;
        let mut list = list.clone();
        list.resize(list.len().max(3), None);
        for (slot, value) in list.iter_mut().zip(rgb) {
            *slot = Some(f64::from(value));
        }
        let mut converted = properties.clone();
        converted.insert("color".to_owned(), TransitionProperty::List(list));
        Ok(Cow::Owned(converted))
    }

    pub(crate) fn transition(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        draw: &TransitionDraw,
        frame: i64,
        omit_guide_layers: bool,
    ) -> Result<(LayerPlacement, Source), String> {
        let kit = self
            .transitions
            .ok_or("a transition, with no transition shaders loaded")?;
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        if size.0 < 2 || size.1 < 2 {
            return Err(
                "a transition on a canvas under two pixels, which v2 does not draw yet".into(),
            );
        }
        let mut pictures = Vec::new();
        for participant in [&draw.left, &draw.right] {
            let mut part_layers = Vec::new();
            self.draw_layer(
                encoder,
                scene,
                participant,
                frame,
                omit_guide_layers,
                &mut part_layers,
            )?;
            let part_layers = self.finish_layer(
                encoder,
                scene,
                participant,
                part_layers,
                MatteInput::OnDemand,
                LayerFinishOptions {
                    frame,
                    omit_guide_layers,
                    strip_masks_and_blend: true,
                },
                None,
            )?;
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let target = self.compositor.pool().take(
                self.device,
                "transition participant",
                size,
                self.format,
                usage,
            );
            let layers: Vec<ResolvedLayer<'_>> = part_layers
                .iter()
                .map(|(p, s)| Ok((p.clone(), self.resolve_source(s)?, None)))
                .collect::<Result<_, String>>()?;
            self.compositor
                .encode_picture_layers(self.device, encoder, target.texture(), &layers);
            pictures.push(Picture::from_pooled(target));
        }
        let t = draw.transition;
        let progress = (kit.progress)(draw, frame);
        let properties = self.transition_properties(&t.properties)?;
        let result = if let Some(uniforms) = editor_core::transitions::uniforms(
            &t.presentation,
            progress,
            scene.logical.0,
            scene.logical.1,
            t.direction,
            &properties,
        ) {
            kit.painter.paint(
                self.device,
                encoder,
                &t.presentation,
                &uniforms,
                [&pictures[0], &pictures[1]],
                size,
            )?
        } else if let Some(mask_draw) = editor_core::transitions::mask_transition(
            &t.presentation,
            progress,
            scene.canvas.0,
            scene.canvas.1,
            t.direction,
            &t.properties,
        ) {
            let text_kit = self.text.ok_or_else(|| {
                format!(
                    "the transition `{}` (`{}`) needs the Vello mask painter loaded",
                    t.id, t.presentation
                )
            })?;
            let mask_pic = text_kit.painter.borrow_mut().paint(
                self.device,
                text_kit.queue,
                &mask_draw.paint,
                size,
            )?;
            kit.painter.paint_masked(
                self.device,
                encoder,
                [&pictures[0], &pictures[1]],
                &mask_pic,
                mask_draw.left_alpha,
                mask_draw.right_alpha,
                mask_draw.invert_mask,
                size,
            )
        } else {
            return Err(format!(
                "the transition `{}` is a `{}`, which has no shader",
                t.id, t.presentation
            ));
        };
        let placement = transition_placement(scene, draw, frame).map_err(|e| e.0)?;
        Ok((placement, Source::Drawn(Rc::new(result))))
    }
}
