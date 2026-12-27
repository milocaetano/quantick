//! Starting a console program from an app that has no console of its own.

use std::process::Command;

/// Keep `command` from opening a console window on Windows, where a windowed
/// parent has none to share. Its standard streams stay as the caller set them.
/// A no-op on every other target.
pub fn hide_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        /// Win32 `CREATE_NO_WINDOW`.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

#[cfg(all(test, windows))]
#[path = "child_console_tests.rs"]
mod tests;
