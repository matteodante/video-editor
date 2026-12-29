#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::render_graph::Scene3dViewOptions;
use editor_gpu::compositing::{Compositor, Picture, rgba8_has_alpha};
use editor_gpu::device::Gpu;
use editor_gpu::working::WorkingFormat;
use std::collections::HashMap;
use support::{pixel, solid_picture};

/// 128x128 RGBA image:
/// - outer border (x < 24 || x >= 104 || y < 24 || y >= 104): opaque red [240, 20, 20, 255]
/// - left inner half (24 <= x < 64, 24 <= y < 104): fully transparent [0, 0, 0, 0]
/// - right inner half (64 <= x < 104, 24 <= y < 104): 50% translucent green [20, 240, 20, 128]
fn alpha_window_picture(gpu: &Gpu) -> Picture {
    let (w, h) = (128u32, 128u32);
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let c = if !(24..104).contains(&x) || !(24..104).contains(&y) {
                [240, 20, 20, 255]
            } else if x < 64 {
                [0, 0, 0, 0]
            } else {
                [20, 240, 20, 128]
            };
            pixels.extend_from_slice(&c);
        }
    }
    Picture::upload(&gpu.device, &gpu.queue, &pixels, (w, h))
}

fn render_frames(
    gpu: &Gpu,
    project: &Project,
    media: &HashMap<String, (Picture, (u32, u32))>,
    frames: &[i64],
) -> (Vec<Vec<u8>>, u64) {
    support::render_scene3d_frames_rgba8(
        gpu,
        project,
        media,
        None,
        frames,
        Scene3dViewOptions::default(),
        true,
    )
}

#[test]
fn picture_upload_caches_has_alpha_and_mip_chain_preserves_it() {
    assert!(!rgba8_has_alpha(&[255, 0, 0, 255, 0, 255, 0, 255]));
    assert!(rgba8_has_alpha(&[255, 0, 0, 255, 0, 255, 0, 254]));

    let gpu = Gpu::new(true).expect("GPU");
    let compositor = Compositor::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        WorkingFormat::Float16,
    );

    let opaque = solid_picture(&gpu, [200, 100, 50, 255], (16, 16));
    let translucent = alpha_window_picture(&gpu);
    assert_eq!(opaque.has_alpha(), Some(false));
    assert_eq!(translucent.has_alpha(), Some(true));

    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let opaque_mipped = compositor.build_mip_chain(&gpu.device, &mut enc, &opaque, (16, 16));
    let trans_mipped = compositor.build_mip_chain(&gpu.device, &mut enc, &translucent, (128, 128));
    gpu.queue.submit([enc.finish()]);

    assert_eq!(opaque_mipped.has_alpha(), Some(false));
    assert_eq!(trans_mipped.has_alpha(), Some(true));
}

#[test]
fn transparent_3d_image_fast_path_blends_and_never_occludes_layer_behind() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (256u32, 144u32);
    let mut media = HashMap::new();
    media.insert("win".into(), (alpha_window_picture(&gpu), (128, 128)));
    media.insert(
        "back_blue".into(),
        (solid_picture(&gpu, [20, 40, 240, 255], (64, 64)), (64, 64)),
    );

    for lit in [false, true] {
        let lights_json = if lit {
            r#"[{"id":"amb","name":"Ambient","trackId":"t0","from":0,"durationInFrames":30,"kind":"ambient","color":[1,1,1],"intensity":1.2,"castsShadows":false}]"#
        } else {
            "[]"
        };
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": {w}, "height": {h}, "fps": 30, "backgroundColor": "#000000"}},
                "timeline": {{
                    "tracks": [
                        {{"id": "t1", "name": "Back", "kind": "video", "order": 0, "visible": true}},
                        {{"id": "t0", "name": "FrontAlpha", "kind": "video", "order": 1, "visible": true}}
                    ],
                    "items": [
                        {{
                            "id": "front", "type": "image", "mediaId": "win", "trackId": "t0",
                            "from": 0, "durationInFrames": 30,
                            "transform": {{"x": 0, "y": 0, "width": 128, "height": 128, "rotation": 0, "opacity": 1}},
                            "transform3d": {{"is3d": true, "position": [0, 0, -20]}}
                        }},
                        {{
                            "id": "back", "type": "image", "mediaId": "back_blue", "trackId": "t1",
                            "from": 0, "durationInFrames": 30,
                            "transform": {{"x": 0, "y": 0, "width": 200, "height": 140, "rotation": 0, "opacity": 1}},
                            "transform3d": {{"is3d": true, "position": [0, 0, 40]}}
                        }}
                    ],
                    "lights": {lights_json},
                    "transitions": [],
                    "keyframes": []
                }}
            }}"##
        );
        let project = Project::parse(&json).expect("parse alpha 3D project");
        let (frames, live) = render_frames(&gpu, &project, &media, &[0]);
        assert_eq!(live, 0, "zero pool leaks");
        let rgba = &frames[0];

        let border_px = pixel(rgba, w, w / 2 - 52, h / 2);
        let hole_px = pixel(rgba, w, w / 2 - 20, h / 2);
        let semi_px = pixel(rgba, w, w / 2 + 20, h / 2);

        assert!(
            border_px[0] > 160 && border_px[2] < 50,
            "lit={lit}: opaque red border expected, got {border_px:?}"
        );
        assert!(
            hole_px[2] > 160 && hole_px[0] < 50,
            "lit={lit}: transparent window must reveal blue layer behind, got {hole_px:?}"
        );
        assert!(
            semi_px[1] > 80 && semi_px[2] > 80,
            "lit={lit}: 50% green over blue must blend (both G and B > 80), got {semi_px:?}"
        );
    }
}

#[test]
fn slow_path_3d_rounded_image_and_nested_comp_with_alpha_reveal_layer_behind() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (256u32, 144u32);
    let mut media = HashMap::new();
    media.insert(
        "red_opaque".into(),
        (
            solid_picture(&gpu, [240, 20, 20, 255], (128, 128)),
            (128, 128),
        ),
    );
    media.insert(
        "back_blue".into(),
        (solid_picture(&gpu, [20, 40, 240, 255], (64, 64)), (64, 64)),
    );

    // Rounded-corner 3D opaque image in front of a blue 3D plane: the rounded corner cut-out
    // must reveal the blue plane behind (and anti-aliased edge must blend rather than occlude).
    let rounded_json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": {w}, "height": {h}, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [
                    {{"id": "t1", "name": "Back", "kind": "video", "order": 0, "visible": true}},
                    {{"id": "t0", "name": "FrontRounded", "kind": "video", "order": 1, "visible": true}}
                ],
                "items": [
                    {{
                        "id": "front", "type": "image", "mediaId": "red_opaque", "trackId": "t0",
                        "from": 0, "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 120, "height": 120, "rotation": 0, "opacity": 1, "cornerRadius": 55}},
                        "transform3d": {{"is3d": true, "position": [0, 0, -20]}}
                    }},
                    {{
                        "id": "back", "type": "image", "mediaId": "back_blue", "trackId": "t1",
                        "from": 0, "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 200, "height": 140, "rotation": 0, "opacity": 1}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 40]}}
                    }}
                ],
                "transitions": [],
                "keyframes": []
            }}
        }}"##
    );
    let project = Project::parse(&rounded_json).expect("parse rounded 3D");
    let (frames, live) = render_frames(&gpu, &project, &media, &[0]);
    assert_eq!(live, 0);
    let center = pixel(&frames[0], w, w / 2, h / 2);
    let corner = pixel(&frames[0], w, w / 2 - 56, h / 2 - 56);
    assert!(
        center[0] > 200 && corner[2] > 200 && corner[0] < 40,
        "rounded 3D image center must be red and cut-out corner must show blue behind: center={center:?}, corner={corner:?}"
    );

    // 3D nested composition holding a 50% translucent green inner shape over a blue 3D plane.
    let comp_json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": {w}, "height": {h}, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [
                    {{"id": "t1", "name": "Back", "kind": "video", "order": 0, "visible": true}},
                    {{"id": "t0", "name": "FrontComp", "kind": "video", "order": 1, "visible": true}}
                ],
                "items": [
                    {{
                        "id": "front_comp", "type": "composition", "compositionId": "glass",
                        "compositionWidth": 120, "compositionHeight": 120,
                        "sourceStart": 0, "sourceDuration": 30, "sourceFps": 30,
                        "trackId": "t0", "from": 0, "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 120, "height": 120, "rotation": 0, "opacity": 1}},
                        "transform3d": {{"is3d": true, "position": [0, 0, -20]}}
                    }},
                    {{
                        "id": "back", "type": "image", "mediaId": "back_blue", "trackId": "t1",
                        "from": 0, "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 200, "height": 140, "rotation": 0, "opacity": 1}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 40]}}
                    }}
                ],
                "compositions": [{{
                    "id": "glass", "name": "glass", "fps": 30, "width": 120, "height": 120, "durationInFrames": 30,
                    "tracks": [{{"id": "c0", "name": "c0", "kind": "video", "order": 0, "visible": true}}],
                    "items": [{{
                        "id": "inner", "type": "shape", "trackId": "c0", "from": 0, "durationInFrames": 30,
                        "shapeType": "rectangle", "fillColor": "#14f014",
                        "transform": {{"x": 0, "y": 0, "width": 120, "height": 120, "rotation": 0, "opacity": 0.5}}
                    }}],
                    "transitions": [], "keyframes": []
                }}],
                "transitions": [],
                "keyframes": []
            }}
        }}"##
    );
    let project_comp = Project::parse(&comp_json).expect("parse comp alpha 3D");
    let (frames_comp, live_comp) = render_frames(&gpu, &project_comp, &media, &[0]);
    assert_eq!(live_comp, 0);
    let mid = pixel(&frames_comp[0], w, w / 2, h / 2);
    assert!(
        mid[1] > 80 && mid[2] > 80,
        "3D nested comp with translucent inner shape must blend over blue plane behind: got {mid:?}"
    );
}

#[test]
fn opaque_3d_image_still_writes_depth_and_intersects_cleanly() {
    let gpu = Gpu::new(true).expect("GPU");
    let (w, h) = (256u32, 144u32);
    let mut media = HashMap::new();
    media.insert(
        "red".into(),
        (solid_picture(&gpu, [240, 20, 20, 255], (64, 64)), (64, 64)),
    );
    media.insert(
        "blue".into(),
        (solid_picture(&gpu, [20, 40, 240, 255], (64, 64)), (64, 64)),
    );

    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "metadata": {{"width": {w}, "height": {h}, "fps": 30, "backgroundColor": "#000000"}},
            "timeline": {{
                "tracks": [
                    {{"id": "t1", "name": "V2", "kind": "video", "order": 0, "visible": true}},
                    {{"id": "t0", "name": "V1", "kind": "video", "order": 1, "visible": true}}
                ],
                "items": [
                    {{
                        "id": "red_plane", "type": "image", "mediaId": "red", "trackId": "t0",
                        "from": 0, "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 180, "height": 100, "rotation": 0, "opacity": 1}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 0], "rotation": [0, 35, 0]}}
                    }},
                    {{
                        "id": "blue_plane", "type": "image", "mediaId": "blue", "trackId": "t1",
                        "from": 0, "durationInFrames": 30,
                        "transform": {{"x": 0, "y": 0, "width": 180, "height": 100, "rotation": 0, "opacity": 1}},
                        "transform3d": {{"is3d": true, "position": [0, 0, 0], "rotation": [0, -35, 0]}}
                    }}
                ],
                "transitions": [],
                "keyframes": []
            }}
        }}"##
    );
    let project = Project::parse(&json).expect("parse opaque intersection");
    let (frames, live) = render_frames(&gpu, &project, &media, &[0]);
    assert_eq!(live, 0);
    let left_px = pixel(&frames[0], w, w / 2 - 20, h / 2);
    let right_px = pixel(&frames[0], w, w / 2 + 20, h / 2);
    assert!(
        left_px[2] > 200 && left_px[0] < 40 && right_px[0] > 200 && right_px[2] < 40,
        "opaque intersecting 3D planes broke depth intersection: left={left_px:?}, right={right_px:?}"
    );
}
