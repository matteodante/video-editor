use super::FrameDrawer;
use super::kits::{PathLookupFn, VideoKit};
use crate::video::VideoFrame;
use editor_core::project::{ShadowPiece, ShadowRange};
use editor_core::time::{Rate, to_rate};
use editor_core::timeline::video::frame_seconds;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub(crate) fn shadow_piece_cache_key(media_id: &str, piece: &ShadowPiece) -> String {
    let suffix = if piece.patch.is_some() {
        ":stacked-alpha"
    } else {
        ""
    };
    format!(
        "shadow:{media_id}:{}:{}:{}{suffix}",
        piece.job_id, piece.start_frame, piece.frames
    )
}

pub(crate) fn resolve_shadow_piece_index(
    shadow_pieces: &[ShadowPiece],
    shadow_ranges: &[ShadowRange],
    source_frame_idx: i64,
) -> Option<usize> {
    editor_core::project::resolve_shadow_piece_index(shadow_pieces, shadow_ranges, source_frame_idx)
}

fn source_frame(rate: Rate, seconds: f64) -> i64 {
    (seconds * (rate.num as f64 / rate.den as f64)).round() as i64
}

/// The cleaned piece shown at `seconds` of a source at `source_rate`; `None` when the original is shown there.
pub(crate) fn shadow_piece_at<'a>(
    shadow_pieces: &'a [ShadowPiece],
    shadow_ranges: &[ShadowRange],
    source_rate: Rate,
    seconds: f64,
) -> Option<&'a ShadowPiece> {
    let source_frame_idx = source_frame(source_rate, seconds);
    resolve_shadow_piece_index(shadow_pieces, shadow_ranges, source_frame_idx)
        .map(|i| &shadow_pieces[i])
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

pub(crate) fn resolve_shadow_piece_path(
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

pub(crate) fn describe_shadow_piece(piece: &ShadowPiece) -> String {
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

/// The picture of `media_id` at `seconds`, from the cleaned piece that covers it when there is one. A piece that cannot
/// be read is an error in an export and under [`VideoKit::require_providers`]; the preview shows the original instead.
#[allow(clippy::too_many_arguments)]
pub(crate) fn fetch_video_source_frame(
    drawer: &FrameDrawer<'_, '_>,
    kit: &VideoKit<'_>,
    encoder: &mut wgpu::CommandEncoder,
    layer: &editor_core::project::Layer,
    media_id: &str,
    orig_path: Option<&Path>,
    shadow_pieces: &[ShadowPiece],
    shadow_ranges: &[ShadowRange],
    source_fps: f64,
    seconds: f64,
    strict_export: bool,
) -> Result<Option<VideoFrame>, String> {
    let layer_id = layer.id.as_str();
    let strict = strict_export || kit.require_providers;
    if !shadow_pieces.is_empty() {
        let source_rate = to_rate(source_fps);
        if let Some(piece) = shadow_piece_at(shadow_pieces, shadow_ranges, source_rate, seconds) {
            let Some(from_path) = kit.frame_from_path else {
                if strict {
                    return Err(format!(
                        "missing shadow-piece video reader for clip `{layer_id}` (piece `{}`)",
                        describe_shadow_piece(piece),
                    ));
                }
                return (kit.frames)(encoder, layer_id, media_id, seconds)
                    .map_err(|e| format!("the video `{layer_id}`: {e}"));
            };
            let Some(piece_file) = resolve_shadow_piece_path(piece, orig_path, kit.original_path)
            else {
                if strict {
                    return Err(format!(
                        "missing cleaned shadow piece `{}` for clip `{layer_id}` (job `{}`)",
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
                Ok(Some(frame)) if !frame.offline => {
                    let Some(patch) = &piece.patch else {
                        return Ok(Some(frame));
                    };
                    let Some(mut original) = (kit.frames)(encoder, layer_id, media_id, seconds)
                        .map_err(|e| format!("the video `{layer_id}`: {e}"))?
                    else {
                        if strict {
                            return Err(format!("missing original for patch on `{layer_id}`"));
                        }
                        return Ok(None);
                    };
                    let apply = |encoder: &mut wgpu::CommandEncoder| {
                        if original.offline {
                            return Err("original is offline");
                        }
                        if frame.picture.dimensions()
                            != (
                                patch.width,
                                patch.height.checked_mul(2).ok_or("invalid height")?,
                            )
                        {
                            return Err("stacked video dimensions do not match");
                        }
                        let index = source_frame(source_rate, seconds) - piece.start_frame;
                        let origin = patch
                            .origins
                            .get(index as usize)
                            .ok_or("missing frame origin")?;
                        let native = layer
                            .source_size
                            .map(|(w, h)| (w as u32, h as u32))
                            .unwrap_or(original.size);
                        drawer.compositor.composite_patch(
                            drawer.device,
                            encoder,
                            &original.picture,
                            &frame.picture,
                            *origin,
                            native,
                        )
                    };
                    match apply(encoder) {
                        Ok(picture) => {
                            original.texture = picture.texture().cloned().map(Rc::new);
                            original.picture = Rc::new(picture);
                        }
                        Err(e) if strict => {
                            return Err(format!(
                                "invalid shadow patch `{}` on `{layer_id}`: {e}",
                                piece_file.display()
                            ));
                        }
                        Err(_) => {}
                    }
                    return Ok(Some(original));
                }
                Ok(Some(_)) if strict => {
                    return Err(format!(
                        "cleaned shadow piece `{}` for clip `{layer_id}` decoded offline",
                        piece_file.display(),
                    ));
                }
                Ok(None) if strict => {
                    return Err(format!(
                        "cleaned shadow piece `{}` for clip `{layer_id}` returned no frame at {rel_seconds:.3}s",
                        piece_file.display(),
                    ));
                }
                Ok(Some(frame)) if piece.patch.is_none() => return Ok(Some(frame)),
                Ok(_) => {}
                Err(e) if strict => {
                    return Err(format!(
                        "the shadow piece `{layer_id}` ({}): {e}",
                        piece_file.display(),
                    ));
                }
                Err(_) => {}
            }
        }
    }
    (kit.frames)(encoder, layer_id, media_id, seconds)
        .map_err(|e| format!("the video `{layer_id}`: {e}"))
}
