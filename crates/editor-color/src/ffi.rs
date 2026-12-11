//! The only `unsafe` of the crate: raw calls into `shim.cpp`, wrapped in owning handles. `cargo xtask
//! check-boundaries` allows `unsafe` in this file and nowhere else in `editor-color`.

use std::ffi::{CStr, CString, c_char, c_int};
use std::ptr::NonNull;

#[repr(C)]
struct RawConfig {
    _private: [u8; 0],
}

#[repr(C)]
struct RawProcessor {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn ec_version() -> *const c_char;
    fn ec_string_free(s: *mut c_char);
    fn ec_config_from_file(
        path: *const c_char,
        out: *mut *mut RawConfig,
        err: *mut *mut c_char,
    ) -> c_int;
    fn ec_config_from_yaml(
        yaml: *const c_char,
        out: *mut *mut RawConfig,
        err: *mut *mut c_char,
    ) -> c_int;
    fn ec_config_free(config: *mut RawConfig);
    fn ec_config_validate(config: *const RawConfig, err: *mut *mut c_char) -> c_int;
    fn ec_config_serialize(
        config: *const RawConfig,
        out: *mut *mut c_char,
        err: *mut *mut c_char,
    ) -> c_int;
    fn ec_config_cache_id(
        config: *const RawConfig,
        out: *mut *mut c_char,
        err: *mut *mut c_char,
    ) -> c_int;
    fn ec_config_names(
        config: *const RawConfig,
        kind: c_int,
        display: *const c_char,
        out: *mut *mut c_char,
        err: *mut *mut c_char,
    ) -> c_int;
    fn ec_config_space_info(
        config: *const RawConfig,
        name: *const c_char,
        reference: *mut c_int,
        is_data: *mut c_int,
        scene_linear: *mut c_int,
        encoding: *mut *mut c_char,
        err: *mut *mut c_char,
    ) -> c_int;
    fn ec_processor_spaces(
        config: *const RawConfig,
        src: *const c_char,
        dst: *const c_char,
        out: *mut *mut RawProcessor,
        err: *mut *mut c_char,
    ) -> c_int;
    fn ec_processor_display_view(
        config: *const RawConfig,
        src: *const c_char,
        display: *const c_char,
        view: *const c_char,
        inverse: c_int,
        out: *mut *mut RawProcessor,
        err: *mut *mut c_char,
    ) -> c_int;
    fn ec_processor_free(processor: *mut RawProcessor);
    fn ec_processor_cache_id(
        processor: *const RawProcessor,
        out: *mut *mut c_char,
        err: *mut *mut c_char,
    ) -> c_int;
    fn ec_processor_apply_rgb(
        processor: *const RawProcessor,
        rgb: *mut f32,
        pixels: usize,
        err: *mut *mut c_char,
    ) -> c_int;
}

fn c_string(s: &str) -> Result<CString, String> {
    CString::new(s).map_err(|_| format!("`{s}` holds a NUL byte"))
}

/// Takes ownership of a string the shim allocated.
fn take_string(raw: *mut c_char) -> String {
    if raw.is_null() {
        return String::new();
    }
    // SAFETY: the shim returns NUL-terminated strings from `malloc`, released once here.
    let s = unsafe { CStr::from_ptr(raw) }
        .to_string_lossy()
        .into_owned();
    unsafe { ec_string_free(raw) };
    s
}

fn check(status: c_int, err: *mut c_char) -> Result<(), String> {
    if status == 0 {
        take_string(err);
        Ok(())
    } else {
        let message = take_string(err);
        Err(if message.is_empty() {
            "OpenColorIO failed".into()
        } else {
            message
        })
    }
}

pub(crate) fn version() -> String {
    // SAFETY: `GetVersion` returns a static NUL-terminated string.
    unsafe { CStr::from_ptr(ec_version()) }
        .to_string_lossy()
        .into_owned()
}

pub(crate) struct ConfigHandle(NonNull<RawConfig>);

// SAFETY: an OpenColorIO `ConstConfigRcPtr` is immutable and documented as safe to share between threads.
unsafe impl Send for ConfigHandle {}
unsafe impl Sync for ConfigHandle {}

impl Drop for ConfigHandle {
    fn drop(&mut self) {
        // SAFETY: the handle owns the config created by the shim.
        unsafe { ec_config_free(self.0.as_ptr()) }
    }
}

impl ConfigHandle {
    fn from_raw(status: c_int, out: *mut RawConfig, err: *mut c_char) -> Result<Self, String> {
        check(status, err)?;
        NonNull::new(out)
            .map(Self)
            .ok_or_else(|| "OpenColorIO returned no config".into())
    }

    pub(crate) fn from_file(path: &str) -> Result<Self, String> {
        let path = c_string(path)?;
        let mut out = std::ptr::null_mut();
        let mut err = std::ptr::null_mut();
        // SAFETY: valid C string and out-pointers; the shim catches every exception.
        let status = unsafe { ec_config_from_file(path.as_ptr(), &mut out, &mut err) };
        Self::from_raw(status, out, err)
    }

    pub(crate) fn from_yaml(yaml: &str) -> Result<Self, String> {
        let yaml = c_string(yaml)?;
        let mut out = std::ptr::null_mut();
        let mut err = std::ptr::null_mut();
        // SAFETY: as in `from_file`.
        let status = unsafe { ec_config_from_yaml(yaml.as_ptr(), &mut out, &mut err) };
        Self::from_raw(status, out, err)
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        let mut err = std::ptr::null_mut();
        // SAFETY: `self.0` is a live config.
        let status = unsafe { ec_config_validate(self.0.as_ptr(), &mut err) };
        check(status, err)
    }

    fn string_out(
        &self,
        call: impl FnOnce(*const RawConfig, *mut *mut c_char, *mut *mut c_char) -> c_int,
    ) -> Result<String, String> {
        let mut out = std::ptr::null_mut();
        let mut err = std::ptr::null_mut();
        let status = call(self.0.as_ptr(), &mut out, &mut err);
        let result = take_string(out);
        check(status, err).map(|()| result)
    }

    pub(crate) fn serialize(&self) -> Result<String, String> {
        // SAFETY: live config and out-pointers.
        self.string_out(|c, o, e| unsafe { ec_config_serialize(c, o, e) })
    }

    pub(crate) fn cache_id(&self) -> Result<String, String> {
        // SAFETY: live config and out-pointers.
        self.string_out(|c, o, e| unsafe { ec_config_cache_id(c, o, e) })
    }

    /// `kind` 0 colour spaces, 1 displays, 2 views of `display`.
    pub(crate) fn names(&self, kind: c_int, display: &str) -> Result<Vec<String>, String> {
        let display = c_string(display)?;
        // SAFETY: live config, valid C string and out-pointers.
        let joined =
            self.string_out(|c, o, e| unsafe { ec_config_names(c, kind, display.as_ptr(), o, e) })?;
        Ok(if joined.is_empty() {
            Vec::new()
        } else {
            joined.split('\n').map(str::to_owned).collect()
        })
    }

    /// `(display_referred, is_data, scene_linear, encoding)` of a colour space.
    pub(crate) fn space_info(&self, name: &str) -> Result<(bool, bool, bool, String), String> {
        let name = c_string(name)?;
        let (mut reference, mut is_data, mut scene_linear) = (0, 0, 0);
        let mut encoding = std::ptr::null_mut();
        let mut err = std::ptr::null_mut();
        // SAFETY: live config, valid C string and out-pointers.
        let status = unsafe {
            ec_config_space_info(
                self.0.as_ptr(),
                name.as_ptr(),
                &mut reference,
                &mut is_data,
                &mut scene_linear,
                &mut encoding,
                &mut err,
            )
        };
        let enc = take_string(encoding);
        check(status, err).map(|()| (reference == 1, is_data == 1, scene_linear == 1, enc))
    }

    pub(crate) fn processor(&self, src: &str, dst: &str) -> Result<ProcessorHandle, String> {
        let (src, dst) = (c_string(src)?, c_string(dst)?);
        let mut out = std::ptr::null_mut();
        let mut err = std::ptr::null_mut();
        // SAFETY: live config, valid C strings and out-pointers.
        let status = unsafe {
            ec_processor_spaces(
                self.0.as_ptr(),
                src.as_ptr(),
                dst.as_ptr(),
                &mut out,
                &mut err,
            )
        };
        ProcessorHandle::from_raw(status, out, err)
    }

    pub(crate) fn display_view(
        &self,
        src: &str,
        display: &str,
        view: &str,
        inverse: bool,
    ) -> Result<ProcessorHandle, String> {
        let (src, display, view) = (c_string(src)?, c_string(display)?, c_string(view)?);
        let mut out = std::ptr::null_mut();
        let mut err = std::ptr::null_mut();
        // SAFETY: live config, valid C strings and out-pointers.
        let status = unsafe {
            ec_processor_display_view(
                self.0.as_ptr(),
                src.as_ptr(),
                display.as_ptr(),
                view.as_ptr(),
                c_int::from(inverse),
                &mut out,
                &mut err,
            )
        };
        ProcessorHandle::from_raw(status, out, err)
    }
}

pub(crate) struct ProcessorHandle(NonNull<RawProcessor>);

// SAFETY: OpenColorIO processors and CPU processors are immutable once built and safe to use from several threads.
unsafe impl Send for ProcessorHandle {}
unsafe impl Sync for ProcessorHandle {}

impl Drop for ProcessorHandle {
    fn drop(&mut self) {
        // SAFETY: the handle owns the processor created by the shim.
        unsafe { ec_processor_free(self.0.as_ptr()) }
    }
}

impl ProcessorHandle {
    fn from_raw(status: c_int, out: *mut RawProcessor, err: *mut c_char) -> Result<Self, String> {
        check(status, err)?;
        NonNull::new(out)
            .map(Self)
            .ok_or_else(|| "OpenColorIO returned no processor".into())
    }

    pub(crate) fn cache_id(&self) -> Result<String, String> {
        let mut out = std::ptr::null_mut();
        let mut err = std::ptr::null_mut();
        // SAFETY: live processor and out-pointers.
        let status = unsafe { ec_processor_cache_id(self.0.as_ptr(), &mut out, &mut err) };
        let id = take_string(out);
        check(status, err).map(|()| id)
    }

    pub(crate) fn apply_rgb(&self, rgb: &mut [[f32; 3]]) -> Result<(), String> {
        let mut err = std::ptr::null_mut();
        // SAFETY: `rgb` is `len` contiguous RGB triples the shim reads and writes in place.
        let status = unsafe {
            ec_processor_apply_rgb(
                self.0.as_ptr(),
                rgb.as_mut_ptr().cast::<f32>(),
                rgb.len(),
                &mut err,
            )
        };
        check(status, err)
    }
}
