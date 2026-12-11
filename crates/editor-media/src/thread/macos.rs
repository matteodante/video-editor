use std::time::Duration;

pub(super) fn mark_playback() -> bool {
    // SAFETY: sets the calling thread's own QoS class; no pointer crosses.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0) == 0
    }
}

pub(super) fn mark_realtime(period: Duration, computation: Duration) -> bool {
    let Some(timebase) = mach_timebase() else {
        mark_playback();
        return false;
    };
    // The policy counts in Mach absolute time units, not nanoseconds.
    let ticks = |d: Duration| {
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

pub(super) fn clear_realtime() -> bool {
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

pub(super) fn thread_cpu_time() -> Option<Duration> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: fills one local `timespec`.
    let status = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    (status == 0).then(|| Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32))
}

/// `mach_timebase_info` from `<mach/mach_time.h>` (libc's binding is deprecated in favour of another crate).
#[repr(C)]
#[derive(Clone, Copy)]
struct MachTimebase {
    numer: u32,
    denom: u32,
}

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
pub struct AudioWorkInterval {
    group: *mut std::ffi::c_void,
    token: Box<WorkgroupJoinToken>,
    timebase: MachTimebase,
}

/// `struct os_workgroup_join_token_opaque_s` (`<os/workgroup_base.h>`, LP64).
#[repr(C)]
struct WorkgroupJoinToken {
    sig: u32,
    opaque: [u8; 36],
}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioWorkIntervalCreate(
        name: *const libc::c_char,
        clock: u32,
        attr: *mut std::ffi::c_void,
    ) -> *mut std::ffi::c_void;
}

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
    pub fn start(&mut self, budget: Duration) -> Result<(), libc::c_int> {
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
    use std::time::Duration;

    #[test]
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
    fn a_realtime_thread_reads_back_its_time_constraint_in_mach_units() {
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
    fn a_playback_thread_raised_to_realtime_and_cleared_is_back_on_the_default_policy() {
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
    fn a_thread_in_its_own_work_interval_marks_cycles_and_cannot_start_one_twice() {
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
}
