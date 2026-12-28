use editor_core::render_plan::ContentHash;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAGIC: &[u8; 8] = b"VECF0001";
const HEADER_LEN: usize = 32;
pub const DEFAULT_DISK_CACHE_QUOTA_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const INDEX_PERSIST_BATCH: u32 = 32;
const INDEX_PERSIST_INTERVAL: Duration = Duration::from_secs(2);
const STALE_TMP_GRACE_PERIOD: Duration = Duration::from_secs(60);

type SharedCacheRegistry = Mutex<HashMap<PathBuf, Weak<Mutex<DiskCache>>>>;

fn shared_registry() -> &'static SharedCacheRegistry {
    static REGISTRY: OnceLock<SharedCacheRegistry> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn canonical_root_key(root: &Path) -> PathBuf {
    fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

fn cleanup_stale_tmp_files(root: &Path, now: SystemTime, stale_after: Duration) {
    let Ok(read_dir) = fs::read_dir(root) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.contains(".tmp."))
        {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if meta.is_file()
            && now
                .duration_since(modified)
                .is_ok_and(|age| age >= stale_after)
        {
            let _ = fs::remove_file(&path);
        }
    }
}

fn make_instance_salt(root: &Path) -> u64 {
    let mut h = DefaultHasher::new();
    root.hash(&mut h);
    std::thread::current().id().hash(&mut h);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    nanos.hash(&mut h);
    h.finish()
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
}

/// Persistent content-addressed LRU SSD cache storing raw intermediate node textures.
pub struct DiskCache {
    root: PathBuf,
    max_bytes: u64,
    entries: HashMap<ContentHash, IndexRecord>,
    bytes_used: u64,
    next_seq: u64,
    tmp_seq: u64,
    instance_salt: u64,
    hits: u64,
    misses: u64,
    evictions: u64,
    index_dirty: bool,
    mutations_since_persist: u32,
    last_persist: Instant,
    index_persists: u64,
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

fn format_from_tag(tag: u32) -> Option<(wgpu::TextureFormat, usize)> {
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
    /// Concurrent in-process callers targeting the same cache directory share one
    /// `Arc<Mutex<DiskCache>>` so `index.bin`, LRU metadata, and quota eviction stay serialized.
    pub fn open_shared(config: DiskCacheConfig) -> Result<Arc<Mutex<Self>>, String> {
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
                    let shared = Arc::new(Mutex::new(cache));
                    reg.insert(key, Arc::downgrade(&shared));
                    return Ok(shared);
                }
            }
        };

        let mut guard = existing
            .lock()
            .map_err(|_| "disk cache poisoned".to_owned())?;
        if config.max_bytes < guard.max_bytes {
            guard.max_bytes = config.max_bytes;
            let before = guard.evictions;
            guard.enforce_quota();
            if guard.evictions > before {
                guard.persist_index();
            }
        }
        drop(guard);
        Ok(existing)
    }

    fn open_at(root: PathBuf, max_bytes: u64) -> Result<Self, String> {
        fs::create_dir_all(&root)
            .map_err(|e| format!("create disk cache dir {}: {e}", root.display()))?;
        cleanup_stale_tmp_files(&root, SystemTime::now(), STALE_TMP_GRACE_PERIOD);

        let instance_salt = make_instance_salt(&root);
        let mut cache = Self {
            root,
            max_bytes,
            entries: HashMap::new(),
            bytes_used: 0,
            next_seq: 1,
            tmp_seq: 1,
            instance_salt,
            hits: 0,
            misses: 0,
            evictions: 0,
            index_dirty: false,
            mutations_since_persist: 0,
            last_persist: Instant::now(),
            index_persists: 0,
            registry_key: None,
        };
        let reconciled_missing = cache.load_and_reconcile_index();
        cache.enforce_quota();
        if reconciled_missing || cache.evictions > 0 || !cache.index_path().is_file() {
            cache.persist_index();
        }
        Ok(cache)
    }

    /// Writes any pending in-memory index updates to `index.bin`.
    pub fn flush_index(&mut self) {
        if self.index_dirty {
            self.persist_index();
        }
    }

    pub fn dir(&self) -> &Path {
        &self.root
    }

    pub fn stats(&self) -> DiskCacheStats {
        DiskCacheStats {
            hits: self.hits,
            misses: self.misses,
            entries: self.entries.len(),
            bytes_used: self.bytes_used,
            max_bytes: self.max_bytes,
            evictions: self.evictions,
        }
    }

    pub fn get(&mut self, hash: ContentHash) -> Option<DiskCacheEntry> {
        let path = self.entry_path(hash);
        if !self.entries.contains_key(&hash) && !path.is_file() {
            self.misses = self.misses.saturating_add(1);
            return None;
        }
        match read_and_verify_entry(&path) {
            Ok((entry, file_len)) => {
                self.next_seq = self.next_seq.saturating_add(1);
                let seq = self.next_seq;
                if let Some(rec) = self.entries.get_mut(&hash) {
                    self.bytes_used = self
                        .bytes_used
                        .saturating_sub(rec.byte_len)
                        .saturating_add(file_len);
                    rec.byte_len = file_len;
                    rec.last_seq = seq;
                } else {
                    self.entries.insert(
                        hash,
                        IndexRecord {
                            byte_len: file_len,
                            last_seq: seq,
                        },
                    );
                    self.bytes_used = self.bytes_used.saturating_add(file_len);
                }
                self.hits = self.hits.saturating_add(1);
                self.mark_index_dirty();
                Some(entry)
            }
            Err(_) => {
                self.remove_entry_record(hash, &path);
                self.misses = self.misses.saturating_add(1);
                self.mark_index_dirty();
                None
            }
        }
    }

    pub fn put(
        &mut self,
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
        if self.max_bytes == 0 || file_len > self.max_bytes {
            return Ok(false);
        }

        let existing_bytes = self.entries.get(&hash).map_or(0, |r| r.byte_len);
        let needed_after_put = self
            .bytes_used
            .saturating_sub(existing_bytes)
            .saturating_add(file_len);
        if needed_after_put > self.max_bytes {
            self.evict_until(self.max_bytes.saturating_sub(file_len), Some(hash));
        }

        let path = self.entry_path(hash);
        self.tmp_seq = self.tmp_seq.saturating_add(1);
        write_atomic_entry(
            &path,
            width,
            height,
            tag,
            bytes,
            self.instance_salt,
            self.tmp_seq,
        )?;

        self.next_seq = self.next_seq.saturating_add(1);
        let seq = self.next_seq;
        self.bytes_used = self
            .bytes_used
            .saturating_sub(existing_bytes)
            .saturating_add(file_len);
        self.entries.insert(
            hash,
            IndexRecord {
                byte_len: file_len,
                last_seq: seq,
            },
        );
        self.enforce_quota();
        self.mark_index_dirty();
        Ok(true)
    }

    pub fn clear(&mut self) {
        let keys: Vec<ContentHash> = self.entries.keys().copied().collect();
        for k in keys {
            let p = self.entry_path(k);
            let _ = fs::remove_file(p);
        }
        self.entries.clear();
        self.bytes_used = 0;
        self.persist_index();
    }

    fn entry_path(&self, hash: ContentHash) -> PathBuf {
        self.root.join(format!("{}.rf", hash.to_hex()))
    }

    fn index_path(&self) -> PathBuf {
        self.root.join("index.bin")
    }

    fn remove_entry_record(&mut self, hash: ContentHash, path: &Path) {
        if let Some(prev) = self.entries.remove(&hash) {
            self.bytes_used = self.bytes_used.saturating_sub(prev.byte_len);
        }
        let _ = fs::remove_file(path);
    }

    fn load_and_reconcile_index(&mut self) -> bool {
        let idx_path = self.index_path();
        let mut max_seq = 0u64;
        let mut index_changed = false;
        if let Ok(text) = fs::read_to_string(&idx_path) {
            for line in text.lines() {
                let mut parts = line.split('\t');
                let Some(hex) = parts.next() else { continue };
                let Some(len_s) = parts.next() else { continue };
                let Some(seq_s) = parts.next() else { continue };
                let Some(hash) = ContentHash::from_hex(hex) else {
                    index_changed = true;
                    continue;
                };
                let (Ok(len), Ok(seq)) = (len_s.parse::<u64>(), seq_s.parse::<u64>()) else {
                    index_changed = true;
                    continue;
                };
                let p = self.entry_path(hash);
                if let Ok(meta) = fs::metadata(&p)
                    && meta.is_file()
                    && meta.len() == len
                    && len >= HEADER_LEN as u64
                {
                    self.entries.insert(
                        hash,
                        IndexRecord {
                            byte_len: len,
                            last_seq: seq,
                        },
                    );
                    self.bytes_used = self.bytes_used.saturating_add(len);
                    max_seq = max_seq.max(seq);
                } else {
                    index_changed = true;
                }
            }
        }
        if let Ok(read_dir) = fs::read_dir(&self.root) {
            for entry in read_dir.flatten() {
                let path = entry.path();
                let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if path.extension().and_then(|e| e.to_str()) != Some("rf") {
                    continue;
                }
                let Some(hash) = ContentHash::from_hex(stem) else {
                    let _ = fs::remove_file(&path);
                    continue;
                };
                if self.entries.contains_key(&hash) {
                    continue;
                }
                if let Ok(meta) = entry.metadata()
                    && meta.is_file()
                    && meta.len() >= HEADER_LEN as u64
                {
                    max_seq = max_seq.saturating_add(1);
                    let len = meta.len();
                    self.entries.insert(
                        hash,
                        IndexRecord {
                            byte_len: len,
                            last_seq: max_seq,
                        },
                    );
                    self.bytes_used = self.bytes_used.saturating_add(len);
                    index_changed = true;
                }
            }
        }
        self.next_seq = max_seq.saturating_add(1);
        index_changed
    }

    fn enforce_quota(&mut self) {
        if self.bytes_used > self.max_bytes {
            self.evict_until(self.max_bytes, None);
        }
    }

    fn evict_until(&mut self, target_bytes: u64, protect: Option<ContentHash>) {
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
            let path = self.entry_path(victim_hash);
            self.remove_entry_record(victim_hash, &path);
            self.evictions = self.evictions.saturating_add(1);
        }
    }

    fn mark_index_dirty(&mut self) {
        self.index_dirty = true;
        self.mutations_since_persist = self.mutations_since_persist.saturating_add(1);
        if self.mutations_since_persist >= INDEX_PERSIST_BATCH
            || self.last_persist.elapsed() >= INDEX_PERSIST_INTERVAL
        {
            self.persist_index();
        }
    }

    fn persist_index(&mut self) {
        self.tmp_seq = self.tmp_seq.saturating_add(1);
        let seq = self.tmp_seq;
        let salt = self.instance_salt;
        let mut records: Vec<(ContentHash, IndexRecord)> =
            self.entries.iter().map(|(k, v)| (*k, *v)).collect();
        records.sort_by_key(|(_, r)| r.last_seq);
        let mut text = String::with_capacity(records.len() * 88);
        for (hash, rec) in records {
            text.push_str(&hash.to_hex());
            text.push('\t');
            text.push_str(&rec.byte_len.to_string());
            text.push('\t');
            text.push_str(&rec.last_seq.to_string());
            text.push('\n');
        }
        if write_atomic_bytes(&self.index_path(), text.as_bytes(), salt, seq).is_ok() {
            self.index_dirty = false;
            self.mutations_since_persist = 0;
            self.last_persist = Instant::now();
            self.index_persists = self.index_persists.saturating_add(1);
        }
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

fn fnv1a_32_header_and_payload(width: u32, height: u32, tag: u32, payload: &[u8]) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u32::from(b);
            h = h.wrapping_mul(0x0100_0193);
        }
    };
    feed(&width.to_le_bytes());
    feed(&height.to_le_bytes());
    feed(&tag.to_le_bytes());
    feed(&(payload.len() as u64).to_le_bytes());
    feed(payload);
    h
}

fn write_atomic_entry(
    target: &Path,
    width: u32,
    height: u32,
    tag: u32,
    payload: &[u8],
    salt: u64,
    seq: u64,
) -> Result<(), String> {
    let checksum = fnv1a_32_header_and_payload(width, height, tag, payload);
    let mut header = [0u8; HEADER_LEN];
    header[0..8].copy_from_slice(MAGIC);
    header[8..12].copy_from_slice(&width.to_le_bytes());
    header[12..16].copy_from_slice(&height.to_le_bytes());
    header[16..20].copy_from_slice(&tag.to_le_bytes());
    header[20..24].copy_from_slice(&checksum.to_le_bytes());
    header[24..32].copy_from_slice(&(payload.len() as u64).to_le_bytes());

    let tmp = target.with_extension(format!("rf.tmp.{}.{salt:x}.{seq}", std::process::id()));
    let mut file = File::create(&tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;
    if let Err(e) = file
        .write_all(&header)
        .and_then(|_| file.write_all(payload))
        .and_then(|_| file.flush())
    {
        let _ = fs::remove_file(&tmp);
        return Err(format!("write {}: {e}", tmp.display()));
    }
    drop(file);
    atomic_replace_file(&tmp, target)
}

fn write_atomic_bytes(target: &Path, data: &[u8], salt: u64, seq: u64) -> Result<(), String> {
    let tmp = target.with_extension(format!("tmp.{}.{salt:x}.{seq}", std::process::id()));
    fs::write(&tmp, data).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    atomic_replace_file(&tmp, target)
}

/// Replaces `target` with `tmp` atomically, retrying transient Windows sharing violations before
/// ever falling back to remove-then-rename on `AlreadyExists`.
fn atomic_replace_file(tmp: &Path, target: &Path) -> Result<(), String> {
    let max_attempts: usize = if cfg!(windows) { 6 } else { 2 };
    for attempt in 0..max_attempts {
        match fs::rename(tmp, target) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let already_exists = err.kind() == ErrorKind::AlreadyExists
                    || (cfg!(windows) && err.raw_os_error() == Some(183));
                if already_exists && attempt + 1 < max_attempts {
                    let _ = fs::remove_file(target);
                    continue;
                }
                let transient_win = cfg!(windows)
                    && (err.kind() == ErrorKind::PermissionDenied
                        || matches!(err.raw_os_error(), Some(5 | 32 | 33)));
                if transient_win && attempt + 1 < max_attempts {
                    std::thread::sleep(Duration::from_millis(10 * (attempt as u64 + 1)));
                    continue;
                }
                let _ = fs::remove_file(tmp);
                return Err(format!(
                    "rename {} -> {}: {err}",
                    tmp.display(),
                    target.display()
                ));
            }
        }
    }
    let _ = fs::remove_file(tmp);
    Err(format!(
        "rename {} -> {} failed",
        tmp.display(),
        target.display()
    ))
}

fn read_and_verify_entry(path: &Path) -> Result<(DiskCacheEntry, u64), String> {
    let mut file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("stat {}: {e}", path.display()))?;
    if meta.len() < HEADER_LEN as u64 {
        return Err("truncated disk cache header".into());
    }
    let mut header = [0u8; HEADER_LEN];
    file.read_exact(&mut header)
        .map_err(|e| format!("read header: {e}"))?;
    if &header[0..8] != MAGIC {
        return Err("bad disk cache magic".into());
    }
    let width = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    let height = u32::from_le_bytes([header[12], header[13], header[14], header[15]]);
    let tag = u32::from_le_bytes([header[16], header[17], header[18], header[19]]);
    let checksum = u32::from_le_bytes([header[20], header[21], header[22], header[23]]);
    let payload_len = u64::from_le_bytes([
        header[24], header[25], header[26], header[27], header[28], header[29], header[30],
        header[31],
    ]);
    let (format, bpp) =
        format_from_tag(tag).ok_or_else(|| "unsupported disk cache format".to_owned())?;
    let expected_payload = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(bpp as u64);
    if payload_len != expected_payload
        || (HEADER_LEN as u64).saturating_add(payload_len) != meta.len()
    {
        return Err("disk cache payload size mismatch".into());
    }
    let len_usize =
        usize::try_from(payload_len).map_err(|_| "payload exceeds addressable RAM".to_owned())?;
    let mut bytes = vec![0u8; len_usize];
    file.read_exact(&mut bytes)
        .map_err(|e| format!("read payload: {e}"))?;
    let actual_checksum = fnv1a_32_header_and_payload(width, height, tag, &bytes);
    if actual_checksum != checksum {
        return Err("disk cache checksum mismatch".into());
    }
    Ok((
        DiskCacheEntry {
            width,
            height,
            format,
            bytes,
        },
        meta.len(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_cache_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ve-disk-cache-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn put_f16(c: &mut DiskCache, hash: ContentHash, side: u32, payload: &[u8]) -> bool {
        c.put(hash, side, side, wgpu::TextureFormat::Rgba16Float, payload)
            .unwrap()
    }

    #[test]
    fn persists_entries_across_restarts_and_evicts_lru_by_quota() {
        let dir = temp_cache_dir("lru");
        // Each 4x4 Rgba16Float entry is 32 + 4*4*8 = 160 bytes; quota 350 bytes fits 2 entries max.
        let (h1, h2, h3) = (
            ContentHash([1; 32]),
            ContentHash([2; 32]),
            ContentHash([3; 32]),
        );
        let (p1, p2, p3) = (vec![0x11; 128], vec![0x22; 128], vec![0x33; 128]);
        {
            let mut cache = DiskCache::open(DiskCacheConfig::with_dir(&dir, 350)).unwrap();
            assert!(put_f16(&mut cache, h1, 4, &p1));
            assert!(put_f16(&mut cache, h2, 4, &p2));
            assert_eq!(cache.get(h1).unwrap().bytes, p1);
            assert!(put_f16(&mut cache, h3, 4, &p3));
            assert!(
                cache.stats().bytes_used <= 350
                    && cache.stats().entries == 2
                    && cache.stats().evictions >= 1
            );
        }
        let mut reopened = DiskCache::open(DiskCacheConfig::with_dir(&dir, 350)).unwrap();
        assert_eq!(reopened.stats().entries, 2);
        assert_eq!(reopened.get(h1).unwrap().bytes, p1);
        assert_eq!(reopened.get(h3).unwrap().bytes, p3);
        assert!(reopened.get(h2).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_entry_is_rejected_and_oversized_put_is_skipped() {
        let dir = temp_cache_dir("corrupt");
        let h1 = ContentHash([9; 32]);
        let mut cache = DiskCache::open(DiskCacheConfig::with_dir(&dir, 128)).unwrap();
        assert!(put_f16(&mut cache, h1, 2, &[0x55; 32]));
        assert!(!put_f16(
            &mut cache,
            ContentHash([8; 32]),
            16,
            &[0x77; 16 * 16 * 8]
        ));

        let entry_path = cache.entry_path(h1);
        let mut raw = fs::read(&entry_path).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 0xff;
        fs::write(&entry_path, raw).unwrap();
        assert!(cache.get(h1).is_none() && !entry_path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn batched_puts_avoid_rewriting_index_every_insert_and_survive_reopen_and_stale_index() {
        let dir = temp_cache_dir("batched-index");
        let payload = vec![0x42u8; 32];
        let count = 20u8;
        let index_path;
        {
            let mut cache = DiskCache::open(DiskCacheConfig::with_dir(&dir, 64 * 1024)).unwrap();
            index_path = cache.index_path();
            let persists_after_open = cache.index_persists;
            for i in 0..count {
                assert!(put_f16(&mut cache, ContentHash([i; 32]), 2, &payload));
            }
            assert_eq!(cache.index_persists, persists_after_open);
        }
        let mut reopened = DiskCache::open(DiskCacheConfig::with_dir(&dir, 64 * 1024)).unwrap();
        assert_eq!(reopened.stats().entries, usize::from(count));
        for i in 0..count {
            assert_eq!(reopened.get(ContentHash([i; 32])).unwrap().bytes, payload);
        }
        drop(reopened);

        let _ = fs::remove_file(&index_path);
        let mut recovered = DiskCache::open(DiskCacheConfig::with_dir(&dir, 64 * 1024)).unwrap();
        assert_eq!(recovered.stats().entries, usize::from(count));
        assert_eq!(recovered.get(ContentHash([7; 32])).unwrap().bytes, payload);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn overwriting_existing_entry_replaces_atomically_without_leaving_temp_files() {
        let dir = temp_cache_dir("atomic-replace");
        let h = ContentHash([0xAB; 32]);
        let p2 = vec![0x99u8; 32];
        let mut cache = DiskCache::open(DiskCacheConfig::with_dir(&dir, 64 * 1024)).unwrap();
        assert!(put_f16(&mut cache, h, 2, &[0x11; 32]));
        assert!(put_f16(&mut cache, h, 2, &p2));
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
    fn open_preserves_fresh_tmp_files_and_cleans_stale_tmp_files() {
        let dir = temp_cache_dir("stale-tmp");
        let root = dir.join("v1");
        fs::create_dir_all(&root).unwrap();
        let now = SystemTime::now();
        let write_tmp = |name: &str, mtime: Option<SystemTime>| {
            let p = root.join(name);
            let mut f = File::create(&p).unwrap();
            f.write_all(b"in-flight").unwrap();
            f.flush().unwrap();
            if let Some(t) = mtime {
                f.set_modified(t).unwrap();
            }
            p
        };
        let fresh = write_tmp("active.rf.tmp.1.a.1", None);
        let future = write_tmp("future.rf.tmp.1.a.2", Some(now + Duration::from_secs(120)));
        let stale = write_tmp("crashed.rf.tmp.1.a.3", Some(now - Duration::from_secs(120)));

        let cache = DiskCache::open(DiskCacheConfig::with_dir(&dir, 64 * 1024)).unwrap();
        assert!(fresh.exists(), "fresh in-flight .tmp. must survive open");
        assert!(future.exists(), "future-mtime .tmp. must survive open");
        assert!(!stale.exists(), "stale .tmp. must be cleaned on open");

        let mtime = fs::metadata(&fresh).unwrap().modified().unwrap();
        cleanup_stale_tmp_files(
            cache.dir(),
            mtime + Duration::from_secs(59),
            STALE_TMP_GRACE_PERIOD,
        );
        assert!(fresh.exists(), "tmp below grace period must survive");
        cleanup_stale_tmp_files(
            cache.dir(),
            mtime + Duration::from_secs(60),
            STALE_TMP_GRACE_PERIOD,
        );
        assert!(!fresh.exists(), "tmp at grace boundary must be removed");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_shared_reuses_handle_serializes_writers_and_flushes_on_last_drop() {
        let dir = temp_cache_dir("shared-registry");
        let (h1, h2, h3) = (
            ContentHash([11; 32]),
            ContentHash([22; 32]),
            ContentHash([33; 32]),
        );
        let (p1, p2, p3) = (vec![0x11; 128], vec![0x22; 128], vec![0x33; 128]);
        let weak;
        {
            let a = DiskCache::open_shared(DiskCacheConfig::with_dir(&dir, 350)).unwrap();
            let b = DiskCache::open_shared(DiskCacheConfig::with_dir(dir.join("."), 350)).unwrap();
            assert!(Arc::ptr_eq(&a, &b), "same canonical dir must share one Arc");
            weak = Arc::downgrade(&a);

            std::thread::scope(|s| {
                for (handle, base) in [(Arc::clone(&a), 0xA0u8), (Arc::clone(&b), 0xB0u8)] {
                    s.spawn(move || {
                        for i in 0u8..8 {
                            assert!(put_f16(
                                &mut handle.lock().unwrap(),
                                ContentHash([base + i; 32]),
                                4,
                                &[i; 128]
                            ));
                        }
                    });
                }
            });
            assert!(a.lock().unwrap().stats().bytes_used <= 350);
            assert!(put_f16(&mut a.lock().unwrap(), h1, 4, &p1));
            assert!(put_f16(&mut b.lock().unwrap(), h2, 4, &p2));
            assert_eq!(a.lock().unwrap().get(h1).unwrap().bytes, p1);
            assert!(put_f16(&mut b.lock().unwrap(), h3, 4, &p3));
            let st = a.lock().unwrap().stats();
            assert!(st.bytes_used <= 350 && st.entries == 2);
        }
        assert!(weak.upgrade().is_none(), "last Arc drop must release cache");

        let reopened = DiskCache::open_shared(DiskCacheConfig::with_dir(&dir, 350)).unwrap();
        let mut g = reopened.lock().unwrap();
        assert_eq!(g.stats().entries, 2);
        assert_eq!(g.get(h1).unwrap().bytes, p1);
        assert_eq!(g.get(h3).unwrap().bytes, p3);
        assert!(g.get(h2).is_none());
        drop(g);
        let tighter = DiskCache::open_shared(DiskCacheConfig::with_dir(&dir, 200)).unwrap();
        assert!(Arc::ptr_eq(&reopened, &tighter));
        assert!(tighter.lock().unwrap().stats().bytes_used <= 200);
        drop(tighter);
        drop(reopened);
        let _ = fs::remove_dir_all(&dir);
    }
}
