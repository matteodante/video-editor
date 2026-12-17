use crate::export::{ExportCodec, ExportHooks, sequence_audio_sidecar_path, sequence_frame_path};
use crate::render_queue::{RenderQueueJob, RenderQueueJobSpec};
use crate::scene::{place, resolve_shadow_piece};
use editor_core::compose::{
    Scene, layer_opacity, pin_layer, pre_pin_shape_frame, shape_frame, shape_frame_with_modifiers,
};
use editor_core::effects::{Effect, layer_ref};
use editor_core::project::{
    Content, Draw, Layer, RenderProject, ShadowPiece, Timeline, TrackMatteMode,
};
use editor_core::scene3d::scene_has_3d;
use editor_core::shape::shape_modifiers_from_metadata;
use editor_core::subtitle::resolve_subtitle_text;
use editor_core::timeline::motion_blur::plan_retime_frames;
use editor_core::timeline::video::source_frame;
use std::collections::HashMap;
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

fn effects_have_layer_ref(effects: &[Effect]) -> bool {
    effects.iter().any(|e| layer_ref(e).is_some())
}

fn layer_raw_effects(layer: &Layer) -> &[Effect] {
    layer.live_effects.as_deref().unwrap_or(&layer.effects)
}

fn media_probe_size(scene: &Scene<'_>, layer: &Layer) -> (u32, u32) {
    layer
        .source_size
        .map(|(w, h)| (w.round().max(1.0) as u32, h.round().max(1.0) as u32))
        .unwrap_or((
            scene.canvas.0.round().max(1.0) as u32,
            scene.canvas.1.round().max(1.0) as u32,
        ))
}

/// Whether `draw_layer` emits at least one layer item for a non-composition `layer` at `frame`
/// (matching `FrameDrawer::draw_layer` so track mattes and effects are visited only when read).
fn non_comp_draws_output(scene: &Scene<'_>, layer: &Layer, frame: i64, in_3d: bool) -> bool {
    if let Content::Subtitle(seg) = &layer.content
        && resolve_subtitle_text(seg, frame, layer.from, scene.fps).is_none()
    {
        return false;
    }
    if in_3d && layer.transform_3d.is_3d {
        return !matches!(layer.content, Content::Null);
    }
    match &layer.content {
        Content::Null => false,
        Content::GltfModel(_) | Content::Composition { .. } => true,
        Content::Image { .. } | Content::Video { .. } | Content::Lottie { .. } => {
            let size = media_probe_size(scene, layer);
            if layer.pin.is_some() {
                !matches!(pin_layer(scene, layer, Some(size), None, frame), Ok(None))
            } else {
                !matches!(place(scene, layer, size, frame), Ok(None))
            }
        }
        Content::Shape(style) => {
            let modifiers = shape_modifiers_from_metadata(layer.metadata.as_ref());
            let placed = if layer.pin.is_some() {
                pre_pin_shape_frame(scene, layer, style, frame)
            } else if !modifiers.is_empty() {
                shape_frame_with_modifiers(
                    scene,
                    layer,
                    style,
                    &[],
                    &modifiers,
                    layer.auto_orient,
                    frame,
                )
            } else {
                shape_frame(scene, layer, style, frame)
            };
            !matches!(placed, Ok(None))
                && (layer.pin.is_none()
                    || !matches!(pin_layer(scene, layer, None, None, frame), Ok(None)))
        }
        Content::Text(_) | Content::Subtitle(_) => {
            layer_opacity(scene, layer, frame) > 0.0
                && (layer.pin.is_none()
                    || !matches!(pin_layer(scene, layer, None, None, frame), Ok(None)))
        }
    }
}

/// Visits the layer `layer` itself and, for a composition, its nested layers at `Scene::inside`.
/// Returns whether `layer` emits output onto `scene` (which gates its track matte and effects).
fn visit_layer_body<F>(
    scene: &Scene<'_>,
    layer: &Layer,
    frame: i64,
    in_3d: bool,
    need_output: bool,
    reading: &mut Vec<(usize, String)>,
    visit: &mut F,
) -> Result<bool, String>
where
    F: FnMut(&Scene<'_>, &Layer, i64) -> Result<(), String>,
{
    visit(scene, layer, frame)?;
    match &layer.content {
        Content::Null => Ok(false),
        Content::Composition { .. } => {
            let Some((nested, local)) = scene.inside(scene.project, layer, frame) else {
                return Ok(false);
            };
            let size = (nested.canvas.0 as u32, nested.canvas.1 as u32);
            let bypass_2d_place =
                in_3d && (layer.transform_3d.is_3d || layer.collapse_transformations);
            if !bypass_2d_place
                && layer.pin.is_none()
                && matches!(place(scene, layer, size, frame), Ok(None))
            {
                return Ok(false);
            }
            let nested_3d = in_3d && layer.collapse_transformations;
            visit_exported_layers_inner(&nested, local, nested_3d, reading, visit)?;
            if bypass_2d_place {
                return Ok(!layer.collapse_transformations);
            }
            if layer.pin.is_some()
                && matches!(pin_layer(scene, layer, Some(size), None, frame), Ok(None))
            {
                return Ok(false);
            }
            Ok(true)
        }
        _ => Ok(!need_output || non_comp_draws_output(scene, layer, frame, in_3d)),
    }
}

/// Visits cross-layer effect inputs referenced by `effects` of `owner_id`, matching
/// `FrameDrawer::layer_inputs` (including hidden tracks/guide layers and cycle suppression).
fn visit_effect_inputs<F>(
    scene: &Scene<'_>,
    owner_id: &str,
    effects: &[Effect],
    frame: i64,
    reading: &mut Vec<(usize, String)>,
    visit: &mut F,
) -> Result<(), String>
where
    F: FnMut(&Scene<'_>, &Layer, i64) -> Result<(), String>,
{
    if !effects_have_layer_ref(effects) {
        return Ok(());
    }
    let timeline_ptr = std::ptr::from_ref(scene.timeline) as usize;
    reading.push((timeline_ptr, owner_id.to_owned()));
    let mut res = Ok(());
    for source_id in effects.iter().filter_map(layer_ref) {
        if reading
            .iter()
            .any(|(t, id)| *t == timeline_ptr && id == source_id)
        {
            continue;
        }
        let Some(source) = scene.timeline.layer(source_id) else {
            continue;
        };
        if !(source.from..source.from + source.duration_in_frames).contains(&frame) {
            continue;
        }
        let src_effects = layer_raw_effects(source);
        let need_output = effects_have_layer_ref(src_effects);
        match visit_layer_body(scene, source, frame, false, need_output, reading, visit) {
            Ok(true) => {
                if let Err(e) =
                    visit_effect_inputs(scene, &source.id, src_effects, frame, reading, visit)
                {
                    res = Err(e);
                    break;
                }
            }
            Ok(false) => {}
            Err(e) => {
                res = Err(e);
                break;
            }
        }
    }
    reading.pop();
    res
}

/// Visits one drawn layer (or transition participant) together with its track matte and
/// cross-layer effect inputs, returning whether the finished layer leaves output on `scene`.
fn visit_drawn_layer<F>(
    scene: &Scene<'_>,
    layer: &Layer,
    frame: i64,
    in_3d: bool,
    track_output: bool,
    reading: &mut Vec<(usize, String)>,
    visit: &mut F,
) -> Result<bool, String>
where
    F: FnMut(&Scene<'_>, &Layer, i64) -> Result<(), String>,
{
    let effects = layer_raw_effects(layer);
    let has_effect_refs = effects_have_layer_ref(effects);
    let has_matte = scene.timeline.track_matte_of(layer).is_some();
    let need_output = track_output || has_matte || has_effect_refs;
    let mut has_output = visit_layer_body(scene, layer, frame, in_3d, need_output, reading, visit)?;
    if has_output && let Some((matte, mode)) = scene.timeline.track_matte_of(layer) {
        let matte_active = (matte.from..matte.from + matte.duration_in_frames).contains(&frame);
        let matte_has_output = if matte_active {
            let matte_effects = layer_raw_effects(matte);
            let matte_need_output = effects_have_layer_ref(matte_effects)
                || matches!(mode, TrackMatteMode::Alpha | TrackMatteMode::Luma);
            let drawn = visit_layer_body(
                scene,
                matte,
                frame,
                false,
                matte_need_output,
                reading,
                visit,
            )?;
            if drawn {
                visit_effect_inputs(scene, &matte.id, matte_effects, frame, reading, visit)?;
            }
            drawn
        } else {
            false
        };
        if !matte_has_output && matches!(mode, TrackMatteMode::Alpha | TrackMatteMode::Luma) {
            has_output = false;
        }
    }
    if has_output && has_effect_refs {
        visit_effect_inputs(scene, &layer.id, effects, frame, reading, visit)?;
    }
    Ok(has_output)
}

/// Calls `visit` with each layer an export reads to draw `frame` of `scene`, as the drawer chooses them: what the
/// timeline draws, both sides of a transition, the track matte of each that draws something, layers read by
/// cross-layer effects on drawn layers/mattes/adjustments, and inside a nested composition the same at [`Scene::inside`].
fn visit_exported_layers<F>(scene: &Scene<'_>, frame: i64, visit: &mut F) -> Result<(), String>
where
    F: FnMut(&Scene<'_>, &Layer, i64) -> Result<(), String>,
{
    let in_3d = scene.timeline.layers().iter().any(|l| {
        l.transform_3d.is_3d
            || l.collapse_transformations
            || matches!(l.content, Content::GltfModel(_))
    }) && scene_has_3d(scene.project, scene, frame, true);
    let mut reading = Vec::new();
    visit_exported_layers_inner(scene, frame, in_3d, &mut reading, visit)
}

fn visit_exported_layers_inner<F>(
    scene: &Scene<'_>,
    frame: i64,
    in_3d: bool,
    reading: &mut Vec<(usize, String)>,
    visit: &mut F,
) -> Result<(), String>
where
    F: FnMut(&Scene<'_>, &Layer, i64) -> Result<(), String>,
{
    let draws = scene.timeline.draws_for_export(frame);
    let track_output = draws.iter().any(|d| {
        matches!(
            d,
            Draw::Adjustment(adj)
                if effects_have_layer_ref(adj.live_effects.as_deref().unwrap_or(&adj.effects))
        )
    });
    let mut scene_has_output = false;
    for draw in &draws {
        match draw {
            Draw::Layer(layer) => {
                if visit_drawn_layer(scene, layer, frame, in_3d, track_output, reading, visit)? {
                    scene_has_output = true;
                }
            }
            Draw::Transition(t) => {
                visit_drawn_layer(scene, &t.left, frame, false, false, reading, visit)?;
                visit_drawn_layer(scene, &t.right, frame, false, false, reading, visit)?;
                scene_has_output = true;
            }
            Draw::Adjustment(adj) => {
                if !scene_has_output {
                    continue;
                }
                let effects = adj.live_effects.as_deref().unwrap_or(&adj.effects);
                if effects.iter().any(|e| e.enabled) {
                    visit_effect_inputs(scene, &adj.id, effects, frame, reading, visit)?;
                }
            }
        }
    }
    Ok(())
}

/// Returns the first error `check` gives for a layer an export of `range` reads. The frames are walked only when some
/// layer of the project is `suspect`.
fn check_exported_layers(
    project: &RenderProject,
    range: std::ops::Range<i64>,
    suspect: impl Fn(&Layer) -> bool,
    mut check: impl FnMut(&Scene<'_>, &Layer, i64) -> Result<(), String>,
) -> Result<(), String> {
    let nested = project.compositions.values().map(|c| &c.timeline);
    let mut timelines = std::iter::once(&project.timeline).chain(nested);
    if !timelines.any(|t| t.layers().iter().any(&suspect)) {
        return Ok(());
    }
    let root = Scene::root(project);
    for frame in range {
        visit_exported_layers(&root, frame, &mut check)?;
    }
    Ok(())
}

pub(crate) fn validate_strict_export_providers(
    project: &RenderProject,
    range: std::ops::Range<i64>,
    hooks: &ExportHooks,
) -> Result<(), String> {
    let check = |layer: &Layer| {
        let Content::Video {
            stabilization,
            input_color,
            ..
        } = &layer.content
        else {
            return Ok(());
        };
        if stabilization.as_deref().is_some_and(|s| s.enabled) && hooks.stage_provider.is_none() {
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
        Ok(())
    };
    check_exported_layers(
        project,
        range,
        |layer| check(layer).is_err(),
        |_, layer, _| check(layer),
    )
}

fn check_piece_file(
    layer_id: &str,
    piece: &ShadowPiece,
    orig_path: Option<&Path>,
    files: &HashMap<String, PathBuf>,
) -> Result<(), String> {
    let Some(path) = resolve_piece_file(piece, orig_path, files) else {
        return Err(format!(
            "strict export: missing cleaned shadow piece `{}` for clip `{layer_id}` (job `{}`)",
            describe_piece(piece),
            piece.job_id,
        ));
    };
    if std::fs::metadata(&path).map_or(0, |m| m.len()) == 0 {
        return Err(format!(
            "strict export: cleaned shadow piece `{}` for clip `{layer_id}` is empty",
            path.display(),
        ));
    }
    Ok(())
}

pub(crate) fn validate_strict_shadow_pieces(
    project: &RenderProject,
    range: std::ops::Range<i64>,
    files: &HashMap<String, PathBuf>,
) -> Result<(), String> {
    let check = |layer: &Layer, piece: &ShadowPiece, media_id: &str| {
        let orig_path = files.get(media_id).map(PathBuf::as_path);
        check_piece_file(&layer.id, piece, orig_path, files)
    };
    check_exported_layers(
        project,
        range,
        |layer| match &layer.content {
            Content::Video {
                media_id,
                shadow_pieces,
                ..
            } => shadow_pieces
                .iter()
                .any(|piece| check(layer, piece, media_id).is_err()),
            _ => false,
        },
        |scene, layer, frame| {
            let Content::Video {
                media_id,
                clip,
                motion_blur,
                shadow_pieces,
                shadow_ranges,
                ..
            } = &layer.content
            else {
                return Ok(());
            };
            if shadow_pieces.is_empty() {
                return Ok(());
            }
            if let Some(mb) = motion_blur {
                let planned = plan_retime_frames(clip, mb, scene.fps, frame, None)
                    .map_err(|e| format!("strict export: motion blur `{}`: {e}", layer.id))?;
                for idx in planned.needed {
                    if let Some(piece) = resolve_shadow_piece(shadow_pieces, shadow_ranges, idx) {
                        check(layer, piece, media_id)?;
                    }
                }
                return Ok(());
            }
            let idx = source_frame(clip, frame, scene.fps).max(0);
            match resolve_shadow_piece(shadow_pieces, shadow_ranges, idx) {
                Some(piece) => check(layer, piece, media_id),
                None => Ok(()),
            }
        },
    )
}

#[cfg(test)]
#[path = "export_safety_tests.rs"]
mod tests;
