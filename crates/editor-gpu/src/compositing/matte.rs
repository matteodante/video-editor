//! A track matte applied: a layer baked on a canvas-size picture keeps its straight colour, its alpha scaled by what
//! the matte (another layer, baked the same way in its own place) lets through at each pixel
//! ([`TrackMatteMode::factor`]).

use super::{
    Compositor, FULL_TRIANGLE_WGSL, Picture, pipeline, texture_entry, uniform, uniform_entry,
};
use editor_types::layer::TrackMatteMode;

const MATTE_WGSL: &str = r#"
struct Matte {
    // x: the mode (0 alpha, 1 alpha inverted, 2 luma, 3 luma inverted)
    mode: vec4f,
}
@group(0) @binding(0) var layer_picture: texture_2d<f32>;
@group(0) @binding(1) var matte_picture: texture_2d<f32>;
@group(0) @binding(2) var<uniform> matte: Matte;

// `TrackMatteMode::factor`.
fn factor(m: vec4f) -> f32 {
    let alpha = clamp(m.a, 0.0, 1.0);
    let mode = u32(matte.mode.x);
    if (mode < 2u) {
        return select(alpha, 1.0 - alpha, mode == 1u);
    }
    let luma = clamp(dot(m.rgb, vec3f(0.2126, 0.7152, 0.0722)), 0.0, 1.0) * alpha;
    return select(luma, 1.0 - luma, mode == 3u);
}

@fragment
fn fs(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let at = vec2i(position.xy);
    let c = textureLoad(layer_picture, at, 0);
    let a = c.a * factor(textureLoad(matte_picture, at, 0));
    if (a <= 0.0) {
        return vec4f(0.0);
    }
    return vec4f(c.rgb, a);
}
"#;

pub(super) struct MattePass {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

impl MattePass {
    pub(super) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("track matte"),
            entries: &[texture_entry(0), texture_entry(1), uniform_entry(2)],
        });
        let pipeline = pipeline(
            device,
            "track matte",
            format!("{FULL_TRIANGLE_WGSL}{MATTE_WGSL}"),
            &layout,
            format,
        );
        Self { layout, pipeline }
    }
}

fn mode_index(mode: TrackMatteMode) -> f32 {
    match mode {
        TrackMatteMode::Alpha => 0.0,
        TrackMatteMode::AlphaInverted => 1.0,
        TrackMatteMode::Luma => 2.0,
        TrackMatteMode::LumaInverted => 3.0,
    }
}

impl Compositor {
    /// `layer` (a canvas-size picture, straight colour) shown through `matte` (the same size) by `mode`, onto
    /// `target` (a texture of the compositor's format and the same size), in one pass.
    pub fn encode_track_matte(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        (layer, matte): (&Picture, &Picture),
        mode: TrackMatteMode,
    ) {
        let params = uniform(device, &[mode_index(mode), 0.0, 0.0, 0.0]);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("track matte"),
            layout: &self.matte.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(layer.level(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(matte.level(0)),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params.as_entire_binding(),
                },
            ],
        });
        let view = target.create_view(&Default::default());
        Self::pass(encoder, &view, Some((&self.matte.pipeline, &group)));
    }
}
