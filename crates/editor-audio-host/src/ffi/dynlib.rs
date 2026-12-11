//! Minimal cross-platform dynamic library loader (`LoadLibraryW` on Windows, `dlopen` on Unix)
//! for loading CLAP and VST3 native plugin modules without extra dependencies.

use crate::PluginHostError;
use std::ffi::{CStr, CString, c_void};
use std::path::Path;

#[cfg(windows)]
mod os {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(
            lp_lib_file_name: *const u16,
            h_file: *mut c_void,
            dw_flags: u32,
        ) -> *mut c_void;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const i8) -> *mut c_void;
        fn FreeLibrary(h_lib_module: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }

    const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x0000_0008;

    pub(super) struct RawLib {
        handle: *mut c_void,
    }

    // SAFETY: Library handles are process-global opaque pointers valid across threads.
    unsafe impl Send for RawLib {}
    unsafe impl Sync for RawLib {}

    impl RawLib {
        pub(super) fn open(path: &Path) -> Result<Self, PluginHostError> {
            let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
            wide.push(0);
            // SAFETY: `wide` is a valid NUL-terminated UTF-16 path string.
            let handle = unsafe {
                LoadLibraryExW(
                    wide.as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_WITH_ALTERED_SEARCH_PATH,
                )
            };
            if handle.is_null() {
                // SAFETY: `GetLastError` reads thread-local Windows error code.
                let err = unsafe { GetLastError() };
                return Err(PluginHostError::InvalidPlugin(format!(
                    "LoadLibraryExW failed for {} (Win32 error {err})",
                    path.display()
                )));
            }
            Ok(Self { handle })
        }

        pub(super) fn symbol(&self, name: &CStr) -> Option<*mut c_void> {
            // SAFETY: `self.handle` is a valid loaded module and `name` is NUL-terminated.
            let ptr = unsafe { GetProcAddress(self.handle, name.as_ptr()) };
            if ptr.is_null() { None } else { Some(ptr) }
        }
    }

    impl Drop for RawLib {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                // SAFETY: `self.handle` was returned by `LoadLibraryExW` and is freed once.
                unsafe {
                    let _ = FreeLibrary(self.handle);
                }
                self.handle = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(unix)]
mod os {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    pub(super) struct RawLib {
        handle: *mut c_void,
    }

    // SAFETY: `dlopen` handles are process-global opaque pointers.
    unsafe impl Send for RawLib {}
    unsafe impl Sync for RawLib {}

    impl RawLib {
        pub(super) fn open(path: &Path) -> Result<Self, PluginHostError> {
            let c_path = CString::new(path.as_os_str().as_bytes()).map_err(|_| {
                PluginHostError::InvalidPlugin(format!(
                    "plugin path contains interior NUL: {}",
                    path.display()
                ))
            })?;
            // SAFETY: `c_path` is NUL-terminated and RTLD_NOW | RTLD_LOCAL isolates symbols.
            let handle =
                unsafe { libc::dlopen(c_path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if handle.is_null() {
                // SAFETY: `dlerror` returns a thread-local C string describing the last failure.
                let msg = unsafe {
                    let err = libc::dlerror();
                    if err.is_null() {
                        "unknown dlopen error".to_owned()
                    } else {
                        CStr::from_ptr(err).to_string_lossy().into_owned()
                    }
                };
                return Err(PluginHostError::InvalidPlugin(format!(
                    "dlopen failed for {}: {msg}",
                    path.display()
                )));
            }
            Ok(Self { handle })
        }

        pub(super) fn symbol(&self, name: &CStr) -> Option<*mut c_void> {
            // SAFETY: `self.handle` is a valid `dlopen` handle and `name` is NUL-terminated.
            let ptr = unsafe { libc::dlsym(self.handle, name.as_ptr()) };
            if ptr.is_null() { None } else { Some(ptr) }
        }
    }

    impl Drop for RawLib {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                // SAFETY: `self.handle` was returned by `dlopen` and is closed once.
                unsafe {
                    let _ = libc::dlclose(self.handle);
                }
                self.handle = std::ptr::null_mut();
            }
        }
    }
}

/// RAII dynamic library handle for CLAP / VST3 binary modules.
pub struct DynamicLibrary {
    inner: os::RawLib,
}

impl DynamicLibrary {
    pub fn open(path: &Path) -> Result<Self, PluginHostError> {
        Ok(Self {
            inner: os::RawLib::open(path)?,
        })
    }

    pub fn symbol_raw(&self, name: &str) -> Result<*mut c_void, PluginHostError> {
        let c_name = CString::new(name)
            .map_err(|_| PluginHostError::InvalidPlugin(format!("invalid symbol name `{name}`")))?;
        self.inner.symbol(&c_name).ok_or_else(|| {
            PluginHostError::InvalidPlugin(format!("missing exported symbol `{name}`"))
        })
    }
}
