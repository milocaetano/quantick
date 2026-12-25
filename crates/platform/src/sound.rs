//! The sound device: the operating system's own attention sounds, and
//! recorded clips played through the default output device.
//!
//! Domain-free on purpose: a [`Clip`] is bytes, a name for the log and an
//! optional cut; a [`BeepStyle`] is one of the scheme sounds Windows keeps.
//! Which alarm maps to which is the caller's (`ui-egui`'s `audio` module).
//! Windows only, like every other binding here: other targets answer each
//! call with an honest refusal, so a build without an audio backend (Linux
//! CI carries no ALSA) still compiles and says why nothing was heard.

use std::time::{Duration, Instant};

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

/// How long the [`Speaker`] leaves a refused output device alone before
/// asking for it again. Long enough that a machine with no output device
/// does not re-enumerate its audio stack on every signal bar, short enough
/// that a headset plugged in mid-session is found within a minute.
pub const DEVICE_RETRY_AFTER: Duration = Duration::from_secs(30);

/// The default output device, opened on demand and kept open.
///
/// Opened by [`Speaker::warm_up`] or by the first clip — never at start-up,
/// so a chart that never arms an alarm never touches an audio device. A
/// device that refused is asked again after [`DEVICE_RETRY_AFTER`]; one
/// that failed after opening is dropped and reopened on the next clip, so a
/// success is never claimed about a device that is no longer there.
#[derive(Default)]
pub struct Speaker {
    clips: Option<ClipPlayer>,
    /// When the device last refused to open, if it did.
    refused_at: Option<Instant>,
}

impl Speaker {
    /// The open device, opening or reopening it as needed.
    fn device(&mut self) -> Result<&mut ClipPlayer, &'static str> {
        if self.clips.as_ref().is_some_and(ClipPlayer::is_faulted) {
            self.clips = None;
        }
        if self.clips.is_none() {
            if let Some(refused_at) = self.refused_at
                && refused_at.elapsed() < DEVICE_RETRY_AFTER
            {
                return Err("no audio output device could be opened");
            }
            match ClipPlayer::open() {
                Ok(player) => {
                    self.refused_at = None;
                    return Ok(self.clips.insert(player));
                }
                Err(reason) => {
                    self.refused_at = Some(Instant::now());
                    return Err(reason);
                }
            }
        }
        self.clips
            .as_mut()
            .ok_or("no audio output device could be opened")
    }

    /// Play `clips` through the device, opening it if it is not open.
    pub fn play(&mut self, clips: &[Clip]) -> Result<(), &'static str> {
        self.device().and_then(|player| player.play(clips))
    }

    /// Cut whatever the device is still playing; a closed device stays closed.
    pub fn stop(&mut self) {
        if let Some(player) = self.clips.as_mut() {
            player.stop();
        }
    }

    /// Open the device ahead of the first clip. Silent by design: the clip
    /// that needs the device reports its refusal.
    pub fn warm_up(&mut self) {
        let _ = self.device();
    }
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
