use super::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, MSG, PM_REMOVE, PeekMessageW, WM_PAINT,
};

#[test]
fn hidden_root_pump_posts_paint_without_showing_window_and_releases_timer() {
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
