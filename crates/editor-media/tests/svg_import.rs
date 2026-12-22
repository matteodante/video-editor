#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use editor_media::picture::{is_picture, read_picture};
use editor_media::probe::probe_media;
use editor_media::thumbnail::extract_thumbnail;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "editor-media-{prefix}-{}-{nanos}",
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

const SIMPLE_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32" viewBox="0 0 64 32">
  <rect x="0" y="0" width="32" height="32" fill="#ff0000"/>
  <rect x="32" y="0" width="32" height="32" fill="#00ff00" fill-opacity="0.5"/>
</svg>"##;

#[test]
fn svg_is_recognized_probed_rasterized_and_thumbnailed() {
    let tmp = TempDir::new("svg-basic");
    let path = tmp.0.join("logo.svg");
    std::fs::write(&path, SIMPLE_SVG).expect("write svg");

    assert!(is_picture(&path), "SVG must be recognized as a picture");

    let probed = probe_media(&path).expect("probe_media must decode SVG intrinsic size");
    assert_eq!(probed.media_type, "image");
    assert_eq!(probed.mime_type, "image/svg+xml");
    assert_eq!((probed.width, probed.height), (64, 32));

    let (rgba, dim) = read_picture(&path).expect("read_picture must rasterize SVG");
    assert_eq!(dim, (64, 32));
    assert_eq!(rgba.len(), 64 * 32 * 4);

    // Left half: opaque red (#ff0000).
    let left = (16 * 64 + 16) * 4;
    assert_eq!(&rgba[left..left + 4], &[255, 0, 0, 255]);

    // Right half: 50% green in straight (unpremultiplied) RGBA8 for GPU Picture::upload.
    let right = (16 * 64 + 48) * 4;
    assert!(
        rgba[right] <= 2 && rgba[right + 1] >= 250 && rgba[right + 2] <= 2,
        "expected straight RGBA green, got {:?}",
        &rgba[right..right + 4]
    );
    assert!(
        (120..=136).contains(&rgba[right + 3]),
        "expected ~50% alpha, got {:?}",
        &rgba[right..right + 4]
    );

    let thumb = extract_thumbnail(&path, 0.0, 128, 128).expect("SVG thumbnail must succeed");
    assert_eq!((thumb.width, thumb.height), (128, 64));
    assert!(thumb.png.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(
        probed.warnings.is_empty(),
        "geometry-only SVG must not warn: {:?}",
        probed.warnings
    );
}

#[test]
fn probe_warns_when_svg_contains_text_elements() {
    let tmp = TempDir::new("svg-text-warn");
    let path = tmp.0.join("label.svg");
    let svg_with_text = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="40">
        <rect width="120" height="40" fill="#111111"/>
        <text x="10" y="25" fill="#ffffff">Hello</text>
    </svg>"##;
    std::fs::write(&path, svg_with_text).expect("write svg");

    let probed = probe_media(&path).expect("probe SVG with text");
    assert_eq!((probed.width, probed.height), (120, 40));
    assert!(
        probed
            .warnings
            .iter()
            .any(|w| w.contains("<text>") && w.contains("paths")),
        "expected visible <text> warning from probe_media, got: {:?}",
        probed.warnings
    );
}
