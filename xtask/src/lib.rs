//! Shared workspace verification and boundary-check helpers for the `editor` workspace and the
//! outer monorepo `xtask`.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub mod gen_types;
mod gen_types_index;
pub mod private_refs;
pub mod receipt;

pub use receipt::EngineReceipt;

pub use gen_types::{generated_ts_drift_problems, write_session_commands_ts};

fn has_cargo_subcommand(cargo: &str, path: &std::ffi::OsStr, subcommand: &str) -> bool {
    Command::new(cargo)
        .args([subcommand, "--version"])
        .env("PATH", path)
        .env_remove("CARGO_PKG_NAME")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

pub fn has_cargo_nextest(cargo: &str, path: &std::ffi::OsStr) -> bool {
    has_cargo_subcommand(cargo, path, "nextest")
}

pub fn has_cargo_machete(cargo: &str, path: &std::ffi::OsStr) -> bool {
    has_cargo_subcommand(cargo, path, "machete")
}

pub fn cargo_cmd(
    cargo: &str,
    cwd: &Path,
    path: &std::ffi::OsStr,
    extra_envs: &[(&'static str, PathBuf)],
    args: &[&str],
) -> Command {
    let mut cmd = Command::new(cargo);
    cmd.args(args).current_dir(cwd).env("PATH", path);
    // `cargo xtask` is a `cargo run`, which sets this for us; cargo-machete reads it as being run by hand, and takes its
    // own subcommand name for a path.
    cmd.env_remove("CARGO_PKG_NAME");
    for (k, v) in extra_envs {
        cmd.env(k, v);
    }
    cmd
}

/// Clippy and every test of a workspace: what a receipt (`receipt.rs`) stands for. `run` takes a name and cargo's
/// arguments, and reports its own failure.
pub fn engine_checks(run_cargo: &dyn Fn(&str, &[&str]) -> bool, use_nextest: bool) -> bool {
    if !run_cargo(
        "clippy",
        &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
    ) {
        return false;
    }
    if !run_cargo(
        "build editor-audio-worker",
        &[
            "build",
            "-p",
            "editor-audio-host",
            "--bin",
            "editor-audio-worker",
        ],
    ) {
        return false;
    }
    if !run_cargo(
        "build editor-ofx-worker",
        &[
            "build",
            "-p",
            "editor-plugins",
            "--bin",
            "editor-ofx-worker",
        ],
    ) {
        return false;
    }
    if use_nextest {
        if !run_cargo(
            "test (workspace via nextest)",
            &["nextest", "run", "--workspace", "--no-tests=pass"],
        ) {
            return false;
        }
        if !run_cargo("doctests (workspace)", &["test", "--workspace", "--doc"]) {
            return false;
        }
    } else if cfg!(windows) {
        if !run_cargo(
            "test (workspace excl. editor-gpu)",
            &["test", "--workspace", "--exclude", "editor-gpu"],
        ) {
            return false;
        }
        if !run_cargo(
            "test (editor-gpu serialized)",
            &["test", "-p", "editor-gpu", "--", "--test-threads=1"],
        ) {
            return false;
        }
    } else if !run_cargo("test", &["test", "--workspace"]) {
        return false;
    }
    true
}

/// What a reused receipt does not cover: this crate's tests also read the desktop sources.
pub fn xtask_checks(run_cargo: &dyn Fn(&str, &[&str]) -> bool) -> bool {
    run_cargo(
        "clippy xtask",
        &[
            "clippy",
            "-p",
            "xtask",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
    ) && run_cargo("test xtask", &["test", "-p", "xtask"])
}

/// The `editor` binary this run just built. Without it the MCP tests take the first binary they find, release
/// before debug, and a stale release build left in the checkout answers with an old command catalog.
pub fn built_editor_cli(root: &Path) -> PathBuf {
    let target = match std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from) {
        Some(dir) if dir.is_absolute() => dir,
        Some(dir) => root.join(dir),
        None => root.join("target"),
    };
    target
        .join("debug")
        .join(format!("editor{}", std::env::consts::EXE_SUFFIX))
}

pub fn npm_cmd(
    desktop: &Path,
    path: &std::ffi::OsStr,
    extra_envs: &[(&'static str, PathBuf)],
    args: &[&str],
) -> Command {
    // npm is a .cmd script on Windows, which only cmd.exe runs
    let mut npm = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "npm"]);
        c
    } else {
        Command::new("npm")
    };
    npm.args(args).current_dir(desktop).env("PATH", path);
    for (k, v) in extra_envs {
        npm.env(k, v);
    }
    npm
}

pub fn run_captured(name: &str, cmd: &mut Command) -> Result<(), String> {
    let started = std::time::Instant::now();
    let out = cmd
        .output()
        .map_err(|err| format!("verify: FAILED at {name} ({err})"))?;
    if !out.status.success() {
        let mut msg = format!("verify: FAILED at {name}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        if !stdout.trim().is_empty() {
            msg.push_str("\n--- stdout ---\n");
            msg.push_str(stdout.trim_end());
        }
        if !stderr.trim().is_empty() {
            msg.push_str("\n--- stderr ---\n");
            msg.push_str(stderr.trim_end());
        }
        return Err(msg);
    }
    println!(
        "verify: {name} ok ({:.1} s)",
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

pub fn vendor_first(root: &Path, rel: &str) -> Option<PathBuf> {
    let direct = root.join(rel);
    if direct.exists() {
        return Some(direct);
    }
    root.parent()
        .map(|parent| parent.join(rel))
        .filter(|candidate| candidate.exists())
}

fn resolve_vendor(root: &Path, rel: &str, check_parent: bool) -> Option<PathBuf> {
    if check_parent {
        vendor_first(root, rel)
    } else {
        let path = root.join(rel);
        path.exists().then_some(path)
    }
}

pub fn runtime_envs(root: &Path, check_parent: bool) -> Vec<(&'static str, PathBuf)> {
    let mut envs = Vec::new();
    if cfg!(windows)
        && std::env::var_os("EDITOR_DXC_DLL").is_none()
        && let Some(dll) = resolve_vendor(
            root,
            "vendor/dxc/windows-x86_64/dxcompiler.dll",
            check_parent,
        )
    {
        envs.push(("EDITOR_DXC_DLL", dll));
    }
    if std::env::var_os("EDITOR_FFMPEG_LIBDIR").is_none() {
        let rel = if cfg!(windows) {
            "vendor/ffmpeg/windows-x86_64/bin"
        } else if cfg!(target_os = "macos") {
            "vendor/ffmpeg/macos-arm64/lib"
        } else {
            "vendor/ffmpeg/linux-x86_64/lib"
        };
        if let Some(dir) = resolve_vendor(root, rel, check_parent) {
            envs.push(("EDITOR_FFMPEG_LIBDIR", dir));
        }
    }
    if std::env::var_os("EDITOR_ONNXRUNTIME_PATH").is_none() {
        let rel = if cfg!(windows) {
            "vendor/onnxruntime/windows-x64/onnxruntime.dll"
        } else if cfg!(target_os = "macos") {
            "vendor/onnxruntime/macos-arm64/libonnxruntime.dylib"
        } else {
            "vendor/onnxruntime/linux-x64/libonnxruntime.so"
        };
        if let Some(lib) = resolve_vendor(root, rel, check_parent) {
            envs.push(("EDITOR_ONNXRUNTIME_PATH", lib));
        }
    }
    envs
}

/// On Windows put `vendor/ffmpeg/windows-x86_64/bin`, `vendor/dxc/windows-x86_64`, and `vendor/onnxruntime/windows-x64` first on PATH so tests load the workspace DLLs.
pub fn search_path(root: &Path, check_parent: bool) -> std::ffi::OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    if !cfg!(windows) {
        return path;
    }
    let mut dirs = Vec::new();
    for rel in [
        "vendor/ffmpeg/windows-x86_64/bin",
        "vendor/dxc/windows-x86_64",
        "vendor/onnxruntime/windows-x64",
    ] {
        if let Some(dir) = resolve_vendor(root, rel, check_parent) {
            dirs.push(dir);
        }
    }
    dirs.extend(std::env::split_paths(&path));
    std::env::join_paths(dirs).unwrap_or(path)
}

pub fn cargo_metadata(root: &Path) -> Result<Value, String> {
    let out = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["metadata", "--format-version", "1"])
        .current_dir(root)
        .output()
        .expect("cargo metadata");
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned());
    }
    Ok(serde_json::from_slice(&out.stdout).expect("metadata JSON"))
}

pub fn workspace_members(meta: &Value) -> Vec<&str> {
    meta["workspace_members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect()
}

pub fn workspace_packages<'a>(meta: &'a Value, members: &[&str]) -> Vec<&'a Value> {
    meta["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| members.contains(&p["id"].as_str().unwrap()))
        .collect()
}

pub fn package_rel_dir(package: &Value, root: &Path) -> PathBuf {
    let manifest = PathBuf::from(package["manifest_path"].as_str().unwrap());
    manifest
        .parent()
        .unwrap()
        .strip_prefix(root)
        .unwrap()
        .to_path_buf()
}

mod boundaries;
mod checks;
mod invariants;
pub use boundaries::*;
pub use checks::*;
pub use invariants::*;

pub const MAX_RUST_FILE_LINES: usize = 900;
pub const MAX_LARGE_RUST_FILE_CAPS: usize = 76;
pub const LARGE_RUST_FILE_CAPS: &[(&str, usize)] = &[
    ("crates/editor-audio-host/src/ffi/clap.rs", 947),
    ("crates/editor-bridge/src/playback.rs", 1982),
    ("crates/editor-core/src/commands/mod.rs", 1056),
    ("crates/editor-core/src/commands/multicam.rs", 1195),
    (
        "crates/editor-core/src/commands/nle_trim/editorial.rs",
        2051,
    ),
    ("crates/editor-core/src/commands/nle_trim/plans.rs", 984),
    ("crates/editor-core/src/commands/nle_trim/window.rs", 1124),
    ("crates/editor-core/src/commands/structure.rs", 2043),
    ("crates/editor-core/src/commands/track.rs", 1130),
    ("crates/editor-core/src/commands/transcript.rs", 2036),
    ("crates/editor-core/src/cube.rs", 1131),
    ("crates/editor-core/src/effects.rs", 2543),
    ("crates/editor-core/src/expression/ae.rs", 1321),
    ("crates/editor-core/src/expression/builtins.rs", 1182),
    ("crates/editor-core/src/expression/eval.rs", 2161),
    ("crates/editor-core/src/expression/parser.rs", 1365),
    ("crates/editor-core/src/graph.rs", 2421),
    ("crates/editor-core/src/interchange/aaf.rs", 2858),
    ("crates/editor-core/src/interchange/fcpxml.rs", 2079),
    ("crates/editor-core/src/interchange/mod.rs", 1300),
    ("crates/editor-core/src/interchange/otio.rs", 1368),
    ("crates/editor-core/src/keyframes.rs", 962),
    ("crates/editor-core/src/outline.rs", 1058),
    ("crates/editor-core/src/particles.rs", 1368),
    ("crates/editor-core/src/project/audio.rs", 1231),
    ("crates/editor-core/src/project/io/items.rs", 1350),
    ("crates/editor-core/src/project/io/keyframes.rs", 1072),
    ("crates/editor-core/src/project/io/patch.rs", 1562),
    ("crates/editor-core/src/project/io/read.rs", 1044),
    ("crates/editor-core/src/project/io/text_shape.rs", 1466),
    ("crates/editor-core/src/puppet.rs", 3085),
    ("crates/editor-core/src/render_plan/builder.rs", 995),
    ("crates/editor-core/src/scene3d.rs", 1120),
    ("crates/editor-core/src/shape.rs", 1406),
    ("crates/editor-core/src/shape_ops.rs", 1839),
    ("crates/editor-core/src/subtitle/interchange.rs", 989),
    ("crates/editor-core/src/text.rs", 1380),
    ("crates/editor-core/src/text_animator.rs", 1593),
    ("crates/editor-core/src/transitions.rs", 993),
    ("crates/editor-engine/src/api.rs", 1756),
    ("crates/editor-engine/src/audio_mixer.rs", 2804),
    ("crates/editor-engine/src/audio_out.rs", 1573),
    ("crates/editor-engine/src/export.rs", 2452),
    ("crates/editor-engine/src/gltf_loader.rs", 1325),
    ("crates/editor-engine/src/gop_cache.rs", 1180),
    ("crates/editor-engine/src/playback/control.rs", 1222),
    ("crates/editor-engine/src/playback/producer.rs", 1545),
    ("crates/editor-engine/src/project_collect.rs", 1412),
    ("crates/editor-engine/src/render_graph/plugins.rs", 944),
    ("crates/editor-engine/src/render_graph/scene3d.rs", 1483),
    ("crates/editor-engine/src/render_queue.rs", 1153),
    ("crates/editor-engine/src/retime.rs", 1056),
    ("crates/editor-engine/src/reverse_audio.rs", 1330),
    ("crates/editor-engine/src/roto.rs", 921),
    ("crates/editor-engine/src/text.rs", 1945),
    ("crates/editor-engine/src/tracker.rs", 1890),
    ("crates/editor-engine/src/video.rs", 1412),
    ("crates/editor-gpu/src/color.rs", 2014),
    ("crates/editor-gpu/src/compositing/masks.rs", 1147),
    ("crates/editor-gpu/src/compositing/mod.rs", 1744),
    ("crates/editor-gpu/src/effect_chain/mod.rs", 929),
    ("crates/editor-gpu/src/effects/blur.rs", 1527),
    ("crates/editor-gpu/src/effects/particles.rs", 1116),
    ("crates/editor-gpu/src/interop/d3d11.rs", 1830),
    ("crates/editor-gpu/src/scene3d/extrude.rs", 1166),
    ("crates/editor-gpu/src/scene3d/mod.rs", 1354),
    ("crates/editor-gpu/src/scopes/mod.rs", 1425),
    ("crates/editor-gpu/src/styles/mod.rs", 1246),
    ("crates/editor-gpu/src/text.rs", 1361),
    ("crates/editor-gpu/src/transitions/mod.rs", 1217),
    ("crates/editor-media/src/audio.rs", 1198),
    ("crates/editor-media/src/decode.rs", 2076),
    ("crates/editor-media/src/encode.rs", 2859),
    ("crates/editor-plugins/src/ofx/ffi/host_impl.rs", 2714),
    ("crates/editor-plugins/src/ofx/platform/mod.rs", 956),
    ("crates/editor-vision/src/whisper/mod.rs", 1299),
];

const _: () = {
    assert!(MUTABLE_STATIC_ALLOWLIST.len() <= MAX_MUTABLE_STATIC_ALLOWLIST);
    assert!(CREATE_TEXTURE_ALLOWLIST.len() <= MAX_CREATE_TEXTURE_ALLOWLIST);
    assert!(BRAND_ALLOWLIST.len() <= MAX_BRAND_ALLOWLIST);
    assert!(LICENCE_EXCEPTIONS.len() <= MAX_LICENCE_EXCEPTIONS);
    assert!(LARGE_RUST_FILE_CAPS.len() <= MAX_LARGE_RUST_FILE_CAPS);
};

pub fn check_allowlist_cap(name: &str, count: usize, max: usize) -> Option<String> {
    (count > max).then(|| {
        format!(
            "{name} has {count} entries, above the frozen cap of {max} (shrink allowlists instead of growing them)"
        )
    })
}

pub fn allowlist_cap_problems() -> Vec<String> {
    [
        check_allowlist_cap(
            "MUTABLE_STATIC_ALLOWLIST",
            MUTABLE_STATIC_ALLOWLIST.len(),
            MAX_MUTABLE_STATIC_ALLOWLIST,
        ),
        check_allowlist_cap(
            "CREATE_TEXTURE_ALLOWLIST",
            CREATE_TEXTURE_ALLOWLIST.len(),
            MAX_CREATE_TEXTURE_ALLOWLIST,
        ),
        check_allowlist_cap(
            "BRAND_ALLOWLIST",
            BRAND_ALLOWLIST.len(),
            MAX_BRAND_ALLOWLIST,
        ),
        check_allowlist_cap(
            "LICENCE_EXCEPTIONS",
            LICENCE_EXCEPTIONS.len(),
            MAX_LICENCE_EXCEPTIONS,
        ),
        check_allowlist_cap(
            "LARGE_RUST_FILE_CAPS",
            LARGE_RUST_FILE_CAPS.len(),
            MAX_LARGE_RUST_FILE_CAPS,
        ),
        check_allowlist_cap(
            "FREECUT_FILENAME_ALLOWLIST",
            FREECUT_FILENAME_ALLOWLIST.len(),
            MAX_FREECUT_FILENAME_ALLOWLIST,
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn collect_non_test_rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if path.is_dir() {
            if !matches!(name_str, "tests" | "examples" | "benches" | "target")
                && !name_str.starts_with('.')
            {
                collect_non_test_rust_files(&path, out);
            }
        } else if name_str.ends_with(".rs")
            && name_str != "tests.rs"
            && !name_str.ends_with("_tests.rs")
        {
            out.push(path);
        }
    }
}

pub fn rust_file_line_ratchet_problems(
    root: &Path,
    scan_dirs: &[&str],
    max_lines: usize,
    caps: &[(&str, usize)],
    prefix: &str,
) -> Vec<String> {
    let mut problems = Vec::new();
    let mut cap_map = std::collections::HashMap::with_capacity(caps.len());
    for &(rel, cap) in caps {
        if cap_map.insert(rel, cap).is_some() {
            problems.push(format!(
                "{prefix}{rel} is duplicated in Rust line-count caps"
            ));
        }
        if cap <= max_lines {
            problems.push(format!(
                "{prefix}{rel} has Rust line-count cap {cap} <= {max_lines} (remove unnecessary cap entry)"
            ));
        }
    }

    let mut files = Vec::new();
    for &dir in scan_dirs {
        let scan_root = root.join(dir);
        if !scan_root.is_dir() {
            problems.push(format!(
                "{prefix}{dir} directory is missing for Rust line-count check"
            ));
            continue;
        }
        collect_non_test_rust_files(&scan_root, &mut files);
    }
    files.sort();
    files.dedup();

    let mut seen = std::collections::HashSet::with_capacity(files.len());
    for file in files {
        let Ok(rel_path) = file.strip_prefix(root) else {
            continue;
        };
        let rel = rel_path.to_string_lossy().replace('\\', "/");
        seen.insert(rel.clone());
        let source = match std::fs::read_to_string(&file) {
            Ok(source) => source,
            Err(err) => {
                problems.push(format!("{prefix}{rel} cannot be read ({err})"));
                continue;
            }
        };
        let lines = source.lines().count();
        match cap_map.get(rel.as_str()) {
            Some(&cap) => {
                if lines > cap {
                    problems.push(format!(
                        "{prefix}{rel} has {lines} lines, exceeding its ratchet cap of {cap} (split the module instead of raising the cap)"
                    ));
                } else if lines <= max_lines {
                    problems.push(format!(
                        "{prefix}{rel} dropped to {lines} lines (<= {max_lines}); remove its stale entry from the Rust line-count cap table"
                    ));
                }
            }
            None => {
                if lines > max_lines {
                    problems.push(format!(
                        "{prefix}{rel} has {lines} lines, above the {max_lines}-line limit for non-test Rust files (split into focused submodules)"
                    ));
                }
            }
        }
    }

    for &(rel, _) in caps {
        if !seen.contains(rel) {
            problems.push(format!(
                "{prefix}{rel} is listed in the Rust line-count cap table but does not exist as a non-test Rust file (remove stale entry)"
            ));
        }
    }

    problems
}

pub fn large_rust_file_problems(ve_root: &Path, prefix: &str) -> Vec<String> {
    rust_file_line_ratchet_problems(
        ve_root,
        &["crates"],
        MAX_RUST_FILE_LINES,
        LARGE_RUST_FILE_CAPS,
        prefix,
    )
}

#[cfg(test)]
mod tests;
