use super::kits::{PathLookupFn, VideoKit};
use crate::video::VideoFrame;
use editor_core::project::{ShadowPiece, ShadowRange};
use editor_core::time::to_rate;
use editor_core::timeline::video::frame_seconds;
use std::path::{Path, PathBuf};

pub(super) fn shadow_piece_cache_key(media_id: &str, piece: &ShadowPiece) -> String {
    format!(
        "shadow:{}:{}:{}:{}",
        media_id, piece.job_id, piece.start_frame, piece.frames
    )
}

fn resolve_shadow_piece<'a>(
    shadow_pieces: &'a [ShadowPiece],
    shadow_ranges: &[ShadowRange],
    source_frame_idx: i64,
) -> Option<&'a ShadowPiece> {
    let mut newest_covering: Option<&ShadowPiece> = None;
    for piece in shadow_pieces.iter().rev() {
        let piece_frame = source_frame_idx - piece.start_frame;
        if piece_frame < 0 || piece_frame >= piece.frames {
            continue;
        }
        if !piece.job_id.is_empty()
            && shadow_ranges.iter().any(|r| {
                r.job_id == piece.job_id
                    && r.start_frame <= source_frame_idx
                    && source_frame_idx < r.end_frame
            })
        {
            return Some(piece);
        }
        if newest_covering.is_none() {
            newest_covering = Some(piece);
        }
    }
    newest_covering
}

fn is_safe_rel_piece_path(p: &Path) -> bool {
    let mut has_component = false;
    for comp in p.components() {
        match comp {
            std::path::Component::Normal(_) => has_component = true,
            _ => return false,
        }
    }
    has_component
}

fn is_single_file_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('\0') && !name.contains('/') && !name.contains('\\') && {
        let mut comps = Path::new(name).components();
        matches!(comps.next(), Some(std::path::Component::Normal(_))) && comps.next().is_none()
    }
}

fn resolve_shadow_piece_path(
    piece: &ShadowPiece,
    orig_path: Option<&Path>,
    lookup: Option<&PathLookupFn<'_>>,
) -> Option<PathBuf> {
    if let Some(lookup) = lookup {
        if let Some(rel) = piece.path.as_deref()
            && is_safe_rel_piece_path(Path::new(rel))
            && let Some(p) = lookup(rel).filter(|p| p.is_file())
        {
            return Some(p);
        }
        if !piece.job_id.is_empty()
            && let Some(p) = lookup(&piece.job_id).filter(|p| p.is_file())
        {
            return Some(p);
        }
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

fn describe_shadow_piece(piece: &ShadowPiece) -> String {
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn fetch_video_source_frame(
    kit: &VideoKit<'_>,
    encoder: &mut wgpu::CommandEncoder,
    layer_id: &str,
    media_id: &str,
    orig_path: Option<&Path>,
    shadow_pieces: &[ShadowPiece],
    shadow_ranges: &[ShadowRange],
    source_fps: f64,
    seconds: f64,
) -> Result<Option<VideoFrame>, String> {
    fetch_video_source_frame_mode(
        kit,
        encoder,
        layer_id,
        media_id,
        orig_path,
        shadow_pieces,
        shadow_ranges,
        source_fps,
        seconds,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn fetch_video_source_frame_mode(
    kit: &VideoKit<'_>,
    encoder: &mut wgpu::CommandEncoder,
    layer_id: &str,
    media_id: &str,
    orig_path: Option<&Path>,
    shadow_pieces: &[ShadowPiece],
    shadow_ranges: &[ShadowRange],
    source_fps: f64,
    seconds: f64,
    strict_export: bool,
) -> Result<Option<VideoFrame>, String> {
    if !shadow_pieces.is_empty() {
        let source_rate = to_rate(source_fps);
        let source_frame_idx =
            (seconds * (source_rate.num as f64 / source_rate.den as f64)).round() as i64;
        if let Some(piece) = resolve_shadow_piece(shadow_pieces, shadow_ranges, source_frame_idx) {
            let Some(from_path) = kit.frame_from_path else {
                if strict_export {
                    return Err(format!(
                        "strict export: missing shadow-piece video reader for clip `{layer_id}` (piece `{}`)",
                        describe_shadow_piece(piece),
                    ));
                }
                return (kit.frames)(encoder, layer_id, media_id, seconds)
                    .map_err(|e| format!("the video `{layer_id}`: {e}"));
            };
            let Some(piece_file) = resolve_shadow_piece_path(piece, orig_path, kit.original_path)
            else {
                if strict_export {
                    return Err(format!(
                        "strict export: missing cleaned shadow piece `{}` for clip `{layer_id}` (job `{}`)",
                        describe_shadow_piece(piece),
                        piece.job_id,
                    ));
                }
                return (kit.frames)(encoder, layer_id, media_id, seconds)
                    .map_err(|e| format!("the video `{layer_id}`: {e}"));
            };
            let piece_start_seconds = frame_seconds(source_rate, piece.start_frame);
            let rel_seconds = (seconds - piece_start_seconds).max(0.0);
            let cache_key = shadow_piece_cache_key(media_id, piece);
            match from_path(encoder, layer_id, &cache_key, &piece_file, rel_seconds) {
                Ok(Some(frame)) if !frame.offline => return Ok(Some(frame)),
                Ok(Some(_)) if strict_export => {
                    return Err(format!(
                        "strict export: cleaned shadow piece `{}` for clip `{layer_id}` decoded offline",
                        piece_file.display(),
                    ));
                }
                Ok(None) if strict_export => {
                    return Err(format!(
                        "strict export: cleaned shadow piece `{}` for clip `{layer_id}` returned no frame at {rel_seconds:.3}s",
                        piece_file.display(),
                    ));
                }
                Ok(Some(frame)) => return Ok(Some(frame)),
                Ok(None) => {}
                Err(e) => {
                    return Err(format!(
                        "the shadow piece `{layer_id}` ({}): {e}",
                        piece_file.display(),
                    ));
                }
            }
        }
    }
    (kit.frames)(encoder, layer_id, media_id, seconds)
        .map_err(|e| format!("the video `{layer_id}`: {e}"))
}
