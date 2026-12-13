use crate::text::{Font, HAlign, Span, TextShadow, TextStyle, VAlign};

mod interchange;

pub use interchange::{
    SubtitleFormat, SubtitleParseError, SubtitleParseErrorKind, decode_subtitle_bytes,
    parse_subtitles, parse_subtitles_bytes, write_subtitles,
};

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleCue {
    pub id: Option<String>,
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleSegment {
    pub cues: Vec<SubtitleCue>,
    pub source: Option<crate::project::MetadataValue>,
    pub source_label: Option<String>,
    pub font_family: String,
    pub font_size: f64,
    pub font_weight: u16,
    pub italic: bool,
    pub underline: bool,
    pub color: [u8; 3],
    /// RGBA; an alpha below 255 draws the box translucent.
    pub background: Option<[u8; 4]>,
    pub background_radius: f64,
    pub align: HAlign,
    pub vertical: VAlign,
    pub line_height: f64,
    pub letter_spacing: f64,
    pub padding: f64,
    pub stroke: Option<(f64, [u8; 3])>,
    pub shadow: Option<TextShadow>,
}

pub fn find_active_cue(cues: &[SubtitleCue], seconds: f64) -> Option<&SubtitleCue> {
    if cues.is_empty() || !seconds.is_finite() {
        return None;
    }
    // Scan backward so overlapping multi-speaker cues (where a longer cue encloses a shorter one)
    // always return the latest-starting active cue, even if the slice is unsorted.
    if cues
        .windows(2)
        .all(|w| w[0].start_seconds <= w[1].start_seconds)
    {
        let upper = cues.partition_point(|c| c.start_seconds <= seconds);
        return cues[..upper]
            .iter()
            .rev()
            .find(|c| seconds >= c.start_seconds && seconds < c.end_seconds);
    }
    cues.iter()
        .rev()
        .find(|c| seconds >= c.start_seconds && seconds < c.end_seconds)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct CueFormat {
    italic: bool,
    bold: bool,
    underline: bool,
    color: Option<[u8; 3]>,
}

fn parse_css_named_color(raw: &str) -> Option<[u8; 3]> {
    let s = raw.trim().trim_matches(|c| c == '"' || c == '\'');
    match s.to_ascii_lowercase().as_str() {
        "white" => Some([255, 255, 255]),
        "black" => Some([0, 0, 0]),
        "red" => Some([255, 0, 0]),
        "green" => Some([0, 128, 0]),
        "blue" => Some([0, 0, 255]),
        "yellow" => Some([255, 255, 0]),
        "cyan" | "aqua" => Some([0, 255, 255]),
        "magenta" | "fuchsia" => Some([255, 0, 255]),
        _ => None,
    }
}

fn parse_css_hex(raw: &str) -> Option<[u8; 3]> {
    let s = raw.trim().trim_matches(|c| c == '"' || c == '\'');
    let hex = s.strip_prefix('#').unwrap_or(s);
    if hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        if hex.len() == 6
            && let (Ok(r), Ok(g), Ok(b)) = (
                u8::from_str_radix(&hex[0..2], 16),
                u8::from_str_radix(&hex[2..4], 16),
                u8::from_str_radix(&hex[4..6], 16),
            )
        {
            return Some([r, g, b]);
        }
        if hex.len() == 3
            && let (Ok(r), Ok(g), Ok(b)) = (
                u8::from_str_radix(&hex[0..1], 16),
                u8::from_str_radix(&hex[1..2], 16),
                u8::from_str_radix(&hex[2..3], 16),
            )
        {
            return Some([r * 17, g * 17, b * 17]);
        }
    }
    parse_css_named_color(s)
}

fn ass_alignment(n: char) -> Option<(HAlign, VAlign)> {
    Some(match n {
        '1' => (HAlign::Left, VAlign::Bottom),
        '2' => (HAlign::Center, VAlign::Bottom),
        '3' => (HAlign::Right, VAlign::Bottom),
        '4' => (HAlign::Left, VAlign::Middle),
        '5' => (HAlign::Center, VAlign::Middle),
        '6' => (HAlign::Right, VAlign::Middle),
        '7' => (HAlign::Left, VAlign::Top),
        '8' => (HAlign::Center, VAlign::Top),
        '9' => (HAlign::Right, VAlign::Top),
        _ => return None,
    })
}

pub fn resolve_subtitle_text(
    segment: &SubtitleSegment,
    frame: i64,
    item_from: i64,
    fps: f64,
) -> Option<TextStyle> {
    let fps = if fps.is_finite() && fps > 0.0 {
        let r = crate::time::to_rate(fps);
        (r.num as f64 / r.den as f64).max(1e-6)
    } else {
        30.0
    };
    let seconds = (frame - item_from) as f64 / fps;
    let cue = find_active_cue(&segment.cues, seconds)?;
    let (runs, plain, alignment) = parse_cue_runs(&cue.text);
    if plain.trim().is_empty() {
        return None;
    }
    let (align, vertical) = alignment.unwrap_or((segment.align, segment.vertical));
    let spans: Vec<Span> = runs
        .into_iter()
        .map(|(text, fmt)| Span {
            text,
            font: Font {
                family: segment.font_family.clone(),
                size: segment.font_size,
                weight: if fmt.bold { 700 } else { segment.font_weight },
                italic: fmt.italic || segment.italic,
            },
            letter_spacing: segment.letter_spacing,
            color: fmt.color.unwrap_or(segment.color),
            underline: fmt.underline || segment.underline,
            own_size: false,
        })
        .collect();
    let inline = spans.len() > 1;
    Some(TextStyle {
        text: plain.trim().to_owned(),
        font_size: segment.font_size,
        font_family: segment.font_family.to_owned(),
        font_weight: segment.font_weight,
        color: segment.color,
        letter_spacing: segment.letter_spacing,
        line_height: segment.line_height,
        align,
        vertical,
        padding: segment.padding,
        background: segment.background,
        background_radius: segment.background_radius,
        underline: segment.underline,
        stroke: segment.stroke,
        shadow: segment.shadow,
        spans,
        inline,
        preset: false,
        preset_id: None,
        motion: None,
        animators: Vec::new(),
        path: None,
        text_role: None,
        caption_source: None,
    })
}

type ParsedCueRuns = (Vec<(String, CueFormat)>, String, Option<(HAlign, VAlign)>);

fn is_vtt_timestamp_tag(inner: &str) -> bool {
    let mut parts = inner.split(':');
    let Some(first) = parts.next() else {
        return false;
    };
    let Some(second) = parts.next() else {
        return false;
    };
    let third = parts.next();
    if parts.next().is_some() {
        return false;
    }
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let secs_ms = |s: &str| {
        let Some((sec, frac)) = s.split_once('.') else {
            return false;
        };
        all_digits(sec) && sec.len() == 2 && all_digits(frac) && (1..=3).contains(&frac.len())
    };
    match third {
        Some(sec) => all_digits(first) && all_digits(second) && second.len() == 2 && secs_ms(sec),
        None => all_digits(first) && first.len() == 2 && secs_ms(second),
    }
}

fn parse_cue_runs(raw: &str) -> ParsedCueRuns {
    let bytes = raw.as_bytes();
    let mut stack: Vec<(String, CueFormat)> = vec![(String::new(), CueFormat::default())];
    let mut runs: Vec<(String, CueFormat)> = Vec::new();
    let mut plain = String::new();
    let mut alignment = None;
    let mut i = 0usize;
    let mut text_start = 0usize;

    let flush = |from: usize,
                 to: usize,
                 fmt: CueFormat,
                 runs: &mut Vec<(String, CueFormat)>,
                 plain: &mut String| {
        if to <= from {
            return;
        }
        let slice = &raw[from..to];
        if let Some(last) = runs.last_mut().filter(|(_, f)| *f == fmt) {
            last.0.push_str(slice);
        } else {
            runs.push((slice.to_owned(), fmt));
        }
        plain.push_str(slice);
    };

    while i < bytes.len() {
        if bytes[i] == b'{' && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
            if let Some(rel_end) = raw[i..].find('}') {
                let end = i + rel_end + 1;
                let tag = &raw[i..end];
                flush(
                    text_start,
                    i,
                    stack.last().map(|(_, f)| *f).unwrap_or_default(),
                    &mut runs,
                    &mut plain,
                );
                if tag.is_ascii()
                    && tag.len() == 6
                    && tag[0..4].eq_ignore_ascii_case("{\\an")
                    && let Some(ch) = tag.chars().nth(4)
                    && let Some(al) = ass_alignment(ch)
                {
                    alignment = Some(al);
                }
                i = end;
                text_start = end;
                continue;
            }
        } else if bytes[i] == b'<'
            && let Some(rel_end) = raw[i..].find('>')
        {
            let end = i + rel_end + 1;
            let inner = raw[i + 1..end - 1].trim();
            if is_vtt_timestamp_tag(inner) {
                flush(
                    text_start,
                    i,
                    stack.last().map(|(_, f)| *f).unwrap_or_default(),
                    &mut runs,
                    &mut plain,
                );
                i = end;
                text_start = end;
                continue;
            }
            let (is_close, raw_name, rest) = if let Some(after) = inner.strip_prefix('/') {
                let name = after.split_whitespace().next().unwrap_or("");
                (true, name, "")
            } else {
                let mut parts = inner.splitn(2, char::is_whitespace);
                let name = parts.next().unwrap_or("");
                let rest = parts.next().unwrap_or("");
                (false, name, rest)
            };
            // WebVTT tags allow `.class` suffixes (e.g. `<c.yellow>`, `<v.loud Speaker>`).
            let (base_name, class_suffix) = match raw_name.split_once('.') {
                Some((base, classes)) => (base, Some(classes)),
                None => (raw_name, None),
            };
            let lower_name = base_name.to_ascii_lowercase();
            let known = matches!(
                lower_name.as_str(),
                "i" | "b" | "u" | "font" | "c" | "v" | "ruby" | "rt" | "lang"
            );
            if known {
                flush(
                    text_start,
                    i,
                    stack.last().map(|(_, f)| *f).unwrap_or_default(),
                    &mut runs,
                    &mut plain,
                );
                if is_close {
                    if let Some(pos) = stack[1..].iter().rposition(|(tag, _)| tag == &lower_name) {
                        stack.truncate(pos + 1);
                    }
                } else {
                    let mut next = stack.last().map(|(_, f)| *f).unwrap_or_default();
                    match lower_name.as_str() {
                        "i" => next.italic = true,
                        "b" => next.bold = true,
                        "u" => next.underline = true,
                        "c" => {
                            if let Some(classes) = class_suffix {
                                for cls in classes.split('.') {
                                    if let Some(rgb) = parse_css_named_color(cls) {
                                        next.color = Some(rgb);
                                    }
                                }
                            }
                        }
                        "font" => {
                            let lower = rest.to_ascii_lowercase();
                            if let Some(pos) = lower.find("color=") {
                                let val_part = rest[pos + 6..].trim_start();
                                let val = if let Some(q) =
                                    val_part.strip_prefix('"').and_then(|s| s.split('"').next())
                                {
                                    q
                                } else if let Some(q) = val_part
                                    .strip_prefix('\'')
                                    .and_then(|s| s.split('\'').next())
                                {
                                    q
                                } else {
                                    val_part.split_whitespace().next().unwrap_or("")
                                };
                                if let Some(rgb) = parse_css_hex(val) {
                                    next.color = Some(rgb);
                                }
                            }
                        }
                        _ => {}
                    }
                    stack.push((lower_name, next));
                }
                i = end;
                text_start = end;
                continue;
            }
        }
        i += 1;
    }
    flush(
        text_start,
        bytes.len(),
        stack.last().map(|(_, f)| *f).unwrap_or_default(),
        &mut runs,
        &mut plain,
    );
    (runs, plain, alignment)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inline_markup_and_ass_alignment() {
        let seg = SubtitleSegment {
            cues: vec![SubtitleCue {
                id: None,
                start_seconds: 1.0,
                end_seconds: 3.0,
                text: r##"{\an8}Hello <b>bold</b> and <font color="#ff00aa"><i>pink</i></font>"##
                    .into(),
            }],
            source: None,
            source_label: None,
            font_family: "Inter".to_owned(),
            font_size: 48.0,
            font_weight: 400,
            italic: false,
            underline: false,
            color: [255, 255, 255],
            background: None,
            background_radius: 0.0,
            align: HAlign::Center,
            vertical: VAlign::Bottom,
            line_height: 1.2,
            letter_spacing: 0.0,
            padding: 12.0,
            stroke: None,
            shadow: None,
        };
        assert!(resolve_subtitle_text(&seg, 0, 0, 30.0).is_none());
        let style = resolve_subtitle_text(&seg, 45, 0, 30.0).expect("active at 1.5 s");
        assert_eq!(style.text, "Hello bold and pink");
        assert!(style.inline);
        assert_eq!(style.align, HAlign::Center);
        assert_eq!(style.vertical, VAlign::Top);
        assert_eq!(style.spans.len(), 4);
        assert_eq!(style.spans[1].font.weight, 700);
        assert!(style.spans[3].font.italic);
        assert_eq!(style.spans[3].color, [255, 0, 170]);
    }

    #[test]
    fn resolve_subtitle_text_normalizes_ntsc_fps_via_to_rate() {
        // At 29.97 (30000/1001), frame 3000 is exactly 100.1s (whereas 3000 / 29.97 = 100.1001001s).
        let seg = SubtitleSegment {
            cues: vec![SubtitleCue {
                id: None,
                start_seconds: 100.10005,
                end_seconds: 102.0,
                text: "Later".into(),
            }],
            source: None,
            source_label: None,
            font_family: "Inter".to_owned(),
            font_size: 40.0,
            font_weight: 400,
            italic: false,
            underline: false,
            color: [255, 255, 255],
            background: None,
            background_radius: 0.0,
            align: HAlign::Center,
            vertical: VAlign::Bottom,
            line_height: 1.2,
            letter_spacing: 0.0,
            padding: 8.0,
            stroke: None,
            shadow: None,
        };
        assert!(
            resolve_subtitle_text(&seg, 3000, 0, 29.97).is_none(),
            "exact 30000/1001 time at frame 3000 is 100.1s (< 100.10005s)"
        );
        assert!(resolve_subtitle_text(&seg, 3001, 0, 29.97).is_some());
    }

    #[test]
    fn find_active_cue_handles_overlapping_multi_speaker_cues() {
        let cues = vec![
            SubtitleCue {
                id: None,
                start_seconds: 0.0,
                end_seconds: 10.0,
                text: "Speaker A long".into(),
            },
            SubtitleCue {
                id: None,
                start_seconds: 2.0,
                end_seconds: 4.0,
                text: "Speaker B interjection".into(),
            },
            SubtitleCue {
                id: None,
                start_seconds: 12.0,
                end_seconds: 15.0,
                text: "Speaker C later".into(),
            },
        ];
        assert_eq!(find_active_cue(&cues, 1.0).unwrap().text, "Speaker A long");
        assert_eq!(
            find_active_cue(&cues, 3.0).unwrap().text,
            "Speaker B interjection"
        );
        // After Speaker B ends at 4.0s, Speaker A [0.0, 10.0) is still active at 6.0s!
        assert_eq!(find_active_cue(&cues, 6.0).unwrap().text, "Speaker A long");
        assert!(find_active_cue(&cues, 10.5).is_none());
        assert_eq!(
            find_active_cue(&cues, 13.0).unwrap().text,
            "Speaker C later"
        );
    }

    #[test]
    fn parses_vtt_class_voice_and_timestamp_markup_cleanly() {
        let seg = SubtitleSegment {
            cues: vec![SubtitleCue {
                id: None,
                start_seconds: 0.0,
                end_seconds: 5.0,
                text: "<v.loud Alice>Hi <c.yellow>there</c> <00:00:01.250><b>world</b></v>".into(),
            }],
            source: None,
            source_label: None,
            font_family: "Inter".to_owned(),
            font_size: 40.0,
            font_weight: 400,
            italic: false,
            underline: false,
            color: [255, 255, 255],
            background: None,
            background_radius: 0.0,
            align: HAlign::Center,
            vertical: VAlign::Bottom,
            line_height: 1.2,
            letter_spacing: 0.0,
            padding: 8.0,
            stroke: None,
            shadow: None,
        };
        let style = resolve_subtitle_text(&seg, 30, 0, 30.0).expect("active");
        assert_eq!(style.text, "Hi there world");
        assert!(
            style
                .spans
                .iter()
                .any(|s| s.text == "there" && s.color == [255, 255, 0])
        );
        assert!(
            style
                .spans
                .iter()
                .any(|s| s.text == "world" && s.font.weight == 700)
        );

        let utf8_seg = SubtitleSegment {
            cues: vec![SubtitleCue {
                id: None,
                start_seconds: 0.0,
                end_seconds: 5.0,
                text: r#"{\€}<c.schön.add>Hallo</c> <font color="éa">Welt</font>"#.into(),
            }],
            ..seg
        };
        let utf8_style = resolve_subtitle_text(&utf8_seg, 30, 0, 30.0).expect("utf8 active");
        assert_eq!(utf8_style.text, "Hallo Welt");
        assert!(
            utf8_style.spans.iter().all(|s| s.color == [255, 255, 255]),
            "non-color class names must keep default color"
        );
    }
}
