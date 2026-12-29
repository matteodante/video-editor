#[path = "disk_cache_io.rs"]
mod io;

use editor_core::render_plan::ContentHash;
use io::{
    HEADER_LEN, ReadEntryError, checksum_32, cleanup_stale_tmp_files, encode_index_records,
    make_instance_salt, read_and_verify_entry, scan_and_reconcile_dir, write_atomic_bytes,
    write_atomic_entry_with_checksum,
};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant, SystemTime};

pub const DEFAULT_DISK_CACHE_QUOTA_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const INDEX_PERSIST_BATCH: u32 = 32;
const INDEX_PERSIST_INTERVAL: Duration = Duration::from_secs(2);
const STALE_TMP_GRACE_PERIOD: Duration = Duration::from_secs(60);
const KEY_LOCK_STRIPES: usize = 64;

type SharedCacheRegistry = Mutex<HashMap<PathBuf, Weak<DiskCache>>>;

fn shared_registry() -> &'static SharedCacheRegistry {
    static REGISTRY: OnceLock<SharedCacheRegistry> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn canonical_root_key(root: &Path) -> PathBuf {
    fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskCacheConfig {
    pub dir: PathBuf,
    pub max_bytes: u64,
}

impl DiskCacheConfig {
    pub fn with_dir(dir: impl Into<PathBuf>, max_bytes: u64) -> Self {
        Self {
            dir: dir.into(),
            max_bytes,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskCacheEntry {
    pub width: u32,
    pub height: u32,
    pub format: wgpu::TextureFormat,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiskCacheStats {
    pub hits: u64,
    pub misses: u64,
    pub entries: usize,
    pub bytes_used: u64,
    pub max_bytes: u64,
    pub evictions: u64,
}

#[derive(Clone, Copy, Debug)]
struct IndexRecord {
    byte_len: u64,
    last_seq: u64,
    put_gen: u64,
}

struct DiskCacheIndex {
    max_bytes: u64,
    entries: HashMap<ContentHash, IndexRecord>,
    /// Keys removed from `entries` by eviction/clear whose file unlink has not finished yet.
    /// Prevents concurrent `get()` from resurrecting a doomed entry before its unlink runs.
    pending_unlinks: HashMap<ContentHash, usize>,
    bytes_used: u64,
    next_seq: u64,
    next_put_gen: u64,
    tmp_seq: u64,
    clear_gen: u64,
    hits: u64,
    misses: u64,
    evictions: u64,
    index_dirty: bool,
    mutations_since_persist: u32,
    last_persist: Instant,
    index_persists: u64,
}

impl DiskCacheIndex {
    fn next_tmp_seq(&mut self) -> u64 {
        self.tmp_seq = self.tmp_seq.saturating_add(1);
        self.tmp_seq
    }

    fn next_put_gen(&mut self) -> u64 {
        self.next_put_gen = self.next_put_gen.saturating_add(1);
        self.next_put_gen
    }

    fn note_pending_unlink(&mut self, hash: ContentHash) {
        *self.pending_unlinks.entry(hash).or_insert(0) += 1;
    }

    fn clear_pending_unlink(&mut self, hash: ContentHash) {
        if let Some(count) = self.pending_unlinks.get_mut(&hash) {
            if *count <= 1 {
                self.pending_unlinks.remove(&hash);
            } else {
                *count -= 1;
            }
        }
    }

    fn evict_until(&mut self, target_bytes: u64, protect: Option<ContentHash>) -> Vec<ContentHash> {
        let mut evicted = Vec::new();
        while self.bytes_used > target_bytes {
            let victim = self
                .entries
                .iter()
                .filter(|(k, _)| Some(**k) != protect)
                .min_by_key(|(_, rec)| rec.last_seq)
                .map(|(k, _)| *k);
            let Some(victim_hash) = victim else {
                break;
            };
            if let Some(prev) = self.entries.remove(&victim_hash) {
                self.bytes_used = self.bytes_used.saturating_sub(prev.byte_len);
            }
            self.note_pending_unlink(victim_hash);
            self.evictions = self.evictions.saturating_add(1);
            evicted.push(victim_hash);
        }
        evicted
    }

    fn take_persist_snapshot(&mut self, force: bool) -> Option<(Vec<u8>, u64)> {
        if !force {
            self.index_dirty = true;
            self.mutations_since_persist = self.mutations_since_persist.saturating_add(1);
            if self.mutations_since_persist < INDEX_PERSIST_BATCH
                && self.last_persist.elapsed() < INDEX_PERSIST_INTERVAL
            {
                return None;
            }
        } else if !self.index_dirty {
            return None;
        }
        let seq = self.next_tmp_seq();
        let mut records: Vec<(ContentHash, u64, u64)> = self
            .entries
            .iter()
            .map(|(k, r)| (*k, r.byte_len, r.last_seq))
            .collect();
        let bytes = encode_index_records(&mut records);
        self.index_dirty = false;
        self.mutations_since_persist = 0;
        self.last_persist = Instant::now();
        Some((bytes, seq))
    }
}

/// Persistent content-addressed LRU SSD cache storing raw intermediate node textures.
///
/// Cross-key file reads/writes, checksums, and `stats()` run without holding the in-memory index
/// mutex; striped per-key `RwLock`s serialize same-key mutations (`put`, `evict`, `clear`, corrupt
/// unlink) while allowing parallel cross-key I/O and concurrent same-key readers.
/// Global lock order: `key_locks[stripe]` -> `index`; `persist_lock` never nests with `key_locks`.
pub struct DiskCache {
    root: PathBuf,
    instance_salt: u64,
    key_locks: [RwLock<()>; KEY_LOCK_STRIPES],
    index: Mutex<DiskCacheIndex>,
    /// Tracks `last_persisted_seq` so a slower thread never overwrites a newer `index.bin`.
    persist_lock: Mutex<u64>,
    registry_key: Option<PathBuf>,
}

pub fn format_tag(format: wgpu::TextureFormat) -> Option<(u32, usize)> {
    match format {
        wgpu::TextureFormat::Rgba16Float => Some((1, 8)),
        wgpu::TextureFormat::Rgba32Float => Some((2, 16)),
        wgpu::TextureFormat::Rgba8Unorm => Some((3, 4)),
        _ => None,
    }
}

pub(super) fn format_from_tag(tag: u32) -> Option<(wgpu::TextureFormat, usize)> {
    match tag {
        1 => Some((wgpu::TextureFormat::Rgba16Float, 8)),
        2 => Some((wgpu::TextureFormat::Rgba32Float, 16)),
        3 => Some((wgpu::TextureFormat::Rgba8Unorm, 4)),
        _ => None,
    }
}

impl DiskCache {
    pub fn open(config: DiskCacheConfig) -> Result<Self, String> {
        Self::open_at(config.dir.join("v1"), config.max_bytes)
    }

    /// Opens or reuses the process-wide shared `DiskCache` for `config.dir`.
    pub fn open_shared(config: DiskCacheConfig) -> Result<Arc<Self>, String> {
        let root = config.dir.join("v1");
        fs::create_dir_all(&root)
            .map_err(|e| format!("create disk cache dir {}: {e}", root.display()))?;
        let key = canonical_root_key(&root);

        let existing = {
            let mut reg = shared_registry()
                .lock()
                .map_err(|_| "disk cache registry poisoned".to_owned())?;
            reg.retain(|_, weak| weak.strong_count() > 0);
            match reg.get(&key).and_then(Weak::upgrade) {
                Some(arc) => arc,
                None => {
                    let mut cache = Self::open_at(root, config.max_bytes)?;
                    cache.registry_key = Some(key.clone());
                    let shared = Arc::new(cache);
                    reg.insert(key, Arc::downgrade(&shared));
                    return Ok(shared);
                }
            }
        };

        let (evicted, snapshot) = {
            let mut idx = existing
                .index
                .lock()
                .map_err(|_| "disk cache index poisoned".to_owned())?;
            if config.max_bytes < idx.max_bytes {
                idx.max_bytes = config.max_bytes;
                let evicted = idx.evict_until(config.max_bytes, None);
                let snap = if !evicted.is_empty() {
                    idx.index_dirty = true;
                    idx.take_persist_snapshot(true)
                } else {
                    None
                };
                (evicted, snap)
            } else {
                (Vec::new(), None)
            }
        };
        existing.unlink_if_absent(&evicted);
        existing.write_index_snapshot(snapshot);
        Ok(existing)
    }

    fn open_at(root: PathBuf, max_bytes: u64) -> Result<Self, String> {
        fs::create_dir_all(&root)
            .map_err(|e| format!("create disk cache dir {}: {e}", root.display()))?;
        cleanup_stale_tmp_files(&root, SystemTime::now(), STALE_TMP_GRACE_PERIOD);

        let instance_salt = make_instance_salt(&root);
        let cache = Self {
            root,
            instance_salt,
            key_locks: std::array::from_fn(|_| RwLock::new(())),
            index: Mutex::new(DiskCacheIndex {
                max_bytes,
                entries: HashMap::new(),
                pending_unlinks: HashMap::new(),
                bytes_used: 0,
                next_seq: 1,
                next_put_gen: 1,
                tmp_seq: 1,
                clear_gen: 0,
                hits: 0,
                misses: 0,
                evictions: 0,
                index_dirty: false,
                mutations_since_persist: 0,
                last_persist: Instant::now(),
                index_persists: 0,
            }),
            persist_lock: Mutex::new(0),
            registry_key: None,
        };
        let (evicted, snapshot) = {
            let mut idx = cache
                .index
                .lock()
                .map_err(|_| "disk cache index poisoned".to_owned())?;
            let reconciled_missing = cache.load_and_reconcile_index(&mut idx);
            let evicted = idx.evict_until(max_bytes, None);
            let need_persist =
                reconciled_missing || !evicted.is_empty() || !cache.index_path().is_file();
            let snap = if need_persist {
                idx.index_dirty = true;
                idx.take_persist_snapshot(true)
            } else {
                None
            };
            (evicted, snap)
        };
        cache.unlink_if_absent(&evicted);
        cache.write_index_snapshot(snapshot);
        Ok(cache)
    }

    /// Writes any pending in-memory index updates to `index.bin`.
    pub fn flush_index(&self) {
        let snapshot = self
            .index
            .lock()
            .ok()
            .and_then(|mut idx| idx.take_persist_snapshot(true));
        self.write_index_snapshot(snapshot);
    }

    pub fn dir(&self) -> &Path {
        &self.root
    }

    pub fn stats(&self) -> DiskCacheStats {
        let Ok(idx) = self.index.lock() else {
            return DiskCacheStats::default();
        };
        DiskCacheStats {
            hits: idx.hits,
            misses: idx.misses,
            entries: idx.entries.len(),
            bytes_used: idx.bytes_used,
            max_bytes: idx.max_bytes,
            evictions: idx.evictions,
        }
    }

    pub fn get(&self, hash: ContentHash) -> Option<DiskCacheEntry> {
        let path = self.entry_path(hash);
        let read_guard = self.key_stripe(hash).read().ok()?;
        let (observed_put_gen, clear_gen, doomed) = {
            let mut idx = self.index.lock().ok()?;
            let put_gen = idx.entries.get(&hash).map(|r| r.put_gen);
            let doomed = put_gen.is_none() && idx.pending_unlinks.contains_key(&hash);
            if doomed {
                idx.misses = idx.misses.saturating_add(1);
            }
            (put_gen, idx.clear_gen, doomed)
        };
        if doomed {
            return None;
        }

        // File open, payload read, and checksum verification execute outside the index mutex.
        match read_and_verify_entry(&path) {
            Ok((entry, file_len)) => {
                let (evicted, snapshot) = {
                    let mut idx = self.index.lock().ok()?;
                    idx.hits = idx.hits.saturating_add(1);
                    if idx.clear_gen == clear_gen {
                        idx.next_seq = idx.next_seq.saturating_add(1);
                        let seq = idx.next_seq;
                        let old_len = idx.entries.get_mut(&hash).map(|rec| {
                            let prev = rec.byte_len;
                            rec.byte_len = file_len;
                            rec.last_seq = seq;
                            prev
                        });
                        if let Some(prev) = old_len {
                            idx.bytes_used =
                                idx.bytes_used.saturating_sub(prev).saturating_add(file_len);
                            let max_bytes = idx.max_bytes;
                            let evicted = idx.evict_until(max_bytes, Some(hash));
                            (evicted, idx.take_persist_snapshot(false))
                        } else if observed_put_gen.is_none()
                            && !idx.pending_unlinks.contains_key(&hash)
                            && idx.max_bytes > 0
                            && file_len <= idx.max_bytes
                        {
                            let put_gen = idx.next_put_gen();
                            idx.entries.insert(
                                hash,
                                IndexRecord {
                                    byte_len: file_len,
                                    last_seq: seq,
                                    put_gen,
                                },
                            );
                            idx.bytes_used = idx.bytes_used.saturating_add(file_len);
                            let max_bytes = idx.max_bytes;
                            let evicted = idx.evict_until(max_bytes, Some(hash));
                            (evicted, idx.take_persist_snapshot(false))
                        } else {
                            // Entry was evicted/cleared while we read it or exceeds quota.
                            (Vec::new(), None)
                        }
                    } else {
                        (Vec::new(), None)
                    }
                };
                // Drop read stripe before acquiring write stripes for any evicted victims.
                drop(read_guard);
                self.unlink_if_absent(&evicted);
                self.write_index_snapshot(snapshot);
                Some(entry)
            }
            Err(ReadEntryError::Transient) => {
                if let Ok(mut idx) = self.index.lock() {
                    idx.misses = idx.misses.saturating_add(1);
                }
                None
            }
            Err(ReadEntryError::NotFound) => {
                let snapshot = {
                    let mut idx = self.index.lock().ok()?;
                    let removed = idx.entries.remove(&hash);
                    if let Some(prev) = removed {
                        idx.bytes_used = idx.bytes_used.saturating_sub(prev.byte_len);
                    }
                    idx.misses = idx.misses.saturating_add(1);
                    if removed.is_some() {
                        idx.take_persist_snapshot(false)
                    } else {
                        None
                    }
                };
                drop(read_guard);
                self.write_index_snapshot(snapshot);
                None
            }
            Err(ReadEntryError::Corrupt) => {
                // Upgrade read -> write stripe safely (release read first) and verify no newer
                // `put(hash)` replaced the file before removing from index or unlinking.
                drop(read_guard);
                let write_guard = self.key_stripe(hash).write().ok()?;
                let (should_unlink, snapshot) = {
                    let mut idx = self.index.lock().ok()?;
                    idx.misses = idx.misses.saturating_add(1);
                    let current_put_gen = idx.entries.get(&hash).map(|r| r.put_gen);
                    if current_put_gen == observed_put_gen {
                        if let Some(prev) = idx.entries.remove(&hash) {
                            idx.bytes_used = idx.bytes_used.saturating_sub(prev.byte_len);
                        }
                        (true, idx.take_persist_snapshot(false))
                    } else {
                        (false, None)
                    }
                };
                if should_unlink {
                    let _ = fs::remove_file(&path);
                }
                drop(write_guard);
                self.write_index_snapshot(snapshot);
                None
            }
        }
    }

    pub fn put(
        &self,
        hash: ContentHash,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
        bytes: &[u8],
    ) -> Result<bool, String> {
        let Some((tag, bpp)) = format_tag(format) else {
            return Ok(false);
        };
        let expected_len = usize::try_from(width)
            .ok()
            .and_then(|w| w.checked_mul(usize::try_from(height).ok()?))
            .and_then(|px| px.checked_mul(bpp))
            .ok_or_else(|| "disk cache dimensions overflow".to_owned())?;
        if bytes.len() != expected_len {
            return Err(format!(
                "disk cache put length mismatch: got {} expected {expected_len}",
                bytes.len()
            ));
        }

        let file_len = (HEADER_LEN as u64).saturating_add(bytes.len() as u64);
        // Checksum runs completely outside every lock.
        let checksum = checksum_32(width, height, tag, bytes);
        let path = self.entry_path(hash);

        let write_guard = self
            .key_stripe(hash)
            .write()
            .map_err(|_| "disk cache key stripe poisoned".to_owned())?;
        let (tmp_seq, clear_gen) = {
            let mut idx = self
                .index
                .lock()
                .map_err(|_| "disk cache index poisoned".to_owned())?;
            if idx.max_bytes == 0 || file_len > idx.max_bytes {
                return Ok(false);
            }
            (idx.next_tmp_seq(), idx.clear_gen)
        };

        // Temp-file write + atomic rename execute outside the index mutex under this key's stripe.
        write_atomic_entry_with_checksum(
            &path,
            width,
            height,
            tag,
            checksum,
            bytes,
            self.instance_salt,
            tmp_seq,
        )?;

        let (evicted, snapshot, cleared_concurrently) = {
            let mut idx = self
                .index
                .lock()
                .map_err(|_| "disk cache index poisoned".to_owned())?;
            if idx.clear_gen != clear_gen || idx.max_bytes == 0 || file_len > idx.max_bytes {
                (Vec::new(), None, true)
            } else {
                let existing_bytes = idx.entries.get(&hash).map_or(0, |r| r.byte_len);
                idx.next_seq = idx.next_seq.saturating_add(1);
                let seq = idx.next_seq;
                let put_gen = idx.next_put_gen();
                idx.bytes_used = idx
                    .bytes_used
                    .saturating_sub(existing_bytes)
                    .saturating_add(file_len);
                idx.entries.insert(
                    hash,
                    IndexRecord {
                        byte_len: file_len,
                        last_seq: seq,
                        put_gen,
                    },
                );
                let max_bytes = idx.max_bytes;
                let evicted = idx.evict_until(max_bytes, Some(hash));
                let snap = idx.take_persist_snapshot(false);
                (evicted, snap, false)
            }
        };

        if cleared_concurrently {
            // Still holding this key's write stripe, so no newer `put(hash)` could have replaced it.
            let _ = fs::remove_file(&path);
            return Ok(false);
        }
        // Release this key's stripe before acquiring other stripes to unlink evicted victims.
        drop(write_guard);
        self.unlink_if_absent(&evicted);
        self.write_index_snapshot(snapshot);
        Ok(true)
    }

    pub fn clear(&self) {
        let (keys, snapshot) = {
            let Ok(mut idx) = self.index.lock() else {
                return;
            };
            let keys: Vec<ContentHash> = idx.entries.keys().copied().collect();
            idx.entries.clear();
            idx.bytes_used = 0;
            idx.clear_gen = idx.clear_gen.saturating_add(1);
            for &hash in &keys {
                idx.note_pending_unlink(hash);
            }
            idx.index_dirty = true;
            let snap = idx.take_persist_snapshot(true);
            (keys, snap)
        };
        self.unlink_if_absent(&keys);
        self.write_index_snapshot(snapshot);
    }

    fn key_stripe(&self, hash: ContentHash) -> &RwLock<()> {
        let b = hash.0;
        let idx = usize::from(b[0])
            .wrapping_add(usize::from(b[15]).wrapping_mul(3))
            .wrapping_add(usize::from(b[31]).wrapping_mul(7))
            & (KEY_LOCK_STRIPES - 1);
        &self.key_locks[idx]
    }

    fn entry_path(&self, hash: ContentHash) -> PathBuf {
        self.root.join(format!("{}.rf", hash.to_hex()))
    }

    fn index_path(&self) -> PathBuf {
        self.root.join("index.bin")
    }

    /// Unlinks each evicted/cleared key under its own write stripe ONLY if no newer `put(hash)`
    /// has re-inserted it into `index` in the meantime.
    fn unlink_if_absent(&self, hashes: &[ContentHash]) {
        for &hash in hashes {
            let Ok(_write_guard) = self.key_stripe(hash).write() else {
                continue;
            };
            let should_unlink = if let Ok(mut idx) = self.index.lock() {
                idx.clear_pending_unlink(hash);
                !idx.entries.contains_key(&hash)
            } else {
                false
            };
            if should_unlink {
                let _ = fs::remove_file(self.entry_path(hash));
            }
        }
    }

    fn write_index_snapshot(&self, snapshot: Option<(Vec<u8>, u64)>) {
        let Some((data, seq)) = snapshot else {
            return;
        };
        let Ok(mut last_seq) = self.persist_lock.lock() else {
            return;
        };
        if seq <= *last_seq {
            return;
        }
        if write_atomic_bytes(&self.index_path(), &data, self.instance_salt, seq).is_ok() {
            *last_seq = seq;
            drop(last_seq);
            if let Ok(mut idx) = self.index.lock() {
                idx.index_persists = idx.index_persists.saturating_add(1);
            }
        }
    }

    fn load_and_reconcile_index(&self, idx: &mut DiskCacheIndex) -> bool {
        let reconciled = scan_and_reconcile_dir(&self.root, &self.index_path());
        for (hash, len, seq) in reconciled.entries {
            let put_gen = idx.next_put_gen();
            idx.entries.insert(
                hash,
                IndexRecord {
                    byte_len: len,
                    last_seq: seq,
                    put_gen,
                },
            );
            idx.bytes_used = idx.bytes_used.saturating_add(len);
        }
        idx.next_seq = reconciled.max_seq.saturating_add(1);
        reconciled.index_changed
    }
}

impl Drop for DiskCache {
    fn drop(&mut self) {
        if let Some(key) = self.registry_key.take()
            && let Ok(mut reg) = shared_registry().lock()
        {
            if reg.get(&key).is_none_or(|w| w.strong_count() == 0) {
                self.flush_index();
                reg.remove(&key);
            }
            return;
        }
        self.flush_index();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::fs::File;

    fn temp_cache_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ve-disk-cache-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn put_f16(c: &DiskCache, hash: ContentHash, side: u32, payload: &[u8]) -> bool {
        c.put(hash, side, side, wgpu::TextureFormat::Rgba16Float, payload)
            .unwrap()
    }

    #[test]
    fn persists_entries_across_restarts_and_evicts_lru_by_quota() {
        let dir = temp_cache_dir("lru");
        let (h1, h2, h3) = (
            ContentHash([1; 32]),
            ContentHash([2; 32]),
            ContentHash([3; 32]),
        );
        let (p1, p2, p3) = (vec![0x11; 128], vec![0x22; 128], vec![0x33; 128]);
        {
            let cache = DiskCache::open(DiskCacheConfig::with_dir(&dir, 350)).unwrap();
            assert!(put_f16(&cache, h1, 4, &p1));
            assert!(put_f16(&cache, h2, 4, &p2));
            assert_eq!(cache.get(h1).unwrap().bytes, p1);
            assert!(put_f16(&cache, h3, 4, &p3));
            assert!(
                cache.stats().bytes_used <= 350
                    && cache.stats().entries == 2
                    && cache.stats().evictions >= 1
            );
        }
        let reopened = DiskCache::open(DiskCacheConfig::with_dir(&dir, 350)).unwrap();
        assert_eq!(reopened.stats().entries, 2);
        assert_eq!(reopened.get(h1).unwrap().bytes, p1);
        assert_eq!(reopened.get(h3).unwrap().bytes, p3);
        assert!(reopened.get(h2).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn batched_puts_avoid_rewriting_index_every_insert_and_survive_reopen_and_stale_index() {
        let dir = temp_cache_dir("batched-index");
        let payload = vec![0x42u8; 32];
        let count = 20u8;
        let index_path;
        {
            let cache = DiskCache::open(DiskCacheConfig::with_dir(&dir, 64 * 1024)).unwrap();
            index_path = cache.index_path();
            let persists_after_open = cache.index.lock().unwrap().index_persists;
            for i in 0..count {
                assert!(put_f16(&cache, ContentHash([i; 32]), 2, &payload));
            }
            assert_eq!(
                cache.index.lock().unwrap().index_persists,
                persists_after_open
            );
        }
        let reopened = DiskCache::open(DiskCacheConfig::with_dir(&dir, 64 * 1024)).unwrap();
        assert_eq!(reopened.stats().entries, usize::from(count));
        for i in 0..count {
            assert_eq!(reopened.get(ContentHash([i; 32])).unwrap().bytes, payload);
        }
        drop(reopened);

        let _ = fs::remove_file(&index_path);
        let recovered = DiskCache::open(DiskCacheConfig::with_dir(&dir, 64 * 1024)).unwrap();
        assert_eq!(recovered.stats().entries, usize::from(count));
        assert_eq!(recovered.get(ContentHash([7; 32])).unwrap().bytes, payload);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn overwriting_existing_entry_replaces_atomically_without_leaving_temp_files() {
        let dir = temp_cache_dir("atomic-replace");
        let h = ContentHash([0xAB; 32]);
        let p2 = vec![0x99u8; 32];
        let cache = DiskCache::open(DiskCacheConfig::with_dir(&dir, 64 * 1024)).unwrap();
        assert!(put_f16(&cache, h, 2, &[0x11; 32]));
        assert!(put_f16(&cache, h, 2, &p2));
        cache.flush_index();
        assert_eq!(cache.get(h).unwrap().bytes, p2);
        let leftover: Vec<_> = fs::read_dir(cache.dir())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftover.is_empty(), "temp files leaked: {leftover:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_shared_reuses_one_instance_and_tightens_quota_across_handles() {
        let dir = temp_cache_dir("shared");
        let h1 = ContentHash([1; 32]);
        let h2 = ContentHash([2; 32]);
        let p = vec![0x33; 128];
        {
            let a = DiskCache::open_shared(DiskCacheConfig::with_dir(&dir, 350)).unwrap();
            let b = DiskCache::open_shared(DiskCacheConfig::with_dir(dir.join("."), 350)).unwrap();
            assert!(Arc::ptr_eq(&a, &b));
            assert!(put_f16(&a, h1, 4, &p));
            assert!(put_f16(&b, h2, 4, &p));
            assert_eq!(a.stats().entries, 2);
            let tighter = DiskCache::open_shared(DiskCacheConfig::with_dir(&dir, 200)).unwrap();
            assert!(Arc::ptr_eq(&a, &tighter));
            assert_eq!(a.stats().entries, 1);
            assert!(a.stats().bytes_used <= 200);
        }
        let reopened = DiskCache::open_shared(DiskCacheConfig::with_dir(&dir, 350)).unwrap();
        assert_eq!(reopened.stats().entries, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn transient_permission_denied_does_not_evict_or_unlink_valid_entry() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_cache_dir("transient");
        let h = ContentHash([0x5E; 32]);
        let payload = vec![0xA5u8; 128];
        let cache = DiskCache::open(DiskCacheConfig::with_dir(&dir, 64 * 1024)).unwrap();
        assert!(put_f16(&cache, h, 4, &payload));
        let path = cache.entry_path(h);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        let blocked = File::open(&path).is_err();
        if blocked {
            assert!(cache.get(h).is_none(), "unreadable file must miss");
            assert!(path.exists(), "transient error must not unlink valid file");
            assert_eq!(cache.stats().entries, 1, "transient error must keep index");
        }
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(cache.get(h).unwrap().bytes, payload);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn older_index_snapshot_never_overwrites_newer_persisted_snapshot() {
        let dir = temp_cache_dir("monotonic-snap");
        let cache = DiskCache::open(DiskCacheConfig::with_dir(&dir, 64 * 1024)).unwrap();
        let newer = b"newer-snapshot\n".to_vec();
        let older = b"older-snapshot\n".to_vec();
        cache.write_index_snapshot(Some((newer.clone(), 50)));
        cache.write_index_snapshot(Some((older, 49)));
        assert_eq!(fs::read(cache.index_path()).unwrap(), newer);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_put_get_evict_clear_stress_preserves_quota_and_valid_entries() {
        let dir = temp_cache_dir("mt-stress");
        // Each 4x4 Rgba16Float entry is 32 header + 128 payload = 160 bytes; 160 * 12 = 1920 bytes.
        let max_bytes = 160 * 12;
        let cache = DiskCache::open_shared(DiskCacheConfig::with_dir(&dir, max_bytes)).unwrap();
        let threads = 8usize;
        let iters = 120usize;

        std::thread::scope(|scope| {
            for tid in 0..threads {
                let c = Arc::clone(&cache);
                scope.spawn(move || {
                    for step in 0..iters {
                        // Mix overlapping hot keys (0..8) and wider keys (0..32) to force races + evictions.
                        let k_id = if step % 3 == 0 {
                            ((tid + step) % 8) as u8
                        } else {
                            ((tid * 7 + step) % 32) as u8
                        };
                        let hash = ContentHash([k_id; 32]);
                        let payload = vec![k_id.wrapping_mul(13).wrapping_add(1); 128];
                        match (tid + step) % 19 {
                            0 => c.clear(),
                            1..=9 => {
                                // `Ok(false)` is valid when a concurrent `clear()` cancels an
                                // in-flight `put`; `Err` is never allowed.
                                let _ = put_f16(&c, hash, 4, &payload);
                            }
                            _ => {
                                if let Some(entry) = c.get(hash) {
                                    assert_eq!(
                                        entry.bytes, payload,
                                        "corrupted payload for {k_id}"
                                    );
                                }
                            }
                        }
                        let st = c.stats();
                        assert!(
                            st.bytes_used <= max_bytes,
                            "bytes_used {} exceeded max_bytes {max_bytes}",
                            st.bytes_used
                        );
                    }
                });
            }
        });

        assert!(cache.stats().bytes_used <= max_bytes);
        // Concurrent overlapping puts that fit within quota (no clear/evict) must lose zero entries.
        cache.clear();
        std::thread::scope(|scope| {
            for tid in 0..4u8 {
                let c = Arc::clone(&cache);
                scope.spawn(move || {
                    for k in 0..12u8 {
                        let hash = ContentHash([k.wrapping_add(100); 32]);
                        let payload = vec![k.wrapping_add(7); 128];
                        assert!(put_f16(&c, hash, 4, &payload));
                        if tid % 2 == 0 {
                            assert_eq!(c.get(hash).unwrap().bytes, payload);
                        }
                    }
                });
            }
        });
        assert_eq!(cache.stats().entries, 12);
        assert_eq!(cache.stats().bytes_used, max_bytes);
        for k_id in 0..12u8 {
            let hash = ContentHash([k_id.wrapping_add(100); 32]);
            let expected = vec![k_id.wrapping_add(7); 128];
            let got = cache.get(hash).expect("valid entry lost after stress");
            assert_eq!(got.bytes, expected);
        }
        cache.flush_index();
        drop(cache);

        let reopened = DiskCache::open_shared(DiskCacheConfig::with_dir(&dir, max_bytes)).unwrap();
        assert_eq!(reopened.stats().entries, 12);
        assert_eq!(reopened.stats().bytes_used, max_bytes);
        let _ = fs::remove_dir_all(&dir);
    }
}
