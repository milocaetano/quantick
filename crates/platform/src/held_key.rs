//! Whether a letter key is physically down, whatever window it was pressed in.

/// Whether the key of the ASCII `letter`, of a space or of Enter (`\r`) is down
/// now, on Windows; `false` for anything else and on every other target, which has no such read here.
// Win32 GetAsyncKeyState FFI to read one key.
#[allow(unsafe_code)]
#[must_use]
pub fn letter_held(letter: char) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        // A virtual key code here is the uppercase ASCII code.
        let code = i32::from(u8::try_from(letter.to_ascii_uppercase()).unwrap_or_default());
        // SAFETY: the call takes a plain number and touches no memory of ours.
        // The sign bit says the key is down.
        (letter.is_ascii_alphabetic() || matches!(letter, ' ' | '\r'))
            && unsafe { GetAsyncKeyState(code) } < 0
    }
    #[cfg(not(windows))]
    {
        let _ = letter;
        false
    }
}
