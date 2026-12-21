//! The JavaScript engine the shell injects behind `strategy`'s
//! `ScriptRuntime` port. The core holds only the port; this is the one place
//! the engine is chosen.

use quantick_strategy::script_runtime::ScriptRuntime;

/// The engine alarms and strategies run their JavaScript on.
pub fn script_runtime() -> Box<dyn ScriptRuntime> {
    Box::new(quantick_script_js::QuickJs)
}

#[cfg(test)]
#[path = "scripts_tests.rs"]
mod tests;
