//! Cross-layer effect inputs in the drawer: the other layer a Displacement Map, Set Matte, Compound Blur or
//! Calculations reads, drawn on demand.
//!
//! The source is the layer of the same composition the effect's `layer` param names, hidden tracks and guide layers
//! included, drawn at the owner's frame with its own masks, effects and styles (no blend mode) onto a canvas-size
//! picture. A source outside its time is a transparent canvas. A name that is no layer of the composition, or a layer
//! already being drawn as an input (a layer reading itself, or two layers reading each other), reads nothing and
//! the effect's pass is skipped. [`editor_core::render_plan`] hashes the inputs by the same rules.

use crate::scene::FrameDrawer;
use editor_core::compose::Scene;
use editor_core::effects::Pass;
use editor_gpu::compositing::Picture;
use std::cell::RefCell;
use std::rc::Rc;

/// Marks a layer as having its inputs drawn until dropped.
struct Reading<'r> {
    list: &'r RefCell<Vec<(usize, String)>>,
}

impl<'r> Reading<'r> {
    fn start(list: &'r RefCell<Vec<(usize, String)>>, key: (usize, String)) -> Self {
        list.borrow_mut().push(key);
        Self { list }
    }
}

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        self.list.borrow_mut().pop();
    }
}

impl FrameDrawer<'_, '_> {
    /// The source picture of each of `passes` (`owner_id`'s, on `scene` at `frame`): `Some` for a cross-layer pass
    /// that reads a picture, `None` for every other pass and for a cross-layer pass that reads nothing.
    pub(crate) fn layer_inputs(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        owner_id: &str,
        passes: &[Pass],
        frame: i64,
        omit_guide_layers: bool,
    ) -> Result<Vec<Option<Rc<Picture>>>, String> {
        if !passes.iter().any(|p| matches!(p, Pass::Layer { .. })) {
            return Ok(vec![None; passes.len()]);
        }
        let kit = self
            .effects
            .ok_or("a layer with effects, with no effect shaders loaded")?;
        let timeline = std::ptr::from_ref(scene.timeline) as usize;
        let _reading = Reading::start(kit.reading, (timeline, owner_id.to_owned()));
        passes
            .iter()
            .map(|p| match p {
                Pass::Layer { layer_id, .. } => {
                    self.layer_input(encoder, scene, layer_id, frame, omit_guide_layers)
                }
                _ => Ok(None),
            })
            .collect()
    }

    /// The picture a cross-layer effect on `scene` at `frame` reads from the layer `source_id`, or `None` when it
    /// reads nothing.
    fn layer_input(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        source_id: &str,
        frame: i64,
        omit_guide_layers: bool,
    ) -> Result<Option<Rc<Picture>>, String> {
        let kit = self
            .effects
            .ok_or("a layer with effects, with no effect shaders loaded")?;
        let timeline = std::ptr::from_ref(scene.timeline) as usize;
        let Some(layer) = scene.timeline.layer(source_id) else {
            return Ok(None);
        };
        if kit
            .reading
            .borrow()
            .iter()
            .any(|(t, id)| *t == timeline && id == source_id)
        {
            return Ok(None);
        }
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        let mut raw = Vec::new();
        if frame >= layer.from && frame < layer.from + layer.duration_in_frames {
            self.draw_layer(encoder, scene, layer, frame, omit_guide_layers, &mut raw)?;
            let effects = self.layer_effects(scene, layer, frame);
            if editor_core::compose::needs_effect_pass(layer, &effects)
                && let Some(drawn) = raw.pop()
            {
                let (mut placement, source) = self.finished(
                    encoder,
                    scene,
                    layer,
                    drawn,
                    &effects,
                    frame,
                    omit_guide_layers,
                )?;
                placement.blend_mode = 0;
                raw.push((placement, source));
            } else {
                for (placement, _) in &mut raw {
                    placement.blend_mode = 0;
                }
            }
        }
        Ok(Some(match raw.as_slice() {
            [drawn] => self.place_on_canvas(encoder, drawn, size)?,
            _ => self.flush_layers_to_picture(encoder, &raw, size)?,
        }))
    }
}
