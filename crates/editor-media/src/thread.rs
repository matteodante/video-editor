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

/// Puts the calling thread under the Mach time-constraint (real-time) policy: it needs up to `computation`
/// of every `period`, finished within that period (`<mach/thread_policy.h>`: the kernel raises a
/// computation below half the constraint to half, and may preempt the thread once it runs past it).
/// The scheduler then runs it ahead of ordinary threads, so a busy machine delays it less; on a quiet
/// machine it made no consistent difference in measurements. If the kernel refuses, or elsewhere, it
/// raises the thread as [`mark_playback`] does. Returns whether the time-constraint policy (or,
/// elsewhere, the playback priority) took effect.
pub fn mark_realtime(period: std::time::Duration, computation: std::time::Duration) -> bool {
    #[cfg(target_os = "macos")]
    {
        let Some(timebase) = mach_timebase() else {
            mark_playback();
            return false;
        };
        // The policy counts in Mach absolute time units, not nanoseconds.
        let ticks = |d: std::time::Duration| {
            let t = d.as_nanos() * u128::from(timebase.denom) / u128::from(timebase.numer);
            u32::try_from(t).unwrap_or(u32::MAX)
        };
        let mut policy = libc::thread_time_constraint_policy {
            period: ticks(period),
            computation: ticks(computation.min(period)),
            constraint: ticks(period),
            preemptible: 1,
        };
        // SAFETY: `pthread_mach_thread_np` names the calling thread without taking a port reference;
        // the policy pointer and count describe the local struct above.
        let set = unsafe {
            libc::thread_policy_set(
                libc::pthread_mach_thread_np(libc::pthread_self()),
                libc::THREAD_TIME_CONSTRAINT_POLICY as libc::thread_policy_flavor_t,
                (&raw mut policy).cast(),
                libc::THREAD_TIME_CONSTRAINT_POLICY_COUNT,
            ) == libc::KERN_SUCCESS
        };
        if !set {
            mark_playback();
        }
        set
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (period, computation);
        mark_playback()
    }
}

/// `mach_timebase_info` from `<mach/mach_time.h>` (libc's binding is deprecated in favour of another crate).
#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy)]
struct MachTimebase {
    numer: u32,
    denom: u32,
}

#[cfg(target_os = "macos")]
fn mach_timebase() -> Option<MachTimebase> {
    unsafe extern "C" {
        fn mach_timebase_info(info: *mut MachTimebase) -> libc::c_int;
    }
    let mut timebase = MachTimebase { numer: 0, denom: 0 };
    // SAFETY: fills one local struct of the layout the function documents.
    let status = unsafe { mach_timebase_info(&mut timebase) };
    (status == libc::KERN_SUCCESS && timebase.numer != 0 && timebase.denom != 0).then_some(timebase)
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
        assert_eq!(
            class as u32,
            libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE as u32
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_realtime_thread_reads_back_its_time_constraint_in_mach_units() {
        use std::time::Duration;
        let read = std::thread::spawn(|| {
            assert!(super::mark_realtime(
                Duration::from_micros(10_667),
                Duration::from_micros(5_333)
            ));
            let mut policy = libc::thread_time_constraint_policy {
                period: 0,
                computation: 0,
                constraint: 0,
                preemptible: 0,
            };
            let mut count = libc::THREAD_TIME_CONSTRAINT_POLICY_COUNT;
            let mut get_default: libc::boolean_t = 0;
            // SAFETY: reads the calling thread's policy into the local struct sized by `count`.
            let status = unsafe {
                libc::thread_policy_get(
                    libc::pthread_mach_thread_np(libc::pthread_self()),
                    libc::THREAD_TIME_CONSTRAINT_POLICY as libc::thread_policy_flavor_t,
                    (&raw mut policy).cast(),
                    &mut count,
                    &mut get_default,
                )
            };
            (status, get_default, policy, super::mach_timebase().unwrap())
        })
        .join()
        .unwrap();
        let (status, get_default, policy, timebase) = read;
        assert_eq!(status, libc::KERN_SUCCESS);
        assert_eq!(
            get_default, 0,
            "the thread holds its own policy, not the default"
        );
        let ns =
            |ticks: u32| u64::from(ticks) * u64::from(timebase.numer) / u64::from(timebase.denom);
        assert!(
            (ns(policy.period) as i64 - 10_667_000).abs() < 1_000,
            "{}",
            ns(policy.period)
        );
        assert!((ns(policy.computation) as i64 - 5_333_000).abs() < 1_000);
        assert_eq!(policy.constraint, policy.period);
    }
}
