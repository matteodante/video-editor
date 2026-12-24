//! GPU pixel tests for review findings B & C:
//! - Finding B: plain unlit 3D pictures next to an extruded 3D shape (with no lights and no
//!   `material3d`) route through the unified PBR pass when `blend_mode == 0`, fixing translucent
//!   quad vs. extrusion depth sorting while preserving plain opaque & non-overlapping translucent
//!   picture pixels identically to the legacy split path.
//! - Finding C: non-collapsed nested 3D compositions execute with their own `scene3d` settings
//!   (sky, fog, linearShading, motionBlur, cameras, lights), while `collapseTransformations`
//!   precomps join their parent's 3D scene and emit a parse warning if their own `scene3d` is set.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use editor_core::compose::Scene;
use editor_core::outline::{self, ShapeBox, Tessellation};
use editor_core::project::{
    CameraViewPreset, ExtrusionSettings, MaskShapeKind, Project, SCHEMA_VERSION,
};
use editor_core::scene3d_camera::resolve_camera_state;
use editor_engine::color_kit::OutputTarget;
use editor_engine::render_graph::{
    Scene3dAssetCache, Scene3dViewOptions, execute_scene_3d_with_cache,
};
use editor_engine::scene::{FrameDrawer, place};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::scene3d::{
    GpuMesh, PbrDrawItem, PbrMaterialParams, Scene3dQuad, Scene3dRenderer, Scene3dShadingOptions,
    extrude_contours,
};
use editor_gpu::working::WorkingFormat;
use glam::{Mat4, Vec3};
use std::collections::HashMap;

const W: u32 = 320;
const H: u32 = 200;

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
    let row_bytes = (w * 8) as usize;
    let padded = row_bytes.div_ceil(256) * 256;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("scene3d review bc readback"),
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
            let src = y * padded + x * 8;
            let mut px = [0.0f32; 4];
            for (c, slot) in px.iter_mut().enumerate() {
                let bits = u16::from_le_bytes([mapped[src + c * 2], mapped[src + c * 2 + 1]]);
                *slot = f16_to_f32(bits);
            }
            out.push(px);
        }
    }
    out
}

fn make_target(gpu: &Gpu, size: (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene3d review bc target"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn solid_rgba_picture(gpu: &Gpu, w: u32, h: u32, rgba: [u8; 4]) -> Picture {
    let mut bytes = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        bytes.extend_from_slice(&rgba);
    }
    Picture::upload(&gpu.device, &gpu.queue, &bytes, (w, h))
}

fn pixel(buf: &[[f32; 4]], x: u32, y: u32) -> [f32; 4] {
    buf[(y * W + x) as usize]
}

fn max_channel_diff(a: [f32; 4], b: [f32; 4]) -> f32 {
    (0..4).map(|c| (a[c] - b[c]).abs()).fold(0.0f32, f32::max)
}

fn render_project_frame(
    gpu: &Gpu,
    compositor: &Compositor,
    project: &Project,
    pictures: &HashMap<String, (Picture, (u32, u32))>,
    frame: i64,
    omit_guide_layers: bool,
    use_3d_executor: bool,
) -> Vec<[f32; 4]> {
    let format = wgpu::TextureFormat::Rgba16Float;
    let target = make_target(gpu, (W, H), format);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let mut cache = Scene3dAssetCache::default();
    let lookup = |id: &str| pictures.get(id).map(|(p, sz)| (p, *sz));
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor,
        project,
        format,
        pictures: &lookup,
        place: &place,
        text: None,
        lottie: None,
        transitions: None,
        effects: None,
        pin: None,
        video: None,
        media_paths: None,
        node_cache: None,
        color: None,
        svg_cache: None,
    };
    let placed = if use_3d_executor {
        execute_scene_3d_with_cache(
            &drawer,
            &renderer,
            &mut cache,
            &mut enc,
            frame,
            (W, H),
            omit_guide_layers,
            Scene3dViewOptions::default(),
        )
        .unwrap()
        .0
    } else {
        drawer
            .layers_with_diagnostics(&mut enc, frame, (W, H), omit_guide_layers)
            .unwrap()
            .0
    };
    let refs = drawer.resolve(&placed).unwrap();
    drawer
        .composite_frame(&mut enc, &target, &refs, OutputTarget::Sdr)
        .unwrap();
    drop(refs);
    drop(placed);
    cache.clear();
    drop(renderer);
    gpu.queue.submit([enc.finish()]);
    readback_rgba_f32(gpu, &target)
}

#[test]
fn b_unlit_pictures_next_to_extrusion_fix_translucent_depth_sorting_and_match_quad_pixels() {
    let gpu = Gpu::new(true).expect("headless GPU");
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);

    let mut pictures = HashMap::new();
    pictures.insert(
        "opaque_green".to_owned(),
        (
            solid_rgba_picture(&gpu, 64, 64, [32, 204, 64, 255]),
            (64, 64),
        ),
    );
    pictures.insert(
        "trans_bg_blue".to_owned(),
        (
            solid_rgba_picture(&gpu, 96, 96, [32, 96, 240, 128]),
            (96, 96),
        ),
    );
    pictures.insert(
        "trans_fg_yellow".to_owned(),
        (
            solid_rgba_picture(&gpu, 72, 72, [240, 224, 32, 128]),
            (72, 72),
        ),
    );

    // No lights, no material3d: an extruded red shape at z=0, an opaque green picture on the left,
    // a background translucent blue picture at z=+40 (partially behind & extending right of the
    // extrusion), and a foreground translucent yellow picture at z=-40 directly in front of the
    // extrusion.
    let project_json = serde_json::json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "review-b",
        "name": "review-b",
        "metadata": { "width": W, "height": H, "fps": 30 },
        "media": {
            "opaque_green": "opaque_green.png",
            "trans_bg_blue": "trans_bg_blue.png",
            "trans_fg_yellow": "trans_fg_yellow.png"
        },
        "timeline": {
            "tracks": [
                { "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] },
                { "id": "t2", "name": "V2", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] },
                { "id": "t3", "name": "V3", "kind": "video", "order": 2, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] },
                { "id": "t4", "name": "V4", "kind": "video", "order": 3, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
            ],
            "items": [
                {
                    "id": "ext",
                    "type": "shape",
                    "trackId": "t1",
                    "from": 0,
                    "durationInFrames": 10,
                    "shapeType": "rectangle",
                    "fillColor": "#d92626",
                    "transform": { "x": 0, "y": 0, "width": 110, "height": 110 },
                    "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] },
                    "extrusion": {
                        "depth": 30,
                        "direction": "both",
                        "bevelStyle": "none",
                        "bevelDepth": 0,
                        "frontMaterial": { "baseColor": [0.85, 0.15, 0.15, 1.0], "metallic": 0.0, "roughness": 0.6 },
                        "bevelMaterial": { "baseColor": [0.85, 0.15, 0.15, 1.0], "metallic": 0.0, "roughness": 0.6 },
                        "sideMaterial": { "baseColor": [0.55, 0.10, 0.10, 1.0], "metallic": 0.0, "roughness": 0.6 }
                    }
                },
                {
                    "id": "pic_opaque",
                    "type": "image",
                    "trackId": "t2",
                    "mediaId": "opaque_green",
                    "from": 0,
                    "durationInFrames": 10,
                    "transform": { "x": 0, "y": 0, "width": 64, "height": 64 },
                    "transform3d": { "is3d": true, "position": [-105, 0, 0], "scale": [100, 100, 100] }
                },
                {
                    "id": "pic_trans_bg",
                    "type": "image",
                    "trackId": "t3",
                    "mediaId": "trans_bg_blue",
                    "from": 0,
                    "durationInFrames": 10,
                    "transform": { "x": 0, "y": 0, "width": 96, "height": 96 },
                    "transform3d": { "is3d": true, "position": [80, 0, 40], "scale": [100, 100, 100] }
                },
                {
                    "id": "pic_trans_fg",
                    "type": "image",
                    "trackId": "t4",
                    "mediaId": "trans_fg_yellow",
                    "from": 0,
                    "durationInFrames": 10,
                    "transform": { "x": 0, "y": 0, "width": 72, "height": 72 },
                    "transform3d": { "is3d": true, "position": [0, 0, -40], "scale": [100, 100, 100] }
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    });
    let project = Project::parse(&project_json.to_string()).unwrap();
    let unified_px = render_project_frame(&gpu, &compositor, &project, &pictures, 0, true, true);

    // Render the exact 3864f7c61 split path directly: all plain pictures go into `unlit_quads`
    // while the extrusion goes into `pbr_draws` with no lights.
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        compositor.working(),
        compositor.pool().clone(),
    );
    let root_scene = Scene::root_at(&project, (W, H));
    let camera = resolve_camera_state(&root_scene, 0, CameraViewPreset::ActiveCamera, None);
    let ext_settings: ExtrusionSettings = *project.timeline.extrusion("ext").unwrap();
    let path = outline::mask_path(&ShapeBox {
        shape: &MaskShapeKind::Rectangle,
        left: 0.0,
        top: 0.0,
        width: 110.0,
        height: 110.0,
        rotation: 0.0,
        corner_radius: 0.0,
        aspect_locked: false,
    });
    let contours = outline::flatten(&path, Tessellation::Standard);
    let mesh_cpu = extrude_contours(&contours, [55.0, 55.0], &ext_settings);
    let ext_mesh = GpuMesh::upload(
        &gpu.device,
        "legacy ext",
        &mesh_cpu.vertices,
        &mesh_cpu.indices,
    );

    let unlit_quads = [
        Scene3dQuad {
            picture: &pictures["opaque_green"].0,
            world_matrix: Mat4::from_translation(Vec3::new(-105.0, 0.0, 0.0)),
            size: (64.0, 64.0),
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            opacity: 1.0,
            blend_mode: 0,
            alpha_cutoff: 1.0e-4,
            is_transparent: false,
        },
        Scene3dQuad {
            picture: &pictures["trans_bg_blue"].0,
            world_matrix: Mat4::from_translation(Vec3::new(80.0, 0.0, 40.0)),
            size: (96.0, 96.0),
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            opacity: 1.0,
            blend_mode: 0,
            alpha_cutoff: 1.0e-4,
            is_transparent: true,
        },
        Scene3dQuad {
            picture: &pictures["trans_fg_yellow"].0,
            world_matrix: Mat4::from_translation(Vec3::new(0.0, 0.0, -40.0)),
            size: (72.0, 72.0),
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            opacity: 1.0,
            blend_mode: 0,
            alpha_cutoff: 1.0e-4,
            is_transparent: true,
        },
    ];
    let mut pbr_draws = Vec::new();
    for (range, mat) in [
        (&mesh_cpu.front_range, &ext_settings.front_material),
        (&mesh_cpu.bevel_range, &ext_settings.bevel_material),
        (&mesh_cpu.side_range, &ext_settings.side_material),
    ] {
        if range.is_empty() {
            continue;
        }
        pbr_draws.push(PbrDrawItem {
            mesh: &ext_mesh,
            index_range: range.clone(),
            world_matrix: Mat4::IDENTITY,
            material: PbrMaterialParams::from(mat),
            base_color_view: None,
            clamp_uv: false,
            crop: Default::default(),
        });
    }

    let legacy_target = make_target(&gpu, (W, H), format);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let legacy_pic = renderer.render_lit_bin_with_sky(
        &gpu.device,
        Some(&gpu.queue),
        &mut enc,
        (W, H),
        &camera,
        &[],
        &unlit_quads,
        &pbr_draws,
        &[],
        1.0,
        Scene3dShadingOptions::default(),
        None,
    );
    let full_placement = editor_gpu::compositing::LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, W as f32, H as f32],
        viewport: [0.0, 0.0, W as f32, H as f32],
        opacity: 1.0,
        blend_mode: 0,
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks: Default::default(),
    };
    let lookup = |id: &str| pictures.get(id).map(|(p, sz)| (p, *sz));
    let legacy_drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        project: &project,
        format,
        pictures: &lookup,
        place: &place,
        text: None,
        lottie: None,
        transitions: None,
        effects: None,
        pin: None,
        video: None,
        media_paths: None,
        node_cache: None,
        color: None,
        svg_cache: None,
    };
    legacy_drawer
        .composite_frame(
            &mut enc,
            &legacy_target,
            &[(
                full_placement,
                editor_gpu::compositing::CompositeSource::Picture(&legacy_pic),
                None,
            )],
            OutputTarget::Sdr,
        )
        .unwrap();
    drop(legacy_pic);
    drop(renderer);
    gpu.queue.submit([enc.finish()]);
    let legacy_px = readback_rgba_f32(&gpu, &legacy_target);

    // 1. Opaque plain picture on the left (x=55, y=100): must match 3864f7c61 bit-closely.
    let u_opaque = pixel(&unified_px, 55, 100);
    let l_opaque = pixel(&legacy_px, 55, 100);
    let opaque_diff = max_channel_diff(u_opaque, l_opaque);

    // 2. Non-overlapping background translucent picture on the right (x=250, y=100): must match.
    let u_bg_vis = pixel(&unified_px, 250, 100);
    let l_bg_vis = pixel(&legacy_px, 250, 100);
    let bg_vis_diff = max_channel_diff(u_bg_vis, l_bg_vis);

    // 3. Background translucent picture occluded behind the extrusion (x=205, y=100): both show
    //    the opaque red extrusion (diff ~0).
    let u_bg_occ = pixel(&unified_px, 205, 100);
    let l_bg_occ = pixel(&legacy_px, 205, 100);
    let bg_occ_diff = max_channel_diff(u_bg_occ, l_bg_occ);

    // 4. Foreground translucent yellow picture in front of the opaque red extrusion (x=160, y=100):
    //    Legacy split draws translucent unlit_quads (no depth write) BEFORE opaque pbr_draws, so
    //    the red extrusion wipes out the yellow foreground overlay! Unified path draws opaque
    //    extrusion first (Pass 1) and blends the foreground yellow quad over it (Pass 2).
    let u_fg_over_ext = pixel(&unified_px, 160, 100);
    let l_fg_over_ext = pixel(&legacy_px, 160, 100);

    eprintln!(
        "review B: opaque_diff={opaque_diff:.6} (u={u_opaque:?}, l={l_opaque:?}) \
         bg_vis_diff={bg_vis_diff:.6} (u={u_bg_vis:?}, l={l_bg_vis:?}) \
         bg_occ_diff={bg_occ_diff:.6} \
         fg_over_ext: unified={u_fg_over_ext:?} legacy_3864f7c61={l_fg_over_ext:?}"
    );

    assert!(
        opaque_diff < 0.002,
        "opaque plain picture must match 3864f7c61 (diff={opaque_diff})"
    );
    assert!(
        bg_vis_diff < 0.002,
        "non-overlapping translucent picture must match 3864f7c61 (diff={bg_vis_diff})"
    );
    assert!(
        bg_occ_diff < 0.002,
        "occluded background translucent picture must stay occluded behind extrusion (diff={bg_occ_diff})"
    );
    assert!(
        l_fg_over_ext[1] < 0.20,
        "legacy 3864f7c61 split loses foreground yellow quad over red extrusion: {l_fg_over_ext:?}"
    );
    assert!(
        u_fg_over_ext[1] > l_fg_over_ext[1] + 0.30,
        "unified path must blend foreground yellow translucent quad IN FRONT OF extrusion: unified={u_fg_over_ext:?}, legacy={l_fg_over_ext:?}"
    );
    assert_eq!(compositor.pool().live_bytes(), 0, "pool leak detected");
}

#[test]
fn c_nested_composition_scene3d_non_collapsed_uses_own_and_collapsed_uses_parent_with_warning() {
    let gpu = Gpu::new(true).expect("headless GPU");
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let mut pics = HashMap::new();
    pics.insert(
        "mover_red".to_owned(),
        (
            solid_rgba_picture(&gpu, 32, 60, [255, 32, 32, 255]),
            (32, 60),
        ),
    );
    pics.insert(
        "card_white".to_owned(),
        (
            solid_rgba_picture(&gpu, 40, 40, [255, 255, 255, 255]),
            (40, 40),
        ),
    );

    // 1. Non-collapsed nested 3D composition with its own green sky + 180-deg 8-sample motion blur
    //    placed inside a root timeline that has NO scene3d of its own.
    let non_collapsed_json = serde_json::json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "review-c-non-collapsed",
        "name": "review-c-non-collapsed",
        "metadata": { "width": W, "height": H, "fps": 30 },
        "media": { "mover_red": "mover_red.png" },
        "timeline": {
            "tracks": [
                { "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
            ],
            "items": [
                {
                    "id": "comp_layer",
                    "type": "composition",
                    "trackId": "t1",
                    "compositionId": "sub_3d",
                    "compositionWidth": W,
                    "compositionHeight": H,
                    "from": 0,
                    "durationInFrames": 20,
                    "collapseTransformations": false,
                    "transform": { "x": 0, "y": 0, "width": W, "height": H }
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": [
                {
                    "id": "sub_3d",
                    "name": "Sub 3D",
                    "width": W,
                    "height": H,
                    "fps": 30,
                    "durationInFrames": 20,
                    "tracks": [
                        { "id": "st1", "name": "S1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
                    ],
                    "items": [
                        {
                            "id": "mover",
                            "type": "image",
                            "trackId": "st1",
                            "mediaId": "mover_red",
                            "from": 0,
                            "durationInFrames": 20,
                            "transform": { "x": 0, "y": 0, "width": 32, "height": 60 },
                            "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] }
                        }
                    ],
                    "keyframes": [
                        {
                            "itemId": "mover",
                            "lanes": [
                                {
                                    "property": "x",
                                    "keyframes": [
                                        { "id": "k0", "frame": 0, "value": -120.0, "easing": "linear" },
                                        { "id": "k1", "frame": 10, "value": 120.0, "easing": "linear" }
                                    ]
                                }
                            ]
                        }
                    ],
                    "scene3d": {
                        "linearShading": true,
                        "sky": { "kind": "solid", "color": [0.1, 0.7, 0.25] },
                        "motionBlur": { "shutterDegrees": 180, "samples": 8, "previewSamples": 8 }
                    },
                    "transitions": []
                }
            ]
        }
    });
    let project_nc = Project::parse(&non_collapsed_json.to_string()).unwrap();
    assert!(
        project_nc.warnings.is_empty(),
        "non-collapsed nested scene3d must not warn: {:?}",
        project_nc.warnings
    );

    // Render frame 5 via the 2D root executor (since root itself has no 3D layers).
    let nc_px = render_project_frame(&gpu, &compositor, &project_nc, &pics, 5, true, false);
    let nc_corner = pixel(&nc_px, 12, 12);
    // Green sky from sub_3d must appear (not root's empty black background).
    assert!(
        nc_corner[1] > 0.55 && nc_corner[0] < 0.25 && nc_corner[2] < 0.35 && nc_corner[3] > 0.95,
        "non-collapsed nested 3D comp must render its own green sky, got {nc_corner:?}"
    );
    // Mover travels 24 px/frame across x=0 at frame 5; with 180 deg shutter (12 px sweep) we must
    // observe soft intermediate blurred edge pixels between pure red mover and green sky.
    let mut intermediate_red = 0u32;
    for x in (W / 2 - 30)..(W / 2 + 30) {
        let p = pixel(&nc_px, x, H / 2);
        if p[0] > 0.25 && p[0] < 0.85 && p[1] > 0.15 && p[1] < 0.62 {
            intermediate_red += 1;
        }
    }
    eprintln!(
        "review C non-collapsed: corner={nc_corner:?}, motion_blur_edge_pixels={intermediate_red}"
    );
    assert!(
        intermediate_red >= 6,
        "non-collapsed nested 3D comp must apply its own motionBlur (only {intermediate_red} intermediate edge pixels)"
    );

    // 2. Collapsed nested 3D composition (`collapseTransformations: true`): parent has red sky,
    //    nested comp has blue sky. Parse must emit an explicit warning and render must use parent's
    //    red sky.
    let collapsed_json = serde_json::json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "review-c-collapsed",
        "name": "review-c-collapsed",
        "metadata": { "width": W, "height": H, "fps": 30 },
        "media": { "card_white": "card_white.png" },
        "timeline": {
            "tracks": [
                { "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
            ],
            "items": [
                {
                    "id": "comp_collapsed",
                    "type": "composition",
                    "trackId": "t1",
                    "compositionId": "sub_blue",
                    "compositionWidth": W,
                    "compositionHeight": H,
                    "from": 0,
                    "durationInFrames": 10,
                    "collapseTransformations": true,
                    "transform": { "x": 0, "y": 0, "width": W, "height": H }
                }
            ],
            "scene3d": {
                "sky": { "kind": "solid", "color": [0.85, 0.12, 0.12] }
            },
            "transitions": [],
            "keyframes": [],
            "compositions": [
                {
                    "id": "sub_blue",
                    "name": "Sub Blue",
                    "width": W,
                    "height": H,
                    "fps": 30,
                    "durationInFrames": 10,
                    "tracks": [
                        { "id": "st1", "name": "S1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
                    ],
                    "items": [
                        {
                            "id": "inner_card",
                            "type": "image",
                            "trackId": "st1",
                            "mediaId": "card_white",
                            "from": 0,
                            "durationInFrames": 10,
                            "transform": { "x": 0, "y": 0, "width": 40, "height": 40 },
                            "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] }
                        }
                    ],
                    "scene3d": {
                        "sky": { "kind": "solid", "color": [0.1, 0.2, 0.9] }
                    },
                    "transitions": []
                }
            ]
        }
    });
    let project_col = Project::parse(&collapsed_json.to_string()).unwrap();
    assert!(
        project_col
            .warnings
            .iter()
            .any(|w| w.contains("sub_blue") && w.contains("scene3d") && w.contains("collapsed")),
        "collapsed precomp with own scene3d must emit a warning, got {:?}",
        project_col.warnings
    );
    let col_px = render_project_frame(&gpu, &compositor, &project_col, &pics, 0, true, true);
    let col_corner = pixel(&col_px, 12, 12);
    eprintln!(
        "review C collapsed: corner={col_corner:?}, warnings={:?}",
        project_col.warnings
    );
    assert!(
        col_corner[0] > 0.70 && col_corner[2] < 0.25 && col_corner[3] > 0.95,
        "collapsed precomp must use parent's red sky, got {col_corner:?}"
    );
    assert_eq!(compositor.pool().live_bytes(), 0, "pool leak detected");
}
