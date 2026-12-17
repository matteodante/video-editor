//! Which ranges of a project an export accepts while one of its clips cannot be drawn: every range that does not show
//! the clip, and no other, wherever a nested composition or a transition puts it.

#![cfg(any(target_os = "macos", windows))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// A list of refused ranges may hold a single one.
#![allow(clippy::single_range_in_vec_init)]

use editor_core::project::RenderProject;
use editor_engine::api::EngineApi;
use editor_engine::export::{
    ExportAudioCodec, ExportCodec, ExportOptions, export_project_with_options,
};
use editor_gpu::device::Gpu;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

const FIXTURE: &str = "testsrc2-256x144-30fps.mp4";
const FRAMES: i64 = 40;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(FIXTURE)
}

fn with(mut base: Value, fields: Value) -> Value {
    let fields = fields.as_object().expect("fields object").clone();
    base.as_object_mut().expect("base object").extend(fields);
    base
}

fn clip(id: &str, from: i64, frames: i64, fields: Value) -> Value {
    with(
        json!({
            "id": id, "type": "video", "trackId": "t0", "mediaId": "v1", "from": from,
            "durationInFrames": frames, "sourceStart": 10, "sourceDuration": 90, "sourceFps": 30
        }),
        fields,
    )
}

fn steady(from: i64, frames: i64) -> Value {
    clip("steady", from, frames, json!({}))
}

/// A clip no export without a stabilizer can draw.
fn shaky(from: i64, frames: i64) -> Value {
    let stabilization = json!({ "stabilization": { "enabled": true, "method": "Default" } });
    clip("shaky", from, frames, stabilization)
}

fn timeline(items: Value, fields: Value) -> Value {
    with(
        json!({
            "tracks": [
                { "id": "t0", "kind": "video", "order": 0, "visible": true },
                { "id": "t1", "kind": "video", "order": 1, "visible": true }
            ],
            "items": items
        }),
        fields,
    )
}

/// A layer showing the composition `nested`, 43 frames long.
fn compound(from: i64, frames: i64, fields: Value) -> Value {
    with(
        json!({
            "id": "compound", "type": "composition", "trackId": "t0", "compositionId": "nested",
            "compositionWidth": 64, "compositionHeight": 64, "from": from, "durationInFrames": frames
        }),
        fields,
    )
}

/// `items` on the root timeline of a project whose composition `nested`, at `fps`, holds `nested_items`.
fn nesting(items: Value, fps: i64, nested_items: Value) -> Value {
    let nested = json!({
        "id": "nested", "name": "Nested", "fps": fps, "width": 64, "height": 64, "durationInFrames": 43
    });
    timeline(
        items,
        json!({ "compositions": [timeline(nested_items, nested)] }),
    )
}

/// A ten-frame transition between two clips that meet at frame 20: frames 15 to 24 show both.
fn crossfade(timeline: Value, left: &str, right: &str) -> Value {
    let transition = json!({
        "id": "x", "type": "crossfade", "presentation": "fade", "timing": "linear", "trackId": "t0",
        "leftClipId": left, "rightClipId": right, "durationInFrames": 10, "alignment": 0.5
    });
    with(timeline, json!({ "transitions": [transition] }))
}

/// Asserts that an export refuses each of the `refused` frames before it starts, as the renderer cannot draw them, and
/// writes every stretch between them.
fn assert_refused(case: &str, timeline: Value, refused: &[Range<i64>]) {
    let document = json!({
        "schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": { "width": 64, "height": 64, "fps": 30 },
        "media": { "v1": fixture() },
        "timeline": timeline
    })
    .to_string();
    let gpu = Gpu::new(true).expect("gpu");
    let project = RenderProject::parse(&document).expect("project");
    let files = HashMap::from([("v1".to_owned(), fixture())]);
    let api = EngineApi::open(&document, files.clone()).expect("open");
    let dir = std::env::temp_dir().join(format!(
        "editor-export-ranges-{}-{}",
        case.replace([' ', ','], "-"),
        std::process::id()
    ));
    let export = |range: Range<i64>| {
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let options = ExportOptions {
            codec: ExportCodec::PngSequence8,
            audio_codec: ExportAudioCodec::None,
            bits_per_pixel: 0.2,
            bit_rate: None,
            audio_bit_rate: 128_000,
            size: None,
            hdr: None,
        };
        let out = dir.join("frame.png");
        let cancel = AtomicBool::new(false);
        let written = export_project_with_options(
            &gpu,
            &project,
            files.clone(),
            range,
            &out,
            &options,
            &cancel,
            |_| {},
        );
        let _ = std::fs::remove_dir_all(&dir);
        written.map(|_| ())
    };
    let mut accepted_from = 0;
    for range in refused.iter().cloned().chain([FRAMES..FRAMES]) {
        if accepted_from < range.start {
            let accepted = accepted_from..range.start;
            assert_eq!(export(accepted.clone()), Ok(()), "{case}: {accepted:?}");
        }
        accepted_from = range.end;
        for frame in range {
            assert!(
                api.render_frame_rgba(&gpu, frame, true).is_err(),
                "{case}: the renderer draws frame {frame}"
            );
            let error = export(frame..frame + 1).expect_err(case);
            assert!(
                error.starts_with("strict export: "),
                "{case}: frame {frame} was refused only once the export had started: {error}"
            );
        }
    }
}

#[test]
fn an_export_is_refused_only_where_a_nested_clip_is_shown() {
    let late = || json!([steady(0, 13), shaky(13, 30)]);
    let early = || json!([shaky(0, 13), steady(13, 30)]);
    for (case, fields, fps, late_frames, early_frames) in [
        ("same rate", json!({}), 30, 13..30, 0..13),
        ("speed 2", json!({ "speed": 2 }), 30, 7..22, 0..7),
        ("60 fps in 30", json!({}), 60, 7..22, 0..7),
        ("time remap", json!({ "timeRemap": 1 }), 30, 0..30, 0..0),
    ] {
        let items = json!([compound(0, 30, fields)]);
        let project = nesting(items.clone(), fps, late());
        assert_refused(&format!("{case}, late"), project, &[late_frames]);
        let project = nesting(items, fps, early());
        assert_refused(&format!("{case}, early"), project, &[early_frames]);
    }
}

#[test]
fn an_export_is_refused_where_only_a_transition_shows_a_clip() {
    let into = |shaky_frames: i64| {
        let items = json!([
            steady(0, 20),
            compound(20, 20, json!({ "sourceStart": 10 }))
        ]);
        let nested = json!([shaky(0, shaky_frames), steady(shaky_frames, 30)]);
        crossfade(nesting(items, 30, nested), "steady", "compound")
    };
    assert_refused("into, shown", into(10), &[15..20]);
    assert_refused("into, not shown", into(5), &[]);

    let out_of = |shaky_from: i64| {
        let items = json!([compound(0, 20, json!({})), steady(20, 20)]);
        let nested = json!([steady(0, shaky_from), shaky(shaky_from, 10)]);
        crossfade(nesting(items, 30, nested), "compound", "steady")
    };
    assert_refused("out of, shown", out_of(20), &[20..25]);
    assert_refused("out of, not shown", out_of(25), &[]);

    let matte = json!({ "trackMatte": { "layerId": "shaky", "mode": "luma" } });
    let items = json!([
        clip("matted", 0, 20, matte),
        steady(20, 20),
        with(shaky(0, 40), json!({ "trackId": "t1" }))
    ]);
    let matted = crossfade(timeline(items, json!({})), "matted", "steady");
    assert_refused("matte", matted, &[0..25]);
}

#[test]
fn an_export_is_accepted_where_the_layer_that_would_show_a_clip_draws_nothing() {
    let sized_0 = json!({ "transform": { "x": 0, "y": 0, "width": 0, "height": 0 } });
    let items = json!([compound(0, 40, sized_0)]);
    let unseen = nesting(items, 30, json!([shaky(0, 43)]));
    assert_refused("composition sized 0", unseen, &[]);

    // At speed 2 the composition has nothing left to show from frame 22.
    let matte = json!({ "trackMatte": { "layerId": "shaky", "mode": "luma" } });
    let items = json!([
        compound(0, 40, with(matte.clone(), json!({ "speed": 2 }))),
        with(
            json!({ "id": "null", "type": "null", "trackId": "t1", "from": 0, "durationInFrames": 40 }),
            matte
        ),
        with(shaky(0, 40), json!({ "trackId": "t1" }))
    ]);
    let matted = nesting(items, 30, json!([steady(0, 43)]));
    assert_refused("matte of an ended composition", matted, &[0..22]);
}

#[test]
fn an_export_needs_only_the_cleaned_pieces_it_shows() {
    let pieces = json!({ "sourceStart": 0, "shadowRemoval": { "pieces": [
        { "jobId": "replaced", "startFrame": 0, "frames": 20, "path": "shadow/gone.mp4" },
        { "jobId": "newer", "startFrame": 5, "frames": 10, "path": FIXTURE }
    ] } });
    let cleaned = || json!([clip("cleaned", 0, 40, pieces.clone())]);
    let direct = timeline(cleaned(), json!({}));
    assert_refused("pieces", direct, &[0..5, 15..20]);
    let items = json!([compound(0, 20, json!({ "speed": 2 }))]);
    let nested = nesting(items, 30, cleaned());
    assert_refused("nested pieces", nested, &[0..3, 8..10]);
}

#[test]
fn an_export_checks_motion_blur_neighbours_and_fractional_speed_samples() {
    let missing = |start: i64, frames: i64| {
        json!({ "sourceStart": 0, "shadowRemoval": { "pieces": [
            { "jobId": "missing", "startFrame": start, "frames": frames, "path": "shadow/gone.mp4" }
        ] } })
    };

    // 180-degree shutter at speed 1 reads neighbour source frames s-1 and s+1 for optical flow,
    // so a missing piece on source 10..20 breaks timeline frames 9..21 (not only 10..20).
    let blurred = with(
        missing(10, 10),
        json!({ "motionBlur": { "shutterDegrees": 180 } }),
    );
    assert_refused(
        "motion blur neighbours",
        timeline(json!([clip("blurred", 0, 40, blurred)]), json!({})),
        &[9..21],
    );

    // Optical-flow slow motion at 0.5x blends source frames k and k+1 on odd timeline frames,
    // so a missing piece on source 5..7 breaks timeline frames 9..14 (4.5 through 6.5).
    let flow = with(
        missing(5, 2),
        json!({ "speed": 0.5, "motionBlur": { "shutterDegrees": 0, "smoothSlowMotion": "optical-flow" } }),
    );
    assert_refused(
        "optical flow slow motion",
        timeline(json!([clip("flow", 0, 40, flow)]), json!({})),
        &[9..14],
    );

    // Fractional speed just below 1x with slow-motion blend snaps timeline frame 1 (0.9999995)
    // to source frame 1 alone, so a missing piece on source frame 0 only blocks timeline frame 0.
    let snapped = with(
        missing(0, 1),
        json!({ "speed": 0.999_999_5, "motionBlur": { "shutterDegrees": 0, "smoothSlowMotion": "blend" } }),
    );
    assert_refused(
        "fractional speed snap",
        timeline(json!([clip("snapped", 0, 40, snapped)]), json!({})),
        &[0..1],
    );

    // Reversed clip playing source 29 down to 0: missing source 20..25 lands on timeline 5..10.
    let reversed = with(
        missing(20, 5),
        json!({ "sourceEnd": 30, "isReversed": true }),
    );
    assert_refused(
        "reversed piece",
        timeline(json!([clip("rev", 0, 30, reversed)]), json!({})),
        &[5..10],
    );
}

#[test]
fn an_export_checks_clips_read_only_by_cross_layer_effects() {
    let displace = |target: &str| {
        json!([{
            "id": "dm", "enabled": true,
            "effect": {
                "type": "gpu-effect",
                "gpuEffectType": "gpu-displacement-map",
                "params": {
                    "layer": target,
                    "horizontalSource": "luminance",
                    "verticalSource": "luminance",
                    "maxHorizontal": 10,
                    "maxVertical": 10
                }
            }
        }])
    };
    let tracks_with_hidden = json!([
        { "id": "t0", "kind": "video", "order": 1, "visible": true },
        { "id": "t1", "kind": "video", "order": 0, "visible": true },
        { "id": "t2", "kind": "video", "order": 2, "visible": false }
    ]);

    // A visible clip whose effect reads a shaky clip on a hidden track fails on the source's span.
    let items = json!([
        clip("reader", 0, 40, json!({ "effects": displace("shaky") })),
        with(shaky(10, 10), json!({ "trackId": "t2" }))
    ]);
    assert_refused(
        "effect reads hidden clip",
        json!({ "tracks": tracks_with_hidden, "items": items }),
        &[10..20],
    );

    // An adjustment layer's cross-layer effect runs only when something is drawn below it.
    let adj_items = json!([
        steady(15, 25),
        {
            "id": "adj", "type": "adjustment", "trackId": "t1",
            "from": 0, "durationInFrames": 40, "effects": displace("shaky")
        },
        with(shaky(10, 10), json!({ "trackId": "t2" }))
    ]);
    assert_refused(
        "adjustment reads hidden clip",
        json!({ "tracks": tracks_with_hidden, "items": adj_items }),
        &[15..20],
    );

    // A layer erased by an empty non-inverted Alpha matte skips its effects, so its cross-layer source is not read.
    let matted_items = json!([
        clip(
            "reader",
            0,
            40,
            json!({
                "effects": displace("shaky"),
                "trackMatte": { "layerId": "matte", "mode": "alpha" }
            })
        ),
        with(steady(20, 20), json!({ "id": "matte", "trackId": "t1" })),
        with(shaky(0, 40), json!({ "trackId": "t2" }))
    ]);
    assert_refused(
        "empty alpha matte skips effect",
        json!({ "tracks": tracks_with_hidden, "items": matted_items }),
        &[20..40],
    );

    // Mutual cross-layer references terminate cleanly.
    let cycle_items = json!([
        clip("a", 0, 40, json!({ "effects": displace("b") })),
        clip(
            "b",
            0,
            40,
            json!({ "trackId": "t1", "effects": displace("a") })
        )
    ]);
    assert_refused(
        "cross layer cycle",
        json!({ "tracks": tracks_with_hidden, "items": cycle_items }),
        &[],
    );
}

#[test]
fn an_export_skips_track_mattes_of_empty_layers_and_checks_3d_compositions() {
    let matte = json!({ "trackMatte": { "layerId": "shaky", "mode": "luma" } });
    let sized_0 = json!({ "transform": { "x": 0, "y": 0, "width": 0, "height": 0 } });

    // A 0x0 video clip draws nothing, so its shaky track matte is never read.
    let items = json!([
        clip("empty-vid", 0, 40, with(sized_0.clone(), matte.clone())),
        with(shaky(0, 40), json!({ "trackId": "t1" }))
    ]);
    assert_refused("matte of zero-sized video", timeline(items, json!({})), &[]);

    // A 0-opacity shape draws nothing, so its shaky track matte is never read.
    let shape = with(
        json!({
            "id": "invisible", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 40,
            "shapeType": "rectangle", "fillColor": "#ffffff",
            "transform": { "x": 0, "y": 0, "width": 64, "height": 64, "opacity": 0 }
        }),
        matte.clone(),
    );
    assert_refused(
        "matte of zero-opacity shape",
        timeline(
            json!([shape, with(shaky(0, 40), json!({ "trackId": "t1" }))]),
            json!({}),
        ),
        &[],
    );

    // A subtitle layer only draws while a cue is active (0.5s..1.0s => frames 15..30 at 30fps).
    let sub = with(
        json!({
            "id": "sub", "type": "subtitle", "trackId": "t0", "from": 0, "durationInFrames": 40,
            "text": "", "fontFamily": "Inter", "fontSize": 24, "color": "#ffffff",
            "cues": [{ "id": "c1", "startSeconds": 0.5, "endSeconds": 1.0, "text": "Hi" }],
            "transform": { "x": 0, "y": 0, "width": 64, "height": 64, "opacity": 1 }
        }),
        matte,
    );
    assert_refused(
        "matte of subtitle cues",
        timeline(
            json!([sub, with(shaky(0, 40), json!({ "trackId": "t1" }))]),
            json!({}),
        ),
        &[15..30],
    );

    // A 3D composition sized 0x0 is still rasterized at >=2x2 by the 3D bin executor, so it reads its child.
    let comp_3d = compound(
        0,
        40,
        with(sized_0, json!({ "transform3d": { "is3d": true } })),
    );
    let nested_3d = nesting(json!([comp_3d]), 30, json!([steady(0, 10), shaky(10, 10)]));
    assert_refused("3d composition sized 0", nested_3d, &[10..20]);
}
