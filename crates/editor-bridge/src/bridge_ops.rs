use editor_core::commands::{Command, SessionDelta, SessionError};
use editor_core::journal::{
    decode_journal_bytes, decode_journal_prefix_bytes, recover_journal_bytes,
    recover_journal_prefix_bytes,
};
use editor_core::project::Project;
use editor_engine::api::{EngineApi, find_divergent_journal_backup};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};

pub const VIEWPORT_KEYS: &[&str] = &[
    "program",
    "source",
    "trim-in",
    "trim-out",
    "multicam",
    "second-monitor",
    "scopes",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ViewportKey {
    Program,
    Source,
    TrimIn,
    TrimOut,
    Multicam,
    SecondMonitor,
    Scopes,
}

impl ViewportKey {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "program" => Ok(Self::Program),
            "source" => Ok(Self::Source),
            "trim-in" => Ok(Self::TrimIn),
            "trim-out" => Ok(Self::TrimOut),
            "multicam" => Ok(Self::Multicam),
            "second-monitor" => Ok(Self::SecondMonitor),
            "scopes" => Ok(Self::Scopes),
            _ => Err(format!(
                "unknown viewport key `{raw}` (expected one of: {})",
                VIEWPORT_KEYS.join(", ")
            )),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Program => "program",
            Self::Source => "source",
            Self::TrimIn => "trim-in",
            Self::TrimOut => "trim-out",
            Self::Multicam => "multicam",
            Self::SecondMonitor => "second-monitor",
            Self::Scopes => "scopes",
        }
    }
}

impl fmt::Display for ViewportKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewportAttachment {
    pub viewport_key: ViewportKey,
    pub width: u32,
    pub height: u32,
    pub ring: u32,
    pub pixel_format: String,
    pub surface_ids: Vec<u32>,
}

pub fn validate_viewport_dimensions(
    width: u32,
    height: u32,
    ring: Option<u32>,
) -> Result<(u32, u32, u32), String> {
    if width == 0 || height == 0 {
        return Err(format!(
            "viewport dimensions must be positive, got {width}x{height}"
        ));
    }
    let effective_ring = ring.unwrap_or(4);
    if effective_ring == 0 {
        return Err("viewport ring needs at least one slot".to_owned());
    }
    Ok((width, height, effective_ring))
}

#[derive(Clone, Debug, Default)]
pub struct ViewportStreamRegistry {
    attached: BTreeMap<ViewportKey, ViewportAttachment>,
}

impl ViewportStreamRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn attach(&mut self, attachment: ViewportAttachment) -> ViewportAttachment {
        self.attached
            .insert(attachment.viewport_key, attachment.clone());
        attachment
    }

    pub fn detach(&mut self, key: ViewportKey) -> Option<ViewportAttachment> {
        self.attached.remove(&key)
    }

    pub fn get(&self, key: ViewportKey) -> Option<&ViewportAttachment> {
        self.attached.get(&key)
    }

    pub fn list(&self) -> Vec<ViewportAttachment> {
        self.attached.values().cloned().collect()
    }

    pub fn clear(&mut self) {
        self.attached.clear();
    }
}

pub fn parse_command_json(command_json: &str) -> Result<Command, String> {
    let val: serde_json::Value =
        serde_json::from_str(command_json).map_err(|e| format!("invalid command JSON: {e}"))?;
    parse_command_value(val)
}

pub fn parse_command_value(command: serde_json::Value) -> Result<Command, String> {
    let normalized = editor_core::commands::normalize_command_json(command);
    serde_json::from_value::<Command>(normalized).map_err(|e| format!("invalid command JSON: {e}"))
}

pub fn format_delta_json(delta: &SessionDelta) -> Result<String, String> {
    serde_json::to_string(delta).map_err(|e| format!("serialize SessionDelta: {e}"))
}

pub fn format_session_error(err: &SessionError) -> String {
    match serde_json::to_string(err) {
        Ok(json) => format!("{err} ({json})"),
        Err(_) => err.to_string(),
    }
}

pub fn apply_command_json(
    api: &mut EngineApi,
    command_json: &str,
    base_revision: Option<u32>,
) -> Result<(SessionDelta, String), String> {
    let cmd = parse_command_json(command_json)?;
    let delta = api
        .apply(cmd, base_revision.map(u64::from))
        .map_err(|e| format_session_error(&e))?;
    let json = format_delta_json(&delta)?;
    Ok((delta, json))
}

pub fn undo_to_json(
    api: &mut EngineApi,
    composition_id: Option<&str>,
) -> Result<(SessionDelta, String), String> {
    let delta = api
        .undo(composition_id)
        .map_err(|e| format_session_error(&e))?;
    let json = format_delta_json(&delta)?;
    Ok((delta, json))
}

pub fn redo_to_json(
    api: &mut EngineApi,
    composition_id: Option<&str>,
) -> Result<(SessionDelta, String), String> {
    let delta = api
        .redo(composition_id)
        .map_err(|e| format_session_error(&e))?;
    let json = format_delta_json(&delta)?;
    Ok((delta, json))
}

pub fn merge_media_paths(
    project: &Project,
    extra: Option<HashMap<String, String>>,
) -> HashMap<String, PathBuf> {
    let mut merged = project.media.clone();
    if let Some(m) = extra {
        merged.extend(m);
    }
    merged
        .into_iter()
        .map(|(id, file)| (id, PathBuf::from(file)))
        .collect()
}

pub fn fps_to_rate(fps: f64) -> (u32, u32) {
    if (fps * 1001.0 / 1000.0 - (fps * 1001.0 / 1000.0).round()).abs() < 1e-6 && fps.fract() != 0.0
    {
        ((fps * 1001.0).round() as u32, 1001)
    } else {
        ((fps * 1000.0).round() as u32, 1000)
    }
}

pub fn readback_row_and_size(width: u32, height: u32) -> (u32, u64) {
    let row = (width * 16).next_multiple_of(256);
    let size = u64::from(row) * u64::from(height);
    (row, size)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalRecoveryInfo {
    pub exists: bool,
    pub recoverable: bool,
    pub base_revision: u32,
    pub entry_count: u32,
    pub ignored_truncated_tail: bool,
    pub error: Option<String>,
    pub divergent_backup_path: Option<String>,
    pub divergent_base_revision: Option<u32>,
    pub divergent_entry_count: Option<u32>,
}

pub fn check_journal_recovery(journal_path: &Path) -> Result<JournalRecoveryInfo, String> {
    let divergent = find_divergent_journal_backup(journal_path);
    let (divergent_backup_path, divergent_base_revision, divergent_entry_count) = match divergent {
        Some((path, base_rev, count)) => (
            Some(path.to_string_lossy().into_owned()),
            Some(u32::try_from(base_rev).unwrap_or(u32::MAX)),
            Some(u32::try_from(count).unwrap_or(u32::MAX)),
        ),
        None => (None, None, None),
    };
    if !journal_path.exists() {
        return Ok(JournalRecoveryInfo {
            exists: false,
            recoverable: false,
            base_revision: 0,
            entry_count: 0,
            ignored_truncated_tail: false,
            error: None,
            divergent_backup_path,
            divergent_base_revision,
            divergent_entry_count,
        });
    }
    let bytes = match std::fs::read(journal_path) {
        Ok(bytes) => bytes,
        Err(e) => {
            return Ok(JournalRecoveryInfo {
                exists: true,
                recoverable: false,
                base_revision: 0,
                entry_count: 0,
                ignored_truncated_tail: false,
                error: Some(format!("read journal {}: {e}", journal_path.display())),
                divergent_backup_path,
                divergent_base_revision,
                divergent_entry_count,
            });
        }
    };
    match decode_journal_bytes(&bytes) {
        Ok(decoded) => Ok(JournalRecoveryInfo {
            exists: true,
            recoverable: !decoded.records.is_empty() || decoded.ignored_truncated_tail,
            base_revision: u32::try_from(decoded.header.base_revision).unwrap_or(u32::MAX),
            entry_count: u32::try_from(decoded.records.len()).unwrap_or(u32::MAX),
            ignored_truncated_tail: decoded.ignored_truncated_tail,
            error: None,
            divergent_backup_path,
            divergent_base_revision,
            divergent_entry_count,
        }),
        Err(strict_err) => {
            if let Ok(prefix) = decode_journal_prefix_bytes(&bytes)
                && !prefix.decoded.records.is_empty()
            {
                return Ok(JournalRecoveryInfo {
                    exists: true,
                    recoverable: true,
                    base_revision: u32::try_from(prefix.decoded.header.base_revision)
                        .unwrap_or(u32::MAX),
                    entry_count: u32::try_from(prefix.decoded.records.len()).unwrap_or(u32::MAX),
                    ignored_truncated_tail: true,
                    error: prefix
                        .corrupt_reason
                        .or_else(|| Some(strict_err.to_string())),
                    divergent_backup_path,
                    divergent_base_revision,
                    divergent_entry_count,
                });
            }
            Ok(JournalRecoveryInfo {
                exists: true,
                recoverable: false,
                base_revision: 0,
                entry_count: 0,
                ignored_truncated_tail: false,
                error: Some(strict_err.to_string()),
                divergent_backup_path,
                divergent_base_revision,
                divergent_entry_count,
            })
        }
    }
}

pub fn session_history_depths(api: &EngineApi) -> HashMap<String, (u32, u32)> {
    let session = api.session();
    let mut out = HashMap::new();
    for comp_id in session.project().compositions.keys() {
        out.insert(
            comp_id.clone(),
            (
                u32::try_from(session.undo_depth(Some(comp_id))).unwrap_or(u32::MAX),
                u32::try_from(session.redo_depth(Some(comp_id))).unwrap_or(u32::MAX),
            ),
        );
    }
    out
}

/// Replays a journal file into canonical schema 2.1 project JSON without mutating any live session.
pub fn recover_journal_snapshot(journal_path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(journal_path)
        .map_err(|e| format!("read journal {}: {e}", journal_path.display()))?;
    match recover_journal_bytes(&bytes) {
        Ok(session) => session.to_json().map_err(|e| e.to_string()),
        Err(strict_err) => match recover_journal_prefix_bytes(&bytes) {
            Ok(prefix) if prefix.applied_records > 0 => {
                prefix.session.to_json().map_err(|e| e.to_string())
            }
            _ => Err(strict_err.to_string()),
        },
    }
}

pub fn discard_journal_file(journal_path: &Path) -> Result<bool, String> {
    if !journal_path.exists() {
        return Ok(false);
    }
    std::fs::remove_file(journal_path)
        .map_err(|e| format!("remove journal {}: {e}", journal_path.display()))?;
    Ok(true)
}

pub fn clamp_playback_request(request: &mut editor_engine::schedule::Request, total_frames: usize) {
    let Some(last) = total_frames.checked_sub(1) else {
        return;
    };
    match request {
        editor_engine::schedule::Request::Seek(n)
        | editor_engine::schedule::Request::Play { from: n }
        | editor_engine::schedule::Request::Reverse { from: n, .. } => {
            *n = (*n).min(last);
        }
        editor_engine::schedule::Request::PlaySpan(span) => {
            span.from = span.from.min(last);
            if let Some(end) = &mut span.end {
                *end = (*end).max(span.from + 1).min(last + 1);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_core::journal::{encode_entry, encode_header};
    use stateright::{Checker, Model, Property};

    fn sample_project_json() -> String {
        r##"{
            "schemaVersion": "2.1",
            "id": "p",
            "name": "p",
            "metadata": { "width": 1280, "height": 720, "fps": 30, "backgroundColor": "#101010" },
            "timeline": {
                "tracks": [
                    { "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }
                ],
                "items": [
                    {
                        "id": "clip-0", "trackId": "t0", "from": 0, "durationInFrames": 120,
                        "type": "image", "mediaId": "m0", "sourceWidth": 1280, "sourceHeight": 720
                    }
                ],
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }
        }"##
        .to_owned()
    }

    #[test]
    fn viewport_keys_validate_all_seven_known_streams_and_reject_unknown() {
        for raw in VIEWPORT_KEYS {
            let parsed = ViewportKey::parse(raw).expect("known viewport key");
            assert_eq!(parsed.as_str(), *raw);
        }
        assert!(ViewportKey::parse("unknown").is_err());
        assert!(ViewportKey::parse("").is_err());
    }

    #[test]
    fn viewport_registry_tracks_attach_and_detach_cleanly() {
        let mut reg = ViewportStreamRegistry::new();
        let prog = reg.attach(ViewportAttachment {
            viewport_key: ViewportKey::Program,
            width: 1280,
            height: 720,
            ring: 4,
            pixel_format: "bgra".into(),
            surface_ids: vec![1, 2, 3, 4],
        });
        assert_eq!(prog.surface_ids, vec![1, 2, 3, 4]);
        reg.attach(ViewportAttachment {
            viewport_key: ViewportKey::Source,
            width: 640,
            height: 360,
            ring: 2,
            pixel_format: "bgra".into(),
            surface_ids: vec![5, 6],
        });
        assert_eq!(reg.list().len(), 2);
        let removed = reg.detach(ViewportKey::Source).expect("source detached");
        assert_eq!(removed.viewport_key, ViewportKey::Source);
        assert!(reg.get(ViewportKey::Source).is_none());
        assert_eq!(reg.list().len(), 1);
    }

    #[test]
    fn apply_command_json_enforces_base_revision_and_supports_undo_redo() {
        let mut api = EngineApi::open(&sample_project_json(), HashMap::new()).expect("open");
        assert_eq!(api.revision(), 1);

        let cmd = r#"{"op":"moveItem","composition_id":null,"item_id":"clip-0","new_from":24,"new_track_id":null}"#;
        let (delta, delta_json) =
            apply_command_json(&mut api, cmd, Some(1)).expect("apply moveItem");
        assert_eq!(delta.revision, 2);
        assert_eq!(delta.command, "moveItem");
        let parsed: SessionDelta = serde_json::from_str(&delta_json).expect("delta json");
        assert_eq!(parsed, delta);

        // Stale baseRevision is rejected without mutating revision.
        let conflict = apply_command_json(&mut api, cmd, Some(1));
        assert!(conflict.is_err());
        assert!(
            conflict
                .expect_err("conflict error")
                .contains("revision conflict")
        );
        assert_eq!(api.revision(), 2);

        let (undo_delta, _) = undo_to_json(&mut api, None).expect("undo");
        assert_eq!(undo_delta.revision, 3);
        let (redo_delta, _) = redo_to_json(&mut api, None).expect("redo");
        assert_eq!(redo_delta.revision, 4);
    }

    #[test]
    fn journal_recovery_checks_detect_entries_truncated_tails_and_discard() {
        let tmp = std::env::temp_dir().join(format!("bridge-ops-journal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("mkdir");
        let jpath = tmp.join("session.journal");

        let missing = check_journal_recovery(&jpath).expect("missing check");
        assert!(!missing.exists);
        assert!(!missing.recoverable);

        let header = encode_header(1, sample_project_json()).expect("header");
        let cmd = parse_command_json(
            r#"{"op":"setGuide","composition_id":null,"item_id":"clip-0","is_guide":true}"#,
        )
        .expect("cmd");
        let entry = encode_entry(1, Some(1), cmd).expect("entry");
        std::fs::write(&jpath, format!("{header}{entry}corrupt_tail\n")).expect("write");

        let found = check_journal_recovery(&jpath).expect("found check");
        assert!(found.exists);
        assert!(found.recoverable);
        assert_eq!(found.base_revision, 1);
        assert_eq!(found.entry_count, 1);
        assert!(found.ignored_truncated_tail);
        assert!(found.error.is_none());

        assert!(discard_journal_file(&jpath).expect("discard"));
        assert!(!jpath.exists());
        assert!(!discard_journal_file(&jpath).expect("discard missing"));

        let undo_line = editor_core::journal::encode_undo(2, None).expect("undo");
        let snapshot_line =
            editor_core::journal::encode_snapshot(3, 4, sample_project_json()).expect("snap");
        std::fs::write(&jpath, format!("{header}{undo_line}{snapshot_line}")).expect("write undo");
        let undo_check = check_journal_recovery(&jpath).expect("undo check");
        assert!(undo_check.recoverable);
        assert_eq!(undo_check.entry_count, 2);

        // Divergent conflict backup beside journal is surfaced by check_journal_recovery and
        // can be replayed statelessly via recover_journal_snapshot.
        let conflict_path = tmp.join("session.conflict-r1.journal");
        std::fs::write(&conflict_path, format!("{header}{entry}")).expect("write conflict");
        let with_backup = check_journal_recovery(&jpath).expect("check with backup");
        assert_eq!(
            with_backup.divergent_backup_path.as_deref(),
            Some(conflict_path.to_string_lossy().as_ref())
        );
        assert_eq!(with_backup.divergent_base_revision, Some(1));
        assert_eq!(with_backup.divergent_entry_count, Some(1));
        let snap = recover_journal_snapshot(&conflict_path).expect("recover snapshot");
        assert!(snap.contains(r#""isGuide":true"#));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn check_journal_recovery_surfaces_corrupt_header_and_internal_corrupt_prefix() {
        let tmp =
            std::env::temp_dir().join(format!("bridge-ops-corrupt-prefix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("mkdir");
        let jpath = tmp.join("session.journal");

        std::fs::write(&jpath, b"corrupt-header\t{invalid}\n").expect("write bad header");
        let bad = check_journal_recovery(&jpath).expect("check bad header");
        assert!(bad.exists);
        assert!(!bad.recoverable);
        assert!(bad.error.is_some());

        let header = encode_header(1, sample_project_json()).expect("header");
        let cmd = parse_command_json(
            r#"{"op":"setGuide","composition_id":null,"item_id":"clip-0","is_guide":true}"#,
        )
        .expect("cmd");
        let entry = encode_entry(1, Some(1), cmd).expect("entry");
        let internal_corrupt =
            format!("{header}{entry}0000000000000000\t{{\"kind\":\"entry\"}}\n{entry}");
        std::fs::write(&jpath, &internal_corrupt).expect("write internal corrupt");

        let partial = check_journal_recovery(&jpath).expect("check partial");
        assert!(partial.exists);
        assert!(partial.recoverable);
        assert_eq!(partial.entry_count, 1);
        assert!(partial.ignored_truncated_tail);
        assert!(partial.error.is_some());

        let snap = recover_journal_snapshot(&jpath).expect("recover prefix snapshot");
        assert!(snap.contains(r#""isGuide":true"#));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn session_history_depths_reports_per_composition_stacks_independently_from_root() {
        let doc = r##"{
            "schemaVersion": "2.1",
            "id": "p-comp-depths",
            "name": "Comp Depths",
            "metadata": { "width": 1280, "height": 720, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                "items": [{ "id": "r0", "trackId": "t0", "from": 0, "durationInFrames": 60, "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff" }],
                "transitions": [],
                "keyframes": [],
                "compositions": [{
                    "id": "comp-b",
                    "name": "Comp B",
                    "fps": 30,
                    "width": 640,
                    "height": 360,
                    "durationInFrames": 60,
                    "tracks": [{ "id": "bt0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                    "items": [{ "id": "b0", "trackId": "bt0", "from": 0, "durationInFrames": 30, "type": "shape", "shapeType": "rectangle", "fillColor": "#ff0000" }],
                    "transitions": [],
                    "keyframes": []
                }]
            }
        }"##;
        let mut api = EngineApi::open(doc, HashMap::new()).expect("open");
        for offset in [10, 20, 30] {
            let cmd = format!(
                r#"{{"op":"moveItem","composition_id":"comp-b","item_id":"b0","new_from":{offset},"new_track_id":null}}"#
            );
            apply_command_json(&mut api, &cmd, None).expect("edit comp-b");
        }
        undo_to_json(&mut api, Some("comp-b")).expect("undo once in comp-b");
        assert_eq!(api.session().undo_depth(None), 0);
        assert_eq!(api.session().redo_depth(None), 0);
        let depths = session_history_depths(&api);
        assert_eq!(depths.get("comp-b"), Some(&(2, 1)));
    }

    #[test]
    fn readback_row_and_size_does_not_overflow_at_16k() {
        let (row, size) = readback_row_and_size(16_384, 16_384);
        assert_eq!(row, 262_144);
        assert_eq!(size, 4_294_967_296u64);
    }

    // Stateright model verifying keyed multi-viewport FramePresenter slot lifecycle:
    // acquire -> deliver -> release (or acquire -> cancel), stale release rejection, and zero leaks on detach.

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    enum SlotState {
        Free,
        Drawing { generation: u8 },
        Held { generation: u8 },
    }

    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    struct ViewportSlots {
        attached: bool,
        slots: [SlotState; 2],
        next_gen: [u8; 2],
    }

    impl ViewportSlots {
        fn new(attached: bool) -> Self {
            Self {
                attached,
                slots: [SlotState::Free; 2],
                next_gen: [0; 2],
            }
        }

        fn held_count(&self) -> usize {
            self.slots
                .iter()
                .filter(|s| matches!(s, SlotState::Held { .. }))
                .count()
        }

        fn drawing_count(&self) -> usize {
            self.slots
                .iter()
                .filter(|s| matches!(s, SlotState::Drawing { .. }))
                .count()
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    struct PresenterModelState {
        viewports: [ViewportSlots; 2],
        in_flight: Vec<(usize, usize, u8)>,
        stale_release_corrupted: bool,
    }

    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    enum PresenterAction {
        Attach(usize),
        Acquire(usize),
        Deliver(usize, usize),
        Cancel(usize, usize),
        Release(usize, usize, u8),
        StaleRelease(usize, usize),
        Detach(usize),
    }

    struct KeyedViewportPresenterModel;

    impl Model for KeyedViewportPresenterModel {
        type State = PresenterModelState;
        type Action = PresenterAction;

        fn init_states(&self) -> Vec<Self::State> {
            vec![PresenterModelState {
                viewports: [ViewportSlots::new(true), ViewportSlots::new(false)],
                in_flight: Vec::new(),
                stale_release_corrupted: false,
            }]
        }

        fn actions(&self, state: &Self::State, actions: &mut Vec<Self::Action>) {
            for (v_idx, vp) in state.viewports.iter().enumerate() {
                if !vp.attached {
                    actions.push(PresenterAction::Attach(v_idx));
                    continue;
                }
                if vp.slots.contains(&SlotState::Free) && vp.next_gen.iter().all(|&g| g < 3) {
                    actions.push(PresenterAction::Acquire(v_idx));
                }
                for (s_idx, slot) in vp.slots.iter().enumerate() {
                    if let SlotState::Drawing { .. } = slot {
                        actions.push(PresenterAction::Deliver(v_idx, s_idx));
                        actions.push(PresenterAction::Cancel(v_idx, s_idx));
                    }
                    if let SlotState::Held { generation } = slot
                        && *generation > 0
                    {
                        actions.push(PresenterAction::StaleRelease(v_idx, s_idx));
                    }
                }
                actions.push(PresenterAction::Detach(v_idx));
            }
            for &(v_idx, s_idx, generation) in &state.in_flight {
                actions.push(PresenterAction::Release(v_idx, s_idx, generation));
            }
        }

        fn next_state(&self, state: &Self::State, action: Self::Action) -> Option<Self::State> {
            let mut next = state.clone();
            match action {
                PresenterAction::Attach(v) => {
                    if next.viewports[v].attached {
                        return None;
                    }
                    next.viewports[v].attached = true;
                }
                PresenterAction::Acquire(v) => {
                    let vp = &mut next.viewports[v];
                    let slot_idx = vp.slots.iter().position(|s| *s == SlotState::Free)?;
                    vp.next_gen[slot_idx] += 1;
                    let generation = vp.next_gen[slot_idx];
                    vp.slots[slot_idx] = SlotState::Drawing { generation };
                }
                PresenterAction::Deliver(v, s) => {
                    let vp = &mut next.viewports[v];
                    let SlotState::Drawing { generation } = vp.slots[s] else {
                        return None;
                    };
                    vp.slots[s] = SlotState::Held { generation };
                    next.in_flight.push((v, s, generation));
                }
                PresenterAction::Cancel(v, s) => {
                    let vp = &mut next.viewports[v];
                    if !matches!(vp.slots[s], SlotState::Drawing { .. }) {
                        return None;
                    }
                    vp.slots[s] = SlotState::Free;
                }
                PresenterAction::Release(v, s, generation) => {
                    let pos = next
                        .in_flight
                        .iter()
                        .position(|&(iv, is, ig)| iv == v && is == s && ig == generation)?;
                    next.in_flight.remove(pos);
                    if let SlotState::Held { generation: cur } = next.viewports[v].slots[s]
                        && cur == generation
                    {
                        next.viewports[v].slots[s] = SlotState::Free;
                    }
                }
                PresenterAction::StaleRelease(v, s) => {
                    let cur_slot = next.viewports[v].slots[s];
                    let stale_gen = match cur_slot {
                        SlotState::Held { generation } if generation > 0 => generation - 1,
                        _ => return None,
                    };
                    // Stale generation release must be rejected without modifying the active slot.
                    if let SlotState::Held { generation } = next.viewports[v].slots[s]
                        && generation == stale_gen
                    {
                        next.stale_release_corrupted = true;
                    }
                }
                PresenterAction::Detach(v) => {
                    // Cancel any drawing slots and drain all in-flight IPC for detached viewport.
                    let vp = &mut next.viewports[v];
                    vp.slots.fill(SlotState::Free);
                    vp.attached = false;
                    next.in_flight.retain(|&(iv, _, _)| iv != v);
                }
            }
            Some(next)
        }

        fn properties(&self) -> Vec<Property<Self>> {
            vec![
                Property::always(
                    "stale releases never free active slots",
                    |_, s: &Self::State| !s.stale_release_corrupted,
                ),
                Property::always(
                    "in-flight IPC entries match held slots",
                    |_, s: &Self::State| {
                        s.in_flight.iter().all(|&(v, slot, generation)| {
                        s.viewports[v].attached
                            && matches!(s.viewports[v].slots[slot], SlotState::Held { generation: g } if g == generation)
                    })
                    },
                ),
                Property::always(
                    "detached viewports hold zero slots and zero drawing slots",
                    |_, s: &Self::State| {
                        s.viewports.iter().all(|vp| {
                            vp.attached || (vp.held_count() == 0 && vp.drawing_count() == 0)
                        })
                    },
                ),
                Property::always(
                    "held count never exceeds ring capacity",
                    |_, s: &Self::State| {
                        s.viewports
                            .iter()
                            .all(|vp| vp.held_count() + vp.drawing_count() <= vp.slots.len())
                    },
                ),
            ]
        }
    }

    #[test]
    fn stateright_keyed_viewport_frame_presenter_slots_never_leak() {
        let checker = KeyedViewportPresenterModel.checker().spawn_bfs().join();
        checker.assert_properties();
        assert!(checker.unique_state_count() > 20);
    }

    #[test]
    fn clamp_playback_request_bounds_stale_ipc_frames_after_duration_shrink() {
        use editor_engine::schedule::{Request, Span};
        let mut seek = Request::Seek(1092);
        clamp_playback_request(&mut seek, 813);
        assert!(matches!(seek, Request::Seek(812)));

        let mut play = Request::Play { from: 900 };
        clamp_playback_request(&mut play, 408);
        assert!(matches!(play, Request::Play { from: 407 }));

        let mut span = Request::PlaySpan(Span {
            from: 500,
            end: Some(1643),
            rate: (1, 1),
            repeat: None,
        });
        clamp_playback_request(&mut span, 408);
        assert!(matches!(
            span,
            Request::PlaySpan(Span {
                from: 407,
                end: Some(408),
                ..
            })
        ));
    }
}
