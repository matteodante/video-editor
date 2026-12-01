//! Text layout against 0.1.11's own answers (`tests/fixtures/text-layout-0.1.11.json`, made by
//! `v2/tools/text-layout-fixture.mjs` running `layoutTextBlock` with a stub measurer): every line's text, width, top,
//! baseline, start, font (its style included), spacing, colour, underline and inline runs, the block's height and the
//! background rectangle, equal to their bits; stacked spans and inline flows included.

use editor_core::text::{Font, HAlign, Measurer, Span, TextStyle, VAlign, layout};
use serde_json::Value;

/// The fixture's stub: each code point `size × (0.4 + (code % 7) × 0.05)` plus the letter-spacing; ascent 0.8, descent
/// 0.2 of the size (the weight changes nothing).
struct Stub;

impl Measurer for Stub {
    fn measure(&self, font: &Font, text: &str, letter_spacing: f64) -> f64 {
        text.chars().fold(0.0, |w, ch| {
            w + (font.size * (0.4 + f64::from(u32::from(ch) % 7) * 0.05) + letter_spacing)
        })
    }
    fn metrics(&self, font: &Font) -> (f64, f64) {
        (font.size * 0.8, font.size * 0.2)
    }
}

fn f(v: &Value) -> f64 {
    v.as_f64().expect("a number")
}

fn hex(v: &Value) -> [u8; 3] {
    let s = v.as_str().expect("a colour").trim_start_matches('#');
    let n = u32::from_str_radix(s, 16).expect("hex");
    [(n >> 16) as u8, (n >> 8) as u8, n as u8]
}

fn weight(v: &Value) -> u16 {
    match v.as_str().unwrap_or("normal") {
        "medium" => 500,
        "semibold" => 600,
        "bold" => 700,
        _ => 400,
    }
}

/// `resolveSpanStyles` over the fixture's item.
fn spans(item: &Value) -> Vec<Span> {
    let or = |span: &Value, key: &str| -> Value {
        if span[key].is_null() {
            item[key].clone()
        } else {
            span[key].clone()
        }
    };
    let list: Vec<Value> = match item["textSpans"].as_array() {
        Some(l) if !l.is_empty() => l.clone(),
        _ => vec![serde_json::json!({ "text": item["text"] })],
    };
    list.iter()
        .map(|s| Span {
            text: s["text"].as_str().unwrap_or_default().to_owned(),
            font: Font {
                family: "Inter".to_owned(),
                size: f(&or(s, "fontSize")),
                weight: weight(&or(s, "fontWeight")),
                italic: or(s, "fontStyle").as_str() == Some("italic"),
            },
            letter_spacing: f(&or(s, "letterSpacing")),
            color: if or(s, "color").is_null() {
                [255, 255, 255]
            } else {
                hex(&or(s, "color"))
            },
            underline: or(s, "underline").as_bool().unwrap_or(false),
            own_size: !s["fontSize"].is_null(),
        })
        .collect()
}

#[test]
fn layouts_equal_0_1_11() {
    let fx: Value = serde_json::from_str(include_str!("fixtures/text-layout-0.1.11.json"))
        .expect("fixture JSON");
    let (mut lines, mut runs, mut span_cases, mut italic_lines) = (0, 0, 0, 0);
    for case in fx.as_array().expect("cases") {
        let item = &case["item"];
        let spans = spans(item);
        let style = TextStyle {
            text: item["text"].as_str().unwrap().to_owned(),
            font_size: f(&item["fontSize"]),
            font_family: "Inter".into(),
            font_weight: weight(&item["fontWeight"]),
            color: [255, 255, 255],
            letter_spacing: f(&item["letterSpacing"]),
            line_height: f(&item["lineHeight"]),
            align: match item["textAlign"].as_str().unwrap() {
                "left" => HAlign::Left,
                "right" => HAlign::Right,
                _ => HAlign::Center,
            },
            vertical: match item["verticalAlign"].as_str().unwrap() {
                "top" => VAlign::Top,
                "bottom" => VAlign::Bottom,
                _ => VAlign::Middle,
            },
            padding: f(&item["textPadding"]).max(0.0),
            background: item["backgroundColor"].as_str().map(|_| [0x10, 0x20, 0x30]),
            background_radius: f(&item["backgroundRadius"]).max(0.0),
            underline: false,
            stroke: None,
            shadow: None,
            spans,
            inline: item["spanLayout"].as_str() == Some("inline"),
            preset: false,
            motion: None,
        };
        if !item["textSpans"].is_null() {
            span_cases += 1;
        }
        let got = layout(&style, f(&case["boxWidth"]), f(&case["boxHeight"]), &Stub);
        let want = case["lines"].as_array().unwrap();
        let what = format!("{item} in {}x{}", case["boxWidth"], case["boxHeight"]);
        assert_eq!(got.lines.len(), want.len(), "{what}: lines");
        for (g, w) in got.lines.iter().zip(want) {
            assert_eq!(g.text, w["text"].as_str().unwrap(), "{what}");
            for (a, b, name) in [
                (g.width, f(&w["width"]), "width"),
                (g.top, f(&w["top"]), "top"),
                (g.baseline, f(&w["baselineY"]), "baseline"),
                (g.start_x, f(&w["startX"]), "start"),
                (g.line_height, f(&w["lineHeightPx"]), "line height"),
            ] {
                assert_eq!(a.to_bits(), b.to_bits(), "{what}: {name} {a} against {b}");
            }
            if !w["fontSize"].is_null() {
                assert_eq!(g.font.size, f(&w["fontSize"]), "{what}: font size");
                assert_eq!(g.letter_spacing, f(&w["letterSpacing"]), "{what}: spacing");
                assert_eq!(g.color, hex(&w["color"]), "{what}: colour");
                assert_eq!(
                    g.underline,
                    w["underline"].as_bool().unwrap(),
                    "{what}: underline"
                );
                let mut css = w["cssFont"].as_str().unwrap().split(' ');
                let (style_in_font, weight_in_font) = (css.next().unwrap(), css.next().unwrap());
                assert_eq!(g.font.weight.to_string(), weight_in_font, "{what}: weight");
                assert_eq!(g.font.italic, style_in_font == "italic", "{what}: style");
                italic_lines += usize::from(g.font.italic);
            }
            match w["runs"].as_array() {
                None => assert!(g.runs.is_empty(), "{what}: runs where 0.1.11 has none"),
                Some(want_runs) => {
                    assert_eq!(g.runs.len(), want_runs.len(), "{what}: runs");
                    for (gr, wr) in g.runs.iter().zip(want_runs) {
                        assert_eq!(gr.text, wr["text"].as_str().unwrap(), "{what}: run text");
                        assert_eq!(gr.color, hex(&wr["color"]), "{what}: run colour");
                        assert_eq!(gr.underline, wr["underline"].as_bool().unwrap(), "{what}");
                        assert_eq!(
                            gr.offset_x.to_bits(),
                            f(&wr["offsetX"]).to_bits(),
                            "{what}: run offset"
                        );
                        assert_eq!(
                            gr.width.to_bits(),
                            f(&wr["width"]).to_bits(),
                            "{what}: run width"
                        );
                        runs += 1;
                    }
                }
            }
            lines += 1;
        }
        assert_eq!(
            got.total_height.to_bits(),
            f(&case["totalHeight"]).to_bits(),
            "{what}: height"
        );
        match (&got.background, case["background"].as_object()) {
            (None, None) => {}
            (Some(g), Some(w)) => {
                for (a, key) in [
                    (g.x, "x"),
                    (g.y, "y"),
                    (g.width, "width"),
                    (g.height, "height"),
                    (g.radius, "radius"),
                ] {
                    assert_eq!(
                        a.to_bits(),
                        w[key].as_f64().unwrap().to_bits(),
                        "{what}: background {key}"
                    );
                }
            }
            (g, w) => panic!("{what}: background {g:?} against {w:?}"),
        }
    }
    assert!(lines > 1000, "{lines} lines checked");
    assert!(
        span_cases >= 140 && runs > 50 && italic_lines > 20,
        "{span_cases} span cases, {runs} runs, {italic_lines} italic lines checked"
    );
}
