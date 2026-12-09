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
    pub ignored_truncated_tail: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum JournalRecord {
    Header(JournalHeader),
    Entry(JournalEntry),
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
    frame_line(&JournalRecord::Entry(JournalEntry {
        seq,
        base_revision,
        command,
    }))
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
    let mut ignored_truncated_tail = false;

    for (idx, line) in raw_tail.iter().enumerate() {
        let is_last = idx + 1 == raw_tail.len();
        match parse_checked_line(line) {
            Ok(JournalRecord::Entry(entry)) => entries.push(entry),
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
        ignored_truncated_tail,
    })
}

pub fn replay_from_offset(
    header: &JournalHeader,
    entries: &[JournalEntry],
    start_offset: usize,
) -> Result<Session, SessionError> {
    let mut session = Session::from_json(&header.base_project_json, header.base_revision)?;
    let prefix = start_offset.min(entries.len());
    for entry in &entries[..prefix] {
        session.apply(entry.command.clone(), entry.base_revision)?;
    }
    Ok(session)
}

pub fn recover_journal(text: &str) -> Result<Session, SessionError> {
    let decoded = decode_journal(text)?;
    replay_from_offset(&decoded.header, &decoded.entries, decoded.entries.len())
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
