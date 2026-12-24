#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::compose::Scene;
use editor_core::project::{CameraViewPreset, CustomCameraOrbit, Project, SCHEMA_VERSION};
use editor_core::scene3d::{RenderBin, split_render_bins};
use editor_engine::api::EngineApi;
use editor_engine::color_kit::OutputTarget;
use editor_engine::render_graph::{Scene3dViewOptions, execute_scene_3d_with_renderer};
use editor_engine::scene::{FrameDrawer, place};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::scene3d::Scene3dRenderer;
use editor_gpu::working::WorkingFormat;
use std::collections::HashMap;
use std::time::Instant;

fn readback_rgba8(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<u8> {
    let w = texture.width();
    let h = texture.height();
    let bpp = match texture.format() {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => 4u32,
        wgpu::TextureFormat::Rgba16Float => 8u32,
        other => panic!("unsupported readback format {other:?}"),
    };
    let row_bytes = (w * bpp) as usize;
    let padded = row_bytes.div_ceil(256) * 256;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("scene3d test readback"),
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

    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let dst = (y * w as usize + x) * 4;
            if bpp == 4 {
                let src = y * padded + x * 4;
                rgba[dst..dst + 4].copy_from_slice(&mapped[src..src + 4]);
            } else {
                let src = y * padded + x * 8;
                for c in 0..4 {
                    let bits = u16::from_le_bytes([mapped[src + c * 2], mapped[src + c * 2 + 1]]);
                    let f = f16_to_f32(bits).clamp(0.0, 1.0);
                    rgba[dst + c] = (f * 255.0).round() as u8;
                }
            }
        }
    }
    rgba
}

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

fn solid_picture(gpu: &Gpu, rgba: [u8; 4], size: (u32, u32)) -> Picture {
    let pixels: Vec<u8> = (0..(size.0 * size.1)).flat_map(|_| rgba).collect();
    Picture::upload(&gpu.device, &gpu.queue, &pixels, size)
}

fn stripe_picture(
    gpu: &Gpu,
    color_a: [u8; 4],
    color_b: [u8; 4],
    stripe_w: u32,
    size: (u32, u32),
) -> Picture {
    let mut pixels = Vec::with_capacity((size.0 * size.1 * 4) as usize);
    for _y in 0..size.1 {
        for x in 0..size.0 {
            let c = if (x / stripe_w).is_multiple_of(2) {
                color_a
            } else {
                color_b
            };
            pixels.extend_from_slice(&c);
        }
    }
    Picture::upload(&gpu.device, &gpu.queue, &pixels, size)
}

fn render_project_with_pictures(
    gpu: &Gpu,
    project: &Project,
    media_pics: &HashMap<String, (Picture, (u32, u32))>,
    frame: i64,
    options: Scene3dViewOptions,
) -> (Vec<u8>, u64) {
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let size = (project.width, project.height);
    let pictures = |id: &str| media_pics.get(id).map(|(p, sz)| (p, *sz));
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project,
        pictures: &pictures,
        place: &place,
        text: None,
        lottie: None,
        transitions: None,
        effects: None,
        pin: None,
        video: None,
        media_paths: None,
        node_cache: None,
        svg_cache: None,
        color: None,
    };

    let target_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene3d golden target"),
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
    });

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let (placed, _diag) = drawer
        .layers_for_camera_view(&mut enc, frame, size, false, options)
        .expect("render 3D scene");
    let resolved = drawer.resolve(&placed).expect("resolve placed");
    drawer
        .composite_frame(&mut enc, &target_tex, &resolved, OutputTarget::Sdr)
        .expect("composite frame");
    gpu.queue.submit([enc.finish()]);
    let rgba = readback_rgba8(gpu, &target_tex);

    drop(resolved);
    drop(placed);
    let live_after = compositor.pool().live_bytes();
    (rgba, live_after)
}

fn pixel(rgba: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

#[test]
fn intersecting_3d_planes_swap_visibility_cleanly_across_intersection_seam() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (256u32, 144u32);
    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": {w}, "height": {h}, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [
                    {{"id": "t1", "name": "V2", "kind": "video", "order": 0, "items": []}},
                    {{"id": "t0", "name": "V1", "kind": "video", "order": 1, "items": []}}
                ],
                "items": [
                    {{
                        "id": "red_plane", "type": "image", "mediaId": "red", "trackId": "t0",
                        "from": 0, "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 200, "height": 110, "rotation": 0, "opacity": 1}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 0], "rotation": [0, 35, 0]}}
                    }},
                    {{
                        "id": "blue_plane", "type": "image", "mediaId": "blue", "trackId": "t1",
                        "from": 0, "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 200, "height": 110, "rotation": 0, "opacity": 1}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 0], "rotation": [0, -35, 0]}}
                    }}
                ],
                "transitions": [],
                "keyframes": []
            }}
        }}"##
    );
    let project = Project::parse(&json).expect("parse intersecting scene");
    let mut media = HashMap::new();
    media.insert(
        "red".into(),
        (solid_picture(&gpu, [240, 20, 20, 255], (64, 64)), (64, 64)),
    );
    media.insert(
        "blue".into(),
        (solid_picture(&gpu, [20, 40, 240, 255], (64, 64)), (64, 64)),
    );

    let (rgba, live_after) =
        render_project_with_pictures(&gpu, &project, &media, 0, Scene3dViewOptions::default());
    assert_eq!(live_after, 0, "texture pool must return to zero live bytes");

    let mid_y = h / 2;
    let left_px = pixel(&rgba, w, w / 4 + 16, mid_y);
    let right_px = pixel(&rgba, w, (3 * w) / 4 - 16, mid_y);

    // At rotationY = +35 deg, red is closer on the right (+X -> -Z) and further on the left (-X -> +Z).
    // At rotationY = -35 deg, blue is closer on the left (-X -> -Z) and further on the right (+X -> +Z).
    assert!(
        left_px[2] > 200 && left_px[0] < 40,
        "expected BLUE on left of 3D intersection seam, got {left_px:?}"
    );
    assert!(
        right_px[0] > 200 && right_px[2] < 40,
        "expected RED on right of 3D intersection seam, got {right_px:?}"
    );

    // Verify the intersection seam sits tightly at horizontal center (x = w/2 = 128).
    let just_left = pixel(&rgba, w, w / 2 - 4, mid_y);
    let just_right = pixel(&rgba, w, w / 2 + 4, mid_y);
    assert!(
        just_left[2] > 200 && just_right[0] > 200,
        "3D depth intersection seam should swap tightly across center: left={just_left:?}, right={just_right:?}"
    );
}

#[test]
fn parallax_planes_with_2d_splitter_2node_camera_and_dof_blur() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (320u32, 180u32);

    let build_project = |dof_enabled: bool| {
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": {w}, "height": {h}, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [
                        {{"id": "t4", "name": "Plane4", "kind": "video", "order": 0, "items": []}},
                        {{"id": "t3", "name": "Plane3", "kind": "video", "order": 1, "items": []}},
                        {{"id": "t2", "name": "Split2D", "kind": "video", "order": 2, "items": []}},
                        {{"id": "t1", "name": "Plane2", "kind": "video", "order": 3, "items": []}},
                        {{"id": "t0", "name": "Plane1", "kind": "video", "order": 4, "items": []}}
                    ],
                    "items": [
                        {{
                            "id": "far_plane", "type": "image", "mediaId": "stripes", "trackId": "t0",
                            "from": 0, "durationInFrames": 30,
                            "transform": {{"x": -75, "y": 0, "width": 140, "height": 120, "rotation": 0, "opacity": 1}},
                            "transform3d": {{"is3d": true, "position": [-75, 0, 320]}}
                        }},
                        {{
                            "id": "focus_plane", "type": "image", "mediaId": "stripes", "trackId": "t1",
                            "from": 0, "durationInFrames": 30,
                            "transform": {{"x": 75, "y": 0, "width": 110, "height": 110, "rotation": 0, "opacity": 1}},
                            "transform3d": {{"is3d": true, "position": [75, 0, 0]}}
                        }},
                        {{
                            "id": "splitter_2d", "type": "image", "mediaId": "bar", "trackId": "t2",
                            "from": 0, "durationInFrames": 30,
                            "transform": {{"x": 0, "y": 70, "width": 300, "height": 16, "rotation": 0, "opacity": 1}}
                        }},
                        {{
                            "id": "front_a", "type": "image", "mediaId": "green", "trackId": "t3",
                            "from": 0, "durationInFrames": 30,
                            "transform": {{"x": -90, "y": -55, "width": 44, "height": 32, "rotation": 0, "opacity": 1}},
                            "transform3d": {{"is3d": true, "position": [-90, -55, -80]}}
                        }},
                        {{
                            "id": "front_b", "type": "image", "mediaId": "yellow", "trackId": "t4",
                            "from": 0, "durationInFrames": 30,
                            "transform": {{"x": 90, "y": -55, "width": 44, "height": 32, "rotation": 0, "opacity": 1}},
                            "transform3d": {{"is3d": true, "position": [90, -55, -140]}}
                        }}
                    ],
                    "cameras": [
                        {{
                            "id": "cam2node", "name": "2-Node Hero", "trackId": "t4", "from": 0, "durationInFrames": 30,
                            "mode": "twoNode",
                            "position": [0, 0, -444],
                            "pointOfInterest": [0, 0, 0],
                            "focalLengthMm": 50,
                            "filmSizeMm": 36,
                            "dof": {{
                                "enabled": {dof_enabled},
                                "focusDistance": 444,
                                "aperture": 42,
                                "blurLevel": 1.2,
                                "fStop": 1.8
                            }}
                        }}
                    ],
                    "transitions": [],
                    "keyframes": []
                }}
            }}"##
        );
        Project::parse(&json).expect("parse parallax project")
    };

    let proj_dof = build_project(true);
    let proj_sharp = build_project(false);

    // Verify 2D splitter splits the 4 3D planes into 3 bins: Bin3D(2) + Pass2D(1) + Bin3D(2).
    let bins = split_render_bins(&proj_dof, &Scene::root(&proj_dof), 0, false);
    assert_eq!(bins.len(), 3, "2D splitter must produce 3 render bins");
    assert!(matches!(&bins[0], RenderBin::Bin3D { items, .. } if items.len() == 2));
    assert!(matches!(&bins[1], RenderBin::Pass2D { .. }));
    assert!(matches!(&bins[2], RenderBin::Bin3D { items, .. } if items.len() == 2));

    let mut media = HashMap::new();
    media.insert(
        "stripes".into(),
        (
            stripe_picture(&gpu, [255, 255, 255, 255], [10, 10, 10, 255], 4, (64, 64)),
            (64, 64),
        ),
    );
    media.insert(
        "bar".into(),
        (solid_picture(&gpu, [220, 40, 220, 255], (16, 16)), (16, 16)),
    );
    media.insert(
        "green".into(),
        (solid_picture(&gpu, [20, 220, 60, 255], (16, 16)), (16, 16)),
    );
    media.insert(
        "yellow".into(),
        (solid_picture(&gpu, [230, 220, 30, 255], (16, 16)), (16, 16)),
    );

    let (rgba_dof, live_dof) =
        render_project_with_pictures(&gpu, &proj_dof, &media, 0, Scene3dViewOptions::default());
    let (rgba_sharp, live_sharp) =
        render_project_with_pictures(&gpu, &proj_sharp, &media, 0, Scene3dViewOptions::default());
    assert_eq!(live_dof, 0);
    assert_eq!(live_sharp, 0);

    // Verify 2D splitter bar is visible at bottom (y = h/2 + 70 = 160).
    let bar_px = pixel(&rgba_dof, w, w / 2, h / 2 + 70);
    assert!(
        bar_px[0] > 180 && bar_px[2] > 180 && bar_px[1] < 80,
        "2D splitter bar should composite cleanly, got {bar_px:?}"
    );

    // Measure horizontal edge contrast (mean |L(x+1) - L(x)|) on the far plane (left half)
    // vs the in-focus plane (right half) at center row y = h/2.
    let row_contrast = |rgba: &[u8], x0: u32, x1: u32, y: u32| -> f64 {
        let mut sum = 0.0;
        for x in x0..x1 {
            let a = f64::from(pixel(rgba, w, x, y)[0]);
            let b = f64::from(pixel(rgba, w, x + 1, y)[0]);
            sum += (a - b).abs();
        }
        sum / f64::from(x1 - x0)
    };

    let y = h / 2;
    let far_sharp = row_contrast(&rgba_sharp, 85, 145, y);
    let far_dof = row_contrast(&rgba_dof, 85, 145, y);
    let focus_sharp = row_contrast(&rgba_sharp, 190, 270, y);
    let focus_dof = row_contrast(&rgba_dof, 190, 270, y);

    assert!(
        focus_dof > 15.0 && (focus_dof / focus_sharp.max(1.0)) > 0.75,
        "in-focus plane must remain sharp under DoF (focus_dof={focus_dof:.2}, focus_sharp={focus_sharp:.2})"
    );
    assert!(
        far_dof < far_sharp * 0.65,
        "far plane must blur significantly under DoF (far_dof={far_dof:.2}, far_sharp={far_sharp:.2})"
    );
}

#[test]
fn multi_camera_views_active_vs_top_show_distinct_depth_layout() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (256u32, 144u32);
    // Two planes tilted horizontally (rotationX = 80 deg) so they are clearly visible in BOTH Active and Top views,
    // separated cleanly in Z (-100 vs +100).
    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": {w}, "height": {h}, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [
                    {{"id": "t1", "name": "V2", "kind": "video", "order": 0, "items": []}},
                    {{"id": "t0", "name": "V1", "kind": "video", "order": 1, "items": []}}
                ],
                "items": [
                    {{
                        "id": "back_green", "type": "image", "mediaId": "green", "trackId": "t0",
                        "from": 0, "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 120, "height": 80, "rotation": 0, "opacity": 1}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 90], "rotation": [55, 0, 0]}}
                    }},
                    {{
                        "id": "front_red", "type": "image", "mediaId": "red", "trackId": "t1",
                        "from": 0, "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 120, "height": 80, "rotation": 0, "opacity": 1}},
                        "transform3d": {{"is3d": true, "position": [0, 0, -90], "rotation": [55, 0, 0]}}
                    }}
                ],
                "transitions": [],
                "keyframes": [],
                "scene3d": {{"fog": {{"mode": "linear", "color": [1, 1, 1], "start": 540, "end": 560}}}}
            }}
        }}"##
    );
    let project = Project::parse(&json).expect("parse multi-camera scene");
    // Beyond both planes for the film's camera, in front of them for the far Top view, which
    // must stay readable.
    assert!(project.timeline.scene_3d().fog.is_some());
    let mut media = HashMap::new();
    media.insert(
        "red".into(),
        (solid_picture(&gpu, [240, 20, 20, 255], (32, 32)), (32, 32)),
    );
    media.insert(
        "green".into(),
        (solid_picture(&gpu, [20, 230, 40, 255], (32, 32)), (32, 32)),
    );

    let (active_rgba, live1) = render_project_with_pictures(
        &gpu,
        &project,
        &media,
        0,
        Scene3dViewOptions {
            view_preset: CameraViewPreset::ActiveCamera,
            custom_orbit: None,
            show_camera_wireframe: false,
        },
    );
    let (top_rgba, live2) = render_project_with_pictures(
        &gpu,
        &project,
        &media,
        0,
        Scene3dViewOptions {
            view_preset: CameraViewPreset::Top,
            custom_orbit: None,
            show_camera_wireframe: true,
        },
    );
    let (orbit_rgba, live3) = render_project_with_pictures(
        &gpu,
        &project,
        &media,
        0,
        Scene3dViewOptions {
            view_preset: CameraViewPreset::CustomView1,
            custom_orbit: Some(CustomCameraOrbit {
                distance: 2000.0,
                ..Default::default()
            }),
            show_camera_wireframe: false,
        },
    );
    let colored = orbit_rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0].abs_diff(p[1]) > 100);
    assert!(
        colored.count() > 20,
        "a far orbit view shows the planes without the fog"
    );
    assert_eq!(live3, 0);
    assert_eq!(live1, 0);
    assert_eq!(live2, 0);

    // In ActiveCamera, center pixel is covered by the front red plane.
    let center_active = pixel(&active_rgba, w, w / 2, h / 2);
    assert!(
        center_active[0] > 200 && center_active[1] < 60,
        "ActiveCamera center should show front red plane, got {center_active:?}"
    );

    // In Top orthographic view (+Z maps toward top of image, -Z toward bottom),
    // find average Y coordinate of green pixels vs red pixels: green (+Z) must sit ABOVE red (-Z)!
    let mut red_y_sum = 0.0;
    let mut red_count = 0usize;
    let mut green_y_sum = 0.0;
    let mut green_count = 0usize;
    for y in 0..h {
        for x in 0..w {
            let p = pixel(&top_rgba, w, x, y);
            if p[0] > 180 && p[1] < 80 {
                red_y_sum += f64::from(y);
                red_count += 1;
            } else if p[1] > 180 && p[0] < 80 {
                green_y_sum += f64::from(y);
                green_count += 1;
            }
        }
    }
    assert!(
        red_count > 100 && green_count > 100,
        "both planes must be visible in Top view (red={red_count}, green={green_count})"
    );
    let red_y = red_y_sum / red_count as f64;
    let green_y = green_y_sum / green_count as f64;
    assert!(
        green_y + 15.0 < red_y,
        "in Top view, +Z green plane (y={green_y:.1}) must sit distinctly above -Z red plane (y={red_y:.1})"
    );
}

#[test]
fn engine_api_renders_3d_scene_and_closes_without_leaks() {
    let gpu = Gpu::new(true).expect("GPU");
    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 256, "height": 144, "fps": 30, "backgroundColor": "#101820"}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [
                    {{
                        "id": "card", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 30,
                        "shapeType": "rectangle", "fillColor": "#ff4020",
                        "transform": {{"x": 0, "y": 0, "width": 120, "height": 80, "rotation": 0, "opacity": 1}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 50], "rotation": [15, 25, 0]}}
                    }}
                ],
                "transitions": [],
                "keyframes": []
            }}
        }}"##
    );
    let api = EngineApi::open(&json, HashMap::new()).expect("open 3D project");
    let (w, h, rgba) = api
        .render_frame_rgba(&gpu, 0, false)
        .expect("render 3D via EngineApi");
    assert_eq!((w, h), (256, 144));
    let center = pixel(&rgba, w, w / 2, h / 2);
    assert!(
        center[0] > 200 && center[1] < 100,
        "3D shape card should render at center through EngineApi, got {center:?}"
    );
    // Repeated render produces identical deterministic output and drops cleanly.
    let (_, _, rgba2) = api
        .render_frame_rgba(&gpu, 0, false)
        .expect("second render");
    assert_eq!(rgba, rgba2);
    drop(api);
}

#[test]
#[ignore = "needs --release and an uncontended GPU"]
fn perf_10_layer_3d_1080p_at_least_30_fps() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (1920u32, 1080u32);
    let mut tracks_json = Vec::new();
    let mut items_json = Vec::new();
    let mut media = HashMap::new();

    for i in 0..10 {
        tracks_json.push(format!(
            r#"{{"id": "t{i}", "name": "V{i}", "kind": "video", "order": {order}, "items": []}}"#,
            order = 9 - i
        ));
        let x = -450.0 + f64::from(i) * 100.0;
        let y = -180.0 + f64::from(i % 4) * 120.0;
        let z = -250.0 + f64::from(i) * 80.0;
        let ry = -30.0 + f64::from(i) * 7.0;
        items_json.push(format!(
            r#"{{
                "id": "p{i}", "type": "image", "mediaId": "m{i}", "trackId": "t{i}",
                "from": 0, "durationInFrames": 120,
                "transform": {{"x": {x}, "y": {y}, "width": 640, "height": 360, "rotation": 0, "opacity": 1}},
                "transform3d": {{"is3d": true, "position": [{x}, {y}, {z}], "rotation": [5, {ry}, 0]}}
            }}"#
        ));
        let color = [
            ((i * 27 + 60) % 255) as u8,
            ((i * 53 + 90) % 255) as u8,
            ((i * 89 + 40) % 255) as u8,
            255,
        ];
        media.insert(
            format!("m{i}"),
            (solid_picture(&gpu, color, (640, 360)), (640, 360)),
        );
    }

    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": {w}, "height": {h}, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [{}],
                "items": [{}],
                "transitions": [],
                "keyframes": []
            }}
        }}"##,
        tracks_json.join(","),
        items_json.join(",")
    );
    let project = Project::parse(&json).expect("parse 10-layer 3D perf project");
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let pictures = |id: &str| media.get(id).map(|(p, sz)| (p, *sz));
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project: &project,
        pictures: &pictures,
        place: &place,
        text: None,
        lottie: None,
        transitions: None,
        effects: None,
        pin: None,
        video: None,
        media_paths: None,
        node_cache: None,
        svg_cache: None,
        color: None,
    };

    let target_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene3d perf target"),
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

    // Warmup 5 frames.
    for f in 0..5 {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (placed, _) = execute_scene_3d_with_renderer(
            &drawer,
            &renderer,
            &mut enc,
            f,
            (w, h),
            false,
            Scene3dViewOptions::default(),
        )
        .expect("warmup");
        let resolved = drawer.resolve(&placed).unwrap();
        drawer
            .composite_frame(&mut enc, &target_tex, &resolved, OutputTarget::Sdr)
            .unwrap();
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
    }

    const FRAMES: i64 = 60;
    let started = Instant::now();
    for f in 0..FRAMES {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (placed, _) = execute_scene_3d_with_renderer(
            &drawer,
            &renderer,
            &mut enc,
            f,
            (w, h),
            false,
            Scene3dViewOptions::default(),
        )
        .expect("perf frame");
        let resolved = drawer.resolve(&placed).unwrap();
        drawer
            .composite_frame(&mut enc, &target_tex, &resolved, OutputTarget::Sdr)
            .unwrap();
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
    }
    let elapsed = started.elapsed();
    let avg_ms = elapsed.as_secs_f64() * 1000.0 / FRAMES as f64;
    let fps = 1000.0 / avg_ms;
    println!(
        "PR-28 10-layer 3D 1080p perf ({}): {:.2} ms/frame ({:.1} fps over {} frames)",
        gpu.adapter_name, avg_ms, fps, FRAMES
    );
    assert_eq!(compositor.pool().live_bytes(), 0);
    assert!(
        avg_ms < 33.3,
        "10-layer 3D 1080p frame time {avg_ms:.2} ms ({fps:.1} fps) exceeded 33.3 ms (30 fps) gate"
    );
}

#[test]
fn keyframed_3d_layers_apply_transforms_and_opacity_once_and_keep_content_animations() {
    let gpu = Gpu::new(true).expect("GPU");
    let render_json = |json: &str, frame: i64, omit_guide: bool| -> (u32, u32, Vec<u8>) {
        let api = EngineApi::open(json, HashMap::new()).expect("open project");
        api.render_frame_rgba(&gpu, frame, omit_guide)
            .expect("render frame")
    };
    let red_bbox = |rgba: &[u8], w: u32, h: u32, min_r: u8| -> Option<(f64, f64, u32, u32)> {
        let (mut min_x, mut max_x) = (w, 0u32);
        let (mut min_y, mut max_y) = (h, 0u32);
        let mut count = 0u32;
        for y in 0..h {
            for x in 0..w {
                let p = pixel(rgba, w, x, y);
                if p[0] >= min_r && p[1] < 40 && p[2] < 40 {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                    count += 1;
                }
            }
        }
        (count > 0).then(|| {
            (
                (f64::from(min_x) + f64::from(max_x)) * 0.5 - f64::from(w) * 0.5,
                (f64::from(min_y) + f64::from(max_y)) * 0.5 - f64::from(h) * 0.5,
                max_x - min_x + 1,
                max_y - min_y + 1,
            )
        })
    };

    // 1. 3D shape & 3D composition with keyframed x, y, z (matching double-keyframes.py).
    for is_comp in [false, true] {
        for (label, lanes, exp_cx, exp_cy) in [
            (
                "x=180",
                r#"{"property":"x","keyframes":[{"frame":0,"value":180,"easing":"linear"}]}"#,
                180.0,
                0.0,
            ),
            (
                "y=100",
                r#"{"property":"y","keyframes":[{"frame":0,"value":100,"easing":"linear"}]}"#,
                0.0,
                100.0,
            ),
            (
                "x=180,z=200",
                r#"{"property":"x","keyframes":[{"frame":0,"value":180,"easing":"linear"}]},{"property":"z","keyframes":[{"frame":0,"value":200,"easing":"linear"}]}"#,
                148.0,
                0.0,
            ),
        ] {
            let item = if is_comp {
                r##"{"id":"a","trackId":"t0","from":0,"durationInFrames":60,"type":"composition","compositionId":"k","compositionWidth":100,"compositionHeight":100,"sourceStart":0,"sourceDuration":60,"sourceFps":60,"transform":{"x":0,"y":0,"width":100,"height":100,"rotation":0,"opacity":1},"transform3d":{"is3d":true,"position":[0,0,0]}}"##
            } else {
                r##"{"id":"a","trackId":"t0","from":0,"durationInFrames":60,"type":"shape","shapeType":"rectangle","fillColor":"#ff0000","transform":{"x":0,"y":0,"width":100,"height":100,"rotation":0,"opacity":1},"transform3d":{"is3d":true,"position":[0,0,0]}}"##
            };
            let comps = if is_comp {
                r##"[{"id":"k","name":"k","fps":60,"width":100,"height":100,"durationInFrames":60,"tracks":[{"id":"c","name":"c","kind":"video","order":0,"visible":true}],"items":[{"id":"in","trackId":"c","from":0,"durationInFrames":60,"type":"shape","shapeType":"rectangle","fillColor":"#ff0000","transform":{"x":0,"y":0,"width":100,"height":100,"rotation":0,"opacity":1}}],"transitions":[],"keyframes":[]}]"##
            } else {
                "[]"
            };
            let json = format!(
                r##"{{"schemaVersion":"{SCHEMA_VERSION}","metadata":{{"width":640,"height":360,"fps":60,"backgroundColor":"#000000"}},"timeline":{{"tracks":[{{"id":"t0","name":"V1","kind":"video","order":0,"visible":true}}],"items":[{item}],"transitions":[],"keyframes":[{{"itemId":"a","lanes":[{lanes}],"links":[],"expressions":[]}}],"compositions":{comps}}}}}"##
            );
            let (w, h, rgba) = render_json(&json, 5, false);
            let (cx, cy, bw, bh) = red_bbox(&rgba, w, h, 180).unwrap_or_else(|| {
                panic!("is_comp={is_comp} {label}: red 3D layer vanished due to double keyframes")
            });
            assert!(
                (cx - exp_cx).abs() < 12.0 && (cy - exp_cy).abs() < 12.0 && bw >= 60 && bh >= 60,
                "is_comp={is_comp} {label}: expected center ~({exp_cx},{exp_cy}), got ({cx:.1},{cy:.1}) size {bw}x{bh}"
            );
        }
    }

    // 2. Keyframed opacity + fadeIn on a 3D composition must apply once (not squared).
    let op_json = format!(
        r##"{{"schemaVersion":"{SCHEMA_VERSION}","metadata":{{"width":320,"height":180,"fps":30,"backgroundColor":"#000000"}},"timeline":{{"tracks":[{{"id":"t0","name":"V1","kind":"video","order":0,"visible":true}}],"items":[{{"id":"a","trackId":"t0","from":0,"durationInFrames":60,"type":"composition","compositionId":"k","compositionWidth":120,"compositionHeight":120,"sourceStart":0,"sourceDuration":60,"sourceFps":30,"fadeIn":1.0,"transform":{{"x":0,"y":0,"width":120,"height":120,"rotation":0,"opacity":1}},"transform3d":{{"is3d":true,"position":[0,0,0]}}}}],"transitions":[],"keyframes":[{{"itemId":"a","lanes":[{{"property":"opacity","keyframes":[{{"frame":0,"value":0.5,"easing":"linear"}}]}}],"links":[],"expressions":[]}}],"compositions":[{{"id":"k","name":"k","fps":30,"width":120,"height":120,"durationInFrames":60,"tracks":[{{"id":"c","name":"c","kind":"video","order":0,"visible":true}}],"items":[{{"id":"in","trackId":"c","from":0,"durationInFrames":60,"type":"shape","shapeType":"rectangle","fillColor":"#ff0000","transform":{{"x":0,"y":0,"width":120,"height":120,"rotation":0,"opacity":1}}}}],"transitions":[],"keyframes":[]}}]}}}}"##
    );
    // At frame 15 of 30fps with fadeIn=1.0, fade=0.5 * opacity=0.5 -> effective 0.25 (~64).
    // If applied twice: 0.25^2 = 0.0625 (~16).
    let (w, h, rgba) = render_json(&op_json, 15, false);
    let center = pixel(&rgba, w, w / 2, h / 2);
    assert!(
        (54..=74).contains(&center[0]),
        "keyframed opacity + fadeIn applied twice: expected R~64, got {center:?}"
    );

    // 3. Keyframed size (2D scale AND explicit width/height lanes) must apply once without clipping or double scaling.
    let size_json = format!(
        r##"{{"schemaVersion":"{SCHEMA_VERSION}","metadata":{{"width":640,"height":360,"fps":30,"backgroundColor":"#000000"}},"timeline":{{"tracks":[{{"id":"t0","name":"V1","kind":"video","order":0,"visible":true}}],"items":[{{"id":"a","trackId":"t0","from":0,"durationInFrames":30,"type":"shape","shapeType":"rectangle","fillColor":"#ff0000","transform":{{"x":0,"y":0,"width":80,"height":80,"rotation":0,"opacity":1}},"transform3d":{{"is3d":true,"position":[0,0,0]}}}}],"transitions":[],"keyframes":[{{"itemId":"a","lanes":[{{"property":"scale","keyframes":[{{"frame":0,"value":[250,150],"easing":"linear"}}]}}],"links":[],"expressions":[]}}],"compositions":[]}}}}"##
    );
    let (w, h, rgba) = render_json(&size_json, 5, false);
    let (cx, cy, bw, bh) = red_bbox(&rgba, w, h, 180).expect("scaled 3D shape visible");
    assert!(
        cx.abs() < 3.0
            && cy.abs() < 3.0
            && (bw as i32 - 200).abs() <= 6
            && (bh as i32 - 120).abs() <= 6,
        "2D scale keyframe on 3D shape should produce 200x120 centered, got ({cx:.1},{cy:.1}) {bw}x{bh}"
    );

    let wh_json = format!(
        r##"{{"schemaVersion":"{SCHEMA_VERSION}","metadata":{{"width":640,"height":360,"fps":30,"backgroundColor":"#000000"}},"timeline":{{"tracks":[{{"id":"t0","name":"V1","kind":"video","order":0,"visible":true}}],"items":[{{"id":"a","trackId":"t0","from":0,"durationInFrames":30,"type":"shape","shapeType":"rectangle","fillColor":"#ff0000","transform":{{"x":0,"y":0,"width":80,"height":80,"rotation":0,"opacity":1}},"transform3d":{{"is3d":true,"position":[0,0,0]}}}}],"transitions":[],"keyframes":[{{"itemId":"a","lanes":[{{"property":"width","keyframes":[{{"frame":0,"value":240,"easing":"linear"}}]}},{{"property":"height","keyframes":[{{"frame":0,"value":100,"easing":"linear"}}]}}],"links":[],"expressions":[]}}],"compositions":[]}}}}"##
    );
    let (w, h, rgba) = render_json(&wh_json, 5, false);
    let (cx, cy, bw, bh) = red_bbox(&rgba, w, h, 180).expect("resized 3D shape visible");
    assert!(
        cx.abs() < 3.0
            && cy.abs() < 3.0
            && (bw as i32 - 240).abs() <= 6
            && (bh as i32 - 100).abs() <= 6,
        "width/height keyframes on 3D shape should produce 240x100 centered, got ({cx:.1},{cy:.1}) {bw}x{bh}"
    );

    // 4. 3D Text with keyframed x + opacity + preview/export parity.
    let book = editor_engine::fonts::BundledFontBook::shared();
    let font_family = [
        "Inter",
        "Helvetica",
        "Helvetica Neue",
        "Arial",
        "DejaVu Sans",
    ]
    .into_iter()
    .find(|fam| {
        let font = editor_core::text::Font {
            family: (*fam).to_owned(),
            weight: 400,
            size: 64.0,
            italic: false,
        };
        editor_engine::text::face_for(book, &font).is_ok()
    })
    .expect("a bundled or system sans-serif font face must be available");
    let text_json = format!(
        r##"{{"schemaVersion":"{SCHEMA_VERSION}","metadata":{{"width":640,"height":360,"fps":30,"backgroundColor":"#000000"}},"timeline":{{"tracks":[{{"id":"t0","name":"V1","kind":"video","order":0,"visible":true}}],"items":[{{"id":"txt","trackId":"t0","from":0,"durationInFrames":30,"type":"text","text":"X","fontFamily":"{font_family}","fontSize":64,"color":"#ff0000","backgroundColor":"#ff0000","transform":{{"x":0,"y":0,"width":140,"height":90,"rotation":0,"opacity":1}},"transform3d":{{"is3d":true,"position":[0,0,0]}}}}],"transitions":[],"keyframes":[{{"itemId":"txt","lanes":[{{"property":"x","keyframes":[{{"frame":0,"value":140,"easing":"linear"}}]}},{{"property":"opacity","keyframes":[{{"frame":0,"value":0.5,"easing":"linear"}}]}}],"links":[],"expressions":[]}}],"compositions":[]}}}}"##
    );
    let (w, h, prev_rgba) = render_json(&text_json, 5, false);
    let (_, _, exp_rgba) = render_json(&text_json, 5, true);
    assert_eq!(
        prev_rgba, exp_rgba,
        "preview and export must agree on 3D keyframed text"
    );
    let (cx, cy, bw, _) = red_bbox(&prev_rgba, w, h, 90).expect("keyframed 3D text vanished");
    assert!(
        (cx - 140.0).abs() < 10.0 && cy.abs() < 10.0 && bw >= 40,
        "keyframed 3D text center/width wrong: ({cx:.1},{cy:.1}) bw={bw}"
    );
    let mid_px = pixel(&prev_rgba, w, (w as i32 / 2 + 140) as u32, h / 2);
    assert!(
        (110..=145).contains(&mid_px[0]),
        "keyframed 3D text opacity 0.5 should give R~128, got {mid_px:?}"
    );

    // 5. 3D Video with keyframed x + animated cropLeft.
    let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let mut media_files = HashMap::new();
    media_files.insert("vid".to_owned(), fixture);
    let vid_json = format!(
        r##"{{"schemaVersion":"{SCHEMA_VERSION}","metadata":{{"width":640,"height":360,"fps":30,"backgroundColor":"#000000"}},"timeline":{{"tracks":[{{"id":"t0","name":"V1","kind":"video","order":0,"visible":true}}],"items":[{{"id":"v","trackId":"t0","from":0,"durationInFrames":30,"type":"video","mediaId":"vid","sourceStart":0,"sourceDuration":30,"sourceFps":30,"transform":{{"x":0,"y":0,"width":160,"height":90,"rotation":0,"opacity":1}},"transform3d":{{"is3d":true,"position":[0,0,0]}}}}],"transitions":[],"keyframes":[{{"itemId":"v","lanes":[{{"property":"x","keyframes":[{{"frame":0,"value":160,"easing":"linear"}}]}},{{"property":"cropLeft","keyframes":[{{"frame":0,"value":80,"easing":"linear"}}]}}],"links":[],"expressions":[]}}],"compositions":[]}}}}"##
    );
    let api_vid = EngineApi::open(&vid_json, media_files).expect("open video project");
    let (vw, vh, vrgba) = api_vid
        .render_frame_rgba(&gpu, 5, false)
        .expect("render 3D video");
    let cropped_left_lit = ((vw / 2 + 85)..(vw / 2 + 150))
        .filter(|&x| {
            let p = pixel(&vrgba, vw, x, vh / 2);
            p[0] > 20 || p[1] > 20 || p[2] > 20
        })
        .count();
    let visible_right_lit = ((vw / 2 + 170)..(vw / 2 + 235))
        .filter(|&x| {
            let p = pixel(&vrgba, vw, x, vh / 2);
            p[0] > 20 || p[1] > 20 || p[2] > 20
        })
        .count();
    assert!(
        cropped_left_lit == 0 && visible_right_lit >= 50,
        "keyframed 3D video at x=160 with cropLeft=0.5 should crop left half and show right half (left_lit={cropped_left_lit}, right_lit={visible_right_lit})"
    );

    // 6. Expressions, masks, and animated cornerRadius still work inside the 3D layer picture.
    let expr_mask_json = format!(
        r##"{{"schemaVersion":"{SCHEMA_VERSION}","metadata":{{"width":640,"height":360,"fps":30,"backgroundColor":"#000000"}},"timeline":{{"tracks":[{{"id":"tm","name":"Mask","kind":"video","order":0,"visible":true}},{{"id":"t0","name":"V1","kind":"video","order":1,"visible":true}}],"items":[{{"id":"m","trackId":"tm","from":0,"durationInFrames":30,"type":"shape","shapeType":"rectangle","isMask":true,"maskType":"clip","fillColor":"#ffffff","transform":{{"x":50,"y":0,"width":100,"height":200,"rotation":0,"opacity":1}}}},{{"id":"a","trackId":"t0","from":0,"durationInFrames":30,"type":"shape","shapeType":"rectangle","fillColor":"#ff0000","transform":{{"x":0,"y":0,"width":200,"height":200,"rotation":0,"opacity":1}},"transform3d":{{"is3d":true,"position":[100,0,0]}}}}],"transitions":[],"keyframes":[{{"itemId":"a","lanes":[{{"property":"cornerRadius","keyframes":[{{"frame":0,"value":60,"easing":"linear"}}]}}],"links":[],"expressions":[{{"type":"expression","targetProperty":"x","source":"240","enabled":true,"language":"ae"}},{{"type":"expression","targetProperty":"fillColor","source":"[0, 1, 0, 1]","enabled":true,"language":"ae"}}]}}],"compositions":[]}}}}"##
    );
    let (w, h, rgba) = render_json(&expr_mask_json, 5, false);
    // AE expression x=240 on 640px canvas -> center-origin -80 (overriding non-zero t3.position[0]=100),
    // fillColor expression turns red -> green, mask keeps right half (+50, width 100), and
    // animated cornerRadius=60 clips the top-right corner of the 200x200 shape.
    let left_half = pixel(&rgba, w, (w as i32 / 2 - 130) as u32, h / 2);
    let right_half = pixel(&rgba, w, (w as i32 / 2 - 30) as u32, h / 2);
    let top_right_corner = pixel(
        &rgba,
        w,
        (w as i32 / 2 + 18) as u32,
        (h as i32 / 2 - 98) as u32,
    );
    assert!(
        left_half[1] < 20 && right_half[1] > 200 && right_half[0] < 30 && top_right_corner[1] < 20,
        "3D layer expression x/fillColor + mask + cornerRadius failed: left={left_half:?}, right={right_half:?}, corner={top_right_corner:?}"
    );
}
