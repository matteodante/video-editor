use editor_core::project::{ExtraAssetKind, Project, TrimmedMediaOffset};
use editor_media::encode_trim::trim_remux_media;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

pub const COLLECT_MANIFEST_SCHEMA_VERSION: u32 = 1;
pub const COLLECT_MANIFEST_FILE_NAME: &str = "collect-manifest.json";
pub const COLLECT_PROJECT_FILE_NAME: &str = "project.json";

const SIDECAR_EXTENSIONS: &[&str] = &["srt", "vtt", "ass", "transcript.json"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CollectMode {
    Full,
    Trimmed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectOptions {
    pub destination_dir: PathBuf,
    pub mode: CollectMode,
    /// Handle frames added before and after each clip's used source range in `Trimmed` mode.
    pub handle_frames: u32,
    /// Optional explicit sidecar files (subtitles/transcripts) to include alongside auto-discovered sidecars.
    #[serde(default)]
    pub extra_sidecars: Vec<PathBuf>,
}

impl Default for CollectOptions {
    fn default() -> Self {
        Self {
            destination_dir: PathBuf::new(),
            mode: CollectMode::Full,
            handle_frames: 24,
            extra_sidecars: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CollectAssetKind {
    Media,
    Lut,
    Ocio,
    Shadow,
    Sidecar,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectManifestEntry {
    pub id: String,
    pub kind: CollectAssetKind,
    pub source_path: String,
    pub relative_path: String,
    pub bytes: u64,
    pub sha256: String,
    pub trimmed: bool,
    pub handle_frames: u32,
    pub trim_start_frame: Option<i64>,
    pub trim_end_frame: Option<i64>,
    pub trim_offset_frames: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectManifest {
    pub schema_version: u32,
    pub mode: CollectMode,
    pub handle_frames: u32,
    pub project_file: String,
    pub total_bytes: u64,
    pub collected_count: usize,
    pub trimmed_count: usize,
    pub entries: Vec<CollectManifestEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectSummary {
    pub destination_dir: String,
    pub project_path: String,
    pub manifest_path: String,
    pub mode: CollectMode,
    pub handle_frames: u32,
    pub total_bytes: u64,
    pub collected_count: usize,
    pub trimmed_count: usize,
    pub manifest: CollectManifest,
}

fn validate_destination_dir(dest: &Path, sources: &[PathBuf]) -> Result<(), String> {
    if dest.as_os_str().is_empty() {
        return Err("collect destination directory is empty".into());
    }
    for comp in dest.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(format!(
                "collect destination `{}` must not contain parent-directory traversal (`..`)",
                dest.display()
            ));
        }
    }
    if dest.exists() && !dest.is_dir() {
        return Err(format!(
            "collect destination `{}` is an existing file, not a directory",
            dest.display()
        ));
    }

    let normalized_dest = canonicalize_best_effort(dest);
    for src in sources {
        let normalized_src = canonicalize_best_effort(src);
        if normalized_dest == normalized_src {
            return Err(format!(
                "collect destination `{}` must not match source asset `{}`",
                dest.display(),
                src.display()
            ));
        }
        if normalized_src.starts_with(&normalized_dest) {
            return Err(format!(
                "collect destination `{}` must not contain source asset `{}`",
                dest.display(),
                src.display()
            ));
        }
        if normalized_dest.starts_with(&normalized_src) {
            return Err(format!(
                "collect destination `{}` must not lie inside source asset `{}`",
                dest.display(),
                src.display()
            ));
        }
    }
    Ok(())
}

fn strip_windows_verbatim_prefix(path: PathBuf) -> PathBuf {
    let Some(s) = path.to_str() else {
        return path;
    };
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        // Never strip `\\?\UNC\...` into a local path; keep verbatim UNC prefix so
        // network paths are rejected by `validate_local_ocio_path` and OCIO checks.
        if rest.len() >= 4 && rest[..4].eq_ignore_ascii_case(r"UNC\") {
            return path;
        }
        let bytes = rest.as_bytes();
        if bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'\\' || bytes[2] == b'/')
        {
            return PathBuf::from(rest);
        }
    }
    path
}

fn canonicalize_best_effort(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return strip_windows_verbatim_prefix(canon);
    }
    let mut cur = path.to_path_buf();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while !cur.exists() {
        let Some(name) = cur.file_name() else {
            break;
        };
        tail.push(name.to_os_string());
        if !cur.pop() {
            break;
        }
    }
    let mut base = fs::canonicalize(&cur)
        .map(strip_windows_verbatim_prefix)
        .unwrap_or(cur);
    for part in tail.into_iter().rev() {
        base.push(part);
    }
    strip_windows_verbatim_prefix(base)
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn sanitize_filename(path: &Path, fallback_stem: &str) -> String {
    let raw = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(fallback_stem)
        .trim();
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(
            ch,
            '/' | '\\' | '\0' | ':' | '<' | '>' | '"' | '|' | '?' | '*'
        ) || ch.is_control()
        {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    // Windows silently strips trailing dots and spaces, which causes invalid paths or collisions.
    let trimmed = out.trim_end_matches(['.', ' ']);
    if trimmed.trim_matches('.').is_empty() {
        return fallback_stem.to_owned();
    }
    let clean = trimmed.to_owned();
    let first_stem = clean.split('.').next().unwrap_or("");
    if is_windows_reserved_stem(first_stem) {
        format!("_{clean}")
    } else {
        clean
    }
}

fn allocate_unique_rel_path(
    subdir: &str,
    source_path: &Path,
    fallback_stem: &str,
    used_lower: &mut HashSet<String>,
) -> String {
    let clean = sanitize_filename(source_path, fallback_stem);
    let candidate = format!("{subdir}/{clean}");
    if used_lower.insert(candidate.to_ascii_lowercase()) {
        return candidate;
    }

    let (stem, ext) = split_filename_stem_ext(&clean);
    let mut index = 2u32;
    loop {
        let next_name = if ext.is_empty() {
            format!("{stem}_{index}")
        } else {
            format!("{stem}_{index}.{ext}")
        };
        let next_rel = format!("{subdir}/{next_name}");
        if used_lower.insert(next_rel.to_ascii_lowercase()) {
            return next_rel;
        }
        index = index.saturating_add(1);
    }
}

fn split_filename_stem_ext(name: &str) -> (&str, &str) {
    if let Some(stem) = name.strip_suffix(".transcript.json") {
        return (stem, "transcript.json");
    }
    match name.rfind('.') {
        Some(idx) if idx > 0 && idx + 1 < name.len() => (&name[..idx], &name[idx + 1..]),
        _ => (name, ""),
    }
}

fn copy_and_hash(source: &Path, dest: &Path) -> Result<(u64, String), String> {
    if canonicalize_best_effort(source) == canonicalize_best_effort(dest) {
        return Err(format!(
            "refusing to copy `{}` onto itself",
            source.display()
        ));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("create dir `{}`: {e}", parent.display()))?;
    }
    let input =
        File::open(source).map_err(|e| format!("open source `{}`: {e}", source.display()))?;
    let output =
        File::create(dest).map_err(|e| format!("create destination `{}`: {e}", dest.display()))?;

    let mut reader = BufReader::with_capacity(64 * 1024, input);
    let mut writer = BufWriter::with_capacity(64 * 1024, output);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;

    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("read `{}`: {e}", source.display()))?;
        if n == 0 {
            break;
        }
        writer
            .write_all(&buf[..n])
            .map_err(|e| format!("write `{}`: {e}", dest.display()))?;
        hasher.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    writer
        .flush()
        .map_err(|e| format!("flush `{}`: {e}", dest.display()))?;
    Ok((total, hex_lower(&hasher.finalize())))
}

fn hash_file(path: &Path) -> Result<(u64, String), String> {
    let input = File::open(path).map_err(|e| format!("open `{}`: {e}", path.display()))?;
    let mut reader = BufReader::with_capacity(64 * 1024, input);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("read `{}`: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    Ok((total, hex_lower(&hasher.finalize())))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn discover_sidecars_for(media_path: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Some(parent) = media_path.parent() else {
        return found;
    };
    let Some(stem) = media_path.file_stem().and_then(|s| s.to_str()) else {
        return found;
    };
    for ext in SIDECAR_EXTENSIONS {
        let cand = parent.join(format!("{stem}.{ext}"));
        if cand.is_file() {
            found.push(cand);
        }
    }
    found
}

fn atomic_write_text(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("create dir `{}`: {e}", parent.display()))?;
    }
    let seq = crate::proxy::next_tmp_seq();
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("project");
    let tmp = path.with_file_name(format!("{file_name}.tmp.{}.{seq}", std::process::id()));
    let write_res = (|| -> Result<(), String> {
        let mut f =
            fs::File::create(&tmp).map_err(|e| format!("create temp `{}`: {e}", tmp.display()))?;
        f.write_all(text.as_bytes())
            .map_err(|e| format!("write temp `{}`: {e}", tmp.display()))?;
        f.sync_all()
            .map_err(|e| format!("sync temp `{}`: {e}", tmp.display()))?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    let max_attempts: usize = if cfg!(windows) { 6 } else { 1 };
    for attempt in 0..max_attempts {
        match fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let transient = cfg!(windows)
                    && (err.kind() == std::io::ErrorKind::PermissionDenied
                        || matches!(err.raw_os_error(), Some(5 | 32 | 33)));
                if transient && attempt + 1 < max_attempts {
                    std::thread::sleep(std::time::Duration::from_millis(15 * (attempt as u64 + 1)));
                    continue;
                }
                let _ = fs::remove_file(&tmp);
                return Err(format!(
                    "rename `{}` -> `{}`: {err}",
                    tmp.display(),
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

/// Resolves every relative path stored in a collected `Project::media` map against `collected_dir`.
pub fn resolve_collected_media_map(
    collected_dir: &Path,
    project: &Project,
) -> HashMap<String, PathBuf> {
    project
        .media
        .iter()
        .map(|(id, rel)| {
            let p = Path::new(rel);
            let resolved = if p.is_absolute() {
                p.to_path_buf()
            } else {
                collected_dir.join(p)
            };
            (id.clone(), resolved)
        })
        .collect()
}

/// Collects all media, LUTs, local OCIO config, shadow pieces, and subtitle/transcript sidecars
/// referenced by `project_json` into a portable self-contained directory at `options.destination_dir`,
/// writing a rewritten `project.json` and deterministic `collect-manifest.json`.
pub fn collect_project_files(
    project_json: &str,
    media_files: &HashMap<String, PathBuf>,
    options: &CollectOptions,
) -> Result<CollectSummary, String> {
    let mut project = Project::parse(project_json).map_err(|e| e.to_string())?;
    let usages = project.collect_media_usages();
    let extra_assets = project.collect_extra_assets();
    let inline_luts = project.collect_inline_cube_luts();

    let mut resolved_media: BTreeMap<String, PathBuf> = BTreeMap::new();
    for media_id in usages.keys() {
        let candidate = media_files
            .get(media_id)
            .cloned()
            .or_else(|| project.media.get(media_id).map(PathBuf::from))
            .ok_or_else(|| format!("missing source path for referenced media `{media_id}`"))?;
        if !candidate.is_file() {
            return Err(format!(
                "referenced media `{media_id}` does not exist at `{}`",
                candidate.display()
            ));
        }
        resolved_media.insert(media_id.clone(), candidate);
    }

    let mut all_sources: Vec<PathBuf> = resolved_media.values().cloned().collect();
    for extra in &extra_assets {
        let p = PathBuf::from(&extra.path);
        if p.is_file() {
            all_sources.push(p);
        }
    }
    for sidecar in &options.extra_sidecars {
        if sidecar.is_file() {
            all_sources.push(sidecar.clone());
        }
    }
    validate_destination_dir(&options.destination_dir, &all_sources)?;
    fs::create_dir_all(&options.destination_dir).map_err(|e| {
        format!(
            "create destination `{}`: {e}",
            options.destination_dir.display()
        )
    })?;

    let mut used_rel_paths: HashSet<String> = HashSet::new();
    let mut entries: Vec<CollectManifestEntry> = Vec::new();
    let mut new_media_paths: HashMap<String, String> = HashMap::new();
    let mut trim_offsets: HashMap<String, TrimmedMediaOffset> = HashMap::new();
    let mut discovered_sidecars: BTreeSet<PathBuf> = BTreeSet::new();
    for s in &options.extra_sidecars {
        if s.is_file() {
            discovered_sidecars.insert(s.clone());
        }
    }

    let mut trimmed_count = 0usize;

    for (media_id, source_path) in &resolved_media {
        for sidecar in discover_sidecars_for(source_path) {
            discovered_sidecars.insert(sidecar);
        }

        let rel_path =
            allocate_unique_rel_path("media", source_path, media_id, &mut used_rel_paths);
        let dest_path = options.destination_dir.join(&rel_path);
        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("create media dir `{}`: {e}", parent.display()))?;
        }

        let usage = usages.get(media_id);
        let mut trimmed = false;
        let mut trim_start_frame: Option<i64> = None;
        let mut trim_end_frame: Option<i64> = None;
        let mut trim_offset_frames: i64 = 0;

        let (bytes, sha256) = if options.mode == CollectMode::Trimmed
            && let Some(u) = usage
            && u.trimmable
            && u.max_source_frame > u.min_source_frame
        {
            let handle = i64::from(options.handle_frames);
            let req_start_frame = u.min_source_frame.saturating_sub(handle).max(0);
            let req_end_frame = u.max_source_frame.saturating_add(handle);
            let fps = u.source_fps.max(1.0);
            let req_start_sec = req_start_frame as f64 / fps;
            let req_end_sec = req_end_frame as f64 / fps;

            if canonicalize_best_effort(source_path) == canonicalize_best_effort(&dest_path) {
                return Err(format!(
                    "refusing to trim `{}` onto itself",
                    source_path.display()
                ));
            }
            match trim_remux_media(source_path, &dest_path, req_start_sec, req_end_sec) {
                Ok(res) => {
                    let actual_offset = (res.actual_start_seconds * fps).round().max(0.0) as i64;
                    let new_dur = (res.duration_seconds * fps).round().max(1.0);
                    let covers_used = actual_offset <= u.min_source_frame
                        && actual_offset.saturating_add(new_dur as i64) >= u.max_source_frame;
                    if covers_used {
                        trimmed = true;
                        trimmed_count = trimmed_count.saturating_add(1);
                        trim_offset_frames = actual_offset;
                        trim_start_frame = Some(actual_offset);
                        trim_end_frame = Some(actual_offset.saturating_add(new_dur as i64));
                        trim_offsets.insert(
                            media_id.clone(),
                            TrimmedMediaOffset {
                                offset_frames: actual_offset,
                                new_duration_frames: Some(new_dur),
                            },
                        );
                        hash_file(&dest_path)?
                    } else {
                        // Keyframe seek landed past required range or output did not cover full used range:
                        // remove incomplete trim and fall back cleanly to full copy.
                        let _ = fs::remove_file(&dest_path);
                        copy_and_hash(source_path, &dest_path)?
                    }
                }
                Err(_) => {
                    // Clean fallback to full copy for still images or non-remuxable containers.
                    copy_and_hash(source_path, &dest_path)?
                }
            }
        } else {
            copy_and_hash(source_path, &dest_path)?
        };

        new_media_paths.insert(media_id.clone(), rel_path.clone());
        entries.push(CollectManifestEntry {
            id: media_id.clone(),
            kind: CollectAssetKind::Media,
            source_path: source_path.to_string_lossy().into_owned(),
            relative_path: rel_path,
            bytes,
            sha256,
            trimmed,
            handle_frames: if trimmed { options.handle_frames } else { 0 },
            trim_start_frame,
            trim_end_frame,
            trim_offset_frames,
        });
    }

    let mut lut_map: HashMap<String, String> = HashMap::new();
    let mut shadow_map: HashMap<String, String> = HashMap::new();
    let mut ocio_dest_abs: Option<String> = None;
    let mut seen_extras: HashSet<(ExtraAssetKind, String)> = HashSet::new();

    for extra in &extra_assets {
        if !seen_extras.insert((extra.kind, extra.path.clone())) {
            continue;
        }
        let src = PathBuf::from(&extra.path);
        if !src.is_file() {
            return Err(format!(
                "referenced asset `{}` does not exist",
                src.display()
            ));
        }
        let (subdir, kind, fallback) = match extra.kind {
            ExtraAssetKind::Lut => ("luts", CollectAssetKind::Lut, "look.cube"),
            ExtraAssetKind::Ocio => ("color", CollectAssetKind::Ocio, "config.ocio"),
            ExtraAssetKind::ShadowPiece => ("shadow", CollectAssetKind::Shadow, "shadow.mp4"),
        };
        let rel_path = allocate_unique_rel_path(subdir, &src, fallback, &mut used_rel_paths);
        let dest_path = options.destination_dir.join(&rel_path);
        let (bytes, sha256) = copy_and_hash(&src, &dest_path)?;

        match extra.kind {
            ExtraAssetKind::Lut => {
                lut_map.insert(extra.path.clone(), rel_path.clone());
            }
            ExtraAssetKind::ShadowPiece => {
                shadow_map.insert(extra.path.clone(), rel_path.clone());
            }
            ExtraAssetKind::Ocio => {
                // `ColorManagement::check` requires either `ocio://` or a local canonical path
                // without `\\?\` or UNC prefixes so opening the collected project validates
                // cleanly across macOS and Windows; the portable relative path is also recorded
                // in `collect-manifest.json`.
                let ocio_str = canonicalize_best_effort(&dest_path)
                    .to_string_lossy()
                    .into_owned();
                if ocio_str.starts_with(r"\\") || ocio_str.starts_with("//") {
                    return Err(format!(
                        "collected OCIO config path `{ocio_str}` is a network or verbatim UNC path and cannot be opened locally"
                    ));
                }
                ocio_dest_abs = Some(ocio_str);
            }
        }
        entries.push(CollectManifestEntry {
            id: rel_path.clone(),
            kind,
            source_path: src.to_string_lossy().into_owned(),
            relative_path: rel_path,
            bytes,
            sha256,
            trimmed: false,
            handle_frames: 0,
            trim_start_frame: None,
            trim_end_frame: None,
            trim_offset_frames: 0,
        });
    }

    let mut seen_inline_luts: HashSet<(String, String)> = HashSet::new();
    for inline_lut in &inline_luts {
        if !seen_inline_luts.insert((inline_lut.id.clone(), inline_lut.contents.clone())) {
            continue;
        }
        let pseudo_name = if inline_lut.id.to_ascii_lowercase().ends_with(".cube") {
            PathBuf::from(&inline_lut.id)
        } else {
            PathBuf::from(format!("{}.cube", inline_lut.id))
        };
        let rel_path =
            allocate_unique_rel_path("luts", &pseudo_name, "look.cube", &mut used_rel_paths);
        let dest_path = options.destination_dir.join(&rel_path);
        atomic_write_text(&dest_path, &inline_lut.contents)?;
        let (bytes, sha256) = hash_file(&dest_path)?;
        entries.push(CollectManifestEntry {
            id: format!("lut:{}", inline_lut.id),
            kind: CollectAssetKind::Lut,
            source_path: format!("inline:{}", inline_lut.id),
            relative_path: rel_path,
            bytes,
            sha256,
            trimmed: false,
            handle_frames: 0,
            trim_start_frame: None,
            trim_end_frame: None,
            trim_offset_frames: 0,
        });
    }

    for sidecar in &discovered_sidecars {
        let is_lut = sidecar
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cube"));
        let (subdir, kind, fallback) = if is_lut {
            ("luts", CollectAssetKind::Lut, "look.cube")
        } else {
            ("sidecars", CollectAssetKind::Sidecar, "sidecar.srt")
        };
        let rel_path = allocate_unique_rel_path(subdir, sidecar, fallback, &mut used_rel_paths);
        let dest_path = options.destination_dir.join(&rel_path);
        let (bytes, sha256) = copy_and_hash(sidecar, &dest_path)?;
        entries.push(CollectManifestEntry {
            id: rel_path.clone(),
            kind,
            source_path: sidecar.to_string_lossy().into_owned(),
            relative_path: rel_path,
            bytes,
            sha256,
            trimmed: false,
            handle_frames: 0,
            trim_start_frame: None,
            trim_end_frame: None,
            trim_offset_frames: 0,
        });
    }

    project.rewrite_for_collect(
        &new_media_paths,
        &trim_offsets,
        &lut_map,
        &shadow_map,
        ocio_dest_abs.as_deref(),
    );

    let rewritten_engine_json = project.to_json().map_err(|e| e.to_string())?;
    let rev = editor_core::project::io::document_revision(project_json).unwrap_or(1);
    let final_project_json = editor_core::project::io::saved_project_json(
        &rewritten_engine_json,
        Some(project_json),
        None,
        rev,
    )?;

    let project_path = options.destination_dir.join(COLLECT_PROJECT_FILE_NAME);
    atomic_write_text(&project_path, &final_project_json)?;

    entries.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| a.relative_path.cmp(&b.relative_path))
    });
    let total_bytes: u64 = entries.iter().map(|e| e.bytes).sum();
    let collected_count = entries.len();

    let manifest = CollectManifest {
        schema_version: COLLECT_MANIFEST_SCHEMA_VERSION,
        mode: options.mode,
        handle_frames: match options.mode {
            CollectMode::Full => 0,
            CollectMode::Trimmed => options.handle_frames,
        },
        project_file: COLLECT_PROJECT_FILE_NAME.to_owned(),
        total_bytes,
        collected_count,
        trimmed_count,
        entries,
    };

    let mut manifest_json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| format!("serialize collect manifest: {e}"))?;
    manifest_json.push('\n');
    let manifest_path = options.destination_dir.join(COLLECT_MANIFEST_FILE_NAME);
    atomic_write_text(&manifest_path, &manifest_json)?;

    Ok(CollectSummary {
        destination_dir: options.destination_dir.to_string_lossy().into_owned(),
        project_path: project_path.to_string_lossy().into_owned(),
        manifest_path: manifest_path.to_string_lossy().into_owned(),
        mode: options.mode,
        handle_frames: manifest.handle_frames,
        total_bytes,
        collected_count,
        trimmed_count,
        manifest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::EngineApi;
    use editor_core::project::Content;

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "editor-collect-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn fixture_mp4(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join(name)
    }

    #[test]
    fn full_copy_manifest_integrity_sidecars_luts_and_round_trip_open() {
        let work = temp_dir("full-copy");
        let src_dir = work.join("sources");
        fs::create_dir_all(&src_dir).expect("src dir");

        let video_src = fixture_mp4("testsrc2-256x144-30fps.mp4");
        let copied_video = src_dir.join("scene_a.mp4");
        fs::copy(&video_src, &copied_video).expect("copy fixture");

        let sidecar_srt = src_dir.join("scene_a.srt");
        fs::write(&sidecar_srt, "1\n00:00:00,000 --> 00:00:01,000\nHello\n").expect("write srt");

        let image_src = src_dir.join("still.png");
        fs::write(&image_src, b"\x89PNG\r\n\x1a\nstill-image-payload").expect("write png");

        let inline_cube = "TITLE \"Test\"\nLUT_3D_SIZE 2\n\
0.0 0.0 0.0\n1.0 0.0 0.0\n0.0 1.0 0.0\n1.0 1.0 0.0\n\
0.0 0.0 1.0\n1.0 0.0 1.0\n0.0 1.0 1.0\n1.0 1.0 1.0\n";

        let project_json = format!(
            r##"{{
  "schemaVersion": "2.1",
  "revision": 5,
  "id": "proj-collect-1",
  "name": "Portable Test",
  "metadata": {{ "width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000" }},
  "media": {{
    "m-vid": {},
    "m-img": {}
  }},
  "timeline": {{
    "tracks": [
      {{ "id": "t0", "name": "V1", "kind": "video", "height": 72, "visible": true, "muted": false, "solo": false, "order": 0, "items": [] }}
    ],
    "items": [
      {{
        "id": "v1",
        "type": "video",
        "trackId": "t0",
        "mediaId": "m-vid",
        "from": 0,
        "durationInFrames": 30,
        "sourceStart": 10,
        "sourceEnd": 40,
        "sourceFps": 30,
        "look": {{ "id": "custom-grade", "intensity": 0.8, "cube": {} }}
      }},
      {{
        "id": "i1",
        "type": "image",
        "trackId": "t0",
        "mediaId": "m-img",
        "from": 30,
        "durationInFrames": 15
      }}
    ],
    "transitions": [],
    "keyframes": [],
    "compositions": []
  }}
}}"##,
            serde_json::to_string(&copied_video.to_string_lossy().into_owned()).expect("json"),
            serde_json::to_string(&image_src.to_string_lossy().into_owned()).expect("json"),
            serde_json::to_string(inline_cube).expect("json"),
        );

        let dest = work.join("collected");
        let summary = collect_project_files(
            &project_json,
            &HashMap::new(),
            &CollectOptions {
                destination_dir: dest.clone(),
                mode: CollectMode::Full,
                handle_frames: 0,
                extra_sidecars: Vec::new(),
            },
        )
        .expect("collect full copy");

        assert_eq!(summary.mode, CollectMode::Full);
        assert_eq!(summary.trimmed_count, 0);
        // 2 media + 1 LUT + 1 discovered .srt sidecar
        assert_eq!(summary.collected_count, 4);
        assert!(Path::new(&summary.project_path).is_file());
        assert!(Path::new(&summary.manifest_path).is_file());

        // Verify every manifest entry SHA-256 and byte length matches disk.
        let disk_manifest: CollectManifest = serde_json::from_str(
            &fs::read_to_string(&summary.manifest_path).expect("read manifest"),
        )
        .expect("parse manifest");
        assert_eq!(disk_manifest, summary.manifest);
        for entry in &disk_manifest.entries {
            let file_path = dest.join(&entry.relative_path);
            assert!(file_path.is_file(), "missing {}", file_path.display());
            let (actual_bytes, actual_sha) = hash_file(&file_path).expect("hash collected file");
            assert_eq!(actual_bytes, entry.bytes);
            assert_eq!(actual_sha, entry.sha256);
            assert!(!entry.relative_path.contains('\\'));
        }

        // Round-trip open the collected project.json in EngineApi!
        let collected_json = fs::read_to_string(&summary.project_path).expect("read project");
        let parsed = Project::parse(&collected_json).expect("parse collected project");
        assert_eq!(
            parsed.media.get("m-vid").map(String::as_str),
            Some("media/scene_a.mp4")
        );
        assert_eq!(
            parsed.media.get("m-img").map(String::as_str),
            Some("media/still.png")
        );
        let resolved_map = resolve_collected_media_map(&dest, &parsed);
        let api =
            EngineApi::open(&collected_json, resolved_map).expect("open collected in EngineApi");
        assert_eq!(api.project().width, 256);
        assert_eq!(api.project().timeline.layers().len(), 2);

        let _ = fs::remove_dir_all(&work);
    }

    #[test]
    fn duplicate_filenames_disambiguate_deterministically() {
        let work = temp_dir("dup-names");
        let dir_a = work.join("cam_a");
        let dir_b = work.join("cam_b");
        fs::create_dir_all(&dir_a).expect("dir_a");
        fs::create_dir_all(&dir_b).expect("dir_b");

        let file_a = dir_a.join("clip.png");
        let file_b = dir_b.join("clip.png");
        fs::write(&file_a, b"camera-a-bytes").expect("write a");
        fs::write(&file_b, b"camera-b-bytes-longer").expect("write b");

        let project_json = format!(
            r##"{{
  "schemaVersion": "2.1",
  "id": "dup-test",
  "name": "Duplicate Names",
  "metadata": {{ "width": 320, "height": 180, "fps": 30 }},
  "media": {{
    "m1": {},
    "m2": {}
  }},
  "timeline": {{
    "tracks": [{{ "id": "t0", "name": "V1", "kind": "video", "height": 72, "visible": true, "order": 0, "items": [] }}],
    "items": [
      {{ "id": "i1", "type": "image", "trackId": "t0", "mediaId": "m1", "from": 0, "durationInFrames": 10 }},
      {{ "id": "i2", "type": "image", "trackId": "t0", "mediaId": "m2", "from": 10, "durationInFrames": 10 }}
    ],
    "transitions": [],
    "keyframes": [],
    "compositions": []
  }}
}}"##,
            serde_json::to_string(&file_a.to_string_lossy().into_owned()).expect("json"),
            serde_json::to_string(&file_b.to_string_lossy().into_owned()).expect("json"),
        );

        let dest = work.join("out");
        let summary = collect_project_files(
            &project_json,
            &HashMap::new(),
            &CollectOptions {
                destination_dir: dest.clone(),
                mode: CollectMode::Full,
                handle_frames: 0,
                extra_sidecars: Vec::new(),
            },
        )
        .expect("collect dup");

        let parsed = Project::parse(&fs::read_to_string(&summary.project_path).expect("read"))
            .expect("parse");
        assert_eq!(
            parsed.media.get("m1").map(String::as_str),
            Some("media/clip.png")
        );
        assert_eq!(
            parsed.media.get("m2").map(String::as_str),
            Some("media/clip_2.png")
        );
        assert_eq!(
            fs::read(dest.join("media/clip.png")).expect("read a"),
            b"camera-a-bytes"
        );
        assert_eq!(
            fs::read(dest.join("media/clip_2.png")).expect("read b"),
            b"camera-b-bytes-longer"
        );

        let _ = fs::remove_dir_all(&work);
    }

    #[test]
    fn trimmed_copy_respects_handles_and_remaps_source_offsets() {
        let work = temp_dir("trimmed");
        let video_src = fixture_mp4("testsrc2-256x144-30fps.mp4");
        let img_src = work.join("overlay.png");
        fs::write(&img_src, b"\x89PNG\r\n\x1a\nstill").expect("write png");

        // Probe the fixture and pick an interior slice so both 0-frame and handle-extended trims stay in range.
        let src_probe = editor_media::probe::probe_media(&video_src).expect("probe fixture");
        let total_frames = (src_probe.duration * 30.0).floor() as i64;
        let slice_start = (total_frames / 3).max(15);
        let slice_len = (total_frames / 4).clamp(10, 30);
        let slice_end = slice_start + slice_len;

        let make_project = || {
            format!(
                r##"{{
  "schemaVersion": "2.1",
  "id": "trim-test",
  "name": "Trim Test",
  "metadata": {{ "width": 256, "height": 144, "fps": 30 }},
  "media": {{
    "v": {},
    "img": {}
  }},
  "timeline": {{
    "tracks": [{{ "id": "t0", "name": "V1", "kind": "video", "height": 72, "visible": true, "order": 0, "items": [] }}],
    "items": [
      {{
        "id": "clip-1",
        "type": "video",
        "trackId": "t0",
        "mediaId": "v",
        "from": 0,
        "durationInFrames": {slice_len},
        "sourceStart": {slice_start},
        "sourceEnd": {slice_end},
        "sourceFps": 30
      }},
      {{
        "id": "img-1",
        "type": "image",
        "trackId": "t0",
        "mediaId": "img",
        "from": {slice_len},
        "durationInFrames": 15
      }}
    ],
    "transitions": [],
    "keyframes": [],
    "compositions": []
  }}
}}"##,
                serde_json::to_string(&video_src.to_string_lossy().into_owned()).expect("json"),
                serde_json::to_string(&img_src.to_string_lossy().into_owned()).expect("json"),
            )
        };

        let dest_0 = work.join("out-h0");
        let sum_0 = collect_project_files(
            &make_project(),
            &HashMap::new(),
            &CollectOptions {
                destination_dir: dest_0.clone(),
                mode: CollectMode::Trimmed,
                handle_frames: 0,
                extra_sidecars: Vec::new(),
            },
        )
        .expect("collect trimmed h0");

        let dest_24 = work.join("out-h24");
        let sum_24 = collect_project_files(
            &make_project(),
            &HashMap::new(),
            &CollectOptions {
                destination_dir: dest_24.clone(),
                mode: CollectMode::Trimmed,
                handle_frames: 24,
                extra_sidecars: Vec::new(),
            },
        )
        .expect("collect trimmed h24");

        // Video was trimmed; still image fell back to full copy cleanly.
        assert_eq!(sum_0.trimmed_count, 1);
        assert_eq!(sum_24.trimmed_count, 1);
        let v_entry_0 = sum_0
            .manifest
            .entries
            .iter()
            .find(|e| e.id == "v")
            .expect("v entry h0");
        let v_entry_24 = sum_24
            .manifest
            .entries
            .iter()
            .find(|e| e.id == "v")
            .expect("v entry h24");
        let img_entry = sum_24
            .manifest
            .entries
            .iter()
            .find(|e| e.id == "img")
            .expect("img entry");
        assert!(v_entry_0.trimmed);
        assert_eq!(v_entry_0.handle_frames, 0);
        assert!(v_entry_24.trimmed);
        assert_eq!(v_entry_24.handle_frames, 24);
        assert!(!img_entry.trimmed);

        // With 24-frame handles, the trimmed output must cover at least as long a span as 0-frame handles.
        let probe_0 = editor_media::probe::probe_media(&dest_0.join(&v_entry_0.relative_path))
            .expect("probe trimmed h0");
        let probe_24 = editor_media::probe::probe_media(&dest_24.join(&v_entry_24.relative_path))
            .expect("probe trimmed h24");
        assert!(
            probe_0.duration >= (slice_len as f64 / 30.0) * 0.8,
            "trimmed h0 duration={} expected >= {:.3}",
            probe_0.duration,
            (slice_len as f64 / 30.0) * 0.8
        );
        assert!(
            probe_24.duration >= probe_0.duration,
            "expected h24 ({}) >= h0 ({})",
            probe_24.duration,
            probe_0.duration
        );

        // Verify sourceStart/sourceEnd in collected project.json are accurately shifted by trim_offset_frames.
        let collected_proj_0 =
            Project::parse(&fs::read_to_string(&sum_0.project_path).expect("read"))
                .expect("parse collected h0");
        let layer_0 = collected_proj_0.timeline.layer("clip-1").expect("clip-1");
        let Content::Video { clip, .. } = &layer_0.content else {
            panic!("expected video layer");
        };
        let expected_start = (slice_start - v_entry_0.trim_offset_frames).max(0) as f64;
        let expected_end = (slice_end - v_entry_0.trim_offset_frames).max(0) as f64;
        assert_eq!(clip.timing.source_start, Some(expected_start));
        assert_eq!(clip.timing.source_end, Some(expected_end));

        // Round-trip open in EngineApi succeeds.
        let media_map = resolve_collected_media_map(&dest_0, &collected_proj_0);
        let api = EngineApi::open(
            &fs::read_to_string(&sum_0.project_path).expect("read"),
            media_map,
        )
        .expect("EngineApi::open trimmed project");
        assert_eq!(api.project().timeline.layers().len(), 2);

        let _ = fs::remove_dir_all(&work);
    }

    #[test]
    fn rejects_unsafe_destination_paths() {
        let work = temp_dir("unsafe");
        let src = work.join("clip.png");
        fs::write(&src, b"png").expect("write");

        let project_json = format!(
            r##"{{
  "schemaVersion": "2.1",
  "id": "unsafe-test",
  "name": "Unsafe",
  "metadata": {{ "width": 320, "height": 180, "fps": 30 }},
  "media": {{ "m1": {} }},
  "timeline": {{
    "tracks": [{{ "id": "t0", "name": "V1", "kind": "video", "height": 72, "visible": true, "order": 0, "items": [] }}],
    "items": [{{ "id": "i1", "type": "image", "trackId": "t0", "mediaId": "m1", "from": 0, "durationInFrames": 10 }}],
    "transitions": [], "keyframes": [], "compositions": []
  }}
}}"##,
            serde_json::to_string(&src.to_string_lossy().into_owned()).expect("json"),
        );

        // 1. Path traversal rejected
        let err_traversal = collect_project_files(
            &project_json,
            &HashMap::new(),
            &CollectOptions {
                destination_dir: work.join("sub").join("..").join("escape"),
                ..Default::default()
            },
        )
        .expect_err("must reject .. traversal");
        assert!(err_traversal.contains(".."));

        // 2. Copying into an existing source media file rejected
        let err_file = collect_project_files(
            &project_json,
            &HashMap::new(),
            &CollectOptions {
                destination_dir: src.clone(),
                ..Default::default()
            },
        )
        .expect_err("must reject destination == media file");
        assert!(err_file.contains("file") || err_file.contains("source"));

        // 3. Empty path rejected
        let err_empty = collect_project_files(
            &project_json,
            &HashMap::new(),
            &CollectOptions {
                destination_dir: PathBuf::new(),
                ..Default::default()
            },
        )
        .expect_err("must reject empty destination");
        assert!(err_empty.contains("empty"));

        let _ = fs::remove_dir_all(&work);
    }

    #[test]
    fn rejects_in_place_trimmed_collect_without_deleting_source_media() {
        // DATA-05: re-collecting an already-collected project directory into itself must fail
        // before touching any file, preserving the original video byte-for-byte.
        let work = temp_dir("in-place-data05");
        let media_dir = work.join("media");
        fs::create_dir_all(&media_dir).expect("media dir");
        let video_src = fixture_mp4("testsrc2-256x144-30fps.mp4");
        let in_place_video = media_dir.join("scene.mp4");
        fs::copy(&video_src, &in_place_video).expect("copy fixture");
        let (orig_bytes, orig_sha) = hash_file(&in_place_video).expect("hash orig");

        let project_json = format!(
            r##"{{
  "schemaVersion": "2.1",
  "id": "in-place-test",
  "name": "In Place",
  "metadata": {{ "width": 256, "height": 144, "fps": 30 }},
  "media": {{ "v": {} }},
  "timeline": {{
    "tracks": [{{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }}],
    "items": [{{
      "id": "c1", "type": "video", "trackId": "t0", "mediaId": "v",
      "from": 0, "durationInFrames": 20, "sourceStart": 10, "sourceEnd": 30, "sourceFps": 30
    }}],
    "transitions": [], "keyframes": [], "compositions": []
  }}
}}"##,
            serde_json::to_string(&in_place_video.to_string_lossy().into_owned()).expect("json"),
        );

        let err = collect_project_files(
            &project_json,
            &HashMap::new(),
            &CollectOptions {
                destination_dir: work.clone(),
                mode: CollectMode::Trimmed,
                handle_frames: 6,
                extra_sidecars: Vec::new(),
            },
        )
        .expect_err("in-place collect must be rejected");
        assert!(
            err.contains("must not contain source asset"),
            "unexpected error: {err}"
        );
        assert!(in_place_video.is_file(), "source video must not be deleted");
        let (after_bytes, after_sha) = hash_file(&in_place_video).expect("hash after");
        assert_eq!((after_bytes, after_sha), (orig_bytes, orig_sha));

        let _ = fs::remove_dir_all(&work);
    }

    #[test]
    fn strip_windows_verbatim_prefix_handles_drive_and_refuses_unc() {
        // DATA-06: local `\\?\C:\...` paths strip cleanly while `\\?\UNC\...` stays verbatim so
        // network paths are rejected.
        assert_eq!(
            strip_windows_verbatim_prefix(PathBuf::from(r"\\?\C:\Projects\color\config.ocio")),
            PathBuf::from(r"C:\Projects\color\config.ocio")
        );
        assert_eq!(
            strip_windows_verbatim_prefix(PathBuf::from(r"\\?\UNC\server\share\config.ocio")),
            PathBuf::from(r"\\?\UNC\server\share\config.ocio")
        );
    }

    #[test]
    fn collect_local_ocio_config_reopens_cleanly() {
        // DATA-06: collected project with a local `.ocio` config must pass `Project::parse` on
        // Windows (no `\\?\` verbatim prefix written to `colorManagement.config`).
        let work = temp_dir("ocio-data06");
        let src_dir = work.join("src");
        fs::create_dir_all(&src_dir).expect("src dir");
        let ocio_src = src_dir.join("studio.ocio");
        fs::write(&ocio_src, "ocio_profile_version: 2\n").expect("write ocio");
        let ocio_canon = canonicalize_best_effort(&ocio_src)
            .to_string_lossy()
            .into_owned();
        let img_src = src_dir.join("frame.png");
        fs::write(&img_src, b"\x89PNG\r\n\x1a\n").expect("write png");

        let project_json = format!(
            r##"{{
  "schemaVersion": "2.1",
  "id": "ocio-collect",
  "name": "OCIO Collect",
  "metadata": {{
    "width": 256,
    "height": 144,
    "fps": 30,
    "colorManagement": {{
      "config": {},
      "workingSpace": "ACEScg",
      "display": "sRGB",
      "view": "ACES 1.0 - SDR Video",
      "hdrView": "ACES 2.0 - HDR 1000 nits"
    }}
  }},
  "media": {{ "img": {} }},
  "timeline": {{
    "tracks": [{{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }}],
    "items": [{{ "id": "i1", "type": "image", "trackId": "t0", "mediaId": "img", "from": 0, "durationInFrames": 10 }}],
    "transitions": [], "keyframes": [], "compositions": []
  }}
}}"##,
            serde_json::to_string(&ocio_canon).expect("json ocio"),
            serde_json::to_string(&img_src.to_string_lossy().into_owned()).expect("json img"),
        );

        let dest = work.join("collected");
        let summary = collect_project_files(
            &project_json,
            &HashMap::new(),
            &CollectOptions {
                destination_dir: dest.clone(),
                mode: CollectMode::Full,
                handle_frames: 0,
                extra_sidecars: Vec::new(),
            },
        )
        .expect("collect with local ocio");

        let collected_json = fs::read_to_string(&summary.project_path).expect("read collected");
        let parsed =
            Project::parse(&collected_json).expect("collected project with local ocio must parse");
        let cm = parsed.color_management.expect("color_management preserved");
        assert!(
            !cm.config.starts_with(r"\\?\"),
            "verbatim prefix leaked into project.json: {}",
            cm.config
        );
        assert!(Path::new(&cm.config).is_file());

        let _ = fs::remove_dir_all(&work);
    }

    #[test]
    fn collect_preserves_gltf_skips_comp_audio_and_guards_trimmed_coverage_and_shadow() {
        // DATA-27, DATA-28, DATA-38 end-to-end verification in collect_project_files.
        let work = temp_dir("gltf-comp-shadow");
        let src_dir = work.join("src");
        fs::create_dir_all(&src_dir).expect("src dir");

        let glb_src = src_dir.join("model.glb");
        fs::write(&glb_src, b"glTF\x02\x00\x00\x00dummy-glb-payload").expect("write glb");

        let video_src = fixture_mp4("testsrc2-256x144-30fps.mp4");
        let shadow_vid = src_dir.join("shadow_clip.mp4");
        let oob_vid = src_dir.join("oob_clip.mp4");
        fs::copy(&video_src, &shadow_vid).expect("copy shadow vid");
        fs::copy(&video_src, &oob_vid).expect("copy oob vid");

        // 1. glTF + nested composition audio + shadow-removed clip + clip requesting range past EOF
        let project_json = format!(
            r##"{{
  "schemaVersion": "2.1",
  "id": "data27-28-38",
  "name": "Combined Collect",
  "metadata": {{ "width": 256, "height": 144, "fps": 30 }},
  "media": {{
    "m-glb": {},
    "m-shadow": {},
    "m-oob": {}
  }},
  "timeline": {{
    "tracks": [
      {{ "id": "t-v", "kind": "video", "order": 0, "visible": true, "items": [] }},
      {{ "id": "t-a", "kind": "audio", "order": 1, "visible": true, "items": [] }}
    ],
    "items": [
      {{ "id": "g1", "type": "gltf", "trackId": "t-v", "mediaId": "m-glb", "from": 0, "durationInFrames": 30 }},
      {{
        "id": "v-shadow", "type": "video", "trackId": "t-v", "mediaId": "m-shadow",
        "from": 0, "durationInFrames": 20, "sourceStart": 10, "sourceEnd": 30, "sourceFps": 30,
        "shadowRemoval": {{ "ranges": [{{ "jobId": "j1", "startFrame": 10, "endFrame": 30 }}] }}
      }},
      {{
        "id": "v-oob", "type": "video", "trackId": "t-v", "mediaId": "m-oob",
        "from": 20, "durationInFrames": 30, "sourceStart": 5000, "sourceEnd": 5030, "sourceFps": 30
      }},
      {{
        "id": "ca1", "type": "audio", "trackId": "t-a", "compositionId": "sub-1",
        "mediaId": "", "from": 0, "durationInFrames": 20
      }}
    ],
    "transitions": [],
    "keyframes": [],
    "compositions": [
      {{ "id": "sub-1", "name": "Sub", "width": 256, "height": 144, "fps": 30, "durationInFrames": 30, "tracks": [], "items": [] }}
    ]
  }}
}}"##,
            serde_json::to_string(&glb_src.to_string_lossy().into_owned()).expect("glb json"),
            serde_json::to_string(&shadow_vid.to_string_lossy().into_owned()).expect("shadow json"),
            serde_json::to_string(&oob_vid.to_string_lossy().into_owned()).expect("oob json"),
        );

        let dest = work.join("collected");
        let summary = collect_project_files(
            &project_json,
            &HashMap::new(),
            &CollectOptions {
                destination_dir: dest.clone(),
                mode: CollectMode::Trimmed,
                handle_frames: 6,
                extra_sidecars: Vec::new(),
            },
        )
        .expect("collect should succeed");

        // None of the three assets should have been trimmed (glTF non-trimmable, shadow non-trimmable,
        // out-of-range trim falls back to full copy).
        assert_eq!(summary.trimmed_count, 0);
        assert!(dest.join("media/model.glb").is_file());
        let parsed = Project::parse(&fs::read_to_string(&summary.project_path).expect("read"))
            .expect("parse collected");
        assert_eq!(
            parsed.media.get("m-glb").map(String::as_str),
            Some("media/model.glb")
        );
        assert!(parsed.media.contains_key("m-shadow"));
        assert!(parsed.media.contains_key("m-oob"));

        let _ = fs::remove_dir_all(&work);
    }

    #[test]
    fn sanitize_filename_handles_windows_forbidden_chars_trailing_dots_and_reserved_names() {
        assert_eq!(
            sanitize_filename(Path::new(r#"bad<name>:"|?*.mp4"#), "clip"),
            "bad_name______.mp4"
        );
        assert_eq!(
            sanitize_filename(Path::new("trailing...   "), "clip"),
            "trailing"
        );
        assert_eq!(sanitize_filename(Path::new("CON.mp4"), "clip"), "_CON.mp4");
        assert_eq!(sanitize_filename(Path::new("nul"), "clip"), "_nul");
        assert_eq!(
            sanitize_filename(Path::new("com9.wav"), "clip"),
            "_com9.wav"
        );
        assert_eq!(sanitize_filename(Path::new("..."), "fallback"), "fallback");
    }
}
