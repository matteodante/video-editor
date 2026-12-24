//! External side-file validation and project-collection helpers for JSON `.gltf` assets.

use crate::project_collect::{CollectAssetKind, CollectManifestEntry};
use editor_core::compose::ModelBoundsLookup;
use editor_core::project::Project;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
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

fn bounds_cache() -> &'static Mutex<Vec<BoundsCacheEntry>> {
    static CACHE: OnceLock<Mutex<Vec<BoundsCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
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

/// Records loaded glTF model AABB bounds into the bounded process-wide bounds cache.
pub(crate) fn record_gltf_bounds_cache(path: &Path, bounds_min: [f32; 3], bounds_max: [f32; 3]) {
    let Some(stamp) = bounds_stamp(path) else {
        return;
    };
    let Ok(mut guard) = bounds_cache().lock() else {
        return;
    };
    guard.retain(|e| e.stamp.path != stamp.path);
    if guard.len() >= MAX_CACHED_BOUNDS_ENTRIES {
        guard.remove(0);
    }
    guard.push(BoundsCacheEntry {
        stamp,
        bounds: (bounds_min, bounds_max),
    });
}

/// Returns cached local-space AABB bounds `(min, max)` for a `.glb`/`.gltf` file, loading once on miss.
pub fn cached_gltf_bounds(path: &Path) -> Option<([f32; 3], [f32; 3])> {
    let stamp = bounds_stamp(path)?;
    if let Ok(mut guard) = bounds_cache().lock()
        && let Some(pos) = guard.iter().position(|e| e.stamp == stamp)
    {
        let entry = guard.remove(pos);
        let bounds = entry.bounds;
        guard.push(entry);
        return Some(bounds);
    }
    let loaded = crate::gltf_loader::load_gltf_file(path).ok()?;
    let bounds = (loaded.bounds_min, loaded.bounds_max);
    record_gltf_bounds_cache(path, bounds.0, bounds.1);
    Some(bounds)
}

/// Resolves glTF local-space mesh bounds by `media_id` using the session's resolved media paths.
pub struct MediaBoundsLookup {
    paths: HashMap<String, PathBuf>,
}

impl MediaBoundsLookup {
    pub fn from_project(project: &Project, media_files: &HashMap<String, PathBuf>) -> Self {
        let mut paths = HashMap::with_capacity(project.media.len() + media_files.len());
        for (id, p) in &project.media {
            paths.insert(id.clone(), PathBuf::from(p));
        }
        for (id, p) in media_files {
            paths.insert(id.clone(), p.clone());
        }
        Self { paths }
    }
}

impl ModelBoundsLookup for MediaBoundsLookup {
    fn model_bounds(&self, media_id: &str) -> Option<([f32; 3], [f32; 3])> {
        let path = self.paths.get(media_id)?;
        cached_gltf_bounds(path)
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

/// Checks that every external relative buffer and texture referenced by a `.gltf` exists on disk,
/// naming all missing side files in one clear error message.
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
        if !base_dir.join(uri).is_file() {
            missing.push((*uri).to_string());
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

/// Reads one relative buffer file beside a `.gltf` with safe path and size checks.
pub(crate) fn read_gltf_relative_file(base_dir: &Path, uri: &str) -> Result<Vec<u8>, String> {
    validate_relative_gltf_uri(uri)?;
    let buf_path = base_dir.join(uri);
    let bmeta = std::fs::metadata(&buf_path)
        .map_err(|e| format!("missing external glTF file `{uri}`: {e}"))?;
    if bmeta.len() as usize > MAX_BUFFER_BYTES {
        return Err(format!("external glTF file `{uri}` exceeds size limit"));
    }
    std::fs::read(&buf_path).map_err(|e| format!("cannot read external glTF file `{uri}`: {e}"))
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
        let src_side = src_dir.join(&uri);
        if !src_side.is_file() {
            let name = source_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("glTF file");
            return Err(format!(
                "missing external file(s) referenced by `{name}`: {uri}"
            ));
        }
        let dst_side = dst_dir.join(&uri);
        let rel_side = dst_side
            .strip_prefix(dest_root)
            .unwrap_or(&dst_side)
            .to_string_lossy()
            .replace('\\', "/");
        if !used_rel_paths.insert(rel_side.to_ascii_lowercase()) {
            continue;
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
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("editor-gltf-side-{tag}-{}-{n}", std::process::id()));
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
        assert!(out_dir.join("media/scene.gltf").is_file());
        assert!(out_dir.join("media/mesh.bin").is_file());
        assert!(out_dir.join("media/albedo.png").is_file());
        assert!(
            summary
                .manifest
                .entries
                .iter()
                .any(|e| e.relative_path == "media/mesh.bin")
        );
        let reloaded = load_gltf_file(&out_dir.join("media/scene.gltf")).expect("collected loads");
        assert_eq!(reloaded.triangle_count(), 1);
    }
}
