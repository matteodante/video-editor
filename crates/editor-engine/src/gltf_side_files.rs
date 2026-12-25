//! External side-file validation and project-collection helpers for JSON `.gltf` assets.

use crate::project_collect::{CollectAssetKind, CollectManifestEntry};
use editor_core::compose::ModelBoundsLookup;
use editor_core::project::Project;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

const GLB_MAGIC: u32 = 0x4654_6C67;
const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;
const MAX_BUFFER_BYTES: usize = 256 * 1024 * 1024;
const MAX_CACHED_BOUNDS_ENTRIES: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
struct BoundsStamp {
    path: PathBuf,
    len: u64,
    mtime_nanos: u128,
}

struct BoundsCacheEntry {
    stamp: BoundsStamp,
    bounds: ([f32; 3], [f32; 3]),
}

/// Bounded per-engine cache of loaded glTF local-space AABB bounds, keyed by file stamp.
#[derive(Default)]
pub struct GltfBoundsCache {
    entries: Mutex<Vec<BoundsCacheEntry>>,
}

impl GltfBoundsCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn lookup_or_load(&self, path: &Path) -> Option<([f32; 3], [f32; 3])> {
        let stamp = bounds_stamp(path)?;
        if let Ok(mut guard) = self.entries.lock()
            && let Some(pos) = guard.iter().position(|e| e.stamp == stamp)
        {
            let entry = guard.remove(pos);
            let bounds = entry.bounds;
            guard.push(entry);
            return Some(bounds);
        }
        let loaded = crate::gltf_loader::load_gltf_file(path).ok()?;
        let bounds = (loaded.bounds_min, loaded.bounds_max);
        if let Ok(mut guard) = self.entries.lock() {
            guard.retain(|e| e.stamp.path != stamp.path);
            if guard.len() >= MAX_CACHED_BOUNDS_ENTRIES {
                guard.remove(0);
            }
            guard.push(BoundsCacheEntry { stamp, bounds });
        }
        Some(bounds)
    }
}

fn bounds_stamp(path: &Path) -> Option<BoundsStamp> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Some(BoundsStamp {
        path: path.to_path_buf(),
        len: meta.len(),
        mtime_nanos,
    })
}

/// Resolves glTF local-space mesh bounds by `media_id` using the session's resolved media paths.
pub struct MediaBoundsLookup {
    paths: HashMap<String, PathBuf>,
    cache: Arc<GltfBoundsCache>,
}

impl MediaBoundsLookup {
    pub fn from_project(
        project: &Project,
        media_files: &HashMap<String, PathBuf>,
        cache: Arc<GltfBoundsCache>,
    ) -> Self {
        let mut paths = HashMap::with_capacity(project.media.len() + media_files.len());
        for (id, p) in &project.media {
            paths.insert(id.clone(), PathBuf::from(p));
        }
        for (id, p) in media_files {
            paths.insert(id.clone(), p.clone());
        }
        Self { paths, cache }
    }
}

impl ModelBoundsLookup for MediaBoundsLookup {
    fn model_bounds(&self, media_id: &str) -> Option<([f32; 3], [f32; 3])> {
        let path = self.paths.get(media_id)?;
        self.cache.lookup_or_load(path)
    }
}

#[derive(Deserialize)]
struct GltfSideRefs {
    #[serde(default)]
    buffers: Vec<UriEntry>,
    #[serde(default)]
    images: Vec<UriEntry>,
}

#[derive(Deserialize)]
struct UriEntry {
    #[serde(default)]
    uri: Option<String>,
}

pub(crate) fn validate_relative_gltf_uri(uri: &str) -> Result<(), String> {
    if uri.is_empty()
        || uri.contains("..")
        || uri.starts_with('/')
        || uri.starts_with('\\')
        || uri.contains(':')
    {
        return Err(format!("unsafe relative glTF URI `{uri}` rejected"));
    }
    Ok(())
}

/// Resolves a relative side-file URI inside `base_dir`, rejecting path traversal and symlink
/// escapes that resolve outside the canonicalized `base_dir`.
pub(crate) fn resolve_contained_gltf_side_path(
    base_dir: &Path,
    uri: &str,
) -> Result<PathBuf, String> {
    validate_relative_gltf_uri(uri)?;
    let candidate = base_dir.join(uri);
    if !candidate.exists() {
        return Err(format!("missing external glTF file `{uri}`"));
    }
    let canon_base =
        std::fs::canonicalize(base_dir).map_err(|e| format!("cannot resolve glTF dir: {e}"))?;
    let canon_target = std::fs::canonicalize(&candidate)
        .map_err(|e| format!("cannot resolve external glTF file `{uri}`: {e}"))?;
    if !canon_target.starts_with(&canon_base) {
        return Err(format!(
            "unsafe external glTF file `{uri}` resolves outside model directory"
        ));
    }
    if !canon_target.is_file() {
        return Err(format!("missing external glTF file `{uri}`"));
    }
    Ok(canon_target)
}

/// Checks that every external relative buffer and texture referenced by a `.gltf` exists on disk
/// and stays inside the `.gltf` file's directory, naming all missing side files in one clear error.
pub(crate) fn check_gltf_side_files_exist(
    path: &Path,
    buffer_uris: &[Option<&str>],
    image_uris: &[Option<&str>],
) -> Result<(), String> {
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut missing = Vec::new();
    let mut seen = HashSet::new();
    for uri in buffer_uris.iter().chain(image_uris.iter()).flatten() {
        if uri.starts_with("data:") {
            continue;
        }
        validate_relative_gltf_uri(uri)?;
        if !seen.insert(*uri) {
            continue;
        }
        let candidate = base_dir.join(uri);
        if !candidate.exists() {
            missing.push((*uri).to_string());
        } else {
            resolve_contained_gltf_side_path(base_dir, uri)?;
        }
    }
    if !missing.is_empty() {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("glTF file");
        return Err(format!(
            "missing external file(s) referenced by `{name}`: {}",
            missing.join(", ")
        ));
    }
    Ok(())
}

/// Reads one relative buffer file beside a `.gltf` with safe path, containment, and size checks.
pub(crate) fn read_gltf_relative_file(base_dir: &Path, uri: &str) -> Result<Vec<u8>, String> {
    let buf_path = resolve_contained_gltf_side_path(base_dir, uri)?;
    let bmeta = std::fs::metadata(&buf_path)
        .map_err(|e| format!("missing external glTF file `{uri}`: {e}"))?;
    if bmeta.len() as usize > MAX_BUFFER_BYTES {
        return Err(format!("external glTF file `{uri}` exceeds size limit"));
    }
    std::fs::read(&buf_path).map_err(|e| format!("cannot read external glTF file `{uri}`: {e}"))
}

/// Allocates a destination path under `media/`, isolating `.gltf` files that reference external
/// relative side files into their own subdirectory so independent models never collide.
pub(crate) fn allocate_media_rel_path(
    source_path: &Path,
    media_id: &str,
    used_rel_paths: &mut HashSet<String>,
) -> Result<String, String> {
    let is_gltf = source_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gltf"));
    if !is_gltf || gltf_external_side_files(source_path)?.is_empty() {
        return Ok(crate::project_collect::allocate_unique_rel_path(
            "media",
            source_path,
            media_id,
            used_rel_paths,
        ));
    }
    let clean_name = crate::project_collect::sanitize_filename(source_path, media_id);
    let (stem, _) = crate::project_collect::split_filename_stem_ext(&clean_name);
    let mut dir_rel = format!("media/{stem}");
    let mut idx = 2u32;
    while !used_rel_paths.insert(dir_rel.to_ascii_lowercase()) {
        dir_rel = format!("media/{stem}_{idx}");
        idx = idx.saturating_add(1);
    }
    let file_rel = format!("{dir_rel}/{clean_name}");
    used_rel_paths.insert(file_rel.to_ascii_lowercase());
    Ok(file_rel)
}

/// Lists all relative external side files (buffers and textures) referenced by a `.gltf` file.
/// Binary `.glb` files are self-contained and return an empty list.
pub fn gltf_external_side_files(path: &Path) -> Result<Vec<String>, String> {
    let bytes = std::fs::read(path)
        .map_err(|e| format!("cannot read glTF file `{}`: {e}", path.display()))?;
    if bytes.len() >= 4 && u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) == GLB_MAGIC
    {
        return Ok(Vec::new());
    }
    if bytes.len() > MAX_JSON_BYTES {
        return Err("glTF JSON file exceeds size limit".into());
    }
    let json_str =
        std::str::from_utf8(&bytes).map_err(|e| format!("glTF file is not valid UTF-8: {e}"))?;
    let refs: GltfSideRefs =
        serde_json::from_str(json_str).map_err(|e| format!("invalid glTF JSON: {e}"))?;
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for entry in refs.buffers.iter().chain(refs.images.iter()) {
        let Some(uri) = entry.uri.as_deref() else {
            continue;
        };
        if uri.starts_with("data:") {
            continue;
        }
        validate_relative_gltf_uri(uri)?;
        if seen.insert(uri.to_string()) {
            out.push(uri.to_string());
        }
    }
    Ok(out)
}

/// Copies relative side files referenced by a collected `.gltf` alongside its collected destination.
pub(crate) fn collect_gltf_side_files(
    source_path: &Path,
    dest_path: &Path,
    dest_root: &Path,
    used_rel_paths: &mut HashSet<String>,
    entries: &mut Vec<CollectManifestEntry>,
) -> Result<(), String> {
    let is_gltf = source_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gltf"));
    if !is_gltf {
        return Ok(());
    }
    let side_files = gltf_external_side_files(source_path)?;
    if side_files.is_empty() {
        return Ok(());
    }
    let src_dir = source_path.parent().unwrap_or_else(|| Path::new("."));
    let dst_dir = dest_path.parent().unwrap_or(dest_root);
    for uri in side_files {
        let candidate = src_dir.join(&uri);
        if !candidate.exists() {
            let name = source_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("glTF file");
            return Err(format!(
                "missing external file(s) referenced by `{name}`: {uri}"
            ));
        }
        let src_side = resolve_contained_gltf_side_path(src_dir, &uri)?;
        let dst_side = dst_dir.join(&uri);
        let rel_side = dst_side
            .strip_prefix(dest_root)
            .unwrap_or(&dst_side)
            .to_string_lossy()
            .replace('\\', "/");
        if !used_rel_paths.insert(rel_side.to_ascii_lowercase()) {
            return Err(format!(
                "collected glTF side-file path collision at `{rel_side}`"
            ));
        }
        let (bytes, sha256) = crate::project_collect::copy_and_hash(&src_side, &dst_side)?;
        entries.push(CollectManifestEntry {
            id: rel_side.clone(),
            kind: CollectAssetKind::Sidecar,
            source_path: src_side.to_string_lossy().into_owned(),
            relative_path: rel_side,
            bytes,
            sha256,
            trimmed: false,
            handle_frames: 0,
            trim_start_frame: None,
            trim_end_frame: None,
            trim_offset_frames: 0,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gltf_loader::load_gltf_file;
    use crate::project_collect::{CollectMode, CollectOptions, collect_project_files};
    use editor_core::project::SCHEMA_VERSION;
    use std::collections::HashMap;
    use std::path::PathBuf;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("editor-gltf-side-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("mkdir");
            Self(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_test_gltf(dir: &Path, include_bin: bool, include_tex: bool) -> PathBuf {
        let mut bin = Vec::new();
        for v in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend_from_slice(&v.to_le_bytes());
        }
        for i in [0u16, 1, 2] {
            bin.extend_from_slice(&i.to_le_bytes());
        }
        if include_bin {
            std::fs::write(dir.join("mesh.bin"), &bin).expect("write mesh.bin");
        }
        if include_tex {
            std::fs::write(dir.join("albedo.png"), [0x89u8, b'P', b'N', b'G']).expect("write tex");
        }
        let gltf_json = serde_json::json!({
            "asset": { "version": "2.0" },
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "mesh": 0 }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 1 }] }],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
                { "bufferView": 1, "componentType": 5123, "count": 3, "type": "SCALAR" }
            ],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
                { "buffer": 0, "byteOffset": 36, "byteLength": 6 }
            ],
            "buffers": [{ "uri": "mesh.bin", "byteLength": 42 }],
            "images": [{ "uri": "albedo.png" }]
        });
        let gltf_path = dir.join("scene.gltf");
        std::fs::write(&gltf_path, gltf_json.to_string()).expect("write gltf");
        gltf_path
    }

    #[test]
    fn load_gltf_refuses_missing_side_files_by_name() {
        let dir = TempDir::new("missing");
        let gltf_path = write_test_gltf(dir.path(), false, false);
        let err = load_gltf_file(&gltf_path).expect_err("must fail with missing side files");
        assert!(err.contains("mesh.bin"), "expected mesh.bin in: {err}");
        assert!(err.contains("albedo.png"), "expected albedo.png in: {err}");
    }

    #[test]
    fn collect_project_copies_gltf_relative_side_files() {
        let src = TempDir::new("src");
        let dst = TempDir::new("dst");
        let gltf_path = write_test_gltf(src.path(), true, true);
        let loaded = load_gltf_file(&gltf_path).expect("source gltf loads");
        assert_eq!(loaded.triangle_count(), 1);

        let project_json = serde_json::json!({
            "schemaVersion": SCHEMA_VERSION,
            "metadata": { "width": 1280, "height": 720, "fps": 30 },
            "media": { "m-gltf": gltf_path.to_string_lossy() },
            "timeline": {
                "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "order": 0, "items": [] }],
                "items": [{
                    "id": "g1", "type": "gltf", "trackId": "t0", "from": 0, "durationInFrames": 30,
                    "mediaId": "m-gltf", "scale": 1.0, "iblIntensity": 1.0,
                    "transform3d": { "is3d": true }
                }],
                "transitions": [],
                "keyframes": []
            }
        })
        .to_string();
        let mut media_map = HashMap::new();
        media_map.insert("m-gltf".into(), gltf_path);
        let out_dir = dst.path().join("collected");
        let summary = collect_project_files(
            &project_json,
            &media_map,
            &CollectOptions {
                destination_dir: out_dir.clone(),
                mode: CollectMode::Full,
                handle_frames: 0,
                extra_sidecars: vec![],
            },
        )
        .expect("collect gltf project");
        assert!(out_dir.join("media/scene/scene.gltf").is_file());
        assert!(out_dir.join("media/scene/mesh.bin").is_file());
        assert!(out_dir.join("media/scene/albedo.png").is_file());
        assert!(
            summary
                .manifest
                .entries
                .iter()
                .any(|e| e.relative_path == "media/scene/mesh.bin")
        );
        let reloaded =
            load_gltf_file(&out_dir.join("media/scene/scene.gltf")).expect("collected loads");
        assert_eq!(reloaded.triangle_count(), 1);
    }

    #[test]
    fn collect_project_isolates_colliding_gltf_side_files_without_overwrite() {
        let src_a = TempDir::new("col-a");
        let src_b = TempDir::new("col-b");
        let dst = TempDir::new("col-dst");
        let gltf_a = write_test_gltf(src_a.path(), true, true);

        // Second glTF in a different folder also references `mesh.bin` with distinct geometry (x=5).
        let mut bin_b = Vec::new();
        for v in [0.0f32, 0.0, 0.0, 5.0, 0.0, 0.0, 0.0, 5.0, 0.0] {
            bin_b.extend_from_slice(&v.to_le_bytes());
        }
        for i in [0u16, 1, 2] {
            bin_b.extend_from_slice(&i.to_le_bytes());
        }
        let gltf_b = write_test_gltf(src_b.path(), true, true);
        std::fs::write(src_b.path().join("mesh.bin"), &bin_b).expect("overwrite b mesh.bin");

        let project_json = serde_json::json!({
            "schemaVersion": SCHEMA_VERSION,
            "metadata": { "width": 1280, "height": 720, "fps": 30 },
            "media": {
                "m-a": gltf_a.to_string_lossy(),
                "m-b": gltf_b.to_string_lossy()
            },
            "timeline": {
                "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "order": 0, "items": [] }],
                "items": [
                    { "id": "g1", "type": "gltf", "trackId": "t0", "from": 0, "durationInFrames": 30, "mediaId": "m-a", "scale": 1.0, "iblIntensity": 1.0, "transform3d": { "is3d": true } },
                    { "id": "g2", "type": "gltf", "trackId": "t0", "from": 30, "durationInFrames": 30, "mediaId": "m-b", "scale": 1.0, "iblIntensity": 1.0, "transform3d": { "is3d": true } }
                ],
                "transitions": [],
                "keyframes": []
            }
        })
        .to_string();
        let mut media_map = HashMap::new();
        media_map.insert("m-a".into(), gltf_a);
        media_map.insert("m-b".into(), gltf_b);
        let out_dir = dst.path().join("collected");
        let summary = collect_project_files(
            &project_json,
            &media_map,
            &CollectOptions {
                destination_dir: out_dir.clone(),
                mode: CollectMode::Full,
                handle_frames: 0,
                extra_sidecars: vec![],
            },
        )
        .expect("collect colliding gltf projects");
        let rel_a = summary
            .manifest
            .entries
            .iter()
            .find(|e| e.id == "m-a")
            .expect("m-a entry")
            .relative_path
            .clone();
        let rel_b = summary
            .manifest
            .entries
            .iter()
            .find(|e| e.id == "m-b")
            .expect("m-b entry")
            .relative_path
            .clone();
        assert_ne!(rel_a, rel_b);
        let loaded_a = load_gltf_file(&out_dir.join(&rel_a)).expect("load collected a");
        let loaded_b = load_gltf_file(&out_dir.join(&rel_b)).expect("load collected b");
        assert!((loaded_a.bounds_max[0] - 1.0).abs() < 1e-4);
        assert!((loaded_b.bounds_max[0] - 5.0).abs() < 1e-4);
    }

    #[test]
    fn gltf_side_file_rejects_symlink_escape_outside_base_dir() {
        let outer = TempDir::new("outer");
        let model_dir = outer.path().join("model");
        std::fs::create_dir_all(&model_dir).expect("mkdir model");
        let secret = outer.path().join("outside.bin");
        std::fs::write(&secret, [1u8, 2, 3, 4]).expect("write outside");

        let link_path = model_dir.join("escape.bin");
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&secret, &link_path).is_ok();
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&secret, &link_path).is_ok();
        if !linked {
            // If symlink privilege is unavailable on a host, verify traversal rejection still holds.
            let err = resolve_contained_gltf_side_path(&model_dir, "../outside.bin")
                .expect_err("must reject parent traversal");
            assert!(err.contains("unsafe"), "got {err}");
            return;
        }
        let err = resolve_contained_gltf_side_path(&model_dir, "escape.bin")
            .expect_err("must reject symlink escaping model dir");
        assert!(err.contains("outside model directory"), "got {err}");
    }
}
