//! The port a script engine docks behind: load a JavaScript source, call one of
//! its named hooks with a JSON value, get a JSON value or a typed fault back.
//!
//! # Contract
//!
//! Every implementation keeps these promises, and the host relies on them:
//!
//! - **A deterministic sandbox.** A script sees no `Date`, no `Math.random`,
//!   no timers and no file, network or process access. The time, like every
//!   other fact, arrives in the hook's input. The same source and the same
//!   calls in the same order give the same results on every run of the same
//!   build; floating-point library functions such as `Math.sin` may differ
//!   between platforms, which is one more reason prices stay strings.
//! - **Prices are decimal strings.** A price or a quantity crosses as a string
//!   such as `"125430.5"`, never as a JavaScript number, so no float rounds it.
//! - **Bounded work.** [`ScriptLimits::fuel`] caps the work one load or one
//!   call may do and [`ScriptLimits::memory_bytes`] caps the script's heap.
//!   Spent fuel ends the call with [`ScriptFault::OutOfFuel`], and a script
//!   cannot catch it. A full heap fails the allocation; uncaught, that ends
//!   the call with [`ScriptFault::OutOfMemory`], and a script that catches it
//!   still runs inside the cap and the fuel.
//! - **Bounded time, for runaways only.** Fuel bounds work in engine steps,
//!   and a builtin can run long inside one step, so a host may also give a
//!   load or a call a deadline. A miss ends it with
//!   [`ScriptFault::OutOfTime`] and leaves the script unusable. A script that
//!   finishes well inside its fuel gives the same results as without a
//!   deadline. One that spends most of its fuel, or a call a loaded machine
//!   stalls, may end out of time instead, and which fault ends a runaway may
//!   depend on the machine.
//! - **The host owns state.** A hook gets what it needs to remember in its
//!   input and returns the next state in its result. Anything a script keeps
//!   in its own globals is not part of the contract and is lost when the host
//!   loads the script again.
//!
//! What a script declares, which hooks the host calls, the facts they receive
//! and the results they may return are [`CONTRACT`], `quantick.d.ts` beside
//! this file.
//!
//! The port names no engine type. `quantick-script-js` implements it with
//! QuickJS, and the shell runtime injects that implementation; this crate,
//! like everything else on the wasm32 list, never links an engine. It lives
//! here, the lowest crate that runs scripts, so `strategy` (alarms and
//! strategies) and `chart` (indicators) dock on the one port.

use serde_json::Value;

/// The contract JavaScript alarms, strategies and indicators are written
/// against, as a TypeScript declaration file.
pub const CONTRACT: &str = include_str!("quantick.d.ts");

/// How much a script may spend. The host picks the numbers; an engine
/// enforces them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptLimits {
    /// Work units one load or one hook call may spend. The engine defines a
    /// unit's size, and counts it the same way on every run.
    pub fuel: u64,
    /// The most bytes the script's heap may hold.
    pub memory_bytes: usize,
}

/// Why a load or a hook call produced no value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScriptFault {
    /// The source does not parse.
    #[error("syntax error: {message}")]
    Syntax { message: String },
    /// The script threw, at load or inside a hook.
    #[error("script threw: {message}")]
    Thrown { message: String },
    /// The script spent its [`ScriptLimits::fuel`].
    #[error("the script ran out of fuel")]
    OutOfFuel,
    /// The host's time limit ended the load or the call. The script keeps
    /// answering this fault to every later call.
    #[error("the script ran out of time")]
    OutOfTime,
    /// The script reached its [`ScriptLimits::memory_bytes`].
    #[error("the script ran out of memory")]
    OutOfMemory,
    /// The script defines no function by this name.
    #[error("the script has no hook `{hook}`")]
    MissingHook { hook: String },
    /// A value could not cross between the host and the script.
    #[error("a value could not cross the script boundary: {message}")]
    BadValue { message: String },
}

/// Whether `name` is a JavaScript file: its extension is `js`, any case.
#[must_use]
pub fn is_javascript(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("js"))
}

impl ScriptFault {
    /// The stable code the trader reads beside the message.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Syntax { .. } => "JS_SYNTAX",
            Self::Thrown { .. } => "JS_THROWN",
            Self::OutOfFuel => "JS_OUT_OF_FUEL",
            Self::OutOfTime => "JS_OUT_OF_TIME",
            Self::OutOfMemory => "JS_OUT_OF_MEMORY",
            Self::MissingHook { .. } => "JS_MISSING_HOOK",
            Self::BadValue { .. } => "JS_BAD_VALUE",
        }
    }
}

/// A script engine: turns a source into a loaded [`Script`]. `Sync`, because
/// the shell lends one engine to every thread that runs scripts; each loaded
/// [`Script`] stays on the thread that loaded it.
pub trait ScriptRuntime: Sync {
    /// Runs `source`'s top level under `limits` and keeps the result for
    /// hook calls.
    fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault>;
}

/// A loaded script.
pub trait Script {
    /// Calls the global function `hook` with `input` as its one argument and
    /// returns what it returns; `undefined` comes back as `null`. Each call
    /// gets the full [`ScriptLimits::fuel`] again.
    fn call(&mut self, hook: &str, input: &Value) -> Result<Value, ScriptFault>;
}
