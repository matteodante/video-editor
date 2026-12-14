use crate::export::{ExportCodec, ExportHooks, sequence_audio_sidecar_path, sequence_frame_path};
use crate::render_queue::{RenderQueueJob, RenderQueueJobSpec};
use editor_core::project::{Content, Draw, Layer, RenderProject, ShadowPiece, Timeline};
use editor_core::time::to_rate;
use editor_core::timeline::video::source_seconds;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

fn normalize_path(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    let mut existing = path.to_path_buf();
    let mut tail = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name().map(std::ffi::OsStr::to_os_string) else {
            break;
        };
        tail.push(name);
        if !existing.pop() {
            break;
        }
    }
    let mut base = if existing.as_os_str().is_empty() {
        std::env::current_dir().unwrap_or_default()
    } else {
        std::fs::canonicalize(&existing).unwrap_or(existing)
    };
    for part in tail.into_iter().rev() {
        base.push(part);
    }
    let mut clean = PathBuf::new();
    for comp in base.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            other => clean.push(other),
        }
    }
    clean
}

pub(crate) fn same_file_path_or_identity(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b))
            && ma.dev() == mb.dev()
            && ma.ino() == mb.ino()
        {
            return true;
        }
    }
    let na = normalize_path(a);
    let nb = normalize_path(b);
    if na == nb {
        return true;
    }
    #[cfg(any(target_os = "macos", windows))]
    {
        if na
            .to_string_lossy()
            .eq_ignore_ascii_case(&nb.to_string_lossy())
        {
            return true;
        }
    }
    false
}

fn is_safe_rel_piece_path(p: &Path) -> bool {
    let mut has_component = false;
    for comp in p.components() {
        match comp {
            Component::Normal(_) => has_component = true,
            _ => return false,
        }
    }
    has_component
}

fn is_single_file_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('\0') && !name.contains('/') && !name.contains('\\') && {
        let mut comps = Path::new(name).components();
        matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
    }
}

fn resolve_piece_file(
    piece: &ShadowPiece,
    orig_path: Option<&Path>,
    files: &HashMap<String, PathBuf>,
) -> Option<PathBuf> {
    if let Some(rel) = piece.path.as_deref()
        && is_safe_rel_piece_path(Path::new(rel))
        && let Some(p) = files.get(rel).filter(|p| p.is_file())
    {
        return Some(p.clone());
    }
    if !piece.job_id.is_empty()
        && let Some(p) = files.get(&piece.job_id).filter(|p| p.is_file())
    {
        return Some(p.clone());
    }
    if let Some(raw) = piece.path.as_deref() {
        let p = Path::new(raw);
        if is_safe_rel_piece_path(p)
            && let Some(orig) = orig_path
        {
            let mut dir = orig.parent();
            for _ in 0..3 {
                let Some(base) = dir else { break };
                let candidate = base.join(p);
                if candidate.is_file() {
                    return Some(candidate);
                }
                dir = base.parent();
            }
        }
    }
    if let (Some(name), Some(orig)) = (piece.file_name.as_deref(), orig_path)
        && is_single_file_name(name)
        && let Some(dir) = orig.parent()
    {
        for sub in [dir.to_path_buf(), dir.join("shadow")] {
            let candidate = sub.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn describe_piece(piece: &ShadowPiece) -> String {
    if let Some(path) = piece.path.as_deref().filter(|s| !s.is_empty()) {
        return path.to_string();
    }
    if let Some(name) = piece.file_name.as_deref().filter(|s| !s.is_empty()) {
        return name.to_string();
    }
    if !piece.job_id.is_empty() {
        return format!("job:{}", piece.job_id);
    }
    format!(
        "frames {}..{}",
        piece.start_frame,
        piece.start_frame + piece.frames
    )
}

fn collect_shadow_sources(
    timeline: &Timeline,
    files: &HashMap<String, PathBuf>,
    out: &mut Vec<PathBuf>,
) {
    for layer in timeline.layers() {
        if let Content::Video {
            media_id,
            shadow_pieces,
            ..
        } = &layer.content
        {
            let orig = files.get(media_id).map(PathBuf::as_path);
            for piece in shadow_pieces {
                if let Some(p) = resolve_piece_file(piece, orig, files) {
                    out.push(p);
                }
            }
        }
    }
}

pub(crate) fn collect_project_source_paths(
    project: &RenderProject,
    files: &HashMap<String, PathBuf>,
) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = project
        .media
        .values()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect();
    paths.extend(
        files
            .values()
            .filter(|p| !p.as_os_str().is_empty())
            .cloned(),
    );
    collect_shadow_sources(&project.timeline, files, &mut paths);
    for comp in project.compositions.values() {
        collect_shadow_sources(&comp.timeline, files, &mut paths);
    }
    paths
}

fn strip_prefix_os<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    #[cfg(any(target_os = "macos", windows))]
    {
        if s.len() >= prefix.len()
            && s.is_char_boundary(prefix.len())
            && s[..prefix.len()].eq_ignore_ascii_case(prefix)
        {
            return Some(&s[prefix.len()..]);
        }
        None
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        s.strip_prefix(prefix)
    }
}

fn strip_suffix_os<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    #[cfg(any(target_os = "macos", windows))]
    {
        if s.len() >= suffix.len() {
            let split = s.len() - suffix.len();
            if s.is_char_boundary(split) && s[split..].eq_ignore_ascii_case(suffix) {
                return Some(&s[..split]);
            }
        }
        None
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        s.strip_suffix(suffix)
    }
}

fn sequence_pattern(out: &Path, seq_ext: &str) -> (PathBuf, String, String) {
    let has_ext = out
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(seq_ext));
    if has_ext {
        let parent = out.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
        let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("frame");
        if let Some((prefix, suffix)) = stem.split_once("%06d") {
            return (parent, prefix.to_string(), suffix.to_string());
        }
        if let Some((prefix, suffix)) = stem.split_once("######") {
            return (parent, prefix.to_string(), suffix.to_string());
        }
        (parent, format!("{stem}_"), String::new())
    } else {
        (out.to_path_buf(), "frame_".to_string(), String::new())
    }
}

fn parse_sequence_frame_index(
    candidate: &Path,
    prefix: &str,
    suffix: &str,
    seq_ext: &str,
) -> Option<usize> {
    let ext = candidate.extension().and_then(|e| e.to_str())?;
    if !ext.eq_ignore_ascii_case(seq_ext) {
        return None;
    }
    let stem = candidate.file_stem().and_then(|s| s.to_str())?;
    let after_prefix = strip_prefix_os(stem, prefix)?;
    let digits = strip_suffix_os(after_prefix, suffix)?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<usize>().ok()
}

pub(crate) fn ensure_destination_not_input_source(
    out: &Path,
    project: &RenderProject,
    files: &HashMap<String, PathBuf>,
    is_image_sequence: bool,
    seq_ext: &str,
    frame_count: Option<usize>,
) -> Result<(), String> {
    let sources = collect_project_source_paths(project, files);
    let seq_frame0 = (is_image_sequence && frame_count.is_none_or(|n| n > 0))
        .then(|| sequence_frame_path(out, 0, seq_ext));
    let seq_wav = is_image_sequence.then(|| sequence_audio_sidecar_path(out, seq_ext));
    let seq_pat = is_image_sequence.then(|| sequence_pattern(out, seq_ext));
    for src in &sources {
        let mut collides = same_file_path_or_identity(out, src);
        if !collides && let Some(ref frame0) = seq_frame0 {
            collides = same_file_path_or_identity(frame0, src);
        }
        if !collides && let Some(ref wav) = seq_wav {
            collides = same_file_path_or_identity(wav, src);
        }
        if !collides
            && let Some((_, ref prefix, ref suffix)) = seq_pat
            && let Some(idx) = parse_sequence_frame_index(src, prefix, suffix, seq_ext)
            && frame_count.is_none_or(|n| idx < n)
        {
            collides = same_file_path_or_identity(&sequence_frame_path(out, idx, seq_ext), src);
        }
        if collides {
            return Err(format!(
                "refusing to overwrite input source file `{}` with export destination `{}`",
                src.display(),
                out.display()
            ));
        }
    }
    if let Some((ref seq_dir, ref prefix, ref suffix)) = seq_pat
        && seq_dir.is_dir()
        && let Ok(entries) = std::fs::read_dir(seq_dir)
    {
        for entry in entries.flatten() {
            let cand = entry.path();
            let Some(idx) = parse_sequence_frame_index(&cand, prefix, suffix, seq_ext) else {
                continue;
            };
            if !frame_count.is_none_or(|n| idx < n) {
                continue;
            }
            if !same_file_path_or_identity(&sequence_frame_path(out, idx, seq_ext), &cand) {
                continue;
            }
            for src in &sources {
                if same_file_path_or_identity(&cand, src) {
                    return Err(format!(
                        "refusing to overwrite input source file `{}` with export destination `{}` (sequence frame `{}`)",
                        src.display(),
                        out.display(),
                        cand.display(),
                    ));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn reserve_unique_queue_output_path(
    requested: &Path,
    taken_paths: &[PathBuf],
    is_image_sequence: bool,
) -> PathBuf {
    let collides = |cand: &Path| {
        cand.exists()
            || taken_paths
                .iter()
                .any(|existing| same_file_path_or_identity(cand, existing))
    };
    if !collides(requested) {
        return requested.to_path_buf();
    }
    let ext = requested
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty());
    let stem = requested
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("export");
    for suffix in 2u32..10_000 {
        let file_name = if is_image_sequence && ext.is_none() {
            format!("{stem}-{suffix}")
        } else if let Some(ext) = ext {
            format!("{stem}-{suffix}.{ext}")
        } else {
            format!("{stem}-{suffix}")
        };
        let candidate = requested.with_file_name(file_name);
        if !collides(&candidate) {
            return candidate;
        }
    }
    requested.to_path_buf()
}

pub(crate) fn prepare_queue_spec(
    spec: &mut RenderQueueJobSpec,
    existing_jobs: &[RenderQueueJob],
) -> Result<(), String> {
    let codec = ExportCodec::from_str_id(&spec.codec);
    let is_seq = codec.is_some_and(ExportCodec::is_image_sequence);
    let seq_ext = codec.map_or("png", ExportCodec::default_extension);
    let parsed_project = RenderProject::parse(&spec.project_json).ok();
    let frame_count = match (spec.from_frame, spec.to_frame) {
        (Some(f), Some(t)) => Some(t.saturating_sub(f).max(0) as usize),
        (None, Some(t)) => Some(t.max(0) as usize),
        _ => None,
    };
    let check_not_source = |out: &Path| -> Result<(), String> {
        if let Some(ref project) = parsed_project {
            let mut merged: HashMap<String, PathBuf> = project
                .media
                .iter()
                .map(|(k, v)| (k.clone(), PathBuf::from(v)))
                .collect();
            merged.extend(spec.media_files.clone());
            ensure_destination_not_input_source(
                out,
                project,
                &merged,
                is_seq,
                seq_ext,
                frame_count,
            )?;
        } else {
            for src in spec.media_files.values() {
                if !src.as_os_str().is_empty() && same_file_path_or_identity(out, src) {
                    return Err(format!(
                        "refusing to overwrite input source file `{}` with export destination `{}`",
                        src.display(),
                        out.display()
                    ));
                }
            }
        }
        Ok(())
    };
    check_not_source(&spec.out_path)?;
    let taken: Vec<PathBuf> = existing_jobs
        .iter()
        .map(|j| j.spec.out_path.clone())
        .collect();
    spec.out_path = reserve_unique_queue_output_path(&spec.out_path, &taken, is_seq);
    check_not_source(&spec.out_path)
}

impl RenderQueueJob {
    pub(crate) fn new_queued(id: String, spec: RenderQueueJobSpec) -> Self {
        let created_at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        Self {
            id,
            spec,
            status: editor_types::RenderQueueJobStatus::Queued
                .as_str()
                .to_string(),
            done_frames: 0,
            total_frames: 0,
            progress: 0.0,
            fps: 0.0,
            elapsed_ms: 0,
            eta_ms: None,
            bytes: 0,
            error: None,
            created_at_ms,
            started_at_ms: None,
            finished_at_ms: None,
        }
    }
}

fn layer_is_export_active(timeline: &Timeline, layer: &Layer, sample_frame: i64) -> bool {
    if layer.is_guide {
        return false;
    }
    let draws = timeline.draws_for_export(sample_frame);
    let directly_drawn = draws.iter().any(|draw| match draw {
        Draw::Layer(l) => l.id == layer.id,
        Draw::Transition(t) => t.left.id == layer.id || t.right.id == layer.id,
        Draw::Adjustment(_) => false,
    });
    if directly_drawn {
        return true;
    }
    draws.iter().any(|draw| match draw {
        Draw::Layer(l) => timeline
            .track_matte_of(l)
            .is_some_and(|(matte, _)| matte.id == layer.id),
        _ => false,
    })
}

fn walk_active_layers<'a>(
    project: &'a RenderProject,
    timeline: &'a Timeline,
    fps: f64,
    range: std::ops::Range<i64>,
    visited_comps: &mut HashSet<String>,
    visit: &mut impl FnMut(&'a Layer, f64, std::ops::Range<i64>) -> Result<(), String>,
) -> Result<(), String> {
    for layer in timeline.layers() {
        let layer_end = layer.from.saturating_add(layer.duration_in_frames);
        if layer_end <= range.start || layer.from >= range.end {
            continue;
        }
        let overlap_start = layer.from.max(range.start);
        let overlap_end = layer_end.min(range.end);
        if overlap_start >= overlap_end {
            continue;
        }
        if !layer_is_export_active(timeline, layer, overlap_start) {
            continue;
        }
        visit(layer, fps, overlap_start..overlap_end)?;
        if let Content::Composition {
            id,
            source_start,
            speed,
            ..
        } = &layer.content
            && visited_comps.insert(id.clone())
        {
            if let Some(comp) = project.compositions.get(id) {
                let speed = if speed.is_finite() && *speed > 0.0 {
                    *speed
                } else {
                    1.0
                };
                let local_start = source_start
                    .saturating_add(((overlap_start - layer.from) as f64 * speed).floor() as i64)
                    .max(0);
                let local_end = source_start
                    .saturating_add(((overlap_end - layer.from) as f64 * speed).ceil() as i64)
                    .max(local_start + 1);
                walk_active_layers(
                    project,
                    &comp.timeline,
                    comp.fps,
                    local_start..local_end,
                    visited_comps,
                    visit,
                )?;
            }
            visited_comps.remove(id);
        }
    }
    Ok(())
}

pub(crate) fn validate_strict_export_providers(
    project: &RenderProject,
    range: std::ops::Range<i64>,
    hooks: &ExportHooks,
) -> Result<(), String> {
    let mut visited = HashSet::new();
    walk_active_layers(
        project,
        &project.timeline,
        project.fps,
        range,
        &mut visited,
        &mut |layer, _fps, _overlap| {
            if let Content::Video {
                stabilization,
                input_color,
                ..
            } = &layer.content
            {
                if stabilization.as_deref().is_some_and(|s| s.enabled)
                    && hooks.stage_provider.is_none()
                {
                    return Err(format!(
                        "strict export: clip `{}` enables stabilization, but no stabilization stage provider is registered",
                        layer.id
                    ));
                }
                if let Some(color_id) = input_color.as_deref().filter(|s| !s.is_empty())
                    && hooks.color_spaces.get(color_id).is_none()
                {
                    return Err(format!(
                        "strict export: clip `{}` uses unregistered inputColor `{color_id}` (no matching InputColorSpace provider is registered)",
                        layer.id
                    ));
                }
            }
            Ok(())
        },
    )
}

pub(crate) fn validate_strict_shadow_pieces(
    project: &RenderProject,
    range: std::ops::Range<i64>,
    files: &HashMap<String, PathBuf>,
) -> Result<(), String> {
    let mut visited = HashSet::new();
    walk_active_layers(
        project,
        &project.timeline,
        project.fps,
        range,
        &mut visited,
        &mut |layer, fps, overlap| {
            let Content::Video {
                media_id,
                clip,
                shadow_pieces,
                ..
            } = &layer.content
            else {
                return Ok(());
            };
            if shadow_pieces.is_empty() {
                return Ok(());
            }
            let source_fps = clip.source_fps.unwrap_or(fps).max(1.0);
            let source_rate = to_rate(source_fps);
            let rate_f = source_rate.num as f64 / source_rate.den as f64;
            let start_src = (source_seconds(clip, overlap.start, fps) * rate_f).round() as i64;
            let end_src =
                (source_seconds(clip, overlap.end.saturating_sub(1), fps) * rate_f).round() as i64;
            let (min_src, max_src) = if start_src <= end_src {
                (start_src, end_src)
            } else {
                (end_src, start_src)
            };
            let orig_path = files.get(media_id).map(PathBuf::as_path);
            for piece in shadow_pieces {
                let piece_end = piece.start_frame.saturating_add(piece.frames);
                if piece.frames <= 0 || piece_end <= min_src || piece.start_frame > max_src {
                    continue;
                }
                match resolve_piece_file(piece, orig_path, files) {
                    Some(path) => {
                        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                        if size == 0 {
                            return Err(format!(
                                "strict export: cleaned shadow piece `{}` for clip `{}` is empty",
                                path.display(),
                                layer.id
                            ));
                        }
                    }
                    None => {
                        return Err(format!(
                            "strict export: missing cleaned shadow piece `{}` for clip `{}` (job `{}`)",
                            describe_piece(piece),
                            layer.id,
                            piece.job_id,
                        ));
                    }
                }
            }
            Ok(())
        },
    )
}

#[cfg(test)]
#[path = "export_safety_tests.rs"]
mod tests;
