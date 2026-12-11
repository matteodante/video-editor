//! Layer styles in the drawer: a layer's effects, then its styles, on one full-canvas picture.
//!
//! A layer with enabled styles is baked onto an effect canvas at full opacity, its effects run, and the
//! [`LayerStyler`](editor_gpu::styles::LayerStyler) draws its styles from that picture's alpha, scaling the styled
//! result by the layer's opacity, so a fading layer fades with its shadow and glow instead of showing them through
//! itself. The result is drawn back with the layer's blend mode. Style lengths are composition pixels, scaled to the
//! canvas like everything else on it.

use crate::color_kit::ColorKit;
use crate::scene::{FrameDrawer, PreStyleCanvasHook, Source};
use editor_core::compose::Scene;
use editor_core::effects::Effect;
use editor_core::project::{Layer, LayerStyle};
use editor_core::timeline::layer_styles::{any_enabled, styles_at};
use editor_gpu::compositing::{LayerPlacement, Picture, StyledPicture};
use editor_gpu::styles::{CanvasStyle, StrokeAt};
use editor_types::layer::{LayerStyleKind, StrokePosition};
use std::rc::Rc;

impl FrameDrawer<'_, '_> {
    /// Defers `layer`'s enabled styles onto the full-canvas pre-style `canvas` at `opacity`,
    /// returning a [`StyledPicture`] that only the compositor can draw.
    pub(crate) fn defer_styles(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        canvas: &Picture,
        opacity: f32,
        frame: i64,
    ) -> Result<StyledPicture, String> {
        let mut styles = canvas_styles(scene, layer, frame);
        if let Some(kit) = self.color {
            for style in &mut styles {
                in_working_space(style, kit)?;
            }
        }
        let styler = self
            .effects
            .and_then(|kit| kit.styles)
            .ok_or("a layer with layer styles, with no layer style shaders loaded")?;
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        styler.defer(self.device, encoder, canvas, size, &styles, opacity)
    }

    /// `drawn` (what `layer` drew last) with `effects` and then the layer's styles applied.
    /// When `on_pre_style_canvas` is provided, it receives the full-canvas picture AFTER effects
    /// and BEFORE style deferral so the node cache stores the concrete pre-style canvas and
    /// cache hits run the exact same deferred compositor pass as uncached export.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finish_effects_and_styles(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        drawn: (LayerPlacement, Source),
        effects: &[Effect],
        styled_opacity: f32,
        frame: i64,
        omit_guide_layers: bool,
        on_pre_style_canvas: Option<PreStyleCanvasHook<'_>>,
    ) -> Result<(LayerPlacement, Source), String> {
        self.finish_effects_and_styles_with_passes(
            encoder,
            scene,
            layer,
            drawn,
            effects,
            styled_opacity,
            frame,
            omit_guide_layers,
            on_pre_style_canvas,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finish_effects_and_styles_with_passes(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        drawn: (LayerPlacement, Source),
        effects: &[Effect],
        styled_opacity: f32,
        frame: i64,
        omit_guide_layers: bool,
        on_pre_style_canvas: Option<PreStyleCanvasHook<'_>>,
        passes: Option<&crate::render_graph::PersistentScenePasses>,
    ) -> Result<(LayerPlacement, Source), String> {
        if !any_enabled(&layer.layer_styles) {
            if effects.is_empty() {
                return Ok(drawn);
            }
            let (after, source) = self.effected_with_passes(
                encoder,
                scene,
                layer,
                drawn,
                effects,
                (frame, omit_guide_layers),
                passes,
            )?;
            if let (Some(hook), Source::Drawn(pic)) = (on_pre_style_canvas, &source) {
                hook(encoder, pic);
            }
            return Ok((after, source));
        }
        let (mut placement, source) = drawn;
        placement.opacity = 1.0;
        let (after, canvas) =
            self.on_effect_canvas(encoder, scene, layer, (placement, source), (frame, true))?;
        let canvas = if effects.is_empty() {
            canvas
        } else {
            self.run_effect_chain_with_passes(
                encoder,
                scene,
                &layer.id,
                &canvas,
                effects,
                (frame, omit_guide_layers),
                passes,
            )?
        };
        if let Some(hook) = on_pre_style_canvas {
            hook(encoder, &canvas);
        }
        let styled = self.defer_styles(encoder, scene, layer, &canvas, styled_opacity, frame)?;
        Ok((after, Source::Styled(Rc::new(styled))))
    }

    /// `drawn` (what `layer` drew last) with `effects` and then the layer's styles applied. Without styles this is
    /// [`FrameDrawer::effected`] (and `drawn` itself without effects either).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finished(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        drawn: (LayerPlacement, Source),
        effects: &[Effect],
        frame: i64,
        omit_guide_layers: bool,
    ) -> Result<(LayerPlacement, Source), String> {
        let opacity = drawn.0.opacity;
        self.finish_effects_and_styles(
            encoder,
            scene,
            layer,
            drawn,
            effects,
            opacity,
            frame,
            omit_guide_layers,
            None,
        )
    }
}

/// `style`'s colours (display codes) brought into a colour-managed project's working space, alpha untouched.
fn in_working_space(style: &mut CanvasStyle, kit: &ColorKit) -> Result<(), String> {
    let convert = |color: &mut [f32; 4]| -> Result<(), String> {
        let [r, g, b] = kit.picked([color[0], color[1], color[2]])?;
        color[..3].copy_from_slice(&[r, g, b]);
        Ok(())
    };
    match style {
        CanvasStyle::DropShadow { color, .. }
        | CanvasStyle::InnerShadow { color, .. }
        | CanvasStyle::OuterGlow { color, .. }
        | CanvasStyle::InnerGlow { color, .. }
        | CanvasStyle::Stroke { color, .. } => convert(color),
        CanvasStyle::Bevel {
            highlight, shadow, ..
        } => {
            convert(highlight)?;
            convert(shadow)
        }
    }
}

/// The styles `layer` draws on `scene` at `frame`, in canvas units.
pub(crate) fn canvas_styles(scene: &Scene, layer: &Layer, frame: i64) -> Vec<CanvasStyle> {
    if !any_enabled(&layer.layer_styles) {
        return Vec::new();
    }
    let (_, _, px) = scene.scale();
    styles_at(
        &layer.layer_styles,
        scene.timeline.keyframes(&layer.id),
        (frame - layer.from) as f64,
    )
    .iter()
    .map(|s| canvas_style(s, px))
    .collect()
}

/// `style` with its lengths times `px` (canvas pixels per composition pixel), its colours in 0..1, its percentages
/// as fractions and its angles in radians. The angle is the light's direction (120 is from the upper left), so a
/// shadow falls `distance` away from it.
fn canvas_style(style: &LayerStyle, px: f64) -> CanvasStyle {
    let color = |c: [u8; 4]| c.map(|v| f32::from(v) / 255.0);
    let angle = style.angle_deg.to_radians();
    let offset = [
        (-angle.cos() * style.distance * px) as f32,
        (angle.sin() * style.distance * px) as f32,
    ];
    let opacity = style.opacity as f32;
    let size = (style.size * px) as f32;
    let fraction = (style.spread_or_choke / 100.0) as f32;
    match style.kind {
        LayerStyleKind::DropShadow => CanvasStyle::DropShadow {
            color: color(style.color),
            opacity,
            offset,
            spread: fraction,
            size,
        },
        LayerStyleKind::InnerShadow => CanvasStyle::InnerShadow {
            color: color(style.color),
            opacity,
            offset,
            choke: fraction,
            size,
        },
        LayerStyleKind::OuterGlow => CanvasStyle::OuterGlow {
            color: color(style.color),
            opacity,
            spread: fraction,
            size,
        },
        LayerStyleKind::InnerGlow => CanvasStyle::InnerGlow {
            color: color(style.color),
            opacity,
            choke: fraction,
            size,
        },
        LayerStyleKind::Bevel => CanvasStyle::Bevel {
            highlight: color(style.color),
            shadow: color(style.secondary_color),
            opacity,
            depth: (style.depth / 100.0) as f32,
            size,
            soften: (style.soften * px) as f32,
            angle_rad: angle as f32,
            altitude_rad: style.altitude_deg.to_radians() as f32,
        },
        LayerStyleKind::Stroke => CanvasStyle::Stroke {
            color: color(style.color),
            opacity,
            size,
            position: match style.stroke_position {
                StrokePosition::Outside => StrokeAt::Outside,
                StrokePosition::Inside => StrokeAt::Inside,
                StrokePosition::Center => StrokeAt::Center,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_style_converts_to_canvas_units_with_the_light_from_its_angle() {
        let mut shadow = LayerStyle::with_defaults("s", LayerStyleKind::DropShadow);
        shadow.angle_deg = 90.0;
        shadow.distance = 10.0;
        shadow.size = 4.0;
        shadow.spread_or_choke = 25.0;
        shadow.color = [255, 0, 0, 255];
        let CanvasStyle::DropShadow {
            color,
            offset,
            spread,
            size,
            ..
        } = canvas_style(&shadow, 2.0)
        else {
            panic!("a drop shadow");
        };
        // Light from straight above: the shadow falls straight down, 10 composition pixels = 20 canvas pixels.
        assert!(
            offset[0].abs() < 1e-5 && (offset[1] - 20.0).abs() < 1e-5,
            "{offset:?}"
        );
        assert_eq!((color, spread, size), ([1.0, 0.0, 0.0, 1.0], 0.25, 8.0));
        let mut bevel = LayerStyle::with_defaults("b", LayerStyleKind::Bevel);
        bevel.depth = 250.0;
        let CanvasStyle::Bevel {
            depth, angle_rad, ..
        } = canvas_style(&bevel, 1.0)
        else {
            panic!("a bevel");
        };
        assert_eq!(depth, 2.5);
        assert!((angle_rad - 120f32.to_radians()).abs() < 1e-6);
    }
}
