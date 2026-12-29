use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use editor_core::journal::{decode_journal_bytes, decode_journal_prefix_bytes};

pub(crate) const DEFAULT_JOURNAL_SYNC_INTERVAL: Duration = Duration::from_millis(150);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalRecoveryNotice {
    pub partial_recovery: bool,
    pub reason: Option<String>,
    pub quarantined_path: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppendFailure {
    RolledBack(String),
    Sealed(String),
}

pub(crate) trait JournalAppendTarget: Send {
    fn seek_end(&mut self) -> std::io::Result<u64>;
    fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()>;
    fn sync_data(&mut self) -> std::io::Result<()>;
    fn truncate_and_seek(&mut self, len: u64) -> std::io::Result<()>;
}

pub(crate) struct FileJournalTarget(File);

impl FileJournalTarget {
    pub(crate) fn open(path: &Path) -> std::io::Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)?;
        Ok(Self(file))
    }
}

enum OpenJournalTarget {
    File(FileJournalTarget),
    #[cfg(test)]
    Custom(Box<dyn JournalAppendTarget>),
}

impl OpenJournalTarget {
    fn as_target_mut(&mut self) -> &mut dyn JournalAppendTarget {
        match self {
            Self::File(file) => file,
            #[cfg(test)]
            Self::Custom(target) => target.as_mut(),
        }
    }

    fn append_record(
        &mut self,
        path: &Path,
        bytes: &[u8],
        sync_now: bool,
    ) -> Result<(), AppendFailure> {
        append_record_to_target_mode(path, self.as_target_mut(), bytes, sync_now)
    }

    fn sync_pending(&mut self, path: &Path) -> Result<(), AppendFailure> {
        self.as_target_mut().sync_data().map_err(|e| {
            AppendFailure::Sealed(format!(
                "sync buffered journal {}: {e}; journal sealed",
                path.display()
            ))
        })
    }
}

impl JournalAppendTarget for FileJournalTarget {
    fn seek_end(&mut self) -> std::io::Result<u64> {
        self.0.seek(SeekFrom::End(0))
    }

    fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.0.write_all(bytes)
    }

    fn sync_data(&mut self) -> std::io::Result<()> {
        self.0.sync_data()
    }

    fn truncate_and_seek(&mut self, len: u64) -> std::io::Result<()> {
        self.0.set_len(len)?;
        self.0.seek(SeekFrom::Start(len))?;
        Ok(())
    }
}

/// Persistent journal file writer that keeps one OS handle open across edits and coalesces
/// `sync_data()` calls on a bounded interval while preserving immediate page-cache visibility
/// and atomic rollback/seal guarantees.
pub(crate) struct JournalWriter {
    file: Option<OpenJournalTarget>,
    unsynced: bool,
    last_sync: Instant,
    sync_interval: Duration,
}

impl JournalWriter {
    pub(crate) fn new() -> Self {
        Self {
            file: None,
            unsynced: false,
            last_sync: Instant::now(),
            sync_interval: DEFAULT_JOURNAL_SYNC_INTERVAL,
        }
    }

    pub(crate) fn set_sync_interval(&mut self, interval: Duration) {
        self.sync_interval = interval;
    }

    pub(crate) fn close_handle(&mut self) {
        self.file = None;
        self.unsynced = false;
    }

    #[cfg(test)]
    pub(crate) fn has_open_handle(&self) -> bool {
        self.file.is_some()
    }

    #[cfg(test)]
    pub(crate) fn set_test_target(&mut self, target: Box<dyn JournalAppendTarget>) {
        self.file = Some(OpenJournalTarget::Custom(target));
    }

    #[cfg(test)]
    pub(crate) fn expire_sync_interval_for_test(&mut self) {
        self.last_sync = Instant::now()
            .checked_sub(self.sync_interval + Duration::from_secs(1))
            .unwrap_or_else(Instant::now);
    }

    #[cfg(test)]
    pub(crate) fn is_unsynced(&self) -> bool {
        self.unsynced
    }

    pub(crate) fn append(&mut self, path: &Path, bytes: &[u8]) -> Result<(), AppendFailure> {
        if self.file.is_none() {
            let opened = FileJournalTarget::open(path).map_err(|e| {
                AppendFailure::RolledBack(format!("open journal {}: {e}", path.display()))
            })?;
            self.file = Some(OpenJournalTarget::File(opened));
        }
        let sync_now =
            self.sync_interval.is_zero() || self.last_sync.elapsed() >= self.sync_interval;
        let Some(target) = self.file.as_mut() else {
            return Err(AppendFailure::RolledBack(format!(
                "open journal {}: missing handle",
                path.display()
            )));
        };
        match target.append_record(path, bytes, sync_now) {
            Ok(()) => {
                if sync_now {
                    self.unsynced = false;
                    self.last_sync = Instant::now();
                } else {
                    self.unsynced = true;
                }
                Ok(())
            }
            Err(AppendFailure::RolledBack(reason)) => {
                // Keep `self.unsynced` intact on rolled-back failures (e.g. `seek_end()` error
                // before `sync_data()` ever ran) so prior coalesced writes are still flushed.
                Err(AppendFailure::RolledBack(reason))
            }
            Err(AppendFailure::Sealed(reason)) => {
                self.file = None;
                self.unsynced = false;
                Err(AppendFailure::Sealed(reason))
            }
        }
    }

    pub(crate) fn flush(&mut self, path: &Path) -> Result<(), AppendFailure> {
        if !self.unsynced {
            return Ok(());
        }
        if let Some(target) = self.file.as_mut() {
            match target.sync_pending(path) {
                Ok(()) => {
                    self.unsynced = false;
                    self.last_sync = Instant::now();
                    Ok(())
                }
                Err(err) => {
                    self.file = None;
                    self.unsynced = false;
                    Err(err)
                }
            }
        } else {
            self.unsynced = false;
            Ok(())
        }
    }
}

fn append_record_to_target_mode(
    path: &Path,
    target: &mut dyn JournalAppendTarget,
    bytes: &[u8],
    sync_now: bool,
) -> Result<(), AppendFailure> {
    let prev_len = target
        .seek_end()
        .map_err(|e| AppendFailure::RolledBack(format!("seek journal {}: {e}", path.display())))?;
    let write_err = match target.write_all(bytes) {
        Ok(()) if !sync_now => return Ok(()),
        Ok(()) => match target.sync_data() {
            Ok(()) => return Ok(()),
            Err(e) => format!("sync journal {}: {e}", path.display()),
        },
        Err(e) => format!("append journal {}: {e}", path.display()),
    };
    let rollback_res = target
        .truncate_and_seek(prev_len)
        .and_then(|()| target.sync_data());
    match rollback_res {
        Ok(()) => Err(AppendFailure::RolledBack(write_err)),
        Err(trunc_err) => Err(AppendFailure::Sealed(format!(
            "{write_err}; rollback truncate to {prev_len} bytes failed ({trunc_err}); journal sealed"
        ))),
    }
}

#[cfg(test)]
pub(crate) fn append_record_to_target(
    path: &Path,
    target: &mut dyn JournalAppendTarget,
    bytes: &[u8],
) -> Result<(), AppendFailure> {
    append_record_to_target_mode(path, target, bytes, true)
}

pub(crate) fn parse_initial_revision(project_json: &str) -> u64 {
    editor_core::project::io::document_revision(project_json)
        .filter(|r| *r >= 1)
        .unwrap_or(1)
}

pub(crate) fn check_expected_revision(
    existing: Option<&str>,
    expected_base_revision: Option<u64>,
) -> Result<(), String> {
    if let Some(expected) = expected_base_revision
        && let Some(actual) = existing.and_then(editor_core::project::io::document_revision)
        && actual != expected
    {
        return Err(format!(
            "revision conflict: expected {expected}, found {actual} ({{\"code\":\"revisionConflict\",\"expected\":{expected},\"actual\":{actual}}})"
        ));
    }
    Ok(())
}

pub fn write_project_json_checked(
    destination: impl AsRef<Path>,
    project_json: &str,
    expected_base_revision: Option<u64>,
) -> Result<u64, String> {
    let dest = destination.as_ref();
    let _lock = acquire_project_lock(dest)?;
    let existing = std::fs::read_to_string(dest).ok();
    check_expected_revision(existing.as_deref(), expected_base_revision)?;
    atomic_write(dest, project_json.as_bytes())?;
    Ok(parse_initial_revision(project_json))
}

pub fn acquire_project_lock(path: &Path) -> Result<File, String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create lock dir {}: {e}", parent.display()))?;
    }
    let mut lock_os = path.as_os_str().to_os_string();
    lock_os.push(".lock");
    let lock_path = PathBuf::from(lock_os);
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|e| format!("open project lock {}: {e}", lock_path.display()))?;
    file.lock()
        .map_err(|e| format!("lock project {}: {e}", lock_path.display()))?;
    Ok(file)
}

fn conflict_journal_stem_ext(path: &Path) -> (String, String) {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("session.journal")
        .to_owned();
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(|s| format!(".{s}"))
        .unwrap_or_default();
    (stem, ext)
}

pub fn quarantine_journal_bytes(path: &Path, bytes: &[u8]) -> Result<PathBuf, String> {
    let (stem, _) = conflict_journal_stem_ext(path);
    let ts_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    for _ in 0..10_000 {
        let seq = crate::proxy::next_tmp_seq();
        let candidate = path.with_file_name(format!("{stem}.quarantined-{ts_ms}-{seq}.jsonl"));
        if !candidate.exists() {
            atomic_write(&candidate, bytes)?;
            return Ok(candidate);
        }
    }
    Err(format!(
        "unable to allocate unique quarantine filename beside {}",
        path.display()
    ))
}

fn write_divergent_backup(path: &Path, bytes: &[u8], base_rev: u64) -> Result<PathBuf, String> {
    let (stem, ext) = conflict_journal_stem_ext(path);
    let mut backup_path = path.with_file_name(format!("{stem}.conflict-r{base_rev}{ext}"));
    if backup_path.exists() {
        if std::fs::read(&backup_path).ok().as_deref() == Some(bytes) {
            return Ok(backup_path);
        }
        let mut suffix = 2u32;
        loop {
            let candidate =
                path.with_file_name(format!("{stem}.conflict-r{base_rev}-{suffix}{ext}"));
            if !candidate.exists() {
                backup_path = candidate;
                break;
            }
            if std::fs::read(&candidate).ok().as_deref() == Some(bytes) {
                return Ok(candidate);
            }
            suffix = suffix.saturating_add(1);
            if suffix > 9999 {
                return Err(format!(
                    "too many conflict journal backups beside {}",
                    path.display()
                ));
            }
        }
    }
    atomic_write(&backup_path, bytes)?;
    Ok(backup_path)
}

pub(crate) fn preserve_journal_before_reinit(
    path: &Path,
    new_revision: u64,
) -> Result<Option<JournalRecoveryNotice>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("read existing journal {}: {e}", path.display())),
    };
    if bytes.is_empty() {
        return Ok(None);
    }
    match decode_journal_bytes(&bytes) {
        Ok(decoded) => {
            let has_unsaved = !decoded.records.is_empty() || decoded.ignored_truncated_tail;
            if !has_unsaved {
                return Ok(None);
            }
            if decoded.header.base_revision > 0 && new_revision > decoded.header.base_revision {
                let _ = write_divergent_backup(path, &bytes, decoded.header.base_revision)?;
                return Ok(None);
            }
            let quarantined = quarantine_journal_bytes(path, &bytes)?;
            Ok(Some(JournalRecoveryNotice {
                partial_recovery: false,
                reason: Some(format!(
                    "quarantined unrecovered journal (base revision {}) before reinitializing at revision {new_revision}",
                    decoded.header.base_revision
                )),
                quarantined_path: Some(quarantined),
            }))
        }
        Err(decode_err) => {
            if let Ok(prefix) = decode_journal_prefix_bytes(&bytes)
                && !prefix.decoded.records.is_empty()
                && prefix.decoded.header.base_revision > 0
                && new_revision > prefix.decoded.header.base_revision
            {
                let backup =
                    write_divergent_backup(path, &bytes, prefix.decoded.header.base_revision)?;
                return Ok(Some(JournalRecoveryNotice {
                    partial_recovery: false,
                    reason: Some(format!(
                        "preserved partially corrupt divergent journal (base revision {}) before reinitializing at revision {new_revision}: {decode_err}",
                        prefix.decoded.header.base_revision
                    )),
                    quarantined_path: Some(backup),
                }));
            }
            let quarantined = quarantine_journal_bytes(path, &bytes)?;
            Ok(Some(JournalRecoveryNotice {
                partial_recovery: false,
                reason: Some(format!(
                    "quarantined corrupt journal before reinitializing: {decode_err}"
                )),
                quarantined_path: Some(quarantined),
            }))
        }
    }
}

pub fn find_divergent_journal_backup(path: &Path) -> Option<(PathBuf, u64, usize)> {
    let parent = path.parent()?;
    let (stem, ext) = conflict_journal_stem_ext(path);
    let prefix = format!("{stem}.conflict-r");
    let entries = std::fs::read_dir(parent).ok()?;
    let mut best: Option<(SystemTime, String, PathBuf, u64, usize)> = None;
    for entry in entries.flatten() {
        let candidate = entry.path();
        let Some(name) = candidate.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(rest) = name.strip_prefix(&prefix) else {
            continue;
        };
        let Some(mid) = rest.strip_suffix(&ext) else {
            continue;
        };
        if !mid.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&candidate) else {
            continue;
        };
        let (base_revision, entry_count) = match decode_journal_bytes(&bytes) {
            Ok(decoded) => {
                if decoded.records.is_empty() && !decoded.ignored_truncated_tail {
                    continue;
                }
                (decoded.header.base_revision, decoded.records.len())
            }
            Err(_) => {
                let Ok(prefix) = decode_journal_prefix_bytes(&bytes) else {
                    continue;
                };
                if prefix.decoded.records.is_empty() {
                    continue;
                }
                (
                    prefix.decoded.header.base_revision,
                    prefix.decoded.records.len(),
                )
            }
        };
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(UNIX_EPOCH);
        let name_owned = name.to_owned();
        let is_newer = match &best {
            None => true,
            Some((best_time, best_name, _, _, _)) => {
                (modified, &name_owned) > (*best_time, best_name)
            }
        };
        if is_newer {
            best = Some((modified, name_owned, candidate, base_revision, entry_count));
        }
    }
    best.map(|(_, _, p, rev, count)| (p, rev, count))
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    }
    let seq = crate::proxy::next_tmp_seq();
    let tmp_name = format!(
        "{}.tmp.{}.{seq}",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("project"),
        std::process::id(),
    );
    let tmp_path = path.with_file_name(tmp_name);
    let write_res = (|| -> Result<(), String> {
        let mut file = File::create(&tmp_path)
            .map_err(|e| format!("create temp file {}: {e}", tmp_path.display()))?;
        file.write_all(bytes)
            .map_err(|e| format!("write temp file {}: {e}", tmp_path.display()))?;
        file.sync_all()
            .map_err(|e| format!("sync temp file {}: {e}", tmp_path.display()))?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    let max_attempts: usize = if cfg!(windows) { 6 } else { 1 };
    for attempt in 0..max_attempts {
        match std::fs::rename(&tmp_path, path) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let transient = cfg!(windows)
                    && (err.kind() == std::io::ErrorKind::PermissionDenied
                        || matches!(err.raw_os_error(), Some(5 | 32 | 33)));
                if transient && attempt + 1 < max_attempts {
                    std::thread::sleep(std::time::Duration::from_millis(15 * (attempt as u64 + 1)));
                    continue;
                }
                let _ = std::fs::remove_file(&tmp_path);
                return Err(format!(
                    "rename {} -> {}: {err}",
                    tmp_path.display(),
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "api_journal_tests.rs"]
mod tests;
