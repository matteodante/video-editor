use std::time::Duration;

pub(super) fn mark_playback() -> bool {
    false
}

pub(super) fn mark_realtime(_period: Duration, _computation: Duration) -> bool {
    mark_playback()
}

pub(super) fn clear_realtime() -> bool {
    true
}

pub(super) fn thread_cpu_time() -> Option<Duration> {
    #[cfg(unix)]
    {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: fills one local `timespec`.
        let status = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
        (status == 0).then(|| Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32))
    }
    #[cfg(not(unix))]
    {
        None
    }
}
