//! The priority of the threads that feed playback.

/// Marks the calling thread as part of what the user is watching. macOS schedules a thread of the user-interactive QoS
/// class ahead of default and background work, so a compile or an export beside the editor does not starve the frames
/// being played (Gate B's viewport under load, `v2/gates/b2-viewport`). Answers whether the system took it. Elsewhere it
/// does nothing yet: Windows' half waits for its measurement.
pub fn mark_playback() -> bool {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: sets the calling thread's own QoS class; no pointer crosses.
        unsafe {
            libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0)
                == 0
        }
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
        }
        const THREAD_PRIORITY_ABOVE_NORMAL: i32 = 1;
        // SAFETY: `GetCurrentThread` returns the calling thread pseudo-handle; `SetThreadPriority` takes it directly.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) != 0 }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(windows)]
    fn a_playback_thread_raises_windows_priority() {
        let boosted = std::thread::spawn(super::mark_playback).join().unwrap();
        assert!(boosted);
    }
    #[test]
    #[cfg(target_os = "macos")]
    fn a_playback_thread_runs_in_the_user_interactive_class() {
        let class = std::thread::spawn(|| {
            assert!(super::mark_playback());
            let mut class = libc::qos_class_t::QOS_CLASS_UNSPECIFIED;
            let mut relative = 0;
            // SAFETY: reads the calling thread's own QoS class into two locals.
            unsafe {
                libc::pthread_get_qos_class_np(libc::pthread_self(), &mut class, &mut relative);
            }
            class
        })
        .join()
        .unwrap();
        // the enum has no equality: compared as the header's numbers
        assert_eq!(
            class as u32,
            libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE as u32
        );
    }
}
