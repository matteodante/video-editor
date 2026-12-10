//! Compiles `src/shim.cpp` and links the static OpenColorIO 2.5.2 that `scripts/build-ocio-static.sh` (macOS) or
//! `scripts/build-ocio-static-win.sh` (Windows) writes to `<repo>/vendor/ocio/<platform>/`. `EDITOR_OCIO_DIR`
//! points at another build of the same scripts. Nothing comes from the system or from pkg-config.

use std::path::PathBuf;

const OCIO_STAMP: &str = "opencolorio-2.5.2:";

fn env(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|e| format!("editor-color: {name}: {e}"))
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
        .unwrap_or_else(|| manifest.join("../../..").join("vendor/ocio").join(platform));
    let stamp = dir.join("stamp.txt");
    let script = if os == "windows" {
        "build-ocio-static-win.sh"
    } else {
        "build-ocio-static.sh"
    };
    let Ok(stamp_text) = std::fs::read_to_string(&stamp) else {
        return Err(format!(
            "editor-color: {} holds no OpenColorIO build; run `sh video-editor/scripts/{script}` first \
             (or set EDITOR_OCIO_DIR to a build of it)",
            dir.display()
        ));
    };
    if !stamp_text.contains(OCIO_STAMP) {
        return Err(format!(
            "editor-color: {} is not the OpenColorIO 2.5.2 that video-editor/scripts/{script} builds; rebuild it",
            dir.display()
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
