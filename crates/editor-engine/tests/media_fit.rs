#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

//! GPU pixel tests for `fit` (`contain`, `cover`, `stretch`) on 2D and 3D image/video layers.

use editor_engine::api::EngineApi;
use editor_gpu::device::Gpu;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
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

/// Writes a 160x40 (4:1) PNG with three vertical bands:
/// left 40 px = pure red, middle 80 px = pure green, right 40 px = pure blue.
fn write_striped_wide_png(path: &Path) {
    let (w, h) = (160u32, 40u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for _y in 0..h {
        for x in 0..w {
            let px = if x < 40 {
                [255, 0, 0, 255]
            } else if x < 120 {
                [0, 255, 0, 255]
            } else {
                [0, 0, 255, 255]
            };
            rgba.extend_from_slice(&px);
        }
    }
    editor_media::picture::write_rgba8_png(path, w, h, &rgba).expect("write striped png");
}

fn image_project_json(media_path: &Path, fit: Option<&str>, is_3d: bool) -> String {
    let mut item = serde_json::json!({
        "id": "img0",
        "trackId": "t0",
        "from": 0,
        "durationInFrames": 30,
        "type": "image",
        "mediaId": "m0",
        "sourceWidth": 160,
        "sourceHeight": 40,
        "transform": { "x": 0, "y": 0, "width": 80, "height": 80 }
    });
    if let Some(f) = fit {
        item["fit"] = serde_json::Value::String(f.to_owned());
    }
    if is_3d {
        item["transform3d"] = serde_json::json!({
            "is3d": true,
            "position": [0.0, 0.0, 0.0],
            "scale": [100.0, 100.0, 100.0],
            "anchor": [0.0, 0.0, 0.0],
            "rotation": [0.0, 0.0, 0.0],
            "orientation": [0.0, 0.0, 0.0]
        });
    }
    serde_json::json!({
        "schemaVersion": "2.1",
        "id": "fit-proj",
        "name": "Fit Test",
        "metadata": {
            "width": 160,
            "height": 160,
            "fps": 30,
            "backgroundColor": "#000000"
        },
        "media": {
            "m0": media_path.to_string_lossy()
        },
        "timeline": {
            "tracks": [
                { "id": "t0", "kind": "video", "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }
            ],
            "items": [item],
            "transitions": [],
            "keyframes": [],
            "compositions": [],
            "markers": []
        }
    })
    .to_string()
}

fn px_at(rgba: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

fn is_black(p: [u8; 4]) -> bool {
    p[0] < 10 && p[1] < 10 && p[2] < 10
}
fn is_red(p: [u8; 4]) -> bool {
    p[0] > 230 && p[1] < 20 && p[2] < 20
}
fn is_green(p: [u8; 4]) -> bool {
    p[0] < 20 && p[1] > 230 && p[2] < 20
}
fn is_blue(p: [u8; 4]) -> bool {
    p[0] < 20 && p[1] < 20 && p[2] > 230
}

#[test]
fn media_fit_contain_cover_stretch_render_correctly_in_2d_and_3d() {
    let tmp = TempDir::new("media-fit");
    let png = tmp.0.join("wide.png");
    write_striped_wide_png(&png);
    let gpu = Gpu::new(false).expect("gpu");
    let mut files = HashMap::new();
    files.insert("m0".to_owned(), png.clone());

    let render = |fit: Option<&str>, is_3d: bool| -> Vec<u8> {
        let json = image_project_json(&png, fit, is_3d);
        let api = EngineApi::open(&json, files.clone()).expect("open project");
        let (w, h, rgba) = api.render_frame_rgba(&gpu, 0, true).expect("render frame");
        assert_eq!((w, h), (160, 160));
        rgba
    };

    // 2D omitted == 2D contain (bit-identical default).
    let d2_default = render(None, false);
    let d2_contain = render(Some("contain"), false);
    assert_eq!(d2_default, d2_contain, "2D default must match fit=contain");
    assert!(
        is_black(px_at(&d2_contain, 160, 80, 48)),
        "2D contain top letterbox should be black, got {:?}",
        px_at(&d2_contain, 160, 80, 48)
    );
    assert!(is_red(px_at(&d2_contain, 160, 46, 80)));
    assert!(is_green(px_at(&d2_contain, 160, 80, 80)));
    assert!(is_blue(px_at(&d2_contain, 160, 114, 80)));

    // 2D cover: fills 80x80 box with middle green band, crops red/blue ends, clips outside box.
    let d2_cover = render(Some("cover"), false);
    assert!(
        is_green(px_at(&d2_cover, 160, 80, 48)),
        "2D cover top of box must be filled green, got {:?}",
        px_at(&d2_cover, 160, 80, 48)
    );
    assert!(
        is_green(px_at(&d2_cover, 160, 46, 80)),
        "2D cover left inside box must show cropped green center, got {:?}",
        px_at(&d2_cover, 160, 46, 80)
    );
    assert!(
        is_green(px_at(&d2_cover, 160, 114, 80)),
        "2D cover right inside box must show cropped green center, got {:?}",
        px_at(&d2_cover, 160, 114, 80)
    );
    assert!(
        is_black(px_at(&d2_cover, 160, 20, 80)) && is_black(px_at(&d2_cover, 160, 140, 80)),
        "2D cover must clip overflow outside the 80x80 box"
    );

    // 2D stretch: fills full 80x80 height with red | green | blue stretched across the width.
    let d2_stretch = render(Some("stretch"), false);
    assert!(
        is_red(px_at(&d2_stretch, 160, 48, 48)),
        "2D stretch top-left must be red, got {:?}",
        px_at(&d2_stretch, 160, 48, 48)
    );
    assert!(
        is_green(px_at(&d2_stretch, 160, 80, 48)),
        "2D stretch top-center must be green, got {:?}",
        px_at(&d2_stretch, 160, 80, 48)
    );
    assert!(
        is_blue(px_at(&d2_stretch, 160, 112, 48)),
        "2D stretch top-right must be blue, got {:?}",
        px_at(&d2_stretch, 160, 112, 48)
    );

    // 3D omitted on a plain image keeps filling its box (legacy stretch fast-path as on main).
    let d3_default = render(None, true);
    let d3_stretch = render(Some("stretch"), true);
    assert!(
        is_red(px_at(&d3_default, 160, 48, 48))
            && is_green(px_at(&d3_default, 160, 80, 48))
            && is_blue(px_at(&d3_default, 160, 112, 48)),
        "3D image without fit must keep filling its box (legacy behaviour)"
    );
    assert_eq!(
        d3_default, d3_stretch,
        "plain 3D image without fit must match stretch"
    );

    // 3D contain, cover, stretch on the 80x80 3D quad.
    let d3_contain = render(Some("contain"), true);
    assert!(
        is_black(px_at(&d3_contain, 160, 80, 48)),
        "3D contain top of quad must be letterboxed black, got {:?}",
        px_at(&d3_contain, 160, 80, 48)
    );
    assert!(is_green(px_at(&d3_contain, 160, 80, 80)));

    let d3_cover = render(Some("cover"), true);
    assert!(
        is_green(px_at(&d3_cover, 160, 80, 48)),
        "3D cover top of quad must be green, got {:?}",
        px_at(&d3_cover, 160, 80, 48)
    );
    assert!(
        is_green(px_at(&d3_cover, 160, 48, 80)) && is_green(px_at(&d3_cover, 160, 112, 80)),
        "3D cover left/right of quad must show cropped green center"
    );
    assert!(is_black(px_at(&d3_cover, 160, 16, 80)));

    assert!(
        is_red(px_at(&d3_stretch, 160, 48, 48))
            && is_green(px_at(&d3_stretch, 160, 80, 48))
            && is_blue(px_at(&d3_stretch, 160, 112, 48)),
        "3D stretch must fill quad height with red | green | blue"
    );
}

#[test]
fn media_fit_works_on_video_layers_and_via_set_fit_command() {
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let gpu = Gpu::new(false).expect("gpu");
    let mut files = HashMap::new();
    files.insert("v0".to_owned(), clip.clone());

    let proj_json = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "fit-vid",
        "name": "Fit Video Test",
        "metadata": {
            "width": 160,
            "height": 160,
            "fps": 30,
            "backgroundColor": "#000000"
        },
        "media": {
            "v0": clip.to_string_lossy()
        },
        "timeline": {
            "tracks": [
                { "id": "t0", "kind": "video", "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }
            ],
            "items": [
                {
                    "id": "vid0",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 10,
                    "type": "video",
                    "mediaId": "v0",
                    "sourceWidth": 256,
                    "sourceHeight": 144,
                    "sourceFps": 30,
                    "sourceStart": 0,
                    "sourceDuration": 30,
                    "speed": 1,
                    "transform": { "x": 0, "y": 0, "width": 80, "height": 120 }
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": [],
            "markers": []
        }
    })
    .to_string();

    let mut api = EngineApi::open(&proj_json, files).expect("open video project");
    // Default (contain): 16:9 video in 80x120 box renders 80x45 centered -> y=26 is letterbox black.
    let (_, _, contain_rgba) = api
        .render_frame_rgba(&gpu, 0, true)
        .expect("render default");
    assert!(
        is_black(px_at(&contain_rgba, 160, 80, 26)),
        "default video in tall box must be letterboxed black at y=26, got {:?}",
        px_at(&contain_rgba, 160, 80, 26)
    );

    // Apply typed `setFit` command to switch video layer to `cover`.
    let cmd: editor_core::commands::Command = serde_json::from_value(
        editor_core::commands::normalize_command_json(serde_json::json!({
            "op": "setFit",
            "itemId": "vid0",
            "fit": "cover"
        })),
    )
    .expect("parse setFit command");
    api.apply(cmd, Some(1)).expect("setFit cover on video");
    let (_, _, cover_rgba) = api.render_frame_rgba(&gpu, 0, true).expect("render cover");
    assert!(
        !is_black(px_at(&cover_rgba, 160, 80, 26)),
        "video with fit=cover must fill top of 80x120 box (no black letterbox at y=26)"
    );
    // Overflow outside the 80x120 box (x=10, y=80) stays black.
    assert!(is_black(px_at(&cover_rgba, 160, 10, 80)));

    // Undo restores default letterboxed contain.
    api.undo(None).expect("undo setFit");
    let (_, _, undone_rgba) = api.render_frame_rgba(&gpu, 0, true).expect("render undone");
    assert_eq!(undone_rgba, contain_rgba);
}
