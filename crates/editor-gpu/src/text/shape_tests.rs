//! Pixel tests of the colour, bitmap and blurred text shapes, the cache key over them, and the timing of a frame of
//! blurred text.

use super::*;
use crate::device::Gpu;
use crate::pool::PooledTexture;
use editor_types::text::{ColorComposite, ColorExtend, TextImage};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

type Stop = editor_types::text::ColorStop;

const TIMER_MARKS: u32 = 4096;

/// GPU timestamps around every command buffer a painter submits: a pass that writes one when the buffer starts and
/// one that writes one when it ends.
pub(super) struct Timer {
    set: wgpu::QuerySet,
    target: PooledTexture,
    marks: u32,
}

impl Timer {
    fn new(device: &wgpu::Device) -> Self {
        Self {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("text timer"),
                ty: wgpu::QueryType::Timestamp,
                count: TIMER_MARKS,
            }),
            target: TexturePool::with_limits(0, 0).take(
                device,
                "text timer",
                (1, 1),
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::TextureUsages::RENDER_ATTACHMENT,
            ),
            marks: 0,
        }
    }

    pub(super) fn mark(&mut self, encoder: &mut wgpu::CommandEncoder, end: bool) {
        assert!(self.marks < TIMER_MARKS, "more marks than the timer holds");
        let index = self.marks;
        self.marks += 1;
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("text timer"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: self.target.view(),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: Some(wgpu::RenderPassTimestampWrites {
                query_set: &self.set,
                beginning_of_pass_write_index: (!end).then_some(index),
                end_of_pass_write_index: end.then_some(index),
            }),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    }

    /// The GPU time of each command buffer marked since the last call, in milliseconds.
    fn take(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<f64> {
        let count = self.marks;
        self.marks = 0;
        assert!(count.is_multiple_of(2), "a command buffer marked once");
        if count == 0 {
            return Vec::new();
        }
        let bytes = u64::from(count) * 8;
        let resolved = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("text timer resolve"),
            size: bytes,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("text timer read"),
            size: bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.resolve_query_set(&self.set, 0..count, &resolved, 0);
        encoder.copy_buffer_to_buffer(&resolved, 0, &read, 0, bytes);
        queue.submit([encoder.finish()]);
        let slice = read.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let data = slice.get_mapped_range().expect("range").to_vec();
        let ticks: Vec<u64> = data
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| u64::from_le_bytes(*c))
            .collect();
        let period = f64::from(queue.get_timestamp_period());
        ticks
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[begin, end]| end.saturating_sub(*begin) as f64 * period / 1e6)
            .collect()
    }
}

const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

fn gpu() -> (Gpu, Arc<AtomicUsize>) {
    let gpu = Gpu::new(true).expect("GPU");
    let errors = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&errors);
    gpu.device.on_uncaptured_error(Arc::new(move |e| {
        eprintln!("wgpu error: {e}");
        count.fetch_add(1, Ordering::Relaxed);
    }));
    (gpu, errors)
}

/// A painted picture read back premultiplied, row by row.
struct Pixels {
    width: u32,
    height: u32,
    texels: Vec<[f32; 4]>,
}

impl Pixels {
    fn at(&self, x: u32, y: u32) -> [f32; 4] {
        self.texels[(y * self.width + x) as usize]
    }

    fn alpha_sum(&self) -> f64 {
        self.texels.iter().map(|t| f64::from(t[3])).sum()
    }

    fn max_alpha_difference(&self, other: &Pixels) -> (f32, (u32, u32)) {
        let mut worst = (0.0f32, (0, 0));
        for (i, (a, b)) in self.texels.iter().zip(&other.texels).enumerate() {
            let d = (a[3] - b[3]).abs();
            if d > worst.0 {
                let i = i as u32;
                worst = (d, (i % self.width, i / self.width));
            }
        }
        worst
    }
}

/// Paints `draws` on an `Rgba32Float` painter (so the readback is exact) and reads the picture back.
fn paint(
    gpu: &Gpu,
    painter: &mut TextPainter,
    draws: Vec<TextDraw>,
    (width, height): (u32, u32),
) -> Pixels {
    assert_eq!(painter.pipelines.format, wgpu::TextureFormat::Rgba32Float);
    let picture = painter
        .paint(
            &gpu.device,
            &gpu.queue,
            &TextPaint { draws },
            (width, height),
        )
        .expect("paint");
    let row = (width * 16).div_ceil(256) * 256;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("text readback"),
        size: u64::from(row * height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: picture.level(0).texture(),
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let data = slice.get_mapped_range().expect("range").to_vec();
    let mut texels = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let at = (y * row + x * 16) as usize;
            let c: Vec<f32> = data[at..at + 16]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect();
            // the picture is straight: premultiply it back
            texels.push([c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]]);
        }
    }
    Pixels {
        width,
        height,
        texels,
    }
}

fn painter(gpu: &Gpu) -> TextPainter {
    TextPainter::new(&gpu.device, wgpu::TextureFormat::Rgba32Float)
}

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<PathVerb> {
    vec![
        PathVerb::Move([x0, y0]),
        PathVerb::Line([x1, y0]),
        PathVerb::Line([x1, y1]),
        PathVerb::Line([x0, y1]),
        PathVerb::Close,
    ]
}

/// An ellipse as four cubics, clockwise in canvas space (y down) when `clockwise`.
fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32, clockwise: bool) -> Vec<PathVerb> {
    const K: f32 = 0.552_284_8;
    let s = if clockwise { 1.0 } else { -1.0 };
    vec![
        PathVerb::Move([cx + rx, cy]),
        PathVerb::Cubic(
            [cx + rx, cy + s * K * ry],
            [cx + K * rx, cy + s * ry],
            [cx, cy + s * ry],
        ),
        PathVerb::Cubic(
            [cx - K * rx, cy + s * ry],
            [cx - rx, cy + s * K * ry],
            [cx - rx, cy],
        ),
        PathVerb::Cubic(
            [cx - rx, cy - s * K * ry],
            [cx - K * rx, cy - s * ry],
            [cx, cy - s * ry],
        ),
        PathVerb::Cubic(
            [cx + K * rx, cy - s * ry],
            [cx + rx, cy - s * K * ry],
            [cx + rx, cy],
        ),
        PathVerb::Close,
    ]
}

/// A glyph-like outline `h` pixels tall at (`x`, `y`): a ring and a stem (Latin), a grid of strokes (CJK), or a bowl,
/// a tail and dots (Arabic). Filled contours wind one way, as a font's do: where two opposite windings share an edge
/// inside a pixel, analytic coverage cancels along it (the Arabic bowl and tail meet on one).
fn glyph(kind: usize, x: f32, y: f32, h: f32) -> Vec<PathVerb> {
    let w = h * 0.8;
    let t = h * 0.1;
    let mut verbs = Vec::new();
    match kind % 3 {
        0 => {
            let (cx, cy) = (x + w * 0.4, y + h * 0.62);
            verbs.extend(ellipse(cx, cy, w * 0.36, h * 0.36, true));
            verbs.extend(ellipse(cx, cy, w * 0.36 - t, h * 0.36 - t, false));
            verbs.extend(rect(x + w * 0.66, y, x + w * 0.66 + t, y + h));
        }
        1 => {
            for k in 0..4 {
                let yy = y + h * (0.05 + 0.3 * k as f32);
                verbs.extend(rect(x, yy, x + w, yy + t * 0.8));
            }
            for k in 0..3 {
                let xx = x + w * (0.05 + 0.42 * k as f32);
                verbs.extend(rect(xx, y, xx + t * 0.8, y + h));
            }
            verbs.push(PathVerb::Move([x + w * 0.2, y + h * 0.4]));
            verbs.push(PathVerb::Quad(
                [x + w * 0.5, y + h * 0.5],
                [x + w * 0.8, y + h * 0.9],
            ));
            verbs.push(PathVerb::Line([x + w * 0.7, y + h * 0.95]));
            verbs.push(PathVerb::Quad(
                [x + w * 0.45, y + h * 0.6],
                [x + w * 0.15, y + h * 0.48],
            ));
            verbs.push(PathVerb::Close);
        }
        _ => {
            verbs.push(PathVerb::Move([x, y + h * 0.45]));
            verbs.push(PathVerb::Line([x + t, y + h * 0.45]));
            verbs.push(PathVerb::Cubic(
                [x + t, y + h * 0.7],
                [x + w - t, y + h * 0.7],
                [x + w - t, y + h * 0.3],
            ));
            verbs.push(PathVerb::Line([x + w, y + h * 0.3]));
            verbs.push(PathVerb::Cubic(
                [x + w, y + h * 0.85],
                [x, y + h * 0.85],
                [x, y + h * 0.45],
            ));
            verbs.push(PathVerb::Close);
            verbs.extend(rect(x + w - t, y, x + w, y + h * 0.3));
            verbs.extend(ellipse(x + w * 0.3, y + h * 0.15, t * 0.7, t * 0.7, true));
            verbs.extend(ellipse(x + w * 0.55, y + h * 0.15, t * 0.7, t * 0.7, true));
            verbs.extend(ellipse(x + w * 0.45, y + h * 0.95, t * 0.6, t * 0.6, true));
        }
    }
    verbs
}

fn fill(verbs: Vec<PathVerb>, color: [f32; 4]) -> TextDraw {
    TextDraw {
        shape: TextShape::Fill(verbs),
        color,
        shadow: None,
    }
}

fn blurred_group(radius: f32, draws: Vec<TextDraw>, alpha: f32) -> TextDraw {
    TextDraw {
        shape: TextShape::Blur { radius, draws },
        color: [1.0, 1.0, 1.0, alpha],
        shadow: None,
    }
}

fn close(a: [f32; 4], b: [f32; 4], tolerance: f32) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= tolerance)
}

/// What 8-bit storage moves a blurred value by when two paths are compared: half a step for each rounding in either.
/// A shadow rounds its coverage and its result; a blurred group at full resolution its coverage and its blurred slot
/// (laid texel for texel, so the picture adds none).
const EIGHT_BIT: f32 = 2.0 / 255.0;
/// A decimated group's slot is upsampled between texels, so the picture rounds it once more.
const EIGHT_BIT_DECIMATED: f32 = 2.5 / 255.0;

#[test]
fn blur_of_one_fill_matches_its_shadow_at_full_resolution() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let size = (256, 256);
    let shape = glyph(0, 80.0, 70.0, 110.0);
    for radius in [0.5f32, 2.0, 5.0, 9.0, 11.5] {
        assert_eq!(blur::decimation(radius / 2.0), 1);
        let blurred = paint(
            &gpu,
            &mut painter,
            vec![blurred_group(radius, vec![fill(shape.clone(), WHITE)], 1.0)],
            size,
        );
        let shadow = paint(
            &gpu,
            &mut painter,
            vec![TextDraw {
                shape: TextShape::Fill(shape.clone()),
                color: WHITE,
                shadow: Some(Shadow {
                    blur: radius,
                    offset: [0.0, 0.0],
                }),
            }],
            size,
        );
        let (worst, at) = blurred.max_alpha_difference(&shadow);
        eprintln!("radius {radius}: largest alpha difference {worst} at {at:?}");
        // the same coverage, blurred by the same discrete kernel: only the 8-bit storage differs
        assert!(
            worst <= EIGHT_BIT,
            "radius {radius}: {worst} at {at:?} (limit {EIGHT_BIT})"
        );
    }
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

#[test]
fn blur_of_one_fill_matches_its_shadow_when_decimated() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let size = (320, 320);
    let shape = glyph(1, 110.0, 100.0, 120.0);
    for radius in [12.0f32, 17.0, 24.0, 40.0] {
        let scale = blur::decimation(radius / 2.0);
        assert!(scale > 1);
        let blurred = paint(
            &gpu,
            &mut painter,
            vec![blurred_group(radius, vec![fill(shape.clone(), WHITE)], 1.0)],
            size,
        );
        let shadow = paint(
            &gpu,
            &mut painter,
            vec![TextDraw {
                shape: TextShape::Fill(shape.clone()),
                color: WHITE,
                shadow: Some(Shadow {
                    blur: radius,
                    offset: [0.0, 0.0],
                }),
            }],
            size,
        );
        let (worst, at) = blurred.max_alpha_difference(&shadow);
        let limit = EIGHT_BIT_DECIMATED + blur::DECIMATION_ERROR;
        eprintln!("radius {radius} at 1/{scale}: largest alpha difference {worst} at {at:?}");
        assert!(
            worst <= limit,
            "radius {radius}: {worst} at {at:?} (limit {limit})"
        );
    }
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

#[test]
fn blur_conserves_coverage() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let size = (256, 256);
    let shape = glyph(2, 70.0, 60.0, 120.0);
    let plain = paint(&gpu, &mut painter, vec![fill(shape.clone(), WHITE)], size);
    // full resolution, both sides of each band start (1/2 from 12, 1/4 from 24), and deep in the 1/4 band
    for radius in [3.0f32, 9.0, 11.9, 12.0, 16.0, 20.0, 23.9, 24.0, 40.0] {
        let blurred = paint(
            &gpu,
            &mut painter,
            vec![blurred_group(radius, vec![fill(shape.clone(), WHITE)], 1.0)],
            size,
        );
        // the blur keeps the coverage exactly (normalised taps, linear upsampling), so only rounding moves it: half an
        // 8-bit step at most for each pixel either picture leaves between empty and opaque, and the half-float
        // intermediate's relative precision on the whole
        let fractional =
            |p: &Pixels| p.texels.iter().filter(|t| t[3] > 0.0 && t[3] < 1.0).count() as f64;
        let (sum, expected) = (blurred.alpha_sum(), plain.alpha_sum());
        let limit =
            (fractional(&blurred) + fractional(&plain)) * 0.5 / 255.0 + expected * 2f64.powi(-11);
        eprintln!("radius {radius}: coverage {sum} against {expected} (limit {limit})");
        assert!((sum - expected).abs() <= limit);
    }
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

/// `count` texels' alpha from row `at[1]` of `texture` (`Rgba32Float`), starting at column `at[0]`.
fn read_row(gpu: &Gpu, texture: &wgpu::Texture, at: [u32; 2], count: u32) -> Vec<f32> {
    let row = (count * 16).div_ceil(256) * 256;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("text row readback"),
        size: u64::from(row),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: at[0],
                y: at[1],
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(1),
            },
        },
        wgpu::Extent3d {
            width: count,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let data = slice.get_mapped_range().expect("range").to_vec();
    data.as_chunks::<16>().0[..count as usize]
        .iter()
        .map(|texel| f32::from_le_bytes([texel[12], texel[13], texel[14], texel[15]]))
        .collect()
}

/// A group covering a 4K canvas is blurred at full resolution, on a page as tall as its slot: across the canvas's
/// left edge its alpha is the shadow kernel's (sigma 1, three taps a side) summed over the covered side.
#[test]
fn a_group_covering_a_4k_canvas_is_blurred_on_one_tall_page() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let (width, height) = (3840u32, 2160u32);
    let group = blurred_group(
        2.0,
        vec![fill(rect(0.0, 0.0, width as f32, height as f32), WHITE)],
        1.0,
    );
    let patch = blur::plan(&group, (width, height)).expect("a patch");
    assert_eq!(patch.scale, 1);
    let picture = painter
        .paint(
            &gpu.device,
            &gpu.queue,
            &TextPaint {
                draws: vec![group.clone()],
            },
            (width, height),
        )
        .expect("paint");
    let alphas = read_row(&gpu, picture.level(0).texture(), [0, height / 2], 16);
    let weights: Vec<f32> = (0..=3).map(|i| (-((i * i) as f32) / 2.0).exp()).collect();
    let total = weights[0] + 2.0 * weights[1..].iter().sum::<f32>();
    for (k, alpha) in alphas.iter().enumerate() {
        let expected = (-3i32..=3)
            .filter(|i| k as i32 + i >= 0)
            .map(|i| weights[i.unsigned_abs() as usize])
            .sum::<f32>()
            / total;
        assert!(
            (alpha - expected).abs() <= EIGHT_BIT,
            "texel {k}: {alpha} against {expected}"
        );
    }
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

#[test]
fn blurred_groups_keep_their_place_in_the_draw_order() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let red = [1.0, 0.0, 0.0, 1.0];
    let green = [0.0, 1.0, 0.0, 1.0];
    let blue = [0.0, 0.0, 1.0, 1.0];
    let pixels = paint(
        &gpu,
        &mut painter,
        vec![
            fill(rect(10.0, 10.0, 70.0, 70.0), red),
            blurred_group(4.0, vec![fill(rect(40.0, 40.0, 110.0, 110.0), green)], 1.0),
            fill(rect(80.0, 80.0, 120.0, 120.0), blue),
        ],
        (128, 128),
    );
    // the blurred square covers the sharp one under it and goes under the one drawn after it
    assert!(
        close(pixels.at(60, 60), green, EIGHT_BIT),
        "{:?}",
        pixels.at(60, 60)
    );
    assert!(
        close(pixels.at(95, 95), blue, EIGHT_BIT),
        "{:?}",
        pixels.at(95, 95)
    );
    assert!(
        close(pixels.at(20, 20), red, EIGHT_BIT),
        "{:?}",
        pixels.at(20, 20)
    );
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

#[test]
fn radius_zero_draws_the_group_plainly() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let red = [1.0, 0.0, 0.0, 1.0];
    let green = [0.0, 1.0, 0.0, 1.0];
    let children = vec![
        fill(glyph(0, 10.0, 10.0, 80.0), red),
        fill(rect(40.0, 40.0, 100.0, 100.0), green),
    ];
    let plain = paint(&gpu, &mut painter, children.clone(), (128, 128));
    let group = paint(
        &gpu,
        &mut painter,
        vec![blurred_group(0.0, children.clone(), 1.0)],
        (128, 128),
    );
    assert_eq!(plain.texels, group.texels);
    // faded, the group fades as one: the green square still hides the red ring under it
    let faded = paint(
        &gpu,
        &mut painter,
        vec![blurred_group(0.0, children, 0.5)],
        (128, 128),
    );
    let half_green = [0.0, 0.5, 0.0, 0.5];
    assert!(
        close(faded.at(56, 62), half_green, EIGHT_BIT),
        "{:?}",
        faded.at(56, 62)
    );
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

#[test]
fn blurred_groups_side_by_side_do_not_bleed_into_each_other() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let red = [1.0, 0.0, 0.0, 1.0];
    let blue = [0.0, 0.0, 1.0, 1.0];
    let pixels = paint(
        &gpu,
        &mut painter,
        vec![
            blurred_group(10.0, vec![fill(rect(20.0, 20.0, 60.0, 100.0), red)], 1.0),
            blurred_group(10.0, vec![fill(rect(180.0, 20.0, 220.0, 100.0), blue)], 0.5),
        ],
        (256, 128),
    );
    for y in 0..pixels.height {
        for x in 0..pixels.width {
            let [r, _, b, a] = pixels.at(x, y);
            // the red group reaches 3 sigma (15 px) past its square; the blue one too
            if x < 120 {
                assert!(b == 0.0, "blue at ({x}, {y})");
            } else {
                assert!(r == 0.0, "red at ({x}, {y})");
            }
            if !(5..=235).contains(&x) || y > 118 {
                assert!(
                    a <= 1.0 / 255.0,
                    "coverage {a} beyond the blur at ({x}, {y})"
                );
            }
        }
    }
    // the second group's alpha fades its blur
    let [_, _, b, a] = pixels.at(200, 60);
    assert!((a - 0.5).abs() <= EIGHT_BIT && (b - 0.5).abs() <= EIGHT_BIT);
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

#[test]
fn a_run_of_blurred_groups_larger_than_a_page_keeps_its_order() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let (cols, rows) = (15u32, 10u32);
    let colour = |i: u32| [(i % 10) as f32 / 9.0, (i / 10) as f32 / 14.0, 0.5, 1.0];
    let draws: Vec<TextDraw> = (0..cols * rows)
        .map(|i| {
            let (x, y) = (
                20.0 + 100.0 * (i % cols) as f32,
                20.0 + 100.0 * (i / cols) as f32,
            );
            blurred_group(
                11.0,
                vec![fill(rect(x, y, x + 200.0, y + 200.0), colour(i))],
                1.0,
            )
        })
        .collect();
    let canvas = (1640, 1140);
    let patches: Vec<blur::Patch<'_>> =
        draws.iter().filter_map(|d| blur::plan(d, canvas)).collect();
    let first = blur::first_page(&patches).expect("a page").count;
    assert!(
        first < patches.len(),
        "the run fits one page: it tests nothing"
    );
    let pixels = paint(&gpu, &mut painter, draws, canvas);
    for i in 0..cols * rows {
        // only earlier groups also cover this point, which is farther than 3 sigma inside group i
        let (x, y) = (20 + 100 * (i % cols) + 50, 20 + 100 * (i / cols) + 50);
        assert!(
            close(pixels.at(x, y), colour(i), EIGHT_BIT),
            "group {i}: {:?} against {:?}",
            pixels.at(x, y),
            colour(i)
        );
    }
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

#[test]
fn nested_blurs_and_shadows_inside_a_blur_are_drawn_flat() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let red = [1.0, 0.0, 0.0, 1.0];
    let blue = [0.0, 0.0, 1.0, 0.6];
    let nested = vec![
        TextDraw {
            shape: TextShape::Fill(rect(20.0, 20.0, 60.0, 60.0)),
            color: red,
            shadow: Some(Shadow {
                blur: 8.0,
                offset: [5.0, 5.0],
            }),
        },
        blurred_group(30.0, vec![fill(rect(50.0, 50.0, 100.0, 100.0), blue)], 1.0),
    ];
    let flat = vec![
        fill(rect(20.0, 20.0, 60.0, 60.0), red),
        fill(rect(50.0, 50.0, 100.0, 100.0), blue),
    ];
    let a = paint(
        &gpu,
        &mut painter,
        vec![blurred_group(6.0, nested, 1.0)],
        (128, 128),
    );
    let b = paint(
        &gpu,
        &mut painter,
        vec![blurred_group(6.0, flat, 1.0)],
        (128, 128),
    );
    assert_eq!(a.texels, b.texels);
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

#[test]
fn a_shadow_on_a_blurred_group_is_its_draws_blurred_by_both() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let shape = rect(60.0, 60.0, 140.0, 140.0);
    let offset = [6.0, -4.0];
    let a = paint(
        &gpu,
        &mut painter,
        vec![TextDraw {
            shape: TextShape::Blur {
                radius: 6.0,
                draws: vec![fill(shape.clone(), WHITE)],
            },
            color: [0.2, 0.3, 0.4, 0.8],
            shadow: Some(Shadow { blur: 8.0, offset }),
        }],
        (200, 200),
    );
    let b = paint(
        &gpu,
        &mut painter,
        vec![TextDraw {
            shape: TextShape::Fill(shape),
            color: [0.2, 0.3, 0.4, 0.8],
            shadow: Some(Shadow { blur: 10.0, offset }),
        }],
        (200, 200),
    );
    assert_eq!(a.texels, b.texels);
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

fn colour_glyph(ops: Vec<ColorOp>, alpha: f32) -> TextDraw {
    TextDraw {
        shape: TextShape::Color(ops),
        color: [0.0, 0.0, 0.0, alpha],
        shadow: None,
    }
}

fn solid(c: [f32; 4]) -> ColorOp {
    ColorOp::Fill(ColorBrush::Solid(c))
}

/// The gradients' look-up tables have 256 entries for two stops, read nearest, and the result is stored in 8 bits.
const RAMP: f32 = 3.0 / 255.0;

#[test]
fn colour_fills_are_clipped_by_nested_outlines() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let red = [1.0, 0.0, 0.0, 1.0];
    let pixels = paint(
        &gpu,
        &mut painter,
        vec![colour_glyph(
            vec![
                ColorOp::PushClip(rect(10.0, 10.0, 70.0, 70.0)),
                ColorOp::PushClip(rect(40.0, 40.0, 100.0, 100.0)),
                solid(red),
                ColorOp::PopClip,
                ColorOp::PopClip,
                ColorOp::PushClip(rect(100.0, 10.0, 120.0, 30.0)),
                solid([0.0, 0.0, 1.0, 1.0]),
                ColorOp::PopClip,
            ],
            1.0,
        )],
        (128, 128),
    );
    assert!(close(pixels.at(55, 55), red, EIGHT_BIT));
    assert_eq!(pixels.at(20, 20)[3], 0.0, "inside the outer clip only");
    assert_eq!(pixels.at(90, 90)[3], 0.0, "inside the inner clip only");
    assert_eq!(pixels.at(5, 5)[3], 0.0);
    assert!(close(pixels.at(110, 20), [0.0, 0.0, 1.0, 1.0], EIGHT_BIT));
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

fn ramp() -> Vec<Stop> {
    vec![
        Stop {
            offset: 0.0,
            color: [0.0, 0.0, 0.0, 1.0],
        },
        Stop {
            offset: 1.0,
            color: [1.0, 0.0, 0.0, 1.0],
        },
    ]
}

fn extended(t: f32, extend: ColorExtend) -> f32 {
    match extend {
        ColorExtend::Pad => t.clamp(0.0, 1.0),
        ColorExtend::Repeat => t - t.floor(),
        ColorExtend::Reflect => {
            let m = t.rem_euclid(2.0);
            if m > 1.0 { 2.0 - m } else { m }
        }
    }
}

fn glyph_with(brush: ColorBrush) -> TextDraw {
    colour_glyph(
        vec![
            ColorOp::PushClip(rect(0.0, 0.0, 128.0, 128.0)),
            ColorOp::Fill(brush),
            ColorOp::PopClip,
        ],
        1.0,
    )
}

#[test]
fn linear_gradients_extend_and_map_through_their_transform() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    for extend in [ColorExtend::Pad, ColorExtend::Repeat, ColorExtend::Reflect] {
        // brush space scaled by 2 and moved 10 px right: the ramp runs from x = 20 to x = 60 on the canvas
        let pixels = paint(
            &gpu,
            &mut painter,
            vec![glyph_with(ColorBrush::Linear {
                p0: [5.0, 0.0],
                p1: [25.0, 0.0],
                stops: ramp(),
                extend,
                transform: [2.0, 0.0, 0.0, 2.0, 10.0, 0.0],
            })],
            (128, 128),
        );
        for x in [5u32, 14, 30, 41, 58, 70, 90, 110] {
            let t = (x as f32 + 0.5 - 20.0) / 40.0;
            let expected = extended(t, extend);
            let got = pixels.at(x, 64);
            assert!(
                (got[0] - expected).abs() <= RAMP && got[3] == 1.0,
                "{extend:?} at x = {x}: {got:?}, expected red {expected}"
            );
        }
    }
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

#[test]
fn radial_gradients_extend_from_their_centre() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    for extend in [ColorExtend::Pad, ColorExtend::Repeat, ColorExtend::Reflect] {
        let pixels = paint(
            &gpu,
            &mut painter,
            vec![glyph_with(ColorBrush::Radial {
                c0: [64.0, 64.0],
                r0: 0.0,
                c1: [64.0, 64.0],
                r1: 40.0,
                stops: ramp(),
                extend,
                transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            })],
            (128, 128),
        );
        for (x, y) in [
            (64u32, 64u32),
            (84, 64),
            (64, 30),
            (100, 100),
            (120, 64),
            (5, 5),
        ] {
            let (dx, dy) = (x as f32 + 0.5 - 64.0, y as f32 + 0.5 - 64.0);
            let expected = extended(dx.hypot(dy) / 40.0, extend);
            let got = pixels.at(x, y);
            assert!(
                (got[0] - expected).abs() <= RAMP,
                "{extend:?} at ({x}, {y}): {got:?}, expected red {expected}"
            );
        }
    }
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

#[test]
fn sweep_gradients_turn_counter_clockwise_in_the_fonts_y_up_space() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    // brush space is the font's, y up: the transform flips it onto the canvas, centred on (64, 64)
    let flip = [1.0, 0.0, 0.0, -1.0, 0.0, 128.0];
    let cases = [
        // (start, end, extend): a start below 0, and an end below the start (the sweep turns clockwise)
        (0.0f32, 90.0f32, ColorExtend::Pad),
        (-90.0, 270.0, ColorExtend::Pad),
        (0.0, 180.0, ColorExtend::Repeat),
        (0.0, 120.0, ColorExtend::Reflect),
        (90.0, 0.0, ColorExtend::Pad),
    ];
    for (start, end, extend) in cases {
        let pixels = paint(
            &gpu,
            &mut painter,
            vec![glyph_with(ColorBrush::Sweep {
                center: [64.0, 64.0],
                start_angle: start,
                end_angle: end,
                stops: ramp(),
                extend,
                transform: flip,
            })],
            (128, 128),
        );
        for degrees in [20.0f32, 45.0, 70.0, 135.0, 200.0, 250.0, 300.0, 340.0] {
            // a point 30 px from the centre at this angle, counter-clockwise from +x with y up
            let (s, c) = degrees.to_radians().sin_cos();
            let (bx, by) = (64.0 + 30.0 * c, 64.0 + 30.0 * s);
            let (x, y) = (bx.floor() as u32, (128.0 - by).floor() as u32);
            // the angle of that pixel's centre, as the gradient sees it
            let (cx, cy) = (x as f32 + 0.5 - 64.0, 128.0 - (y as f32 + 0.5) - 64.0);
            let angle = cy.atan2(cx).to_degrees().rem_euclid(360.0);
            let expected = extended((angle - start) / (end - start), extend);
            let got = pixels.at(x, y);
            assert!(
                (got[0] - expected).abs() <= RAMP,
                "sweep {start}..{end} {extend:?} at {degrees} degrees ({x}, {y}): {got:?}, expected red {expected}"
            );
        }
    }
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

#[test]
fn composite_layers_reach_only_the_glyphs_own_paint() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let blue = [0.0, 0.0, 1.0, 1.0];
    let red = [1.0, 0.0, 0.0, 1.0];
    let green = [0.0, 1.0, 0.0, 1.0];
    let under = fill(rect(0.0, 0.0, 128.0, 128.0), blue);
    // a red square with a hole cut by a destination-out layer
    let holed = paint(
        &gpu,
        &mut painter,
        vec![
            under.clone(),
            colour_glyph(
                vec![
                    ColorOp::PushClip(rect(20.0, 20.0, 100.0, 100.0)),
                    solid(red),
                    ColorOp::PopClip,
                    ColorOp::PushLayer(ColorComposite::DestOut),
                    ColorOp::PushClip(rect(50.0, 50.0, 70.0, 70.0)),
                    solid(WHITE),
                    ColorOp::PopClip,
                    ColorOp::PopLayer,
                ],
                1.0,
            ),
        ],
        (128, 128),
    );
    assert!(close(holed.at(30, 30), red, EIGHT_BIT));
    assert!(
        close(holed.at(60, 60), blue, EIGHT_BIT),
        "the hole shows what is under the glyph"
    );
    assert!(close(holed.at(10, 10), blue, EIGHT_BIT));
    // source-in: the source where the backdrop was, nothing elsewhere
    let kept = paint(
        &gpu,
        &mut painter,
        vec![
            under,
            colour_glyph(
                vec![
                    ColorOp::PushClip(rect(20.0, 20.0, 80.0, 80.0)),
                    solid(green),
                    ColorOp::PopClip,
                    ColorOp::PushLayer(ColorComposite::SrcIn),
                    ColorOp::PushClip(rect(50.0, 50.0, 110.0, 110.0)),
                    solid(red),
                    ColorOp::PopClip,
                    ColorOp::PopLayer,
                ],
                1.0,
            ),
        ],
        (128, 128),
    );
    assert!(close(kept.at(65, 65), red, EIGHT_BIT));
    assert!(
        close(kept.at(30, 30), blue, EIGHT_BIT),
        "the backdrop alone is gone"
    );
    assert!(
        close(kept.at(95, 95), blue, EIGHT_BIT),
        "the source alone is gone"
    );
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

#[test]
fn every_composite_mode_and_unbalanced_ops_draw_without_errors() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let modes = [
        ColorComposite::Clear,
        ColorComposite::Src,
        ColorComposite::Dest,
        ColorComposite::SrcOver,
        ColorComposite::DestOver,
        ColorComposite::SrcIn,
        ColorComposite::DestIn,
        ColorComposite::SrcOut,
        ColorComposite::DestOut,
        ColorComposite::SrcAtop,
        ColorComposite::DestAtop,
        ColorComposite::Xor,
        ColorComposite::Plus,
        ColorComposite::Screen,
        ColorComposite::Overlay,
        ColorComposite::Darken,
        ColorComposite::Lighten,
        ColorComposite::ColorDodge,
        ColorComposite::ColorBurn,
        ColorComposite::HardLight,
        ColorComposite::SoftLight,
        ColorComposite::Difference,
        ColorComposite::Exclusion,
        ColorComposite::Multiply,
        ColorComposite::Hue,
        ColorComposite::Saturation,
        ColorComposite::Color,
        ColorComposite::Luminosity,
    ];
    let mut draws: Vec<TextDraw> = modes
        .iter()
        .enumerate()
        .map(|(i, mode)| {
            let x = (i % 7) as f32 * 18.0;
            let y = (i / 7) as f32 * 18.0;
            colour_glyph(
                vec![
                    ColorOp::PushClip(rect(x, y, x + 12.0, y + 12.0)),
                    solid([0.8, 0.4, 0.2, 0.9]),
                    ColorOp::PushLayer(*mode),
                    ColorOp::PushClip(rect(x + 4.0, y + 4.0, x + 16.0, y + 16.0)),
                    solid([0.1, 0.5, 0.9, 0.7]),
                    ColorOp::PopClip,
                    ColorOp::PopLayer,
                    ColorOp::PopClip,
                ],
                0.8,
            )
        })
        .collect();
    // pops with nothing open, pushes never closed, empty and degenerate brushes
    draws.push(colour_glyph(
        vec![
            ColorOp::PopClip,
            ColorOp::PopLayer,
            ColorOp::PushLayer(ColorComposite::Multiply),
            ColorOp::PushClip(rect(100.0, 100.0, 120.0, 120.0)),
            ColorOp::PopLayer,
            ColorOp::Fill(ColorBrush::Linear {
                p0: [0.0, 0.0],
                p1: [0.0, 0.0],
                stops: Vec::new(),
                extend: ColorExtend::Pad,
                transform: [0.0; 6],
            }),
            ColorOp::Fill(ColorBrush::Sweep {
                center: [110.0, 110.0],
                start_angle: f32::NAN,
                end_angle: 10.0,
                stops: vec![Stop {
                    offset: 2.0,
                    color: WHITE,
                }],
                extend: ColorExtend::Repeat,
                transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            }),
            ColorOp::PushClip(Vec::new()),
            solid(WHITE),
        ],
        1.0,
    ));
    let _ = paint(&gpu, &mut painter, draws, (128, 128));
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

#[test]
fn a_faded_colour_glyph_fades_as_one_picture() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let pixels = paint(
        &gpu,
        &mut painter,
        vec![colour_glyph(
            vec![
                ColorOp::PushClip(rect(10.0, 10.0, 70.0, 70.0)),
                solid([1.0, 0.0, 0.0, 1.0]),
                ColorOp::PopClip,
                ColorOp::PushClip(rect(40.0, 40.0, 100.0, 100.0)),
                solid([0.0, 0.0, 1.0, 1.0]),
                ColorOp::PopClip,
            ],
            0.5,
        )],
        (128, 128),
    );
    // where the fills overlap the top one shows at the glyph's alpha, not the two blended
    assert!(
        close(pixels.at(55, 55), [0.0, 0.0, 0.5, 0.5], EIGHT_BIT),
        "{:?}",
        pixels.at(55, 55)
    );
    assert!(close(pixels.at(20, 20), [0.5, 0.0, 0.0, 0.5], EIGHT_BIT));
    // one fill alone takes the alpha on its colour
    let single = paint(
        &gpu,
        &mut painter,
        vec![colour_glyph(
            vec![
                ColorOp::PushClip(rect(10.0, 10.0, 70.0, 70.0)),
                solid([0.0, 1.0, 0.0, 0.8]),
                ColorOp::PopClip,
            ],
            0.5,
        )],
        (128, 128),
    );
    assert!(
        close(single.at(40, 40), [0.0, 0.4, 0.0, 0.4], EIGHT_BIT),
        "{:?}",
        single.at(40, 40)
    );
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

/// A 4 x 4 bitmap: red, green, blue and half-transparent white quadrants, premultiplied.
fn quadrants(id: u64) -> Arc<TextImage> {
    let mut rgba = Vec::new();
    for y in 0..4 {
        for x in 0..4 {
            rgba.extend_from_slice(match (x < 2, y < 2) {
                (true, true) => &[255u8, 0, 0, 255],
                (false, true) => &[0, 255, 0, 255],
                (true, false) => &[0, 0, 255, 255],
                (false, false) => &[128, 128, 128, 128],
            });
        }
    }
    Arc::new(TextImage {
        id,
        width: 4,
        height: 4,
        rgba,
    })
}

fn bitmap(image: Arc<TextImage>, transform: [f32; 6], alpha: f32) -> TextDraw {
    TextDraw {
        shape: TextShape::Image { image, transform },
        color: [1.0, 1.0, 1.0, alpha],
        shadow: None,
    }
}

#[test]
fn bitmap_glyphs_are_placed_through_their_transform() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let image = quadrants(7);
    let half_white = [128.0 / 255.0; 4];
    // moved by whole pixels: each texel lands on one pixel
    let moved = paint(
        &gpu,
        &mut painter,
        vec![bitmap(image.clone(), [1.0, 0.0, 0.0, 1.0, 10.0, 20.0], 1.0)],
        (64, 64),
    );
    assert!(close(moved.at(10, 20), [1.0, 0.0, 0.0, 1.0], EIGHT_BIT));
    assert!(close(moved.at(13, 20), [0.0, 1.0, 0.0, 1.0], EIGHT_BIT));
    assert!(close(moved.at(10, 23), [0.0, 0.0, 1.0, 1.0], EIGHT_BIT));
    assert!(close(moved.at(13, 23), half_white, EIGHT_BIT));
    assert_eq!(moved.at(9, 20)[3], 0.0);
    assert_eq!(moved.at(14, 24)[3], 0.0);
    // scaled 8 times: quadrants 16 px wide, blended bilinearly across their seams
    let scaled = paint(
        &gpu,
        &mut painter,
        vec![bitmap(image.clone(), [8.0, 0.0, 0.0, 8.0, 32.0, 16.0], 1.0)],
        (128, 128),
    );
    assert!(close(scaled.at(36, 20), [1.0, 0.0, 0.0, 1.0], EIGHT_BIT));
    assert!(close(scaled.at(59, 20), [0.0, 1.0, 0.0, 1.0], EIGHT_BIT));
    assert!(close(scaled.at(36, 43), [0.0, 0.0, 1.0, 1.0], EIGHT_BIT));
    assert!(close(scaled.at(59, 43), half_white, EIGHT_BIT));
    let seam = scaled.at(47, 20);
    assert!(
        seam[0] > 0.2 && seam[0] < 0.8 && seam[1] > 0.2 && seam[1] < 0.8,
        "bilinear at the seam: {seam:?}"
    );
    assert_eq!(scaled.at(20, 20)[3], 0.0);
    assert_eq!(scaled.at(70, 30)[3], 0.0);
    // the draw's alpha multiplies the pixels
    let faded = paint(
        &gpu,
        &mut painter,
        vec![bitmap(image, [8.0, 0.0, 0.0, 8.0, 32.0, 16.0], 0.5)],
        (128, 128),
    );
    assert!(
        close(faded.at(36, 20), [0.5, 0.0, 0.0, 0.5], EIGHT_BIT),
        "{:?}",
        faded.at(36, 20)
    );
    assert!(close(
        faded.at(59, 43),
        half_white.map(|v| v * 0.5),
        EIGHT_BIT
    ));
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

#[test]
fn bitmap_glyphs_upload_once_and_stay_bounded() {
    let (gpu, errors) = gpu();
    let mut painter = painter(&gpu);
    let image = quadrants(11);
    for frame in 0..5 {
        // a playing title: the bitmap moves, so every frame paints a new picture
        let x = 4.0 + frame as f32;
        let _ = paint(
            &gpu,
            &mut painter,
            vec![
                bitmap(image.clone(), [2.0, 0.0, 0.0, 2.0, x, 4.0], 1.0),
                bitmap(image.clone(), [2.0, 0.0, 0.0, 2.0, x + 20.0, 4.0], 1.0),
            ],
            (64, 64),
        );
    }
    assert_eq!(painter.images.uploads, 1);
    let _ = paint(
        &gpu,
        &mut painter,
        vec![bitmap(quadrants(12), [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], 1.0)],
        (64, 64),
    );
    assert_eq!(painter.images.uploads, 2);
    // broken bitmaps are skipped
    let broken = Arc::new(TextImage {
        id: 13,
        width: 3,
        height: 3,
        rgba: vec![255; 8],
    });
    let _ = paint(
        &gpu,
        &mut painter,
        vec![bitmap(broken, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], 1.0)],
        (64, 64),
    );
    assert_eq!(painter.images.uploads, 2);
    // many glyphs: the oldest go
    let many: Vec<TextDraw> = (0..600u64)
        .map(|i| {
            let image = Arc::new(TextImage {
                id: 1000 + i,
                width: 1,
                height: 1,
                rgba: vec![255, 255, 255, 255],
            });
            bitmap(
                image,
                [1.0, 0.0, 0.0, 1.0, (i % 64) as f32, (i / 64) as f32],
                1.0,
            )
        })
        .collect();
    let _ = paint(&gpu, &mut painter, many, (64, 64));
    assert!(painter.images.len() <= 512);
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

#[test]
fn the_cache_key_covers_every_field_of_the_new_shapes() {
    let linear = ColorBrush::Linear {
        p0: [1.0, 2.0],
        p1: [3.0, 4.0],
        stops: vec![
            Stop {
                offset: 0.0,
                color: [0.1, 0.2, 0.3, 0.4],
            },
            Stop {
                offset: 1.0,
                color: [0.5, 0.6, 0.7, 0.8],
            },
        ],
        extend: ColorExtend::Pad,
        transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    };
    let radial = ColorBrush::Radial {
        c0: [1.0, 2.0],
        r0: 3.0,
        c1: [4.0, 5.0],
        r1: 6.0,
        stops: vec![Stop {
            offset: 0.5,
            color: WHITE,
        }],
        extend: ColorExtend::Repeat,
        transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    };
    let sweep = ColorBrush::Sweep {
        center: [1.0, 2.0],
        start_angle: 10.0,
        end_angle: 20.0,
        stops: Vec::new(),
        extend: ColorExtend::Reflect,
        transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    };
    let ops = vec![
        ColorOp::PushClip(rect(0.0, 0.0, 10.0, 10.0)),
        ColorOp::PushLayer(ColorComposite::Multiply),
        ColorOp::Fill(ColorBrush::Solid([0.1, 0.2, 0.3, 0.4])),
        ColorOp::Fill(linear),
        ColorOp::Fill(radial),
        ColorOp::Fill(sweep),
        ColorOp::PopLayer,
        ColorOp::PopClip,
    ];
    let image = Arc::new(TextImage {
        id: 5,
        width: 2,
        height: 3,
        rgba: vec![0; 24],
    });
    let base = TextPaint {
        draws: vec![
            colour_glyph(ops, 1.0),
            bitmap(image, [1.0, 0.0, 0.0, 1.0, 2.0, 3.0], 1.0),
            blurred_group(
                4.0,
                vec![
                    fill(rect(0.0, 0.0, 5.0, 5.0), WHITE),
                    blurred_group(2.0, vec![fill(rect(1.0, 1.0, 2.0, 2.0), WHITE)], 1.0),
                ],
                1.0,
            ),
        ],
    };
    let key = |paint: &TextPaint| hash_paint(paint, 64, 64, wgpu::TextureFormat::Rgba16Float);
    assert_eq!(key(&base), key(&base.clone()));
    fn ops_of(paint: &mut TextPaint) -> &mut Vec<ColorOp> {
        match &mut paint.draws[0].shape {
            TextShape::Color(ops) => ops,
            _ => unreachable!(),
        }
    }
    fn brush_of(paint: &mut TextPaint, i: usize) -> &mut ColorBrush {
        match &mut ops_of(paint)[i] {
            ColorOp::Fill(brush) => brush,
            _ => unreachable!(),
        }
    }
    fn bitmap_of(paint: &mut TextPaint) -> (&mut Arc<TextImage>, &mut [f32; 6]) {
        match &mut paint.draws[1].shape {
            TextShape::Image { image, transform } => (image, transform),
            _ => unreachable!(),
        }
    }
    fn group_of(paint: &mut TextPaint) -> (&mut f32, &mut Vec<TextDraw>) {
        match &mut paint.draws[2].shape {
            TextShape::Blur { radius, draws } => (radius, draws),
            _ => unreachable!(),
        }
    }
    fn rebuilt(paint: &mut TextPaint, change: impl FnOnce(&mut TextImage)) {
        let slot = bitmap_of(paint).0;
        let mut image = (**slot).clone();
        change(&mut image);
        *slot = Arc::new(image);
    }
    type Change = Box<dyn Fn(&mut TextPaint)>;
    let changes: Vec<(&str, Change)> = vec![
        (
            "clip outline",
            Box::new(|p: &mut TextPaint| {
                if let ColorOp::PushClip(v) = &mut ops_of(p)[0] {
                    v[1] = PathVerb::Line([11.0, 0.0]);
                }
            }),
        ),
        (
            "composite",
            Box::new(|p: &mut TextPaint| ops_of(p)[1] = ColorOp::PushLayer(ColorComposite::Screen)),
        ),
        (
            "solid colour",
            Box::new(|p: &mut TextPaint| *brush_of(p, 2) = ColorBrush::Solid([0.1, 0.2, 0.3, 0.5])),
        ),
        (
            "op order",
            Box::new(|p: &mut TextPaint| ops_of(p).swap(6, 7)),
        ),
        (
            "extra op",
            Box::new(|p: &mut TextPaint| ops_of(p).push(ColorOp::PopClip)),
        ),
        (
            "linear p0",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Linear { p0, .. } = brush_of(p, 3) {
                    p0[0] = 9.0;
                }
            }),
        ),
        (
            "linear p1",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Linear { p1, .. } = brush_of(p, 3) {
                    p1[1] = 9.0;
                }
            }),
        ),
        (
            "stop offset",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Linear { stops, .. } = brush_of(p, 3) {
                    stops[1].offset = 0.9;
                }
            }),
        ),
        (
            "stop colour",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Linear { stops, .. } = brush_of(p, 3) {
                    stops[0].color[2] = 0.9;
                }
            }),
        ),
        (
            "stop count",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Linear { stops, .. } = brush_of(p, 3) {
                    stops.pop();
                }
            }),
        ),
        (
            "linear extend",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Linear { extend, .. } = brush_of(p, 3) {
                    *extend = ColorExtend::Reflect;
                }
            }),
        ),
        (
            "linear transform",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Linear { transform, .. } = brush_of(p, 3) {
                    transform[4] = 1.0;
                }
            }),
        ),
        (
            "radial c0",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Radial { c0, .. } = brush_of(p, 4) {
                    c0[1] = 9.0;
                }
            }),
        ),
        (
            "radial r0",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Radial { r0, .. } = brush_of(p, 4) {
                    *r0 = 9.0;
                }
            }),
        ),
        (
            "radial c1",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Radial { c1, .. } = brush_of(p, 4) {
                    c1[0] = 9.0;
                }
            }),
        ),
        (
            "radial r1",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Radial { r1, .. } = brush_of(p, 4) {
                    *r1 = 9.0;
                }
            }),
        ),
        (
            "radial stop",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Radial { stops, .. } = brush_of(p, 4) {
                    stops[0].color[3] = 0.5;
                }
            }),
        ),
        (
            "radial extend",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Radial { extend, .. } = brush_of(p, 4) {
                    *extend = ColorExtend::Pad;
                }
            }),
        ),
        (
            "radial transform",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Radial { transform, .. } = brush_of(p, 4) {
                    transform[1] = 0.5;
                }
            }),
        ),
        (
            "sweep centre",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Sweep { center, .. } = brush_of(p, 5) {
                    center[0] = 9.0;
                }
            }),
        ),
        (
            "sweep start",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Sweep { start_angle, .. } = brush_of(p, 5) {
                    *start_angle = 11.0;
                }
            }),
        ),
        (
            "sweep end",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Sweep { end_angle, .. } = brush_of(p, 5) {
                    *end_angle = 21.0;
                }
            }),
        ),
        (
            "sweep stops",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Sweep { stops, .. } = brush_of(p, 5) {
                    stops.push(Stop {
                        offset: 0.0,
                        color: WHITE,
                    });
                }
            }),
        ),
        (
            "sweep extend",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Sweep { extend, .. } = brush_of(p, 5) {
                    *extend = ColorExtend::Repeat;
                }
            }),
        ),
        (
            "sweep transform",
            Box::new(|p: &mut TextPaint| {
                if let ColorBrush::Sweep { transform, .. } = brush_of(p, 5) {
                    transform[3] = -1.0;
                }
            }),
        ),
        (
            "glyph alpha",
            Box::new(|p: &mut TextPaint| p.draws[0].color[3] = 0.5),
        ),
        (
            "image id",
            Box::new(|p: &mut TextPaint| rebuilt(p, |i| i.id = 6)),
        ),
        (
            "image width",
            Box::new(|p: &mut TextPaint| {
                rebuilt(p, |i| {
                    i.width = 3;
                    i.rgba = vec![0; 36];
                })
            }),
        ),
        (
            "image height",
            Box::new(|p: &mut TextPaint| {
                rebuilt(p, |i| {
                    i.height = 2;
                    i.rgba = vec![0; 16];
                })
            }),
        ),
        (
            "image transform",
            Box::new(|p: &mut TextPaint| bitmap_of(p).1[2] = 0.25),
        ),
        (
            "blur radius",
            Box::new(|p: &mut TextPaint| *group_of(p).0 = 4.5),
        ),
        (
            "blur alpha",
            Box::new(|p: &mut TextPaint| p.draws[2].color[3] = 0.5),
        ),
        (
            "blur child colour",
            Box::new(|p: &mut TextPaint| group_of(p).1[0].color[0] = 0.5),
        ),
        (
            "blur child shadow",
            Box::new(|p: &mut TextPaint| {
                group_of(p).1[0].shadow = Some(Shadow {
                    blur: 1.0,
                    offset: [0.0, 0.0],
                })
            }),
        ),
        (
            "blur child shape",
            Box::new(|p: &mut TextPaint| {
                group_of(p).1[0].shape = TextShape::Fill(rect(0.0, 0.0, 5.0, 6.0))
            }),
        ),
        (
            "nested blur radius",
            Box::new(|p: &mut TextPaint| {
                if let TextShape::Blur { radius, .. } = &mut group_of(p).1[1].shape {
                    *radius = 3.0;
                }
            }),
        ),
        (
            "nested blur child",
            Box::new(|p: &mut TextPaint| {
                if let TextShape::Blur { draws, .. } = &mut group_of(p).1[1].shape {
                    draws[0].color[1] = 0.0;
                }
            }),
        ),
        (
            "blur children",
            Box::new(|p: &mut TextPaint| {
                group_of(p).1.pop();
            }),
        ),
    ];
    for (name, change) in changes {
        let mut changed = base.clone();
        change(&mut changed);
        assert_ne!(changed, base, "{name}: the change changes nothing");
        assert_ne!(key(&changed), key(&base), "{name}");
    }
}

/// The blurred-text workload: 200 glyph-like clusters 100 to 160 px tall on a 4K canvas, each in its own colour and,
/// when `blurred`, its own blurred group (radii 0.5 to 20 px); `frame` shifts the colours so each frame is a new
/// picture, as a playing title paints it.
fn workload(frame: u32, blurred: bool) -> TextPaint {
    let (cols, rows) = (20u32, 10u32);
    let draws = (0..cols * rows)
        .map(|i| {
            let h = 100.0 + ((i * 13) % 61) as f32;
            let x = 20.0 + 192.0 * (i % cols) as f32;
            let y = 30.0 + 212.0 * (i / cols) as f32;
            // radii from 0.5 to 20 px, shuffled so neighbours differ
            let radius = 0.5 + 19.5 * ((i * 37) % 200) as f32 / 199.0;
            let shade = (i as f32 / 200.0 + frame as f32 * 1e-3).fract();
            let cluster = fill(glyph(i as usize, x, y, h), [shade, 1.0 - shade, 0.5, 1.0]);
            if blurred {
                blurred_group(radius, vec![cluster], 1.0)
            } else {
                cluster
            }
        })
        .collect();
    TextPaint { draws }
}

fn percentile(values: &mut [f64], p: f64) -> f64 {
    values.sort_by(f64::total_cmp);
    let at = ((values.len() - 1) as f64 * p).round() as usize;
    values[at]
}

fn median(mut values: Vec<f64>) -> f64 {
    percentile(&mut values, 0.5)
}

/// Paints `frames` frames of the workload after `warmup`, and prints the GPU time per frame (timestamps), the median
/// GPU time of each of the frame's command buffers, the paint call's CPU time and the time to the GPU going idle.
fn measure(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    painter: &mut TextPainter,
    blurred: bool,
    canvas: (u32, u32),
) {
    let (warmup, frames) = (20u32, 60u32);
    let (mut gpu_ms, mut wall_ms, mut cpu_ms) = (Vec::new(), Vec::new(), Vec::new());
    let mut buffers: Vec<Vec<f64>> = Vec::new();
    for frame in 0..warmup + frames {
        let paint = workload(frame + 1, blurred);
        let start = std::time::Instant::now();
        let _picture = painter.paint(device, queue, &paint, canvas).expect("paint");
        let cpu = start.elapsed();
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let wall = start.elapsed();
        let per_buffer = match painter.timer.as_mut() {
            Some(timer) => timer.take(device, queue),
            None => Vec::new(),
        };
        if frame >= warmup {
            cpu_ms.push(cpu.as_secs_f64() * 1e3);
            wall_ms.push(wall.as_secs_f64() * 1e3);
            if !per_buffer.is_empty() {
                gpu_ms.push(per_buffer.iter().sum::<f64>());
                buffers.resize(buffers.len().max(per_buffer.len()), Vec::new());
                for (k, ms) in per_buffer.into_iter().enumerate() {
                    buffers[k].push(ms);
                }
            }
        }
    }
    let label = if blurred { "blurred" } else { "plain" };
    let report = |name: &str, values: &mut Vec<f64>| {
        if values.is_empty() {
            return;
        }
        let median = percentile(values, 0.5);
        let p90 = percentile(values, 0.9);
        eprintln!(
            "{label}: {name}: median {median:.3} ms, p90 {p90:.3} ms over {} frames",
            values.len()
        );
    };
    report("GPU time per frame (timestamps)", &mut gpu_ms);
    let per_buffer: Vec<f64> = buffers.into_iter().map(median).collect();
    eprintln!(
        "{label}: median GPU time per command buffer, in submission order (ms): {per_buffer:.3?}"
    );
    report("paint call (CPU)", &mut cpu_ms);
    report("paint call to GPU idle (wall)", &mut wall_ms);
}

/// The blurred-text workload against the same clusters drawn plainly, so the blur's own cost reads as the
/// difference. Prints GPU time from pass timestamps around every command buffer the painter submits, when the
/// adapter has them, and the wall time from the paint call to the GPU going idle either way.
#[test]
#[ignore = "benchmark: run alone, under the exclusive lock, in release"]
fn bench_blurred_text_frame() {
    let gpu = Gpu::new(false).expect("GPU");
    let features = gpu.adapter.features();
    let stamps = features.contains(wgpu::Features::TIMESTAMP_QUERY);
    eprintln!(
        "adapter {}: TIMESTAMP_QUERY {stamps}, INSIDE_ENCODERS {}, INSIDE_PASSES {}",
        gpu.adapter_name,
        features.contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS),
        features.contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES),
    );
    let required = if stamps {
        wgpu::Features::TIMESTAMP_QUERY
    } else {
        wgpu::Features::empty()
    };
    let (device, queue) = pollster::block_on(gpu.adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("text benchmark"),
        required_features: required,
        ..Default::default()
    }))
    .expect("device");
    let errors = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e| {
        eprintln!("wgpu error: {e}");
        count.fetch_add(1, Ordering::Relaxed);
    }));
    let canvas = (3840u32, 2160u32);
    let probe = workload(0, true);
    let patches: Vec<blur::Patch<'_>> = probe
        .draws
        .iter()
        .filter_map(|d| blur::plan(d, canvas))
        .collect();
    let texels: u64 = patches
        .iter()
        .map(|p| u64::from(p.size[0]) * u64::from(p.size[1]))
        .sum();
    let mut scales = std::collections::BTreeMap::new();
    for p in &patches {
        *scales.entry(p.scale).or_insert(0) += 1;
    }
    let mut pages = Vec::new();
    let mut rest = &patches[..];
    while !rest.is_empty() {
        let page = blur::first_page(rest).expect("page");
        pages.push((page.count, page.size));
        rest = &rest[page.count..];
    }
    eprintln!(
        "{} groups, {texels} slot texels, groups per scale {scales:?}, pages (groups, size) {pages:?}",
        patches.len()
    );
    for blurred in [false, true, false, true] {
        let mut painter = TextPainter::new(&device, wgpu::TextureFormat::Rgba16Float);
        painter.warm(&device, &queue);
        if stamps {
            painter.timer = Some(Timer::new(&device));
        }
        measure(&device, &queue, &mut painter, blurred, canvas);
    }
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}
