use super::{
    CompositeSource, Compositor, FULL_TRIANGLE_WGSL, LAYER_WGSL, LayerPlacement, MASK_COMMON_WGSL,
    PICTURE_SOURCE_WGSL, Picture, layer_words, pipeline, pipeline_target, texture_entry, uniform,
    uniform_entry,
};
use crate::working::{self, WorkingFormat};

const DIRECT_1TO1_WGSL: &str = r#"
struct Direct1To1 {
    background: vec4f,
    params: vec4f, // x: opacity, y: 1.0 if straight output else 0.0
}
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<uniform> u: Direct1To1;

@fragment
fn fs(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let t = textureLoad(picture, vec2i(position.xy), 0);
    let a = t.a * u.params.x;
    if (u.params.y > 0.5) {
        if (a <= 1.0e-6) {
            return vec4f(0.0);
        }
        return vec4f(t.rgb, clamp(a, 0.0, 1.0));
    }
    if (a <= 1.0e-6) {
        return vec4f(u.background.rgb, 1.0);
    }
    return vec4f(t.rgb * a + u.background.rgb * (1.0 - a), 1.0);
}
"#;

const LAYER_OVER_FAST_WGSL: &str = r#"
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var tex_sampler: sampler;
@group(0) @binding(2) var<uniform> layer: Layer;
@group(0) @binding(3) var mask_tex: texture_2d<f32>;

struct Layer {
    row0: vec4f,
    row1: vec4f,
    media: vec4f,
    viewport: vec4f,
    params: vec4f,
    canvas: vec4f,
    rounded: vec4f,
    rounded_box: vec4f,
    feather: vec4f,
    mask_count: vec4f,
    masks: array<Mask, 8>,
}

fn mask_factor(position: vec2f) -> f32 {
    var f = 1.0;
    for (var k = 0u; k < u32(layer.mask_count.x); k++) {
        let m = layer.masks[k];
        let coverage = u32(m.shape.x);
        if (coverage == 0u) {
            f *= rect_cover(m.rect, position);
        } else if (coverage == 2u) {
            var c = rect_cover(m.rect, position);
            if (m.more.x > 0.5) {
                c = 1.0 - c;
            }
            f *= c * m.more.y;
        }
    }
    if (layer.mask_count.y < 0.5) {
        return f;
    }
    return f * textureLoad(mask_tex, vec2i(position), 0).r;
}

fn layer_coverage(p: vec2f, lo: vec2f, hi: vec2f) -> f32 {
    var coverage = span(p.x, lo.x, hi.x) * span(p.y, lo.y, hi.y);
    if (layer.rounded.x > 0.0) {
        let b = layer.rounded_box;
        let r = layer.rounded.x;
        let blo = b.xy;
        let bhi = b.xy + b.zw;
        var round = span(p.x, blo.x, bhi.x) * span(p.y, blo.y, bhi.y);
        let c = clamp(p, blo + r, max(blo + r, bhi - r));
        let off = p - c;
        if (off.x != 0.0 && off.y != 0.0) {
            round = min(round, clamp(0.5 + r - length(off), 0.0, 1.0));
        }
        coverage = min(coverage, round);
    }
    let f = layer.feather;
    let v = layer.viewport;
    if (f.x > 0.0) {
        coverage *= clamp((p.x - v.x) / f.x, 0.0, 1.0);
    }
    if (f.y > 0.0) {
        coverage *= clamp((v.x + v.z - p.x) / f.y, 0.0, 1.0);
    }
    if (f.z > 0.0) {
        coverage *= clamp((p.y - v.y) / f.z, 0.0, 1.0);
    }
    if (f.w > 0.0) {
        coverage *= clamp((v.y + v.w - p.y) / f.w, 0.0, 1.0);
    }
    return coverage;
}

// Hardware-filtered path for opaque filterable pictures: 1 HW linear sample replaces 4-tap software bilinear.
@fragment
fn layer_over_hw(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let q = vec3f(position.xy, 1.0);
    let p = vec2f(dot(layer.row0.xyz, q), dot(layer.row1.xyz, q));
    let m = layer.media;
    let v = layer.viewport;
    let lo = max(m.xy, v.xy);
    let hi = min(m.xy + m.zw, v.xy + v.zw);
    let coverage = layer_coverage(p, lo, hi);
    if (coverage <= 0.0) {
        return vec4f(0.0);
    }
    let uv = (clamp(p, lo, hi) - m.xy) / m.zw;
    let c = textureSampleLevel(picture, tex_sampler, uv, 0.0);
    let a = c.a * coverage * layer.params.x * mask_factor(position.xy);
    return vec4f(c.rgb * a, a);
}

// Exact integer-aligned 1-tap path: replaces 4-tap software bilinear with a single textureLoad.
@fragment
fn layer_over_exact(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let q = vec3f(position.xy, 1.0);
    let p = vec2f(dot(layer.row0.xyz, q), dot(layer.row1.xyz, q));
    let m = layer.media;
    let v = layer.viewport;
    let lo = max(m.xy, v.xy);
    let hi = min(m.xy + m.zw, v.xy + v.zw);
    let coverage = layer_coverage(p, lo, hi);
    if (coverage <= 0.0) {
        return vec4f(0.0);
    }
    let size = vec2i(textureDimensions(picture));
    let s = (clamp(p, lo, hi) - m.xy) / m.zw * vec2f(size) - 0.5;
    let at = clamp(vec2i(round(s)), vec2i(0), size - 1);
    let c = textureLoad(picture, at, 0);
    let a = c.a * coverage * layer.params.x * mask_factor(position.xy);
    return vec4f(c.rgb * a, a);
}
"#;

pub(super) struct DirectOverPipelines {
    plain: wgpu::RenderPipeline,
    styled: wgpu::RenderPipeline,
    hw_linear: wgpu::RenderPipeline,
    exact_1to1: wgpu::RenderPipeline,
    hw_layout: wgpu::BindGroupLayout,
    linear_sampler: wgpu::Sampler,
    f32_filterable: bool,
}

pub(super) struct DirectPipelines {
    enabled: bool,
    one_to_one_layout: wgpu::BindGroupLayout,
    one_to_one: wgpu::RenderPipeline,
    over: Option<DirectOverPipelines>,
}

impl DirectPipelines {
    pub(super) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        working: WorkingFormat,
        layer_layout: &wgpu::BindGroupLayout,
        style_layout: &wgpu::BindGroupLayout,
        styled_source: &str,
    ) -> Self {
        let one_to_one_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("composite direct 1to1"),
            entries: &[texture_entry(0), uniform_entry(1)],
        });
        let one_to_one = pipeline(
            device,
            "composite direct 1to1",
            format!("{FULL_TRIANGLE_WGSL}{DIRECT_1TO1_WGSL}"),
            &one_to_one_layout,
            format,
        );
        let float_target = matches!(
            format,
            wgpu::TextureFormat::Rgba16Float | wgpu::TextureFormat::Rgba32Float
        );
        let can_blend = float_target && working::blends(device, format);
        let over = can_blend.then(|| {
            let blend_modes = working::shader_source(working, super::blend::BLEND_MODES_WGSL);
            let target = wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            };
            let plain = pipeline_target(
                device,
                "composite direct over",
                format!(
                    "{FULL_TRIANGLE_WGSL}{blend_modes}{MASK_COMMON_WGSL}{LAYER_WGSL}{PICTURE_SOURCE_WGSL}"
                ),
                &[Some(layer_layout)],
                (target.clone(), "layer_over"),
            );
            let styled = pipeline_target(
                device,
                "composite direct styled over",
                styled_source.to_owned(),
                &[Some(layer_layout), Some(style_layout)],
                (target.clone(), "layer_over"),
            );
            let hw_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("composite direct hw over"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                    uniform_entry(2),
                    texture_entry(3),
                ],
            });
            let fast_wgsl = format!("{FULL_TRIANGLE_WGSL}{MASK_COMMON_WGSL}{LAYER_OVER_FAST_WGSL}");
            let hw_linear = pipeline_target(
                device,
                "composite direct hw linear",
                fast_wgsl.clone(),
                &[Some(&hw_layout)],
                (target.clone(), "layer_over_hw"),
            );
            let exact_1to1 = pipeline_target(
                device,
                "composite direct exact",
                fast_wgsl,
                &[Some(&hw_layout)],
                (target, "layer_over_exact"),
            );
            let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("composite direct linear"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                ..Default::default()
            });
            let f32_filterable = device
                .features()
                .contains(wgpu::Features::FLOAT32_FILTERABLE);
            DirectOverPipelines {
                plain,
                styled,
                hw_linear,
                exact_1to1,
                hw_layout,
                linear_sampler,
                f32_filterable,
            }
        });
        Self {
            enabled: true,
            one_to_one_layout,
            one_to_one,
            over,
        }
    }

    pub(super) fn disable_blending(&mut self) {
        self.over = None;
    }

    pub(super) fn disable_all(&mut self) {
        self.enabled = false;
        self.over = None;
    }
}

fn mip_dims(pic: &Picture, level: u32) -> (u32, u32) {
    let (w, h) = pic.dimensions();
    let shift = level.min(pic.mip_level_count().saturating_sub(1));
    ((w >> shift).max(1), (h >> shift).max(1))
}

fn is_full_1to1_unmasked(
    p: &LayerPlacement,
    pic: &Picture,
    mask: Option<&Picture>,
    size: (u32, u32),
) -> bool {
    if mask.is_some()
        || !p.masks.active().is_empty()
        || p.rounded.is_some()
        || p.feather != [0.0; 4]
        || p.blend_mode != 0
        || p.to_layer != [1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
    {
        return false;
    }
    let full = [0.0, 0.0, size.0 as f32, size.1 as f32];
    p.media == full && p.viewport == full && mip_dims(pic, p.mip_level) == size
}

fn is_integer_aligned(p: &LayerPlacement, pic: &Picture) -> bool {
    let [a, c, tx, b, d, ty] = p.to_layer;
    if a != 1.0 || c != 0.0 || b != 0.0 || d != 1.0 {
        return false;
    }
    let (tw, th) = mip_dims(pic, p.mip_level);
    p.media[2] == tw as f32
        && p.media[3] == th as f32
        && (tx - p.media[0]).fract() == 0.0
        && (ty - p.media[1]).fract() == 0.0
        && p.media[0].fract() == 0.0
        && p.media[1].fract() == 0.0
        && p.viewport.iter().all(|v| v.fract() == 0.0)
}

fn format_is_filterable(format: wgpu::TextureFormat, f32_filterable: bool) -> bool {
    match format {
        wgpu::TextureFormat::Rgba32Float => f32_filterable,
        wgpu::TextureFormat::Rgba16Float
        | wgpu::TextureFormat::Rgba8Unorm
        | wgpu::TextureFormat::Rgba8UnormSrgb
        | wgpu::TextureFormat::Bgra8Unorm
        | wgpu::TextureFormat::Bgra8UnormSrgb => true,
        _ => false,
    }
}

impl Compositor {
    /// Attempts to composite `layers` directly onto `canvas` with zero accumulator allocations.
    /// Returns `true` when handled directly; returns `false` to fall back to the full ping-pong
    /// `Rgba32Float` accumulator path.
    pub(super) fn try_direct_composite<'a, S>(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        canvas: &wgpu::Texture,
        background: [f32; 4],
        layers: &[(LayerPlacement, S, Option<&Picture>)],
    ) -> bool
    where
        S: Into<CompositeSource<'a>> + Copy,
    {
        if !self.direct.enabled || self.mutation != 0 || canvas.format() != self.format {
            return false;
        }
        let size = (canvas.width(), canvas.height());
        let opaque_bg = background[3] >= 0.0;

        // Fast path 0: empty stack — direct clear with 0 MB accumulators.
        if layers.is_empty() {
            let canvas_view = canvas.create_view(&Default::default());
            let clear_color = if opaque_bg {
                wgpu::Color {
                    r: f64::from(background[0]),
                    g: f64::from(background[1]),
                    b: f64::from(background[2]),
                    a: 1.0,
                }
            } else {
                wgpu::Color::TRANSPARENT
            };
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("composite direct clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &canvas_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear_color),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            return true;
        }

        // Fast path 1: single Normal layer.
        if layers.len() == 1 && layers[0].0.blend_mode == 0 {
            let (placement, raw_src, mask_pic) = &layers[0];
            let source: CompositeSource<'a> = (*raw_src).into();
            if let CompositeSource::Picture(pic) = source
                && is_full_1to1_unmasked(placement, pic, *mask_pic, size)
            {
                // Subcase 1a: exact GPU texture-to-texture copy for opaque same-format 1:1 layer.
                if placement.opacity == 1.0
                    && placement.mip_level == 0
                    && pic.has_alpha() == Some(false)
                    && pic.format() == canvas.format()
                    && canvas.usage().contains(wgpu::TextureUsages::COPY_DST)
                    && let Some(src_tex) = pic.texture()
                    && src_tex.usage().contains(wgpu::TextureUsages::COPY_SRC)
                {
                    encoder.copy_texture_to_texture(
                        src_tex.as_image_copy(),
                        canvas.as_image_copy(),
                        canvas.size(),
                    );
                    return true;
                }
                // Subcase 1b: 1-tap direct 1:1 blit shader (works for both opaque bg and straight output).
                let u = uniform(
                    device,
                    &[
                        background[0],
                        background[1],
                        background[2],
                        background[3],
                        placement.opacity,
                        if opaque_bg { 0.0 } else { 1.0 },
                        0.0,
                        0.0,
                    ],
                );
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("composite direct 1to1"),
                    layout: &self.direct.one_to_one_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(
                                pic.layer_level(placement.mip_level),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: u.as_entire_binding(),
                        },
                    ],
                });
                let canvas_view = canvas.create_view(&Default::default());
                Self::pass(
                    encoder,
                    &canvas_view,
                    Some((&self.direct.one_to_one, &group)),
                );
                return true;
            }
            if !opaque_bg {
                // Single non-1:1 layer to straight target: `encode_placed` draws directly with 0 MB accumulators.
                self.encode_placed(device, encoder, canvas, (placement, source, *mask_pic));
                return true;
            }
        }

        // Fast path 2: all-Normal stack directly onto target canvas via HW PREMULTIPLIED_ALPHA_BLENDING.
        let Some(direct_over) = &self.direct.over else {
            return false;
        };
        if !layers.iter().all(|(p, _, _)| p.blend_mode == 0) {
            return false;
        }
        // Straight-alpha output (`!opaque_bg`) can blend directly onto the target without an
        // unpremultiply pass only when layer 0 is guaranteed opaque over the entire canvas (a == 1).
        if !opaque_bg {
            let (p0, s0, m0) = &layers[0];
            let opaque_bottom = match (*s0).into() {
                CompositeSource::Picture(pic) => {
                    p0.opacity == 1.0
                        && pic.has_alpha() == Some(false)
                        && is_full_1to1_unmasked(p0, pic, *m0, size)
                }
                CompositeSource::Styled(_) => false,
            };
            if !opaque_bottom {
                return false;
            }
        }

        enum DrawKind<'b> {
            Plain(wgpu::BindGroup),
            Styled(wgpu::BindGroup, &'b wgpu::BindGroup),
            HwLinear(wgpu::BindGroup),
            Exact(wgpu::BindGroup),
        }

        let mut draws = Vec::with_capacity(layers.len());
        for (placement, raw_src, mask_pic) in layers {
            let source: CompositeSource<'a> = (*raw_src).into();
            let pic_view = source.layer_level(placement.mip_level);
            let mask_view = mask_pic.map_or(pic_view, |m| m.level(0));
            let ubuf = uniform(device, &layer_words(placement, 0, size, mask_pic.is_some()));

            if let Some(styles) = source.styles() {
                let bound = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("composite direct styled"),
                    layout: &self.layer_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(pic_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(pic_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: ubuf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(mask_view),
                        },
                    ],
                });
                draws.push(DrawKind::Styled(bound, styles.group()));
                continue;
            }

            let CompositeSource::Picture(pic) = source else {
                unreachable!();
            };
            let filterable = format_is_filterable(pic.format(), direct_over.f32_filterable);
            if filterable && is_integer_aligned(placement, pic) {
                let bound = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("composite direct exact"),
                    layout: &direct_over.hw_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(pic_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&direct_over.linear_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: ubuf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(mask_view),
                        },
                    ],
                });
                draws.push(DrawKind::Exact(bound));
            } else if filterable && pic.has_alpha() == Some(false) {
                let bound = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("composite direct hw"),
                    layout: &direct_over.hw_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(pic_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&direct_over.linear_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: ubuf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(mask_view),
                        },
                    ],
                });
                draws.push(DrawKind::HwLinear(bound));
            } else {
                let bound = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("composite direct plain"),
                    layout: &self.layer_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(pic_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(pic_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: ubuf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(mask_view),
                        },
                    ],
                });
                draws.push(DrawKind::Plain(bound));
            }
        }

        let canvas_view = canvas.create_view(&Default::default());
        let clear_color = if opaque_bg {
            wgpu::Color {
                r: f64::from(background[0]),
                g: f64::from(background[1]),
                b: f64::from(background[2]),
                a: 1.0,
            }
        } else {
            wgpu::Color::TRANSPARENT
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("composite direct over"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &canvas_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear_color),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        for draw in &draws {
            match draw {
                DrawKind::Plain(bound) => {
                    pass.set_pipeline(&direct_over.plain);
                    pass.set_bind_group(0, bound, &[]);
                }
                DrawKind::Styled(bound, style_group) => {
                    pass.set_pipeline(&direct_over.styled);
                    pass.set_bind_group(0, bound, &[]);
                    pass.set_bind_group(1, *style_group, &[]);
                }
                DrawKind::HwLinear(bound) => {
                    pass.set_pipeline(&direct_over.hw_linear);
                    pass.set_bind_group(0, bound, &[]);
                }
                DrawKind::Exact(bound) => {
                    pass.set_pipeline(&direct_over.exact_1to1);
                    pass.set_bind_group(0, bound, &[]);
                }
            }
            pass.draw(0..3, 0..1);
        }
        true
    }
}
