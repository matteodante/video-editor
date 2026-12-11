#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(any(target_os = "macos", windows)))]
mod other;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(not(any(target_os = "macos", windows)))]
use other as platform;
#[cfg(windows)]
use windows as platform;

#[cfg(target_os = "macos")]
pub use macos::AudioWorkInterval;

pub fn mark_playback() -> bool {
    platform::mark_playback()
}

/// Puts the calling thread under the Mach time-constraint (real-time) policy: it needs up to `computation`
/// of every `period`, finished within that period (`<mach/thread_policy.h>`: the kernel raises a
/// computation below half the constraint to half, and may preempt the thread once it runs past it).
/// The scheduler then runs it ahead of ordinary threads, so a busy machine delays it less; on a quiet
/// machine it made no consistent difference in measurements. If the kernel refuses, or elsewhere, it
/// raises the thread as [`mark_playback`] does. Returns whether the time-constraint policy (or,
/// elsewhere, the playback priority) took effect.
pub fn mark_realtime(period: std::time::Duration, computation: std::time::Duration) -> bool {
    platform::mark_realtime(period, computation)
}

/// Takes the calling thread off the time-constraint policy [`mark_realtime`] set, back to the standard
/// (timeshare) policy at the default priority. It cannot rejoin a QoS class: once a Mach policy has taken a
/// thread out of the classes, `pthread_set_qos_class_self_np` refuses it (EPERM), so [`mark_playback`] no
/// longer applies. Elsewhere it does nothing ([`mark_realtime`] only raised the playback priority there).
/// Returns whether the standard policy took effect (elsewhere, `true`).
pub fn clear_realtime() -> bool {
    platform::clear_realtime()
}

/// The calling thread's CPU time so far, for telling a slow core or clock (CPU time grows with the wall
/// time) from preemption or blocking (wall time grows alone). `None` where there is no fine per-thread
/// clock: Windows' `GetThreadTimes` advances in scheduler ticks of about 15.6 ms.
pub fn thread_cpu_time() -> Option<std::time::Duration> {
    platform::thread_cpu_time()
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
    #[cfg(unix)]
    fn thread_cpu_time_counts_work_and_not_sleep() {
        use std::time::{Duration, Instant};
        let t0 = super::thread_cpu_time().unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let slept = super::thread_cpu_time().unwrap() - t0;
        // Work until this thread has been charged 20 ms, however often the scheduler takes it off a core.
        let busy_from = Instant::now();
        let mut x = 1.0_f64;
        let mut worked = Duration::ZERO;
        while worked < Duration::from_millis(20) {
            assert!(
                busy_from.elapsed() < Duration::from_secs(30),
                "{worked:?} of CPU after 30 s of work"
            );
            for _ in 0..10_000 {
                x = std::hint::black_box(x * 1.000_000_1);
            }
            worked = super::thread_cpu_time().unwrap() - t0 - slept;
        }
        let wall = busy_from.elapsed();
        assert!(
            slept < Duration::from_millis(5),
            "{slept:?} of CPU while asleep"
        );
        // One thread cannot be charged more CPU than the time that passed (1 ms for the clocks' granularity).
        assert!(
            worked <= wall + Duration::from_millis(1),
            "{worked:?} of CPU in {wall:?}"
        );
    }
}
