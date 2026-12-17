#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::process::{Command, Output};

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4"
);

struct Rendered {
    output: Output,
    dir: PathBuf,
}

impl Rendered {
    fn wrote_png(&self) -> bool {
        self.dir.join("frame.png").exists()
    }

    fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.output.stderr).into_owned()
    }
}

impl Drop for Rendered {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn render_clip_with(case: &str, clip_fields: serde_json::Value) -> Rendered {
    let dir = std::env::temp_dir().join(format!("editor-render-{case}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let mut clip = serde_json::json!({
        "id": "clip-a", "trackId": "t0", "type": "video", "mediaId": "m0",
        "from": 0, "durationInFrames": 30,
        "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30,
        "sourceStart": 0, "sourceDuration": 90, "speed": 1
    });
    clip.as_object_mut()
        .expect("clip object")
        .extend(clip_fields.as_object().expect("clip fields").clone());
    let project = serde_json::json!({
        "schemaVersion": "2.1", "id": "render-frame", "name": "Render Frame",
        "metadata": { "width": 256, "height": 144, "fps": 30 },
        "media": { "m0": FIXTURE },
        "timeline": {
            "tracks": [{
                "id": "t0", "kind": "video", "visible": true, "solo": false,
                "muted": false, "order": 0, "items": []
            }],
            "items": [clip], "transitions": [], "keyframes": []
        }
    });
    let project_file = dir.join("project.json");
    std::fs::write(&project_file, project.to_string()).expect("write project");
    let output = Command::new(env!("CARGO_BIN_EXE_editor"))
        .arg("render")
        .arg(&project_file)
        .args(["--frame", "6", "--out"])
        .arg(dir.join("frame.png"))
        .output()
        .expect("run editor");
    Rendered { output, dir }
}

#[test]
fn render_writes_the_frame_of_a_clip_the_cli_can_draw() {
    let rendered = render_clip_with("plain", serde_json::json!({}));
    assert!(rendered.output.status.success(), "{}", rendered.stderr());
    assert!(rendered.wrote_png());
}

#[test]
fn render_refuses_a_stabilized_clip_it_cannot_stabilize() {
    let rendered = render_clip_with(
        "stabilized",
        serde_json::json!({ "stabilization": { "enabled": true, "method": "Default" } }),
    );
    assert!(!rendered.output.status.success());
    assert!(!rendered.wrote_png());
    let stderr = rendered.stderr();
    assert!(
        stderr.contains("clip-a") && stderr.contains("stabilization"),
        "{stderr}"
    );
}

#[test]
fn render_refuses_a_clip_in_a_color_space_it_does_not_know() {
    let rendered = render_clip_with(
        "unknown-color",
        serde_json::json!({ "inputColor": "host-log" }),
    );
    assert!(!rendered.output.status.success());
    assert!(!rendered.wrote_png());
    let stderr = rendered.stderr();
    assert!(
        stderr.contains("clip-a") && stderr.contains("host-log"),
        "{stderr}"
    );
}
