#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

//! Isolated out-of-process audio plugin worker binary (`editor-audio-worker`).
//!
//! Modes:
//! - `--scan <format> <path>`: inspects a CLAP/VST3/AU bundle and writes JSON descriptors to stdout.
//! - `--shm <name> --format <fmt> --plugin-id <id> [--plugin-path <path>] [--sample-rate <hz>]
//!   [--latency <samples>] [--gain <f32>]`: attaches to shared memory and processes stereo blocks.

use editor_audio_host::scanner::probe_bundle_in_process;
use editor_audio_host::worker::{WorkerRunArgs, run_worker};
use editor_audio_host::{DEFAULT_SAMPLE_RATE, PluginFormat};
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--scan") {
        let (Some(fmt_str), Some(path_str)) = (args.get(1), args.get(2)) else {
            eprintln!("usage: editor-audio-worker --scan <clap|vst3|audioUnit> <path>");
            return ExitCode::from(2);
        };
        let Some(format) = PluginFormat::parse(fmt_str) else {
            eprintln!("unknown plugin format `{fmt_str}`");
            return ExitCode::from(2);
        };
        return match probe_bundle_in_process(format, Path::new(path_str)) {
            Ok(list) => match serde_json::to_string(&list) {
                Ok(json) => {
                    println!("{json}");
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("failed to serialize descriptors: {err}");
                    ExitCode::FAILURE
                }
            },
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        };
    }

    let mut shm_name = None;
    let mut format = None;
    let mut plugin_path = String::new();
    let mut plugin_id = None;
    let mut sample_rate = DEFAULT_SAMPLE_RATE;
    let mut initial_latency = 0u32;
    let mut initial_gain = 1.0_f32;
    let mut watch_parent_stdin = false;

    let mut i = 0;
    while i < args.len() {
        let key = args[i].as_str();
        if key == "--watch-parent-stdin" {
            watch_parent_stdin = true;
            i += 1;
            continue;
        }
        let val = args.get(i + 1).map(String::as_str);
        match (key, val) {
            ("--shm", Some(v)) => {
                shm_name = Some(v.to_owned());
                i += 2;
            }
            ("--format", Some(v)) => {
                format = PluginFormat::parse(v);
                i += 2;
            }
            ("--plugin-path", Some(v)) => {
                plugin_path = v.to_owned();
                i += 2;
            }
            ("--plugin-id", Some(v)) => {
                plugin_id = Some(v.to_owned());
                i += 2;
            }
            ("--sample-rate", Some(v)) => {
                if let Ok(sr) = v.parse::<u32>()
                    && sr > 0
                {
                    sample_rate = sr;
                }
                i += 2;
            }
            ("--latency", Some(v)) => {
                if let Ok(l) = v.parse::<u32>() {
                    initial_latency = l;
                }
                i += 2;
            }
            ("--gain", Some(v)) => {
                if let Ok(g) = v.parse::<f32>()
                    && g.is_finite()
                {
                    initial_gain = g;
                }
                i += 2;
            }
            _ => {
                i += 1;
            }
        }
    }

    let (Some(shm_name), Some(format), Some(plugin_id)) = (shm_name, format, plugin_id) else {
        eprintln!(
            "usage: editor-audio-worker --shm <name> --format <fmt> --plugin-id <id> [--plugin-path <path>]"
        );
        return ExitCode::from(2);
    };

    let run_args = WorkerRunArgs {
        shm_name,
        format,
        plugin_path,
        plugin_id,
        sample_rate,
        initial_latency,
        initial_gain,
        watch_parent_stdin,
    };
    match run_worker(&run_args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}
