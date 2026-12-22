#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};
use std::process::Command;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4"
);

/// Runs `editor render` on `frame` and returns its error, or `None` when it wrote the PNG.
fn render(case: &str, timeline: Value, frame: i64) -> Option<String> {
    let dir = std::env::temp_dir().join(format!("editor-render-{case}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let project_file = dir.join("project.json");
    let png = dir.join("frame.png");
    let project = json!({
        "schemaVersion": "2.1", "id": "render-frame", "name": "Render Frame",
        "metadata": { "width": 256, "height": 144, "fps": 30 },
        "media": { "m0": FIXTURE },
        "timeline": timeline
    });
    std::fs::write(&project_file, project.to_string()).expect("write project");
    let output = Command::new(env!("CARGO_BIN_EXE_editor"))
        .arg("render")
        .arg(&project_file)
        .args(["--frame", &frame.to_string(), "--out"])
        .arg(&png)
        .output()
        .expect("run editor");
    let wrote_png = png.exists();
    let _ = std::fs::remove_dir_all(&dir);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.success(), wrote_png, "{stderr}");
    (!wrote_png).then_some(stderr)
}

fn with(mut base: Value, fields: Value) -> Value {
    base.as_object_mut()
        .expect("base object")
        .extend(fields.as_object().expect("fields object").clone());
    base
}

fn clip(id: &str, from: i64, frames: i64, fields: Value) -> Value {
    with(
        json!({
            "id": id, "trackId": "t0", "type": "video", "mediaId": "m0",
            "from": from, "durationInFrames": frames,
            "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30,
            "sourceStart": 0, "sourceDuration": 90, "speed": 1
        }),
        fields,
    )
}

fn timeline(items: Value, fields: Value) -> Value {
    with(
        json!({
            "tracks": [{
                "id": "t0", "kind": "video", "visible": true, "solo": false,
                "muted": false, "order": 0, "items": []
            }],
            "items": items, "transitions": [], "keyframes": []
        }),
        fields,
    )
}

fn stabilized() -> Value {
    json!({ "stabilization": { "enabled": true, "method": "Default" } })
}

#[test]
fn render_refuses_a_stabilized_clip_it_cannot_stabilize() {
    let items = json!([clip("shaky", 0, 30, stabilized())]);
    let error = render("stabilized", timeline(items, json!({})), 6).expect("refused");
    assert!(
        error.contains("shaky") && error.contains("stabilization"),
        "{error}"
    );
}

#[test]
fn render_refuses_a_clip_in_a_color_space_it_does_not_know() {
    let items = json!([clip("flat", 0, 30, json!({ "inputColor": "host-log" }))]);
    let error = render("unknown-color", timeline(items, json!({})), 6).expect("refused");
    assert!(
        error.contains("flat") && error.contains("host-log"),
        "{error}"
    );
}

#[test]
fn render_refuses_a_stabilized_clip_a_transition_already_shows() {
    let items = json!([
        clip("steady", 0, 30, json!({})),
        clip("shaky", 30, 30, stabilized())
    ]);
    let transitions = json!({ "transitions": [{
        "id": "x", "type": "crossfade", "presentation": "fade", "timing": "linear",
        "leftClipId": "steady", "rightClipId": "shaky", "trackId": "t0",
        "durationInFrames": 10, "alignment": 0.5
    }] });
    let error = render("transition", timeline(items, transitions), 27).expect("refused");
    assert!(error.contains("shaky"), "{error}");
}

#[test]
fn render_writes_a_frame_whose_nested_stabilized_clip_is_not_on_screen() {
    let nested = timeline(
        json!([
            clip("steady", 0, 13, json!({})),
            clip("shaky", 13, 30, stabilized())
        ]),
        json!({
            "id": "nested", "name": "Nested", "fps": 30, "width": 256, "height": 144,
            "durationInFrames": 43
        }),
    );
    let items = json!([{
        "id": "compound", "trackId": "t0", "type": "composition", "compositionId": "nested",
        "compositionWidth": 256, "compositionHeight": 144,
        "from": 0, "durationInFrames": 20, "speed": 2
    }]);
    let outer = timeline(items, json!({ "compositions": [nested] }));
    assert_eq!(render("nested", outer, 6), None);
}

/// A clip whose source frames 10 to 19 play from the cleaned piece at `path`.
fn cleaned(path: &str, fields: Value) -> Value {
    let pieces = json!({ "shadowRemoval": {
        "pieces": [{ "jobId": "job-1", "startFrame": 10, "frames": 10, "path": path }],
        "ranges": [{ "jobId": "job-1", "startFrame": 10, "endFrame": 20 }]
    } });
    timeline(
        json!([clip("patched", 0, 30, with(pieces, fields))]),
        json!({}),
    )
}

#[test]
fn render_refuses_a_clip_whose_cleaned_piece_is_missing() {
    let missing = "shadow/gone.mp4";
    let blurred = json!({ "motionBlur": { "shutterDegrees": 180 } });
    for (case, fields) in [("piece", json!({})), ("piece-blurred", blurred)] {
        let error = render(case, cleaned(missing, fields), 12).expect("refused");
        assert!(
            error.contains("patched") && error.contains(missing),
            "{case}: {error}"
        );
    }
}

#[test]
fn render_writes_a_frame_that_needs_no_missing_piece() {
    let outside = cleaned("shadow/gone.mp4", json!({}));
    assert_eq!(render("piece-outside", outside, 6), None);
    let found = cleaned("testsrc2-256x144-30fps.mp4", json!({}));
    assert_eq!(render("piece-found", found, 12), None);
}

#[test]
fn render_with_cache_dir_refuses_after_a_cleaned_piece_is_deleted() {
    let dir = std::env::temp_dir().join(format!("editor-render-cache-del-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let shadow_dir = dir.join("shadow");
    let cache_dir = dir.join("cache");
    std::fs::create_dir_all(&shadow_dir).expect("mkdir shadow");
    std::fs::create_dir_all(&cache_dir).expect("mkdir cache");
    let media_copy = dir.join("source.mp4");
    let piece_copy = shadow_dir.join("clean.mp4");
    std::fs::copy(FIXTURE, &media_copy).expect("copy source");
    std::fs::copy(FIXTURE, &piece_copy).expect("copy piece");

    let fx = json!({
        "effects": [{
            "id": "fx1", "enabled": true,
            "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-contrast", "params": { "amount": 1.1 } }
        }]
    });
    let project_file = dir.join("project.json");
    let project = json!({
        "schemaVersion": "2.1", "id": "render-cache-del", "name": "Render Cache Del",
        "metadata": { "width": 256, "height": 144, "fps": 30 },
        "media": { "m0": media_copy },
        "timeline": cleaned("shadow/clean.mp4", fx)
    });
    std::fs::write(&project_file, project.to_string()).expect("write project");

    let run = |png: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_editor"))
            .arg("render")
            .arg(&project_file)
            .args(["--frame", "12", "--out"])
            .arg(png)
            .arg("--cache-dir")
            .arg(&cache_dir)
            .output()
            .expect("run editor")
    };

    let png1 = dir.join("frame1.png");
    let out1 = run(&png1);
    assert!(
        out1.status.success() && png1.exists(),
        "{}",
        String::from_utf8_lossy(&out1.stderr)
    );

    std::fs::remove_file(&piece_copy).expect("delete piece");

    let png2 = dir.join("frame2.png");
    let out2 = run(&png2);
    let stderr2 = String::from_utf8_lossy(&out2.stderr);
    assert!(
        !out2.status.success() && !png2.exists(),
        "deleted cleaned piece must not hit stale cache: {stderr2}"
    );
    assert!(
        stderr2.contains("patched") && stderr2.contains("shadow/clean.mp4"),
        "{stderr2}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn frame_reads_a_stream_the_hardware_refuses_after_a_jump() {
    let open_gops = FIXTURE.replace("30fps.mp4", "30fps-bframes.mp4");
    let png = std::env::temp_dir().join(format!("editor-open-gops-{}.png", std::process::id()));
    let output = Command::new(env!("CARGO_BIN_EXE_editor"))
        .args(["frame", &open_gops, "--at", "1", "--out"])
        .arg(&png)
        .output()
        .expect("run editor");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    std::fs::remove_file(&png).expect("the picture was written");
    assert!(stderr.contains("1.000000 s"), "{stderr}");
}

#[test]
fn render_preloads_sky_image_without_image_layer() {
    let dir = std::env::temp_dir().join(format!("editor-render-sky-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let sky_path = dir.join("sky_blue.png");
    let rgba_sky: Vec<u8> = (0..(64 * 32)).flat_map(|_| [20u8, 100, 250, 255]).collect();
    editor_media::picture::write_rgba8_png(&sky_path, 64, 32, &rgba_sky).expect("write sky png");

    let project_file = dir.join("project.json");
    let out_png = dir.join("out.png");
    let project = json!({
        "schemaVersion": "2.1", "id": "render-sky", "name": "Render Sky",
        "metadata": { "width": 160, "height": 90, "fps": 30 },
        "media": { "pano": sky_path },
        "timeline": {
            "tracks": [{
                "id": "t0", "kind": "video", "visible": true, "solo": false,
                "muted": false, "order": 0, "items": []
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
    });
    std::fs::write(&project_file, project.to_string()).expect("write project");
    let output = Command::new(env!("CARGO_BIN_EXE_editor"))
        .arg("render")
        .arg(&project_file)
        .args(["--frame", "0", "--export", "--out"])
        .arg(&out_png)
        .output()
        .expect("run editor render");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let (pixels, (w, h)) = editor_media::picture::read_picture(&out_png).expect("read out png");
    assert_eq!((w, h), (160, 90));
    let idx = (5 * w as usize + 5) * 4;
    let corner = [
        pixels[idx],
        pixels[idx + 1],
        pixels[idx + 2],
        pixels[idx + 3],
    ];
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        corner[2] > 220 && corner[0] < 40,
        "editor render must preload sky.mediaId and render blue panorama, got {corner:?}"
    );
}
