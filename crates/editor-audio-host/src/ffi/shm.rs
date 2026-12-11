//! OS shared-memory mapping and cross-process event signaling primitives.
//!
//! - Windows: `CreateFileMappingW` / `OpenFileMappingW` / `MapViewOfFile` + named Win32 Events
//!   (`CreateEventW` / `OpenEventW` / `SetEvent` / `WaitForSingleObject`).
//! - Unix / macOS: POSIX `shm_open` / `ftruncate` / `mmap` (`MAP_SHARED`) + atomic polling with
//!   short yield/sleep fallback.

use crate::PluginHostError;
use std::ffi::c_void;
use std::time::Duration;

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

    // SAFETY: Mapped shared memory pointer is owned exclusively by this region wrapper.
    unsafe impl Send for ShmRegion {}
    unsafe impl Sync for ShmRegion {}

    impl ShmRegion {
        pub(super) fn create(name: &str, len: usize) -> Result<Self, PluginHostError> {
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
                return Err(PluginHostError::Ipc(format!(
                    "CreateFileMappingW({name}) failed (Win32 error {last_err})"
                )));
            }
            if last_err == ERROR_ALREADY_EXISTS {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err(PluginHostError::Ipc(format!(
                    "CreateFileMappingW({name}) collision: shared memory already exists"
                )));
            }
            // SAFETY: `handle` is a valid file mapping handle.
            let ptr = unsafe { MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, len) };
            if ptr.is_null() {
                let err = unsafe { GetLastError() };
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err(PluginHostError::Ipc(format!(
                    "MapViewOfFile({name}) failed (Win32 error {err})"
                )));
            }
            // Zero-initialize freshly created region.
            // SAFETY: `ptr` is valid for `len` writable bytes.
            unsafe {
                std::ptr::write_bytes(ptr.cast::<u8>(), 0, len);
            }
            Ok(Self {
                handle,
                ptr: ptr.cast::<u8>(),
                len,
            })
        }

        pub(super) fn open(name: &str, len: usize) -> Result<Self, PluginHostError> {
            let wide = to_wide_local(name);
            // SAFETY: `wide` is NUL-terminated UTF-16.
            let handle = unsafe { OpenFileMappingW(FILE_MAP_ALL_ACCESS, 0, wide.as_ptr()) };
            if handle.is_null() {
                let err = unsafe { GetLastError() };
                return Err(PluginHostError::Ipc(format!(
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
                return Err(PluginHostError::Ipc(format!(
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
        pub(super) fn create(name: &str) -> Result<Self, PluginHostError> {
            let wide = to_wide_local(name);
            // Auto-reset event (`b_manual_reset = 0`), initially unsignaled (`b_initial_state = 0`).
            // SAFETY: `wide` is NUL-terminated UTF-16.
            let handle = unsafe { CreateEventW(std::ptr::null(), 0, 0, wide.as_ptr()) };
            let last_err = unsafe { GetLastError() };
            if handle.is_null() {
                return Err(PluginHostError::Ipc(format!(
                    "CreateEventW({name}) failed (Win32 error {last_err})"
                )));
            }
            if last_err == ERROR_ALREADY_EXISTS {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err(PluginHostError::Ipc(format!(
                    "CreateEventW({name}) collision: named event already exists"
                )));
            }
            Ok(Self { handle })
        }

        pub(super) fn open(name: &str) -> Result<Self, PluginHostError> {
            let wide = to_wide_local(name);
            // SAFETY: `wide` is NUL-terminated UTF-16.
            let handle = unsafe { OpenEventW(EVENT_ALL_ACCESS, 0, wide.as_ptr()) };
            if handle.is_null() {
                let err = unsafe { GetLastError() };
                return Err(PluginHostError::Ipc(format!(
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
        pub(super) fn new_kill_on_close() -> Result<Self, PluginHostError> {
            // SAFETY: Creates an anonymous Win32 job object configured with KILL_ON_JOB_CLOSE.
            let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if handle.is_null() {
                let err = unsafe { GetLastError() };
                return Err(PluginHostError::WorkerSpawn(format!(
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
                return Err(PluginHostError::WorkerSpawn(format!(
                    "SetInformationJobObject(KILL_ON_JOB_CLOSE) failed (Win32 error {err})"
                )));
            }
            Ok(Self { handle })
        }

        pub(super) fn assign(&self, child: &std::process::Child) -> Result<(), PluginHostError> {
            use std::os::windows::io::AsRawHandle;
            let proc_handle = child.as_raw_handle();
            // SAFETY: Both `self.handle` (job object) and `proc_handle` (live child) are valid handles.
            let ok = unsafe { AssignProcessToJobObject(self.handle, proc_handle) };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                return Err(PluginHostError::WorkerSpawn(format!(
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

    // SAFETY: Mapped shared memory pointer is owned by this struct.
    unsafe impl Send for ShmRegion {}
    unsafe impl Sync for ShmRegion {}

    fn shm_c_name(name: &str) -> Result<CString, PluginHostError> {
        // macOS shm_open names are limited to 31 bytes including leading '/'.
        let trimmed: String = name.chars().take(28).collect();
        CString::new(format!("/{trimmed}"))
            .map_err(|_| PluginHostError::Ipc(format!("invalid shm name `{name}`")))
    }

    impl ShmRegion {
        pub(super) fn create(name: &str, len: usize) -> Result<Self, PluginHostError> {
            let c_name = shm_c_name(name)?;
            // SAFETY: POSIX `shm_open` (`O_CREAT | O_EXCL`), `ftruncate`, `mmap`, and `close`.
            unsafe {
                let fd = libc::shm_open(
                    c_name.as_ptr(),
                    libc::O_CREAT | libc::O_EXCL | libc::O_RDWR,
                    0o600,
                );
                if fd < 0 {
                    return Err(PluginHostError::Ipc(format!(
                        "shm_open create({name}) failed: {}",
                        std::io::Error::last_os_error()
                    )));
                }
                if libc::ftruncate(fd, len as libc::off_t) != 0 {
                    let err = std::io::Error::last_os_error();
                    let _ = libc::close(fd);
                    let _ = libc::shm_unlink(c_name.as_ptr());
                    return Err(PluginHostError::Ipc(format!(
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
                    return Err(PluginHostError::Ipc(format!("mmap({name}) failed: {err}")));
                }
                std::ptr::write_bytes(ptr.cast::<u8>(), 0, len);
                Ok(Self {
                    name: c_name,
                    owner: true,
                    ptr: ptr.cast::<u8>(),
                    len,
                })
            }
        }

        pub(super) fn open(name: &str, len: usize) -> Result<Self, PluginHostError> {
            let c_name = shm_c_name(name)?;
            // SAFETY: POSIX `shm_open` + `mmap` on existing shared-memory object.
            unsafe {
                let fd = libc::shm_open(c_name.as_ptr(), libc::O_RDWR, 0o600);
                if fd < 0 {
                    return Err(PluginHostError::Ipc(format!(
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
                    return Err(PluginHostError::Ipc(format!(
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
                // SAFETY: `self.name` is valid NUL-terminated shm path owned by this process.
                unsafe {
                    let _ = libc::shm_unlink(self.name.as_ptr());
                }
            }
        }
    }

    /// Lightweight cross-process wakeup fallback on POSIX platforms (atomic polling in `ipc` handles
    /// sub-millisecond audio wakeups; this parks idle workers with minimal CPU usage).
    pub(super) struct NamedEvent;

    impl NamedEvent {
        pub(super) fn create(_name: &str) -> Result<Self, PluginHostError> {
            Ok(Self)
        }

        pub(super) fn open(_name: &str) -> Result<Self, PluginHostError> {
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
        pub(super) fn new_kill_on_close() -> Result<Self, PluginHostError> {
            Ok(Self)
        }

        pub(super) fn assign(&self, _child: &std::process::Child) -> Result<(), PluginHostError> {
            Ok(())
        }
    }

    impl Drop for WorkerJobObject {
        fn drop(&mut self) {}
    }
}

/// Safe wrapper over a mapped shared-memory block of type `T`.
pub struct SharedMemory<T> {
    region: os::ShmRegion,
    _marker: std::marker::PhantomData<T>,
}

impl<T> SharedMemory<T> {
    pub fn create(name: &str) -> Result<Self, PluginHostError> {
        let len = std::mem::size_of::<T>();
        let region = os::ShmRegion::create(name, len)?;
        if !(region.as_ptr() as usize).is_multiple_of(std::mem::align_of::<T>()) {
            return Err(PluginHostError::Ipc(format!(
                "shared memory `{name}` alignment mismatch"
            )));
        }
        Ok(Self {
            region,
            _marker: std::marker::PhantomData,
        })
    }

    pub fn open(name: &str) -> Result<Self, PluginHostError> {
        let len = std::mem::size_of::<T>();
        let region = os::ShmRegion::open(name, len)?;
        if region.len() < len
            || !(region.as_ptr() as usize).is_multiple_of(std::mem::align_of::<T>())
        {
            return Err(PluginHostError::Ipc(format!(
                "shared memory `{name}` size/alignment mismatch"
            )));
        }
        Ok(Self {
            region,
            _marker: std::marker::PhantomData,
        })
    }

    pub fn get(&self) -> &T {
        // SAFETY: Region size & alignment were verified above and lives for `&self`.
        unsafe { &*self.region.as_ptr().cast::<T>() }
    }

    /// Raw pointer to the mapped shared-memory block for single-writer payload updates synchronized
    /// by the atomic state machine in `T`.
    pub fn as_mut_ptr(&self) -> *mut T {
        self.region.as_ptr().cast::<T>()
    }
}

/// Cross-process signal event paired with [`SharedMemory`].
pub struct CrossProcessEvent {
    inner: os::NamedEvent,
}

impl CrossProcessEvent {
    pub fn create(name: &str) -> Result<Self, PluginHostError> {
        Ok(Self {
            inner: os::NamedEvent::create(name)?,
        })
    }

    pub fn open(name: &str) -> Result<Self, PluginHostError> {
        Ok(Self {
            inner: os::NamedEvent::open(name)?,
        })
    }

    pub fn signal(&self) {
        self.inner.signal();
    }

    pub fn wait(&self, timeout: Duration) -> bool {
        self.inner.wait(timeout)
    }
}

/// OS process lifetime guard binding a child worker to its host:
/// - Windows: Win32 Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
/// - Unix/macOS: no-op (paired with piped-stdin EOF monitoring and eager `shm_unlink`).
pub struct WorkerJobObject {
    inner: os::WorkerJobObject,
}

impl WorkerJobObject {
    pub fn new_kill_on_close() -> Result<Self, PluginHostError> {
        Ok(Self {
            inner: os::WorkerJobObject::new_kill_on_close()?,
        })
    }

    pub fn assign(&self, child: &std::process::Child) -> Result<(), PluginHostError> {
        self.inner.assign(child)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[repr(C)]
    struct DummyShm {
        value: u64,
    }

    #[test]
    fn shm_create_rejects_duplicate_name_collision() {
        let name = format!("ed_ap_dup_{}", std::process::id());
        let first = SharedMemory::<DummyShm>::create(&name).expect("create first shm");
        let second = SharedMemory::<DummyShm>::create(&name);
        assert!(
            second.is_err(),
            "second SharedMemory::create with identical name must fail instead of clobbering live mapping"
        );
        drop(first);
    }

    #[cfg(windows)]
    #[test]
    fn windows_job_object_terminates_assigned_child_on_drop() {
        let mut child = std::process::Command::new("cmd")
            .args(["/C", "ping", "-n", "30", "127.0.0.1"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn sleeping child");
        let job = WorkerJobObject::new_kill_on_close().expect("create job object");
        job.assign(&child).expect("assign child to job object");
        drop(job);

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        let exited = loop {
            if matches!(child.try_wait(), Ok(Some(_))) {
                break true;
            }
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(exited, "dropping WorkerJobObject must kill assigned child");
    }
}
