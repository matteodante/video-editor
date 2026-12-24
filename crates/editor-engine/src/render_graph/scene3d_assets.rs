//! Bounded LRU GPU asset caches for 3D scenes: glTF models keyed by on-disk file identity
//! `(path, byte_len, modified_nanos)`, extruded vector/text meshes, and a single unit lit-quad
//! mesh scaled in the draw matrix for exact sub-pixel dimensions.

use crate::gltf_loader::{GltfMaterialData, load_gltf_file};
use editor_gpu::compositing::Picture;
use editor_gpu::pool::{mip_level_count_for, texture_mip_bytes};
use editor_gpu::scene3d::GpuMesh;
use glam::Mat4;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

/// Maximum cached glTF models retained in one [`super::scene3d::Scene3dAssetCache`].
pub const MAX_CACHED_GLTF_MODELS: usize = 32;
/// Maximum GPU byte footprint (mesh buffers + uploaded textures) retained for cached glTF models.
pub const MAX_CACHED_GLTF_BYTES: u64 = 128 * 1024 * 1024;
/// Maximum cached extruded meshes retained in one [`super::scene3d::Scene3dAssetCache`].
pub const MAX_CACHED_EXTRUSIONS: usize = 256;
/// Maximum GPU vertex+index buffer bytes retained for cached extruded meshes.
pub const MAX_CACHED_EXTRUSION_BYTES: u64 = 64 * 1024 * 1024;

const PBR_VERTEX_STRIDE_BYTES: u64 = 48;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GltfFileStamp {
    path: PathBuf,
    byte_len: u64,
    modified_nanos: u128,
}

fn gltf_file_stamp(path: &Path) -> Result<GltfFileStamp, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let modified_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    Ok(GltfFileStamp {
        path: canonical,
        byte_len: meta.len(),
        modified_nanos,
    })
}

pub(super) fn gltf_texture_has_alpha(base_color_rgba: Option<&(u32, u32, Vec<u8>)>) -> bool {
    base_color_rgba.is_some_and(|(_, _, px)| px.as_chunks::<4>().0.iter().any(|c| c[3] < 255))
}

pub(super) struct CachedGltfPrimitiveGpu {
    pub(super) mesh: GpuMesh,
    pub(super) node_matrix: Mat4,
    pub(super) material: GltfMaterialData,
    pub(super) base_color_pic: Option<Picture>,
    pub(super) tex_has_alpha: bool,
}

pub(super) struct CachedGltfGpu {
    pub(super) primitives: Vec<CachedGltfPrimitiveGpu>,
}

struct GltfCacheEntry {
    stamp: GltfFileStamp,
    bytes: u64,
    model: Arc<CachedGltfGpu>,
}

/// Bounded LRU cache of GPU-uploaded glTF models keyed by on-disk file identity
/// `(canonical_path, byte_len, modified_nanos)` so overwriting a `.glb`/`.gltf` at the same path
/// immediately invalidates and evicts the stale GPU buffers and textures.
#[derive(Default)]
pub(super) struct BoundedGltfCache {
    entries: Vec<GltfCacheEntry>,
    total_bytes: u64,
}

impl BoundedGltfCache {
    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    fn evict_stale_for_path(&mut self, stamp: &GltfFileStamp) {
        let mut idx = 0;
        while idx < self.entries.len() {
            if self.entries[idx].stamp.path == stamp.path && self.entries[idx].stamp != *stamp {
                let removed = self.entries.remove(idx);
                self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
            } else {
                idx += 1;
            }
        }
    }

    pub(super) fn get_or_load(
        &mut self,
        device: &wgpu::Device,
        queue: Option<&wgpu::Queue>,
        media_id: &str,
        path: &Path,
    ) -> Result<Arc<CachedGltfGpu>, String> {
        let stamp = gltf_file_stamp(path)?;
        self.evict_stale_for_path(&stamp);

        if let Some(pos) = self.entries.iter().position(|e| e.stamp == stamp) {
            let needs_tex_upload =
                queue.is_some()
                    && self.entries[pos].model.primitives.iter().any(|p| {
                        p.base_color_pic.is_none() && p.material.base_color_rgba.is_some()
                    });
            if !needs_tex_upload {
                let entry = self.entries.remove(pos);
                let out = Arc::clone(&entry.model);
                self.entries.push(entry);
                return Ok(out);
            }
            // Previously loaded without a queue; drop and reload with texture uploads now.
            let old = self.entries.remove(pos);
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }

        let loaded = load_gltf_file(path)?;
        crate::gltf_side_files::record_gltf_bounds_cache(
            path,
            loaded.bounds_min,
            loaded.bounds_max,
        );
        let mut prims = Vec::with_capacity(loaded.primitives.len());
        let mut gpu_bytes = 0u64;
        for (i, prim) in loaded.primitives.into_iter().enumerate() {
            gpu_bytes = gpu_bytes
                .saturating_add((prim.vertices.len() as u64) * PBR_VERTEX_STRIDE_BYTES)
                .saturating_add((prim.indices.len() as u64) * 4);
            let mesh = GpuMesh::upload(
                device,
                &format!("scene3d gltf {media_id}#{i}"),
                &prim.vertices,
                &prim.indices,
            );
            let tex_has_alpha = gltf_texture_has_alpha(prim.material.base_color_rgba.as_ref());
            let base_color_pic = match (&prim.material.base_color_rgba, queue) {
                (Some((tw, th, rgba)), Some(q)) => {
                    let pic = Picture::upload(device, q, rgba, (*tw, *th));
                    let mips = mip_level_count_for(*tw, *th);
                    gpu_bytes = gpu_bytes.saturating_add(texture_mip_bytes(
                        *tw,
                        *th,
                        mips,
                        wgpu::TextureFormat::Rgba8Unorm,
                    ));
                    Some(pic)
                }
                _ => None,
            };
            prims.push(CachedGltfPrimitiveGpu {
                mesh,
                node_matrix: prim.node_matrix,
                material: prim.material,
                base_color_pic,
                tex_has_alpha,
            });
        }
        let model = Arc::new(CachedGltfGpu { primitives: prims });
        if gpu_bytes <= MAX_CACHED_GLTF_BYTES {
            while !self.entries.is_empty()
                && (self.entries.len() >= MAX_CACHED_GLTF_MODELS
                    || self.total_bytes.saturating_add(gpu_bytes) > MAX_CACHED_GLTF_BYTES)
            {
                let evicted = self.entries.remove(0);
                self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
            }
            self.total_bytes = self.total_bytes.saturating_add(gpu_bytes);
            self.entries.push(GltfCacheEntry {
                stamp,
                bytes: gpu_bytes,
                model: Arc::clone(&model),
            });
        }
        Ok(model)
    }
}

pub(super) struct CachedExtrusionGpu {
    pub(super) mesh: GpuMesh,
    pub(super) front_range: Range<u32>,
    pub(super) bevel_range: Range<u32>,
    pub(super) side_range: Range<u32>,
}

struct ExtrusionCacheEntry {
    key: u64,
    bytes: u64,
    extrusion: Arc<CachedExtrusionGpu>,
}

/// Bounded LRU cache of GPU-uploaded extruded 3D text/shape meshes.
#[derive(Default)]
pub(super) struct BoundedExtrusionCache {
    entries: Vec<ExtrusionCacheEntry>,
    total_bytes: u64,
}

impl BoundedExtrusionCache {
    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    pub(super) fn get(&mut self, key: u64) -> Option<Arc<CachedExtrusionGpu>> {
        let pos = self.entries.iter().position(|e| e.key == key)?;
        let entry = self.entries.remove(pos);
        let out = Arc::clone(&entry.extrusion);
        self.entries.push(entry);
        Some(out)
    }

    pub(super) fn insert(
        &mut self,
        key: u64,
        vertex_count: usize,
        index_count: usize,
        extrusion: CachedExtrusionGpu,
    ) -> Arc<CachedExtrusionGpu> {
        let bytes = (vertex_count as u64)
            .saturating_mul(PBR_VERTEX_STRIDE_BYTES)
            .saturating_add((index_count as u64).saturating_mul(4));
        let arc = Arc::new(extrusion);
        if let Some(pos) = self.entries.iter().position(|e| e.key == key) {
            let old = self.entries.remove(pos);
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
        if bytes <= MAX_CACHED_EXTRUSION_BYTES {
            while !self.entries.is_empty()
                && (self.entries.len() >= MAX_CACHED_EXTRUSIONS
                    || self.total_bytes.saturating_add(bytes) > MAX_CACHED_EXTRUSION_BYTES)
            {
                let evicted = self.entries.remove(0);
                self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
            }
            self.total_bytes = self.total_bytes.saturating_add(bytes);
            self.entries.push(ExtrusionCacheEntry {
                key,
                bytes,
                extrusion: Arc::clone(&arc),
            });
        }
        arc
    }
}
