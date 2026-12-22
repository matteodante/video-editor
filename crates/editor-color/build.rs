//! Compiles `src/shim.cpp` and links the static OpenColorIO 2.5.2 that `scripts/build-ocio-static.sh` (macOS) or
//! `scripts/build-ocio-static-win.sh` (Windows) writes to `<repo>/vendor/ocio/<platform>/`. `EDITOR_OCIO_DIR`
//! points at another build of the same scripts. Nothing comes from the system or from pkg-config.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn env(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|e| format!("editor-color: {name}: {e}"))
}

/// Evaluates simple `KEY=VALUE` assignments (with `\` line continuations and `$VAR` expansion) from
/// `ocio-libs.sh` and the platform build script so `build.rs` enforces the exact stamp written by the
/// pinned build scripts.
fn load_shell_vars(path: &Path, vars: &mut HashMap<String, String>) -> Result<(), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("editor-color: {}: {e}", path.display()))?;
    let mut logical = Vec::new();
    let mut current = String::new();
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if let Some(prefix) = line.strip_suffix('\\') {
            current.push_str(prefix);
        } else {
            current.push_str(line);
            logical.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        logical.push(current);
    }
    for line in logical {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, raw_val)) = trimmed.split_once('=') else {
            continue;
        };
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        {
            continue;
        }
        let val = raw_val
            .trim()
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(raw_val.trim());
        let expanded = expand_vars(val, vars);
        vars.insert(key.to_owned(), expanded);
    }
    Ok(())
}

fn expand_vars(input: &str, vars: &HashMap<String, String>) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            if end > start {
                let name = &input[start..end];
                if let Some(val) = vars.get(name) {
                    out.push_str(val);
                } else {
                    out.push('$');
                    out.push_str(name);
                }
                i = end;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn main() -> Result<(), String> {
    let manifest = PathBuf::from(env("CARGO_MANIFEST_DIR")?);
    let os = env("CARGO_CFG_TARGET_OS")?;
    let arch = env("CARGO_CFG_TARGET_ARCH")?;
    let platform = match (os.as_str(), arch.as_str()) {
        ("macos", "aarch64") => "macos-arm64",
        ("macos", "x86_64") => "macos-x86_64",
        ("windows", "x86_64") => "windows-x64",
        (os, arch) => {
            return Err(format!(
                "editor-color: no vendored OpenColorIO build for {os}-{arch}"
            ));
        }
    };
    println!("cargo:rerun-if-env-changed=EDITOR_OCIO_DIR");
    let dir = std::env::var_os("EDITOR_OCIO_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            // This repository's own checkout first, then a workspace that contains it.
            let [own, outer] = ["../..", "../../.."]
                .map(|up| manifest.join(up).join("vendor/ocio").join(platform));
            if own.is_dir() { own } else { outer }
        });
    let stamp = dir.join("stamp.txt");
    let script = if os == "windows" {
        "build-ocio-static-win.sh"
    } else {
        "build-ocio-static.sh"
    };
    let scripts_dir = manifest.join("../../scripts");
    let ocio_libs_sh = scripts_dir.join("ocio-libs.sh");
    let build_sh = scripts_dir.join(script);
    println!("cargo:rerun-if-changed={}", ocio_libs_sh.display());
    println!("cargo:rerun-if-changed={}", build_sh.display());
    let mut vars = HashMap::new();
    load_shell_vars(&ocio_libs_sh, &mut vars)?;
    load_shell_vars(&build_sh, &mut vars)?;
    let expected_stamp = vars.get("STAMP").ok_or_else(|| {
        format!(
            "editor-color: could not read STAMP from {}",
            build_sh.display()
        )
    })?;

    let Ok(stamp_text) = std::fs::read_to_string(&stamp) else {
        return Err(format!(
            "editor-color: {} holds no OpenColorIO build; run `sh video-editor/scripts/{script}` first \
             (or set EDITOR_OCIO_DIR to a build of it)",
            dir.display()
        ));
    };
    if stamp_text.trim() != expected_stamp.trim() {
        return Err(format!(
            "editor-color: {} stamp mismatch (got `{}` but expected `{}`); rebuild with `sh video-editor/scripts/{script}`",
            dir.display(),
            stamp_text.trim(),
            expected_stamp.trim()
        ));
    }
    println!("cargo:rerun-if-changed={}", stamp.display());
    println!("cargo:rerun-if-changed=src/shim.cpp");

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++17")
        .file("src/shim.cpp")
        .include(dir.join("include"))
        .define("OpenColorIO_SKIP_IMPORTS", None)
        .warnings(true);
    if os == "windows" {
        build.flag("/EHsc").static_crt(false);
    }
    build.compile("editor_ocio_shim");

    let lib = dir.join("lib");
    println!("cargo:rustc-link-search=native={}", lib.display());
    let mut names: Vec<String> = std::fs::read_dir(&lib)
        .map_err(|e| format!("editor-color: {}: {e}", lib.display()))?
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            if os == "windows" {
                name.strip_suffix(".lib").map(str::to_owned)
            } else {
                name.strip_prefix("lib")?
                    .strip_suffix(".a")
                    .map(str::to_owned)
            }
        })
        .collect();
    names.sort();
    if !names.iter().any(|n| n == "OpenColorIO") {
        return Err(format!(
            "editor-color: {} holds no static OpenColorIO library",
            lib.display()
        ));
    }
    for name in &names {
        println!("cargo:rustc-link-lib=static={name}");
    }
    if os == "macos" {
        for framework in ["ColorSync", "CoreFoundation", "CoreGraphics", "IOKit"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    } else if os == "windows" {
        for system in ["user32", "gdi32"] {
            println!("cargo:rustc-link-lib={system}");
        }
    }
    Ok(())
}
