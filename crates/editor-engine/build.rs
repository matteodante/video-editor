// This package's tests find the workspace's FFmpeg through an rpath to the folder editor-ffmpeg-sys linked (a link
// argument of that package does not reach this one's test binaries).
fn main() {
    // On Windows the DLLs are found through PATH (editor-ffmpeg-sys/build.rs), and MSVC's linker has no rpath
    let macos = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos");
    if let (true, Ok(dir)) = (macos, std::env::var("DEP_EDITOR_FFMPEG_LIBDIR")) {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{dir}");
    }
}
