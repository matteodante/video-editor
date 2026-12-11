#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use editor_core::puppet::{
    BezierWarpSpec, LiquifyBrush, LiquifySpec, LiquifyStroke, MeshWarpGrid, PuppetArapSolver,
    PuppetMesh, PuppetMeshConfig, PuppetPin, bake_liquify_field, triangulate_rgba_silhouette,
};
use editor_engine::render_graph::{WarpOp, WarpPass};
use editor_gpu::compositing::Picture;
use editor_gpu::device::Gpu;
use editor_gpu::effects::liquify::LiquifyFilterMode;
use editor_gpu::effects::puppet::PuppetRenderOptions;
use editor_gpu::pool::TexturePool;
use editor_gpu::working::{self, WorkingFormat};
use std::time::Instant;

fn f16_to_f32(h: u16) -> f32 {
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

fn readback_rgba_f32(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<[f32; 4]> {
    let w = texture.width();
    let h = texture.height();
    let bpp = match texture.format() {
        wgpu::TextureFormat::Rgba16Float => 8u32,
        wgpu::TextureFormat::Rgba32Float => 16u32,
        other => panic!("unsupported readback format {other:?}"),
    };
    let row_bytes = (w * bpp) as usize;
    let padded = row_bytes.div_ceil(256) * 256;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("puppet_warp readback"),
        size: (padded * h as usize) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: Some(h),
            },
        },
        texture.size(),
    );
    gpu.queue.submit([enc.finish()]);
    let slice = buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mapped = slice.get_mapped_range().unwrap();

    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        for x in 0..w as usize {
            if bpp == 8 {
                let at = y * padded + x * 8;
                let ch = |c: usize| {
                    let bits = u16::from_le_bytes([mapped[at + c * 2], mapped[at + c * 2 + 1]]);
                    f16_to_f32(bits)
                };
                out.push([ch(0), ch(1), ch(2), ch(3)]);
            } else {
                let at = y * padded + x * 16;
                let ch = |c: usize| {
                    f32::from_le_bytes(mapped[at + c * 4..at + c * 4 + 4].try_into().unwrap())
                };
                out.push([ch(0), ch(1), ch(2), ch(3)]);
            }
        }
    }
    out
}

fn rgba_f32_to_u8(pixels: &[[f32; 4]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len() * 4);
    for p in pixels {
        for &c in p {
            assert!(c.is_finite(), "non-finite output pixel channel: {p:?}");
            out.push((c.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    out
}

fn make_character_arm_torso_rgba(w: u32, h: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            // Blue torso: x in [50..114], y in [40..216]
            let in_torso = (50..114).contains(&x) && (40..216).contains(&y);
            // Red arm extending right from shoulder: x in [110..224], y in [68..108]
            let in_arm = (110..224).contains(&x) && (68..108).contains(&y);
            if in_arm {
                rgba[idx..idx + 4].copy_from_slice(&[240, 36, 36, 255]);
            } else if in_torso {
                rgba[idx..idx + 4].copy_from_slice(&[36, 92, 240, 255]);
            }
        }
    }
    rgba
}

fn make_pattern_rgba(w: u32, h: u32) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let r = ((x * 255) / w.max(1)) as u8;
            let g = ((y * 255) / h.max(1)) as u8;
            let checker = ((x / 16 + y / 16) % 2) as u8;
            let b = if checker == 0 { 40 } else { 220 };
            let a = if x < 8 || y < 8 { 180 } else { 255 };
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }
    rgba
}

#[test]
fn puppet_character_arm_torso_arap_starch_and_overlap_depth_on_gpu() {
    let gpu = Gpu::new(true).expect("GPU adapter");
    let w = 256u32;
    let h = 256u32;
    let rgba = make_character_arm_torso_rgba(w, h);

    let mesh = triangulate_rgba_silhouette(
        &rgba,
        w,
        h,
        &PuppetMeshConfig {
            expansion_px: 2.0,
            density: 16,
            alpha_threshold: 0.1,
        },
    )
    .expect("triangulate character");
    assert!(mesh.is_watertight_manifold());

    let src_pic = Picture::upload(&gpu.device, &gpu.queue, &rgba, (w, h));

    // 6-pin character rig: 2 torso anchors, 1 torso starch, 1 elbow bend, 1 hand dragged across torso, 1 hand overlap.
    let make_pins = |hand_overlap: f32| {
        vec![
            PuppetPin::position("torso_top", [82.0, 60.0], [82.0, 60.0]),
            PuppetPin::position("torso_bot", [82.0, 196.0], [82.0, 196.0]),
            PuppetPin::starch("torso_rigid", [82.0, 128.0], 8.0, 64.0),
            PuppetPin::bend("elbow_bend", [148.0, 88.0], 15.0, 1.0),
            PuppetPin::position("hand_pos", [210.0, 88.0], [82.0, 136.0]),
            PuppetPin::overlap("hand_depth", [210.0, 88.0], hand_overlap, 96.0),
        ]
    };

    let formats: Vec<(WorkingFormat, wgpu::TextureFormat)> =
        if working::supported(&gpu.device, WorkingFormat::Float32) {
            vec![
                (WorkingFormat::Float16, wgpu::TextureFormat::Rgba16Float),
                (WorkingFormat::Float32, wgpu::TextureFormat::Rgba32Float),
            ]
        } else {
            vec![(WorkingFormat::Float16, wgpu::TextureFormat::Rgba16Float)]
        };

    for (working_fmt, tex_fmt) in formats {
        let pool = TexturePool::default();
        let pass = WarpPass::new(&gpu.device, tex_fmt, working_fmt, pool.clone());

        // Case A: Hand Overlap = +12.0 (foreground red arm crosses IN FRONT OF blue torso)
        let pins_front = make_pins(12.0);
        let mut solver = PuppetArapSolver::new(mesh.clone(), &pins_front);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (out_front, _) = pass
            .render_puppet_with_solver(
                &gpu.device,
                &gpu.queue,
                &mut enc,
                &src_pic,
                (w, h),
                &mut solver,
                &pins_front,
                14,
                PuppetRenderOptions::default(),
            )
            .unwrap();
        gpu.queue.submit([enc.finish()]);
        let front_f32 = readback_rgba_f32(&gpu, out_front.texture());
        drop(out_front);

        // Verify zero NaN/Inf and clean transparent background at corner (4, 4).
        for px in &front_f32 {
            assert!(px.iter().all(|c| c.is_finite()));
        }
        let bg = front_f32[(4 * w + 4) as usize];
        assert!(
            bg[3] <= 1e-4,
            "background corner should stay transparent: {bg:?}"
        );

        // Sample crossing region around (82, 136): red arm must dominate blue torso!
        let mut red_dominant_front = 0usize;
        for dy in -12i32..=12 {
            for dx in -12i32..=12 {
                let px = front_f32[((136 + dy) as usize) * (w as usize) + ((82 + dx) as usize)];
                if px[3] > 0.5 && px[0] > 0.65 && px[0] > px[2] + 0.3 {
                    red_dominant_front += 1;
                }
            }
        }
        assert!(
            red_dominant_front >= 50,
            "{working_fmt:?}: foreground Overlap pin must draw red arm in front of blue torso (red_dominant={red_dominant_front})"
        );

        // Case B: Flip Hand Overlap = -12.0 (red arm goes BEHIND blue torso)
        let pins_back = make_pins(-12.0);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (out_back, _) = pass
            .render_puppet_with_solver(
                &gpu.device,
                &gpu.queue,
                &mut enc,
                &src_pic,
                (w, h),
                &mut solver,
                &pins_back,
                14,
                PuppetRenderOptions::default(),
            )
            .unwrap();
        gpu.queue.submit([enc.finish()]);
        let back_f32 = readback_rgba_f32(&gpu, out_back.texture());
        drop(out_back);

        let mut blue_dominant_back = 0usize;
        for dy in -12i32..=12 {
            for dx in -12i32..=12 {
                let px = back_f32[((136 + dy) as usize) * (w as usize) + ((82 + dx) as usize)];
                if px[3] > 0.5 && px[2] > 0.65 && px[2] > px[0] + 0.3 {
                    blue_dominant_back += 1;
                }
            }
        }
        assert!(
            blue_dominant_back >= 150,
            "{working_fmt:?}: negative Overlap pin must place blue torso in front of red arm (blue_dominant={blue_dominant_back})"
        );

        assert_eq!(pool.live_bytes(), 0, "TexturePool must not leak live bytes");
    }
}

#[test]
fn identity_mesh_warp_and_bezier_warp_match_input_pixel_for_pixel() {
    let gpu = Gpu::new(true).expect("GPU adapter");
    let w = 128u32;
    let h = 128u32;
    let src_rgba = make_pattern_rgba(w, h);
    let src_pic = Picture::upload(&gpu.device, &gpu.queue, &src_rgba, (w, h));

    let pool = TexturePool::default();
    let pass = WarpPass::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
        pool.clone(),
    );

    // Identity 4x4 Mesh Warp
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let mesh_out = pass
        .render_mesh_warp(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &src_pic,
            (w, h),
            &MeshWarpGrid::identity(4, 4),
            8,
            1.0,
        )
        .unwrap();
    gpu.queue.submit([enc.finish()]);
    let mesh_u8 = rgba_f32_to_u8(&readback_rgba_f32(&gpu, mesh_out.texture()));
    drop(mesh_out);

    let max_mesh_err = src_rgba
        .iter()
        .zip(mesh_u8.iter())
        .map(|(&a, &b)| a.abs_diff(b))
        .max()
        .unwrap();
    assert_eq!(
        max_mesh_err, 0,
        "Identity Mesh Warp must match input pixel-for-pixel"
    );

    // Identity 12-point Bezier Warp
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let bez_out = pass
        .render_bezier_warp(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &src_pic,
            (w, h),
            &BezierWarpSpec::identity(),
            24,
            1.0,
        )
        .unwrap();
    gpu.queue.submit([enc.finish()]);
    let bez_u8 = rgba_f32_to_u8(&readback_rgba_f32(&gpu, bez_out.texture()));
    drop(bez_out);

    let max_bez_err = src_rgba
        .iter()
        .zip(bez_u8.iter())
        .map(|(&a, &b)| a.abs_diff(b))
        .max()
        .unwrap();
    assert_eq!(
        max_bez_err, 0,
        "Identity Bezier Warp must match input pixel-for-pixel"
    );

    // Non-identity Bezier Warp produces measurable distortion with zero NaN.
    let mut curved = BezierWarpSpec::identity();
    curved.top_tangent_left = [0.33, 0.25];
    curved.top_tangent_right = [0.67, 0.25];
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let curved_out = pass
        .render_bezier_warp(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &src_pic,
            (w, h),
            &curved,
            24,
            1.0,
        )
        .unwrap();
    gpu.queue.submit([enc.finish()]);
    let curved_u8 = rgba_f32_to_u8(&readback_rgba_f32(&gpu, curved_out.texture()));
    drop(curved_out);
    let changed_px = src_rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(curved_u8.as_chunks::<4>().0.iter())
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        changed_px > 1000,
        "curved Bezier Warp should visibly deform image, changed_px={changed_px}"
    );
    assert_eq!(pool.live_bytes(), 0);
}

#[test]
fn liquify_push_bloat_twirl_and_reconstruct_on_gpu() {
    let gpu = Gpu::new(true).expect("GPU adapter");
    let w = 128u32;
    let h = 128u32;
    let src_rgba = make_pattern_rgba(w, h);
    let src_pic = Picture::upload(&gpu.device, &gpu.queue, &src_rgba, (w, h));

    let pool = TexturePool::default();
    let pass = WarpPass::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
        pool.clone(),
    );

    let distort_spec = LiquifySpec {
        grid_width: 64,
        grid_height: 64,
        strokes: vec![
            LiquifyStroke {
                brush: LiquifyBrush::Push,
                points: vec![[0.25, 0.5], [0.55, 0.5]],
                radius: 0.22,
                pressure: 0.9,
                feather: 0.5,
            },
            LiquifyStroke {
                brush: LiquifyBrush::Bloat,
                points: vec![[0.5, 0.5]],
                radius: 0.25,
                pressure: 0.75,
                feather: 0.6,
            },
            LiquifyStroke {
                brush: LiquifyBrush::TwirlCw,
                points: vec![[0.65, 0.45]],
                radius: 0.22,
                pressure: 0.7,
                feather: 0.5,
            },
        ],
        distortion_scale: 1.0,
    };

    // Execute distorted stack via WarpPass::execute_stack
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let distorted_tex = pass
        .execute_stack(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &src_pic,
            (w, h),
            &[WarpOp::Liquify {
                spec: distort_spec.clone(),
                filter: LiquifyFilterMode::Bicubic,
            }],
        )
        .unwrap()
        .unwrap();
    gpu.queue.submit([enc.finish()]);
    let distorted_u8 = rgba_f32_to_u8(&readback_rgba_f32(&gpu, distorted_tex.texture()));
    drop(distorted_tex);

    let distorted_diff_px = src_rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(distorted_u8.as_chunks::<4>().0.iter())
        .filter(|(a, b)| {
            a[0].abs_diff(b[0]) > 4 || a[1].abs_diff(b[1]) > 4 || a[2].abs_diff(b[2]) > 4
        })
        .count();
    assert!(
        distorted_diff_px > 800,
        "Liquify Push+Bloat+Twirl should significantly warp pixels, got {distorted_diff_px}"
    );

    // Apply Reconstruct brush over entire canvas -> restores exact original pixels!
    let mut recon_spec = distort_spec;
    recon_spec.strokes.push(LiquifyStroke {
        brush: LiquifyBrush::Reconstruct,
        points: vec![[0.5, 0.5]],
        radius: 1.5,
        pressure: 1.0,
        feather: 0.0,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let recon_tex = pass
        .execute_stack(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &src_pic,
            (w, h),
            &[WarpOp::Liquify {
                spec: recon_spec,
                filter: LiquifyFilterMode::Bilinear,
            }],
        )
        .unwrap()
        .unwrap();
    gpu.queue.submit([enc.finish()]);
    let recon_u8 = rgba_f32_to_u8(&readback_rgba_f32(&gpu, recon_tex.texture()));
    drop(recon_tex);

    let max_recon_err = src_rgba
        .iter()
        .zip(recon_u8.iter())
        .map(|(&a, &b)| a.abs_diff(b))
        .max()
        .unwrap();
    assert_eq!(
        max_recon_err, 0,
        "Liquify Reconstruct must restore original pixels cleanly"
    );
    assert_eq!(pool.live_bytes(), 0);
}

#[test]
#[ignore = "needs --release and an uncontended GPU"]
fn bench_puppet_1000_tri_and_liquify_gpu_pass() {
    let gpu = Gpu::new(true).expect("GPU adapter");
    let size_1080p = (1920u32, 1080u32);
    let size_4k = (3840u32, 2160u32);

    // 1,056-triangle watertight Puppet mesh at 1080p.
    let mesh = PuppetMesh::from_grid(size_1080p.0, size_1080p.1, 24, 22);
    assert!(mesh.triangles.len() >= 1000);

    let src_1080p = make_pattern_rgba(size_1080p.0, size_1080p.1);
    let pic_1080p = Picture::upload(&gpu.device, &gpu.queue, &src_1080p, size_1080p);
    let src_4k = make_pattern_rgba(size_4k.0, size_4k.1);
    let pic_4k = Picture::upload(&gpu.device, &gpu.queue, &src_4k, size_4k);

    let pool = TexturePool::default();
    let pass = WarpPass::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
        pool.clone(),
    );

    let base_pins = vec![
        PuppetPin::position("p0", [300.0, 540.0], [300.0, 540.0]),
        PuppetPin::position("p1", [960.0, 540.0], [960.0, 540.0]),
        PuppetPin::starch("s0", [620.0, 540.0], 6.0, 260.0),
        PuppetPin::bend("b0", [1280.0, 540.0], 18.0, 1.05),
        PuppetPin::position("p2", [1620.0, 540.0], [1560.0, 660.0]),
        PuppetPin::overlap("o0", [1620.0, 540.0], 10.0, 320.0),
    ];
    let mut solver = PuppetArapSolver::new(mesh, &base_pins);

    let liq_spec = LiquifySpec {
        grid_width: 256,
        grid_height: 144,
        strokes: vec![
            LiquifyStroke {
                brush: LiquifyBrush::Push,
                points: vec![[0.2, 0.5], [0.45, 0.42]],
                radius: 0.18,
                pressure: 0.8,
                feather: 0.5,
            },
            LiquifyStroke {
                brush: LiquifyBrush::Bloat,
                points: vec![[0.65, 0.5]],
                radius: 0.22,
                pressure: 0.7,
                feather: 0.6,
            },
            LiquifyStroke {
                brush: LiquifyBrush::TwirlCw,
                points: vec![[0.5, 0.5]],
                radius: 0.2,
                pressure: 0.6,
                feather: 0.5,
            },
        ],
        distortion_scale: 1.0,
    };
    let liq_field = bake_liquify_field(&liq_spec, 16.0 / 9.0);
    let liq_disp_tex = pass
        .upload_liquify_field(&gpu.device, &gpu.queue, &liq_field)
        .unwrap();

    // Warm up 5 frames
    for f in 0..5 {
        let mut pins = base_pins.clone();
        pins[4].target_pos[1] = 540.0 + ((f as f32) * 0.4).sin() * 140.0;
        let deformed = solver.solve(&pins, 10);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let p_tex = pass
            .render_puppet_deformed(
                &gpu.device,
                &gpu.queue,
                &mut enc,
                &pic_1080p,
                size_1080p,
                &deformed,
                PuppetRenderOptions::default(),
            )
            .unwrap();
        let p_pic = Picture::from_pooled(p_tex);
        let _l_tex = pass.render_liquify_with_field_texture(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &p_pic,
            &liq_disp_tex,
            size_1080p,
            1.0,
            LiquifyFilterMode::Bilinear,
        );
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
    }

    let runs = 30usize;
    let mut cpu_arap_ms = Vec::with_capacity(runs);
    let mut combined_1080p_gpu_ms = Vec::with_capacity(runs);
    let mut liquify_4k_gpu_ms = Vec::with_capacity(runs);

    for f in 0..runs {
        let mut pins = base_pins.clone();
        pins[4].target_pos[1] = 540.0 + ((f as f32) * 0.35).sin() * 160.0;
        pins[3].rotation_deg = ((f as f32) * 0.35).cos() * 20.0;

        let t_cpu = Instant::now();
        let deformed = solver.solve(&pins, 10);
        cpu_arap_ms.push(t_cpu.elapsed().as_secs_f64() * 1000.0);

        // Combined 1080p Puppet (1,056 tris) + 1080p Liquify GPU pass
        let t_gpu = Instant::now();
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let p_tex = pass
            .render_puppet_deformed(
                &gpu.device,
                &gpu.queue,
                &mut enc,
                &pic_1080p,
                size_1080p,
                &deformed,
                PuppetRenderOptions::default(),
            )
            .unwrap();
        let p_pic = Picture::from_pooled(p_tex);
        let _l_tex = pass.render_liquify_with_field_texture(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &p_pic,
            &liq_disp_tex,
            size_1080p,
            1.0,
            LiquifyFilterMode::Bilinear,
        );
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        combined_1080p_gpu_ms.push(t_gpu.elapsed().as_secs_f64() * 1000.0);

        // Standalone 4K Liquify GPU pass
        let t_4k = Instant::now();
        let mut enc_4k = gpu.device.create_command_encoder(&Default::default());
        let _l4k = pass.render_liquify_with_field_texture(
            &gpu.device,
            &gpu.queue,
            &mut enc_4k,
            &pic_4k,
            &liq_disp_tex,
            size_4k,
            1.0,
            LiquifyFilterMode::Bilinear,
        );
        gpu.queue.submit([enc_4k.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        liquify_4k_gpu_ms.push(t_4k.elapsed().as_secs_f64() * 1000.0);
    }

    drop(liq_disp_tex);
    assert_eq!(pool.live_bytes(), 0, "benchmark must not leak pooled VRAM");

    let median = |mut v: Vec<f64>| {
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };
    let med_cpu = median(cpu_arap_ms);
    let med_1080p = median(combined_1080p_gpu_ms);
    let med_4k = median(liquify_4k_gpu_ms);

    println!(
        "PR-31 BENCH: 1,056-tri ARAP CPU solve = {med_cpu:.3} ms | 1080p Puppet+Liquify GPU = {med_1080p:.3} ms (limit <= 3.000 ms) | 4K Liquify GPU = {med_4k:.3} ms"
    );

    assert!(
        med_1080p <= 3.0,
        "combined 1080p 1,000-tri Puppet + Liquify GPU pass exceeded 3.0 ms budget: {med_1080p:.3} ms"
    );
}
