//! Keep immediate viewports scheduled after their root HWND is hidden.
//!
//! eframe 0.29 redirects an immediate child's redraw to its root. Winit's
//! Windows redraw invalidates that HWND, but Windows does not generate paint
//! messages for hidden windows. A UI-thread timer posts the missing paint;
//! the ordinary eframe update still owns all processing and child painting.
//! No extra worker, app callback, visibility change or window subclassing.
//!
//! A second timer guards the app's own schedule. winit posts each repaint
//! request to the UI thread and ignores a refusal, so a full message queue
//! loses one, and eframe then takes every later request for an outdated one:
//! the app stops, shown or minimised. Windows makes `WM_TIMER` outside that
//! queue, so the beat still comes and posts the paint nothing else will.

#[cfg(windows)]
thread_local! {
    /// A tick ran since the last beat; the first beat finds the window new.
    static TICKED: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// The first stall is logged, once a run.
    static REPORTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The private ID of the beat, beside the pump's own on the root HWND.
#[cfg(windows)]
const BEAT_ID: usize = 0x514E_4254;
/// Twice a minimised window's own tick, so a healthy app is never forced; a
/// stopped one ticks on every other beat.
#[cfg(windows)]
const BEAT_MS: u32 = 250;

/// The UI-thread timers that schedule the root's paint while it is hidden,
/// and whenever the app's own schedule stopped.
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
            self.set_beat(false);
            self.hwnd = _handle
                .window_handle()
                .ok()
                .map_or(0, |handle| match handle.as_raw() {
                    raw_window_handle::RawWindowHandle::Win32(handle) => handle.hwnd.get(),
                    _ => 0,
                });
            self.set_beat(true);
            crate::dpi::attach_root(self.hwnd);
        }
    }

    /// The app ticked: the next beat has nothing to force.
    pub fn ticked(&self) {
        #[cfg(windows)]
        TICKED.set(true);
    }

    // Win32 SetTimer/KillTimer FFI to start or stop the beat.
    #[allow(unsafe_code)]
    #[cfg(windows)]
    fn set_beat(&self, active: bool) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
        if self.hwnd == 0 {
            return;
        }
        // SAFETY: as in `set_active`: this owner's HWND and private ID, on its
        // UI thread, and a callback that keeps no app reference.
        unsafe {
            if !active {
                KillTimer(self.hwnd as _, BEAT_ID);
            } else if SetTimer(self.hwnd as _, BEAT_ID, BEAT_MS, Some(beat)) == 0 {
                tracing::error!("could not schedule the lost wake-up guard");
            }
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
        #[cfg(windows)]
        self.set_beat(false);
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

// Win32 timer callback posting WM_PAINT when no tick ran since the last beat.
#[allow(unsafe_code)]
#[cfg(windows)]
unsafe extern "system" fn beat(
    hwnd: windows_sys::Win32::Foundation::HWND,
    _message: u32,
    _timer: usize,
    _time: u32,
) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, SetTimer, WM_PAINT};
    // A blocked thread leaves the next beat almost due; a full period from
    // here gives a healthy app the time to tick first.
    // SAFETY: this timer's own HWND, ID and callback, on its thread.
    unsafe { SetTimer(hwnd, BEAT_ID, BEAT_MS, Some(beat)) };
    if TICKED.replace(false) {
        return;
    }
    if !REPORTED.replace(true) {
        tracing::warn!(target: "quantick::app", schema_version = 1_u8, event_code = "UI_TICK_STALLED", beat_ms = BEAT_MS, action = "force_tick", "no tick ran between two beats");
    }
    // SAFETY: as in `wake_hidden_root`. A refused post is made again by the
    // next beat, which finds no tick either.
    unsafe {
        PostMessageW(hwnd, WM_PAINT, 0, 0);
    }
}

// Win32 CreateWindowExW/PeekMessageW/DestroyWindow FFI test for the root pump.
#[allow(unsafe_code)]
#[cfg(test)]
#[cfg(windows)]
#[path = "pump_tests.rs"]
mod pump_tests;
