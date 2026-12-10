//! Behaviour tests for the expression engine against a mock project.
//!
//! The mock has a 1920x1080 composition at 30 fps holding three layers and a 1000x500 one at
//! 25 fps holding one. Keyed properties interpolate linearly between keys and hold outside them.

use std::rc::Rc;

use editor_types::property::{ExpressionControlKind, PropertyId, PropertyValue};
use proptest::prelude::*;

use super::*;

#[derive(Clone)]
enum Track {
    Fixed(PropertyValue),
    Keys(Vec<Key>),
}

struct MockLayer {
    comp: Option<&'static str>,
    id: &'static str,
    info: LayerInfo,
    props: Vec<(String, Track)>,
    effects: Vec<EffectInfo>,
    rect: Option<[f64; 4]>,
    affine: Option<[f64; 6]>,
}

struct MockHost {
    comps: Vec<(Option<&'static str>, CompInfo)>,
    layers: Vec<MockLayer>,
    budget: u64,
    spent: u64,
    /// Every value read: layer item, registry key, frame, pre-expression.
    reads: Vec<(String, String, f64, bool)>,
    rect_calls: Vec<bool>,
}

fn control(kind: ExpressionControlKind, id: &str) -> PropertyId {
    PropertyId::ExpressionControl {
        kind,
        control_id: id.to_owned(),
    }
}

fn registry(key: &str) -> Option<PropertyId> {
    Some(match key {
        "x" => PropertyId::X,
        "y" => PropertyId::Y,
        "position" => PropertyId::Position,
        "anchor" => PropertyId::Anchor,
        "scale" => PropertyId::Scale,
        "rotation" => PropertyId::Rotation,
        "opacity" => PropertyId::Opacity,
        "orientation" => PropertyId::Orientation,
        "fontSize" => PropertyId::FontSize,
        "sourceText" => PropertyId::SourceText,
        "textColor" => PropertyId::TextColor,
        "maskPath" => PropertyId::MaskPath,
        _ => {
            let (kind, id) = key.strip_prefix("control:")?.split_once(':')?;
            control(ExpressionControlKind::from_key(kind)?, id)
        }
    })
}

fn key_of(id: &PropertyId) -> String {
    match id {
        PropertyId::X => "x".to_owned(),
        PropertyId::Y => "y".to_owned(),
        PropertyId::Position => "position".to_owned(),
        PropertyId::Anchor => "anchor".to_owned(),
        PropertyId::Scale => "scale".to_owned(),
        PropertyId::Rotation => "rotation".to_owned(),
        PropertyId::Opacity => "opacity".to_owned(),
        PropertyId::Orientation => "orientation".to_owned(),
        PropertyId::FontSize => "fontSize".to_owned(),
        PropertyId::SourceText => "sourceText".to_owned(),
        PropertyId::TextColor => "textColor".to_owned(),
        PropertyId::MaskPath => "maskPath".to_owned(),
        PropertyId::ExpressionControl { kind, control_id } => {
            format!("control:{}:{control_id}", kind.key())
        }
        other => format!("{other:?}"),
    }
}

fn lerp(a: &PropertyValue, b: &PropertyValue, u: f64) -> PropertyValue {
    let mix = |p: f64, q: f64| p + (q - p) * u;
    match (a, b) {
        (PropertyValue::Scalar(p), PropertyValue::Scalar(q)) => PropertyValue::Scalar(mix(*p, *q)),
        (PropertyValue::Vec2(p), PropertyValue::Vec2(q)) => {
            PropertyValue::Vec2([mix(p[0], q[0]), mix(p[1], q[1])])
        }
        _ => {
            if u < 1.0 {
                a.clone()
            } else {
                b.clone()
            }
        }
    }
}

fn sample(track: &Track, frame: f64) -> PropertyValue {
    match track {
        Track::Fixed(v) => v.clone(),
        Track::Keys(keys) => {
            let first = &keys[0];
            if frame <= first.frame {
                return first.value.clone();
            }
            for pair in keys.windows(2) {
                let (a, b) = (&pair[0], &pair[1]);
                if frame <= b.frame {
                    return lerp(&a.value, &b.value, (frame - a.frame) / (b.frame - a.frame));
                }
            }
            keys[keys.len() - 1].value.clone()
        }
    }
}

fn keys(points: &[(f64, f64)]) -> Track {
    Track::Keys(
        points
            .iter()
            .map(|&(frame, v)| Key {
                frame,
                value: PropertyValue::Scalar(v),
            })
            .collect(),
    )
}

fn fixed(v: PropertyValue) -> Track {
    Track::Fixed(v)
}

fn layer_info(
    name: &str,
    index: usize,
    width: f64,
    height: f64,
    parent: Option<&str>,
) -> LayerInfo {
    LayerInfo {
        name: name.to_owned(),
        index,
        in_frame: 0.0,
        out_frame: 300.0,
        start_frame: 0.0,
        width,
        height,
        parent: parent.map(Rc::from),
    }
}

fn effect(name: &str, params: &[(&str, PropertyId)]) -> EffectInfo {
    EffectInfo {
        name: name.to_owned(),
        params: params
            .iter()
            .map(|(n, id)| ((*n).to_owned(), id.clone()))
            .collect(),
    }
}

impl MockHost {
    fn new() -> Self {
        use ExpressionControlKind as K;
        let self_layer = MockLayer {
            comp: None,
            id: "self",
            info: layer_info("Self Layer", 1, 400.0, 200.0, Some("parent")),
            props: vec![
                (
                    "rotation".into(),
                    keys(&[(0.0, 0.0), (30.0, 100.0), (60.0, 50.0)]),
                ),
                ("position".into(), fixed(PropertyValue::Vec2([10.0, -20.0]))),
                ("x".into(), fixed(PropertyValue::Scalar(5.0))),
                ("y".into(), fixed(PropertyValue::Scalar(-5.0))),
                ("opacity".into(), fixed(PropertyValue::Scalar(0.5))),
                ("scale".into(), fixed(PropertyValue::Vec2([100.0, 100.0]))),
                (
                    "sourceText".into(),
                    fixed(PropertyValue::Text("Hello World".into())),
                ),
                (
                    "control:slider:amount".into(),
                    fixed(PropertyValue::Scalar(42.0)),
                ),
                (
                    "control:point:pt".into(),
                    fixed(PropertyValue::Vec2([3.0, 4.0])),
                ),
                (
                    "control:point3d:p3".into(),
                    fixed(PropertyValue::Vec3([1.0, 2.0, 3.0])),
                ),
                (
                    "control:angle:ang".into(),
                    fixed(PropertyValue::Scalar(90.0)),
                ),
                (
                    "control:checkbox:on".into(),
                    fixed(PropertyValue::Bool(true)),
                ),
                (
                    "control:color:accent".into(),
                    fixed(PropertyValue::ColorRgba([1.0, 0.5, 0.0, 1.0])),
                ),
                (
                    "control:layer:target".into(),
                    fixed(PropertyValue::Enum("title".into())),
                ),
                (
                    "control:layer:none".into(),
                    fixed(PropertyValue::Enum(String::new())),
                ),
            ],
            effects: vec![
                effect("Amount", &[("Slider", control(K::Slider, "amount"))]),
                effect("Point", &[("Point", control(K::Point, "pt"))]),
                effect("P3", &[("3D Point", control(K::Point3D, "p3"))]),
                effect("Angle", &[("Angle", control(K::Angle, "ang"))]),
                effect("Check", &[("Checkbox", control(K::Checkbox, "on"))]),
                effect("Accent", &[("Color", control(K::Color, "accent"))]),
                effect("Target", &[("Layer", control(K::Layer, "target"))]),
                effect("Nobody", &[("Layer", control(K::Layer, "none"))]),
            ],
            rect: Some([0.0, 10.0, 400.0, 180.0]),
            affine: Some([2.0, 0.0, 0.0, 2.0, 100.0, 50.0]),
        };
        let title = MockLayer {
            comp: None,
            id: "title",
            info: layer_info("Title", 2, 800.0, 100.0, None),
            props: vec![
                ("position".into(), fixed(PropertyValue::Vec2([0.0, 0.0]))),
                ("fontSize".into(), fixed(PropertyValue::Scalar(48.0))),
                (
                    "sourceText".into(),
                    fixed(PropertyValue::Text("Title Text".into())),
                ),
                ("rotation".into(), keys(&[(0.0, 0.0), (30.0, 30.0)])),
            ],
            effects: Vec::new(),
            rect: Some([5.0, -40.0, 300.0, 80.0]),
            affine: None,
        };
        let parent = MockLayer {
            comp: None,
            id: "parent",
            info: layer_info("Parent", 3, 100.0, 100.0, None),
            props: vec![("position".into(), fixed(PropertyValue::Vec2([0.0, 0.0])))],
            effects: Vec::new(),
            rect: None,
            affine: Some([0.0; 6]),
        };
        let logo = MockLayer {
            comp: Some("other"),
            id: "logo",
            info: layer_info("Logo", 1, 50.0, 50.0, None),
            props: vec![
                ("position".into(), fixed(PropertyValue::Vec2([0.0, 0.0]))),
                ("rotation".into(), keys(&[(0.0, 0.0), (25.0, 10.0)])),
            ],
            effects: Vec::new(),
            rect: None,
            affine: None,
        };
        MockHost {
            comps: vec![
                (
                    None,
                    CompInfo {
                        name: "Main".into(),
                        width: 1920.0,
                        height: 1080.0,
                        fps: 30.0,
                        duration_frames: 300.0,
                        num_layers: 3,
                    },
                ),
                (
                    Some("other"),
                    CompInfo {
                        name: "Other".into(),
                        width: 1000.0,
                        height: 500.0,
                        fps: 25.0,
                        duration_frames: 250.0,
                        num_layers: 1,
                    },
                ),
            ],
            layers: vec![self_layer, title, parent, logo],
            budget: MAX_OPERATIONS,
            spent: 0,
            reads: Vec::new(),
            rect_calls: Vec::new(),
        }
    }

    fn find(&self, layer: &LayerRef) -> Option<&MockLayer> {
        self.layers
            .iter()
            .find(|l| l.comp == layer.comp.as_deref() && l.id == &*layer.item)
    }

    fn track(&self, item: &str, id: &PropertyId) -> Option<&Track> {
        let layer = self
            .layers
            .iter()
            .find(|l| l.comp.is_none() && l.id == item)?;
        let key = key_of(id);
        layer.props.iter().find(|(k, _)| *k == key).map(|(_, t)| t)
    }

    /// The input value of the `self` layer's property at `frame` (a neutral value of the
    /// property's kind when the mock does not have it).
    fn input_value(&self, id: &PropertyId, frame: f64) -> PropertyValue {
        use editor_types::property::PropertyKind as K;
        match self.track("self", id) {
            Some(track) => sample(track, frame),
            None => match id.kind() {
                K::Scalar => PropertyValue::Scalar(0.0),
                K::Vec2 => PropertyValue::Vec2([0.0; 2]),
                K::Vec3 => PropertyValue::Vec3([0.0; 3]),
                K::ColorRgba => PropertyValue::ColorRgba([0.0; 4]),
                K::Path => PropertyValue::Path(Vec::new()),
                K::Bool => PropertyValue::Bool(false),
                K::Enum => PropertyValue::Enum(String::new()),
                K::Text => PropertyValue::Text(String::new()),
            },
        }
    }
}

impl Host for MockHost {
    fn charge(&mut self, operations: u64) -> bool {
        self.spent += operations;
        self.spent <= self.budget
    }

    fn comp(&mut self, comp: Option<&str>) -> Option<CompInfo> {
        self.comps
            .iter()
            .find(|(c, _)| *c == comp)
            .map(|(_, info)| info.clone())
    }

    fn layer_id(&mut self, comp: Option<&str>, key: Lookup<'_>) -> Option<Rc<str>> {
        self.layers
            .iter()
            .filter(|l| l.comp == comp)
            .find(|l| match key {
                Lookup::Name(n) => l.id == n || l.info.name == n,
                Lookup::Index(i) => l.info.index == i,
            })
            .map(|l| Rc::from(l.id))
    }

    fn layer(&mut self, layer: &LayerRef) -> Option<LayerInfo> {
        self.find(layer).map(|l| l.info.clone())
    }

    fn value(
        &mut self,
        layer: &LayerRef,
        property: &PropertyId,
        frame: f64,
        pre_expression: bool,
    ) -> Result<PropertyValue, String> {
        let key = key_of(property);
        self.reads
            .push((layer.item.to_string(), key.clone(), frame, pre_expression));
        let found = self.find(layer).ok_or("ReferenceError: no such layer")?;
        let track = found
            .props
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, t)| t)
            .ok_or_else(|| format!("ReferenceError: the layer has no property {key}"))?;
        Ok(sample(track, frame))
    }

    fn keys(&mut self, layer: &LayerRef, property: &PropertyId) -> Vec<Key> {
        let key = key_of(property);
        match self
            .find(layer)
            .and_then(|l| l.props.iter().find(|(k, _)| *k == key))
        {
            Some((_, Track::Keys(keys))) => keys.clone(),
            _ => Vec::new(),
        }
    }

    fn effect(&mut self, layer: &LayerRef, key: Lookup<'_>) -> Option<EffectInfo> {
        let layer = self.find(layer)?;
        match key {
            Lookup::Name(n) => layer.effects.iter().find(|e| e.name == n).cloned(),
            Lookup::Index(i) => layer.effects.get(i.checked_sub(1)?).cloned(),
        }
    }

    fn source_rect(
        &mut self,
        layer: &LayerRef,
        _frame: f64,
        include_extents: bool,
    ) -> Option<[f64; 4]> {
        self.rect_calls.push(include_extents);
        self.find(layer)?.rect
    }

    fn layer_to_comp(&mut self, layer: &LayerRef, _frame: f64) -> Option<[f64; 6]> {
        self.find(layer)?.affine
    }

    fn property_id(&mut self, key: &str) -> Option<PropertyId> {
        registry(key)
    }

    fn property_key(&mut self, property: &PropertyId) -> String {
        key_of(property)
    }
}

// ---- helpers ----

fn eval_with(
    host: &mut MockHost,
    program: &Program,
    id: &PropertyId,
    frame: f64,
) -> Result<PropertyValue, Diagnostic> {
    let value = host.input_value(id, frame);
    program.evaluate(
        host,
        &Input {
            layer: Rc::from("self"),
            property: id,
            frame,
            value: &value,
        },
    )
}

fn eval_on(src: &str, id: &PropertyId, frame: f64) -> Result<PropertyValue, Diagnostic> {
    let program = Program::compile(src)?;
    eval_with(&mut MockHost::new(), &program, id, frame)
}

fn num_at(src: &str, frame: f64) -> f64 {
    match eval_on(src, &PropertyId::Rotation, frame) {
        Ok(PropertyValue::Scalar(x)) => x,
        other => panic!("{src}: {other:?}"),
    }
}

fn num(src: &str) -> f64 {
    num_at(src, 0.0)
}

fn text(src: &str) -> String {
    match eval_on(src, &PropertyId::SourceText, 0.0) {
        Ok(PropertyValue::Text(s)) => s,
        other => panic!("{src}: {other:?}"),
    }
}

fn error_at(src: &str, frame: f64) -> Diagnostic {
    match eval_on(src, &PropertyId::Rotation, frame) {
        Err(d) => d,
        Ok(v) => panic!("{src}: expected an error, got {v:?}"),
    }
}

fn error(src: &str) -> String {
    error_at(src, 0.0).message
}

fn compile_error(src: &str) -> Diagnostic {
    match Program::compile(src) {
        Err(d) => d,
        Ok(_) => panic!("{src}: expected a compile error"),
    }
}

#[track_caller]
fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-9 * expected.abs().max(1.0),
        "{actual} != {expected}"
    );
}

fn diag(message: &str, line: u32, column: u32, start: u32, end: u32) -> Diagnostic {
    Diagnostic {
        message: message.to_owned(),
        line,
        column,
        start,
        end,
    }
}

// ---- compile errors ----

#[test]
fn syntax_errors_carry_line_column_and_utf16_span() {
    assert_eq!(
        compile_error("var a = 1;\nvar b = @;"),
        diag("SyntaxError: Invalid or unexpected token", 2, 9, 19, 20)
    );
    // The emoji is two UTF-16 units, so `@` sits at unit 7.
    assert_eq!(
        compile_error("'\u{1F600}' + @"),
        diag("SyntaxError: Invalid or unexpected token", 1, 8, 7, 8)
    );
    assert_eq!(
        compile_error("x = 1;\r\n  new Foo()"),
        diag(
            "SyntaxError: 'new' is not supported in expressions",
            2,
            3,
            10,
            13
        )
    );
    let unterminated = compile_error("var s = 1;\nvar t = 'abc");
    assert_eq!(
        unterminated.message,
        "SyntaxError: unterminated string literal"
    );
    assert_eq!((unterminated.line, unterminated.column), (2, 9));
    assert_eq!(unterminated.start, 19);
    assert!(
        compile_error("a = 1 b = 2")
            .message
            .starts_with("SyntaxError")
    );
    assert!(compile_error("1 +").message.starts_with("SyntaxError"));
    assert!(compile_error("`x`").message.contains("template literals"));
    assert!(
        compile_error("/ab/.test(x)")
            .message
            .starts_with("SyntaxError")
    );
    assert!(
        compile_error("let a = 1; let a = 2;")
            .message
            .contains("already been declared")
    );
    assert!(compile_error("break;").message.starts_with("SyntaxError"));
}

#[test]
fn sources_longer_than_the_limit_do_not_compile() {
    let src = format!("1{}", " ".repeat(MAX_SOURCE_UNITS));
    assert!(compile_error(&src).message.starts_with("SyntaxError"));
    let fits = format!("1{}", " ".repeat(MAX_SOURCE_UNITS - 1));
    assert!(Program::compile(&fits).is_ok());
}

#[test]
fn deep_nesting_is_a_syntax_error_not_a_stack_overflow() {
    for src in [
        format!("{}1{}", "(".repeat(10_000), ")".repeat(10_000)),
        format!("{}1{}", "[".repeat(10_000), "]".repeat(10_000)),
        format!("{}1", "-".repeat(10_000)),
        format!("{}1", "!".repeat(10_000)),
        format!("x{}", ".y".repeat(10_000)),
        format!("{}1", "if (1) ".repeat(10_000)),
        format!("{}1{}", "{".repeat(10_000), "}".repeat(10_000)),
        format!("{}1", "f(".repeat(10_000)),
        format!("{}1", "a = ".repeat(10_000)),
        format!("{}1", "x => ".repeat(10_000)),
        format!("{}1", "function f() { ".repeat(10_000)),
        format!("{}1", "(() => { return ".repeat(10_000)),
        format!("{}1", "({ a: ".repeat(10_000)),
        format!("{}1", "[(".repeat(10_000)),
        format!("{}1", "try { ".repeat(10_000)),
        format!("{}1", "switch (1) { case 1: ".repeat(10_000)),
        format!("{}1", "for (;;) ".repeat(10_000)),
        format!("{}1", "1 ? ".repeat(10_000)),
    ] {
        let d = compile_error(&src);
        assert!(d.message.starts_with("SyntaxError"), "{}", d.message);
    }
    // An error inside an arrow body nested in a loop leaves the parser consistent.
    for src in [
        "do { x => ++ } while (x < 3)",
        "while (1) { x => } ",
        "for (;;) x => { break }",
    ] {
        let d = compile_error(src);
        assert!(d.message.starts_with("SyntaxError"), "{src}: {}", d.message);
    }
    // Long flat chains are not nesting.
    assert_eq!(num(&format!("0{}", " + 1".repeat(10_000))), 10_000.0);
    assert_eq!(num(&format!("1{}", " && 1".repeat(10_000))), 1.0);
}

#[test]
fn deep_and_cyclic_data_do_not_recurse_unboundedly() {
    let setup = "var a = []; for (var i = 0; i < 20000; i++) a = [a]; var c = [1]; c[0] = c; ";
    for tail in [
        "('' + a + c).length",
        "String(a).length + c.join('-').length",
        "(a == 1) + (c == 1) + (c < 1) + Number(a) + Number(c)",
        "[a, c, a].sort().length + a.concat(c).length",
    ] {
        let x = num(&format!("{setup}{tail}"));
        assert!(x.is_finite(), "{tail}: {x}");
    }
    assert_eq!(
        error(&format!("{setup}c")),
        "TypeError: the result must be a number, not an array"
    );
}

// ---- completion values and statements ----

#[test]
fn the_result_is_the_completion_value() {
    assert_eq!(num_at("if (time > 1) { 100 } else { 0 }", 60.0), 100.0);
    assert_eq!(num_at("if (time > 1) { 100 } else { 0 }", 0.0), 0.0);
    assert_eq!(num("var x = 5; x * 2"), 10.0);
    assert_eq!(num("3; var y = 4;"), 3.0);
    assert_eq!(
        num("var s = 0; for (var i = 0; i < 10; i++) { s += i } s"),
        45.0
    );
    assert_eq!(num("for (const v of [1, 2, 3]) { v * 2 }"), 6.0);
    assert_eq!(num("var i = 0; while (i < 5) i++; i"), 5.0);
    assert_eq!(num("var i = 10; do { i++ } while (i < 5); i"), 11.0);
    assert_eq!(num("return 5; 6"), 5.0);
    assert_eq!(
        num("switch (2) { case 1: 10; break; case 2: 20; case 3: 30; break; default: 40 }"),
        30.0
    );
    assert_eq!(num("switch ('z') { case 'a': 1; break; default: 7 }"), 7.0);
    assert_eq!(num("var n = 0; for (;;) { n++; if (n > 3) break; } n"), 4.0);
    assert_eq!(
        num("var n = 0; for (var i = 0; i < 6; i++) { if (i % 2) continue; n += i } n"),
        6.0
    );
}

#[test]
fn no_completion_value_returns_the_input_value() {
    // The rotation is keyed 0 -> 100 over frames 0..30.
    assert_eq!(num_at("", 15.0), 50.0);
    assert_eq!(num_at("// nothing", 15.0), 50.0);
    assert_eq!(num_at("var x = 5;", 15.0), 50.0);
    assert_eq!(num_at("function f() { return 1 }", 15.0), 50.0);
}

#[test]
fn variables_functions_and_closures() {
    assert_eq!(num("x = 3; var x; x + 1"), 4.0);
    assert_eq!(
        num("function f() { return g() } function g() { return 7 } f()"),
        7.0
    );
    assert_eq!(
        num(
            "function counter() { var n = 0; return function () { n++; return n } } var c = counter(); c(); c(); c()"
        ),
        3.0
    );
    assert_eq!(
        num("var fs = []; for (let i = 0; i < 3; i++) { fs.push(() => i) } fs[0]()"),
        3.0
    );
    assert_eq!(
        num("function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2) } fib(15)"),
        610.0
    );
    assert_eq!(
        num("var f = function g(n) { return n ? n + g(n - 1) : 0 }; f(4)"),
        10.0
    );
    assert_eq!(num("var add = (a, b) => a + b; add(2, 3)"), 5.0);
    assert_eq!(num("var sq = x => { return x * x }; sq(4)"), 16.0);
    assert_eq!(num("let a = 1; { let a = 2; } a"), 1.0);
    assert_eq!(
        num("function f(a) { a.push(1) } var v = []; f(v); v.length"),
        1.0
    );
    assert_eq!(
        num("var o = {a: 1, 'b': 2}; o.c = 3; o.a + o['b'] + o.c"),
        6.0
    );
    assert_eq!(num("var a = [1, 2]; a[5] = 3; a.length"), 6.0);
    assert_eq!(num("var a = [1]; a.push(a); a.length"), 2.0);
    assert_eq!(text("var a = [1]; a.push(a); String(a)"), "1,");
    assert_eq!(
        num("var i = 1; i += 2; i *= 3; i -= 1; i /= 2; i **= 2; i %= 7"),
        2.0
    );
    assert_eq!(num("var a = 5; a++ + ++a"), 12.0);
    assert_eq!(num("var x = null; x ?? 4"), 4.0);
}

#[test]
fn runtime_errors_have_names_and_spans() {
    assert_eq!(
        error_at("var a = 1;\nfoo + 1", 0.0),
        diag("ReferenceError: foo is not defined", 2, 1, 11, 14)
    );
    assert_eq!(
        error("const a = 1; a = 2"),
        "TypeError: Assignment to constant variable."
    );
    assert_eq!(
        error("x + 1; let x = 2;"),
        "ReferenceError: Cannot access 'x' before initialization"
    );
    assert_eq!(
        error("Date.now()"),
        "ReferenceError: Date is not available in expressions"
    );
    assert_eq!(
        error("eval('1')"),
        "ReferenceError: eval is not available in expressions"
    );
    assert_eq!(
        error("null.x"),
        "TypeError: Cannot read properties of null (reading 'x')"
    );
    assert_eq!(
        error("var u; u.x"),
        "TypeError: Cannot read properties of undefined (reading 'x')"
    );
    assert_eq!(
        error("var n = 3; n()"),
        "TypeError: number is not a function"
    );
    assert_eq!(error("throw 'bad'"), "Error: bad");
    assert_eq!(error("throw Error('worse')"), "Error: worse");
    assert_eq!(
        error("Math = 1"),
        "TypeError: 'Math' is read-only; declare it with var, let or const"
    );
}

#[test]
fn try_catch_finally() {
    assert_eq!(text("try { throw 'boom' } catch (e) { e + '!' }"), "boom!");
    assert_eq!(
        text("try { null.x } catch (e) { e.name + ': ' + e.message }"),
        "TypeError: Cannot read properties of null (reading 'x')"
    );
    assert_eq!(
        num("var n = 0; try { n = 1 } finally { n = n + 10 } n"),
        11.0
    );
    assert_eq!(
        num("function f() { try { return 1 } finally { return 2 } } f()"),
        2.0
    );
    assert_eq!(
        num("var r = 0; try { try { throw 1 } finally { r = 5 } } catch (e) { r += e } r"),
        6.0
    );
    // Running out of budget cannot be caught.
    let d = error("try { while (true) {} } catch (e) { 1 }");
    assert_eq!(
        d,
        "RangeError: the expression ran past its operation budget"
    );
}

#[test]
fn automatic_semicolon_insertion() {
    assert_eq!(num("var a = 1\nvar b = 2\na + b"), 3.0);
    assert_eq!(text("function f() { return\n5 }\ntypeof f()"), "undefined");
    assert_eq!(num("var a = 1, b = 2\na\n++b\nb"), 3.0);
    assert_eq!(num("var x\nx = 1\n-1\nx"), 0.0);
    assert_eq!(num("var a = [1, 2]\na.length"), 2.0);
    assert_eq!(num("var i = 0\ni++\ni"), 1.0);
}

#[test]
fn recursion_is_capped() {
    assert_eq!(
        error("function f(n) { return f(n + 1) } f(0)"),
        "RangeError: Maximum call stack size exceeded"
    );
    assert_eq!(
        num("function f(n) { return n <= 0 ? 0 : 1 + f(n - 1) } f(50)"),
        50.0
    );
    // Deep expressions inside deep calls stop at the native depth cap without overflowing.
    let chain = "-(".repeat(30);
    let close = ")".repeat(30);
    let src = format!("function f(n) {{ return n <= 0 ? 0 : {chain}f(n - 1){close} }} f(60)");
    assert_eq!(error(&src), "RangeError: Maximum call stack size exceeded");
}

#[test]
fn budget_exhaustion_is_deterministic_and_bounded() {
    for src in [
        "while (true) {}",
        "for (;;) { var x = [1, 2, 3] }",
        "function f(n) { return n <= 0 ? 0 : f(n - 1) + f(n - 1) } f(40)",
        "var s = 'ab'; while (true) { s = s.slice(0, 4) + s }",
        "var a = []; while (true) a.push(1)",
    ] {
        let program = Program::compile(src).unwrap();
        let mut first = MockHost::new();
        let a = eval_with(&mut first, &program, &PropertyId::Rotation, 0.0).unwrap_err();
        let mut second = MockHost::new();
        let b = eval_with(&mut second, &program, &PropertyId::Rotation, 0.0).unwrap_err();
        assert_eq!(a, b, "{src}");
        assert!(
            a.message == "RangeError: the expression ran past its operation budget"
                || a.message.starts_with("RangeError: Invalid"),
            "{src}: {}",
            a.message
        );
        assert!(first.spent <= MAX_OPERATIONS + 64, "{src}: {}", first.spent);
    }
    let d = error_at("var a = 1;\nwhile (true) {}", 0.0);
    assert_eq!((d.line, d.column), (2, 1));
}

#[test]
fn every_evaluation_charges_the_host() {
    let program = Program::compile("1 + 2").unwrap();
    let mut host = MockHost::new();
    eval_with(&mut host, &program, &PropertyId::Rotation, 0.0).unwrap();
    assert!(host.spent > 0 && host.spent < 32);
    let mut small = MockHost::new();
    small.budget = 100;
    let program = Program::compile("var s = 0; for (var i = 0; i < 1000; i++) s += i; s").unwrap();
    let d = eval_with(&mut small, &program, &PropertyId::Rotation, 0.0).unwrap_err();
    assert_eq!(
        d.message,
        "RangeError: the expression ran past its operation budget"
    );
}

#[test]
fn length_caps_are_range_errors() {
    assert_eq!(
        error("'ab'.repeat(1 << 20)"),
        "RangeError: Invalid string length"
    );
    assert_eq!(
        error("var a = []; a[1 << 21] = 1"),
        "TypeError: invalid array index 2097152"
    );
    assert_eq!(
        error("var a = []; a.length = 1 << 21"),
        "RangeError: Invalid array length"
    );
    assert_eq!(
        error("'x'.padStart(1 << 21)"),
        "RangeError: Invalid string length"
    );
}

// ---- values, operators and builtins ----

#[test]
fn after_effects_vector_math() {
    assert_eq!(text("[1, 2] + [10, 20, 30]"), "11,22,30");
    assert_eq!(text("[10, 20, 30] - [1, 2]"), "9,18,30");
    assert_eq!(text("[1, 2] * 3"), "3,6");
    assert_eq!(text("3 * [1, 2]"), "3,6");
    assert_eq!(text("[2, 4] / 2"), "1,2");
    assert_eq!(text("-[1, -2]"), "-1,2");
    assert!(error("[1, 2] + 1").starts_with("TypeError"));
    assert!(error("[1, 2] * [3, 4]").starts_with("TypeError"));
    assert!(error("[1, 2] - 1").starts_with("TypeError"));
    assert!(error("2 / [1, 2]").starts_with("TypeError"));
    assert_eq!(text("'a' + [1, 2]"), "a1,2");
    assert_eq!(text("position + [1, 1]"), "971,521");
}

#[test]
fn javascript_numbers_strings_and_equality() {
    assert_eq!(text("1 + '2'"), "12");
    assert_eq!(text("0.1 + 0.2"), "0.30000000000000004");
    assert_eq!(text("1 / 3"), "0.3333333333333333");
    assert_eq!(text("100"), "100");
    assert_eq!(text("1e21"), "1e+21");
    assert_eq!(text("1.5e-7"), "1.5e-7");
    assert_eq!(text("-0"), "0");
    assert_eq!(text("0x1F + 0b11 + 0o7"), "41");
    assert_eq!(text("'\\u0041\\t\\x42'"), "A\tB");
    assert_eq!(
        text("typeof [] + typeof {} + typeof 'a' + typeof 1 + typeof x"),
        "objectobjectstringnumberundefined"
    );
    assert_eq!(
        text("typeof thisLayer + typeof wiggle + typeof (x => 1)"),
        "objectundefinedfunction"
    );
    assert_eq!(
        num("(null == undefined) + ('1' == 1) + ('' == 0) + (null == 0) * 10"),
        3.0
    );
    assert_eq!(
        num("('1' === 1) + (NaN == NaN) + ([] == []) + (1 !== 2)"),
        1.0
    );
    assert_eq!(
        num("('b' > 'a') + ('B' < 'a') + (2 < '10') + ('2' < '10')"),
        3.0
    );
    assert_eq!(
        num("(5 & 3) + (5 | 3) + (5 ^ 3) + (1 << 33) + (-16 >> 2) + (-1 >>> 28)"),
        27.0
    );
    assert_eq!(num("~5 + !0 + !!'x'"), -4.0);
    assert_eq!(num("2 ** 10"), 1024.0);
    assert_eq!(num("7 % -3"), 1.0);
}

#[test]
fn string_methods() {
    assert_eq!(text("'abcdef'.substr(1, 3)"), "bcd");
    assert_eq!(text("'abcdef'.substring(4, 1)"), "bcd");
    assert_eq!(text("'abcdef'.slice(-2)"), "ef");
    assert_eq!(num("'a,b,c'.split(',').length"), 3.0);
    assert_eq!(text("'abc'.split('').join('-')"), "a-b-c");
    assert_eq!(
        num("'abcabc'.indexOf('c') + 'abcabc'.lastIndexOf('c') * 10"),
        52.0
    );
    assert_eq!(text("'hello'.replace('l', 'L')"), "heLlo");
    assert_eq!(text("'  x \\n'.trim()"), "x");
    assert_eq!(text("'abc'.charAt(1)"), "b");
    assert_eq!(num("'abc'.charCodeAt(0)"), 97.0);
    assert_eq!(text("'5'.padStart(3, '0') + '5'.padEnd(3, 'ab')"), "0055ab");
    assert_eq!(text("'ab'.repeat(3)"), "ababab");
    assert_eq!(
        num("'abc'.startsWith('ab') + 'abc'.endsWith('bc') + 'abc'.includes('d')"),
        2.0
    );
    assert_eq!(text("'a'.concat('b', 1)"), "ab1");
    assert_eq!(
        text("'Hello'.toUpperCase() + 'Hello'.toLowerCase()"),
        "HELLOhello"
    );
    assert_eq!(num("'\u{1F600}'.length"), 2.0);
    assert_eq!(num("'abc'.length + 'abc'[1].length"), 4.0);
}

#[test]
fn number_methods() {
    assert_eq!(text("(3.14159).toFixed(2)"), "3.14");
    assert_eq!(text("(1.005).toFixed(2)"), "1.00");
    assert_eq!(
        text("(2.5).toFixed(0) + ' ' + (-2.5).toFixed(0) + ' ' + (1.25).toFixed(1)"),
        "3 -3 1.3"
    );
    assert_eq!(
        text("(0.5).toFixed(0) + ' ' + (1.45).toFixed(1) + ' ' + (-0.0001).toFixed(2)"),
        "1 1.4 -0.00"
    );
    assert_eq!(text("(123.456).toFixed(5)"), "123.45600");
    assert_eq!(
        text("(255).toString(16) + ' ' + (0.5).toString(2) + ' ' + (-8).toString(2)"),
        "ff 0.1 -1000"
    );
    assert!(error("(1).toFixed(21)").starts_with("RangeError"));
}

#[test]
fn array_methods() {
    assert_eq!(num("var a = [1, 2]; a.push(3, 4)"), 4.0);
    assert_eq!(
        text("var a = [1, 2, 3]; a.pop(); a.shift(); a.unshift(9); a"),
        "9,2"
    );
    assert_eq!(text("[1, 2, 3, 4].slice(1, -1)"), "2,3");
    assert_eq!(text("[1].concat([2, 3], 4)"), "1,2,3,4");
    assert_eq!(text("[1, null, 'a'].join('|')"), "1||a");
    assert_eq!(
        num("[1, 2, 3].indexOf(3) + [NaN].includes(NaN) + [NaN].indexOf(NaN)"),
        2.0
    );
    assert_eq!(text("[1, 2, 3].reverse()"), "3,2,1");
    assert_eq!(
        text("[1, 2, 3, 4].filter(x => x % 2 == 0).map((x, i) => x * 10 + i)"),
        "20,41"
    );
    assert_eq!(
        num("[1, 2, 3].reduce((s, x) => s + x, 10) + [4, 5].reduce((s, x) => s * x)"),
        36.0
    );
    assert_eq!(
        num("[1, 2].some(x => x > 1) + [1, 2].every(x => x > 1) * 10"),
        1.0
    );
    assert_eq!(
        num("[5, 6, 7].find(x => x > 5) + [5, 6, 7].findIndex(x => x > 6)"),
        8.0
    );
    assert_eq!(num("var s = 0; [1, 2, 3].forEach(x => { s += x }); s"), 6.0);
    assert_eq!(text("[10, 1, 5].sort()"), "1,5,10");
    assert_eq!(text("[10, 1, 5].sort((a, b) => b - a)"), "10,5,1");
    assert_eq!(
        text(
            "[{k: 1, n: 'a'}, {k: 0, n: 'b'}, {k: 1, n: 'c'}, {k: 0, n: 'd'}].sort((p, q) => p.k - q.k).map(o => o.n).join('')"
        ),
        "bdac"
    );
    // An inconsistent comparator gives some order, never a panic.
    assert_eq!(
        text("[3, 1, 2].sort(() => 1).slice().sort().join()"),
        "1,2,3"
    );
    assert_eq!(text("['b', 'a', 'c'].sort()"), "a,b,c");
    assert!(error("[].reduce((a, b) => a)").starts_with("TypeError"));
    assert_eq!(text("String([1, [2, 3]])"), "1,2,3");
}

#[test]
fn math_and_globals() {
    assert_eq!(num("Math.max(1, 3, 2) + Math.min(4, -1)"), 2.0);
    assert_eq!(num("Math.round(2.5) + Math.round(-2.5) * 10"), -17.0);
    assert_eq!(
        num("Math.sign(-3) + Math.abs(-2) + Math.floor(1.7) + Math.ceil(1.2) + Math.trunc(-1.7)"),
        3.0
    );
    assert_eq!(
        num("Math.hypot(3, 4) + Math.cbrt(27) + Math.sqrt(16) + Math.pow(2, 3)"),
        20.0
    );
    assert_close(
        num("Math.PI + Math.E + Math.SQRT2"),
        std::f64::consts::PI + std::f64::consts::E + std::f64::consts::SQRT_2,
    );
    assert_close(num("Math.atan2(1, 1)"), std::f64::consts::FRAC_PI_4);
    assert_close(
        num("Math.log(Math.E) + Math.log10(1000) + Math.log2(8)"),
        7.0,
    );
    assert_eq!(text("Math.max()"), "-Infinity");
    assert_eq!(
        num("parseInt('42px') + parseInt('0x1F') + parseInt('11', 2)"),
        76.0
    );
    assert_eq!(num("parseFloat('3.5e2x')"), 350.0);
    assert_eq!(
        num("isNaN('abc') + isFinite('12') + Array.isArray([]) + Boolean('')"),
        3.0
    );
    assert_eq!(num("Number('') + Number(' 12 ') + Number(true)"), 13.0);
    assert_eq!(text("Object.keys({b: 1, a: 2}).join()"), "b,a");
    assert_eq!(
        text("String(null) + String(undefined) + String(true)"),
        "nullundefinedtrue"
    );
}

#[test]
fn after_effects_math_builtins() {
    assert_eq!(num("linear(0.5, 0, 1, 10, 20)"), 15.0);
    assert_eq!(
        num("linear(2, 0, 1, 10, 20) + linear(-1, 0, 1, 10, 20)"),
        30.0
    );
    assert_eq!(num("linear(0.25, 10, 20)"), 12.5);
    assert_eq!(num("linear(0.25, 1, 0, 10, 20)"), 17.5);
    assert_eq!(text("linear(0.5, 0, 1, [0, 10], [10, 30])"), "5,20");
    assert_eq!(num("ease(0.5, 0, 1, 0, 100)"), 50.0);
    assert_close(num("ease(0.25, 0, 1, 0, 1)"), 0.15625);
    assert_close(num("easeIn(0.5, 0, 1, 0, 1)"), 0.375);
    assert_close(num("easeOut(0.5, 0, 1, 0, 1)"), 0.625);
    assert_eq!(
        text(
            "add([1, 2], [3, 4, 5]) + ' ' + sub(5, 2) + ' ' + mul([1, 2], 2) + ' ' + div([2, 4], 2)"
        ),
        "4,6,5 3 2,4 1,2"
    );
    assert_eq!(
        text("clamp([5, -5, 50], 0, 10) + ' ' + clamp(5, 10, 0)"),
        "5,0,10 5"
    );
    assert_eq!(num("dot([1, 2, 3], [4, 5, 6])"), 32.0);
    assert_eq!(text("cross([1, 0, 0], [0, 1, 0])"), "0,0,1");
    assert_eq!(text("normalize([3, 4])"), "0.6,0.8");
    assert_eq!(num("length([3, 4]) + length([1, 1], [4, 5])"), 10.0);
    assert_eq!(text("lookAt([0, 0, 0], [0, 0, 10])"), "0,0,0");
    assert_close(num("degreesToRadians(180)"), std::f64::consts::PI);
    assert_close(num("radiansToDegrees(Math.PI / 2)"), 90.0);
    assert_eq!(
        num("timeToFrames(1) + timeToFrames(0.5, 24) + timeToFrames()"),
        42.0
    );
    assert_eq!(num_at("timeToFrames()", 7.0), 7.0);
    assert_eq!(
        num("framesToTime(45) + framesToTime(12, 24) + timeToSeconds(2)"),
        4.0
    );
    assert_eq!(text("rgbToHsl([1, 0, 0, 1])"), "0,1,0.5,1");
    assert_eq!(text("hslToRgb([0, 1, 0.5, 1])"), "1,0,0,1");
    assert_eq!(text("hexToRgb('#FF8000')"), "1,0.5019607843137255,0,1");
    assert_eq!(text("hexToRgb('00ff00')"), "0,1,0,1");
    assert!(error("hexToRgb('zz')").starts_with("TypeError"));
    assert_eq!(num("colorDepth"), 8.0);
}

// ---- units ----

#[test]
fn units_convert_both_ways() {
    // Native X 5 is 965 from the left edge; Y -5 is 535 from the top.
    assert_eq!(
        eval_on("value", &PropertyId::X, 0.0),
        Ok(PropertyValue::Scalar(5.0))
    );
    assert_eq!(
        eval_on("value == 965 ? 960 : 0", &PropertyId::X, 0.0),
        Ok(PropertyValue::Scalar(0.0))
    );
    assert_eq!(
        eval_on("value == 535 ? 540 : 0", &PropertyId::Y, 0.0),
        Ok(PropertyValue::Scalar(0.0))
    );
    assert_eq!(
        eval_on("value", &PropertyId::Position, 0.0),
        Ok(PropertyValue::Vec2([10.0, -20.0]))
    );
    assert_eq!(
        eval_on("[960, 540]", &PropertyId::Position, 0.0),
        Ok(PropertyValue::Vec2([0.0, 0.0]))
    );
    assert_eq!(text("thisLayer.position"), "970,520");
    assert_eq!(
        text("transform.position.value + ' ' + thisLayer.opacity + ' ' + transform.xPosition"),
        "970,520 50 965"
    );
    assert_eq!(
        eval_on("value == 50 ? 100 : 0", &PropertyId::Opacity, 0.0),
        Ok(PropertyValue::Scalar(1.0))
    );
    assert_eq!(
        eval_on("25", &PropertyId::Opacity, 0.0),
        Ok(PropertyValue::Scalar(0.25))
    );
    assert_eq!(text("scale + ' ' + rotation"), "100,100 0");
    // Another composition's layer converts with that composition's size.
    assert_eq!(text("comp('other').layer('logo').position"), "500,250");
}

// ---- layers, compositions, effects ----

#[test]
fn layer_and_comp_lookups() {
    assert_eq!(text("thisComp.layer('title').name"), "Title");
    assert_eq!(text("thisComp.layer(2).name"), "Title");
    assert_eq!(num("layer('Title').index"), 2.0);
    assert_eq!(text("thisComp.layer('title')('fontSize') + 2"), "50");
    assert_eq!(
        num("thisComp.layer('title').property('fontSize').value"),
        48.0
    );
    assert_eq!(
        error("thisComp.layer('nope')"),
        "ReferenceError: layer \"nope\" not found"
    );
    assert_eq!(
        error("thisComp.layer(9)"),
        "ReferenceError: layer 9 not found"
    );
    assert_eq!(
        error("thisComp.layer(0)"),
        "ReferenceError: layer 0 not found"
    );
    assert_eq!(
        num("thisComp.numLayers + thisComp.width / 1920 + thisComp.duration"),
        14.0
    );
    assert_close(num("thisComp.frameDuration"), 1.0 / 30.0);
    assert_eq!(text("thisComp.name + comp('other').name"), "MainOther");
    assert_eq!(text("comp('other').layer('logo').name"), "Logo");
    assert_eq!(num("comp('other').layer(1).rotation.valueAtTime(0.5)"), 5.0);
    assert_eq!(
        error("comp('missing')"),
        "ReferenceError: composition \"missing\" not found"
    );
    assert_eq!(
        num("index + width / 100 + height / 100 + inPoint + outPoint"),
        17.0
    );
    assert_eq!(
        text("name + ' ' + thisLayer.name + ' ' + startTime"),
        "Self Layer Self Layer 0"
    );
    assert_eq!(num("hasParent + thisComp.layer('title').hasParent"), 1.0);
    assert_eq!(text("thisLayer.parent.name"), "Parent");
    assert_eq!(
        error("thisComp.layer('title').parent"),
        "TypeError: layer \"Title\" has no parent"
    );
    assert_eq!(text("thisLayer.text.sourceText + '!'"), "Hello World!");
    assert_eq!(num("text.sourceText.length"), 11.0);
    assert_eq!(text("text.sourceText.split(' ')[1]"), "World");
    assert_eq!(
        text("thisComp.layer('title').text.sourceText.value.toUpperCase()"),
        "TITLE TEXT"
    );
    assert_eq!(
        error("thisLayer.positon"),
        "TypeError: 'positon' is not a member of a layer in expressions"
    );
    assert_eq!(num("thisLayer == thisComp.layer(1)"), 1.0);
    assert!(error("thisLayer.position = [1, 2]").starts_with("TypeError"));
}

#[test]
fn effects_and_expression_controls() {
    assert_eq!(num("effect('Amount')('Slider')"), 42.0);
    assert_eq!(num("effect('Amount')(1) + effect(1)(1)"), 84.0);
    assert_eq!(num("effect('Amount').param('Slider') * 2"), 84.0);
    assert_eq!(
        text("effect('Amount').name + effect('Amount').numProperties"),
        "Amount1"
    );
    assert_eq!(text("effect('Point')('Point')"), "3,4");
    assert_eq!(text("effect('P3')('3D Point')"), "1,2,3");
    assert_eq!(num("effect('Angle')('Angle')"), 90.0);
    assert_eq!(
        text("effect('Check')('Checkbox') + ' ' + typeof effect('Check')('Checkbox').value"),
        "1 number"
    );
    assert_eq!(text("effect('Accent')('Color')"), "1,0.5,0,1");
    assert_eq!(text("effect('Target')('Layer').name"), "Title");
    assert_eq!(text("effect('Target')('Layer').position"), "960,540");
    assert_eq!(num("effect('Nobody')('Layer') === null"), 1.0);
    assert_eq!(text("thisLayer('control:slider:amount') + 1"), "43");
    assert_eq!(
        error("effect('Missing')"),
        "ReferenceError: effect \"Missing\" not found"
    );
    assert_eq!(
        error("effect('Amount')('Nope')"),
        "ReferenceError: effect \"Amount\" has no parameter \"Nope\""
    );
    assert_eq!(
        error("effect('Amount')(2)"),
        "ReferenceError: effect \"Amount\" has no parameter 2"
    );
}

#[test]
fn prop_legacy_accessor_reads_values() {
    assert_eq!(num("prop('title', 'fontSize') + 10"), 58.0);
    assert_eq!(text("prop('title', 'position')"), "960,540");
    assert_eq!(text("prop('Title', 'sourceText')"), "Title Text");
    assert_eq!(
        error("prop('nope', 'x')"),
        "ReferenceError: layer \"nope\" not found"
    );
    assert_eq!(
        error("prop('title', 'bogus')"),
        "ReferenceError: unknown property \"bogus\""
    );
}

#[test]
fn source_rect_at_time() {
    assert_eq!(
        num("thisComp.layer('title').sourceRectAtTime(time).width + 40"),
        340.0
    );
    assert_eq!(
        text(
            "var r = thisComp.layer('title').sourceRectAtTime(); [r.top, r.left, r.width, r.height]"
        ),
        "-40,5,300,80"
    );
    assert_eq!(
        text("Object.keys(sourceRectAtTime()).join()"),
        "top,left,width,height"
    );
    assert_eq!(
        num(
            "var r = thisComp.layer('parent').sourceRectAtTime(0, true); r.top + r.left + r.width + r.height"
        ),
        0.0
    );
    let program =
        Program::compile("sourceRectAtTime(0, true).top + sourceRectAtTime().top").unwrap();
    let mut host = MockHost::new();
    assert_eq!(
        eval_with(&mut host, &program, &PropertyId::Rotation, 0.0),
        Ok(PropertyValue::Scalar(20.0))
    );
    assert_eq!(host.rect_calls, vec![true, false]);
}

#[test]
fn to_comp_and_from_comp() {
    assert_eq!(text("toComp([10, 20])"), "120,90");
    assert_eq!(text("thisLayer.toWorld([10, 20, 5])"), "120,90,5");
    assert_eq!(text("fromComp(toComp([10, 20, 5]))"), "10,20,5");
    assert_eq!(text("fromWorld([120, 90])"), "10,20");
    assert_eq!(text("thisComp.layer('title').toComp([3, 4])"), "3,4");
    assert_eq!(
        error("thisComp.layer('parent').fromComp([1, 2])"),
        "RangeError: fromComp(): the layer's transform cannot be inverted"
    );
    assert!(error("toComp(5)").starts_with("TypeError"));
}

// ---- time ----

#[test]
fn value_and_velocity_at_time() {
    assert_eq!(num("valueAtTime(0.5)"), 50.0);
    assert_eq!(num("thisProperty.valueAtTime(1.5)"), 75.0);
    assert_close(num("velocityAtTime(0.5)"), 100.0);
    assert_close(num("thisProperty.velocityAtTime(1.5)"), -50.0);
    assert_close(num("thisProperty.speedAtTime(1.5)"), 50.0);
    assert_close(num_at("velocity", 15.0), 100.0);
    assert_close(num("smooth(0.2, 5, 0.5)"), 50.0);
    assert_eq!(num("numKeys + thisProperty.numKeys"), 6.0);
    assert_eq!(
        num("var k = key(2); k.time * 1000 + k.value + k.index"),
        1102.0
    );
    assert_eq!(num("nearestKey(1.6).index"), 3.0);
    assert_eq!(
        error("key(4)"),
        "RangeError: key index 4 is out of range: the property has 3 keys"
    );
    assert_eq!(num_at("time", 45.0), 1.5);
    assert_eq!(text("thisComp.layer('title').position.velocity"), "0,0");
}

#[test]
fn self_reads_are_pre_expression_and_others_are_not() {
    let program = Program::compile(
        "thisProperty.valueAtTime(0.5) + thisComp.layer('title').rotation.valueAtTime(0.5) + loopOut()",
    )
    .unwrap();
    let mut host = MockHost::new();
    eval_with(&mut host, &program, &PropertyId::Rotation, 75.0).unwrap();
    assert!(
        host.reads
            .contains(&("self".into(), "rotation".into(), 15.0, true))
    );
    assert!(
        host.reads
            .contains(&("title".into(), "rotation".into(), 15.0, false))
    );
    assert!(host.reads.iter().filter(|r| r.0 == "self").all(|r| r.3));
}

#[test]
fn posterize_time_steps_time_and_value() {
    assert_eq!(num_at("posterizeTime(5); time", 7.0), 0.2);
    // `value` re-reads the property at the stepped time: frame 6 of the 0 -> 100 ramp.
    assert_eq!(num_at("posterizeTime(5); value", 7.0), 20.0);
    assert_eq!(
        num_at("var v = value; posterizeTime(5); v", 7.0),
        70.0 / 3.0
    );
    assert_eq!(num_at("posterizeTime(0); time", 7.0), 0.0);
    assert_eq!(num_at("posterizeTime(1); timeToFrames()", 59.0), 30.0);
}

#[test]
fn loop_out_and_loop_in_modes() {
    // Rotation keys: frame 0 -> 0, 30 -> 100, 60 -> 50 at 30 fps.
    assert_eq!(num_at("loopOut()", 75.0), 50.0);
    assert_eq!(num_at("loopOut('cycle')", 90.0), 100.0);
    assert_eq!(num_at("loopOut('cycle')", 120.0), 0.0);
    assert_eq!(num_at("loopOut('pingpong')", 75.0), 75.0);
    assert_eq!(num_at("loopOut('pingpong')", 135.0), 50.0);
    assert_eq!(num_at("loopOut('offset')", 75.0), 100.0);
    assert_eq!(num_at("loopOut('offset')", 135.0), 150.0);
    assert_close(num_at("loopOut('continue')", 75.0), 25.0);
    assert_eq!(num_at("loopOut('cycle', 1)", 75.0), 75.0);
    assert_eq!(num_at("loopOut('cycle', 5)", 75.0), 50.0);
    assert_eq!(num_at("loopOutDuration('cycle', 1)", 75.0), 75.0);
    assert_eq!(num_at("loopOutDuration('cycle', 0)", 75.0), 50.0);
    // Inside the keyed range the value passes through.
    assert_eq!(num_at("loopOut('offset')", 45.0), 75.0);
    assert_eq!(num_at("loopOut()", 60.0), 50.0);
    assert_eq!(num_at("loopIn()", -15.0), 75.0);
    assert_eq!(num_at("loopIn('pingpong')", -15.0), 50.0);
    assert_eq!(num_at("loopIn('offset')", -15.0), 25.0);
    assert_close(num_at("loopIn('continue')", -15.0), -50.0);
    assert_eq!(num_at("loopIn('cycle', 1)", -15.0), 50.0);
    assert_eq!(num_at("loopInDuration('cycle', 1)", -15.0), 50.0);
    assert_eq!(num_at("loopIn()", 15.0), 50.0);
    // Fewer than two keys: the value.
    assert_eq!(
        num_at("thisComp.layer('title')('fontSize').loopOut()", 400.0),
        48.0
    );
    assert_eq!(
        error_at("loopOut('bogus')", 75.0).message,
        "TypeError: loopOut() type must be \"cycle\", \"pingpong\", \"offset\" or \"continue\", not \"bogus\""
    );
}

// ---- random, noise, wiggle ----

#[test]
fn random_is_deterministic_per_frame_and_call() {
    let a = num_at("random()", 3.0);
    assert_eq!(a, num_at("random()", 3.0));
    assert_ne!(a, num_at("random()", 4.0));
    assert!((0.0..1.0).contains(&a));
    assert_eq!(num("random() != random()"), 1.0);
    let r = num_at("random(5, 10)", 9.0);
    assert!((5.0..10.0).contains(&r));
    let v = text("random([10, 100])");
    assert_eq!(v.split(',').count(), 2);
    assert_eq!(
        num_at("seedRandom(3, true); random()", 1.0),
        num_at("seedRandom(3, true); random()", 50.0)
    );
    assert_ne!(
        num_at("seedRandom(3, true); random()", 1.0),
        num_at("seedRandom(4, true); random()", 1.0)
    );
    assert_eq!(num_at("Math.random()", 2.0), num_at("random()", 2.0));
    let g = num_at("gaussRandom(0, 100)", 5.0);
    assert_eq!(g, num_at("gaussRandom(0, 100)", 5.0));
    assert!(g.is_finite());
    let n = num("noise([1.5, 2.5]) + 0");
    assert!((-1.0..=1.0).contains(&n));
    assert_eq!(n, num("noise([1.5, 2.5])"));
    assert_eq!(num("noise(7)"), num("noise([7])"));
}

#[test]
fn wiggle_reads_the_value_and_stays_in_bounds() {
    let w = num_at("wiggle(2, 30)", 15.0);
    assert!((w - 50.0).abs() <= 30.0, "{w}");
    assert_eq!(w, num_at("thisProperty.wiggle(2, 30)", 15.0));
    assert_ne!(w, num_at("seedRandom(1); wiggle(2, 30)", 15.0));
    assert_eq!(num_at("wiggle(2, 0)", 15.0), 50.0);
    assert!(error("wiggle(2)").starts_with("TypeError"));
    let p = text("thisComp.layer('title').position.wiggle(1, 10, 2, 0.5, 1)");
    let comps: Vec<f64> = p.split(',').map(|c| c.parse().unwrap()).collect();
    assert!(
        comps.len() == 2 && (comps[0] - 960.0).abs() <= 15.0 && (comps[1] - 540.0).abs() <= 15.0
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn wiggle_is_a_pure_function_of_time(
        frames in prop::collection::vec(-100.0f64..600.0, 1..16),
        order in any::<u64>(),
    ) {
        let program = Program::compile("wiggle(3, 40, 3)").unwrap();
        let position = PropertyId::Position;
        let mut shuffled: Vec<f64> = frames.clone();
        shuffled.sort_by_key(|f| noise::mix(f.to_bits() ^ order));
        let mut shared = MockHost::new();
        let mut first = Vec::new();
        for &f in &shuffled {
            first.push((f, eval_with(&mut shared, &program, &position, f).unwrap()));
        }
        let bound = 40.0 * (1.0 + 0.5 + 0.25) + 1e-9;
        for (f, got) in first {
            let fresh = Program::compile("wiggle(3, 40, 3)").unwrap();
            let again = eval_with(&mut MockHost::new(), &fresh, &position, f).unwrap();
            prop_assert_eq!(&got, &again);
            let PropertyValue::Vec2([x, y]) = got else {
                return Err(TestCaseError::fail("not a Vec2"));
            };
            prop_assert!((x - 10.0).abs() <= bound && (y + 20.0).abs() <= bound);
        }
    }
}

// ---- results ----

#[test]
fn result_conversion_per_kind() {
    let scalar = PropertyId::Rotation;
    assert_eq!(
        eval_on("[1, 2]", &scalar, 0.0).unwrap_err().message,
        "TypeError: the result must have 1 dimension, not 2"
    );
    assert_eq!(
        eval_on("[[1]]", &scalar, 0.0).unwrap_err().message,
        "TypeError: the result must be a number, not an array"
    );
    assert_eq!(
        eval_on("true", &scalar, 0.0),
        Ok(PropertyValue::Scalar(1.0))
    );
    assert_eq!(
        eval_on("thisProperty", &scalar, 15.0),
        Ok(PropertyValue::Scalar(50.0))
    );
    assert!(
        eval_on("'abc'", &scalar, 0.0)
            .unwrap_err()
            .message
            .starts_with("TypeError")
    );
    assert_eq!(
        eval_on("1 / 0", &scalar, 0.0).unwrap_err().message,
        "RangeError: the result is not a finite number"
    );
    assert_eq!(
        eval_on("NaN", &scalar, 0.0).unwrap_err().message,
        "RangeError: the result is not a finite number"
    );
    let position = PropertyId::Position;
    assert_eq!(
        eval_on("5", &position, 0.0).unwrap_err().message,
        "TypeError: the result must have 2 dimensions, not 1"
    );
    assert_eq!(
        eval_on("[1]", &position, 0.0).unwrap_err().message,
        "TypeError: the result must have 2 dimensions, not 1"
    );
    assert_eq!(
        eval_on("[960, 540, 7]", &position, 0.0),
        Ok(PropertyValue::Vec2([0.0, 0.0]))
    );
    assert_eq!(
        eval_on("[NaN, 0]", &position, 0.0).unwrap_err().message,
        "RangeError: the result is not a finite number"
    );
    let orientation = PropertyId::Orientation;
    assert_eq!(
        eval_on("[1, 2, 3, 4]", &orientation, 0.0),
        Ok(PropertyValue::Vec3([1.0, 2.0, 3.0]))
    );
    assert_eq!(
        eval_on("[1, 2]", &orientation, 0.0).unwrap_err().message,
        "TypeError: the result must have 3 dimensions, not 2"
    );
    let color = PropertyId::TextColor;
    assert_eq!(
        eval_on("[1, 0, 0]", &color, 0.0),
        Ok(PropertyValue::ColorRgba([1.0, 0.0, 0.0, 1.0]))
    );
    assert_eq!(
        eval_on("[0, 1, 0, 0.5]", &color, 0.0),
        Ok(PropertyValue::ColorRgba([0.0, 1.0, 0.0, 0.5]))
    );
    assert!(eval_on("[1, 0]", &color, 0.0).is_err());
    let checkbox = control(ExpressionControlKind::Checkbox, "on");
    assert_eq!(eval_on("0", &checkbox, 0.0), Ok(PropertyValue::Bool(false)));
    assert_eq!(
        eval_on("value", &checkbox, 0.0),
        Ok(PropertyValue::Bool(true))
    );
    assert_eq!(
        eval_on("time > -1", &checkbox, 0.0),
        Ok(PropertyValue::Bool(true))
    );
    assert_eq!(
        eval_on("12", &PropertyId::SourceText, 0.0),
        Ok(PropertyValue::Text("12".into()))
    );
    assert_eq!(
        eval_on("value + '!'", &PropertyId::SourceText, 0.0),
        Ok(PropertyValue::Text("Hello World!".into()))
    );
    let layer_control = control(ExpressionControlKind::Layer, "target");
    assert_eq!(
        eval_on("thisComp.layer(3)", &layer_control, 0.0),
        Ok(PropertyValue::Enum("parent".into()))
    );
    assert_eq!(
        eval_on("value", &layer_control, 0.0),
        Ok(PropertyValue::Enum("title".into()))
    );
    assert_eq!(
        eval_on("null", &layer_control, 0.0),
        Ok(PropertyValue::Enum(String::new()))
    );
    assert!(eval_on("5", &layer_control, 0.0).is_err());
    assert_eq!(
        eval_on("value", &PropertyId::MaskPath, 0.0)
            .unwrap_err()
            .message,
        "TypeError: path values are not supported in expressions"
    );
    assert_eq!(
        eval_on("1", &PropertyId::MaskPath, 0.0)
            .unwrap_err()
            .message,
        "TypeError: path expressions are not supported"
    );
}

#[test]
fn programs_cross_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Program>();
}

#[test]
fn evaluation_is_repeatable_on_one_program() {
    let program = Program::compile(
        "var s = 0; for (var i = 0; i < 10; i++) { s += random() } s + wiggle(1, 5)",
    )
    .unwrap();
    let mut host = MockHost::new();
    let a = eval_with(&mut host, &program, &PropertyId::Rotation, 12.0);
    let _ = eval_with(&mut host, &program, &PropertyId::Rotation, 40.0);
    let b = eval_with(&mut host, &program, &PropertyId::Rotation, 12.0);
    assert_eq!(a, b);
    assert_eq!(
        program.source(),
        "var s = 0; for (var i = 0; i < 10; i++) { s += random() } s + wiggle(1, 5)"
    );
}

// ---- references ----

fn refs(src: &str) -> References {
    Program::compile(src).unwrap().references().clone()
}

fn items(list: &[(Option<&str>, &str)]) -> Vec<(Option<String>, String)> {
    list.iter()
        .map(|(c, l)| (c.map(str::to_owned), (*l).to_owned()))
        .collect()
}

#[test]
fn references_list_literal_layers() {
    let r = refs(
        "thisComp.layer('a').position + layer('b').position + prop('c', 'x') + layer('a').scale",
    );
    assert_eq!(r.items, items(&[(None, "a"), (None, "b"), (None, "c")]));
    assert!(!r.dynamic);
    let r = refs("comp('c1').layer('x').position");
    assert_eq!(r.items, items(&[(Some("c1"), "x")]));
    assert!(!r.dynamic);
    let r = refs("var l = thisComp.layer('a'); l.position");
    assert_eq!(r.items, items(&[(None, "a")]));
    assert!(!r.dynamic);
    assert_eq!(
        refs("effect('Amount')('Slider') + thisLayer('fontSize')"),
        References::default()
    );
    assert_eq!(refs("value + 1"), References::default());
}

#[test]
fn references_mark_computed_lookups_dynamic() {
    for src in [
        "thisComp.layer(index + 1).position",
        "thisComp.layer(2).position",
        "var n = 'a'; thisComp.layer(n)",
        "thisLayer.parent.position",
        "parent.position",
        "effect('Target')('Layer').position",
        "effect('Target').param('Layer')",
        "effect('Target')(1)",
        "var e = effect('Target'); e('Layer')",
        "thisLayer('control:layer:target')",
        "comp(thisComp.name).layer('a')",
        "toComp([0, 0])",
    ] {
        assert!(refs(src).dynamic, "{src}");
    }
}
