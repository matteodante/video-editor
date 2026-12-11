use std::time::Duration;

pub(super) fn mark_playback() -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
    }
    const THREAD_PRIORITY_ABOVE_NORMAL: i32 = 1;
    // SAFETY: `GetCurrentThread` returns the calling thread pseudo-handle; `SetThreadPriority` takes it directly.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) != 0 }
}

pub(super) fn mark_realtime(_period: Duration, _computation: Duration) -> bool {
    mark_playback()
}

pub(super) fn clear_realtime() -> bool {
    true
}

pub(super) fn thread_cpu_time() -> Option<Duration> {
    None
}
