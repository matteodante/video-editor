#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Wave PERF-4 GPU parity & zero-accumulator invariant tests (`P4.1` and `P4.2`).

use editor_gpu::compositing::staging::PluginStagingPool;
use editor_gpu::compositing::{CompositeSource, Compositor, LayerPlacement, Picture, blend_index};
use editor_gpu::device::Gpu;
use editor_gpu::effect_chain::{ChainPass, EffectChain};
use editor_gpu::pool::TexturePool;
use editor_gpu::styles::{CanvasStyle, LayerStyler};
use editor_gpu::working::WorkingFormat;

fn words(vals: &[f32]) -> Vec<u8> {
    vals.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn f32_to_f16_bits(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let frac = bits & 0x7f_ffff;
    if exp == 0xff {
        return sign | 0x7c00 | if frac == 0 { 0 } else { 1 };
    }
    let exp16 = exp - 127 + 15;
    if exp16 >= 31 {
        return sign | 0x7c00;
    }
    if exp16 <= 0 {
        if exp16 < -10 {
            return sign;
        }
        let mant = (frac | 0x80_0000) >> (14 - exp16);
        return sign | (mant as u16);
    }
    sign | ((exp16 as u16) << 10) | ((frac >> 13) as u16)
}

fn f16_bits_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1f);
    let frac = f32::from(h & 0x3ff);
    if exp == 31 {
        return if frac == 0.0 {
            sign * f32::INFINITY
        } else {
            f32::NAN
        };
    }
    sign * match exp {
        0 => frac * 2f32.powi(-24),
        _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
    }
}

fn encode_float_bytes(format: wgpu::TextureFormat, pixels: &[[f32; 4]]) -> (u32, Vec<u8>) {
    let bpp = if format == wgpu::TextureFormat::Rgba32Float {
        16
    } else {
        8
    };
    let mut raw = Vec::with_capacity(pixels.len() * bpp as usize);
    for px in pixels {
        for &c in px {
            if bpp == 16 {
                raw.extend_from_slice(&c.to_le_bytes());
            } else {
                raw.extend_from_slice(&f32_to_f16_bits(c).to_le_bytes());
            }
        }
    }
    (bpp, raw)
}

fn upload_float_picture(
    gpu: &Gpu,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
    pixels: &[[f32; 4]],
) -> (wgpu::Texture, Picture) {
    let (bpp, raw) = encode_float_bytes(format, pixels);
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("perf4 parity src"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        tex.as_image_copy(),
        &raw,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * bpp),
            rows_per_image: Some(h),
        },
        tex.size(),
    );
    let pic = Picture::from_view(tex.create_view(&Default::default()));
    (tex, pic)
}

fn upload_pooled_float_picture(
    gpu: &Gpu,
    pool: &TexturePool,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
    pixels: &[[f32; 4]],
    has_alpha: bool,
) -> Picture {
    let (bpp, raw) = encode_float_bytes(format, pixels);
    let pooled = pool.take(
        &gpu.device,
        "perf4 pooled float pic",
        (w, h),
        format,
        wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
    );
    gpu.queue.write_texture(
        pooled.texture().as_image_copy(),
        &raw,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * bpp),
            rows_per_image: Some(h),
        },
        pooled.texture().size(),
    );
    Picture::from_pooled(pooled).with_has_alpha(has_alpha)
}

fn readback_texture(gpu: &Gpu, tex: &wgpu::Texture) -> Vec<[f32; 4]> {
    let (w, h) = (tex.width(), tex.height());
    let bpp: u32 = match tex.format() {
        wgpu::TextureFormat::Rgba32Float => 16,
        wgpu::TextureFormat::Rgba16Float => 8,
        wgpu::TextureFormat::Rgba8Unorm => 4,
        other => panic!("unsupported format {other:?}"),
    };
    let row = (w * bpp).next_multiple_of(256);
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("parity readback"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        tex.size(),
    );
    gpu.queue.submit([enc.finish()]);
    let slice = buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut px = [0.0f32; 4];
            for (c, slot) in px.iter_mut().enumerate() {
                *slot = match bpp {
                    16 => {
                        let off = (y * row + x * 16 + c as u32 * 4) as usize;
                        f32::from_le_bytes(mapped[off..off + 4].try_into().unwrap())
                    }
                    8 => {
                        let off = (y * row + x * 8 + c as u32 * 2) as usize;
                        f16_bits_to_f32(u16::from_le_bytes([mapped[off], mapped[off + 1]]))
                    }
                    _ => f32::from(mapped[(y * row + x * 4 + c as u32) as usize]) / 255.0,
                };
            }
            out.push(px);
        }
    }
    out
}

fn readback_picture(
    gpu: &Gpu,
    pic: &Picture,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
    working: WorkingFormat,
) -> Vec<[f32; 4]> {
    let comp = Compositor::new(&gpu.device, format, working);
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("parity target"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    comp.encode_picture(&gpu.device, &mut enc, &target, &[(whole((w, h)), pic)]);
    gpu.queue.submit([enc.finish()]);
    readback_texture(gpu, &target)
}

fn whole(size: (u32, u32)) -> LayerPlacement {
    LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, size.0 as f32, size.1 as f32],
        viewport: [0.0, 0.0, size.0 as f32, size.1 as f32],
        opacity: 1.0,
        blend_mode: 0,
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks: Default::default(),
    }
}

fn ssim_rgba(a: &[[f32; 4]], b: &[[f32; 4]]) -> f64 {
    assert_eq!(a.len(), b.len());
    let n = (a.len() * 4) as f64;
    let mut mean_a = 0.0;
    let mut mean_b = 0.0;
    for (pa, pb) in a.iter().zip(b) {
        for c in 0..4 {
            mean_a += f64::from(pa[c]);
            mean_b += f64::from(pb[c]);
        }
    }
    mean_a /= n;
    mean_b /= n;
    let (mut var_a, mut var_b, mut cov) = (0.0, 0.0, 0.0);
    for (pa, pb) in a.iter().zip(b) {
        for c in 0..4 {
            let da = f64::from(pa[c]) - mean_a;
            let db = f64::from(pb[c]) - mean_b;
            var_a += da * da;
            var_b += db * db;
            cov += da * db;
        }
    }
    var_a /= n;
    var_b /= n;
    cov /= n;
    let c1 = 0.01_f64 * 0.01;
    let c2 = 0.03_f64 * 0.03;
    ((2.0 * mean_a * mean_b + c1) * (2.0 * cov + c2))
        / ((mean_a * mean_a + mean_b * mean_b + c1) * (var_a + var_b + c2))
}

fn cpu_box_blur_2d(src: &[[f32; 4]], w: usize, h: usize, radius: i32) -> Vec<[f32; 4]> {
    let r = radius.clamp(0, 128);
    let mut out = vec![[0.0f32; 4]; w * h];
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let mut premul = [0.0f64; 4];
            let mut count = 0.0f64;
            for dy in -r..=r {
                let sy = (y + dy).clamp(0, h as i32 - 1) as usize;
                for dx in -r..=r {
                    let sx = (x + dx).clamp(0, w as i32 - 1) as usize;
                    let p = src[sy * w + sx];
                    let a = f64::from(p[3]);
                    premul[0] += f64::from(p[0]) * a;
                    premul[1] += f64::from(p[1]) * a;
                    premul[2] += f64::from(p[2]) * a;
                    premul[3] += a;
                    count += 1.0;
                }
            }
            for c in &mut premul {
                *c /= count;
            }
            let idx = (y as usize) * w + (x as usize);
            if premul[3] <= 1e-6 {
                out[idx] = [0.0; 4];
            } else {
                out[idx] = [
                    (premul[0] / premul[3]) as f32,
                    (premul[1] / premul[3]) as f32,
                    (premul[2] / premul[3]) as f32,
                    premul[3].clamp(0.0, 1.0) as f32,
                ];
            }
        }
    }
    out
}

fn cpu_gaussian_blur_2d(src: &[[f32; 4]], w: usize, h: usize, radius: f64) -> Vec<[f32; 4]> {
    let r = radius.ceil() as i32;
    let sigma = radius / 3.0;
    let two_sq = 2.0 * sigma * sigma;
    let mut out = vec![[0.0f32; 4]; w * h];
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let mut premul = [0.0f64; 4];
            let mut total = 0.0f64;
            for dy in -r..=r {
                let sy = (y + dy).clamp(0, h as i32 - 1) as usize;
                let wy = (-(f64::from(dy * dy)) / two_sq).exp();
                for dx in -r..=r {
                    let sx = (x + dx).clamp(0, w as i32 - 1) as usize;
                    let wt = wy * (-(f64::from(dx * dx)) / two_sq).exp();
                    let p = src[sy * w + sx];
                    let a = f64::from(p[3]);
                    premul[0] += f64::from(p[0]) * a * wt;
                    premul[1] += f64::from(p[1]) * a * wt;
                    premul[2] += f64::from(p[2]) * a * wt;
                    premul[3] += a * wt;
                    total += wt;
                }
            }
            for c in &mut premul {
                *c /= total;
            }
            let idx = (y as usize) * w + (x as usize);
            if premul[3] <= 1e-6 {
                out[idx] = [0.0; 4];
            } else {
                out[idx] = [
                    (premul[0] / premul[3]) as f32,
                    (premul[1] / premul[3]) as f32,
                    (premul[2] / premul[3]) as f32,
                    premul[3].clamp(0.0, 1.0) as f32,
                ];
            }
        }
    }
    out
}

fn cpu_pixel_sort_hq(
    src: &[[f32; 4]],
    w: usize,
    h: usize,
    low: f32,
    high: f32,
    vertical: bool,
    descending: bool,
) -> Vec<[f32; 4]> {
    let lum = |c: [f32; 4]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let in_band = |l: f32| l >= low && l <= high;
    let mut out = src.to_vec();
    let axis_len = if vertical { h } else { w };
    let perp_len = if vertical { w } else { h };
    let coord = |pos: usize, perp: usize| {
        if vertical {
            pos * w + perp
        } else {
            perp * w + pos
        }
    };
    for perp in 0..perp_len {
        let mut s = 0usize;
        while s < axis_len {
            if !in_band(lum(src[coord(s, perp)])) {
                s += 1;
                continue;
            }
            let mut e = s;
            while e + 1 < axis_len && in_band(lum(src[coord(e + 1, perp)])) {
                e += 1;
            }
            let mut seg: Vec<(f32, usize, [f32; 4])> = (s..=e)
                .map(|i| {
                    let c = src[coord(i, perp)];
                    (lum(c), i, c)
                })
                .collect();
            seg.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            for (i, (_, _, col)) in seg.into_iter().enumerate() {
                let dst = if descending { e - i } else { s + i };
                out[coord(dst, perp)] = col;
            }
            s = e + 1;
        }
    }
    out
}

#[test]
fn p4_1_separable_gaussian_and_box_match_2d_oracle_in_float16_and_float32() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (48u32, 36u32);
    // Rich pattern with hard alpha edges, colored bars, and gradients (exposes any halo or offset bug).
    let mut src_px = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let in_rect = (8..40).contains(&x) && (6..30).contains(&y);
            let a = if in_rect {
                if x < 24 { 1.0 } else { 0.6 }
            } else {
                0.0
            };
            let r = (x as f32) / (w as f32);
            let g = (y as f32) / (h as f32);
            let b = if (x + y) % 5 == 0 { 0.9 } else { 0.2 };
            src_px.push([r, g, b, a]);
        }
    }

    let ref_gauss = cpu_gaussian_blur_2d(&src_px, w as usize, h as usize, 9.0);
    let ref_box = cpu_box_blur_2d(&src_px, w as usize, h as usize, 7);

    for (format, working, tol) in [
        (
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
            0.004_f32,
        ),
        (
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
            0.002_f32,
        ),
    ] {
        let chain = EffectChain::new(&gpu.device, format, working).expect("chain");
        let (_tex, src) = upload_float_picture(&gpu, w, h, format, &src_px);

        // Gaussian blur radius = 9.0
        let u_g = words(&[9.0, w as f32, h as f32, 9.0]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let g_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src,
                (w, h),
                &[ChainPass::Single {
                    kind: "gpu-gaussian-blur",
                    uniforms: &u_g,
                }],
            )
            .expect("gaussian");
        gpu.queue.submit([enc.finish()]);
        let got_g = readback_picture(&gpu, &g_pic, w, h, format, working);
        let max_g = got_g
            .iter()
            .zip(&ref_gauss)
            .flat_map(|(a, b)| (0..4).map(move |c| (a[c] - b[c]).abs()))
            .fold(0.0f32, f32::max);
        let ssim_g = ssim_rgba(&got_g, &ref_gauss);
        assert!(
            max_g <= tol && ssim_g > 0.9999,
            "{working:?} gaussian parity failed: max_diff={max_g:.6} (tol {tol}), ssim={ssim_g:.6}"
        );

        // Box blur radius = 7.0
        let u_b = words(&[7.0, w as f32, h as f32, 0.0]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let b_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src,
                (w, h),
                &[ChainPass::Single {
                    kind: "gpu-box-blur",
                    uniforms: &u_b,
                }],
            )
            .expect("box");
        gpu.queue.submit([enc.finish()]);
        let got_b = readback_picture(&gpu, &b_pic, w, h, format, working);
        let max_b = got_b
            .iter()
            .zip(&ref_box)
            .flat_map(|(a, b)| (0..4).map(move |c| (a[c] - b[c]).abs()))
            .fold(0.0f32, f32::max);
        let ssim_b = ssim_rgba(&got_b, &ref_box);
        assert!(
            max_b <= tol && ssim_b > 0.9999,
            "{working:?} box parity failed: max_diff={max_b:.6} (tol {tol}), ssim={ssim_b:.6}"
        );

        // Extreme box blur radius = 500 must clamp cleanly without GPU stall or NaN.
        let u_huge = words(&[500.0, w as f32, h as f32, 0.0]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let huge_pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src,
                (w, h),
                &[ChainPass::Single {
                    kind: "gpu-box-blur",
                    uniforms: &u_huge,
                }],
            )
            .expect("huge box");
        gpu.queue.submit([enc.finish()]);
        let got_huge = readback_picture(&gpu, &huge_pic, w, h, format, working);
        assert!(
            got_huge.iter().all(|p| p.iter().all(|v| v.is_finite())),
            "huge box blur produced non-finite values"
        );
    }
}

#[test]
fn p4_1_pixel_sort_hq_is_bit_exact_across_short_bitonic_and_tiled_segments() {
    let gpu = Gpu::new(true).expect("GPU");
    // Width = 1280 exercises all 3 paths:
    // row 0: short segments (<= 32 px) separated by black gaps
    // row 1: medium segments (256 px -> Bitonic sort) with intentional luminance ties
    // row 2: full-width 1280 px segment (> 1024 -> tiled shared-memory rank)
    // row 3: alternating out-of-band & isolated 1-px segments
    let (w, h) = (1280u32, 4u32);
    let mut pixels = vec![[0.0f32, 0.0, 0.0, 1.0]; (w * h) as usize];
    let mut seed = 0xdead_beef_cafe_babe_u64;
    let mut next_u = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for x in 0..w as usize {
        // Row 0: short 15px segments with gaps
        if x % 17 != 0 {
            let v = 0.25 + ((next_u() & 15) as f32) * 0.03125;
            let tag = ((x % 7) as f32) * 0.0625;
            pixels[x] = [v, v, (v + tag).min(0.8), 1.0];
        }
        // Row 1: 256px segments with deliberate exact luminance ties (same v, distinct channels)
        if x % 260 != 0 {
            let tier = ((next_u() & 3) as f32) * 0.125 + 0.25;
            pixels[w as usize + x] = [tier, tier, tier, ((x % 4) as f32 + 1.0) * 0.25];
        }
        // Row 2: full 1280px single segment (> 1024)
        let v2 = 0.25 + ((next_u() & 31) as f32) * 0.015625;
        pixels[2 * w as usize + x] = [v2, v2, v2, 1.0];
        // Row 3: isolated 1px in-band pixels
        if x % 2 == 0 {
            pixels[3 * w as usize + x] = [0.5, 0.5, 0.5, 1.0];
        }
    }

    for (format, working) in [
        (wgpu::TextureFormat::Rgba16Float, WorkingFormat::Float16),
        (wgpu::TextureFormat::Rgba32Float, WorkingFormat::Float32),
    ] {
        // Round source through target format so CPU oracle sees identical quantized input.
        let (_t, src) = upload_float_picture(&gpu, w, h, format, &pixels);
        let quantized_src = readback_picture(&gpu, &src, w, h, format, working);
        let chain = EffectChain::new(&gpu.device, format, working).expect("chain");

        for descending in [false, true] {
            let expected = cpu_pixel_sort_hq(
                &quantized_src,
                w as usize,
                h as usize,
                0.2,
                0.85,
                false,
                descending,
            );
            let u = words(&[
                0.2,
                0.85,
                0.0,
                if descending { 1.0 } else { 0.0 },
                w as f32,
                h as f32,
                0.0,
                0.0,
            ]);
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let pic = chain
                .paint(
                    &gpu.device,
                    &mut enc,
                    &src,
                    (w, h),
                    &[ChainPass::Compute {
                        kind: "gpu-pixel-sort-hq",
                        uniforms: &u,
                    }],
                )
                .expect("pixel-sort-hq");
            gpu.queue.submit([enc.finish()]);
            let got = readback_picture(&gpu, &pic, w, h, format, working);
            for (idx, (g, e)) in got.iter().zip(&expected).enumerate() {
                for c in 0..4 {
                    assert_eq!(
                        g[c].to_bits(),
                        e[c].to_bits(),
                        "{working:?} desc={descending} pixel {idx} ch {c} mismatch: got={g:?} exp={e:?}"
                    );
                }
            }
        }
    }

    // Also verify vertical mode on a tall 8x400 image (Bitonic + short vertical segments).
    let (vw, vh) = (8u32, 400u32);
    let mut vpx = vec![[0.0f32, 0.0, 0.0, 1.0]; (vw * vh) as usize];
    for y in 0..vh as usize {
        for x in 0..vw as usize {
            if y % 120 != 0 {
                let v = 0.25 + ((next_u() & 15) as f32) * 0.03125;
                vpx[y * vw as usize + x] = [v, v, v, 1.0];
            }
        }
    }
    let (_vt, vsrc) = upload_float_picture(&gpu, vw, vh, wgpu::TextureFormat::Rgba32Float, &vpx);
    let vchain = EffectChain::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba32Float,
        WorkingFormat::Float32,
    )
    .expect("vchain");
    let vexpected = cpu_pixel_sort_hq(&vpx, vw as usize, vh as usize, 0.2, 0.85, true, true);
    let vu = words(&[0.2, 0.85, 1.0, 1.0, vw as f32, vh as f32, 0.0, 0.0]);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let vpic = vchain
        .paint(
            &gpu.device,
            &mut enc,
            &vsrc,
            (vw, vh),
            &[ChainPass::Compute {
                kind: "gpu-pixel-sort-hq",
                uniforms: &vu,
            }],
        )
        .expect("pixel-sort-hq vertical");
    gpu.queue.submit([enc.finish()]);
    let vgot = readback_picture(
        &gpu,
        &vpic,
        vw,
        vh,
        wgpu::TextureFormat::Rgba32Float,
        WorkingFormat::Float32,
    );
    assert_eq!(
        vgot, vexpected,
        "vertical descending pixel-sort-hq mismatch"
    );
}

#[test]
fn p4_2_compositor_direct_paths_allocate_zero_accumulators_and_match_fallback_within_1_lsb() {
    let gpu = Gpu::new(true).expect("GPU");
    let size = (96u32, 64u32);
    let n = (size.0 * size.1) as usize;
    let mut seed = 0x1357_9bdf_u32;
    let mut make_rgba = |alpha: Option<u8>| -> Vec<u8> {
        (0..n)
            .flat_map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let a = alpha.unwrap_or((seed & 0xff) as u8);
                [(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8, a]
            })
            .collect()
    };

    let opaque_pic = Picture::upload(&gpu.device, &gpu.queue, &make_rgba(Some(255)), size);
    let trans_pic1 = Picture::upload(&gpu.device, &gpu.queue, &make_rgba(None), size);
    let trans_pic2 = Picture::upload(&gpu.device, &gpu.queue, &make_rgba(Some(160)), size);
    let mask_pic = Picture::upload(&gpu.device, &gpu.queue, &make_rgba(Some(255)), size);

    for (format, working, max_tol) in [
        (
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
            1.0 / 255.0,
        ),
        (
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
            1.0 / 512.0,
        ),
    ] {
        let fast_pool = TexturePool::default();
        let slow_pool = TexturePool::default();
        let fast = Compositor::with_pool(&gpu.device, format, working, fast_pool.clone());
        let slow = Compositor::with_pool(&gpu.device, format, working, slow_pool.clone())
            .without_direct_fast_paths();

        // Also build a styled layer to test deferred styles in the direct-to-canvas stack.
        let styler = LayerStyler::new(&gpu.device, format, TexturePool::default()).expect("styler");
        let mut s_enc = gpu.device.create_command_encoder(&Default::default());
        let style_spec = [CanvasStyle::DropShadow {
            color: [0.0, 0.0, 0.0, 1.0],
            opacity: 0.6,
            offset: [2.0, 3.0],
            spread: 0.0,
            size: 2.0,
        }];
        let styled_pic = styler
            .defer(&gpu.device, &mut s_enc, &trans_pic2, size, &style_spec, 1.0)
            .expect("styled");
        gpu.queue.submit([s_enc.finish()]);

        let make_target = || {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("p4.2 parity canvas"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };

        // 1. Single 1:1 layer (DIRECT_1TO1_WGSL opaque + translucent + straight-alpha + non-finite
        //    RGB at alpha=0) vs TRUE ping-pong accumulator path (`without_direct_fast_paths`).
        {
            for (label, pic, opacity, straight) in [
                ("opaque_1.0", &opaque_pic, 1.0_f32, false),
                ("opaque_0.65", &opaque_pic, 0.65_f32, false),
                ("trans_bg", &trans_pic1, 0.85_f32, false),
                ("trans_straight", &trans_pic1, 0.85_f32, true),
            ] {
                let placement = LayerPlacement {
                    opacity,
                    ..whole(size)
                };
                let t_fast = make_target();
                let t_slow = make_target();
                let mut e1 = gpu.device.create_command_encoder(&Default::default());
                let mut e2 = gpu.device.create_command_encoder(&Default::default());
                if straight {
                    fast.encode_picture_layers(
                        &gpu.device,
                        &mut e1,
                        &t_fast,
                        &[(placement.clone(), pic, None)],
                    );
                    slow.encode_picture_layers(
                        &gpu.device,
                        &mut e2,
                        &t_slow,
                        &[(placement, pic, None)],
                    );
                } else {
                    fast.encode_layers(
                        &gpu.device,
                        &mut e1,
                        &t_fast,
                        [15, 30, 45],
                        &[(placement.clone(), pic, None)],
                    );
                    slow.encode_layers(
                        &gpu.device,
                        &mut e2,
                        &t_slow,
                        [15, 30, 45],
                        &[(placement, pic, None)],
                    );
                }
                gpu.queue.submit([e1.finish(), e2.finish()]);
                assert_eq!(
                    fast_pool.made(),
                    0,
                    "{working:?} 1x {label} must allocate 0 pool textures"
                );
                assert_eq!(fast_pool.pooled_bytes(), 0);
                assert!(
                    slow_pool.made() >= 2,
                    "{working:?} reference `slow` must exercise true ping-pong accumulators"
                );
                let a = readback_texture(&gpu, &t_fast);
                let b = readback_texture(&gpu, &t_slow);
                let worst = a
                    .iter()
                    .zip(&b)
                    .flat_map(|(x, y)| (0..4).map(move |c| (x[c] - y[c]).abs()))
                    .fold(0.0f32, f32::max);
                assert!(
                    worst <= max_tol,
                    "{working:?} 1x {label} parity worst={worst} > {max_tol}"
                );
            }

            // Unsanitized non-finite RGB at alpha == 0 must never produce NaN in DIRECT_1TO1_WGSL.
            let mut dirty_px = vec![[0.4f32, 0.6, 0.8, 1.0]; n];
            for (i, px) in dirty_px.iter_mut().enumerate() {
                if i % 2 == 0 {
                    *px = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0];
                }
            }
            let (_dtex, dirty_pic) = upload_float_picture(&gpu, size.0, size.1, format, &dirty_px);
            let t_fast = make_target();
            let mut e1 = gpu.device.create_command_encoder(&Default::default());
            fast.encode_layers(
                &gpu.device,
                &mut e1,
                &t_fast,
                [25, 50, 75],
                &[(whole(size), &dirty_pic, None)],
            );
            gpu.queue.submit([e1.finish()]);
            assert_eq!(fast_pool.made(), 0);
            let got = readback_texture(&gpu, &t_fast);
            let bg = [25.0 / 255.0, 50.0 / 255.0, 75.0 / 255.0, 1.0];
            for (i, g) in got.iter().enumerate() {
                assert!(
                    g.iter().all(|v| v.is_finite()),
                    "{working:?} dirty alpha=0 pixel {i} produced non-finite {g:?}"
                );
                let exp = if i % 2 == 0 { bg } else { [0.4, 0.6, 0.8, 1.0] };
                for c in 0..4 {
                    assert!(
                        (g[c] - exp[c]).abs() <= max_tol,
                        "{working:?} dirty alpha=0 pixel {i} ch {c}: got={g:?} exp={exp:?}"
                    );
                }
            }
        }

        // 2. 5-layer all-Normal stack (opaque base + integer-shifted + rotated opaque HW linear +
        //    translucent masked + deferred styled) -> 0 MB accumulators & <= 1 LSB parity!
        {
            let (sin, cos) = 0.35_f32.sin_cos();
            let rotated_opaque = LayerPlacement {
                to_layer: [cos, sin, 4.5, -sin, cos, -2.25],
                opacity: 0.75,
                feather: [3.0, 3.0, 2.0, 2.0],
                ..whole(size)
            };
            let shifted_int = LayerPlacement {
                to_layer: [1.0, 0.0, 6.0, 0.0, 1.0, -4.0],
                opacity: 0.55,
                ..whole(size)
            };
            let masked_trans = LayerPlacement {
                opacity: 0.8,
                ..whole(size)
            };
            let styled_place = LayerPlacement {
                opacity: 0.7,
                ..whole(size)
            };

            let stack = [
                (
                    whole(size),
                    editor_gpu::compositing::CompositeSource::Picture(&opaque_pic),
                    None,
                ),
                (
                    rotated_opaque,
                    editor_gpu::compositing::CompositeSource::Picture(&opaque_pic),
                    None,
                ),
                (
                    shifted_int,
                    editor_gpu::compositing::CompositeSource::Picture(&trans_pic1),
                    None,
                ),
                (
                    masked_trans,
                    editor_gpu::compositing::CompositeSource::Picture(&trans_pic2),
                    Some(&mask_pic),
                ),
                (
                    styled_place,
                    editor_gpu::compositing::CompositeSource::Styled(&styled_pic),
                    None,
                ),
            ];

            let t_fast = make_target();
            let t_slow = make_target();
            let mut e1 = gpu.device.create_command_encoder(&Default::default());
            fast.encode_layers(&gpu.device, &mut e1, &t_fast, [20, 40, 60], &stack);
            gpu.queue.submit([e1.finish()]);
            assert_eq!(
                fast_pool.made(),
                0,
                "{working:?} 5x normal stack must allocate 0 pool textures"
            );
            assert_eq!(fast_pool.pooled_bytes(), 0);

            let mut e2 = gpu.device.create_command_encoder(&Default::default());
            slow.encode_layers(&gpu.device, &mut e2, &t_slow, [20, 40, 60], &stack);
            gpu.queue.submit([e2.finish()]);
            let a = readback_texture(&gpu, &t_fast);
            let b = readback_texture(&gpu, &t_slow);
            let worst = a
                .iter()
                .zip(&b)
                .flat_map(|(x, y)| (0..4).map(move |c| (x[c] - y[c]).abs()))
                .fold(0.0f32, f32::max);
            assert!(
                worst <= max_tol,
                "{working:?} 5x normal stack parity worst={worst} > {max_tol}"
            );
        }

        // 3. Same-format opaque COPY_SRC -> COPY_DST fast texture copy path (Subcase 1a: real
        //    pooled Picture with backing texture & COPY_SRC, targeting a non-RENDER_ATTACHMENT
        //    texture so any silent fallthrough to a render pass fails wgpu validation!).
        {
            let same_fmt_px: Vec<[f32; 4]> = (0..n)
                .map(|i| {
                    let r = ((i % 64) as f32) / 64.0;
                    let g = (((i / 64) % 64) as f32) / 64.0;
                    [r, g, 0.75, 1.0]
                })
                .collect();
            let src_pool = TexturePool::default();
            let pic_pooled = upload_pooled_float_picture(
                &gpu,
                &src_pool,
                size.0,
                size.1,
                format,
                &same_fmt_px,
                false,
            );
            assert!(
                pic_pooled.texture().is_some(),
                "pooled picture must expose backing texture to exercise Subcase 1a"
            );
            assert!(
                pic_pooled
                    .texture()
                    .unwrap()
                    .usage()
                    .contains(wgpu::TextureUsages::COPY_SRC)
            );
            let t_copy_only = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("p4.2 subcase 1a copy-only target"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let t_slow = make_target();
            let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let mut e1 = gpu.device.create_command_encoder(&Default::default());
            fast.encode_layers(
                &gpu.device,
                &mut e1,
                &t_copy_only,
                [15, 30, 45],
                &[(whole(size), &pic_pooled, None)],
            );
            let mut e2 = gpu.device.create_command_encoder(&Default::default());
            slow.encode_layers(
                &gpu.device,
                &mut e2,
                &t_slow,
                [15, 30, 45],
                &[(whole(size), &pic_pooled, None)],
            );
            gpu.queue.submit([e1.finish(), e2.finish()]);
            let validation_err = pollster::block_on(scope.pop());
            assert!(
                validation_err.is_none(),
                "{working:?} Subcase 1a copy_texture_to_texture hit validation error: {validation_err:?}"
            );
            assert_eq!(fast_pool.made(), 0);
            let got = readback_texture(&gpu, &t_copy_only);
            let ref_px = readback_texture(&gpu, &t_slow);
            assert_eq!(
                got, ref_px,
                "{working:?} Subcase 1a copy_texture_to_texture must match ping-pong reference"
            );
        }

        // 4. Non-Normal blend mode cleanly falls back to accumulator path with exact parity
        {
            let mult = LayerPlacement {
                blend_mode: blend_index("multiply").unwrap(),
                opacity: 0.7,
                ..whole(size)
            };
            let stack = [(whole(size), &opaque_pic, None), (mult, &trans_pic2, None)];
            let t_fast = make_target();
            let t_slow = make_target();
            let mut e1 = gpu.device.create_command_encoder(&Default::default());
            fast.encode_layers(&gpu.device, &mut e1, &t_fast, [10, 20, 30], &stack);
            gpu.queue.submit([e1.finish()]);
            let mut e2 = gpu.device.create_command_encoder(&Default::default());
            slow.encode_layers(&gpu.device, &mut e2, &t_slow, [10, 20, 30], &stack);
            gpu.queue.submit([e2.finish()]);
            let a = readback_texture(&gpu, &t_fast);
            let b = readback_texture(&gpu, &t_slow);
            assert_eq!(a, b, "{working:?} multiply fallback must be bit-identical");
        }
    }
}

#[test]
fn p4_1_upscaled_box_blur_with_subpixel_logical_radius_is_symmetric() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (48u32, 36u32);
    let (logical_w, logical_h) = (24.0_f32, 18.0_f32); // 2x upscale -> scaled_radius = 0.75 * 2 = 1.5 -> samples = 1
    let mut src_px = vec![[0.0f32, 0.0, 0.0, 1.0]; (w * h) as usize];
    // Centered single-pixel impulse exposes any H vs V asymmetry immediately.
    src_px[(18 * w + 24) as usize] = [1.0, 0.8, 0.4, 1.0];
    // Also add a translucent edge patch to verify premul/unpremul symmetry on upscaled targets.
    for y in 4..12 {
        for x in 4..14 {
            src_px[(y * w + x) as usize] = [0.2, 0.9, 0.6, if x < 9 { 0.6 } else { 0.0 }];
        }
    }
    let expected = cpu_box_blur_2d(&src_px, w as usize, h as usize, 1);

    for (format, working, tol) in [
        (
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
            0.004_f32,
        ),
        (
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
            0.002_f32,
        ),
    ] {
        let chain = EffectChain::new(&gpu.device, format, working).expect("chain");
        let (_tex, src) = upload_float_picture(&gpu, w, h, format, &src_px);
        let u = words(&[0.75, logical_w, logical_h, 0.0]);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let pic = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src,
                (w, h),
                &[ChainPass::Single {
                    kind: "gpu-box-blur",
                    uniforms: &u,
                }],
            )
            .expect("upscaled box blur");
        gpu.queue.submit([enc.finish()]);
        let got = readback_picture(&gpu, &pic, w, h, format, working);

        let h_nb = got[(18 * w + 25) as usize][0];
        let v_nb = got[(19 * w + 24) as usize][0];
        assert!(
            h_nb > 0.08 && (h_nb - v_nb).abs() <= tol,
            "{working:?} upscaled box blur must blur horizontally & vertically symmetrically: h_nb={h_nb}, v_nb={v_nb}"
        );
        let worst = got
            .iter()
            .zip(&expected)
            .flat_map(|(a, b)| (0..4).map(move |c| (a[c] - b[c]).abs()))
            .fold(0.0f32, f32::max);
        assert!(
            worst <= tol,
            "{working:?} upscaled box blur worst diff={worst} > {tol}"
        );
    }
}

#[test]
fn p4_1_glow_negative_softness_matches_zero_without_nan() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (32u32, 32u32);
    let mut src_px = vec![[0.1f32, 0.1, 0.1, 1.0]; (w * h) as usize];
    for y in 12..20 {
        for x in 12..20 {
            src_px[(y * w + x) as usize] = [1.0, 0.9, 0.7, 1.0];
        }
    }

    for (format, working) in [
        (wgpu::TextureFormat::Rgba16Float, WorkingFormat::Float16),
        (wgpu::TextureFormat::Rgba32Float, WorkingFormat::Float32),
    ] {
        let chain = EffectChain::new(&gpu.device, format, working).expect("chain");
        let (_tex, src) = upload_float_picture(&gpu, w, h, format, &src_px);
        let run_glow = |softness: f32| {
            let u = words(&[1.0, 0.5, 0.8, softness, w as f32, h as f32, 4.0, 8.0]);
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let pic = chain
                .paint(
                    &gpu.device,
                    &mut enc,
                    &src,
                    (w, h),
                    &[ChainPass::Single {
                        kind: "gpu-glow",
                        uniforms: &u,
                    }],
                )
                .expect("glow");
            gpu.queue.submit([enc.finish()]);
            readback_picture(&gpu, &pic, w, h, format, working)
        };
        let baseline = run_glow(0.0);
        for neg_softness in [-0.3_f32, -1.0_f32] {
            let got = run_glow(neg_softness);
            assert!(
                got.iter().all(|p| p.iter().all(|v| v.is_finite())),
                "{working:?} glow softness={neg_softness} produced non-finite pixel"
            );
            assert_eq!(
                got, baseline,
                "{working:?} glow softness={neg_softness} must match softness=0.0"
            );
        }
    }
}

#[test]
fn p4_2_compositor_feature_gating_fallbacks_without_float32_blendable_or_filterable() {
    let size = (48u32, 32u32);
    let n = (size.0 * size.1) as usize;
    let mut seed = 0x2468_ace0_u32;
    let mut next_f = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        ((seed >> 16) as f32) / 65535.0
    };
    let f32_opaque: Vec<[f32; 4]> = (0..n)
        .map(|_| [next_f(), next_f(), next_f(), 1.0])
        .collect();
    let f32_trans: Vec<[f32; 4]> = (0..n)
        .map(|_| [next_f(), next_f(), next_f(), next_f()])
        .collect();
    let u8_trans: Vec<u8> = (0..n)
        .flat_map(|_| {
            [
                (next_f() * 255.0) as u8,
                (next_f() * 255.0) as u8,
                (next_f() * 255.0) as u8,
                (next_f() * 255.0) as u8,
            ]
        })
        .collect();

    for (label, removed) in [
        ("without_f32_blendable", wgpu::Features::FLOAT32_BLENDABLE),
        ("without_f32_filterable", wgpu::Features::FLOAT32_FILTERABLE),
        (
            "without_both_f32_features",
            wgpu::Features::FLOAT32_BLENDABLE | wgpu::Features::FLOAT32_FILTERABLE,
        ),
    ] {
        let gpu = Gpu::without_features(true, removed).expect("restricted GPU");
        let pic_pool = TexturePool::default();
        let pic_f32_opaque = upload_pooled_float_picture(
            &gpu,
            &pic_pool,
            size.0,
            size.1,
            wgpu::TextureFormat::Rgba32Float,
            &f32_opaque,
            false,
        );
        let (_t_f32_trans, pic_f32_trans) = upload_float_picture(
            &gpu,
            size.0,
            size.1,
            wgpu::TextureFormat::Rgba32Float,
            &f32_trans,
        );
        let pic_u8_trans = Picture::upload(&gpu.device, &gpu.queue, &u8_trans, size);

        let (sin, cos) = 0.25_f32.sin_cos();
        let rotated_f32 = LayerPlacement {
            to_layer: [cos, sin, 3.5, -sin, cos, -1.5],
            opacity: 0.7,
            ..whole(size)
        };
        let shifted_int_f32 = LayerPlacement {
            to_layer: [1.0, 0.0, 4.0, 0.0, 1.0, -3.0],
            opacity: 0.6,
            ..whole(size)
        };
        let overlay_u8 = LayerPlacement {
            opacity: 0.5,
            ..whole(size)
        };
        let stack = [
            (whole(size), CompositeSource::Picture(&pic_f32_opaque), None),
            (rotated_f32, CompositeSource::Picture(&pic_f32_opaque), None),
            (
                shifted_int_f32,
                CompositeSource::Picture(&pic_f32_trans),
                None,
            ),
            (overlay_u8, CompositeSource::Picture(&pic_u8_trans), None),
        ];

        for (format, working, max_tol) in [
            (
                wgpu::TextureFormat::Rgba16Float,
                WorkingFormat::Float16,
                1.0 / 255.0,
            ),
            (
                wgpu::TextureFormat::Rgba32Float,
                WorkingFormat::Float32,
                1.0 / 512.0,
            ),
        ] {
            let fast_pool = TexturePool::default();
            let slow_pool = TexturePool::default();
            let fast = Compositor::with_pool(&gpu.device, format, working, fast_pool.clone());
            let slow = Compositor::with_pool(&gpu.device, format, working, slow_pool.clone())
                .without_direct_fast_paths();
            let make_target = || {
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("p4.2 feature gate target"),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::COPY_DST
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                })
            };
            let t_fast = make_target();
            let t_slow = make_target();
            let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let mut e1 = gpu.device.create_command_encoder(&Default::default());
            fast.encode_layers(&gpu.device, &mut e1, &t_fast, [12, 24, 36], &stack);
            let mut e2 = gpu.device.create_command_encoder(&Default::default());
            slow.encode_layers(&gpu.device, &mut e2, &t_slow, [12, 24, 36], &stack);
            gpu.queue.submit([e1.finish(), e2.finish()]);
            let validation_err = pollster::block_on(scope.pop());
            assert!(
                validation_err.is_none(),
                "{label} {working:?} hit wgpu validation error: {validation_err:?}"
            );

            let expect_fallback = format == wgpu::TextureFormat::Rgba32Float
                && removed.contains(wgpu::Features::FLOAT32_BLENDABLE);
            if expect_fallback {
                assert!(
                    fast_pool.made() >= 2,
                    "{label} {working:?} must fall back to ping-pong accumulators without FLOAT32_BLENDABLE"
                );
            } else {
                assert_eq!(
                    fast_pool.made(),
                    0,
                    "{label} {working:?} should still run direct-to-canvas with Plain per-layer fallback"
                );
            }

            let a = readback_texture(&gpu, &t_fast);
            let b = readback_texture(&gpu, &t_slow);
            let worst = a
                .iter()
                .zip(&b)
                .flat_map(|(x, y)| (0..4).map(move |c| (x[c] - y[c]).abs()))
                .fold(0.0f32, f32::max);
            assert!(
                worst <= max_tol,
                "{label} {working:?} feature-gated parity worst={worst} > {max_tol}"
            );
        }
    }
}

#[test]
fn p4_3_staging_pool_drops_failed_readback_and_enforces_single_in_flight_upload() {
    let gpu = Gpu::new(true).expect("GPU");
    let pool = PluginStagingPool::new();
    let bytes = 256u64;

    // 1. Readback normal reuse: 1 miss + 1 hit.
    for _ in 0..2 {
        pool.try_with_readback_buffer(&gpu.device, bytes, |_buf| Ok::<(), &str>(()))
            .expect("ok readback");
    }
    let s = pool.stats();
    assert_eq!((s.readback_misses, s.readback_hits), (1, 1));

    // 2. Readback error while buffer is STILL MAPPED must drop the buffer (never poison pool!).
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let err: Result<(), &str> = pool.try_with_readback_buffer(&gpu.device, bytes, |buf| {
        let slice = buf.slice(..bytes);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        rx.recv().unwrap().expect("mapped");
        // Intentionally leave `buf` mapped and return Err.
        Err("simulated readback failure while mapped")
    });
    assert!(err.is_err());

    // 3. Subsequent frame allocates a fresh unmapped readback buffer and reads real GPU bytes.
    let expected: Vec<u8> = (0..bytes).map(|i| (i & 0xff) as u8).collect();
    let src = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("staging test src"),
        size: bytes,
        usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&src, 0, &expected);
    let got = pool
        .try_with_readback_buffer(&gpu.device, bytes, |buf| -> Result<Vec<u8>, String> {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            enc.copy_buffer_to_buffer(&src, 0, buf, 0, bytes);
            gpu.queue.submit([enc.finish()]);
            let slice = buf.slice(..bytes);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .map_err(|e| format!("poll: {e}"))?;
            rx.recv()
                .map_err(|e| format!("recv: {e}"))?
                .map_err(|e| format!("map: {e}"))?;
            let data = slice
                .get_mapped_range()
                .map_err(|e| format!("range: {e}"))?
                .to_vec();
            buf.unmap();
            Ok(data)
        })
        .expect("fresh readback after error must succeed cleanly");
    assert_eq!(got, expected);
    let validation_err = pollster::block_on(scope.pop());
    assert!(
        validation_err.is_none(),
        "staging readback recovery hit validation error: {validation_err:?}"
    );
    let s = pool.stats();
    assert_eq!(
        (s.readback_misses, s.readback_hits),
        (2, 2),
        "failed readback must drop buffer so next call allocates fresh (miss 2)"
    );

    // 4. Upload single-in-flight contract: ownership is taken out while in-flight, and Err drops.
    pool.try_with_upload_buffer(&gpu.device, bytes, |_| Ok::<(), &str>(()))
        .expect("upload 1");
    pool.try_with_upload_buffer(&gpu.device, bytes, |outer| {
        // Concurrent/nested borrow while `outer` is checked out must miss (distinct buffer).
        pool.try_with_upload_buffer(&gpu.device, bytes, |inner| {
            assert_ne!(outer, inner);
            Ok::<(), &str>(())
        })
    })
    .expect("nested upload");
    let s = pool.stats();
    assert_eq!((s.upload_misses, s.upload_hits), (2, 1));

    // Err drops the checked-out upload buffer so the following call misses instead of reusing it.
    let up_err: Result<(), &str> =
        pool.try_with_upload_buffer(&gpu.device, bytes, |_| Err("simulated upload error"));
    assert!(up_err.is_err());
    pool.try_with_upload_buffer(&gpu.device, bytes, |_| Ok::<(), &str>(()))
        .expect("upload after error");
    let s = pool.stats();
    assert_eq!((s.upload_misses, s.upload_hits), (3, 2));
}
