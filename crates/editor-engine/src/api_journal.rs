use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use editor_core::journal::{decode_journal_bytes, decode_journal_prefix_bytes};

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

pub(crate) trait JournalAppendTarget {
    fn seek_end(&mut self) -> std::io::Result<u64>;
    fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()>;
    fn sync_data(&mut self) -> std::io::Result<()>;
    fn truncate_and_seek(&mut self, len: u64) -> std::io::Result<()>;
}

struct FileJournalTarget(File);

impl FileJournalTarget {
    fn open(path: &Path) -> std::io::Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)?;
        Ok(Self(file))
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

pub(crate) fn append_record_to_target(
    path: &Path,
    target: &mut dyn JournalAppendTarget,
    bytes: &[u8],
) -> Result<(), AppendFailure> {
    let prev_len = target
        .seek_end()
        .map_err(|e| AppendFailure::RolledBack(format!("seek journal {}: {e}", path.display())))?;
    let write_err = match target.write_all(bytes) {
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

pub(crate) fn append_synced_with_rollback(path: &Path, bytes: &[u8]) -> Result<(), AppendFailure> {
    let mut target = FileJournalTarget::open(path)
        .map_err(|e| AppendFailure::RolledBack(format!("open journal {}: {e}", path.display())))?;
    append_record_to_target(path, &mut target, bytes)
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
mod tests {
    use super::*;
    use crate::api::EngineApi;
    use editor_core::commands::Command;
    use editor_core::project::TimelineMarker;
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FaultyFileTarget {
        file: File,
        partial_write_bytes: Option<usize>,
        fail_sync_on_call: Option<usize>,
        sync_calls: usize,
        fail_truncate: bool,
    }

    impl JournalAppendTarget for FaultyFileTarget {
        fn seek_end(&mut self) -> std::io::Result<u64> {
            self.file.seek(SeekFrom::End(0))
        }

        fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()> {
            if let Some(partial) = self.partial_write_bytes {
                let prefix = partial.min(bytes.len());
                self.file.write_all(&bytes[..prefix])?;
                return Err(std::io::Error::new(
                    std::io::ErrorKind::StorageFull,
                    "simulated ENOSPC mid-record",
                ));
            }
            self.file.write_all(bytes)
        }

        fn sync_data(&mut self) -> std::io::Result<()> {
            self.sync_calls += 1;
            if self.fail_sync_on_call == Some(self.sync_calls) {
                return Err(std::io::Error::other("simulated sync_data EIO"));
            }
            self.file.sync_data()
        }

        fn truncate_and_seek(&mut self, len: u64) -> std::io::Result<()> {
            if self.fail_truncate {
                return Err(std::io::Error::other("simulated truncate failure"));
            }
            self.file.set_len(len)?;
            self.file.seek(SeekFrom::Start(len))?;
            Ok(())
        }
    }

    fn open_rw(path: &Path) -> std::io::Result<File> {
        OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)
    }

    fn set_width_cmd(width: u32) -> Command {
        Command::SetProjectMetadata {
            width: Some(width),
            height: None,
            fps: None,
            background: None,
            master_bus_db: None,
            working_format: None,
            color_management: None,
        }
    }

    fn set_guide_cmd(item_id: &str, is_guide: bool) -> Command {
        Command::SetGuide {
            composition_id: None,
            item_id: item_id.into(),
            is_guide,
        }
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "editor-engine-{label}-{}-{}",
            std::process::id(),
            crate::proxy::next_tmp_seq(),
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn base_project_json() -> String {
        r##"{"schemaVersion":"2.1","revision":1,"id":"proj-j","name":"Journal Safety","metadata":{"width":1280,"height":720,"fps":30},"timeline":{"inPoint":5,"outPoint":50,"autoMark":"out","markers":[{"id":"m0","frame":10,"label":"Start","color":"#112233"}],"separatedVectorProperties":{"s0":["position"]},"tracks":[{"id":"t0","name":"V1","kind":"video","height":72,"visible":true,"order":0,"items":[]}],"items":[{"id":"s0","trackId":"t0","from":0,"durationInFrames":60,"type":"shape","shapeType":"rectangle","fillColor":"#ffffff","label":"Shape 0"}],"transitions":[],"keyframes":[],"compositions":[]}}"##
            .to_owned()
    }

    #[test]
    fn partial_write_truncates_back_and_allows_subsequent_clean_appends_and_replay() {
        let dir = temp_dir("partial-write");
        let jpath = dir.join("session.journal.ndjson");
        let mut api = EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new())
            .expect("open");

        api.apply(set_width_cmd(1920), Some(1))
            .expect("first edit succeeds");
        let valid_bytes_before_fault = std::fs::read(&jpath).expect("read journal");

        let fault_calls = Arc::new(AtomicUsize::new(0));
        let fault_calls_clone = fault_calls.clone();
        api.set_test_journal_target_factory(Some(Arc::new(move |p: &Path| {
            let file = open_rw(p)?;
            if fault_calls_clone.fetch_add(1, Ordering::SeqCst) == 0 {
                Ok(Box::new(FaultyFileTarget {
                    file,
                    partial_write_bytes: Some(24),
                    fail_sync_on_call: None,
                    sync_calls: 0,
                    fail_truncate: false,
                }))
            } else {
                Ok(Box::new(FileJournalTarget(file)))
            }
        })));

        let err = api
            .apply(set_width_cmd(2560), Some(2))
            .expect_err("partial write must fail");
        assert!(err.to_string().contains("simulated ENOSPC"));
        assert_eq!(api.revision(), 2);
        assert_eq!(api.project().width, 1920);
        assert!(!api.is_journal_sealed());
        assert_eq!(
            std::fs::read(&jpath).expect("journal truncated back"),
            valid_bytes_before_fault
        );

        api.apply(set_guide_cmd("s0", true), Some(2))
            .expect("subsequent append after clean rollback must succeed");
        drop(api);

        let recovered = EngineApi::recover_from_journal(&jpath, HashMap::new()).expect("recover");
        assert_eq!(recovered.project().width, 1920);
        assert!(recovered.project().timeline.layers()[0].is_guide);
        assert!(recovered.last_journal_notice().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_data_failure_truncates_appended_record_and_preserves_earlier_entries() {
        let dir = temp_dir("sync-fail");
        let jpath = dir.join("session.journal.ndjson");
        let mut api = EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new())
            .expect("open");
        api.apply(set_width_cmd(1920), Some(1)).expect("first edit");
        let before_bytes = std::fs::read(&jpath).expect("read before");

        let sync_fail_once = Arc::new(AtomicUsize::new(0));
        let sync_fail_clone = sync_fail_once.clone();
        api.set_test_journal_target_factory(Some(Arc::new(move |p: &Path| {
            let file = open_rw(p)?;
            if sync_fail_clone.fetch_add(1, Ordering::SeqCst) == 0 {
                Ok(Box::new(FaultyFileTarget {
                    file,
                    partial_write_bytes: None,
                    fail_sync_on_call: Some(1),
                    sync_calls: 0,
                    fail_truncate: false,
                }))
            } else {
                Ok(Box::new(FileJournalTarget(file)))
            }
        })));

        let err = api
            .apply(set_guide_cmd("s0", true), Some(2))
            .expect_err("sync failure must roll back");
        assert!(err.to_string().contains("simulated sync_data EIO"));
        assert!(!api.is_journal_sealed());
        assert_eq!(api.revision(), 2);
        assert_eq!(std::fs::read(&jpath).expect("truncated"), before_bytes);

        api.apply(set_guide_cmd("s0", true), Some(2))
            .expect("subsequent edit succeeds cleanly");
        drop(api);

        let recovered = EngineApi::recover_from_journal(&jpath, HashMap::new()).expect("recover");
        assert_eq!(recovered.project().width, 1920);
        assert!(recovered.project().timeline.layers()[0].is_guide);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_truncate_seals_journal_and_blocks_all_subsequent_appends() {
        let dir = temp_dir("sealed-journal");
        let jpath = dir.join("session.journal.ndjson");
        let mut api = EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new())
            .expect("open");

        api.apply(set_width_cmd(1920), Some(1))
            .expect("first edit succeeds");

        api.set_test_journal_target_factory(Some(Arc::new(move |p: &Path| {
            Ok(Box::new(FaultyFileTarget {
                file: open_rw(p)?,
                partial_write_bytes: Some(18),
                fail_sync_on_call: None,
                sync_calls: 0,
                fail_truncate: true,
            }))
        })));

        let err = api
            .apply(set_width_cmd(3840), Some(2))
            .expect_err("failed write + failed truncate must seal journal");
        assert!(err.to_string().contains("journal sealed"));
        assert!(api.is_journal_sealed());
        assert_eq!(api.revision(), 2);
        assert_eq!(api.project().width, 1920);

        let bytes_when_sealed = std::fs::read(&jpath).expect("read sealed journal");
        api.set_test_journal_target_factory(None);

        let blocked_apply = api
            .apply(set_guide_cmd("s0", true), Some(2))
            .expect_err("sealed journal must reject subsequent apply");
        assert!(blocked_apply.to_string().contains("sealed"));
        assert_eq!(api.revision(), 2);
        assert!(!api.project().timeline.layers()[0].is_guide);

        let blocked_undo = api
            .undo(None)
            .expect_err("sealed journal must reject subsequent undo");
        assert!(blocked_undo.to_string().contains("sealed"));
        assert_eq!(api.project().width, 1920);
        assert_eq!(
            std::fs::read(&jpath).expect("sealed journal untouched"),
            bytes_when_sealed
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_with_journal_quarantines_corrupt_and_same_revision_journals_without_data_loss() {
        let dir = temp_dir("quarantine-reinit");
        let jpath = dir.join("session.journal.ndjson");

        let corrupt_raw = b"not-valid-checksum\t{corrupt json payload\nsecond line\n";
        std::fs::write(&jpath, corrupt_raw).expect("write corrupt journal");
        let api_corrupt =
            EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new())
                .expect("open over corrupt journal");
        let notice = api_corrupt
            .last_journal_notice()
            .expect("quarantine notice must be set");
        let qpath = notice
            .quarantined_path
            .clone()
            .expect("quarantined path must be set");
        assert!(qpath.exists());
        assert_eq!(std::fs::read(&qpath).expect("read quarantine"), corrupt_raw);
        drop(api_corrupt);

        let mut api_same =
            EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new())
                .expect("open v1");
        api_same
            .apply(set_width_cmd(2560), Some(1))
            .expect("local edit");
        drop(api_same);
        let same_rev_bytes = std::fs::read(&jpath).expect("read unrecovered journal");

        let api_reinit = EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new())
            .expect("reopen same revision");
        let notice2 = api_reinit
            .last_journal_notice()
            .expect("same-revision unrecovered journal must be quarantined");
        let qpath2 = notice2
            .quarantined_path
            .as_ref()
            .expect("second quarantine path");
        assert!(qpath2.exists());
        assert_ne!(&qpath, qpath2);
        assert_eq!(
            std::fs::read(qpath2).expect("read same-rev quarantine"),
            same_rev_bytes
        );

        let recovered_from_q =
            EngineApi::recover_from_journal(qpath2, HashMap::new()).expect("recover quarantine");
        assert_eq!(recovered_from_q.project().width, 2560);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recover_from_journal_quarantines_original_and_recovers_valid_prefix_on_internal_corruption()
    {
        let dir = temp_dir("prefix-recover");
        let jpath = dir.join("session.journal.ndjson");
        let mut api = EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new())
            .expect("open");
        api.apply(set_width_cmd(1920), Some(1))
            .expect("valid edit 1");
        drop(api);

        let mut raw = std::fs::read(&jpath).expect("read valid journal");
        raw.extend_from_slice(b"0000000000000000\t{\"kind\":\"entry\",\"corrupt\":true}\n");
        raw.extend_from_slice(b"ffffffffffffffff\t{\"kind\":\"entry\",\"trailing\":true}\n");
        std::fs::write(&jpath, &raw).expect("write corrupted journal");

        let recovered = EngineApi::recover_from_journal(&jpath, HashMap::new()).expect("recover");
        assert_eq!(recovered.project().width, 1920);
        let notice = recovered
            .last_journal_notice()
            .expect("partial recovery notice must be reported");
        assert!(notice.partial_recovery);
        assert!(notice.reason.is_some());
        let qpath = notice
            .quarantined_path
            .as_ref()
            .expect("original corrupt bytes quarantined");
        assert_eq!(std::fs::read(qpath).expect("read quarantine"), raw);

        let cleaned_bytes = std::fs::read(&jpath).expect("read cleaned journal");
        let decoded_clean = decode_journal_bytes(&cleaned_bytes).expect("cleaned journal valid");
        assert_eq!(decoded_clean.records.len(), 1);
        assert!(!decoded_clean.ignored_truncated_tail);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_project_checked_keeps_newer_rust_ui_meta_and_markers_over_stale_renderer_overlay() {
        let dir = temp_dir("stale-overlay-save");
        let dest = dir.join("project.json");
        let jpath = dir.join("session.journal.ndjson");
        let initial = base_project_json();
        std::fs::write(&dest, &initial).expect("write initial");

        let mut api = EngineApi::open_with_journal(&initial, &jpath, HashMap::new()).expect("open");
        api.apply(
            Command::SetTimelineInOut {
                composition_id: None,
                in_point: Some(15),
                out_point: Some(45),
                auto_mark: Some("in".into()),
            },
            Some(1),
        )
        .expect("set in/out");
        api.apply(
            Command::SetMarkers {
                composition_id: None,
                markers: vec![TimelineMarker {
                    id: "m-new".into(),
                    frame: 32,
                    label: Some("Chorus".into()),
                    color: Some("#00ff00".into()),
                }],
            },
            Some(2),
        )
        .expect("set markers");
        api.apply(
            Command::SetUiMeta {
                composition_id: None,
                tracks_json: Some(r#"[{"id":"t0","name":"Main Video","height":110}]"#.into()),
                items_json: Some(r#"{"s0":{"label":"Updated Shape"}}"#.into()),
                composition_json: None,
                separated_vector_properties_json: Some(r#"{"s0":["position","scale"]}"#.into()),
            },
            Some(3),
        )
        .expect("set ui meta");

        let stale_renderer_overlay = r##"{"id":"proj-j","name":"Journal Safety Renamed","updatedAt":1700009999000,"thumbnailId":"project:proj-j:cover","timeline":{"zoomLevel":3.25,"scrollPosition":240,"inPoint":5,"outPoint":50,"autoMark":"out","markers":[{"id":"m0","frame":10,"label":"Stale","color":"#112233"}],"separatedVectorProperties":{"s0":["position"]},"tracks":[{"id":"t0","name":"Stale V1","height":64}],"items":[{"id":"s0","label":"Stale Shape"}]}}"##;

        let saved_rev = api
            .save_project_checked(&dest, Some(1), Some(stale_renderer_overlay))
            .expect("save checked");
        assert_eq!(saved_rev, 4);

        let saved_str = std::fs::read_to_string(&dest).expect("read saved");
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct SavedProjectCheck {
            name: Option<String>,
            thumbnail_id: Option<String>,
            timeline: SavedTimelineCheck,
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct SavedTimelineCheck {
            zoom_level: Option<f64>,
            scroll_position: Option<f64>,
            in_point: Option<i64>,
            out_point: Option<i64>,
            auto_mark: Option<String>,
            markers: Vec<SavedMarkerCheck>,
            tracks: Vec<SavedTrackCheck>,
            items: Vec<SavedItemCheck>,
            separated_vector_properties: HashMap<String, Vec<String>>,
        }
        #[derive(serde::Deserialize)]
        struct SavedMarkerCheck {
            id: String,
            frame: i64,
        }
        #[derive(serde::Deserialize)]
        struct SavedTrackCheck {
            name: Option<String>,
            height: Option<u32>,
        }
        #[derive(serde::Deserialize)]
        struct SavedItemCheck {
            label: Option<String>,
        }

        let saved: SavedProjectCheck = serde_json::from_str(&saved_str).expect("parse json");
        assert_eq!(saved.name.as_deref(), Some("Journal Safety Renamed"));
        assert_eq!(saved.thumbnail_id.as_deref(), Some("project:proj-j:cover"));
        assert_eq!(saved.timeline.zoom_level, Some(3.25));
        assert_eq!(saved.timeline.scroll_position, Some(240.0));
        assert_eq!(saved.timeline.in_point, Some(15));
        assert_eq!(saved.timeline.out_point, Some(45));
        assert_eq!(saved.timeline.auto_mark.as_deref(), Some("in"));
        assert_eq!(saved.timeline.markers.len(), 1);
        assert_eq!(saved.timeline.markers[0].id, "m-new");
        assert_eq!(saved.timeline.markers[0].frame, 32);
        assert_eq!(saved.timeline.tracks[0].name.as_deref(), Some("Main Video"));
        assert_eq!(saved.timeline.tracks[0].height, Some(110));
        assert_eq!(
            saved.timeline.items[0].label.as_deref(),
            Some("Updated Shape")
        );
        assert_eq!(
            saved.timeline.separated_vector_properties.get("s0"),
            Some(&vec!["position".to_owned(), "scale".to_owned()])
        );

        let reparsed = editor_core::project::Project::parse(&saved_str).expect("Project::parse");
        assert_eq!(reparsed.timeline.markers().len(), 1);
        assert_eq!(reparsed.timeline.markers()[0].id, "m-new");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_prefix_journal_with_newer_disk_revision_writes_and_discovers_conflict_backup() {
        let dir = temp_dir("corrupt-divergent");
        let jpath = dir.join("session.journal.ndjson");
        let mut api = EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new())
            .expect("open v1");
        api.apply(set_width_cmd(2560), Some(1))
            .expect("valid prefix edit");
        drop(api);
        let mut raw = std::fs::read(&jpath).expect("read journal");
        raw.extend_from_slice(b"deadbeef\t{corrupt internal line}\n");
        raw.extend_from_slice(b"00000000\t{\"kind\":\"undo\",\"seq\":3}\n");
        std::fs::write(&jpath, &raw).expect("write partially corrupt journal");

        let newer_doc = base_project_json().replace("\"revision\":1,", "\"revision\":5,");
        let reopened =
            EngineApi::open_with_journal(&newer_doc, &jpath, HashMap::new()).expect("open v5");
        let notice = reopened
            .last_journal_notice()
            .expect("divergent corrupt backup notice");
        let (backup_path, base_rev, count) =
            find_divergent_journal_backup(&jpath).expect("find_divergent_journal_backup");
        assert_eq!(base_rev, 1);
        assert_eq!(count, 1);
        assert_eq!(
            notice.quarantined_path.as_deref(),
            Some(backup_path.as_path())
        );
        assert_eq!(std::fs::read(&backup_path).expect("read backup"), raw);
        let recovered =
            EngineApi::recover_from_journal(&backup_path, HashMap::new()).expect("recover backup");
        assert_eq!(recovered.session().project().width, 2560);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
