//! A text item laid out as 0.1.11 lays it out (`studio/src/shared/typography/text-block-layout.ts`, `layoutTextBlock`;
//! `text-style.ts`; `composition-runtime/utils/text-layout.ts`, `expandTextTransformToFitContent`), operation for
//! operation, held to its answers by `tests/text_layout_oracle.rs` with a stub measurer. Widths and metrics come from a
//! [`Measurer`]: the font's (`editor-text`, equal to Chrome's `measureText`) when drawing. Greedy wrapping on single
//! spaces at the box width less its padding, a later word wider than that broken by code point (the first word of a
//! paragraph is not), lines `fontSize × lineHeight` apart, the baseline half the leading plus the ascent below each line's
//! top, the block aligned top, middle or bottom and each line left, right or centred (on the whole box, padding ignored).

/// The families of 0.1.11's text catalogue (`studio/src/shared/typography/font-catalog.ts`, each bundled from its
/// Fontsource package), in its order. A family outside it 0.1.11 draws in the system's sans-serif; v2 refuses it. The
/// gate holds this list to the catalogue (`v2/gates/c1-layer`, `text-widths-families-mac.json`).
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

/// Core bundled `@fontsource` families shipped directly with the desktop app (20 essential
/// display, sans, serif, mono, and script faces). OS system fonts are indexed alongside these.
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

/// A face of the text's family at a size: what a span's `cssFont` names.
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    /// Font family name (bundled `@fontsource` or discovered OS system font; unknown families fall back to `"Inter"` at render time).
    pub family: String,
    pub size: f64,
    /// 400, 500, 600 or 700.
    pub weight: u16,
    /// `italic` in the `cssFont`.
    pub italic: bool,
}

/// Widths and metrics of the text's family, as Chrome's canvas gives them.
pub trait Measurer {
    /// `measureText(text).width` in `font` with `letterSpacing` set: the advances, kerned, plus the spacing after every
    /// character.
    fn measure(&self, font: &Font, text: &str, letter_spacing: f64) -> f64;
    /// `fontBoundingBoxAscent` and `fontBoundingBoxDescent` of `font`.
    fn metrics(&self, font: &Font) -> (f64, f64);
}

/// A span (`ResolvedSpanStyle`): its text and its style, each field its own or the item's (`resolveSpanStyles`).
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub text: String,
    pub font: Font,
    pub letter_spacing: f64,
    pub color: [u8; 3],
    pub underline: bool,
    /// The span sets its own font size (an animated item size does not reach it: `span.fontSize ?? itemFontSize`).
    pub own_size: bool,
}

/// A run of an inline line (`LaidOutRun`): its text in its span's colour and underline, at its prefix's width.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: String,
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

/// A text item's resolved style (`resolveTextStyle` and its single span; 0.1.11's defaults when absent).
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub text: String,
    /// `fontSize` (60).
    pub font_size: f64,
    /// `fontFamily` ('Inter').
    pub font_family: String,
    /// `fontWeight` as a number (normal 400, medium 500, semibold 600, bold 700).
    pub font_weight: u16,
    /// `color` ('#ffffff').
    pub color: [u8; 3],
    /// `letterSpacing` (0).
    pub letter_spacing: f64,
    /// `lineHeight` (1.2), a multiple of the font size.
    pub line_height: f64,
    /// `textAlign` (center).
    pub align: HAlign,
    /// `verticalAlign` (middle).
    pub vertical: VAlign,
    /// `textPadding` (16), at least 0.
    pub padding: f64,
    /// `backgroundColor`, when set.
    pub background: Option<[u8; 3]>,
    /// `backgroundRadius` (0), at least 0.
    pub background_radius: f64,
    /// `underline` (false).
    pub underline: bool,
    /// `stroke`: its width (more than 0) and colour.
    pub stroke: Option<(f64, [u8; 3])>,
    /// `textShadow`.
    pub shadow: Option<TextShadow>,
    /// The spans (`getTextItemSpans`: `textSpans`, or the item's text as one), resolved over the item's style.
    pub spans: Vec<Span>,
    /// `spanLayout: 'inline'`: the spans flowed as one text in the first one's font.
    pub inline: bool,
    /// The item names a style preset (`textStylePresetId`): only an animated `textStyleScale` reads it.
    pub preset: bool,
    /// Per-unit text motion (`textMotion`, M6).
    pub motion: Option<crate::text_motion::TextMotionSpec>,
}

impl TextStyle {
    /// Scale a text style for a preview canvas of size `(scale_x, scale_y)` relative to the
    /// logical project canvas (`studio/src/runtime/renderer/canvas-render-scale.ts:scaleTextStyleForCanvas`).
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
        out
    }
}

/// A text's shadow (`textShadow`): its offset in whole pixels, its blur (Chrome's `shadowBlur`, 0 or more) and its
/// colour with its alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextShadow {
    pub offset_x: f64,
    pub offset_y: f64,
    pub blur: f64,
    pub color: [u8; 4],
}

/// One laid-out line, box-local (`LaidOutLine`).
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    /// The line's advance, trailing letter-spacing included.
    pub width: f64,
    pub top: f64,
    /// The alphabetic baseline.
    pub baseline: f64,
    /// The left edge of the line's advance.
    pub start_x: f64,
    pub line_height: f64,
    /// Its span's font, letter-spacing, colour and underline (an inline line: the first span's, no underline).
    pub font: Font,
    pub letter_spacing: f64,
    pub color: [u8; 3],
    pub underline: bool,
    /// An inline line's runs of colour and underline (`buildLineRuns`); empty otherwise.
    pub runs: Vec<Run>,
}

/// The background rectangle (`TextBlockBackground`), box-local.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Background {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub radius: f64,
}

/// `TextBlockLayout`.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLayout {
    pub lines: Vec<Line>,
    pub total_height: f64,
    pub background: Option<Background>,
}

/// `breakWord`: `word` cut by code point wherever the next one would pass `max_width`.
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

/// `wrapText`.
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
            if m.measure(font, &test, letter_spacing) > max_width && !current.is_empty() {
                lines.push(std::mem::take(&mut current));
                current = word.to_owned();
                if m.measure(font, word, letter_spacing) > max_width {
                    let mut broken = break_word(word, font, letter_spacing, max_width, m);
                    current = broken.pop().unwrap_or_default();
                    lines.extend(broken);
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

/// A word of an inline flow (`InlineWord`): its characters and the span of each, after the run of spaces authored
/// before it, kept as written (the preview's `pre-wrap`).
struct InlineWord {
    text: Vec<char>,
    styles: Vec<usize>,
    leading: Vec<char>,
    leading_styles: Vec<usize>,
}

/// `tokenizeInlineSpans`: the spans' text as paragraphs of words, a character's span kept with it.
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
                    if let Some(w) = current.take() {
                        paragraphs.last_mut().expect("a paragraph").push(w);
                    }
                    // spaces with nothing after them still occupy the line: a word with no text
                    if !pending.is_empty() {
                        let w = start(&mut pending, &mut pending_styles);
                        paragraphs.last_mut().expect("a paragraph").push(w);
                    }
                    paragraphs.push(Vec::new());
                }
                ' ' => {
                    if let Some(w) = current.take() {
                        paragraphs.last_mut().expect("a paragraph").push(w);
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
    if let Some(w) = current.take() {
        paragraphs.last_mut().expect("a paragraph").push(w);
    }
    if !pending.is_empty() {
        let w = start(&mut pending, &mut pending_styles);
        paragraphs.last_mut().expect("a paragraph").push(w);
    }
    paragraphs
}

/// `buildLineRuns`: a line's characters grouped by span, each run at the width of the text before it.
fn line_runs(
    text: &[char],
    styles: &[usize],
    spans: &[Span],
    measure: &dyn Fn(&str) -> f64,
) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut run_start = 0;
    for i in 1..=text.len() {
        if i != text.len() && styles.get(i) == styles.get(run_start) {
            continue;
        }
        let span = styles
            .get(run_start)
            .and_then(|&s| spans.get(s))
            .unwrap_or(&spans[0]);
        let prefix: String = text[..run_start].iter().collect();
        let prefix_width = if run_start == 0 {
            0.0
        } else {
            measure(&prefix)
        };
        let through: String = text[..i].iter().collect();
        runs.push(Run {
            text: text[run_start..i].iter().collect(),
            color: span.color,
            underline: span.underline,
            offset_x: prefix_width,
            width: measure(&through) - prefix_width,
        });
        run_start = i;
    }
    runs
}

/// `layoutInlineSpanLines`: the spans flowed as one text in the first span's font and wrapped by the box's width, the
/// run of spaces that caused a break hung on the line before (an authored paragraph's leading spaces kept); a word
/// wider than the line is not broken.
fn inline_lines(
    spans: &[Span],
    line_height_factor: f64,
    available_width: f64,
    m: &dyn Measurer,
) -> Vec<Line> {
    let base = &spans[0];
    let (ascent, descent) = m.metrics(&base.font);
    let line_height = base.font.size * line_height_factor;
    let half_leading = (line_height - (ascent + descent)) / 2.0;
    let baseline_offset = half_leading + ascent;
    let measure = |text: &str| m.measure(&base.font, text, base.letter_spacing);
    let mut lines = Vec::new();
    let mut push_line = |words: &[&InlineWord], continuation: bool| {
        let mut text: Vec<char> = Vec::new();
        let mut styles: Vec<usize> = Vec::new();
        for (index, word) in words.iter().enumerate() {
            if index > 0 || !continuation {
                text.extend(&word.leading);
                styles.extend(&word.leading_styles);
            }
            text.extend(&word.text);
            styles.extend(&word.styles);
        }
        let runs = line_runs(&text, &styles, spans, &measure);
        let text: String = text.into_iter().collect();
        lines.push(Line {
            width: measure(&text),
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
            push_line(&[], false);
            continue;
        }
        let mut line_words: Vec<&InlineWord> = Vec::new();
        let mut line_text = String::new();
        let mut continuation = false;
        for word in &words {
            let leading: String = if !line_words.is_empty() || !continuation {
                word.leading.iter().collect()
            } else {
                String::new()
            };
            let own: String = word.text.iter().collect();
            let test = format!("{line_text}{leading}{own}");
            if measure(&test) > available_width && !line_words.is_empty() {
                push_line(&line_words, continuation);
                continuation = true;
                line_words = vec![word];
                line_text = own;
            } else {
                line_words.push(word);
                line_text = test;
            }
        }
        if !line_words.is_empty() {
            push_line(&line_words, continuation);
        }
    }
    lines
}

/// `layoutTextBlock` in a box of `box_width` × `box_height`: the spans stacked, each wrapped in its own font, or flowed
/// inline.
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

/// `expandTextTransformToFitContent`: the box's height grown to the wrapped content plus its padding, twice its stroke's
/// width and twice its shadow's reach down (`|offsetY| + blur`, `getTextRequiredHeight`), never shrunk, and only when it
/// needs more than half a pixel.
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
