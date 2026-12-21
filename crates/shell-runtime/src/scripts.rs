//! The JavaScript engine the shell injects behind `strategy`'s
//! `ScriptRuntime` port. The core holds only the port; this is the one place
//! the engine is chosen.

use quantick_strategy::script_runtime::ScriptRuntime;

/// The engine alarms and strategies run their JavaScript on. Each script it
/// loads is `!Send` and stays on the thread that loaded it: the one that owns
/// the tab's strategies.
#[must_use]
pub fn script_runtime() -> &'static dyn ScriptRuntime {
    &quantick_script_js::QuickJs
}

#[cfg(test)]
#[path = "scripts_tests.rs"]
mod tests;
