#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Expressions that read each other run nested on one native stack, so the depth cap bounds the
//! whole chain, not each evaluation: a chain of expressions at the chain limit, each recursing as
//! deep as one evaluation may, fails with the evaluator's stack error instead of overflowing the
//! thread. The engine draws and exports on threads spawned with the default stack size (2 MiB), and
//! the tests run there too.
//!
//! Every way one expression runs another carries the depth across: a property read, `toComp`,
//! `sourceRectAtTime` on a text layer whose text has an expression, a read in another composition,
//! and `key()` on a property whose value comes through a link from an expression.
//!
//! An expression that fails runs once per frame while a layer resolves: its readers meet the same
//! error without running it again, whichever of them runs first, and a reader of one that ran out
//! of budget or met a cycle fails as if it had run it.

use editor_core::compose::Scene;
use editor_core::graph::{expression_report, world};
use editor_core::project::Project;
use editor_core::property_registry::PropertyRegistry;
use editor_core::text::{Font, Measurer};
use editor_types::property::PropertyValue;
use serde_json::{Value, json};

/// The stack of a thread spawned with `std::thread::Builder` without `stack_size`: the engine's
/// producer, delivery and export threads.
const ENGINE_STACK: usize = 2 << 20;
/// How many expressions one expression may read through (`graph.rs`), so the chain below has this
/// many evaluations nested.
const CHAIN: usize = 8;
const STACK_ERROR: &str = "RangeError: Maximum call stack size exceeded";
const FPS: f64 = 30.0;

/// Every character is half the font size wide.
struct Mono;

impl Measurer for Mono {
    fn measure(&self, font: &Font, text: &str, letter_spacing: f64) -> f64 {
        text.chars().count() as f64 * (font.size * 0.5 + letter_spacing)
    }

    fn metrics(&self, font: &Font) -> (f64, f64) {
        (font.size * 0.8, font.size * 0.2)
    }
}

fn on_engine_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(ENGINE_STACK)
        .spawn(f)
        .expect("spawn")
        .join()
        .expect("the evaluation thread")
}

fn transform() -> Value {
    json!({"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1})
}

fn shape(id: &str) -> Value {
    json!({"id": id, "type": "shape", "trackId": format!("t-{id}"), "from": 0,
           "durationInFrames": 30, "shapeType": "rectangle", "fillColor": "#ffffff",
           "transform": transform()})
}

fn text(id: &str) -> Value {
    json!({"id": id, "type": "text", "trackId": format!("t-{id}"), "from": 0,
           "durationInFrames": 30, "text": "Title", "fontFamily": "Inter", "fontSize": 40,
           "color": "#ffffff", "transform": transform()})
}

fn ae(target: &str, source: &str) -> Value {
    json!({"type": "expression", "targetProperty": target, "source": source, "enabled": true,
           "language": "ae"})
}

fn timeline(items: &[Value], keyframes: Vec<Value>) -> Value {
    let tracks: Vec<Value> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            json!({"id": item["trackId"], "kind": "video", "order": i, "visible": true,
                   "items": []})
        })
        .collect();
    json!({"tracks": tracks, "items": items, "transitions": [], "keyframes": keyframes})
}

fn project(root: Value, compositions: Vec<Value>) -> String {
    let mut root = root;
    root["compositions"] = Value::Array(compositions);
    json!({"schemaVersion": "2.1", "id": "p", "name": "p",
           "metadata": {"width": 1280, "height": 720, "fps": FPS}, "timeline": root})
    .to_string()
}

fn parse(json: &str) -> Project {
    let p = Project::parse(json).expect("the project parses");
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    p
}

/// `f(n)` recurses `n` calls, each 30 unary minuses deep, and returns `read` from the deepest one.
fn deep(n: u32, read: &str) -> String {
    let (open, close) = ("-(".repeat(30), ")".repeat(30));
    format!("function f(n) {{ return n <= 0 ? {read} : {open}f(n - 1){close} }} f({n})")
}

/// `item`'s `property` at frame 0 as the editor reports it: the value, or the error.
fn report(json: &str, item: &str, property: &str) -> Result<PropertyValue, String> {
    let p = parse(json);
    let scene = Scene::root(&p).measured(Some(&Mono));
    let property = PropertyRegistry::parse_id(property).expect("a property");
    let r = expression_report(&scene, item, &property, 0.0, FPS).expect("an expression");
    match r.error {
        Some(e) => Err(e.message),
        None => Ok(r.value),
    }
}

/// The largest `n` for which `json(n)` evaluates `item.property` without an error: the deepest
/// recursion one evaluation allows with that read at its bottom.
fn deepest(json: impl Fn(u32) -> String, item: &str, property: &str) -> u32 {
    assert!(
        report(&json(0), item, property).is_ok(),
        "{item}.{property} fails at depth 0"
    );
    let (mut ok, mut fails) = (0, 64);
    assert!(report(&json(fails), item, property).is_err());
    while fails - ok > 1 {
        let mid = (ok + fails) / 2;
        if report(&json(mid), item, property).is_ok() {
            ok = mid;
        } else {
            fails = mid;
        }
    }
    assert!(ok >= 8, "only {ok} calls fit");
    ok
}

/// `l1` .. `l8` each recurse `n` calls deep and read the next one's rotation from the bottom;
/// `l9` is still.
fn chain(n: u32, links: usize) -> String {
    let items: Vec<Value> = (1..=links + 1).map(|k| shape(&format!("l{k}"))).collect();
    let keyframes = (1..=links)
        .map(|k| {
            let read = format!("thisComp.layer(\"l{}\").transform.rotation", k + 1);
            json!({"itemId": format!("l{k}"), "lanes": [], "links": [],
                   "expressions": [ae("rotation", &deep(n, &read))]})
        })
        .collect();
    project(timeline(&items, keyframes), Vec::new())
}

#[test]
fn a_chain_of_expressions_each_at_the_depth_cap_stops_with_a_stack_error() {
    on_engine_stack(|| {
        let n = deepest(|n| chain(n, 1), "l1", "rotation");
        let json = chain(n, CHAIN);
        // Each one alone fits: the last link reads a still layer.
        let last = format!("l{CHAIN}");
        assert!(report(&json, &last, "rotation").is_ok());
        assert_eq!(
            report(&json, "l1", "rotation"),
            Err(STACK_ERROR.to_owned()),
            "the chain runs on one stack"
        );
        // Drawing the layer reads the same chain: it draws with its rotation before the expression.
        let p = parse(&json);
        let drawn = world(&Scene::root(&p), "l1", 0.0, FPS).expect("l1 draws");
        assert_eq!(drawn.rotation, 0.0);
    });
}

/// How `a`'s expression runs another one.
#[derive(Clone, Copy, Debug)]
enum Hop {
    Value,
    ToComp,
    SourceRect,
    OtherComposition,
    LinkedKey,
}

/// `a` recurses `n` calls, then reads through `kind` a layer whose expression recurses `b_depth`
/// calls (no expression with `None`).
fn hop(kind: Hop, n: u32, b_depth: Option<u32>) -> String {
    let b_expression = |target: &str, value: &str| -> Vec<Value> {
        match b_depth {
            Some(d) => vec![ae(
                target,
                &format!("function g(n) {{ return n <= 0 ? {value} : g(n - 1) }} g({d})"),
            )],
            None => Vec::new(),
        }
    };
    let a = |read: &str| {
        json!({"itemId": "a", "lanes": [], "links": [],
               "expressions": [ae("rotation", &deep(n, read))]})
    };
    match kind {
        Hop::Value | Hop::ToComp => {
            let read = match kind {
                Hop::Value => "thisComp.layer(\"b\").transform.rotation",
                _ => "thisComp.layer(\"b\").toComp([0, 0])[0]",
            };
            let b = json!({"itemId": "b", "lanes": [], "links": [],
                           "expressions": b_expression("rotation", "90")});
            project(
                timeline(&[shape("a"), shape("b")], vec![a(read), b]),
                Vec::new(),
            )
        }
        Hop::SourceRect => {
            let b = json!({"itemId": "b", "lanes": [], "links": [],
                           "expressions": b_expression("fontSize", "80")});
            let read = "thisComp.layer(\"b\").sourceRectAtTime().width";
            project(
                timeline(&[shape("a"), text("b")], vec![a(read), b]),
                Vec::new(),
            )
        }
        Hop::OtherComposition => {
            let b = json!({"itemId": "b", "lanes": [], "links": [],
                           "expressions": b_expression("rotation", "90")});
            let mut inner = timeline(&[shape("b")], vec![b]);
            let fields = json!({"id": "inner", "name": "Inner", "fps": FPS, "width": 640,
                                "height": 360, "durationInFrames": 30});
            for (k, v) in fields.as_object().expect("fields") {
                inner[k] = v.clone();
            }
            let read = "comp(\"inner\").layer(\"b\").transform.rotation";
            project(timeline(&[shape("a")], vec![a(read)]), vec![inner])
        }
        Hop::LinkedKey => {
            // `b` is keyed through `x` and takes its position from `c`'s, which an expression sets.
            let b = json!({"itemId": "b", "links": [
                    {"type": "link", "targetProperty": "position", "sourceItemId": "c",
                     "sourceProperty": "position", "enabled": true}],
                "lanes": [{"property": "x", "keyframes": [
                    {"frame": 0, "value": 0, "easing": "linear"},
                    {"frame": 10, "value": 50, "easing": "linear"}]}],
                "expressions": []});
            let c = json!({"itemId": "c", "lanes": [], "links": [],
                           "expressions": b_expression("position", "[400, 300]")});
            let read = "thisComp.layer(\"b\").transform.position.key(1).value[0]";
            project(
                timeline(&[shape("a"), shape("b"), shape("c")], vec![a(read), b, c]),
                Vec::new(),
            )
        }
    }
}

fn carries_the_depth(kind: Hop) {
    on_engine_stack(move || {
        // The read really runs `b`'s expression: what `a` reads differs without it.
        let with = report(&hop(kind, 0, Some(40)), "a", "rotation");
        let without = report(&hop(kind, 0, None), "a", "rotation");
        assert!(
            with.is_ok() && without.is_ok(),
            "{kind:?}: {with:?} {without:?}"
        );
        assert_ne!(
            with, without,
            "{kind:?}: the read does not run b's expression"
        );
        // `a` as deep as it may go when `b` costs one call; then `b` recursing 40 calls is past
        // the cap for the two together.
        let n = deepest(|n| hop(kind, n, Some(0)), "a", "rotation");
        assert_eq!(
            report(&hop(kind, n, Some(40)), "a", "rotation"),
            Err(STACK_ERROR.to_owned()),
            "{kind:?}: a at {n} calls, then b at 40"
        );
    });
}

#[test]
fn a_property_read_carries_the_depth() {
    carries_the_depth(Hop::Value);
}

#[test]
fn to_comp_carries_the_depth() {
    carries_the_depth(Hop::ToComp);
}

#[test]
fn source_rect_at_time_carries_the_depth() {
    carries_the_depth(Hop::SourceRect);
}

#[test]
fn a_read_in_another_composition_carries_the_depth() {
    carries_the_depth(Hop::OtherComposition);
}

#[test]
fn key_on_a_linked_property_carries_the_depth() {
    carries_the_depth(Hop::LinkedKey);
}

const BUDGET_ERROR: &str = "RangeError: the expression ran past its operation budget";

/// Layer `l` with `rotation` and `opacity` expressions (`local` resolves rotation first), and a
/// still layer `m` with an optional rotation expression.
fn pair(rotation: &str, opacity: &str, m_rotation: Option<&str>) -> String {
    let mut keyframes = vec![json!({"itemId": "l", "lanes": [], "links": [],
        "expressions": [ae("rotation", rotation), ae("opacity", opacity)]})];
    if let Some(m) = m_rotation {
        keyframes.push(json!({"itemId": "m", "lanes": [], "links": [],
            "expressions": [ae("rotation", m)]}));
    }
    project(timeline(&[shape("l"), shape("m")], keyframes), Vec::new())
}

/// `l` as drawn at frame 0: its rotation and opacity.
fn drawn(json: &str) -> (f64, f64) {
    let p = parse(json);
    let t = world(&Scene::root(&p), "l", 0.0, FPS).expect("l draws");
    (t.rotation, t.opacity)
}

/// An expression that spends `n` loop iterations, then throws.
fn costly_failure(n: u32) -> String {
    format!("for (var i = 0; i < {n}; i++) {{}} throw 'broken'")
}

/// The most loop iterations [`costly_failure`] runs within the operation budget: it then fails
/// with its own error, not the budget's.
fn most_iterations() -> u32 {
    let fails_alone = |n: u32| {
        report(&pair(&costly_failure(n), "50", None), "l", "rotation")
            == Err("Error: broken".to_owned())
    };
    let (mut ok, mut over) = (1_000, 1_000_000);
    assert!(fails_alone(ok) && !fails_alone(over));
    while over - ok > 1_000 {
        let mid = (ok + over) / 2;
        if fails_alone(mid) {
            ok = mid;
        } else {
            over = mid;
        }
    }
    ok
}

/// Reads `property` twice, works on (past the budget if the reads ran out of it), returns 40.
fn twice(property: &str) -> String {
    format!(
        "var a = {property}.value; var b = {property}.value; for (var i = 0; i < 100; i++) {{}} 40"
    )
}

#[test]
fn a_failed_expression_runs_once_for_all_its_readers_in_either_order() {
    // Three quarters of the budget: once fits, twice does not.
    let failing = costly_failure(most_iterations() / 4 * 3);
    // The failing expression first, then a reader that reads it twice: running it twice would
    // spend the reader's whole budget.
    let first = pair(&failing, &twice("transform.rotation"), None);
    assert_eq!(
        report(&first, "l", "rotation"),
        Err("Error: broken".to_owned())
    );
    assert_eq!(
        drawn(&first),
        (0.0, 0.4),
        "the reader meets the error without running it"
    );
    // The reader first: the error it meets the first time is the one the second read meets.
    let reader_first = pair(&twice("transform.opacity"), &failing, None);
    assert_eq!(drawn(&reader_first), (40.0, 1.0));
    assert_eq!(
        report(&reader_first, "l", "rotation"),
        Ok(PropertyValue::Scalar(40.0))
    );
}

#[test]
fn a_reader_that_works_on_after_reading_an_expression_out_of_budget_runs_out_too() {
    let reader =
        |read: &str| format!("var v = {read}.value; for (var i = 0; i < 100; i++) {{}} 40");
    for (json, reader) in [
        (
            pair("while (true) {}", &reader("transform.rotation"), None),
            "opacity",
        ),
        (
            pair(&reader("transform.opacity"), "while (true) {}", None),
            "rotation",
        ),
    ] {
        assert_eq!(drawn(&json), (0.0, 1.0), "both fall back");
        assert_eq!(report(&json, "l", reader), Err(BUDGET_ERROR.to_owned()));
    }
}

#[test]
fn a_reader_of_an_expression_in_a_cycle_meets_the_cycle() {
    // `l.rotation` and `m.rotation` read each other; `l.opacity` reads `l.rotation`, which
    // already failed when `local` resolved it.
    let json = pair(
        "thisComp.layer(\"m\").transform.rotation + 1",
        "transform.rotation + 10",
        Some("thisComp.layer(\"l\").transform.rotation + 2"),
    );
    assert_eq!(drawn(&json), (0.0, 1.0), "both fall back");
    let cycle = Err("ReferenceError: expressions read each other in a cycle".to_owned());
    assert_eq!(report(&json, "l", "rotation"), cycle);
    assert_eq!(report(&json, "l", "opacity"), cycle);
}

#[test]
fn an_expression_a_legacy_expression_reads_runs_with_the_whole_budget() {
    // `l.rotation` in the 0.1.11 language (no `language`) reads `m.rotation`, whose expression
    // spends more than one batch of operations.
    let mut legacy = ae("rotation", "prop(\"m\", \"rotation\") + 1");
    legacy
        .as_object_mut()
        .expect("an expression")
        .remove("language");
    let keyframes = vec![
        json!({"itemId": "l", "lanes": [], "links": [], "expressions": [legacy]}),
        json!({"itemId": "m", "lanes": [], "links": [], "expressions": [ae(
            "rotation",
            "var s = 0; for (var i = 0; i < 10; i++) { s += i } s"
        )]}),
    ];
    let json = project(timeline(&[shape("l"), shape("m")], keyframes), Vec::new());
    assert_eq!(drawn(&json).0, 46.0);
}
