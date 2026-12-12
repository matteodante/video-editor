#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

mod captions;
mod interchange;

use editor_core::commands::{COMMAND_CATALOG, Command, SessionDelta, SessionError};
use editor_core::lottie::LottieTiming;
use editor_core::project::{Content, Project};
use editor_core::session::Session;
use editor_engine::disk_cache::{DEFAULT_DISK_CACHE_QUOTA_BYTES, DiskCacheConfig};
use editor_engine::lottie::LottieKit;
use editor_engine::render_graph::TwoTierNodeCache;
use editor_engine::scene::{FrameDrawer, VideoKit, place};
use editor_engine::source::{self, Policy, backend_for};
use editor_engine::video::Videos;
use editor_gpu::color::{ChromaFilter, Conversion, LinearToSrgb8, YuvToLinear};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_gpu::working::WorkingFormat;
use editor_media::decode::VideoDecoder;
use editor_media::probe::{library_record, probe_media};
use editor_media::thumbnail::{extract_filmstrip, extract_thumbnail};
use editor_types::{Primaries, Transfer};
use std::collections::HashMap;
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

fn run_cli(args: Vec<String>) -> ExitCode {
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let result: Result<(), CliError> = match args.first().map(String::as_str) {
        Some("catalog") => run_catalog(args.iter().any(|a| a == "--json")).map_err(CliError::from),
        Some("--catalog") => run_catalog(true).map_err(CliError::from),
        Some("apply") if args.len() >= 2 && !args[1].starts_with("--") => {
            let command_spec = flag("--command");
            let base_rev = flag("--base-revision");
            let out_path = flag("--out");
            let in_place = args.iter().any(|a| a == "--in-place");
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
                    let outcome = apply_commands_to_file(
                        Path::new(&args[1]),
                        &cmd_spec,
                        parsed_base,
                        output_target,
                    )?;
                    let json = serde_json::to_string(&outcome)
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
        Some("probe") if args.len() >= 2 => probe(Path::new(&args[1])).map_err(CliError::from),
        Some("waveform") if args.len() >= 2 => (|| -> Result<(), String> {
            let rate = flag("--rate")
                .map(|v| {
                    v.parse::<u32>()
                        .map_err(|_| format!("--rate wants integer, got {v:?}"))
                })
                .transpose()?
                .unwrap_or(500);
            waveform(Path::new(&args[1]), rate)
        })()
        .map_err(CliError::from),
        Some("loudness") if args.len() >= 2 => {
            loudness(Path::new(&args[1])).map_err(CliError::from)
        }
        Some("transcribe") if args.len() >= 2 => {
            match (flag("--models"), flag("--runtime"), flag("--out")) {
                (Some(models), Some(runtime), Some(out)) => captions::transcribe(
                    Path::new(&args[1]),
                    Path::new(&models),
                    Path::new(&runtime),
                    &flag("--model").unwrap_or_else(|| "whisper-base".into()),
                    flag("--language"),
                    args.iter().any(|a| a == "--allow-over-budget"),
                    Path::new(&out),
                )
                .map_err(CliError::from),
                _ => Err(CliError::from(
                    "transcribe needs --models <dir> --runtime <onnxruntime library> --out <transcript.json>",
                )),
            }
        }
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
        Some("audio-pcm") if args.len() >= 2 => match flag("--out") {
            Some(out) => {
                audio_pcm(Path::new(&args[1]), &PathBuf::from(out)).map_err(CliError::from)
            }
            None => Err(CliError::from("audio-pcm needs --out <file.f32>")),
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
                thumbnail(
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
                filmstrip(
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
                proxy(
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
        _ => Err(CliError::from(USAGE)),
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

const USAGE: &str = "usage: editor catalog [--json]\n       editor apply <project.json> --command <json | @file | -> [--base-revision <n>] [--out <path>] [--in-place]\n       editor template <project.json> --composition <id> [--name <name>] --out <file.json>\n       editor probe <file>\n       editor waveform <file> [--rate R]\n       editor audio-pcm <file> --out <file.f32>\n       editor transcribe <media> --models <dir> --runtime <onnxruntime library> --out <transcript.json> [--model whisper-base] [--language en] [--allow-over-budget]\n       editor captions <project.json> --media-id <id> --transcript <transcript.json> --out <file.srt|.vtt|.ass> [--format srt|vtt|ass]\n       editor subtitles <file.srt|.vtt|.ass> --out <file.srt|.vtt|.ass> [--format srt|vtt|ass]\n       editor loudness <file>\n       editor thumbnail <file> --at <seconds> --out <file.png> [--width W] [--height H]\n       editor filmstrip <file> --out-dir <dir> [--count N] [--width W] [--height H]\n       editor proxy <file> --out <file.mp4> [--max-width W] [--max-height H] [--bitrate BPS] [--gop G]\n       editor frame <file> --at <seconds> --out <file.png> [--assume-transfer bt709|srgb] [--reading scene]\n       editor render <project.json> --frame <n> --out <file.png> --media <id>=<file>...\n       editor export <project.json> --out <file|dir> --media <id>=<file>... [--from <n>] [--to <n>] [--codec hevc_main10|h264|prores_422|prores_422_hq|prores_4444|webm_vp9_alpha|exr_16f|exr_32f|png_8|png_16|dnxhr_hq|dnxhr_hqx|dnxhr_444|av1] [--audio-codec aac|pcm_s16le|pcm_s24le|opus|none] [--alpha none|straight|premultiplied] [--hdr pq|hlg] [--bitrate <bps>] [--audio-bitrate <bps>] [--width W --height H] [--bits-per-pixel <b>] [--scale <1|0.666|0.5>]\n       editor render-queue <list|enqueue|run|cancel|retry|remove|clear-completed> --store <render-queue.json> [...]
       editor interchange <export|import> <input> --out <output> [--format otio|fcpxml|edl|aaf] [--name <title>] [--drop-frame] [--sample-rate <hz>] [--fps <fps>] [--width W --height H]";

fn resolve_project_media(
    project_file: &Path,
    project: &Project,
    explicit: &HashMap<String, PathBuf>,
) -> HashMap<String, PathBuf> {
    let base = project_file.parent().unwrap_or_else(|| Path::new("."));
    let mut resolved = HashMap::new();
    for (id, raw) in &project.media {
        let p = Path::new(raw);
        resolved.insert(
            id.clone(),
            if p.is_relative() {
                base.join(p)
            } else {
                p.to_path_buf()
            },
        );
    }
    resolved.extend(explicit.iter().map(|(k, v)| (k.clone(), v.clone())));
    resolved
}

#[allow(clippy::too_many_arguments)]
fn export(
    project_file: &Path,
    out: &Path,
    media: &HashMap<String, PathBuf>,
    from: i64,
    to: Option<i64>,
    bits_per_pixel: f64,
    scale: Option<f64>,
    width: Option<u32>,
    height: Option<u32>,
    bit_rate: Option<i64>,
    audio_bit_rate: Option<i64>,
    codec: Option<&str>,
    audio_codec: Option<&str>,
    alpha: Option<&str>,
    hdr: Option<&str>,
) -> Result<(), String> {
    use editor_engine::export::{
        ExportAudioCodec, ExportCodec, ExportHdr, ExportOptions, export_project_with_alpha_options,
    };
    let text = std::fs::read_to_string(project_file)
        .map_err(|e| format!("{}: {e}", project_file.display()))?;
    let project = editor_core::project::RenderProject::parse(&text).map_err(|e| e.0)?;
    let resolved_media = resolve_project_media(project_file, &project, media);
    let to = to.unwrap_or_else(|| project.length_in_frames());
    let size = match (width, height, scale) {
        (Some(w), Some(h), _) => Some((w, h)),
        (Some(_), None, _) | (None, Some(_), _) => {
            return Err("--width and --height must be passed together".into());
        }
        (None, None, Some(s)) => Some(editor_engine::export::scaled_export_size(
            (project.width, project.height),
            s,
        )),
        (None, None, None) => None,
    };
    let parsed_codec = match codec {
        Some(c) => ExportCodec::from_str_id(c).ok_or_else(|| format!("unknown --codec {c:?}"))?,
        None => ExportCodec::HevcMain10,
    };
    let parsed_alpha = match alpha {
        Some(a) => editor_types::AlphaMode::parse(a).ok_or_else(|| {
            format!("unknown --alpha {a:?} (expected none, straight, premultiplied)")
        })?,
        None => parsed_codec.default_alpha_mode(),
    };
    let has_audio = project
        .audio()
        .map(|a| !a.clips.is_empty())
        .unwrap_or(false);
    let parsed_audio = match audio_codec {
        Some(a) => ExportAudioCodec::from_str_id(a)
            .ok_or_else(|| format!("unknown --audio-codec {a:?}"))?,
        None => {
            if has_audio {
                parsed_codec.default_audio_codec()
            } else {
                ExportAudioCodec::None
            }
        }
    };
    let options = ExportOptions {
        codec: parsed_codec,
        audio_codec: parsed_audio,
        bits_per_pixel,
        bit_rate,
        audio_bit_rate: audio_bit_rate.unwrap_or(192_000),
        size,
        hdr: hdr
            .map(|h| ExportHdr::from_str_id(h).ok_or_else(|| format!("unknown --hdr {h:?}")))
            .transpose()?,
    };
    let gpu = Gpu::new(false)?;
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let started = std::time::Instant::now();
    let done = export_project_with_alpha_options(
        &gpu,
        &project,
        resolved_media,
        from..to,
        out,
        &options,
        parsed_alpha,
        &cancel,
        |_| {},
    )?;
    let seconds = started.elapsed().as_secs_f64();
    let loudness = done
        .loudness
        .map(|l| {
            format!(
                ", mix {} LUFS integrated, {} dBTP true-peak",
                lufs_text(l.integrated),
                lufs_text(l.true_peak_db)
            )
        })
        .unwrap_or_default();
    println!(
        "editor: {} frames of {} exported to {} ({}x{}, {}, alpha={}, audio={}, {} audio samples, {} bytes, {:.1} frames a second, {} working format{loudness})",
        done.frames,
        project_file.display(),
        out.display(),
        done.size.0,
        done.size.1,
        done.codec.as_str(),
        parsed_alpha.as_str(),
        done.audio_codec.as_str(),
        done.audio_samples,
        done.bytes,
        done.frames as f64 / seconds,
        done.working_format.as_str()
    );
    Ok(())
}

fn run_render_queue(args: &[String]) -> Result<(), String> {
    use editor_engine::export::{ExportAudioCodec, ExportCodec, ExportHdr};
    use editor_engine::render_queue::{DefaultExportExecutor, RenderQueue, RenderQueueJobSpec};

    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let store = flag("--store").ok_or("render-queue needs --store <render-queue.json>")?;
    let store_path = PathBuf::from(&store);
    let sub = args.first().map(String::as_str).unwrap_or("");
    match sub {
        "list" => {
            let q = RenderQueue::open_with_executor(
                &store_path,
                std::sync::Arc::new(DefaultExportExecutor::default()),
                false,
            )?;
            let json = serde_json::to_string_pretty(&q.snapshot())
                .map_err(|e| format!("serialize render queue: {e}"))?;
            println!("{json}");
            Ok(())
        }
        "enqueue" => {
            let project_arg = args
                .get(1)
                .filter(|a| !a.starts_with("--"))
                .ok_or("render-queue enqueue needs <project.json>")?;
            let out = flag("--out").ok_or("render-queue enqueue needs --out <file|dir>")?;
            let project_file = Path::new(project_arg);
            let text = std::fs::read_to_string(project_file)
                .map_err(|e| format!("{}: {e}", project_file.display()))?;
            let project = editor_core::project::RenderProject::parse(&text).map_err(|e| e.0)?;
            let explicit_media = media_flags(args)?;
            let resolved_media = resolve_project_media(project_file, &project, &explicit_media);
            let codec = match flag("--codec") {
                Some(c) => {
                    ExportCodec::from_str_id(&c).ok_or_else(|| format!("unknown --codec {c:?}"))?
                }
                None => ExportCodec::HevcMain10,
            };
            let alpha = match flag("--alpha") {
                Some(a) => editor_types::AlphaMode::parse(&a)
                    .ok_or_else(|| format!("unknown --alpha {a:?}"))?,
                None => codec.default_alpha_mode(),
            };
            let has_audio = project
                .audio()
                .map(|a| !a.clips.is_empty())
                .unwrap_or(false);
            let audio_codec = match flag("--audio-codec") {
                Some(a) => ExportAudioCodec::from_str_id(&a)
                    .ok_or_else(|| format!("unknown --audio-codec {a:?}"))?,
                None => {
                    if has_audio {
                        codec.default_audio_codec()
                    } else {
                        ExportAudioCodec::None
                    }
                }
            };
            let hdr = flag("--hdr")
                .map(|h| ExportHdr::from_str_id(&h).ok_or_else(|| format!("unknown --hdr {h:?}")))
                .transpose()?
                .map(|h| h.as_str().to_string());
            let parse_i64 = |name: &str| -> Result<Option<i64>, String> {
                flag(name)
                    .map(|v| {
                        v.parse::<i64>()
                            .map_err(|_| format!("{name} wants integer, got {v:?}"))
                    })
                    .transpose()
            };
            let parse_u32 = |name: &str| -> Result<Option<u32>, String> {
                flag(name)
                    .map(|v| {
                        v.parse::<u32>()
                            .map_err(|_| format!("{name} wants integer, got {v:?}"))
                    })
                    .transpose()
            };
            let name = flag("--name").unwrap_or_else(|| {
                Path::new(&out)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Export")
                    .to_string()
            });
            let spec = RenderQueueJobSpec {
                name,
                project_id: None,
                project_json: text,
                media_files: resolved_media,
                out_path: PathBuf::from(&out),
                codec: codec.as_str().to_string(),
                audio_codec: audio_codec.as_str().to_string(),
                alpha_mode: alpha.as_str().to_string(),
                hdr,
                width: parse_u32("--width")?,
                height: parse_u32("--height")?,
                bits_per_pixel: 0.25,
                bit_rate: parse_i64("--bitrate")?,
                audio_bit_rate: parse_i64("--audio-bitrate")?.unwrap_or(192_000),
                from_frame: parse_i64("--from")?,
                to_frame: parse_i64("--to")?,
                overwrite: true,
            };
            let q = RenderQueue::open_with_executor(
                &store_path,
                std::sync::Arc::new(DefaultExportExecutor::default()),
                false,
            )?;
            let job = q.enqueue(spec)?;
            let json = serde_json::to_string_pretty(&job)
                .map_err(|e| format!("serialize queued job: {e}"))?;
            println!("{json}");
            Ok(())
        }
        "run" => {
            let q = RenderQueue::open(&store_path)?;
            q.set_paused(false)?;
            loop {
                let snap = q.snapshot();
                let pending = snap
                    .jobs
                    .iter()
                    .any(|j| matches!(j.status.as_str(), "queued" | "running"));
                if !pending {
                    let json = serde_json::to_string_pretty(&snap)
                        .map_err(|e| format!("serialize render queue: {e}"))?;
                    println!("{json}");
                    q.shutdown();
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        "cancel" => {
            let id = flag("--id").ok_or("render-queue cancel needs --id <job-id>")?;
            let q = RenderQueue::open_with_executor(
                &store_path,
                std::sync::Arc::new(DefaultExportExecutor::default()),
                false,
            )?;
            let ok = q.cancel(&id)?;
            println!("{{\"cancelled\":{ok}}}");
            Ok(())
        }
        "retry" => {
            let id = flag("--id").ok_or("render-queue retry needs --id <job-id>")?;
            let q = RenderQueue::open_with_executor(
                &store_path,
                std::sync::Arc::new(DefaultExportExecutor::default()),
                false,
            )?;
            let ok = q.retry(&id)?;
            println!("{{\"retried\":{ok}}}");
            Ok(())
        }
        "remove" => {
            let id = flag("--id").ok_or("render-queue remove needs --id <job-id>")?;
            let q = RenderQueue::open_with_executor(
                &store_path,
                std::sync::Arc::new(DefaultExportExecutor::default()),
                false,
            )?;
            let ok = q.remove(&id)?;
            println!("{{\"removed\":{ok}}}");
            Ok(())
        }
        "clear-completed" => {
            let q = RenderQueue::open_with_executor(
                &store_path,
                std::sync::Arc::new(DefaultExportExecutor::default()),
                false,
            )?;
            let cleared = q.clear_completed()?;
            println!("{{\"cleared\":{cleared}}}");
            Ok(())
        }
        other => Err(format!(
            "unknown render-queue subcommand {other:?} (expected list, enqueue, run, cancel, retry, remove, clear-completed)"
        )),
    }
}

fn half_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((h >> 10) & 0x1f);
    let fraction = f32::from(h & 0x3ff);
    sign * match exponent {
        0 => fraction * 2f32.powi(-24),
        31 => f32::INFINITY,
        e => (1.0 + fraction / 1024.0) * 2f32.powi(e - 15),
    }
}

fn media_flags(args: &[String]) -> Result<HashMap<String, PathBuf>, String> {
    let mut media = HashMap::new();
    for (i, a) in args.iter().enumerate() {
        if a != "--media" {
            continue;
        }
        let value = args.get(i + 1).ok_or("--media wants <id>=<file>")?;
        let (id, file) = value
            .split_once('=')
            .ok_or_else(|| format!("--media wants <id>=<file>, got {value:?}"))?;
        media.insert(id.to_string(), PathBuf::from(file));
    }
    Ok(media)
}

fn render(
    project_file: &Path,
    frame: i64,
    out: &Path,
    media: &HashMap<String, PathBuf>,
    omit_guide_layers: bool,
    cache_dir: Option<&Path>,
    cache_quota_mb: Option<u64>,
) -> Result<(), String> {
    let json = std::fs::read_to_string(project_file)
        .map_err(|e| format!("{}: {e}", project_file.display()))?;
    let project = editor_core::project::RenderProject::parse(&json).map_err(|e| e.0)?;
    let resolved_media = resolve_project_media(project_file, &project, media);
    let gpu = Gpu::new(false)?;
    let importer = Importer::new(&gpu).map_err(|e| e.0)?;
    let mut videos_used = HashMap::new();
    let mut pictures = HashMap::new();
    let mut lottie_files = HashMap::new();
    let layers = project.layers().iter().chain(
        project
            .compositions
            .values()
            .flat_map(|c| c.timeline.layers()),
    );
    for layer in layers {
        match &layer.content {
            Content::Video { media_id, .. } => {
                let file = resolved_media.get(media_id).ok_or_else(|| {
                    format!("the media `{media_id}` has no file (--media {media_id}=<file>)")
                })?;
                videos_used.insert(media_id.clone(), file.clone());
            }
            Content::Image { media_id, .. } => {
                if !pictures.contains_key(media_id) {
                    let file = resolved_media.get(media_id).ok_or_else(|| {
                        format!("the media `{media_id}` has no file (--media {media_id}=<file>)")
                    })?;
                    let (rgba, size) = editor_media::picture::read_picture(file)?;
                    pictures.insert(
                        media_id.clone(),
                        (Picture::upload(&gpu.device, &gpu.queue, &rgba, size), size),
                    );
                }
            }
            Content::Lottie { media_id, .. } => {
                let file = resolved_media.get(media_id).ok_or_else(|| {
                    format!("the media `{media_id}` has no file (--media {media_id}=<file>)")
                })?;
                lottie_files.insert(media_id.clone(), file.clone());
            }
            _ => continue,
        }
    }
    // The canvas is 32-bit float in either working format; the project's format picks the passes' precision.
    let working = editor_engine::kits::working_format_for(&gpu.device, project.working_format);
    let videos =
        Videos::new(&gpu.device, &gpu.queue, &importer, videos_used).with_working_format(working);
    let color = editor_engine::color_kit::kit_for(&gpu.device, &project, &videos)?;
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
    let frame_from_path =
        |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &std::path::Path, s: f64| {
            videos.frame_from_path(e, l, k, p, s)
        };
    let orig_path = |m: &str| videos.original_path(m);
    let format = wgpu::TextureFormat::Rgba32Float;
    let retime = editor_engine::retime::RetimePasses::new(working);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: Some(&frame_from_path),
        original_path: Some(&orig_path),
        resolved_path: None,
        stages: None,
        queue: Some(&gpu.queue),
        retime: Some(&retime),
    };
    let picture_of = |id: &str| pictures.get(id).map(|(p, s)| (p, *s));
    let compositor = Compositor::new(&gpu.device, format, working);
    let pool = compositor.pool().clone();
    let effects =
        editor_engine::kits::Effects::with_pool(&gpu.device, format, working, pool.clone())?;
    let effect_kit = effects.kit();
    let texts = editor_engine::kits::Texts::new(&gpu.device, format);
    let text_kit = texts.kit(&gpu.queue);
    let lotties = LottieKit::new(lottie_files);
    let lottie_frames =
        |id: &str, timing: &LottieTiming, local: i64, fps: f64, size: (u32, u32)| {
            lotties.frame(&gpu.device, &gpu.queue, id, timing, local, fps, size)
        };
    let transitions =
        editor_engine::kits::Transitions::with_pool(&gpu.device, format, working, pool.clone())?;
    let transition_kit = transitions.kit();
    let pin = editor_gpu::compositing::pin::PinWarper::with_pool(&gpu.device, format, pool);
    let node_cache = cache_dir
        .map(|dir| {
            let quota_bytes = cache_quota_mb
                .map(|mb| mb.saturating_mul(1024 * 1024))
                .unwrap_or(DEFAULT_DISK_CACHE_QUOTA_BYTES);
            TwoTierNodeCache::open(
                256 * 1024 * 1024,
                Some(DiskCacheConfig::with_dir(dir, quota_bytes)),
            )
        })
        .transpose()?;
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project: &project,
        pictures: &picture_of,
        place: &place,
        text: Some(&text_kit),
        lottie: Some(&lottie_frames),
        transitions: Some(&transition_kit),
        effects: Some(&effect_kit),
        pin: Some(&pin),
        video: Some(&kit),
        media_paths: Some(&resolved_media),
        node_cache: node_cache.as_ref(),
        color: color.as_ref(),
    };
    let (width, height) = (project.width, project.height);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let (placed, mut diag) = match drawer.layers_with_diagnostics(
        &mut encoder,
        frame,
        (width, height),
        omit_guide_layers,
    ) {
        Ok(p) => p,
        Err(e) => {
            drop(encoder);
            videos.abandon();
            return Err(format!("frame {frame}: {e}"));
        }
    };
    let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("canvas"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let resolved = drawer.resolve(&placed)?;
    drawer.composite_frame(
        &mut encoder,
        &canvas,
        &resolved,
        editor_engine::color_kit::OutputTarget::Sdr,
    )?;
    let row = (width * 16).next_multiple_of(256);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("render readback"),
        size: u64::from(row * height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        canvas.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(height),
            },
        },
        canvas.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    videos.retire(&gpu.queue);
    if let Some(cache) = &node_cache {
        cache.flush_pending_disk_writes(&gpu.device)?;
        let (vram_bytes, ssd_bytes) = cache.snapshot_sizes();
        diag.vram_bytes = vram_bytes;
        diag.ssd_bytes = ssd_bytes;
        eprintln!(
            "render-cache: {{\"totalNodes\":{},\"vramHits\":{},\"ssdHits\":{},\"renderedNodes\":{},\"vramBytes\":{},\"ssdBytes\":{}}}",
            diag.total_nodes,
            diag.vram_hits,
            diag.ssd_hits,
            diag.rendered_nodes,
            diag.vram_bytes,
            diag.ssd_bytes
        );
    }
    let data = map_read_buffer(&gpu.device, &buffer)?;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let row_start = (y * row) as usize;
        let row_end = row_start + (width * 16) as usize;
        for chunk in data[row_start..row_end].as_chunks::<4>().0 {
            let v = f32::from_le_bytes(*chunk) * 255.0;
            pixels.push(v.round().clamp(0.0, 255.0) as u8);
        }
    }
    drop(data);
    let file = std::fs::File::create(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut png = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()
        .and_then(|mut w| w.write_image_data(&pixels))
        .map_err(|e| e.to_string())?;
    for (id, refusal) in videos.refusals() {
        eprintln!("editor: the media `{id}` was decoded in software: {refusal}");
    }
    eprintln!(
        "editor: frame {frame} of {} ({} layer(s)), {width}x{height}, written to {}",
        project_file.display(),
        resolved.len(),
        out.display()
    );
    Ok(())
}

fn assumption(value: Option<&str>) -> Result<Option<Transfer>, String> {
    match value {
        None => Ok(None),
        Some("bt709") => Ok(Some(Transfer::Bt709)),
        Some("srgb") => Ok(Some(Transfer::Srgb)),
        Some(other) => Err(format!("--assume-transfer is bt709 or srgb, not {other:?}")),
    }
}

fn json_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn probe(path: &Path) -> Result<(), String> {
    let mp = probe_media(path).map_err(|e| e.to_string())?;
    let opt_num = |v: Option<u32>| v.map(|x| x.to_string()).unwrap_or_else(|| "null".into());
    let opt_str = |v: Option<&str>| v.map(json_str).unwrap_or_else(|| "null".into());

    if mp.media_type != "video" {
        println!(
            "{{\"file\": {}, \"mediaType\": {}, \"mimeType\": {}, \"width\": {}, \"height\": {}, \"durationSeconds\": {:.6}, \"audioCodec\": {}, \"audioSampleRate\": {}, \"audioChannels\": {}}}",
            json_str(&path.display().to_string()),
            json_str(&mp.media_type),
            json_str(&mp.mime_type),
            mp.width,
            mp.height,
            mp.duration,
            opt_str(mp.audio_codec.as_deref()),
            opt_num(mp.audio_sample_rate),
            opt_num(mp.audio_channels),
        );
        return Ok(());
    }

    let info = VideoDecoder::probe(path).map_err(|e| e.to_string())?;
    let gpu = Gpu::new(false)?;
    let importer = Importer::new(&gpu).map_err(|e| e.0)?;
    let (decoded_by, first) = match source::open(&importer, path, Policy::Fallback) {
        Ok(mut decoder) => {
            let by = match decoder.refusal() {
                None => "hardware".to_string(),
                Some(r) => format!("software: {r}"),
            };
            let first = decoder.next_frame()?.map(|f| *f.info());
            (by, first)
        }
        Err(e) => (format!("refused: {e}"), None),
    };
    let rate = info
        .frame_rate
        .map(|r| format!("[{}, {}]", r.num, r.den))
        .unwrap_or_else(|| "null".into());
    let first_field = |f: &dyn Fn(&editor_types::FrameInfo) -> String| {
        first.as_ref().map(f).unwrap_or_else(|| "null".into())
    };
    let library = match library_record(path) {
        Ok(r) => {
            let audio = r
                .audio_codec
                .as_ref()
                .map(|c| format!(", \"audioCodec\": {}", json_str(c)))
                .unwrap_or_default();
            let drone = r
                .drone_model
                .as_ref()
                .map(|d| format!(", \"droneModel\": {}", json_str(d)))
                .unwrap_or_default();
            format!(
                "{{\"mimeType\": {}, \"duration\": {}, \"width\": {}, \"height\": {}, \"fps\": {}, \"fpsFraction\": [{}, {}], \"codec\": {}, \"bitrate\": {}{audio}, \"audioCodecSupported\": {}{drone}, \"bitDepth\": {}, \"isVfr\": {}, \"frameRateIsConstant\": {}, \"minFps\": {:.3}, \"maxFps\": {:.3}, \"gopInterval\": {:.4}, \"keyframeCount\": {}}}",
                json_str(&r.mime_type),
                r.duration,
                r.width,
                r.height,
                r.fps,
                r.fps_fraction.0,
                r.fps_fraction.1,
                json_str(&r.codec),
                r.bitrate,
                r.audio_codec_supported,
                opt_num(mp.bit_depth),
                mp.is_vfr,
                mp.frame_rate_is_constant,
                mp.min_fps,
                mp.max_fps,
                mp.gop_interval,
                mp.keyframe_timestamps.len(),
            )
        }
        Err(e) => format!("{{\"refused\": {}}}", json_str(&e.to_string())),
    };
    println!(
        "{{\"file\": {}, \"mediaType\": {}, \"codec\": {}, \"width\": {}, \"height\": {}, \"bitDepth\": {}, \"rotationDegrees\": {:.1}, \"timeBase\": [{}, {}], \"frameRate\": {rate}, \"durationSeconds\": {}, \"pixelFormat\": {}, \"color\": {}, \"decodedBy\": {}, \"isVfr\": {}, \"gopInterval\": {:.4}, \"keyframeCount\": {}, \"audioSampleRate\": {}, \"audioChannels\": {}, \"library\": {library}}}",
        json_str(&path.display().to_string()),
        json_str(&mp.media_type),
        json_str(&info.codec),
        info.width,
        info.height,
        opt_num(mp.bit_depth),
        mp.rotation_degrees,
        info.time_base.num,
        info.time_base.den,
        info.duration_seconds
            .map(|d| format!("{d:.6}"))
            .unwrap_or_else(|| "null".into()),
        first_field(&|f| json_str(&format!("{:?}", f.format))),
        first_field(&|f| json_str(&format!("{:?}", f.color))),
        json_str(&decoded_by),
        mp.is_vfr,
        mp.gop_interval,
        mp.keyframe_timestamps.len(),
        opt_num(mp.audio_sample_rate),
        opt_num(mp.audio_channels),
    );
    Ok(())
}

fn thumbnail(path: &Path, at: f64, width: u32, height: u32, out: &Path) -> Result<(), String> {
    let bytes = extract_thumbnail(path, at, width, height).map_err(|e| e.to_string())?;
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(out, &bytes.png).map_err(|e| format!("{}: {e}", out.display()))?;
    println!(
        "{{\"out\": {}, \"width\": {width}, \"height\": {height}, \"at\": {at:.3}, \"bytes\": {}}}",
        json_str(&out.display().to_string()),
        bytes.png.len()
    );
    Ok(())
}

fn filmstrip(
    path: &Path,
    out_dir: &Path,
    count: usize,
    width: u32,
    height: u32,
) -> Result<(), String> {
    let mp = probe_media(path).map_err(|e| e.to_string())?;
    let n = count.max(1);
    let dur = mp.duration.max(0.0);
    let timestamps: Vec<f64> = (0..n)
        .map(|i| {
            if n == 1 || dur <= 0.0 {
                0.0
            } else {
                (i as f64 + 0.5) * dur / (n as f64)
            }
        })
        .collect();
    let tiles = extract_filmstrip(path, &timestamps, width, height, Some(out_dir))
        .map_err(|e| e.to_string())?;
    println!(
        "{{\"outDir\": {}, \"tiles\": {}, \"width\": {width}, \"height\": {height}}}",
        json_str(&out_dir.display().to_string()),
        tiles.len()
    );
    Ok(())
}

fn proxy(
    source: &Path,
    out: &Path,
    max_width: Option<u32>,
    max_height: Option<u32>,
    bit_rate: Option<i64>,
    gop_size: Option<i32>,
) -> Result<(), String> {
    let mut opts = editor_engine::proxy::ProxyOptions::default();
    if let Some(w) = max_width {
        opts.max_width = w;
    }
    if let Some(h) = max_height {
        opts.max_height = h;
    }
    if let Some(b) = bit_rate {
        opts.bit_rate = b;
    }
    if let Some(g) = gop_size {
        opts.gop_size = g;
    }
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let summary = editor_engine::proxy::generate_proxy(source, out, &opts, &cancel, |_| {})?;
    println!(
        "{{\"out\": {}, \"width\": {}, \"height\": {}, \"frames\": {}, \"bytes\": {}, \"codec\": {}}}",
        json_str(&summary.path.display().to_string()),
        summary.width,
        summary.height,
        summary.frames,
        summary.bytes,
        json_str(&summary.codec)
    );
    Ok(())
}

fn frame(
    path: &Path,
    at: f64,
    out: &Path,
    assume: Option<Transfer>,
    scene: bool,
) -> Result<(), String> {
    let gpu = Gpu::new(false)?;
    let importer = Importer::new(&gpu).map_err(|e| e.0)?;
    let backend = backend_for(&importer)?;
    let mut decoder = VideoDecoder::open(path, backend).map_err(|e| e.to_string())?;
    let decoded = decoder
        .frame_at(at)
        .map_err(|e| e.to_string())?
        .ok_or("no frame at that time")?;
    let mut info = decoded.info;
    if let Some(transfer) = assume {
        let mut assumed = Vec::new();
        if info.color.transfer == Transfer::Unspecified {
            info.color.transfer = transfer;
            assumed.push(format!("transfer {transfer:?}"));
        }
        if info.color.primaries == Primaries::Unspecified {
            info.color.primaries = Primaries::Bt709;
            assumed.push("primaries Bt709".into());
        }
        if !assumed.is_empty() {
            eprintln!(
                "editor: the file does not say its {}; assumed as asked",
                assumed.join(" and ")
            );
        }
    }
    let conv = if scene {
        Conversion::for_frame(info.format, info.color).map_err(|e| e.0)?
    } else {
        Conversion::display_referred(info.format, info.color).map_err(|e| e.to_string())?
    }
    .with_chroma(ChromaFilter::Bilinear);
    let lease = importer
        .import_surface(&gpu.device, decoded.surface, info)
        .map_err(|e| e.0)?;
    let linear = YuvToLinear::output_texture(
        &gpu.device,
        &info,
        WorkingFormat::Float16,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
    );
    let srgb = LinearToSrgb8::output_texture(&gpu.device, info.width, info.height);
    let to_srgb = LinearToSrgb8::new(&gpu.device);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    YuvToLinear::new(&gpu.device, WorkingFormat::Float16).encode(
        &gpu.device,
        &mut encoder,
        &lease.planes,
        &conv,
        &linear,
    );
    let (read, texel) = if scene {
        to_srgb.encode(&gpu.device, &mut encoder, &linear, &srgb);
        (&srgb, 4)
    } else {
        (&linear, 8)
    };
    let (width, height) = (info.width, info.height);
    let row = width * texel;
    let padded = row.div_ceil(256) * 256;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("png readback"),
        size: padded as u64 * height as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        read.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        read.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    lease.retire(&gpu.queue);
    let data = map_read_buffer(&gpu.device, &buffer)?;
    let mut pixels = Vec::with_capacity((width * 4 * height) as usize);
    for y in 0..height as usize {
        let line = &data[y * padded as usize..y * padded as usize + row as usize];
        if texel == 4 {
            pixels.extend_from_slice(line);
        } else {
            for (i, half) in line.as_chunks::<2>().0.iter().enumerate() {
                pixels.push(if i % 4 == 3 {
                    255
                } else {
                    let v = half_to_f32(u16::from_le_bytes(*half));
                    (v * 255.0).round().clamp(0.0, 255.0) as u8
                });
            }
        }
    }
    drop(data);
    let file = std::fs::File::create(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut png = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    png.write_header()
        .and_then(|mut w| w.write_image_data(&pixels))
        .map_err(|e| e.to_string())?;
    eprintln!(
        "editor: frame at {at} s (pts {}, {:.6} s) of {}, {width}x{height} {:?} {:?}, written to {}",
        info.pts,
        info.seconds(),
        path.display(),
        info.format,
        info.color,
        out.display()
    );
    Ok(())
}

fn waveform(path: &Path, rate: u32) -> Result<(), String> {
    let wf = editor_media::audio::extract_waveform_peaks(path, rate).map_err(|e| e.to_string())?;
    let max_peak = wf.peaks.iter().copied().fold(0.0_f32, f32::max);
    println!(
        "{{\"duration\":{:.6},\"samplesPerSecond\":{},\"count\":{},\"maxPeak\":{:.6}}}",
        wf.duration,
        wf.samples_per_second,
        wf.peaks.len(),
        max_peak
    );
    Ok(())
}

fn lufs_text(v: f64) -> String {
    if v.is_finite() {
        format!("{v:.2}")
    } else {
        "-inf".to_owned()
    }
}

/// The whole primary audio stream through a true-peak loudness meter, and the 48 kHz frames it held.
fn measure_loudness(path: &Path) -> Result<(editor_core::loudness::LoudnessMeter, u64), String> {
    let mut decoder = editor_media::audio::AudioDecoder::open(path).map_err(|e| e.to_string())?;
    let mut meter = editor_core::loudness::LoudnessMeter::stereo(true);
    let mut buf = vec![0.0_f32; 4_800 * 2];
    let mut frames = 0_u64;
    loop {
        let got = decoder
            .read_stereo_into(&mut buf)
            .map_err(|e| e.to_string())?;
        if got == 0 {
            break;
        }
        meter.push_interleaved(&buf[..got * 2]);
        frames += got as u64;
    }
    Ok((meter, frames))
}

/// Decodes a file's primary audio stream (downmixed to stereo at 48 kHz) and meters all of it after
/// BS.1770-5 Annexes 1 and 2 (`editor_core::loudness`): integrated loudness, the momentary and
/// short-term maxima (EBU Tech 3341), and true-peak. Prints one JSON object; unmeasurable values are null.
fn loudness(path: &Path) -> Result<(), String> {
    let (meter, frames) = measure_loudness(path)?;
    let num = |v: f64| {
        if v.is_finite() {
            serde_json::json!((v * 1e4).round() / 1e4)
        } else {
            serde_json::Value::Null
        }
    };
    let out = serde_json::json!({
        "standard": "ITU-R BS.1770-5 Annexes 1 and 2, EBU Tech 3341",
        "sampleRate": editor_core::loudness::LOUDNESS_RATE,
        "frames": frames,
        "seconds": frames as f64 / f64::from(editor_core::loudness::LOUDNESS_RATE),
        "integrated": num(meter.integrated()),
        "momentaryMax": num(meter.momentary_max()),
        "shortTermMax": num(meter.short_term_max()),
        "truePeakDb": num(meter.true_peak_db()),
    });
    println!("{out}");
    Ok(())
}

fn audio_pcm(path: &Path, out: &Path) -> Result<(), String> {
    use std::io::Write;

    let samples = editor_media::audio::decode_mono_16k(path).map_err(|e| e.to_string())?;
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let file = std::fs::File::create(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut writer = std::io::BufWriter::new(file);
    for sample in &samples {
        writer
            .write_all(&sample.to_le_bytes())
            .map_err(|e| format!("{}: {e}", out.display()))?;
    }
    writer
        .flush()
        .map_err(|e| format!("{}: {e}", out.display()))?;
    let bytes = samples.len() * std::mem::size_of::<f32>();
    println!(
        "{{\"sampleRate\":16000,\"samples\":{},\"bytes\":{}}}",
        samples.len(),
        bytes
    );
    Ok(())
}

fn map_read_buffer(device: &wgpu::Device, buffer: &wgpu::Buffer) -> Result<Vec<u8>, String> {
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| e.to_string())?;
    rx.recv()
        .map_err(|e| format!("readback channel closed: {e}"))?
        .map_err(|e| format!("buffer map failed: {e:?}"))?;
    let view = slice.get_mapped_range().map_err(|e| format!("{e:?}"))?;
    let bytes = view.to_vec();
    drop(view);
    buffer.unmap();
    Ok(bytes)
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

fn structured_parse_error(reason: String) -> CliError {
    structured_session_error(SessionError::Parse { reason })
}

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
struct McpCliSubcommandMeta {
    name: &'static str,
    domain: &'static str,
    description: &'static str,
    usage: &'static str,
    mutates_files: bool,
}

const MCP_CLI_ALLOWLIST: &[McpCliSubcommandMeta] = &[
    McpCliSubcommandMeta {
        name: "interchange",
        domain: "export",
        description: "Export or import OTIO, FCPXML 1.10, CMX 3600 EDL, audio-stem AAF, or After Effects ExtendScript JSON",
        usage: "interchange <export|import> <input> --out <output> [--format otio|fcpxml|edl|aaf|aebridge] [--name <title>] [--drop-frame] [--no-embedded-audio] [--sample-rate <hz>] [--fps <fps>] [--width W --height H]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "loudness",
        domain: "audio",
        description: "Measure ITU-R BS.1770 integrated LUFS, momentary/short-term max LUFS, and true peak dBTP of a media file",
        usage: "loudness <file>",
        mutates_files: false,
    },
    McpCliSubcommandMeta {
        name: "transcribe",
        domain: "audio",
        description: "Transcribe speech locally with an already-installed Whisper ONNX model (downloads nothing)",
        usage: "transcribe <media> --models <dir> --runtime <onnxruntime library> --out <transcript.json> [--model whisper-base] [--language en] [--allow-over-budget]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "captions",
        domain: "audio",
        description: "Write a transcript aligned to the cut project timeline as SRT, WebVTT, or ASS subtitles",
        usage: "captions <project.json> --media-id <id> --transcript <transcript.json> --out <file.srt|.vtt|.ass> [--format srt|vtt|ass]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "subtitles",
        domain: "audio",
        description: "Convert subtitle files between SRT, WebVTT (.vtt), and ASS formats",
        usage: "subtitles <file.srt|.vtt|.ass> --out <file.srt|.vtt|.ass> [--format srt|vtt|ass]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "template",
        domain: "composition",
        description: "Package a composition (and its nested comps and media) into a Motion Graphics Template JSON for `importTemplatePackage`",
        usage: "template <project.json> --composition <id> [--name <name>] --out <file.json>",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "render-queue",
        domain: "export",
        description: "Manage and execute persistent native render queue jobs (list, enqueue, run, cancel, retry, remove, clear-completed)",
        usage: "render-queue <list|enqueue|run|cancel|retry|remove|clear-completed> --store <render-queue.json> [...]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "proxy",
        domain: "media",
        description: "Generate a native hardware-accelerated edit proxy MP4 from a source video file",
        usage: "proxy <file> --out <file.mp4> [--max-width W] [--max-height H] [--bitrate BPS] [--gop G]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "thumbnail",
        domain: "media",
        description: "Extract a single PNG thumbnail from a source media file at a given timestamp in seconds",
        usage: "thumbnail <file> --at <seconds> --out <file.png> [--width W] [--height H]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "filmstrip",
        domain: "media",
        description: "Extract evenly spaced PNG filmstrip thumbnails across a source media file into an output directory",
        usage: "filmstrip <file> --out-dir <dir> [--count N] [--width W] [--height H]",
        mutates_files: true,
    },
    McpCliSubcommandMeta {
        name: "waveform",
        domain: "audio",
        description: "Compute audio waveform amplitude peaks JSON for a source media file",
        usage: "waveform <file> [--rate R]",
        mutates_files: false,
    },
    McpCliSubcommandMeta {
        name: "frame",
        domain: "media",
        description: "Extract a raw decoded source frame PNG from a single media file at a timestamp in seconds",
        usage: "frame <file> --at <seconds> --out <file.png> [--assume-transfer bt709|srgb] [--reading scene]",
        mutates_files: true,
    },
];

fn catalog_json_value() -> serde_json::Value {
    serde_json::json!({
        "schemaVersion": editor_core::project::SCHEMA_VERSION,
        "commands": Session::catalog(),
        "cliOnlyCommands": [
            {
                "name": "setMarkers",
                "domain": "timeline",
                "description": "Replace timeline markers (sorted and deduplicated by frame) via `editor apply`",
                "params": "{ markers: [{ id, frame, label?, color? }] }",
                "mutatesTimeline": true,
            }
        ],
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

fn run_catalog(json_output: bool) -> Result<(), String> {
    if json_output {
        let json = serde_json::to_string_pretty(&catalog_json_value())
            .map_err(|e| format!("serialize catalog: {e}"))?;
        println!("{json}");
    } else {
        for meta in COMMAND_CATALOG {
            println!(
                "{}\t{}\t{}\t{}",
                meta.domain, meta.name, meta.mutates_timeline, meta.description
            );
        }
    }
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

fn normalize_markers_command(val: &serde_json::Value) -> Result<Vec<serde_json::Value>, CliError> {
    let raw_markers = val
        .get("markers")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| structured_parse_error("setMarkers requires a `markers` array".into()))?;
    let mut normalized = Vec::with_capacity(raw_markers.len());
    for (idx, item) in raw_markers.iter().enumerate() {
        let obj = item
            .as_object()
            .ok_or_else(|| structured_parse_error(format!("markers[{idx}] must be an object")))?;
        let id = obj
            .get("id")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                structured_parse_error(format!("markers[{idx}].id must be a non-empty string"))
            })?;
        let frame = obj
            .get("frame")
            .and_then(serde_json::Value::as_i64)
            .filter(|f| *f >= 0)
            .ok_or_else(|| {
                structured_parse_error(format!("markers[{idx}].frame must be an integer >= 0"))
            })?;
        let mut out = serde_json::Map::new();
        out.insert("id".into(), serde_json::Value::String(id.to_owned()));
        out.insert("frame".into(), serde_json::json!(frame));
        if let Some(label) = obj.get("label") {
            let label_str = label.as_str().ok_or_else(|| {
                structured_parse_error(format!("markers[{idx}].label must be a string"))
            })?;
            out.insert(
                "label".into(),
                serde_json::Value::String(label_str.to_owned()),
            );
        }
        if let Some(color) = obj.get("color") {
            let color_str = color.as_str().ok_or_else(|| {
                structured_parse_error(format!("markers[{idx}].color must be a string"))
            })?;
            out.insert(
                "color".into(),
                serde_json::Value::String(color_str.to_owned()),
            );
        }
        normalized.push(serde_json::Value::Object(out));
    }
    normalized.sort_by(|a, b| {
        let fa = a
            .get("frame")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        let fb = b
            .get("frame")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        fa.cmp(&fb).then_with(|| {
            let ia = a
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let ib = b
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            ia.cmp(ib)
        })
    });
    Ok(normalized)
}

fn normalize_command_json(val: serde_json::Value) -> serde_json::Value {
    editor_core::commands::normalize_command_json(val)
}

fn apply_commands_to_file(
    project_file: &Path,
    command_spec: &str,
    base_revision: Option<u64>,
    target: ApplyTarget<'_>,
) -> Result<ApplyResult, CliError> {
    let _lock = match target {
        ApplyTarget::InPlace => {
            Some(editor_engine::api::acquire_project_lock(project_file).map_err(CliError::from)?)
        }
        ApplyTarget::DryRun | ApplyTarget::Out(_) => None,
    };
    let raw_project = std::fs::read_to_string(project_file)
        .map_err(|e| CliError::from(format!("{}: {e}", project_file.display())))?;
    let input_val: serde_json::Value = serde_json::from_str(&raw_project)
        .map_err(|e| structured_parse_error(format!("project is not JSON: {e}")))?;
    let initial_revision = input_val
        .get("revision")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(1);
    let mut session =
        Session::from_json(&raw_project, initial_revision).map_err(structured_session_error)?;

    let raw_command = read_command_spec(command_spec)?;
    let cmd_val: serde_json::Value = serde_json::from_str(&raw_command)
        .map_err(|e| structured_parse_error(format!("command is not JSON: {e}")))?;
    let (items, is_batch) = match cmd_val {
        serde_json::Value::Array(arr) => {
            if arr.is_empty() {
                return Err(structured_parse_error(
                    "command array must contain at least one command".into(),
                ));
            }
            (arr, true)
        }
        obj @ serde_json::Value::Object(_) => (vec![obj], false),
        _ => {
            return Err(structured_parse_error(
                "--command expects a JSON command object or array".into(),
            ));
        }
    };

    let mut deltas = Vec::with_capacity(items.len());
    let mut markers_override: Option<Vec<serde_json::Value>> = None;

    for (idx, item_val) in items.into_iter().enumerate() {
        let step_base = if idx == 0 {
            base_revision
        } else {
            Some(session.revision())
        };
        if item_val.get("op").and_then(serde_json::Value::as_str) == Some("setMarkers") {
            let normalized = normalize_markers_command(&item_val)?;
            let mut delta = session
                .apply(
                    Command::ApplyJsonPatch {
                        composition_id: None,
                        patch_json: "{\"ops\":[]}".into(),
                    },
                    step_base,
                )
                .map_err(structured_session_error)?;
            delta.command = "setMarkers".to_owned();
            markers_override = Some(normalized);
            deltas.push(delta);
        } else {
            let cmd: Command = serde_json::from_value(normalize_command_json(item_val))
                .map_err(|e| structured_parse_error(format!("invalid command: {e}")))?;
            validate_cli_command_ocio_pre(&cmd)?;
            let may_change_cm = cli_command_may_change_color_management(&cmd);
            let prev_cm = may_change_cm
                .then(|| session.project().color_management.clone())
                .flatten();
            let delta = session
                .apply(cmd, step_base)
                .map_err(structured_session_error)?;
            if may_change_cm
                && let Some(settings) = &session.project().color_management
                && prev_cm.as_ref() != Some(settings)
                && let Err(reason) = settings
                    .check()
                    .and_then(|()| editor_engine::color_kit::check_settings(settings))
            {
                return Err(structured_session_error(
                    editor_core::commands::SessionError::Invalid { reason },
                ));
            }
            deltas.push(delta);
        }
    }

    let serialized = session.to_json().map_err(structured_session_error)?;
    let mut out_val: serde_json::Value = serde_json::from_str(&serialized)
        .map_err(|e| CliError::from(format!("parse serialized project: {e}")))?;
    editor_core::project::merge_non_engine_metadata(&mut out_val, &input_val);
    if let Some(out_obj) = out_val.as_object_mut() {
        out_obj.insert("revision".into(), serde_json::json!(session.revision()));
        if let Some(markers) = markers_override
            && let Some(tl) = out_obj
                .get_mut("timeline")
                .and_then(serde_json::Value::as_object_mut)
        {
            tl.insert("markers".into(), serde_json::Value::Array(markers));
        }
    }

    let dest = target.as_path(project_file);
    if let Some(path) = dest {
        let mut formatted = serde_json::to_string_pretty(&out_val)
            .map_err(|e| CliError::from(format!("format project JSON: {e}")))?;
        formatted.push('\n');
        atomic_write_file(path, formatted.as_bytes()).map_err(CliError::from)?;
    }

    let last_delta = deltas
        .last()
        .cloned()
        .ok_or_else(|| CliError::from("no commands executed"))?;
    Ok(ApplyResult {
        revision: session.revision(),
        delta: last_delta,
        deltas: if is_batch { Some(deltas) } else { None },
        written: dest.is_some(),
    })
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
        Command::ApplyJsonPatch { .. }
        | Command::SetProjectMetadata {
            color_management: Some(_),
            ..
        } => true,
        Command::Batch { commands, .. } => {
            commands.iter().any(cli_command_may_change_color_management)
        }
        _ => false,
    }
}

fn atomic_write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let stem = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("project.json");
    let tmp_path = path.with_file_name(format!(".{stem}.tmp.{}.{nanos}", std::process::id()));
    let write_res = (|| -> Result<(), String> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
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
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!(
            "rename {} -> {}: {err}",
            tmp_path.display(),
            path.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(prefix: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "editor-cli-{prefix}-{}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn sample_v21_project() -> String {
        r##"{
  "schemaVersion": "2.1",
  "id": "proj-1",
  "name": "CLI Test Project",
  "metadata": {
    "width": 1280,
    "height": 720,
    "fps": 30,
    "backgroundColor": "#000000"
  },
  "media": {
    "m0": "clip.mp4"
  },
  "timeline": {
    "tracks": [
      { "id": "t0", "kind": "video", "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }
    ],
    "items": [
      {
        "id": "clip-0",
        "trackId": "t0",
        "from": 0,
        "durationInFrames": 90,
        "type": "image",
        "mediaId": "m0",
        "sourceWidth": 1280,
        "sourceHeight": 720
      }
    ],
    "transitions": [],
    "keyframes": [],
    "compositions": [],
    "markers": [
      { "id": "mk-0", "frame": 10, "label": "Start", "color": "#ffffff" }
    ]
  }
}"##
        .to_owned()
    }

    /// A 997 Hz sine at -20 dBFS in both channels of a 48 kHz 24-bit WAV reads -20.0 LUFS (BS.1770-5:
    /// 0 dBFS in one front channel is -3.01 LKFS, so two channels add 3.01 dB) and a -20 dBTP true-peak.
    #[test]
    fn loudness_reads_a_reference_tone_file_within_a_tenth_of_a_unit() {
        let tmp = TempDir::new("loudness");
        let path = tmp.0.join("tone.wav");
        let rate = 48_000_u32;
        let frames = rate as usize * 10;
        let amp = 10f64.powf(-20.0 / 20.0);
        let mut data = Vec::with_capacity(frames * 6);
        for i in 0..frames {
            let v = amp * (2.0 * std::f64::consts::PI * 997.0 * i as f64 / f64::from(rate)).sin();
            let q = (v * 8_388_607.0).round() as i32;
            for _ in 0..2 {
                data.extend_from_slice(&q.to_le_bytes()[..3]);
            }
        }
        let mut wav = Vec::with_capacity(44 + data.len());
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&2_u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 6).to_le_bytes());
        wav.extend_from_slice(&6_u16.to_le_bytes());
        wav.extend_from_slice(&24_u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data);
        std::fs::write(&path, wav).expect("write tone");

        let (meter, read) = measure_loudness(&path).expect("measure");
        assert_eq!(read, frames as u64);
        assert!(
            (meter.integrated() + 20.0).abs() < 0.1,
            "integrated {}",
            meter.integrated()
        );
        assert!(
            (meter.true_peak_db() + 20.0).abs() < 0.1,
            "true-peak {}",
            meter.true_peak_db()
        );
    }

    #[test]
    fn catalog_json_matches_command_catalog() {
        let val = catalog_json_value();
        assert_eq!(val["schemaVersion"], "2.1");
        let commands = val["commands"].as_array().expect("commands array");
        assert_eq!(commands.len(), COMMAND_CATALOG.len());
        for (entry, meta) in commands.iter().zip(COMMAND_CATALOG.iter()) {
            assert_eq!(entry["name"], meta.name);
            assert_eq!(entry["domain"], meta.domain);
            assert_eq!(entry["description"], meta.description);
            assert_eq!(entry["params"], meta.params);
            assert!(
                !meta.params.is_empty(),
                "command `{}` must declare parameter metadata",
                meta.name
            );
            assert_eq!(entry["mutatesTimeline"], meta.mutates_timeline);
        }
        let effects = val["effects"].as_array().expect("effects array");
        assert!(effects.len() >= 65, "expected 65+ GPU & warp effects");
        assert!(effects.iter().any(|e| e["kind"] == "gpu-invert"));
        assert!(effects.iter().any(|e| e["kind"] == "gpu-hue-curves"));
        assert!(effects.iter().any(|e| e["kind"] == "gpu-liquify"));
        let layer_styles = val["layerStyles"].as_array().expect("layerStyles array");
        assert_eq!(layer_styles.len(), 6);
        let gpu_tr = val["transitions"]["gpu"]
            .as_array()
            .expect("gpu transitions");
        let mask_tr = val["transitions"]["mask"]
            .as_array()
            .expect("mask transitions");
        assert!(gpu_tr.len() >= 20 && mask_tr.len() >= 20);
        let cli_only = val["cliOnlyCommands"].as_array().expect("cliOnlyCommands");
        assert!(cli_only.iter().any(|c| c["name"] == "setMarkers"));
        let cli_subs = val["cliSubcommands"].as_array().expect("cliSubcommands");
        assert_eq!(cli_subs.len(), MCP_CLI_ALLOWLIST.len());
        for expected in [
            "interchange",
            "loudness",
            "transcribe",
            "captions",
            "subtitles",
            "template",
            "render-queue",
            "proxy",
            "thumbnail",
            "filmstrip",
            "waveform",
            "frame",
        ] {
            assert!(
                cli_subs.iter().any(|s| s["name"] == expected),
                "missing `{expected}` in cliSubcommands"
            );
        }
        for excluded in ["apply", "render", "export"] {
            assert!(
                !cli_subs.iter().any(|s| s["name"] == excluded),
                "`{excluded}` must use its dedicated MCP tool, not cliSubcommands"
            );
        }
    }

    #[test]
    fn apply_single_and_batch_commands_updates_atomically_and_preserves_fields() {
        let tmp = TempDir::new("apply");
        let project_path = tmp.0.join("project.json");
        std::fs::write(&project_path, sample_v21_project()).expect("write project");

        let single_cmd =
            r#"{"op":"setTransform","itemId":"clip-0","transform":{"x":120,"y":45,"opacity":0.8}}"#;
        let out = apply_commands_to_file(&project_path, single_cmd, Some(1), ApplyTarget::InPlace)
            .expect("single apply");
        assert_eq!(out.revision, 2);
        assert_eq!(out.delta.command, "setTransform");
        assert!(out.written);

        let cmd_file = tmp.0.join("batch.json");
        std::fs::write(
            &cmd_file,
            r#"[
              {"op":"addEffect","itemId":"clip-0","effectId":"fx-1","kind":"gpu-brightness","params":{"amount":0.25}},
              {"op":"setGuide","itemId":"clip-0","isGuide":true}
            ]"#,
        )
        .expect("write batch file");

        let out_copy = tmp.0.join("project.out.json");
        let batch_spec = format!("@{}", cmd_file.display());
        let batch_out = apply_commands_to_file(
            &project_path,
            &batch_spec,
            Some(2),
            ApplyTarget::Out(&out_copy),
        )
        .expect("batch apply");
        assert_eq!(batch_out.revision, 4);
        assert_eq!(batch_out.deltas.as_ref().map(Vec::len), Some(2));
        assert!(batch_out.written);

        let updated: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&out_copy).expect("read out"))
                .expect("parse out");
        assert_eq!(updated["schemaVersion"], "2.1");
        assert_eq!(updated["id"], "proj-1");
        assert_eq!(updated["name"], "CLI Test Project");
        assert_eq!(updated["revision"], 4);
        assert_eq!(updated["timeline"]["markers"][0]["id"], "mk-0");
        assert_eq!(updated["timeline"]["items"][0]["isGuide"], true);
        assert_eq!(
            updated["timeline"]["items"][0]["effects"][0]["effect"]["gpuEffectType"],
            "gpu-brightness"
        );
    }

    #[test]
    fn apply_rejects_stale_base_revision_and_v15_schema_without_writing() {
        let tmp = TempDir::new("conflict");
        let project_path = tmp.0.join("project.json");
        let initial = sample_v21_project();
        std::fs::write(&project_path, &initial).expect("write project");

        let err = match apply_commands_to_file(
            &project_path,
            r#"{"op":"setGuide","itemId":"clip-0","isGuide":true}"#,
            Some(99),
            ApplyTarget::InPlace,
        ) {
            Ok(_) => panic!("expected revision conflict"),
            Err(e) => e,
        };
        let CliError::Structured(json_err) = err else {
            panic!("expected structured error");
        };
        let parsed: serde_json::Value = serde_json::from_str(&json_err).expect("json error");
        assert_eq!(parsed["error"], "revisionConflict");
        assert_eq!(parsed["expected"], 99);
        assert_eq!(parsed["actual"], 1);
        assert_eq!(
            std::fs::read_to_string(&project_path).expect("read unchanged"),
            initial
        );

        let v15_path = tmp.0.join("v15.json");
        std::fs::write(
            &v15_path,
            r#"{"schemaVersion":15,"metadata":{"width":1280,"height":720,"fps":30},"timeline":{"tracks":[],"items":[],"transitions":[],"keyframes":[]}}"#,
        )
        .expect("write v15");
        let v15_err = apply_commands_to_file(
            &v15_path,
            r#"{"op":"setProjectMetadata","width":1920}"#,
            None,
            ApplyTarget::InPlace,
        );
        assert!(v15_err.is_err());
    }

    #[test]
    fn apply_set_markers_enforces_revision_and_sorts_markers() {
        let tmp = TempDir::new("markers");
        let project_path = tmp.0.join("project.json");
        std::fs::write(&project_path, sample_v21_project()).expect("write project");

        let res = apply_commands_to_file(
            &project_path,
            r##"{"op":"setMarkers","markers":[{"id":"b","frame":30,"label":"Beat 2"},{"id":"a","frame":15,"label":"Beat 1","color":"#ff5500"}]}"##,
            Some(1),
            ApplyTarget::InPlace,
        )
        .expect("setMarkers");
        assert_eq!(res.revision, 2);
        assert_eq!(res.delta.command, "setMarkers");

        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&project_path).expect("read"))
                .expect("json");
        assert_eq!(saved["revision"], 2);
        assert_eq!(saved["timeline"]["markers"][0]["id"], "a");
        assert_eq!(saved["timeline"]["markers"][1]["id"], "b");
    }

    #[test]
    fn apply_in_place_concurrent_same_base_revision_allows_only_one_winner() {
        let tmp = TempDir::new("concurrent-lock");
        let project_path = tmp.0.join("project.json");
        std::fs::write(&project_path, sample_v21_project()).expect("write project");

        let barrier = std::sync::Barrier::new(4);
        let results: Vec<Result<ApplyResult, CliError>> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..4)
                .map(|_| {
                    let barrier = &barrier;
                    let project_path = &project_path;
                    s.spawn(move || {
                        barrier.wait();
                        apply_commands_to_file(
                            project_path,
                            r#"{"op":"setProjectMetadata","width":1920}"#,
                            Some(1),
                            ApplyTarget::InPlace,
                        )
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("thread join"))
                .collect()
        });

        let winners = results.iter().filter(|r| r.is_ok()).count();
        let conflicts = results
            .iter()
            .filter(|r| match r {
                Err(CliError::Structured(json_err)) => {
                    serde_json::from_str::<serde_json::Value>(json_err)
                        .is_ok_and(|v| v["error"] == "revisionConflict")
                }
                _ => false,
            })
            .count();
        assert_eq!(winners, 1, "expected exactly 1 writer to succeed");
        assert_eq!(conflicts, 3, "expected 3 writers to hit revisionConflict");

        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&project_path).expect("read saved"))
                .expect("valid json after concurrent apply");
        assert_eq!(saved["revision"], 2);
        assert_eq!(saved["metadata"]["width"], 1920);
    }

    #[test]
    fn apply_in_place_preserves_ui_metadata_fields() {
        let tmp = TempDir::new("ui-meta");
        let project_path = tmp.0.join("project.json");
        let with_ui = r##"{
  "schemaVersion": "2.1",
  "id": "proj-ui",
  "name": "UI Project",
  "description": "Keep this description",
  "createdAt": 1700000000000,
  "thumbnailId": "project:proj-ui:cover",
  "metadata": { "width": 1280, "height": 720, "fps": 30, "backgroundColor": "#000000" },
  "media": { "m0": "clip.mp4" },
  "timeline": {
    "zoomLevel": 1.5,
    "tracks": [
      { "id": "t0", "name": "V1", "kind": "video", "height": 80, "visible": true, "solo": false, "muted": false, "order": 0, "items": [] },
      { "id": "t1", "name": "A1", "kind": "audio", "height": 64, "visible": true, "solo": false, "muted": false, "order": 1, "items": [] }
    ],
    "items": [
      { "id": "clip-0", "trackId": "t0", "from": 0, "durationInFrames": 90, "type": "image", "mediaId": "m0", "label": "Clip Hero", "sourceWidth": 1280, "sourceHeight": 720 }
    ],
    "transitions": [],
    "keyframes": [],
    "compositions": []
  }
}"##;
        std::fs::write(&project_path, with_ui).expect("write");

        let res = apply_commands_to_file(
            &project_path,
            r#"{"op":"setProjectMetadata","width":1920}"#,
            Some(1),
            ApplyTarget::InPlace,
        )
        .expect("apply");
        assert_eq!(res.revision, 2);

        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&project_path).expect("read"))
                .expect("json");
        assert_eq!(saved["id"], "proj-ui");
        assert_eq!(saved["name"], "UI Project");
        assert_eq!(saved["description"], "Keep this description");
        assert_eq!(saved["createdAt"], 1700000000000i64);
        assert_eq!(saved["thumbnailId"], "project:proj-ui:cover");
        assert_eq!(saved["timeline"]["zoomLevel"], 1.5);
        assert_eq!(saved["timeline"]["tracks"][0]["name"], "V1");
        assert_eq!(saved["timeline"]["tracks"][0]["height"], 80);
        assert_eq!(saved["timeline"]["tracks"][1]["kind"], "audio");
        assert_eq!(saved["timeline"]["items"][0]["label"], "Clip Hero");
        assert_eq!(saved["metadata"]["width"], 1920);
    }

    #[test]
    fn apply_checks_color_management_config_and_scene_linear_working_space() {
        let tmp = TempDir::new("color-mgmt-apply");
        let project_path = tmp.0.join("project.json");
        let original = sample_v21_project();
        std::fs::write(&project_path, &original).expect("write");

        // Reject missing custom .ocio file.
        let missing_cmd = serde_json::json!({
            "op": "setProjectMetadata",
            "colorManagement": {
                "config": "/nonexistent/does-not-exist.ocio",
                "workingSpace": "ACEScg",
                "display": "sRGB - Display",
                "view": "ACES 2.0 - SDR 100 nits (Rec.709)",
                "hdrView": "ACES 2.0 - HDR 1000 nits (P3 D65)"
            }
        })
        .to_string();
        assert!(
            apply_commands_to_file(&project_path, &missing_cmd, Some(1), ApplyTarget::InPlace)
                .is_err(),
            "missing .ocio file must be rejected by editor apply"
        );

        // Reject non-scene-linear log working space (ACEScct).
        let log_ws_cmd = serde_json::json!({
            "op": "setProjectMetadata",
            "colorManagement": {
                "config": editor_core::project::ColorManagement::STUDIO_CONFIG,
                "workingSpace": "ACEScct",
                "display": "sRGB - Display",
                "view": "ACES 2.0 - SDR 100 nits (Rec.709)",
                "hdrView": "ACES 2.0 - HDR 1000 nits (P3 D65)"
            }
        })
        .to_string();
        let err =
            match apply_commands_to_file(&project_path, &log_ws_cmd, Some(1), ApplyTarget::InPlace)
            {
                Ok(_) => panic!("ACEScct working space must be rejected by editor apply"),
                Err(e) => e,
            };
        let err_text = match err {
            CliError::Structured(s) | CliError::Message(s) => s,
        };
        assert!(
            err_text.contains("scene-linear"),
            "ACEScct rejection must mention scene-linear: {err_text}"
        );

        // Reject unsafe UNC path.
        let unc_cmd = serde_json::json!({
            "op": "setProjectMetadata",
            "colorManagement": {
                "config": r"\\server\share\evil.ocio",
                "workingSpace": "ACEScg",
                "display": "sRGB - Display",
                "view": "ACES 2.0 - SDR 100 nits (Rec.709)",
                "hdrView": "ACES 2.0 - HDR 1000 nits (P3 D65)"
            }
        })
        .to_string();
        assert!(
            apply_commands_to_file(&project_path, &unc_cmd, Some(1), ApplyTarget::InPlace).is_err(),
            "UNC path must be rejected by editor apply"
        );

        // File must remain untouched after all rejected commands.
        assert_eq!(std::fs::read_to_string(&project_path).unwrap(), original);

        // Valid ACEScg configuration succeeds.
        let valid_cmd = serde_json::json!({
            "op": "setProjectMetadata",
            "colorManagement": {
                "config": editor_core::project::ColorManagement::STUDIO_CONFIG,
                "workingSpace": "ACEScg",
                "display": "sRGB - Display",
                "view": "ACES 2.0 - SDR 100 nits (Rec.709)",
                "hdrView": "ACES 2.0 - HDR 1000 nits (P3 D65)"
            }
        })
        .to_string();
        let res = apply_commands_to_file(&project_path, &valid_cmd, Some(1), ApplyTarget::InPlace)
            .expect("valid ACEScg config must succeed");
        assert_eq!(res.revision, 2);
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&project_path).unwrap()).unwrap();
        assert_eq!(
            saved["metadata"]["colorManagement"]["workingSpace"],
            "ACEScg"
        );
    }

    #[test]
    fn cli_render_queue_enqueue_cancel_retry_and_clear_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "editor-cli-render-queue-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let proj = dir.join("project.json");
        let store = dir.join("render-queue.json");
        let out = dir.join("plate.mov");
        let doc = serde_json::json!({
            "schemaVersion": "2.1",
            "id": "cli-rq",
            "name": "CLI Queue Test",
            "metadata": { "width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000" },
            "media": {},
            "timeline": {
                "tracks": [{ "id": "v1", "name": "V1", "kind": "video", "order": 0, "items": [] }],
                "items": [],
                "transitions": [],
                "keyframes": [],
                "compositions": [],
                "markers": []
            }
        });
        std::fs::write(&proj, serde_json::to_string(&doc).unwrap()).unwrap();

        let args =
            |items: &[&str]| -> Vec<String> { items.iter().map(|s| (*s).to_string()).collect() };
        let store_s = store.to_string_lossy().into_owned();
        let proj_s = proj.to_string_lossy().into_owned();
        let out_s = out.to_string_lossy().into_owned();

        run_render_queue(&args(&[
            "enqueue",
            &proj_s,
            "--store",
            &store_s,
            "--out",
            &out_s,
            "--codec",
            "prores_4444",
            "--alpha",
            "straight",
            "--audio-codec",
            "none",
        ]))
        .unwrap();

        let q = editor_engine::render_queue::RenderQueue::open_with_executor(
            &store,
            std::sync::Arc::new(editor_engine::render_queue::DefaultExportExecutor::default()),
            false,
        )
        .unwrap();
        let snap = q.snapshot();
        assert_eq!(snap.jobs.len(), 1);
        assert_eq!(snap.jobs[0].spec.codec, "prores_4444");
        assert_eq!(snap.jobs[0].spec.alpha_mode, "straight");
        let job_id = snap.jobs[0].id.clone();
        drop(q);

        run_render_queue(&args(&["cancel", "--store", &store_s, "--id", &job_id])).unwrap();
        run_render_queue(&args(&["retry", "--store", &store_s, "--id", &job_id])).unwrap();
        run_render_queue(&args(&["cancel", "--store", &store_s, "--id", &job_id])).unwrap();
        run_render_queue(&args(&["clear-completed", "--store", &store_s])).unwrap();

        let q2 = editor_engine::render_queue::RenderQueue::open_with_executor(
            &store,
            std::sync::Arc::new(editor_engine::render_queue::DefaultExportExecutor::default()),
            false,
        )
        .unwrap();
        assert!(q2.snapshot().jobs.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_apply_and_session_eval_run_cleanly_from_1_mib_thread() {
        let handle = std::thread::Builder::new()
            .name("test-1mib-stack".into())
            .stack_size(1024 * 1024)
            .spawn(|| {
                let tmp = TempDir::new("stack-1mib");
                let project_path = tmp.0.join("project.json");
                std::fs::write(&project_path, sample_v21_project()).expect("write project");

                // 1. Verify CLI's 8 MiB stack trampoline executes a complex command batch from a 1 MiB caller.
                let batch_path = project_path.clone();
                let batch_res = run_with_cli_stack(move || {
                    let batch = serde_json::json!([
                        {
                            "op": "setTransform",
                            "itemId": "clip-0",
                            "transform": { "x": 120, "y": 40, "rotation": 15 }
                        },
                        {
                            "op": "setKeyframe",
                            "itemId": "clip-0",
                            "property": "x",
                            "frame": 0,
                            "value": 100.0,
                            "easing": "linear"
                        },
                        {
                            "op": "setKeyframe",
                            "itemId": "clip-0",
                            "property": "x",
                            "frame": 30,
                            "value": 300.0,
                            "easing": "linear"
                        },
                        {
                            "op": "setPropertyExpression",
                            "itemId": "clip-0",
                            "target_property": "x",
                            "source": "value + 25",
                            "enabled": true
                        },
                        {
                            "op": "insertEdit",
                            "source": { "mediaId": "m0", "kind": "image", "sourceIn": 0, "sourceOut": 30 },
                            "record_in": 30,
                            "video_track_id": "v2",
                            "video_item_id": "clip-1",
                            "new_tracks": [
                                { "id": "v2", "order": 1.0, "visible": true, "solo": false, "muted": false, "volume": 0.0 }
                            ]
                        }
                    ])
                    .to_string();
                    apply_commands_to_file(&batch_path, &batch, Some(1), ApplyTarget::InPlace)
                })
                .expect("trampolined apply on 1 MiB caller");
                assert_eq!(batch_res.revision, 6);

                // 2. Verify synchronous Session parsing, command application, undo/redo, and expression
                // evaluation also fit directly inside a 1 MiB stack without overflowing.
                let updated_json = std::fs::read_to_string(&project_path).expect("read updated");
                let mut session = Session::from_json(&updated_json, 6).expect("session from_json");
                let render_project =
                    Project::parse_for_render(&updated_json).expect("parse_for_render");
                let scene = editor_core::compose::Scene::root(&render_project);
                let evaluated = editor_core::graph::world(&scene, "clip-0", 15.0, scene.fps)
                    .expect("world transform");
                assert!(
                    (evaluated.x - 225.0).abs() < 1e-6,
                    "expected post-expression x=225.0, got {}",
                    evaluated.x
                );
                let prop = editor_core::graph::property_value(
                    &scene,
                    "clip-0",
                    &editor_types::property::PropertyId::X,
                    15.0,
                    scene.fps,
                )
                .expect("property_value");
                assert_eq!(prop, editor_types::property::PropertyValue::Scalar(225.0));

                session
                    .apply(
                        Command::SetGuide {
                            composition_id: None,
                            item_id: "clip-0".into(),
                            is_guide: true,
                        },
                        Some(6),
                    )
                    .expect("apply on 1 MiB stack");
                session.undo(None).expect("undo on 1 MiB stack");
                session.redo(None).expect("redo on 1 MiB stack");
            })
            .expect("spawn 1 MiB thread");
        handle.join().expect("1 MiB stack thread completed cleanly");
    }
}
