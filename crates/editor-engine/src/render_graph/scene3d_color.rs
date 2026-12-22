//! Unified 3D colour-space conversion helper for Finding 11.
//!
//! Single rule for sRGB-picked 3D colours (lights, glTF base_color_tint, sky colours/image, fog):
//! - Colour-managed projects (`drawer.color.is_some()`): convert picked sRGB triples through
//!   [`ColorKit::picked`] and sky textures through [`ColorKit::to_working`] + hardware mipmaps.
//! - Unmanaged `linearShading: true`: decode sRGB triples with `srgb_to_linear_f32` (and decode
//!   textures in the shader).
//! - Unmanaged `linearShading: false`: leave display-encoded numbers unchanged so legacy projects
//!   render identically.

use crate::color_kit::{ColorKit, Signal};
use crate::scene::FrameDrawer;
use editor_core::project::{ResolvedLight3D, Scene3dSettings, Sky3dKind, Sky3dSettings};
use editor_gpu::compositing::Picture;
use editor_gpu::scene3d::{Scene3dRenderer, Scene3dShadingOptions, SkyPassInput};
use editor_types::scene3d::srgb_to_linear_f32;
use std::borrow::Cow;
use std::rc::Rc;

/// How 3D bins finalize sRGB output during a motion-blur sub-frame sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SubframeEncode {
    /// Normal single-frame (or legacy / colour-managed) bin finalization.
    Normal,
    /// Pure-3D `linearShading: true` motion-blur sample: stay in unclamped linear light with zero
    /// intermediate sRGB encode/decode round-trip; `accum3d::resolve` encodes sRGB once at the end.
    DeferLinear,
    /// Mixed 2D+3D `linearShading: true` motion-blur sample: keep extended-range sRGB (`> 1.0`
    /// unclamped) so 2D sRGB layers composite accurately while 3D highlights survive into `accum3d`.
    ExtendedSrgb,
}

impl SubframeEncode {
    pub fn resolve(
        accumulating_motion_blur: bool,
        linear_shading: bool,
        color_managed: bool,
        bins_have_2d: bool,
    ) -> Self {
        if accumulating_motion_blur && linear_shading && !color_managed {
            if bins_have_2d {
                Self::ExtendedSrgb
            } else {
                Self::DeferLinear
            }
        } else {
            Self::Normal
        }
    }
}

/// Owned sky state (potentially colour-managed) alive for the duration of a 3D bin render pass.
pub(super) struct PreparedSky {
    pub settings: Sky3dSettings,
    pub converted_pic: Option<Rc<Picture>>,
}

impl PreparedSky {
    pub fn as_input<'a>(&'a self, drawer: &'a FrameDrawer<'_, '_>) -> SkyPassInput<'a> {
        let raw_view = self
            .settings
            .media_id
            .as_deref()
            .and_then(|mid| (drawer.pictures)(mid).map(|(p, _)| p.sampled_view()));
        SkyPassInput {
            settings: &self.settings,
            image_view: self
                .converted_pic
                .as_ref()
                .map(|p| p.sampled_view())
                .or(raw_view),
        }
    }
}

pub(super) fn convert_srgb_rgb(
    color: Option<&ColorKit>,
    decode_srgb: bool,
    rgb: [f32; 3],
) -> Result<[f32; 3], String> {
    if let Some(kit) = color {
        kit.picked(rgb)
    } else if decode_srgb {
        Ok([
            srgb_to_linear_f32(rgb[0]),
            srgb_to_linear_f32(rgb[1]),
            srgb_to_linear_f32(rgb[2]),
        ])
    } else {
        Ok(rgb)
    }
}

pub(super) fn convert_gltf_tint(
    color: Option<&ColorKit>,
    decode_srgb: bool,
    tint: [f32; 4],
) -> Result<[f32; 4], String> {
    let rgb = convert_srgb_rgb(color, decode_srgb, [tint[0], tint[1], tint[2]])?;
    Ok([rgb[0], rgb[1], rgb[2], tint[3]])
}

pub(super) fn decode_extrusion_material_srgb(
    params: &mut editor_gpu::scene3d::PbrMaterialParams,
    decode_srgb: bool,
) {
    if decode_srgb {
        params.base_color = [
            srgb_to_linear_f32(params.base_color[0]),
            srgb_to_linear_f32(params.base_color[1]),
            srgb_to_linear_f32(params.base_color[2]),
            params.base_color[3],
        ];
        params.emissive = [
            srgb_to_linear_f32(params.emissive[0]),
            srgb_to_linear_f32(params.emissive[1]),
            srgb_to_linear_f32(params.emissive[2]),
        ];
    }
}

pub(super) fn prepare_lights_for_color<'a>(
    color: Option<&ColorKit>,
    lights: &'a [ResolvedLight3D],
) -> Result<Cow<'a, [ResolvedLight3D]>, String> {
    let Some(kit) = color else {
        return Ok(Cow::Borrowed(lights));
    };
    let mut converted = Vec::with_capacity(lights.len());
    for light in lights {
        let mut l = *light;
        l.color = kit.picked(l.color)?;
        converted.push(l);
    }
    Ok(Cow::Owned(converted))
}

fn convert_f64_rgb(kit: &ColorKit, c: [f64; 3]) -> Result<[f64; 3], String> {
    let out = kit.picked([c[0] as f32, c[1] as f32, c[2] as f32])?;
    Ok([f64::from(out[0]), f64::from(out[1]), f64::from(out[2])])
}

/// `sky_slot` keeps the converted panorama across the sub-frame samples of one frame: it does not
/// change with time, and converting it per sample would hold one copy per recorded sample.
pub(super) fn prepare_shading_and_sky(
    drawer: &FrameDrawer<'_, '_>,
    renderer: &Scene3dRenderer,
    encoder: &mut wgpu::CommandEncoder,
    scene_3d: &Scene3dSettings,
    draw_sky: bool,
    subframe_encode: SubframeEncode,
    sky_slot: Option<&mut Option<Rc<Picture>>>,
) -> Result<(Scene3dShadingOptions, Option<PreparedSky>), String> {
    let mut shading =
        Scene3dShadingOptions::for_scene(scene_3d.linear_shading, drawer.color.is_some())
            .with_fog(scene_3d.fog.as_ref());

    match subframe_encode {
        SubframeEncode::Normal => {}
        SubframeEncode::DeferLinear => {
            shading.encode_srgb_output = false;
        }
        SubframeEncode::ExtendedSrgb => {
            shading.encode_srgb_unclamped = true;
        }
    }

    if let Some(kit) = drawer.color
        && shading.fog_mode != 0
    {
        shading.fog_color = kit.picked(shading.fog_color)?;
    }

    let prepared_sky = if let Some(sky) = draw_sky.then_some(scene_3d.sky.as_ref()).flatten() {
        if let Some(kit) = drawer.color {
            let mut settings = sky.clone();
            settings.color = convert_f64_rgb(kit, settings.color)?;
            settings.top_color = convert_f64_rgb(kit, settings.top_color)?;
            settings.bottom_color = convert_f64_rgb(kit, settings.bottom_color)?;

            let kept = sky_slot.as_ref().and_then(|slot| slot.as_ref().cloned());
            let converted_pic = if kept.is_some() {
                kept
            } else if settings.kind == Sky3dKind::Image
                && let Some(mid) = settings.media_id.as_deref()
                && let Some((pic, _)) = (drawer.pictures)(mid)
                && let Some(queue) = drawer
                    .queue
                    .or_else(|| drawer.video.and_then(|v| v.queue))
                    .or_else(|| drawer.text.map(|t| t.queue))
            {
                let working = kit.to_working(
                    drawer.device,
                    queue,
                    encoder,
                    renderer.pool(),
                    pic,
                    pic.dimensions(),
                    drawer.format,
                    Signal::Sdr,
                )?;
                let converted = Rc::new(renderer.mip_generator().generate(
                    drawer.device,
                    encoder,
                    renderer.pool(),
                    &working,
                ));
                if let Some(slot) = sky_slot {
                    *slot = Some(Rc::clone(&converted));
                }
                Some(converted)
            } else {
                None
            };
            Some(PreparedSky {
                settings,
                converted_pic,
            })
        } else {
            Some(PreparedSky {
                settings: sky.clone(),
                converted_pic: None,
            })
        }
    } else {
        None
    };

    Ok((shading, prepared_sky))
}
