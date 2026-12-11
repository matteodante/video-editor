//! Cross-platform dynamic library loader for OpenFX `.ofx` binaries (`LoadLibraryExW` on Windows,
//! `dlopen` on macOS/Unix), intended to run strictly inside the isolated `editor-ofx-worker`
//! process.

use crate::OfxHostError;
use crate::ofx::ffi::abi::{OfxGetNumberOfPluginsFn, OfxGetPluginFn, OfxPlugin};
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

    // SAFETY: Loaded DLL handles are process-global opaque pointers valid across threads.
    unsafe impl Send for RawLib {}
    unsafe impl Sync for RawLib {}

    impl RawLib {
        pub(super) fn open(path: &Path) -> Result<Self, OfxHostError> {
            let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
            wide.push(0);
            // SAFETY: `wide` is NUL-terminated UTF-16.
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
                return Err(OfxHostError::InvalidPlugin(format!(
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
        pub(super) fn open(path: &Path) -> Result<Self, OfxHostError> {
            let c_path = CString::new(path.as_os_str().as_bytes()).map_err(|_| {
                OfxHostError::InvalidPlugin(format!(
                    "plugin path contains interior NUL: {}",
                    path.display()
                ))
            })?;
            // SAFETY: `c_path` is NUL-terminated; RTLD_NOW | RTLD_LOCAL isolates plugin symbols.
            let handle =
                unsafe { libc::dlopen(c_path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if handle.is_null() {
                // SAFETY: `dlerror` returns a thread-local C string describing the last error.
                let msg = unsafe {
                    let err = libc::dlerror();
                    if err.is_null() {
                        "unknown dlopen error".to_owned()
                    } else {
                        CStr::from_ptr(err).to_string_lossy().into_owned()
                    }
                };
                return Err(OfxHostError::InvalidPlugin(format!(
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

/// Loaded OpenFX binary exposing `OfxGetNumberOfPlugins` and `OfxGetPlugin`.
pub struct OfxDynamicLibrary {
    inner: os::RawLib,
    get_num_plugins: OfxGetNumberOfPluginsFn,
    get_plugin: OfxGetPluginFn,
}

impl OfxDynamicLibrary {
    pub fn open(path: &Path) -> Result<Self, OfxHostError> {
        let inner = os::RawLib::open(path)?;
        let num_sym = CString::new("OfxGetNumberOfPlugins")
            .map_err(|_| OfxHostError::InvalidPlugin("invalid OfxGetNumberOfPlugins".into()))?;
        let get_sym = CString::new("OfxGetPlugin")
            .map_err(|_| OfxHostError::InvalidPlugin("invalid OfxGetPlugin".into()))?;

        let raw_num = inner.symbol(&num_sym).ok_or_else(|| {
            OfxHostError::InvalidPlugin(format!(
                "{} does not export OfxGetNumberOfPlugins",
                path.display()
            ))
        })?;
        let raw_get = inner.symbol(&get_sym).ok_or_else(|| {
            OfxHostError::InvalidPlugin(format!("{} does not export OfxGetPlugin", path.display()))
        })?;

        // SAFETY: OpenFX 1.5 guarantees these two exported symbols have signatures
        // `int OfxGetNumberOfPlugins(void)` and `OfxPlugin* OfxGetPlugin(int nth)`.
        let (get_num_plugins, get_plugin): (OfxGetNumberOfPluginsFn, OfxGetPluginFn) = unsafe {
            (
                std::mem::transmute::<*mut c_void, OfxGetNumberOfPluginsFn>(raw_num),
                std::mem::transmute::<*mut c_void, OfxGetPluginFn>(raw_get),
            )
        };

        Ok(Self {
            inner,
            get_num_plugins,
            get_plugin,
        })
    }

    pub fn plugin_count(&self) -> usize {
        // SAFETY: `get_num_plugins` is a valid exported OpenFX entrypoint inside `self.inner`.
        let n = unsafe { (self.get_num_plugins)() };
        if n <= 0 { 0 } else { n as usize }
    }

    /// Returns a pointer to the `nth` [`OfxPlugin`] struct owned by the loaded module.
    pub fn plugin_ptr(&self, nth: usize) -> Option<*mut OfxPlugin> {
        let count = self.plugin_count();
        if nth >= count {
            return None;
        }
        // SAFETY: `nth < count` and `self.inner` keeps the module alive for `&self`.
        let ptr = unsafe { (self.get_plugin)(nth as std::ffi::c_int) };
        if ptr.is_null() { None } else { Some(ptr) }
    }

    pub fn symbol_raw(&self, name: &str) -> Result<*mut c_void, OfxHostError> {
        let c_name = CString::new(name)
            .map_err(|_| OfxHostError::InvalidPlugin(format!("invalid symbol name `{name}`")))?;
        self.inner
            .symbol(&c_name)
            .ok_or_else(|| OfxHostError::InvalidPlugin(format!("missing exported symbol `{name}`")))
    }
}
