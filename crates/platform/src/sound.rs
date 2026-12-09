//! The sound device: the operating system's own attention sounds, and
//! recorded clips played through the default output device.
//!
//! Domain-free on purpose: a [`Clip`] is bytes, a name for the log and an
//! optional cut; a [`BeepStyle`] is one of the scheme sounds Windows keeps.
//! Which alarm maps to which is the caller's (`app`'s `audio` module).
//! Windows only, like every other binding here: other targets answer each
//! call with an honest refusal, so a build without an audio backend (Linux
//! CI carries no ALSA) still compiles and says why nothing was heard.

use std::time::Duration;

mod player;

pub use player::ClipPlayer;
#[cfg(all(windows, any(test, feature = "test-support")))]
pub use player::decodes;

/// One recording to play: AAC in an MP4 container, embedded in the binary.
#[derive(Debug, Clone, Copy)]
pub struct Clip {
    /// The name the logs give the clip when it fails or cannot be played.
    pub name: &'static str,
    pub bytes: &'static [u8],
    /// Where to cut it; `None` plays it to its end. A cap past the end
    /// changes nothing.
    pub cap: Option<Duration>,
}

/// The `MB_*` styles `MessageBeep` reads as sound-scheme entries, so each
/// respects the sounds the user chose and the silence they chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeepStyle {
    /// `MB_ICONASTERISK`, the scheme's information sound.
    Asterisk,
    /// `MB_ICONQUESTION`.
    Question,
    /// `MB_ICONEXCLAMATION`.
    Exclamation,
    /// `MB_ICONHAND`, the scheme's critical-stop sound.
    Hand,
    /// `MB_OK`, the scheme's default beep.
    Simple,
}

// Win32 MessageBeep FFI for system scheme alert sounds.
#[allow(unsafe_code)]
/// Ask the operating system for one of its scheme sounds.
#[cfg(windows)]
pub fn beep(style: BeepStyle) -> Result<(), &'static str> {
    use windows_sys::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE;

    const MB_OK: MESSAGEBOX_STYLE = 0x0000_0000;
    const MB_ICONHAND: MESSAGEBOX_STYLE = 0x0000_0010;
    const MB_ICONQUESTION: MESSAGEBOX_STYLE = 0x0000_0020;
    const MB_ICONEXCLAMATION: MESSAGEBOX_STYLE = 0x0000_0030;
    const MB_ICONASTERISK: MESSAGEBOX_STYLE = 0x0000_0040;

    let style = match style {
        BeepStyle::Asterisk => MB_ICONASTERISK,
        BeepStyle::Question => MB_ICONQUESTION,
        BeepStyle::Exclamation => MB_ICONEXCLAMATION,
        BeepStyle::Hand => MB_ICONHAND,
        BeepStyle::Simple => MB_OK,
    };
    // SAFETY: `MessageBeep` takes one integer, touches no memory this
    // process owns, and is callable from any thread.
    let played = unsafe { windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(style) };
    if played == 0 {
        return Err("the operating system refused to play its alert sound");
    }
    Ok(())
}

/// Every other target has no scheme sound, and says so.
#[cfg(not(windows))]
pub fn beep(style: BeepStyle) -> Result<(), &'static str> {
    let _ = style;
    Err("this build has no platform alert sound, so an audible alert cannot be produced")
}
