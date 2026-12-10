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

/// Takes the calling thread off the time-constraint policy [`mark_realtime`] set, back to the standard
/// (timeshare) policy at the default priority. It cannot rejoin a QoS class: once a Mach policy has taken a
/// thread out of the classes, `pthread_set_qos_class_self_np` refuses it (EPERM), so [`mark_playback`] no
/// longer applies. Elsewhere it does nothing ([`mark_realtime`] only raised the playback priority there).
/// Returns whether the standard policy took effect (elsewhere, `true`).
pub fn clear_realtime() -> bool {
    #[cfg(target_os = "macos")]
    {
        let mut policy = libc::thread_standard_policy { no_data: 0 };
        // SAFETY: as in `mark_realtime`; the standard policy carries no data (count 0).
        unsafe {
            libc::thread_policy_set(
                libc::pthread_mach_thread_np(libc::pthread_self()),
                libc::THREAD_STANDARD_POLICY as libc::thread_policy_flavor_t,
                (&raw mut policy).cast(),
                libc::THREAD_STANDARD_POLICY_COUNT as libc::mach_msg_type_number_t,
            ) == libc::KERN_SUCCESS
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

/// The calling thread's CPU time so far, for telling a slow core or clock (CPU time grows with the wall
/// time) from preemption or blocking (wall time grows alone). `None` where there is no fine per-thread
/// clock: Windows' `GetThreadTimes` advances in scheduler ticks of about 15.6 ms.
pub fn thread_cpu_time() -> Option<std::time::Duration> {
    #[cfg(unix)]
    {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: fills one local `timespec`.
        let status = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
        (status == 0).then(|| std::time::Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32))
    }
    #[cfg(not(unix))]
    {
        None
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

/// An audio work interval (`AudioWorkIntervalCreate`, `<AudioToolbox/AudioWorkInterval.h>`) that the
/// calling thread has joined. The header's case 3: a real-time thread working at its own cadence, not the
/// device's IO cycle, makes its own interval and marks each cycle with [`Self::start`] and
/// [`Self::finish`], so the scheduler sees each cycle's work against its deadline and picks cores and
/// clocks to meet it. (Joining the device's IO workgroup instead, the header's case 1, is for threads the
/// IO thread triggers; an asynchronous mixer there ran 99 % of its blocks on efficiency cores.) Dropping
/// it leaves the interval on the thread that joined.
#[cfg(target_os = "macos")]
pub struct AudioWorkInterval {
    group: *mut std::ffi::c_void,
    token: Box<WorkgroupJoinToken>,
    timebase: MachTimebase,
}

/// `struct os_workgroup_join_token_opaque_s` (`<os/workgroup_base.h>`, LP64).
#[cfg(target_os = "macos")]
#[repr(C)]
struct WorkgroupJoinToken {
    sig: u32,
    opaque: [u8; 36],
}

#[cfg(target_os = "macos")]
#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioWorkIntervalCreate(
        name: *const libc::c_char,
        clock: u32,
        attr: *mut std::ffi::c_void,
    ) -> *mut std::ffi::c_void;
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn os_workgroup_join(
        group: *mut std::ffi::c_void,
        token: *mut WorkgroupJoinToken,
    ) -> libc::c_int;
    fn os_workgroup_leave(group: *mut std::ffi::c_void, token: *mut WorkgroupJoinToken);
    fn os_workgroup_interval_start(
        group: *mut std::ffi::c_void,
        start: u64,
        deadline: u64,
        data: *mut std::ffi::c_void,
    ) -> libc::c_int;
    fn os_workgroup_interval_finish(
        group: *mut std::ffi::c_void,
        data: *mut std::ffi::c_void,
    ) -> libc::c_int;
    fn os_release(object: *mut std::ffi::c_void);
    fn mach_absolute_time() -> u64;
}

#[cfg(target_os = "macos")]
impl AudioWorkInterval {
    /// `<os/clock.h>`: `OS_CLOCK_MACH_ABSOLUTE_TIME`.
    const CLOCK_MACH_ABSOLUTE_TIME: u32 = 32;

    /// Makes a work interval and joins the calling thread to it. The error names the step that failed.
    pub fn join_new(name: &std::ffi::CStr) -> Result<Self, String> {
        let timebase = mach_timebase().ok_or("no Mach timebase")?;
        // SAFETY: a NUL-terminated name, a clock id from <os/clock.h> and the NULL attributes the header
        // asks for; the result is retained for us.
        let group = unsafe {
            AudioWorkIntervalCreate(
                name.as_ptr(),
                Self::CLOCK_MACH_ABSOLUTE_TIME,
                std::ptr::null_mut(),
            )
        };
        if group.is_null() {
            return Err("AudioWorkIntervalCreate returned no interval".into());
        }
        let mut token = Box::new(WorkgroupJoinToken {
            sig: 0,
            opaque: [0; 36],
        });
        // SAFETY: `group` is the live interval we hold; the token is ours to fill.
        let joined = unsafe { os_workgroup_join(group, &raw mut *token) };
        if joined != 0 {
            // SAFETY: releases the reference `AudioWorkIntervalCreate` handed us.
            unsafe { os_release(group) };
            return Err(format!("os_workgroup_join failed (errno {joined})"));
        }
        Ok(Self {
            group,
            token,
            timebase,
        })
    }

    /// Marks the start of one cycle of work, now, due within `budget`. Returns the errno on failure.
    pub fn start(&mut self, budget: std::time::Duration) -> Result<(), libc::c_int> {
        let ticks =
            budget.as_nanos() * u128::from(self.timebase.denom) / u128::from(self.timebase.numer);
        // SAFETY: reads the Mach clock the interval was created on.
        let now = unsafe { mach_absolute_time() };
        let deadline = now.saturating_add(u64::try_from(ticks).unwrap_or(u64::MAX));
        // SAFETY: the calling thread joined this interval (the type is neither `Send` nor `Sync`).
        match unsafe {
            os_workgroup_interval_start(self.group, now, deadline, std::ptr::null_mut())
        } {
            0 => Ok(()),
            e => Err(e),
        }
    }

    /// Marks the end of the cycle [`Self::start`] began. Returns the errno on failure.
    pub fn finish(&mut self) -> Result<(), libc::c_int> {
        // SAFETY: as in `start`.
        match unsafe { os_workgroup_interval_finish(self.group, std::ptr::null_mut()) } {
            0 => Ok(()),
            e => Err(e),
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for AudioWorkInterval {
    fn drop(&mut self) {
        // SAFETY: the token is the one `os_workgroup_join` filled for this interval on this thread (the type
        // holds a raw pointer, so it never leaves the thread), then our reference goes.
        unsafe {
            os_workgroup_leave(self.group, &raw mut *self.token);
            os_release(self.group);
        }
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

    #[test]
    #[cfg(target_os = "macos")]
    fn a_playback_thread_raised_to_realtime_and_cleared_is_back_on_the_default_policy() {
        use std::time::Duration;
        let get_default = std::thread::spawn(|| {
            // The audio worker's order: set up at the playback class, then real time for a device.
            assert!(super::mark_playback());
            assert!(super::mark_realtime(
                Duration::from_micros(10_667),
                Duration::from_micros(5_333)
            ));
            assert!(super::clear_realtime());
            let mut policy = libc::thread_time_constraint_policy {
                period: 0,
                computation: 0,
                constraint: 0,
                preemptible: 0,
            };
            let mut count = libc::THREAD_TIME_CONSTRAINT_POLICY_COUNT;
            let mut get_default: libc::boolean_t = 0;
            // SAFETY: as in the read-back test above.
            let status = unsafe {
                libc::thread_policy_get(
                    libc::pthread_mach_thread_np(libc::pthread_self()),
                    libc::THREAD_TIME_CONSTRAINT_POLICY as libc::thread_policy_flavor_t,
                    (&raw mut policy).cast(),
                    &mut count,
                    &mut get_default,
                )
            };
            assert_eq!(status, libc::KERN_SUCCESS);
            get_default
        })
        .join()
        .unwrap();
        assert_eq!(get_default, 1, "the time constraint is gone");
    }
    #[test]
    #[cfg(target_os = "macos")]
    fn a_thread_in_its_own_work_interval_marks_cycles_and_cannot_start_one_twice() {
        use std::time::Duration;
        std::thread::spawn(|| {
            let mut interval = super::AudioWorkInterval::join_new(c"test interval").expect("join");
            for _ in 0..3 {
                interval.start(Duration::from_millis(3)).expect("start");
                // A cycle still open: the interval took the first start.
                assert!(interval.start(Duration::from_millis(3)).is_err());
                interval.finish().expect("finish");
            }
            assert!(interval.finish().is_err(), "no cycle is open");
        })
        .join()
        .unwrap();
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
