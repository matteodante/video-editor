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
const ZOOM: f32 = 0.08;
const PAN: [f32; 2] = [6.0, 9.0];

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

/// The scene at time `t`: every point moves outwards from the centre in a straight line, plus a pan.
fn frame(t: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity((W * H) as usize);
    for y in 0..H {
        for x in 0..W {
            let px = (x as f32 - W as f32 / 2.0 - PAN[0] * t) / (1.0 + ZOOM * t);
            let py = (y as f32 - H as f32 / 2.0 - PAN[1] * t) / (1.0 + ZOOM * t);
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
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect()
}

#[test]
fn a_camera_moving_forward_keeps_true_motion_and_a_clean_picture_at_the_borders() {
    let gpu = Gpu::new(true).expect("GPU");
    let size = FlowSize {
        width: W,
        height: H,
    };
    let flow = OpticalFlow::new(&gpu.device, WorkingFormat::Float32, size, FlowDetail::High);
    let (first, second) = (upload(&gpu, &frame(0.0)), upload(&gpu, &frame(1.0)));
    let out = texture(
        &gpu,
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
        FlowEdges::Mix,
    );
    let (motion, picture) = (
        readback(gap.forward.size()),
        readback(u64::from(W * H) * 16),
    );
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
    let (motion, picture, truth) = (floats(&gpu, &motion), floats(&gpu, &picture), frame(0.5));

    let mut left = (0usize, 0.0f64);
    let mut border = (0usize, 0.0f64);
    let mut wrong = 0usize;
    for y in 0..H as usize {
        for x in 0..W as usize {
            let i = y * W as usize + x;
            let (cx, cy) = (x as f32 - W as f32 / 2.0, y as f32 - H as f32 / 2.0);
            let (mx, my) = (ZOOM * cx + PAN[0], ZOOM * cy + PAN[1]);
            let to = (x as f32 + mx, y as f32 + my);
            if to.0 < 0.0 || to.1 < 0.0 || to.0 > (W - 1) as f32 || to.1 > (H - 1) as f32 {
                left.0 += 1;
                left.1 += f64::from((motion[i * 2] - mx).hypot(motion[i * 2 + 1] - my));
            }
            if x < 60 || y < 60 || x + 60 >= W as usize || y + 60 >= H as usize {
                let error = (picture[i * 4] - truth[i]).abs();
                border.0 += 1;
                border.1 += f64::from(error);
                wrong += usize::from(error > 0.08);
            }
        }
    }
    let motion_error = left.1 / left.0 as f64;
    let picture_error = border.1 / border.0 as f64;
    let wrong_share = wrong as f64 / border.0 as f64;
    println!(
        "[flow edges] motion error {motion_error:.2} px over {} points that leave, border error {picture_error:.4}, wrong {:.2}%",
        left.0,
        wrong_share * 100.0
    );
    assert!(
        left.0 > 10_000,
        "the test must push a whole band out of the picture"
    );
    assert!(
        motion_error < 2.0,
        "motion of the points that leave: {motion_error:.2} px off"
    );
    assert!(
        picture_error < 0.012 && wrong_share < 0.03,
        "the border of the in-between picture: error {picture_error:.4}, {:.2}% wrong",
        wrong_share * 100.0
    );
}
