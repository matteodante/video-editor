#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Expression Controls and Motion Graphics Templates through the session: a lower third whose box
//! sizes itself to its title with `sourceRectAtTime()`, takes its colour from a Color Control,
//! wiggles and ping-pongs, promoted to a template and drawn by two instances with their own
//! strings and colours; template packages travel between projects.

use editor_core::commands::{Command, normalize_command_json};
use editor_core::compose::Scene;
use editor_core::graph::expression_report;
use editor_core::project::{Content, Project};
use editor_core::session::Session;
use editor_core::text::{Font, Measurer};
use editor_types::property::{ExpressionControlKind, PropertyId, PropertyValue};
use serde_json::{Value, json};

/// A monospace measurer: every character is half the font size wide.
struct Mono;

impl Measurer for Mono {
    fn measure(&self, font: &Font, text: &str, letter_spacing: f64) -> f64 {
        text.chars().count() as f64 * (font.size * 0.5 + letter_spacing)
    }

    fn metrics(&self, font: &Font) -> (f64, f64) {
        (font.size * 0.8, font.size * 0.2)
    }
}

fn track(id: &str, order: u32) -> Value {
    json!({"id": id, "kind": "video", "order": order, "visible": true, "muted": false,
           "solo": false, "volume": 0, "items": []})
}

fn transform(x: f64, y: f64, w: f64, h: f64) -> Value {
    json!({"x": x, "y": y, "width": w, "height": h, "rotation": 0, "opacity": 1})
}

fn ae(target: &str, source: &str) -> Value {
    json!({"type": "expression", "targetProperty": target, "source": source,
           "enabled": true, "language": "ae"})
}

fn instance(id: &str, track: &str) -> Value {
    json!({"id": id, "type": "composition", "trackId": track, "compositionId": "lt",
           "from": 0, "durationInFrames": 90, "compositionWidth": 1280, "compositionHeight": 720,
           "sourceStart": 0, "speed": 1, "transform": transform(0.0, 0.0, 1280.0, 720.0)})
}

/// The lower third `lt` (nesting `glyph`), and a root timeline with two instances of it.
fn project_json() -> String {
    json!({
        "schemaVersion": "2.1", "id": "p", "name": "p",
        "metadata": {"width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000"},
        "timeline": {
            "tracks": [track("v1", 0), track("v2", 1)],
            "items": [instance("a", "v1"), instance("b", "v2")],
            "transitions": [], "keyframes": [],
            "compositions": [
                {
                    "id": "glyph", "name": "Glyph", "fps": 30, "width": 64, "height": 64,
                    "durationInFrames": 90, "transitions": [], "keyframes": [],
                    "tracks": [track("g1", 0)],
                    "items": [{"id": "dot", "type": "shape", "trackId": "g1", "from": 0,
                               "durationInFrames": 90, "shapeType": "circle", "fillColor": "#ffffff",
                               "transform": transform(0.0, 0.0, 64.0, 64.0)}]
                },
                {
                    "id": "lt", "name": "Lower third", "fps": 30, "width": 1280, "height": 720,
                    "durationInFrames": 90, "transitions": [],
                    "tracks": [track("l1", 0), track("l2", 1), track("l3", 2), track("l4", 3), track("l5", 4)],
                    "items": [
                        {"id": "ctrl", "type": "controller", "controllerKind": "null", "trackId": "l5",
                         "from": 0, "durationInFrames": 90, "transform": transform(0.0, 0.0, 100.0, 100.0)},
                        {"id": "box", "type": "shape", "trackId": "l1", "from": 0, "durationInFrames": 90,
                         "shapeType": "rectangle", "fillColor": "#202020",
                         "transform": transform(-300.0, 240.0, 200.0, 70.0)},
                        {"id": "bar", "type": "shape", "trackId": "l2", "from": 0, "durationInFrames": 90,
                         "shapeType": "rectangle", "fillColor": "#ffffff",
                         "transform": transform(-420.0, 240.0, 8.0, 70.0)},
                        {"id": "title", "type": "text", "trackId": "l3", "from": 0, "durationInFrames": 90,
                         "text": "Name", "color": "#ffffff", "fontSize": 40,
                         "transform": transform(-300.0, 240.0, 600.0, 60.0)},
                        {"id": "logo", "type": "composition", "trackId": "l4", "compositionId": "glyph",
                         "from": 0, "durationInFrames": 90, "compositionWidth": 64, "compositionHeight": 64,
                         "sourceStart": 0, "speed": 1, "transform": transform(500.0, 240.0, 64.0, 64.0)}
                    ],
                    "keyframes": [
                        {"itemId": "ctrl", "lanes": [], "controls": [
                            {"id": "accent", "name": "Accent", "kind": "color", "value": [0.2, 0.4, 0.8, 1]},
                            {"id": "pad", "name": "Padding", "kind": "slider", "value": 24}]},
                        {"itemId": "box", "lanes": [], "expressions": [
                            ae("width", r#"thisComp.layer("title").sourceRectAtTime(time, false).width + thisComp.layer("ctrl").effect("Padding")("Slider") * 2"#),
                            ae("fillColor", r#"thisComp.layer("ctrl").effect("Accent")("Color")"#)]},
                        {"itemId": "bar", "lanes": [{"property": "opacity", "keyframes": [
                            {"frame": 0, "value": 0.2, "easing": "linear"},
                            {"frame": 15, "value": 1, "easing": "linear"}]}],
                         "expressions": [
                            ae("opacity", r#"loopOut("pingpong")"#),
                            ae("position", "seedRandom(4, true); wiggle(2, 6)")]}
                    ]
                }
            ]
        }
    })
    .to_string()
}

fn command(json: Value) -> Command {
    serde_json::from_value(normalize_command_json(json)).expect("a command")
}

fn promote(session: &mut Session) {
    session
        .apply(
            command(json!({"op": "setCompositionControls", "compositionId": "lt", "controls": [
                {"id": "name", "name": "Name", "targetItemId": "title", "property": "text.text"},
                {"id": "accent", "name": "Accent", "targetItemId": "ctrl", "property": "control:color:accent"}
            ]})),
            None,
        )
        .expect("promote");
}

fn set(session: &mut Session, item: &str, control: &str, value: Value) {
    session
        .apply(
            command(
                json!({"op": "setCompositionControlOverride", "itemId": item,
                           "controlId": control, "value": value}),
            ),
            None,
        )
        .expect("override");
}

/// The composition an instance layer draws once templates are expanded.
fn drawn_comp<'a>(render: &'a Project, layer: &str) -> &'a str {
    match &render.timeline.layer(layer).expect("instance").content {
        Content::Composition { id, .. } => id,
        other => panic!("{layer} is {other:?}"),
    }
}

fn report(
    render: &Project,
    comp: &str,
    item: &str,
    property: PropertyId,
    frame: f64,
) -> PropertyValue {
    let scene = Scene::composition(render, comp, Some(&Mono)).expect("scene");
    let report = expression_report(&scene, item, &property, frame, 30.0).expect("an expression");
    assert_eq!(report.error, None, "{item} {property:?} at {frame}");
    report.value
}

fn title_text(render: &Project, comp: &str) -> String {
    let layer = render.compositions[comp]
        .timeline
        .layer("title")
        .expect("title");
    match &layer.content {
        Content::Text(style) => style.text.clone(),
        other => panic!("title is {other:?}"),
    }
}

#[test]
fn two_instances_draw_their_own_strings_and_colours() {
    let mut session = Session::from_json(&project_json(), 0).expect("project");
    promote(&mut session);
    set(&mut session, "a", "name", json!("Ada Lovelace"));
    set(&mut session, "a", "accent", json!("#ff0000"));
    set(&mut session, "b", "name", json!("Bo"));
    set(&mut session, "b", "accent", json!([0.0, 1.0, 0.0, 1.0]));

    let render = session.project().clone().for_render();
    let (a, b) = (drawn_comp(&render, "a"), drawn_comp(&render, "b"));
    assert_eq!((a, b), ("lt#/a", "lt#/b"));
    assert_eq!(title_text(&render, a), "Ada Lovelace");
    assert_eq!(title_text(&render, b), "Bo");
    assert_eq!(
        title_text(&render, "lt"),
        "Name",
        "the template keeps its own value"
    );

    // The box sizes itself to each title: 20 px per character plus twice the padding.
    let width = |comp: &str| report(&render, comp, "box", PropertyId::Width, 10.0);
    assert_eq!(width(a), PropertyValue::Scalar(12.0 * 20.0 + 48.0));
    assert_eq!(width(b), PropertyValue::Scalar(2.0 * 20.0 + 48.0));
    assert_eq!(width("lt"), PropertyValue::Scalar(4.0 * 20.0 + 48.0));
    let fill = |comp: &str| report(&render, comp, "box", PropertyId::FillColor, 10.0);
    assert_eq!(fill(a), PropertyValue::ColorRgba([1.0, 0.0, 0.0, 1.0]));
    assert_eq!(fill(b), PropertyValue::ColorRgba([0.0, 1.0, 0.0, 1.0]));

    // Wiggle and ping-pong run the same in both instances: they read no promoted control.
    for frame in [0.0, 7.0, 22.0, 41.0] {
        let opacity = |comp: &str| report(&render, comp, "bar", PropertyId::Opacity, frame);
        assert_eq!(opacity(a), opacity(b), "opacity at {frame}");
        let position = |comp: &str| report(&render, comp, "bar", PropertyId::Position, frame);
        assert_eq!(position(a), position(b), "position at {frame}");
    }
    // loopOut("pingpong") over 0..15 plays 15..30 backwards: frame 22 mirrors frame 8.
    assert_eq!(
        report(&render, a, "bar", PropertyId::Opacity, 22.0),
        report(&render, a, "bar", PropertyId::Opacity, 8.0)
    );

    // Saving keeps the controls and the instances' values, and the nested compositions read back
    // without a warning.
    let reread = Project::parse(&session.to_json().expect("json")).expect("reread");
    assert!(reread.warnings.is_empty(), "{:?}", reread.warnings);
    assert_eq!(
        reread.compositions["lt"].controls,
        session.project().compositions["lt"].controls
    );
    assert_eq!(
        reread
            .timeline
            .layer("a")
            .map(|l| l.control_overrides.clone()),
        session
            .project()
            .timeline
            .layer("a")
            .map(|l| l.control_overrides.clone())
    );

    // Clearing a value shows the template's own; undo brings the instance's value back.
    session
        .apply(
            command(json!({"op": "setCompositionControlOverride", "itemId": "b",
                           "controlId": "name", "value": null})),
            None,
        )
        .expect("clear");
    let cleared = session.project().clone().for_render();
    assert_eq!(title_text(&cleared, drawn_comp(&cleared, "b")), "Name");
    session.undo(None).expect("undo");
    let restored = session.project().clone().for_render();
    assert_eq!(title_text(&restored, drawn_comp(&restored, "b")), "Bo");
}

#[test]
fn template_controls_refuse_what_they_cannot_promote() {
    let mut session = Session::from_json(&project_json(), 0).expect("project");
    let refused = |session: &mut Session, controls: Value| {
        session
            .apply(
                command(
                    json!({"op": "setCompositionControls", "compositionId": "lt",
                               "controls": controls}),
                ),
                None,
            )
            .expect_err("refused")
            .to_string()
    };
    assert!(
        refused(
            &mut session,
            json!([{"id": "x", "targetItemId": "title", "property": "opacity"}])
        )
        .contains("not a property a template promotes")
    );
    assert!(
        refused(
            &mut session,
            json!([{"id": "x", "targetItemId": "box", "property": "text.text"}])
        )
        .contains("does not have")
    );
    assert!(
        refused(
            &mut session,
            json!([
        {"id": "x", "targetItemId": "title", "property": "text.text"},
        {"id": "x", "targetItemId": "title", "property": "text.color"}])
        )
        .contains("two template controls")
    );
    promote(&mut session);
    let wrong = session
        .apply(
            command(json!({"op": "setCompositionControlOverride", "itemId": "a",
                           "controlId": "accent", "value": true})),
            None,
        )
        .expect_err("a boolean is no colour");
    assert!(wrong.to_string().contains("does not fit"));
    assert_eq!(
        session.undo_depth(Some("lt")),
        1,
        "refused commands leave no history"
    );
}

#[test]
fn expression_controls_are_added_replaced_and_removed() {
    let mut session = Session::from_json(&project_json(), 0).expect("project");
    let controls = |session: &Session| {
        session.project().compositions["lt"]
            .timeline
            .keyframes("ctrl")
            .map(|k| {
                k.controls
                    .iter()
                    .map(|c| (c.id.clone(), c.kind, c.value.clone()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    let apply = |session: &mut Session, json: Value| session.apply(command(json), None);
    let before = controls(&session);
    for (kind, value, expected) in [
        ("point", json!([10, 20]), PropertyValue::Vec2([10.0, 20.0])),
        (
            "point3d",
            json!([1, 2, 3]),
            PropertyValue::Vec3([1.0, 2.0, 3.0]),
        ),
        ("angle", json!(45), PropertyValue::Scalar(45.0)),
        ("checkbox", json!(true), PropertyValue::Bool(true)),
        ("layer", json!("title"), PropertyValue::Enum("title".into())),
        (
            "color",
            json!("#336699"),
            PropertyValue::ColorRgba([0.2, 0.4, 0.6, 1.0]),
        ),
    ] {
        apply(&mut session, json!({"op": "setExpressionControl", "compositionId": "lt",
                                    "itemId": "ctrl", "controlId": kind, "kind": kind, "value": value}))
            .expect(kind);
        let got = controls(&session)
            .into_iter()
            .find(|(id, ..)| id == kind)
            .expect(kind);
        assert_eq!(
            (got.1, got.2),
            (ExpressionControlKind::from_key(kind).unwrap(), expected)
        );
    }
    let refused = apply(
        &mut session,
        json!({"op": "setExpressionControl", "compositionId": "lt",
        "itemId": "ctrl", "controlId": "bad", "kind": "slider", "value": "#ffffff"}),
    )
    .expect_err("a colour is no slider");
    assert!(refused.to_string().contains("does not fit"));
    assert!(
        apply(
            &mut session,
            json!({"op": "setExpressionControl", "compositionId": "lt",
        "itemId": "ctrl", "controlId": "a:b", "kind": "slider", "value": 1})
        )
        .is_err()
    );

    // Keyframes of a control go with it when its kind changes or it is removed.
    apply(
        &mut session,
        json!({"op": "setKeyframe", "compositionId": "lt", "itemId": "ctrl",
        "property": "control:slider:pad", "frame": 0, "value": 10, "easing": "linear"}),
    )
    .expect("keyframe");
    apply(
        &mut session,
        json!({"op": "removeExpressionControl", "compositionId": "lt",
        "itemId": "ctrl", "controlId": "pad"}),
    )
    .expect("remove");
    let k = session.project().compositions["lt"]
        .timeline
        .keyframes("ctrl")
        .unwrap();
    assert!(k.controls.iter().all(|c| c.id != "pad"));
    assert!(k.lanes.is_empty(), "the slider's keyframes went with it");
    session.undo(Some("lt")).expect("undo remove");
    let k = session.project().compositions["lt"]
        .timeline
        .keyframes("ctrl")
        .unwrap();
    assert_eq!(k.lanes.len(), 1);
    while session.undo_depth(Some("lt")) > 0 {
        session.undo(Some("lt")).expect("undo");
    }
    assert_eq!(controls(&session), before);
}

#[test]
fn template_packages_import_with_their_nested_compositions_renamed() {
    let mut source = Session::from_json(&project_json(), 0).expect("project");
    promote(&mut source);
    let package =
        editor_core::project::io::template_package_to_json(source.project(), "lt", "Lower third")
            .expect("package");
    let parsed = editor_core::project::io::parse_template_package(&package).expect("reread");
    assert_eq!(parsed.name, "Lower third");
    assert_eq!(
        parsed
            .compositions
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["lt", "glyph"]
    );

    // The target already has compositions named `lt` and `glyph`.
    let mut target = Session::from_json(&project_json(), 0).expect("target");
    let before = target.project().compositions.len();
    let delta = target
        .apply(
            command(json!({"op": "importTemplatePackage", "packageJson": package})),
            None,
        )
        .expect("import");
    assert_eq!(delta.affected_item_ids, ["lt-2", "glyph-2"]);
    let imported = &target.project().compositions["lt-2"];
    assert_eq!(
        imported.controls,
        source.project().compositions["lt"].controls
    );
    let nests = imported
        .timeline
        .layers()
        .iter()
        .filter_map(|l| match &l.content {
            Content::Composition { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        nests,
        ["glyph-2"],
        "the logo follows its renamed composition"
    );

    // An instance of the imported template draws its own value.
    target
        .apply(
            command(json!({"op": "applyJsonPatch", "patch": {"ops": [{"op": "upsert", "in": "items",
                "value": {"id": "c", "type": "composition", "trackId": "v1", "compositionId": "lt-2",
                          "from": 0, "durationInFrames": 90, "compositionWidth": 1280,
                          "compositionHeight": 720, "sourceStart": 0, "speed": 1,
                          "transform": transform(0.0, 0.0, 1280.0, 720.0)}}]}})),
            None,
        )
        .expect("instance");
    set(&mut target, "c", "name", json!("Imported"));
    let render = target.project().clone().for_render();
    assert_eq!(title_text(&render, drawn_comp(&render, "c")), "Imported");

    for _ in 0..3 {
        target.undo(None).expect("undo");
    }
    assert_eq!(
        target.project().compositions.len(),
        before,
        "undo removes what the import added"
    );
    assert!(!target.project().compositions.contains_key("lt-2"));
}

/// A `sourceText` expression replaces the text and keeps it laid out in the title's font.
#[test]
fn source_text_expressions_keep_the_text_laid_out() {
    let mut json: Value = serde_json::from_str(&project_json()).expect("json");
    let lt = json["timeline"]["compositions"]
        .as_array_mut()
        .and_then(|c| c.iter_mut().find(|c| c["id"] == "lt"))
        .expect("lt");
    lt["keyframes"].as_array_mut().expect("keyframes").push(json!({
        "itemId": "title", "lanes": [],
        "expressions": [ae("sourceText", r#""Size " + thisComp.layer("ctrl").effect("Padding")("Slider")"#)]
    }));
    let project = Project::parse(&json.to_string()).expect("project");
    let scene = Scene::composition(&project, "lt", Some(&Mono)).expect("scene");
    let report = expression_report(&scene, "box", &PropertyId::Width, 0.0, 30.0).expect("width");
    assert_eq!(
        report.value,
        PropertyValue::Scalar(7.0 * 20.0 + 48.0),
        "`Size 24` is 7 characters"
    );
}
