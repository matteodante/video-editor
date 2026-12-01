//! `editor_core::preview` against 0.1.11's own preview size functions, over the table `v2/tools/preview-size-fixture.mjs`
//! wrote (`tests/fixtures/preview-size-0.1.11.json`): every case equal.

use editor_core::preview::{realtime_render_size, scale_for_quality};

#[test]
fn the_preview_renders_at_the_size_0_1_11_renders_it() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/preview-size-0.1.11.json")).unwrap();
    let pair = |v: &serde_json::Value| (v[0].as_f64().unwrap(), v[1].as_f64().unwrap());
    let size =
        |v: &serde_json::Value| (v[0].as_u64().unwrap() as u32, v[1].as_u64().unwrap() as u32);
    let cases = fixture["cases"].as_array().unwrap();
    assert!(cases.len() > 900);
    for c in cases {
        let realtime = realtime_render_size(
            pair(&c["project"]),
            pair(&c["player"]),
            c["dpr"].as_f64().unwrap(),
        );
        assert_eq!(realtime, size(&c["realtime"]), "{c}");
        assert_eq!(
            scale_for_quality(realtime, c["quality"].as_f64().unwrap()),
            size(&c["size"]),
            "{c}"
        );
    }
}
