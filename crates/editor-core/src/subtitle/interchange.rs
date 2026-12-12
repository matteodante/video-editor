//! SubRip (`.srt`), WebVTT (`.vtt`) and Advanced SubStation Alpha (`.ass`/`.ssa`) caption files: parsed into
//! [`SubtitleCue`]s and written back from them.

use std::fmt;

use super::SubtitleCue;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SubtitleFormat {
    Srt,
    Vtt,
    Ass,
}

impl SubtitleFormat {
    /// The format a file extension names, with or without its leading dot, in any case.
    pub fn from_extension(extension: &str) -> Option<Self> {
        let extension = extension.strip_prefix('.').unwrap_or(extension);
        match extension.to_ascii_lowercase().as_str() {
            "srt" => Some(Self::Srt),
            "vtt" => Some(Self::Vtt),
            "ass" | "ssa" => Some(Self::Ass),
            _ => None,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Srt => "srt",
            Self::Vtt => "vtt",
            Self::Ass => "ass",
        }
    }
}

/// Why a caption file could not be read, at its 1-based line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubtitleParseError {
    pub line: usize,
    pub kind: SubtitleParseErrorKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubtitleParseErrorKind {
    /// A cue time that is not `[H:]MM:SS[.,]fraction`.
    BadTimestamp(String),
    /// A WebVTT file whose first line is not `WEBVTT`.
    MissingVttHeader,
    /// An ASS `Format:` line without one of the fields a cue needs (`Start`, `End`, `Text`).
    MissingAssField(&'static str),
    /// An ASS `Dialogue:` line with fewer fields than its `Format:` line names.
    ShortAssDialogue { expected: usize, found: usize },
}

impl fmt::Display for SubtitleParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: ", self.line)?;
        match &self.kind {
            SubtitleParseErrorKind::BadTimestamp(raw) => write!(f, "bad timestamp `{raw}`"),
            SubtitleParseErrorKind::MissingVttHeader => {
                f.write_str("a WebVTT file starts with `WEBVTT`")
            }
            SubtitleParseErrorKind::MissingAssField(field) => {
                write!(f, "the `Format:` line has no `{field}` field")
            }
            SubtitleParseErrorKind::ShortAssDialogue { expected, found } => write!(
                f,
                "the `Dialogue:` line has {found} fields, its `Format:` line names {expected}"
            ),
        }
    }
}

impl std::error::Error for SubtitleParseError {}

/// Decodes raw caption file bytes from UTF-8 (with or without BOM), UTF-16 LE/BE (with BOM or ASCII-null
/// heuristic), or Windows-1252 fallback.
pub fn decode_subtitle_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return match std::str::from_utf8(rest) {
            Ok(s) => s.to_owned(),
            Err(_) => decode_windows_1252(rest),
        };
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(rest, false);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(rest, true);
    }
    if let Some(big_endian) = detect_bomless_utf16(bytes) {
        return decode_utf16(bytes, big_endian);
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => decode_windows_1252(bytes),
    }
}

/// Parses raw subtitle file bytes, decoding UTF-8 (with or without BOM), UTF-16 LE/BE, or Windows-1252.
pub fn parse_subtitles_bytes(
    format: SubtitleFormat,
    bytes: &[u8],
) -> Result<Vec<SubtitleCue>, SubtitleParseError> {
    let text = decode_subtitle_bytes(bytes);
    parse_subtitles(format, &text)
}

fn detect_bomless_utf16(bytes: &[u8]) -> Option<bool> {
    if bytes.len() < 4 || !bytes.len().is_multiple_of(2) {
        return None;
    }
    let sample = &bytes[..bytes.len().min(128)];
    let pairs = sample.len() / 2;
    let mut even_zeros = 0usize;
    let mut odd_zeros = 0usize;
    for chunk in sample.as_chunks::<2>().0 {
        if chunk[0] == 0 {
            even_zeros += 1;
        }
        if chunk[1] == 0 {
            odd_zeros += 1;
        }
    }
    if odd_zeros * 4 >= pairs && even_zeros == 0 {
        Some(false) // UTF-16 LE
    } else if even_zeros * 4 >= pairs && odd_zeros == 0 {
        Some(true) // UTF-16 BE
    } else {
        None
    }
}

fn decode_utf16(bytes: &[u8], big_endian: bool) -> String {
    let units = bytes.as_chunks::<2>().0.iter().map(|pair| {
        if big_endian {
            u16::from_be_bytes([pair[0], pair[1]])
        } else {
            u16::from_le_bytes([pair[0], pair[1]])
        }
    });
    let mut out = String::with_capacity(bytes.len() / 2);
    for decoded in char::decode_utf16(units) {
        out.push(decoded.unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    out.strip_prefix('\u{feff}').unwrap_or(&out).to_owned()
}

/// WHATWG Windows-1252 table for bytes `0x80..=0x9F`.
const WINDOWS_1252_80_9F: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}',
    '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

fn decode_windows_1252(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        let ch = if (0x80..=0x9F).contains(&b) {
            WINDOWS_1252_80_9F[(b - 0x80) as usize]
        } else {
            char::from(b)
        };
        out.push(ch);
    }
    out
}

/// The cues of a caption file, sorted by start; a cue's lines are joined by `\n`.
pub fn parse_subtitles(
    format: SubtitleFormat,
    text: &str,
) -> Result<Vec<SubtitleCue>, SubtitleParseError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut cues = match format {
        SubtitleFormat::Srt => parse_srt(text)?,
        SubtitleFormat::Vtt => parse_vtt(text)?,
        SubtitleFormat::Ass => parse_ass(text)?,
    };
    cues.sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));
    Ok(cues)
}

/// A caption file of `cues` in start order, with `\n` line endings. Times round to the format's unit
/// (milliseconds, centiseconds for ASS), negative or non-finite times write as zero, and an end never
/// precedes its start.
pub fn write_subtitles(format: SubtitleFormat, cues: &[SubtitleCue]) -> String {
    let mut sorted: Vec<&SubtitleCue> = cues.iter().collect();
    sorted.sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));
    match format {
        SubtitleFormat::Srt => write_srt(&sorted),
        SubtitleFormat::Vtt => write_vtt(&sorted),
        SubtitleFormat::Ass => write_ass(&sorted),
    }
}

fn numbered_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line.trim_end_matches('\r')))
}

fn bad_timestamp(line: usize, raw: &str) -> SubtitleParseError {
    SubtitleParseError {
        line,
        kind: SubtitleParseErrorKind::BadTimestamp(raw.to_owned()),
    }
}

fn ascii_number(digits: &str) -> Option<u64> {
    if digits.is_empty() || digits.len() > 12 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Seconds of `[H:]MM:SS[.,]fraction`, built as one integer count of the fraction's unit so a
/// millisecond or centisecond time comes back as the exact `f64` of its decimal.
fn parse_timestamp(raw: &str) -> Option<f64> {
    let (clock, fraction) = match raw.rfind(['.', ',']) {
        Some(at) => (&raw[..at], &raw[at + 1..]),
        None => (raw, ""),
    };
    let parts: Vec<&str> = clock.split(':').collect();
    let (hours, minutes, seconds) = match parts.as_slice() {
        [m, s] => (0, ascii_number(m)?, ascii_number(s)?),
        [h, m, s] => (ascii_number(h)?, ascii_number(m)?, ascii_number(s)?),
        _ => return None,
    };
    if minutes >= 60 || seconds >= 60 {
        return None;
    }
    let fraction = fraction.get(..9).unwrap_or(fraction);
    let (fraction_units, scale) = if fraction.is_empty() {
        (0, 1)
    } else {
        (ascii_number(fraction)?, 10u64.pow(fraction.len() as u32))
    };
    let whole = hours
        .checked_mul(3600)?
        .checked_add(minutes * 60 + seconds)?;
    let units = whole.checked_mul(scale)?.checked_add(fraction_units)?;
    Some(units as f64 / scale as f64)
}

/// `start --> end [settings]`; whatever follows the end time (SRT coordinates, WebVTT cue settings) is ignored.
fn parse_timing(line_no: usize, line: &str) -> Result<(f64, f64), SubtitleParseError> {
    let (left, right) = line.split_once("-->").unwrap_or((line, ""));
    let start_raw = left.trim();
    let end_raw = right.split_whitespace().next().unwrap_or("");
    let start = parse_timestamp(start_raw).ok_or_else(|| bad_timestamp(line_no, start_raw))?;
    let end = parse_timestamp(end_raw).ok_or_else(|| bad_timestamp(line_no, end_raw))?;
    Ok((start, end.max(start)))
}

fn cue(start_seconds: f64, end_seconds: f64, lines: &[&str]) -> SubtitleCue {
    SubtitleCue {
        id: None,
        start_seconds,
        end_seconds,
        text: lines.join("\n"),
    }
}

fn parse_srt(text: &str) -> Result<Vec<SubtitleCue>, SubtitleParseError> {
    let mut cues = Vec::new();
    let mut open: Option<(f64, f64, Vec<&str>)> = None;
    for (line_no, line) in numbered_lines(text) {
        if line.contains("-->") {
            if let Some((start, end, mut lines)) = open.take() {
                // No blank line before this cue: the line above its timing was its index.
                if lines
                    .last()
                    .is_some_and(|last| last.trim().bytes().all(|b| b.is_ascii_digit()))
                {
                    lines.pop();
                }
                cues.push(cue(start, end, &lines));
            }
            let (start, end) = parse_timing(line_no, line)?;
            open = Some((start, end, Vec::new()));
        } else if line.trim().is_empty() {
            if let Some((start, end, lines)) = open.take() {
                cues.push(cue(start, end, &lines));
            }
        } else if let Some((_, _, lines)) = open.as_mut() {
            lines.push(line.trim_end());
        }
        // Anything else sits between cues: an index, garbled or not.
    }
    if let Some((start, end, lines)) = open {
        cues.push(cue(start, end, &lines));
    }
    Ok(cues)
}

fn starts_with_keyword(line: &str, keyword: &str) -> bool {
    line.strip_prefix(keyword)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
}

fn parse_vtt(text: &str) -> Result<Vec<SubtitleCue>, SubtitleParseError> {
    let mut lines = numbered_lines(text);
    if !lines
        .next()
        .is_some_and(|(_, first)| starts_with_keyword(first, "WEBVTT"))
    {
        return Err(SubtitleParseError {
            line: 1,
            kind: SubtitleParseErrorKind::MissingVttHeader,
        });
    }
    let mut cues = Vec::new();
    let mut block: Vec<(usize, &str)> = Vec::new();
    let mut in_header = true;
    for (line_no, line) in lines.chain(std::iter::once((0, ""))) {
        if !line.trim().is_empty() {
            if !in_header {
                block.push((line_no, line));
            }
            continue;
        }
        in_header = false;
        if let Some(found) = parse_vtt_block(&block)? {
            cues.push(found);
        }
        block.clear();
    }
    Ok(cues)
}

fn parse_vtt_block(block: &[(usize, &str)]) -> Result<Option<SubtitleCue>, SubtitleParseError> {
    let Some(&(_, first)) = block.first() else {
        return Ok(None);
    };
    if ["NOTE", "STYLE", "REGION"]
        .iter()
        .any(|keyword| starts_with_keyword(first, keyword))
    {
        return Ok(None);
    }
    // The timing line, after an optional cue identifier; a block with neither is not a cue.
    let Some(timing_at) = block
        .iter()
        .take(2)
        .position(|(_, line)| line.contains("-->"))
    else {
        return Ok(None);
    };
    let (line_no, timing) = block[timing_at];
    let (start, end) = parse_timing(line_no, timing)?;
    let lines: Vec<String> = block[timing_at + 1..]
        .iter()
        .map(|(_, line)| vtt_unescape(line.trim_end()))
        .collect();
    Ok(Some(SubtitleCue {
        id: None,
        start_seconds: start,
        end_seconds: end,
        text: lines.join("\n"),
    }))
}

fn vtt_unescape(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let matched = [
            ("&amp;", "&"),
            ("&lt;", "<"),
            ("&gt;", ">"),
            ("&nbsp;", "\u{00a0}"),
            ("&lrm;", "\u{200e}"),
            ("&rlm;", "\u{200f}"),
        ]
        .iter()
        .find_map(|&(ent, rep)| after.strip_prefix(ent).map(|tail| (rep, tail)));
        match matched {
            Some((rep, tail)) => {
                out.push_str(rep);
                rest = tail;
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Where a `Dialogue:` line keeps the fields a cue needs, from the `[Events]` `Format:` line.
#[derive(Clone, Copy)]
struct AssFormat {
    fields: usize,
    start: usize,
    end: usize,
    text: usize,
}

/// `Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text` (SSA's `Marked` in place of
/// `Layer` keeps the same positions), for a script whose events have no `Format:` line.
const DEFAULT_ASS_FORMAT: AssFormat = AssFormat {
    fields: 10,
    start: 1,
    end: 2,
    text: 9,
};

fn strip_prefix_ignore_case<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    line.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| &line[prefix.len()..])
}

fn parse_ass_format(line_no: usize, fields: &str) -> Result<AssFormat, SubtitleParseError> {
    let names: Vec<&str> = fields.split(',').map(str::trim).collect();
    let find = |field: &'static str| {
        names
            .iter()
            .position(|name| name.eq_ignore_ascii_case(field))
            .ok_or(SubtitleParseError {
                line: line_no,
                kind: SubtitleParseErrorKind::MissingAssField(field),
            })
    };
    Ok(AssFormat {
        fields: names.len(),
        start: find("Start")?,
        end: find("End")?,
        text: find("Text")?,
    })
}

fn parse_ass(text: &str) -> Result<Vec<SubtitleCue>, SubtitleParseError> {
    let mut cues = Vec::new();
    let mut in_events = false;
    let mut format = DEFAULT_ASS_FORMAT;
    for (line_no, raw) in numbered_lines(text) {
        let line = raw.trim();
        if line.starts_with('[') {
            in_events = line.eq_ignore_ascii_case("[events]");
            continue;
        }
        if !in_events {
            continue;
        }
        if let Some(fields) = strip_prefix_ignore_case(line, "Format:") {
            format = parse_ass_format(line_no, fields)?;
        } else if let Some(values) = strip_prefix_ignore_case(line, "Dialogue:") {
            // Text is the last field, so it keeps its own commas.
            let values: Vec<&str> = values.splitn(format.fields, ',').collect();
            if values.len() < format.fields {
                return Err(SubtitleParseError {
                    line: line_no,
                    kind: SubtitleParseErrorKind::ShortAssDialogue {
                        expected: format.fields,
                        found: values.len(),
                    },
                });
            }
            let time = |at: usize| {
                let raw = values[at].trim();
                parse_timestamp(raw).ok_or_else(|| bad_timestamp(line_no, raw))
            };
            let start = time(format.start)?;
            let end = time(format.end)?.max(start);
            cues.push(SubtitleCue {
                id: None,
                start_seconds: start,
                end_seconds: end,
                text: ass_text_to_plain(values[format.text]),
            });
        }
    }
    Ok(cues)
}

/// The full-width braces [`write_ass`] puts for literal `{` and `}`, which no renderer reads as an
/// override block.
const ASS_OPEN_BRACE: char = '\u{ff5b}';
const ASS_CLOSE_BRACE: char = '\u{ff5d}';

/// Drops `{...}` override blocks (an unclosed `{` stays text), turns `\N` and `\n` into a newline and `\h`
/// into a no-break space, and gives back the braces [`write_ass`] wrote as full-width ones.
fn ass_text_to_plain(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        match ch {
            '{' => match raw[at..].find('}') {
                Some(close) => while chars.next_if(|&(next, _)| next <= at + close).is_some() {},
                None => out.push('{'),
            },
            '\\' => match chars.peek().map(|&(_, next)| next) {
                Some('N' | 'n') => {
                    chars.next();
                    out.push('\n');
                }
                Some('h') => {
                    chars.next();
                    out.push('\u{a0}');
                }
                _ => out.push('\\'),
            },
            ASS_OPEN_BRACE => out.push('{'),
            ASS_CLOSE_BRACE => out.push('}'),
            other => out.push(other),
        }
    }
    out
}

fn time_units(seconds: f64, per_second: f64) -> u64 {
    if seconds.is_finite() && seconds > 0.0 {
        (seconds * per_second).round() as u64
    } else {
        0
    }
}

/// A cue's start and end in `per_second` units, the end clamped to the start after rounding.
fn cue_units(cue: &SubtitleCue, per_second: f64) -> (u64, u64) {
    let start = time_units(cue.start_seconds, per_second);
    (start, time_units(cue.end_seconds, per_second).max(start))
}

fn clock_ms(ms: u64, separator: char) -> String {
    let (hours, minutes, seconds) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
    format!(
        "{hours:02}:{minutes:02}:{seconds:02}{separator}{:03}",
        ms % 1000
    )
}

/// Cue text for SRT and WebVTT: a blank line would end the cue and `-->` would read as a timing line.
fn block_text(text: &str) -> String {
    text.lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .map(|line| line.replace("-->", "->"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn write_srt(cues: &[&SubtitleCue]) -> String {
    let mut out = String::new();
    for (index, cue) in cues.iter().enumerate() {
        let (start, end) = cue_units(cue, 1000.0);
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            index + 1,
            clock_ms(start, ','),
            clock_ms(end, ','),
            block_text(&cue.text)
        ));
    }
    out
}

fn vtt_escape_line(line: &str) -> String {
    let sanitized = line.replace("-->", "->");
    let mut out = String::with_capacity(sanitized.len());
    for ch in sanitized.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            other => out.push(other),
        }
    }
    out
}

fn vtt_block_text(text: &str) -> String {
    text.lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .map(vtt_escape_line)
        .collect::<Vec<_>>()
        .join("\n")
}

fn write_vtt(cues: &[&SubtitleCue]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for cue in cues {
        let (start, end) = cue_units(cue, 1000.0);
        out.push_str(&format!(
            "{} --> {}\n{}\n\n",
            clock_ms(start, '.'),
            clock_ms(end, '.'),
            vtt_block_text(&cue.text)
        ));
    }
    out
}

const ASS_HEADER: &str = "[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080
WrapStyle: 0
ScaledBorderAndShadow: yes

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,64,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,3,0,2,60,60,50,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
";

fn clock_cs(cs: u64) -> String {
    let (hours, minutes, seconds) = (cs / 360_000, cs / 6000 % 60, cs / 100 % 60);
    format!("{hours}:{minutes:02}:{seconds:02}.{:02}", cs % 100)
}

fn ass_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\r' => {}
            '\n' => out.push_str("\\N"),
            '{' => out.push(ASS_OPEN_BRACE),
            '}' => out.push(ASS_CLOSE_BRACE),
            other => out.push(other),
        }
    }
    out
}

fn write_ass(cues: &[&SubtitleCue]) -> String {
    let mut out = String::from(ASS_HEADER);
    for cue in cues {
        let (start, end) = cue_units(cue, 100.0);
        out.push_str(&format!(
            "Dialogue: 0,{},{},Default,,0,0,0,,{}\n",
            clock_cs(start),
            clock_cs(end),
            ass_text(&cue.text)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(start_seconds: f64, end_seconds: f64, text: &str) -> SubtitleCue {
        SubtitleCue {
            id: None,
            start_seconds,
            end_seconds,
            text: text.to_owned(),
        }
    }

    fn line_of(
        result: Result<Vec<SubtitleCue>, SubtitleParseError>,
    ) -> (usize, SubtitleParseErrorKind) {
        let error = result.expect_err("the file is malformed");
        (error.line, error.kind)
    }

    #[test]
    fn extensions_name_formats_in_any_case() {
        assert_eq!(
            SubtitleFormat::from_extension("SRT"),
            Some(SubtitleFormat::Srt)
        );
        assert_eq!(
            SubtitleFormat::from_extension(".vtt"),
            Some(SubtitleFormat::Vtt)
        );
        assert_eq!(
            SubtitleFormat::from_extension("Ass"),
            Some(SubtitleFormat::Ass)
        );
        assert_eq!(
            SubtitleFormat::from_extension("ssa"),
            Some(SubtitleFormat::Ass)
        );
        assert_eq!(SubtitleFormat::from_extension("txt"), None);
        for format in [
            SubtitleFormat::Srt,
            SubtitleFormat::Vtt,
            SubtitleFormat::Ass,
        ] {
            assert_eq!(
                SubtitleFormat::from_extension(format.extension()),
                Some(format)
            );
        }
    }

    #[test]
    fn srt_round_trip_keeps_millisecond_cues() {
        let cues = vec![
            cue(3725.007, 3727.5, "Past the first hour"),
            cue(0.0, 1.25, "Hello"),
            cue(1.5, 4.321, "Two lines\n<i>second line</i>"),
        ];
        let written = write_subtitles(SubtitleFormat::Srt, &cues);
        assert!(written.starts_with("1\n00:00:00,000 --> 00:00:01,250\nHello\n\n2\n"));
        assert!(written.contains("3\n01:02:05,007 --> 01:02:07,500\n"));
        assert!(!written.contains('\r'));
        let mut sorted = cues.clone();
        sorted.sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));
        assert_eq!(parse_subtitles(SubtitleFormat::Srt, &written), Ok(sorted));
    }

    #[test]
    fn vtt_round_trip_keeps_millisecond_cues() {
        let cues = vec![
            cue(0.04, 2.0, "First"),
            cue(2.5, 5.999, "Second\nwith a <b>bold</b> line"),
            cue(4000.123, 4001.0, "Late"),
        ];
        let written = write_subtitles(SubtitleFormat::Vtt, &cues);
        assert!(written.starts_with("WEBVTT\n\n00:00:00.040 --> 00:00:02.000\nFirst\n\n"));
        assert_eq!(parse_subtitles(SubtitleFormat::Vtt, &written), Ok(cues));
    }

    #[test]
    fn ass_round_trip_keeps_centisecond_cues() {
        let cues = vec![
            cue(0.5, 1.75, "Commas, inside, the text"),
            cue(2.0, 3.0, "Braces {not an override} and a lone {"),
            cue(36_000.01, 36_002.99, "Ten hours in\nsecond line"),
        ];
        let written = write_subtitles(SubtitleFormat::Ass, &cues);
        assert!(written.starts_with("[Script Info]\n"));
        assert!(written.contains("PlayResX: 1920\nPlayResY: 1080\n"));
        assert!(written.contains("Style: Default,"));
        assert!(written.contains(
            "Dialogue: 0,10:00:00.01,10:00:02.99,Default,,0,0,0,,Ten hours in\\Nsecond line\n"
        ));
        assert!(!written.contains("{not"));
        assert_eq!(parse_subtitles(SubtitleFormat::Ass, &written), Ok(cues));
    }

    #[test]
    fn srt_tolerates_bom_crlf_garbled_indices_and_extra_blank_lines() {
        let file = "\u{feff}1\r\n00:00:01,000 --> 00:00:02,500\r\nFirst line\r\nsecond line\r\n\r\n\r\n\r\n\
                    x7\r\n00:00:03,000 --> 00:00:04,000 X1:10 X2:100 Y1:10 Y2:50\r\nGarbled index\r\n\r\n\
                    00:00:05,000 --> 00:00:06,000\r\nNo index\r\n\
                    4\r\n00:00:07.5 --> 00:00:08,25\r\nNo blank line before me\r\n";
        assert_eq!(
            parse_subtitles(SubtitleFormat::Srt, file),
            Ok(vec![
                cue(1.0, 2.5, "First line\nsecond line"),
                cue(3.0, 4.0, "Garbled index"),
                cue(5.0, 6.0, "No index"),
                cue(7.5, 8.25, "No blank line before me"),
            ])
        );
    }

    #[test]
    fn srt_cues_come_back_sorted_and_never_end_before_they_start() {
        let file = "1\n00:00:10,000 --> 00:00:11,000\nLater\n\n2\n00:00:02,000 --> 00:00:01,000\nEarlier\n";
        assert_eq!(
            parse_subtitles(SubtitleFormat::Srt, file),
            Ok(vec![cue(2.0, 2.0, "Earlier"), cue(10.0, 11.0, "Later")])
        );
    }

    #[test]
    fn vtt_reads_header_text_identifiers_short_times_and_skips_note_style_region() {
        let file = "\u{feff}WEBVTT - captions for a test clip\nKind: captions\nLanguage: en\n\n\
                    NOTE this block is a comment\nspanning two lines\n\n\
                    STYLE\n::cue { color: yellow }\n\n\
                    REGION\nid:fred width:40%\n\n\
                    intro\n00:01.000 --> 00:02.500 align:start line:10%\nShort times\n\n\
                    00:00:03.000 --> 00:00:04.000\nNo identifier\nTwo lines\n\n\n\
                    42\r\n01:00:00.000 --> 01:00:01.000\r\nNumeric identifier and CRLF\r\n";
        assert_eq!(
            parse_subtitles(SubtitleFormat::Vtt, file),
            Ok(vec![
                cue(1.0, 2.5, "Short times"),
                cue(3.0, 4.0, "No identifier\nTwo lines"),
                cue(3600.0, 3601.0, "Numeric identifier and CRLF"),
            ])
        );
    }

    #[test]
    fn ass_reads_dialogue_by_its_format_order() {
        let file = "[Script Info]\nTitle: Sample\nScriptType: v4.00+\n\n\
                    [V4+ Styles]\nFormat: Name, Fontname, Fontsize\nStyle: Default,Arial,20\n\n\
                    [Events]\nformat: Layer, Style, Name, Start, End, MarginL, MarginR, MarginV, Effect, Text\n\
                    Comment: 0,Default,,0:00:00.00,0:00:09.00,0,0,0,,Not a cue\n\
                    Dialogue: 0,Default,,0:00:05.00,0:00:06.50,0,0,0,,{\\an8}Top, with {\\i1}italics{\\i0}\\Nand a break\n\
                    Dialogue: 1,Default,Speaker,0:00:01.10,0:00:02.20,0,0,0,,soft\\nbreak and\\hspace\n";
        assert_eq!(
            parse_subtitles(SubtitleFormat::Ass, file),
            Ok(vec![
                cue(1.1, 2.2, "soft\nbreak and\u{a0}space"),
                cue(5.0, 6.5, "Top, with italics\nand a break"),
            ])
        );
    }

    #[test]
    fn ssa_v4_styles_with_marked_field_parses() {
        let file = "[Script Info]\nScriptType: v4.00\n\n\
                    [V4 Styles]\nFormat: Name, Fontname\nStyle: Default,Arial\n\n\
                    [Events]\nFormat: Marked, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                    Dialogue: Marked=0,0:00:00.50,0:00:01.00,Default,NTP,0000,0000,0000,!Effect,Legacy line\n";
        assert_eq!(
            parse_subtitles(SubtitleFormat::Ass, file),
            Ok(vec![cue(0.5, 1.0, "Legacy line")])
        );
    }

    #[test]
    fn srt_to_ass_to_vtt_keeps_times_and_text() {
        let srt = "1\n00:00:01,234 --> 00:00:02,345\nFirst, with a comma\n\n\
                   2\n00:01:00,005 --> 00:01:03,999\nTwo\nlines\n";
        let from_srt = parse_subtitles(SubtitleFormat::Srt, srt).expect("valid SRT");
        let ass = write_subtitles(SubtitleFormat::Ass, &from_srt);
        let from_ass = parse_subtitles(SubtitleFormat::Ass, &ass).expect("valid ASS");
        let vtt = write_subtitles(SubtitleFormat::Vtt, &from_ass);
        let from_vtt = parse_subtitles(SubtitleFormat::Vtt, &vtt).expect("valid WebVTT");
        assert_eq!(from_vtt.len(), from_srt.len());
        for (original, converted) in from_srt.iter().zip(&from_vtt) {
            assert!((original.start_seconds - converted.start_seconds).abs() <= 0.01);
            assert!((original.end_seconds - converted.end_seconds).abs() <= 0.01);
            assert_eq!(original.text, converted.text);
        }
    }

    #[test]
    fn writers_round_clamp_and_never_go_negative() {
        let cues = vec![
            cue(-3.0, f64::NAN, "Negative start, no end"),
            cue(1.2344, 1.2346, "Rounds"),
            cue(5.0, 4.0, "Ends before it starts"),
        ];
        let srt = write_subtitles(SubtitleFormat::Srt, &cues);
        assert!(srt.contains("00:00:00,000 --> 00:00:00,000\nNegative start, no end"));
        assert!(srt.contains("00:00:01,234 --> 00:00:01,235\nRounds"));
        assert!(srt.contains("00:00:05,000 --> 00:00:05,000\nEnds before it starts"));
        let ass = write_subtitles(SubtitleFormat::Ass, &cues);
        assert!(ass.contains("0,0:00:01.23,0:00:01.23,"));
        assert!(ass.contains("0,0:00:05.00,0:00:05.00,"));
    }

    #[test]
    fn srt_and_vtt_writers_keep_a_cue_in_one_block() {
        let cues = vec![
            cue(0.0, 1.0, "Above\n\n  \nbelow --> arrow"),
            cue(2.0, 3.0, "Next"),
        ];
        for format in [SubtitleFormat::Srt, SubtitleFormat::Vtt] {
            let written = write_subtitles(format, &cues);
            assert_eq!(
                parse_subtitles(format, &written),
                Ok(vec![
                    cue(0.0, 1.0, "Above\nbelow -> arrow"),
                    cue(2.0, 3.0, "Next")
                ])
            );
        }
    }

    #[test]
    fn bad_timestamps_report_their_line() {
        let srt =
            "1\n00:00:01,000 --> 00:00:02,000\nFine\n\n2\n00:00:0x,000 --> 00:00:04,000\nBroken\n";
        assert_eq!(
            line_of(parse_subtitles(SubtitleFormat::Srt, srt)),
            (
                6,
                SubtitleParseErrorKind::BadTimestamp("00:00:0x,000".into())
            )
        );
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:61:00.000\nMinutes out of range\n";
        assert_eq!(
            line_of(parse_subtitles(SubtitleFormat::Vtt, vtt)),
            (
                3,
                SubtitleParseErrorKind::BadTimestamp("00:61:00.000".into())
            )
        );
        let ass = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                   Dialogue: 0,0:00:01.00,soon,Default,,0,0,0,,Text\n";
        assert_eq!(
            line_of(parse_subtitles(SubtitleFormat::Ass, ass)),
            (3, SubtitleParseErrorKind::BadTimestamp("soon".into()))
        );
        let error = parse_subtitles(SubtitleFormat::Srt, srt).expect_err("malformed");
        assert_eq!(error.to_string(), "line 6: bad timestamp `00:00:0x,000`");
    }

    #[test]
    fn malformed_headers_and_events_are_rejected() {
        assert_eq!(
            line_of(parse_subtitles(
                SubtitleFormat::Vtt,
                "1\n00:00:01.000 --> 00:00:02.000\nNo header\n"
            )),
            (1, SubtitleParseErrorKind::MissingVttHeader)
        );
        assert_eq!(
            line_of(parse_subtitles(SubtitleFormat::Vtt, "WEBVTTX\n")),
            (1, SubtitleParseErrorKind::MissingVttHeader)
        );
        let no_text = "[Events]\nFormat: Layer, Start, End, Style\n";
        assert_eq!(
            line_of(parse_subtitles(SubtitleFormat::Ass, no_text)),
            (2, SubtitleParseErrorKind::MissingAssField("Text"))
        );
        let short =
            "[Events]\nFormat: Layer, Start, End, Style, Text\nDialogue: 0,0:00:01.00,0:00:02.00\n";
        assert_eq!(
            line_of(parse_subtitles(SubtitleFormat::Ass, short)),
            (
                3,
                SubtitleParseErrorKind::ShortAssDialogue {
                    expected: 5,
                    found: 3
                }
            )
        );
    }

    #[test]
    fn vtt_writer_escapes_ampersand_and_less_than_and_round_trips() {
        let cues = vec![
            cue(0.0, 1.5, "Rock & Roll < 100%"),
            cue(2.0, 3.0, "Already &lt;escaped&amp;"),
        ];
        let written = write_subtitles(SubtitleFormat::Vtt, &cues);
        assert!(written.contains("Rock &amp; Roll &lt; 100%\n"));
        assert!(written.contains("Already &amp;lt;escaped&amp;amp;\n"));
        assert_eq!(parse_subtitles(SubtitleFormat::Vtt, &written), Ok(cues));
    }

    #[test]
    fn caption_import_decodes_utf8_bom_utf16_le_be_and_windows_1252() {
        let srt_utf8 = "1\n00:00:01,000 --> 00:00:02,000\nCafé €5…\n";
        let expected = vec![cue(1.0, 2.0, "Café €5…")];

        // UTF-8 with BOM
        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice(srt_utf8.as_bytes());
        assert_eq!(
            parse_subtitles_bytes(SubtitleFormat::Srt, &with_bom),
            Ok(expected.clone())
        );

        // UTF-16 LE with BOM
        let mut utf16_le = vec![0xFF, 0xFE];
        for unit in srt_utf8.encode_utf16() {
            utf16_le.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(
            parse_subtitles_bytes(SubtitleFormat::Srt, &utf16_le),
            Ok(expected.clone())
        );

        // UTF-16 BE with BOM
        let mut utf16_be = vec![0xFE, 0xFF];
        for unit in srt_utf8.encode_utf16() {
            utf16_be.extend_from_slice(&unit.to_be_bytes());
        }
        assert_eq!(
            parse_subtitles_bytes(SubtitleFormat::Srt, &utf16_be),
            Ok(expected.clone())
        );

        // Windows-1252: é = 0xE9, € = 0x80, … = 0x85, “ = 0x93, ” = 0x94
        let mut cp1252 = b"1\r\n00:00:01,000 --> 00:00:02,000\r\nCaf".to_vec();
        cp1252.extend_from_slice(&[0xE9, b' ', 0x80, b'5', 0x85, b' ', 0x93, b'o', b'k', 0x94]);
        cp1252.extend_from_slice(b"\r\n");
        assert_eq!(
            parse_subtitles_bytes(SubtitleFormat::Srt, &cp1252),
            Ok(vec![cue(1.0, 2.0, "Café €5… “ok”")])
        );
    }
}
