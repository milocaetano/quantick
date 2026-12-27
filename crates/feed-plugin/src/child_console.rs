//! Starting a console program from an app that has no console of its own.

use std::process::Command;

/// Keep `command` from opening a console window of its own in a Windows release
/// build, where the app has none to share. A debug build has a console, and the
/// child stays on it so Ctrl+C there ends both: nothing changes, as on every
/// other target. The standard streams stay as the caller set them.
pub fn hide_console(command: &mut Command) {
    #[cfg(all(windows, not(debug_assertions)))]
    {
        use std::os::windows::process::CommandExt as _;
        /// Win32 `CREATE_NO_WINDOW`.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(all(windows, not(debug_assertions))))]
    let _ = command;
}

#[cfg(all(test, windows))]
#[path = "child_console_tests.rs"]
mod tests;
