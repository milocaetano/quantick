//! The CPU time another thread has run: a time limit a busy machine's
//! preemption does not spend. Linux reads the thread's CPU clock and x86-64
//! Windows its cycle count; other targets read none. Windows' kernel and user
//! times would not do: it charges them a whole scheduler tick, 15.6 ms, at a
//! time.

use std::thread::JoinHandle;
use std::time::Duration;

/// The CPU time `thread` has run since it started, or `None` where the OS
/// reads none. Once the thread has ended, Linux may read the caller's own
/// clock instead.
#[must_use]
pub fn thread_cpu_time<T>(thread: &JoinHandle<T>) -> Option<Duration> {
    read(thread)
}

// POSIX pthread_getcpuclockid and clock_gettime FFI.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn read<T>(thread: &JoinHandle<T>) -> Option<Duration> {
    use std::os::unix::thread::JoinHandleExt;
    let mut clock: libc::clockid_t = 0;
    // SAFETY: an unjoined handle names a pthread that is still allocated; the
    // call writes one initialized local `clockid_t`.
    if unsafe { libc::pthread_getcpuclockid(thread.as_pthread_t(), &raw mut clock) } != 0 {
        return None;
    }
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the call writes one initialized local `timespec`.
    if unsafe { libc::clock_gettime(clock, &raw mut now) } != 0 {
        return None;
    }
    Some(Duration::new(
        u64::try_from(now.tv_sec).ok()?,
        u32::try_from(now.tv_nsec).ok()?,
    ))
}

// Win32 QueryThreadCycleTime FFI.
#[cfg(all(windows, target_arch = "x86_64"))]
#[allow(unsafe_code)]
fn read<T>(thread: &JoinHandle<T>) -> Option<Duration> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;
    let mut cycles = 0;
    // SAFETY: the handle stays open while `thread` is borrowed; the call
    // writes one initialized local `u64`.
    if unsafe { QueryThreadCycleTime(thread.as_raw_handle(), &raw mut cycles) } == 0 {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    Some(Duration::from_secs_f64(
        cycles as f64 / cycles_per_second()?,
    ))
}

/// The time-stamp counter's rate, timed once against the monotonic clock:
/// Windows counts a thread's cycles in that counter's ticks. The first read
/// sleeps 10 ms for it.
#[cfg(all(windows, target_arch = "x86_64"))]
fn cycles_per_second() -> Option<f64> {
    use std::sync::OnceLock;
    use std::time::Instant;
    // Only a rate is kept: a failed timing is tried again on the next read.
    static RATE: OnceLock<f64> = OnceLock::new();
    if let Some(rate) = RATE.get() {
        return Some(*rate);
    }
    let rate = (|| {
        // A reading taken between two close clock readings, so a preemption
        // never skews the pair.
        let mark = || {
            (0..16).find_map(|_| {
                let before = Instant::now();
                let count = counter();
                (before.elapsed() < Duration::from_micros(50)).then_some((before, count))
            })
        };
        let (start, first) = mark()?;
        std::thread::sleep(Duration::from_millis(10));
        let (end, last) = mark()?;
        #[allow(clippy::cast_precision_loss)]
        let rate = last.checked_sub(first)? as f64 / (end - start).as_secs_f64();
        (rate > 0.0).then_some(rate)
    })()?;
    Some(*RATE.get_or_init(|| rate))
}

// The x86-64 RDTSC instruction.
#[cfg(all(windows, target_arch = "x86_64"))]
#[allow(unsafe_code)]
fn counter() -> u64 {
    // SAFETY: every x86-64 processor has RDTSC, and it reads one register.
    unsafe { core::arch::x86_64::_rdtsc() }
}

#[cfg(not(any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
fn read<T>(_: &JoinHandle<T>) -> Option<Duration> {
    None
}

#[cfg(all(test, any(target_os = "linux", all(windows, target_arch = "x86_64"))))]
#[path = "thread_time_tests.rs"]
mod tests;
