#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

//! GPU pixel and export verification for SVG image layers:
//! - Crisp vector rasterization when a small intrinsic SVG (32x32) is scaled up 16x (512x512)
//! - End-to-end rendering through `EngineApi::render_frame` and `export_project`
//! - Dynamic upscaling in `FrameDrawer` when an SVG is preloaded at intrinsic size

use editor_core::project::RenderProject;
use editor_engine::api::EngineApi;
use editor_engine::export::{
    ExportAudioCodec, ExportCodec, ExportOptions, export_project_with_alpha_options,
};
use editor_gpu::device::Gpu;
use editor_types::AlphaMode;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "editor-engine-{prefix}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 32x32 SVG with a crisp 45-degree diagonal split: white upper-right, black lower-left.
/// If rasterized at 32x32 and bilinearly upscaled to 512x512, the diagonal edge blurs across
/// ~16 pixels; when rasterized at 512x512, the transition is <= 2 pixels wide.
const DIAGONAL_SVG_32: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32">
  <polygon points="0,0 32,0 32,32" fill="#ffffff"/>
</svg>"##;

#[test]
fn svg_scales_up_crisply_in_gpu_render_and_exports_cleanly() {
    let tmp = TempDir::new("svg-gpu");
    let svg_path = tmp.0.join("diag.svg");
    std::fs::write(&svg_path, DIAGONAL_SVG_32).expect("write svg");

    let proj_json = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "svg-proj",
        "name": "SVG Scale Test",
        "metadata": {
            "width": 512,
            "height": 512,
            "fps": 30,
            "backgroundColor": "#000000"
        },
        "media": {
            "svg0": svg_path.to_string_lossy()
        },
        "timeline": {
            "tracks": [
                { "id": "t0", "kind": "video", "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }
            ],
            "items": [
                {
                    "id": "img0",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 4,
                    "type": "image",
                    "mediaId": "svg0",
                    "sourceWidth": 32,
                    "sourceHeight": 32,
                    "transform": { "x": 0, "y": 0, "width": 512, "height": 512 }
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": [],
            "markers": []
        }
    })
    .to_string();

    let gpu = Gpu::new(false).expect("gpu");
    let mut files = HashMap::new();
    files.insert("svg0".to_owned(), svg_path.clone());

    let api = EngineApi::open(&proj_json, files.clone()).expect("open project");
    let (w, h, rgba) = api
        .render_frame_rgba(&gpu, 0, true)
        .expect("render SVG frame");
    assert_eq!((w, h), (512, 512));

    // Check row y = 256 across the diagonal x = 256:
    // 4 px left of the diagonal (x = 252) must be dark (< 10), and 4 px right (x = 260) must be bright (> 245).
    // A blurry 32x32 texture stretched 16x would be ~50% grey across [248..264].
    let luma = |x: u32, y: u32| -> u8 {
        let idx = ((y * 512 + x) * 4) as usize;
        rgba[idx]
    };
    let left_far = luma(252, 256);
    let right_far = luma(260, 256);
    assert!(
        left_far < 10 && right_far > 245,
        "expected crisp diagonal edge at 512x512 (left={left_far}, right={right_far}); SVG appears blurry"
    );

    // Count transition pixels (20..=235) along row y = 256: crisp 512px raster has <= 3 antialiased pixels.
    let mid_pixels = (0..512u32)
        .filter(|&x| {
            let v = luma(x, 256);
            (20..=235).contains(&v)
        })
        .count();
    assert!(
        mid_pixels <= 3,
        "expected <= 3 antialiased edge pixels along row 256, got {mid_pixels}"
    );

    // Verify export pipeline encodes the SVG project cleanly.
    let project = RenderProject::parse(&proj_json).expect("parse project");
    let out_mp4 = tmp.0.join("svg-out.mp4");
    let cancel = AtomicBool::new(false);
    let opts = ExportOptions {
        codec: ExportCodec::H264,
        audio_codec: ExportAudioCodec::None,
        ..ExportOptions::default()
    };
    let summary = export_project_with_alpha_options(
        &gpu,
        &project,
        files,
        0..2,
        &out_mp4,
        &opts,
        AlphaMode::None,
        &cancel,
        &mut |_| {},
    )
    .expect("export SVG project");
    assert_eq!(summary.frames, 2);
    assert!(std::fs::metadata(&out_mp4).expect("mp4 exists").len() > 0);
}
