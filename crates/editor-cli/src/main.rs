#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

mod apply_summary;
mod apply_worker;
mod audio;
mod captions;
mod catalog;
mod interchange;
mod media;
mod render;
mod resolve;
mod resources;
mod scenes;

use editor_core::commands::{Command, SessionDelta, SessionError};
use editor_core::compose::SceneLookups;
use editor_core::project::Project;
use editor_core::project::io::ParsedProjectDocument;
use editor_core::session::{ApplyTransaction, Session};
use editor_engine::beats::KnownSong;
use render::{assumption, export, frame, media_flags, render, run_render_queue};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug)]
enum CliError {
    Message(String),
    Structured(String),
}

impl From<String> for CliError {
    fn from(value: String) -> Self {
        Self::Message(value)
    }
}

impl From<&str> for CliError {
    fn from(value: &str) -> Self {
        Self::Message(value.to_owned())
    }
}

/// Stack size for CLI execution (8 MiB), guarding Windows' 1 MiB default main-thread stack
/// against deep project parsing, session command execution, wgpu, and export call stacks.
const CLI_STACK_SIZE_BYTES: usize = 8 * 1024 * 1024;

fn run_with_cli_stack<T, F>(f: F) -> T
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    match std::thread::Builder::new()
        .name("editor-cli".into())
        .stack_size(CLI_STACK_SIZE_BYTES)
        .spawn(f)
    {
        Ok(handle) => match handle.join() {
            Ok(out) => out,
            Err(payload) => std::panic::resume_unwind(payload),
        },
        Err(err) => {
            eprintln!("editor: failed to allocate 8 MiB worker stack: {err}");
            std::process::exit(1)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    run_with_cli_stack(move || run_cli(args))
}

fn number<T: std::str::FromStr>(value: Option<String>, name: &str) -> Result<Option<T>, String> {
    value
        .map(|v| {
            v.parse()
                .map_err(|_| format!("{name} wants a number, got {v:?}"))
        })
        .transpose()
}

fn run_cli(args: Vec<String>) -> ExitCode {
    if let Some(result) = catalog::help(&args) {
        return result;
    }
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let result: Result<(), CliError> = match args.first().map(String::as_str) {
        Some("search") if args.len() > 1 => {
            let query_args = if args[1] == "--" {
                &args[2..]
            } else {
                &args[1..]
            };
            if query_args.is_empty() {
                Err(CliError::from("search needs <query>"))
            } else {
                catalog::search(query_args).map_err(CliError::from)
            }
        }
        Some("catalog") => {
            catalog::run_catalog(args.iter().any(|a| a == "--json")).map_err(CliError::from)
        }
        Some("--catalog") => catalog::run_catalog(true).map_err(CliError::from),
        Some("apply-worker") => apply_worker::run().map_err(CliError::from),
        Some("apply" | "run") if args.len() >= 2 && !args[1].starts_with("--") => {
            let command_spec = flag("--command");
            let base_rev = flag("--base-revision");
            let out_path = flag("--out");
            let in_place = args.iter().any(|a| a == "--in-place");
            let summary = args.iter().any(|a| a == "--summary");
            match command_spec {
                Some(cmd_spec) => (|| -> Result<(), CliError> {
                    let parsed_base = base_rev
                        .map(|v| {
                            v.parse::<u64>().map_err(|_| {
                                CliError::from(format!(
                                    "--base-revision wants a non-negative integer, got {v:?}"
                                ))
                            })
                        })
                        .transpose()?;
                    if out_path.is_some() && in_place {
                        return Err(CliError::from(
                            "choose either --out or --in-place, not both",
                        ));
                    }
                    let out_buf = out_path.map(PathBuf::from);
                    let output_target = if in_place {
                        ApplyTarget::InPlace
                    } else if let Some(out) = out_buf.as_deref() {
                        ApplyTarget::Out(out)
                    } else {
                        ApplyTarget::DryRun
                    };
                    let (outcome, all_deltas, warnings) = apply_commands_to_file_detailed(
                        Path::new(&args[1]),
                        &cmd_spec,
                        parsed_base,
                        output_target,
                    )?;
                    let json = if summary {
                        let compact = apply_summary::summarize_apply(
                            outcome.revision,
                            outcome.written,
                            &all_deltas,
                            &warnings,
                        );
                        serde_json::to_string(&compact)
                    } else {
                        serde_json::to_string(&outcome)
                    }
                    .map_err(|e| CliError::from(format!("serialize apply result: {e}")))?;
                    println!("{json}");
                    Ok(())
                })(),
                None => Err(CliError::from("apply needs --command <json | @file | ->")),
            }
        }
        Some("template") if args.len() >= 2 => match (flag("--composition"), flag("--out")) {
            (Some(composition), Some(out)) => write_template_package(
                Path::new(&args[1]),
                &composition,
                flag("--name").as_deref().unwrap_or(&composition),
                Path::new(&out),
            )
            .map_err(CliError::from),
            _ => Err(CliError::from(
                "template needs --composition <id> and --out <file>",
            )),
        },
        Some("probe") if args.get(1).is_some_and(|a| a == "--record") && args.len() == 3 => {
            media::record(Path::new(&args[2])).map_err(CliError::from)
        }
        Some("probe") if args.len() >= 2 => {
            media::probe(Path::new(&args[1])).map_err(CliError::from)
        }
        Some("waveform") if args.len() >= 2 => (|| -> Result<(), String> {
            let rate = flag("--rate")
                .map(|v| {
                    v.parse::<u32>()
                        .map_err(|_| format!("--rate wants integer, got {v:?}"))
                })
                .transpose()?
                .unwrap_or(500);
            audio::waveform(Path::new(&args[1]), rate)
        })()
        .map_err(CliError::from),
        Some("loudness") if args.len() >= 2 => audio::loudness(&args[1..]).map_err(CliError::from),
        Some("transcribe") if args.len() >= 2 => match flag("--out") {
            Some(out) => captions::transcribe(
                Path::new(&args[1]),
                flag("--models").map(PathBuf::from),
                flag("--runtime").map(PathBuf::from),
                &flag("--model").unwrap_or_else(|| "whisper-base".into()),
                flag("--language"),
                args.iter().any(|a| a == "--allow-over-budget"),
                Path::new(&out),
            )
            .map_err(CliError::from),
            _ => Err(CliError::from("transcribe needs --out <transcript.json>")),
        },
        Some("captions") if args.len() >= 2 => {
            match (flag("--media-id"), flag("--transcript"), flag("--out")) {
                (Some(media_id), Some(transcript), Some(out)) => captions::captions(
                    Path::new(&args[1]),
                    &media_id,
                    Path::new(&transcript),
                    flag("--format").as_deref(),
                    Path::new(&out),
                )
                .map_err(CliError::from),
                _ => Err(CliError::from(
                    "captions needs --media-id <id> --transcript <transcript.json> --out <file.srt|.vtt|.ass>",
                )),
            }
        }
        Some("subtitles") if args.len() >= 2 => match flag("--out") {
            Some(out) => captions::convert(
                Path::new(&args[1]),
                Path::new(&out),
                flag("--format").as_deref(),
            )
            .map_err(CliError::from),
            None => Err(CliError::from("subtitles needs --out <file.srt|.vtt|.ass>")),
        },
        Some("beats") if args.len() >= 2 => match (flag("--models"), flag("--runtime")) {
            (Some(models), Some(runtime)) => (|| -> Result<(), String> {
                let known = KnownSong {
                    bpm: number(flag("--bpm"), "--bpm")?,
                    first_downbeat: number(flag("--first-downbeat"), "--first-downbeat")?,
                    beats_per_bar: number(flag("--beats-per-bar"), "--beats-per-bar")?,
                };
                media::beats(
                    Path::new(&args[1]),
                    Path::new(&models),
                    Path::new(&runtime),
                    &known,
                )
            })()
            .map_err(CliError::from),
            _ => Err(CliError::from(
                "beats needs --models <dir> and --runtime <ONNX Runtime library>",
            )),
        },
        Some("thumbnail") if args.len() >= 2 => match (flag("--at"), flag("--out")) {
            (Some(at), Some(out)) => (|| -> Result<(), String> {
                let at_s = at
                    .parse::<f64>()
                    .map_err(|_| format!("--at wants seconds, got {at:?}"))?;
                let width = flag("--width")
                    .map(|v| {
                        v.parse::<u32>()
                            .map_err(|_| format!("--width wants pixels, got {v:?}"))
                    })
                    .transpose()?
                    .unwrap_or(320);
                let height = flag("--height")
                    .map(|v| {
                        v.parse::<u32>()
                            .map_err(|_| format!("--height wants pixels, got {v:?}"))
                    })
                    .transpose()?
                    .unwrap_or(180);
                media::thumbnail(
                    Path::new(&args[1]),
                    at_s,
                    width,
                    height,
                    &PathBuf::from(out),
                )
            })()
            .map_err(CliError::from),
            _ => Err(CliError::from(
                "thumbnail needs --at <seconds> and --out <file.png>",
            )),
        },
        Some("filmstrip") if args.len() >= 2 => match flag("--out-dir") {
            Some(out_dir) => (|| -> Result<(), String> {
                let count = flag("--count")
                    .map(|v| {
                        v.parse::<usize>()
                            .map_err(|_| format!("--count wants integer, got {v:?}"))
                    })
                    .transpose()?
                    .unwrap_or(10);
                let width = flag("--width")
                    .map(|v| {
                        v.parse::<u32>()
                            .map_err(|_| format!("--width wants pixels, got {v:?}"))
                    })
                    .transpose()?
                    .unwrap_or(160);
                let height = flag("--height")
                    .map(|v| {
                        v.parse::<u32>()
                            .map_err(|_| format!("--height wants pixels, got {v:?}"))
                    })
                    .transpose()?
                    .unwrap_or(90);
                media::filmstrip(
                    Path::new(&args[1]),
                    Path::new(&out_dir),
                    count,
                    width,
                    height,
                )
            })()
            .map_err(CliError::from),
            None => Err(CliError::from("filmstrip needs --out-dir <dir>")),
        },
        Some("scenes") if args.len() >= 2 => scenes::run(&args[1..]).map_err(CliError::from),
        Some("proxy") if args.len() >= 2 => match flag("--out") {
            Some(out) => (|| -> Result<(), String> {
                let max_width = flag("--max-width")
                    .map(|v| {
                        v.parse::<u32>()
                            .map_err(|_| format!("--max-width wants pixels, got {v:?}"))
                    })
                    .transpose()?;
                let max_height = flag("--max-height")
                    .map(|v| {
                        v.parse::<u32>()
                            .map_err(|_| format!("--max-height wants pixels, got {v:?}"))
                    })
                    .transpose()?;
                let bit_rate = flag("--bitrate")
                    .map(|v| {
                        v.parse::<i64>()
                            .map_err(|_| format!("--bitrate wants bps, got {v:?}"))
                    })
                    .transpose()?;
                let gop_size = flag("--gop")
                    .map(|v| {
                        v.parse::<i32>()
                            .map_err(|_| format!("--gop wants frames, got {v:?}"))
                    })
                    .transpose()?;
                media::proxy(
                    Path::new(&args[1]),
                    &PathBuf::from(out),
                    max_width,
                    max_height,
                    bit_rate,
                    gop_size,
                )
            })()
            .map_err(CliError::from),
            None => Err(CliError::from("proxy needs --out <file.mp4>")),
        },
        Some("frame") if args.len() >= 2 => match (flag("--at"), flag("--out")) {
            (Some(at), Some(out)) => match (
                at.parse::<f64>(),
                assumption(flag("--assume-transfer").as_deref()),
            ) {
                (Ok(at), Ok(assume)) => frame(
                    Path::new(&args[1]),
                    at,
                    &PathBuf::from(out),
                    assume,
                    flag("--reading").as_deref() == Some("scene"),
                )
                .map_err(CliError::from),
                (Err(_), _) => Err(CliError::from(format!("--at wants seconds, got {at:?}"))),
                (_, Err(e)) => Err(CliError::from(e)),
            },
            _ => Err(CliError::from(
                "frame needs --at <seconds> and --out <file.png>",
            )),
        },
        Some("render") if args.len() >= 2 => match (flag("--frame"), flag("--out")) {
            (Some(n), Some(out)) => (|| -> Result<(), String> {
                let frame = n
                    .parse::<i64>()
                    .map_err(|_| format!("--frame wants a whole frame, got {n:?}"))?;
                let omit_guide = args.iter().any(|a| a == "--export");
                let cache_dir = flag("--cache-dir").map(PathBuf::from);
                let cache_quota_mb = flag("--cache-quota-mb")
                    .map(|v| {
                        v.parse::<u64>()
                            .map_err(|_| format!("--cache-quota-mb wants MB integer, got {v:?}"))
                    })
                    .transpose()?;
                let media = media_flags(&args)?;
                render(
                    Path::new(&args[1]),
                    frame,
                    &PathBuf::from(out),
                    &media,
                    omit_guide,
                    cache_dir.as_deref(),
                    cache_quota_mb,
                )
            })()
            .map_err(CliError::from),
            _ => Err(CliError::from(
                "render needs --frame <n> and --out <file.png>",
            )),
        },
        Some("export") if args.len() >= 2 => match flag("--out") {
            Some(out) => {
                let number = |name: &str, fallback: Option<f64>| -> Result<Option<f64>, String> {
                    match flag(name) {
                        Some(v) => v
                            .parse::<f64>()
                            .map(Some)
                            .map_err(|_| format!("{name} wants a number, got {v:?}")),
                        None => Ok(fallback),
                    }
                };
                (|| {
                    let from = number("--from", Some(0.0))?.unwrap_or(0.0) as i64;
                    let to = number("--to", None)?.map(|t| t as i64);
                    let bpp = number("--bits-per-pixel", Some(0.3))?.unwrap_or(0.3);
                    let scale = number("--scale", None)?;
                    let width = number("--width", None)?.map(|v| v as u32);
                    let height = number("--height", None)?.map(|v| v as u32);
                    let bit_rate = number("--bitrate", None)?.map(|v| v.round() as i64);
                    let audio_bit_rate = number("--audio-bitrate", None)?.map(|v| v.round() as i64);
                    let codec = flag("--codec");
                    let audio_codec = flag("--audio-codec");
                    let alpha = flag("--alpha");
                    let hdr = flag("--hdr");
                    let no_edit_list = args.iter().any(|a| a == "--no-edit-list");
                    let media = media_flags(&args)?;
                    export(
                        Path::new(&args[1]),
                        &PathBuf::from(out),
                        &media,
                        from,
                        to,
                        bpp,
                        scale,
                        width,
                        height,
                        bit_rate,
                        audio_bit_rate,
                        codec.as_deref(),
                        audio_codec.as_deref(),
                        alpha.as_deref(),
                        hdr.as_deref(),
                        no_edit_list,
                    )
                })()
                .map_err(CliError::from)
            }
            None => Err(CliError::from(
                "export needs --out <file.mp4|.mov|.webm|sequence-dir>",
            )),
        },
        Some("interchange") => interchange::run(&args[1..]).map_err(CliError::from),
        Some("render-queue") => run_render_queue(&args[1..]).map_err(CliError::from),
        _ => Err(CliError::from(catalog::usage())),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(CliError::Structured(json)) => {
            eprintln!("{json}");
            ExitCode::FAILURE
        }
        Err(CliError::Message(e)) => {
            eprintln!("editor: {e}");
            ExitCode::FAILURE
        }
    }
}

fn json_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ApplyTarget<'a> {
    DryRun,
    InPlace,
    Out(&'a Path),
}

impl<'a> ApplyTarget<'a> {
    fn as_path(self, project_file: &'a Path) -> Option<&'a Path> {
        match self {
            Self::DryRun => None,
            Self::InPlace => Some(project_file),
            Self::Out(p) => Some(p),
        }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ApplyResult {
    revision: u64,
    delta: SessionDelta,
    #[serde(skip_serializing_if = "Option::is_none")]
    deltas: Option<Vec<SessionDelta>>,
    written: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
}

fn structured_session_error(err: SessionError) -> CliError {
    let message = err.to_string();
    match serde_json::to_value(&err) {
        Ok(mut val) => {
            if let Some(obj) = val.as_object_mut() {
                obj.insert("message".into(), serde_json::Value::String(message.clone()));
            }
            CliError::Structured(val.to_string())
        }
        Err(_) => CliError::Message(message),
    }
}

fn structured_session_error_with_hint(
    err: SessionError,
    id_refs: &[resolve::ScopedIdRef],
    project: &Project,
) -> CliError {
    match resolve::format_session_error_json(err, id_refs, project) {
        Ok(json) => CliError::Structured(json),
        Err(msg) => CliError::Message(msg),
    }
}

fn structured_parse_error(reason: String) -> CliError {
    structured_session_error(SessionError::Parse { reason })
}

/// Writes a Motion Graphics Template package of `composition` (it, the compositions it nests and
/// their media), which `importTemplatePackage` adds to another project.
fn write_template_package(
    project_path: &Path,
    composition: &str,
    name: &str,
    out: &Path,
) -> Result<(), String> {
    let text = std::fs::read_to_string(project_path)
        .map_err(|e| format!("read {}: {e}", project_path.display()))?;
    let project = Project::parse(&text).map_err(|e| e.0)?;
    let package = editor_core::project::io::template_package_to_json(&project, composition, name)
        .map_err(|e| e.0)?;
    std::fs::write(out, package).map_err(|e| format!("write {}: {e}", out.display()))?;
    println!("{}", out.display());
    Ok(())
}

fn read_command_spec(spec: &str) -> Result<String, CliError> {
    if spec == "-" {
        std::io::read_to_string(std::io::stdin().lock())
            .map_err(|e| CliError::from(format!("read command from stdin: {e}")))
    } else if let Some(file_path) = spec.strip_prefix('@') {
        std::fs::read_to_string(file_path)
            .map_err(|e| CliError::from(format!("read command file {file_path}: {e}")))
    } else {
        Ok(spec.to_owned())
    }
}

#[cfg(test)]
fn apply_commands_to_file(
    project_file: &Path,
    command_spec: &str,
    base_revision: Option<u64>,
    target: ApplyTarget<'_>,
) -> Result<ApplyResult, CliError> {
    apply_commands_to_file_detailed(project_file, command_spec, base_revision, target)
        .map(|(outcome, _, _)| outcome)
}

pub(crate) fn parse_command_items(
    cmd_val: serde_json::Value,
) -> Result<(Vec<serde_json::Value>, bool), CliError> {
    match cmd_val {
        serde_json::Value::Array(arr) => {
            if arr.is_empty() {
                return Err(structured_parse_error(
                    "command array must contain at least one command".into(),
                ));
            }
            Ok((arr, true))
        }
        obj @ serde_json::Value::Object(_) => Ok((vec![obj], false)),
        _ => Err(structured_parse_error(
            "--command expects a JSON command object or array".into(),
        )),
    }
}

pub(crate) struct ExecutedCommands {
    pub(crate) deltas: Vec<SessionDelta>,
    pub(crate) warnings: Vec<String>,
    pub(crate) txs: Vec<ApplyTransaction>,
}

pub(crate) fn execute_command_values_transactional(
    session: &mut Session,
    items: Vec<serde_json::Value>,
    base_revision: Option<u64>,
    project_dir: &Path,
    probe_cache: &mut resolve::MediaProbeCache,
) -> Result<ExecutedCommands, CliError> {
    let mut deltas = Vec::with_capacity(items.len());
    let mut txs = Vec::with_capacity(items.len());
    let mut cli_warnings = Vec::new();

    for (idx, item_val) in items.into_iter().enumerate() {
        let step_base = if idx == 0 {
            base_revision
        } else {
            Some(session.revision())
        };
        let resolved_val = match resolve::resolve_project_command_json(
            item_val,
            session.project(),
            project_dir,
            probe_cache,
            &mut cli_warnings,
        ) {
            Ok(v) => v,
            Err(err) => {
                for tx in txs.into_iter().rev() {
                    session.rollback_apply(tx);
                }
                return Err(structured_session_error(err));
            }
        };
        let cmd: Command = match serde_json::from_value(
            editor_core::commands::normalize_command_json(resolved_val),
        ) {
            Ok(c) => c,
            Err(e) => {
                for tx in txs.into_iter().rev() {
                    session.rollback_apply(tx);
                }
                return Err(structured_parse_error(format!("invalid command: {e}")));
            }
        };
        let id_refs = resolve::command_id_refs(&cmd);
        if let Err(err) = validate_cli_command_ocio_pre(&cmd) {
            for tx in txs.into_iter().rev() {
                session.rollback_apply(tx);
            }
            return Err(err);
        }
        let may_change_cm = cli_command_may_change_color_management(&cmd);
        let prev_cm = may_change_cm
            .then(|| session.project().color_management.clone())
            .flatten();
        let (delta, tx) =
            match session.apply_transactional_with_lookups(cmd, step_base, SceneLookups::default())
            {
                Ok(res) => res,
                Err(err) => {
                    let formatted_err =
                        structured_session_error_with_hint(err, &id_refs, session.project());
                    for prev_tx in txs.into_iter().rev() {
                        session.rollback_apply(prev_tx);
                    }
                    return Err(formatted_err);
                }
            };
        if may_change_cm
            && let Some(settings) = &session.project().color_management
            && prev_cm.as_ref() != Some(settings)
            && let Err(reason) = settings
                .check()
                .and_then(|()| editor_engine::color_kit::check_settings(settings))
        {
            session.rollback_apply(tx);
            for prev_tx in txs.into_iter().rev() {
                session.rollback_apply(prev_tx);
            }
            return Err(structured_session_error(
                editor_core::commands::SessionError::Invalid { reason },
            ));
        }
        deltas.push(delta);
        txs.push(tx);
    }

    Ok(ExecutedCommands {
        deltas,
        warnings: cli_warnings,
        txs,
    })
}

fn apply_commands_to_file_detailed(
    project_file: &Path,
    command_spec: &str,
    base_revision: Option<u64>,
    target: ApplyTarget<'_>,
) -> Result<(ApplyResult, Vec<SessionDelta>, Vec<String>), CliError> {
    let _lock = match target {
        ApplyTarget::InPlace => {
            Some(editor_engine::api::acquire_project_lock(project_file).map_err(CliError::from)?)
        }
        ApplyTarget::DryRun | ApplyTarget::Out(_) => None,
    };
    let raw_project = std::fs::read_to_string(project_file)
        .map_err(|e| CliError::from(format!("{}: {e}", project_file.display())))?;
    let parsed_doc =
        ParsedProjectDocument::parse(&raw_project).map_err(|e| structured_parse_error(e.0))?;
    let initial_revision = parsed_doc.revision().unwrap_or(1);
    let mut session = Session::from_parsed_document(&parsed_doc, initial_revision)
        .map_err(structured_session_error)?;

    let raw_command = read_command_spec(command_spec)?;
    let cmd_val: serde_json::Value = serde_json::from_str(&raw_command)
        .map_err(|e| structured_parse_error(format!("command is not JSON: {e}")))?;
    let (items, is_batch) = parse_command_items(cmd_val)?;

    let project_dir = project_file.parent().unwrap_or_else(|| Path::new("."));
    let mut probe_cache = resolve::MediaProbeCache::default();
    let executed = execute_command_values_transactional(
        &mut session,
        items,
        base_revision,
        project_dir,
        &mut probe_cache,
    )?;
    let deltas = executed.deltas;
    let cli_warnings = executed.warnings;

    let formatted = session
        .saved_project_json_with_prior(Some(&parsed_doc), None)
        .map_err(structured_session_error)?;

    let dest = target.as_path(project_file);
    if let Some(path) = dest {
        editor_engine::api::atomic_write(path, formatted.as_bytes()).map_err(CliError::from)?;
    }

    let last_delta = deltas
        .last()
        .cloned()
        .ok_or_else(|| CliError::from("no commands executed"))?;
    let mut project_warnings = session.project().warnings.clone();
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
    let result = ApplyResult {
        revision: session.revision(),
        delta: last_delta,
        deltas: if is_batch { Some(deltas.clone()) } else { None },
        written: dest.is_some(),
        warnings: all_warnings,
    };
    Ok((result, deltas, project_warnings))
}

fn validate_cli_command_ocio_pre(cmd: &Command) -> Result<(), CliError> {
    match cmd {
        Command::SetProjectMetadata {
            color_management: Some(Some(settings)),
            ..
        } => settings
            .check()
            .and_then(|()| editor_engine::color_kit::check_settings(settings))
            .map_err(|reason| {
                structured_session_error(editor_core::commands::SessionError::Invalid { reason })
            }),
        Command::Batch { commands, .. } => {
            for sub in commands {
                validate_cli_command_ocio_pre(sub)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn cli_command_may_change_color_management(cmd: &Command) -> bool {
    match cmd {
        Command::SetProjectMetadata {
            color_management: Some(_),
            ..
        } => true,
        Command::Batch { commands, .. } => {
            commands.iter().any(cli_command_may_change_color_management)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
