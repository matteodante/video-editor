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

use editor_xtask::{
    DocBudget, allowlist_cap_problems, built_editor_cli, cargo_cmd, cargo_metadata,
    check_crate_includes, check_editor_core_purity, check_editor_types_deps,
    check_json_value_boundary, check_mutable_statics, check_napi_deps, check_napi_tokens,
    check_ort_and_network_deps, check_path_deps, check_pkg_config_deps, check_platform_crates,
    check_platform_tokens, check_presentation_tokens, check_unsafe_isolation,
    create_texture_problems, dependency_closure, doc_hygiene_problems,
    font_provider_boundary_problems, generated_ts_drift_problems, has_cargo_machete,
    has_cargo_nextest, large_rust_file_problems, leak_problems, licence_problems, npm_cmd,
    origin_problems, package_rel_dir, packager_ocio_license_problems, pin_problems,
    platform_file_split_problems, private_refs, run_captured, runtime_envs, rust_files,
    script_problems, search_path, strip_comments, workspace_members, workspace_packages,
    write_session_commands_ts,
};
use serde_json::Value;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("check-boundaries") => check_boundaries(),
        Some("gen-types") => gen_types(),
        Some("verify") => verify(),
        _ => {
            eprintln!("usage: cargo xtask <check-boundaries|gen-types|verify>");
            ExitCode::from(2)
        }
    }
}

fn gen_types() -> ExitCode {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf();
    match write_session_commands_ts(&root) {
        Ok(path) => {
            let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let rel = path.strip_prefix(&root).unwrap_or(&path);
            println!("gen-types: wrote {} ({bytes} bytes)", rel.display());
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("gen-types: {err}");
            ExitCode::FAILURE
        }
    }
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
    let path = search_path(&root, true);
    let extra_envs = runtime_envs(&root, true);
    let use_nextest = has_cargo_nextest(&cargo, &path);

    let desktop = root.join("desktop");
    if !desktop.join("node_modules").is_dir() {
        eprintln!("verify: FAILED at the desktop check: run `npm ci` in desktop/ first");
        return ExitCode::FAILURE;
    }

    let run_cargo = |name: &str, args: &[&str]| -> bool {
        let started = std::time::Instant::now();
        let status = cargo_cmd(&cargo, &root, &path, &extra_envs, args)
            .status()
            .expect("cargo");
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
            if !run_cargo("check-boundaries", &["xtask", "check-boundaries"]) {
                return false;
            }
            if has_cargo_machete(&cargo, &path) {
                if !run_cargo(
                    "machete",
                    &["machete", "--skip-target-dir", "crates", "xtask"],
                ) {
                    return false;
                }
            } else {
                println!("verify: machete skipped (cargo-machete not installed on PATH)");
            }
            run_cargo("build editor-cli", &["build", "-p", "editor-cli"])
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

fn check_boundaries() -> ExitCode {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf();
    let meta = match cargo_metadata(&root) {
        Ok(meta) => meta,
        Err(stderr) => {
            eprintln!("{stderr}");
            return ExitCode::FAILURE;
        }
    };
    let members = workspace_members(&meta);
    let packages = workspace_packages(&meta, &members);
    let mut problems = Vec::new();

    for p in &packages {
        let name = p["name"].as_str().unwrap();
        let dir = package_rel_dir(p, &root);
        let deps: &[Value] = p["dependencies"].as_array().unwrap();
        let direct: Vec<&str> = deps.iter().map(|d| d["name"].as_str().unwrap()).collect();
        // 2. platform crates, napi, pkg-config
        problems.extend(check_platform_crates(
            name,
            &direct,
            false,
            "only editor-gpu may",
        ));
        problems.extend(check_napi_deps(name, &direct));
        problems.extend(check_pkg_config_deps(
            name,
            &direct,
            "scripts/build-ffmpeg-shared*.sh",
        ));
        problems.extend(check_ort_and_network_deps(name, deps));
        problems.extend(check_editor_types_deps(name, &direct));
        // 5. AGPL-3.0-or-later licence
        if p["license"].as_str() != Some("AGPL-3.0-or-later") {
            problems.push(format!(
                "{name} has licence {:?}, expected AGPL-3.0-or-later",
                p["license"]
            ));
        }
        // 6. no path dependency or include macro leaves the repo root
        problems.extend(check_path_deps(name, deps, &root, "the repository root"));
        problems.extend(check_crate_includes(
            &root.join(&dir),
            &root,
            "repository root",
        ));
        // 3 and 4. unsafe and platform/presentation handle isolation
        for file in rust_files(&root.join(&dir).join("src")) {
            let rel_file = file
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let code = strip_comments(&std::fs::read_to_string(&file).unwrap());
            problems.extend(check_unsafe_isolation(
                &rel_file,
                name,
                &code,
                false,
                "allowed only in FFI and interop modules",
            ));
            problems.extend(check_platform_tokens(&rel_file, name, &code, false));
            problems.extend(check_presentation_tokens(
                &rel_file,
                name,
                &code,
                false,
                "only editor-gpu/src/viewport/",
            ));
            problems.extend(check_json_value_boundary(&rel_file, name, &code));
            problems.extend(check_editor_core_purity(&rel_file, name, &code));
            problems.extend(check_napi_tokens(&rel_file, name, &code));
            problems.extend(check_mutable_statics(&rel_file, &code));
        }
    }

    // 7. ORIGINS.md manifest
    problems.extend(origin_problems(&root));
    // 8. Windows-safe dynamic imports in scripts
    problems.extend(script_problems(
        &root,
        &[
            "scripts",
            "desktop/scripts",
            "desktop/apps/standalone/scripts",
        ],
    ));
    // 9. Frame-loop texture allocation ban (PR-09: only audited pool/init/upload modules may call .create_texture)
    problems.extend(create_texture_problems(&root, ""));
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
    // Rule 13: agent doc size and line-length budgets
    problems.extend(doc_hygiene_problems(
        &root,
        &[
            DocBudget {
                rel_path: "AGENTS.md",
                max_bytes: 12 * 1024,
                max_line_chars: 700,
                forbid_done_entries: false,
            },
            DocBudget {
                rel_path: "docs/ARCHITECTURE.md",
                max_bytes: 14 * 1024,
                max_line_chars: 700,
                forbid_done_entries: false,
            },
        ],
        None,
    ));
    // Rule 14: standalone packagers must copy OpenColorIO LICENSES/ and NOTICE.txt
    problems.extend(packager_ocio_license_problems(
        &root,
        &[
            "desktop/apps/standalone/scripts/package-mac.mjs",
            "desktop/apps/standalone/scripts/package-win.mjs",
        ],
    ));
    // Rule 15 (PR-38): strict platform file split and DesktopFontProvider isolation
    problems.extend(platform_file_split_problems(&root, ""));
    problems.extend(font_provider_boundary_problems(&root, ""));
    problems.extend(allowlist_cap_problems());
    problems.extend(large_rust_file_problems(&root, ""));
    problems.extend(generated_ts_drift_problems(&root, ""));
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
