//! Scheduling for threads that move audio on a 5 ms deadline.
//!
//! `std::thread::sleep` already waits on a high-resolution waitable timer on
//! Windows 10 1803 and later, so absolute-deadline pacing is not rounded to
//! the 15.6 ms system tick. This module adds what std does not provide.

/// Held for as long as the current thread renders or transports audio.
/// Restores the thread's previous floating-point and scheduling state on drop.
pub(crate) struct Realtime {
    // Filter and plugin tails decaying through the subnormal range can cost
    // 10-100x per operation on x86. Flushing them is inaudible.
    _denormals: vst3_host::DenormalGuard,
    _priority: Option<platform::Priority>,
}

impl Realtime {
    /// Flush denormals and ask the OS to schedule this thread promptly.
    /// Elevation is best effort. A refusal leaves normal scheduling in place.
    pub(crate) fn enter() -> Self {
        Self {
            _denormals: vst3_host::DenormalGuard::new(),
            _priority: platform::Priority::raise(),
        }
    }
}

/// Raise a thread that belongs to an audio library, from inside its callback.
/// These libraries leave their threads at normal priority, where a busy CPU
/// can delay a device past its deadline. Only the first call on a thread does
/// any work. CoreAudio already calls back on real-time threads of its own.
pub(crate) fn raise_callback_thread() {
    #[cfg(not(target_os = "macos"))]
    {
        thread_local!(static RAISED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
        if !RAISED.replace(true) {
            // Nothing to restore. The thread ends with its stream.
            std::mem::forget(Realtime::enter());
        }
    }
}

#[cfg(windows)]
mod platform {
    use windows::{
        core::w,
        Win32::{
            Foundation::HANDLE,
            System::Threading::{AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW},
        },
    };

    /// Membership of the MMCSS "Pro Audio" class.
    pub(super) struct Priority(HANDLE);
    impl Priority {
        pub(super) fn raise() -> Option<Self> {
            let mut index = 0;
            // SAFETY: the task name is a static, NUL-terminated string and
            // the index pointer refers to a live local.
            unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut index) }
                .ok()
                .map(Self)
        }
    }
    impl Drop for Priority {
        fn drop(&mut self) {
            // SAFETY: the handle came from AvSetMmThreadCharacteristicsW on
            // this thread, because a HANDLE is neither Send nor Sync.
            let _ = unsafe { AvRevertMmThreadCharacteristics(self.0) };
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::marker::PhantomData;

    /// Round-robin real-time scheduling at a low priority, so the audio
    /// server's own threads still run first. Desktop systems grant it to
    /// members of their audio or pipewire group.
    pub(super) struct Priority {
        policy: libc::c_int,
        param: libc::sched_param,
        _thread: PhantomData<*const ()>,
    }
    impl Priority {
        pub(super) fn raise() -> Option<Self> {
            // SAFETY: sched_param is plain data, and every pointer refers to
            // a live local for the current thread.
            unsafe {
                let thread = libc::pthread_self();
                let mut policy = 0;
                let mut param: libc::sched_param = std::mem::zeroed();
                if libc::pthread_getschedparam(thread, &mut policy, &mut param) != 0 {
                    return None;
                }
                let mut wanted = param;
                wanted.sched_priority = 5;
                // Threads started by a plugin return to normal scheduling.
                let class = libc::SCHED_RR | libc::SCHED_RESET_ON_FORK;
                (libc::pthread_setschedparam(thread, class, &wanted) == 0).then_some(Self {
                    policy,
                    param,
                    _thread: PhantomData,
                })
            }
        }
    }
    impl Drop for Priority {
        fn drop(&mut self) {
            // Unprivileged threads may lower their class but can't clear
            // SCHED_RESET_ON_FORK, so keep that flag.
            let class = self.policy | libc::SCHED_RESET_ON_FORK;
            // SAFETY: the values were read from this same thread, because the
            // marker keeps Priority from moving to another one.
            unsafe { libc::pthread_setschedparam(libc::pthread_self(), class, &self.param) };
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::marker::PhantomData;

    /// The highest quality-of-service class, which keeps the thread on
    /// performance cores and out of timer coalescing.
    pub(super) struct Priority {
        class: libc::qos_class_t,
        relative: libc::c_int,
        _thread: PhantomData<*const ()>,
    }
    impl Priority {
        pub(super) fn raise() -> Option<Self> {
            let mut class = libc::qos_class_t::QOS_CLASS_UNSPECIFIED;
            let mut relative = 0;
            // SAFETY: both pointers refer to live locals, and the calls only
            // affect the current thread.
            unsafe {
                if libc::pthread_get_qos_class_np(libc::pthread_self(), &mut class, &mut relative)
                    != 0
                {
                    return None;
                }
                let wanted = libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE;
                (libc::pthread_set_qos_class_self_np(wanted, 0) == 0).then_some(Self {
                    class,
                    relative,
                    _thread: PhantomData,
                })
            }
        }
    }
    impl Drop for Priority {
        fn drop(&mut self) {
            // SAFETY: the values were read from this same thread, because the
            // marker keeps Priority from moving to another one.
            unsafe { libc::pthread_set_qos_class_self_np(self.class, self.relative) };
        }
    }
}

#[cfg(test)]
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod tests {
    use super::*;
    #[test]
    fn entering_and_leaving_restores_denormal_arithmetic() {
        let tiny = || std::hint::black_box(f32::MIN_POSITIVE) * std::hint::black_box(0.01f32);
        {
            let _rt = Realtime::enter();
            assert_eq!(tiny(), 0.);
        }
        assert!(tiny() > 0.);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_callback_thread_stays_raised_between_calls() {
        std::thread::spawn(|| {
            for _ in 0..2 {
                raise_callback_thread();
                let tiny = std::hint::black_box(f32::MIN_POSITIVE) * std::hint::black_box(0.01f32);
                assert_eq!(tiny, 0.);
            }
        })
        .join()
        .unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn leaving_restores_normal_scheduling() {
        // SAFETY: zero names the calling thread.
        let policy = || unsafe { libc::sched_getscheduler(0) } & !libc::SCHED_RESET_ON_FORK;
        let before = policy();
        {
            let rt = Realtime::enter();
            assert_eq!(policy() == libc::SCHED_RR, rt._priority.is_some());
        }
        assert_eq!(policy(), before);
    }
}
