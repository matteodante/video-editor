use std::ffi::c_void;

const PROCESS_DUP_HANDLE: u32 = 0x0040;
const DUPLICATE_SAME_ACCESS: u32 = 0x0000_0002;
const INVALID_HANDLE_VALUE: *mut c_void = (-1isize) as *mut c_void;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> *mut c_void;
    fn DuplicateHandle(
        source_process: *mut c_void,
        source_handle: *mut c_void,
        target_process: *mut c_void,
        target_handle: *mut *mut c_void,
        desired_access: u32,
        inherit_handle: i32,
        options: u32,
    ) -> i32;
    fn CloseHandle(object: *mut c_void) -> i32;
    fn GetLastError() -> u32;
}

pub(crate) struct SurfaceTableInner {
    handles: Vec<*mut c_void>,
}

// SAFETY: duplicated Win32 NT handles belong to this process until closed once in `clear`/`Drop`.
unsafe impl Send for SurfaceTableInner {}
unsafe impl Sync for SurfaceTableInner {}

impl SurfaceTableInner {
    pub(crate) fn lookup_from_pid(
        surface_ids: &[u32],
        owner_pid: Option<u32>,
    ) -> Result<Self, String> {
        let mut table = Self {
            handles: Vec::with_capacity(surface_ids.len()),
        };
        if surface_ids.is_empty() {
            return Ok(table);
        }
        // SAFETY: Win32 process/handle calls; owned handles (`opened_source` and duplicated targets)
        // are closed cleanly on error or drop.
        unsafe {
            let current_proc = GetCurrentProcess();
            let opened_source = match owner_pid {
                Some(pid) if pid != 0 && pid != std::process::id() => {
                    let proc_handle = OpenProcess(PROCESS_DUP_HANDLE, 0, pid);
                    if proc_handle.is_null() {
                        let code = GetLastError();
                        return Err(format!(
                            "OpenProcess({pid}, PROCESS_DUP_HANDLE): Win32 error {code}"
                        ));
                    }
                    Some(proc_handle)
                }
                _ => None,
            };
            let source_proc = opened_source.unwrap_or(current_proc);
            for &id in surface_ids {
                let mut dup: *mut c_void = std::ptr::null_mut();
                let ok = DuplicateHandle(
                    source_proc,
                    id as usize as *mut c_void,
                    current_proc,
                    &raw mut dup,
                    0,
                    0,
                    DUPLICATE_SAME_ACCESS,
                );
                if ok == 0 {
                    let code = GetLastError();
                    if let Some(proc_handle) = opened_source {
                        let _ = CloseHandle(proc_handle);
                    }
                    return Err(format!("DuplicateHandle(0x{id:x}): Win32 error {code}"));
                }
                table.handles.push(dup);
            }
            if let Some(proc_handle) = opened_source {
                let _ = CloseHandle(proc_handle);
            }
        }
        Ok(table)
    }

    pub(crate) fn handle_for(&self, slot: usize) -> Result<[u8; size_of::<usize>()], String> {
        let handle = self
            .handles
            .get(slot)
            .ok_or_else(|| format!("no handle for slot {slot}"))?;
        Ok((*handle as usize).to_ne_bytes())
    }

    pub(crate) fn clear(&mut self) {
        for handle in self.handles.drain(..) {
            if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
                // SAFETY: each handle in `self.handles` came from `DuplicateHandle` into this
                // process and is closed once.
                unsafe {
                    let _ = CloseHandle(handle);
                }
            }
        }
    }
}

impl Drop for SurfaceTableInner {
    fn drop(&mut self) {
        self.clear();
    }
}
