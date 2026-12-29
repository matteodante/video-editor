use super::*;
use crate::api::EngineApi;
use editor_core::commands::{Command, TransformPatch};
use editor_core::project::TimelineMarker;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct FaultyFileTarget {
    file: File,
    partial_write_bytes: Option<usize>,
    fail_seek_on_call: Option<usize>,
    seek_calls: usize,
    fail_sync_on_call: Option<usize>,
    sync_calls: usize,
    sync_counter: Option<Arc<AtomicUsize>>,
    fail_truncate: bool,
}

impl JournalAppendTarget for FaultyFileTarget {
    fn seek_end(&mut self) -> std::io::Result<u64> {
        self.seek_calls += 1;
        if self.fail_seek_on_call == Some(self.seek_calls) {
            return Err(std::io::Error::other("simulated seek_end EIO"));
        }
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
        if let Some(counter) = &self.sync_counter {
            counter.fetch_add(1, Ordering::SeqCst);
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
    let mut api =
        EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new()).expect("open");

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
                fail_seek_on_call: None,
                seek_calls: 0,
                fail_sync_on_call: None,
                sync_calls: 0,
                sync_counter: None,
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
    let mut api =
        EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new()).expect("open");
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
                fail_seek_on_call: None,
                seek_calls: 0,
                fail_sync_on_call: Some(1),
                sync_calls: 0,
                sync_counter: None,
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
    let mut api =
        EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new()).expect("open");

    api.apply(set_width_cmd(1920), Some(1))
        .expect("first edit succeeds");

    api.set_test_journal_target_factory(Some(Arc::new(move |p: &Path| {
        Ok(Box::new(FaultyFileTarget {
            file: open_rw(p)?,
            partial_write_bytes: Some(18),
            fail_seek_on_call: None,
            seek_calls: 0,
            fail_sync_on_call: None,
            sync_calls: 0,
            sync_counter: None,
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
    let api_corrupt = EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new())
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

    let mut api_same = EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new())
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
fn recover_from_journal_quarantines_original_and_recovers_valid_prefix_on_internal_corruption() {
    let dir = temp_dir("prefix-recover");
    let jpath = dir.join("session.journal.ndjson");
    let mut api =
        EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new()).expect("open");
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

fn make_500_item_journal_project_json() -> String {
    let mut tracks = Vec::with_capacity(10);
    for t in 0..10 {
        tracks.push(format!(
            r#"{{"id":"t{t}","name":"V{}","kind":"video","height":72,"visible":true,"muted":false,"solo":false,"volume":0,"order":{t},"items":[]}}"#,
            t + 1
        ));
    }
    let mut items = Vec::with_capacity(500);
    for i in 0..500 {
        let t = i % 10;
        let slot = i / 10;
        let from = slot * 30 + (t % 3) * 5;
        items.push(format!(
            r##"{{"id":"s{i}","trackId":"t{t}","from":{from},"durationInFrames":30,"type":"shape","shapeType":"rectangle","fillColor":"#336699","label":"Clip {i}","transform":{{"x":0,"y":0,"width":200,"height":120,"rotation":0,"opacity":0.9}}}}"##
        ));
    }
    format!(
        r##"{{"schemaVersion":"2.1","revision":1,"id":"bench-j500","name":"Bench J500","metadata":{{"width":1920,"height":1080,"fps":30,"backgroundColor":"#000000"}},"timeline":{{"tracks":[{}],"items":[{}],"transitions":[],"keyframes":[],"compositions":[],"markers":[]}}}}"##,
        tracks.join(","),
        items.join(",")
    )
}

#[test]
#[ignore = "P5.1 perf measurement"]
fn perf_p5_1_engine_journal_500_items() {
    use std::time::Instant;

    let dir = temp_dir("perf-j500");
    let jpath = dir.join("session.journal.ndjson");
    let doc = make_500_item_journal_project_json();
    let mut api = EngineApi::open_with_journal(&doc, &jpath, HashMap::new()).expect("open");

    let mut ms_per_edit_rounds = Vec::new();
    for r in 0..5 {
        let t0 = Instant::now();
        for i in 0..50 {
            api.apply(
                Command::SetTransform {
                    composition_id: None,
                    item_id: "s0".into(),
                    transform: TransformPatch {
                        opacity: Some(0.2 + ((r * 50 + i) % 80) as f64 * 0.01),
                        ..Default::default()
                    },
                },
                None,
            )
            .expect("apply");
        }
        ms_per_edit_rounds.push(t0.elapsed().as_secs_f64() * 1e3 / 50.0);
    }
    drop(api);
    ms_per_edit_rounds.sort_by(f64::total_cmp);
    println!(
        "P5_1_JOURNAL ms_per_edit_median={:.3} ms_per_edit_range=[{:.3},{:.3}]",
        ms_per_edit_rounds[2], ms_per_edit_rounds[0], ms_per_edit_rounds[4]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn coalesced_journal_sync_flushes_on_explicit_flush_save_and_drop_and_rolls_back_undo_redo() {
    let dir = temp_dir("coalesced-sync");
    let dest = dir.join("project.json");
    let jpath = dir.join("session.journal.ndjson");
    let mut api =
        EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new()).expect("open");
    // Use a long interval so rapid edits stay coalesced until explicit flush or Drop.
    api.set_journal_sync_interval(std::time::Duration::from_secs(60));
    api.apply(set_width_cmd(1920), Some(1)).expect("edit 1");
    api.apply(set_width_cmd(2560), Some(2)).expect("edit 2");
    assert!(
        api.journal_has_unsynced_writes(),
        "rapid edits within interval should coalesce sync_data"
    );

    // Even before explicit flush, records are in OS page cache and immediately recoverable.
    let mid_recover =
        EngineApi::recover_from_journal(&jpath, HashMap::new()).expect("recover mid-burst");
    assert_eq!(mid_recover.project().width, 2560);

    api.flush_journal().expect("explicit flush");
    assert!(
        !api.journal_has_unsynced_writes(),
        "flush_journal must clear unsynced state"
    );

    // Verify zero-clone rollback on undo & redo journal write failures.
    let fail_once = Arc::new(AtomicUsize::new(0));
    let fail_once_c = Arc::clone(&fail_once);
    api.set_test_journal_target_factory(Some(Arc::new(move |path| {
        let file = open_rw(path)?;
        let n = fail_once_c.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(FaultyFileTarget {
            file,
            partial_write_bytes: (n == 0).then_some(4),
            fail_seek_on_call: None,
            seek_calls: 0,
            fail_sync_on_call: None,
            sync_calls: 0,
            sync_counter: None,
            fail_truncate: false,
        }))
    })));
    assert!(api.undo(None).is_err(), "injected undo journal failure");
    assert_eq!(api.project().width, 2560, "undo must roll back cleanly");
    assert_eq!(api.revision(), 3);
    assert_eq!(api.session().undo_depth(None), 2);
    assert_eq!(api.session().redo_depth(None), 0);

    // Next undo succeeds; then fail redo on journal write and verify rollback.
    api.set_test_journal_target_factory(None);
    api.undo(None).expect("undo succeeds");
    assert_eq!(api.project().width, 1920);
    api.set_test_journal_target_factory(Some(Arc::new(|path| {
        let file = open_rw(path)?;
        Ok(Box::new(FaultyFileTarget {
            file,
            partial_write_bytes: Some(4),
            fail_seek_on_call: None,
            seek_calls: 0,
            fail_sync_on_call: None,
            sync_calls: 0,
            sync_counter: None,
            fail_truncate: false,
        }))
    })));
    assert!(api.redo(None).is_err(), "injected redo journal failure");
    assert_eq!(api.project().width, 1920, "redo must roll back cleanly");
    assert_eq!(api.session().undo_depth(None), 1);
    assert_eq!(api.session().redo_depth(None), 1);

    // Clear factory, apply one more edit, save checkpoint (closes old handle), apply post-save
    // edit, and verify Drop flushes cleanly.
    api.set_test_journal_target_factory(None);
    api.save_project(&dest).expect("save checkpoint");
    api.apply(set_width_cmd(3840), None)
        .expect("post-save edit");
    assert!(api.journal_has_unsynced_writes());
    drop(api);

    let recovered =
        EngineApi::recover_from_journal(&jpath, HashMap::new()).expect("recover after drop");
    assert_eq!(recovered.project().width, 3840);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn close_journal_handle_for_releases_matching_handle_before_replace_or_discard() {
    let dir = temp_dir("close-handle");
    let jpath = dir.join("session.journal.ndjson");
    let other_path = dir.join("other.journal.ndjson");
    let mut api =
        EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new()).expect("open");
    api.set_journal_sync_interval(Duration::from_secs(60));

    api.apply(set_width_cmd(1920), Some(1)).expect("edit 1");
    assert!(
        api.has_open_journal_handle(),
        "append opens persistent handle"
    );
    assert!(api.journal_has_unsynced_writes());

    // Non-matching path must leave the open handle and pending writes untouched.
    api.close_journal_handle_for(&other_path, true);
    assert!(api.has_open_journal_handle());
    assert!(api.journal_has_unsynced_writes());

    // Matching path with flush=true flushes pending writes and releases the OS handle before
    // journal recovery/replacement.
    api.close_journal_handle_for(&jpath, true);
    assert!(!api.has_open_journal_handle());
    assert!(!api.journal_has_unsynced_writes());
    let recovered =
        EngineApi::recover_from_journal(&jpath, HashMap::new()).expect("recover after close");
    assert_eq!(recovered.project().width, 1920);
    drop(recovered);

    // Subsequent edit re-opens the handle lazily; flush=false releases it before discard.
    api.apply(set_width_cmd(2560), Some(2)).expect("edit 2");
    assert!(api.has_open_journal_handle());
    api.close_journal_handle_for(&jpath, false);
    assert!(!api.has_open_journal_handle());
    std::fs::remove_file(&jpath).expect("discard succeeds after handle closed");
    assert!(!jpath.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rolled_back_seek_error_preserves_unsynced_state_until_flush_syncs_prior_edit() {
    let dir = temp_dir("unsynced-seek-err");
    let jpath = dir.join("session.journal.ndjson");
    let mut api =
        EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new()).expect("open");
    let sync_counter = Arc::new(AtomicUsize::new(0));
    api.set_test_journal_writer_target(Box::new(FaultyFileTarget {
        file: open_rw(&jpath).expect("open rw"),
        partial_write_bytes: None,
        fail_seek_on_call: Some(2),
        seek_calls: 0,
        fail_sync_on_call: None,
        sync_calls: 0,
        sync_counter: Some(Arc::clone(&sync_counter)),
        fail_truncate: false,
    }));
    api.set_journal_sync_interval(Duration::from_secs(60));

    // Edit 1 writes without syncing yet (`unsynced == true`).
    api.apply(set_width_cmd(1920), Some(1)).expect("edit 1");
    assert_eq!(sync_counter.load(Ordering::SeqCst), 0);
    assert!(api.journal_has_unsynced_writes());

    // Advance past sync_interval so edit 2 enters with `sync_now == true`, then fails at
    // `seek_end()` before `sync_data()` ever runs.
    api.expire_journal_sync_interval_for_test();
    let err = api
        .apply(set_width_cmd(2560), Some(2))
        .expect_err("edit 2 seek_end failure");
    assert!(err.to_string().contains("simulated seek_end EIO"));
    assert_eq!(api.project().width, 1920);
    assert_eq!(sync_counter.load(Ordering::SeqCst), 0);
    assert!(
        api.journal_has_unsynced_writes(),
        "RolledBack error before sync_data must NOT clear unsynced flag"
    );

    // Explicit flush must now sync edit 1 and clear unsynced.
    api.flush_journal().expect("flush syncs edit 1");
    assert_eq!(sync_counter.load(Ordering::SeqCst), 1);
    assert!(!api.journal_has_unsynced_writes());
    drop(api);

    let recovered = EngineApi::recover_from_journal(&jpath, HashMap::new()).expect("recover");
    assert_eq!(recovered.project().width, 1920);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn redo_journal_failure_rolls_back_restored_composition_extension_overlays() {
    let dir = temp_dir("redo-overlay-rollback");
    let jpath = dir.join("session.journal.ndjson");
    let mut api =
        EngineApi::open_with_journal(&base_project_json(), &jpath, HashMap::new()).expect("open");

    let comp_json = r##"{
      "id": "comp-ov",
      "name": "Overlay Comp",
      "fps": 30,
      "width": 1280,
      "height": 720,
      "durationInFrames": 60,
      "tracks": [{ "id": "ct0", "name": "V1", "kind": "video", "visible": true, "order": 0, "items": [] }],
      "items": [{ "id": "cs0", "trackId": "ct0", "from": 0, "durationInFrames": 60, "type": "shape", "shapeType": "rectangle", "fillColor": "#00ff00" }],
      "transitions": [],
      "keyframes": []
    }"##;
    api.apply(
        Command::UpsertComposition {
            composition_id: None,
            composition_json: comp_json.to_owned(),
        },
        Some(1),
    )
    .expect("upsert comp");
    api.set_item_extension_overlay(
        Some("comp-ov"),
        "cs0",
        "ext.marker",
        Some(r#"{"tag":"v1"}"#),
    )
    .expect("set overlay");
    assert!(api.session().has_extension_overlays());
    assert!(
        api.session()
            .to_json()
            .expect("json")
            .contains("\"tag\":\"v1\"")
    );

    // Undo deletes `comp-ov` and empties `extension_overlays`, stashing it in `redo_state`.
    api.undo(None).expect("undo comp");
    assert!(
        !api.session().has_extension_overlays(),
        "undo must empty extension_overlays"
    );
    assert!(
        !api.session()
            .to_json()
            .expect("json")
            .contains("\"tag\":\"v1\"")
    );

    // Fail the journal write during redo: rollback must leave `extension_overlays` empty.
    api.set_test_journal_target_factory(Some(Arc::new(|path| {
        Ok(Box::new(FaultyFileTarget {
            file: open_rw(path)?,
            partial_write_bytes: Some(4),
            fail_seek_on_call: None,
            seek_calls: 0,
            fail_sync_on_call: None,
            sync_calls: 0,
            sync_counter: None,
            fail_truncate: false,
        }))
    })));
    assert!(api.redo(None).is_err(), "injected redo journal failure");
    assert!(
        !api.session().has_extension_overlays(),
        "rolled-back redo must NOT leak restored extension_overlays"
    );
    assert!(!api.project().compositions.contains_key("comp-ov"));

    // Clean redo subsequently restores both composition and its extension overlay.
    api.set_test_journal_target_factory(None);
    api.redo(None).expect("clean redo succeeds");
    assert!(api.project().compositions.contains_key("comp-ov"));
    assert!(api.session().has_extension_overlays());
    assert!(
        api.session()
            .to_json()
            .expect("json")
            .contains("\"tag\":\"v1\"")
    );
    let _ = std::fs::remove_dir_all(&dir);
}
