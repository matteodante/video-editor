use super::*;
use crate::device::Gpu;
use crate::working::WorkingFormat;
use editor_types::scene3d::CameraViewPreset;

fn solid_picture(gpu: &Gpu, rgba: [u8; 4], size: (u32, u32)) -> Picture {
    let pixels: Vec<u8> = (0..(size.0 * size.1)).flat_map(|_| rgba).collect();
    Picture::upload(&gpu.device, &gpu.queue, &pixels, size)
}

#[test]
fn scene3d_renderer_builds_on_float16_and_float32_without_float32_blendable() {
    let gpu = Gpu::new(true).expect("GPU");
    let pool = TexturePool::default();
    let _r16 = Scene3dRenderer::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
        pool.clone(),
    );
    let no_blend = Gpu::without_features(true, wgpu::Features::FLOAT32_BLENDABLE)
        .expect("GPU without FLOAT32_BLENDABLE");
    let _r32 = Scene3dRenderer::new(
        &no_blend.device,
        wgpu::TextureFormat::Rgba32Float,
        WorkingFormat::Float32,
        TexturePool::default(),
    );
    let pic = solid_picture(&gpu, [255, 64, 32, 255], (16, 16));
    let cam = Scene3dCamera {
        view: Mat4::IDENTITY.to_cols_array(),
        projection: Mat4::IDENTITY.to_cols_array(),
        view_proj: Mat4::IDENTITY.to_cols_array(),
        eye_world: [0.0, 0.0, -10.0],
        near_plane: 1.0,
        far_plane: 1000.0,
        focal_length_px: 100.0,
        dof_enabled: false,
        focus_distance: 100.0,
        aperture: 0.0,
        blur_level: 0.0,
        f_stop: 2.8,
        is_orthographic: false,
        view_preset: CameraViewPreset::ActiveCamera,
    };
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let out = _r16.render_bin(
        &gpu.device,
        &mut enc,
        (32, 32),
        &cam,
        &[Scene3dQuad::opaque(&pic, Mat4::IDENTITY, (2.0, 2.0))],
        &axis_gizmo_wireframe(Mat4::IDENTITY, 0.5),
    );
    gpu.queue.submit([enc.finish()]);
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    drop(out);
    assert_eq!(pool.live_bytes(), 0, "pool must leak zero textures");
}

#[test]
fn gpu_01_and_gpu_10_scene3d_shader_blend_non_normal_and_hdr_without_float32_blendable() {
    use crate::working::pictures::{read_picture_rgba32f, upload_rgba32f_picture};
    let gpu = Gpu::without_features(true, wgpu::Features::FLOAT32_BLENDABLE)
        .expect("GPU without FLOAT32_BLENDABLE");
    let pool = TexturePool::default();
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba32Float,
        WorkingFormat::Float32,
        pool.clone(),
    );
    let (w, h) = (16u32, 16u32);
    let (_, base_pic) = upload_rgba32f_picture(
        &gpu.device,
        &gpu.queue,
        w,
        h,
        &vec![[4.0, 2.0, 0.5, 1.0]; (w * h) as usize],
    );
    let (_, top_pic) = upload_rgba32f_picture(
        &gpu.device,
        &gpu.queue,
        w,
        h,
        &vec![[4.0, 0.5, 0.5, 1.0]; (w * h) as usize],
    );
    let cam = Scene3dCamera {
        view: Mat4::IDENTITY.to_cols_array(),
        projection: Mat4::IDENTITY.to_cols_array(),
        view_proj: Mat4::IDENTITY.to_cols_array(),
        eye_world: [0.0, 0.0, -10.0],
        near_plane: 0.1,
        far_plane: 100.0,
        focal_length_px: 100.0,
        dof_enabled: false,
        focus_distance: 10.0,
        aperture: 0.0,
        blur_level: 0.0,
        f_stop: 2.8,
        is_orthographic: true,
        view_preset: CameraViewPreset::ActiveCamera,
    };
    let render_pair = |blend_mode: u32, top_opacity: f32| -> [f32; 4] {
        let mut top = Scene3dQuad::opaque(
            &top_pic,
            Mat4::from_translation(glam::Vec3::Z * 0.2),
            (2.0, 2.0),
        );
        top.blend_mode = blend_mode;
        top.opacity = top_opacity;
        top.is_transparent = blend_mode != 0 || top_opacity < 1.0;
        let quads = [
            Scene3dQuad::opaque(
                &base_pic,
                Mat4::from_translation(glam::Vec3::Z * 0.5),
                (2.0, 2.0),
            ),
            top,
        ];
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let out = renderer.render_bin(&gpu.device, &mut enc, (w, h), &cam, &quads, &[]);
        gpu.queue.submit([enc.finish()]);
        let px = read_picture_rgba32f(&gpu, &out, w, h);
        px[(h as usize / 2) * (w as usize) + (w as usize / 2)]
    };

    // Normal semi-transparent quad exercises COPY_DST + shader-blend ping-pong on !FLOAT32_BLENDABLE.
    let normal = render_pair(0, 0.5);
    assert!(
        (normal[0] - 4.0).abs() < 1e-3 && (normal[1] - 1.25).abs() < 1e-3,
        "normal shader-blend mismatch: {normal:?}"
    );
    // Screen (7): HDR > 1.0 must stay positive (>= max(base, src)), never invert to -8.0.
    let screen = render_pair(7, 1.0);
    assert!(
        screen[0] >= 4.0 && screen[1] >= 2.0 && screen[0].is_finite(),
        "HDR screen inverted or went negative: {screen:?}"
    );
    // Overlay (10): HDR > 1.0 must remain non-negative.
    let overlay = render_pair(10, 1.0);
    assert!(
        overlay[0] >= 0.0 && overlay[1] >= 0.0 && overlay[2] >= 0.0,
        "HDR overlay went negative: {overlay:?}"
    );
    // LinearDodge (9): additive > 1.0 preserved in Float32 (4.0 + 4.0 = 8.0).
    let add = render_pair(9, 1.0);
    assert!(
        (add[0] - 8.0).abs() < 1e-2,
        "Float32 LinearDodge must preserve > 1.0 HDR sum: {add:?}"
    );
    // Multiply (3): 2.0 * 0.5 = 1.0 on green, 0.5 * 0.5 = 0.25 on blue.
    let mul = render_pair(3, 1.0);
    assert!(
        (mul[1] - 1.0).abs() < 1e-2 && (mul[2] - 0.25).abs() < 1e-2,
        "Multiply blend mismatch: {mul:?}"
    );
    assert_eq!(pool.live_bytes(), 0, "pool must leak zero textures");
}

#[test]
fn gpu_07_pbr_transparent_mesh_shader_blends_without_float32_blendable() {
    use crate::scene3d::gltf_pbr::{GpuMesh, PbrDrawItem, PbrMaterialParams};
    use crate::working::pictures::{read_picture_rgba32f, upload_rgba32f_picture};
    let gpu = Gpu::without_features(true, wgpu::Features::FLOAT32_BLENDABLE)
        .expect("GPU without FLOAT32_BLENDABLE");
    let pool = TexturePool::default();
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba32Float,
        WorkingFormat::Float32,
        pool.clone(),
    );
    let (w, h) = (16u32, 16u32);
    let (_, bg_pic) = upload_rgba32f_picture(
        &gpu.device,
        &gpu.queue,
        w,
        h,
        &vec![[0.0, 1.0, 0.0, 1.0]; (w * h) as usize],
    );
    let cam = Scene3dCamera {
        view: Mat4::IDENTITY.to_cols_array(),
        projection: Mat4::IDENTITY.to_cols_array(),
        view_proj: Mat4::IDENTITY.to_cols_array(),
        eye_world: [0.0, 0.0, -5.0],
        near_plane: 0.1,
        far_plane: 100.0,
        focal_length_px: 100.0,
        dof_enabled: false,
        focus_distance: 5.0,
        aperture: 0.0,
        blur_level: 0.0,
        f_stop: 2.8,
        is_orthographic: true,
        view_preset: CameraViewPreset::ActiveCamera,
    };
    let mesh = GpuMesh::quad(&gpu.device, 2.0, 2.0);
    let draw = PbrDrawItem {
        mesh: &mesh,
        index_range: 0..mesh.index_count,
        world_matrix: Mat4::from_translation(glam::Vec3::Z * 0.2),
        material: PbrMaterialParams {
            base_color: [1.0, 0.0, 0.0, 0.5],
            emissive: [1.0, 0.0, 0.0],
            metallic: 0.0,
            roughness: 1.0,
            opacity: 1.0,
            has_alpha: true,
            double_sided: true,
            unlit: true,
            casts_shadows: false,
            receives_shadows: false,
            ..Default::default()
        },
        base_color_view: None,
        clamp_uv: false,
        crop: Default::default(),
    };
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let mut target = renderer.begin_bin(&gpu.device, (w, h));
    renderer.draw_quads_into(
        &gpu.device,
        &mut enc,
        &mut target,
        &cam,
        &[Scene3dQuad::opaque(
            &bg_pic,
            Mat4::from_translation(glam::Vec3::Z * 0.5),
            (2.0, 2.0),
        )],
    );
    renderer.pbr.draw_meshes_into(
        &gpu.device,
        Some(&gpu.queue),
        &mut enc,
        &pool,
        &mut target,
        false,
        &cam,
        &[],
        &[draw],
        1.0,
    );
    let out = renderer.finalize_bin(&gpu.device, &mut enc, target, &cam);
    gpu.queue.submit([enc.finish()]);
    let px = read_picture_rgba32f(&gpu, &out, w, h);
    let c = px[(h as usize / 2) * (w as usize) + (w as usize / 2)];
    assert!(
        c[0] > 0.3 && c[1] > 0.3,
        "semi-transparent PBR mesh must blend over green background without FLOAT32_BLENDABLE: {c:?}"
    );
    drop(out);
    assert_eq!(pool.live_bytes(), 0);
}
