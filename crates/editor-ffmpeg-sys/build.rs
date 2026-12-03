//! Binds and links the FFmpeg that `scripts/build-ffmpeg-shared.sh` built, and nothing else: no
//! pkg-config, no PATH, no system library. `EDITOR_FFMPEG_DIR` may point at another build of the same script (a
//! folder with `include/` and `lib/`); without it the workspace's own `vendor/ffmpeg/<os>-<arch>` is used.
use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=EDITOR_FFMPEG_DIR");
    println!("cargo:rerun-if-changed=wrapper.h");
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.join("../..");
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64".to_string(),
        other => other.to_string(),
    };
    let default = match os.as_str() {
        "macos" => root.join(format!("vendor/ffmpeg/macos-{arch}")),
        "windows" => root.join(format!("vendor/ffmpeg/windows-{arch}")),
        other => panic!("editor-ffmpeg-sys: no FFmpeg build for {other}"),
    };
    let dir = env::var_os("EDITOR_FFMPEG_DIR")
        .map(PathBuf::from)
        .unwrap_or(default);
    let include = dir.join("include");
    let lib = dir.join("lib");
    if !include.join("libavcodec/avcodec.h").exists() {
        panic!(
            "editor-ffmpeg-sys: no FFmpeg at {} — run scripts/build-ffmpeg-shared.sh \
             (a system or Homebrew FFmpeg is never used)",
            dir.display()
        );
    }
    let lib = lib.canonicalize().expect("the FFmpeg lib folder");
    println!("cargo:rerun-if-changed={}", dir.join("stamp.txt").display());
    println!("cargo:rustc-link-search=native={}", lib.display());
    for name in ["avformat", "avcodec", "avutil", "swresample"] {
        println!("cargo:rustc-link-lib=dylib={name}");
    }
    // Where the libraries a process loads are: lib/ on macOS (the .dylib files), bin/ on Windows (the DLLs; lib/ holds
    // the import libraries). DEP_EDITOR_FFMPEG_LIBDIR for the packages that make executables (on macOS they add the
    // rpath; on Windows whoever runs them puts the folder on PATH: xtask verify, the gates, the addon beside its
    // DLLs), and the folder the runtime check compares the loaded library with.
    let loaded = if os == "windows" {
        dir.join("bin")
            .canonicalize()
            .expect("the FFmpeg bin folder")
    } else {
        lib.clone()
    };
    println!("cargo:libdir={}", loaded.display());
    println!("cargo:rustc-env=EDITOR_FFMPEG_LIBDIR={}", loaded.display());
    if os == "macos" {
        // For this package's own tests.
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());
    }

    let mut builder = bindgen::Builder::default()
        .header(manifest.join("wrapper.h").to_string_lossy())
        .clang_arg(format!("-I{}", include.display()))
        .allowlist_function("av.*|avcodec_.*|avformat_.*|avutil_.*|swr_.*|swresample_.*")
        .allowlist_type("AV.*|Swr.*")
        .allowlist_var("AV.*|FF_.*|LIBAV.*|SWR_.*")
        .default_enum_style(bindgen::EnumVariation::ModuleConsts)
        .derive_default(true)
        .layout_tests(false)
        .generate_comments(false);
    if os == "macos" {
        let sdk = Command::new("xcrun")
            .args(["--show-sdk-path"])
            .output()
            .expect("xcrun");
        let sdk = String::from_utf8(sdk.stdout).unwrap();
        builder = builder.clang_arg(format!("-isysroot{}", sdk.trim()));
    }
    if cfg!(windows) && env::var_os("LIBCLANG_PATH").is_none() {
        // bindgen loads libclang at run time; on Windows it is the one Visual Studio installs with its LLVM tools
        if let Some(dir) = visual_studio_libclang() {
            // SAFETY: the build script is single-threaded here; nothing else reads the environment concurrently.
            unsafe { env::set_var("LIBCLANG_PATH", dir) };
        }
    }
    let bindings = builder.generate().expect("bindgen over the FFmpeg headers");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    bindings
        .write_to_file(out.join("bindings.rs"))
        .expect("write the bindings");
}

/// The folder of Visual Studio 2022's `libclang.dll` (its "C++ Clang tools" component), when there is one.
fn visual_studio_libclang() -> Option<PathBuf> {
    let root = PathBuf::from(r"C:\Program Files\Microsoft Visual Studio\2022");
    std::fs::read_dir(&root)
        .ok()?
        .flatten()
        .map(|edition| edition.path().join(r"VC\Tools\Llvm\x64\bin"))
        .find(|dir| dir.join("libclang.dll").is_file())
}
