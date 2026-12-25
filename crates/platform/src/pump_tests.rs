use super::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, PostMessageW,
    WM_NULL, WM_PAINT,
};

// Win32 CreateWindowExW FFI for a window no one sees.
fn hidden_window() -> windows_sys::Win32::Foundation::HWND {
    // A private hidden STATIC window needs no app, GL context or UI input.
    let class: Vec<_> = "STATIC\0".encode_utf16().collect();
    // SAFETY: the built-in class copies the class name; no pointer is kept.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            1,
            1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    hwnd
}

#[test]
fn hidden_root_pump_posts_paint_without_showing_window_and_releases_timer() {
    let hwnd = hidden_window();
    let mut pump = HiddenRootPump {
        hwnd: hwnd as isize,
        timer: 0,
    };
    pump.set_active(true);
    assert_ne!(pump.timer, 0);
    let timer = pump.timer;
    pump.set_active(true);
    assert_eq!(
        pump.timer, timer,
        "one timer per root, regardless of frame count"
    );
    // Exercise the exact timer callback without a timing-sensitive sleep.
    let mut message = MSG::default();
    // SAFETY: this test owns the HWND and dispatches no foreign messages.
    unsafe {
        wake_hidden_root(hwnd, 0, pump.timer, 0);
        assert_ne!(
            PeekMessageW(&raw mut message, hwnd, WM_PAINT, WM_PAINT, PM_REMOVE),
            0
        );
        assert_eq!(
            windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd),
            0
        );
    }
    pump.set_active(false);
    assert_eq!(pump.timer, 0);
    pump.set_active(true);
    let timer = pump.timer;
    drop(pump);
    // SAFETY: the timer is stopped and the test still owns its window.
    assert_eq!(
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, timer) },
        0
    );
    assert_ne!(unsafe { DestroyWindow(hwnd) }, 0);
}

/// Run this thread's messages for `beats` beats, as winit's loop would, with
/// the app ticking on each round when `healthy`: the paints that came.
fn paints_within(pump: &HiddenRootPump, beats: u32, healthy: bool) -> usize {
    let wait = std::time::Duration::from_millis(u64::from(BEAT_MS * beats));
    let start = std::time::Instant::now();
    let (mut paints, mut message) = (0, MSG::default());
    while start.elapsed() < wait {
        if healthy {
            pump.ticked();
        }
        // SAFETY: the messages are this thread's own, for the test's window.
        unsafe {
            while PeekMessageW(&raw mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_PAINT {
                    paints += 1;
                    pump.ticked();
                } else {
                    DispatchMessageW(&raw const message);
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    paints
}

#[test]
fn a_wakeup_a_full_queue_refused_is_made_up_for_and_a_ticking_app_is_left_alone() {
    let hwnd = hidden_window();
    let pump = HiddenRootPump {
        hwnd: hwnd as isize,
        timer: 0,
    };
    pump.set_beat(true);
    assert_eq!(paints_within(&pump, 3, true), 0, "a tick on every beat");

    // The queue takes 10,000 messages by default, then refuses the wake-up.
    // SAFETY: WM_NULL to the test's own window, on this thread's queue.
    let posted = (0..1_000_000).take_while(|_| unsafe { PostMessageW(hwnd, WM_NULL, 0, 0) } != 0);
    assert!(posted.count() < 1_000_000, "the queue must refuse");
    let paints = paints_within(&pump, 8, false);
    assert!(paints >= 2, "it keeps ticking, not once: {paints}");

    drop(pump);
    let gone = HiddenRootPump::default();
    assert_eq!(paints_within(&gone, 3, false), 0, "the beat went with it");
    assert_ne!(unsafe { DestroyWindow(hwnd) }, 0);
}
