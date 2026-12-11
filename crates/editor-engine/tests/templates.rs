#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Verifies that Motion Graphics Template instances with control overrides render and export
//! with their expanded overrides through `RenderProject`, without callers needing to remember
//! manual `.for_render()` calls.

use std::collections::HashMap;
use std::fs;
use std::sync::atomic::AtomicBool;

use editor_core::commands::Command;
use editor_core::commands::templates::PromotedControlSpec;
use editor_core::project::RenderProject;
use editor_core::template::ControlValue;
use editor_engine::api::EngineApi;
use editor_engine::export::{
    ExportAudioCodec, ExportCodec, ExportOptions, export_project_with_options, sequence_frame_path,
};
use editor_gpu::device::Gpu;
use editor_types::property::PropertyValue;

const TEMPLATE_PROJECT_JSON: &str = r##"{
  "schemaVersion": "2.1",
  "id": "tpl-render-test",
  "name": "Template Render Test",
  "metadata": {
    "width": 64,
    "height": 64,
    "fps": 30,
    "backgroundColor": "#000000"
  },
  "timeline": {
    "tracks": [
      { "id": "v1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
    ],
    "items": [
      {
        "id": "inst-a",
        "type": "composition",
        "trackId": "v1",
        "compositionId": "card",
        "from": 0,
        "durationInFrames": 6,
        "compositionWidth": 64,
        "compositionHeight": 64,
        "sourceStart": 0,
        "speed": 1,
        "transform": { "x": 0, "y": 0, "width": 64, "height": 64, "rotation": 0, "opacity": 1 }
      }
    ],
    "transitions": [],
    "keyframes": [],
    "compositions": [
      {
        "id": "card",
        "name": "Card Template",
        "fps": 30,
        "width": 64,
        "height": 64,
        "durationInFrames": 6,
        "transitions": [],
        "tracks": [
          { "id": "c1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] },
          { "id": "c2", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
        ],
        "items": [
          {
            "id": "ctrl",
            "type": "controller",
            "controllerKind": "null",
            "trackId": "c2",
            "from": 0,
            "durationInFrames": 6,
            "transform": { "x": 0, "y": 0, "width": 64, "height": 64, "rotation": 0, "opacity": 1 }
          },
          {
            "id": "bg",
            "type": "shape",
            "trackId": "c1",
            "from": 0,
            "durationInFrames": 6,
            "shapeType": "rectangle",
            "fillColor": "#0000ff",
            "transform": { "x": 0, "y": 0, "width": 64, "height": 64, "rotation": 0, "opacity": 1 }
          }
        ],
        "keyframes": [
          {
            "itemId": "ctrl",
            "lanes": [],
            "controls": [
              { "id": "accent", "name": "Accent", "kind": "color", "value": [0.0, 0.0, 1.0, 1.0] }
            ]
          },
          {
            "itemId": "bg",
            "lanes": [],
            "expressions": [
              {
                "type": "expression",
                "targetProperty": "fillColor",
                "source": "thisComp.layer(\"ctrl\").effect(\"Accent\")(\"Color\")",
                "enabled": true,
                "language": "ae"
              }
            ]
          }
        ]
      }
    ]
  }
}"##;

fn center_rgba(rgba: &[u8], width: u32, height: u32) -> [u8; 4] {
    let idx = (((height / 2) * width + (width / 2)) * 4) as usize;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn render_and_export_automatically_expand_template_control_overrides() {
    let mut api = EngineApi::open(TEMPLATE_PROJECT_JSON, HashMap::new()).expect("open project");
    api.apply(
        Command::SetCompositionControls {
            composition_id: "card".into(),
            controls: vec![PromotedControlSpec {
                id: "accent".into(),
                name: Some("Accent".into()),
                target_item_id: "ctrl".into(),
                property: "control:color:accent".into(),
                default_value: None,
            }],
        },
        None,
    )
    .expect("promote control");
    api.apply(
        Command::SetCompositionControlOverride {
            composition_id: None,
            item_id: "inst-a".into(),
            control_id: "accent".into(),
            value: ControlValue::from_property(&PropertyValue::ColorRgba([1.0, 0.0, 0.0, 1.0])),
        },
        None,
    )
    .expect("set red override");

    let gpu = Gpu::new(false).expect("GPU");

    // 1. EngineApi::render_frame_rgba renders through RenderProject and reflects the red override,
    //    not the template's unexpanded blue default.
    let (w, h, rgba) = api
        .render_frame_rgba(&gpu, 0, false)
        .expect("render_frame_rgba");
    let px = center_rgba(&rgba, w, h);
    assert!(
        px[0] > 200 && px[1] < 40 && px[2] < 40 && px[3] > 200,
        "render_frame_rgba expected red template override, got {px:?}"
    );

    // 2. EngineApi::export automatically expands templates through RenderProject.
    let pid = std::process::id();
    let out_dir = std::env::temp_dir().join(format!("editor_tpl_export_api_{pid}"));
    let _ = fs::remove_dir_all(&out_dir);
    let opts = ExportOptions {
        codec: ExportCodec::PngSequence8,
        audio_codec: ExportAudioCodec::None,
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);
    let summary = api
        .export(&gpu, 0..2, &out_dir, &opts, &cancel, |_| {})
        .expect("api.export");
    assert_eq!(summary.frames, 2);
    let f0 = sequence_frame_path(&out_dir, 0, "png");
    let (exported_rgba, (ew, eh)) =
        editor_media::picture::read_png(&f0).expect("read exported png");
    let epx = center_rgba(&exported_rgba, ew, eh);
    assert!(
        epx[0] > 200 && epx[1] < 40 && epx[2] < 40 && epx[3] > 200,
        "api.export expected red template override, got {epx:?}"
    );
    let _ = fs::remove_dir_all(&out_dir);

    // 3. Direct export_project_with_options requires RenderProject at compile time; parsing the
    //    serialized project via RenderProject::parse also produces the expanded red override.
    let saved_json = api.session().to_json().expect("serialize session");
    let render_project = RenderProject::parse(&saved_json).expect("RenderProject::parse");
    let out_dir_direct = std::env::temp_dir().join(format!("editor_tpl_export_direct_{pid}"));
    let _ = fs::remove_dir_all(&out_dir_direct);
    export_project_with_options(
        &gpu,
        &render_project,
        HashMap::new(),
        0..1,
        &out_dir_direct,
        &opts,
        &cancel,
        |_| {},
    )
    .expect("direct export_project_with_options");
    let f0_direct = sequence_frame_path(&out_dir_direct, 0, "png");
    let (direct_rgba, (dw, dh)) =
        editor_media::picture::read_png(&f0_direct).expect("read direct png");
    let dpx = center_rgba(&direct_rgba, dw, dh);
    assert!(
        dpx[0] > 200 && dpx[1] < 40 && dpx[2] < 40 && dpx[3] > 200,
        "direct export expected red template override, got {dpx:?}"
    );
    let _ = fs::remove_dir_all(&out_dir_direct);
}
