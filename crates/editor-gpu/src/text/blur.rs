//! `TextShape::Blur`: a run of consecutive blurred groups drawn together.
//!
//! Each group's draws are rendered by vello into a slot of one atlas page, cropped to their bounds plus the blur's
//! reach and scaled to one texel per `scale` canvas pixels. A horizontal and a vertical pass blur every slot with its
//! own Gaussian, and one instanced pass lays the slots on the canvas in draw order, each upsampled bilinearly and
//! multiplied by its draw's alpha. So a run costs one vello render and three passes over its slots, however many
//! groups and radii it holds; a run that does not fit one page goes on as many pages as it needs, in order.
//!
//! A Gaussian of sigma `radius / 2` (a shadow's blur scale) below [`MIN_TEXEL_SIGMA`] * 2 is blurred at full
//! resolution with the shadow's discrete kernel. A wider one is rendered at a power-of-two scale that keeps its sigma
//! at least [`MIN_TEXEL_SIGMA`] texels, and blurred by the sigma left after the variance the coarser rendering and the
//! bilinear upsampling add (as the layer styles do), which bounds a slot's taps whatever the radius.

use super::color::verbs_box;
use super::{SceneCtx, TextPainter, color, draw_shape};
use editor_types::text::{PathVerb, TextDraw, TextShape};
use vello_gpu::kurbo::{Affine, Rect};
use vello_gpu::peniko::Fill;

const BLUR_WGSL: &str = include_str!("wgsl/blur.wgsl");

/// The largest page side, and so the largest slot.
const PAGE_MAX: u32 = 4096;
/// The most texels a page holds (12 bytes each across its two textures, about 96 MB), the transient memory a 4K
/// shadow already takes, unless a slot needs more rows: a page is then as tall as its tallest slot, which the crop
/// to the canvas bounds by the canvas (4096 x 2304 texels, 113 MB, for a group covering a 4K canvas).
const PAGE_AREA: u32 = 2048 * 4096;
/// Page sides are multiples of this, so pages are reused while sizes and radii animate.
const PAGE_STEP: u32 = 256;
const MIN_PAGE_WIDTH: u32 = 2048;
/// The fewest texels a decimated slot's sigma spans (see [`DECIMATION_ERROR`] for what it costs in accuracy).
const MIN_TEXEL_SIGMA: f32 = 3.0;
/// How closely a decimated group's curves are flattened, in canvas pixels, before vello sees them: as closely as vello
/// flattens what it draws at full size (a quarter of a pixel), so the slot is covered by the outline the group has
/// unblurred. Left to vello, curves would be flattened within a quarter of a slot texel, `scale` times coarser: a
/// glyph-like outline of 2614 px2 lost 13 px2 of coverage at 1/2 and 66 at 1/4; flattened here it keeps it within
/// 3 px2 at both.
const DECIMATED_FLATTENING: f64 = 0.25;
const MAX_SCALE: u32 = 64;
/// How far a decimated blur may depart from the full-resolution one, in alpha: twice the largest departure, 0.0055, a
/// one-dimensional model of the pipeline (coverage averaged over texels, the texel Gaussian, linear upsampling) shows
/// from the full-resolution discrete Gaussian, once for each axis. The model covers step edges, bars 0.8 to 120 px
/// wide and runs of parallel strokes 3 to 12 px wide and 4 to 26 px apart, at every sub-texel phase, for sigma 6 to
/// 48. It peaks where a band starts (3 texels of sigma).
#[cfg(test)]
pub(super) const DECIMATION_ERROR: f32 = 0.011;
/// Taps a slot holds (the centre and 15 pairs): a sigma of up to 10 texels.
const MAX_TAPS: usize = 16;
const MAX_TEXEL_SIGMA: f32 = 10.0;
const RECORD_FLOATS: usize = 12 + 2 * MAX_TAPS;

/// One blurred group placed for its page.
pub(super) struct Patch<'a> {
    pub(super) draws: &'a [TextDraw],
    pub(super) alpha: f32,
    /// Canvas pixels per slot texel
    pub(super) scale: u32,
    /// The Gaussian in slot texels, as (offset, weight): the centre, then pairs read on both sides
    pub(super) taps: Vec<[f32; 2]>,
    /// The canvas pixel the slot's top-left corner covers
    pub(super) origin: [i32; 2],
    /// The slot in texels
    pub(super) size: [u32; 2],
}

/// The canvas area `shape` can paint, `None` when it paints nothing. `canvas` stands for a colour glyph's unclipped
/// fill.
pub(super) fn shape_bounds(shape: &TextShape, canvas: Rect) -> Option<Rect> {
    let stroked = |verbs: &[PathVerb], reach: f32| {
        let reach = f64::from(reach.max(0.0));
        verbs_box(verbs).map(|b| b.inflate(reach, reach))
    };
    let area = match shape {
        TextShape::Fill(verbs) | TextShape::FillEvenOdd(verbs) => verbs_box(verbs),
        TextShape::LinearGradientFill { path, .. } => verbs_box(path),
        TextShape::Stroke { path, width } => stroked(path, width / 2.0),
        TextShape::VectorStroke {
            path,
            width,
            miter_limit,
            ..
        } => stroked(
            path,
            width / 2.0 * miter_limit.max(std::f32::consts::SQRT_2),
        ),
        // `fill_shape` strokes a bold outline with mitred joins limited to 4
        TextShape::Bold { path, width } => stroked(path, width * 2.0),
        TextShape::Rect {
            rect: [x, y, w, h], ..
        } => {
            let [x, y, w, h] = [*x, *y, *w, *h].map(f64::from);
            Some(Rect::new(x, y, x + w, y + h).abs())
        }
        TextShape::Color(ops) => color::bounds(ops, canvas),
        TextShape::Image { image, transform } => Some(
            Affine::new(transform.map(f64::from)).transform_rect_bbox(Rect::new(
                0.0,
                0.0,
                f64::from(image.width),
                f64::from(image.height),
            )),
        ),
        TextShape::Blur { draws, .. } => draws
            .iter()
            .filter_map(|d| shape_bounds(&d.shape, canvas))
            .reduce(|a, b| a.union(b)),
    }?;
    [area.x0, area.y0, area.x1, area.y1]
        .iter()
        .all(|v| v.is_finite())
        .then_some(area)
}

/// Canvas pixels per slot texel for a Gaussian of `sigma` canvas pixels.
pub(super) fn decimation(sigma: f32) -> u32 {
    let mut scale = 1;
    while scale < MAX_SCALE && sigma >= 2.0 * MIN_TEXEL_SIGMA * scale as f32 {
        scale *= 2;
    }
    scale
}

/// The sigma, in slot texels, that a slot rendered at `scale` is blurred by so the laid result spans `sigma` canvas
/// pixels: less the variance the coarser rendering (a box of `scale` pixels where full resolution has one) and the
/// bilinear upsampling (a tent of `scale` pixels) add.
fn texel_sigma(sigma: f32, scale: u32) -> f32 {
    if scale == 1 {
        return sigma.min(MAX_TEXEL_SIGMA);
    }
    let f = scale as f32;
    let added = (f * f - 1.0) / 12.0 + f * f / 6.0;
    ((sigma * sigma - added).max(0.0).sqrt() / f).min(MAX_TEXEL_SIGMA)
}

/// One side of a normalised Gaussian of `sigma` texels over `ceil(3 sigma)` taps (the shadow blur's kernel), paired so
/// one bilinear read fetches two: tap 0 is the centre, each other is `(offset, weight)` read on both sides.
fn gaussian_taps(sigma: f32) -> Vec<[f32; 2]> {
    if sigma.is_nan() || sigma < 0.01 {
        return vec![[0.0, 1.0]];
    }
    let radius = (3.0 * sigma).ceil() as usize;
    let weights: Vec<f32> = (0..=radius)
        .map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp())
        .collect();
    let total = weights[0] + 2.0 * weights[1..].iter().sum::<f32>();
    let mut taps = vec![[0.0, weights[0] / total]];
    for i in (1..=radius).step_by(2) {
        let near = weights[i];
        let far = weights.get(i + 1).copied().unwrap_or(0.0);
        let both = near + far;
        if both > 0.0 {
            // the last tap may have no partner: read it on its texel
            let offset = if far > 0.0 {
                (i as f32 * near + (i + 1) as f32 * far) / both
            } else {
                i as f32
            };
            taps.push([offset, both / total]);
        }
    }
    taps
}

/// Places the blurred group `draw` for a canvas `width` x `height`; `None` when it is not a blur or paints nothing on
/// the canvas.
pub(super) fn plan(draw: &TextDraw, (width, height): (u32, u32)) -> Option<Patch<'_>> {
    let TextShape::Blur { radius, draws } = &draw.shape else {
        return None;
    };
    let alpha = draw.color[3];
    if !radius.is_finite() || *radius <= 0.0 || alpha.is_nan() || alpha <= 0.0 {
        return None;
    }
    let canvas = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
    let content = draws
        .iter()
        .filter_map(|d| shape_bounds(&d.shape, canvas))
        .reduce(|a, b| a.union(b))?;
    let sigma = (radius / 2.0).max(0.01);
    let mut scale = decimation(sigma);
    loop {
        let texel_sigma = texel_sigma(sigma, scale);
        let taps = gaussian_taps(texel_sigma);
        let reach = if taps.len() > 1 {
            (3.0 * texel_sigma).ceil() as i64
        } else {
            0
        };
        // two transparent texels inside every slot edge keep the clamped reads of the blur passes empty
        let pad = reach + 2;
        let f = i64::from(scale);
        // content farther off the canvas than the blur reaches never shows
        let margin = (pad * f + 2) as f64;
        let visible = content.intersect(canvas.inflate(margin, margin));
        if visible.width() <= 0.0 || visible.height() <= 0.0 {
            return None;
        }
        // a pixel either side holds the antialiased edge
        let x0 = visible.x0.floor() as i64 - 1;
        let y0 = visible.y0.floor() as i64 - 1;
        let x1 = visible.x1.ceil() as i64 + 1;
        let y1 = visible.y1.ceil() as i64 + 1;
        let w = (x1 - x0).div_euclid(f) + i64::from((x1 - x0) % f != 0) + 2 * pad;
        let h = (y1 - y0).div_euclid(f) + i64::from((y1 - y0) % f != 0) + 2 * pad;
        if w > i64::from(PAGE_MAX) || h > i64::from(PAGE_MAX) {
            if scale < MAX_SCALE {
                scale *= 2;
                continue;
            }
            return None;
        }
        return Some(Patch {
            draws,
            alpha: alpha.min(1.0),
            scale,
            taps,
            origin: [
                i32::try_from(x0 - pad * f).ok()?,
                i32::try_from(y0 - pad * f).ok()?,
            ],
            size: [u32::try_from(w).ok()?, u32::try_from(h).ok()?],
        });
    }
}

/// The width of a page whose widest slot is `widest` texels.
fn page_width(widest: u32) -> u32 {
    (widest.div_ceil(PAGE_STEP) * PAGE_STEP).clamp(MIN_PAGE_WIDTH, PAGE_MAX)
}

/// The most rows a page `width` wide holds.
fn page_rows(width: u32) -> u32 {
    (PAGE_AREA / width.max(1) / PAGE_STEP * PAGE_STEP).min(PAGE_MAX)
}

/// Shelf-packs `sizes` into a page `width` wide and at most `rows` high, tallest first: each one's top-left corner and
/// the height used, or `None` when they do not fit.
fn pack(sizes: &[[u32; 2]], width: u32, rows: u32) -> Option<(Vec<[u32; 2]>, u32)> {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(sizes[i][1]));
    let mut corners = vec![[0, 0]; sizes.len()];
    let (mut x, mut y, mut shelf) = (0u32, 0u32, 0u32);
    for i in order {
        let [w, h] = sizes[i];
        if w > width {
            return None;
        }
        if x + w > width {
            y += shelf;
            x = 0;
            shelf = 0;
        }
        if y + h > rows {
            return None;
        }
        corners[i] = [x, y];
        x += w;
        shelf = shelf.max(h);
    }
    Some((corners, y + shelf))
}

/// A page of blurred groups: the first `count` of a run, where their slots sit, and the page's size.
pub(super) struct Page {
    pub(super) count: usize,
    slots: Vec<[u32; 2]>,
    pub(super) size: (u32, u32),
}

/// `patches` on one page, if they fit.
fn page_for(patches: &[Patch<'_>]) -> Option<Page> {
    let widest = patches.iter().map(|p| p.size[0]).max()?;
    let tallest = patches.iter().map(|p| p.size[1]).max()?;
    let width = page_width(widest);
    let rows = page_rows(width).max((tallest.div_ceil(PAGE_STEP) * PAGE_STEP).min(PAGE_MAX));
    let sizes: Vec<[u32; 2]> = patches.iter().map(|p| p.size).collect();
    let (slots, used) = pack(&sizes, width, rows)?;
    let height = (used.div_ceil(PAGE_STEP) * PAGE_STEP).clamp(PAGE_STEP, PAGE_MAX);
    Some(Page {
        count: patches.len(),
        slots,
        size: (width, height),
    })
}

/// The longest prefix of `patches` that fits one page.
pub(super) fn first_page(patches: &[Patch<'_>]) -> Option<Page> {
    if let Some(page) = page_for(patches) {
        return Some(page);
    }
    let (mut fits, mut fails) = (1, patches.len());
    while fits + 1 < fails {
        let mid = (fits + fails) / 2;
        if page_for(&patches[..mid]).is_some() {
            fits = mid;
        } else {
            fails = mid;
        }
    }
    page_for(&patches[..fits])
}

fn record(patch: &Patch<'_>, slot: [u32; 2]) -> [f32; RECORD_FLOATS] {
    let mut r = [0.0f32; RECORD_FLOATS];
    r[..4].copy_from_slice(&[
        slot[0] as f32,
        slot[1] as f32,
        patch.size[0] as f32,
        patch.size[1] as f32,
    ]);
    r[4..8].copy_from_slice(&[
        patch.origin[0] as f32,
        patch.origin[1] as f32,
        patch.scale as f32,
        patch.alpha,
    ]);
    let taps = &patch.taps[..patch.taps.len().min(MAX_TAPS)];
    r[8] = taps.len() as f32;
    for (k, [offset, weight]) in taps.iter().enumerate() {
        r[12 + 2 * k] = *offset;
        r[13 + 2 * k] = *weight;
    }
    r
}

pub(super) struct BlurPasses {
    layout: wgpu::BindGroupLayout,
    horizontal: wgpu::RenderPipeline,
    vertical: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

impl BlurPasses {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let both = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("text blur"),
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
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: both,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: both,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("text blur"),
            source: wgpu::ShaderSource::Wgsl(BLUR_WGSL.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("text blur"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let over = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline = |label: &str,
                        vertex: &str,
                        fragment: &str,
                        format: wgpu::TextureFormat,
                        blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            horizontal: pipeline(
                "text blur across",
                "vs_page",
                "fs_horizontal",
                wgpu::TextureFormat::Rgba16Float,
                None,
            ),
            vertical: pipeline(
                "text blur down",
                "vs_page",
                "fs_vertical",
                wgpu::TextureFormat::Rgba8Unorm,
                None,
            ),
            composite: pipeline(
                "text blur lay",
                "vs_canvas",
                "fs_composite",
                wgpu::TextureFormat::Rgba8Unorm,
                Some(wgpu::BlendState {
                    color: over,
                    alpha: over,
                }),
            ),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("text blur"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            layout,
        }
    }
}

impl TextPainter {
    /// Draws the run of blurred groups `draws` onto `drawn` (`drawn_size` texels), clearing it first unless
    /// `drawn_once`, in order.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn blur_run(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        draws: &[TextDraw],
        canvas: (u32, u32),
        drawn: &wgpu::TextureView,
        drawn_size: (u32, u32),
        drawn_once: &mut bool,
    ) -> Result<(), String> {
        let patches: Vec<Patch<'_>> = draws.iter().filter_map(|d| plan(d, canvas)).collect();
        let mut rest = &patches[..];
        while !rest.is_empty() {
            let page = first_page(rest).ok_or("a blurred text group larger than a page")?;
            self.blur_page(
                device,
                queue,
                &rest[..page.count],
                &page.slots,
                page.size,
                (canvas, drawn_size),
                drawn,
                !*drawn_once,
            )?;
            *drawn_once = true;
            rest = &rest[page.count..];
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn blur_page(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        patches: &[Patch<'_>],
        slots: &[[u32; 2]],
        (pw, ph): (u32, u32),
        ((cw, ch), (dw, dh)): ((u32, u32), (u32, u32)),
        drawn: &wgpu::TextureView,
        clear: bool,
    ) -> Result<(), String> {
        let size = (
            u16::try_from(pw).map_err(|_| format!("a text blur page {pw} wide"))?,
            u16::try_from(ph).map_err(|_| format!("a text blur page {ph} high"))?,
        );
        let mut scene = vello_gpu::Scene::new(size.0, size.1);
        scene.set_fill_rule(Fill::NonZero);
        let mut ctx = SceneCtx {
            images: &mut self.images,
            device,
            queue,
            bindings: vello_gpu::TextureBindings::new(),
            canvas: Rect::new(0.0, 0.0, f64::from(cw), f64::from(ch)),
            flatten: None,
        };
        for (patch, slot) in patches.iter().zip(slots) {
            let f = f64::from(patch.scale);
            let [ox, oy] = patch.origin.map(f64::from);
            let base = Affine::translate((f64::from(slot[0]), f64::from(slot[1])))
                * Affine::scale(1.0 / f)
                * Affine::translate((-ox, -oy));
            scene.set_transform(base);
            // a decimated group keeps the outlines it has at full size
            ctx.flatten = (patch.scale > 1).then_some(DECIMATED_FLATTENING);
            scene.push_clip_rect(&Rect::new(
                ox,
                oy,
                ox + f64::from(patch.size[0]) * f,
                oy + f64::from(patch.size[1]) * f,
            ));
            for child in patch.draws {
                draw_shape(&mut scene, &child.shape, child.color, base, &mut ctx)?;
            }
            scene.pop_clip();
        }
        let bindings = ctx.bindings;
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        // the page holds the drawn slots, then the blurred ones
        let page = self.blur_pool.take(
            device,
            "text blur page",
            (pw, ph),
            wgpu::TextureFormat::Rgba8Unorm,
            usage,
        );
        let across = self.blur_pool.take(
            device,
            "text blur across",
            (pw, ph),
            wgpu::TextureFormat::Rgba16Float,
            usage,
        );
        let records: Vec<u8> = patches
            .iter()
            .zip(slots)
            .flat_map(|(patch, slot)| record(patch, *slot))
            .flat_map(f32::to_le_bytes)
            .collect();
        let storage = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("text blur patches"),
            size: records.len() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&storage, 0, &records);
        let sizes = Self::uniform4(device, queue, [pw as f32, ph as f32, dw as f32, dh as f32]);
        let mut encoder = self.encoder(device);
        self.render_into(
            device,
            queue,
            &mut encoder,
            &scene,
            size,
            page.view(),
            true,
            &bindings,
        )?;
        let instances = u32::try_from(patches.len()).map_err(|_| "too many blurred groups")?;
        let passes = [
            (
                &self.pipelines.blur.horizontal,
                page.view(),
                across.view(),
                true,
            ),
            (
                &self.pipelines.blur.vertical,
                across.view(),
                page.view(),
                true,
            ),
            (&self.pipelines.blur.composite, page.view(), drawn, clear),
        ];
        for (pipeline, source, target, clear) in passes {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("text blur"),
                layout: &self.pipelines.blur.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(source),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.pipelines.blur.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: storage.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: sizes.as_entire_binding(),
                    },
                ],
            });
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("text blur"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if clear {
                            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(pipeline);
            rp.set_bind_group(0, &group, &[]);
            rp.draw(0..6, 0..instances);
        }
        self.submit(queue, encoder);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_resolution_kernel_is_the_shadow_kernel() {
        // the shadow blur sums exp(-i^2 / 2 sigma^2) over |i| <= ceil(3 sigma) and divides by the sum
        for sigma in [0.25f32, 1.0, 2.5, 5.75] {
            let radius = (3.0 * sigma).ceil() as i32;
            let raw: Vec<f32> = (-radius..=radius)
                .map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp())
                .collect();
            let total: f32 = raw.iter().sum();
            let mut paired = vec![0.0f32; raw.len()];
            let centre = radius as usize;
            for [offset, weight] in gaussian_taps(sigma) {
                if offset == 0.0 {
                    paired[centre] += weight;
                    continue;
                }
                // a bilinear read at `offset` splits its weight between the two texels around it
                let near = offset.floor() as usize;
                let far_share = offset - offset.floor();
                for side in [-1i32, 1] {
                    let at = |k: usize| (centre as i32 + side * k as i32) as usize;
                    paired[at(near)] += weight * (1.0 - far_share);
                    if far_share > 0.0 {
                        paired[at(near + 1)] += weight * far_share;
                    }
                }
            }
            for (k, w) in raw.iter().enumerate() {
                assert!(
                    (paired[k] - w / total).abs() < 1e-6,
                    "sigma {sigma}, tap {k}: {} vs {}",
                    paired[k],
                    w / total
                );
            }
        }
    }

    #[test]
    fn decimation_keeps_three_texel_sigmas_and_the_full_variance() {
        assert_eq!(decimation(5.9), 1);
        assert_eq!(decimation(6.0), 2);
        assert_eq!(decimation(11.9), 2);
        assert_eq!(decimation(12.0), 4);
        for sigma in [6.0f32, 9.0, 12.0, 40.0, 100.0] {
            let f = decimation(sigma);
            let s = texel_sigma(sigma, f);
            assert!(s >= MIN_TEXEL_SIGMA - 0.1, "sigma {sigma}: {s} texels");
            let added = ((f * f) as f32 - 1.0) / 12.0 + (f * f) as f32 / 6.0;
            let total = (s * f as f32).powi(2) + added;
            assert!((total - sigma * sigma).abs() < 1e-2 * sigma * sigma);
        }
    }

    #[test]
    fn packs_without_overlap_and_splits_what_a_page_cannot_hold() {
        let sizes: Vec<[u32; 2]> = (0..300)
            .map(|i| [100 + i % 37, 90 + (i * 7) % 61])
            .collect();
        let (corners, used) = pack(&sizes, 2048, 4096).expect("fits");
        for (i, (a, sa)) in corners.iter().zip(&sizes).enumerate() {
            assert!(a[0] + sa[0] <= 2048 && a[1] + sa[1] <= used);
            for (b, sb) in corners.iter().zip(&sizes).skip(i + 1) {
                let apart = a[0] + sa[0] <= b[0]
                    || b[0] + sb[0] <= a[0]
                    || a[1] + sa[1] <= b[1]
                    || b[1] + sb[1] <= a[1];
                assert!(apart, "{a:?} {sa:?} overlaps {b:?} {sb:?}");
            }
        }
        assert!(pack(&[[4096, 2048], [10, 10]], 4096, 2048).is_none());
        // a slot a plan lets through (at most a page side each way) always gets a page of its own
        let patch = |size: [u32; 2]| Patch {
            draws: &[],
            alpha: 1.0,
            scale: 1,
            taps: vec![[0.0, 1.0]],
            origin: [0, 0],
            size,
        };
        for size in [
            [100u32, 100],
            [2049, 4096],
            [3860, 2180],
            [4096, 4096],
            [100, 4096],
        ] {
            let page = first_page(&[patch(size)]).expect("a page");
            assert!(page.count == 1 && page.size.0 >= size[0] && page.size.1 >= size[1]);
        }
    }

    #[test]
    fn a_group_covering_a_4k_canvas_is_blurred_at_full_resolution() {
        let outline = vec![
            PathVerb::Move([0.0, 0.0]),
            PathVerb::Line([3840.0, 0.0]),
            PathVerb::Line([3840.0, 2160.0]),
            PathVerb::Line([0.0, 2160.0]),
            PathVerb::Close,
        ];
        let fill = TextDraw {
            shape: TextShape::Fill(outline),
            color: [1.0; 4],
            shadow: None,
        };
        let draw = TextDraw {
            shape: TextShape::Blur {
                radius: 2.0,
                draws: vec![fill],
            },
            color: [1.0; 4],
            shadow: None,
        };
        let patch = plan(&draw, (3840, 2160)).expect("a patch");
        assert_eq!(patch.scale, 1);
        let page = first_page(std::slice::from_ref(&patch)).expect("a page");
        // its two textures (12 bytes a texel) fit the pool's budget, so the page is reused from frame to frame
        let bytes = u64::from(page.size.0) * u64::from(page.size.1) * 12;
        assert!(bytes <= super::super::BLUR_POOL_BYTES, "{bytes} bytes");
    }
}
