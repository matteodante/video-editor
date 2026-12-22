//! A text has no box to round, so a corner radius on one is ignored. It must never leave a saved
//! project that cannot be opened or drawn again.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::commands::{Command, normalize_command_json};
use editor_core::compose::{Scene, TextFrame, text_frame};
use editor_core::project::{Content, Project};
use editor_core::session::Session;
use editor_core::text::{Font, Measurer};
use serde_json::json;

struct Fixed;
impl Measurer for Fixed {
    fn measure(&self, font: &Font, text: &str, letter_spacing: f64) -> f64 {
        text.chars().count() as f64 * (font.size * 0.6 + letter_spacing)
    }
    fn metrics(&self, font: &Font) -> (f64, f64) {
        (font.size * 0.8, font.size * 0.2)
    }
}

fn project() -> Project {
    let doc = json!({
        "schemaVersion": "2.1",
        "metadata": {"width": 320, "height": 180, "fps": 30},
        "timeline": {
            "tracks": [{"id": "t", "kind": "video", "order": 0, "items": []}],
            "items": [{"id": "a", "type": "text", "trackId": "t", "from": 0, "durationInFrames": 30,
                "text": "Hi", "fontSize": 24, "color": "#ffffff",
                "transform": {"x": 5, "y": 0, "width": 100, "height": 40}}]
        }
    });
    Project::parse(&doc.to_string()).unwrap()
}

fn drawn(p: &Project) -> TextFrame {
    let layer = p.timeline.layer("a").unwrap();
    let Content::Text(style) = &layer.content else {
        panic!("a text layer");
    };
    text_frame(&Scene::root(p), layer, style, 0, &Fixed)
        .expect("draws")
        .expect("visible")
}

#[test]
fn a_rounded_text_saves_opens_and_draws_like_a_plain_one() {
    let plain = drawn(&project());
    for command in [
        json!({"op": "setTransform", "itemId": "a", "transform": {"cornerRadius": 12}}),
        json!({"op": "setKeyframe", "itemId": "a", "property": "cornerRadius", "frame": 0,
               "value": 12, "easing": "linear"}),
    ] {
        let mut session = Session::new(project(), 0);
        let cmd: Command = serde_json::from_value(normalize_command_json(command.clone())).unwrap();
        session.apply(cmd, None).unwrap();
        let saved = session.to_json().unwrap();
        let reopened = Project::parse(&saved).unwrap_or_else(|e| panic!("{command}: {e:?}"));
        assert_eq!(Session::new(reopened.clone(), 0).to_json().unwrap(), saved);
        for p in [session.project(), &reopened] {
            let frame = drawn(p);
            assert_eq!(frame.placement, plain.placement, "{command}");
            assert_eq!(frame.origin, plain.origin, "{command}");
        }
    }
}

#[test]
fn opening_a_rounded_text_says_the_radius_is_ignored() {
    let mut session = Session::new(project(), 0);
    let cmd = json!({"op": "setTransform", "itemId": "a", "transform": {"cornerRadius": 12}});
    session
        .apply(
            serde_json::from_value(normalize_command_json(cmd)).unwrap(),
            None,
        )
        .unwrap();
    let reopened = Project::parse(&session.to_json().unwrap()).unwrap();
    assert!(
        reopened
            .warnings
            .iter()
            .any(|w| w.contains("`cornerRadius` is ignored")),
        "{:?}",
        reopened.warnings
    );
}
