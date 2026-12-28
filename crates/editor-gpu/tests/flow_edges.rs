//! Optical flow near the borders: a camera that moves forward pushes the outer band of the first picture out of the
//! second one, and nothing in the second shows where that band went.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use editor_gpu::device::Gpu;
use editor_gpu::effects::flow::{FlowDetail, FlowEdges, FlowSize, OpticalFlow};
use editor_gpu::working::WorkingFormat;

const W: u32 = 960;
const H: u32 = 540;
/// The points this close to the border are compared.
const BORDER: usize = 60;

/// How the scene moves from the first picture to the second: outwards from the centre, sideways and around it.
#[derive(Clone, Copy)]
struct Camera {
    zoom: f32,
    pan: [f32; 2],
    roll: f32,
}

impl Camera {
    /// The linear part of the movement at time `t`, as a rotation scaled by the zoom.
    fn turn(self, t: f32) -> (f32, f32) {
        let scale = 1.0 + self.zoom * t;
        let (sin, cos) = (self.roll * t).sin_cos();
        (scale * cos, scale * sin)
    }

    /// Where the point `(x, y)` of the first picture is in the second one.
    fn moved(self, x: f32, y: f32) -> (f32, f32) {
        let (cx, cy) = (x - W as f32 / 2.0, y - H as f32 / 2.0);
        let (c, s) = self.turn(1.0);
        (
            c * cx - s * cy + W as f32 / 2.0 + self.pan[0],
            s * cx + c * cy + H as f32 / 2.0 + self.pan[1],
        )
    }
}

fn noise(x: f32, y: f32) -> f32 {
    let cell = |ix: i32, iy: i32| {
        let mut h = (ix as u32)
            .wrapping_mul(0x9e37_79b1)
            .wrapping_add((iy as u32).wrapping_mul(0x85eb_ca77));
        h ^= h >> 15;
        h = h.wrapping_mul(0xc2b2_ae3d);
        h ^= h >> 13;
        (h & 0xffff) as f32 / 65535.0
    };
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let (ix, iy) = (x0 as i32, y0 as i32);
    let top = cell(ix, iy) * (1.0 - sx) + cell(ix + 1, iy) * sx;
    let bottom = cell(ix, iy + 1) * (1.0 - sx) + cell(ix + 1, iy + 1) * sx;
    top * (1.0 - sy) + bottom * sy
}

/// The scene at time `t`.
fn frame(camera: Camera, t: f32) -> Vec<f32> {
    let (c, s) = camera.turn(t);
    let square = c * c + s * s;
    let mut out = Vec::with_capacity((W * H) as usize);
    for y in 0..H {
        for x in 0..W {
            let dx = x as f32 - W as f32 / 2.0 - camera.pan[0] * t;
            let dy = y as f32 - H as f32 / 2.0 - camera.pan[1] * t;
            let (px, py) = ((c * dx + s * dy) / square, (c * dy - s * dx) / square);
            let value = 0.45 * noise(px / 48.0, py / 48.0)
                + 0.35 * noise(px / 17.0 + 90.0, py / 17.0)
                + 0.20 * noise(px / 6.0, py / 6.0 + 40.0);
            out.push(value);
        }
    }
    out
}

fn texture(gpu: &Gpu, usage: wgpu::TextureUsages) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("flow-edges"),
        size: wgpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Float,
        usage,
        view_formats: &[],
    })
}

fn upload(gpu: &Gpu, values: &[f32]) -> wgpu::Texture {
    let tex = texture(
        gpu,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
    );
    let raw: Vec<u8> = values
        .iter()
        .flat_map(|&v| [v, v, v, 1.0])
        .flat_map(f32::to_le_bytes)
        .collect();
    gpu.queue.write_texture(
        tex.as_image_copy(),
        &raw,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(W * 16),
            rows_per_image: Some(H),
        },
        tex.size(),
    );
    tex
}

fn floats(gpu: &Gpu, buffer: &wgpu::Buffer) -> Vec<f32> {
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    slice
        .get_mapped_range()
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

struct Outcome {
    /// Points of the first picture that the second one does not show.
    left: usize,
    /// How far off their motion is, in pixels.
    motion_error: f64,
    picture_error: f64,
    wrong_share: f64,
    lowest_alpha: f32,
}

fn interpolate(gpu: &Gpu, camera: Camera, edges: FlowEdges, gain: f32) -> (Vec<f32>, Vec<f32>) {
    let first = frame(camera, 0.0);
    let mut second = frame(camera, 1.0);
    for value in &mut second {
        *value *= gain;
    }
    interpolate_frames(gpu, &first, &second, edges)
}

fn interpolate_frames(
    gpu: &Gpu,
    first: &[f32],
    second: &[f32],
    edges: FlowEdges,
) -> (Vec<f32>, Vec<f32>) {
    let size = FlowSize {
        width: W,
        height: H,
    };
    let flow = OpticalFlow::new(&gpu.device, WorkingFormat::Float32, size, FlowDetail::High);
    let first = upload(gpu, first);
    let second = upload(gpu, second);
    let out = texture(
        gpu,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let readback = |size: u64| {
        gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("flow-edges-readback"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        })
    };
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let gap = flow.measure(&gpu.device, &mut encoder, &first, &second);
    flow.interpolate(
        &gpu.device,
        &mut encoder,
        &first,
        &second,
        &gap,
        0.5,
        &out.create_view(&Default::default()),
        edges,
    );
    let motion = readback(gap.forward.size());
    let picture = readback(u64::from(W * H) * 16);
    encoder.copy_buffer_to_buffer(&gap.forward, 0, &motion, 0, gap.forward.size());
    encoder.copy_texture_to_buffer(
        out.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &picture,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(W * 16),
                rows_per_image: Some(H),
            },
        },
        out.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    (floats(gpu, &motion), floats(gpu, &picture))
}

fn halfway(gpu: &Gpu, camera: Camera, edges: FlowEdges) -> Outcome {
    let (motion, picture) = interpolate(gpu, camera, edges, 1.0);
    let truth = frame(camera, 0.5);

    let (mut left, mut motion_sum) = (0usize, 0.0f64);
    let (mut border, mut wrong, mut picture_sum) = (0usize, 0usize, 0.0f64);
    let mut lowest_alpha = f32::MAX;
    for y in 0..H as usize {
        for x in 0..W as usize {
            let i = y * W as usize + x;
            let to = camera.moved(x as f32, y as f32);
            if to.0 < 0.0 || to.1 < 0.0 || to.0 > (W - 1) as f32 || to.1 > (H - 1) as f32 {
                left += 1;
                let found = (x as f32 + motion[i * 2], y as f32 + motion[i * 2 + 1]);
                motion_sum += f64::from((found.0 - to.0).hypot(found.1 - to.1));
            }
            let inner = BORDER..W as usize - BORDER;
            if !inner.contains(&x) || !(BORDER..H as usize - BORDER).contains(&y) {
                let error = (picture[i * 4] - truth[i]).abs();
                border += 1;
                picture_sum += f64::from(error);
                wrong += usize::from(error > 0.08);
                lowest_alpha = lowest_alpha.min(picture[i * 4 + 3]);
            }
        }
    }
    let outcome = Outcome {
        left,
        motion_error: motion_sum / left.max(1) as f64,
        picture_error: picture_sum / border as f64,
        wrong_share: wrong as f64 / border as f64,
        lowest_alpha,
    };
    println!(
        "[flow edges] zoom {} pan {:?} roll {} {edges:?}: motion error {:.2} px over {left} points that leave, border error {:.4}, wrong {:.2}%, alpha {lowest_alpha}",
        camera.zoom,
        camera.pan,
        camera.roll,
        outcome.motion_error,
        outcome.picture_error,
        outcome.wrong_share * 100.0
    );
    outcome
}

#[test]
fn the_borders_keep_true_motion_and_a_clean_picture_however_the_camera_moves() {
    let gpu = Gpu::new(true).expect("GPU");
    let camera = |zoom, pan, roll| Camera { zoom, pan, roll };
    // Forward, backward, sideways to a corner and a banking turn: in the last two, neither picture shows some corners.
    for (camera, most_wrong) in [
        (camera(0.08, [6.0, 9.0], 0.0), 0.005),
        (camera(-0.08, [6.0, 9.0], 0.0), 0.02),
        (camera(0.0, [30.0, -30.0], 0.0), 0.03),
        (camera(0.03, [0.0, 0.0], 0.05), 0.005),
    ] {
        for edges in [FlowEdges::Mix, FlowEdges::Nearest] {
            let got = halfway(&gpu, camera, edges);
            if camera.zoom > 0.05 {
                assert!(got.left > 10_000, "a whole band must leave the picture");
            }
            assert!(
                got.motion_error < 2.0,
                "motion of the points that leave: {:.2} px off",
                got.motion_error
            );
            assert!(
                got.picture_error < 0.006 && got.wrong_share < most_wrong,
                "the border of the in-between picture: error {:.4}, {:.2}% wrong",
                got.picture_error,
                got.wrong_share * 100.0
            );
            assert!(
                got.lowest_alpha > 0.999,
                "an opaque picture must stay opaque, not {}",
                got.lowest_alpha
            );
        }
    }
}

#[test]
fn exposure_jumps_preserve_motion_and_interpolated_detail() {
    let gpu = Gpu::new(true).expect("GPU");
    let camera = Camera {
        zoom: 0.08,
        pan: [6.0, 9.0],
        roll: 0.0,
    };
    let truth = frame(camera, 0.5);
    for gain in [0.92, 1.08, 0.8, 1.2] {
        let (motion, picture) = interpolate(&gpu, camera, FlowEdges::Mix, gain);
        let mut wrong = 0;
        let mut motion_sum = 0.0;
        let mut visible = 0;
        for (i, &value) in truth.iter().enumerate() {
            let (x, y) = ((i as u32 % W) as f32, (i as u32 / W) as f32);
            let (tx, ty) = camera.moved(x, y);
            let dx = motion[2 * i];
            let dy = motion[2 * i + 1];
            assert!(dx.is_finite() && dy.is_finite() && picture[4 * i].is_finite());
            if (0.0..W as f32).contains(&tx) && (0.0..H as f32).contains(&ty) {
                motion_sum += f64::from((x + dx - tx).hypot(y + dy - ty));
                visible += 1;
            }
            // Exposure varies linearly over the gap, independently of camera motion.
            wrong += usize::from((picture[4 * i] - value * (1.0 + gain) * 0.5).abs() > 0.08);
        }
        let error = motion_sum / f64::from(visible);
        let percent = 100.0 * wrong as f64 / truth.len() as f64;
        assert!(error < 0.35, "gain {gain}: motion error {error:.3} px");
        let max_wrong = if (gain - 1.0).abs() < 0.1 { 1.3 } else { 2.5 };
        assert!(percent < max_wrong, "gain {gain}: {percent:.3}% wrong");
        println!(
            "[flow exposure] gain {gain}: {error:.3} px mean motion error, {percent:.3}% wrong"
        );
    }
}

#[test]
fn a_flash_on_flat_regions_does_not_move_a_sharp_edge() {
    let gpu = Gpu::new(true).expect("GPU");
    let first: Vec<_> = (0..W * H)
        .map(|i| if i % W < W / 2 { 0.25 } else { 0.75 })
        .collect();
    let second: Vec<_> = first.iter().map(|value| value + 0.125).collect();
    let (motion, picture) = interpolate_frames(&gpu, &first, &second, FlowEdges::Mix);
    assert!(motion.iter().all(|v| v.abs() < 0.01));
    for (rgba, value) in picture.as_chunks::<4>().0.iter().zip(first) {
        assert!((rgba[0] - value - 0.0625).abs() < 0.001);
    }
}
