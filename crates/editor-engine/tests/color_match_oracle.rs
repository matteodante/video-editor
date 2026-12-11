#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_engine::color_match::{
    compute_shot_color_match, compute_shot_color_match_rgba8, delta_e_76, delta_e_2000, srgb_to_lab,
};
use editor_gpu::compositing::{Compositor, LayerPlacement, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::effect_chain::{ChainPass, EffectChain};
use editor_gpu::working::WorkingFormat;

/// 24 classic ColorChecker-like sRGB patches (dark skin, light skin, blue sky, foliage,
/// blue flower, bluish green, orange, purplish blue, moderate red, purple, yellow green,
/// orange yellow, blue, green, red, yellow, magenta, cyan, plus 6 neutral ramp steps).
const COLOR_CHECKER_PATCHES: [[f32; 3]; 24] = [
    [0.451, 0.322, 0.267], // Dark skin
    [0.761, 0.588, 0.510], // Light skin
    [0.384, 0.478, 0.616], // Blue sky
    [0.341, 0.424, 0.263], // Foliage
    [0.522, 0.502, 0.694], // Blue flower
    [0.404, 0.741, 0.667], // Bluish green
    [0.839, 0.494, 0.173], // Orange
    [0.314, 0.357, 0.651], // Purplish blue
    [0.757, 0.353, 0.388], // Moderate red
    [0.369, 0.235, 0.424], // Purple
    [0.616, 0.737, 0.251], // Yellow green
    [0.878, 0.639, 0.180], // Orange yellow
    [0.220, 0.239, 0.588], // Blue
    [0.275, 0.580, 0.286], // Green
    [0.686, 0.212, 0.235], // Red
    [0.906, 0.780, 0.122], // Yellow
    [0.733, 0.337, 0.584], // Magenta
    [0.031, 0.522, 0.631], // Cyan
    [0.953, 0.953, 0.949], // White 9.5
    [0.784, 0.784, 0.784], // Neutral 8
    [0.627, 0.627, 0.627], // Neutral 6.5
    [0.478, 0.478, 0.478], // Neutral 5
    [0.333, 0.333, 0.333], // Neutral 3.5
    [0.204, 0.204, 0.204], // Black 2
];

fn build_chart_image(
    patch_w: u32,
    patch_h: u32,
    transform: impl Fn([f32; 3]) -> [f32; 3],
) -> (u32, u32, Vec<[f32; 4]>) {
    let cols = 6u32;
    let rows = 4u32;
    let w = cols * patch_w;
    let h = rows * patch_h;
    let mut pixels = vec![[0.0f32; 4]; (w * h) as usize];
    for row in 0..rows {
        for col in 0..cols {
            let patch = COLOR_CHECKER_PATCHES[(row * cols + col) as usize];
            let rgb = transform(patch);
            for dy in 0..patch_h {
                for dx in 0..patch_w {
                    let x = col * patch_w + dx;
                    let y = row * patch_h + dy;
                    pixels[(y * w + x) as usize] = [rgb[0], rgb[1], rgb[2], 1.0];
                }
            }
        }
    }
    (w, h, pixels)
}

fn render_color_match_on_gpu(
    gpu: &Gpu,
    w: u32,
    h: u32,
    src_pixels: &[[f32; 4]],
    uniforms: &[u8],
) -> Vec<[f32; 4]> {
    let format = wgpu::TextureFormat::Rgba32Float;
    let chain = EffectChain::new(&gpu.device, format, WorkingFormat::Float32).expect("chain");
    let src_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("color-match-oracle-src"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let raw: Vec<u8> = src_pixels
        .iter()
        .flat_map(|p| p.iter().flat_map(|v| v.to_le_bytes()))
        .collect();
    gpu.queue.write_texture(
        src_tex.as_image_copy(),
        &raw,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 16),
            rows_per_image: Some(h),
        },
        src_tex.size(),
    );
    let src_pic = Picture::from_view(src_tex.create_view(&Default::default()));

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let out_pic = chain
        .paint(
            &gpu.device,
            &mut enc,
            &src_pic,
            (w, h),
            &[ChainPass::Single {
                kind: "gpu-color-match",
                uniforms,
            }],
        )
        .expect("paint gpu-color-match");

    let comp = Compositor::new(&gpu.device, format, WorkingFormat::Float32);
    let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("color-match-oracle-out"),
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
    let placement = LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, w as f32, h as f32],
        viewport: [0.0, 0.0, w as f32, h as f32],
        opacity: 1.0,
        blend_mode: 0,
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks: Default::default(),
    };
    let row_bytes = (w as usize) * 16;
    let padded = row_bytes.div_ceil(256) * 256;
    let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("color-match-oracle-readback"),
        size: (padded * h as usize) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    comp.encode_picture(&gpu.device, &mut enc, &out_tex, &[(placement, &out_pic)]);
    enc.copy_texture_to_buffer(
        out_tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: Some(h),
            },
        },
        out_tex.size(),
    );
    gpu.queue.submit([enc.finish()]);
    let slice = readback.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let mapped = slice.get_mapped_range().expect("mapped");
    let word = |at: usize| f32::from_le_bytes(mapped[at..at + 4].try_into().unwrap());
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        for x in 0..w as usize {
            let at = y * padded + x * 16;
            out.push([word(at), word(at + 4), word(at + 8), word(at + 12)]);
        }
    }
    out
}

#[test]
fn shot_color_match_recovers_wb_exposure_contrast_shift_within_delta_e_2() {
    let gpu = Gpu::new(true).expect("the GPU");
    let (w, h, reference) = build_chart_image(16, 16, |rgb| rgb);

    // Create a badly mismatched camera B shot:
    // - Cool/greenish white balance + underexposure + lifted blacks + flatter contrast/gamma.
    let (_w2, _h2, mismatched) = build_chart_image(16, 16, |rgb| {
        [
            (rgb[0].powf(1.22) * 0.72 + 0.045).clamp(0.0, 1.0),
            (rgb[1].powf(1.10) * 0.84 + 0.025).clamp(0.0, 1.0),
            (rgb[2].powf(0.92) * 0.94 + 0.030).clamp(0.0, 1.0),
        ]
    });

    // Verify the mismatch before correction is large (well above Delta-E 10).
    let mut before_de76 = 0.0;
    let mut before_de00 = 0.0;
    for (r, m) in reference.iter().zip(mismatched.iter()) {
        let lab_r = srgb_to_lab([r[0] as f64, r[1] as f64, r[2] as f64]);
        let lab_m = srgb_to_lab([m[0] as f64, m[1] as f64, m[2] as f64]);
        before_de76 += delta_e_76(lab_r, lab_m);
        before_de00 += delta_e_2000(lab_r, lab_m);
    }
    let n = reference.len() as f64;
    before_de76 /= n;
    before_de00 /= n;
    assert!(
        before_de76 > 10.0,
        "test shift should be significant, got before_de76={before_de76:.2}"
    );

    // Solve Shot Color Match CDL and execute the real WGSL shader on GPU!
    let matched = compute_shot_color_match(&mismatched, &reference);
    let uniforms = matched.cdl.to_uniform_bytes(1.0);
    let gpu_corrected = render_color_match_on_gpu(&gpu, w, h, &mismatched, &uniforms);

    let mut after_de76 = 0.0;
    let mut after_de00 = 0.0;
    for (r, c) in reference.iter().zip(gpu_corrected.iter()) {
        let lab_r = srgb_to_lab([r[0] as f64, r[1] as f64, r[2] as f64]);
        let lab_c = srgb_to_lab([c[0] as f64, c[1] as f64, c[2] as f64]);
        after_de76 += delta_e_76(lab_r, lab_c);
        after_de00 += delta_e_2000(lab_r, lab_c);
    }
    after_de76 /= n;
    after_de00 /= n;

    eprintln!(
        "color_match_oracle: before dE76={before_de76:.3} dE2000={before_de00:.3} -> after GPU dE76={after_de76:.3} dE2000={after_de00:.3} (cdl={:?})",
        matched.cdl
    );

    assert!(
        after_de76 < 2.0,
        "mean CIE76 Delta-E after gpu-color-match was {after_de76:.3} (must be < 2.0)"
    );
    assert!(
        after_de00 < 2.0,
        "mean CIEDE2000 after gpu-color-match was {after_de00:.3} (must be < 2.0)"
    );
}

#[test]
fn shot_color_match_rgba8_and_specular_highlight_resilience() {
    let gpu = Gpu::new(true).expect("the GPU");
    let (w, h, reference) = build_chart_image(16, 16, |rgb| rgb);

    // Warm overexposed shot with 1% injected HDR specular highlights in the float input.
    let (_w2, _h2, mut mismatched) = build_chart_image(16, 16, |rgb| {
        [
            (rgb[0].powf(0.88) * 0.92 + 0.02).clamp(0.0, 1.0),
            (rgb[1].powf(1.05) * 0.80 + 0.01).clamp(0.0, 1.0),
            (rgb[2].powf(1.18) * 0.68 + 0.03).clamp(0.0, 1.0),
        ]
    });
    // Inject specular spikes on 1% of pixels (not scored in patch body check, tests outlier clipping)
    let mut specular_flags = vec![false; mismatched.len()];
    for (i, px) in mismatched.iter_mut().enumerate() {
        if i % 101 == 0 {
            *px = [8.0, 7.5, 7.0, 1.0];
            specular_flags[i] = true;
        }
    }

    let matched = compute_shot_color_match(&mismatched, &reference);
    let uniforms = matched.cdl.to_uniform_bytes(1.0);
    let gpu_corrected = render_color_match_on_gpu(&gpu, w, h, &mismatched, &uniforms);

    let mut de76_sum = 0.0;
    let mut de00_sum = 0.0;
    let mut count = 0usize;
    let mut max_specular_out = 0.0f32;
    for (i, (r, c)) in reference.iter().zip(gpu_corrected.iter()).enumerate() {
        if specular_flags[i] {
            max_specular_out = max_specular_out.max(c[0]);
            continue;
        }
        let lab_r = srgb_to_lab([r[0] as f64, r[1] as f64, r[2] as f64]);
        let lab_c = srgb_to_lab([c[0] as f64, c[1] as f64, c[2] as f64]);
        de76_sum += delta_e_76(lab_r, lab_c);
        de00_sum += delta_e_2000(lab_r, lab_c);
        count += 1;
    }
    let mean_de76 = de76_sum / count as f64;
    let mean_de00 = de00_sum / count as f64;
    eprintln!(
        "color_match_specular_oracle: mean dE76={mean_de76:.3} dE2000={mean_de00:.3}, max_specular_out={max_specular_out:.2}"
    );
    assert!(
        mean_de76 < 2.0,
        "specular-resilient mean dE76={mean_de76:.3} >= 2.0"
    );
    assert!(
        mean_de00 < 2.0,
        "specular-resilient mean dE2000={mean_de00:.3} >= 2.0"
    );
    // Specular HDR pixels remain unclamped above 1.0!
    assert!(
        max_specular_out > 2.0,
        "specular HDR pixel was clipped: {max_specular_out}"
    );

    // Also verify the 8-bit RGBA entry point produces a close match.
    let to_rgba8 = |pixels: &[[f32; 4]]| -> Vec<u8> {
        pixels
            .iter()
            .flat_map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8))
            .collect()
    };
    let (_, _, clean_mismatched) = build_chart_image(16, 16, |rgb| {
        [
            (rgb[0].powf(0.88) * 0.92 + 0.02).clamp(0.0, 1.0),
            (rgb[1].powf(1.05) * 0.80 + 0.01).clamp(0.0, 1.0),
            (rgb[2].powf(1.18) * 0.68 + 0.03).clamp(0.0, 1.0),
        ]
    });
    let matched8 =
        compute_shot_color_match_rgba8(&to_rgba8(&clean_mismatched), &to_rgba8(&reference));
    assert!(matched8.sample_count > 0);
    for ch in 0..3 {
        assert!(
            (matched8.cdl.slope[ch] - matched.cdl.slope[ch]).abs() < 0.15,
            "8-bit vs float slope mismatch on ch {ch}: {:?} vs {:?}",
            matched8.cdl,
            matched.cdl
        );
    }
}
