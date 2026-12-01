// Sets N-API linker flags (e.g. -undefined dynamic_lookup on macOS) and embeds FFmpeg rpath.
fn main() {
    napi_build::setup();
    let macos = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos");
    if let (true, Ok(dir)) = (macos, std::env::var("DEP_EDITOR_FFMPEG_LIBDIR")) {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{dir}");
    }
}
