#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use editor_core::compose::Scene;
use editor_core::particles::{
    EmitterShape, ParticleBlendMode, ParticlePhysics, ParticleSystemSpec, ParticleVisual,
    SpriteKind, simulate_particles_cpu,
};
use editor_core::project::{Camera3D, CameraNodeMode, CameraViewPreset, Project, SCHEMA_VERSION};
use editor_core::scene3d_camera::{evaluate_camera_3d, resolve_camera_state};
use editor_engine::render_graph::{
    ParticleLayerInput, ParticlePass, build_sim_uniforms, collect_scene_particle_emitters,
};
use editor_gpu::compositing::{Compositor, LayerPlacement, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::pool::TexturePool;
use editor_gpu::scene3d::{Scene3dQuad, Scene3dRenderer};
use editor_gpu::working::WorkingFormat;
use glam::{Mat4, Vec3};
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

fn readback_picture_rgba8(
    gpu: &Gpu,
    compositor: &Compositor,
    pic: &Picture,
    size: (u32, u32),
    format: wgpu::TextureFormat,
) -> Vec<u8> {
    let (w, h) = size;
    let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("particles test target"),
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
    let bpp: u32 = match format {
        wgpu::TextureFormat::Rgba16Float => 8,
        wgpu::TextureFormat::Rgba32Float => 16,
        other => panic!("unexpected format {other:?}"),
    };
    let row_bytes = (w * bpp) as usize;
    let padded = row_bytes.div_ceil(256) * 256;
    let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("particles test readback"),
        size: (padded * h as usize) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    compositor.encode_picture(&gpu.device, &mut enc, &out_tex, &[(placement, pic)]);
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
        .unwrap();
    let mapped = slice.get_mapped_range().unwrap();

    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let dst = (y * w as usize + x) * 4;
            let src = y * padded + x * bpp as usize;
            for c in 0..4 {
                let f = if bpp == 8 {
                    let bits = u16::from_le_bytes([mapped[src + c * 2], mapped[src + c * 2 + 1]]);
                    f16_to_f32(bits)
                } else {
                    f32::from_le_bytes(mapped[src + c * 4..src + c * 4 + 4].try_into().unwrap())
                };
                rgba[dst + c] = (f.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
    rgba
}

fn solid_picture(gpu: &Gpu, rgba: [u8; 4], size: (u32, u32)) -> Picture {
    let pixels: Vec<u8> = (0..(size.0 * size.1)).flat_map(|_| rgba).collect();
    Picture::upload(&gpu.device, &gpu.queue, &pixels, size)
}

fn empty_project(w: u32, h: u32, fps: f64) -> Project {
    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": {w}, "height": {h}, "fps": {fps}, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [],
                "items": [],
                "transitions": [],
                "keyframes": []
            }}
        }}"##
    );
    Project::parse(&json).expect("parse empty project")
}

#[test]
fn cpu_oracle_matches_gpu_compute_simulation_within_tolerance() {
    let gpu = Gpu::new(true).expect("GPU");
    let pool = TexturePool::default();
    let mut pass = ParticlePass::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
        pool,
    );

    let mut spec = ParticleSystemSpec::sparks();
    spec.emitter_shape = EmitterShape::Sphere { radius: 60.0 };
    spec.max_particles = 1024;
    spec.birth_rate = 1200.0;
    spec.lifetime_sec = 2.0;

    let frame = 75i64;
    let fps = 30.0f32;
    let cpu = simulate_particles_cpu(&spec, frame, fps);
    let uniforms = build_sim_uniforms(&spec, frame, fps);

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let dispatched =
        pass.renderer_mut()
            .encode_simulate(&gpu.device, &gpu.queue, &mut enc, &uniforms);
    assert_eq!(dispatched, 1024);
    gpu.queue.submit([enc.finish()]);

    let gpu_states = pass
        .renderer()
        .readback_particles(&gpu.device, &gpu.queue, 1024)
        .expect("readback GPU particles");
    assert_eq!(gpu_states.len(), cpu.len());

    let mut alive_count = 0usize;
    let mut max_pos_err = 0.0_f32;
    let mut max_color_err = 0.0_f32;
    for (idx, (c, g)) in cpu.iter().zip(gpu_states.iter()).enumerate() {
        let g_alive = g.attrs[2] > 0.5;
        assert_eq!(c.alive, g_alive, "alive mismatch at slot {idx}");
        if !c.alive {
            continue;
        }
        alive_count += 1;
        for axis in 0..3 {
            let err = (c.position[axis] - g.pos_size[axis]).abs();
            max_pos_err = max_pos_err.max(err);
            assert!(
                err < 2.0e-3,
                "slot {idx} pos[{axis}] diverged: cpu={} gpu={} err={err}",
                c.position[axis],
                g.pos_size[axis]
            );
        }
        let size_err = (c.size - g.pos_size[3]).abs();
        assert!(
            size_err < 1.0e-4,
            "slot {idx} size diverged: cpu={} gpu={}",
            c.size,
            g.pos_size[3]
        );
        for ch in 0..4 {
            let err = (c.color[ch] - g.color[ch]).abs();
            max_color_err = max_color_err.max(err);
            assert!(
                err < 1.0e-4,
                "slot {idx} color[{ch}] diverged: cpu={} gpu={}",
                c.color[ch],
                g.color[ch]
            );
        }
    }
    assert!(
        alive_count > 500,
        "expected >500 alive particles, got {alive_count}"
    );
    assert!(max_pos_err < 2.0e-3);
    assert!(max_color_err < 1.0e-4);
}

#[test]
fn random_seek_determinism_on_gpu_is_bit_identical_to_sequential_playback() {
    let gpu = Gpu::new(true).expect("GPU");
    let size = (320u32, 180u32);
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let scene3d = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let mut pass = ParticlePass::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );

    let proj = empty_project(size.0, size.1, 30.0);
    let scene = Scene::root(&proj);
    let camera = resolve_camera_state(&scene, 0, CameraViewPreset::ActiveCamera, None);

    let mut spec = ParticleSystemSpec::sparks();
    spec.max_particles = 4_000;
    spec.birth_rate = 1_500.0;
    spec.lifetime_sec = 2.0;

    let mut render_frame = |f: i64| -> Vec<u8> {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let pic = pass.render_standalone(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &scene3d,
            size,
            &camera,
            &spec,
            f,
            30.0,
            None,
        );
        gpu.queue.submit([enc.finish()]);
        readback_picture_rgba8(&gpu, &compositor, &pic, size, format)
    };

    // Sequential playback 0..=120, capturing frames 30, 60, and 120.
    let mut seq_30 = Vec::new();
    let mut seq_60 = Vec::new();
    let mut seq_120 = Vec::new();
    for f in [0, 10, 20, 30, 45, 60, 90, 120] {
        let rgba = render_frame(f);
        match f {
            30 => seq_30 = rgba,
            60 => seq_60 = rgba,
            120 => seq_120 = rgba,
            _ => {}
        }
    }

    // Random / reverse seek order: 120 -> 30 -> 60 -> 120.
    let seek_120_a = render_frame(120);
    let seek_30 = render_frame(30);
    let seek_60 = render_frame(60);
    let seek_120_b = render_frame(120);

    // Confirm frames contain non-zero rendered particles.
    let lit_pixels_120 = seq_120
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[3] > 10)
        .count();
    assert!(
        lit_pixels_120 > 100,
        "expected visible particles at frame 120, got {lit_pixels_120} lit pixels"
    );

    assert_eq!(
        seq_30, seek_30,
        "frame 30 must be bit-identical on random seek"
    );
    assert_eq!(
        seq_60, seek_60,
        "frame 60 must be bit-identical on random seek"
    );
    assert_eq!(
        seq_120, seek_120_a,
        "frame 120 (first seek) must be bit-identical"
    );
    assert_eq!(
        seq_120, seek_120_b,
        "frame 120 (repeat seek) must be bit-identical"
    );
    assert_eq!(compositor.pool().live_bytes(), 0);
}

#[test]
fn orbiting_2node_camera_parallax_and_3d_plane_depth_occlusion() {
    let gpu = Gpu::new(true).expect("GPU");
    let size = (320u32, 180u32);
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let scene3d = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let mut pass = ParticlePass::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );

    let proj = empty_project(size.0, size.1, 30.0);
    let scene = Scene::root(&proj);

    // 25,000-particle bright orange spark emitter at world origin Z = 0.
    let mut sparks = ParticleSystemSpec::sparks();
    sparks.max_particles = 25_000;
    sparks.birth_rate = 12_500.0;
    sparks.lifetime_sec = 2.0;
    sparks.emitter_shape = EmitterShape::Sphere { radius: 40.0 };
    sparks.initial_speed = 110.0;
    sparks.physics.gravity = [0.0, 60.0, 0.0];
    sparks.visual.size_over_life = vec![(0.0, 12.0), (1.0, 4.0)];

    // Opaque blue 3D occluder plane sitting IN FRONT of the emitter at Z = -140 on the left half.
    let blue_pic = solid_picture(&gpu, [10, 30, 235, 255], (32, 32));
    let occluder = Scene3dQuad::opaque(
        &blue_pic,
        Mat4::from_translation(Vec3::new(-75.0, 0.0, -140.0)),
        (140.0, 180.0),
    );

    let make_orbit_camera = |angle_deg: f64| {
        let rad = angle_deg.to_radians();
        let dist = 420.0;
        let mut cam = Camera3D::with_defaults("orbit", "t0", 0, 300, f64::from(size.0));
        cam.mode = CameraNodeMode::TwoNode;
        cam.position = [dist * rad.sin(), -20.0, -dist * rad.cos()];
        cam.point_of_interest = [0.0, 0.0, 0.0];
        evaluate_camera_3d(&scene, &cam, 0)
    };

    let cam_front = make_orbit_camera(0.0);
    let cam_left = make_orbit_camera(-28.0);
    let cam_right = make_orbit_camera(28.0);

    // 1) Depth occlusion test at front view: left half covered by blue plane must NOT receive
    //    orange spark light from particles behind Z = -140, while right half shows bright sparks.
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let occluded_pic = pass.render_bin_with_particles(
        &gpu.device,
        &gpu.queue,
        &mut enc,
        &scene3d,
        size,
        &cam_front,
        &[occluder],
        &[ParticleLayerInput::new(&sparks)],
        60,
        30.0,
    );
    gpu.queue.submit([enc.finish()]);
    let rgba_occ = readback_picture_rgba8(&gpu, &compositor, &occluded_pic, size, format);
    drop(occluded_pic);

    // Check pixel deep inside the front blue plane (x = 90, y = 90): should remain pure blue.
    let occ_idx = ((90 * size.0 + 90) * 4) as usize;
    let occ_px = &rgba_occ[occ_idx..occ_idx + 4];
    assert!(
        occ_px[2] > 200 && occ_px[0] < 30,
        "opaque 3D plane at Z=-140 must occlude sparks behind it, got {occ_px:?}"
    );

    // Right side (unoccluded) must show bright orange/yellow sparks (high R channel).
    let mut right_spark_pixels = 0usize;
    for y in 20..(size.1 - 20) {
        for x in (size.0 / 2 + 10)..(size.0 - 10) {
            let idx = ((y * size.0 + x) * 4) as usize;
            if rgba_occ[idx] > 140 && rgba_occ[idx + 2] < 160 {
                right_spark_pixels += 1;
            }
        }
    }
    assert!(
        right_spark_pixels > 150,
        "unoccluded right side should show bright sparks, got {right_spark_pixels} pixels"
    );

    // 2) Parallax shift test: place emitter offset in Z (+120) so orbiting camera left vs right
    //    shifts the projected screen-space centroid horizontally.
    let mut parallax_spec = sparks.clone();
    parallax_spec.emitter_origin = [0.0, 0.0, 120.0];

    let centroid_x = |pass: &mut ParticlePass, cam: &editor_core::project::Scene3dCameraState| {
        let mut e = gpu.device.create_command_encoder(&Default::default());
        let p = pass.render_standalone(
            &gpu.device,
            &gpu.queue,
            &mut e,
            &scene3d,
            size,
            cam,
            &parallax_spec,
            60,
            30.0,
            None,
        );
        gpu.queue.submit([e.finish()]);
        let buf = readback_picture_rgba8(&gpu, &compositor, &p, size, format);
        let mut sum_x = 0.0_f64;
        let mut weight = 0.0_f64;
        for y in 0..size.1 {
            for x in 0..size.0 {
                let i = ((y * size.0 + x) * 4) as usize;
                let w = f64::from(buf[i]) + f64::from(buf[i + 1]);
                if w > 40.0 {
                    sum_x += f64::from(x) * w;
                    weight += w;
                }
            }
        }
        assert!(weight > 1000.0, "expected visible particles for parallax");
        sum_x / weight
    };

    let cx_left = centroid_x(&mut pass, &cam_left);
    let cx_right = centroid_x(&mut pass, &cam_right);
    assert!(
        (cx_right - cx_left).abs() > 25.0,
        "orbiting 2-node camera must induce strong 3D parallax (left={cx_left:.1}, right={cx_right:.1})"
    );
    assert_eq!(compositor.pool().live_bytes(), 0);
}

#[test]
fn float32_without_blendable_custom_sprite_and_zero_leaks_on_drop() {
    let gpu = Gpu::without_features(true, wgpu::Features::FLOAT32_BLENDABLE)
        .expect("GPU without FLOAT32_BLENDABLE");
    let size = (160u32, 90u32);
    let format = wgpu::TextureFormat::Rgba32Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float32);
    let pool = compositor.pool().clone();

    let proj = empty_project(size.0, size.1, 30.0);
    let scene = Scene::root(&proj);
    let camera = resolve_camera_state(&scene, 0, CameraViewPreset::ActiveCamera, None);

    // Custom textured sprite + layer metadata roundtrip check.
    let sprite_pic = solid_picture(&gpu, [255, 180, 90, 255], (16, 16));
    let spec = ParticleSystemSpec {
        emitter_shape: EmitterShape::Layer {
            width: 80.0,
            height: 40.0,
        },
        emitter_origin: [0.0, 0.0, 0.0],
        emitter_direction: [0.0, -1.0, 0.0],
        emitter_spread_deg: 20.0,
        initial_speed: 60.0,
        speed_randomness: 0.2,
        physics: ParticlePhysics::default(),
        visual: ParticleVisual {
            size_over_life: vec![(0.0, 14.0), (1.0, 6.0)],
            color_over_life: vec![(0.0, [1.5, 1.1, 0.4, 1.0]), (1.0, [0.8, 0.2, 0.1, 0.0])],
            sprite_kind: SpriteKind::Texture,
            motion_blur_stretch: 0.5,
            blend_mode: ParticleBlendMode::Additive,
        },
        seed: 99,
        birth_rate: 400.0,
        lifetime_sec: 1.5,
        lifetime_randomness: 0.1,
        max_particles: 512,
        substeps_per_frame: 1,
    };

    {
        let scene3d =
            Scene3dRenderer::new(&gpu.device, format, WorkingFormat::Float32, pool.clone());
        let mut pass = ParticlePass::new(&gpu.device, format, WorkingFormat::Float32, pool.clone());

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let pic = pass.render_standalone(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &scene3d,
            size,
            &camera,
            &spec,
            30,
            30.0,
            Some(&sprite_pic),
        );
        gpu.queue.submit([enc.finish()]);
        let rgba = readback_picture_rgba8(&gpu, &compositor, &pic, size, format);
        let lit = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] > 40)
            .count();
        assert!(
            lit > 50,
            "Rgba32Float textured sprite render produced {lit} lit pixels"
        );
        assert!(pass.renderer().particle_buffer_bytes() > 0);
        drop(pic);
        assert_eq!(pool.live_bytes(), 0);
    }

    // After dropping ParticlePass and Scene3dRenderer, zero pooled textures remain live.
    assert_eq!(pool.live_bytes(), 0);

    // Verify metadata-based collector returns empty on empty project without error.
    assert!(collect_scene_particle_emitters(&scene, 0, false).is_empty());
}

#[test]
fn animated_particle_lanes_change_rendered_output_and_match_across_seeks() {
    let gpu = Gpu::new(true).expect("GPU");
    let size = (256u32, 144u32);
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let scene3d = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let mut pass = ParticlePass::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );

    let json = format!(
        r#"{{
            "schemaVersion": "{}",
            "metadata": {{"width": 256, "height": 144, "fps": 30}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [{{
                    "id": "p-anim",
                    "type": "null",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 120,
                    "transform3d": {{"is3d": true, "position": [0, 0, 0]}},
                    "metadata": {{
                        "particleSystem": {{
                            "emitterShape": {{"kind": "sphere", "radius": 45}},
                            "emitterOrigin": [0, 0, 0],
                            "emitterDirection": [0, -1, 0],
                            "emitterSpreadDeg": 180,
                            "initialSpeed": 40,
                            "speedRandomness": 0.1,
                            "physics": {{
                                "gravity": [0, 0, 0],
                                "drag": 0.2,
                                "turbulenceStrength": 0,
                                "turbulenceScale": 0.01,
                                "turbulenceSpeed": 0
                            }},
                            "visual": {{
                                "sizeOverLife": [[0, 12], [1, 12]],
                                "colorOverLife": [[0, [1, 0.7, 0.2, 1]], [1, [1, 0.7, 0.2, 1]]],
                                "spriteKind": "softCircle",
                                "motionBlurStretch": 0,
                                "blendMode": "alpha"
                            }},
                            "seed": 42,
                            "birthRate": 0,
                            "lifetimeSec": 2.0,
                            "lifetimeRandomness": 0,
                            "maxParticles": 1000,
                            "substepsPerFrame": 1
                        }}
                    }}
                }}],
                "transitions": [],
                "keyframes": [
                    {{"itemId": "p-anim", "lanes": [
                        {{"property": "particleBirthRate", "keyframes": [
                            {{"frame": 0, "value": 0, "easing": "hold"}},
                            {{"frame": 20, "value": 1500, "easing": "hold"}}
                        ]}},
                        {{"property": "particleSize", "keyframes": [
                            {{"frame": 0, "value": 10, "easing": "linear"}},
                            {{"frame": 45, "value": 24, "easing": "linear"}}
                        ]}}
                    ]}}
                ]
            }}
        }}"#,
        editor_core::project::SCHEMA_VERSION
    );
    let project = Project::parse(&json).expect("parse");
    let scene = Scene::root(&project);

    let mut render_at = |frame: i64| -> Vec<u8> {
        let emitters = collect_scene_particle_emitters(&scene, frame, false);
        assert_eq!(emitters.len(), 1);
        assert!(emitters[0].precomputed.is_some());
        let camera = resolve_camera_state(&scene, frame, CameraViewPreset::ActiveCamera, None);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let mut target = scene3d.begin_bin(&gpu.device, size);
        scene3d.draw_quads_into(&gpu.device, &mut enc, &mut target, &camera, &[]);
        pass.render_emitter_into_bin(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &mut target,
            &camera,
            &emitters[0],
            frame,
            30.0,
        );
        let pic = scene3d.finalize_bin(&gpu.device, &mut enc, target, &camera);
        gpu.queue.submit([enc.finish()]);
        readback_picture_rgba8(&gpu, &compositor, &pic, size, format)
    };

    let low_frame = render_at(10);
    let high_frame = render_at(45);
    let high_seek_repeat = render_at(45);

    let lit = |buf: &[u8]| {
        buf.as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 20)
            .count()
    };
    assert_eq!(
        lit(&low_frame),
        0,
        "birthRate=0 before frame 20 must emit 0 particles"
    );
    assert!(
        lit(&high_frame) > 200,
        "animated high birthRate at frame 45 must draw visible particles, got {}",
        lit(&high_frame)
    );
    assert_eq!(
        high_frame, high_seek_repeat,
        "animated particle GPU render must be bit-identical across seeks"
    );
    assert_eq!(compositor.pool().live_bytes(), 0);
}

#[test]
#[ignore = "needs --release and an uncontended GPU"]
fn perf_50k_live_3d_particles_1080p_and_4k() {
    let gpu = Gpu::new(true).expect("GPU");
    let format = wgpu::TextureFormat::Rgba16Float;

    let bench_resolution = |label: &str, size: (u32, u32)| -> f64 {
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let scene3d = Scene3dRenderer::new(
            &gpu.device,
            format,
            WorkingFormat::Float16,
            compositor.pool().clone(),
        );
        let mut pass = ParticlePass::new(
            &gpu.device,
            format,
            WorkingFormat::Float16,
            compositor.pool().clone(),
        );

        let proj = empty_project(size.0, size.1, 30.0);
        let scene = Scene::root(&proj);
        let camera = resolve_camera_state(&scene, 0, CameraViewPreset::ActiveCamera, None);

        // Configure so all 50,000 particle slots are simultaneously alive for frames 60..120.
        let mut spec = ParticleSystemSpec::sparks();
        spec.max_particles = 50_000;
        spec.birth_rate = 25_000.0;
        spec.lifetime_sec = 2.5;
        spec.lifetime_randomness = 0.1;
        spec.emitter_shape = EmitterShape::Box {
            size: [size.0 as f32 * 0.6, size.1 as f32 * 0.4, 400.0],
        };
        spec.visual.size_over_life = vec![(0.0, 10.0), (0.5, 8.0), (1.0, 2.0)];

        // Warmup 10 frames.
        for f in 60..70 {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let _pic = pass.render_standalone(
                &gpu.device,
                &gpu.queue,
                &mut enc,
                &scene3d,
                size,
                &camera,
                &spec,
                f,
                30.0,
                None,
            );
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        }

        const FRAMES: i64 = 60;
        let started = Instant::now();
        for i in 0..FRAMES {
            let f = 60 + i;
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let _pic = pass.render_standalone(
                &gpu.device,
                &gpu.queue,
                &mut enc,
                &scene3d,
                size,
                &camera,
                &spec,
                f,
                30.0,
                None,
            );
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        }
        let elapsed = started.elapsed();
        let avg_ms = elapsed.as_secs_f64() * 1000.0 / FRAMES as f64;
        let fps = 1000.0 / avg_ms;
        println!(
            "PR-30 50,000 live 3D particles {label} ({}): {:.3} ms/frame ({:.1} fps over {} frames)",
            gpu.adapter_name, avg_ms, fps, FRAMES
        );
        assert_eq!(
            compositor.pool().live_bytes(),
            0,
            "TexturePool leaked bytes after {label} benchmark"
        );
        avg_ms
    };

    let ms_1080p = bench_resolution("1080p", (1920, 1080));
    let ms_4k = bench_resolution("4K", (3840, 2160));
    println!("PR-30 summary: 1080p={ms_1080p:.3} ms (target <= 6.0 ms), 4K={ms_4k:.3} ms");
    assert!(
        ms_1080p <= 6.0,
        "50,000 live 3D particles at 1080p took {ms_1080p:.3} ms (exceeded 6.0 ms target)"
    );
}
