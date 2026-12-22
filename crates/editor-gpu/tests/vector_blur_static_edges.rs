//! GPU repro & physics tests for optical-flow vector motion blur around hard edges, static UI
//! text, and a small moving cursor:
//! - Measures static-region smear next to a fast-moving object (and verifies the moving object
//!   still blurs cleanly).
//! - Measures static UI text smear next to a fast-moving cursor.
//! - Measures 1080p vector-blur pass cost.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use editor_gpu::device::Gpu;
use editor_gpu::effects::blur::{FlowPair, GatherStep, VectorBlur, VectorSample};
use editor_gpu::effects::flow::{FlowDetail, FlowSize, OpticalFlow};
use editor_gpu::working::WorkingFormat;
use std::time::Instant;

fn f32_to_f16(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    let mant = bits & 0x007f_ffff;
    if exp <= 0 {
        if exp < -10 {
            return sign;
        }
        let m = (mant | 0x0080_0000) >> (1 - exp);
        return sign | ((m + 0x1000) >> 13) as u16;
    }
    if exp >= 31 {
        return sign | 0x7c00;
    }
    sign | ((exp as u16) << 10) | ((mant + 0x1000) >> 13) as u16
}

fn f16_to_f32(lo: u8, hi: u8) -> f32 {
    let h = u16::from_le_bytes([lo, hi]);
    let sign = ((h >> 15) & 1) as u32;
    let exp = ((h >> 10) & 0x1f) as u32;
    let frac = (h & 0x3ff) as u32;
    let bits = if exp == 0 {
        if frac == 0 {
            sign << 31
        } else {
            let mut e = -14i32;
            let mut m = frac;
            while (m & 0x400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x3ff;
            (sign << 31) | (((e + 127) as u32) << 23) | (m << 13)
        }
    } else if exp == 31 {
        (sign << 31) | (0xff << 23) | (frac << 13)
    } else {
        (sign << 31) | ((exp + 112) << 23) | (frac << 13)
    };
    f32::from_bits(bits)
}

fn upload_rgba16f(gpu: &Gpu, w: u32, h: u32, pixels: &[[f32; 4]]) -> wgpu::Texture {
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vector-blur-test-src"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let mut raw = Vec::with_capacity(pixels.len() * 8);
    for px in pixels {
        for &c in px {
            raw.extend_from_slice(&f32_to_f16(c).to_le_bytes());
        }
    }
    gpu.queue.write_texture(
        tex.as_image_copy(),
        &raw,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 8),
            rows_per_image: Some(h),
        },
        tex.size(),
    );
    tex
}

fn read_rgba16f(gpu: &Gpu, tex: &wgpu::Texture) -> Vec<[f32; 4]> {
    let (w, h) = (tex.width(), tex.height());
    let row_bytes = (w as usize) * 8;
    let padded = row_bytes.div_ceil(256) * 256;
    let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vector-blur-test-readback"),
        size: (padded * h as usize) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: Some(h),
            },
        },
        tex.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    let slice = readback.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let data = slice.get_mapped_range().unwrap();
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        let row = &data[y * padded..y * padded + row_bytes];
        for x in 0..w as usize {
            let b = &row[x * 8..x * 8 + 8];
            out.push([
                f16_to_f32(b[0], b[1]),
                f16_to_f32(b[2], b[3]),
                f16_to_f32(b[4], b[5]),
                f16_to_f32(b[6], b[7]),
            ]);
        }
    }
    out
}

/// Paints crisp 2px high-contrast static UI text-like glyph strokes into `pixels`.
fn paint_static_ui_glyphs(pixels: &mut [[f32; 4]], w: usize, x0: usize, y0: usize, cols: usize) {
    for c in 0..cols {
        let gx = x0 + c * 10;
        // Vertical stem + top/bottom serif bars (mimics crisp 1-2px UI text strokes)
        for dy in 0..16 {
            for dx in 0..2 {
                pixels[(y0 + dy) * w + (gx + dx)] = [0.95, 0.95, 0.95, 1.0];
            }
        }
        for dx in 0..7 {
            pixels[y0 * w + (gx + dx)] = [0.95, 0.95, 0.95, 1.0];
            pixels[(y0 + 1) * w + (gx + dx)] = [0.95, 0.95, 0.95, 1.0];
            pixels[(y0 + 7) * w + (gx + dx)] = [0.95, 0.95, 0.95, 1.0];
            pixels[(y0 + 14) * w + (gx + dx)] = [0.95, 0.95, 0.95, 1.0];
            pixels[(y0 + 15) * w + (gx + dx)] = [0.95, 0.95, 0.95, 1.0];
        }
    }
}

#[test]
fn static_ui_text_next_to_fast_moving_panel_is_protected_while_panel_blurs() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (320u32, 180u32);
    let size = FlowSize {
        width: w,
        height: h,
    };

    let render_frame_pixels = |card_x: i32| -> Vec<[f32; 4]> {
        let mut px = vec![[0.10, 0.11, 0.13, 1.0]; (w * h) as usize];
        // Static UI panel divider + crisp white glyph strokes on the left (x = 40..136)
        paint_static_ui_glyphs(&mut px, w as usize, 44, 52, 9);
        paint_static_ui_glyphs(&mut px, w as usize, 44, 82, 9);
        paint_static_ui_glyphs(&mut px, w as usize, 44, 112, 9);
        for y in 40..140 {
            px[y * w as usize + 136] = [0.85, 0.85, 0.90, 1.0];
            px[y * w as usize + 137] = [0.85, 0.85, 0.90, 1.0];
        }
        // Moving textured panel sliding right by +24 px/frame (starts near divider x=138!)
        for y in 44..136 {
            for x in card_x.max(0)..(card_x + 56).min(w as i32) {
                let fx = (x - card_x) as f32 / 56.0;
                let fy = (y - 44) as f32 / 92.0;
                let stripe = if ((x - card_x) / 8 + (y - 44) / 8) % 2 == 0 {
                    0.12
                } else {
                    0.0
                };
                px[y as usize * w as usize + x as usize] = [
                    (0.20 + 0.55 * fx + stripe).clamp(0.0, 1.0),
                    (0.45 + 0.30 * fy).clamp(0.0, 1.0),
                    0.85,
                    1.0,
                ];
            }
        }
        px
    };

    // Frame t0: card at x=142 (4px from static divider at x=137)
    // Frame t1: card at x=166 (28px from static divider)
    // Frame t2: card at x=190 (52px from static divider)
    let p0 = render_frame_pixels(142);
    let p1 = render_frame_pixels(166);
    let p2 = render_frame_pixels(190);
    let t0 = upload_rgba16f(&gpu, w, h, &p0);
    let t1 = upload_rgba16f(&gpu, w, h, &p1);
    let t2 = upload_rgba16f(&gpu, w, h, &p2);

    let flow = OpticalFlow::new(&gpu.device, WorkingFormat::Float16, size, FlowDetail::High);
    let blur = VectorBlur::new(&gpu.device, WorkingFormat::Float16, size, flow.flow_size);
    let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vector-blur-out"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let out_view = out_tex.create_view(&Default::default());

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let g01 = flow.measure(&gpu.device, &mut enc, &t0, &t1);
    let g12 = flow.measure(&gpu.device, &mut enc, &t1, &t2);
    blur.pass(
        &gpu.device,
        &mut enc,
        &VectorSample {
            picture: &t1,
            before: Some(FlowPair::from(&g01)),
            after: Some(FlowPair::from(&g12)),
            extent: 1.0,
            weight: 1.0,
        },
        GatherStep::Only,
        Some(&out_view),
    )
    .expect("vector blur pass");
    gpu.queue.submit([enc.finish()]);

    let out = read_rgba16f(&gpu, &out_tex);

    // Measure smear inside the static UI text + divider region (x in 40..=138, y in 40..140).
    // Note: card at t1 spans [166, 222] with 24px/frame velocity -> half-shutter reach is 12px
    // (reaches at most x = 154). Everything at x <= 138 is strictly static background + UI text!
    let mut max_static_err = 0.0_f32;
    let mut sum_static_err = 0.0_f64;
    let mut smeared_px = 0usize;
    let mut total_static_px = 0usize;
    for y in 40..140usize {
        for x in 40..=138usize {
            let orig = p1[y * w as usize + x];
            let res = out[y * w as usize + x];
            let err = (res[0] - orig[0])
                .abs()
                .max((res[1] - orig[1]).abs())
                .max((res[2] - orig[2]).abs());
            max_static_err = max_static_err.max(err);
            sum_static_err += f64::from(err);
            if err > 0.03 {
                smeared_px += 1;
            }
            total_static_px += 1;
        }
    }
    let mean_static_err = sum_static_err / total_static_px as f64;

    // Also verify the moving card at x = 166..222 STILL gets smooth motion blur on its edges!
    let row = 90usize;
    let edge_blur_band = (152..182usize)
        .filter(|&x| {
            let b = out[row * w as usize + x][2];
            b > 0.18 && b < 0.78
        })
        .count();

    println!(
        "[vector-blur static-ui] max_static_err={max_static_err:.4}, mean_static_err={mean_static_err:.5}, smeared_px={smeared_px}/{total_static_px}, moving_edge_band={edge_blur_band}px"
    );

    assert!(
        edge_blur_band >= 6,
        "moving panel edge must still receive motion blur: band={edge_blur_band}px"
    );
    assert!(
        smeared_px == 0 && max_static_err < 0.03,
        "static UI text & divider next to moving panel was smeared: max_err={max_static_err:.4}, smeared_px={smeared_px}"
    );
}

#[test]
fn static_ui_text_near_fast_moving_cursor_is_protected() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (320u32, 180u32);
    let size = FlowSize {
        width: w,
        height: h,
    };

    let render_cursor_frame = |cx: i32| -> Vec<[f32; 4]> {
        let mut px = vec![[0.10, 0.11, 0.13, 1.0]; (w * h) as usize];
        // Crisp static UI text on the SAME horizontal toolbar row just left of the cursor path (x=60..136, y=82..98)
        // plus rows above and below.
        paint_static_ui_glyphs(&mut px, w as usize, 60, 56, 18);
        paint_static_ui_glyphs(&mut px, w as usize, 60, 82, 8);
        paint_static_ui_glyphs(&mut px, w as usize, 60, 108, 18);
        // Fast-moving 10x14 cursor sweeping horizontally along y=82..96 (+22 px/frame)
        for dy in 0..14i32 {
            let span = (dy + 1).min(10);
            for dx in 0..span {
                let x = cx + dx;
                let y = 82 + dy;
                if x >= 0 && x < w as i32 && y >= 0 && y < h as i32 {
                    px[y as usize * w as usize + x as usize] = [1.0, 0.98, 0.92, 1.0];
                }
            }
        }
        px
    };

    // Frame t0: cursor at x=140 (only 2px from inline static text ending at x=137)
    // Frame t1: cursor at x=162 (24px away, half-shutter reach = 11px -> reaches x=151, NEVER x<=137!)
    // Frame t2: cursor at x=184
    let p0 = render_cursor_frame(140);
    let p1 = render_cursor_frame(162);
    let p2 = render_cursor_frame(184);
    let t0 = upload_rgba16f(&gpu, w, h, &p0);
    let t1 = upload_rgba16f(&gpu, w, h, &p1);
    let t2 = upload_rgba16f(&gpu, w, h, &p2);

    let flow = OpticalFlow::new(&gpu.device, WorkingFormat::Float16, size, FlowDetail::High);
    let blur = VectorBlur::new(&gpu.device, WorkingFormat::Float16, size, flow.flow_size);
    let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vector-blur-cursor-out"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let out_view = out_tex.create_view(&Default::default());

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let g01 = flow.measure(&gpu.device, &mut enc, &t0, &t1);
    let g12 = flow.measure(&gpu.device, &mut enc, &t1, &t2);
    blur.pass(
        &gpu.device,
        &mut enc,
        &VectorSample {
            picture: &t1,
            before: Some(FlowPair::from(&g01)),
            after: Some(FlowPair::from(&g12)),
            extent: 1.0,
            weight: 1.0,
        },
        GatherStep::Only,
        Some(&out_view),
    )
    .expect("vector blur pass");
    gpu.queue.submit([enc.finish()]);

    let out = read_rgba16f(&gpu, &out_tex);

    let mut max_text_err = 0.0_f32;
    let mut smeared_text_px = 0usize;
    for y in 80..100usize {
        for x in 56..=138usize {
            let orig = p1[y * w as usize + x];
            let res = out[y * w as usize + x];
            let err = (res[0] - orig[0])
                .abs()
                .max((res[1] - orig[1]).abs())
                .max((res[2] - orig[2]).abs());
            max_text_err = max_text_err.max(err);
            if err > 0.03 {
                smeared_text_px += 1;
            }
        }
    }
    // Also inspect cursor blur coverage (small 10px cursor jumping 22px > its own width).
    let cursor_blur_px = (148..184usize)
        .filter(|&x| {
            let v = out[90 * w as usize + x][0];
            v > 0.15 && v < 0.90
        })
        .count();
    println!(
        "[vector-blur cursor-inline-ui] max_text_err={max_text_err:.4}, smeared_text_px={smeared_text_px}, cursor_blur_px={cursor_blur_px}"
    );
    assert!(
        smeared_text_px == 0 && max_text_err < 0.03,
        "inline static UI text next to moving cursor was smeared: max_err={max_text_err:.4}, smeared_px={smeared_text_px}"
    );
}

#[test]
fn vector_blur_1080p_cost_measurement() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (1920u32, 1080u32);
    let size = FlowSize {
        width: w,
        height: h,
    };
    let make_plate = |shift: usize| -> Vec<[f32; 4]> {
        let mut px = vec![[0.12, 0.13, 0.15, 1.0]; (w * h) as usize];
        for y in 200..880usize {
            for x in (400 + shift)..(900 + shift) {
                let fx = (x - (400 + shift)) as f32 / 500.0;
                px[y * w as usize + x] = [0.25 + 0.5 * fx, 0.5, 0.85, 1.0];
            }
        }
        px
    };
    let t0 = upload_rgba16f(&gpu, w, h, &make_plate(0));
    let t1 = upload_rgba16f(&gpu, w, h, &make_plate(24));
    let t2 = upload_rgba16f(&gpu, w, h, &make_plate(48));

    let flow = OpticalFlow::new(
        &gpu.device,
        WorkingFormat::Float16,
        size,
        FlowDetail::Normal,
    );
    let blur = VectorBlur::new(&gpu.device, WorkingFormat::Float16, size, flow.flow_size);
    let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vector-blur-1080p"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let out_view = out_tex.create_view(&Default::default());

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let g01 = flow.measure(&gpu.device, &mut enc, &t0, &t1);
    let g12 = flow.measure(&gpu.device, &mut enc, &t1, &t2);
    gpu.queue.submit([enc.finish()]);
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();

    let run_blur = || {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        blur.pass(
            &gpu.device,
            &mut enc,
            &VectorSample {
                picture: &t1,
                before: Some(FlowPair::from(&g01)),
                after: Some(FlowPair::from(&g12)),
                extent: 1.0,
                weight: 1.0,
            },
            GatherStep::Only,
            Some(&out_view),
        )
        .expect("blur pass");
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
    };
    run_blur(); // warm
    let t_start = Instant::now();
    for _ in 0..5 {
        run_blur();
    }
    let ms = t_start.elapsed().as_secs_f64() * 1000.0 / 5.0;
    println!("[bench] 1080p vector blur pass (gather+velocity+tiles): {ms:.2} ms/frame");
}
