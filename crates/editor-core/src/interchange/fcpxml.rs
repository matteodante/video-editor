//! Final Cut Pro XML 1.10 (`.fcpxml`) reader and writer targeting Apple's published FCPXML 1.10 DTD.
//!
//! Includes a pure-Rust, iterative, bounds-checked XML parser (no recursion stack overflow, no
//! external DTD/entity expansion) and rational time arithmetic for frame-exact round-tripping.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use num_integer::Integer;

use crate::project::types::{Content, Project};
use crate::time::{Rate, to_rate};
use crate::transitions::portions;

use super::{
    DEFAULT_FPS, DEFAULT_HEIGHT, DEFAULT_WIDTH, ImportedProject, InterchangeError,
    InterchangeFormat, InterchangeOptions, InterchangeResult, InterchangeWarning, ProjectBuilder,
    TimelineMarker, basename_of, clamp_speed_with_warning, file_url_to_path,
    map_transition_presentation, partition_project_tracks, path_to_file_url, rate_to_f64,
    sanitize_fps, warn_unrepresented_project_features,
};

const MAX_XML_DEPTH: usize = 64;
const MAX_XML_NODES: usize = 250_000;
const MAX_XML_ATTRS_PER_NODE: usize = 128;

// ---------------------------------------------------------------------------
// Exact Rational Seconds for FCPXML (`"1001/30000s"`, `"120/30s"`, `"0s"`, etc.)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RationalSec {
    num: i128,
    den: i128,
}

impl RationalSec {
    const ZERO: Self = Self { num: 0, den: 1 };

    fn new(num: i128, den: i128) -> Self {
        if den == 0 || num == i128::MIN || den == i128::MIN {
            return Self::ZERO;
        }
        let (n, d) = if den < 0 { (-num, -den) } else { (num, den) };
        let g = n.gcd(&d);
        if g == 0 {
            Self::ZERO
        } else {
            Self {
                num: n / g,
                den: d / g,
            }
        }
    }

    fn from_frames(frames: i64, rate: Rate) -> Self {
        let r = rate.normalized();
        Self::new(i128::from(frames) * i128::from(r.den), i128::from(r.num))
    }

    fn from_seconds_f64(seconds: f64, rate: Rate) -> Self {
        if !seconds.is_finite() || seconds <= 0.0 {
            return Self::ZERO;
        }
        let r = rate.normalized();
        let frames = (seconds * r.num as f64 / r.den as f64).round() as i64;
        if frames > 0 {
            Self::from_frames(frames, r)
        } else {
            Self::new((seconds * 48_000.0).round() as i128, 48_000)
        }
    }

    fn to_frames(self, rate: Rate) -> i64 {
        let r = rate.normalized();
        let num = self.num.saturating_mul(i128::from(r.num));
        let den = self.den.saturating_mul(i128::from(r.den));
        if den == 0 {
            return 0;
        }
        // Round to nearest integer frame
        let half = den / 2;
        let rounded = if num >= 0 {
            (num.saturating_add(half)) / den
        } else {
            (num.saturating_sub(half)) / den
        };
        rounded.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
    }

    fn to_seconds_f64(self) -> f64 {
        if self.den == 0 {
            0.0
        } else {
            self.num as f64 / self.den as f64
        }
    }

    fn sub(self, rhs: Self) -> Self {
        Self::new(
            self.num
                .saturating_mul(rhs.den)
                .saturating_sub(rhs.num.saturating_mul(self.den)),
            self.den.saturating_mul(rhs.den),
        )
    }

    fn add(self, rhs: Self) -> Self {
        Self::new(
            self.num
                .saturating_mul(rhs.den)
                .saturating_add(rhs.num.saturating_mul(self.den)),
            self.den.saturating_mul(rhs.den),
        )
    }

    fn format_fcpxml(self) -> String {
        if self.num == 0 {
            "0s".to_owned()
        } else if self.den == 1 {
            format!("{}s", self.num)
        } else {
            format!("{}/{}s", self.num, self.den)
        }
    }

    fn parse_fcpxml(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let body = trimmed.strip_suffix('s').unwrap_or(trimmed).trim();
        if body.is_empty() {
            return None;
        }
        if let Some((n_str, d_str)) = body.split_once('/') {
            let num: i128 = n_str.trim().parse().ok()?;
            let den: i128 = d_str.trim().parse().ok()?;
            if den <= 0 || num == i128::MIN || den == i128::MIN {
                return None;
            }
            Some(Self::new(num, den))
        } else if let Ok(whole) = body.parse::<i128>() {
            if whole == i128::MIN {
                return None;
            }
            Some(Self::new(whole, 1))
        } else {
            let dec: f64 = body.parse().ok()?;
            if !dec.is_finite() {
                return None;
            }
            let scaled = (dec * 1_000_000.0).round();
            if !scaled.is_finite() || scaled <= (i128::MIN as f64) || scaled >= (i128::MAX as f64) {
                return None;
            }
            let num = scaled as i128;
            if num == i128::MIN {
                return None;
            }
            Some(Self::new(num, 1_000_000))
        }
    }
}

fn format_frames_fcpxml(frames: i64, rate: Rate) -> String {
    if frames == 0 {
        return "0s".to_owned();
    }
    let r = rate.normalized();
    let num = i128::from(frames) * i128::from(r.den);
    let den = i128::from(r.num);
    if den == 1 {
        format!("{num}s")
    } else {
        format!("{num}/{den}s")
    }
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            other => out.push(other),
        }
    }
    out
}

fn xml_unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let Some(semi) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                if let Some(ch) = u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    out.push(ch);
                }
            }
            _ if entity.starts_with('#') => {
                if let Some(ch) = entity[1..].parse::<u32>().ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            _ => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------------------
// Bounded Pure-Rust Iterative XML Parser
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct XmlElement {
    name: String,
    attrs: BTreeMap<String, String>,
    children: Vec<XmlElement>,
    text: String,
}

impl XmlElement {
    fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.get(key).map(String::as_str)
    }

    fn child(&self, name: &str) -> Option<&XmlElement> {
        self.children.iter().find(|c| c.name == name)
    }
}

fn parse_xml(input: &str) -> Result<XmlElement, InterchangeError> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut pos = 0usize;
    let mut stack: Vec<XmlElement> = Vec::new();
    let mut root: Option<XmlElement> = None;
    let mut node_count = 0usize;

    // Strip UTF-8 BOM if present
    if input.starts_with('\u{feff}') {
        pos = 3;
    }

    while pos < len {
        // Find next '<'
        let text_start = pos;
        while pos < len && bytes[pos] != b'<' {
            pos += 1;
        }
        if pos > text_start
            && let Some(top) = stack.last_mut()
        {
            let slice = &input[text_start..pos];
            if !slice.trim().is_empty() {
                top.text.push_str(&xml_unescape(slice));
            }
        }
        if pos >= len {
            break;
        }
        // We are at '<'
        pos += 1;
        if pos >= len {
            return Err(InterchangeError::new(
                InterchangeFormat::Fcpxml,
                "unexpected end of XML after `<`",
            ));
        }

        // Processing instruction `<?...?>`
        if bytes[pos] == b'?' {
            let rest = &input[pos + 1..];
            let Some(end) = rest.find("?>") else {
                return Err(InterchangeError::new(
                    InterchangeFormat::Fcpxml,
                    "unterminated XML processing instruction",
                ));
            };
            pos += 1 + end + 2;
            continue;
        }

        // Comment `<!--...-->`, CDATA `<![CDATA[...]]>`, or DOCTYPE `<!DOCTYPE ...>`
        if bytes[pos] == b'!' {
            let rest = &input[pos + 1..];
            if let Some(after_comment) = rest.strip_prefix("--") {
                let Some(end) = after_comment.find("-->") else {
                    return Err(InterchangeError::new(
                        InterchangeFormat::Fcpxml,
                        "unterminated XML comment",
                    ));
                };
                pos += 1 + 2 + end + 3;
                continue;
            }
            if let Some(after_cdata) = rest.strip_prefix("[CDATA[") {
                let Some(end) = after_cdata.find("]]>") else {
                    return Err(InterchangeError::new(
                        InterchangeFormat::Fcpxml,
                        "unterminated CDATA section",
                    ));
                };
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&after_cdata[..end]);
                }
                pos += 1 + 7 + end + 3;
                continue;
            }
            // DOCTYPE or other declaration: scan to matching '>' (handling internal `[...]`)
            let mut bracket_depth = 0usize;
            let mut in_quote: Option<u8> = None;
            let mut found = false;
            pos += 1;
            while pos < len {
                let b = bytes[pos];
                pos += 1;
                if let Some(q) = in_quote {
                    if b == q {
                        in_quote = None;
                    }
                    continue;
                }
                match b {
                    b'"' | b'\'' => in_quote = Some(b),
                    b'[' => bracket_depth += 1,
                    b']' => bracket_depth = bracket_depth.saturating_sub(1),
                    b'>' if bracket_depth == 0 => {
                        found = true;
                        break;
                    }
                    _ => {}
                }
            }
            if !found {
                return Err(InterchangeError::new(
                    InterchangeFormat::Fcpxml,
                    "unterminated XML declaration",
                ));
            }
            continue;
        }

        // Closing tag `</name>`
        if bytes[pos] == b'/' {
            pos += 1;
            while pos < len && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            let name_start = pos;
            while pos < len && !bytes[pos].is_ascii_whitespace() && bytes[pos] != b'>' {
                pos += 1;
            }
            let close_name = &input[name_start..pos];
            while pos < len && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos >= len || bytes[pos] != b'>' {
                return Err(InterchangeError::new(
                    InterchangeFormat::Fcpxml,
                    format!("malformed closing tag `</{close_name}`"),
                ));
            }
            pos += 1;
            let Some(elem) = stack.pop() else {
                return Err(InterchangeError::new(
                    InterchangeFormat::Fcpxml,
                    format!("unexpected closing tag `</{close_name}>`"),
                ));
            };
            if elem.name != close_name {
                return Err(InterchangeError::new(
                    InterchangeFormat::Fcpxml,
                    format!(
                        "mismatched closing tag `</{close_name}>` (expected `</{}>`)",
                        elem.name
                    ),
                ));
            }
            if let Some(parent) = stack.last_mut() {
                parent.children.push(elem);
            } else {
                root = Some(elem);
            }
            continue;
        }

        // Opening tag `<name attr="val" ...>` or self-closing `<name .../>`
        let name_start = pos;
        while pos < len
            && !bytes[pos].is_ascii_whitespace()
            && bytes[pos] != b'>'
            && bytes[pos] != b'/'
        {
            pos += 1;
        }
        let tag_name = &input[name_start..pos];
        if tag_name.is_empty() {
            return Err(InterchangeError::new(
                InterchangeFormat::Fcpxml,
                "empty XML tag name",
            ));
        }
        node_count += 1;
        if node_count > MAX_XML_NODES {
            return Err(InterchangeError::new(
                InterchangeFormat::Fcpxml,
                format!("XML element count exceeds limit ({MAX_XML_NODES})"),
            ));
        }

        let mut attrs = BTreeMap::new();
        let mut self_closing = false;
        loop {
            while pos < len && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos >= len {
                return Err(InterchangeError::new(
                    InterchangeFormat::Fcpxml,
                    format!("unterminated opening tag `<{tag_name}`"),
                ));
            }
            if bytes[pos] == b'>' {
                pos += 1;
                break;
            }
            if bytes[pos] == b'/' {
                pos += 1;
                if pos >= len || bytes[pos] != b'>' {
                    return Err(InterchangeError::new(
                        InterchangeFormat::Fcpxml,
                        format!("expected `/>` in tag `<{tag_name}`"),
                    ));
                }
                pos += 1;
                self_closing = true;
                break;
            }
            let attr_start = pos;
            while pos < len
                && !bytes[pos].is_ascii_whitespace()
                && bytes[pos] != b'='
                && bytes[pos] != b'>'
                && bytes[pos] != b'/'
            {
                pos += 1;
            }
            let attr_name = &input[attr_start..pos];
            if attr_name.is_empty() {
                return Err(InterchangeError::new(
                    InterchangeFormat::Fcpxml,
                    format!("malformed attribute in `<{tag_name}`"),
                ));
            }
            while pos < len && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos >= len || bytes[pos] != b'=' {
                return Err(InterchangeError::new(
                    InterchangeFormat::Fcpxml,
                    format!("missing `=` for attribute `{attr_name}` in `<{tag_name}`"),
                ));
            }
            pos += 1;
            while pos < len && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos >= len || (bytes[pos] != b'"' && bytes[pos] != b'\'') {
                return Err(InterchangeError::new(
                    InterchangeFormat::Fcpxml,
                    format!("unquoted attribute `{attr_name}` in `<{tag_name}`"),
                ));
            }
            let quote = bytes[pos];
            pos += 1;
            let val_start = pos;
            while pos < len && bytes[pos] != quote {
                pos += 1;
            }
            if pos >= len {
                return Err(InterchangeError::new(
                    InterchangeFormat::Fcpxml,
                    format!("unterminated attribute value for `{attr_name}`"),
                ));
            }
            let raw_val = &input[val_start..pos];
            pos += 1;
            if attrs.len() >= MAX_XML_ATTRS_PER_NODE {
                return Err(InterchangeError::new(
                    InterchangeFormat::Fcpxml,
                    format!("too many attributes on `<{tag_name}>`"),
                ));
            }
            attrs.insert(attr_name.to_owned(), xml_unescape(raw_val));
        }

        let elem = XmlElement {
            name: tag_name.to_owned(),
            attrs,
            children: Vec::new(),
            text: String::new(),
        };

        if self_closing {
            if let Some(parent) = stack.last_mut() {
                parent.children.push(elem);
            } else {
                root = Some(elem);
            }
        } else {
            if stack.len() >= MAX_XML_DEPTH {
                return Err(InterchangeError::new(
                    InterchangeFormat::Fcpxml,
                    format!("XML nesting depth exceeds limit ({MAX_XML_DEPTH})"),
                ));
            }
            stack.push(elem);
        }
    }

    if let Some(unclosed) = stack.last() {
        return Err(InterchangeError::new(
            InterchangeFormat::Fcpxml,
            format!("unclosed XML tag `<{}>`", unclosed.name),
        ));
    }

    root.ok_or_else(|| InterchangeError::new(InterchangeFormat::Fcpxml, "empty XML document"))
}

// ---------------------------------------------------------------------------
// FCPXML 1.10 Export
// ---------------------------------------------------------------------------

struct SpineAnchor {
    tl_start: i64,
    tl_end: i64,
    src_start: RationalSec,
    is_gap: bool,
    clip_id: Option<String>,
    media_ref: Option<String>,
    source_rate: Rate,
    speed: f64,
    volume_db: f64,
    fade_in_sec: f64,
    fade_out_sec: f64,
    embedded_muted: bool,
    connected_xml: Vec<String>,
    markers_xml: Vec<String>,
    /// Transition immediately preceding this anchor on the primary storyline.
    preceding_transition: Option<(String, String, i64, i64)>, // (effect_ref, name, offset_frames, duration_frames)
}

fn format_fcpxml_db(db: f64) -> String {
    if (db - db.round()).abs() < 1e-4 {
        format!("{}dB", db.round() as i64)
    } else {
        format!("{db:.2}dB")
    }
}

fn parse_fcpxml_db(raw: &str) -> Option<f64> {
    let body = raw
        .trim()
        .strip_suffix("dB")
        .or_else(|| raw.trim().strip_suffix("db"))
        .unwrap_or(raw.trim())
        .trim();
    body.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Exports a [`Project`] to an Apple FCPXML 1.10 document string.
pub fn export_fcpxml(
    project: &Project,
    options: &InterchangeOptions,
) -> Result<InterchangeResult<String>, InterchangeError> {
    let mut warnings = Vec::new();
    warn_unrepresented_project_features(project, InterchangeFormat::Fcpxml, &mut warnings);

    let fps = sanitize_fps(project.fps);
    let proj_rate = to_rate(fps);
    let seq_name = options
        .name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Timeline".to_owned());

    let (video_tracks, audio_tracks) = partition_project_tracks(project);

    // Collect media assets and transition effects in deterministic sorted order.
    let mut media_ids: Vec<String> = Vec::new();
    let mut media_ref_map: HashMap<String, String> = HashMap::new();
    let mut register_asset = |media_id: &str| -> String {
        if let Some(existing) = media_ref_map.get(media_id) {
            return existing.clone();
        }
        let ref_id = format!("r{}", media_ids.len() + 2);
        media_ids.push(media_id.to_owned());
        media_ref_map.insert(media_id.to_owned(), ref_id.clone());
        ref_id
    };

    for l in &project.timeline.layers {
        match &l.content {
            Content::Video { media_id, .. } | Content::Image { media_id, .. } => {
                register_asset(media_id);
            }
            _ => {}
        }
    }
    for a in &project.timeline.audio {
        register_asset(&a.media_id);
    }

    let mut effect_ref_map: HashMap<String, String> = HashMap::new();
    let mut effect_defs: Vec<(String, String)> = Vec::new();
    for tr in &project.timeline.transitions {
        if !effect_ref_map.contains_key(&tr.presentation) {
            let id = format!("r_fx_{}", effect_defs.len() + 1);
            effect_ref_map.insert(tr.presentation.clone(), id.clone());
            effect_defs.push((id, tr.presentation.clone()));
        }
    }

    // Build primary storyline (video track 0) as spine anchors.
    let mut anchors: Vec<SpineAnchor> = Vec::new();
    let mut exported_transition_ids: HashSet<&str> = HashSet::new();
    if let Some(primary) = video_tracks.first() {
        let mut layers: Vec<_> = project
            .timeline
            .layers
            .iter()
            .filter(|l| {
                l.track_id == primary.id
                    && matches!(l.content, Content::Video { .. } | Content::Image { .. })
            })
            .collect();
        layers.sort_by_key(|l| l.from);

        let mut cursor = 0i64;
        let mut prev_clip_id: Option<&str> = None;

        for layer in layers {
            let start = layer.from.max(0);
            if start > cursor {
                anchors.push(SpineAnchor {
                    tl_start: cursor,
                    tl_end: start,
                    src_start: RationalSec::ZERO,
                    is_gap: true,
                    clip_id: None,
                    media_ref: None,
                    source_rate: proj_rate,
                    speed: 1.0,
                    volume_db: 0.0,
                    fade_in_sec: 0.0,
                    fade_out_sec: 0.0,
                    embedded_muted: true,
                    connected_xml: Vec::new(),
                    markers_xml: Vec::new(),
                    preceding_transition: None,
                });
            } else if start < cursor {
                warnings.push(InterchangeWarning::warning(
                    "overlapping_clips",
                    Some(primary.id.clone()),
                    Some(layer.id.clone()),
                    format!(
                        "clip `{}` starts at frame {start} before previous clip end {cursor}; clamped in FCPXML spine",
                        layer.id
                    ),
                ));
            }
            let eff_start = start.max(cursor);

            let mut preceding_tr = None;
            if let Some(prev_id) = prev_clip_id
                && let Some(tr) = project.timeline.transitions.iter().find(|t| {
                    t.track_id == primary.id
                        && t.left_clip_id == prev_id
                        && t.right_clip_id == layer.id
                })
            {
                let (lp, rp) = portions(tr.duration_in_frames, tr.alignment);
                let tr_dur = (lp + rp).round().max(1.0) as i64;
                let tr_offset = eff_start.saturating_sub(lp.round() as i64).max(0);
                let fx_ref = effect_ref_map
                    .get(&tr.presentation)
                    .cloned()
                    .unwrap_or_else(|| "r_fx_1".to_owned());
                exported_transition_ids.insert(tr.id.as_str());
                preceding_tr = Some((fx_ref, tr.presentation.clone(), tr_offset, tr_dur));
            }

            let dur = layer.duration_in_frames.max(1);
            let (media_ref, src_rate, src_start, speed, volume_db, fade_in, fade_out, muted) =
                match &layer.content {
                    Content::Video {
                        media_id,
                        clip,
                        embedded_audio,
                        ..
                    } => {
                        let sr = to_rate(sanitize_fps(clip.source_fps.unwrap_or(fps)));
                        let sp = clip
                            .timing
                            .speed
                            .filter(|s| s.is_finite() && *s > 0.0)
                            .unwrap_or(1.0);
                        let ss = RationalSec::from_frames(
                            clip.span_source_start.round().max(0.0) as i64,
                            sr,
                        );
                        if clip.timing.speed_curve.is_some() {
                            warnings.push(InterchangeWarning::warning(
                                "speed_ramp_approximated",
                                Some(primary.id.clone()),
                                Some(layer.id.clone()),
                                format!(
                                    "clip `{}` uses a variable speed curve; exported as linear timeMap",
                                    layer.id
                                ),
                            ));
                        }
                        if !project.media.contains_key(media_id) {
                            warnings.push(InterchangeWarning::warning(
                                "missing_media_reference",
                                Some(primary.id.clone()),
                                Some(layer.id.clone()),
                                format!("media `{media_id}` has no resolved file path"),
                            ));
                        }
                        (
                            media_ref_map.get(media_id).cloned(),
                            sr,
                            ss,
                            sp,
                            embedded_audio.volume,
                            embedded_audio.fade_in.0,
                            embedded_audio.fade_out.0,
                            embedded_audio.muted,
                        )
                    }
                    Content::Image { media_id, .. } => (
                        media_ref_map.get(media_id).cloned(),
                        proj_rate,
                        RationalSec::ZERO,
                        1.0,
                        0.0,
                        0.0,
                        0.0,
                        true,
                    ),
                    _ => continue,
                };

            anchors.push(SpineAnchor {
                tl_start: eff_start,
                tl_end: eff_start.saturating_add(dur),
                src_start,
                is_gap: false,
                clip_id: Some(layer.id.clone()),
                media_ref,
                source_rate: src_rate,
                speed,
                volume_db,
                fade_in_sec: fade_in,
                fade_out_sec: fade_out,
                embedded_muted: muted,
                connected_xml: Vec::new(),
                markers_xml: Vec::new(),
                preceding_transition: preceding_tr,
            });
            cursor = eff_start.saturating_add(dur);
            prev_clip_id = Some(layer.id.as_str());
        }
    }

    for tr in &project.timeline.transitions {
        if !exported_transition_ids.contains(tr.id.as_str()) {
            warnings.push(InterchangeWarning::warning(
                "unsupported_transition",
                Some(tr.track_id.clone()),
                Some(tr.left_clip_id.clone()),
                format!(
                    "FCPXML export only supports transitions on the primary storyline; transition `{}` on track `{}` was omitted",
                    tr.id, tr.track_id
                ),
            ));
        }
    }

    let spine_end = anchors.last().map(|a| a.tl_end).unwrap_or(0);
    let total_frames = project.length_in_frames().max(spine_end).max(1);
    if anchors.is_empty() {
        anchors.push(SpineAnchor {
            tl_start: 0,
            tl_end: total_frames,
            src_start: RationalSec::ZERO,
            is_gap: true,
            clip_id: None,
            media_ref: None,
            source_rate: proj_rate,
            speed: 1.0,
            volume_db: 0.0,
            fade_in_sec: 0.0,
            fade_out_sec: 0.0,
            embedded_muted: true,
            connected_xml: Vec::new(),
            markers_xml: Vec::new(),
            preceding_transition: None,
        });
    } else if let Some(last_end) = anchors.last().map(|a| a.tl_end)
        && last_end < total_frames
    {
        anchors.push(SpineAnchor {
            tl_start: last_end,
            tl_end: total_frames,
            src_start: RationalSec::ZERO,
            is_gap: true,
            clip_id: None,
            media_ref: None,
            source_rate: proj_rate,
            speed: 1.0,
            volume_db: 0.0,
            fade_in_sec: 0.0,
            fade_out_sec: 0.0,
            embedded_muted: true,
            connected_xml: Vec::new(),
            markers_xml: Vec::new(),
            preceding_transition: None,
        });
    }

    let find_anchor = |anchors: &[SpineAnchor], frame: i64| -> usize {
        if let Some(idx) = anchors
            .iter()
            .position(|a| frame >= a.tl_start && frame < a.tl_end)
        {
            return idx;
        }
        if frame < anchors.first().map_or(0, |a| a.tl_start) {
            0
        } else {
            anchors.len().saturating_sub(1)
        }
    };

    // Attach secondary video tracks (lane = +1, +2, ...)
    for (v_idx, track) in video_tracks.iter().enumerate().skip(1) {
        let lane = v_idx as i32;
        let mut layers: Vec<_> = project
            .timeline
            .layers
            .iter()
            .filter(|l| {
                l.track_id == track.id
                    && matches!(l.content, Content::Video { .. } | Content::Image { .. })
            })
            .collect();
        layers.sort_by_key(|l| l.from);

        for layer in layers {
            let start = layer.from.max(0);
            let dur = layer.duration_in_frames.max(1);
            let anchor_idx = find_anchor(&anchors, start);
            let anchor = &anchors[anchor_idx];
            let local_offset = anchor
                .src_start
                .add(RationalSec::from_frames(start - anchor.tl_start, proj_rate));

            let (media_ref, src_rate, src_start, speed, volume_db, fade_in, fade_out, muted) =
                match &layer.content {
                    Content::Video {
                        media_id,
                        clip,
                        embedded_audio,
                        ..
                    } => {
                        let sr = to_rate(sanitize_fps(clip.source_fps.unwrap_or(fps)));
                        let ss = RationalSec::from_frames(
                            clip.span_source_start.round().max(0.0) as i64,
                            sr,
                        );
                        (
                            media_ref_map.get(media_id).cloned().unwrap_or_default(),
                            sr,
                            ss,
                            clip.timing
                                .speed
                                .filter(|s| s.is_finite() && *s > 0.0)
                                .unwrap_or(1.0),
                            embedded_audio.volume,
                            embedded_audio.fade_in.0,
                            embedded_audio.fade_out.0,
                            embedded_audio.muted,
                        )
                    }
                    Content::Image { media_id, .. } => (
                        media_ref_map.get(media_id).cloned().unwrap_or_default(),
                        proj_rate,
                        RationalSec::ZERO,
                        1.0,
                        0.0,
                        0.0,
                        0.0,
                        false,
                    ),
                    _ => continue,
                };

            let effective_vol = if muted { -60.0 } else { volume_db };
            let mut snippet = String::new();
            write_asset_clip_xml(
                &mut snippet,
                "              ",
                &layer.id,
                &media_ref,
                Some(lane),
                None,
                local_offset,
                RationalSec::from_frames(dur, proj_rate),
                src_start,
                src_rate,
                proj_rate,
                speed,
                effective_vol,
                fade_in,
                fade_out,
                &[],
                &[],
            );
            anchors[anchor_idx].connected_xml.push(snippet);
        }
    }

    // Attach audio tracks (lane = -1, -2, ...)
    for (a_idx, track) in audio_tracks.iter().enumerate() {
        let lane = -((a_idx + 1) as i32);
        let role = format!("dialogue.{}", xml_escape(&track.id));
        let mut items: Vec<_> = project
            .timeline
            .audio
            .iter()
            .filter(|a| a.track_id == track.id)
            .collect();
        items.sort_by_key(|a| a.from);

        for item in items {
            let start = item.from.max(0);
            let dur = item.duration_in_frames.max(1);
            let anchor_idx = find_anchor(&anchors, start);
            let anchor = &anchors[anchor_idx];
            let local_offset = anchor
                .src_start
                .add(RationalSec::from_frames(start - anchor.tl_start, proj_rate));
            let src_rate = to_rate(sanitize_fps(item.source_fps.unwrap_or(fps)));
            let src_start =
                RationalSec::from_frames(item.source_start_exact.round().max(0.0) as i64, src_rate);
            let media_ref = media_ref_map
                .get(&item.media_id)
                .cloned()
                .unwrap_or_default();
            if !project.media.contains_key(&item.media_id) {
                warnings.push(InterchangeWarning::warning(
                    "missing_media_reference",
                    Some(track.id.clone()),
                    Some(item.id.clone()),
                    format!("audio media `{}` has no resolved file path", item.media_id),
                ));
            }

            let mut snippet = String::new();
            write_asset_clip_xml(
                &mut snippet,
                "              ",
                &item.id,
                &media_ref,
                Some(lane),
                Some(&role),
                local_offset,
                RationalSec::from_frames(dur, proj_rate),
                src_start,
                src_rate,
                proj_rate,
                if item.speed.is_finite() && item.speed > 0.0 {
                    item.speed
                } else {
                    1.0
                },
                item.volume,
                item.fade_in.0,
                item.fade_out.0,
                &[],
                &[],
            );
            anchors[anchor_idx].connected_xml.push(snippet);
        }
    }

    // Attach markers to covering spine anchor
    for marker in &options.markers {
        let m_frame = marker.frame.max(0);
        let anchor_idx = find_anchor(&anchors, m_frame);
        let anchor = &anchors[anchor_idx];
        let m_start = anchor.src_start.add(RationalSec::from_frames(
            m_frame - anchor.tl_start,
            proj_rate,
        ));
        let m_dur = RationalSec::from_frames(marker.duration.max(1), proj_rate);
        let label = if marker.label.is_empty() {
            marker.id.as_str()
        } else {
            marker.label.as_str()
        };
        let mut line = format!(
            "              <marker start=\"{}\" duration=\"{}\" value=\"{}\"",
            m_start.format_fcpxml(),
            m_dur.format_fcpxml(),
            xml_escape(label)
        );
        if !marker.comment.is_empty() {
            let _ = write!(line, " note=\"{}\"", xml_escape(&marker.comment));
        }
        line.push_str("/>\n");
        anchors[anchor_idx].markers_xml.push(line);
    }

    // Build per-rate <format> resources so cross-FPS media preserves its native source rate.
    let norm_proj = proj_rate.normalized();
    let mut format_defs: Vec<(String, Rate)> = vec![("r1".to_owned(), norm_proj)];
    let mut format_id_by_rate: HashMap<(i64, i64), String> = HashMap::new();
    format_id_by_rate.insert((norm_proj.num, norm_proj.den), "r1".to_owned());

    let mut asset_rate_map: HashMap<&str, Rate> = HashMap::new();
    let mut asset_fmt_map: HashMap<&str, String> = HashMap::new();
    for media_id in &media_ids {
        let asset_rate = project
            .timeline
            .layers
            .iter()
            .find_map(|l| match &l.content {
                Content::Video {
                    media_id: m, clip, ..
                } if m == media_id => clip.source_fps.map(|sf| to_rate(sanitize_fps(sf))),
                _ => None,
            })
            .or_else(|| {
                project.timeline.audio.iter().find_map(|a| {
                    (a.media_id == *media_id)
                        .then(|| a.source_fps.map(|sf| to_rate(sanitize_fps(sf))))
                        .flatten()
                })
            })
            .unwrap_or(proj_rate)
            .normalized();
        let key = (asset_rate.num, asset_rate.den);
        let fmt_id = if let Some(existing) = format_id_by_rate.get(&key) {
            existing.clone()
        } else {
            let new_id = format!("r_fmt_{}", format_defs.len() + 1);
            format_defs.push((new_id.clone(), asset_rate));
            format_id_by_rate.insert(key, new_id.clone());
            new_id
        };
        asset_rate_map.insert(media_id.as_str(), asset_rate);
        asset_fmt_map.insert(media_id.as_str(), fmt_id);
    }

    // Assemble FCPXML 1.10 document
    let mut xml = String::with_capacity(4096 + anchors.len() * 256);
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str("<!DOCTYPE fcpxml>\n");
    xml.push_str("<fcpxml version=\"1.10\">\n");
    xml.push_str("  <resources>\n");
    for (fmt_id, fmt_rate) in &format_defs {
        let fd = RationalSec::from_frames(1, *fmt_rate);
        let fmt_fps = rate_to_f64(*fmt_rate);
        let _ = writeln!(
            xml,
            "    <format id=\"{}\" name=\"FFVideoFormat{}p{}\" frameDuration=\"{}\" width=\"{}\" height=\"{}\"/>",
            xml_escape(fmt_id),
            project.height,
            fmt_fps.round() as i64,
            fd.format_fcpxml(),
            project.width,
            project.height
        );
    }

    for media_id in &media_ids {
        let Some(ref_id) = media_ref_map.get(media_id) else {
            continue;
        };
        let raw_path = project
            .media
            .get(media_id)
            .map(String::as_str)
            .unwrap_or("");
        let name = if raw_path.is_empty() {
            media_id.clone()
        } else {
            basename_of(raw_path)
        };
        let has_video = project.timeline.layers.iter().any(|l| match &l.content {
            Content::Video { media_id: m, .. } | Content::Image { media_id: m, .. } => {
                m == media_id
            }
            _ => false,
        });
        let has_audio = project
            .timeline
            .audio
            .iter()
            .any(|a| a.media_id == *media_id)
            || project.timeline.layers.iter().any(|l| {
                matches!(&l.content, Content::Video { media_id: m, embedded_audio, .. } if m == media_id && !embedded_audio.muted)
            });
        let asset_rate = asset_rate_map
            .get(media_id.as_str())
            .copied()
            .unwrap_or(proj_rate);
        let asset_fmt = asset_fmt_map
            .get(media_id.as_str())
            .map(String::as_str)
            .unwrap_or("r1");
        let dur_str = match project
            .timeline
            .layers
            .iter()
            .find_map(|l| match &l.content {
                Content::Video {
                    media_id: m, clip, ..
                } if m == media_id => clip.source_duration.map(|d| d.round().max(1.0) as i64),
                _ => None,
            }) {
            Some(src_dur_frames) => format_frames_fcpxml(src_dur_frames, asset_rate),
            None => format_frames_fcpxml(total_frames, proj_rate),
        };
        let _ = writeln!(
            xml,
            "    <asset id=\"{}\" name=\"{}\" uid=\"{}\" start=\"0s\" duration=\"{}\" hasVideo=\"{}\" hasAudio=\"{}\" format=\"{}\" audioSources=\"{}\" audioChannels=\"2\" audioRate=\"48000\">",
            xml_escape(ref_id),
            xml_escape(&name),
            xml_escape(media_id),
            dur_str,
            if has_video { 1 } else { 0 },
            if has_audio { 1 } else { 0 },
            xml_escape(asset_fmt),
            if has_audio { 1 } else { 0 },
        );
        if !raw_path.is_empty() {
            let _ = writeln!(
                xml,
                "      <media-rep kind=\"original-media\" src=\"{}\"/>",
                xml_escape(&path_to_file_url(raw_path))
            );
        }
        xml.push_str("    </asset>\n");
    }

    for (fx_id, presentation) in &effect_defs {
        let _ = writeln!(
            xml,
            "    <effect id=\"{}\" name=\"{}\" uid=\".../{}.motn\"/>",
            xml_escape(fx_id),
            xml_escape(presentation),
            xml_escape(presentation)
        );
    }

    xml.push_str("  </resources>\n");
    xml.push_str("  <library>\n");
    xml.push_str("    <event name=\"Event\">\n");
    let _ = writeln!(xml, "      <project name=\"{}\">", xml_escape(&seq_name));
    let tc_format = if options.drop_frame { "DF" } else { "NDF" };
    let _ = writeln!(
        xml,
        "        <sequence format=\"r1\" duration=\"{}\" tcStart=\"0s\" tcFormat=\"{}\" audioLayout=\"stereo\" audioRate=\"48k\">",
        format_frames_fcpxml(total_frames, proj_rate),
        tc_format
    );
    xml.push_str("          <spine>\n");

    for anchor in &anchors {
        if let Some((fx_ref, fx_name, tr_offset, tr_dur)) = &anchor.preceding_transition {
            let _ = writeln!(
                xml,
                "            <transition name=\"{}\" offset=\"{}\" duration=\"{}\">",
                xml_escape(fx_name),
                format_frames_fcpxml(*tr_offset, proj_rate),
                format_frames_fcpxml(*tr_dur, proj_rate)
            );
            let _ = writeln!(
                xml,
                "              <filter-video ref=\"{}\" name=\"{}\"/>",
                xml_escape(fx_ref),
                xml_escape(fx_name)
            );
            xml.push_str("            </transition>\n");
        }

        let offset = RationalSec::from_frames(anchor.tl_start, proj_rate);
        let duration =
            RationalSec::from_frames((anchor.tl_end - anchor.tl_start).max(1), proj_rate);
        if anchor.is_gap {
            if anchor.connected_xml.is_empty() && anchor.markers_xml.is_empty() {
                let _ = writeln!(
                    xml,
                    "            <gap name=\"Gap\" offset=\"{}\" duration=\"{}\" start=\"0s\"/>",
                    offset.format_fcpxml(),
                    duration.format_fcpxml()
                );
            } else {
                let _ = writeln!(
                    xml,
                    "            <gap name=\"Gap\" offset=\"{}\" duration=\"{}\" start=\"0s\">",
                    offset.format_fcpxml(),
                    duration.format_fcpxml()
                );
                for m in &anchor.markers_xml {
                    xml.push_str(m);
                }
                for c in &anchor.connected_xml {
                    xml.push_str(c);
                }
                xml.push_str("            </gap>\n");
            }
        } else {
            let name = anchor.clip_id.as_deref().unwrap_or("clip");
            let media_ref = anchor.media_ref.as_deref().unwrap_or("");
            let vol = if anchor.embedded_muted {
                -60.0
            } else {
                anchor.volume_db
            };
            write_asset_clip_xml(
                &mut xml,
                "            ",
                name,
                media_ref,
                None,
                None,
                offset,
                duration,
                anchor.src_start,
                anchor.source_rate,
                proj_rate,
                anchor.speed,
                vol,
                anchor.fade_in_sec,
                anchor.fade_out_sec,
                &anchor.markers_xml,
                &anchor.connected_xml,
            );
        }
    }

    xml.push_str("          </spine>\n");
    xml.push_str("        </sequence>\n");
    xml.push_str("      </project>\n");
    xml.push_str("    </event>\n");
    xml.push_str("  </library>\n");
    xml.push_str("</fcpxml>\n");

    Ok(InterchangeResult::new(xml, warnings))
}

#[allow(clippy::too_many_arguments)]
fn write_asset_clip_xml(
    out: &mut String,
    indent: &str,
    name: &str,
    media_ref: &str,
    lane: Option<i32>,
    role: Option<&str>,
    offset: RationalSec,
    duration: RationalSec,
    src_start: RationalSec,
    src_rate: Rate,
    proj_rate: Rate,
    speed: f64,
    volume_db: f64,
    fade_in_sec: f64,
    fade_out_sec: f64,
    markers_xml: &[String],
    connected_xml: &[String],
) {
    let has_speed = (speed - 1.0).abs() > 1e-6;
    let has_vol = volume_db.abs() > 1e-4;
    let has_fades = fade_in_sec > 1e-6 || fade_out_sec > 1e-6;
    let has_children =
        has_speed || has_vol || has_fades || !markers_xml.is_empty() || !connected_xml.is_empty();

    let _ = write!(
        out,
        "{indent}<asset-clip name=\"{}\" ref=\"{}\"",
        xml_escape(name),
        xml_escape(media_ref)
    );
    if let Some(l) = lane {
        let _ = write!(out, " lane=\"{l}\"");
    }
    let _ = write!(
        out,
        " offset=\"{}\" duration=\"{}\" start=\"{}\"",
        offset.format_fcpxml(),
        duration.format_fcpxml(),
        src_start.format_fcpxml()
    );
    if let Some(r) = role {
        let _ = write!(out, " audioRole=\"{r}\"");
    }
    if !has_children {
        out.push_str("/>\n");
        return;
    }
    out.push_str(">\n");

    if has_speed {
        let tl_frames = duration.to_frames(proj_rate).max(1);
        let src_frames_consumed = ((tl_frames as f64) * speed * rate_to_f64(src_rate)
            / rate_to_f64(proj_rate))
        .round()
        .max(1.0) as i64;
        let src_end = src_start.add(RationalSec::from_frames(src_frames_consumed, src_rate));
        let _ = writeln!(out, "{indent}  <timeMap>");
        let _ = writeln!(
            out,
            "{indent}    <timept time=\"0s\" value=\"{}\" interp=\"linear\"/>",
            src_start.format_fcpxml()
        );
        let _ = writeln!(
            out,
            "{indent}    <timept time=\"{}\" value=\"{}\" interp=\"linear\"/>",
            duration.format_fcpxml(),
            src_end.format_fcpxml()
        );
        let _ = writeln!(out, "{indent}  </timeMap>");
    }

    if has_vol {
        let _ = writeln!(
            out,
            "{indent}  <adjust-volume amount=\"{}\"/>",
            format_fcpxml_db(volume_db)
        );
    }

    if fade_in_sec > 1e-6 {
        let fi = RationalSec::from_seconds_f64(fade_in_sec, proj_rate);
        let _ = writeln!(
            out,
            "{indent}  <fadeIn type=\"linear\" duration=\"{}\"/>",
            fi.format_fcpxml()
        );
    }
    if fade_out_sec > 1e-6 {
        let fo = RationalSec::from_seconds_f64(fade_out_sec, proj_rate);
        let _ = writeln!(
            out,
            "{indent}  <fadeOut type=\"linear\" duration=\"{}\"/>",
            fo.format_fcpxml()
        );
    }

    for m in markers_xml {
        out.push_str(m);
    }
    for c in connected_xml {
        out.push_str(c);
    }

    let _ = writeln!(out, "{indent}</asset-clip>");
}

// ---------------------------------------------------------------------------
// FCPXML 1.10 Import
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct FcpxmlFormat {
    width: u32,
    height: u32,
    rate: Rate,
}

#[derive(Clone, Debug)]
struct FcpxmlAsset {
    uid: String,
    src: String,
    has_video: bool,
    has_audio: bool,
    duration: Option<RationalSec>,
    format_id: Option<String>,
}

fn parse_time_map_speed(
    clip_elem: &XmlElement,
    track_id: &str,
    clip_id: &str,
    warnings: &mut Vec<InterchangeWarning>,
) -> f64 {
    let Some(tm) = clip_elem.child("timeMap") else {
        return 1.0;
    };
    let pts: Vec<(RationalSec, RationalSec, &str)> = tm
        .children
        .iter()
        .filter(|c| c.name == "timept")
        .filter_map(|p| {
            let t = RationalSec::parse_fcpxml(p.attr("time")?)?;
            let v = RationalSec::parse_fcpxml(p.attr("value")?)?;
            let interp = p.attr("interp").unwrap_or("linear");
            Some((t, v, interp))
        })
        .collect();
    if pts.len() < 2 {
        return 1.0;
    }
    if pts.len() > 2
        || pts
            .iter()
            .any(|(_, _, i)| !i.eq_ignore_ascii_case("linear"))
    {
        warnings.push(InterchangeWarning::warning(
            "speed_ramp_approximated",
            Some(track_id.to_owned()),
            Some(clip_id.to_owned()),
            format!(
                "non-linear FCPXML <timeMap> on `{clip_id}` approximated as average linear speed"
            ),
        ));
    }
    let first = pts[0];
    let last = pts[pts.len() - 1];
    let dt = last.0.sub(first.0).to_seconds_f64();
    let dv = last.1.sub(first.1).to_seconds_f64();
    if dt <= 1e-9 {
        return 1.0;
    }
    clamp_speed_with_warning(dv / dt, Some(track_id), Some(clip_id), warnings)
}

fn parse_audio_adjustments(
    clip_elem: &XmlElement,
    track_id: &str,
    clip_id: &str,
    warnings: &mut Vec<InterchangeWarning>,
) -> (f64, f64, f64) {
    let mut volume_db = 0.0f64;
    let mut fade_in = 0.0f64;
    let mut fade_out = 0.0f64;

    for child in &clip_elem.children {
        match child.name.as_str() {
            "adjust-volume" => {
                if let Some(amt) = child.attr("amount").and_then(parse_fcpxml_db) {
                    volume_db = amt.clamp(-60.0, 24.0);
                }
                for sub in &child.children {
                    if sub.name == "fadeIn"
                        && let Some(d) = sub.attr("duration").and_then(RationalSec::parse_fcpxml)
                    {
                        fade_in = d.to_seconds_f64().max(0.0);
                    } else if sub.name == "fadeOut"
                        && let Some(d) = sub.attr("duration").and_then(RationalSec::parse_fcpxml)
                    {
                        fade_out = d.to_seconds_f64().max(0.0);
                    }
                }
            }
            "fadeIn" => {
                if let Some(d) = child.attr("duration").and_then(RationalSec::parse_fcpxml) {
                    fade_in = d.to_seconds_f64().max(0.0);
                }
            }
            "fadeOut" => {
                if let Some(d) = child.attr("duration").and_then(RationalSec::parse_fcpxml) {
                    fade_out = d.to_seconds_f64().max(0.0);
                }
            }
            "filter-video"
            | "filter-audio"
            | "adjust-colorConform"
            | "adjust-stabilization"
            | "adjust-crop"
            | "adjust-transform"
            | "adjust-blend" => {
                let fx_name = child
                    .attr("name")
                    .or_else(|| child.attr("ref"))
                    .unwrap_or(&child.name);
                warnings.push(InterchangeWarning::warning(
                    "unsupported_effect",
                    Some(track_id.to_owned()),
                    Some(clip_id.to_owned()),
                    format!(
                        "unsupported FCPXML node `<{}>` (`{fx_name}`) on clip `{clip_id}` was ignored",
                        child.name
                    ),
                ));
            }
            _ => {}
        }
    }

    (volume_db, fade_in, fade_out)
}

fn find_sequence(root: &XmlElement) -> Option<(Option<&str>, &XmlElement)> {
    // Standard FCPXML 1.10 path: <library>/<event>/<project>/<sequence>
    if let Some(lib) = root.child("library") {
        for event in lib.children.iter().filter(|c| c.name == "event") {
            for proj in event.children.iter().filter(|c| c.name == "project") {
                if let Some(seq) = proj.child("sequence") {
                    return Some((proj.attr("name"), seq));
                }
            }
        }
    }
    // Fallback: <event>/<project>/<sequence> or <project>/<sequence> or direct <sequence>
    if let Some(event) = root.child("event")
        && let Some(proj) = event.child("project")
        && let Some(seq) = proj.child("sequence")
    {
        return Some((proj.attr("name"), seq));
    }
    if let Some(proj) = root.child("project")
        && let Some(seq) = proj.child("sequence")
    {
        return Some((proj.attr("name"), seq));
    }
    root.child("sequence").map(|s| (None, s))
}

/// Imports an Apple FCPXML 1.10 document string into an [`ImportedProject`].
pub fn import_fcpxml(
    text: &str,
    options: &InterchangeOptions,
) -> Result<InterchangeResult<ImportedProject>, InterchangeError> {
    let trimmed = text.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Err(InterchangeError::new(
            InterchangeFormat::Fcpxml,
            "empty FCPXML input",
        ));
    }
    let root = parse_xml(trimmed)?;
    if root.name != "fcpxml" {
        return Err(InterchangeError::new(
            InterchangeFormat::Fcpxml,
            format!("expected root element `<fcpxml>`, found `<{}>`", root.name),
        ));
    }

    let mut warnings = Vec::new();
    let version = root.attr("version").unwrap_or("");
    if !version.is_empty() && version != "1.10" {
        warnings.push(InterchangeWarning::info(
            "fcpxml_version",
            None,
            None,
            format!("FCPXML version `{version}` differs from target DTD 1.10; parsed in compatibility mode"),
        ));
    }

    // Parse <resources>
    let mut formats: HashMap<String, FcpxmlFormat> = HashMap::new();
    let mut assets: HashMap<String, FcpxmlAsset> = HashMap::new();
    let mut effect_names: HashMap<String, String> = HashMap::new();

    if let Some(resources) = root.child("resources") {
        for res in &resources.children {
            match res.name.as_str() {
                "format" => {
                    let Some(id) = res.attr("id") else {
                        continue;
                    };
                    let width = res
                        .attr("width")
                        .and_then(|v| v.parse::<u32>().ok())
                        .unwrap_or(DEFAULT_WIDTH);
                    let height = res
                        .attr("height")
                        .and_then(|v| v.parse::<u32>().ok())
                        .unwrap_or(DEFAULT_HEIGHT);
                    let rate = res
                        .attr("frameDuration")
                        .and_then(RationalSec::parse_fcpxml)
                        .and_then(|fd| {
                            let num = i64::try_from(fd.den).ok()?;
                            let den = i64::try_from(fd.num).ok()?;
                            if (1..i64::MAX).contains(&num) && (1..i64::MAX).contains(&den) {
                                Some(Rate::new(num, den).normalized())
                            } else {
                                None
                            }
                        })
                        .unwrap_or_else(|| to_rate(DEFAULT_FPS));
                    formats.insert(
                        id.to_owned(),
                        FcpxmlFormat {
                            width,
                            height,
                            rate,
                        },
                    );
                }
                "asset" => {
                    let Some(id) = res.attr("id") else {
                        continue;
                    };
                    let src = res
                        .child("media-rep")
                        .and_then(|mr| mr.attr("src"))
                        .or_else(|| res.attr("src"))
                        .map(file_url_to_path)
                        .unwrap_or_default();
                    let uid = res
                        .attr("uid")
                        .filter(|s| !s.is_empty())
                        .unwrap_or(id)
                        .to_owned();
                    let has_video = res.attr("hasVideo").unwrap_or("1") != "0";
                    let has_audio = res.attr("hasAudio").unwrap_or("1") != "0";
                    let duration = res.attr("duration").and_then(RationalSec::parse_fcpxml);
                    assets.insert(
                        id.to_owned(),
                        FcpxmlAsset {
                            uid,
                            src,
                            has_video,
                            has_audio,
                            duration,
                            format_id: res.attr("format").map(str::to_owned),
                        },
                    );
                }
                "effect" => {
                    if let Some(id) = res.attr("id") {
                        let name = res.attr("name").unwrap_or(id).to_owned();
                        effect_names.insert(id.to_owned(), name);
                    }
                }
                _ => {}
            }
        }
    }

    let (proj_name, sequence) = find_sequence(&root).ok_or_else(|| {
        InterchangeError::new(
            InterchangeFormat::Fcpxml,
            "FCPXML document contains no `<sequence>` element",
        )
    })?;
    let spine = sequence.child("spine").ok_or_else(|| {
        InterchangeError::new(
            InterchangeFormat::Fcpxml,
            "FCPXML `<sequence>` contains no `<spine>` element",
        )
    })?;

    let seq_fmt = sequence
        .attr("format")
        .and_then(|id| formats.get(id))
        .cloned();
    let width = seq_fmt
        .as_ref()
        .map(|f| f.width)
        .or(options.default_width)
        .unwrap_or(DEFAULT_WIDTH);
    let height = seq_fmt
        .as_ref()
        .map(|f| f.height)
        .or(options.default_height)
        .unwrap_or(DEFAULT_HEIGHT);
    let proj_rate = seq_fmt
        .as_ref()
        .map(|f| f.rate)
        .unwrap_or_else(|| to_rate(sanitize_fps(options.default_fps.unwrap_or(DEFAULT_FPS))));
    let fps = rate_to_f64(proj_rate);
    let name = proj_name
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| options.name.clone())
        .unwrap_or_else(|| "Imported FCPXML".to_owned());

    let mut builder = ProjectBuilder::new(name, width, height, fps);
    let primary_track_id = builder.ensure_track("track-v1", 0.0);

    let mut marker_seq = 1usize;
    let tc_start = sequence
        .attr("tcStart")
        .and_then(RationalSec::parse_fcpxml)
        .unwrap_or(RationalSec::ZERO);
    let mut spine_cursor = tc_start;
    let mut last_primary_clip_id: Option<String> = None;

    struct PendingTr {
        presentation: String,
        left_clip_id: String,
        duration_frames: f64,
        alignment: Option<f64>,
    }
    let mut pending_tr: Option<PendingTr> = None;

    let mut import_markers = |parent: &XmlElement,
                              parent_tl_start: RationalSec,
                              parent_src_start: RationalSec,
                              builder: &mut ProjectBuilder| {
        for m in parent
            .children
            .iter()
            .filter(|c| c.name == "marker" || c.name == "chapter-marker")
        {
            let m_start = m
                .attr("start")
                .and_then(RationalSec::parse_fcpxml)
                .unwrap_or(parent_src_start);
            let m_dur = m
                .attr("duration")
                .and_then(RationalSec::parse_fcpxml)
                .unwrap_or(RationalSec::ZERO);
            let tl_time = parent_tl_start.add(m_start.sub(parent_src_start));
            let frame = tl_time.to_frames(proj_rate).max(0);
            let duration = m_dur.to_frames(proj_rate).max(0);
            builder.markers.push(TimelineMarker {
                id: format!("marker-{marker_seq}"),
                frame,
                duration,
                label: m.attr("value").unwrap_or_default().to_owned(),
                color: "#3b82f6".to_owned(),
                comment: m.attr("note").unwrap_or_default().to_owned(),
            });
            marker_seq += 1;
        }
    };

    let import_connected = |parent: &XmlElement,
                            parent_tl_start: RationalSec,
                            parent_src_start: RationalSec,
                            builder: &mut ProjectBuilder,
                            warnings: &mut Vec<InterchangeWarning>| {
        for child in &parent.children {
            if !matches!(
                child.name.as_str(),
                "asset-clip" | "clip" | "video" | "audio"
            ) {
                continue;
            }
            let lane: i32 = child
                .attr("lane")
                .and_then(|v| v.parse().ok())
                .unwrap_or(if child.name == "audio" { -1 } else { 1 });
            let is_audio = lane < 0
                || child.name == "audio"
                || child.attr("audioRole").is_some()
                || child
                    .attr("ref")
                    .and_then(|r| assets.get(r))
                    .is_some_and(|a| !a.has_video && a.has_audio);

            let track_id = if is_audio {
                let role_track = child
                    .attr("audioRole")
                    .and_then(|r| r.split('.').nth(1))
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let id = role_track.unwrap_or_else(|| format!("track-a{}", lane.unsigned_abs()));
                builder.ensure_track(&id, 100.0 + f64::from(lane.unsigned_abs()));
                id
            } else {
                let id = format!("track-v{}", lane + 1);
                builder.ensure_track(&id, f64::from(lane));
                id
            };

            let clip_id = builder
                .unique_clip_id(child.attr("name"), if is_audio { "audio" } else { "video" });

            let child_offset = child
                .attr("offset")
                .and_then(RationalSec::parse_fcpxml)
                .unwrap_or(parent_src_start);
            let child_dur = child
                .attr("duration")
                .and_then(RationalSec::parse_fcpxml)
                .unwrap_or_else(|| RationalSec::from_frames(1, proj_rate));
            let child_src_start = child
                .attr("start")
                .and_then(RationalSec::parse_fcpxml)
                .unwrap_or(RationalSec::ZERO);
            let tl_start = parent_tl_start.add(child_offset.sub(parent_src_start));
            let from_frame = tl_start.to_frames(proj_rate).max(0);
            let dur_frames = child_dur.to_frames(proj_rate).max(1);

            let speed = parse_time_map_speed(child, &track_id, &clip_id, warnings);
            let (vol_db, fade_in, fade_out) =
                parse_audio_adjustments(child, &track_id, &clip_id, warnings);

            let asset = child.attr("ref").and_then(|r| assets.get(r));
            let (media_id, src_rate, src_dur) = match asset {
                Some(a) => {
                    let sr = a
                        .format_id
                        .as_deref()
                        .and_then(|fid| formats.get(fid))
                        .map(|f| f.rate)
                        .unwrap_or(proj_rate);
                    if a.src.is_empty() {
                        warnings.push(InterchangeWarning::warning(
                            "missing_media_reference",
                            Some(track_id.clone()),
                            Some(clip_id.clone()),
                            format!("FCPXML asset `{}` has no media-rep src path", a.uid),
                        ));
                    }
                    let mid = if a.src.is_empty() {
                        a.uid.clone()
                    } else {
                        builder.register_media(&a.src, Some(&a.uid))
                    };
                    let sd = a.duration.map(|d| d.to_frames(sr) as f64);
                    (mid, sr, sd)
                }
                None => {
                    let missing_ref = child.attr("ref").unwrap_or("unknown");
                    warnings.push(InterchangeWarning::warning(
                        "missing_media_reference",
                        Some(track_id.clone()),
                        Some(clip_id.clone()),
                        format!("clip `{clip_id}` references missing FCPXML asset `{missing_ref}`"),
                    ));
                    (format!("missing-{missing_ref}"), proj_rate, None)
                }
            };

            let src_start_frames = child_src_start.to_frames(src_rate).max(0) as f64;
            if is_audio {
                builder.push_audio_clip(
                    clip_id,
                    track_id,
                    media_id,
                    from_frame,
                    dur_frames,
                    src_start_frames,
                    Some(rate_to_f64(src_rate)),
                    speed,
                    vol_db,
                    fade_in,
                    fade_out,
                );
            } else {
                builder.push_video_clip(
                    clip_id,
                    track_id,
                    media_id,
                    from_frame,
                    dur_frames,
                    src_start_frames,
                    Some(rate_to_f64(src_rate)),
                    src_dur,
                    speed,
                    vol_db,
                    fade_in,
                    fade_out,
                    vol_db <= -59.9,
                );
            }
        }
    };

    for node in &spine.children {
        match node.name.as_str() {
            "gap" => {
                let offset = node
                    .attr("offset")
                    .and_then(RationalSec::parse_fcpxml)
                    .unwrap_or(spine_cursor);
                let dur = node
                    .attr("duration")
                    .and_then(RationalSec::parse_fcpxml)
                    .unwrap_or(RationalSec::ZERO);
                let src_start = node
                    .attr("start")
                    .and_then(RationalSec::parse_fcpxml)
                    .unwrap_or(RationalSec::ZERO);
                let rel_offset = offset.sub(tc_start);
                import_markers(node, rel_offset, src_start, &mut builder);
                import_connected(node, rel_offset, src_start, &mut builder, &mut warnings);
                spine_cursor = offset.add(dur);
                last_primary_clip_id = None;
                pending_tr = None;
            }
            "transition" => {
                let dur = node
                    .attr("duration")
                    .and_then(RationalSec::parse_fcpxml)
                    .unwrap_or_else(|| RationalSec::from_frames(1, proj_rate));
                let dur_frames = dur.to_frames(proj_rate).max(1) as f64;
                let tr_offset = node
                    .attr("offset")
                    .and_then(RationalSec::parse_fcpxml)
                    .map(|o| o.sub(tc_start).to_frames(proj_rate));
                let cut_frame = spine_cursor.sub(tc_start).to_frames(proj_rate);
                let alignment = tr_offset.map(|off| {
                    let left_p = (cut_frame - off).max(0) as f64;
                    (left_p / dur_frames).clamp(0.0, 1.0)
                });
                let raw_name = node
                    .child("filter-video")
                    .and_then(|fv| {
                        fv.attr("name").or_else(|| {
                            fv.attr("ref")
                                .and_then(|r| effect_names.get(r).map(String::as_str))
                        })
                    })
                    .or_else(|| node.attr("name"))
                    .unwrap_or("dissolve");
                let presentation =
                    map_transition_presentation(raw_name, Some(&primary_track_id), &mut warnings);
                if let Some(left_id) = last_primary_clip_id.clone() {
                    pending_tr = Some(PendingTr {
                        presentation,
                        left_clip_id: left_id,
                        duration_frames: dur_frames,
                        alignment,
                    });
                } else {
                    warnings.push(InterchangeWarning::warning(
                        "orphan_transition",
                        Some(primary_track_id.clone()),
                        None,
                        format!("FCPXML transition `{raw_name}` has no preceding clip"),
                    ));
                }
            }
            "asset-clip" | "clip" | "video" => {
                let offset = node
                    .attr("offset")
                    .and_then(RationalSec::parse_fcpxml)
                    .unwrap_or(spine_cursor);
                let dur = node
                    .attr("duration")
                    .and_then(RationalSec::parse_fcpxml)
                    .unwrap_or_else(|| RationalSec::from_frames(1, proj_rate));
                let src_start = node
                    .attr("start")
                    .and_then(RationalSec::parse_fcpxml)
                    .unwrap_or(RationalSec::ZERO);
                let rel_offset = offset.sub(tc_start);
                let from_frame = rel_offset.to_frames(proj_rate).max(0);
                let dur_frames = dur.to_frames(proj_rate).max(1);

                let clip_id = builder.unique_clip_id(node.attr("name"), "video");

                let speed = parse_time_map_speed(node, &primary_track_id, &clip_id, &mut warnings);
                let (vol_db, fade_in, fade_out) =
                    parse_audio_adjustments(node, &primary_track_id, &clip_id, &mut warnings);

                // `<clip>` may wrap an inner `<video ref="..."/>`
                let asset_ref = node
                    .attr("ref")
                    .or_else(|| node.child("video").and_then(|v| v.attr("ref")));
                let asset = asset_ref.and_then(|r| assets.get(r));
                let (media_id, src_rate, src_dur) = match asset {
                    Some(a) => {
                        let sr = a
                            .format_id
                            .as_deref()
                            .and_then(|fid| formats.get(fid))
                            .map(|f| f.rate)
                            .unwrap_or(proj_rate);
                        if a.src.is_empty() {
                            warnings.push(InterchangeWarning::warning(
                                "missing_media_reference",
                                Some(primary_track_id.clone()),
                                Some(clip_id.clone()),
                                format!("FCPXML asset `{}` has no media-rep src path", a.uid),
                            ));
                        }
                        let mid = if a.src.is_empty() {
                            a.uid.clone()
                        } else {
                            builder.register_media(&a.src, Some(&a.uid))
                        };
                        (mid, sr, a.duration.map(|d| d.to_frames(sr) as f64))
                    }
                    None => {
                        let missing = asset_ref.unwrap_or("unknown");
                        warnings.push(InterchangeWarning::warning(
                            "missing_media_reference",
                            Some(primary_track_id.clone()),
                            Some(clip_id.clone()),
                            format!("clip `{clip_id}` references missing FCPXML asset `{missing}`"),
                        ));
                        (format!("missing-{missing}"), proj_rate, None)
                    }
                };

                let src_start_frames = src_start.to_frames(src_rate).max(0) as f64;
                builder.push_video_clip(
                    clip_id.clone(),
                    primary_track_id.clone(),
                    media_id,
                    from_frame,
                    dur_frames,
                    src_start_frames,
                    Some(rate_to_f64(src_rate)),
                    src_dur,
                    speed,
                    vol_db,
                    fade_in,
                    fade_out,
                    vol_db <= -59.9,
                );

                if let Some(tr) = pending_tr.take() {
                    builder.push_transition(
                        tr.presentation,
                        primary_track_id.clone(),
                        tr.left_clip_id,
                        clip_id.clone(),
                        tr.duration_frames,
                        tr.alignment,
                    );
                }

                import_markers(node, rel_offset, src_start, &mut builder);
                import_connected(node, rel_offset, src_start, &mut builder, &mut warnings);

                spine_cursor = offset.add(dur);
                last_primary_clip_id = Some(clip_id);
            }
            other => {
                warnings.push(InterchangeWarning::warning(
                    "unsupported_fcpxml_node",
                    Some(primary_track_id.clone()),
                    None,
                    format!("unsupported FCPXML spine element `<{other}>` was skipped"),
                ));
            }
        }
    }

    Ok(InterchangeResult::new(builder.finish(), warnings))
}
