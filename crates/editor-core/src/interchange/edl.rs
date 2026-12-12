//! CMX 3600 Edit Decision List (`.edl`) reader and writer.
//!
//! Supports `TITLE:`, `FCM: NON-DROP FRAME` / `DROP FRAME`, standard event lines
//! (`001 REEL V/A/A2/AA/B C/D/W ...`), `AUD 3 4` extended audio channel mappings,
//! exact SMPTE ST 12-1 non-drop and drop-frame timecodes, `M2` speed changes,
//! `* FROM CLIP NAME:`, `* SOURCE FILE:`, `* COMMENT:`, and `* LOC:` markers.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use crate::project::types::{Content, Project};
use crate::transitions::portions;

use super::{
    DEFAULT_FPS, DEFAULT_HEIGHT, DEFAULT_WIDTH, ImportedProject, InterchangeError,
    InterchangeFormat, InterchangeOptions, InterchangeResult, InterchangeWarning, ProjectBuilder,
    TimelineMarker, basename_of, clamp_speed_with_warning, map_transition_presentation,
    partition_project_tracks, rational_to_frames, sanitize_fps,
    warn_unrepresented_project_features,
};

const MAX_EDL_LINES: usize = 500_000;

// ---------------------------------------------------------------------------
// SMPTE ST 12-1 Timecode Conversion (NDF & DF)
// ---------------------------------------------------------------------------

fn drop_frames_per_minute(fps: f64, drop_frame: bool) -> i64 {
    if !drop_frame {
        return 0;
    }
    let rounded = fps.round() as i64;
    match rounded {
        30 => 2,
        60 => 4,
        _ => 0,
    }
}

/// Converts a non-negative frame index to SMPTE timecode `HH:MM:SS:FF` (NDF) or `HH:MM:SS;FF` (DF).
pub fn frames_to_smpte(frame: i64, fps: f64, drop_frame: bool) -> String {
    let f = frame.max(0);
    let tb = sanitize_fps(fps).round().max(1.0) as i64;
    let drop = drop_frames_per_minute(fps, drop_frame);
    let (hh, mm, ss, ff) = if drop > 0 {
        let frames_per_min = tb * 60 - drop;
        let frames_per_10min = tb * 600 - drop * 9;
        let ten_min_blocks = f / frames_per_10min;
        let rem = f % frames_per_10min;
        let mut total_dropped = ten_min_blocks * 9 * drop;
        if rem >= tb * 60 {
            let extra_mins = (rem - drop) / frames_per_min;
            total_dropped += extra_mins * drop;
        }
        let adjusted = f + total_dropped;
        let ff = adjusted % tb;
        let total_secs = adjusted / tb;
        let ss = total_secs % 60;
        let total_mins = total_secs / 60;
        let mm = total_mins % 60;
        let hh = total_mins / 60;
        (hh, mm, ss, ff)
    } else {
        let ff = f % tb;
        let total_secs = f / tb;
        let ss = total_secs % 60;
        let total_mins = total_secs / 60;
        let mm = total_mins % 60;
        let hh = total_mins / 60;
        (hh, mm, ss, ff)
    };
    let sep = if drop > 0 { ';' } else { ':' };
    format!("{hh:02}:{mm:02}:{ss:02}{sep}{ff:02}")
}

/// Parses a SMPTE timecode (`HH:MM:SS:FF` or `HH:MM:SS;FF`) into an integer frame index.
pub fn parse_smpte(raw: &str, fps: f64, default_drop_frame: bool) -> Option<i64> {
    let s = raw.trim();
    let has_semi = s.contains(';');
    let drop_frame = has_semi || default_drop_frame;
    let parts: Vec<&str> = s.split([':', ';']).collect();
    if parts.len() != 4 {
        return None;
    }
    let hh: i64 = parts[0].parse().ok()?;
    let mm: i64 = parts[1].parse().ok()?;
    let ss: i64 = parts[2].parse().ok()?;
    let ff: i64 = parts[3].parse().ok()?;
    let tb = sanitize_fps(fps).round().max(1.0) as i64;
    if hh < 0 || !(0..60).contains(&mm) || !(0..60).contains(&ss) || ff < 0 || ff >= tb {
        return None;
    }
    let total_mins = hh.checked_mul(60)?.checked_add(mm)?;
    let drop = drop_frames_per_minute(fps, drop_frame);
    let base = total_mins
        .checked_mul(60)?
        .checked_add(ss)?
        .checked_mul(tb)?
        .checked_add(ff)?;
    if drop > 0 {
        let dropped = drop * (total_mins - total_mins / 10);
        Some((base - dropped).max(0))
    } else {
        Some(base)
    }
}

fn sanitize_reel_name(raw: &str, fallback_idx: usize) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(8)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if cleaned.is_empty() || cleaned == "BL" {
        format!("AX{:04}", fallback_idx)
    } else {
        cleaned
    }
}

fn edl_color_from_hex(color: &str) -> &'static str {
    match color.trim().to_ascii_lowercase().as_str() {
        "#ef4444" | "#ff0000" | "red" => "RED",
        "#22c55e" | "#00ff00" | "green" => "GREEN",
        "#eab308" | "#ffff00" | "yellow" => "YELLOW",
        "#a855f7" | "purple" | "magenta" => "MAGENTA",
        "#06b6d4" | "cyan" => "CYAN",
        "#ffffff" | "white" => "WHITE",
        _ => "BLUE",
    }
}

fn hex_from_edl_color(color: &str) -> String {
    match color.trim().to_ascii_uppercase().as_str() {
        "RED" => "#ef4444".to_owned(),
        "GREEN" => "#22c55e".to_owned(),
        "YELLOW" => "#eab308".to_owned(),
        "MAGENTA" | "PURPLE" => "#a855f7".to_owned(),
        "CYAN" => "#06b6d4".to_owned(),
        "WHITE" => "#ffffff".to_owned(),
        _ => "#3b82f6".to_owned(),
    }
}

// ---------------------------------------------------------------------------
// CMX 3600 EDL Export
// ---------------------------------------------------------------------------

struct ExportEvent {
    reel: String,
    track_code: String,
    extra_audio_channel: Option<usize>,
    transition_code: String,
    transition_dur: Option<i64>,
    src_in: i64,
    src_out: i64,
    rec_in: i64,
    rec_out: i64,
    clip_name: String,
    source_file: Option<String>,
    speed: f64,
    volume_db: Option<f64>,
}

/// Exports a [`Project`] to a CMX 3600 EDL string.
pub fn export_edl(
    project: &Project,
    options: &InterchangeOptions,
) -> Result<InterchangeResult<String>, InterchangeError> {
    let mut warnings = Vec::new();
    warn_unrepresented_project_features(project, InterchangeFormat::Edl, &mut warnings);

    let fps = sanitize_fps(project.fps);
    let drop_frame = options.drop_frame && drop_frames_per_minute(fps, true) > 0;
    let title = options
        .name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Timeline".to_owned());

    let (video_tracks, audio_tracks) = partition_project_tracks(project);
    if video_tracks.len() > 1 {
        for extra in &video_tracks[1..] {
            warnings.push(InterchangeWarning::warning(
                "edl_video_track_flattened",
                Some(extra.id.clone()),
                None,
                format!(
                    "CMX 3600 EDL supports one video track; secondary video track `{}` was omitted",
                    extra.id
                ),
            ));
        }
    }

    let mut reel_by_media: HashMap<String, String> = HashMap::new();
    let mut used_reels: HashSet<String> = HashSet::new();
    let mut next_reel = 1usize;
    let mut reel_for = |media_id: &str, path: Option<&str>| -> String {
        if let Some(r) = reel_by_media.get(media_id) {
            return r.clone();
        }
        let stem = path
            .map(basename_of)
            .map(|b| b.split('.').next().unwrap_or(&b).to_owned())
            .unwrap_or_else(|| media_id.to_owned());
        let base = sanitize_reel_name(&stem, next_reel);
        next_reel += 1;
        let reel = if used_reels.insert(base.clone()) {
            base
        } else {
            let mut suffix = 2usize;
            loop {
                let s = format!("{suffix}");
                let keep = 8usize.saturating_sub(s.len());
                let cand = format!("{}{}", &base[..base.len().min(keep)], s);
                if used_reels.insert(cand.clone()) {
                    break cand;
                }
                suffix += 1;
            }
        };
        reel_by_media.insert(media_id.to_owned(), reel.clone());
        reel
    };

    let mut events: Vec<ExportEvent> = Vec::new();

    // Primary video track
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

        let mut prev_clip_id: Option<&str> = None;
        for layer in layers {
            let rec_in = layer.from.max(0);
            let dur = layer.duration_in_frames.max(1);
            let rec_out = rec_in.saturating_add(dur);

            let (media_id, src_in, speed, has_curve) = match &layer.content {
                Content::Video { media_id, clip, .. } => {
                    let src_fps = sanitize_fps(clip.source_fps.unwrap_or(fps));
                    let s_in =
                        rational_to_frames(clip.span_source_start.max(0.0), src_fps, fps).max(0);
                    let sp = clip
                        .timing
                        .speed
                        .filter(|s| s.is_finite() && *s > 0.0)
                        .unwrap_or(1.0);
                    (
                        media_id.as_str(),
                        s_in,
                        sp,
                        clip.timing.speed_curve.is_some(),
                    )
                }
                Content::Image { media_id, .. } => (media_id.as_str(), 0, 1.0, false),
                _ => continue,
            };
            if has_curve {
                warnings.push(InterchangeWarning::warning(
                    "speed_ramp_approximated",
                    Some(primary.id.clone()),
                    Some(layer.id.clone()),
                    format!(
                        "clip `{}` uses a variable speed curve; exported as constant M2 speed in EDL",
                        layer.id
                    ),
                ));
            }
            let src_path = project.media.get(media_id).map(String::as_str);
            if src_path.is_none() {
                warnings.push(InterchangeWarning::warning(
                    "missing_media_reference",
                    Some(primary.id.clone()),
                    Some(layer.id.clone()),
                    format!("media `{media_id}` has no resolved file path"),
                ));
            }
            let reel = reel_for(media_id, src_path);
            let src_len = ((dur as f64) * speed).round().max(1.0) as i64;
            let src_out = src_in.saturating_add(src_len);

            let mut transition_code = "C".to_owned();
            let mut transition_dur = None;
            if let Some(prev_id) = prev_clip_id
                && let Some(tr) = project.timeline.transitions.iter().find(|t| {
                    t.track_id == primary.id
                        && t.left_clip_id == prev_id
                        && t.right_clip_id == layer.id
                })
            {
                let (lp, rp) = portions(tr.duration_in_frames, tr.alignment);
                let tr_dur = (lp + rp).round().max(1.0) as i64;
                transition_code = if tr.presentation.to_ascii_lowercase().contains("wipe") {
                    "W001".to_owned()
                } else {
                    "D".to_owned()
                };
                transition_dur = Some(tr_dur);
            }

            events.push(ExportEvent {
                reel,
                track_code: "V".to_owned(),
                extra_audio_channel: None,
                transition_code,
                transition_dur,
                src_in,
                src_out,
                rec_in,
                rec_out,
                clip_name: layer.id.clone(),
                source_file: src_path.map(str::to_owned),
                speed,
                volume_db: None,
            });
            prev_clip_id = Some(layer.id.as_str());
        }
    }

    // Audio tracks (A1 = "A", A2 = "A2", A3+ = "NONE" + "AUD 3" / "AUD 4"...)
    for (idx, track) in audio_tracks.iter().enumerate() {
        let ch = idx + 1;
        let (track_code, extra_ch) = match ch {
            1 => ("A".to_owned(), None),
            2 => ("A2".to_owned(), None),
            n => ("NONE".to_owned(), Some(n)),
        };
        let mut items: Vec<_> = project
            .timeline
            .audio
            .iter()
            .filter(|a| a.track_id == track.id)
            .collect();
        items.sort_by_key(|a| a.from);

        for item in items {
            let rec_in = item.from.max(0);
            let dur = item.duration_in_frames.max(1);
            let rec_out = rec_in.saturating_add(dur);
            let src_fps = sanitize_fps(item.source_fps.unwrap_or(fps));
            let src_in = rational_to_frames(item.source_start_exact.max(0.0), src_fps, fps).max(0);
            let speed = if item.speed.is_finite() && item.speed > 0.0 {
                item.speed
            } else {
                1.0
            };
            let src_len = ((dur as f64) * speed).round().max(1.0) as i64;
            let src_out = src_in.saturating_add(src_len);
            let src_path = project.media.get(&item.media_id).map(String::as_str);
            let reel = reel_for(&item.media_id, src_path);
            let vol = (item.volume.abs() > 1e-4).then_some(item.volume);

            events.push(ExportEvent {
                reel,
                track_code: track_code.clone(),
                extra_audio_channel: extra_ch,
                transition_code: "C".to_owned(),
                transition_dur: None,
                src_in,
                src_out,
                rec_in,
                rec_out,
                clip_name: item.id.clone(),
                source_file: src_path.map(str::to_owned),
                speed,
                volume_db: vol,
            });
        }
    }

    if events.len() > 999 {
        warnings.push(InterchangeWarning::warning(
            "edl_event_limit",
            None,
            None,
            format!(
                "EDL contains {} events, exceeding classic CMX 3600 999-event limit",
                events.len()
            ),
        ));
    }

    let mut out = String::with_capacity(256 + events.len() * 140);
    let _ = writeln!(out, "TITLE: {title}");
    if drop_frame {
        out.push_str("FCM: DROP FRAME\n\n");
    } else {
        out.push_str("FCM: NON-DROP FRAME\n\n");
    }

    for (idx, ev) in events.iter().enumerate() {
        let num = idx + 1;
        let tr_field = match ev.transition_dur {
            Some(d) => format!("{:<4} {:03}", ev.transition_code, d.clamp(1, 999)),
            None => format!("{:<8}", ev.transition_code),
        };
        let _ = writeln!(
            out,
            "{num:03}  {:<8} {:<5} {tr_field} {} {} {} {}",
            ev.reel,
            ev.track_code,
            frames_to_smpte(ev.src_in, fps, drop_frame),
            frames_to_smpte(ev.src_out, fps, drop_frame),
            frames_to_smpte(ev.rec_in, fps, drop_frame),
            frames_to_smpte(ev.rec_out, fps, drop_frame),
        );
        if let Some(ch) = ev.extra_audio_channel {
            let _ = writeln!(out, "AUD  {ch}");
        }
        if (ev.speed - 1.0).abs() > 1e-6 {
            let eff_fps = fps * ev.speed;
            let _ = writeln!(
                out,
                "M2   {:<8}      {:05.1}                {}",
                ev.reel,
                eff_fps,
                frames_to_smpte(ev.src_in, fps, drop_frame),
            );
        }
        let _ = writeln!(out, "* FROM CLIP NAME: {}", ev.clip_name);
        if let Some(path) = &ev.source_file {
            let _ = writeln!(out, "* SOURCE FILE: {path}");
        }
        if let Some(vol) = ev.volume_db {
            let _ = writeln!(
                out,
                "* AUDIO LEVEL AT {} IS {vol:.2} DB",
                frames_to_smpte(ev.rec_in, fps, drop_frame)
            );
        }
        out.push('\n');
    }

    // Export markers as Avid/Resolve `* LOC:` lines
    for marker in &options.markers {
        let tc = frames_to_smpte(marker.frame.max(0), fps, drop_frame);
        let color = edl_color_from_hex(&marker.color);
        let text = if !marker.label.is_empty() {
            marker.label.as_str()
        } else {
            marker.comment.as_str()
        };
        let _ = writeln!(out, "* LOC: {tc} {color:<7} {text}");
    }

    Ok(InterchangeResult::new(out, warnings))
}

// ---------------------------------------------------------------------------
// CMX 3600 EDL Import
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct ParsedEdlEvent {
    event_num: u32,
    reel: String,
    has_video: bool,
    audio_channels: Vec<usize>,
    transition_kind: EdlTransitionKind,
    src_in: i64,
    src_out: i64,
    rec_in: i64,
    rec_out: i64,
    clip_name: Option<String>,
    source_file: Option<String>,
    speed: f64,
    volume_db: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EdlTransitionKind {
    Cut,
    Dissolve(i64),
    Wipe(i64),
}

fn parse_track_channels(code: &str) -> Option<(bool, Vec<usize>)> {
    let upper = code.to_ascii_uppercase();
    match upper.as_str() {
        "V" => Some((true, Vec::new())),
        "A" | "A1" => Some((false, vec![1])),
        "A2" => Some((false, vec![2])),
        "A3" => Some((false, vec![3])),
        "A4" => Some((false, vec![4])),
        "AA" => Some((false, vec![1, 2])),
        "B" => Some((true, vec![1, 2])),
        "AA/V" | "V/AA" => Some((true, vec![1, 2])),
        "NONE" => Some((false, Vec::new())),
        _ => {
            // Handle patterns like `A12`, `A34`, `B2`
            if let Some(rest) = upper.strip_prefix('A')
                && !rest.is_empty()
                && rest.bytes().all(|b| b.is_ascii_digit())
            {
                let chs: Vec<usize> = rest
                    .bytes()
                    .filter_map(|b| usize::from(b - b'0').checked_sub(0))
                    .filter(|&c| c > 0)
                    .collect();
                if !chs.is_empty() {
                    return Some((false, chs));
                }
            }
            None
        }
    }
}

fn parse_event_line(line: &str, fps: f64, drop_frame: bool) -> Option<ParsedEdlEvent> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.len() < 8 {
        return None;
    }
    let event_num: u32 = tokens[0].parse().ok()?;
    let reel = tokens[1].to_owned();
    let (has_video, audio_channels) = parse_track_channels(tokens[2])?;
    let tr_tok = tokens[3].to_ascii_uppercase();
    let (transition_kind, tc_start_idx) = if tr_tok == "C" {
        (EdlTransitionKind::Cut, 4usize)
    } else if tr_tok == "D" {
        let dur: i64 = tokens.get(4)?.parse().ok()?;
        (EdlTransitionKind::Dissolve(dur.max(1)), 5usize)
    } else if tr_tok.starts_with('W') {
        let dur: i64 = tokens.get(4)?.parse().ok()?;
        (EdlTransitionKind::Wipe(dur.max(1)), 5usize)
    } else {
        return None;
    };

    if tokens.len() < tc_start_idx + 4 {
        return None;
    }
    let src_in = parse_smpte(tokens[tc_start_idx], fps, drop_frame)?;
    let src_out = parse_smpte(tokens[tc_start_idx + 1], fps, drop_frame)?;
    let rec_in = parse_smpte(tokens[tc_start_idx + 2], fps, drop_frame)?;
    let rec_out = parse_smpte(tokens[tc_start_idx + 3], fps, drop_frame)?;

    Some(ParsedEdlEvent {
        event_num,
        reel,
        has_video,
        audio_channels,
        transition_kind,
        src_in,
        src_out,
        rec_in,
        rec_out,
        clip_name: None,
        source_file: None,
        speed: 1.0,
        volume_db: 0.0,
    })
}

/// Imports a CMX 3600 EDL string into an [`ImportedProject`].
pub fn import_edl(
    text: &str,
    options: &InterchangeOptions,
) -> Result<InterchangeResult<ImportedProject>, InterchangeError> {
    let trimmed = text.trim_start_matches('\u{feff}');
    if trimmed.trim().is_empty() {
        return Err(InterchangeError::new(
            InterchangeFormat::Edl,
            "empty EDL input",
        ));
    }

    let fps = sanitize_fps(options.default_fps.unwrap_or(DEFAULT_FPS));
    let width = options.default_width.unwrap_or(DEFAULT_WIDTH);
    let height = options.default_height.unwrap_or(DEFAULT_HEIGHT);

    let mut title = options
        .name
        .clone()
        .unwrap_or_else(|| "Imported EDL".to_owned());
    let mut drop_frame = options.drop_frame;
    let mut saw_header = false;
    let mut warnings = Vec::new();
    let mut events: Vec<ParsedEdlEvent> = Vec::new();
    let mut markers: Vec<TimelineMarker> = Vec::new();
    let mut marker_seq = 1usize;

    for (line_idx, raw_line) in trimmed.lines().enumerate() {
        if line_idx >= MAX_EDL_LINES {
            return Err(InterchangeError::new(
                InterchangeFormat::Edl,
                format!("EDL exceeds maximum line limit ({MAX_EDL_LINES})"),
            ));
        }
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("TITLE:") {
            saw_header = true;
            let t = rest.trim();
            if !t.is_empty() {
                title = t.to_owned();
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("FCM:") {
            saw_header = true;
            let mode = rest.trim().to_ascii_uppercase();
            if mode.contains("NON-DROP") {
                drop_frame = false;
            } else if mode.contains("DROP") {
                drop_frame = true;
            }
            continue;
        }

        if let Some(ev) = parse_event_line(line, fps, drop_frame) {
            events.push(ev);
            continue;
        }

        // Modifier lines attached to the last event or timeline
        if let Some(rest) = line.strip_prefix("AUD")
            && rest.starts_with(char::is_whitespace)
        {
            if let Some(last) = events.last_mut() {
                for tok in rest.split_whitespace() {
                    if let Ok(ch) = tok.parse::<usize>()
                        && ch > 0
                        && !last.audio_channels.contains(&ch)
                    {
                        last.audio_channels.push(ch);
                    }
                }
            }
            continue;
        }

        if line.starts_with("M2") && line.len() > 2 && line.as_bytes()[2].is_ascii_whitespace() {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            if let Some(raw_rate) = tokens.get(2).and_then(|s| s.parse::<f64>().ok())
                && let Some(last) = events.last_mut()
            {
                if raw_rate.is_finite() && raw_rate > 0.0 {
                    let ratio = raw_rate / fps;
                    last.speed = clamp_speed_with_warning(
                        ratio,
                        None,
                        last.clip_name.as_deref(),
                        &mut warnings,
                    );
                } else {
                    warnings.push(InterchangeWarning::warning(
                        "invalid_speed_rate",
                        None,
                        last.clip_name.clone(),
                        format!("ignored non-positive/non-finite EDL M2 speed `{raw_rate}`"),
                    ));
                }
            }
            continue;
        }

        if let Some(star) = line.strip_prefix('*') {
            let comment = star.trim();
            if let Some(name) = comment.strip_prefix("FROM CLIP NAME:") {
                if let Some(last) = events.last_mut() {
                    let n = name.trim();
                    if !n.is_empty() {
                        last.clip_name = Some(n.to_owned());
                    }
                }
            } else if let Some(src) = comment.strip_prefix("SOURCE FILE:") {
                if let Some(last) = events.last_mut() {
                    let s = src.trim();
                    if !s.is_empty() {
                        last.source_file = Some(s.to_owned());
                    }
                }
            } else if let Some(loc) = comment.strip_prefix("LOC:") {
                let mut parts = loc.split_whitespace();
                if let Some(tc_str) = parts.next()
                    && let Some(frame) = parse_smpte(tc_str, fps, drop_frame)
                {
                    let color_tok = parts.next().unwrap_or("BLUE");
                    let label = parts.collect::<Vec<_>>().join(" ");
                    markers.push(TimelineMarker {
                        id: format!("marker-{marker_seq}"),
                        frame: frame.max(0),
                        duration: 0,
                        label,
                        color: hex_from_edl_color(color_tok),
                        comment: String::new(),
                    });
                    marker_seq += 1;
                }
            } else if let Some(after) = comment.strip_prefix("AUDIO LEVEL AT") {
                if let Some(is_pos) = after.find(" IS ") {
                    let db_part = after[is_pos + 4..].trim();
                    let db_tok = db_part.split_whitespace().next().unwrap_or("");
                    if let Ok(db) = db_tok.parse::<f64>()
                        && db.is_finite()
                        && let Some(last) = events.last_mut()
                    {
                        last.volume_db = db.clamp(-60.0, 24.0);
                    }
                }
            } else if comment.starts_with("EFFECTS NAME IS")
                || comment.starts_with("KEY")
                || comment.starts_with("ASC_SOP")
            {
                warnings.push(InterchangeWarning::warning(
                    "unsupported_effect",
                    None,
                    events.last().and_then(|e| e.clip_name.clone()),
                    format!("unsupported EDL effect directive `{comment}` was ignored"),
                ));
            }
            continue;
        }

        if line.starts_with("EFFECTS NAME IS") {
            warnings.push(InterchangeWarning::warning(
                "unsupported_effect",
                None,
                events.last().and_then(|e| e.clip_name.clone()),
                format!("unsupported EDL effect `{line}` was ignored"),
            ));
            continue;
        }
    }

    if !saw_header && events.is_empty() {
        return Err(InterchangeError::new(
            InterchangeFormat::Edl,
            "input is not a valid CMX 3600 EDL (missing TITLE/FCM header and no valid events)",
        ));
    }

    let mut builder = ProjectBuilder::new(title, width, height, fps);
    builder.markers = markers;

    let mut last_video_clip_id: Option<String> = None;

    for ev in &events {
        // Black/gap reel: skip creating a media clip (record TC gap is preserved naturally)
        if ev.reel.eq_ignore_ascii_case("BL") {
            if ev.has_video {
                last_video_clip_id = None;
            }
            continue;
        }
        let rec_dur = ev.rec_out.saturating_sub(ev.rec_in);
        if rec_dur <= 0 {
            // Classic CMX 3600 0-duration outgoing cut paired with a dissolve on the same event number:
            continue;
        }
        if ev.src_out < ev.src_in {
            warnings.push(InterchangeWarning::warning(
                "invalid_source_range",
                None,
                ev.clip_name.clone(),
                format!(
                    "EDL event {:03} has source out before source in ({} < {})",
                    ev.event_num, ev.src_out, ev.src_in
                ),
            ));
        }

        let media_path = ev
            .source_file
            .as_deref()
            .or(ev.clip_name.as_deref())
            .unwrap_or(ev.reel.as_str());
        let media_id = builder.register_media(media_path, None);

        if ev.has_video {
            let track_id = builder.ensure_track("track-v1", 0.0);
            let fallback_name = format!("edl-v-{:03}", ev.event_num);
            let preferred = ev.clip_name.as_deref().unwrap_or(fallback_name.as_str());
            let unique_id = builder.unique_clip_id(Some(preferred), "edl-v");
            let embedded_muted = ev.audio_channels.is_empty();
            builder.push_video_clip(
                unique_id.clone(),
                track_id.clone(),
                media_id.clone(),
                ev.rec_in.max(0),
                rec_dur,
                ev.src_in.max(0) as f64,
                Some(fps),
                None,
                ev.speed,
                ev.volume_db,
                0.0,
                0.0,
                embedded_muted,
            );

            match ev.transition_kind {
                EdlTransitionKind::Cut => {}
                EdlTransitionKind::Dissolve(dur) => {
                    if let Some(left_id) = last_video_clip_id.clone() {
                        builder.push_transition(
                            "dissolve".to_owned(),
                            track_id,
                            left_id,
                            unique_id.clone(),
                            dur as f64,
                            Some(0.5),
                        );
                    }
                }
                EdlTransitionKind::Wipe(dur) => {
                    if let Some(left_id) = last_video_clip_id.clone() {
                        let pres =
                            map_transition_presentation("wipe", Some(&track_id), &mut warnings);
                        builder.push_transition(
                            pres,
                            track_id,
                            left_id,
                            unique_id.clone(),
                            dur as f64,
                            Some(0.5),
                        );
                    }
                }
            }
            last_video_clip_id = Some(unique_id);
        }

        // Audio-only channels (for `A`, `A2`, `AA`, `AUD 3`...)
        if !ev.has_video {
            for &ch in &ev.audio_channels {
                let track_id = format!("track-a{ch}");
                builder.ensure_track(&track_id, 100.0 + ch as f64);
                let fallback_name = format!("edl-a{ch}-{:03}", ev.event_num);
                let preferred = ev.clip_name.as_deref().unwrap_or(fallback_name.as_str());
                let unique_id = builder.unique_clip_id(Some(preferred), &format!("edl-a{ch}"));
                builder.push_audio_clip(
                    unique_id,
                    track_id,
                    media_id.clone(),
                    ev.rec_in.max(0),
                    rec_dur,
                    ev.src_in.max(0) as f64,
                    Some(fps),
                    ev.speed,
                    ev.volume_db,
                    0.0,
                    0.0,
                );
            }
        }
    }

    Ok(InterchangeResult::new(builder.finish(), warnings))
}
