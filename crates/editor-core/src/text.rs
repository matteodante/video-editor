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

pub const BUNDLED_FAMILIES: [&str; 21] = [
    "Bricolage Grotesque",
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
    /// Whether this run has an odd UAX #9 BiDi embedding level (right-to-left).
    pub rtl: bool,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptionSource {
    pub kind: String,
    pub clip_id: String,
    pub media_id: String,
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
    pub preset_id: Option<String>,
    pub motion: Option<crate::text_motion::TextMotionSpec>,
    /// Stacked over the preset motion, top to bottom.
    pub animators: Vec<crate::text_animator::TextAnimator>,
    pub path: Option<crate::text_animator::TextPath>,
    /// Optional semantic role (e.g. `"caption"` or `"title"`).
    pub text_role: Option<String>,
    /// Optional provenance binding generated captions to their source clip and media.
    pub caption_source: Option<CaptionSource>,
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
    /// Paragraph base direction (UAX #9 P2/P3) inherited by every wrapped line of the paragraph.
    pub rtl: bool,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BidiClass {
    L,
    R,
    Al,
    En,
    Es,
    Et,
    An,
    Cs,
    Nsm,
    Ws,
    On,
    Lri,
    Rli,
    Fsi,
    Pdi,
}

fn is_combining_mark(c: char) -> bool {
    matches!(
        u32::from(c),
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0x0711
            | 0x0730..=0x074A
            | 0x07A6..=0x07B0
            | 0x07EB..=0x07F3
            | 0x0816..=0x0819
            | 0x081B..=0x0823
            | 0x0825..=0x0827
            | 0x0829..=0x082D
            | 0x0859..=0x085B
            | 0x08D3..=0x08E1
            | 0x08E3..=0x0903
            | 0x093A..=0x094F
            | 0x0951..=0x0957
            | 0x0962..=0x0963
            | 0x0E31
            | 0x0E34..=0x0E3A
            | 0x0E47..=0x0E4E
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFB1E
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0x1F3FB..=0x1F3FF
            | 0xE0100..=0xE01EF
    )
}

fn is_regional_indicator(c: char) -> bool {
    matches!(u32::from(c), 0x1F1E6..=0x1F1FF)
}

/// Splits `chars` into grapheme-cluster index ranges so combining marks/diacritics, variation
/// selectors, ZWJ sequences, and regional-indicator pairs are never detached during word wrapping.
fn grapheme_ranges(chars: &[char]) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let start = i;
        let first = chars[i];
        i += 1;
        if first == '\r' && i < chars.len() && chars[i] == '\n' {
            i += 1;
            out.push(start..i);
            continue;
        }
        if is_regional_indicator(first) && i < chars.len() && is_regional_indicator(chars[i]) {
            i += 1;
        }
        while i < chars.len() {
            let next = chars[i];
            if is_combining_mark(next) || next == '\u{200C}' {
                i += 1;
            } else if next == '\u{200D}' {
                i += 1;
                if i < chars.len() {
                    i += 1;
                }
            } else {
                break;
            }
        }
        out.push(start..i);
    }
    out
}

fn bidi_class(c: char) -> BidiClass {
    match c {
        '\u{200E}' => return BidiClass::L,
        '\u{200F}' | '\u{202B}' | '\u{202E}' => return BidiClass::R,
        '\u{061C}' => return BidiClass::Al,
        '\u{2066}' => return BidiClass::Lri,
        '\u{2067}' => return BidiClass::Rli,
        '\u{2068}' => return BidiClass::Fsi,
        '\u{2069}' => return BidiClass::Pdi,
        ' ' | '\t' => return BidiClass::Ws,
        '+' | '-' => return BidiClass::Es,
        '#' | '$' | '%' | '€' | '£' | '¥' => return BidiClass::Et,
        ',' | '.' | ':' | '/' | '\u{00A0}' | '\u{060C}' => return BidiClass::Cs,
        '0'..='9' | '\u{06F0}'..='\u{06F9}' => return BidiClass::En,
        '\u{0660}'..='\u{0669}' | '\u{066B}' | '\u{066C}' => return BidiClass::An,
        _ => {}
    }
    if is_combining_mark(c) {
        return BidiClass::Nsm;
    }
    match u32::from(c) {
        0x0590..=0x05FF
        | 0x07C0..=0x085F
        | 0xFB1D..=0xFB4F
        | 0x10800..=0x10FFF
        | 0x1E800..=0x1EFFF => BidiClass::R,
        0x0600..=0x07BF | 0x0860..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => BidiClass::Al,
        _ if c.is_alphabetic() => BidiClass::L,
        _ => BidiClass::On,
    }
}

fn has_rtl_chars(chars: &[char]) -> bool {
    chars.iter().any(|&c| {
        matches!(
            bidi_class(c),
            BidiClass::R | BidiClass::Al | BidiClass::An | BidiClass::Rli
        )
    })
}

/// UAX #9 rules P2/P3: determines the base direction of a single paragraph from its first strong
/// directional character outside isolate sequences.
pub fn paragraph_base_rtl(text: &str) -> bool {
    let mut isolate_depth = 0usize;
    for ch in text.chars() {
        match bidi_class(ch) {
            BidiClass::Lri | BidiClass::Rli | BidiClass::Fsi => isolate_depth += 1,
            BidiClass::Pdi => isolate_depth = isolate_depth.saturating_sub(1),
            BidiClass::R | BidiClass::Al if isolate_depth == 0 => return true,
            BidiClass::L if isolate_depth == 0 => return false,
            _ => {}
        }
    }
    false
}

/// UAX #9 per-character resolved embedding levels for a line given its paragraph's `base_rtl`.
pub fn bidi_levels(chars: &[char], base_rtl: bool) -> Vec<u8> {
    let n = chars.len();
    if n == 0 {
        return Vec::new();
    }
    let base_level: u8 = u8::from(base_rtl);
    if !base_rtl && !has_rtl_chars(chars) {
        return vec![0; n];
    }
    let sos = if base_rtl { BidiClass::R } else { BidiClass::L };
    let eos = sos;
    let orig: Vec<BidiClass> = chars.iter().copied().map(bidi_class).collect();
    let mut ty = orig.clone();

    // W1: NSM takes the type of the previous character (or sos).
    let mut prev = sos;
    for t in &mut ty {
        if *t == BidiClass::Nsm {
            *t = prev;
        } else if matches!(
            *t,
            BidiClass::Lri | BidiClass::Rli | BidiClass::Fsi | BidiClass::Pdi
        ) {
            prev = BidiClass::On;
        } else {
            prev = *t;
        }
    }

    // W2: EN becomes AN when the last strong type was AL.
    let mut last_strong = sos;
    for t in &mut ty {
        match *t {
            BidiClass::L | BidiClass::R | BidiClass::Al => last_strong = *t,
            BidiClass::En if last_strong == BidiClass::Al => *t = BidiClass::An,
            _ => {}
        }
    }

    // W3: AL -> R.
    for t in &mut ty {
        if *t == BidiClass::Al {
            *t = BidiClass::R;
        }
    }

    // W4: Single ES between EN..EN -> EN; single CS between EN..EN -> EN or AN..AN -> AN.
    for i in 1..n.saturating_sub(1) {
        match ty[i] {
            BidiClass::Es if ty[i - 1] == BidiClass::En && ty[i + 1] == BidiClass::En => {
                ty[i] = BidiClass::En;
            }
            BidiClass::Cs if ty[i - 1] == BidiClass::En && ty[i + 1] == BidiClass::En => {
                ty[i] = BidiClass::En;
            }
            BidiClass::Cs if ty[i - 1] == BidiClass::An && ty[i + 1] == BidiClass::An => {
                ty[i] = BidiClass::An;
            }
            _ => {}
        }
    }

    // W5: Sequences of ET adjacent to EN become EN.
    let mut i = 0;
    while i < n {
        if ty[i] == BidiClass::Et {
            let start = i;
            while i < n && ty[i] == BidiClass::Et {
                i += 1;
            }
            let touches_en =
                (start > 0 && ty[start - 1] == BidiClass::En) || (i < n && ty[i] == BidiClass::En);
            if touches_en {
                for slot in &mut ty[start..i] {
                    *slot = BidiClass::En;
                }
            }
        } else {
            i += 1;
        }
    }

    // W6: Remaining ES, ET, CS -> ON.
    for t in &mut ty {
        if matches!(*t, BidiClass::Es | BidiClass::Et | BidiClass::Cs) {
            *t = BidiClass::On;
        }
    }

    // W7: EN -> L when previous strong type (or sos) is L.
    let mut last_strong = sos;
    for t in &mut ty {
        match *t {
            BidiClass::L | BidiClass::R => last_strong = *t,
            BidiClass::En if last_strong == BidiClass::L => *t = BidiClass::L,
            _ => {}
        }
    }

    // N1/N2: Neutrals (ON, WS, isolate controls) take surrounding strong type if both match
    // (EN/AN count as R), else paragraph direction.
    let strong_for_neutral = |t: BidiClass| match t {
        BidiClass::L => Some(BidiClass::L),
        BidiClass::R | BidiClass::En | BidiClass::An => Some(BidiClass::R),
        _ => None,
    };
    let mut i = 0;
    while i < n {
        if strong_for_neutral(ty[i]).is_none() {
            let start = i;
            while i < n && strong_for_neutral(ty[i]).is_none() {
                i += 1;
            }
            let before = if start > 0 {
                strong_for_neutral(ty[start - 1]).unwrap_or(sos)
            } else {
                sos
            };
            let after = if i < n {
                strong_for_neutral(ty[i]).unwrap_or(eos)
            } else {
                eos
            };
            let resolved = if before == after { before } else { sos };
            for slot in &mut ty[start..i] {
                *slot = resolved;
            }
        } else {
            i += 1;
        }
    }

    // I1/I2: Resolve implicit embedding levels.
    let mut levels = Vec::with_capacity(n);
    for t in &ty {
        let lvl = if base_level.is_multiple_of(2) {
            match *t {
                BidiClass::R => base_level + 1,
                BidiClass::An | BidiClass::En => base_level + 2,
                _ => base_level,
            }
        } else {
            match *t {
                BidiClass::L | BidiClass::An | BidiClass::En => base_level + 1,
                _ => base_level,
            }
        };
        levels.push(lvl);
    }

    // L1: Reset trailing whitespace to paragraph base level.
    for idx in (0..n).rev() {
        if orig[idx] == BidiClass::Ws {
            levels[idx] = base_level;
        } else {
            break;
        }
    }
    levels
}

fn break_word(
    word: &str,
    font: &Font,
    letter_spacing: f64,
    max_width: f64,
    m: &dyn Measurer,
) -> Vec<String> {
    let chars: Vec<char> = word.chars().collect();
    let clusters = grapheme_ranges(&chars);
    let mut segments = Vec::new();
    let mut current = String::new();
    for range in clusters {
        let cluster: String = chars[range].iter().collect();
        let mut test = current.clone();
        test.push_str(&cluster);
        if m.measure(font, &test, letter_spacing) > max_width && !current.is_empty() {
            segments.push(std::mem::take(&mut current));
            current = cluster;
        } else {
            current = test;
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }
    segments
}

fn wrap_with_direction(
    text: &str,
    font: &Font,
    letter_spacing: f64,
    max_width: f64,
    m: &dyn Measurer,
) -> Vec<(String, bool)> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let para_rtl = paragraph_base_rtl(paragraph);
        if paragraph.is_empty() {
            lines.push((String::new(), para_rtl));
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
                    lines.push((std::mem::take(&mut current), para_rtl));
                }
                if m.measure(font, word, letter_spacing) > max_width {
                    let mut broken = break_word(word, font, letter_spacing, max_width, m);
                    current = broken.pop().unwrap_or_default();
                    for seg in broken {
                        lines.push((seg, para_rtl));
                    }
                } else {
                    current = word.to_owned();
                }
            } else {
                current = test;
            }
        }
        if !current.is_empty() {
            lines.push((current, para_rtl));
        }
    }
    if lines.is_empty() {
        lines.push((String::new(), false));
    }
    lines
}

pub fn wrap(
    text: &str,
    font: &Font,
    letter_spacing: f64,
    max_width: f64,
    m: &dyn Measurer,
) -> Vec<String> {
    wrap_with_direction(text, font, letter_spacing, max_width, m)
        .into_iter()
        .map(|(line, _)| line)
        .collect()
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
    let clusters = grapheme_ranges(chars);
    let mut segments = Vec::new();
    let mut cur_chars: Vec<char> = Vec::new();
    let mut cur_styles: Vec<usize> = Vec::new();
    for range in clusters {
        let prev_len = cur_chars.len();
        cur_chars.extend_from_slice(&chars[range.clone()]);
        cur_styles.extend_from_slice(&styles[range.clone()]);
        if measure_styled(&cur_chars, &cur_styles, spans, m) > max_width && prev_len > 0 {
            cur_chars.truncate(prev_len);
            cur_styles.truncate(prev_len);
            segments.push((
                std::mem::take(&mut cur_chars),
                std::mem::take(&mut cur_styles),
            ));
            cur_chars.extend_from_slice(&chars[range.clone()]);
            cur_styles.extend_from_slice(&styles[range]);
        }
    }
    if !cur_chars.is_empty() {
        segments.push((cur_chars, cur_styles));
    }
    segments
}

fn line_runs(
    text: &[char],
    styles: &[usize],
    spans: &[Span],
    base_rtl: bool,
    m: &dyn Measurer,
) -> (Vec<Run>, f64) {
    if text.is_empty() {
        return (Vec::new(), 0.0);
    }
    let levels = bidi_levels(text, base_rtl);
    let has_bidi = base_rtl || levels.iter().any(|&l| l > 0);
    let first_span = styles
        .first()
        .and_then(|&s| spans.get(s))
        .unwrap_or(&spans[0]);
    let uniform = !has_bidi
        && styles.iter().all(|&s| {
            spans
                .get(s)
                .is_none_or(|sp| same_typography(sp, first_span))
        });

    struct Seg {
        start: usize,
        end: usize,
        style_idx: usize,
        level: u8,
    }
    let mut segs: Vec<Seg> = Vec::new();
    let mut run_start = 0;
    for i in 1..=text.len() {
        if i != text.len()
            && styles.get(i) == styles.get(run_start)
            && levels.get(i) == levels.get(run_start)
        {
            continue;
        }
        segs.push(Seg {
            start: run_start,
            end: i,
            style_idx: styles.get(run_start).copied().unwrap_or(0),
            level: levels.get(run_start).copied().unwrap_or(0),
        });
        run_start = i;
    }

    // UAX #9 rule L2: reverse contiguous subsequences of runs at each embedding level from
    // highest down to lowest odd level.
    if has_bidi && segs.len() > 1 {
        let max_level = segs.iter().map(|s| s.level).max().unwrap_or(0);
        let min_odd = segs
            .iter()
            .map(|s| s.level)
            .filter(|l| l % 2 == 1)
            .min()
            .unwrap_or(max_level.saturating_add(1));
        for lvl in (min_odd..=max_level).rev() {
            let mut i = 0;
            while i < segs.len() {
                if segs[i].level >= lvl {
                    let start = i;
                    while i < segs.len() && segs[i].level >= lvl {
                        i += 1;
                    }
                    segs[start..i].reverse();
                } else {
                    i += 1;
                }
            }
        }
    }

    let mut runs = Vec::with_capacity(segs.len());
    let mut cursor_x = 0.0;
    for seg in segs {
        let span = spans.get(seg.style_idx).unwrap_or(&spans[0]);
        let run_text: String = text[seg.start..seg.end].iter().collect();
        let (offset_x, width) = if uniform {
            let prefix: String = text[..seg.start].iter().collect();
            let prefix_width = if seg.start == 0 {
                0.0
            } else {
                m.measure(&first_span.font, &prefix, first_span.letter_spacing)
            };
            let through: String = text[..seg.end].iter().collect();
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
            rtl: seg.level % 2 == 1,
        });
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
    let mut push_line = |text: Vec<char>, styles: Vec<usize>, base_rtl: bool| {
        let (runs, width) = line_runs(&text, &styles, spans, base_rtl, m);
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
            rtl: base_rtl,
            runs,
        });
    };
    for words in tokenize_inline(spans) {
        let para_text: String = words
            .iter()
            .flat_map(|w| w.leading.iter().chain(w.text.iter()))
            .collect();
        let para_rtl = paragraph_base_rtl(&para_text);
        if words.is_empty() {
            push_line(Vec::new(), Vec::new(), para_rtl);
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
                        para_rtl,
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
                            push_line(seg_c, seg_s, para_rtl);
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
            push_line(cur_chars, cur_styles, para_rtl);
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
            for (text, rtl) in wrap_with_direction(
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
                    rtl,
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
            preset_id: None,
            motion: None,
            animators: Vec::new(),
            path: None,
            text_role: None,
            caption_source: None,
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
            preset_id: None,
            motion: None,
            animators: Vec::new(),
            path: None,
            text_role: None,
            caption_source: None,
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

    #[test]
    fn rtl_inline_runs_reorder_visually_and_wrapped_lines_inherit_paragraph_direction() {
        let base_font = Font {
            family: "Inter".into(),
            size: 20.0,
            weight: 400,
            italic: false,
        };
        let bold_font = Font {
            weight: 700,
            ..base_font.clone()
        };
        // Logical RTL: "مرحبا " + bold("بالعالم") -> Visual LTR: [bold("بالعالم") @ 0, "مرحبا " @ w0].
        let style = TextStyle {
            text: "مرحبا بالعالم".into(),
            font_size: 20.0,
            font_family: "Inter".into(),
            font_weight: 400,
            color: [255, 255, 255],
            letter_spacing: 0.0,
            line_height: 1.2,
            align: HAlign::Center,
            vertical: VAlign::Bottom,
            padding: 0.0,
            background: None,
            background_radius: 0.0,
            underline: false,
            stroke: None,
            shadow: None,
            spans: vec![
                Span {
                    text: "مرحبا ".into(),
                    font: base_font.clone(),
                    letter_spacing: 0.0,
                    color: [255, 255, 255],
                    underline: false,
                    own_size: false,
                },
                Span {
                    text: "بالعالم".into(),
                    font: bold_font.clone(),
                    letter_spacing: 0.0,
                    color: [255, 255, 0],
                    underline: false,
                    own_size: false,
                },
            ],
            inline: true,
            preset: false,
            preset_id: None,
            motion: None,
            animators: Vec::new(),
            path: None,
            text_role: None,
            caption_source: None,
        };
        let laid = layout(&style, 600.0, 200.0, &MonoMeasurer);
        assert_eq!(laid.lines.len(), 1);
        assert!(laid.lines[0].rtl);
        let runs = &laid.lines[0].runs;
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].text, "بالعالم");
        assert_eq!(runs[0].offset_x, 0.0);
        assert!(runs[0].rtl);
        assert_eq!(runs[1].text, "مرحبا ");
        assert!((runs[1].offset_x - runs[0].width).abs() < 1e-6);
        assert!(runs[1].rtl);

        // Mixed RTL paragraph with embedded LTR bold word: "مرحبا " + bold("Hello") + " بالعالم"
        // Visual order left-to-right: [" بالعالم", "Hello", "مرحبا "].
        let mixed = TextStyle {
            spans: vec![
                Span {
                    text: "مرحبا ".into(),
                    font: base_font.clone(),
                    letter_spacing: 0.0,
                    color: [255, 255, 255],
                    underline: false,
                    own_size: false,
                },
                Span {
                    text: "Hello".into(),
                    font: bold_font,
                    letter_spacing: 0.0,
                    color: [0, 255, 255],
                    underline: false,
                    own_size: false,
                },
                Span {
                    text: " بالعالم".into(),
                    font: base_font.clone(),
                    letter_spacing: 0.0,
                    color: [255, 255, 255],
                    underline: false,
                    own_size: false,
                },
            ],
            ..style.clone()
        };
        let mixed_laid = layout(&mixed, 600.0, 200.0, &MonoMeasurer);
        let vis_texts: Vec<&str> = mixed_laid.lines[0]
            .runs
            .iter()
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(vis_texts, vec![" بالعالم", "Hello", "مرحبا "]);

        // Wrapped RTL paragraph: line 2 starts with digits "2026!" and MUST inherit paragraph rtl=true.
        let wrapped_style = TextStyle {
            text: "مرحبا 2026!".into(),
            spans: vec![Span {
                text: "مرحبا 2026!".into(),
                font: base_font.clone(),
                letter_spacing: 0.0,
                color: [255, 255, 255],
                underline: false,
                own_size: false,
            }],
            inline: false,
            ..style
        };
        let wrapped_laid = layout(&wrapped_style, 60.0, 200.0, &MonoMeasurer);
        assert_eq!(wrapped_laid.lines.len(), 2);
        assert_eq!(wrapped_laid.lines[0].text, "مرحبا");
        assert!(wrapped_laid.lines[0].rtl);
        assert_eq!(wrapped_laid.lines[1].text, "2026!");
        assert!(
            wrapped_laid.lines[1].rtl,
            "continuation line starting with digits must inherit RTL paragraph direction"
        );
    }

    #[test]
    fn break_word_keeps_grapheme_clusters_and_arabic_diacritics_intact() {
        let font = Font {
            family: "Inter".into(),
            size: 20.0,
            weight: 400,
            italic: false,
        };
        // MonoMeasurer gives 10px per char; "مَ" (base + fatha) is 2 chars = 20px, max_width = 25px.
        // Breaking by char would detach the combining mark '\u{064E}' onto the next line!
        let word = "مَرْحَبًا";
        let pieces = wrap(word, &font, 0.0, 25.0, &MonoMeasurer);
        assert!(pieces.len() >= 2, "expected word to wrap: {pieces:?}");
        for piece in &pieces {
            let first = piece.chars().next().expect("non-empty piece");
            assert!(
                !is_combining_mark(first),
                "wrapped piece `{piece:?}` starts with a detached combining diacritic"
            );
        }
        assert_eq!(pieces.concat(), word);
    }
}
