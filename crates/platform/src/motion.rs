//! The OS motion preference: whether the user turned client-area animations off.

/// Whether Windows' "Show animations in Windows" is off; `false` when the read
/// fails and on every other target.
// Win32 SystemParametersInfoW FFI to read the client-area animation preference.
#[allow(unsafe_code)]
#[must_use]
pub fn system_reduced_motion() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
        };
        let mut enabled = 1_i32;
        // SAFETY: the out pointer is a live BOOL for the length of the call,
        // which is what this action documents, and nothing is written to the
        // profile.
        let read = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                std::ptr::from_mut(&mut enabled).cast(),
                0,
            )
        };
        read != 0 && enabled == 0
    }
    #[cfg(not(windows))]
    false
}
