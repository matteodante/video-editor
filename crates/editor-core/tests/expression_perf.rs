//! Release perf gate for After Effects expressions (ROADMAP `PR-25`, Verification Perf): 100
//! active expressions over 1,000 frames may add at most 1.0 ms median per frame.
//!
//! "Added" is measured against the same project with every expression disabled. One frame is the
//! CPU work the renderer does per frame through the functions `editor-engine` calls: the render
//! graph (`render_graph::execute_scene`), then for each drawn layer its text style and text frame
//! (`FrameDrawer::draw_text_style`), its shape frame (`draw_layer`) and its expressed effects with
//! their canvas placement (`layer_effects`, `effected`). Text is measured with a deterministic
//! monospace stub, so real font shaping and painting (GPU side) are not part of the number.
//!
//! The workload is the hardest realistic mix, built through the project reader: `wiggle`,
//! `loopOut` in all four modes, lower thirds sized and placed from `sourceRectAtTime`,
//! cross-layer reads chained three deep, cross-property reads, Expression Controls, text and
//! effect-parameter expressions, and multi-statement scripts with loops, functions and arrays.
//! Before timing, the test proves all 100 run: each compiles, evaluates without error, and
//! changes what the renderer draws when it alone is disabled. In release, after the timed loop,
//! the report also carries a diagnostic split of the added time between the render graph and the
//! drawing (`diagnostic_split`, not the gate).
#![allow(clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::hint::black_box;
use std::time::Instant;

use editor_core::compose::{
    Scene, TextFrame, canvas_placement, express_effects, shape_frame, text_frame, text_style_at,
};
use editor_core::effects::Effect;
use editor_core::graph::{Language, expression_report};
use editor_core::project::{Content, Draw, Project};
use editor_core::render_plan::{MediaFingerprint, compile_render_graph};
use editor_core::text::{Font, Measurer, TextStyle};
use editor_types::compose::LayerPlacement;
use editor_types::property::PropertyValue;
use editor_types::text::TextPaint;
use serde_json::{Value, json};

const FRAMES: i64 = 1000;
const FPS: f64 = 30.0;
const SIZE: (u32, u32) = (1920, 1080);
const BUDGET_MS: f64 = 1.0;
/// Late frames where every expression's result differs from its value before it: loops are
/// mid-cycle, and the inertial bounce is inside its one-second window after a key, off the zeros
/// of its sine (6, 12, 18 and 24 frames after the key).
const ABLATION_FRAMES: [i64; 3] = [845, 927, 987];

/// Deterministic text measurement: every character is half the font size wide (a fifth more when
/// bold), plus the letter spacing.
struct Mono;

impl Measurer for Mono {
    fn measure(&self, font: &Font, text: &str, letter_spacing: f64) -> f64 {
        let weight = if font.weight >= 700 { 1.2 } else { 1.0 };
        text.chars().count() as f64 * (font.size * 0.5 * weight + letter_spacing)
    }

    fn metrics(&self, font: &Font) -> (f64, f64) {
        (font.size * 0.8, font.size * 0.2)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Category {
    Wiggle,
    LoopOut,
    SourceRect,
    CrossLayer,
    CrossProperty,
    Control,
    Text,
    EffectParam,
    Script,
}

impl Category {
    const ALL: [Category; 9] = [
        Category::Wiggle,
        Category::LoopOut,
        Category::SourceRect,
        Category::CrossLayer,
        Category::CrossProperty,
        Category::Control,
        Category::Text,
        Category::EffectParam,
        Category::Script,
    ];

    fn key(self) -> &'static str {
        match self {
            Category::Wiggle => "wiggle",
            Category::LoopOut => "loopOut",
            Category::SourceRect => "sourceRectAtTime",
            Category::CrossLayer => "crossLayer",
            Category::CrossProperty => "crossProperty",
            Category::Control => "expressionControl",
            Category::Text => "text",
            Category::EffectParam => "effectParam",
            Category::Script => "script",
        }
    }
}

struct Expr {
    category: Category,
    item: String,
    target: String,
    source: String,
}

fn expr(category: Category, item: &str, target: &str, source: &str) -> Expr {
    Expr {
        category,
        item: item.to_owned(),
        target: target.to_owned(),
        source: source.to_owned(),
    }
}

/// The 100 expressions. Lower-third group `g` is a text `title{g}`, its background `box{g}` and
/// its accent `bar{g}`; `t0..t9` are text layers, `s0..s12` shape layers, `rig1..rig3` nulls with
/// children, and `ctrl` a null holding the Expression Controls.
fn workload() -> Vec<Expr> {
    use Category::*;
    let mut w = vec![
        // wiggle: on parents (read through their children and by other layers) and on drawn layers.
        expr(Wiggle, "rig1", "position", "wiggle(1.5, 60)"),
        expr(Wiggle, "rig1", "rotation", "wiggle(0.8, 10, 2)"),
        expr(Wiggle, "rig2", "position", "wiggle(2, 40, 3, 0.5)"),
        expr(Wiggle, "rig3", "position", "wiggle(1, 25, 4, 0.6)"),
        expr(Wiggle, "t1", "position", "wiggle(2.5, 20)"),
        expr(Wiggle, "t2", "position", "wiggle(2, 15)"),
        expr(Wiggle, "t3", "position", "wiggle(3, 10, 2)"),
        expr(Wiggle, "t4", "position", "wiggle(1, 30, 3, 0.4)"),
        expr(Wiggle, "t6", "position", "wiggle(5, 4)"),
        expr(Wiggle, "t7", "position", "wiggle(0.7, 50, 2, 0.7)"),
        expr(Wiggle, "t8", "position", "wiggle(4, 8, 4)"),
        expr(Wiggle, "t9", "position", "wiggle(1.2, 12, 5)"),
        expr(Wiggle, "s5", "rotation", "wiggle(3, 15)"),
        expr(Wiggle, "s6", "rotation", "wiggle(1, 45, 2)"),
        expr(Wiggle, "s7", "rotation", "wiggle(2, 20, 3)"),
        expr(Wiggle, "s8", "rotation", "wiggle(0.5, 90)"),
        expr(Wiggle, "s9", "rotation", "wiggle(6, 5, 2, 0.8)"),
        expr(
            Wiggle,
            "s10",
            "rotation",
            "posterizeTime(12); wiggle(1.5, 30)",
        ),
        expr(Wiggle, "s11", "rotation", "wiggle(2, 12, 3)"),
        expr(Wiggle, "s12", "rotation", "wiggle(0.9, 25, 2)"),
        // loopOut, all four modes, on properties keyed in the first 40 frames.
        expr(LoopOut, "s0", "scale", r#"loopOut("cycle")"#),
        expr(LoopOut, "t0", "scale", r#"loopOut("cycle")"#),
        expr(LoopOut, "bar0", "opacity", r#"loopOut("cycle")"#),
        expr(LoopOut, "title1", "rotation", r#"loopOut("cycle")"#),
        expr(LoopOut, "s1", "opacity", r#"loopOut("pingpong")"#),
        expr(LoopOut, "s3", "position", r#"loopOut("pingpong")"#),
        expr(LoopOut, "t1", "opacity", r#"loopOut("pingpong")"#),
        expr(LoopOut, "title0", "rotation", r#"loopOut("pingpong")"#),
        expr(LoopOut, "s2", "rotation", r#"loopOut("offset")"#),
        expr(LoopOut, "title2", "rotation", r#"loopOut("offset")"#),
        expr(LoopOut, "s6", "scale", r#"loopOut("offset")"#),
        expr(LoopOut, "bar1", "opacity", r#"loopOut("offset")"#),
        expr(LoopOut, "s4", "rotation", r#"loopOut("continue")"#),
        expr(LoopOut, "title3", "rotation", r#"loopOut("continue")"#),
        expr(LoopOut, "t3", "rotation", r#"loopOut("continue")"#),
    ];
    // sourceRectAtTime: each lower third sizes its box to its title and places box and bar on it.
    for g in 0..5 {
        w.push(expr(
            SourceRect,
            &format!("box{g}"),
            "width",
            &format!(
                r#"var r = thisComp.layer("title{g}").sourceRectAtTime(time, false); r.width + 48"#
            ),
        ));
        w.push(expr(
            SourceRect,
            &format!("box{g}"),
            "position",
            &format!(
                r#"var t = thisComp.layer("title{g}"); var r = t.sourceRectAtTime(time, false); t.toComp([r.left + r.width / 2, r.top + r.height / 2])"#
            ),
        ));
        w.push(expr(
            SourceRect,
            &format!("bar{g}"),
            "position",
            &format!(
                r#"var t = thisComp.layer("title{g}"); var r = t.sourceRectAtTime(); t.toComp([r.left, r.top + r.height / 2]) - [30, 0]"#
            ),
        ));
    }
    w.extend([
        // Cross-layer reads; s7 -> s8 -> s9 chain three expressions deep below rig1's wiggle.
        expr(
            CrossLayer,
            "s7",
            "position",
            r#"thisComp.layer("rig1").transform.position + [0, 120]"#,
        ),
        expr(
            CrossLayer,
            "s8",
            "position",
            r#"thisComp.layer("s7").transform.position + [140, 0]"#,
        ),
        expr(
            CrossLayer,
            "s9",
            "position",
            r#"thisComp.layer("s8").transform.position + [140, 0]"#,
        ),
        expr(
            CrossLayer,
            "s10",
            "position",
            r#"var a = thisComp.layer("s8").transform.position; var b = thisComp.layer("s9").transform.position; (a + b) / 2 + [0, 150]"#,
        ),
        expr(
            CrossLayer,
            "t4",
            "rotation",
            r#"thisComp.layer("s9").transform.rotation * 0.5"#,
        ),
        expr(
            CrossLayer,
            "t5",
            "position",
            r#"thisComp.layer("rig2").transform.position.valueAtTime(time - 0.25) + [0, -80]"#,
        ),
        expr(
            CrossLayer,
            "t6",
            "opacity",
            r#"linear(length(thisComp.layer("rig2").transform.position, transform.position), 0, 1200, 100, 40)"#,
        ),
        expr(
            CrossLayer,
            "t7",
            "scale",
            r#"thisComp.layer("s0").transform.scale"#,
        ),
        expr(
            CrossLayer,
            "t8",
            "rotation",
            r#"thisComp.layer("title0").transform.rotation + thisComp.layer("title1").transform.rotation"#,
        ),
        expr(
            CrossLayer,
            "t9",
            "opacity",
            r#"clamp(80 + thisComp.layer("t8").transform.rotation, 0, 100)"#,
        ),
        expr(
            CrossLayer,
            "s11",
            "opacity",
            r#"thisComp.layer("s1").transform.opacity * 0.8"#,
        ),
        expr(
            CrossLayer,
            "s12",
            "position",
            r#"thisComp.layer("t9").toComp([0, 0]) + [0, 100]"#,
        ),
        expr(
            CrossLayer,
            "s4",
            "position",
            r#"thisComp.layer("rig3").transform.position + [Math.cos(time) * 60, Math.sin(time) * 60]"#,
        ),
        expr(
            CrossLayer,
            "bar4",
            "opacity",
            r#"thisComp.layer("bar0").transform.opacity"#,
        ),
        expr(
            CrossLayer,
            "bar2",
            "scale",
            r#"var s = thisComp.layer("box2").transform.scale; [100, 50 + s[0] / 4]"#,
        ),
        // Cross-property reads on the same layer.
        expr(
            CrossProperty,
            "t2",
            "opacity",
            "50 + 50 * Math.abs(Math.sin(transform.position[0] / 100))",
        ),
        expr(
            CrossProperty,
            "t3",
            "scale",
            "var p = transform.position; [100 + (p[0] % 50) / 5, 100 + (p[1] % 50) / 5]",
        ),
        expr(
            CrossProperty,
            "s5",
            "scale",
            "var r = transform.rotation; [100 + r, 100 - r / 2]",
        ),
        expr(
            CrossProperty,
            "s7",
            "opacity",
            "clamp(100 - Math.abs(transform.rotation) * 2, 20, 100)",
        ),
        expr(
            CrossProperty,
            "s8",
            "scale",
            "var v = transform.position.velocity; [100 + Math.min(length(v), 300) / 10, 100]",
        ),
        expr(
            CrossProperty,
            "s9",
            "opacity",
            "clamp(100 - transform.position.speed / 20, 30, 100)",
        ),
        expr(
            CrossProperty,
            "t4",
            "scale",
            "var a = Math.abs(transform.rotation); [100 + a, 100 + a]",
        ),
        expr(
            CrossProperty,
            "t6",
            "rotation",
            "var v = transform.position.velocity; Math.atan2(v[1], v[0]) * 180 / Math.PI * 0.05",
        ),
        expr(
            CrossProperty,
            "title0",
            "textColor",
            "var r = transform.rotation; [0.5 + r / 10, 0.8, 1, 1]",
        ),
        expr(
            CrossProperty,
            "s12",
            "scale",
            "var o = transform.opacity; [o, o]",
        ),
        // Expression Controls: slider (keyed, and one driven by its own expression), colour,
        // point, checkbox, angle and layer.
        expr(Control, "ctrl", "control:slider:count", "Math.floor(time * 4) % 100"),
        expr(
            Control,
            "s5",
            "opacity",
            r#"20 + thisComp.layer("ctrl").effect("Amount")("Slider") * 0.6"#,
        ),
        expr(
            Control,
            "t2",
            "textColor",
            r#"thisComp.layer("ctrl").effect("Accent")("Color")"#,
        ),
        expr(
            Control,
            "s6",
            "fillColor",
            r#"var c = thisComp.layer("ctrl").effect("Accent")("Color"); var h = rgbToHsl(c); hslToRgb([(h[0] + time * 0.05) % 1, h[1], h[2], 1])"#,
        ),
        expr(
            Control,
            "t3",
            "fontSize",
            r#"36 + thisComp.layer("ctrl").effect("Amount")("Slider") / 10"#,
        ),
        expr(
            Control,
            "s0",
            "position",
            r#"value + thisComp.layer("ctrl").effect("Offset")("Point")"#,
        ),
        expr(
            Control,
            "t0",
            "rotation",
            r#"thisComp.layer("ctrl").effect("Spin")("Angle") * Math.sin(time)"#,
        ),
        expr(
            Control,
            "s1",
            "scale",
            r#"thisComp.layer("ctrl").effect("Enable")("Checkbox") == 1 ? value * 0.8 : value"#,
        ),
        expr(
            Control,
            "s2",
            "position",
            r#"var L = thisComp.layer("ctrl").effect("Target")("Layer"); value + (L.transform.position - [960, 540]) * 0.1"#,
        ),
        expr(
            Control,
            "bar3",
            "fillColor",
            r#"thisComp.layer("ctrl").effect("Accent")("Color")"#,
        ),
        // Text expressions.
        expr(
            Text,
            "title4",
            "sourceText",
            r#""Live update " + thisComp.layer("ctrl").effect("Count")("Slider")"#,
        ),
        expr(
            Text,
            "t5",
            "sourceText",
            r#"var f = Math.floor(time * 30); var s = Math.floor(f / 30); var m = Math.floor(s / 60); function pad(n) { return (n < 10 ? "0" : "") + n; } pad(m) + ":" + pad(s % 60) + ":" + pad(f % 30)"#,
        ),
        expr(
            Text,
            "t6",
            "sourceText",
            r#"var words = ["alpha", "bravo", "charlie", "delta", "echo"]; words[Math.floor(time) % words.length].toUpperCase() + " " + text.sourceText"#,
        ),
        expr(Text, "t7", "fontSize", "40 + 8 * Math.sin(time * 2)"),
        expr(
            Text,
            "t8",
            "sourceText",
            r#"var n = time * 12.5; "Speed " + n.toFixed(1) + " km/h""#,
        ),
        // Effect parameters.
        expr(
            EffectParam,
            "s7",
            "effect:gpu-brightness:b7:amount",
            "0.2 * Math.sin(time * 3)",
        ),
        expr(
            EffectParam,
            "s8",
            "effect:gpu-gaussian-blur:g8:radius",
            "linear(time % 4, 0, 4, 2, 20)",
        ),
        expr(
            EffectParam,
            "t4",
            "effect:gpu-saturation:sat4:amount",
            "ease(time % 2, 0, 2, 0.5, 1.5)",
        ),
        expr(
            EffectParam,
            "s9",
            "effect:gpu-hue-shift:h9:shift",
            r#"thisComp.layer("ctrl").effect("Spin")("Angle") + time * 30"#,
        ),
        // Multi-statement scripts with loops, functions, arrays and objects.
        expr(
            Script,
            "s10",
            "scale",
            "var s = 0; for (var i = 0; i < 10; i++) s += Math.sin(time + i); value + [s * 3, s * 3]",
        ),
        expr(
            Script,
            "s11",
            "position",
            "var amp = 0.06, freq = 2.5, decay = 5; var n = 0; \
             if (numKeys > 0) { n = nearestKey(time).index; if (key(n).time > time) n--; } \
             var t = n == 0 ? 0 : time - key(n).time; \
             if (n > 0 && t < 1) { var v = velocityAtTime(key(n).time - thisComp.frameDuration / 10); \
             value + v * amp * Math.sin(freq * t * 2 * Math.PI) / Math.exp(decay * t); } else { value; }",
        ),
        expr(
            Script,
            "t9",
            "scale",
            "function tri(t) { return 2 * Math.abs(2 * (t - Math.floor(t + 0.5))) - 1; } \
             var a = []; for (var i = 0; i < 8; i++) a.push(tri(time * 0.5 + i / 8) * (i + 1)); \
             var sum = a.reduce(function (p, c) { return p + c; }, 0); value + [sum, sum]",
        ),
        expr(
            Script,
            "s12",
            "opacity",
            "var x = 0, k = 0; while (k < 20) { x += Math.cos(time * (k + 1)) / (k + 1); k++; } \
             clamp(70 + x * 10, 10, 100)",
        ),
        expr(
            Script,
            "box1",
            "height",
            "var pts = [[0, 0], [100, 50], [200, -30], [300, 20]]; var i = Math.floor(time * 2) % pts.length; \
             var j = (i + 1) % pts.length; var u = time * 2 - Math.floor(time * 2); \
             var p = pts[i] + (pts[j] - pts[i]) * u; value + p[1] * 0.2",
        ),
        expr(
            Script,
            "t1",
            "rotation",
            "var items = [{ k: 3, v: Math.sin(time) }, { k: 1, v: Math.cos(time) }, { k: 2, v: Math.sin(time * 2) }]; \
             items.sort(function (a, b) { return a.k - b.k; }); \
             var vals = items.map(function (o) { return o.v * 4; }); vals[0] + vals[1] - vals[2]",
        ),
    ]);
    w
}

enum Kind {
    Text(String, f64),
    Shape(&'static str),
    Null,
}

struct Spec {
    id: String,
    kind: Kind,
    /// Native transform: centre offset and box size.
    at: [f64; 4],
    parent: Option<&'static str>,
    effects: Vec<Value>,
}

fn spec(id: &str, kind: Kind, at: [f64; 4]) -> Spec {
    Spec {
        id: id.to_owned(),
        kind,
        at,
        parent: None,
        effects: Vec::new(),
    }
}

fn effect(id: &str, kind: &str, param: &str, value: f64) -> Value {
    json!({"id": id, "enabled": true,
        "effect": {"type": "gpu-effect", "gpuEffectType": kind, "params": {param: value}}})
}

/// 42 layers: 4 nulls, 5 lower thirds of 3 layers, 10 text and 13 shape layers.
fn layers() -> Vec<Spec> {
    let mut out = vec![
        spec("ctrl", Kind::Null, [0.0, 0.0, 100.0, 100.0]),
        spec("rig1", Kind::Null, [-300.0, 0.0, 100.0, 100.0]),
        spec("rig2", Kind::Null, [500.0, -100.0, 100.0, 100.0]),
        spec("rig3", Kind::Null, [0.0, 350.0, 100.0, 100.0]),
    ];
    let titles = [
        "Breaking news from the field",
        "Markets rally after the vote",
        "Storm warning for the coast",
        "Interview with the director",
        "Live update",
    ];
    for (g, title) in titles.iter().enumerate() {
        let y = -360.0 + g as f64 * 170.0;
        out.push(spec(
            &format!("title{g}"),
            Kind::Text((*title).to_owned(), 44.0),
            [-420.0, y, 1000.0, 70.0],
        ));
        out.push(spec(
            &format!("box{g}"),
            Kind::Shape("#1b2a4a"),
            [-420.0, y, 700.0, 90.0],
        ));
        out.push(spec(
            &format!("bar{g}"),
            Kind::Shape("#ff9a1a"),
            [-800.0, y, 12.0, 90.0],
        ));
    }
    for i in 0..10 {
        out.push(spec(
            &format!("t{i}"),
            Kind::Text(format!("Label number {i}"), 36.0),
            [
                300.0 + (i % 2) as f64 * 300.0,
                -400.0 + i as f64 * 90.0,
                400.0,
                60.0,
            ],
        ));
    }
    for i in 0..13 {
        out.push(spec(
            &format!("s{i}"),
            Kind::Shape(if i % 2 == 0 { "#3366ff" } else { "#22cc88" }),
            [
                -700.0 + (i % 5) as f64 * 300.0,
                -200.0 + (i / 5) as f64 * 200.0,
                120.0,
                120.0,
            ],
        ));
    }
    let find = |out: &mut Vec<Spec>, id: &str| -> usize {
        out.iter().position(|s| s.id == id).expect("layer")
    };
    for (child, parent) in [
        ("s0", "rig1"),
        ("s1", "rig1"),
        ("s2", "rig1"),
        ("t0", "rig2"),
        ("t1", "rig2"),
        ("s3", "rig3"),
    ] {
        let i = find(&mut out, child);
        out[i].parent = Some(parent);
    }
    for (layer, fx) in [
        ("s7", effect("b7", "gpu-brightness", "amount", 0.0)),
        ("s8", effect("g8", "gpu-gaussian-blur", "radius", 10.0)),
        ("t4", effect("sat4", "gpu-saturation", "amount", 1.0)),
        ("s9", effect("h9", "gpu-hue-shift", "shift", 0.0)),
    ] {
        let i = find(&mut out, layer);
        out[i].effects.push(fx);
    }
    out
}

/// An item's keys on one property: `(item, property, [(frame, value)])`.
type Lane = (&'static str, &'static str, Vec<(f64, Value)>);

/// Keys the `loopOut` expressions loop, the keyed slider, and the many keys the inertial bounce
/// reads.
fn lanes() -> Vec<Lane> {
    let s3 = (-700.0 + 3.0 * 300.0, -200.0);
    let s11 = (-700.0 + 300.0, 0.0);
    let bounce = (0..=24)
        .map(|k| {
            let (dx, dy) = if k % 2 == 0 {
                (0.0, 0.0)
            } else {
                (120.0, -40.0)
            };
            (f64::from(k) * 40.0, json!([s11.0 + dx, s11.1 + dy]))
        })
        .collect();
    vec![
        (
            "s0",
            "scale",
            vec![
                (0.0, json!([100, 100])),
                (20.0, json!([130, 130])),
                (40.0, json!([100, 100])),
            ],
        ),
        (
            "t0",
            "scale",
            vec![
                (0.0, json!([100, 100])),
                (15.0, json!([110, 110])),
                (30.0, json!([100, 100])),
            ],
        ),
        (
            "bar0",
            "opacity",
            vec![(0.0, json!(1)), (12.0, json!(0.6)), (24.0, json!(1))],
        ),
        (
            "title1",
            "rotation",
            vec![(0.0, json!(-2)), (20.0, json!(2)), (40.0, json!(-2))],
        ),
        ("s1", "opacity", vec![(0.0, json!(1)), (15.0, json!(0.4))]),
        (
            "s3",
            "position",
            vec![
                (0.0, json!([s3.0, s3.1])),
                (20.0, json!([s3.0 + 50.0, s3.1])),
            ],
        ),
        ("t1", "opacity", vec![(0.0, json!(0.5)), (25.0, json!(1))]),
        (
            "title0",
            "rotation",
            vec![(0.0, json!(-3)), (30.0, json!(3))],
        ),
        ("s2", "rotation", vec![(0.0, json!(0)), (30.0, json!(90))]),
        (
            "title2",
            "rotation",
            vec![(0.0, json!(0)), (20.0, json!(1)), (40.0, json!(0))],
        ),
        (
            "s6",
            "scale",
            vec![(0.0, json!([100, 100])), (30.0, json!([103, 103]))],
        ),
        (
            "bar1",
            "opacity",
            vec![(0.0, json!(1)), (10.0, json!(0.7)), (20.0, json!(1))],
        ),
        (
            "s4",
            "rotation",
            vec![(0.0, json!(0)), (10.0, json!(20)), (25.0, json!(-10))],
        ),
        (
            "title3",
            "rotation",
            vec![(0.0, json!(0)), (30.0, json!(2))],
        ),
        ("t3", "rotation", vec![(0.0, json!(0)), (20.0, json!(5))]),
        ("s11", "position", bounce),
        (
            "ctrl",
            "control:slider:amount",
            vec![(0.0, json!(30)), (60.0, json!(100))],
        ),
    ]
}

fn controls() -> Value {
    json!([
        {"id": "amount", "name": "Amount", "kind": "slider", "value": 30},
        {"id": "count", "name": "Count", "kind": "slider", "value": 0},
        {"id": "accent", "name": "Accent", "kind": "color", "value": [1.0, 0.6, 0.1, 1.0]},
        {"id": "offset", "name": "Offset", "kind": "point", "value": [24, -12]},
        {"id": "enable", "name": "Enable", "kind": "checkbox", "value": true},
        {"id": "spin", "name": "Spin", "kind": "angle", "value": 15},
        {"id": "target", "name": "Target", "kind": "layer", "value": "rig3"}
    ])
}

fn reference(at: [f64; 4]) -> Value {
    json!({"x": at[0], "y": at[1], "width": at[2], "height": at[3], "rotation": 0})
}

/// The project JSON with each expression enabled where `enabled(index)` says so.
fn project_json(exprs: &[Expr], enabled: impl Fn(usize) -> bool) -> String {
    let specs = layers();
    let mut tracks = Vec::new();
    let mut items = Vec::new();
    for (i, s) in specs.iter().enumerate() {
        tracks.push(json!({"id": format!("v{i}"), "kind": "video", "visible": true, "order": i, "items": []}));
        let mut item = json!({
            "id": s.id, "trackId": format!("v{i}"), "from": 0, "durationInFrames": FRAMES,
            "transform": {"x": s.at[0], "y": s.at[1], "width": s.at[2], "height": s.at[3]},
        });
        let m = item.as_object_mut().expect("item");
        match &s.kind {
            Kind::Text(text, size) => {
                m.insert("type".into(), json!("text"));
                m.insert("text".into(), json!(text));
                m.insert("fontFamily".into(), json!("Inter"));
                m.insert("fontSize".into(), json!(size));
                m.insert("color".into(), json!("#ffffff"));
            }
            Kind::Shape(fill) => {
                m.insert("type".into(), json!("shape"));
                m.insert("shapeType".into(), json!("rectangle"));
                m.insert("fillColor".into(), json!(fill));
            }
            Kind::Null => {
                m.insert("type".into(), json!("null"));
            }
        }
        if let Some(parent) = s.parent {
            let p = specs.iter().find(|x| x.id == parent).expect("parent");
            m.insert(
                "transformParent".into(),
                json!({"parentItemId": parent, "parentReference": reference(p.at),
                    "childLocalReference": reference(s.at), "childWorldReference": reference(s.at)}),
            );
        }
        if !s.effects.is_empty() {
            m.insert("effects".into(), json!(s.effects));
        }
        items.push(item);
    }
    let lanes = lanes();
    let mut keyframes = Vec::new();
    for s in &specs {
        let own: Vec<Value> = exprs
            .iter()
            .enumerate()
            .filter(|(_, e)| e.item == s.id)
            .map(|(i, e)| {
                json!({"type": "expression", "targetProperty": e.target, "source": e.source,
                    "enabled": enabled(i), "language": "ae"})
            })
            .collect();
        let own_lanes: Vec<Value> = lanes
            .iter()
            .filter(|(item, _, _)| *item == s.id)
            .map(|(_, property, keys)| {
                json!({"property": property, "keyframes": keys.iter()
                    .map(|(frame, value)| json!({"frame": frame, "value": value, "easing": "linear"}))
                    .collect::<Vec<_>>()})
            })
            .collect();
        let has_controls = s.id == "ctrl";
        if own.is_empty() && own_lanes.is_empty() && !has_controls {
            continue;
        }
        let mut entry =
            json!({"itemId": s.id, "lanes": own_lanes, "links": [], "expressions": own});
        if has_controls {
            entry["controls"] = controls();
        }
        keyframes.push(entry);
    }
    json!({
        "schemaVersion": "2.1", "id": "expression-perf", "name": "Expression perf",
        "metadata": {"width": SIZE.0, "height": SIZE.1, "fps": FPS},
        "timeline": {"tracks": tracks, "items": items, "transitions": [],
            "keyframes": keyframes, "compositions": []}
    })
    .to_string()
}

fn parse(json: &str) -> Project {
    let project = Project::parse(json).expect("the perf project parses");
    assert!(
        project.warnings.is_empty(),
        "the perf project parses with warnings: {:?}",
        project.warnings
    );
    project
}

/// What the renderer computes for one layer at one frame.
#[derive(PartialEq)]
#[allow(clippy::large_enum_variant)]
enum Drawn {
    Text(TextStyle, Option<TextFrame>),
    Shape(Option<(LayerPlacement, TextPaint)>),
    Effects(Vec<Effect>, LayerPlacement),
}

/// One frame's CPU work through the functions `editor-engine` calls per frame: the render graph
/// (`execute_scene`), then per drawn layer `text_style_at` and `text_frame` (`draw_text_style`),
/// `shape_frame` (`draw_layer`), and for a drawn layer with effects `express_effects` and
/// `canvas_placement` (`layer_effects`, `effected`). Nulls draw nothing. Returns how many layers
/// drew.
fn draw_frame(
    project: &Project,
    m: &dyn Measurer,
    media: &HashMap<String, MediaFingerprint>,
    frame: i64,
    out: &mut Vec<Drawn>,
) -> usize {
    plan_frame(project, media, frame);
    compose_frame(project, m, frame, out)
}

/// The render graph of one frame: what the engine compiles before drawing.
fn plan_frame(project: &Project, media: &HashMap<String, MediaFingerprint>, frame: i64) {
    let graph = compile_render_graph(project, frame, SIZE, 0, false, media).expect("render graph");
    black_box(&graph);
}

/// The CPU drawing of one frame after its render graph; returns how many layers drew.
fn compose_frame(project: &Project, m: &dyn Measurer, frame: i64, out: &mut Vec<Drawn>) -> usize {
    let scene = Scene::root_at(project, SIZE).measured(Some(m));
    let mut drew = 0;
    for draw in scene.timeline.draws_at(frame) {
        let Draw::Layer(layer) = draw else {
            continue;
        };
        let visible = match &layer.content {
            Content::Text(style) => {
                let style = text_style_at(&scene, layer, style, frame).expect("text style");
                let placed = text_frame(&scene, layer, &style, frame, m).expect("text frame");
                let visible = placed.is_some();
                out.push(Drawn::Text(style, placed));
                visible
            }
            Content::Shape(style) => {
                let placed = shape_frame(&scene, layer, style, frame).expect("shape frame");
                let visible = placed.is_some();
                out.push(Drawn::Shape(placed));
                visible
            }
            Content::Null => false,
            _ => panic!("the perf project holds only text, shape and null layers"),
        };
        if !visible {
            continue;
        }
        drew += 1;
        let mut effects = scene.timeline.effects_for(layer, frame);
        if !effects.is_empty() {
            express_effects(&scene, layer, &mut effects, frame);
            let placement = canvas_placement(&scene, layer, frame).expect("canvas placement");
            out.push(Drawn::Effects(effects, placement));
        }
    }
    drew
}

fn outputs(project: &Project, media: &HashMap<String, MediaFingerprint>, frame: i64) -> Vec<Drawn> {
    let mut out = Vec::new();
    draw_frame(project, &Mono, media, frame, &mut out);
    out
}

fn percentile(sorted: &[f64], per_cent: usize) -> f64 {
    sorted[sorted.len() * per_cent / 100]
}

/// Diagnostic, not the gate: where the added time goes. Times the same frames again, the render
/// graph alone and the drawing alone, and counts the expressions the render plan must treat as
/// reading any layer (`References::dynamic`).
fn split_report(
    on: &Project,
    off: &Project,
    specs: &[Spec],
    media: &HashMap<String, MediaFingerprint>,
) -> Value {
    let dynamic = specs
        .iter()
        .filter_map(|s| on.timeline.keyframes(&s.id))
        .flat_map(|k| &k.expressions)
        .filter(|e| e.references().dynamic)
        .count();
    let mut out = Vec::new();
    let mut split = [[Vec::new(), Vec::new()], [Vec::new(), Vec::new()]];
    for frame in 0..FRAMES {
        let order = if frame % 2 == 0 {
            [(0, on), (1, off)]
        } else {
            [(1, off), (0, on)]
        };
        for (side, project) in order {
            let start = Instant::now();
            plan_frame(project, media, frame);
            split[0][side].push(start.elapsed().as_secs_f64() * 1e3);
            out.clear();
            let start = Instant::now();
            compose_frame(project, &Mono, frame, &mut out);
            split[1][side].push(start.elapsed().as_secs_f64() * 1e3);
            black_box(&out);
        }
    }
    let [plan, draw] = split.map(|part| {
        part.map(|mut ms| {
            ms.sort_by(f64::total_cmp);
            percentile(&ms, 50)
        })
    });
    json!({
        "dynamic_references": dynamic,
        "render_graph_on_median_ms": plan[0],
        "render_graph_off_median_ms": plan[1],
        "render_graph_added_median_ms": plan[0] - plan[1],
        "draw_on_median_ms": draw[0],
        "draw_off_median_ms": draw[1],
        "draw_added_median_ms": draw[0] - draw[1],
    })
}

#[test]
fn hundred_active_expressions_add_at_most_one_millisecond_per_frame() {
    let exprs = workload();
    assert_eq!(exprs.len(), 100, "the gate needs exactly 100 expressions");
    let counts: Vec<(&str, usize)> = Category::ALL
        .iter()
        .map(|c| (c.key(), exprs.iter().filter(|e| e.category == *c).count()))
        .collect();
    let on = parse(&project_json(&exprs, |_| true));
    let off = parse(&project_json(&exprs, |_| false));
    let media = HashMap::new();
    let specs = layers();
    let drawn_layers = specs
        .iter()
        .filter(|s| !matches!(s.kind, Kind::Null))
        .count();

    // Every expression is in the project, enabled and compiled; none is enabled in the baseline.
    let mut compiled = 0;
    for (project, active) in [(&on, true), (&off, false)] {
        for s in &specs {
            let Some(k) = project.timeline.keyframes(&s.id) else {
                continue;
            };
            for e in &k.expressions {
                assert_eq!(e.language(), Language::AfterEffects, "{}", e.source());
                if let Some(Err(error)) = e.program() {
                    panic!("`{}` does not compile: {error}", e.source());
                }
                assert_eq!(e.enabled, active, "{}", e.source());
                compiled += usize::from(active);
            }
        }
    }
    assert_eq!(compiled, 100, "enabled expressions in the project");

    // Every expression evaluates without error on frames across the run.
    let scene = Scene::root(&on).measured(Some(&Mono));
    for frame in (0..FRAMES).step_by(37).chain([FRAMES - 1]) {
        for e in &exprs {
            let property = editor_core::property_registry::PropertyRegistry::parse_id(&e.target)
                .expect("target property");
            let report = expression_report(&scene, &e.item, &property, frame as f64, FPS)
                .unwrap_or_else(|| panic!("no expression on {}.{}", e.item, e.target));
            assert!(
                report.error.is_none(),
                "{}.{} at frame {frame}: `{}` failed: {:?}",
                e.item,
                e.target,
                e.source,
                report.error
            );
        }
    }

    // The lower thirds read the stub measurer: `title0` lays out on one line, 28 characters of
    // 22 px, and its box is 48 px wider.
    let box0 = expression_report(
        &scene,
        "box0",
        &editor_types::property::PropertyId::Width,
        900.0,
        FPS,
    )
    .expect("box0 width");
    assert_eq!(box0.value, PropertyValue::Scalar(28.0 * 22.0 + 48.0));

    // Every expression changes what the renderer draws: disabling it alone changes the frame.
    for (i, e) in exprs.iter().enumerate() {
        let without = parse(&project_json(&exprs, |j| j != i));
        for frame in ABLATION_FRAMES {
            assert!(
                outputs(&on, &media, frame) != outputs(&without, &media, frame),
                "{}.{} (`{}`) does not change frame {frame}",
                e.item,
                e.target,
                e.source
            );
        }
    }

    // Warm up both projects with one full pass.
    let mut out = Vec::new();
    for frame in 0..FRAMES {
        for project in [&on, &off] {
            out.clear();
            draw_frame(project, &Mono, &media, frame, &mut out);
        }
    }

    // Time each frame with expressions on and off, alternating which goes first.
    let mut on_ms = Vec::with_capacity(FRAMES as usize);
    let mut off_ms = Vec::with_capacity(FRAMES as usize);
    let mut paired = Vec::with_capacity(FRAMES as usize);
    for frame in 0..FRAMES {
        let mut sample = |project: &Project| {
            out.clear();
            let start = Instant::now();
            let drew = draw_frame(project, &Mono, &media, frame, &mut out);
            let ms = start.elapsed().as_secs_f64() * 1e3;
            black_box(&out);
            (ms, drew)
        };
        let ((a, drew_on), (b, drew_off)) = if frame % 2 == 0 {
            let a = sample(&on);
            (a, sample(&off))
        } else {
            let b = sample(&off);
            (sample(&on), b)
        };
        assert_eq!(
            (drew_on, drew_off),
            (drawn_layers, drawn_layers),
            "every text and shape layer draws at frame {frame}"
        );
        on_ms.push(a);
        off_ms.push(b);
        paired.push(a - b);
    }
    on_ms.sort_by(f64::total_cmp);
    off_ms.sort_by(f64::total_cmp);
    paired.sort_by(f64::total_cmp);
    let on_median = percentile(&on_ms, 50);
    let off_median = percentile(&off_ms, 50);
    let added = on_median - off_median;
    let release = !cfg!(debug_assertions);
    let split = release.then(|| split_report(&on, &off, &specs, &media));
    let report = json!({
        "test": "expression_perf",
        "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        "frames": FRAMES,
        "expressions": compiled,
        "layers": specs.len(),
        "drawn_layers": drawn_layers,
        "workload": counts.iter().map(|(k, n)| (k.to_string(), json!(n))).collect::<serde_json::Map<_, _>>(),
        "on_median_ms": on_median,
        "on_p95_ms": percentile(&on_ms, 95),
        "off_median_ms": off_median,
        "off_p95_ms": percentile(&off_ms, 95),
        "added_median_ms": added,
        "added_paired_median_ms": percentile(&paired, 50),
        "budget_ms": BUDGET_MS,
        "diagnostic_split": split,
    });
    println!("{report}");
    if release {
        assert!(
            added <= BUDGET_MS,
            "100 expressions add {added:.3} ms median per frame, over the {BUDGET_MS} ms budget"
        );
    }
}

/// Fifty shape layers on a grid, each with a rotation expression that never ends (it runs until
/// the operation budget stops it); with `readers`, each also has an opacity expression that reads
/// its own rotation.
fn runaway_project(readers: bool, enabled: bool) -> Project {
    let mut tracks = Vec::new();
    let mut items = Vec::new();
    let mut keyframes = Vec::new();
    for i in 0..50 {
        let id = format!("r{i}");
        let (x, y) = (
            (i % 10) as f64 * 160.0 - 720.0,
            (i / 10) as f64 * 160.0 - 320.0,
        );
        tracks.push(json!({"id": format!("v{i}"), "kind": "video", "visible": true, "order": i, "items": []}));
        items.push(
            json!({"id": id, "trackId": format!("v{i}"), "from": 0, "durationInFrames": FRAMES,
            "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff",
            "transform": {"x": x, "y": y, "width": 80, "height": 80}}),
        );
        let mut expressions = vec![json!({"type": "expression", "targetProperty": "rotation",
            "source": "while (true) {}", "enabled": enabled, "language": "ae"})];
        if readers {
            expressions.push(json!({"type": "expression", "targetProperty": "opacity",
                "source": "transform.rotation / 360", "enabled": enabled, "language": "ae"}));
        }
        keyframes.push(json!({"itemId": id, "lanes": [], "links": [], "expressions": expressions}));
    }
    parse(
        &json!({
            "schemaVersion": "2.1", "id": "runaway", "name": "Runaway expressions",
            "metadata": {"width": SIZE.0, "height": SIZE.1, "fps": FPS},
            "timeline": {"tracks": tracks, "items": items, "transitions": [],
                "keyframes": keyframes, "compositions": []}
        })
        .to_string(),
    )
}

/// Median and 95th percentile of the time to draw each of `frames` frames (as the gate above
/// draws one), after one untimed frame.
fn frame_times(project: &Project, frames: i64) -> (f64, f64) {
    let media = HashMap::new();
    let mut out = Vec::new();
    draw_frame(project, &Mono, &media, 0, &mut out);
    let mut ms: Vec<f64> = (0..frames)
        .map(|frame| {
            out.clear();
            let start = Instant::now();
            draw_frame(project, &Mono, &media, frame, &mut out);
            let took = start.elapsed().as_secs_f64() * 1e3;
            black_box(&out);
            took
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    (percentile(&ms, 50), percentile(&ms, 95))
}

/// What fifty expressions that never end cost per frame: each runs until the operation budget
/// stops it. Reported, not gated: the number is the cost of a broken project, which must stay
/// bounded and should stay small.
///
/// ```sh
/// cargo test --release -p editor-core --test expression_perf runaway -- --ignored --nocapture
/// ```
#[test]
#[ignore = "perf: run in release with --ignored"]
fn fifty_runaway_expressions_cost_per_frame() {
    const TIMED: i64 = 20;
    let mut report = serde_json::Map::new();
    for (key, readers) in [("independent", false), ("read_by_opacity", true)] {
        let on = runaway_project(readers, true);
        let off = runaway_project(readers, false);
        // Every runaway expression fails with the budget error and draws its value before it.
        let scene = Scene::root(&on).measured(Some(&Mono));
        let rotation = editor_types::property::PropertyId::Rotation;
        let r = expression_report(&scene, "r0", &rotation, 0.0, FPS).expect("an expression");
        assert_eq!(
            r.error.map(|e| e.message).as_deref(),
            Some("RangeError: the expression ran past its operation budget")
        );
        let (on_median, on_p95) = frame_times(&on, TIMED);
        let (off_median, _) = frame_times(&off, TIMED);
        report.insert(
            key.into(),
            json!({"expressions": if readers { 100 } else { 50 }, "runaway": 50,
                "frames": TIMED, "on_median_ms": on_median, "on_p95_ms": on_p95,
                "off_median_ms": off_median, "added_median_ms": on_median - off_median}),
        );
    }
    let report = json!({
        "test": "expression_perf runaway",
        "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        "cases": report,
    });
    println!("{report}");
}
