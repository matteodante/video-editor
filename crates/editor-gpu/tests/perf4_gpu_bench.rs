#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Wave PERF-4 GPU baseline & post-fix benchmarks (`P4.1` EffectChain blurs/glow/pixel-sort-hq
//! and `P4.2` Compositor direct-to-canvas fast paths).
//!
//! Run serialized via `./scripts/heavy.sh --`:
//! `cargo test --manifest-path video-editor/Cargo.toml --release -p editor-gpu --test perf4_gpu_bench -- --ignored --nocapture`

use editor_gpu::compositing::{Compositor, LayerPlacement, Picture, blend_index};
use editor_gpu::device::Gpu;
use editor_gpu::effect_chain::{ChainPass, EffectChain};
use editor_gpu::pool::TexturePool;
use editor_gpu::working::WorkingFormat;
use std::time::Instant;

fn words(vals: &[f32]) -> Vec<u8> {
    vals.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn stats(mut samples: Vec<f64>) -> (f64, f64, f64, f64) {
    samples.sort_by(f64::total_cmp);
    let n = samples.len();
    let min = samples[0];
    let median = samples[n / 2];
    let p95 = samples[((n as f64) * 0.95).ceil().min(n as f64) as usize - 1];
    let max = samples[n - 1];
    (min, median, p95, max)
}

fn make_noise_rgba8(w: u32, h: u32, alpha: u8, seed: u64) -> Vec<u8> {
    let mut s = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        let [r, g, b, ..] = s.to_le_bytes();
        out.extend_from_slice(&[r, g, b, alpha]);
    }
    out
}

fn upload_rgba16f(gpu: &Gpu, w: u32, h: u32, seed: u64) -> (wgpu::Texture, Picture) {
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("perf4 src 16f"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    // Pack varied normalized values in [0, 1] as IEEE 754 f16 bits (1.0 = 0x3c00, 0.5 = 0x3800, etc.)
    let mut s = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut raw = Vec::with_capacity((w * h * 8) as usize);
    const PALETTE: [u16; 8] = [
        0x2c00, // 0.0625
        0x3200, // 0.1875
        0x3500, // 0.3125
        0x3700, // 0.4375
        0x3880, // 0.5625
        0x3980, // 0.6875
        0x3a80, // 0.8125
        0x3b80, // 0.9375
    ];
    for _ in 0..(w * h) {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        let r = PALETTE[(s & 7) as usize];
        let g = PALETTE[((s >> 3) & 7) as usize];
        let b = PALETTE[((s >> 6) & 7) as usize];
        let a = 0x3c00u16;
        for v in [r, g, b, a] {
            raw.extend_from_slice(&v.to_le_bytes());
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
    let pic = Picture::from_view(tex.create_view(&Default::default()));
    (tex, pic)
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

fn measure_effect(
    gpu: &Gpu,
    chain: &EffectChain,
    src: &Picture,
    size: (u32, u32),
    pass: &ChainPass<'_>,
    runs: usize,
) -> (f64, f64, f64, f64) {
    // Warmup
    {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let _pic = chain
            .paint(&gpu.device, &mut enc, src, size, std::slice::from_ref(pass))
            .expect("warmup paint");
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
    }
    let mut times = Vec::with_capacity(runs);
    for _ in 0..runs {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let _pic = chain
            .paint(&gpu.device, &mut enc, src, size, std::slice::from_ref(pass))
            .expect("timed paint");
        let t0 = Instant::now();
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        times.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    stats(times)
}

fn upload_sort_band_rgba16f(gpu: &Gpu, w: u32, h: u32) -> (wgpu::Texture, Picture) {
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("perf4 sort band 16f"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    // Realistic footage-like bands: ~512px sortable spans separated by dark gaps,
    // with pseudo-random luma inside [0.25, 0.75] so sorting does real work.
    const MID_PALETTE: [u16; 8] = [
        0x3400, // 0.25
        0x3500, // 0.3125
        0x3600, // 0.375
        0x3700, // 0.4375
        0x3800, // 0.50
        0x3880, // 0.5625
        0x3900, // 0.625
        0x3980, // 0.6875
    ];
    let mut s = 0x517c_c1b7_2722_0a95u64;
    let mut raw = Vec::with_capacity((w * h * 8) as usize);
    for y in 0..h {
        for x in 0..w {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let border = (x % 512 == 0) || (y % 512 == 0);
            let (r, g, b) = if border {
                (0x0000u16, 0x0000u16, 0x0000u16)
            } else {
                (
                    MID_PALETTE[(s & 7) as usize],
                    MID_PALETTE[((s >> 3) & 7) as usize],
                    MID_PALETTE[((s >> 6) & 7) as usize],
                )
            };
            for v in [r, g, b, 0x3c00u16] {
                raw.extend_from_slice(&v.to_le_bytes());
            }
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
    let pic = Picture::from_view(tex.create_view(&Default::default()));
    (tex, pic)
}

#[test]
#[ignore]
fn bench_p4_1_effect_chain_blurs_glow_and_pixel_sort() {
    let gpu = Gpu::new(false).expect("GPU");
    println!("adapter: {}", gpu.adapter_name);
    let chain = EffectChain::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
    )
    .expect("chain");

    const RUNS: usize = 7;

    for (label, size) in [("1080p", (1920u32, 1080u32)), ("4K", (3840u32, 2160u32))] {
        let (_tex, src) = upload_rgba16f(&gpu, size.0, size.1, 42);
        let (_stex, sort_src) = upload_sort_band_rgba16f(&gpu, size.0, size.1);
        let (w, h) = (size.0 as f32, size.1 as f32);

        let u_gauss_24 = words(&[24.0, w, h, 16.0]);
        let u_gauss_40 = words(&[40.0, w, h, 24.0]);
        let u_box_12 = words(&[12.0, w, h, 0.0]);
        let u_box_24 = words(&[24.0, w, h, 0.0]);
        let u_glow = words(&[1.0, 0.6, 20.0, 0.5, w, h, 4.0, 16.0]);
        let u_sort_h = words(&[0.15, 0.85, 0.0, 0.0, w, h, 0.0, 0.0]);
        let u_sort_v = words(&[0.15, 0.85, 1.0, 0.0, w, h, 0.0, 0.0]);

        let cases: Vec<(&str, &Picture, ChainPass<'_>)> = vec![
            (
                "gaussian_r24_s16",
                &src,
                ChainPass::Single {
                    kind: "gpu-gaussian-blur",
                    uniforms: &u_gauss_24,
                },
            ),
            (
                "gaussian_r40_s24",
                &src,
                ChainPass::Single {
                    kind: "gpu-gaussian-blur",
                    uniforms: &u_gauss_40,
                },
            ),
            (
                "box_r12",
                &src,
                ChainPass::Single {
                    kind: "gpu-box-blur",
                    uniforms: &u_box_12,
                },
            ),
            (
                "box_r24",
                &src,
                ChainPass::Single {
                    kind: "gpu-box-blur",
                    uniforms: &u_box_24,
                },
            ),
            (
                "glow_default",
                &src,
                ChainPass::Single {
                    kind: "gpu-glow",
                    uniforms: &u_glow,
                },
            ),
            (
                "pixel_sort_hq_h",
                &sort_src,
                ChainPass::Compute {
                    kind: "gpu-pixel-sort-hq",
                    uniforms: &u_sort_h,
                },
            ),
            (
                "pixel_sort_hq_v",
                &sort_src,
                ChainPass::Compute {
                    kind: "gpu-pixel-sort-hq",
                    uniforms: &u_sort_v,
                },
            ),
        ];

        for (name, input, pass) in &cases {
            let n = if size.0 >= 3840 && (*name == "box_r24" || *name == "gaussian_r40_s24") {
                5
            } else {
                RUNS
            };
            let (min, med, p95, max) = measure_effect(&gpu, &chain, input, size, pass, n);
            println!(
                "P4.1 {label:<5} {name:<18} n={n} min={min:7.2}ms med={med:7.2}ms p95={p95:7.2}ms max={max:7.2}ms"
            );
        }
    }
}

#[test]
#[ignore]
fn bench_p4_2_compositor_4k() {
    let gpu = Gpu::new(false).expect("GPU");
    println!("adapter: {}", gpu.adapter_name);
    let size = (3840u32, 2160u32);
    const RUNS: usize = 7;

    let opaque_data = make_noise_rgba8(size.0, size.1, 255, 101);
    let base_pic = Picture::upload(&gpu.device, &gpu.queue, &opaque_data, size);
    let overlay_pics: Vec<Picture> = (0..4)
        .map(|i| {
            let data = make_noise_rgba8(size.0, size.1, 180, 200 + i as u64);
            Picture::upload(&gpu.device, &gpu.queue, &data, size)
        })
        .collect();

    for (fmt_label, format, working) in [
        (
            "Rgba16Float",
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
        ),
        (
            "Rgba32Float",
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
        ),
    ] {
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("perf4 4k canvas"),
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
        });

        // Case 1: 1:1 opaque single layer
        {
            let pool = TexturePool::default();
            let comp = Compositor::with_pool(&gpu.device, format, working, pool.clone());
            let layers = [(whole(size), &base_pic, None)];
            // Warmup
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            comp.encode_layers(&gpu.device, &mut enc, &target, [0, 0, 0], &layers);
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("poll");
            let made_after_1 = pool.made();
            let pooled_mb = pool.pooled_bytes() as f64 / (1024.0 * 1024.0);

            let mut times = Vec::with_capacity(RUNS);
            for _ in 0..RUNS {
                let mut enc = gpu.device.create_command_encoder(&Default::default());
                comp.encode_layers(&gpu.device, &mut enc, &target, [0, 0, 0], &layers);
                let t0 = Instant::now();
                gpu.queue.submit([enc.finish()]);
                gpu.device
                    .poll(wgpu::PollType::wait_indefinitely())
                    .expect("poll");
                times.push(t0.elapsed().as_secs_f64() * 1000.0);
            }
            let (min, med, p95, max) = stats(times);
            println!(
                "P4.2 4K {fmt_label:<11} 1x_opaque      n={RUNS} min={min:6.2}ms med={med:6.2}ms p95={p95:6.2}ms max={max:6.2}ms pool_made={made_after_1} pool_mb={pooled_mb:.1}"
            );
        }

        // Case 2: 5-layer Normal stack (1 opaque + 4 translucent overlays)
        {
            let pool = TexturePool::default();
            let comp = Compositor::with_pool(&gpu.device, format, working, pool.clone());
            let mut layers: Vec<(LayerPlacement, &Picture, Option<&Picture>)> =
                vec![(whole(size), &base_pic, None)];
            for (i, pic) in overlay_pics.iter().enumerate() {
                let mut p = whole(size);
                p.opacity = 0.65;
                p.to_layer = [1.0, 0.0, (i as f32) * 12.5, 0.0, 1.0, (i as f32) * 7.25];
                layers.push((p, pic, None));
            }
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            comp.encode_layers(&gpu.device, &mut enc, &target, [20, 30, 40], &layers);
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("poll");
            let made_after_1 = pool.made();
            let pooled_mb = pool.pooled_bytes() as f64 / (1024.0 * 1024.0);

            let mut times = Vec::with_capacity(RUNS);
            for _ in 0..RUNS {
                let mut enc = gpu.device.create_command_encoder(&Default::default());
                comp.encode_layers(&gpu.device, &mut enc, &target, [20, 30, 40], &layers);
                let t0 = Instant::now();
                gpu.queue.submit([enc.finish()]);
                gpu.device
                    .poll(wgpu::PollType::wait_indefinitely())
                    .expect("poll");
                times.push(t0.elapsed().as_secs_f64() * 1000.0);
            }
            let (min, med, p95, max) = stats(times);
            println!(
                "P4.2 4K {fmt_label:<11} 5x_normal      n={RUNS} min={min:6.2}ms med={med:6.2}ms p95={p95:6.2}ms max={max:6.2}ms pool_made={made_after_1} pool_mb={pooled_mb:.1}"
            );
        }

        // Case 3: 5-layer stack with 1 Multiply blend mode (fallback reference)
        {
            let pool = TexturePool::default();
            let comp = Compositor::with_pool(&gpu.device, format, working, pool.clone());
            let mut layers: Vec<(LayerPlacement, &Picture, Option<&Picture>)> =
                vec![(whole(size), &base_pic, None)];
            for (i, pic) in overlay_pics.iter().enumerate() {
                let mut p = whole(size);
                p.opacity = 0.65;
                if i == 2 {
                    p.blend_mode = blend_index("multiply").unwrap();
                }
                layers.push((p, pic, None));
            }
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            comp.encode_layers(&gpu.device, &mut enc, &target, [20, 30, 40], &layers);
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("poll");
            let made_after_1 = pool.made();
            let pooled_mb = pool.pooled_bytes() as f64 / (1024.0 * 1024.0);

            let mut times = Vec::with_capacity(RUNS);
            for _ in 0..RUNS {
                let mut enc = gpu.device.create_command_encoder(&Default::default());
                comp.encode_layers(&gpu.device, &mut enc, &target, [20, 30, 40], &layers);
                let t0 = Instant::now();
                gpu.queue.submit([enc.finish()]);
                gpu.device
                    .poll(wgpu::PollType::wait_indefinitely())
                    .expect("poll");
                times.push(t0.elapsed().as_secs_f64() * 1000.0);
            }
            let (min, med, p95, max) = stats(times);
            println!(
                "P4.2 4K {fmt_label:<11} 5x_multiply    n={RUNS} min={min:6.2}ms med={med:6.2}ms p95={p95:6.2}ms max={max:6.2}ms pool_made={made_after_1} pool_mb={pooled_mb:.1}"
            );
        }
    }
}
