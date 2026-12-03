//! Layer placement against 0.1.11's own answers (`tests/fixtures/placement-0.1.11.json`, made by
//! `v2/tools/placement-fixture.mjs` running studio/'s code): the resolved transform, the crop layout and the draw layout
//! equal to their bits; the context's matrix within a rounding of the sine and cosine (Blink's and Rust's `sin`, `cos`
//! may differ in the last bit).

use editor_core::transforms::{
    CropSettings, FitMode, Insets, Rect, TransformProperties, layer_matrix, media_crop_layout,
    place_media, resolve_transform,
};
use serde_json::Value;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/placement-0.1.11.json")).expect("fixture JSON")
}

fn opt(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

fn size(v: &Value) -> (f64, f64) {
    (v["width"].as_f64().unwrap(), v["height"].as_f64().unwrap())
}

fn transform(v: &Value) -> Option<TransformProperties> {
    v.as_object()?;
    Some(TransformProperties {
        x: opt(v, "x"),
        y: opt(v, "y"),
        width: opt(v, "width"),
        height: opt(v, "height"),
        anchor_x: opt(v, "anchorX"),
        anchor_y: opt(v, "anchorY"),
        rotation: opt(v, "rotation"),
        flip_horizontal: v
            .get("flipHorizontal")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        flip_vertical: v
            .get("flipVertical")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        opacity: opt(v, "opacity"),
        corner_radius: opt(v, "cornerRadius"),
        aspect_ratio_locked: v.get("aspectRatioLocked").and_then(Value::as_bool),
    })
}

fn crop(v: &Value) -> Option<CropSettings> {
    v.as_object()?;
    Some(CropSettings {
        left: opt(v, "left"),
        right: opt(v, "right"),
        top: opt(v, "top"),
        bottom: opt(v, "bottom"),
        softness: opt(v, "softness"),
        refit: v.get("refit").and_then(Value::as_bool),
    })
}

/// Equal to the bit (the doubles JavaScript printed read back to the same bits).
fn same(name: &str, what: &str, ours: f64, theirs: &Value) {
    let theirs = theirs
        .as_f64()
        .unwrap_or_else(|| panic!("{name}: {what} is not a number"));
    assert_eq!(
        ours.to_bits(),
        theirs.to_bits(),
        "{name}: {what}: ours {ours:?}, 0.1.11 {theirs:?}"
    );
}

fn same_rect(name: &str, what: &str, ours: Rect, theirs: &Value) {
    same(name, &format!("{what}.x"), ours.x, &theirs["x"]);
    same(name, &format!("{what}.y"), ours.y, &theirs["y"]);
    same(name, &format!("{what}.width"), ours.width, &theirs["width"]);
    same(
        name,
        &format!("{what}.height"),
        ours.height,
        &theirs["height"],
    );
}

fn same_insets(name: &str, what: &str, ours: Insets, theirs: &Value) {
    same(name, &format!("{what}.left"), ours.left, &theirs["left"]);
    same(name, &format!("{what}.right"), ours.right, &theirs["right"]);
    same(name, &format!("{what}.top"), ours.top, &theirs["top"]);
    same(
        name,
        &format!("{what}.bottom"),
        ours.bottom,
        &theirs["bottom"],
    );
}

#[test]
fn placement_equals_0_1_11() {
    let fixture = fixture();
    let cases = fixture["cases"].as_array().unwrap();
    assert!(cases.len() >= 17, "the fixture's cases");
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let canvas = size(&c["canvas"]);
        let source = c["source"].as_object().map(|_| size(&c["source"]));
        let media = size(&c["media"]);
        let t = transform(&c["transform"]);
        let cr = crop(&c["crop"]);
        let fit = match c["fit"].as_str().unwrap() {
            "contain" => FitMode::Contain,
            "fill" => FitMode::Fill,
            other => panic!("{name}: fit {other}"),
        };

        let r = resolve_transform(t.as_ref(), canvas, source);
        let e = &c["resolved"];
        for (what, ours) in [
            ("x", r.x),
            ("y", r.y),
            ("width", r.width),
            ("height", r.height),
            ("anchorX", r.anchor_x),
            ("anchorY", r.anchor_y),
            ("rotation", r.rotation),
            ("opacity", r.opacity),
            ("cornerRadius", r.corner_radius),
        ] {
            same(name, &format!("resolved.{what}"), ours, &e[what]);
        }

        let layout = media_crop_layout(media, (r.width, r.height), cr.as_ref(), fit);
        let e = &c["layout"];
        same_rect(name, "mediaRect", layout.media_rect, &e["mediaRect"]);
        same_rect(
            name,
            "cropViewportRect",
            layout.crop_viewport_rect,
            &e["cropViewportRect"],
        );
        same_rect(
            name,
            "viewportRect",
            layout.viewport_rect,
            &e["viewportRect"],
        );
        same_insets(name, "cropPixels", layout.crop_pixels, &e["cropPixels"]);
        same_insets(
            name,
            "featherPixels",
            layout.feather_pixels,
            &e["featherPixels"],
        );
        same(
            name,
            "softnessPixels",
            layout.softness_pixels,
            &e["softnessPixels"],
        );
        for (what, ours) in [
            ("left", layout.crop.left),
            ("right", layout.crop.right),
            ("top", layout.crop.top),
            ("bottom", layout.crop.bottom),
            ("softness", layout.crop.softness),
        ] {
            same(name, &format!("crop.{what}"), ours, &e["crop"][what]);
        }

        let flips = (
            t.is_some_and(|t| t.flip_horizontal),
            t.is_some_and(|t| t.flip_vertical),
        );
        let placed = place_media(media, &r, flips.0, flips.1, canvas, cr.as_ref(), fit);
        let e = &c["draw"];
        same_rect(name, "draw.mediaRect", placed.media_rect, &e["mediaRect"]);
        same_rect(
            name,
            "draw.viewportRect",
            placed.viewport_rect,
            &e["viewportRect"],
        );
        same_insets(
            name,
            "draw.featherPixels",
            placed.feather_pixels,
            &e["featherPixels"],
        );

        let m = layer_matrix(&r, flips.0, flips.1, canvas);
        assert_eq!(m, placed.matrix, "{name}: place_media's matrix");
        let e = &c["matrix"];
        for (what, ours) in [
            ("a", m.a),
            ("b", m.b),
            ("c", m.c),
            ("d", m.d),
            ("e", m.e),
            ("f", m.f),
        ] {
            let theirs = e[what].as_f64().unwrap();
            // a few ulps of the sine and cosine, scaled by the canvas coordinates they multiply
            let tolerance = 1e-12 * (1.0 + canvas.0.max(canvas.1));
            assert!(
                (ours - theirs).abs() <= tolerance,
                "{name}: matrix.{what}: ours {ours:?}, 0.1.11 {theirs:?}"
            );
        }
    }
}

#[test]
fn the_matrix_inverts() {
    let r = resolve_transform(
        Some(&TransformProperties {
            width: Some(224.0),
            height: Some(126.0),
            rotation: Some(12.0),
            ..Default::default()
        }),
        (320.0, 180.0),
        Some((320.0, 180.0)),
    );
    let m = layer_matrix(&r, true, false, (320.0, 180.0));
    let inv = m.inverse().unwrap();
    for (x, y) in [(0.0, 0.0), (319.5, 0.5), (160.25, 90.75), (-40.0, 200.0)] {
        let (u, v) = m.apply(x, y);
        let (bx, by) = inv.apply(u, v);
        assert!(
            (bx - x).abs() < 1e-9 && (by - y).abs() < 1e-9,
            "({x}, {y}) came back as ({bx}, {by})"
        );
    }
}
