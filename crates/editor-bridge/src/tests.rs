use super::*;
use crate::bridge_ops::readback_row_and_size;
use crate::media_tasks::{ProxyJobState, proxy_jobs, remove_proxy_job_if_matches};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[test]
fn readback_row_and_size_does_not_overflow_at_16k() {
    let (row, size) = readback_row_and_size(16_384, 16_384);
    assert_eq!(row, 262_144);
    assert_eq!(size, 4_294_967_296u64);
}

#[test]
fn remove_proxy_job_if_matches_only_removes_owning_generation() {
    let cancel_old = Arc::new(AtomicBool::new(false));
    let cancel_new = Arc::new(AtomicBool::new(false));
    let key = format!("test-media-{}", std::process::id());
    {
        let mut jobs = proxy_jobs().lock().unwrap();
        jobs.insert(
            key.clone(),
            ProxyJobState {
                cancel: cancel_new.clone(),
                progress: 0.5,
            },
        );
    }
    remove_proxy_job_if_matches(&key, &cancel_old);
    assert!(proxy_jobs().lock().unwrap().contains_key(&key));

    remove_proxy_job_if_matches(&key, &cancel_new);
    assert!(!proxy_jobs().lock().unwrap().contains_key(&key));
}

#[test]
fn engine_session_runs_headless_commands_undo_save_and_recovery_without_viewport() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("editor-bridge-session-{nanos}"));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let project_path = dir.join("project.json");
    let journal_path = dir.join("session.journal.ndjson");
    let initial = r##"{
  "schemaVersion": "2.1",
  "id": "headless-proj",
  "name": "Headless Test",
  "description": "No viewport open",
  "metadata": { "width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000" },
  "timeline": {
    "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "height": 72, "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }],
    "items": [],
    "transitions": [],
    "keyframes": [],
    "compositions": []
  }
}"##;
    std::fs::write(&project_path, initial).expect("write initial");

    let session = EngineSession::new();
    let rev1 = session
        .open_with_journal(
            initial.to_owned(),
            journal_path.to_string_lossy().into_owned(),
            None,
        )
        .expect("open_with_journal");
    assert_eq!(rev1, 1);

    let delta_raw = session
        .apply_command(
            r#"{"op":"setProjectMetadata","width":1920}"#.to_owned(),
            Some(1),
            None,
        )
        .expect("apply");
    let delta: serde_json::Value = serde_json::from_str(&delta_raw).expect("delta json");
    assert_eq!(delta["revision"], 2);
    assert_eq!(session.revision(), 2);

    session.undo(None).expect("undo");
    assert_eq!(session.revision(), 3);
    session.redo(None).expect("redo");
    assert_eq!(session.revision(), 4);

    let saved_rev = session
        .save_project(project_path.to_string_lossy().into_owned(), None, None)
        .expect("save");
    assert_eq!(saved_rev, 4);
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&project_path).expect("read"))
            .expect("saved json");
    assert_eq!(saved["id"], "headless-proj");
    assert_eq!(saved["description"], "No viewport open");
    assert_eq!(saved["revision"], 4);
    assert_eq!(saved["metadata"]["width"], 1920);
    session.close();
    assert_eq!(session.revision(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}
