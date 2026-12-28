use editor_core::commands::COMMAND_CATALOG;
use editor_core::session::Session;

fn catalog_effects_json() -> Vec<serde_json::Value> {
    use editor_types::property::PropertyKind;
    use std::collections::BTreeMap;

    let kind_label = |kind: PropertyKind| -> &'static str {
        match kind {
            PropertyKind::Scalar => "number",
            PropertyKind::Vec2 => "vec2",
            PropertyKind::Vec3 => "vec3",
            PropertyKind::ColorRgba => "color",
            PropertyKind::Path => "path",
            PropertyKind::Bool => "boolean",
            PropertyKind::Enum => "string",
            PropertyKind::Text => "string",
        }
    };

    let mut by_effect: BTreeMap<&'static str, Vec<serde_json::Value>> = BTreeMap::new();
    for id in editor_core::effects::all_effect_ids() {
        by_effect.entry(id).or_default();
    }
    for meta in editor_core::effects::all_param_metadata() {
        by_effect
            .entry(meta.effect_type)
            .or_default()
            .push(serde_json::json!({
                "key": meta.param_key,
                "type": kind_label(meta.kind),
                "animatable": meta.animatable,
            }));
    }

    by_effect
        .into_iter()
        .map(|(kind, params)| serde_json::json!({ "kind": kind, "params": params }))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct McpCliSubcommandMeta {
    name: &'static str,
    domain: &'static str,
    description: &'static str,
    usage: &'static str,
    example: &'static str,
    mutates_files: bool,
}

pub(super) const MCP_CLI_ALLOWLIST: &[McpCliSubcommandMeta] = &[
    McpCliSubcommandMeta {
        name: "interchange",
        example: "export project.json --out cut.otio",
        domain: "export",
        description: "Export or import OTIO, FCPXML 1.10, CMX 3600 EDL, audio-stem AAF, or After Effects ExtendScript JSON",
        usage: "interchange <export|import> <input> --out <output> [--format otio|fcpxml|edl|aaf|aebridge] [--name <title>] [--drop-frame] [--no-embedded-audio] [--sample-rate <hz>] [--fps <fps>] [--width W --height H]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "loudness",
        example: "speech.wav --from 2.5 --to 8",
        domain: "audio",
        description: "Measure ITU-R BS.1770 integrated LUFS, momentary/short-term max LUFS, and true peak dBTP of a media file or a slice (start inclusive, end exclusive, defaults to start and EOF)",
        usage: "loudness <file> [--from <seconds>] [--to <seconds>]",
        mutates_files: false,
    },
    McpCliSubcommandMeta {
        name: "transcribe",
        example: "speech.wav --out words.json",
        domain: "audio",
        description: "Transcribe speech locally with an already-installed Whisper ONNX model. Defaults to app data or bundled models and the bundled runtime. EDITOR_MODELS_DIR and EDITOR_ONNXRUNTIME_PATH override discovery. Downloads nothing.",
        usage: "transcribe <media> [--models <root>] [--runtime <onnxruntime library>] --out <transcript.json> [--model whisper-base] [--language en] [--allow-over-budget]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "captions",
        example: "project.json --media-id voice --transcript words.json --out cut.srt",
        domain: "audio",
        description: "Write a transcript aligned to the cut project timeline as SRT, WebVTT, or ASS subtitles",
        usage: "captions <project.json> --media-id <id> --transcript <transcript.json> --out <file.srt|.vtt|.ass> [--format srt|vtt|ass]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "subtitles",
        example: "cut.srt --out cut.vtt",
        domain: "audio",
        description: "Convert subtitle files between SRT, WebVTT (.vtt), and ASS formats",
        usage: "subtitles <file.srt|.vtt|.ass> --out <file.srt|.vtt|.ass> [--format srt|vtt|ass]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "template",
        example: "project.json --composition intro --out intro.json",
        domain: "composition",
        description: "Package a composition (and its nested comps and media) into a Motion Graphics Template JSON for `importTemplatePackage`",
        usage: "template <project.json> --composition <id> [--name <name>] --out <file.json>",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "render-queue",
        example: "list --store queue.json",
        domain: "export",
        description: "Manage and execute persistent native render queue jobs (list, enqueue, run, cancel, retry, remove, clear-completed)",
        usage: "render-queue <list|enqueue|run|cancel|retry|remove|clear-completed> --store <render-queue.json> [--id <job-id> for cancel/retry/remove] [enqueue: <project.json> --out <file|dir> --name <name> --media <id>=<file> --from <frame> --to <frame> --codec <id> --audio-codec <id> --alpha <mode> --hdr pq|hlg --width W --height H --bitrate BPS --audio-bitrate BPS --no-edit-list]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "proxy",
        example: "clip.mov --out proxy.mp4",
        domain: "media",
        description: "Generate a native hardware-accelerated edit proxy MP4 from a source video file",
        usage: "proxy <file> --out <file.mp4> [--max-width W] [--max-height H] [--bitrate BPS] [--gop G]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "thumbnail",
        example: "clip.mov --at 2 --out still.png",
        domain: "media",
        description: "Extract a single PNG thumbnail from a source media file at a given timestamp in seconds",
        usage: "thumbnail <file> --at <seconds> --out <file.png> [--width W] [--height H]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "filmstrip",
        example: "clip.mov --out-dir frames --count 6",
        domain: "media",
        description: "Extract evenly spaced PNG filmstrip thumbnails across a source media file into an output directory",
        usage: "filmstrip <file> --out-dir <dir> [--count N] [--width W] [--height H]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "scenes",
        example: "clip.mov --clip 3 --count 5",
        domain: "media",
        description: "Find a video's dead time (still or dark segments), hard cuts and best-scoring moving windows, as JSON; run it on a long take before choosing what to cut",
        usage: "scenes <file> [--min-still <seconds>] [--clip <seconds>] [--count <n>]",
        mutates_files: false,
    },
    McpCliSubcommandMeta {
        name: "waveform",
        example: "speech.wav --rate 500",
        domain: "audio",
        description: "Compute audio waveform amplitude peaks JSON for a source media file",
        usage: "waveform <file> [--rate R]",
        mutates_files: false,
    },
    McpCliSubcommandMeta {
        name: "frame",
        example: "clip.mov --at 2 --out frame.png",
        domain: "media",
        description: "Extract a raw decoded source frame PNG from a single media file at a timestamp in seconds",
        usage: "frame <file> --at <seconds> --out <file.png> [--assume-transfer bt709|srgb] [--reading scene]",
        mutates_files: true,
    },
];

pub(super) fn catalog_json_value() -> serde_json::Value {
    serde_json::json!({
        "schemaVersion": editor_core::project::SCHEMA_VERSION,
        "commands": Session::catalog(),
        "cliOnlyCommands": [],
        "cliSubcommands": MCP_CLI_ALLOWLIST,
        "effects": catalog_effects_json(),
        "layerStyles": [
            "dropShadow",
            "innerShadow",
            "outerGlow",
            "innerGlow",
            "bevel",
            "stroke"
        ],
        "transitions": {
            "gpu": editor_core::transitions::GPU_TRANSITIONS,
            "mask": editor_core::transitions::MASK_TRANSITIONS,
        },
    })
}

pub(super) fn run_catalog(json_output: bool) -> Result<(), String> {
    if json_output {
        let json = serde_json::to_string_pretty(&catalog_json_value())
            .map_err(|e| format!("serialize catalog: {e}"))?;
        println!("{json}");
    } else {
        for meta in COMMAND_CATALOG {
            println!(
                "{}\t{}\t{}\t{}\t{}",
                meta.domain, meta.name, meta.mutates_timeline, meta.description, meta.params
            );
        }
    }
    Ok(())
}

/// Native-only operations have dedicated tools in MCP. Keep them out of its generic CLI allowlist.
#[derive(Clone, Copy)]
struct NativeHelp {
    usage: &'static str,
    description: &'static str,
    example: &'static str,
}

const NATIVE: &[NativeHelp] = &[
    NativeHelp {
        usage: "catalog [--json]",
        description: "List typed commands and their parameters. JSON also includes effects and native utilities.",
        example: "catalog --json",
    },
    NativeHelp {
        usage: "search <query>",
        description: "Search the typed command catalog by name, domain, description or field.",
        example: "search relink",
    },
    NativeHelp {
        usage: "apply <project.json> --command <json | @file | -> [--base-revision <n>] [--out <path> | --in-place] [--summary]",
        description: "Apply a command or batch. Without an output option this is a dry run.",
        example: "apply project.json --command @edits.json --out edited.json",
    },
    NativeHelp {
        usage: "run <project.json> --command <json | @file | -> [--base-revision <n>] [--out <path> | --in-place] [--summary]",
        description: "Alias for native apply. Without an output option this is a dry run.",
        example: "run project.json --command @edits.json --summary",
    },
    NativeHelp {
        usage: "probe [--record] <file>",
        description: "Inspect media. Use --record for the media library record without GPU decode.",
        example: "probe --record clip.mp4",
    },
    NativeHelp {
        usage: "beats <media> --models <dir> --runtime <onnxruntime library> [--bpm <tempo>] [--first-downbeat <seconds>] [--beats-per-bar <n>]",
        description: "Detect tempo, beats and bars using the local beat model.",
        example: "beats song.wav --models models --runtime onnxruntime/libonnxruntime.dylib",
    },
    NativeHelp {
        usage: "render <project.json> --frame <n> --out <file.png> [--media <id>=<file>]... [--export] [--cache-dir <dir>] [--cache-quota-mb <MB>]",
        description: "Render one timeline frame. Use --export to omit guide layers.",
        example: "render project.json --frame 30 --out still.png",
    },
    NativeHelp {
        usage: "export <project.json> --out <file|dir> [--media <id>=<file>]... [--from <frame>] [--to <frame>] [--codec hevc_main10|h264|prores_422|prores_422_hq|prores_4444|webm_vp9_alpha|exr_16f|exr_32f|png_8|png_16|dnxhr_hq|dnxhr_hqx|dnxhr_444|av1] [--audio-codec aac|pcm_s16le|pcm_s24le|opus|none] [--alpha none|straight|premultiplied] [--hdr pq|hlg] [--bitrate <bps>] [--audio-bitrate <bps>] [--width W --height H] [--bits-per-pixel <b>] [--scale <1|0.666|0.5>] [--no-edit-list]",
        description: "Export a timeline to a movie or image sequence.",
        example: "export project.json --out cut.mp4 --codec h264",
    },
];

fn commands() -> impl Iterator<Item = NativeHelp> {
    NATIVE
        .iter()
        .copied()
        .chain(MCP_CLI_ALLOWLIST.iter().map(|sub| NativeHelp {
            usage: sub.usage,
            description: sub.description,
            example: sub.example,
        }))
}

pub(super) fn usage() -> String {
    let mut text = String::from(
        "usage: editor <command> [arguments]\n       editor --version | -V\n       editor <command> --help | -h\n",
    );
    for command in commands() {
        text.push_str(&format!("\n  editor {}", command.usage));
    }
    text
}

fn option_takes_value(flag: &str) -> bool {
    matches!(
        flag,
        "--alpha"
            | "--assume-transfer"
            | "--at"
            | "--audio-bitrate"
            | "--audio-codec"
            | "--base-revision"
            | "--beats-per-bar"
            | "--bitrate"
            | "--bits-per-pixel"
            | "--bpm"
            | "--cache-dir"
            | "--cache-quota-mb"
            | "--clip"
            | "--codec"
            | "--command"
            | "--composition"
            | "--count"
            | "--first-downbeat"
            | "--format"
            | "--fps"
            | "--frame"
            | "--from"
            | "--gop"
            | "--hdr"
            | "--height"
            | "--id"
            | "--language"
            | "--max-height"
            | "--max-width"
            | "--media"
            | "--media-id"
            | "--min-still"
            | "--model"
            | "--models"
            | "--name"
            | "--out"
            | "--out-dir"
            | "--rate"
            | "--reading"
            | "--runtime"
            | "--sample-rate"
            | "--scale"
            | "--store"
            | "--to"
            | "--transcript"
            | "--width"
    )
}

fn has_help_flag(args: &[String]) -> bool {
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            break;
        }
        if matches!(arg, "--help" | "-h") {
            return true;
        }
        if option_takes_value(arg) {
            i += 2;
            continue;
        }
        i += 1;
    }
    false
}

pub(super) fn help(args: &[String]) -> Option<std::process::ExitCode> {
    use std::process::ExitCode;
    let first = args.first()?.as_str();
    if matches!(first, "--version" | "-V") {
        #[derive(serde::Deserialize)]
        struct Package<'a> {
            version: &'a str,
        }
        let version = serde_json::from_str::<Package>(include_str!(
            "../../../desktop/apps/standalone/package.json"
        ))
        .map(|p| p.version)
        .unwrap_or(env!("CARGO_PKG_VERSION"));
        println!("editor {version}");
    } else if matches!(first, "--help" | "-h" | "help") && args.len() == 1 {
        println!("{}", usage());
    } else {
        let name = if matches!(first, "help" | "--help" | "-h") {
            args.get(1)?.as_str()
        } else if has_help_flag(&args[1..]) {
            first
        } else {
            return None;
        };
        let Some(command) = commands().find(|c| c.usage.split_whitespace().next() == Some(name))
        else {
            eprintln!("editor: unknown command {name}");
            return Some(ExitCode::FAILURE);
        };
        println!(
            "usage: editor {}\n\n{}\n\nExample: editor {}",
            command.usage, command.description, command.example
        );
    }
    Some(ExitCode::SUCCESS)
}

pub(super) fn search(args: &[String]) -> Result<(), String> {
    let query = args.join(" ").to_lowercase();
    let results: Vec<_> = COMMAND_CATALOG
        .iter()
        .filter(|cmd| {
            [cmd.name, cmd.domain, cmd.description, cmd.params]
                .iter()
                .any(|field| field.to_lowercase().contains(&query))
        })
        .collect();
    println!("{}", serde_json::json!({"results":results}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vec_s(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn help_flag_respects_double_dash_and_option_values() {
        assert!(has_help_flag(&vec_s(&["--help"])));
        assert!(has_help_flag(&vec_s(&["-h"])));
        assert!(has_help_flag(&vec_s(&["clip.wav", "--help"])));
        assert!(!has_help_flag(&vec_s(&[
            "p.json",
            "--composition",
            "c",
            "--name",
            "-h",
            "--out",
            "o.json"
        ])));
        assert!(!has_help_flag(&vec_s(&["--", "-h"])));
        assert!(!has_help_flag(&vec_s(&["--", "--help"])));
        assert!(has_help_flag(&vec_s(&["p.json", "--name", "-h", "--help"])));
    }

    #[test]
    fn help_accepts_flag_before_command_name() {
        assert_eq!(
            help(&vec_s(&["--help", "loudness"])),
            Some(std::process::ExitCode::SUCCESS)
        );
        assert_eq!(
            help(&vec_s(&["-h", "loudness"])),
            Some(std::process::ExitCode::SUCCESS)
        );
        assert_eq!(
            help(&vec_s(&["help", "loudness"])),
            Some(std::process::ExitCode::SUCCESS)
        );
        assert_eq!(
            help(&vec_s(&[
                "template",
                "p.json",
                "--composition",
                "c",
                "--name",
                "-h",
                "--out",
                "o.json"
            ])),
            None
        );
        assert_eq!(help(&vec_s(&["search", "--", "-h"])), None);
    }
}
