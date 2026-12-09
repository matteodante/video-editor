use editor_core::render_plan::ContentHash;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"VECF0001";
const HEADER_LEN: usize = 32;
pub const DEFAULT_DISK_CACHE_QUOTA_BYTES: u64 = 2 * 1024 * 1024 * 1024;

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
    hits: u64,
    misses: u64,
    evictions: u64,
    index_dirty: bool,
    hits_since_persist: u32,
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
        let root = config.dir.join("v1");
        fs::create_dir_all(&root)
            .map_err(|e| format!("create disk cache dir {}: {e}", root.display()))?;

        // Remove interrupted atomic writes left behind by an earlier process crash.
        if let Ok(read_dir) = fs::read_dir(&root) {
            for entry in read_dir.flatten() {
                let path = entry.path();
                if path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.contains(".tmp."))
                {
                    let _ = fs::remove_file(&path);
                }
            }
        }

        let mut cache = Self {
            root,
            max_bytes: config.max_bytes,
            entries: HashMap::new(),
            bytes_used: 0,
            next_seq: 1,
            tmp_seq: 1,
            hits: 0,
            misses: 0,
            evictions: 0,
            index_dirty: false,
            hits_since_persist: 0,
        };
        cache.load_and_reconcile_index();
        cache.enforce_quota();
        cache.persist_index();
        Ok(cache)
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
                let _ = &mut self.tmp_seq;
                self.index_dirty = true;
                self.hits_since_persist = self.hits_since_persist.saturating_add(1);
                if self.hits_since_persist >= 32 {
                    self.persist_index();
                }
                Some(entry)
            }
            Err(_) => {
                self.remove_entry_record(hash, &path);
                self.misses = self.misses.saturating_add(1);
                self.persist_index();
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
        write_atomic_entry(&path, width, height, tag, bytes, self.tmp_seq)?;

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
        self.persist_index();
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

    fn load_and_reconcile_index(&mut self) {
        let idx_path = self.index_path();
        let mut max_seq = 0u64;
        if let Ok(text) = fs::read_to_string(&idx_path) {
            for line in text.lines() {
                let mut parts = line.split('\t');
                let Some(hex) = parts.next() else { continue };
                let Some(len_s) = parts.next() else { continue };
                let Some(seq_s) = parts.next() else { continue };
                let Some(hash) = ContentHash::from_hex(hex) else {
                    continue;
                };
                let (Ok(len), Ok(seq)) = (len_s.parse::<u64>(), seq_s.parse::<u64>()) else {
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
                }
            }
        }
        self.next_seq = max_seq.saturating_add(1);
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

    fn persist_index(&mut self) {
        self.tmp_seq = self.tmp_seq.saturating_add(1);
        let seq = self.tmp_seq;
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
        let _ = write_atomic_bytes(&self.index_path(), text.as_bytes(), seq);
        self.index_dirty = false;
        self.hits_since_persist = 0;
    }
}

impl Drop for DiskCache {
    fn drop(&mut self) {
        if self.index_dirty {
            self.persist_index();
        }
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

    let tmp = target.with_extension(format!("rf.tmp.{}.{seq}", std::process::id()));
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
    if fs::rename(&tmp, target).is_err() {
        let _ = fs::remove_file(target);
        if let Err(e) = fs::rename(&tmp, target) {
            let _ = fs::remove_file(&tmp);
            return Err(format!(
                "rename {} -> {}: {e}",
                tmp.display(),
                target.display()
            ));
        }
    }
    Ok(())
}

fn write_atomic_bytes(target: &Path, data: &[u8], seq: u64) -> Result<(), String> {
    let tmp = target.with_extension(format!("tmp.{}.{seq}", std::process::id()));
    fs::write(&tmp, data).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    if fs::rename(&tmp, target).is_err() {
        let _ = fs::remove_file(target);
        if let Err(e) = fs::rename(&tmp, target) {
            let _ = fs::remove_file(&tmp);
            return Err(format!(
                "rename {} -> {}: {e}",
                tmp.display(),
                target.display()
            ));
        }
    }
    Ok(())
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

    #[test]
    fn persists_entries_across_restarts_and_evicts_lru_by_quota() {
        let dir = temp_cache_dir("lru");
        // Each 4x4 Rgba16Float entry is 32 + 4*4*8 = 160 bytes; quota 350 bytes fits 2 entries max.
        let h1 = ContentHash([1u8; 32]);
        let h2 = ContentHash([2u8; 32]);
        let h3 = ContentHash([3u8; 32]);
        let p1 = vec![0x11u8; 4 * 4 * 8];
        let p2 = vec![0x22u8; 4 * 4 * 8];
        let p3 = vec![0x33u8; 4 * 4 * 8];

        {
            let mut cache = DiskCache::open(DiskCacheConfig::with_dir(&dir, 350)).unwrap();
            assert!(
                cache
                    .put(h1, 4, 4, wgpu::TextureFormat::Rgba16Float, &p1)
                    .unwrap()
            );
            assert!(
                cache
                    .put(h2, 4, 4, wgpu::TextureFormat::Rgba16Float, &p2)
                    .unwrap()
            );
            // Touch h1 so h2 becomes least recently used.
            assert_eq!(cache.get(h1).unwrap().bytes, p1);
            assert!(
                cache
                    .put(h3, 4, 4, wgpu::TextureFormat::Rgba16Float, &p3)
                    .unwrap()
            );
            assert!(cache.stats().bytes_used <= 350);
            assert_eq!(cache.stats().entries, 2);
            assert!(cache.stats().evictions >= 1);
        }

        // Reopen in fresh instance: h1 & h3 must survive, h2 must have been evicted.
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
        let h1 = ContentHash([9u8; 32]);
        let p1 = vec![0x55u8; 2 * 2 * 8];

        let mut cache = DiskCache::open(DiskCacheConfig::with_dir(&dir, 128)).unwrap();
        assert!(
            cache
                .put(h1, 2, 2, wgpu::TextureFormat::Rgba16Float, &p1)
                .unwrap()
        );
        let big = vec![0x77u8; 16 * 16 * 8];
        assert!(
            !cache
                .put(
                    ContentHash([8u8; 32]),
                    16,
                    16,
                    wgpu::TextureFormat::Rgba16Float,
                    &big
                )
                .unwrap()
        );

        let entry_path = cache.entry_path(h1);
        let mut raw = fs::read(&entry_path).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 0xff;
        fs::write(&entry_path, raw).unwrap();

        assert!(cache.get(h1).is_none());
        assert!(!entry_path.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
