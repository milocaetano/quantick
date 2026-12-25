//! A JavaScript script as a strategy trigger: its intents pull it, and the
//! kernel's placements decide where it may ring.
//!
//! The division of labour is the kernel's — the trigger answers
//! *when*, a placement answers *where*, and the armed state machine joins
//! them — with the force-bar ruler swapped for a script the trader wrote.
//! A script ([`Script::open`]) runs on the engine the shell lends through
//! [`crate::script_runtime`], on the host indicators share: each
//! `alert(message, { side })` its body raises on a closed bar is a ring, or
//! a `strategy()`'s entry intent, and the trigger, runner, alarm and order
//! path act on it. Its contract is `quantick.d.ts` beside the port. Only a
//! `.js` file is armed.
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
mod history;
mod instance;
mod js;
mod placement;
mod trigger;

pub use crate::script_runtime::NOT_JAVASCRIPT;
pub use compiled::{ArmRefusal, Script, ScriptFault};
pub use history::{HistoryBar, ReplayingHistory, fired_slots};
pub use instance::{ArmSpec, ScriptInstance, ScriptState};
pub use placement::{ResolvedPlacement, ScriptPlacement};
pub use trigger::{SCRIPT_FAULT, ScriptTrigger, WARMING_UP};
