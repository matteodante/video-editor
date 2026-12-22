#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Regression tests for Finding 2: sky images (`scene3d.sky.mediaId`) must be
//! preloaded by every single-frame render path (`EngineApi::render_frame_rgba`,
//! CLI `editor render`, bridge `render_project_frame`, SVG targets), for both
//! root timelines and active nested compositions.

use editor_core::project::SCHEMA_VERSION;
use editor_engine::api::EngineApi;
use editor_engine::export::{ExportAudioCodec, ExportCodec, ExportOptions};
use editor_gpu::device::Gpu;
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;

fn write_solid_png(path: &Path, w: u32, h: u32, rgba: [u8; 4]) {
    let f = std::fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    let px: Vec<u8> = (0..(w * h)).flat_map(|_| rgba).collect();
    writer.write_image_data(&px).unwrap();
}

#[test]
fn engine_api_render_frame_rgba_preloads_root_sky_image_matching_export() {
    let dir = std::env::temp_dir().join(format!("editor-sky-preload-root-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sky_path = dir.join("blue_sky.png");
    write_solid_png(&sky_path, 64, 32, [20, 100, 250, 255]);

    let proj_json = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "sky-preload-root",
        "name": "sky-preload-root",
        "metadata": { "width": 160, "height": 90, "fps": 30 },
        "media": { "pano": sky_path.to_string_lossy() },
        "timeline": {
            "tracks": [{
                "id": "t0", "name": "V1", "kind": "video", "order": 0,
                "visible": true, "muted": false, "solo": false, "volume": 0, "items": []
            }],
            "items": [{
                "id": "card", "type": "shape", "trackId": "t0",
                "from": 0, "durationInFrames": 5,
                "shapeType": "rectangle", "fillColor": "#ffffff",
                "transform": { "x": 0, "y": 0, "width": 20, "height": 20 },
                "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] }
            }],
            "scene3d": {
                "sky": {
                    "kind": "image",
                    "mediaId": "pano",
                    "color": [0.9, 0.05, 0.05],
                    "intensity": 1.0
                }
            },
            "transitions": [], "keyframes": [], "compositions": []
        }
    })
    .to_string();

    let gpu = Gpu::new(false).unwrap();
    let files: HashMap<String, std::path::PathBuf> = [("pano".into(), sky_path)].into();
    let api = EngineApi::open(&proj_json, files.clone()).unwrap();
    let (w, h, rgba) = api.render_frame_rgba(&gpu, 0, true).unwrap();
    assert_eq!((w, h), (160, 90));

    let idx = (5 * w as usize + 5) * 4;
    let corner = [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]];
    assert!(
        corner[2] > 220 && corner[0] < 40,
        "EngineApi::render_frame_rgba must render blue sky panorama, got {corner:?} (red fallback means sky.mediaId was not preloaded)"
    );

    // Also verify parity with export.
    let exp_dir = dir.join("exp");
    std::fs::create_dir_all(&exp_dir).unwrap();
    let opts = ExportOptions {
        codec: ExportCodec::PngSequence8,
        audio_codec: ExportAudioCodec::None,
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    api.export(&gpu, 0..1, &exp_dir, &opts, &cancel, |_| {})
        .unwrap();
    let png_path = std::fs::read_dir(&exp_dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().and_then(|s| s.to_str()) == Some("png"))
        .expect("exported png");
    let (exp_rgba, exp_dim) = editor_media::picture::read_picture(&png_path).unwrap();
    assert_eq!(exp_dim, (w, h));
    let max_diff = rgba
        .iter()
        .zip(exp_rgba.iter())
        .map(|(&a, &b)| a.abs_diff(b))
        .max()
        .unwrap_or(0);
    assert!(
        max_diff <= 1,
        "render_frame_rgba must match export for sky image (max_diff={max_diff})"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn engine_api_render_frame_rgba_preloads_nested_comp_sky_image() {
    let dir =
        std::env::temp_dir().join(format!("editor-sky-preload-nested-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sky_path = dir.join("green_sky.png");
    write_solid_png(&sky_path, 64, 32, [20, 220, 60, 255]);

    let proj_json = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "sky-preload-nested",
        "name": "sky-preload-nested",
        "metadata": { "width": 160, "height": 90, "fps": 30 },
        "media": { "nested_pano": sky_path.to_string_lossy() },
        "timeline": {
            "tracks": [{
                "id": "t0", "name": "V1", "kind": "video", "order": 0,
                "visible": true, "muted": false, "solo": false, "volume": 0, "items": []
            }],
            "items": [{
                "id": "comp_layer", "type": "composition", "trackId": "t0",
                "compositionId": "sub", "compositionWidth": 160, "compositionHeight": 90,
                "from": 0, "durationInFrames": 5,
                "transform": { "x": 0, "y": 0, "width": 160, "height": 90 }
            }],
            "transitions": [], "keyframes": [],
            "compositions": [{
                "id": "sub", "name": "Sub", "fps": 30, "width": 160, "height": 90,
                "durationInFrames": 5,
                "tracks": [{
                    "id": "st0", "name": "S1", "kind": "video", "order": 0,
                    "visible": true, "muted": false, "solo": false, "volume": 0, "items": []
                }],
                "items": [{
                    "id": "inner_card", "type": "shape", "trackId": "st0",
                    "from": 0, "durationInFrames": 5,
                    "shapeType": "rectangle", "fillColor": "#ffffff",
                    "transform": { "x": 0, "y": 0, "width": 20, "height": 20 },
                    "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] }
                }],
                "scene3d": {
                    "sky": {
                        "kind": "image",
                        "mediaId": "nested_pano",
                        "color": [0.9, 0.05, 0.05],
                        "intensity": 1.0
                    }
                },
                "transitions": [], "keyframes": []
            }]
        }
    })
    .to_string();

    let gpu = Gpu::new(false).unwrap();
    let files: HashMap<String, std::path::PathBuf> = [("nested_pano".into(), sky_path)].into();
    let api = EngineApi::open(&proj_json, files).unwrap();
    let (w, _h, rgba) = api.render_frame_rgba(&gpu, 0, true).unwrap();

    let idx = (5 * w as usize + 5) * 4;
    let corner = [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]];
    assert!(
        corner[1] > 190 && corner[0] < 40,
        "nested composition sky image must render green panorama, got {corner:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
