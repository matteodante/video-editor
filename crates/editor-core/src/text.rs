pub const FAMILIES: [&str; 120] = [
    "Roboto",
    "Open Sans",
    "Google Sans",
    "Noto Sans JP",
    "Inter",
    "Montserrat",
    "Poppins",
    "Lato",
    "Roboto Condensed",
    "Roboto Mono",
    "Arimo",
    "Oswald",
    "Noto Sans",
    "Raleway",
    "Nunito",
    "Nunito Sans",
    "Playfair Display",
    "Rubik",
    "Ubuntu",
    "Roboto Slab",
    "DM Sans",
    "Merriweather",
    "Noto Sans KR",
    "Work Sans",
    "PT Sans",
    "Kanit",
    "Lora",
    "Mulish",
    "Fjalla One",
    "Manrope",
    "Archivo",
    "Quicksand",
    "Outfit",
    "Figtree",
    "Fira Sans",
    "Inconsolata",
    "Barlow",
    "Bebas Neue",
    "Noto Sans TC",
    "Archivo Black",
    "Source Sans 3",
    "Hind Siliguri",
    "IBM Plex Sans",
    "Prompt",
    "Bungee",
    "Titillium Web",
    "Karla",
    "Heebo",
    "Saira",
    "Noto Serif",
    "PT Serif",
    "Jost",
    "Plus Jakarta Sans",
    "Bricolage Grotesque",
    "Noto Color Emoji",
    "Share Tech",
    "Smooch Sans",
    "Source Code Pro",
    "Libre Baskerville",
    "Dancing Script",
    "Lobster Two",
    "EB Garamond",
    "Josefin Sans",
    "Cairo",
    "Libre Franklin",
    "Gravitas One",
    "Noto Serif JP",
    "Public Sans",
    "Anton",
    "Mukta",
    "Schibsted Grotesk",
    "Dosis",
    "Barlow Condensed",
    "Bitter",
    "Roboto Flex",
    "Cabin",
    "Noto Sans SC",
    "Ramabhadra",
    "Noto Sans Telugu",
    "Nanum Gothic",
    "Space Grotesk",
    "Changa One",
    "Anek Telugu",
    "Assistant",
    "Oxygen",
    "Pacifico",
    "Alfa Slab One",
    "Lexend",
    "Hind",
    "M PLUS Rounded 1c",
    "Red Hat Display",
    "Exo 2",
    "Slabo 27px",
    "Lobster",
    "Cormorant Garamond",
    "Sora",
    "Crimson Text",
    "Inter Tight",
    "Overpass",
    "Caveat",
    "Urbanist",
    "Comfortaa",
    "Tajawal",
    "Arvo",
    "PT Sans Narrow",
    "Rajdhani",
    "DM Serif Display",
    "Abel",
    "Teko",
    "Source Serif 4",
    "Noto Sans Arabic",
    "Almarai",
    "Merriweather Sans",
    "Lexend Deca",
    "Satisfy",
    "Orbitron",
    "Barlow Semi Condensed",
    "Domine",
    "Shadows Into Light",
    "M PLUS 1p",
];

pub const BUNDLED_FAMILIES: [&str; 20] = [
    "Inter",
    "Roboto",
    "Montserrat",
    "Oswald",
    "Playfair Display",
    "Poppins",
    "Open Sans",
    "Lato",
    "Raleway",
    "Nunito",
    "Merriweather",
    "DM Sans",
    "Work Sans",
    "Fira Sans",
    "Space Grotesk",
    "Bebas Neue",
    "Anton",
    "Source Code Pro",
    "Roboto Mono",
    "Dancing Script",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub family: String,
    pub size: f64,
    pub weight: u16,
    pub italic: bool,
}

pub trait Measurer {
    fn measure(&self, font: &Font, text: &str, letter_spacing: f64) -> f64;
    fn metrics(&self, font: &Font) -> (f64, f64);
}

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub text: String,
    pub font: Font,
    pub letter_spacing: f64,
    pub color: [u8; 3],
    pub underline: bool,
    pub own_size: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: String,
    pub font: Font,
    pub letter_spacing: f64,
    pub color: [u8; 3],
    pub underline: bool,
    pub offset_x: f64,
    pub width: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VAlign {
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub text: String,
    pub font_size: f64,
    pub font_family: String,
    pub font_weight: u16,
    pub color: [u8; 3],
    pub letter_spacing: f64,
    pub line_height: f64,
    pub align: HAlign,
    pub vertical: VAlign,
    pub padding: f64,
    /// RGBA; an alpha below 255 draws the box translucent.
    pub background: Option<[u8; 4]>,
    pub background_radius: f64,
    pub underline: bool,
    pub stroke: Option<(f64, [u8; 3])>,
    pub shadow: Option<TextShadow>,
    pub spans: Vec<Span>,
    pub inline: bool,
    pub preset: bool,
    pub motion: Option<crate::text_motion::TextMotionSpec>,
    /// Stacked over the preset motion, top to bottom.
    pub animators: Vec<crate::text_animator::TextAnimator>,
    pub path: Option<crate::text_animator::TextPath>,
}

impl TextStyle {
    pub fn scaled(&self, scale_x: f64, scale_y: f64) -> Self {
        if scale_x == 1.0 && scale_y == 1.0 {
            return self.clone();
        }
        let uniform = scale_x.min(scale_y);
        let mut out = self.clone();
        out.font_size *= uniform;
        out.letter_spacing *= uniform;
        out.background_radius *= uniform;
        out.padding *= uniform;
        for span in &mut out.spans {
            span.font.size *= uniform;
            span.letter_spacing *= uniform;
        }
        if let Some(shadow) = &mut out.shadow {
            shadow.offset_x *= scale_x;
            shadow.offset_y *= scale_y;
            shadow.blur *= uniform;
        }
        if let Some((width, _)) = &mut out.stroke {
            *width *= uniform;
        }
        for animator in &mut out.animators {
            let p = &mut animator.properties;
            if let Some(position) = &mut p.position {
                position[0] *= scale_x;
                position[1] *= scale_y;
            }
            if let Some(tracking) = &mut p.tracking {
                *tracking *= uniform;
            }
            if let Some(blur) = &mut p.blur {
                *blur *= uniform;
            }
        }
        if let Some(path) = &mut out.path {
            path.first_margin *= uniform;
            path.last_margin *= uniform;
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextShadow {
    pub offset_x: f64,
    pub offset_y: f64,
    pub blur: f64,
    pub color: [u8; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub width: f64,
    pub top: f64,
    pub baseline: f64,
    pub start_x: f64,
    pub line_height: f64,
    pub font: Font,
    pub letter_spacing: f64,
    pub color: [u8; 3],
    pub underline: bool,
    pub runs: Vec<Run>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Background {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub radius: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextLayout {
    pub lines: Vec<Line>,
    pub total_height: f64,
    pub background: Option<Background>,
}

fn break_word(
    word: &str,
    font: &Font,
    letter_spacing: f64,
    max_width: f64,
    m: &dyn Measurer,
) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    for ch in word.chars() {
        let mut test = current.clone();
        test.push(ch);
        if m.measure(font, &test, letter_spacing) > max_width && !current.is_empty() {
            segments.push(std::mem::take(&mut current));
            current.push(ch);
        } else {
            current = test;
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }
    segments
}

pub fn wrap(
    text: &str,
    font: &Font,
    letter_spacing: f64,
    max_width: f64,
    m: &dyn Measurer,
) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        if paragraph.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        for word in paragraph.split(' ') {
            let test = if current.is_empty() {
                word.to_owned()
            } else {
                format!("{current} {word}")
            };
            if m.measure(font, &test, letter_spacing) > max_width {
                if !current.is_empty() {
                    lines.push(std::mem::take(&mut current));
                }
                if m.measure(font, word, letter_spacing) > max_width {
                    let mut broken = break_word(word, font, letter_spacing, max_width, m);
                    current = broken.pop().unwrap_or_default();
                    lines.extend(broken);
                } else {
                    current = word.to_owned();
                }
            } else {
                current = test;
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

struct InlineWord {
    text: Vec<char>,
    styles: Vec<usize>,
    leading: Vec<char>,
    leading_styles: Vec<usize>,
}

fn tokenize_inline(spans: &[Span]) -> Vec<Vec<InlineWord>> {
    let mut paragraphs: Vec<Vec<InlineWord>> = vec![Vec::new()];
    let mut current: Option<InlineWord> = None;
    let mut pending: Vec<char> = Vec::new();
    let mut pending_styles: Vec<usize> = Vec::new();
    let start = |pending: &mut Vec<char>, pending_styles: &mut Vec<usize>| InlineWord {
        text: Vec::new(),
        styles: Vec::new(),
        leading: std::mem::take(pending),
        leading_styles: std::mem::take(pending_styles),
    };
    for (index, span) in spans.iter().enumerate() {
        for ch in span.text.chars() {
            match ch {
                '\n' => {
                    if let Some(w) = current.take()
                        && let Some(last) = paragraphs.last_mut()
                    {
                        last.push(w);
                    }
                    if !pending.is_empty() {
                        let w = start(&mut pending, &mut pending_styles);
                        if let Some(last) = paragraphs.last_mut() {
                            last.push(w);
                        }
                    }
                    paragraphs.push(Vec::new());
                }
                ' ' => {
                    if let Some(w) = current.take()
                        && let Some(last) = paragraphs.last_mut()
                    {
                        last.push(w);
                    }
                    pending.push(' ');
                    pending_styles.push(index);
                }
                _ => {
                    let w = current.get_or_insert_with(|| start(&mut pending, &mut pending_styles));
                    w.text.push(ch);
                    w.styles.push(index);
                }
            }
        }
    }
    if let Some(w) = current.take()
        && let Some(last) = paragraphs.last_mut()
    {
        last.push(w);
    }
    if !pending.is_empty() {
        let w = start(&mut pending, &mut pending_styles);
        if let Some(last) = paragraphs.last_mut() {
            last.push(w);
        }
    }
    paragraphs
}

fn same_typography(a: &Span, b: &Span) -> bool {
    a.font == b.font && a.letter_spacing == b.letter_spacing
}

fn measure_styled(text: &[char], styles: &[usize], spans: &[Span], m: &dyn Measurer) -> f64 {
    if text.is_empty() {
        return 0.0;
    }
    let first_span = styles
        .first()
        .and_then(|&s| spans.get(s))
        .unwrap_or(&spans[0]);
    let uniform = styles.iter().all(|&s| {
        spans
            .get(s)
            .is_none_or(|sp| same_typography(sp, first_span))
    });
    if uniform {
        let whole: String = text.iter().collect();
        return m.measure(&first_span.font, &whole, first_span.letter_spacing);
    }
    let mut total = 0.0;
    let mut run_start = 0;
    for i in 1..=text.len() {
        if i != text.len() && styles.get(i) == styles.get(run_start) {
            continue;
        }
        let span = styles
            .get(run_start)
            .and_then(|&s| spans.get(s))
            .unwrap_or(&spans[0]);
        let seg: String = text[run_start..i].iter().collect();
        total += m.measure(&span.font, &seg, span.letter_spacing);
        run_start = i;
    }
    total
}

fn break_inline_word(
    chars: &[char],
    styles: &[usize],
    spans: &[Span],
    max_width: f64,
    m: &dyn Measurer,
) -> Vec<(Vec<char>, Vec<usize>)> {
    let mut segments = Vec::new();
    let mut cur_chars: Vec<char> = Vec::new();
    let mut cur_styles: Vec<usize> = Vec::new();
    for (&ch, &st) in chars.iter().zip(styles.iter()) {
        cur_chars.push(ch);
        cur_styles.push(st);
        if measure_styled(&cur_chars, &cur_styles, spans, m) > max_width && cur_chars.len() > 1 {
            cur_chars.pop();
            cur_styles.pop();
            segments.push((
                std::mem::take(&mut cur_chars),
                std::mem::take(&mut cur_styles),
            ));
            cur_chars.push(ch);
            cur_styles.push(st);
        }
    }
    if !cur_chars.is_empty() {
        segments.push((cur_chars, cur_styles));
    }
    segments
}

fn line_runs(text: &[char], styles: &[usize], spans: &[Span], m: &dyn Measurer) -> (Vec<Run>, f64) {
    if text.is_empty() {
        return (Vec::new(), 0.0);
    }
    let first_span = styles
        .first()
        .and_then(|&s| spans.get(s))
        .unwrap_or(&spans[0]);
    let uniform = styles.iter().all(|&s| {
        spans
            .get(s)
            .is_none_or(|sp| same_typography(sp, first_span))
    });
    let mut runs = Vec::new();
    let mut run_start = 0;
    let mut cursor_x = 0.0;
    for i in 1..=text.len() {
        if i != text.len() && styles.get(i) == styles.get(run_start) {
            continue;
        }
        let span = styles
            .get(run_start)
            .and_then(|&s| spans.get(s))
            .unwrap_or(&spans[0]);
        let run_text: String = text[run_start..i].iter().collect();
        let (offset_x, width) = if uniform {
            let prefix: String = text[..run_start].iter().collect();
            let prefix_width = if run_start == 0 {
                0.0
            } else {
                m.measure(&first_span.font, &prefix, first_span.letter_spacing)
            };
            let through: String = text[..i].iter().collect();
            let through_width = m.measure(&first_span.font, &through, first_span.letter_spacing);
            cursor_x = through_width;
            (prefix_width, through_width - prefix_width)
        } else {
            let w = m.measure(&span.font, &run_text, span.letter_spacing);
            let ox = cursor_x;
            cursor_x += w;
            (ox, w)
        };
        runs.push(Run {
            text: run_text,
            font: span.font.clone(),
            letter_spacing: span.letter_spacing,
            color: span.color,
            underline: span.underline,
            offset_x,
            width,
        });
        run_start = i;
    }
    (runs, cursor_x)
}

fn inline_lines(
    spans: &[Span],
    line_height_factor: f64,
    available_width: f64,
    m: &dyn Measurer,
) -> Vec<Line> {
    let base = &spans[0];
    let mut lines = Vec::new();
    let mut push_line = |text: Vec<char>, styles: Vec<usize>| {
        let (runs, width) = line_runs(&text, &styles, spans, m);
        let tallest = runs
            .iter()
            .map(|r| &r.font)
            .max_by(|a, b| a.size.total_cmp(&b.size))
            .unwrap_or(&base.font);
        let (ascent, descent) = m.metrics(tallest);
        let line_height = tallest.size * line_height_factor;
        let half_leading = (line_height - (ascent + descent)) / 2.0;
        let baseline_offset = half_leading + ascent;
        let text: String = text.into_iter().collect();
        lines.push(Line {
            width,
            text,
            top: 0.0,
            baseline: baseline_offset,
            start_x: 0.0,
            line_height,
            font: base.font.clone(),
            letter_spacing: base.letter_spacing,
            color: base.color,
            underline: false,
            runs,
        });
    };
    for words in tokenize_inline(spans) {
        if words.is_empty() {
            push_line(Vec::new(), Vec::new());
            continue;
        }
        let mut cur_chars: Vec<char> = Vec::new();
        let mut cur_styles: Vec<usize> = Vec::new();
        let mut has_words = false;
        let mut continuation = false;
        for word in &words {
            let include_leading = has_words || !continuation;
            let mut test_chars = cur_chars.clone();
            let mut test_styles = cur_styles.clone();
            if include_leading {
                test_chars.extend(&word.leading);
                test_styles.extend(&word.leading_styles);
            }
            test_chars.extend(&word.text);
            test_styles.extend(&word.styles);
            if measure_styled(&test_chars, &test_styles, spans, m) > available_width {
                if has_words {
                    push_line(
                        std::mem::take(&mut cur_chars),
                        std::mem::take(&mut cur_styles),
                    );
                    continuation = true;
                    has_words = false;
                }
                let mut own_chars = Vec::new();
                let mut own_styles = Vec::new();
                if !continuation {
                    own_chars.extend(&word.leading);
                    own_styles.extend(&word.leading_styles);
                }
                own_chars.extend(&word.text);
                own_styles.extend(&word.styles);
                if measure_styled(&own_chars, &own_styles, spans, m) > available_width {
                    let mut broken =
                        break_inline_word(&own_chars, &own_styles, spans, available_width, m);
                    if let Some((last_c, last_s)) = broken.pop() {
                        for (seg_c, seg_s) in broken {
                            push_line(seg_c, seg_s);
                            continuation = true;
                        }
                        cur_chars = last_c;
                        cur_styles = last_s;
                        has_words = !cur_chars.is_empty();
                    }
                } else {
                    cur_chars = own_chars;
                    cur_styles = own_styles;
                    has_words = true;
                }
            } else {
                cur_chars = test_chars;
                cur_styles = test_styles;
                has_words = true;
            }
        }
        if has_words {
            push_line(cur_chars, cur_styles);
        }
    }
    lines
}

pub fn layout(style: &TextStyle, box_width: f64, box_height: f64, m: &dyn Measurer) -> TextLayout {
    let padding = style.padding;
    let available_width = 1f64.max(box_width - padding * 2.0);
    let available_height = box_height - padding * 2.0;
    let mut lines: Vec<Line> = if style.inline && !style.spans.is_empty() {
        inline_lines(&style.spans, style.line_height, available_width, m)
    } else {
        let mut lines = Vec::new();
        for span in &style.spans {
            let (ascent, descent) = m.metrics(&span.font);
            let line_height = span.font.size * style.line_height;
            let half_leading = (line_height - (ascent + descent)) / 2.0;
            let baseline_offset = half_leading + ascent;
            for text in wrap(
                &span.text,
                &span.font,
                span.letter_spacing,
                available_width,
                m,
            ) {
                lines.push(Line {
                    width: m.measure(&span.font, &text, span.letter_spacing),
                    text,
                    top: 0.0,
                    baseline: baseline_offset,
                    start_x: 0.0,
                    line_height,
                    font: span.font.clone(),
                    letter_spacing: span.letter_spacing,
                    color: span.color,
                    underline: span.underline,
                    runs: Vec::new(),
                });
            }
        }
        lines
    };
    let total_height = lines.iter().fold(0.0, |sum, l| sum + l.line_height);
    let block_top = match style.vertical {
        VAlign::Top => padding,
        VAlign::Bottom => box_height - padding - total_height,
        VAlign::Middle => padding + (available_height - total_height) / 2.0,
    };
    let mut cursor = block_top;
    for line in &mut lines {
        line.top = cursor;
        line.baseline += cursor;
        line.start_x = match style.align {
            HAlign::Left => padding,
            HAlign::Right => box_width - padding - line.width,
            HAlign::Center => (box_width - line.width) / 2.0,
        };
        cursor += line.line_height;
    }
    let background = style.background.filter(|_| !lines.is_empty()).map(|_| {
        let max_width = lines
            .iter()
            .map(|l| l.width)
            .fold(f64::NEG_INFINITY, f64::max);
        let centre = match style.align {
            HAlign::Left => padding + max_width / 2.0,
            HAlign::Right => box_width - padding - max_width / 2.0,
            HAlign::Center => box_width / 2.0,
        };
        let width = box_width.min(max_width + padding * 2.0);
        let height = total_height + padding * 2.0;
        Background {
            x: centre - width / 2.0,
            y: block_top - padding,
            width,
            height,
            radius: 0f64.max(style.background_radius.min(width / 2.0).min(height / 2.0)),
        }
    });
    TextLayout {
        lines,
        total_height,
        background,
    }
}

pub fn fitted_height(style: &TextStyle, box_width: f64, box_height: f64, m: &dyn Measurer) -> f64 {
    let stroke = style.stroke.map_or(0.0, |(width, _)| width * 2.0);
    let shadow = style
        .shadow
        .map_or(0.0, |s| (s.offset_y.abs() + s.blur) * 2.0);
    let required =
        layout(style, box_width, 0.0, m).total_height + style.padding * 2.0 + stroke + shadow;
    if required <= box_height + 0.5 {
        box_height
    } else {
        required
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MonoMeasurer;

    impl Measurer for MonoMeasurer {
        fn measure(&self, font: &Font, text: &str, letter_spacing: f64) -> f64 {
            let weight_mul = if font.weight >= 700 { 1.2 } else { 1.0 };
            text.chars().count() as f64 * (font.size * 0.5 * weight_mul + letter_spacing)
        }

        fn metrics(&self, font: &Font) -> (f64, f64) {
            (font.size * 0.8, font.size * 0.2)
        }
    }

    #[test]
    fn text4_wrap_and_inline_break_overflowing_first_word_and_cjk() {
        let font = Font {
            family: "Inter".into(),
            size: 20.0,
            weight: 400,
            italic: false,
        };
        // Each char is 10px wide; max_width = 50px -> at most 5 chars per line
        let wrapped = wrap("Supercalifragilistic", &font, 0.0, 50.0, &MonoMeasurer);
        assert!(
            wrapped.len() > 1,
            "single overflowing word must wrap, got {wrapped:?}"
        );
        for line in &wrapped {
            assert!(
                MonoMeasurer.measure(&font, line, 0.0) <= 50.0,
                "wrapped line `{line}` exceeded 50px"
            );
        }

        let cjk = "日本語のテキスト折り返し";
        let wrapped_cjk = wrap(cjk, &font, 0.0, 50.0, &MonoMeasurer);
        assert!(
            wrapped_cjk.len() >= 3,
            "space-free CJK must wrap across lines, got {wrapped_cjk:?}"
        );

        let style = TextStyle {
            text: cjk.into(),
            font_size: 20.0,
            font_family: "Inter".into(),
            font_weight: 400,
            color: [255, 255, 255],
            letter_spacing: 0.0,
            line_height: 1.2,
            align: HAlign::Left,
            vertical: VAlign::Top,
            padding: 0.0,
            background: None,
            background_radius: 0.0,
            underline: false,
            stroke: None,
            shadow: None,
            spans: vec![
                Span {
                    text: "日本語の".into(),
                    font: font.clone(),
                    letter_spacing: 0.0,
                    color: [255, 255, 255],
                    underline: false,
                    own_size: false,
                },
                Span {
                    text: "テキスト折り返し".into(),
                    font: Font {
                        weight: 700,
                        italic: true,
                        ..font.clone()
                    },
                    letter_spacing: 0.0,
                    color: [255, 200, 0],
                    underline: false,
                    own_size: false,
                },
            ],
            inline: true,
            preset: false,
            motion: None,
            animators: Vec::new(),
            path: None,
        };
        let laid = layout(&style, 50.0, 200.0, &MonoMeasurer);
        assert!(
            laid.lines.len() >= 3,
            "inline space-free CJK must wrap across lines, got {} lines",
            laid.lines.len()
        );
        for l in &laid.lines {
            assert!(
                l.width <= 50.0 + 1e-6,
                "inline line `{}` width {} exceeded 50px",
                l.text,
                l.width
            );
        }
    }

    #[test]
    fn text4_inline_runs_measure_with_own_span_font_and_spacing() {
        let base_font = Font {
            family: "Inter".into(),
            size: 20.0,
            weight: 400,
            italic: false,
        };
        let big_font = Font {
            family: "Inter".into(),
            size: 40.0,
            weight: 700,
            italic: true,
        };
        let style = TextStyle {
            text: "hi BIG".into(),
            font_size: 20.0,
            font_family: "Inter".into(),
            font_weight: 400,
            color: [255, 255, 255],
            letter_spacing: 0.0,
            line_height: 1.2,
            align: HAlign::Left,
            vertical: VAlign::Top,
            padding: 0.0,
            background: None,
            background_radius: 0.0,
            underline: false,
            stroke: None,
            shadow: None,
            spans: vec![
                Span {
                    text: "hi ".into(),
                    font: base_font.clone(),
                    letter_spacing: 0.0,
                    color: [255, 255, 255],
                    underline: false,
                    own_size: false,
                },
                Span {
                    text: "BIG".into(),
                    font: big_font.clone(),
                    letter_spacing: 4.0,
                    color: [255, 0, 0],
                    underline: false,
                    own_size: true,
                },
            ],
            inline: true,
            preset: false,
            motion: None,
            animators: Vec::new(),
            path: None,
        };
        let laid = layout(&style, 500.0, 200.0, &MonoMeasurer);
        assert_eq!(laid.lines.len(), 1);
        let runs = &laid.lines[0].runs;
        assert_eq!(runs.len(), 2);
        let want_big_w = MonoMeasurer.measure(&big_font, "BIG", 4.0);
        assert_eq!(runs[1].font, big_font);
        assert_eq!(runs[1].letter_spacing, 4.0);
        assert!(
            (runs[1].width - want_big_w).abs() < 1e-6,
            "run 1 width should be measured in its own span font ({want_big_w}), got {}",
            runs[1].width
        );
    }
}
