#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

//! Isolated out-of-process OpenFX 1.5 image effect worker binary (`editor-ofx-worker`).
//!
//! Modes:
//! - `--scan <dir_or_bundle>`: discovers and probes OpenFX 1.5 `.ofx.bundle` / `.ofx` binaries
//!   under `<dir_or_bundle>` (each binary probed in an isolated child process when scanning a
//!   directory) and prints the JSON [`OfxScanReport`] to stdout.
//! - `--probe <ofx_binary>`: loads a single `.ofx` binary in-process and prints its JSON
//!   `Vec<OfxPluginDescriptor>` to stdout.
//! - `--list-builtins`: prints JSON descriptors for built-in OpenFX 1.5 reference plugins.
//! - `--shm <name> --plugin-id <id> [--plugin-path <path>] --max-width <w> --max-height <h>`:
//!   attaches to the shared-memory RGBA float32 frame channel and serves render requests.

use editor_plugins::ofx::scanner::PROBE_JSON_SENTINEL;
use editor_plugins::ofx::worker::{OfxWorkerRunArgs, run_ofx_worker};
use editor_plugins::{builtin_ofx_descriptors, probe_ofx_binary_in_process, scan_ofx_plugins};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.first().map(String::as_str) == Some("--list-builtins") {
        return match serde_json::to_string_pretty(&builtin_ofx_descriptors()) {
            Ok(json) => {
                println!("{json}");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("failed to serialize built-in OpenFX descriptors: {err}");
                ExitCode::FAILURE
            }
        };
    }

    if args.first().map(String::as_str) == Some("--probe") {
        let Some(path_str) = args.get(1) else {
            eprintln!("usage: editor-ofx-worker --probe <ofx_binary>");
            return ExitCode::from(2);
        };
        return match probe_ofx_binary_in_process(Path::new(path_str)) {
            Ok(list) => match serde_json::to_string(&list) {
                Ok(json) => {
                    println!("\n{PROBE_JSON_SENTINEL}\n{json}");
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("failed to serialize OpenFX descriptors: {err}");
                    ExitCode::FAILURE
                }
            },
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        };
    }

    if args.first().map(String::as_str) == Some("--scan") {
        let Some(target) = args.get(1) else {
            eprintln!("usage: editor-ofx-worker --scan <dir_or_bundle>");
            return ExitCode::from(2);
        };
        let self_exe = std::env::current_exe().ok();
        let report = scan_ofx_plugins(
            &[PathBuf::from(target)],
            false,
            true,
            false,
            self_exe.as_deref(),
        );
        return match serde_json::to_string_pretty(&report) {
            Ok(json) => {
                println!("{json}");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("failed to serialize scan report: {err}");
                ExitCode::FAILURE
            }
        };
    }

    let mut shm_name = None;
    let mut plugin_id = None;
    let mut plugin_path = None;
    let mut max_width: u32 = 1920;
    let mut max_height: u32 = 1080;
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
            ("--plugin-id", Some(v)) => {
                plugin_id = Some(v.to_owned());
                i += 2;
            }
            ("--plugin-path", Some(v)) => {
                plugin_path = Some(v.to_owned());
                i += 2;
            }
            ("--max-width", Some(v)) => {
                if let Ok(w) = v.parse::<u32>()
                    && w > 0
                {
                    max_width = w;
                }
                i += 2;
            }
            ("--max-height", Some(v)) => {
                if let Ok(h) = v.parse::<u32>()
                    && h > 0
                {
                    max_height = h;
                }
                i += 2;
            }
            _ => {
                i += 1;
            }
        }
    }

    let (Some(shm_name), Some(plugin_id)) = (shm_name, plugin_id) else {
        eprintln!(
            "usage: editor-ofx-worker --shm <name> --plugin-id <id> [--plugin-path <path>] [--max-width <w>] [--max-height <h>]"
        );
        return ExitCode::from(2);
    };

    let run_args = OfxWorkerRunArgs {
        shm_name,
        plugin_id,
        plugin_path,
        max_width,
        max_height,
        watch_parent_stdin,
    };
    match run_ofx_worker(&run_args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}
