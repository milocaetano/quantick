//! A script as a strategy trigger: a Pine script's `alertcondition`s or a
//! JavaScript script's intents pull it, and the kernel's placements decide
//! where it may ring.
//!
//! The division of labour is the kernel's — the trigger answers
//! *when*, a placement answers *where*, and the armed state machine joins
//! them — with the force-bar ruler swapped for a script the trader wrote.
//! [`ScriptTrigger`] runs one compiled `.pine` over every closed bar; an
//! `alertcondition` that held on the close becomes a [`Signal`] whose side is
//! the alert title's first word ([`side_of_title`]). A title that names no
//! side is refused when the script is loaded ([`Script::load`]), never
//! discovered on the first live alarm.
//!
//! A JavaScript script ([`Script::load_js`]) runs on the engine the shell
//! lends through [`crate::script_runtime`]: its `onBar`, `onTimer` and
//! `onFill` hooks return a ring or an order intent naming its side, and the
//! same trigger, runner, alarm and order path act on it. Its contract is
//! `quantick.d.ts` beside the port.
//!
//! An instance ([`ScriptInstance`]) is armed [`Execution::AlarmOnly`]: it
//! judges every bar exactly as a trading instance would and places nothing.
//! A runtime error in its script disarms that instance alone, with the line
//! and the stable error code as the reason ([`ScriptFault`]); its siblings
//! keep ringing.
//!
//! Headless like the kernel it plugs into: no UI, no network, no clock, no
//! file reads — the caller hands in the source.
//!
//! [`Signal`]: crate::Signal
//! [`Execution::AlarmOnly`]: crate::Execution::AlarmOnly

mod compiled;
mod instance;
mod js;
mod placement;
mod trigger;

pub use compiled::{ArmRefusal, Script, ScriptFault};
pub use instance::{ScriptInstance, ScriptState};
pub use js::{HOOK_LIMITS, JsKind, MAX_BARS_READ};
pub use placement::{ResolvedPlacement, ScriptPlacement};
pub use quantick_indicators::script_runtime::is_javascript;
pub use trigger::{SCRIPT_FAULT, ScriptTrigger, WARMUP_BARS};
