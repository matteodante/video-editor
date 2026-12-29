use super::{DiskCacheEntry, format_from_tag};
use editor_core::render_plan::ContentHash;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(super) const MAGIC: &[u8; 8] = b"VECF0002";
pub(super) const HEADER_LEN: usize = 32;

pub(super) enum ReadEntryError {
    NotFound,
    /// Temporary filesystem/OS failure (e.g. `PermissionDenied`, Windows sharing/lock violation,
    /// `Interrupted`, `WouldBlock`, or transient I/O error): caller treats as a cache miss
    /// WITHOUT removing the index entry or unlinking the file.
    Transient,
    /// Permanently invalid on-disk entry (truncated header/body, bad magic/version, invalid
    /// format/length, or checksum mismatch): safe to evict from index and unlink.
    Corrupt,
}

fn classify_io_err(e: &std::io::Error) -> ReadEntryError {
    match e.kind() {
        ErrorKind::NotFound => ReadEntryError::NotFound,
        ErrorKind::UnexpectedEof => ReadEntryError::Corrupt,
        ErrorKind::PermissionDenied
        | ErrorKind::WouldBlock
        | ErrorKind::Interrupted
        | ErrorKind::ResourceBusy
        | ErrorKind::TimedOut => ReadEntryError::Transient,
        _ => {
            #[cfg(windows)]
            if matches!(e.raw_os_error(), Some(5 | 32 | 33)) {
                return ReadEntryError::Transient;
            }
            ReadEntryError::Transient
        }
    }
}

pub(super) fn encode_index_records(records: &mut [(ContentHash, u64, u64)]) -> Vec<u8> {
    records.sort_by_key(|(_, _, last_seq)| *last_seq);
    let mut text = String::with_capacity(records.len() * 88);
    for (hash, byte_len, last_seq) in records.iter() {
        text.push_str(&hash.to_hex());
        text.push('\t');
        text.push_str(&byte_len.to_string());
        text.push('\t');
        text.push_str(&last_seq.to_string());
        text.push('\n');
    }
    text.into_bytes()
}

pub(super) struct ReconciledEntries {
    pub entries: Vec<(ContentHash, u64, u64)>,
    pub max_seq: u64,
    pub index_changed: bool,
}

pub(super) fn scan_and_reconcile_dir(root: &Path, index_path: &Path) -> ReconciledEntries {
    let mut entries = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut max_seq = 0u64;
    let mut index_changed = false;
    if let Ok(text) = fs::read_to_string(index_path) {
        for line in text.lines() {
            let Some((hash, len, seq)) = parse_index_line(line) else {
                index_changed = true;
                continue;
            };
            let p = root.join(format!("{}.rf", hash.to_hex()));
            if let Ok(meta) = fs::metadata(&p)
                && meta.is_file()
                && meta.len() == len
                && len >= HEADER_LEN as u64
                && seen.insert(hash)
            {
                entries.push((hash, len, seq));
                max_seq = max_seq.max(seq);
            } else {
                index_changed = true;
            }
        }
    }
    if let Ok(read_dir) = fs::read_dir(root) {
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
            if !seen.insert(hash) {
                continue;
            }
            if let Ok(meta) = entry.metadata()
                && meta.is_file()
                && meta.len() >= HEADER_LEN as u64
            {
                max_seq = max_seq.saturating_add(1);
                entries.push((hash, meta.len(), max_seq));
                index_changed = true;
            }
        }
    }
    ReconciledEntries {
        entries,
        max_seq,
        index_changed,
    }
}

pub(super) fn parse_index_line(line: &str) -> Option<(ContentHash, u64, u64)> {
    let mut parts = line.split('\t');
    let hex = parts.next()?;
    let len_s = parts.next()?;
    let seq_s = parts.next()?;
    let hash = ContentHash::from_hex(hex)?;
    let len = len_s.parse::<u64>().ok()?;
    let seq = seq_s.parse::<u64>().ok()?;
    Some((hash, len, seq))
}

pub(super) fn cleanup_stale_tmp_files(root: &Path, now: SystemTime, stale_after: Duration) {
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

pub(super) fn make_instance_salt(root: &Path) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    root.hash(&mut h);
    std::thread::current().id().hash(&mut h);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    nanos.hash(&mut h);
    h.finish()
}

/// 8-lane wide u64 checksum over the entry header fields and raw pixel payload.
/// Auto-vectorizes across 64-byte stripes (NEON / AVX2 / superscalar u64) with zero `unsafe`
/// and saturates memory bandwidth instead of serial byte-by-byte FNV-1a.
pub(super) fn checksum_32(width: u32, height: u32, tag: u32, payload: &[u8]) -> u32 {
    const P1: u64 = 0x9E37_79B1_85EB_CA87;
    const P2: u64 = 0xC2B2_AE3D_27D4_EB4F;
    const P3: u64 = 0x1656_67B1_9E37_79F9;
    const P4: u64 = 0x85EB_CA77_C2B2_AE63;
    const P5: u64 = 0x27D4_EB2F_1656_67C5;

    let mut acc = [
        P1 ^ u64::from(width),
        P2 ^ u64::from(height),
        P3 ^ u64::from(tag),
        P4 ^ (payload.len() as u64),
        P1.wrapping_add(P2),
        P2.wrapping_add(P3),
        P3.wrapping_add(P4),
        P4.wrapping_add(P5),
    ];

    let (stripes, rest) = payload.as_chunks::<64>();
    for stripe in stripes {
        let mut i = 0usize;
        while i < 8 {
            let off = i * 8;
            let v = u64::from_le_bytes([
                stripe[off],
                stripe[off + 1],
                stripe[off + 2],
                stripe[off + 3],
                stripe[off + 4],
                stripe[off + 5],
                stripe[off + 6],
                stripe[off + 7],
            ]);
            acc[i] = acc[i]
                .wrapping_add(v.wrapping_mul(P2))
                .rotate_left(31)
                .wrapping_mul(P1);
            i += 1;
        }
    }

    let (words, tail) = rest.as_chunks::<8>();
    let mut lane = 0usize;
    for w in words {
        let v = u64::from_le_bytes(*w);
        acc[lane] = acc[lane]
            .wrapping_add(v.wrapping_mul(P2))
            .rotate_left(31)
            .wrapping_mul(P1);
        lane = (lane + 1) & 7;
    }
    if !tail.is_empty() {
        let mut buf = [0u8; 8];
        buf[..tail.len()].copy_from_slice(tail);
        let v = u64::from_le_bytes(buf) ^ ((tail.len() as u64) << 56);
        acc[lane] = acc[lane]
            .wrapping_add(v.wrapping_mul(P3))
            .rotate_left(27)
            .wrapping_mul(P1);
    }

    let mut h = (payload.len() as u64).wrapping_mul(P5);
    for (idx, &a) in acc.iter().enumerate() {
        let mixed = a.rotate_left((idx as u32) * 7 + 1);
        h = (h ^ mixed).wrapping_mul(P1).wrapping_add(P4);
    }
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^= h >> 33;
    ((h ^ (h >> 32)) as u32) ^ 0x5A3C_96F1
}

#[allow(clippy::too_many_arguments)]
pub(super) fn write_atomic_entry_with_checksum(
    target: &Path,
    width: u32,
    height: u32,
    tag: u32,
    checksum: u32,
    payload: &[u8],
    salt: u64,
    seq: u64,
) -> Result<(), String> {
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

pub(super) fn write_atomic_bytes(
    target: &Path,
    data: &[u8],
    salt: u64,
    seq: u64,
) -> Result<(), String> {
    let tmp = target.with_extension(format!("tmp.{}.{salt:x}.{seq}", std::process::id()));
    fs::write(&tmp, data).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    atomic_replace_file(&tmp, target)
}

/// Replaces `target` with `tmp` atomically, retrying transient Windows sharing violations before
/// ever falling back to remove-then-rename on `AlreadyExists`.
pub(super) fn atomic_replace_file(tmp: &Path, target: &Path) -> Result<(), String> {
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

pub(super) fn read_and_verify_entry(path: &Path) -> Result<(DiskCacheEntry, u64), ReadEntryError> {
    let mut file = File::open(path).map_err(|e| classify_io_err(&e))?;
    let meta = file.metadata().map_err(|e| classify_io_err(&e))?;
    if meta.len() < HEADER_LEN as u64 {
        return Err(ReadEntryError::Corrupt);
    }
    let mut header = [0u8; HEADER_LEN];
    file.read_exact(&mut header)
        .map_err(|e| classify_io_err(&e))?;
    if &header[0..8] != MAGIC {
        return Err(ReadEntryError::Corrupt);
    }
    let width = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    let height = u32::from_le_bytes([header[12], header[13], header[14], header[15]]);
    let tag = u32::from_le_bytes([header[16], header[17], header[18], header[19]]);
    let checksum = u32::from_le_bytes([header[20], header[21], header[22], header[23]]);
    let payload_len = u64::from_le_bytes([
        header[24], header[25], header[26], header[27], header[28], header[29], header[30],
        header[31],
    ]);
    let (format, bpp) = format_from_tag(tag).ok_or(ReadEntryError::Corrupt)?;
    let expected_payload = u64::from(width)
        .saturating_mul(u64::from(height))
        .saturating_mul(bpp as u64);
    if payload_len != expected_payload
        || (HEADER_LEN as u64).saturating_add(payload_len) != meta.len()
    {
        return Err(ReadEntryError::Corrupt);
    }
    let len_usize = usize::try_from(payload_len).map_err(|_| ReadEntryError::Corrupt)?;
    // `read_to_end` on a `with_capacity` Vec reads into spare capacity without pre-zeroing 66-133 MB.
    let mut bytes = Vec::with_capacity(len_usize.saturating_add(1));
    (&mut file)
        .take(payload_len.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| classify_io_err(&e))?;
    if bytes.len() != len_usize {
        return Err(ReadEntryError::Corrupt);
    }
    let actual_checksum = checksum_32(width, height, tag, &bytes);
    if actual_checksum != checksum {
        return Err(ReadEntryError::Corrupt);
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
    use crate::disk_cache::{DiskCache, DiskCacheConfig};
    use std::path::PathBuf;

    fn temp_cache_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ve-disk-cache-io-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn put_f16(c: &DiskCache, hash: ContentHash, side: u32, payload: &[u8]) -> bool {
        c.put(hash, side, side, wgpu::TextureFormat::Rgba16Float, payload)
            .unwrap()
    }

    #[test]
    fn corrupt_and_legacy_v1_entries_are_rejected_and_oversized_put_is_skipped() {
        let dir = temp_cache_dir("corrupt");
        let h1 = ContentHash([9; 32]);
        let cache = DiskCache::open(DiskCacheConfig::with_dir(&dir, 128)).unwrap();
        assert!(put_f16(&cache, h1, 2, &[0x55; 32]));
        assert!(!put_f16(
            &cache,
            ContentHash([8; 32]),
            16,
            &[0x77; 16 * 16 * 8]
        ));

        let entry_path = cache.dir().join(format!("{}.rf", h1.to_hex()));
        let mut raw = fs::read(&entry_path).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 0xff;
        fs::write(&entry_path, raw).unwrap();
        assert!(cache.get(h1).is_none() && !entry_path.exists());

        // Legacy VECF0001 entries from FNV-1a format must be cleanly rejected and removed.
        let h_old = ContentHash([0x77; 32]);
        assert!(put_f16(&cache, h_old, 2, &[0x33; 32]));
        let old_path = cache.dir().join(format!("{}.rf", h_old.to_hex()));
        let mut legacy = fs::read(&old_path).unwrap();
        legacy[..8].copy_from_slice(b"VECF0001");
        fs::write(&old_path, legacy).unwrap();
        assert!(cache.get(h_old).is_none() && !old_path.exists());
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
        let stale = write_tmp(
            "abandoned.rf.tmp.1.b.2",
            now.checked_sub(Duration::from_secs(120)),
        );
        let _cache = DiskCache::open(DiskCacheConfig::with_dir(&dir, 64 * 1024)).unwrap();
        assert!(fresh.exists(), "fresh temp file must not be removed");
        assert!(!stale.exists(), "stale temp file must be cleaned up");
        let _ = fs::remove_dir_all(&dir);
    }
}
