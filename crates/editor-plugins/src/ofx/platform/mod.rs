//! Platform-specific shared-memory frame transport and GPU render negotiation primitives.
//!
//! All `unsafe` OS calls (`CreateFileMappingW`, `MapViewOfFile`, `CreateEventW`, POSIX `shm_open`,
//! `mmap`) and platform GPU surface tokens (`IOSurface` / Metal on macOS, DX12/CPU-float SHM on
//! Windows) are strictly isolated inside this module so higher-level IPC, host, and render-graph
//! code stays 100% safe Rust.

use crate::OfxHostError;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64};
use std::time::Duration;

/// Cache-line-aligned shared-memory header placed at byte offset 0 of a mapped frame channel.
/// Immediately followed by `input_pixels: [f32; max_floats]` and `output_pixels: [f32; max_floats]`
/// aligned to 64 bytes.
pub const OFX_SHM_MAGIC: u64 = 0x4544_4F46_5831_3501; // "EDOFX15\x01"
pub const OFX_SHM_VERSION: u32 = 1;
pub const MAX_OFX_IPC_PARAMS: usize = 64;
pub const MAX_OFX_PARAM_NAME_LEN: usize = 64;
pub const MAX_OFX_PARAM_STR_LEN: usize = 128;

pub const STATE_IDLE: u32 = 0;
pub const STATE_HOST_READY: u32 = 1;
pub const STATE_WORKER_DONE: u32 = 2;
pub const STATE_SHUTDOWN: u32 = 3;

pub const CMD_NOP: u32 = 0;
pub const CMD_RENDER: u32 = 1;
pub const CMD_SHUTDOWN: u32 = 100;

pub const PARAM_KIND_DOUBLE: u32 = 1;
pub const PARAM_KIND_INT: u32 = 2;
pub const PARAM_KIND_BOOL: u32 = 3;
pub const PARAM_KIND_RGBA: u32 = 4;
pub const PARAM_KIND_RGB: u32 = 5;
pub const PARAM_KIND_DOUBLE2D: u32 = 6;
pub const PARAM_KIND_CHOICE: u32 = 7;
pub const PARAM_KIND_STRING: u32 = 8;

/// Fixed-size shared-memory parameter value slot transferred alongside each frame.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ShmParamSlot {
    pub kind: u32,
    pub name_len: u32,
    pub str_len: u32,
    pub int_val: i32,
    pub floats: [f64; 4],
    pub name: [u8; MAX_OFX_PARAM_NAME_LEN],
    pub str_val: [u8; MAX_OFX_PARAM_STR_LEN],
}

impl Default for ShmParamSlot {
    fn default() -> Self {
        Self {
            kind: 0,
            name_len: 0,
            str_len: 0,
            int_val: 0,
            floats: [0.0; 4],
            name: [0; MAX_OFX_PARAM_NAME_LEN],
            str_val: [0; MAX_OFX_PARAM_STR_LEN],
        }
    }
}

/// Platform GPU surface handoff metadata negotiated per OpenFX 1.5 `ofxGPURender.h` properties.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuHandoffHeader {
    /// Non-zero when a macOS `IOSurface` ID is attached for zero-copy Metal rendering.
    pub iosurface_in_id: u32,
    pub iosurface_out_id: u32,
    /// Non-zero when a Windows DX12 / CPU-float shared-memory fast path is active.
    pub gpu_backend: u32,
    pub _reserved: u32,
}

#[repr(C, align(64))]
pub struct SharedFrameHeader {
    pub magic: AtomicU64,
    pub version: AtomicU32,
    pub worker_ready: AtomicU32,
    pub state: AtomicU32,
    pub worker_sleeping: AtomicU32,
    pub host_sleeping: AtomicU32,
    pub command: AtomicU32,
    pub host_seq: AtomicU64,
    pub worker_seq: AtomicU64,
    pub status_code: AtomicU32,
    pub max_width: u32,
    pub max_height: u32,
    pub width: u32,
    pub height: u32,
    pub param_count: u32,
    pub time: f64,
    pub gpu: GpuHandoffHeader,
    pub params: [ShmParamSlot; MAX_OFX_IPC_PARAMS],
}

/// Active platform GPU render negotiation capabilities advertised to OpenFX 1.5 plugins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlatformGpuNegotiation {
    pub metal_supported: bool,
    pub cuda_supported: bool,
    pub opencl_supported: bool,
    pub opengl_supported: bool,
    pub iosurface_zero_copy_scaffold: bool,
    pub dx12_shm_fast_path: bool,
}

impl PlatformGpuNegotiation {
    pub const fn host_default() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self {
                metal_supported: true,
                cuda_supported: false,
                opencl_supported: false,
                opengl_supported: false,
                iosurface_zero_copy_scaffold: true,
                dx12_shm_fast_path: false,
            }
        }
        #[cfg(windows)]
        {
            Self {
                metal_supported: false,
                cuda_supported: false,
                opencl_supported: false,
                opengl_supported: false,
                iosurface_zero_copy_scaffold: false,
                dx12_shm_fast_path: true,
            }
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            Self {
                metal_supported: false,
                cuda_supported: false,
                opencl_supported: false,
                opengl_supported: false,
                iosurface_zero_copy_scaffold: false,
                dx12_shm_fast_path: false,
            }
        }
    }
}

/// Calculates the 64-byte-aligned byte offsets for `(input_offset, output_offset, total_bytes)`.
pub fn frame_layout_bytes(
    max_width: u32,
    max_height: u32,
) -> Result<(usize, usize, usize), OfxHostError> {
    if max_width == 0 || max_height == 0 {
        return Err(OfxHostError::InvalidArgument(
            "shared frame dimensions must be > 0".into(),
        ));
    }
    let header_size = std::mem::size_of::<SharedFrameHeader>();
    let input_offset = (header_size + 63) & !63;
    let pixels = (max_width as usize)
        .checked_mul(max_height as usize)
        .ok_or_else(|| OfxHostError::InvalidArgument("frame dimensions overflow".into()))?;
    let plane_bytes = pixels
        .checked_mul(4 * std::mem::size_of::<f32>())
        .ok_or_else(|| OfxHostError::InvalidArgument("frame byte size overflow".into()))?;
    let aligned_plane = (plane_bytes + 63) & !63;
    let output_offset = input_offset
        .checked_add(aligned_plane)
        .ok_or_else(|| OfxHostError::InvalidArgument("shm output offset overflow".into()))?;
    let total_bytes = output_offset
        .checked_add(aligned_plane)
        .ok_or_else(|| OfxHostError::InvalidArgument("shm total size overflow".into()))?;
    Ok((input_offset, output_offset, total_bytes))
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    type WinHandle = *mut c_void;

    const INVALID_HANDLE_VALUE: WinHandle = -1isize as WinHandle;
    const PAGE_READWRITE: u32 = 0x04;
    const FILE_MAP_ALL_ACCESS: u32 = 0x000F_001F;
    const EVENT_ALL_ACCESS: u32 = 0x001F_0003;
    const WAIT_OBJECT_0: u32 = 0x0000_0000;
    const ERROR_ALREADY_EXISTS: u32 = 183;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: u32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileMappingW(
            h_file: WinHandle,
            lp_attrs: *const c_void,
            fl_protect: u32,
            dw_max_size_high: u32,
            dw_max_size_low: u32,
            lp_name: *const u16,
        ) -> WinHandle;
        fn OpenFileMappingW(
            dw_desired_access: u32,
            b_inherit_handle: i32,
            lp_name: *const u16,
        ) -> WinHandle;
        fn MapViewOfFile(
            h_file_mapping_object: WinHandle,
            dw_desired_access: u32,
            dw_file_offset_high: u32,
            dw_file_offset_low: u32,
            dw_number_of_bytes_to_map: usize,
        ) -> *mut c_void;
        fn UnmapViewOfFile(lp_base_address: *const c_void) -> i32;
        fn CloseHandle(h_object: WinHandle) -> i32;
        fn CreateEventW(
            lp_event_attributes: *const c_void,
            b_manual_reset: i32,
            b_initial_state: i32,
            lp_name: *const u16,
        ) -> WinHandle;
        fn OpenEventW(
            dw_desired_access: u32,
            b_inherit_handle: i32,
            lp_name: *const u16,
        ) -> WinHandle;
        fn SetEvent(h_event: WinHandle) -> i32;
        fn WaitForSingleObject(h_handle: WinHandle, dw_milliseconds: u32) -> u32;
        fn GetLastError() -> u32;
        fn CreateJobObjectW(lp_job_attributes: *const c_void, lp_name: *const u16) -> WinHandle;
        fn SetInformationJobObject(
            h_job: WinHandle,
            job_object_information_class: u32,
            lp_job_object_information: *const c_void,
            cb_job_object_information_length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(h_job: WinHandle, h_process: WinHandle) -> i32;
    }

    fn to_wide_local(name: &str) -> Vec<u16> {
        let full = format!("Local\\{name}");
        let mut wide: Vec<u16> = std::ffi::OsStr::new(&full).encode_wide().collect();
        wide.push(0);
        wide
    }

    pub(super) struct ShmRegion {
        handle: WinHandle,
        ptr: *mut u8,
        len: usize,
    }

    // SAFETY: Mapped shared memory pointer is owned exclusively by this RAII wrapper.
    unsafe impl Send for ShmRegion {}
    unsafe impl Sync for ShmRegion {}

    impl ShmRegion {
        pub(super) fn create(name: &str, len: usize) -> Result<Self, OfxHostError> {
            let wide = to_wide_local(name);
            let high = ((len as u64) >> 32) as u32;
            let low = (len as u64 & 0xFFFF_FFFF) as u32;
            // SAFETY: `wide` is NUL-terminated UTF-16 and `INVALID_HANDLE_VALUE` uses pagefile backing.
            let handle = unsafe {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    std::ptr::null(),
                    PAGE_READWRITE,
                    high,
                    low,
                    wide.as_ptr(),
                )
            };
            let last_err = unsafe { GetLastError() };
            if handle.is_null() {
                return Err(OfxHostError::Ipc(format!(
                    "CreateFileMappingW({name}, {len}) failed (Win32 error {last_err})"
                )));
            }
            if last_err == ERROR_ALREADY_EXISTS {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err(OfxHostError::Ipc(format!(
                    "CreateFileMappingW({name}) collision: shared memory already exists"
                )));
            }
            // SAFETY: `handle` is valid and `len` matches the allocation size.
            let ptr = unsafe { MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, len) };
            if ptr.is_null() {
                let err = unsafe { GetLastError() };
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err(OfxHostError::Ipc(format!(
                    "MapViewOfFile({name}) failed (Win32 error {err})"
                )));
            }
            // Zero only the header region; Windows pagefile-backed mappings are demand-zeroed by the OS.
            let header_len = std::mem::size_of::<SharedFrameHeader>().min(len);
            // SAFETY: `ptr` is writable for `len` bytes.
            unsafe {
                std::ptr::write_bytes(ptr.cast::<u8>(), 0, header_len);
            }
            Ok(Self {
                handle,
                ptr: ptr.cast::<u8>(),
                len,
            })
        }

        pub(super) fn open(name: &str, len: usize) -> Result<Self, OfxHostError> {
            let wide = to_wide_local(name);
            // SAFETY: `wide` is NUL-terminated UTF-16.
            let handle = unsafe { OpenFileMappingW(FILE_MAP_ALL_ACCESS, 0, wide.as_ptr()) };
            if handle.is_null() {
                let err = unsafe { GetLastError() };
                return Err(OfxHostError::Ipc(format!(
                    "OpenFileMappingW({name}) failed (Win32 error {err})"
                )));
            }
            // SAFETY: `handle` is valid and `len` matches creator layout.
            let ptr = unsafe { MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, len) };
            if ptr.is_null() {
                let err = unsafe { GetLastError() };
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err(OfxHostError::Ipc(format!(
                    "MapViewOfFile({name}) failed (Win32 error {err})"
                )));
            }
            Ok(Self {
                handle,
                ptr: ptr.cast::<u8>(),
                len,
            })
        }

        pub(super) fn as_ptr(&self) -> *mut u8 {
            self.ptr
        }

        pub(super) fn len(&self) -> usize {
            self.len
        }
    }

    impl Drop for ShmRegion {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                // SAFETY: `self.ptr` was returned by `MapViewOfFile`.
                unsafe {
                    let _ = UnmapViewOfFile(self.ptr.cast::<c_void>());
                }
                self.ptr = std::ptr::null_mut();
            }
            if !self.handle.is_null() {
                // SAFETY: `self.handle` was returned by `CreateFileMappingW`/`OpenFileMappingW`.
                unsafe {
                    let _ = CloseHandle(self.handle);
                }
                self.handle = std::ptr::null_mut();
            }
        }
    }

    pub(super) struct NamedEvent {
        handle: WinHandle,
    }

    // SAFETY: Win32 event handles are thread-safe kernel objects.
    unsafe impl Send for NamedEvent {}
    unsafe impl Sync for NamedEvent {}

    impl NamedEvent {
        pub(super) fn create(name: &str) -> Result<Self, OfxHostError> {
            let wide = to_wide_local(name);
            // Auto-reset event (`b_manual_reset = 0`), initially unsignaled.
            // SAFETY: `wide` is NUL-terminated UTF-16.
            let handle = unsafe { CreateEventW(std::ptr::null(), 0, 0, wide.as_ptr()) };
            let last_err = unsafe { GetLastError() };
            if handle.is_null() {
                return Err(OfxHostError::Ipc(format!(
                    "CreateEventW({name}) failed (Win32 error {last_err})"
                )));
            }
            if last_err == ERROR_ALREADY_EXISTS {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err(OfxHostError::Ipc(format!(
                    "CreateEventW({name}) collision: named event already exists"
                )));
            }
            Ok(Self { handle })
        }

        pub(super) fn open(name: &str) -> Result<Self, OfxHostError> {
            let wide = to_wide_local(name);
            // SAFETY: `wide` is NUL-terminated UTF-16.
            let handle = unsafe { OpenEventW(EVENT_ALL_ACCESS, 0, wide.as_ptr()) };
            if handle.is_null() {
                let err = unsafe { GetLastError() };
                return Err(OfxHostError::Ipc(format!(
                    "OpenEventW({name}) failed (Win32 error {err})"
                )));
            }
            Ok(Self { handle })
        }

        pub(super) fn signal(&self) {
            // SAFETY: `self.handle` is a valid Win32 event handle.
            unsafe {
                let _ = SetEvent(self.handle);
            }
        }

        pub(super) fn wait(&self, timeout: Duration) -> bool {
            let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
            // SAFETY: `self.handle` is a valid Win32 event handle.
            unsafe { WaitForSingleObject(self.handle, ms) == WAIT_OBJECT_0 }
        }
    }

    impl Drop for NamedEvent {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                // SAFETY: `self.handle` is closed once on drop.
                unsafe {
                    let _ = CloseHandle(self.handle);
                }
                self.handle = std::ptr::null_mut();
            }
        }
    }

    pub(super) struct WorkerJobObject {
        handle: WinHandle,
    }

    // SAFETY: Win32 job object handles are thread-safe kernel objects.
    unsafe impl Send for WorkerJobObject {}
    unsafe impl Sync for WorkerJobObject {}

    impl WorkerJobObject {
        pub(super) fn new_kill_on_close() -> Result<Self, OfxHostError> {
            // SAFETY: Creates an anonymous Win32 job object with KILL_ON_JOB_CLOSE.
            let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if handle.is_null() {
                let err = unsafe { GetLastError() };
                return Err(OfxHostError::WorkerSpawn(format!(
                    "CreateJobObjectW failed (Win32 error {err})"
                )));
            }
            let mut info = JobObjectExtendedLimitInformation::default();
            info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = unsafe {
                SetInformationJobObject(
                    handle,
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                    std::ptr::from_ref(&info).cast::<c_void>(),
                    std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
                )
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err(OfxHostError::WorkerSpawn(format!(
                    "SetInformationJobObject(KILL_ON_JOB_CLOSE) failed (Win32 error {err})"
                )));
            }
            Ok(Self { handle })
        }

        pub(super) fn assign(&self, child: &std::process::Child) -> Result<(), OfxHostError> {
            use std::os::windows::io::AsRawHandle;
            let proc_handle = child.as_raw_handle();
            // SAFETY: Both `self.handle` (job object) and `proc_handle` (live child) are valid handles.
            let ok = unsafe { AssignProcessToJobObject(self.handle, proc_handle) };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                return Err(OfxHostError::WorkerSpawn(format!(
                    "AssignProcessToJobObject failed (Win32 error {err})"
                )));
            }
            Ok(())
        }
    }

    impl Drop for WorkerJobObject {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                // SAFETY: Closes the job handle; if the child is still alive, Windows terminates it.
                unsafe {
                    let _ = CloseHandle(self.handle);
                }
                self.handle = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(unix)]
mod os {
    use super::*;
    use std::ffi::CString;

    pub(super) struct ShmRegion {
        name: CString,
        owner: bool,
        ptr: *mut u8,
        len: usize,
    }

    // SAFETY: Mapped shared memory pointer is owned by this RAII struct.
    unsafe impl Send for ShmRegion {}
    unsafe impl Sync for ShmRegion {}

    fn shm_c_name(name: &str) -> Result<CString, OfxHostError> {
        // macOS `shm_open` names are limited to 31 bytes including leading '/'.
        let trimmed: String = name.chars().take(28).collect();
        CString::new(format!("/{trimmed}"))
            .map_err(|_| OfxHostError::Ipc(format!("invalid shm name `{name}`")))
    }

    impl ShmRegion {
        pub(super) fn create(name: &str, len: usize) -> Result<Self, OfxHostError> {
            let c_name = shm_c_name(name)?;
            // SAFETY: POSIX `shm_open` (`O_CREAT | O_EXCL`), `ftruncate`, `mmap`, and `close`.
            unsafe {
                let fd = libc::shm_open(
                    c_name.as_ptr(),
                    libc::O_CREAT | libc::O_EXCL | libc::O_RDWR,
                    0o600,
                );
                if fd < 0 {
                    return Err(OfxHostError::Ipc(format!(
                        "shm_open create({name}) failed: {}",
                        std::io::Error::last_os_error()
                    )));
                }
                if libc::ftruncate(fd, len as libc::off_t) != 0 {
                    let err = std::io::Error::last_os_error();
                    let _ = libc::close(fd);
                    let _ = libc::shm_unlink(c_name.as_ptr());
                    return Err(OfxHostError::Ipc(format!(
                        "ftruncate({name}, {len}) failed: {err}"
                    )));
                }
                let ptr = libc::mmap(
                    std::ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    fd,
                    0,
                );
                let _ = libc::close(fd);
                if ptr == libc::MAP_FAILED || ptr.is_null() {
                    let err = std::io::Error::last_os_error();
                    let _ = libc::shm_unlink(c_name.as_ptr());
                    return Err(OfxHostError::Ipc(format!("mmap({name}) failed: {err}")));
                }
                let header_len = std::mem::size_of::<SharedFrameHeader>().min(len);
                std::ptr::write_bytes(ptr.cast::<u8>(), 0, header_len);
                Ok(Self {
                    name: c_name,
                    owner: true,
                    ptr: ptr.cast::<u8>(),
                    len,
                })
            }
        }

        pub(super) fn open(name: &str, len: usize) -> Result<Self, OfxHostError> {
            let c_name = shm_c_name(name)?;
            // SAFETY: POSIX `shm_open` + `mmap` on existing shared-memory object.
            unsafe {
                let fd = libc::shm_open(c_name.as_ptr(), libc::O_RDWR, 0o600);
                if fd < 0 {
                    return Err(OfxHostError::Ipc(format!(
                        "shm_open open({name}) failed: {}",
                        std::io::Error::last_os_error()
                    )));
                }
                let ptr = libc::mmap(
                    std::ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    fd,
                    0,
                );
                let _ = libc::close(fd);
                if ptr == libc::MAP_FAILED || ptr.is_null() {
                    return Err(OfxHostError::Ipc(format!(
                        "mmap open({name}) failed: {}",
                        std::io::Error::last_os_error()
                    )));
                }
                // Unlink the POSIX SHM directory entry immediately once mapped so crashing/SIGKILL
                // on either side never leaks an orphaned SHM entry (existing mappings stay valid).
                let _ = libc::shm_unlink(c_name.as_ptr());
                Ok(Self {
                    name: c_name,
                    owner: false,
                    ptr: ptr.cast::<u8>(),
                    len,
                })
            }
        }

        pub(super) fn as_ptr(&self) -> *mut u8 {
            self.ptr
        }

        pub(super) fn len(&self) -> usize {
            self.len
        }
    }

    impl Drop for ShmRegion {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                // SAFETY: `self.ptr` was returned by `mmap`.
                unsafe {
                    let _ = libc::munmap(self.ptr.cast::<c_void>(), self.len);
                }
                self.ptr = std::ptr::null_mut();
            }
            if self.owner {
                // SAFETY: `self.name` is valid NUL-terminated shm name owned by this process.
                unsafe {
                    let _ = libc::shm_unlink(self.name.as_ptr());
                }
            }
        }
    }

    pub(super) struct NamedEvent;

    impl NamedEvent {
        pub(super) fn create(_name: &str) -> Result<Self, OfxHostError> {
            Ok(Self)
        }

        pub(super) fn open(_name: &str) -> Result<Self, OfxHostError> {
            Ok(Self)
        }

        pub(super) fn signal(&self) {}

        pub(super) fn wait(&self, timeout: Duration) -> bool {
            std::thread::sleep(timeout.min(Duration::from_micros(250)));
            false
        }
    }

    pub(super) struct WorkerJobObject;

    impl WorkerJobObject {
        pub(super) fn new_kill_on_close() -> Result<Self, OfxHostError> {
            Ok(Self)
        }

        pub(super) fn assign(&self, _child: &std::process::Child) -> Result<(), OfxHostError> {
            Ok(())
        }
    }

    impl Drop for WorkerJobObject {
        fn drop(&mut self) {}
    }
}

/// Safe RAII wrapper over the mapped shared-memory frame region and cross-process wakeup events.
pub struct RawShmFrameRegion {
    region: os::ShmRegion,
    host_to_worker: os::NamedEvent,
    worker_to_host: os::NamedEvent,
    input_offset: usize,
    output_offset: usize,
    max_floats: usize,
    max_width: u32,
    max_height: u32,
}

impl RawShmFrameRegion {
    pub fn create(name: &str, max_width: u32, max_height: u32) -> Result<Self, OfxHostError> {
        let (input_offset, output_offset, total_bytes) = frame_layout_bytes(max_width, max_height)?;
        let region = os::ShmRegion::create(name, total_bytes)?;
        let host_to_worker = os::NamedEvent::create(&format!("{name}_h2w"))?;
        let worker_to_host = os::NamedEvent::create(&format!("{name}_w2h"))?;
        let max_floats = (max_width as usize) * (max_height as usize) * 4;
        if region.len() < total_bytes
            || !(region.as_ptr() as usize).is_multiple_of(std::mem::align_of::<SharedFrameHeader>())
        {
            return Err(OfxHostError::Ipc(format!(
                "shared frame region `{name}` alignment/size mismatch"
            )));
        }
        Ok(Self {
            region,
            host_to_worker,
            worker_to_host,
            input_offset,
            output_offset,
            max_floats,
            max_width,
            max_height,
        })
    }

    pub fn open(name: &str, max_width: u32, max_height: u32) -> Result<Self, OfxHostError> {
        let (input_offset, output_offset, total_bytes) = frame_layout_bytes(max_width, max_height)?;
        let region = os::ShmRegion::open(name, total_bytes)?;
        let host_to_worker = os::NamedEvent::open(&format!("{name}_h2w"))?;
        let worker_to_host = os::NamedEvent::open(&format!("{name}_w2h"))?;
        let max_floats = (max_width as usize) * (max_height as usize) * 4;
        if region.len() < total_bytes
            || !(region.as_ptr() as usize).is_multiple_of(std::mem::align_of::<SharedFrameHeader>())
        {
            return Err(OfxHostError::Ipc(format!(
                "shared frame region `{name}` alignment/size mismatch"
            )));
        }
        Ok(Self {
            region,
            host_to_worker,
            worker_to_host,
            input_offset,
            output_offset,
            max_floats,
            max_width,
            max_height,
        })
    }

    #[inline]
    pub fn max_dimensions(&self) -> (u32, u32) {
        (self.max_width, self.max_height)
    }

    #[inline]
    pub fn total_bytes(&self) -> usize {
        self.region.len()
    }

    #[inline]
    pub fn header(&self) -> &SharedFrameHeader {
        // SAFETY: Region alignment and size were verified on create/open and live for `&self`.
        unsafe { &*self.region.as_ptr().cast::<SharedFrameHeader>() }
    }

    /// Host-side mutable header write, called only while the atomic state machine grants host
    /// ownership (`state != STATE_HOST_READY`).
    #[inline]
    pub fn write_host_metadata(
        &self,
        cmd: u32,
        width: u32,
        height: u32,
        time: f64,
        params: &[ShmParamSlot],
        gpu: GpuHandoffHeader,
    ) {
        let pcount = params.len().min(MAX_OFX_IPC_PARAMS);
        // SAFETY: Synchronized by the atomic state machine (`STATE_IDLE` / `STATE_WORKER_DONE`).
        unsafe {
            let h = &mut *self.region.as_ptr().cast::<SharedFrameHeader>();
            h.width = width;
            h.height = height;
            h.time = time;
            h.param_count = pcount as u32;
            h.gpu = gpu;
            if pcount > 0 {
                h.params[..pcount].copy_from_slice(&params[..pcount]);
            }
            h.command.store(cmd, std::sync::atomic::Ordering::Relaxed);
            h.host_seq
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Host-side zero-copy mutable view of the shared input RGBA `f32` frame buffer.
    #[inline]
    pub fn input_slice_mut(&mut self, float_count: usize) -> &mut [f32] {
        let n = float_count.min(self.max_floats);
        // SAFETY: `input_offset` is 64-byte aligned and `n <= max_floats` fits within `region.len()`.
        unsafe {
            let ptr = self.region.as_ptr().add(self.input_offset).cast::<f32>();
            std::slice::from_raw_parts_mut(ptr, n)
        }
    }

    /// Shared read-only view of the input RGBA `f32` frame buffer (used by worker during render).
    #[inline]
    pub fn input_slice(&self, float_count: usize) -> &[f32] {
        let n = float_count.min(self.max_floats);
        // SAFETY: `input_offset` is 64-byte aligned and `n <= max_floats` fits within `region.len()`.
        unsafe {
            let ptr = self.region.as_ptr().add(self.input_offset).cast::<f32>();
            std::slice::from_raw_parts(ptr, n)
        }
    }

    /// Host-side read-only view of the rendered output RGBA `f32` frame buffer.
    #[inline]
    pub fn output_slice(&self, float_count: usize) -> &[f32] {
        let n = float_count.min(self.max_floats);
        // SAFETY: `output_offset` is 64-byte aligned and `n <= max_floats` fits within `region.len()`.
        unsafe {
            let ptr = self.region.as_ptr().add(self.output_offset).cast::<f32>();
            std::slice::from_raw_parts(ptr, n)
        }
    }

    /// Worker-side zero-copy mutable view of the output RGBA `f32` frame buffer, plus read-only
    /// input slice (disjoint memory regions).
    #[inline]
    pub fn worker_io_slices_mut(&mut self, float_count: usize) -> (&[f32], &mut [f32]) {
        let n = float_count.min(self.max_floats);
        // SAFETY: `input_offset` and `output_offset` point to strictly non-overlapping 64-byte-aligned
        // regions inside `self.region`, each sized for at least `max_floats` `f32` elements.
        unsafe {
            let base = self.region.as_ptr();
            let in_ptr = base.add(self.input_offset).cast::<f32>();
            let out_ptr = base.add(self.output_offset).cast::<f32>();
            (
                std::slice::from_raw_parts(in_ptr, n),
                std::slice::from_raw_parts_mut(out_ptr, n),
            )
        }
    }

    #[inline]
    pub fn init_host_header(&self) {
        let h = self.header();
        // SAFETY: Called once right after `create` before any worker attaches.
        unsafe {
            let hm = &mut *self.region.as_ptr().cast::<SharedFrameHeader>();
            hm.max_width = self.max_width;
            hm.max_height = self.max_height;
        }
        h.magic
            .store(OFX_SHM_MAGIC, std::sync::atomic::Ordering::Release);
        h.version
            .store(OFX_SHM_VERSION, std::sync::atomic::Ordering::Release);
        h.worker_ready
            .store(0, std::sync::atomic::Ordering::Release);
        h.state
            .store(STATE_IDLE, std::sync::atomic::Ordering::Release);
        h.worker_sleeping
            .store(0, std::sync::atomic::Ordering::Release);
        h.host_sleeping
            .store(0, std::sync::atomic::Ordering::Release);
        h.command
            .store(CMD_NOP, std::sync::atomic::Ordering::Release);
    }

    #[inline]
    pub fn signal_host_to_worker(&self) {
        self.host_to_worker.signal();
    }

    #[inline]
    pub fn wait_host_to_worker(&self, timeout: Duration) -> bool {
        self.host_to_worker.wait(timeout)
    }

    #[inline]
    pub fn signal_worker_to_host(&self) {
        self.worker_to_host.signal();
    }

    #[inline]
    pub fn wait_worker_to_host(&self, timeout: Duration) -> bool {
        self.worker_to_host.wait(timeout)
    }
}

/// OS process lifetime guard binding a child OFX worker to its host:
/// - Windows: Win32 Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
/// - Unix/macOS: no-op (paired with piped-stdin EOF monitoring and eager `shm_unlink`).
pub struct WorkerJobObject {
    inner: os::WorkerJobObject,
}

impl WorkerJobObject {
    pub fn new_kill_on_close() -> Result<Self, OfxHostError> {
        Ok(Self {
            inner: os::WorkerJobObject::new_kill_on_close()?,
        })
    }

    pub fn assign(&self, child: &std::process::Child) -> Result<(), OfxHostError> {
        self.inner.assign(child)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ofx_shm_create_rejects_duplicate_name_collision() {
        let name = format!("ed_ofx_dup_{}", std::process::id());
        let first = RawShmFrameRegion::create(&name, 16, 16).expect("create first ofx shm");
        let second = RawShmFrameRegion::create(&name, 16, 16);
        assert!(
            second.is_err(),
            "second RawShmFrameRegion::create with identical name must fail instead of clobbering live mapping"
        );
        drop(first);
    }
}
