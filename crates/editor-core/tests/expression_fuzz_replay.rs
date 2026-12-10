//! Replays the `expression_parser` fuzz target's path (`expression_harness::exercise`) at the full
//! operation budget over its seed corpus (`fuzz/seeds/expression_parser/`) and over hostile
//! inputs: each returns `Ok` or `Err` without panicking, overflowing the stack or running past
//! the budget, and the budget bounds its time as well as its steps.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod expression_harness;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use editor_core::expression::{MAX_OPERATIONS, MAX_SOURCE_UNITS};
use expression_harness::exercise;

/// How many times longer than `while (true) {}` (the cheapest way to spend the whole budget) an
/// input may take. Work the budget does not charge for shows up as a larger factor. In a debug
/// build the slowest input below took 12 times the baseline on an idle machine and 33 on a busy
/// one; with any one of the charges they exercise removed, the fastest to fail took 84 times.
const MAX_SLOWDOWN: u32 = 60;

fn timed(source: &str) -> Duration {
    let start = Instant::now();
    let _ = exercise(source, MAX_OPERATIONS);
    start.elapsed()
}

fn time_limit() -> Duration {
    let baseline = (0..3).map(|_| timed("while (true) {}")).min().unwrap();
    (baseline * MAX_SLOWDOWN).max(Duration::from_millis(50))
}

/// Runs every source through the fuzz path and fails on one that takes more than
/// [`MAX_SLOWDOWN`] times the baseline, timed right before it so both see the same machine load.
fn assert_bounded(sources: Vec<String>) {
    for source in sources {
        let limit = time_limit();
        let took = timed(&source);
        assert!(
            took <= limit,
            "{:?} took {took:?}, over {MAX_SLOWDOWN} times `while (true) {{}}` ({limit:?})",
            source.chars().take(120).collect::<String>()
        );
    }
}

#[test]
fn expression_fuzz_seeds_compile_and_evaluate() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/expression_parser");
    let mut seeds: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    seeds.sort();
    assert!(
        seeds.len() >= 12,
        "{} seeds in {}",
        seeds.len(),
        dir.display()
    );
    for path in seeds {
        let source = fs::read_to_string(&path).unwrap();
        let results =
            exercise(&source, MAX_OPERATIONS).unwrap_or_else(|d| panic!("{}: {d}", path.display()));
        assert!(
            results.iter().any(Result::is_ok),
            "{}: {results:?}",
            path.display()
        );
    }
}

/// Nesting deeper than any parser allows, both past the source length cap and just under it.
fn deep_sources() -> Vec<String> {
    let nest =
        |open: &str, close: &str, n: usize| format!("{}1{}", open.repeat(n), close.repeat(n));
    let half = MAX_SOURCE_UNITS / 2 - 8;
    vec![
        nest("(", ")", 100_000),
        nest("[", "]", 100_000),
        nest("(", ")", half),
        nest("[", "]", half),
        nest("{", "}", half),
        nest("[(", ")]", half / 2),
        nest("f(", ")", half / 2),
        nest("`${", "}`", half / 3),
        nest("({a:", "})", half / 4),
        nest("function f(){return ", "}", 2_000),
        nest("(() => { return ", "})()", 2_000),
        nest("try { ", " } catch (e) {}", 2_000),
        format!("{}1", "-".repeat(MAX_SOURCE_UNITS - 1)),
        format!("{}1", "!".repeat(MAX_SOURCE_UNITS - 1)),
        format!("{}1", "~".repeat(MAX_SOURCE_UNITS - 1)),
        format!("{}x", "typeof ".repeat(9_000)),
        format!("{}x", "new ".repeat(16_000)),
        format!("{}x", "++".repeat(32_000)),
        format!("x{}", ".y".repeat(32_000)),
        format!("x{}", "[0]".repeat(21_000)),
        format!("x{}", "()".repeat(32_000)),
        format!("{}1", "a = ".repeat(16_000)),
        format!("{}1", "x => ".repeat(13_000)),
        format!("{}1", "1 ? ".repeat(16_000)),
        format!("{}1", "if (1) ".repeat(9_000)),
        format!("{}1", "for (;;) ".repeat(7_000)),
        format!("{}1", "while (0) ".repeat(6_000)),
        format!("{}1", "do ".repeat(21_000)),
        format!("{}1", "l: ".repeat(21_000)),
        format!("{}1", "switch (1) { case 1: ".repeat(3_000)),
        format!("[{}x]", "...".repeat(21_000)),
        "/*".repeat(32_000),
    ]
}

/// Inputs at the lexer's edges: lengths at the cap, odd characters, unterminated tokens.
fn lexical_sources() -> Vec<String> {
    vec![
        "\u{1F600}".repeat(MAX_SOURCE_UNITS / 2),
        format!("'{}'", "\u{1F600}".repeat(MAX_SOURCE_UNITS / 2 - 1)),
        format!("'{}'", "a".repeat(MAX_SOURCE_UNITS - 2)),
        format!("'{}'.length", "\\u{10FFFF}".repeat(6_000)),
        "9".repeat(MAX_SOURCE_UNITS),
        format!("0x{}", "f".repeat(MAX_SOURCE_UNITS - 2)),
        format!("0.{}1", "0".repeat(MAX_SOURCE_UNITS - 3)),
        format!("1e{}", "9".repeat(400)),
        format!("{} = 1", "a".repeat(MAX_SOURCE_UNITS - 4)),
        "\u{feff}1 + 1".to_owned(),
        "1\r\n+\r2\u{2028}+\u{2029}3".to_owned(),
        "'\0' + \"\\0\" + '\\x00'".to_owned(),
        "'\\uD800' + '\\uDFFF\\uD800' + String.fromCharCode(0xD800, 0xDFFF)".to_owned(),
        "'\u{1F600}'.split('').length + '\u{1F600}'.charCodeAt(1)".to_owned(),
        "'unterminated".to_owned(),
        "\"unterminated\\".to_owned(),
        "`unterminated ${".to_owned(),
        "/* unterminated".to_owned(),
        "'\\u{110000}'".to_owned(),
        "'\\u{'".to_owned(),
        "'\\x'".to_owned(),
        "1..toString()".to_owned(),
        "0b2 + 0o9 + 08 + 1_000 + 1__0".to_owned(),
        "a\\u0062c".to_owned(),
        "\u{0}".repeat(64),
        "@#$%^&|\\".to_owned(),
    ]
}

/// Programs that loop, recurse, or try to allocate without bound.
fn runtime_sources() -> Vec<String> {
    [
        "while (true) {}",
        "for (;;) {}",
        "do {} while (1)",
        "while (1) { try {} catch (e) {} }",
        "for (;;) { try { throw 1 } catch (e) {} }",
        "for (;;) { try { null.x } catch (e) {} finally { continue } }",
        "l: for (;;) { for (;;) { continue l } }",
        "function f() { return f() } f()",
        "function f() { try { return f() } catch (e) { return f() } } f()",
        "function f() { try { return f() } finally { return f() } } f()",
        "var f = () => f(); f()",
        "function a() { return b() } function b() { return a() } a()",
        "function f(n) { return n <= 0 ? 0 : f(n - 1) + f(n - 1) } f(60)",
        "function f() { return [1].map(f) } f()",
        "function f() { return [2, 1].sort(f) } f()",
        "'a'.repeat(1e9)",
        "'a'.repeat(Infinity)",
        "'a'.repeat(-1)",
        "'ab'.repeat(2 ** 31)",
        "var s = 'a'; while (true) s += s",
        "var s = 'a'; for (;;) s = s + s + s",
        "var s = 'abc'; for (;;) s = s.split('').join(s)",
        "var a = [1]; for (;;) a = a.concat(a)",
        "var a = []; for (;;) a.push(a)",
        "var a = []; for (;;) a.push('x'.repeat(1000))",
        "var a = [1]; for (;;) a = [a, a]",
        "var o = {}; for (var i = 0; ; i++) o['k' + i] = i",
        "var o = {}; for (;;) o = { o: o, p: o }",
        "Array(1e9)",
        "new Array(4294967295)",
        "Array(2 ** 32 - 1).join('x')",
        "var a = []; a.length = 1e9",
        "var a = []; a[1e9] = 1",
        "var a = []; a[-1] = 1; a[NaN] = 2; a[1.5] = 3; a.length",
        "'x'.padStart(1e9)",
        "'x'.padEnd(2 ** 31, 'ab')",
        "[1, 2, 3].join('x'.repeat(60000))",
        "var a = []; for (var i = 0; i < 1e6; i++) a.push(i); a.join(a.join())",
        "var a = []; for (var i = 0; i < 1e6; i++) a.push(i); a.toString().length",
        "var a = []; for (var i = 0; i < 4000; i++) a.push(i % 7); a.sort(function () { return Math.random() - 0.5 }).length",
        "var a = []; for (var i = 0; i < 4000; i++) a.push(i); a.sort(function () { return NaN }).length",
        "[3, 1, 2].sort(function () { throw 1 })",
        "var a = [3, 1, 2]; a.sort(function (x, y) { a.push(x); return x - y }); a.length",
        "var a = [1, 2, 3]; a.map(function (x) { a.push(x); return x }).length",
        "var a = [1, 2, 3]; for (var i = 0; i < a.length; i++) a.push(i)",
        "var c = [1]; c[0] = c; c.join() + String(c) + (c == 1) + c.concat(c).length",
        "var o = {}; o.o = o; Object.keys(o).length + String(o)",
        "var a = []; for (var i = 0; i < 20000; i++) a = [a]; a + a.toString() + Number(a)",
        "(1e300).toFixed(100) + (1e-300).toFixed(100) + (-0).toPrecision(100)",
        "(123.456).toString(2) + (1e-300).toString(36) + Number.MAX_VALUE.toString(2)",
        "(0.1).toString(3) + (2 ** 53).toString(36) + (-1e21).toFixed(2) + (5e-324).toString(2)",
        "(1).toString(1)",
        "(1).toFixed(-1)",
        "(1).toPrecision(0)",
        "parseInt('9'.repeat(400)) + parseFloat('1e999999') + Number('0x' + 'f'.repeat(300))",
        "parseInt('1', 37) + parseInt('z', 36) + parseInt('', 0) + parseInt('0x', 16)",
        "2 ** 1e9 + (-8) ** (1 / 3) + 1 / 0 + 0 % 0 + -0 % 1",
        "(1 << 1e9) + (~~1e300) + (9007199254740993 | 0) + (-1 >>> 0) + (1 >> -1)",
        "Math.max() + Math.min() + Math.pow(0, -1) + Math.atan2(0, -0) + Math.round(-0.5)",
        "Math.max.apply(null, Array(100000))",
        "wiggle(1e9, 1e9, 1e9, 1e9, 1e9)",
        "wiggle(NaN, NaN, NaN, NaN, NaN)",
        "wiggle(-1, Infinity, -Infinity)",
        "loopOut('cycle', 1e9) + loopOut('pingpong', -1) + loopIn('continue', NaN)",
        "loopOutDuration('cycle', 1e308) + loopInDuration('offset', -1e308)",
        "loopOut('offset', 1e-300) + loopIn('pingpong', 1e-300)",
        "valueAtTime(1e308) + valueAtTime(-Infinity) + velocityAtTime(NaN)",
        "smooth(1e9, 1e9) + smooth(NaN, NaN, NaN) + smooth(-1, -1)",
        "posterizeTime(1e-300); time + value",
        "posterizeTime(-1); value",
        "posterizeTime(Infinity); value",
        "posterizeTime(NaN); valueAtTime(time)",
        "sourceRectAtTime(NaN, true).width + thisComp.layer('Null 1').sourceRectAtTime().width",
        "thisLayer.parent.parent",
        "fromComp([1e308, 1e308]) + toComp([NaN, NaN, NaN])",
        "thisComp.layer('Null 1').fromComp([1, 2])",
        "key(1e9)",
        "key(NaN)",
        "nearestKey(NaN).index + nearestKey(Infinity).index",
        "thisComp.layer(1e9)",
        "thisComp.layer(-1)",
        "thisComp.layer(NaN)",
        "comp(String(1e9)).layer(1)",
        "effect(1e9)",
        "effect(0)(0)",
        "effect('Slider Control')(1e9)",
        "thisLayer('maskPath')",
        "thisLayer.mask(1)",
        "thisProperty.propertyGroup(1e9)",
        "linear(time, 0, 0, 0, 1) + ease(NaN, NaN, NaN, [1, 2], [3]) + easeOut(time, 1, 0, [], [1, 2, 3])",
        "seedRandom(NaN, true); random([1e308, -1e308]) + noise([1e308, NaN, Infinity]) + gaussRandom(Infinity)",
        "seedRandom(Infinity); random(Infinity, -Infinity)",
        "length([1e308, 1e308]) + cross([1, 2, 3], [4, 5, 6]) + normalize([0, 0]) + lookAt([0, 0, 0], [0, 0, 0])",
        "div([1, 2], 0) + mul([1, 2], Infinity) + add([1], [1, 2, 3]) + sub([], [])",
        "clamp(value, NaN, NaN) + clamp([1, 2, 3], [0], 1) + degreesToRadians(Infinity)",
        "rgbToHsl([1, 2, 3, 4]) + hslToRgb([NaN, NaN, NaN, NaN]) + hexToRgb('#' + 'f'.repeat(9999))",
        "'abc'.substring(-1e308, 1e308) + 'abc'.slice(NaN, Infinity) + 'abc'.indexOf('', 1e308)",
        "'abc'.split('', 1e9).length + 'abc'.split('b', -1).length + 'abc'.lastIndexOf('', -1e308)",
        "'abc'.charAt(1e308) + 'abc'.charCodeAt(-1) + 'abc'.substr(-1e308, 1e308)",
        "'aaaa'.replace('a', 'b'.repeat(60000)).length",
        "var s = 'a'.repeat(60000); s.split('a').length + s.indexOf('b') + s.toUpperCase().length",
        "String(Symbol)",
        "this.constructor.constructor('return 1')()",
        "Object.keys(null)",
        "Object.keys(thisLayer)",
        "JSON.stringify(thisComp)",
        "undefined.x",
        "null()",
        "(1)()",
        "new value()",
        "delete thisLayer.name",
        "thisComp = 1",
        "arguments.callee",
        "eval('1')",
        "var x = 1; x.y.z = 2",
        "let x = x",
        "const c = 1; c = 2",
        "typeof undeclared + typeof thisComp + typeof thisLayer.position",
        "[] + {} + [] * {} + (function () {}) + (() => 1)",
        "var a = [1, 2, 3]; a.length = 0; a[5] = 1; a.indexOf(undefined) + a.length",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect()
}

/// Work that grows with a value, which the budget once charged a constant for. Each case is a
/// setup that builds a long string, a large object or a long array within the budget, and an
/// operation that then reads it until the budget runs out.
fn uncharged_work_cases() -> Vec<(String, String)> {
    let strings = "var s = 'a'.repeat(1000000); var t = 'a'.repeat(1000000); ";
    let digits = "var s = '1'.repeat(1000000); ";
    let spaces = "var s = ' '.repeat(1000000); ";
    let literal = format!("'{}'", "a".repeat(30_000));
    let keys = (0..2000)
        .map(|i| format!("k{i}:1"))
        .collect::<Vec<_>>()
        .join(",");
    let object = format!("var o = {{{keys}}}; ");
    // `a` holds 2^doublings references to one long string, built without passing the string to a
    // builtin (which spends for reading it) once per element.
    let copies = |doublings: u32| {
        format!(
            "var s = 'a'.repeat(1000000); var a = [s]; \
             for (var i = 0; i < {doublings}; i++) a = a.concat(a); "
        )
    };
    // Almost matching at every position: a naive search compares half a million units at each.
    let needle = format!("{strings}var n = t.slice(0, 500000) + 'b'; ");
    let parts = vec!["b"; 16_000].join(", ");
    let mut cases: Vec<(String, String)> = Vec::new();
    let mut add = |setup: &str, op: &str| cases.push((setup.to_owned(), op.to_owned()));
    add("var o = {}; ", "for (var i = 0; ; i++) o['k' + i] = i");
    add("", &format!("for (;;) ({{{keys}}})"));
    add(&object, "for (;;) o.k1999");
    add(&object, "for (;;) o.missing");
    add(&object, "for (;;) o.k1999 = 2");
    add(&object, "for (;;) o['k' + 1999]");
    // A builtin, so the call itself costs little next to finding `f` among the keys.
    add(&format!("{object}o.f = Math.abs; "), "for (;;) o.f()");
    add(
        &format!("{strings}var o = {{}}; o[s] = 1; "),
        "for (;;) o[t]",
    );
    add("", &format!("for (;;) {literal}.length"));
    add("", &format!("for (;;) {literal} == {literal}"));
    add(
        "var k = '0'.repeat(1000000); var a = [1]; ",
        "for (;;) a[k]",
    );
    add(
        "var k = '0'.repeat(1000000); var a = [1]; ",
        "for (;;) a[k] = 1",
    );
    add(
        &format!("{}var t = 'a'.repeat(999999) + 'b'; ", copies(17)),
        "a.indexOf(t) + a.includes(t)",
    );
    add(&copies(10), "a.sort().length");
    add(
        &format!("{digits}var a = 'a'.repeat(100000).split(''); "),
        "a.sort(function () { return s }).length",
    );
    add(&needle, "s.indexOf(n)");
    add(&needle, "s.includes(n)");
    add(&needle, "s.lastIndexOf(n)");
    add(&needle, "s.split(n).length + s.replace(n, '').length");
    add(
        "var s = 'a'.repeat(1000000); var b = 'b'; ",
        &format!("for (;;) s.concat({parts})"),
    );
    for op in [
        "for (;;) s.length",
        "for (;;) s[999999]",
        "for (;;) s < t",
        "for (;;) s == t",
        "for (;;) s === t",
        "for (;;) s !== t",
        "for (;;) { switch (s) { case t: } }",
        "for (;;) s.charAt(999999)",
        "for (;;) s.indexOf('b')",
    ] {
        add(strings, op);
    }
    for setup in [digits, spaces] {
        for op in [
            "for (;;) +s",
            "for (;;) -s",
            "for (;;) ~s",
            "for (;;) s == 1",
            "for (;;) s - 0",
            "for (;;) s > 0",
            "for (;;) Math.abs(s)",
            "for (;;) [s, s] * 2",
            "for (;;) { var u = s; u++ }",
            "var a = []; for (;;) try { a.length = s } catch (e) {}",
        ] {
            add(setup, op);
        }
    }
    cases
}

#[test]
fn expression_fuzz_deep_inputs_stay_bounded() {
    assert_bounded(deep_sources());
}

#[test]
fn expression_fuzz_lexical_inputs_stay_bounded() {
    assert_bounded(lexical_sources());
}

#[test]
fn expression_fuzz_runtime_inputs_stay_bounded() {
    assert_bounded(runtime_sources());
}

#[test]
fn expression_fuzz_uncharged_work_stays_bounded() {
    let cases = uncharged_work_cases();
    // Each operation must run: a setup that runs out of budget, or an operation that throws,
    // would leave it untested.
    for (setup, op) in &cases {
        let [rotation, _] = exercise(&format!("{setup}1"), MAX_OPERATIONS).unwrap();
        assert!(
            rotation.is_ok(),
            "the setup alone fails: {:?}: {rotation:?}",
            setup.chars().take(120).collect::<String>()
        );
        let [rotation, _] = exercise(&format!("{setup}{op}"), MAX_OPERATIONS).unwrap();
        assert!(
            rotation.is_ok()
                || matches!(&rotation, Err(d) if d.message.contains("operation budget")),
            "{op:?} neither returns nor runs out of budget: {rotation:?}"
        );
    }
    assert_bounded(cases.into_iter().map(|(setup, op)| setup + &op).collect());
}
