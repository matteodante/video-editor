use editor_core::commands::Command;
use editor_core::compose::{Scene, layer_placement};
use editor_core::graph;
use editor_core::project::Project;
use editor_core::session::Session;
use editor_types::compose::LayerPlacement;
use editor_types::property::{PropertyId, PropertyValue};
use serde_json::json;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn animated_clip(edges: &[(&str, f64)]) -> TestResult<Session> {
    let lanes: Vec<_> = edges
        .iter()
        .map(|(property, value)| {
            json!({"property": property, "keyframes":[
                {"id":property,"frame":5,"value":value,"easing":"linear"}
            ]})
        })
        .collect();
    let doc = json!({
        "schemaVersion":"2.1","id":"crop","name":"Crop",
        "metadata":{"width":320,"height":180,"fps":30},
        "timeline":{
            "tracks":[{"id":"v","kind":"video","order":0}],
            "items":[{"id":"clip","type":"video","trackId":"v","from":10,"durationInFrames":30,
                      "mediaId":"media","sourceWidth":320,"sourceHeight":180,"sourceFps":30}],
            "keyframes":[{"itemId":"clip","lanes":lanes}],
            "transitions":[]
        }
    });
    Ok(Session::from_json(&doc.to_string(), 1)?)
}

fn edit_crop(session: &mut Session, crop: serde_json::Value) -> TestResult {
    session.apply(
        Command::PatchItems {
            composition_id: None,
            patches_json: json!([{"id":"clip","crop":crop}]).to_string(),
            repair_transitions: false,
        },
        None,
    )?;
    Ok(())
}

fn placement(project: &Project) -> TestResult<LayerPlacement> {
    Ok(
        layer_placement(&Scene::root(project), &project.layers()[0], (320, 180), 15)?
            .ok_or("clip should be visible at frame 15")?,
    )
}

#[test]
fn a_static_feather_on_a_keyframed_edge_survives_reload_and_undo() -> TestResult {
    let mut session = animated_clip(&[("cropLeft", 64.0)])?;
    let before = placement(session.project())?;
    edit_crop(&mut session, json!({"softness":-0.1}))?;
    let json = session.saved_project_json(None, None)?;
    let saved = Project::parse(&json)?;
    let after = placement(&saved)?;
    assert_eq!(before.viewport, after.viewport);
    assert_eq!(after.feather, [18.0, 0.0, 0.0, 0.0]);
    let scene = Scene::root(&saved);
    assert_eq!(
        graph::property_value(&scene, "clip", &PropertyId::CropSoftness, 15.0, scene.fps)?,
        PropertyValue::Scalar(-18.0)
    );
    session.undo(None)?;
    assert_eq!(placement(session.project())?, before);
    session.redo(None)?;
    assert_eq!(placement(session.project())?, after);
    Ok(())
}

#[test]
fn moving_the_crop_window_does_not_clamp_against_an_overridden_base_edge() -> TestResult {
    let mut session = animated_clip(&[("cropLeft", 240.0), ("cropRight", 16.0)])?;
    edit_crop(&mut session, json!({"right":0.5}))?;
    let frame = placement(session.project())?;
    assert_eq!(frame.viewport[0] - frame.media[0], 240.0);
    assert_eq!(frame.viewport[2], 64.0);
    Ok(())
}
