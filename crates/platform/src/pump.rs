//! Keep immediate viewports scheduled after their root HWND is hidden.
//!
//! eframe 0.29 redirects an immediate child's redraw to its root. Winit's
//! Windows redraw invalidates that HWND, but Windows does not generate paint
//! messages for hidden windows. A UI-thread timer posts the missing paint;
//! the ordinary eframe update still owns all processing and child painting.
//! No extra worker, app callback, visibility change or window subclassing.

/// One UI-thread timer that schedules the root's paint while it is hidden.
#[derive(Default)]
pub struct HiddenRootPump {
    #[cfg(windows)]
    hwnd: isize,
    #[cfg(windows)]
    timer: usize,
}

impl HiddenRootPump {
    /// Bind the pump, and the root's DPI adapter, to eframe's root surface.
    pub fn attach(&mut self, _handle: &impl raw_window_handle::HasWindowHandle) {
        #[cfg(windows)]
        {
            self.set_active(false);
            self.hwnd = _handle
                .window_handle()
                .ok()
                .map_or(0, |handle| match handle.as_raw() {
                    raw_window_handle::RawWindowHandle::Win32(handle) => handle.hwnd.get(),
                    _ => 0,
                });
            crate::dpi::attach_root(self.hwnd);
        }
    }

    // Win32 SetTimer/KillTimer FFI to schedule or stop the hidden root repaint timer.
    #[allow(unsafe_code)]
    /// Keep posting the hidden root's paint while `active`; stop otherwise.
    pub fn set_active(&mut self, _active: bool) {
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
            // The timer belongs to the root HWND and runs on its event thread.
            // This private ID is used only by this root's repaint pump.
            const TIMER_ID: usize = 0x514E_544B;
            // Leave dispatch headroom before a 60 Hz child swap; SetTimer's
            // interval is approximate and has a documented 10 ms minimum.
            const FRAME_INTERVAL_MS: u32 = 10;
            // SAFETY: the handle comes from eframe's root surface. Only this
            // owner creates/removes this timer; Drop also removes it before the
            // app releases its surface. The callback retains no app reference.
            unsafe {
                if !_active && self.timer != 0 {
                    KillTimer(self.hwnd as _, self.timer);
                    self.timer = 0;
                } else if _active && self.timer == 0 && self.hwnd != 0 {
                    self.timer = SetTimer(
                        self.hwnd as _,
                        TIMER_ID,
                        FRAME_INTERVAL_MS,
                        Some(wake_hidden_root),
                    );
                    if self.timer == 0 {
                        tracing::error!("could not schedule hidden root viewport repaint");
                    }
                }
            }
        }
    }
}

impl Drop for HiddenRootPump {
    fn drop(&mut self) {
        self.set_active(false);
    }
}

// Win32 timer callback posting WM_PAINT to the hidden root HWND.
#[allow(unsafe_code)]
#[cfg(windows)]
unsafe extern "system" fn wake_hidden_root(
    hwnd: windows_sys::Win32::Foundation::HWND,
    _message: u32,
    _timer: usize,
    _time: u32,
) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindowVisible, PostMessageW, WM_PAINT};
    // SAFETY: Windows supplies this owner HWND on its UI thread. Posting queues
    // normal winit dispatch; it never re-enters the app from the timer callback.
    // A stale queued timer after teardown cannot target a visible replacement.
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            PostMessageW(hwnd, WM_PAINT, 0, 0);
        }
    }
}

// Win32 CreateWindowExW/PeekMessageW/DestroyWindow FFI test for the root pump.
#[allow(unsafe_code)]
#[cfg(test)]
#[cfg(windows)]
#[path = "pump_tests.rs"]
mod pump_tests;
