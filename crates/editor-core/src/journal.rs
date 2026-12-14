use serde::{Deserialize, Serialize};

use crate::commands::{Command, SessionError};
use crate::project::SCHEMA_VERSION;
use crate::session::Session;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalHeader {
    pub schema_version: String,
    pub base_revision: u64,
    pub base_project_json: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalEntry {
    pub seq: u64,
    pub base_revision: Option<u64>,
    pub command: Command,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DecodedJournal {
    pub header: JournalHeader,
    pub entries: Vec<JournalEntry>,
    pub records: Vec<JournalAction>,
    pub ignored_truncated_tail: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PrefixDecodedJournal {
    pub decoded: DecodedJournal,
    pub stopped_at_corrupt_line: bool,
    pub corrupt_line_index: Option<usize>,
    pub corrupt_reason: Option<String>,
    pub dropped_lines: usize,
}

#[derive(Clone, Debug)]
pub struct PrefixRecoveryResult {
    pub session: Session,
    pub decoded: DecodedJournal,
    pub applied_records: usize,
    pub partial: bool,
    pub corruption_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalHistoryStep {
    pub seq: u64,
    pub composition_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalSnapshot {
    pub seq: u64,
    pub revision: u64,
    pub project_json: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum JournalAction {
    Entry(Box<JournalEntry>),
    Undo(JournalHistoryStep),
    Redo(JournalHistoryStep),
    Snapshot(JournalSnapshot),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum JournalRecord {
    Header(JournalHeader),
    Entry(Box<JournalEntry>),
    Undo(JournalHistoryStep),
    Redo(JournalHistoryStep),
    Snapshot(JournalSnapshot),
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn frame_line(rec: &JournalRecord) -> Result<String, SessionError> {
    let json = serde_json::to_string(rec).map_err(|e| SessionError::Parse {
        reason: format!("serialize journal record: {e}"),
    })?;
    let sum = fnv1a_64(json.as_bytes());
    Ok(format!("{sum:016x}\t{json}\n"))
}

pub fn encode_header(
    base_revision: u64,
    base_project_json: String,
) -> Result<String, SessionError> {
    frame_line(&JournalRecord::Header(JournalHeader {
        schema_version: SCHEMA_VERSION.to_owned(),
        base_revision,
        base_project_json,
    }))
}

pub fn encode_entry(
    seq: u64,
    base_revision: Option<u64>,
    command: Command,
) -> Result<String, SessionError> {
    frame_line(&JournalRecord::Entry(Box::new(JournalEntry {
        seq,
        base_revision,
        command,
    })))
}

pub fn encode_undo(seq: u64, composition_id: Option<&str>) -> Result<String, SessionError> {
    frame_line(&JournalRecord::Undo(JournalHistoryStep {
        seq,
        composition_id: composition_id.map(str::to_owned),
    }))
}

pub fn encode_redo(seq: u64, composition_id: Option<&str>) -> Result<String, SessionError> {
    frame_line(&JournalRecord::Redo(JournalHistoryStep {
        seq,
        composition_id: composition_id.map(str::to_owned),
    }))
}

pub fn encode_snapshot(
    seq: u64,
    revision: u64,
    project_json: String,
) -> Result<String, SessionError> {
    frame_line(&JournalRecord::Snapshot(JournalSnapshot {
        seq,
        revision,
        project_json,
    }))
}

pub fn encode_clean_journal(decoded: &DecodedJournal) -> Result<String, SessionError> {
    let mut out = encode_header(
        decoded.header.base_revision,
        decoded.header.base_project_json.clone(),
    )?;
    for rec in &decoded.records {
        let line = match rec {
            JournalAction::Entry(e) => encode_entry(e.seq, e.base_revision, e.command.clone())?,
            JournalAction::Undo(u) => encode_undo(u.seq, u.composition_id.as_deref())?,
            JournalAction::Redo(r) => encode_redo(r.seq, r.composition_id.as_deref())?,
            JournalAction::Snapshot(s) => {
                encode_snapshot(s.seq, s.revision, s.project_json.clone())?
            }
        };
        out.push_str(&line);
    }
    Ok(out)
}

pub fn decode_journal(text: &str) -> Result<DecodedJournal, SessionError> {
    let mut lines = text.lines();
    let first = lines.next().ok_or_else(|| SessionError::Parse {
        reason: "empty journal".into(),
    })?;
    let header_rec = parse_checked_line(first)?;
    let JournalRecord::Header(header) = header_rec else {
        return Err(SessionError::Parse {
            reason: "journal missing leading header record".into(),
        });
    };
    if header.schema_version != SCHEMA_VERSION {
        return Err(SessionError::Parse {
            reason: format!("unsupported journal schema `{}`", header.schema_version),
        });
    }

    let raw_tail: Vec<&str> = lines.filter(|l| !l.trim().is_empty()).collect();
    let mut entries = Vec::with_capacity(raw_tail.len());
    let mut records = Vec::with_capacity(raw_tail.len());
    let mut ignored_truncated_tail = false;

    for (idx, line) in raw_tail.iter().enumerate() {
        let is_last = idx + 1 == raw_tail.len();
        match parse_checked_line(line) {
            Ok(JournalRecord::Entry(entry)) => {
                records.push(JournalAction::Entry(entry.clone()));
                entries.push(*entry);
            }
            Ok(JournalRecord::Undo(step)) => records.push(JournalAction::Undo(step)),
            Ok(JournalRecord::Redo(step)) => records.push(JournalAction::Redo(step)),
            Ok(JournalRecord::Snapshot(snap)) => records.push(JournalAction::Snapshot(snap)),
            Ok(JournalRecord::Header(_)) => {
                return Err(SessionError::Parse {
                    reason: format!("unexpected header record at entry {idx}"),
                });
            }
            Err(_) if is_last => {
                ignored_truncated_tail = true;
            }
            Err(e) => return Err(e),
        }
    }

    Ok(DecodedJournal {
        header,
        entries,
        records,
        ignored_truncated_tail,
    })
}

pub fn decode_journal_bytes(bytes: &[u8]) -> Result<DecodedJournal, SessionError> {
    match std::str::from_utf8(bytes) {
        Ok(text) => decode_journal(text),
        Err(utf8_err) => {
            let valid_up_to = utf8_err.valid_up_to();
            // Only tolerate an invalid UTF-8 byte sequence if it lies in the final truncated line
            // (no newline after it); corruption in an earlier record remains a parse error.
            if bytes[valid_up_to..].contains(&b'\n') {
                return Err(SessionError::Parse {
                    reason: format!("invalid UTF-8 in journal: {utf8_err}"),
                });
            }
            let valid_prefix =
                std::str::from_utf8(&bytes[..valid_up_to]).map_err(|e| SessionError::Parse {
                    reason: format!("invalid UTF-8 prefix in journal: {e}"),
                })?;
            let Some(last_nl) = valid_prefix.rfind('\n') else {
                return Err(SessionError::Parse {
                    reason: format!("invalid UTF-8 in journal header: {utf8_err}"),
                });
            };
            let mut decoded = decode_journal(&valid_prefix[..=last_nl])?;
            decoded.ignored_truncated_tail = true;
            Ok(decoded)
        }
    }
}

pub fn replay_from_offset(
    header: &JournalHeader,
    entries: &[JournalEntry],
    entry_count: usize,
) -> Result<Session, SessionError> {
    let mut session = Session::from_json(&header.base_project_json, header.base_revision)?;
    let prefix = entry_count.min(entries.len());
    for entry in &entries[..prefix] {
        session.apply(entry.command.clone(), entry.base_revision)?;
    }
    Ok(session)
}

fn replay_decoded(decoded: &DecodedJournal) -> Result<Session, SessionError> {
    let mut session = Session::from_json(
        &decoded.header.base_project_json,
        decoded.header.base_revision,
    )?;
    for rec in &decoded.records {
        match rec {
            JournalAction::Entry(entry) => {
                session.apply(entry.command.clone(), entry.base_revision)?;
            }
            JournalAction::Undo(step) => {
                session.undo(step.composition_id.as_deref())?;
            }
            JournalAction::Redo(step) => {
                session.redo(step.composition_id.as_deref())?;
            }
            JournalAction::Snapshot(snap) => {
                session = Session::from_json(&snap.project_json, snap.revision)?;
            }
        }
    }
    Ok(session)
}

pub fn recover_journal(text: &str) -> Result<Session, SessionError> {
    let decoded = decode_journal(text)?;
    replay_decoded(&decoded)
}

pub fn recover_journal_bytes(bytes: &[u8]) -> Result<Session, SessionError> {
    let decoded = decode_journal_bytes(bytes)?;
    replay_decoded(&decoded)
}

pub fn decode_journal_prefix_bytes(bytes: &[u8]) -> Result<PrefixDecodedJournal, SessionError> {
    if bytes.is_empty() {
        return Err(SessionError::Parse {
            reason: "empty journal".into(),
        });
    }
    let mut raw_lines = bytes.split(|&b| b == b'\n');
    let first_raw = raw_lines.next().ok_or_else(|| SessionError::Parse {
        reason: "empty journal".into(),
    })?;
    let first_trimmed = first_raw.strip_suffix(b"\r").unwrap_or(first_raw);
    let first = std::str::from_utf8(first_trimmed).map_err(|e| SessionError::Parse {
        reason: format!("invalid UTF-8 in journal header: {e}"),
    })?;
    let header_rec = parse_checked_line(first)?;
    let JournalRecord::Header(header) = header_rec else {
        return Err(SessionError::Parse {
            reason: "journal missing leading header record".into(),
        });
    };
    if header.schema_version != SCHEMA_VERSION {
        return Err(SessionError::Parse {
            reason: format!("unsupported journal schema `{}`", header.schema_version),
        });
    }

    let raw_tail: Vec<&[u8]> = raw_lines
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
        .filter(|l| !l.iter().all(u8::is_ascii_whitespace))
        .collect();
    let mut entries = Vec::with_capacity(raw_tail.len());
    let mut records = Vec::with_capacity(raw_tail.len());
    let mut stopped_at_corrupt_line = false;
    let mut corrupt_line_index = None;
    let mut corrupt_reason = None;
    let mut dropped_lines = 0usize;

    for (idx, raw) in raw_tail.iter().enumerate() {
        let record_num = idx + 1;
        let line = match std::str::from_utf8(raw) {
            Ok(text) => text,
            Err(utf8_err) => {
                stopped_at_corrupt_line = true;
                corrupt_line_index = Some(record_num);
                corrupt_reason = Some(format!(
                    "invalid UTF-8 at journal record {record_num}: {utf8_err}"
                ));
                dropped_lines = raw_tail.len() - idx;
                break;
            }
        };
        match parse_checked_line(line) {
            Ok(JournalRecord::Entry(entry)) => {
                records.push(JournalAction::Entry(entry.clone()));
                entries.push(*entry);
            }
            Ok(JournalRecord::Undo(step)) => records.push(JournalAction::Undo(step)),
            Ok(JournalRecord::Redo(step)) => records.push(JournalAction::Redo(step)),
            Ok(JournalRecord::Snapshot(snap)) => records.push(JournalAction::Snapshot(snap)),
            Ok(JournalRecord::Header(_)) => {
                stopped_at_corrupt_line = true;
                corrupt_line_index = Some(record_num);
                corrupt_reason = Some(format!("unexpected header record at entry {idx}"));
                dropped_lines = raw_tail.len() - idx;
                break;
            }
            Err(err) => {
                stopped_at_corrupt_line = true;
                corrupt_line_index = Some(record_num);
                corrupt_reason = Some(format!("corrupt journal record {record_num}: {err}"));
                dropped_lines = raw_tail.len() - idx;
                break;
            }
        }
    }

    Ok(PrefixDecodedJournal {
        decoded: DecodedJournal {
            header,
            entries,
            records,
            ignored_truncated_tail: stopped_at_corrupt_line,
        },
        stopped_at_corrupt_line,
        corrupt_line_index,
        corrupt_reason,
        dropped_lines,
    })
}

pub fn recover_journal_prefix_bytes(bytes: &[u8]) -> Result<PrefixRecoveryResult, SessionError> {
    let mut prefix = decode_journal_prefix_bytes(bytes)?;
    let mut session = Session::from_json(
        &prefix.decoded.header.base_project_json,
        prefix.decoded.header.base_revision,
    )?;
    let mut applied = 0usize;
    let mut replay_failure: Option<String> = None;

    for (idx, rec) in prefix.decoded.records.iter().enumerate() {
        let step_res: Result<(), SessionError> = match rec {
            JournalAction::Entry(entry) => session
                .apply(entry.command.clone(), entry.base_revision)
                .map(|_| ()),
            JournalAction::Undo(step) => session.undo(step.composition_id.as_deref()).map(|_| ()),
            JournalAction::Redo(step) => session.redo(step.composition_id.as_deref()).map(|_| ()),
            JournalAction::Snapshot(snap) => {
                match Session::from_json(&snap.project_json, snap.revision) {
                    Ok(next) => {
                        session = next;
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            }
        };
        if let Err(err) = step_res {
            replay_failure = Some(format!("replay failed at record {}: {err}", idx + 1));
            break;
        }
        applied += 1;
    }

    if replay_failure.is_some() {
        prefix.decoded.records.truncate(applied);
        prefix.decoded.entries = prefix
            .decoded
            .records
            .iter()
            .filter_map(|rec| match rec {
                JournalAction::Entry(entry) => Some((**entry).clone()),
                _ => None,
            })
            .collect();
        prefix.decoded.ignored_truncated_tail = true;
    }

    let partial = prefix.stopped_at_corrupt_line || replay_failure.is_some();
    let corruption_reason = replay_failure.or(prefix.corrupt_reason);
    Ok(PrefixRecoveryResult {
        session,
        decoded: prefix.decoded,
        applied_records: applied,
        partial,
        corruption_reason,
    })
}

fn parse_checked_line(line: &str) -> Result<JournalRecord, SessionError> {
    let Some((hex_sum, json)) = line.split_once('\t') else {
        return Err(SessionError::Parse {
            reason: "corrupt journal framing (missing checksum delimiter)".into(),
        });
    };
    let expected = u64::from_str_radix(hex_sum.trim(), 16).map_err(|_| SessionError::Parse {
        reason: "corrupt journal checksum hex".into(),
    })?;
    let actual = fnv1a_64(json.as_bytes());
    if actual != expected {
        return Err(SessionError::Parse {
            reason: "journal checksum mismatch".into(),
        });
    }
    serde_json::from_str(json).map_err(|e| SessionError::Parse {
        reason: format!("invalid journal JSON payload: {e}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_base_json() -> String {
        r##"{
            "schemaVersion": "2.1",
            "id": "j-prefix",
            "name": "Prefix",
            "metadata": { "width": 1280, "height": 720, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                "items": [{ "id": "s0", "trackId": "t0", "from": 0, "durationInFrames": 30, "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff" }],
                "transitions": [], "keyframes": [], "compositions": []
            }
        }"##
        .to_owned()
    }

    #[test]
    fn decode_and_recover_prefix_handles_internal_corrupt_line_and_bad_utf8() {
        let base = sample_base_json();
        let header = encode_header(1, base).expect("header");
        let e1 = encode_entry(
            1,
            Some(1),
            Command::SetProjectMetadata {
                width: Some(1920),
                height: None,
                fps: None,
                background: None,
                master_bus_db: None,
                working_format: None,
                color_management: None,
            },
        )
        .expect("e1");
        let e2 = encode_entry(
            2,
            Some(2),
            Command::SetGuide {
                composition_id: None,
                item_id: "s0".into(),
                is_guide: true,
            },
        )
        .expect("e2");
        let e3 = encode_entry(
            3,
            Some(3),
            Command::SetProjectMetadata {
                width: Some(3840),
                height: None,
                fps: None,
                background: None,
                master_bus_db: None,
                working_format: None,
                color_management: None,
            },
        )
        .expect("e3");

        let mut raw = Vec::new();
        raw.extend_from_slice(header.as_bytes());
        raw.extend_from_slice(e1.as_bytes());
        raw.extend_from_slice(b"0000000000000000\t{\"kind\":\"entry\",\"broken\":true}\n");
        raw.extend_from_slice(e2.as_bytes());
        raw.extend_from_slice(e3.as_bytes());

        assert!(decode_journal_bytes(&raw).is_err());

        let prefix = decode_journal_prefix_bytes(&raw).expect("prefix decode");
        assert!(prefix.stopped_at_corrupt_line);
        assert_eq!(prefix.corrupt_line_index, Some(2));
        assert_eq!(prefix.dropped_lines, 3);
        assert_eq!(prefix.decoded.records.len(), 1);
        assert!(prefix.decoded.ignored_truncated_tail);

        let recovered = recover_journal_prefix_bytes(&raw).expect("prefix recover");
        assert!(recovered.partial);
        assert_eq!(recovered.applied_records, 1);
        assert!(recovered.corruption_reason.is_some());
        assert_eq!(recovered.session.project().width, 1920);
        assert!(!recovered.session.project().timeline.layers()[0].is_guide);

        let mut raw_utf8 = Vec::new();
        raw_utf8.extend_from_slice(header.as_bytes());
        raw_utf8.extend_from_slice(e1.as_bytes());
        raw_utf8.extend_from_slice(b"deadbeef\tbad");
        raw_utf8.push(0xff);
        raw_utf8.push(b'\n');
        raw_utf8.extend_from_slice(e2.as_bytes());
        let recovered_utf8 = recover_journal_prefix_bytes(&raw_utf8).expect("utf8 prefix recover");
        assert!(recovered_utf8.partial);
        assert_eq!(recovered_utf8.applied_records, 1);
        assert_eq!(recovered_utf8.session.project().width, 1920);
    }

    #[test]
    fn recover_prefix_stops_before_replay_failing_record() {
        let base = sample_base_json();
        let header = encode_header(1, base).expect("header");
        let e1 = encode_entry(
            1,
            Some(1),
            Command::SetProjectMetadata {
                width: Some(1920),
                height: None,
                fps: None,
                background: None,
                master_bus_db: None,
                working_format: None,
                color_management: None,
            },
        )
        .expect("e1");
        let bad_replay = encode_entry(
            2,
            Some(2),
            Command::SetGuide {
                composition_id: None,
                item_id: "does-not-exist".into(),
                is_guide: true,
            },
        )
        .expect("bad replay");
        let raw = format!("{header}{e1}{bad_replay}");

        let recovered = recover_journal_prefix_bytes(raw.as_bytes()).expect("prefix recover");
        assert!(recovered.partial);
        assert_eq!(recovered.applied_records, 1);
        assert_eq!(recovered.decoded.records.len(), 1);
        assert_eq!(recovered.decoded.entries.len(), 1);
        assert_eq!(recovered.session.project().width, 1920);
        assert!(
            recovered
                .corruption_reason
                .as_deref()
                .is_some_and(|r| r.contains("replay failed at record 2"))
        );
    }
}
