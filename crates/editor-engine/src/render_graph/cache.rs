#[path = "staging.rs"]
mod staging;

use crate::disk_cache::{DiskCache, DiskCacheConfig, format_tag};
use editor_core::render_plan::{COLOR_CONFIG_FINGERPRINT_KEY, ContentHash, MediaFingerprint};
use editor_gpu::compositing::{Compositor, LayerPlacement, Picture};
use editor_gpu::pool::{TexturePool, texture_bytes};
use editor_types::compose::MaskSet;
use staging::MAX_LIVE_STAGING_BUFFERS;
pub use staging::StagingPoolStats;
#[doc(hidden)]
pub use staging::{PooledStagingBuffer, StagingBufferPool};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, UNIX_EPOCH};

const MEDIA_FINGERPRINT_TTL: Duration = Duration::from_secs(2);
const DISK_WRITER_QUEUE_CAP: usize = MAX_LIVE_STAGING_BUFFERS;

pub(crate) fn read_media_fingerprint(path: &Path) -> Option<MediaFingerprint> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ocio"))
    {
        return crate::color_kit::color_config_file_fingerprint(path);
    }
    let meta = std::fs::metadata(path).ok()?;
    let (modified_unix_secs, modified_nanos) = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()));
    Some(MediaFingerprint {
        path: path.to_string_lossy().into_owned(),
        byte_len: meta.len(),
        modified_unix_secs,
        modified_nanos,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderGraphDiagnostics {
    pub total_nodes: usize,
    pub vram_hits: usize,
    pub ssd_hits: usize,
    pub rendered_nodes: usize,
    pub vram_bytes: u64,
    pub ssd_bytes: u64,
}

struct CachedVramNode {
    picture: Picture,
    format: wgpu::TextureFormat,
    bytes: u64,
    last_seq: u64,
}

#[derive(Default)]
struct VramCache {
    entries: HashMap<ContentHash, CachedVramNode>,
    total_bytes: u64,
    next_seq: u64,
}

impl VramCache {
    fn get(&mut self, hash: ContentHash, format: wgpu::TextureFormat) -> Option<Picture> {
        let entry = self.entries.get_mut(&hash)?;
        if entry.format != format {
            return None;
        }
        self.next_seq = self.next_seq.saturating_add(1);
        entry.last_seq = self.next_seq;
        Some(entry.picture.clone())
    }

    fn insert(
        &mut self,
        hash: ContentHash,
        picture: Picture,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
        budget_bytes: u64,
    ) {
        let bytes = texture_bytes(width, height, format);
        if budget_bytes == 0 || bytes > budget_bytes {
            return;
        }
        if let Some(prev) = self.entries.remove(&hash) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.bytes);
        }
        while self.total_bytes.saturating_add(bytes) > budget_bytes {
            let victim = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_seq)
                .map(|(k, _)| *k);
            let Some(victim_key) = victim else {
                break;
            };
            if let Some(removed) = self.entries.remove(&victim_key) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
            }
        }
        self.next_seq = self.next_seq.saturating_add(1);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.insert(
            hash,
            CachedVramNode {
                picture,
                format,
                bytes,
                last_seq: self.next_seq,
            },
        );
    }
}

struct PendingDiskWrite {
    hash: ContentHash,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    row_stride: u32,
    bpp: u32,
    used_bytes: u64,
    buffer: PooledStagingBuffer,
}

struct MappingDiskWrite {
    hash: ContentHash,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    row_stride: u32,
    bpp: u32,
    used_bytes: u64,
    buffer: PooledStagingBuffer,
    rx: mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
}

struct DiskWriteJob {
    hash: ContentHash,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    row_stride: u32,
    bpp: u32,
    used_bytes: u64,
    buffer: PooledStagingBuffer,
}

fn write_mapped_job_to_disk(
    disk: &DiskCache,
    job: DiskWriteJob,
    scratch: &mut Vec<u8>,
) -> Result<(), String> {
    let tight_row = (job.width.saturating_mul(job.bpp)) as usize;
    let tight_total = tight_row.saturating_mul(job.height as usize);
    let stride = job.row_stride as usize;
    let res = {
        let buf = job.buffer.buffer();
        let mapped = buf
            .slice(..job.used_bytes)
            .get_mapped_range()
            .map_err(|e| format!("disk writeback mapped range: {e:?}"))?;
        if stride == tight_row {
            match mapped.get(..tight_total) {
                Some(slice) => disk.put(job.hash, job.width, job.height, job.format, slice),
                None => Err("disk writeback mapped range truncated".to_owned()),
            }
        } else {
            scratch.clear();
            if scratch.capacity() < tight_total {
                scratch.reserve(tight_total - scratch.capacity());
            }
            for y in 0..job.height as usize {
                let src_off = y.saturating_mul(stride);
                if let Some(src) = mapped.get(src_off..src_off + tight_row) {
                    scratch.extend_from_slice(src);
                }
            }
            disk.put(job.hash, job.width, job.height, job.format, scratch)
        }
    };
    // `mapped` view is dropped above and the buffer is genuinely mapped, so unmap before recycling.
    job.buffer.unmap_and_recycle();
    res.map(|_| ())
}

struct DiskWriteWorker {
    tx: Option<mpsc::SyncSender<DiskWriteJob>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl DiskWriteWorker {
    fn spawn(disk: Arc<DiskCache>) -> Option<Self> {
        let (tx, rx) = mpsc::sync_channel::<DiskWriteJob>(DISK_WRITER_QUEUE_CAP);
        let handle = std::thread::Builder::new()
            .name("render-graph-disk-cache".into())
            .spawn(move || {
                let mut scratch = Vec::new();
                while let Ok(job) = rx.recv() {
                    let _ = write_mapped_job_to_disk(&disk, job, &mut scratch);
                }
            })
            .ok()?;
        Some(Self {
            tx: Some(tx),
            handle: Some(handle),
        })
    }

    fn try_enqueue(&self, job: DiskWriteJob) {
        if let Some(tx) = &self.tx
            && let Err(
                mpsc::TrySendError::Full(rejected) | mpsc::TrySendError::Disconnected(rejected),
            ) = tx.try_send(job)
        {
            rejected.buffer.unmap_and_recycle();
        }
    }
}

impl Drop for DiskWriteWorker {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn start_disk_map(mut item: PendingDiskWrite) -> MappingDiskWrite {
    item.buffer.begin_map();
    let (tx, rx) = mpsc::channel();
    item.buffer
        .buffer()
        .slice(..item.used_bytes)
        .map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
    MappingDiskWrite {
        hash: item.hash,
        width: item.width,
        height: item.height,
        format: item.format,
        row_stride: item.row_stride,
        bpp: item.bpp,
        used_bytes: item.used_bytes,
        buffer: item.buffer,
        rx,
    }
}

/// Two-tier content-addressed RenderGraph node cache: bounded GPU VRAM LRU + optional LRU SSD disk cache.
pub struct TwoTierNodeCache {
    vram_budget_bytes: u64,
    vram: Mutex<VramCache>,
    staging_pool: StagingBufferPool,
    pending_disk: Mutex<Vec<PendingDiskWrite>>,
    mapping_disk: Mutex<Vec<MappingDiskWrite>>,
    disk_writer: Mutex<Option<DiskWriteWorker>>,
    disk: Option<Arc<DiskCache>>,
    media_fingerprints: Mutex<HashMap<PathBuf, (Instant, MediaFingerprint)>>,
    copy_detours: AtomicU64,
}

impl TwoTierNodeCache {
    pub fn with_vram_budget(vram_budget_bytes: u64) -> Self {
        Self {
            vram_budget_bytes,
            vram: Mutex::new(VramCache::default()),
            staging_pool: StagingBufferPool::default(),
            pending_disk: Mutex::new(Vec::new()),
            mapping_disk: Mutex::new(Vec::new()),
            disk_writer: Mutex::new(None),
            disk: None,
            media_fingerprints: Mutex::new(HashMap::new()),
            copy_detours: AtomicU64::new(0),
        }
    }

    pub fn with_shared_disk(vram_budget_bytes: u64, disk: Arc<DiskCache>) -> Self {
        Self {
            vram_budget_bytes,
            vram: Mutex::new(VramCache::default()),
            staging_pool: StagingBufferPool::default(),
            pending_disk: Mutex::new(Vec::new()),
            mapping_disk: Mutex::new(Vec::new()),
            disk_writer: Mutex::new(None),
            disk: Some(disk),
            media_fingerprints: Mutex::new(HashMap::new()),
            copy_detours: AtomicU64::new(0),
        }
    }

    pub fn with_disk(vram_budget_bytes: u64, disk: DiskCache) -> Self {
        Self::with_shared_disk(vram_budget_bytes, Arc::new(disk))
    }

    pub fn open(vram_budget_bytes: u64, disk: Option<DiskCacheConfig>) -> Result<Self, String> {
        match disk {
            Some(cfg) => Ok(Self::with_shared_disk(
                vram_budget_bytes,
                DiskCache::open_shared(cfg)?,
            )),
            None => Ok(Self::with_vram_budget(vram_budget_bytes)),
        }
    }

    pub fn staging_stats(&self) -> StagingPoolStats {
        self.staging_pool.stats()
    }

    pub fn copy_detours(&self) -> u64 {
        self.copy_detours.load(Ordering::Relaxed)
    }

    pub fn clear_vram(&self) {
        if let Ok(mut guard) = self.vram.lock() {
            guard.entries.clear();
            guard.total_bytes = 0;
        }
        if let Ok(mut pending) = self.pending_disk.lock() {
            pending.clear();
        }
        if let Ok(mut mapping) = self.mapping_disk.lock() {
            mapping.clear();
        }
        self.staging_pool.clear_idle();
        self.invalidate_media_fingerprints();
    }

    pub fn invalidate_media_fingerprints(&self) {
        if let Ok(mut guard) = self.media_fingerprints.lock() {
            guard.clear();
        }
    }

    pub fn media_fingerprints_for(
        &self,
        files: &HashMap<String, PathBuf>,
    ) -> HashMap<String, MediaFingerprint> {
        let now = Instant::now();
        let mut guard = self.media_fingerprints.lock().ok();
        let mut out = HashMap::with_capacity(files.len());
        for (id, path) in files {
            if id == COLOR_CONFIG_FINGERPRINT_KEY {
                let stat = std::fs::metadata(path).ok().map(|meta| {
                    let (modified_unix_secs, modified_nanos) = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()));
                    (meta.len(), modified_unix_secs, modified_nanos)
                });
                if let Some((byte_len, mod_secs, mod_nanos)) = stat
                    && let Some(ref map) = guard
                    && let Some((captured_at, fp)) = map.get(path)
                    && now.duration_since(*captured_at) < MEDIA_FINGERPRINT_TTL
                    && fp.byte_len == byte_len
                    && fp.modified_unix_secs == mod_secs
                    && fp.modified_nanos == mod_nanos
                {
                    out.insert(id.clone(), fp.clone());
                    continue;
                }
                if let Some(fp) = crate::color_kit::color_config_file_fingerprint(path) {
                    if let Some(ref mut map) = guard {
                        map.insert(path.clone(), (now, fp.clone()));
                    }
                    out.insert(id.clone(), fp);
                }
                continue;
            }
            if let Some(ref map) = guard
                && let Some((captured_at, fp)) = map.get(path)
                && now.duration_since(*captured_at) < MEDIA_FINGERPRINT_TTL
            {
                out.insert(id.clone(), fp.clone());
                continue;
            }
            let Some(fp) = read_media_fingerprint(path) else {
                continue;
            };
            if let Some(ref mut map) = guard {
                map.insert(path.clone(), (now, fp.clone()));
            }
            out.insert(id.clone(), fp);
        }
        out
    }

    pub fn snapshot_sizes(&self) -> (u64, u64) {
        let vram_bytes = self.vram.lock().map_or(0, |g| g.total_bytes);
        let ssd_bytes = self.disk.as_ref().map_or(0, |d| d.stats().bytes_used);
        (vram_bytes, ssd_bytes)
    }

    pub fn lookup(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        hash: ContentHash,
        expected_format: wgpu::TextureFormat,
        diagnostics: &mut RenderGraphDiagnostics,
    ) -> Option<Picture> {
        if let Ok(mut guard) = self.vram.lock()
            && let Some(pic) = guard.get(hash, expected_format)
        {
            diagnostics.vram_hits = diagnostics.vram_hits.saturating_add(1);
            return Some(pic);
        }

        let disk = self.disk.as_ref()?;
        let entry = disk.get(hash)?;
        if entry.format != expected_format || entry.width == 0 || entry.height == 0 {
            return None;
        }
        let (_, bpp) = format_tag(entry.format)?;
        let usage = wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::RENDER_ATTACHMENT;
        let pooled = pool.take(
            device,
            "render-graph ssd hit",
            (entry.width, entry.height),
            entry.format,
            usage,
        );
        // Upload via a staging buffer copy recorded on `encoder` (never `queue.write_texture`)
        // so recycling a pooled texture after an earlier SSD hit within the same command buffer
        // executes strictly in encoder order without aliasing pixels.
        let tight_row = (entry.width.saturating_mul(bpp as u32)) as usize;
        let padded_row = tight_row.div_ceil(256) * 256;
        let padded_owned;
        let upload_bytes: &[u8] = if tight_row == padded_row {
            &entry.bytes
        } else {
            let mut padded = vec![0u8; padded_row.saturating_mul(entry.height as usize)];
            for y in 0..entry.height as usize {
                let src = y.saturating_mul(tight_row);
                let dst = y.saturating_mul(padded_row);
                if let Some(row) = entry.bytes.get(src..src + tight_row) {
                    padded[dst..dst + tight_row].copy_from_slice(row);
                }
            }
            padded_owned = padded;
            &padded_owned
        };
        let staging = wgpu::util::DeviceExt::create_buffer_init(
            device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("render-graph ssd hit staging"),
                contents: upload_bytes,
                usage: wgpu::BufferUsages::COPY_SRC,
            },
        );
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row as u32),
                    rows_per_image: Some(entry.height),
                },
            },
            pooled.texture().as_image_copy(),
            pooled.texture().size(),
        );
        let pic = Picture::from_pooled(pooled);
        if let Ok(mut guard) = self.vram.lock() {
            guard.insert(
                hash,
                pic.clone(),
                entry.width,
                entry.height,
                entry.format,
                self.vram_budget_bytes,
            );
        }
        diagnostics.ssd_hits = diagnostics.ssd_hits.saturating_add(1);
        Some(pic)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn store(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        compositor: &Compositor,
        hash: ContentHash,
        picture: &Picture,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) {
        if let Ok(mut guard) = self.vram.lock() {
            guard.insert(
                hash,
                picture.clone(),
                width,
                height,
                format,
                self.vram_budget_bytes,
            );
        }

        if self.disk.is_none() || width == 0 || height == 0 {
            return;
        }
        let Some((_, bpp)) = format_tag(format) else {
            return;
        };
        if let Ok(pending) = self.pending_disk.lock()
            && pending.iter().any(|p| p.hash == hash)
        {
            return;
        }
        if let Ok(mapping) = self.mapping_disk.lock()
            && mapping.iter().any(|p| p.hash == hash)
        {
            return;
        }
        let bpp_u32 = bpp as u32;
        let row_stride = width.saturating_mul(bpp_u32).next_multiple_of(256);
        let used_bytes = u64::from(row_stride).saturating_mul(u64::from(height));
        let Some(buffer) = self.staging_pool.acquire(device, used_bytes) else {
            return;
        };
        let copy_tex_pic = if picture.texture().is_some_and(|t| {
            t.usage().contains(wgpu::TextureUsages::COPY_SRC)
                && t.format() == format
                && t.width() == width
                && t.height() == height
        }) {
            None
        } else {
            self.copy_detours.fetch_add(1, Ordering::Relaxed);
            let stage_usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC;
            let pooled = compositor.pool().take(
                device,
                "render-graph ssd stage",
                (width, height),
                format,
                stage_usage,
            );
            let placement = LayerPlacement {
                to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                media: [0.0, 0.0, width as f32, height as f32],
                viewport: [0.0, 0.0, width as f32, height as f32],
                opacity: 1.0,
                blend_mode: 0,
                rounded: None,
                mip_level: 0,
                feather: [0.0; 4],
                masks: MaskSet::default(),
            };
            compositor.encode_picture(device, encoder, pooled.texture(), &[(placement, picture)]);
            Some(Picture::from_pooled(pooled))
        };

        let src_ref = copy_tex_pic.as_ref().unwrap_or(picture);
        let Some(src_tex) = src_ref.texture() else {
            return;
        };
        encoder.copy_texture_to_buffer(
            src_tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: buffer.buffer(),
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_stride),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        if let Ok(mut pending) = self.pending_disk.lock() {
            pending.push(PendingDiskWrite {
                hash,
                width,
                height,
                format,
                row_stride,
                bpp: bpp_u32,
                used_bytes,
                buffer,
            });
        }
    }

    /// Non-blocking playback path: starts async GPU readbacks for newly submitted node cache
    /// entries, polls the device without blocking (`PollType::Poll`), and dispatches mapped
    /// pooled staging buffers directly to the background SSD writer thread with zero CPU copy on
    /// the calling thread.
    pub fn poll_pending_disk_writes(&self, device: &wgpu::Device) {
        let Some(disk) = &self.disk else {
            if let Ok(mut pending) = self.pending_disk.lock() {
                pending.clear();
            }
            return;
        };

        let newly_submitted: Vec<PendingDiskWrite> = match self.pending_disk.lock() {
            Ok(mut guard) if !guard.is_empty() => std::mem::take(&mut *guard),
            _ => Vec::new(),
        };

        let mut ready_jobs = Vec::new();
        {
            let Ok(mut mapping) = self.mapping_disk.lock() else {
                return;
            };
            for item in newly_submitted {
                mapping.push(start_disk_map(item));
            }
            if mapping.is_empty() {
                return;
            }
            let _ = device.poll(wgpu::PollType::Poll);
            let mut still_pending = Vec::with_capacity(mapping.len());
            for item in mapping.drain(..) {
                match item.rx.try_recv() {
                    Ok(Ok(())) => {
                        ready_jobs.push(DiskWriteJob {
                            hash: item.hash,
                            width: item.width,
                            height: item.height,
                            format: item.format,
                            row_stride: item.row_stride,
                            bpp: item.bpp,
                            used_bytes: item.used_bytes,
                            buffer: item.buffer,
                        });
                    }
                    Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => {}
                    Err(mpsc::TryRecvError::Empty) => still_pending.push(item),
                }
            }
            *mapping = still_pending;
        }

        if ready_jobs.is_empty() {
            return;
        }
        if let Ok(mut worker_guard) = self.disk_writer.lock() {
            if worker_guard.is_none() {
                *worker_guard = DiskWriteWorker::spawn(Arc::clone(disk));
            }
            if let Some(worker) = worker_guard.as_ref() {
                for job in ready_jobs {
                    worker.try_enqueue(job);
                }
            }
        }
    }

    pub fn flush_pending_disk_writes(&self, device: &wgpu::Device) -> Result<(), String> {
        let pending_items: Vec<PendingDiskWrite> = {
            let mut guard = self
                .pending_disk
                .lock()
                .map_err(|_| "pending disk writes poisoned".to_owned())?;
            std::mem::take(&mut *guard)
        };
        let mut mapping_items: Vec<MappingDiskWrite> = {
            let mut guard = self
                .mapping_disk
                .lock()
                .map_err(|_| "mapping disk writes poisoned".to_owned())?;
            std::mem::take(&mut *guard)
        };
        let Some(disk) = &self.disk else {
            return Ok(());
        };

        for item in pending_items {
            mapping_items.push(start_disk_map(item));
        }

        if !mapping_items.is_empty() {
            device
                .poll(wgpu::PollType::wait_indefinitely())
                .map_err(|e| format!("disk writeback poll: {e}"))?;

            let mut scratch = Vec::new();
            for item in mapping_items {
                let map_res = item
                    .rx
                    .recv()
                    .map_err(|e| format!("disk writeback recv: {e}"))?;
                map_res.map_err(|e| format!("disk writeback map: {e}"))?;
                let job = DiskWriteJob {
                    hash: item.hash,
                    width: item.width,
                    height: item.height,
                    format: item.format,
                    row_stride: item.row_stride,
                    bpp: item.bpp,
                    used_bytes: item.used_bytes,
                    buffer: item.buffer,
                };
                write_mapped_job_to_disk(disk, job, &mut scratch)?;
            }
        }

        // Drain any background writer thread jobs queued by `poll_pending_disk_writes`.
        if let Ok(mut worker_guard) = self.disk_writer.lock() {
            drop(worker_guard.take());
        }
        disk.flush_index();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_config_fingerprint_uses_mtime_len_cache_and_detects_edits() {
        let dir = std::env::temp_dir().join(format!("ve-ocio-fp-cache-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let ocio_path = dir.join("test-config.ocio");
        std::fs::write(&ocio_path, b"ocio_profile_version: 2\n").expect("write v1");

        let cache = TwoTierNodeCache::with_vram_budget(1024 * 1024);
        let files = HashMap::from([(COLOR_CONFIG_FINGERPRINT_KEY.to_owned(), ocio_path.clone())]);

        let first = cache.media_fingerprints_for(&files);
        let fp1 = first
            .get(COLOR_CONFIG_FINGERPRINT_KEY)
            .expect("first ocio fp")
            .clone();
        assert!(fp1.path.contains("#sha256:"));

        let second = cache.media_fingerprints_for(&files);
        assert_eq!(second.get(COLOR_CONFIG_FINGERPRINT_KEY), Some(&fp1));

        std::fs::write(&ocio_path, b"ocio_profile_version: 2\n# edited\n").expect("write v2");
        let third = cache.media_fingerprints_for(&files);
        let fp3 = third
            .get(COLOR_CONFIG_FINGERPRINT_KEY)
            .expect("third ocio fp");
        assert_ne!(fp3.path, fp1.path);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_shares_disk_cache_across_concurrent_two_tier_instances() {
        let dir = std::env::temp_dir().join(format!("ve-two-tier-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let hash = ContentHash([0x5Au8; 32]);
        let payload = vec![0x3Cu8; 4 * 4 * 8];

        {
            let c1 =
                TwoTierNodeCache::open(1024 * 1024, Some(DiskCacheConfig::with_dir(&dir, 350)))
                    .expect("open c1");
            let c2 =
                TwoTierNodeCache::open(1024 * 1024, Some(DiskCacheConfig::with_dir(&dir, 350)))
                    .expect("open c2");
            let d1 = c1.disk.as_ref().expect("c1 disk");
            let d2 = c2.disk.as_ref().expect("c2 disk");
            assert!(
                Arc::ptr_eq(d1, d2),
                "concurrent TwoTierNodeCache::open must share one DiskCache"
            );

            d1.put(hash, 4, 4, wgpu::TextureFormat::Rgba16Float, &payload)
                .expect("put");
            assert_eq!(c1.snapshot_sizes().1, c2.snapshot_sizes().1);
            assert!(c2.snapshot_sizes().1 > 0);
        }

        let c3 = TwoTierNodeCache::open(1024 * 1024, Some(DiskCacheConfig::with_dir(&dir, 350)))
            .expect("reopen c3");
        let entry = c3
            .disk
            .as_ref()
            .expect("c3 disk")
            .get(hash)
            .expect("persisted entry");
        assert_eq!(entry.bytes, payload);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
