//! Telling the person who started the app why it could not start.
//!
//! A start that fails before a window exists has only stderr and the log
//! file, and someone who double-clicked the app sees neither. This puts the
//! same words in a native message box.

use std::fmt::Display;
use std::path::Path;

/// Show why the app is about to exit: `what` failed, with `error`. Called
/// after the failure is logged; returns once the box is dismissed.
///
/// Only a shipped build shows it. A test or harness build has nobody to
/// dismiss a box, so there it returns at once.
pub fn show(what: &str, error: &dyn Display) {
    if cfg!(any(test, feature = "harness", feature = "test-support")) {
        return;
    }
    let logs = crate::paper_home::logs_dir().filter(|folder| folder.is_dir());
    quantick_platform::message::show_error("Quantick", &text(what, error, logs.as_deref()));
}

/// The box's words; `logs` is named only when the folder is really there.
fn text(what: &str, error: &dyn Display, logs: Option<&Path>) -> String {
    let logs = logs.map_or_else(String::new, |folder| {
        format!("\n\nLog folder: {}", folder.display())
    });
    format!("{what}\n\n{error}{logs}")
}

#[cfg(test)]
#[path = "startup_failure_tests.rs"]
mod tests;
