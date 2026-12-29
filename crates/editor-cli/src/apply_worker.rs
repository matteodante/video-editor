use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use editor_core::project::io::ParsedProjectDocument;
use editor_core::session::Session;

use crate::{
    ApplyResult, CliError, apply_summary, execute_command_values_transactional,
    parse_command_items, resolve, structured_parse_error, structured_session_error,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DiskStamp {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

impl DiskStamp {
    fn read(path: &Path) -> std::io::Result<Self> {
        let meta = std::fs::metadata(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Ok(Self {
                len: meta.len(),
                modified: meta.modified().ok(),
                dev: meta.dev(),
                ino: meta.ino(),
            })
        }
        #[cfg(not(unix))]
        {
            Ok(Self {
                len: meta.len(),
                modified: meta.modified().ok(),
            })
        }
    }
}

struct CachedProject {
    canonical_path: PathBuf,
    stamp: DiskStamp,
    last_bytes: Vec<u8>,
    parsed_doc: ParsedProjectDocument,
    session: Session,
}

fn delta_may_prune_prior_doc(delta: &editor_core::commands::SessionDelta) -> bool {
    delta.changes.iter().any(|c| {
        matches!(
            c,
            editor_core::commands::ChangeKind::Tracks
                | editor_core::commands::ChangeKind::Composition
        )
    }) || matches!(
        delta.command.as_str(),
        "removeItem"
            | "removeItems"
            | "rippleDelete"
            | "rippleDeleteItems"
            | "removeTrack"
            | "setTracks"
            | "deleteComposition"
            | "upsertComposition"
            | "splitItems"
            | "splitClip"
            | "joinItems"
            | "insertEdit"
            | "overwriteEdit"
            | "deleteSourceRanges"
            | "flattenMulticam"
            | "createMulticamSequence"
            | "batch"
    )
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkerRequest {
    id: u64,
    project_path: String,
    command: serde_json::Value,
    #[serde(default)]
    base_revision: Option<u64>,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    summary: bool,
}

#[derive(Default)]
pub(crate) struct ApplyWorkerState {
    probe_cache: resolve::MediaProbeCache,
    cached: Option<CachedProject>,
}

impl ApplyWorkerState {
    fn handle_request_json(&mut self, line: &str) -> String {
        let req: WorkerRequest = match serde_json::from_str(line) {
            Ok(r) => r,
            Err(e) => {
                return serde_json::json!({
                    "id": 0,
                    "ok": false,
                    "error": format!("invalid worker request JSON: {e}"),
                })
                .to_string();
            }
        };
        let id = req.id;
        match self.execute_request(req) {
            Ok(result_val) => serde_json::json!({
                "id": id,
                "ok": true,
                "result": result_val,
            })
            .to_string(),
            Err(CliError::Structured(json_str)) => {
                let err_val: serde_json::Value =
                    serde_json::from_str(&json_str).unwrap_or(serde_json::Value::String(json_str));
                serde_json::json!({
                    "id": id,
                    "ok": false,
                    "error": err_val,
                })
                .to_string()
            }
            Err(CliError::Message(msg)) => serde_json::json!({
                "id": id,
                "ok": false,
                "error": msg,
            })
            .to_string(),
        }
    }

    fn execute_request(&mut self, req: WorkerRequest) -> Result<serde_json::Value, CliError> {
        let project_file = Path::new(&req.project_path);
        let _lock = if req.dry_run {
            None
        } else {
            Some(editor_engine::api::acquire_project_lock(project_file).map_err(CliError::from)?)
        };
        let canonical_path =
            std::fs::canonicalize(project_file).unwrap_or_else(|_| project_file.to_path_buf());
        let current_stamp = DiskStamp::read(project_file)
            .map_err(|e| CliError::from(format!("{}: {e}", project_file.display())))?;
        let disk_bytes = std::fs::read(project_file)
            .map_err(|e| CliError::from(format!("{}: {e}", project_file.display())))?;

        let cache_hit = self.cached.as_ref().is_some_and(|c| {
            c.canonical_path == canonical_path
                && c.stamp == current_stamp
                && c.last_bytes == disk_bytes
        });
        if !cache_hit {
            let raw_project = String::from_utf8(disk_bytes).map_err(|e| {
                CliError::from(format!("{}: invalid UTF-8: {e}", project_file.display()))
            })?;
            let parsed_doc = ParsedProjectDocument::parse(&raw_project)
                .map_err(|e| structured_parse_error(e.0))?;
            let initial_revision = parsed_doc.revision().unwrap_or(1);
            let session = Session::from_parsed_document(&parsed_doc, initial_revision)
                .map_err(structured_session_error)?;
            self.cached = Some(CachedProject {
                canonical_path,
                stamp: current_stamp,
                last_bytes: raw_project.into_bytes(),
                parsed_doc,
                session,
            });
        }

        let (items, is_batch) = parse_command_items(req.command)?;
        let project_dir = project_file.parent().unwrap_or_else(|| Path::new("."));

        let Some(cached) = self.cached.as_mut() else {
            return Err(CliError::from("missing cached worker session"));
        };
        let executed = execute_command_values_transactional(
            &mut cached.session,
            items,
            req.base_revision,
            project_dir,
            &mut self.probe_cache,
        )?;
        let deltas = executed.deltas;
        let cli_warnings = executed.warnings;
        let txs = executed.txs;

        let formatted_res = cached
            .session
            .saved_project_json_with_prior(Some(&cached.parsed_doc), None)
            .map_err(structured_session_error);
        let formatted = match formatted_res {
            Ok(f) => f,
            Err(err) => {
                for tx in txs.into_iter().rev() {
                    cached.session.rollback_apply(tx);
                }
                return Err(err);
            }
        };

        let last_delta = deltas
            .last()
            .cloned()
            .ok_or_else(|| CliError::from("no commands executed"))?;
        let mut project_warnings = cached.session.project().warnings.clone();
        for w in cli_warnings {
            if !project_warnings.contains(&w) {
                project_warnings.push(w);
            }
        }
        let mut all_warnings = Vec::new();
        for w in project_warnings
            .iter()
            .chain(deltas.iter().flat_map(|d| d.warnings.iter()))
        {
            if !all_warnings.contains(w) {
                all_warnings.push(w.clone());
            }
        }
        let next_revision = cached.session.revision();

        if req.dry_run {
            for tx in txs.into_iter().rev() {
                cached.session.rollback_apply(tx);
            }
        } else {
            if let Err(err) = editor_engine::api::atomic_write(project_file, formatted.as_bytes()) {
                for tx in txs.into_iter().rev() {
                    cached.session.rollback_apply(tx);
                }
                self.cached = None;
                return Err(CliError::from(err));
            }
            let refresh_parsed_doc = deltas.iter().any(delta_may_prune_prior_doc);
            if refresh_parsed_doc {
                match ParsedProjectDocument::parse(&formatted) {
                    Ok(doc) => cached.parsed_doc = doc,
                    Err(_) => {
                        self.cached = None;
                        // Fall through; next request reloads cleanly from disk.
                    }
                }
            }
            if let Some(cached) = self.cached.as_mut() {
                cached.last_bytes = formatted.into_bytes();
                match DiskStamp::read(project_file) {
                    Ok(new_stamp) => cached.stamp = new_stamp,
                    Err(_) => self.cached = None,
                }
            }
        }

        let outcome = ApplyResult {
            revision: next_revision,
            delta: last_delta,
            deltas: if is_batch { Some(deltas.clone()) } else { None },
            written: !req.dry_run,
            warnings: all_warnings,
        };
        if req.summary {
            let compact = apply_summary::summarize_apply(
                outcome.revision,
                outcome.written,
                &deltas,
                &project_warnings,
            );
            serde_json::to_value(&compact)
        } else {
            serde_json::to_value(&outcome)
        }
        .map_err(|e| CliError::from(format!("serialize apply result: {e}")))
    }

    #[cfg(test)]
    pub(crate) fn handle_line_for_test(&mut self, line: &str) -> String {
        self.handle_request_json(line)
    }
}

pub(crate) fn run() -> Result<(), String> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut out = stdout.lock();

    writeln!(out, r#"{{"ready":true}}"#).map_err(|e| format!("write ready: {e}"))?;
    out.flush().map_err(|e| format!("flush ready: {e}"))?;

    let mut state = ApplyWorkerState::default();
    let mut line = String::new();
    loop {
        if line.capacity() > 1_048_576 {
            line = String::new();
        } else {
            line.clear();
        }
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("read worker stdin: {e}"))?;
        if n == 0 {
            return Ok(());
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let reply = state.handle_request_json(trimmed);
        writeln!(out, "{reply}").map_err(|e| format!("write worker reply: {e}"))?;
        out.flush()
            .map_err(|e| format!("flush worker reply: {e}"))?;
    }
}
