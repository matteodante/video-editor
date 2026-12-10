//! `cargo xtask <task>` for the standalone `editor` workspace (AGPL-3.0-or-later / Commercial).
//!
//! - `verify`: fmt, clippy (warnings are errors), workspace tests, and `check-boundaries`, followed by
//!   `npm run check` in `desktop/`.
//! - `check-boundaries`: architecture and license boundary invariants:
//!   1. `editor-types` depends on nothing; no crate reaches proprietary or external extension crates outside the repo;
//!   2. platform crates (`objc2*`, `windows*`, `wgpu-hal`, `core-foundation*`, `metal`) are direct dependencies
//!      only of `editor-gpu`;
//!   3. `unsafe` appears only in `editor-ffmpeg-sys`, `editor-media/src/{decode,encode,audio,probe,index,thread}*`,
//!      `editor-gpu/src/{interop,viewport}/`, `editor-color/src/ffi.rs` (the Rust side of its C++ OpenColorIO shim), and
//!      `xtask`;
//!   4. platform types are named only in `editor-gpu/src/{interop,viewport}/` and `xtask`; presentation handles
//!      (`IOSurfaceRef`, `CreateSharedHandle`, `sharedTexture`, `ntHandle`) only in `editor-gpu/src/viewport/`
//!      (with the `CreateSharedHandle` exception in `interop/d3d11.rs` for decoder-to-engine D3D11/D3D12 sharing);
//!   5. every workspace package is `AGPL-3.0-or-later`; nothing uses `pkg-config` (FFmpeg comes only from `scripts/build-ffmpeg-shared*.sh`);
//!   6. no path dependency or `include_str!` / `include_bytes!` / `include!` leaves the repository root;
//!   7. every source file under `crates/`, `desktop/`, `scripts/`, and `xtask/` is listed in `ORIGINS.md` with an
//!      approved origin (`v2`, `0.1.11`, `freecut`);
//!   8. scripts under `scripts/`, `desktop/scripts/`, and `desktop/apps/standalone/scripts/` never dynamically `import(path.join(...))` (broken on Windows).
//!   9. no LGPL notice and no downstream branding in the tracked files;
//!   10. no private reference to the owner's machines, accounts or clips (`private_refs.rs`);
//!   11. every package outside the workspace that its members reach (normal, build and dev dependencies, on every
//!       platform) has a licence the permissive set satisfies (`PERMISSIVE_LICENCES`, read as an SPDX expression), or
//!       an entry with its reason in `LICENCE_EXCEPTIONS`;
//!   12. every `<NAME>_VERSION` and `<NAME>_SHA256` pin of `scripts/ocio-libs.sh` (C++ libraries cargo cannot see)
//!       stands in `THIRD_PARTY_NOTICES.md`, each SHA-256 on the line of its version.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

mod private_refs;

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("check-boundaries") => check_boundaries(),
        Some("verify") => verify(),
        _ => {
            eprintln!("usage: cargo xtask <check-boundaries|verify>");
            ExitCode::from(2)
        }
    }
}

fn has_cargo_nextest(cargo: &str, path: &std::ffi::OsStr) -> bool {
    Command::new(cargo)
        .args(["nextest", "--version"])
        .env("PATH", path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// The `editor` binary this run just built. Without it the MCP tests take the first binary they find, release
/// before debug, and a stale release build left in the checkout answers with an old command catalog.
fn built_editor_cli(root: &Path) -> PathBuf {
    let target = match std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from) {
        Some(dir) if dir.is_absolute() => dir,
        Some(dir) => root.join(dir),
        None => root.join("target"),
    };
    target
        .join("debug")
        .join(format!("editor{}", std::env::consts::EXE_SUFFIX))
}

fn npm_cmd(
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

fn run_captured(name: &str, cmd: &mut Command) -> Result<(), String> {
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

/// Every check of the workspace that needs no packaged Electron bundle: fmt, clippy (`-D warnings`), tests,
/// boundary checks, desktop package checks, and MCP stdio integration tests.
fn verify() -> ExitCode {
    let verify_started = std::time::Instant::now();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf();
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let path = search_path(&root);
    let extra_envs = runtime_envs(&root);
    let use_nextest = has_cargo_nextest(&cargo, &path);

    let desktop = root.join("desktop");
    if !desktop.join("node_modules").is_dir() {
        eprintln!("verify: FAILED at the desktop check: run `npm ci` in desktop/ first");
        return ExitCode::FAILURE;
    }

    let run_cargo = |name: &str, args: &[&str]| -> bool {
        let started = std::time::Instant::now();
        let mut cmd = Command::new(&cargo);
        cmd.args(args).current_dir(&root).env("PATH", &path);
        for (k, v) in &extra_envs {
            cmd.env(k, v);
        }
        let status = cmd.status().expect("cargo");
        if !status.success() {
            eprintln!("verify: FAILED at {name}");
            return false;
        }
        println!(
            "verify: {name} ok ({:.1} s)",
            started.elapsed().as_secs_f64()
        );
        true
    };

    let (rust_ok, js_res) = std::thread::scope(|scope| {
        let js_handle = scope.spawn(|| -> Result<(), String> {
            run_captured(
                "desktop check (desktop/, npm run check)",
                &mut npm_cmd(&desktop, &path, &extra_envs, &["run", "check"]),
            )
        });

        let rust_ok = (|| -> bool {
            if !run_cargo("fmt", &["fmt", "--all", "--check"]) {
                return false;
            }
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
            if !run_cargo("check-boundaries", &["xtask", "check-boundaries"]) {
                return false;
            }
            if !run_cargo("build editor-cli", &["build", "-p", "editor-cli"]) {
                return false;
            }
            true
        })();

        let js_res = match js_handle.join() {
            Ok(res) => res,
            Err(_) => Err("verify: FAILED at desktop check (worker thread panicked)".into()),
        };
        (rust_ok, js_res)
    });

    if let Err(err) = js_res {
        eprintln!("{err}");
        return ExitCode::FAILURE;
    }
    if !rust_ok {
        return ExitCode::FAILURE;
    }

    if let Err(err) = run_captured(
        "mcp-server tests (desktop/packages/mcp-server)",
        npm_cmd(
            &desktop,
            &path,
            &extra_envs,
            &["--prefix", "packages/mcp-server", "test"],
        )
        .env("EDITOR_CLI_BIN", built_editor_cli(&root)),
    ) {
        eprintln!("{err}");
        return ExitCode::FAILURE;
    }

    println!(
        "verify: OK ({:.1} s)",
        verify_started.elapsed().as_secs_f64()
    );
    ExitCode::SUCCESS
}

fn vendor_first(root: &Path, rel: &str) -> Option<PathBuf> {
    let direct = root.join(rel);
    if direct.exists() {
        return Some(direct);
    }
    root.parent()
        .map(|parent| parent.join(rel))
        .filter(|candidate| candidate.exists())
}

fn runtime_envs(root: &Path) -> Vec<(&'static str, PathBuf)> {
    let mut envs = Vec::new();
    if cfg!(windows)
        && std::env::var_os("EDITOR_DXC_DLL").is_none()
        && let Some(dll) = vendor_first(root, "vendor/dxc/windows-x86_64/dxcompiler.dll")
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
        if let Some(dir) = vendor_first(root, rel) {
            envs.push(("EDITOR_FFMPEG_LIBDIR", dir));
        }
    }
    envs
}

/// On Windows put `vendor/ffmpeg/windows-x86_64/bin` and `vendor/dxc/windows-x86_64` first on PATH so tests load the workspace DLLs.
fn search_path(root: &Path) -> std::ffi::OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    if !cfg!(windows) {
        return path;
    }
    let mut dirs = Vec::new();
    for rel in [
        "vendor/ffmpeg/windows-x86_64/bin",
        "vendor/dxc/windows-x86_64",
    ] {
        if let Some(dir) = vendor_first(root, rel) {
            dirs.push(dir);
        }
    }
    dirs.extend(std::env::split_paths(&path));
    std::env::join_paths(dirs).unwrap_or(path)
}

const NETWORK_CRATES: &[&str] = &[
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
const PLATFORM_CRATES: &[&str] = &[
    "objc2",
    "windows",
    "wgpu-hal",
    "core-foundation",
    "metal",
    "io-surface",
    "core-video",
];
const PLATFORM_TOKENS: &[&str] = &[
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
const PRESENTATION_TOKENS: &[&str] = &[
    "IOSurfaceRef",
    "CreateSharedHandle",
    "sharedTexture",
    "ntHandle",
];

const MUTABLE_STATIC_ALLOWLIST: &[(&str, &str)] = &[
    ("crates/editor-vision/src/runtime.rs", "static ENVIRONMENT:"),
    ("crates/editor-vision/src/runtime.rs", "static INIT:"),
    ("crates/editor-bridge/src/lib.rs", "static REG:"),
    ("crates/editor-bridge/src/lib.rs", "static JOBS:"),
    (
        "crates/editor-bridge/src/lib.rs",
        "static NEXT_THUMB_TMP_SEQ: AtomicU64",
    ),
    ("crates/editor-bridge/src/lib.rs", "static EXPORT_JOBS:"),
    ("crates/editor-bridge/src/transcribe.rs", "static JOBS:"),
    (
        "crates/editor-bridge/src/lib.rs",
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
    ("crates/editor-engine/src/scene.rs", "static CACHE:"),
    (
        "crates/editor-engine/src/playback.rs",
        "static LIVE_THREADS: AtomicUsize",
    ),
    (
        "crates/editor-engine/src/playback.rs",
        "static PARKED_KITS: Mutex<ParkedKits>",
    ),
    (
        "crates/editor-engine/src/proxy.rs",
        "static NEXT_PROXY_TMP_SEQ: AtomicU64",
    ),
];

/// The modules of `editor-core`, `editor-engine` and `editor-gpu` that may hold `serde_json::Value` (besides an
/// `interchange` module): each decodes JSON that arrives from outside and hands typed values inward.
const JSON_VALUE_BOUNDARIES: &[&str] = &[
    // Reads and writes the project document and applies the editor's JSON patches to it.
    "crates/editor-core/src/project/io.rs",
    // That module's tests: they feed it documents and read back the JSON it writes.
    "crates/editor-core/src/project/io/tests.rs",
    // Command JSON from the CLI and the bridge, before it decodes into `Command`.
    "crates/editor-core/src/commands/io.rs",
];

fn check_boundaries() -> ExitCode {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf();
    let out = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["metadata", "--format-version", "1"])
        .current_dir(&root)
        .output()
        .expect("cargo metadata");
    if !out.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&out.stderr));
        return ExitCode::FAILURE;
    }
    let meta: Value = serde_json::from_slice(&out.stdout).expect("metadata JSON");
    let members: Vec<&str> = meta["workspace_members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let packages: Vec<&Value> = meta["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| members.contains(&p["id"].as_str().unwrap()))
        .collect();
    let rel = |p: &Value| -> PathBuf {
        let manifest = PathBuf::from(p["manifest_path"].as_str().unwrap());
        manifest
            .parent()
            .unwrap()
            .strip_prefix(&root)
            .unwrap()
            .to_path_buf()
    };
    let mut problems = Vec::new();

    for p in &packages {
        let name = p["name"].as_str().unwrap();
        let dir = rel(p);
        let direct: Vec<&str> = p["dependencies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["name"].as_str().unwrap())
            .collect();
        // 2. platform crates
        for d in &direct {
            let platform = PLATFORM_CRATES
                .iter()
                .any(|c| d.starts_with(c) || d.contains(c));
            if platform && name != "editor-gpu" {
                problems.push(format!(
                    "{name} depends directly on the platform crate {d} (only editor-gpu may)"
                ));
            }
            if !matches!(name, "editor-bridge" | "editor-addon")
                && matches!(*d, "napi" | "napi-derive")
            {
                problems.push(format!(
                    "{name} depends directly on {d} (allowed only in editor-bridge and editor-addon)"
                ));
            }
            // 5. pkg-config
            if d.contains("pkg-config") || d.contains("pkg_config") {
                problems.push(format!(
                    "{name} uses {d}: FFmpeg comes only from scripts/build-ffmpeg-shared*.sh"
                ));
            }
        }
        // Local inference: ONNX Runtime only in editor-vision, never with a build-time download feature (the runtime
        // comes from scripts/fetch-onnxruntime.sh); no HTTP client crate in the engine (it opens no sockets).
        {
            for dep in p["dependencies"].as_array().unwrap() {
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
                        || features.iter().any(|f| {
                            matches!(*f, "download-binaries" | "fetch-models" | "copy-dylibs")
                        })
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
        }
        if name == "editor-types" && !direct.is_empty() {
            problems.push(format!(
                "editor-types must depend on nothing, it depends on {direct:?}"
            ));
        }
        // 5. AGPL-3.0-or-later licence
        if p["license"].as_str() != Some("AGPL-3.0-or-later") {
            problems.push(format!(
                "{name} has licence {:?}, expected AGPL-3.0-or-later",
                p["license"]
            ));
        }
        // 6. no path dependency or include macro leaves the repo root
        for d in p["dependencies"].as_array().unwrap() {
            if let Some(path) = d["path"].as_str()
                && !Path::new(path).starts_with(&root)
            {
                problems.push(format!(
                    "{name} depends by path on {path}, outside the repository root (rule 6)"
                ));
            }
        }
        let crate_dir = root.join(&dir);
        let mut files: Vec<PathBuf> = ["src", "tests", "benches", "examples"]
            .iter()
            .flat_map(|sub| rust_files(&crate_dir.join(sub)))
            .collect();
        if crate_dir.join("build.rs").is_file() {
            files.push(crate_dir.join("build.rs"));
        }
        for file in files {
            let code = strip_comments_keep_strings(&std::fs::read_to_string(&file).unwrap());
            for problem in includes_outside(&file, &code, &root) {
                problems.push(problem);
            }
        }
        // 3 and 4. unsafe and platform/presentation handle isolation
        for file in rust_files(&root.join(&dir).join("src")) {
            let rel_file = file
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let code = strip_comments(&std::fs::read_to_string(&file).unwrap());
            let unsafe_ok = name == "editor-ffmpeg-sys"
                || rel_file.starts_with("crates/editor-media/src/decode")
                || rel_file.starts_with("crates/editor-media/src/encode")
                || rel_file.starts_with("crates/editor-media/src/audio")
                || rel_file.starts_with("crates/editor-media/src/probe")
                || rel_file.starts_with("crates/editor-media/src/index")
                || rel_file.starts_with("crates/editor-media/src/thread")
                || rel_file.starts_with("crates/editor-gpu/src/interop/")
                || rel_file.starts_with("crates/editor-gpu/src/viewport/")
                || rel_file == "crates/editor-color/src/ffi.rs"
                || name == "xtask";
            let unsafe_code = code.replace("unsafe trait", "trait");
            if !unsafe_ok && has_word(&unsafe_code, "unsafe") {
                problems.push(format!(
                    "{rel_file} uses unsafe (allowed only in FFI and interop modules)"
                ));
            }
            let platform_ok = rel_file.starts_with("crates/editor-gpu/src/interop/")
                || rel_file.starts_with("crates/editor-gpu/src/viewport/")
                || name == "xtask";
            if !platform_ok {
                let platform_code = code.replace("std::os::windows::", "std::os::");
                for t in PLATFORM_TOKENS {
                    if has_word(&platform_code, t) {
                        problems.push(format!(
                            "{rel_file} names the platform type {t} (allowed only in editor-gpu's interop/ and viewport/)"
                        ));
                    }
                }
            }
            let presentation_ok =
                rel_file.starts_with("crates/editor-gpu/src/viewport/") || name == "xtask";
            let decoder_sharing = rel_file == "crates/editor-gpu/src/interop/d3d11.rs";
            if !presentation_ok {
                for t in PRESENTATION_TOKENS {
                    if decoder_sharing && *t == "CreateSharedHandle" {
                        continue;
                    }
                    if has_word(&code, t) {
                        problems.push(format!(
                            "{rel_file} names the presentation handle {t} (only editor-gpu/src/viewport/)"
                        ));
                    }
                }
            }
            if matches!(name, "editor-core" | "editor-engine" | "editor-gpu") {
                let value_boundary_ok = JSON_VALUE_BOUNDARIES.contains(&rel_file.as_str())
                    || rel_file.contains("interchange");
                let uses_json_value = code.contains("serde_json::Value")
                    || (code.contains("serde_json") && has_word(&code, "Value"));
                if !value_boundary_ok && uses_json_value {
                    problems.push(format!(
                        "{rel_file} uses serde_json::Value outside the JSON boundary modules (JSON_VALUE_BOUNDARIES, interchange)"
                    ));
                }
            }
            // Pure editor-core: no OS IO, process, thread, or async runtime imports.
            if name == "editor-core" {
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
            }
            // No napi tokens outside editor-bridge and editor-addon.
            if !matches!(name, "editor-bridge" | "editor-addon" | "xtask")
                && has_word(&code, "napi")
            {
                problems.push(format!(
                    "{rel_file} references `napi` (allowed only in editor-bridge)"
                ));
            }
            // No new mutable static globals beyond the audited baseline table.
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
        }
    }

    // 7. ORIGINS.md manifest
    problems.extend(origin_problems(&root));
    // 8. Windows-safe dynamic imports in scripts
    problems.extend(script_problems(&root));
    // 9. Frame-loop texture allocation ban (PR-09: only audited pool/init/upload modules may call .create_texture)
    problems.extend(create_texture_problems(&root));
    // 10. No LGPL licence or downstream branding leaks in the tracked files
    problems.extend(leak_problems(&root));
    // 11. No private references
    problems.extend(private_refs::problems(&root, &[]));
    // Rule 11 of the list at the top: the licences of every package the workspace reaches
    problems.extend(licence_problems(&dependency_closure(&meta, &members)));
    // Rule 12 of the list at the top: the pins of the C++ libraries cargo cannot see, in the notices
    match (
        std::fs::read_to_string(root.join("scripts/ocio-libs.sh")),
        std::fs::read_to_string(root.join("THIRD_PARTY_NOTICES.md")),
    ) {
        (Ok(script), Ok(notices)) => problems.extend(pin_problems(&script, &notices)),
        _ => problems
            .push("scripts/ocio-libs.sh or THIRD_PARTY_NOTICES.md cannot be read (rule 12)".into()),
    }
    if problems.is_empty() {
        println!("check-boundaries: {} packages, no problem", packages.len());
        ExitCode::SUCCESS
    } else {
        for p in &problems {
            eprintln!("check-boundaries: {p}");
        }
        ExitCode::FAILURE
    }
}

fn includes_outside(file: &Path, code: &str, allowed: &Path) -> Vec<String> {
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
                    "{shown}: {mac}(\"{literal}\") reaches {}, outside repository root (rule 6)",
                    resolved.display()
                ));
            }
        }
    }
    problems
}

const ORIGINS: &[&str] = &["v2", "0.1.11", "freecut"];
const SOURCE_EXTENSIONS: &[&str] = &["rs", "ts", "tsx", "js", "mjs", "cjs", "wgsl", "sh"];

fn origin_entries(manifest: &str) -> Vec<(String, String)> {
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

fn origin_of<'a>(entries: &'a [(String, String)], rel: &str) -> Option<&'a str> {
    entries
        .iter()
        .filter(|(path, _)| path == rel || (path.ends_with('/') && rel.starts_with(path.as_str())))
        .max_by_key(|(path, _)| path.len())
        .map(|(_, origin)| origin.as_str())
}

fn script_problems(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !["node_modules", "out", "target", "dist"].contains(&name.as_str()) {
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
    for dir in [
        "scripts",
        "desktop/scripts",
        "desktop/apps/standalone/scripts",
    ] {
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

fn imports_a_path(code: &str) -> bool {
    let flat: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    flat.contains("import(path.join(")
        || flat.contains("import(join(")
        || flat.contains("import(path.resolve(")
}

fn origin_problems(root: &Path) -> Vec<String> {
    let manifest_path = root.join("ORIGINS.md");
    let Ok(manifest) = std::fs::read_to_string(&manifest_path) else {
        return vec!["ORIGINS.md is missing (rule 7)".into()];
    };
    let entries = origin_entries(&manifest);
    let mut problems = Vec::new();
    for (path, origin) in &entries {
        if !ORIGINS.contains(&origin.as_str()) {
            problems.push(format!(
                "ORIGINS.md gives `{path}` the origin `{origin}`, which is not an approved origin (rule 7)"
            ));
        }
    }
    let mut stack = ["crates", "desktop", "scripts", "xtask"]
        .into_iter()
        .map(|d| root.join(d))
        .filter(|d| d.is_dir())
        .collect::<Vec<_>>();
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
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if origin_of(&entries, &rel).is_none() {
                problems.push(format!(
                    "{rel} has no entry in ORIGINS.md (rule 7: say where it comes from)"
                ));
            }
        }
    }
    problems
}

fn rust_files(dir: &Path) -> Vec<PathBuf> {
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

fn strip_comments_keep_strings(source: &str) -> String {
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

fn strip_comments(source: &str) -> String {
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

fn has_word(code: &str, token: &str) -> bool {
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

const BRAND_ALLOWLIST: &[&str] = &[
    "ORIGINS.md",
    "README.md",
    "THIRD_PARTY_NOTICES.md",
    "desktop/scripts/check-boundaries.mjs",
    "desktop/packages/editor-ui/src/studio/agent/access.ts",
    "desktop/packages/editor-ui/src/studio/agent/media.ts",
    "desktop/packages/editor-ui/src/studio/agent/protocol.d.ts",
    "desktop/packages/editor-ui/src/studio/desktop/bridge.ts",
    "desktop/packages/editor-ui/src/studio/desktop/microphone.ts",
    "desktop/packages/editor-ui/src/studio/desktop/microphone.test.ts",
    "desktop/packages/editor-ui/src/studio/export-file/wire.ts",
    "desktop/packages/editor-ui/src/studio/media/native-protocol.ts",
    "xtask/src/main.rs",
];

fn leak_problems(root: &Path) -> Vec<String> {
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

const CREATE_TEXTURE_ALLOWLIST: &[&str] = &[
    "crates/editor-engine/src/api.rs",
    "crates/editor-engine/src/export.rs",
    "crates/editor-engine/src/playback.rs",
    "crates/editor-engine/src/player.rs",
    "crates/editor-engine/src/pool.rs",
    "crates/editor-engine/src/proxy.rs",
    "crates/editor-engine/src/retime.rs",
    "crates/editor-engine/src/video.rs",
    "crates/editor-gpu/src/color.rs",
    "crates/editor-gpu/src/compositing/mod.rs",
    "crates/editor-gpu/src/effect_chain/mod.rs",
    "crates/editor-gpu/src/effects/blur.rs",
    "crates/editor-gpu/src/input_color.rs",
    "crates/editor-gpu/src/pool.rs",
    "crates/editor-gpu/src/scopes/mod.rs",
    "crates/editor-gpu/src/stage.rs",
    "crates/editor-gpu/src/transitions/mod.rs",
    "crates/editor-gpu/src/viewport/iosurface.rs",
];

fn create_texture_problems(ve_root: &Path) -> Vec<String> {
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
        if CREATE_TEXTURE_ALLOWLIST.contains(&rel.as_str()) {
            continue;
        }
        let Ok(code) = std::fs::read_to_string(&file) else {
            continue;
        };
        let prod = code.split("#[cfg(test)]").next().unwrap_or(&code);
        let stripped = strip_comments(prod);
        if stripped.contains(".create_texture(") {
            problems.push(format!(
                "{rel} calls `.create_texture(` outside audited init/pool/upload modules"
            ));
        }
    }
    problems
}

/// The licences a dependency may carry (rule 11): permissive ones, which the AGPL-3.0-or-later and the Commercial
/// licence can both take in.
const PERMISSIVE_LICENCES: &[&str] = &[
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
const PERMISSIVE_EXCEPTIONS: &[&str] = &["LLVM-exception"];

/// Dependencies kept on purpose although the permissive licences cannot satisfy theirs, each with the reason. An entry
/// matches the crate name and its exact `license` field (`None`: the crate gives only a `license_file`), so a change of
/// licence fails the check again.
const LICENCE_EXCEPTIONS: &[(&str, Option<&str>, &str)] = &[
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
fn dependency_closure<'a>(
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
fn licence_problems(packages: &[(&str, &str, Option<&str>)]) -> Vec<String> {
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
fn permissive_licence(licence: &str) -> Result<bool, String> {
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
fn shell_pins(script: &str) -> Vec<(&str, &str)> {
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
fn pin_problems(script: &str, notices: &str) -> Vec<String> {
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
}
