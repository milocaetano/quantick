//! The OS-window exception: the native window calls the shell layer needs and egui
//! does not supply, behind safe functions. A native file or folder dialog is
//! such a window; [`dialog`] shows each on its own thread, and [`message`] an
//! error box when no window can carry the words. The sound device
//! is the other native surface the shell layer needs: [`sound`] beeps and plays clips.
//! [`ClientProbe`] reads the root window's client area and [`folders`] names
//! the user's well-known folders. [`console`] prints into the shell that started
//! a windowed build. [`letter_held`] reads one key.
//! [`thread_cpu_time`] reads how long another
//! thread has run. [`credentials`] keeps a secret in the user's credential
//! store.
//!
//! `CLAUDE.md` keeps native APIs out of every crate below the shell layer; this crate is
//! the one place they are bound for it, the way `feed` is the one place that
//! owns a clock. It knows windows by number and title only: no egui, no
//! workspace or domain type. Windows code sits under `cfg(windows)`; on every
//! other target each window call is a no-op or answers `None`, while file
//! dialogs show on every target. All `unsafe` stays in
//! here, beside its SAFETY note, so the caller holds none.

// Panic hygiene, ahead of the workspace: crates/guards/src/panic_hygiene.rs.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod client_area;
pub mod console;
pub mod credentials;
pub mod dialog;
#[cfg(windows)]
mod dpi;
mod exposed;
pub mod folders;
mod held_key;
pub mod message;
mod monitors;
mod motion;
mod pump;
pub mod sound;
mod thread_time;

pub use client_area::ClientProbe;
pub use exposed::{window_at, window_title};
pub use held_key::letter_held;
pub use monitors::{monitor_at, monitors};
pub use motion::system_reduced_motion;
pub use pump::HiddenRootPump;
/// The bound `ClientProbe::new` and `HiddenRootPump::attach` take, so a caller
/// names the surface handle without a dependency of its own.
pub use raw_window_handle::HasWindowHandle;
pub use thread_time::{current_thread_cpu_time, thread_cpu_time};

/// Give one market child window the Windows 11 DPI-transition rectangle fix.
///
/// Idempotent per window lifecycle; the root receives it through
/// [`HiddenRootPump::attach`]. A no-op before Windows 11 and on other targets.
pub fn attach_dpi_child(window: u64) {
    #[cfg(windows)]
    dpi::attach_child(window);
    #[cfg(not(windows))]
    let _ = window;
}
