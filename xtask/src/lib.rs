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

pub const NETWORK_CRATES: &[&str] = &[
    "ureq",
    "reqwest",
    "hyper",
    "curl",
    "isahc",
    "attohttpc",
    "surf",
    "native-tls",
    "rustls",
];
pub const PLATFORM_CRATES: &[&str] = &[
    "objc2",
    "windows",
    "wgpu-hal",
    "core-foundation",
    "metal",
    "io-surface",
    "core-video",
];
pub const PLATFORM_TOKENS: &[&str] = &[
    "objc2",
    "wgpu_hal",
    "IOSurface",
    "CVPixelBuffer",
    "CVMetalTexture",
    "MTLTexture",
    "MTLDevice",
    "windows::",
    "ID3D12",
    "ID3D11",
    "HANDLE",
];
pub const PRESENTATION_TOKENS: &[&str] = &[
    "IOSurfaceRef",
    "CreateSharedHandle",
    "sharedTexture",
    "ntHandle",
];

pub const MAX_MUTABLE_STATIC_ALLOWLIST: usize = 28;
pub const MUTABLE_STATIC_ALLOWLIST: &[(&str, &str)] = &[
    (
        "crates/editor-audio-host/src/host.rs",
        "static NEXT_SHM_ID: AtomicU64",
    ),
    (
        "crates/editor-plugins/src/ofx/host.rs",
        "static NEXT_SHM_ID: AtomicU64",
    ),
    ("crates/editor-vision/src/runtime.rs", "static ENVIRONMENT:"),
    ("crates/editor-vision/src/runtime.rs", "static INIT:"),
    ("crates/editor-bridge/src/lib.rs", "static REG:"),
    ("crates/editor-bridge/src/media_tasks.rs", "static JOBS:"),
    (
        "crates/editor-bridge/src/media_tasks.rs",
        "static NEXT_THUMB_TMP_SEQ: AtomicU64",
    ),
    (
        "crates/editor-bridge/src/export_jobs.rs",
        "static EXPORT_JOBS:",
    ),
    ("crates/editor-bridge/src/roto.rs", "static REG:"),
    ("crates/editor-bridge/src/plugins.rs", "static OFX_HOST:"),
    ("crates/editor-bridge/src/transcribe.rs", "static JOBS:"),
    (
        "crates/editor-bridge/src/export_jobs.rs",
        "static NEXT_EXPORT_ID: AtomicUsize",
    ),
    (
        "crates/editor-media/src/thumbnail.rs",
        "static NEXT_TMP_SEQ: AtomicU64",
    ),
    ("crates/editor-media/src/decode.rs", "static LIVE_DECODERS:"),
    ("crates/editor-media/src/decode.rs", "static CHECK:"),
    (
        "crates/editor-gpu/src/interop/mod.rs",
        "static LIVE_LEASES: AtomicUsize",
    ),
    (
        "crates/editor-gpu/src/compositing/mod.rs",
        "static NEXT_PICTURE_ID: AtomicU64",
    ),
    (
        "crates/editor-gpu/src/interop/d3d11.rs",
        "static DECODER_DEVICE: Mutex<Option<DecoderDevice>>",
    ),
    ("crates/editor-gpu/src/device.rs", "static ADAPTER:"),
    ("crates/editor-gpu/src/device.rs", "static SHARED:"),
    (
        "crates/editor-gpu/src/pool.rs",
        "static NEXT_POOL_ID: AtomicU64",
    ),
    (
        "crates/editor-engine/src/text.rs",
        "static WARNED: OnceLock<Mutex<HashSet<String>>>",
    ),
    (
        "crates/editor-engine/src/fonts.rs",
        "static BOOK: OnceLock<BundledFontBook>",
    ),
    ("crates/editor-engine/src/scene/look.rs", "static CACHE:"),
    (
        "crates/editor-engine/src/playback/mod.rs",
        "static LIVE_THREADS: AtomicUsize",
    ),
    (
        "crates/editor-engine/src/playback/kits.rs",
        "static PARKED_KITS: Mutex<ParkedKits>",
    ),
    (
        "crates/editor-engine/src/proxy.rs",
        "static NEXT_PROXY_TMP_SEQ: AtomicU64",
    ),
    (
        "crates/editor-engine/src/render_graph/plugins.rs",
        "static SHARED_PLUGIN_POOLS:",
    ),
];

/// The modules of `editor-core`, `editor-engine` and `editor-gpu` that may hold `serde_json::Value` (besides an
/// `interchange` module): each decodes JSON that arrives from outside and hands typed values inward.
pub const JSON_VALUE_BOUNDARIES: &[&str] = &[
    // Reads and writes the project document and applies the editor's JSON patches to it.
    "crates/editor-core/src/project/io.rs",
    // Submodules and tests of `project/io` (they read/write project JSON, patches, and tests).
    "crates/editor-core/src/project/io/",
    // That module's tests: they feed it documents and read back the JSON it writes.
    "crates/editor-core/src/project/io/tests.rs",
    // Command JSON from the CLI and the bridge, before it decodes into `Command`.
    "crates/editor-core/src/commands/io.rs",
];

pub fn is_json_value_boundary(rel_file: &str) -> bool {
    JSON_VALUE_BOUNDARIES.iter().any(|entry| {
        if entry.ends_with('/') {
            rel_file.starts_with(entry)
        } else {
            rel_file == *entry
        }
    }) || rel_file.contains("interchange")
}

pub fn check_platform_crates(
    name: &str,
    direct: &[&str],
    is_gate: bool,
    allowed_note: &str,
) -> Vec<String> {
    let mut problems = Vec::new();
    for d in direct {
        let platform = PLATFORM_CRATES
            .iter()
            .any(|c| d.starts_with(c) || d.contains(c));
        if platform && !(name == "editor-gpu" || is_gate) {
            problems.push(format!(
                "{name} depends directly on the platform crate {d} ({allowed_note})"
            ));
        }
    }
    problems
}

pub fn check_napi_deps(name: &str, direct: &[&str]) -> Vec<String> {
    let mut problems = Vec::new();
    for d in direct {
        if !matches!(name, "editor-bridge" | "editor-addon") && matches!(*d, "napi" | "napi-derive")
        {
            problems.push(format!(
                "{name} depends directly on {d} (allowed only in editor-bridge and editor-addon)"
            ));
        }
    }
    problems
}

pub fn check_pkg_config_deps(name: &str, direct: &[&str], ffmpeg_script: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for d in direct {
        if d.contains("pkg-config") || d.contains("pkg_config") {
            problems.push(format!(
                "{name} uses {d}: FFmpeg comes only from {ffmpeg_script}"
            ));
        }
    }
    problems
}

/// Local inference: ONNX Runtime only in editor-vision, never with a build-time download feature (the runtime
/// comes from scripts/fetch-onnxruntime.sh); no HTTP client crate in the engine (it opens no sockets).
pub fn check_ort_and_network_deps(name: &str, deps: &[Value]) -> Vec<String> {
    let mut problems = Vec::new();
    for dep in deps {
        let d = dep["name"].as_str().unwrap();
        if d == "ort" || d == "ort-sys" {
            if name != "editor-vision" {
                problems.push(format!(
                    "{name} depends directly on {d} (allowed only in editor-vision)"
                ));
            }
            let features: Vec<&str> = dep["features"]
                .as_array()
                .map(|f| f.iter().filter_map(|x| x.as_str()).collect())
                .unwrap_or_default();
            if dep["uses_default_features"].as_bool().unwrap_or(true)
                || features
                    .iter()
                    .any(|f| matches!(*f, "download-binaries" | "fetch-models" | "copy-dylibs"))
            {
                problems.push(format!(
                    "{name} enables a download feature of {d}: ONNX Runtime comes only from scripts/fetch-onnxruntime.sh"
                ));
            }
        }
        if NETWORK_CRATES.contains(&d) {
            problems.push(format!(
                "{name} depends directly on the network crate {d} (downloads run in the desktop shell after a user action)"
            ));
        }
    }
    problems
}

pub fn check_editor_types_deps(name: &str, direct: &[&str]) -> Option<String> {
    (name == "editor-types" && !direct.is_empty())
        .then(|| format!("editor-types must depend on nothing, it depends on {direct:?}"))
}

pub fn check_path_deps(
    name: &str,
    deps: &[Value],
    allowed_root: &Path,
    outside_label: &str,
) -> Vec<String> {
    let mut problems = Vec::new();
    for d in deps {
        if let Some(path) = d["path"].as_str()
            && !Path::new(path).starts_with(allowed_root)
        {
            problems.push(format!(
                "{name} depends by path on {path}, outside {outside_label} (rule 6)"
            ));
        }
    }
    problems
}

pub fn check_crate_includes(
    crate_dir: &Path,
    allowed_root: &Path,
    outside_label: &str,
) -> Vec<String> {
    let mut files: Vec<PathBuf> = ["src", "tests", "benches", "examples"]
        .iter()
        .flat_map(|sub| rust_files(&crate_dir.join(sub)))
        .collect();
    if crate_dir.join("build.rs").is_file() {
        files.push(crate_dir.join("build.rs"));
    }
    let mut problems = Vec::new();
    for file in files {
        let code = strip_comments_keep_strings(&std::fs::read_to_string(&file).unwrap());
        problems.extend(includes_outside(&file, &code, allowed_root, outside_label));
    }
    problems
}

pub fn check_unsafe_isolation(
    rel_file: &str,
    name: &str,
    code: &str,
    is_gate: bool,
    reason: &str,
) -> Option<String> {
    let editor_rel = rel_file.strip_prefix("video-editor/").unwrap_or(rel_file);
    let unsafe_ok = is_gate
        || name == "editor-ffmpeg-sys"
        || editor_rel.starts_with("crates/editor-media/src/decode")
        || editor_rel.starts_with("crates/editor-media/src/encode")
        || editor_rel.starts_with("crates/editor-media/src/audio")
        || editor_rel.starts_with("crates/editor-media/src/probe")
        || editor_rel.starts_with("crates/editor-media/src/index")
        || editor_rel.starts_with("crates/editor-media/src/thread")
        || editor_rel.starts_with("crates/editor-gpu/src/interop/")
        || editor_rel.starts_with("crates/editor-gpu/src/viewport/")
        || editor_rel == "crates/editor-color/src/ffi.rs"
        || editor_rel == "crates/editor-bridge/src/stack_guard.rs"
        || editor_rel.starts_with("crates/editor-audio-host/src/ffi/")
        || editor_rel.starts_with("crates/editor-audio-host/src/platform/")
        || editor_rel.starts_with("crates/editor-plugins/src/ofx/ffi/")
        || editor_rel.starts_with("crates/editor-plugins/src/ofx/platform/")
        || name == "xtask";
    let unsafe_code = code.replace("unsafe trait", "trait");
    (!unsafe_ok && has_word(&unsafe_code, "unsafe"))
        .then(|| format!("{rel_file} uses unsafe ({reason})"))
}

pub fn check_platform_tokens(rel_file: &str, name: &str, code: &str, is_gate: bool) -> Vec<String> {
    let editor_rel = rel_file.strip_prefix("video-editor/").unwrap_or(rel_file);
    let platform_ok = is_gate
        || editor_rel.starts_with("crates/editor-gpu/src/interop/")
        || editor_rel.starts_with("crates/editor-gpu/src/viewport/")
        || editor_rel.starts_with("crates/editor-audio-host/src/ffi/")
        || editor_rel.starts_with("crates/editor-audio-host/src/platform/")
        || editor_rel.starts_with("crates/editor-plugins/src/ofx/ffi/")
        || editor_rel.starts_with("crates/editor-plugins/src/ofx/platform/")
        || name == "xtask";
    if platform_ok {
        return Vec::new();
    }
    let platform_code = code.replace("std::os::windows::", "std::os::");
    let mut problems = Vec::new();
    for t in PLATFORM_TOKENS {
        if has_word(&platform_code, t) {
            problems.push(format!(
                "{rel_file} names the platform type {t} (allowed only in editor-gpu's interop/ and viewport/)"
            ));
        }
    }
    problems
}

pub fn check_presentation_tokens(
    rel_file: &str,
    name: &str,
    code: &str,
    is_gate: bool,
    note: &str,
) -> Vec<String> {
    let editor_rel = rel_file.strip_prefix("video-editor/").unwrap_or(rel_file);
    let presentation_ok =
        is_gate || editor_rel.starts_with("crates/editor-gpu/src/viewport/") || name == "xtask";
    if presentation_ok {
        return Vec::new();
    }
    let decoder_sharing = editor_rel == "crates/editor-gpu/src/interop/d3d11.rs";
    let mut problems = Vec::new();
    for t in PRESENTATION_TOKENS {
        if decoder_sharing && *t == "CreateSharedHandle" {
            continue;
        }
        if has_word(code, t) {
            problems.push(format!(
                "{rel_file} names the presentation handle {t} ({note})"
            ));
        }
    }
    problems
}

pub fn check_json_value_boundary(rel_file: &str, name: &str, code: &str) -> Option<String> {
    if !matches!(name, "editor-core" | "editor-engine" | "editor-gpu") {
        return None;
    }
    let value_boundary_ok = is_json_value_boundary(rel_file);
    let uses_json_value = code.contains("serde_json::Value")
        || (code.contains("serde_json") && has_word(code, "Value"));
    (!value_boundary_ok && uses_json_value).then(|| {
        format!(
            "{rel_file} uses serde_json::Value outside the JSON boundary modules (JSON_VALUE_BOUNDARIES, interchange)"
        )
    })
}

pub fn check_editor_core_purity(rel_file: &str, name: &str, code: &str) -> Vec<String> {
    if name != "editor-core" {
        return Vec::new();
    }
    let mut problems = Vec::new();
    for forbidden in [
        "std::fs",
        "std::net",
        "std::process",
        "std::thread",
        "tokio",
        "async_std",
    ] {
        if code.contains(forbidden) {
            problems.push(format!(
                "{rel_file} uses `{forbidden}` (editor-core must stay pure)"
            ));
        }
    }
    problems
}

pub fn check_napi_tokens(rel_file: &str, name: &str, code: &str) -> Option<String> {
    (!matches!(name, "editor-bridge" | "editor-addon" | "xtask") && has_word(code, "napi"))
        .then(|| format!("{rel_file} references `napi` (allowed only in editor-bridge)"))
}

pub fn check_mutable_statics(rel_file: &str, code: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for (idx, line) in code.lines().enumerate() {
        let trimmed = line.trim_start();
        let is_static_decl = trimmed.starts_with("static ")
            || trimmed.starts_with("pub static ")
            || trimmed.starts_with("pub(crate) static ");
        let is_static_mut = has_word(line, "static mut");
        let is_sync_static = is_static_decl
            && [
                "OnceLock", "LazyLock", "Mutex", "RwLock", "Atomic", "RefCell",
            ]
            .iter()
            .any(|tok| line.contains(tok));
        if is_static_mut || is_sync_static {
            let allowed = MUTABLE_STATIC_ALLOWLIST
                .iter()
                .any(|(f, sig)| rel_file == *f && line.contains(sig));
            if !allowed {
                problems.push(format!(
                    "{rel_file}:{} introduces mutable/synchronized static global outside allowlist",
                    idx + 1
                ));
            }
        }
    }
    problems
}

pub fn includes_outside(
    file: &Path,
    code: &str,
    allowed: &Path,
    outside_label: &str,
) -> Vec<String> {
    let mut problems = Vec::new();
    for mac in ["include_str!", "include_bytes!", "include!"] {
        let mut rest = code;
        while let Some(at) = rest.find(mac) {
            let before = &rest[..at];
            let starts_word = before
                .chars()
                .last()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
            rest = &rest[at + mac.len()..];
            if !starts_word {
                continue;
            }
            let args = rest
                .trim_start()
                .trim_start_matches(['(', '[', '{'])
                .trim_start();
            let shown = file.display();
            if args.starts_with("concat!(env!(\"OUT_DIR\")") {
                continue;
            }
            let Some(literal) = args.strip_prefix('"').and_then(|a| a.split('"').next()) else {
                problems.push(format!(
                    "{shown}: {mac} without a plain string path cannot be checked against rule 6"
                ));
                continue;
            };
            let mut resolved = PathBuf::new();
            for part in file.parent().unwrap().join(literal).components() {
                match part {
                    std::path::Component::ParentDir => {
                        resolved.pop();
                    }
                    std::path::Component::CurDir => {}
                    other => resolved.push(other),
                }
            }
            if !resolved.starts_with(allowed) {
                problems.push(format!(
                    "{shown}: {mac}(\"{literal}\") reaches {}, outside {outside_label} (rule 6)",
                    resolved.display()
                ));
            }
        }
    }
    problems
}

pub const ORIGINS: &[&str] = &["v2", "0.1.11", "freecut"];
pub const SOURCE_EXTENSIONS: &[&str] = &["rs", "ts", "tsx", "js", "mjs", "cjs", "wgsl", "sh"];

pub fn origin_entries(manifest: &str) -> Vec<(String, String)> {
    manifest
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            if cells.len() < 4 {
                return None;
            }
            let path = cells[1].strip_prefix('`')?.strip_suffix('`')?;
            let origin = cells[2].strip_prefix('`')?.strip_suffix('`')?;
            if ORIGINS.contains(&path) {
                return None;
            }
            Some((path.to_string(), origin.to_string()))
        })
        .collect()
}

pub fn origin_of<'a>(entries: &'a [(String, String)], rel: &str) -> Option<&'a str> {
    entries
        .iter()
        .filter(|(path, _)| path == rel || (path.ends_with('/') && rel.starts_with(path.as_str())))
        .max_by_key(|(path, _)| path.len())
        .map(|(_, origin)| origin.as_str())
}

pub fn script_problems(root: &Path, dirs: &[&str]) -> Vec<String> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !["node_modules", "out", "target", "dist", "pkg"].contains(&name.as_str()) {
                    walk(&path, out);
                }
            } else if [".mjs", ".js", ".ts", ".tsx"]
                .iter()
                .any(|e| name.ends_with(e))
            {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    for dir in dirs {
        walk(&root.join(dir), &mut files);
    }
    files.sort();
    let mut problems = Vec::new();
    for file in files {
        let Ok(code) = std::fs::read_to_string(&file) else {
            continue;
        };
        if imports_a_path(&code) {
            problems.push(format!(
                "{} imports a module by a path: use pathToFileURL(...).href (rule 8: Windows reads C: as a URL scheme)",
                file.strip_prefix(root).unwrap().display()
            ));
        }
    }
    problems
}

pub fn imports_a_path(code: &str) -> bool {
    let flat: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    flat.contains("import(path.join(")
        || flat.contains("import(join(")
        || flat.contains("import(path.resolve(")
}

pub fn origin_problems(root: &Path) -> Vec<String> {
    origin_problems_in(
        root,
        Some(&["crates", "desktop", "scripts", "xtask"]),
        "",
        "which is not an approved origin (rule 7)",
    )
}

pub fn origin_problems_in(
    editor_root: &Path,
    subdirs: Option<&[&str]>,
    prefix: &str,
    unapproved_reason: &str,
) -> Vec<String> {
    let manifest_path = editor_root.join("ORIGINS.md");
    let Ok(manifest) = std::fs::read_to_string(&manifest_path) else {
        return vec![format!("{prefix}ORIGINS.md is missing (rule 7)")];
    };
    let entries = origin_entries(&manifest);
    let mut problems = Vec::new();
    for (path, origin) in &entries {
        if !ORIGINS.contains(&origin.as_str()) {
            problems.push(format!(
                "{prefix}ORIGINS.md gives `{path}` the origin `{origin}`, {unapproved_reason}"
            ));
        }
    }
    let mut stack = match subdirs {
        Some(dirs) => dirs
            .iter()
            .map(|d| editor_root.join(d))
            .filter(|d| d.is_dir())
            .collect::<Vec<_>>(),
        None => vec![editor_root.to_path_buf()],
    };
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "node_modules"
                    && name != "target"
                    && name != "dist"
                    && name != "out"
                    && name != "vendor"
                    && !name.starts_with('.')
                {
                    stack.push(path);
                }
                continue;
            }
            let source = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| SOURCE_EXTENSIONS.contains(&e));
            if !source {
                continue;
            }
            let rel = path
                .strip_prefix(editor_root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if origin_of(&entries, &rel).is_none() {
                problems.push(format!(
                    "{prefix}{rel} has no entry in {prefix}ORIGINS.md (rule 7: say where it comes from)"
                ));
            }
        }
    }
    problems
}

pub fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(rust_files(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    out
}

pub fn strip_comments_keep_strings(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    for line in source.lines() {
        let mut in_str = false;
        let mut prev = '\0';
        let chars: Vec<char> = line.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            if !in_str && c == '/' && chars.get(i + 1) == Some(&'/') {
                break;
            }
            if c == '"' && prev != '\\' {
                in_str = !in_str;
            }
            out.push(c);
            prev = c;
        }
        out.push('\n');
    }
    out
}

pub fn strip_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    for line in source.lines() {
        let mut in_str = false;
        let mut prev = '\0';
        let mut kept = String::new();
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if !in_str && c == '/' && chars.get(i + 1) == Some(&'/') {
                break;
            }
            if c == '"' && prev != '\\' {
                in_str = !in_str;
                kept.push('"');
            } else if !in_str {
                kept.push(c);
            }
            prev = c;
            i += 1;
        }
        out.push_str(&kept);
        out.push('\n');
    }
    out
}

pub fn has_word(code: &str, token: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut start = 0;
    while let Some(pos) = code[start..].find(token) {
        let at = start + pos;
        let before = code[..at].chars().next_back();
        let after = code[at + token.len()..].chars().next();
        let first_ident = token.chars().next().is_some_and(ident);
        let last_ident = token.chars().last().is_some_and(ident);
        let ok_before = !first_ident || before.is_none_or(|c| !ident(c));
        let ok_after = !last_ident || after.is_none_or(|c| !ident(c));
        if ok_before && ok_after {
            return true;
        }
        start = at + token.len();
    }
    false
}

pub const MAX_BRAND_ALLOWLIST: usize = 6;
pub const BRAND_ALLOWLIST: &[&str] = &[
    "ORIGINS.md",
    "README.md",
    "THIRD_PARTY_NOTICES.md",
    "desktop/scripts/check-boundaries.mjs",
    "xtask/src/main.rs",
    "xtask/src/lib.rs",
];

pub fn leak_problems(root: &Path) -> Vec<String> {
    let lgpl = concat!("GNU Lesser General ", "Public License");
    let downstream_brand = concat!("drone", "clean");
    let files = match private_refs::listed_files(root) {
        Ok(files) => files,
        Err(e) => return vec![format!("cannot list the files to check for leaks: {e}")],
    };
    let mut problems = Vec::new();
    for rel in files {
        let Ok(text) = std::fs::read_to_string(root.join(&rel)) else {
            continue;
        };
        if !BRAND_ALLOWLIST.contains(&rel.as_str()) {
            if text.contains(lgpl) {
                problems.push(format!("{rel} contains LGPL licence notice ({lgpl})"));
            }
            for (idx, line) in text.lines().enumerate() {
                if line.to_ascii_lowercase().contains(downstream_brand) {
                    problems.push(format!(
                        "{rel}:{} contains downstream brand reference outside allowlist",
                        idx + 1
                    ));
                }
            }
        }
    }
    problems
}

pub fn brand_problems(editor_root: &Path) -> Vec<String> {
    let downstream_brand = concat!("drone", "clean");
    let mut stack = vec![editor_root.to_path_buf()];
    let mut problems = Vec::new();
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !["node_modules", "target", "dist", "out", "pkg"].contains(&name.as_str())
                    && (!name.starts_with('.') || name == ".agents")
                {
                    stack.push(path);
                }
                continue;
            }
            let rel = path
                .strip_prefix(editor_root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if BRAND_ALLOWLIST.contains(&rel.as_str()) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            for (idx, line) in text.lines().enumerate() {
                if line.to_ascii_lowercase().contains(downstream_brand) {
                    problems.push(format!(
                        "video-editor/{rel}:{} contains downstream brand reference outside the explicit IPC/legal allowlist",
                        idx + 1
                    ));
                }
            }
        }
    }
    problems.sort();
    problems
}

pub const MAX_CREATE_TEXTURE_ALLOWLIST: usize = 19;
pub const CREATE_TEXTURE_ALLOWLIST: &[&str] = &[
    "crates/editor-engine/src/api.rs",
    "crates/editor-engine/src/export.rs",
    "crates/editor-engine/src/gop_cache.rs",
    "crates/editor-engine/src/playback/producer.rs",
    "crates/editor-engine/src/player.rs",
    "crates/editor-engine/src/pool.rs",
    "crates/editor-engine/src/proxy.rs",
    "crates/editor-engine/src/retime.rs",
    "crates/editor-engine/src/video.rs",
    "crates/editor-gpu/src/color.rs",
    "crates/editor-gpu/src/compositing/mod.rs",
    "crates/editor-gpu/src/effect_chain/data_cache.rs",
    "crates/editor-gpu/src/effects/blur.rs",
    "crates/editor-gpu/src/input_color.rs",
    "crates/editor-gpu/src/pool.rs",
    "crates/editor-gpu/src/scopes/mod.rs",
    "crates/editor-gpu/src/stage.rs",
    "crates/editor-gpu/src/transitions/mod.rs",
    "crates/editor-gpu/src/viewport/iosurface.rs",
];

pub fn create_texture_problems(ve_root: &Path, prefix: &str) -> Vec<String> {
    fn walk_rs(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk_rs(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    for dir in ["crates/editor-engine/src", "crates/editor-gpu/src"] {
        walk_rs(&ve_root.join(dir), &mut files);
    }
    files.sort();
    let mut problems = Vec::new();
    for file in files {
        let Ok(rel_path) = file.strip_prefix(ve_root) else {
            continue;
        };
        let rel = rel_path.to_string_lossy().replace('\\', "/");
        if rel.ends_with("/tests.rs") || CREATE_TEXTURE_ALLOWLIST.contains(&rel.as_str()) {
            continue;
        }
        let Ok(code) = std::fs::read_to_string(&file) else {
            continue;
        };
        let prod = code.split("#[cfg(test)]").next().unwrap_or(&code);
        let stripped = strip_comments(prod);
        if stripped.contains(".create_texture(") {
            problems.push(format!(
                "{prefix}{rel} calls `.create_texture(` outside audited init/pool/upload modules"
            ));
        }
    }
    problems
}

/// The licences a dependency may carry (rule 11): permissive ones, which the AGPL-3.0-or-later and the Commercial
/// licence can both take in.
pub const PERMISSIVE_LICENCES: &[&str] = &[
    "MIT",
    "MIT-0",
    "BSD-1-Clause",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "0BSD",
    "Apache-2.0",
    "ISC",
    "Zlib",
    "Unicode-3.0",
    "Unicode-DFS-2016",
    "BSL-1.0",
    "CC0-1.0",
    "Unlicense",
];
/// The SPDX `WITH` exceptions that only add permissions to the licence they qualify.
pub const PERMISSIVE_EXCEPTIONS: &[&str] = &["LLVM-exception"];

pub const MAX_LICENCE_EXCEPTIONS: usize = 2;

/// Dependencies kept on purpose although the permissive licences cannot satisfy theirs, each with the reason. An entry
/// matches the crate name and its exact `license` field (`None`: the crate gives only a `license_file`), so a change of
/// licence fails the check again.
pub const LICENCE_EXCEPTIONS: &[(&str, Option<&str>, &str)] = &[
    (
        "cbindgen",
        Some("MPL-2.0"),
        "build-time header generator of dotlottie-rs, linked into no binary",
    ),
    (
        "option-ext",
        Some("MPL-2.0"),
        "unmodified file-level weak copyleft crate linked through dirs-sys, listed in THIRD_PARTY_NOTICES.md",
    ),
];

/// The `(name, version, license)` of every package outside the workspace that `roots` reach through cargo's resolve
/// graph: normal, build and dev edges (cargo resolves dev ones only from workspace members), on every platform.
pub fn dependency_closure<'a>(
    meta: &'a Value,
    roots: &[&'a str],
) -> Vec<(&'a str, &'a str, Option<&'a str>)> {
    let edges: std::collections::HashMap<&str, Vec<&str>> = meta["resolve"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| {
            let deps = node["dependencies"].as_array().unwrap();
            let deps = deps.iter().map(|d| d.as_str().unwrap()).collect();
            (node["id"].as_str().unwrap(), deps)
        })
        .collect();
    let members: Vec<&str> = meta["workspace_members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let mut seen = std::collections::HashSet::new();
    let mut stack = roots.to_vec();
    while let Some(id) = stack.pop() {
        if seen.insert(id) {
            stack.extend(edges.get(id).into_iter().flatten());
        }
    }
    meta["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| {
            let id = p["id"].as_str().unwrap();
            seen.contains(id) && !members.contains(&id)
        })
        .map(|p| {
            let name = p["name"].as_str().unwrap();
            (name, p["version"].as_str().unwrap(), p["license"].as_str())
        })
        .collect()
}

/// Rule 11: each package's licence is satisfiable with the permissive licences alone, or the package is excused by
/// `LICENCE_EXCEPTIONS`.
pub fn licence_problems(packages: &[(&str, &str, Option<&str>)]) -> Vec<String> {
    let mut problems = Vec::new();
    for &(name, version, licence) in packages {
        if LICENCE_EXCEPTIONS
            .iter()
            .any(|&(n, l, _)| n == name && l == licence)
        {
            continue;
        }
        let problem = match licence {
            None => "has no `license` field, only a licence file".to_string(),
            Some(licence) => match permissive_licence(licence) {
                Ok(true) => continue,
                Ok(false) => {
                    format!("has the licence `{licence}`, which no permissive licence satisfies")
                }
                Err(err) => format!("has the licence `{licence}`, which does not parse ({err})"),
            },
        };
        problems.push(format!(
            "{name} {version} {problem} (rule 11: replace it, or add it to LICENCE_EXCEPTIONS with the reason)"
        ));
    }
    problems
}

/// Whether the SPDX expression `licence` is satisfied by the permissive licences alone: `OR` (and the legacy `/`)
/// needs one side, `AND` both, and `<licence> WITH <exception>` a permissive licence and a permissive exception.
/// `WITH` binds tighter than `AND`, and `AND` tighter than `OR`. An expression that does not parse is an error.
pub fn permissive_licence(licence: &str) -> Result<bool, String> {
    let spaced = licence
        .replace('(', " ( ")
        .replace(')', " ) ")
        .replace('/', " OR ");
    let mut parser = SpdxParser {
        tokens: spaced.split_whitespace().collect(),
        at: 0,
    };
    let satisfied = parser.any()?;
    match parser.tokens.get(parser.at) {
        Some(token) => Err(format!("unexpected `{token}`")),
        None => Ok(satisfied),
    }
}

/// A recursive-descent reader of one SPDX licence expression, which evaluates it as it reads.
struct SpdxParser<'a> {
    tokens: Vec<&'a str>,
    at: usize,
}

impl<'a> SpdxParser<'a> {
    fn eat(&mut self, token: &str) -> bool {
        let hit = self.tokens.get(self.at) == Some(&token);
        self.at += usize::from(hit);
        hit
    }

    /// `a OR b OR ...`; both sides are always read, so a malformed right side is still an error.
    fn any(&mut self) -> Result<bool, String> {
        let mut satisfied = self.all()?;
        while self.eat("OR") {
            satisfied |= self.all()?;
        }
        Ok(satisfied)
    }

    /// `a AND b AND ...`.
    fn all(&mut self) -> Result<bool, String> {
        let mut satisfied = self.term()?;
        while self.eat("AND") {
            satisfied &= self.term()?;
        }
        Ok(satisfied)
    }

    /// `( expression )` or `licence [WITH exception]`.
    fn term(&mut self) -> Result<bool, String> {
        if self.eat("(") {
            let satisfied = self.any()?;
            return if self.eat(")") {
                Ok(satisfied)
            } else {
                Err("a `(` is never closed".into())
            };
        }
        let licence = self.identifier()?;
        let mut satisfied = PERMISSIVE_LICENCES
            .iter()
            .any(|l| l.eq_ignore_ascii_case(licence));
        if self.eat("WITH") {
            let exception = self.identifier()?;
            satisfied &= PERMISSIVE_EXCEPTIONS
                .iter()
                .any(|e| e.eq_ignore_ascii_case(exception));
        }
        Ok(satisfied)
    }

    fn identifier(&mut self) -> Result<&'a str, String> {
        match self.tokens.get(self.at) {
            None => Err("it ends where a licence is expected".into()),
            Some(&token) if matches!(token, "(" | ")" | "AND" | "OR" | "WITH") => {
                Err(format!("`{token}` where a licence is expected"))
            }
            Some(&token) => {
                self.at += 1;
                Ok(token)
            }
        }
    }
}

/// The `<NAME>_VERSION` and `<NAME>_SHA256` assignments of a sourced shell script, as `(variable, value)`.
pub fn shell_pins(script: &str) -> Vec<(&str, &str)> {
    script
        .lines()
        .filter_map(|line| {
            let (var, value) = line.trim().split_once('=')?;
            let pin = (var.ends_with("_VERSION") || var.ends_with("_SHA256"))
                && var
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
            pin.then(|| (var, value.trim_matches('"')))
        })
        .collect()
}

/// Rule 12: every version and SHA-256 that `script` pins stands in `notices`, each SHA-256 on the line of its version,
/// so a pin bumped without its notice fails.
pub fn pin_problems(script: &str, notices: &str) -> Vec<String> {
    let pins = shell_pins(script);
    if pins.is_empty() {
        return vec!["ocio-libs.sh pins no `<NAME>_VERSION` or `<NAME>_SHA256` (rule 12)".into()];
    }
    let mut problems = Vec::new();
    for &(var, value) in &pins {
        if !has_word(notices, value) {
            problems.push(format!(
                "THIRD_PARTY_NOTICES.md lacks {var}={value} of ocio-libs.sh (rule 12)"
            ));
        }
    }
    for &(var, sha) in &pins {
        let Some(name) = var.strip_suffix("_SHA256") else {
            continue;
        };
        let version_var = format!("{name}_VERSION");
        if let Some(&(_, version)) = pins.iter().find(|(v, _)| *v == version_var)
            && has_word(notices, sha)
            && has_word(notices, version)
            && !notices
                .lines()
                .any(|line| has_word(line, sha) && has_word(line, version))
        {
            problems.push(format!(
                "THIRD_PARTY_NOTICES.md has {var} and {version_var} of ocio-libs.sh on different lines (rule 12)"
            ));
        }
    }
    problems
}

pub struct DocBudget {
    pub rel_path: &'static str,
    pub max_bytes: usize,
    pub max_line_chars: usize,
    pub forbid_done_entries: bool,
}

pub fn check_doc_content(
    rel_path: &str,
    content: &str,
    max_bytes: usize,
    max_line_chars: usize,
    forbid_done_entries: bool,
) -> Vec<String> {
    let mut problems = Vec::new();
    if content.len() > max_bytes {
        problems.push(format!(
            "{rel_path} is {} bytes, above the {max_bytes}-byte doc budget (keep agent docs concise and single-source-of-truth)",
            content.len()
        ));
    }
    let mut in_fence = false;
    for (idx, raw) in content.lines().enumerate() {
        let trimmed = raw.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if !raw.contains("http://") && !raw.contains("https://") {
            let chars = raw.chars().count();
            if chars > max_line_chars {
                problems.push(format!(
                    "{rel_path}:{} is {chars} chars, above the {max_line_chars}-char line cap (split wall-of-text paragraphs into short bullets)",
                    idx + 1
                ));
            }
        }
        if forbid_done_entries
            && (trimmed.starts_with("- **Done (")
                || trimmed.starts_with("- Done (")
                || trimmed.starts_with("## Done"))
        {
            problems.push(format!(
                "{rel_path}:{} records a closed 'Done' item; delete closed items instead of keeping history in OPEN_ITEMS.md",
                idx + 1
            ));
        }
    }
    problems
}

pub fn doc_hygiene_problems(
    root: &Path,
    budgets: &[DocBudget],
    allowed_docs_entries: Option<&[&str]>,
) -> Vec<String> {
    let mut problems = Vec::new();
    for budget in budgets {
        let path = root.join(budget.rel_path);
        match std::fs::read_to_string(&path) {
            Ok(content) => problems.extend(check_doc_content(
                budget.rel_path,
                &content,
                budget.max_bytes,
                budget.max_line_chars,
                budget.forbid_done_entries,
            )),
            Err(err) => problems.push(format!("{} cannot be read ({err})", budget.rel_path)),
        }
    }
    if let Some(allowed) = allowed_docs_entries {
        let docs_dir = root.join("docs");
        if let Ok(entries) = std::fs::read_dir(&docs_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !allowed.contains(&name.as_str()) {
                    problems.push(format!(
                        "docs/{name} is not allowed in root docs/ (only {:?} may live there)",
                        allowed
                    ));
                }
            }
        }
    }
    let designs = root.join("docs/designs");
    if designs.exists() {
        problems.push("docs/designs/ is forbidden; keep active specs in docs/ROADMAP.md".into());
    }
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.ends_with(".md") && (name.starts_with("PLAN_") || name.starts_with("FINDINGS_"))
            {
                problems.push(format!(
                    "{name} is forbidden; track plans in docs/ROADMAP.md and open items in docs/OPEN_ITEMS.md"
                ));
            }
        }
    }
    problems
}

pub fn packager_ocio_license_problems(root: &Path, packagers: &[&str]) -> Vec<String> {
    let mut problems = Vec::new();
    for rel in packagers {
        let path = root.join(rel);
        match std::fs::read_to_string(&path) {
            Ok(content) => {
                if !content.contains("NOTICE.txt")
                    || !content.contains("LICENSES")
                    || !content.contains("OpenColorIO")
                {
                    problems.push(format!(
                        "{rel} must copy vendor/ocio/<platform>/LICENSES/ and NOTICE.txt into the bundle (rule 14)"
                    ));
                }
            }
            Err(err) => problems.push(format!("{rel} cannot be read ({err})")),
        }
    }
    problems
}

/// Shared files whose macOS and Windows hardware paths must live in dedicated per-OS modules (PR-38).
pub const PLATFORM_SPLIT_FILES: &[&str] = &[
    "crates/editor-gpu/src/interop/mod.rs",
    "crates/editor-media/src/decode.rs",
    "crates/editor-media/src/encode.rs",
    "crates/editor-media/src/thread/mod.rs",
    "crates/editor-engine/src/proxy.rs",
];

/// Tokens that indicate desktop filesystem font scanning and may appear only in
/// `crates/editor-engine/src/desktop_font_provider.rs` (non-test code).
pub const FONT_PROVIDER_FORBIDDEN_TOKENS: &[&str] = &[
    "@fontsource",
    "node_modules",
    "/System/Library/Fonts",
    "\\Windows\\Fonts",
    "\\\\Windows\\\\Fonts",
    "Library/Fonts",
    "EDITOR_FONTS_DIR",
    "EDITOR_FONT_DIRS",
];

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Advances past a Rust string literal starting at `bytes[i]` (where `bytes[i] == b'"'`, or a raw
/// string `r"..."` / `r#"..."#`, or byte/char literal `'...'`). Returns the index after the literal.
fn skip_literal(bytes: &[u8], i: usize) -> Option<usize> {
    let n = bytes.len();
    if bytes[i] == b'"' {
        let mut j = i + 1;
        while j < n {
            if bytes[j] == b'\\' {
                j += 2;
                continue;
            }
            if bytes[j] == b'"' {
                return Some(j + 1);
            }
            j += 1;
        }
        return Some(n);
    }
    if bytes[i] == b'r' && (i == 0 || !is_ident_byte(bytes[i - 1])) {
        let mut j = i + 1;
        let mut hashes = 0usize;
        while j < n && bytes[j] == b'#' {
            hashes += 1;
            j += 1;
        }
        if j < n && bytes[j] == b'"' {
            j += 1;
            while j < n {
                if bytes[j] == b'"' {
                    let mut k = j + 1;
                    let mut seen = 0usize;
                    while seen < hashes && k < n && bytes[k] == b'#' {
                        seen += 1;
                        k += 1;
                    }
                    if seen == hashes {
                        return Some(k);
                    }
                }
                j += 1;
            }
            return Some(n);
        }
    }
    if bytes[i] == b'\'' {
        // Distinguish char literal ('a', '\n', '\x7f') from lifetime ('a, 'static).
        let j = i + 1;
        if j < n {
            if bytes[j] == b'\\' {
                let mut k = j + 2;
                while k < n && bytes[k] != b'\'' && bytes[k] != b'\n' {
                    k += 1;
                }
                if k < n && bytes[k] == b'\'' {
                    return Some(k + 1);
                }
            } else if j + 1 < n && bytes[j + 1] == b'\'' {
                return Some(j + 2);
            }
        }
    }
    None
}

/// Parses a balanced `(...)` slice starting at `bytes[open] == b'('`, returning `(inner, next_idx)`.
fn parse_balanced_parens(source: &str, open: usize) -> Option<(&str, usize)> {
    let bytes = source.as_bytes();
    if bytes.get(open) != Some(&b'(') {
        return None;
    }
    let mut depth = 1usize;
    let mut i = open + 1;
    while i < bytes.len() {
        if let Some(next) = skip_literal(bytes, i) {
            i = next;
            continue;
        }
        match bytes[i] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&source[open + 1..i], i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Checks if `bytes[i..]` starts with `#[cfg(` (allowing optional whitespace) and returns
/// `(cfg_payload, index_after_closing_bracket)`.
fn parse_cfg_attr(source: &str, i: usize) -> Option<(&str, usize)> {
    let bytes = source.as_bytes();
    if bytes.get(i) != Some(&b'#') {
        return None;
    }
    let mut j = i + 1;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if bytes.get(j) != Some(&b'[') {
        return None;
    }
    j += 1;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if !source[j..].starts_with("cfg") {
        return None;
    }
    j += 3;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    let (inner, mut k) = parse_balanced_parens(source, j)?;
    while k < bytes.len() && bytes[k].is_ascii_whitespace() {
        k += 1;
    }
    if bytes.get(k) != Some(&b']') {
        return None;
    }
    Some((inner, k + 1))
}

/// Removes `#[cfg(...test...)]` items (both `mod tests { ... }` and helper `#[cfg(test)] fn ... { ... }`)
/// from comment-stripped Rust code while preserving production code that appears after them.
fn strip_cfg_test_items(code: &str) -> String {
    let bytes = code.as_bytes();
    let n = bytes.len();
    let mut out = String::with_capacity(n);
    let mut i = 0usize;
    while i < n {
        if let Some(next) = skip_literal(bytes, i) {
            out.push_str(&code[i..next]);
            i = next;
            continue;
        }
        if let Some((payload, after_attr)) = parse_cfg_attr(code, i)
            && has_word(payload, "test")
        {
            // Skip any chained attributes and the following item (terminated by `;` or balanced `{ ... }`).
            let mut j = after_attr;
            let mut paren = 0usize;
            let mut bracket = 0usize;
            while j < n {
                if let Some(next) = skip_literal(bytes, j) {
                    j = next;
                    continue;
                }
                match bytes[j] {
                    b'(' => paren += 1,
                    b')' => paren = paren.saturating_sub(1),
                    b'[' => bracket += 1,
                    b']' => bracket = bracket.saturating_sub(1),
                    b';' if paren == 0 && bracket == 0 => {
                        j += 1;
                        break;
                    }
                    b'{' if paren == 0 && bracket == 0 => {
                        let mut depth = 1usize;
                        j += 1;
                        while j < n && depth > 0 {
                            if let Some(next) = skip_literal(bytes, j) {
                                j = next;
                                continue;
                            }
                            match bytes[j] {
                                b'{' => depth += 1,
                                b'}' => depth -= 1,
                                _ => {}
                            }
                            j += 1;
                        }
                        break;
                    }
                    _ => {}
                }
                j += 1;
            }
            // Preserve newlines so line numbers stay roughly aligned if needed.
            for &b in &bytes[i..j] {
                if b == b'\n' {
                    out.push('\n');
                }
            }
            i = j;
            continue;
        }
        let ch = code[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn cfg_mentions_macos_and_windows(payload: &str) -> (bool, bool) {
    let compact: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
    let macos = compact.contains("target_os=\"macos\"");
    let windows = compact.contains("target_os=\"windows\"") || has_word(payload, "windows");
    (macos, windows)
}

/// Checks a single shared file for interleaved macOS and Windows `#[cfg(...)]` / `cfg!(...)`
/// branches inside non-test function bodies (top-level `#[cfg(...)] mod ...;` declarations are allowed).
pub fn check_platform_file_split(rel_file: &str, source: &str) -> Vec<String> {
    let stripped = strip_comments_keep_strings(source);
    let prod = strip_cfg_test_items(&stripped);
    let bytes = prod.as_bytes();
    let n = bytes.len();

    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut pending_fn = false;
    let mut fn_body_depth: Option<usize> = None;
    let mut has_macos_in_fn = false;
    let mut has_windows_in_fn = false;
    let mut i = 0usize;

    while i < n {
        if let Some(next) = skip_literal(bytes, i) {
            i = next;
            continue;
        }
        if fn_body_depth.is_some() {
            if let Some((payload, after)) = parse_cfg_attr(&prod, i) {
                let (m, w) = cfg_mentions_macos_and_windows(payload);
                has_macos_in_fn |= m;
                has_windows_in_fn |= w;
                i = after;
                continue;
            }
            if prod[i..].starts_with("cfg!") && (i == 0 || !is_ident_byte(bytes[i - 1])) {
                let mut j = i + 4;
                while j < n && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if let Some((payload, after)) = parse_balanced_parens(&prod, j) {
                    let (m, w) = cfg_mentions_macos_and_windows(payload);
                    has_macos_in_fn |= m;
                    has_windows_in_fn |= w;
                    i = after;
                    continue;
                }
            }
        } else if !pending_fn
            && prod[i..].starts_with("fn")
            && (i == 0 || !is_ident_byte(bytes[i - 1]))
            && bytes.get(i + 2).is_none_or(|&b| !is_ident_byte(b))
        {
            // Ignore `fn(...)` function-pointer types inside type annotations/parentheses.
            if paren_depth == 0 {
                pending_fn = true;
            }
            i += 2;
            continue;
        }
        match bytes[i] {
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'{' => {
                if pending_fn && paren_depth == 0 && fn_body_depth.is_none() {
                    fn_body_depth = Some(brace_depth);
                    pending_fn = false;
                }
                brace_depth += 1;
            }
            b'}' => {
                brace_depth = brace_depth.saturating_sub(1);
                if fn_body_depth == Some(brace_depth) {
                    fn_body_depth = None;
                }
            }
            b';' if pending_fn && paren_depth == 0 => {
                pending_fn = false;
            }
            _ => {}
        }
        i += 1;
    }

    if has_macos_in_fn && has_windows_in_fn {
        vec![format!(
            "{rel_file} interleaves macOS and Windows #[cfg] branches inside function bodies (move platform branches into dedicated *_macos.rs / *_windows.rs modules; PR-38)"
        )]
    } else {
        Vec::new()
    }
}

/// Runs the PR-38 strict platform file split check across [`PLATFORM_SPLIT_FILES`].
pub fn platform_file_split_problems(ve_root: &Path, prefix: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for rel in PLATFORM_SPLIT_FILES {
        let path = ve_root.join(rel);
        match std::fs::read_to_string(&path) {
            Ok(source) => {
                let display = format!("{prefix}{rel}");
                problems.extend(check_platform_file_split(&display, &source));
            }
            Err(err) => problems.push(format!("{prefix}{rel} cannot be read ({err})")),
        }
    }
    problems
}

/// Rejects desktop filesystem font-folder scans outside `crates/editor-engine/src/desktop_font_provider.rs`.
pub fn check_font_provider_boundary(rel_file: &str, source: &str) -> Vec<String> {
    let editor_rel = rel_file.strip_prefix("video-editor/").unwrap_or(rel_file);
    if !editor_rel.starts_with("crates/editor-engine/src/")
        || editor_rel == "crates/editor-engine/src/desktop_font_provider.rs"
    {
        return Vec::new();
    }
    let stripped = strip_comments_keep_strings(source);
    let prod = strip_cfg_test_items(&stripped);
    let mut problems = Vec::new();
    for token in FONT_PROVIDER_FORBIDDEN_TOKENS {
        if prod.contains(token) {
            problems.push(format!(
                "{rel_file} references desktop font path `{token}` outside crates/editor-engine/src/desktop_font_provider.rs (use FontProvider; PR-38)"
            ));
        }
    }
    problems
}

/// Runs the PR-38 `DesktopFontProvider` boundary check across `crates/editor-engine/src/**`.
pub fn font_provider_boundary_problems(ve_root: &Path, prefix: &str) -> Vec<String> {
    let mut files = rust_files(&ve_root.join("crates/editor-engine/src"));
    files.sort();
    let mut problems = Vec::new();
    for file in files {
        let Ok(rel_path) = file.strip_prefix(ve_root) else {
            continue;
        };
        let rel = rel_path.to_string_lossy().replace('\\', "/");
        let Ok(source) = std::fs::read_to_string(&file) else {
            continue;
        };
        let display = format!("{prefix}{rel}");
        problems.extend(check_font_provider_boundary(&display, &source));
    }
    problems
}

pub const MAX_RUST_FILE_LINES: usize = 900;
pub const MAX_LARGE_RUST_FILE_CAPS: usize = 82;
pub const LARGE_RUST_FILE_CAPS: &[(&str, usize)] = &[
    ("crates/editor-audio-host/src/ffi/clap.rs", 947),
    ("crates/editor-bridge/src/playback.rs", 1982),
    ("crates/editor-cli/src/main.rs", 2400),
    ("crates/editor-core/src/audio_dsp.rs", 1850),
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
    ("crates/editor-core/src/scene3d.rs", 1443),
    ("crates/editor-core/src/shape.rs", 1406),
    ("crates/editor-core/src/shape_ops.rs", 1839),
    ("crates/editor-core/src/subtitle/interchange.rs", 989),
    ("crates/editor-core/src/text.rs", 1513),
    ("crates/editor-core/src/text_animator.rs", 1593),
    ("crates/editor-core/src/transitions.rs", 993),
    ("crates/editor-engine/src/api.rs", 1872),
    ("crates/editor-engine/src/audio_mixer.rs", 2804),
    ("crates/editor-engine/src/audio_out.rs", 1857),
    ("crates/editor-engine/src/export.rs", 2452),
    ("crates/editor-engine/src/gltf_loader.rs", 1325),
    ("crates/editor-engine/src/gop_cache.rs", 1180),
    ("crates/editor-engine/src/playback/control.rs", 1222),
    ("crates/editor-engine/src/playback/producer.rs", 1771),
    ("crates/editor-engine/src/project_collect.rs", 1412),
    ("crates/editor-engine/src/render_graph/plugins.rs", 944),
    ("crates/editor-engine/src/render_graph/scene3d.rs", 1483),
    ("crates/editor-engine/src/render_queue.rs", 1153),
    ("crates/editor-engine/src/retime.rs", 1056),
    ("crates/editor-engine/src/reverse_audio.rs", 1330),
    ("crates/editor-engine/src/roto.rs", 921),
    ("crates/editor-engine/src/text.rs", 1945),
    ("crates/editor-engine/src/tracker.rs", 1890),
    ("crates/editor-engine/src/video.rs", 1535),
    ("crates/editor-gpu/src/color.rs", 2014),
    ("crates/editor-gpu/src/compositing/masks.rs", 1524),
    ("crates/editor-gpu/src/compositing/mod.rs", 2537),
    ("crates/editor-gpu/src/effect_chain/mod.rs", 929),
    ("crates/editor-gpu/src/effects/blur.rs", 1527),
    ("crates/editor-gpu/src/effects/flow.rs", 993),
    ("crates/editor-gpu/src/effects/particles.rs", 1116),
    ("crates/editor-gpu/src/interop/d3d11.rs", 1830),
    ("crates/editor-gpu/src/scene3d/extrude.rs", 1269),
    ("crates/editor-gpu/src/scene3d/mod.rs", 1354),
    ("crates/editor-gpu/src/scopes/mod.rs", 1425),
    ("crates/editor-gpu/src/styles/mod.rs", 1246),
    ("crates/editor-gpu/src/text.rs", 1723),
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
mod tests {
    use super::*;

    #[test]
    fn a_file_takes_the_origin_of_its_longest_entry() {
        let manifest = "| Origin | Meaning |\n|---|---|\n| `v2` | ours |\n| Path | Origin |\n| `crates/a/` | `v2` | |\n| `crates/a/src/b.rs` | `0.1.11` | x |\n";
        let entries = origin_entries(manifest);
        assert_eq!(entries.len(), 2, "the legend's rows are not entries");
        assert_eq!(origin_of(&entries, "crates/a/src/b.rs"), Some("0.1.11"));
        assert_eq!(origin_of(&entries, "crates/a/src/c.rs"), Some("v2"));
        assert_eq!(origin_of(&entries, "crates/ab/src/c.rs"), None);
    }

    #[test]
    fn prose_and_longer_identifiers_do_not_count() {
        let code =
            strip_comments("/// uses CVPixelBuffer\nlet a = \"objc2\"; fn cv_pixel_buffer() {}\n");
        assert!(!has_word(&code, "CVPixelBuffer"));
        assert!(!has_word(&code, "objc2"));
        assert!(has_word(&strip_comments("use objc2::rc;"), "objc2"));
        assert!(!has_word("objc2_core_video", "objc2"));
        assert!(imports_a_path("await import(path.join(dir, 'a.mjs'))"));
        assert!(imports_a_path("await import( join(dir, 'a.mjs') )"));
        assert!(!imports_a_path(
            "await import(pathToFileURL(path.join(dir, 'a.mjs')).href)"
        ));
        assert!(has_word("unsafe { x }", "unsafe"));
        assert!(!has_word("unsafe_op", "unsafe"));
    }

    #[test]
    fn json_value_boundary_allows_project_io_and_submodules() {
        assert!(is_json_value_boundary(
            "crates/editor-core/src/project/io.rs"
        ));
        assert!(is_json_value_boundary(
            "crates/editor-core/src/project/io/tests.rs"
        ));
        assert!(is_json_value_boundary(
            "crates/editor-core/src/project/io/read.rs"
        ));
        assert!(is_json_value_boundary(
            "crates/editor-core/src/project/io/patch/items.rs"
        ));
        assert!(is_json_value_boundary(
            "crates/editor-core/src/commands/io.rs"
        ));
        assert!(is_json_value_boundary(
            "crates/editor-core/src/subtitle/interchange.rs"
        ));
        assert!(!is_json_value_boundary("crates/editor-core/src/session.rs"));
        assert!(!is_json_value_boundary(
            "crates/editor-core/src/project/io_helper.rs"
        ));
    }

    #[test]
    fn spdx_expressions_pass_only_on_permissive_licences() {
        // Every licence string in the dependency closure today, then the operators' edge cases.
        for licence in [
            "MIT OR Apache-2.0",
            "MIT",
            "Apache-2.0 OR MIT",
            "MIT/Apache-2.0",
            "Zlib OR Apache-2.0 OR MIT",
            "Apache-2.0",
            "Apache-2.0/MIT",
            "Unicode-3.0",
            "Unlicense OR MIT",
            "BSD-3-Clause",
            "ISC",
            "Zlib",
            "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT",
            "BSD-2-Clause OR Apache-2.0 OR MIT",
            "BSD-3-Clause OR MIT OR Apache-2.0",
            "MIT OR Apache-2.0 OR Zlib",
            "MIT OR Zlib OR Apache-2.0",
            "Unlicense/MIT",
            "(MIT OR Apache-2.0) AND Unicode-3.0",
            "0BSD OR MIT OR Apache-2.0",
            "Apache-2.0 / MIT",
            "BSD-2-Clause OR MIT OR Apache-2.0",
            "CC0-1.0",
            "CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception",
            "CC0-1.0 OR MIT-0 OR Apache-2.0",
            "MIT OR Apache-2.0 OR LGPL-2.1-or-later",
            "Apache-2.0 WITH LLVM-exception",
            "mit OR apache-2.0",
            "MIT OR MPL-2.0 AND GPL-3.0-only",
            "((MIT))",
        ] {
            assert_eq!(permissive_licence(licence), Ok(true), "{licence}");
        }
        for licence in [
            "MPL-2.0",
            "BSD-4-Clause",
            "GPL-3.0-or-later",
            "LGPL-2.1-or-later",
            "MIT AND MPL-2.0",
            "(MIT OR Apache-2.0) AND (MPL-2.0 OR GPL-2.0-only)",
            "GPL-2.0-only WITH Classpath-exception-2.0",
            "Apache-2.0 WITH Classpath-exception-2.0",
            "MIT+",
            "MIT AND MPL-2.0 OR GPL-3.0-only",
        ] {
            assert_eq!(permissive_licence(licence), Ok(false), "{licence}");
        }
        for licence in [
            "",
            "MIT OR",
            "OR MIT",
            "(MIT",
            "MIT)",
            "MIT Apache-2.0",
            "MIT WITH",
            "(MIT) WITH LLVM-exception",
            "MIT AND AND Apache-2.0",
        ] {
            assert!(permissive_licence(licence).is_err(), "{licence}");
        }
    }

    #[test]
    fn only_a_named_exception_excuses_a_refused_licence() {
        let problems = licence_problems(&[
            ("serde", "1.0.0", Some("MIT OR Apache-2.0")),
            ("option-ext", "0.2.0", Some("MPL-2.0")),
            ("option-ext", "0.3.0", Some("MPL-2.0 AND GPL-3.0-only")),
            ("copyleft", "1.0.0", Some("GPL-3.0-only")),
            ("licence-file", "1.0.0", None),
            ("broken", "1.0.0", Some("MIT OR")),
        ]);
        let named: Vec<&str> = problems
            .iter()
            .map(|p| p.split(" (rule 11").next().unwrap())
            .collect();
        assert_eq!(
            named,
            [
                "option-ext 0.3.0 has the licence `MPL-2.0 AND GPL-3.0-only`, which no permissive licence satisfies",
                "copyleft 1.0.0 has the licence `GPL-3.0-only`, which no permissive licence satisfies",
                "licence-file 1.0.0 has no `license` field, only a licence file",
                "broken 1.0.0 has the licence `MIT OR`, which does not parse (it ends where a licence is expected)",
            ]
        );
    }

    #[test]
    fn every_pin_stands_in_the_notices_beside_its_version() {
        let script = "# pins\nA_VERSION=1.3.1\nA_URL=\"https://example.org/a-$A_VERSION.tar.gz\"\n\
            A_SHA256=ab12\nB_VERSION=\"2.0\"\nSTAMP=\"a-$A_VERSION\"\nfetch() {\n  actual=$(x)\n}\n";
        assert_eq!(
            shell_pins(script),
            [
                ("A_VERSION", "1.3.1"),
                ("A_SHA256", "ab12"),
                ("B_VERSION", "2.0")
            ]
        );
        let row = "| a | `1.3.1`, a-1.3.1.tar.gz, SHA-256 `ab12` |\n| b | `2.0` |\n";
        assert!(pin_problems(script, row).is_empty());
        let bumped = pin_problems(script, &row.replace("1.3.1", "1.3.10"));
        assert_eq!(
            bumped.len(),
            1,
            "1.3.10 does not stand for 1.3.1: {bumped:?}"
        );
        assert!(bumped[0].contains("A_VERSION=1.3.1"));
        let split = pin_problems(script, "| a | `1.3.1` |\n| | SHA-256 `ab12` |\n| b | 2.0 |");
        assert_eq!(split.len(), 1, "{split:?}");
        assert!(split[0].contains("different lines"));
        assert_eq!(pin_problems("# renamed\n", row).len(), 1);
    }

    #[test]
    fn doc_hygiene_rejects_bloat_long_lines_and_done_graveyards() {
        let ok = "# Doc\n\n- Short bullet.\n```\n".to_string() + &"x".repeat(800) + "\n```\n";
        assert!(check_doc_content("AGENTS.md", &ok, 2048, 700, true).is_empty());

        let too_big = "a".repeat(200);
        let p = check_doc_content("AGENTS.md", &too_big, 100, 700, false);
        assert_eq!(p.len(), 1);
        assert!(p[0].contains("above the 100-byte doc budget"));

        let wall = "word ".repeat(200);
        let p = check_doc_content("ARCHITECTURE.md", &wall, 4096, 700, false);
        assert_eq!(p.len(), 1);
        assert!(p[0].contains("above the 700-char line cap"));

        let url_line = format!("See https://example.com/{}", "a".repeat(750));
        assert!(check_doc_content("AGENTS.md", &url_line, 4096, 700, false).is_empty());

        let done = "# Open items\n- **Done (4 Dec 2026):** old item.\n";
        let p = check_doc_content("docs/OPEN_ITEMS.md", done, 4096, 700, true);
        assert_eq!(p.len(), 1);
        assert!(p[0].contains("closed 'Done' item"));
    }

    #[test]
    fn packager_ocio_license_guard_checks_notice_and_licenses() {
        let unique = format!("xtask-ocio-pkg-test-{}", std::process::id());
        let dir = std::env::temp_dir().join(unique);
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(
            dir.join("good.mjs"),
            "copy('vendor/ocio/NOTICE.txt'); copy('LICENSES/OpenColorIO.txt');",
        )
        .unwrap();
        std::fs::write(dir.join("bad.mjs"), "copy('app.exe');").unwrap();
        assert!(packager_ocio_license_problems(&dir, &["good.mjs"]).is_empty());
        let bad = packager_ocio_license_problems(&dir, &["bad.mjs"]);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(bad.len(), 1);
        assert!(bad[0].contains("rule 14"));
    }

    #[test]
    fn platform_file_split_allows_top_level_mods_and_rejects_interleaved_fn_cfgs() {
        let clean = r#"
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

pub fn run() {
    platform::run();
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    fn mac_only() {}
    #[cfg(windows)]
    fn win_only() {}
}
"#;
        assert!(check_platform_file_split("crates/editor-media/src/decode.rs", clean).is_empty());

        let interleaved_same_fn = r#"
pub fn run() {
    #[cfg(target_os = "macos")]
    let x = 1;
    #[cfg(windows)]
    let x = 2;
    let _ = x;
}
"#;
        let p = check_platform_file_split("crates/editor-media/src/decode.rs", interleaved_same_fn);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].contains("interleaves macOS and Windows"));

        let interleaved_two_fns = r#"
pub fn flush() {
    #[cfg(target_os = "macos")]
    do_mac();
}
pub fn trim() {
    #[cfg(target_os = "windows")]
    do_win();
}
"#;
        let p =
            check_platform_file_split("crates/editor-gpu/src/interop/mod.rs", interleaved_two_fns);
        assert_eq!(p.len(), 1, "{p:?}");

        let test_helper_mid_file = r#"
#[cfg(test)]
fn helper_only_for_tests() {
    #[cfg(target_os = "macos")]
    let _ = 1;
    #[cfg(windows)]
    let _ = 2;
}
pub fn prod_after_test_helper() {
    #[cfg(target_os = "macos")]
    do_mac();
    #[cfg(windows)]
    do_win();
}
"#;
        let p =
            check_platform_file_split("crates/editor-media/src/encode.rs", test_helper_mid_file);
        assert_eq!(p.len(), 1, "{p:?}");
    }

    #[test]
    fn font_provider_boundary_isolates_desktop_scans_to_desktop_font_provider() {
        let dirty = r#"
pub fn bad() {
    let _a = "/System/Library/Fonts";
    let _b = "node_modules/@fontsource";
    let _c = "C:\\Windows\\Fonts";
}
"#;
        assert!(
            check_font_provider_boundary(
                "crates/editor-engine/src/desktop_font_provider.rs",
                dirty
            )
            .is_empty()
        );
        let p = check_font_provider_boundary("crates/editor-engine/src/fonts.rs", dirty);
        assert!(p.len() >= 3, "{p:?}");

        let test_only = r#"
pub fn clean() {}
#[cfg(test)]
mod tests {
    #[test]
    fn mentions_paths() {
        let _ = "/System/Library/Fonts";
        let _ = "node_modules/@fontsource";
    }
}
"#;
        assert!(
            check_font_provider_boundary("crates/editor-engine/src/fonts.rs", test_only).is_empty()
        );
    }

    #[test]
    fn allowlist_caps_enforce_frozen_limits() {
        assert!(allowlist_cap_problems().is_empty());
        assert!(
            check_allowlist_cap(
                "MUTABLE_STATIC_ALLOWLIST",
                MAX_MUTABLE_STATIC_ALLOWLIST,
                MAX_MUTABLE_STATIC_ALLOWLIST,
            )
            .is_none()
        );
        assert!(
            check_allowlist_cap(
                "MUTABLE_STATIC_ALLOWLIST",
                MAX_MUTABLE_STATIC_ALLOWLIST - 1,
                MAX_MUTABLE_STATIC_ALLOWLIST,
            )
            .is_none()
        );
        let over = check_allowlist_cap(
            "CREATE_TEXTURE_ALLOWLIST",
            MAX_CREATE_TEXTURE_ALLOWLIST + 1,
            MAX_CREATE_TEXTURE_ALLOWLIST,
        )
        .expect("cap exceeded should report an error");
        assert!(over.contains("CREATE_TEXTURE_ALLOWLIST"));
        assert!(over.contains(&format!("cap of {MAX_CREATE_TEXTURE_ALLOWLIST}")));
    }

    #[test]
    fn rust_file_line_ratchet_checks_limits_stale_caps_and_skips_tests() {
        let unique = format!(
            "xtask-line-ratchet-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(unique);
        let write_lines = |rel: &str, count: usize| {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let content = "fn f() {}\n".repeat(count);
            std::fs::write(path, content).unwrap();
        };

        write_lines("crates/a/src/ok_900.rs", 900);
        write_lines("crates/a/src/at_limit.rs", 900);
        write_lines("crates/a/src/new_over.rs", 901);
        write_lines("crates/a/src/legacy_exact.rs", 950);
        write_lines("crates/a/src/legacy_grew.rs", 951);
        write_lines("crates/a/src/legacy_shrunk.rs", 900);
        write_lines("crates/a/src/tests.rs", 1200);
        write_lines("crates/a/src/foo_tests.rs", 1200);
        write_lines("crates/a/tests/integration.rs", 1200);
        write_lines("crates/a/examples/demo.rs", 1200);
        write_lines("crates/a/benches/perf.rs", 1200);

        let caps = &[
            ("crates/a/src/legacy_exact.rs", 950),
            ("crates/a/src/legacy_grew.rs", 950),
            ("crates/a/src/legacy_shrunk.rs", 950),
            ("crates/a/src/deleted.rs", 1000),
            ("crates/a/src/legacy_exact.rs", 950),
            ("crates/a/src/at_limit.rs", 900),
        ];

        let problems =
            rust_file_line_ratchet_problems(&root, &["crates"], MAX_RUST_FILE_LINES, caps, "ve/");
        let _ = std::fs::remove_dir_all(&root);

        assert!(
            problems
                .iter()
                .any(|p| p.contains("ve/crates/a/src/new_over.rs has 901 lines")),
            "{problems:?}"
        );
        assert!(
            problems.iter().any(|p| {
                p.contains(
                    "ve/crates/a/src/legacy_grew.rs has 951 lines, exceeding its ratchet cap of 950",
                )
            }),
            "{problems:?}"
        );
        assert!(
            problems
                .iter()
                .any(|p| p.contains("ve/crates/a/src/legacy_shrunk.rs dropped to 900 lines")),
            "{problems:?}"
        );
        assert!(
            problems.iter().any(|p| {
                p.contains("ve/crates/a/src/deleted.rs is listed in the Rust line-count cap table")
            }),
            "{problems:?}"
        );
        assert!(
            problems
                .iter()
                .any(|p| p.contains("ve/crates/a/src/legacy_exact.rs is duplicated")),
            "{problems:?}"
        );
        assert!(
            problems.iter().any(|p| {
                p.contains("ve/crates/a/src/at_limit.rs has Rust line-count cap 900 <= 900")
            }),
            "{problems:?}"
        );
        assert!(
            !problems.iter().any(|p| p.contains("ok_900.rs")),
            "uncapped 900-line file must pass: {problems:?}"
        );
        assert!(
            !problems.iter().any(|p| p.contains("tests.rs")
                || p.contains("foo_tests.rs")
                || p.contains("integration.rs")
                || p.contains("demo.rs")
                || p.contains("perf.rs")),
            "test/example/bench files must be skipped: {problems:?}"
        );

        let missing = rust_file_line_ratchet_problems(&root, &["missing_dir"], 900, &[], "ve/");
        assert_eq!(missing.len(), 1);
        assert!(missing[0].contains("ve/missing_dir directory is missing"));
    }

    #[test]
    fn has_cargo_subcommand_detects_present_and_missing_subcommands() {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let path = std::env::var_os("PATH").unwrap_or_default();
        assert!(has_cargo_subcommand(&cargo, &path, "fmt"));
        assert!(!has_cargo_subcommand(
            &cargo,
            &path,
            "definitely-nonexistent-xtask-subcommand"
        ));
    }
}
