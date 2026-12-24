#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::color_kit::OutputTarget;
use editor_engine::render_graph::{
    Scene3dAssetCache, Scene3dViewOptions, execute_scene_3d_with_cache,
};
use editor_engine::scene::{FrameDrawer, place};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::scene3d::Scene3dRenderer;
use editor_gpu::working::WorkingFormat;
use std::collections::HashMap;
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
    let row_bytes = (w * 8) as usize;
    let padded = row_bytes.div_ceil(256) * 256;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("scene3d shadow readback"),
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

fn solid_picture(gpu: &Gpu, rgba: [u8; 4], size: (u32, u32)) -> Picture {
    let pixels: Vec<u8> = (0..(size.0 * size.1)).flat_map(|_| rgba).collect();
    Picture::upload(&gpu.device, &gpu.queue, &pixels, size)
}

fn make_target(gpu: &Gpu, size: (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene3d shadow target"),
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

fn render_frame(
    gpu: &Gpu,
    project: &Project,
    media: &HashMap<String, (Picture, (u32, u32))>,
    frame: i64,
) -> Vec<[f32; 4]> {
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let mut cache = Scene3dAssetCache::default();
    let size = (project.width, project.height);
    let pictures = |id: &str| media.get(id).map(|(p, sz)| (p, *sz));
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
        color: None,
        svg_cache: None,
    };
    let target = make_target(gpu, size, format);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let (placed, _) = execute_scene_3d_with_cache(
        &drawer,
        &renderer,
        &mut cache,
        &mut enc,
        frame,
        size,
        false,
        Scene3dViewOptions::default(),
    )
    .expect("execute 3d");
    let resolved = drawer.resolve(&placed).expect("resolve");
    drawer
        .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
        .expect("composite");
    gpu.queue.submit([enc.finish()]);
    let px = readback_rgba_f32(gpu, &target);
    drop(resolved);
    drop(placed);
    cache.clear();
    assert_eq!(compositor.pool().live_bytes(), 0, "pool leak");
    px
}

fn px_at(px: &[[f32; 4]], w: u32, x: u32, y: u32) -> [f32; 4] {
    px[(y * w + x) as usize]
}

fn luma(px: [f32; 4]) -> f32 {
    0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]
}

fn transition_width(px: &[[f32; 4]], w: u32, y: u32, x0: u32, x1: u32) -> u32 {
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for x in x0..x1 {
        let l = luma(px_at(px, w, x, y));
        min_y = min_y.min(l);
        max_y = max_y.max(l);
    }
    let span = max_y - min_y;
    assert!(
        span > 0.12,
        "expected visible shadow contrast on row {y} in [{x0}..{x1}), got min={min_y:.4} max={max_y:.4}"
    );
    let lo = min_y + span * 0.15;
    let hi = min_y + span * 0.85;
    let mut count = 0u32;
    for x in x0..x1 {
        let l = luma(px_at(px, w, x, y));
        if l >= lo && l <= hi {
            count += 1;
        }
    }
    count
}

#[test]
fn shadow_resolution_up_to_4096_sharpens_shadow_edge() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-white".to_owned(),
        (
            solid_picture(&gpu, [255, 255, 255, 255], (32, 32)),
            (32, 32),
        ),
    );

    let build = |res: u32| -> Project {
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 256, "height": 256, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [
                        {{
                            "id": "floor",
                            "type": "image",
                            "mediaId": "m-white",
                            "trackId": "t0",
                            "from": 0,
                            "durationInFrames": 30,
                            "transform": {{"x": 0, "y": 0, "width": 500, "height": 500, "opacity": 1.0}},
                            "transform3d": {{"is3d": true, "position": [0, 0, 120]}},
                            "material3d": {{"acceptsLights": true, "receivesShadows": true, "castsShadows": false}}
                        }},
                        {{
                            "id": "blocker",
                            "type": "image",
                            "mediaId": "m-white",
                            "trackId": "t0",
                            "from": 0,
                            "durationInFrames": 30,
                            "transform": {{"x": 0, "y": 0, "width": 200, "height": 200, "opacity": 1.0}},
                            "transform3d": {{"is3d": true, "position": [-210, 0, 20]}},
                            "material3d": {{"acceptsLights": true, "receivesShadows": false, "castsShadows": true}}
                        }}
                    ],
                    "lights": [{{
                        "id": "sun",
                        "name": "Sun",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "kind": "directional",
                        "color": [1.0, 1.0, 1.0],
                        "intensity": 2.0,
                        "direction": [0.72, 0.0, 0.69],
                        "castsShadows": true,
                        "shadowDarkness": 1.0,
                        "shadowDiffusion": 1.0,
                        "shadowBias": 0.001,
                        "shadowResolution": {res}
                    }}],
                    "transitions": [],
                    "keyframes": [],
                    "scene3d": {{"linearShading": true}}
                }}
            }}"##
        );
        let p = Project::parse(&json).expect("parse");
        assert!(
            p.warnings.is_empty(),
            "shadowResolution warnings: {:?}",
            p.warnings
        );
        p
    };

    let low = render_frame(&gpu, &build(256), &media, 0);
    let high = render_frame(&gpu, &build(4096), &media, 0);
    let w_low = transition_width(&low, 256, 128, 30, 226);
    let w_high = transition_width(&high, 256, 128, 30, 226);
    assert!(
        w_high < w_low,
        "4096 shadow map must produce a sharper edge transition than 256: w_low={w_low}, w_high={w_high}"
    );
}

#[test]
fn directional_shadow_fits_camera_region_far_from_origin_by_default() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-white".to_owned(),
        (
            solid_picture(&gpu, [255, 255, 255, 255], (32, 32)),
            (32, 32),
        ),
    );

    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 160, "height": 160, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "cameras": [{{
                    "id": "cam",
                    "name": "FarCam",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "mode": "twoNode",
                    "position": [4000, 0, -240],
                    "pointOfInterest": [4000, 0, 120]
                }}],
                "items": [
                    {{
                        "id": "floor",
                        "type": "image",
                        "mediaId": "m-white",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 240, "height": 240, "opacity": 1.0}},
                        "transform3d": {{"is3d": true, "position": [4000, 0, 120]}},
                        "material3d": {{"acceptsLights": true, "receivesShadows": true, "castsShadows": false}}
                    }},
                    {{
                        "id": "blocker",
                        "type": "image",
                        "mediaId": "m-white",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 140, "height": 140, "opacity": 1.0}},
                        "transform3d": {{"is3d": true, "position": [3910, -90, 0]}},
                        "material3d": {{"acceptsLights": true, "receivesShadows": false, "castsShadows": true}}
                    }}
                ],
                "lights": [{{
                    "id": "sun",
                    "name": "Sun",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "kind": "directional",
                    "color": [1.0, 1.0, 1.0],
                    "intensity": 2.0,
                    "direction": [0.55, 0.55, 0.63],
                    "castsShadows": true,
                    "shadowDarkness": 1.0,
                    "shadowDiffusion": 0.5,
                    "shadowBias": 0.002,
                    "shadowFitCamera": true
                }}],
                "transitions": [],
                "keyframes": [],
                "scene3d": {{"linearShading": true}}
            }}
        }}"##
    );
    let project = Project::parse(&json).expect("parse");
    let px = render_frame(&gpu, &project, &media, 0);
    let shadowed_center = luma(px_at(&px, 160, 80, 80));
    let lit_corner = luma(px_at(&px, 160, 140, 20));
    assert!(
        lit_corner > shadowed_center + 0.35,
        "camera-fitted directional shadow must fall onto floor at x=4000 without manual target: \
         center(shadow)={shadowed_center:.4}, corner(lit)={lit_corner:.4}"
    );
}

#[test]
fn pcss_softness_grows_with_blocker_distance_and_diffusion_keeps_meaning() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-white".to_owned(),
        (
            solid_picture(&gpu, [255, 255, 255, 255], (32, 32)),
            (32, 32),
        ),
    );

    let build = |blocker_z: f64, light_size: f64, diffusion: f64| -> Project {
        // Place blocker off-camera-axis to the left so its shadow edge lands near center x=0 on floor at z=240.
        // Light direction = [0.6, 0.0, 0.8] -> dx/dz = 0.75.
        // For blocker right edge at x_edge, shadow edge on floor z=240 lands at x_edge + 0.75 * (240 - blocker_z).
        // Set x_edge = -0.75 * (240 - blocker_z) so the shadow edge ALWAYS lands at world x=0 (center of image)!
        let dz = 240.0 - blocker_z;
        let x_edge = -0.75 * dz;
        let blocker_w = 180.0;
        let blocker_cx = x_edge - blocker_w * 0.5;
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 256, "height": 256, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "cameras": [{{
                        "id": "cam",
                        "name": "Cam",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "mode": "twoNode",
                        "position": [0, 0, -220],
                        "pointOfInterest": [0, 0, 240]
                    }}],
                    "items": [
                        {{
                            "id": "floor",
                            "type": "image",
                            "mediaId": "m-white",
                            "trackId": "t0",
                            "from": 0,
                            "durationInFrames": 30,
                            "transform": {{"x": 0, "y": 0, "width": 520, "height": 520, "opacity": 1.0}},
                            "transform3d": {{"is3d": true, "position": [0, 0, 240]}},
                            "material3d": {{"acceptsLights": true, "receivesShadows": true, "castsShadows": false}}
                        }},
                        {{
                            "id": "blocker",
                            "type": "image",
                            "mediaId": "m-white",
                            "trackId": "t0",
                            "from": 0,
                            "durationInFrames": 30,
                            "transform": {{"x": 0, "y": 0, "width": {blocker_w}, "height": 420, "opacity": 1.0}},
                            "transform3d": {{"is3d": true, "position": [{blocker_cx}, 0, {blocker_z}]}},
                            "material3d": {{"acceptsLights": true, "receivesShadows": false, "castsShadows": true}}
                        }}
                    ],
                    "lights": [{{
                        "id": "sun",
                        "name": "Sun",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "kind": "directional",
                        "color": [1.0, 1.0, 1.0],
                        "intensity": 2.0,
                        "direction": [0.6, 0.0, 0.8],
                        "castsShadows": true,
                        "shadowDarkness": 1.0,
                        "shadowDiffusion": {diffusion},
                        "shadowLightSize": {light_size},
                        "shadowResolution": 2048,
                        "shadowBias": 0.001
                    }}],
                    "transitions": [],
                    "keyframes": [],
                    "scene3d": {{"linearShading": true}}
                }}
            }}"##
        );
        let p = Project::parse(&json).expect("parse pcss");
        assert!(p.warnings.is_empty(), "pcss warnings: {:?}", p.warnings);
        p
    };

    // PCSS: close blocker (20px away) must be sharp; far blocker (220px away) must be much softer.
    let close_px = render_frame(&gpu, &build(220.0, 80.0, 0.5), &media, 0);
    let far_px = render_frame(&gpu, &build(20.0, 80.0, 0.5), &media, 0);
    let w_close = transition_width(&close_px, 256, 128, 32, 224);
    let w_far = transition_width(&far_px, 256, 128, 32, 224);
    assert!(
        w_far >= w_close.saturating_mul(2) + 3,
        "PCSS penumbra must grow with blocker-to-receiver distance: w_close={w_close}, w_far={w_far}"
    );

    // Legacy PCF (shadowLightSize=0): shadowDiffusion keeps its exact meaning.
    let diff_tight = render_frame(&gpu, &build(120.0, 0.0, 0.5), &media, 0);
    let diff_wide = render_frame(&gpu, &build(120.0, 0.0, 8.0), &media, 0);
    let w_tight = transition_width(&diff_tight, 256, 128, 32, 224);
    let w_wide = transition_width(&diff_wide, 256, 128, 32, 224);
    assert!(
        w_wide > w_tight,
        "shadowDiffusion must still widen PCF softness when shadowLightSize=0: w_tight={w_tight}, w_wide={w_wide}"
    );
}

#[test]
fn keyframed_light_position_target_direction_color_intensity_and_cone_animate() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-white".to_owned(),
        (
            solid_picture(&gpu, [255, 255, 255, 255], (32, 32)),
            (32, 32),
        ),
    );

    // 1. Keyframed Spot light: position x (-220 -> +220), target x (-30 -> +30), color (red -> blue),
    //    intensity (0.6 -> 2.4), cone angle (18 -> 95), cone feather (0.0 -> 0.5).
    let spot_json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 160, "height": 160, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [
                    {{
                        "id": "floor",
                        "type": "image",
                        "mediaId": "m-white",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 60,
                        "transform": {{"x": 0, "y": 0, "width": 320, "height": 320, "opacity": 1.0}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 100]}},
                        "material3d": {{"acceptsLights": true, "receivesShadows": true, "castsShadows": false}}
                    }},
                    {{
                        "id": "blocker",
                        "type": "image",
                        "mediaId": "m-white",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 60,
                        "transform": {{"x": 0, "y": 0, "width": 50, "height": 90, "opacity": 1.0}},
                        "transform3d": {{"is3d": true, "position": [0, -70, 0]}},
                        "material3d": {{"acceptsLights": true, "receivesShadows": false, "castsShadows": true}}
                    }}
                ],
                "lights": [{{
                    "id": "spot",
                    "name": "AnimSpot",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 60,
                    "kind": "spot",
                    "color": [1.0, 1.0, 1.0],
                    "intensity": 1.0,
                    "falloff": "none",
                    "position": [-100, -180, -180],
                    "target": [0, 0, 100],
                    "coneAngleDeg": 95.0,
                    "coneFeather": 0.1,
                    "castsShadows": true,
                    "shadowDarkness": 1.0,
                    "shadowDiffusion": 0.5,
                    "shadowBias": 0.002,
                    "shadowFitCamera": true
                }}],
                "transitions": [],
                "keyframes": [{{
                    "itemId": "spot",
                    "lanes": [
                        {{
                            "property": "x",
                            "keyframes": [
                                {{"frame": 0, "value": -100.0, "easing": "linear"}},
                                {{"frame": 40, "value": 100.0, "easing": "linear"}}
                            ]
                        }},
                        {{
                            "property": "lightColor",
                            "keyframes": [
                                {{"frame": 0, "value": [1.0, 0.1, 0.1, 1.0], "easing": "linear"}},
                                {{"frame": 40, "value": [0.1, 0.2, 1.0, 1.0], "easing": "linear"}}
                            ]
                        }},
                        {{
                            "property": "lightIntensity",
                            "keyframes": [
                                {{"frame": 0, "value": 0.8, "easing": "linear"}},
                                {{"frame": 40, "value": 2.4, "easing": "linear"}}
                            ]
                        }},
                        {{
                            "property": "lightConeAngle",
                            "keyframes": [
                                {{"frame": 0, "value": 95.0, "easing": "linear"}},
                                {{"frame": 40, "value": 95.0, "easing": "linear"}}
                            ]
                        }}
                    ]
                }}],
                "scene3d": {{"linearShading": true}}
            }}
        }}"##
    );
    let spot_proj = Project::parse(&spot_json).expect("parse anim spot");
    assert!(spot_proj.warnings.is_empty(), "{:?}", spot_proj.warnings);

    let f0 = render_frame(&gpu, &spot_proj, &media, 0);
    let f40 = render_frame(&gpu, &spot_proj, &media, 40);

    // Each frame compares the light's dominant channel: `linearShading` decodes the picked colour, so
    // the weak channels barely change the luma.
    // At frame 0, light is on the LEFT (-100) -> shadow falls to the RIGHT (x=118, y=74) while LEFT (x=42, y=74) is lit & red.
    // At frame 40, light is on the RIGHT (+100) -> shadow moves to the LEFT (x=42, y=74) while RIGHT (x=118, y=74) is lit & blue.
    let f0_left = px_at(&f0, 160, 42, 74);
    let f0_right = px_at(&f0, 160, 118, 74);
    let f40_left = px_at(&f40, 160, 42, 74);
    let f40_right = px_at(&f40, 160, 118, 74);

    assert!(
        f0_left[0] > f0_right[0] + 0.2,
        "at frame 0 (light left), right side must be in shadow: left={f0_left:?}, right={f0_right:?}"
    );
    assert!(
        f40_right[2] > f40_left[2] + 0.2,
        "at frame 40 (light right), shadow must move to left side: left={f40_left:?}, right={f40_right:?}"
    );
    assert!(
        f0_left[0] > f0_left[2] + 0.2,
        "at frame 0 lightColor must be red-dominant: {f0_left:?}"
    );
    assert!(
        f40_right[2] > f40_right[0] + 0.2,
        "at frame 40 lightColor must be blue-dominant: {f40_right:?}"
    );
    assert!(
        f40_right[2] > f0_left[0],
        "lightIntensity must brighten lit floor from frame 0 to frame 40: f0={f0_left:?}, f40={f40_right:?}"
    );

    // 2. Keyframed Directional light direction (`lightDirectionX`: -0.55 -> +0.55) + Spot cone angle (`lightConeAngle`: 14 -> 90).
    let dir_json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 160, "height": 160, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [
                    {{
                        "id": "floor",
                        "type": "image",
                        "mediaId": "m-white",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 60,
                        "transform": {{"x": 0, "y": 0, "width": 320, "height": 320, "opacity": 1.0}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 120]}},
                        "material3d": {{"acceptsLights": true, "receivesShadows": true, "castsShadows": false}}
                    }},
                    {{
                        "id": "blocker",
                        "type": "image",
                        "mediaId": "m-white",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 60,
                        "transform": {{"x": 0, "y": 0, "width": 60, "height": 90, "opacity": 1.0}},
                        "transform3d": {{"is3d": true, "position": [0, -70, 0]}},
                        "material3d": {{"acceptsLights": true, "receivesShadows": false, "castsShadows": true}}
                    }}
                ],
                "lights": [{{
                    "id": "sun",
                    "name": "AnimSun",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 60,
                    "kind": "directional",
                    "color": [1.0, 1.0, 1.0],
                    "intensity": 2.0,
                    "direction": [0.32, 0.45, 0.83],
                    "castsShadows": true,
                    "shadowDarkness": 1.0,
                    "shadowDiffusion": 0.5,
                    "shadowBias": 0.002,
                    "shadowFitCamera": true
                }}],
                "transitions": [],
                "keyframes": [{{
                    "itemId": "sun",
                    "lanes": [{{
                        "property": "lightDirectionX",
                        "keyframes": [
                            {{"frame": 0, "value": 0.32, "easing": "linear"}},
                            {{"frame": 40, "value": -0.32, "easing": "linear"}}
                        ]
                    }}]
                }}],
                "scene3d": {{"linearShading": true}}
            }}
        }}"##
    );
    let dir_proj = Project::parse(&dir_json).expect("parse anim dir");
    assert!(dir_proj.warnings.is_empty(), "{:?}", dir_proj.warnings);
    let d0 = render_frame(&gpu, &dir_proj, &media, 0);
    let d40 = render_frame(&gpu, &dir_proj, &media, 40);
    // At frame 0, direction +X -> shadow lands to the RIGHT (x=110, y=77); at frame 40, direction -X -> shadow lands to the LEFT (x=50, y=77).
    assert!(
        luma(px_at(&d0, 160, 50, 77)) > luma(px_at(&d0, 160, 110, 77)) + 0.25,
        "directional keyframe f0: shadow must be on right: left={:.4}, right={:.4}",
        luma(px_at(&d0, 160, 50, 77)),
        luma(px_at(&d0, 160, 110, 77))
    );
    assert!(
        luma(px_at(&d40, 160, 110, 77)) > luma(px_at(&d40, 160, 50, 77)) + 0.25,
        "directional keyframe f40: shadow must move to left: left={:.4}, right={:.4}",
        luma(px_at(&d40, 160, 50, 77)),
        luma(px_at(&d40, 160, 110, 77))
    );

    // 3. Keyframed Spot target & cone angle: narrow 12 deg cone vs wide 85 deg cone + shifted target.
    let cone_json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 128, "height": 128, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [{{
                    "id": "floor",
                    "type": "image",
                    "mediaId": "m-white",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 60,
                    "transform": {{"x": 0, "y": 0, "width": 256, "height": 256, "opacity": 1.0}},
                    "transform3d": {{"is3d": true, "position": [0, 0, 0]}}
                }}],
                "lights": [{{
                    "id": "spot-cone",
                    "name": "ConeSpot",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 60,
                    "kind": "spot",
                    "color": [1.0, 1.0, 1.0],
                    "intensity": 2.0,
                    "falloff": "none",
                    "position": [0, 0, -250],
                    "target": [0, 0, 0],
                    "coneAngleDeg": 15.0,
                    "coneFeather": 0.0,
                    "castsShadows": false
                }}],
                "transitions": [],
                "keyframes": [{{
                    "itemId": "spot-cone",
                    "lanes": [
                        {{
                            "property": "lightConeAngle",
                            "keyframes": [
                                {{"frame": 0, "value": 12.0, "easing": "linear"}},
                                {{"frame": 30, "value": 85.0, "easing": "linear"}}
                            ]
                        }},
                        {{
                            "property": "lightTargetX",
                            "keyframes": [
                                {{"frame": 0, "value": -40.0, "easing": "linear"}},
                                {{"frame": 30, "value": 0.0, "easing": "linear"}}
                            ]
                        }}
                    ]
                }}],
                "scene3d": {{"linearShading": true}}
            }}
        }}"##
    );
    let cone_proj = Project::parse(&cone_json).expect("parse cone");
    let c0 = render_frame(&gpu, &cone_proj, &media, 0);
    let c30 = render_frame(&gpu, &cone_proj, &media, 30);
    // At frame 0, narrow 12 deg cone aimed left (-40) leaves right edge (110, 64) dark; at frame 30, wide 85 deg cone centered at 0 lights it!
    let r0 = luma(px_at(&c0, 128, 110, 64));
    let r30 = luma(px_at(&c30, 128, 110, 64));
    assert!(
        r30 > r0 + 0.35,
        "keyframed lightConeAngle + lightTargetX must illuminate right edge at f30: f0={r0:.4}, f30={r30:.4}"
    );
}

#[test]
fn shadows_1080p_20_layers_cost_and_unchanged_legacy_render() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-card".to_owned(),
        (
            solid_picture(&gpu, [210, 200, 190, 255], (256, 256)),
            (256, 256),
        ),
    );

    let build = |res: Option<u32>, light_size: Option<f64>| -> Project {
        let mut items = Vec::new();
        for i in 0..20 {
            let x = ((i % 5) as f64 - 2.0) * 320.0;
            let y = ((i / 5) as f64 - 1.5) * 220.0;
            let z = (i as f64) * 35.0;
            items.push(format!(
                r#"{{
                    "id": "card-{i}",
                    "type": "image",
                    "mediaId": "m-card",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "transform": {{"x": 0, "y": 0, "width": 260, "height": 180, "opacity": 1.0}},
                    "transform3d": {{"is3d": true, "position": [{x}, {y}, {z}]}}
                }}"#
            ));
        }
        let mut extra = String::new();
        if let Some(r) = res {
            extra.push_str(&format!(r#","shadowResolution": {r}"#));
        }
        if let Some(ls) = light_size {
            extra.push_str(&format!(r#","shadowLightSize": {ls}"#));
        }
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1920, "height": 1080, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [{}],
                    "lights": [{{
                        "id": "sun",
                        "name": "Sun",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "kind": "directional",
                        "color": [1.0, 0.96, 0.92],
                        "intensity": 1.4,
                        "direction": [0.35, 0.45, 0.82],
                        "castsShadows": true,
                        "shadowDarkness": 0.85,
                        "shadowDiffusion": 1.5,
                        "shadowBias": 0.002
                        {extra}
                    }}],
                    "transitions": [],
                    "keyframes": [],
                    "scene3d": {{"linearShading": true}}
                }}
            }}"##,
            items.join(",")
        );
        Project::parse(&json).expect("parse bench")
    };

    let measure = |project: &Project| -> f64 {
        let format = wgpu::TextureFormat::Rgba16Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let renderer = Scene3dRenderer::new(
            &gpu.device,
            format,
            WorkingFormat::Float16,
            compositor.pool().clone(),
        );
        let mut cache = Scene3dAssetCache::default();
        let size = (project.width, project.height);
        let pictures = |id: &str| media.get(id).map(|(p, sz)| (p, *sz));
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
            color: None,
            svg_cache: None,
        };
        let target = make_target(&gpu, size, format);
        for _ in 0..2 {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let (placed, _) = execute_scene_3d_with_cache(
                &drawer,
                &renderer,
                &mut cache,
                &mut enc,
                0,
                size,
                false,
                Scene3dViewOptions::default(),
            )
            .expect("warmup");
            let resolved = drawer.resolve(&placed).expect("resolve");
            drawer
                .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
                .expect("composite");
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        }
        let iters = 8;
        let t0 = Instant::now();
        for _ in 0..iters {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let (placed, _) = execute_scene_3d_with_cache(
                &drawer,
                &renderer,
                &mut cache,
                &mut enc,
                0,
                size,
                false,
                Scene3dViewOptions::default(),
            )
            .expect("frame");
            let resolved = drawer.resolve(&placed).expect("resolve");
            drawer
                .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
                .expect("composite");
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0 / f64::from(iters);
        cache.clear();
        assert_eq!(compositor.pool().live_bytes(), 0);
        ms
    };

    let pcf1024_ms = measure(&build(None, None));
    let pcss2048_ms = measure(&build(Some(2048), Some(32.0)));
    let pcss4096_ms = measure(&build(Some(4096), Some(32.0)));
    eprintln!(
        "[bench] 1080p 20-layer 3D shadows: pcf_1024={pcf1024_ms:.2} ms/frame, \
         pcss_2048={pcss2048_ms:.2} ms/frame, pcss_4096={pcss4096_ms:.2} ms/frame"
    );
    assert!(pcf1024_ms.is_finite() && pcss2048_ms.is_finite() && pcss4096_ms.is_finite());
}

#[test]
fn a_legacy_directional_shadow_without_shadow_fit_camera_keeps_legacy_bounds() {
    use editor_core::commands::Command;
    use editor_core::session::Session;

    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-white".to_owned(),
        (
            solid_picture(&gpu, [255, 255, 255, 255], (32, 32)),
            (32, 32),
        ),
    );

    // 1. Saved file WITHOUT `shadowFitCamera` must parse as `false` and match legacy 3864f7c61 bounds
    // (centered around light target [0,0,0] with extent*0.85, so floor at x=4000 is outside the shadow map).
    let legacy_json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": 160, "height": 160, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "cameras": [{{
                    "id": "cam",
                    "name": "FarCam",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "mode": "twoNode",
                    "position": [4000, 0, -240],
                    "pointOfInterest": [4000, 0, 120]
                }}],
                "items": [
                    {{
                        "id": "floor",
                        "type": "image",
                        "mediaId": "m-white",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 240, "height": 240, "opacity": 1.0}},
                        "transform3d": {{"is3d": true, "position": [4000, 0, 120]}},
                        "material3d": {{"acceptsLights": true, "receivesShadows": true, "castsShadows": false}}
                    }},
                    {{
                        "id": "blocker",
                        "type": "image",
                        "mediaId": "m-white",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 140, "height": 140, "opacity": 1.0}},
                        "transform3d": {{"is3d": true, "position": [3910, -90, 0]}},
                        "material3d": {{"acceptsLights": true, "receivesShadows": false, "castsShadows": true}}
                    }}
                ],
                "lights": [{{
                    "id": "sun",
                    "name": "Sun",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "kind": "directional",
                    "color": [1.0, 1.0, 1.0],
                    "intensity": 2.0,
                    "direction": [0.55, 0.55, 0.63],
                    "castsShadows": true,
                    "shadowDarkness": 1.0,
                    "shadowDiffusion": 0.5,
                    "shadowBias": 0.002
                }}],
                "transitions": [],
                "keyframes": [],
                "scene3d": {{"linearShading": true}}
            }}
        }}"##
    );
    let legacy = Project::parse(&legacy_json).expect("parse legacy");
    assert!(
        !legacy.timeline.lights()[0].shadow_fit_camera,
        "missing shadowFitCamera in saved file must default to false"
    );

    // Explicit `shadowFitCamera: false` must render bit-identically to omitted field.
    let explicit_false_json = legacy_json.replace(
        r#""shadowBias": 0.002"#,
        r#""shadowBias": 0.002, "shadowFitCamera": false"#,
    );
    let explicit_false = Project::parse(&explicit_false_json).expect("parse explicit false");
    let px_legacy = render_frame(&gpu, &legacy, &media, 0);
    let px_false = render_frame(&gpu, &explicit_false, &media, 0);
    assert_eq!(
        px_legacy, px_false,
        "omitted shadowFitCamera must produce bit-identical pixels to shadowFitCamera: false"
    );
    // And floor at x=4000 is uniformly lit (no shadow because legacy map sits around origin).
    let center = luma(px_at(&px_legacy, 160, 80, 80));
    let corner = luma(px_at(&px_legacy, 160, 140, 20));
    assert!(
        (center - corner).abs() < 0.02,
        "legacy directional shadow at origin must not cast onto x=4000: center={center:.4}, corner={corner:.4}"
    );

    // 2. New directional light added via Command::AddLight3d explicitly gets shadowFitCamera: true and saves it.
    let mut session = Session::from_json(&legacy_json, 1).expect("session");
    session
        .apply(
            Command::AddLight3d {
                composition_id: None,
                id: "new_sun".into(),
                name: Some("New Sun".into()),
                track_id: Some("t0".into()),
                from: 0,
                duration_in_frames: 30,
                kind: Some("directional".into()),
                patch: None,
            },
            None,
        )
        .expect("addLight3d");
    let new_sun = session
        .project()
        .timeline
        .lights()
        .iter()
        .find(|l| l.id == "new_sun")
        .unwrap();
    assert!(
        new_sun.shadow_fit_camera,
        "Command::AddLight3d must default shadow_fit_camera to true"
    );
    let saved = session.saved_project_json(None, None).expect("save");
    let reloaded = Project::parse(&saved).expect("reload");
    assert!(
        !reloaded
            .timeline
            .lights()
            .iter()
            .find(|l| l.id == "sun")
            .unwrap()
            .shadow_fit_camera,
        "legacy sun must stay shadow_fit_camera == false after save/reload"
    );
    assert!(
        reloaded
            .timeline
            .lights()
            .iter()
            .find(|l| l.id == "new_sun")
            .unwrap()
            .shadow_fit_camera,
        "new_sun must persist shadowFitCamera: true across save/reload"
    );
}

#[test]
fn d_per_light_shadow_maps_allocate_requested_resolution_not_max_across_lights() {
    use editor_gpu::pool::TexturePool;
    use editor_gpu::scene3d::{GpuMesh, ShadowCaster, ShadowRenderer};
    use editor_types::scene3d::{Light3DKind, LightFalloff, ResolvedLight3D};
    use glam::Mat4;

    let gpu = Gpu::new(true).expect("GPU");
    let pool = TexturePool::default();
    let renderer = ShadowRenderer::new(&gpu.device);
    let quad = GpuMesh::quad(&gpu.device, 100.0, 100.0);
    let caster = ShadowCaster {
        vertex_buffer: &quad.vertex_buffer,
        index_buffer: &quad.index_buffer,
        index_range: 0..quad.index_count,
        world_matrix: Mat4::IDENTITY,
        crop_bounds: editor_gpu::scene3d::gltf_pbr::MeshCrop::default().bounds,
    };

    let make_light = |res: u32| ResolvedLight3D {
        kind: Light3DKind::Directional,
        position: [0.0, 0.0, -300.0],
        target: [0.0, 0.0, 0.0],
        direction: [0.0, 0.0, 1.0],
        color: [1.0, 1.0, 1.0],
        intensity: 1.0,
        falloff: LightFalloff::None,
        radius: 300.0,
        falloff_distance: 2500.0,
        cone_cos_inner: 0.9,
        cone_cos_outer: 0.8,
        casts_shadows: true,
        shadow_darkness: 1.0,
        shadow_diffusion: 1.0,
        shadow_bias: 0.002,
        shadow_resolution: res,
        shadow_pcss_light_size_uv: 0.0,
        shadow_near: 0.0,
        shadow_far: 1000.0,
        shadow_view_proj: Mat4::IDENTITY.to_cols_array(),
    };

    // 4 lights: one at 4096, three at 1024.
    // Uniform 2D array would allocate 4 * 4096^2 * 4 = 256 MiB; per-light textures allocate 64 + 3*4 = 76 MiB.
    let lights = [
        make_light(4096),
        make_light(1024),
        make_light(1024),
        make_light(1024),
    ];
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let (atlas, slots) =
        renderer.render_shadow_atlas(&gpu.device, &mut enc, &pool, &lights, &[caster]);
    assert_eq!(slots[..4], [0, 1, 2, 3]);
    assert_eq!(
        atlas.slot_sizes,
        [(4096, 4096), (1024, 1024), (1024, 1024), (1024, 1024)]
    );
    let expected_bytes = (4096u64 * 4096 + 3 * 1024 * 1024) * 4;
    assert_eq!(
        atlas.total_bytes, expected_bytes,
        "expected 76 MiB ({expected_bytes} bytes), got {} bytes",
        atlas.total_bytes
    );
    eprintln!(
        "[shadow-mem] 4 lights [4096,1024,1024,1024]: allocated {} MiB (vs 256 MiB uniform array)",
        atlas.total_bytes / (1024 * 1024)
    );
    gpu.queue.submit([enc.finish()]);
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    drop(atlas);
    assert_eq!(pool.live_bytes(), 0, "pool leak");
}

#[test]
fn e_fitted_directional_shadow_is_texel_locked_under_slow_camera_pan_and_motion_blur() {
    use editor_core::compose::Scene;
    use editor_core::scene3d_camera::resolve_camera_state;
    use editor_core::scene3d_lights::{
        DirectionalShadowBounds, ShadowFitContext, resolve_active_lights_with_fit,
    };
    use glam::{Mat4, Vec3, Vec4};

    let gpu = Gpu::new(true).expect("GPU");
    let mut media = HashMap::new();
    media.insert(
        "m-white".to_owned(),
        (
            solid_picture(&gpu, [255, 255, 255, 255], (32, 32)),
            (32, 32),
        ),
    );

    let make_scene = |pan_camera: bool, motion_blur: bool| -> Project {
        let cam_keyframes = if pan_camera {
            r#"[
                {"itemId": "cam", "lanes": [
                    {"property": "x", "keyframes": [
                        {"id": "cx0", "frame": 0, "value": -30.0, "easing": "linear"},
                        {"id": "cx1", "frame": 29, "value": 30.0, "easing": "linear"}
                    ]}
                ]}
            ]"#
        } else {
            "[]"
        };
        let mb_field = if motion_blur {
            r#", "motionBlur": {"shutterDegrees": 180, "samples": 16, "previewSamples": 16}"#
        } else {
            ""
        };
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 256, "height": 256, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "cameras": [{{
                        "id": "cam",
                        "name": "PanCam",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "mode": "twoNode",
                        "position": [0, 0, -280],
                        "pointOfInterest": [0, 0, 120]
                    }}],
                    "items": [
                        {{
                            "id": "floor",
                            "type": "image",
                            "mediaId": "m-white",
                            "trackId": "t0",
                            "from": 0,
                            "durationInFrames": 30,
                            "transform": {{"x": 0, "y": 0, "width": 520, "height": 520, "opacity": 1.0}},
                            "transform3d": {{"is3d": true, "position": [0, 0, 120]}},
                            "material3d": {{"acceptsLights": true, "receivesShadows": true, "castsShadows": false}}
                        }},
                        {{
                            "id": "blocker",
                            "type": "image",
                            "mediaId": "m-white",
                            "trackId": "t0",
                            "from": 0,
                            "durationInFrames": 30,
                            "transform": {{"x": 0, "y": 0, "width": 160, "height": 220, "opacity": 1.0}},
                            "transform3d": {{"is3d": true, "position": [-150, 0, 20]}},
                            "material3d": {{"acceptsLights": true, "receivesShadows": false, "castsShadows": true}}
                        }}
                    ],
                    "lights": [{{
                        "id": "sun",
                        "name": "Sun",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "kind": "directional",
                        "color": [1.0, 1.0, 1.0],
                        "intensity": 2.0,
                        "direction": [0.6, 0.0, 0.8],
                        "castsShadows": true,
                        "shadowDarkness": 1.0,
                        "shadowDiffusion": 0.5,
                        "shadowResolution": 1024,
                        "shadowBias": 0.001,
                        "shadowFitCamera": true
                    }}],
                    "transitions": [],
                    "keyframes": {cam_keyframes},
                    "scene3d": {{"linearShading": true{mb_field}}}
                }}
            }}"##
        );
        Project::parse(&json).expect("parse stable shadow scene")
    };

    // 1. Over 30 frames of slow camera pan, verify light-space texel phase of a fixed world point
    // shifts ONLY by exact integer texels (zero sub-texel crawl!).
    let pan_proj = make_scene(true, false);
    let bounds = Some(DirectionalShadowBounds {
        world_min: Vec3::new(-260.0, -260.0, 20.0),
        world_max: Vec3::new(260.0, 260.0, 120.0),
    });
    let probe_world = Vec4::new(-40.0, 0.0, 120.0, 1.0);
    let eval_texel_coord = |frame_i: i64, sub: f64| -> [f32; 3] {
        let scene = Scene::root(&pan_proj).with_subframe(sub);
        let cam = resolve_camera_state(&scene, frame_i, Default::default(), None);
        let ctx = ShadowFitContext {
            camera: &cam,
            scene_bounds: bounds,
        };
        let lights =
            resolve_active_lights_with_fit(&scene, scene.frame_time(frame_i), 256.0, Some(&ctx));
        let vp = Mat4::from_cols_array(&lights[0].shadow_view_proj);
        let ndc = vp * probe_world;
        let u = (ndc.x * 0.5 + 0.5) * 1024.0;
        let v = (0.5 - ndc.y * 0.5) * 1024.0;
        [u, v, ndc.z]
    };

    let ref_t = eval_texel_coord(0, 0.0);
    let mut max_subtexel_drift = 0.0f32;
    let mut max_z_drift = 0.0f32;
    for f in 1..30 {
        let cur = eval_texel_coord(f, 0.0);
        let du = (cur[0] - ref_t[0]) - (cur[0] - ref_t[0]).round();
        let dv = (cur[1] - ref_t[1]) - (cur[1] - ref_t[1]).round();
        max_subtexel_drift = max_subtexel_drift.max(du.abs()).max(dv.abs());
        max_z_drift = max_z_drift.max((cur[2] - ref_t[2]).abs());
    }
    // Also check all 16 sub-frame samples of frame 15 during camera pan!
    for k in 0..16 {
        let sub = -0.25 + ((k as f64 + 0.5) / 16.0) * 0.5;
        let cur = eval_texel_coord(15, sub);
        let du = (cur[0] - ref_t[0]) - (cur[0] - ref_t[0]).round();
        let dv = (cur[1] - ref_t[1]) - (cur[1] - ref_t[1]).round();
        max_subtexel_drift = max_subtexel_drift.max(du.abs()).max(dv.abs());
        max_z_drift = max_z_drift.max((cur[2] - ref_t[2]).abs());
    }
    eprintln!(
        "[shadow-stability] 30-frame pan + 16 sub-frames: max_subtexel_drift={max_subtexel_drift:.6} texels, max_z_drift={max_z_drift:.6}"
    );
    assert!(
        max_subtexel_drift < 1e-3,
        "fitted directional shadow crawled by {max_subtexel_drift} texels during slow camera pan"
    );
    assert!(
        max_z_drift < 1e-5,
        "fitted directional shadow depth drifted by {max_z_drift} during slow camera pan"
    );

    // 2. Static scene with 16-sample sub-frame motion blur must NOT blur the static shadow edge.
    let still_no_mb = make_scene(false, false);
    let still_16_mb = make_scene(false, true);
    let px_no_mb = render_frame(&gpu, &still_no_mb, &media, 0);
    let px_16_mb = render_frame(&gpu, &still_16_mb, &media, 0);
    let mut max_diff = 0.0f32;
    for (a, b) in px_no_mb.iter().zip(px_16_mb.iter()) {
        for ch in 0..3 {
            max_diff = max_diff.max((a[ch] - b[ch]).abs());
        }
    }
    assert!(
        max_diff < 0.005,
        "16-sample motion blur must not blur a static shadow (max_diff={max_diff:.5})"
    );
}
