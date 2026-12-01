// The executable finds the workspace's FFmpeg through an rpath to the folder editor-ffmpeg-sys linked (never the
// system's); packaging will bundle the libraries with @rpath names instead.
fn main() {
    // On Windows the DLLs are found through PATH (editor-ffmpeg-sys/build.rs), and MSVC's linker has no rpath
    let macos = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos");
    if let (true, Ok(dir)) = (macos, std::env::var("DEP_EDITOR_FFMPEG_LIBDIR")) {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{dir}");
    }
}
