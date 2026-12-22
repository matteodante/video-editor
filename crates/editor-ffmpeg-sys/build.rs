use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-env-changed=EDITOR_FFMPEG_DIR");
    println!("cargo:rerun-if-changed=wrapper.h");
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    let os = env::var("CARGO_CFG_TARGET_OS")?;
    let arch = match env::var("CARGO_CFG_TARGET_ARCH")?.as_str() {
        "aarch64" => "arm64".to_string(),
        other => other.to_string(),
    };
    let platform = match os.as_str() {
        "macos" | "windows" => format!("{os}-{arch}"),
        other => return Err(format!("editor-ffmpeg-sys: no FFmpeg build for {other}").into()),
    };
    // `vendor/` stands in this repository's own checkout, or beside `video-editor/` in a workspace that contains it.
    let [own, outer] =
        ["../..", "../../.."].map(|up| manifest.join(up).join("vendor/ffmpeg").join(&platform));
    let dir = env::var_os("EDITOR_FFMPEG_DIR")
        .map(PathBuf::from)
        .unwrap_or(if own.is_dir() { own } else { outer });
    let include = dir.join("include");
    let lib = dir.join("lib");
    if !include.join("libavcodec/avcodec.h").exists() {
        return Err(format!(
            "editor-ffmpeg-sys: no FFmpeg at {} — run video-editor/scripts/build-ffmpeg-shared.sh \
             (a system or Homebrew FFmpeg is never used)",
            dir.display()
        )
        .into());
    }
    let lib = lib.canonicalize()?;
    println!("cargo:rerun-if-changed={}", dir.join("stamp.txt").display());
    println!("cargo:rustc-link-search=native={}", lib.display());
    for name in ["avformat", "avcodec", "avutil", "swresample"] {
        println!("cargo:rustc-link-lib=dylib={name}");
    }
    let loaded = if os == "windows" {
        dir.join("bin").canonicalize()?
    } else {
        lib.clone()
    };
    println!("cargo:libdir={}", loaded.display());
    if env::var("PROFILE").as_deref() == Ok("debug") {
        println!("cargo:rustc-env=EDITOR_FFMPEG_LIBDIR={}", loaded.display());
    }
    if os == "macos" {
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
        let sdk = Command::new("xcrun").args(["--show-sdk-path"]).output()?;
        let sdk = String::from_utf8(sdk.stdout)?;
        builder = builder.clang_arg(format!("-isysroot{}", sdk.trim()));
    }
    if cfg!(windows)
        && env::var_os("LIBCLANG_PATH").is_none()
        && let Some(dir) = visual_studio_libclang()
    {
        // SAFETY: the build script is single-threaded here; nothing else reads the environment concurrently.
        unsafe { env::set_var("LIBCLANG_PATH", dir) };
    }
    let bindings = builder.generate()?;
    let out = PathBuf::from(env::var("OUT_DIR")?);
    bindings.write_to_file(out.join("bindings.rs"))?;
    Ok(())
}

fn visual_studio_libclang() -> Option<PathBuf> {
    let root = PathBuf::from(r"C:\Program Files\Microsoft Visual Studio\2022");
    std::fs::read_dir(&root)
        .ok()?
        .flatten()
        .map(|edition| edition.path().join(r"VC\Tools\Llvm\x64\bin"))
        .find(|dir| dir.join("libclang.dll").is_file())
}
