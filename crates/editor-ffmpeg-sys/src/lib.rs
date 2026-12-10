#![allow(
    non_upper_case_globals,
    non_camel_case_types,
    non_snake_case,
    clippy::all,
    unsafe_op_in_unsafe_fn
)]

include!(concat!(env!("OUT_DIR"), "/bindings.rs"));

pub const fn averror(errno: i32) -> i32 {
    -errno
}

pub const AVERROR_EOF: i32 =
    -((b'E' as i32) | ((b'O' as i32) << 8) | ((b'F' as i32) << 16) | ((b' ' as i32) << 24));

pub const AVERROR_EAGAIN: i32 = averror(libc::EAGAIN);

pub const AV_NOPTS_VALUE: i64 = i64::MIN;

pub mod check {
    use std::ffi::{CStr, c_void};
    use std::path::PathBuf;

    #[derive(Debug, Clone)]
    pub struct BuildInfo {
        pub version: String,
        pub license: String,
        pub configuration: String,
        pub library: PathBuf,
    }

    pub const EXPECTED_LIBDIR: Option<&str> = match option_env!("EDITOR_FFMPEG_LIBDIR") {
        Some(s) if !s.is_empty() => Some(s),
        _ => None,
    };

    fn is_forbidden_system_dir(dir: &std::path::Path) -> bool {
        let s = dir.to_string_lossy();
        s.starts_with("/usr/lib")
            || s.starts_with("/usr/local")
            || s.starts_with("/opt/homebrew")
            || s.starts_with("/Library")
    }

    fn app_contents_root(path: &std::path::Path) -> Option<PathBuf> {
        let mut cur = PathBuf::new();
        for comp in path.components() {
            cur.push(comp);
            if let std::path::Component::Normal(os) = comp
                && os == "Contents"
                && cur
                    .parent()
                    .and_then(|p| p.file_name())
                    .is_some_and(|n| n.to_string_lossy().ends_with(".app"))
            {
                return Some(cur);
            }
        }
        None
    }

    pub(crate) fn is_allowed_ffmpeg_dir(
        loaded_dir: &std::path::Path,
        expected_dir: Option<&std::path::Path>,
        env_override: Option<&std::path::Path>,
        current_exe: Option<&std::path::Path>,
    ) -> bool {
        if is_forbidden_system_dir(loaded_dir) {
            return false;
        }
        let canon = |p: &std::path::Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        let loaded = canon(loaded_dir);
        if let Some(expected) = expected_dir
            && loaded == canon(expected)
        {
            return true;
        }
        if let Some(env_dir) = env_override
            && loaded == canon(env_dir)
        {
            return true;
        }
        if let Some(exe) = current_exe {
            let exe = canon(exe);
            if let (Some(exe_contents), Some(lib_contents)) =
                (app_contents_root(&exe), app_contents_root(&loaded))
                && exe_contents == lib_contents
            {
                return true;
            }
            if let Some(exe_dir) = exe.parent() {
                for rel in [
                    std::path::Path::new(""),
                    std::path::Path::new("ffmpeg"),
                    std::path::Path::new("../ffmpeg"),
                    std::path::Path::new("../Frameworks"),
                    std::path::Path::new("../lib"),
                ] {
                    if loaded == canon(&exe_dir.join(rel)) {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub fn verify_build() -> Result<BuildInfo, String> {
        // SAFETY: these return static NUL-terminated strings owned by libavcodec / libavutil.
        let (version, license, configuration) = unsafe {
            (
                CStr::from_ptr(crate::av_version_info())
                    .to_string_lossy()
                    .into_owned(),
                CStr::from_ptr(crate::avcodec_license())
                    .to_string_lossy()
                    .into_owned(),
                CStr::from_ptr(crate::avcodec_configuration())
                    .to_string_lossy()
                    .into_owned(),
            )
        };
        let library = loaded_library()?;
        let info = BuildInfo {
            version,
            license,
            configuration,
            library,
        };
        if info.license != "LGPL version 2.1 or later" {
            return Err(format!("the loaded FFmpeg's licence is {:?}", info.license));
        }
        if info.configuration.contains("--enable-gpl")
            || info.configuration.contains("--enable-nonfree")
        {
            return Err(format!(
                "the loaded FFmpeg was configured with GPL or non-free parts: {}",
                info.configuration
            ));
        }
        let expected = EXPECTED_LIBDIR.map(PathBuf::from);
        let env_override = std::env::var_os("EDITOR_FFMPEG_LIBDIR").map(PathBuf::from);
        let current_exe = std::env::current_exe().ok();
        let Some(loaded_dir) = info.library.parent() else {
            return Err(format!(
                "the loaded FFmpeg {} has no parent folder",
                info.library.display()
            ));
        };
        if !is_allowed_ffmpeg_dir(
            loaded_dir,
            expected.as_deref(),
            env_override.as_deref(),
            current_exe.as_deref(),
        ) {
            let detail = match expected {
                Some(path) => format!("expected {}", path.display()),
                None => "bundled or EDITOR_FFMPEG_LIBDIR".to_string(),
            };
            return Err(format!(
                "the process loaded {} instead of the workspace or bundled FFmpeg ({detail})",
                info.library.display(),
            ));
        }
        Ok(info)
    }

    #[cfg(unix)]
    fn loaded_library() -> Result<PathBuf, String> {
        let mut dl: libc::Dl_info = unsafe { std::mem::zeroed() };
        // SAFETY: dladdr only reads the loader's tables for an address inside a loaded image.
        let found = unsafe { libc::dladdr(crate::avcodec_version as *const c_void, &mut dl) };
        if found == 0 || dl.dli_fname.is_null() {
            return Err("dladdr found no image for avcodec_version".into());
        }
        let path = unsafe { CStr::from_ptr(dl.dli_fname) }
            .to_string_lossy()
            .into_owned();
        let path = PathBuf::from(path);
        Ok(path.canonicalize().unwrap_or(path))
    }

    /// The loaded `avcodec-<major>.dll`, asked of the loader by name (the major from the library's own version): the
    /// address of an imported function may be the import thunk inside the executable, not the DLL. Two calls into
    /// `kernel32`, declared here because check-boundaries keeps platform crates out of this one.
    #[cfg(windows)]
    fn loaded_library() -> Result<PathBuf, String> {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        unsafe extern "system" {
            fn GetModuleHandleW(name: *const u16) -> *mut c_void;
            fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
        }
        // SAFETY: returns libavcodec's version number; no pointer.
        let major = unsafe { crate::avcodec_version() } >> 16;
        let name = format!("avcodec-{major}.dll");
        let wide: Vec<u16> = std::ffi::OsStr::new(&name)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: a NUL-terminated name; the handle of a module already loaded, without taking a reference.
        let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
        if module.is_null() {
            return Err(format!("{name} is not loaded in this process"));
        }
        let mut path = vec![0u16; 32768];
        // SAFETY: the buffer's length is passed; the loader writes at most that many characters.
        let len =
            unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) } as usize;
        if len == 0 || len >= path.len() {
            return Err(format!("no file name for the loaded {name}"));
        }
        let path = PathBuf::from(std::ffi::OsString::from_wide(&path[..len]));
        Ok(path.canonicalize().unwrap_or(path))
    }
}

#[cfg(test)]
mod codec_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn the_loaded_ffmpeg_is_the_lgpl_build_of_this_workspace() {
        let info = crate::check::verify_build().unwrap();
        assert!(info.version.starts_with("9.0.2"), "{info:?}");
    }

    #[test]
    fn the_error_codes_match_ffmpeg() {
        assert_eq!(crate::AVERROR_EOF, -0x2046_4f45);
        #[cfg(target_os = "macos")]
        assert_eq!(crate::AVERROR_EAGAIN, -35);
        #[cfg(windows)]
        assert_eq!(crate::AVERROR_EAGAIN, -11);
    }

    #[test]
    fn allowed_ffmpeg_dir_accepts_bundled_and_rejects_system() {
        use std::path::Path;
        let expected = Path::new("/tmp/ws/v2/vendor/ffmpeg/macos-arm64/lib");
        let app_exe = Path::new("/tmp/dist/Video Editor.app/Contents/MacOS/Video Editor");
        let helper_exe = Path::new(
            "/tmp/dist/Video Editor.app/Contents/Frameworks/Video Editor Helper.app/Contents/MacOS/Helper",
        );
        let bundled = Path::new("/tmp/dist/Video Editor.app/Contents/Resources/app/ffmpeg");
        assert!(crate::check::is_allowed_ffmpeg_dir(
            expected,
            Some(expected),
            None,
            Some(app_exe)
        ));
        assert!(crate::check::is_allowed_ffmpeg_dir(
            bundled,
            Some(expected),
            None,
            Some(app_exe)
        ));
        assert!(crate::check::is_allowed_ffmpeg_dir(
            bundled,
            None,
            None,
            Some(app_exe)
        ));
        assert!(crate::check::is_allowed_ffmpeg_dir(
            expected,
            None,
            Some(expected),
            Some(app_exe)
        ));
        assert!(crate::check::is_allowed_ffmpeg_dir(
            Path::new("/tmp/dist/Video Editor.app/Contents/Resources/app/ffmpeg"),
            Some(expected),
            None,
            Some(Path::new(
                "/tmp/dist/Video Editor.app/Contents/Resources/app/bin/editor"
            ))
        ));
        assert!(!crate::check::is_allowed_ffmpeg_dir(
            Path::new("/opt/homebrew/lib"),
            Some(expected),
            None,
            Some(helper_exe)
        ));
        assert!(!crate::check::is_allowed_ffmpeg_dir(
            Path::new("/usr/local/lib"),
            None,
            None,
            Some(app_exe)
        ));
    }
}
