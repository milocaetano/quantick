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
//!   between platforms, which is one more reason money stays a decimal
//!   string where it is counted: a position and its fills.
//! - **Bounded work.** [`ScriptLimits::fuel`] caps the work a load may do,
//!   the `fuel` argument of [`Script::call`] the work of that call, and
//!   [`ScriptLimits::memory_bytes`] the script's heap.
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
//!   depend on the machine. A host that cannot run the script at all answers
//!   [`ScriptFault::Host`]. A last call begun with [`Script::begin`] also has
//!   an instant to answer by: an answer given after it is dropped, never
//!   returned, and reads [`ScriptFault::Late`].
//! - **Faults name their lines.** A syntax error and a throw carry the lines
//!   of the loaded source the stack ran through, innermost first, so the host
//!   can point at the line the trader wrote. A runaway names none: the engine
//!   stops it between steps, where no line is known.
//! - **The host owns state.** A hook gets what it needs to remember in its
//!   input and returns it in its result. Anything a script keeps only in its
//!   own globals is lost when the host loads the script again.
//!
//! What a script may call and read is [`CONTRACT`], `quantick.d.ts` beside
//! this file; [`crate::javascript`] is the one host that runs it.
//!
//! The port names no engine type. `quantick-script-js` implements it with
//! QuickJS, and the shell runtime injects that implementation; this crate,
//! like everything else on the wasm32 list, never links an engine. It lives
//! here, the lowest crate that runs scripts, so `strategy` (alarms and
//! strategies) and `chart` (indicators) dock on the one port.

use std::fmt;
use std::time::Instant;

use serde_json::Value;

/// The contract JavaScript indicators, alarms, strategies and locks are written
/// against, as a TypeScript declaration file.
pub const CONTRACT: &str = include_str!("quantick.d.ts");

/// The headings [`CONTRACT`] is cut at, in the order they come.
const EVERY_KIND: &str = "// Every kind of script.\n";
const OVER_BARS: &str = "// A script over bars.\n";
const A_LOCK: &str = "// A lock.\n";

/// [`CONTRACT`] without what only a lock reads.
#[must_use]
pub fn bars_contract() -> &'static str {
    CONTRACT.split(A_LOCK).next().unwrap_or(CONTRACT)
}

/// What a `lock()` reads of [`CONTRACT`]: the part every kind shares, then its
/// own.
#[must_use]
pub fn lock_contract() -> String {
    let after = |text: &'static str, heading| text.split_once(heading).map_or(text, |cut| cut.1);
    let shared = after(CONTRACT, EVERY_KIND).split(OVER_BARS).next();
    let shared = shared.unwrap_or_default();
    format!("{EVERY_KIND}{shared}{A_LOCK}{}", after(CONTRACT, A_LOCK))
}

/// How much a script may spend. The host picks the numbers; an engine
/// enforces them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptLimits {
    /// Work units the load may spend. The engine defines a unit's size, and
    /// counts it the same way on every run.
    pub fuel: u64,
    /// The most bytes the script's heap may hold.
    pub memory_bytes: usize,
}

/// Why a load or a hook call produced no value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScriptFault {
    /// The source does not parse; `lines` holds the line it stopped at.
    #[error("syntax error: {message}")]
    Syntax { message: String, lines: Vec<usize> },
    /// The script threw, at load or inside a hook.
    #[error("script threw: {message}")]
    Thrown { message: String, lines: Vec<usize> },
    /// The load or the call spent its fuel.
    #[error("the script ran out of fuel")]
    OutOfFuel,
    /// The host's time limit ended the load or the call, `measured` when the
    /// host timed it. The script keeps answering this fault to every later
    /// call.
    #[error("the script ran out of time{}", .measured.map_or(String::new(), |time| format!(": {time}")))]
    OutOfTime { measured: Option<TimeSpent> },
    /// The answer was not in by the instant the caller gave: it says nothing
    /// of the script, and an answer that came later was dropped.
    #[error("no answer came in time; a later one is not used")]
    Late,
    /// The script reached its [`ScriptLimits::memory_bytes`].
    #[error("the script ran out of memory")]
    OutOfMemory,
    /// The script defines no function by this name.
    #[error("the script has no hook `{hook}`")]
    MissingHook { hook: String },
    /// A value could not cross between the host and the script.
    #[error("a value could not cross the script boundary: {message}")]
    BadValue { message: String },
    /// The host could not run the script: the fault is the host's, not the
    /// script's.
    #[error("the host could not run the script: {message}")]
    Host { message: String },
}

/// Why a `.pine` or any other non-`.js` script is refused, wherever one is
/// loaded, saved or armed.
pub const NOT_JAVASCRIPT: &str =
    "Pine is no longer supported; convert the script to JavaScript (.js)";

/// Why `name`, which is not [`is_javascript`], is refused where a script file
/// is named: [`NOT_JAVASCRIPT`] for a `.pine` one, else what to write instead.
#[must_use]
pub fn not_javascript(name: &str) -> String {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    if extension.eq_ignore_ascii_case("pine") {
        return NOT_JAVASCRIPT.to_owned();
    }
    let stem = if stem.is_empty() { "name" } else { stem };
    format!("{name:?} is not a script file name; write it with .js, such as \"{stem}.js\"")
}

/// The file extension of a library script, without its dot.
pub const SCRIPT_EXTENSION: &str = "js";

/// `name` without its `.js` extension, any case; `None` for any other file.
#[must_use]
pub fn script_stem(name: &str) -> Option<&str> {
    is_javascript(name).then(|| &name[..name.len() - SCRIPT_EXTENSION.len() - 1])
}

/// What a call that ran out of time spent against its limit: its thread's
/// CPU time, or the wall time where the OS reads none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSpent {
    pub spent: std::time::Duration,
    pub limit: std::time::Duration,
}

impl fmt::Display for TimeSpent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:.1} ms of CPU, limit {} ms",
            self.spent.as_secs_f64() * 1e3,
            self.limit.as_millis()
        )
    }
}

/// Whether `name` is a JavaScript file: its extension is `js`, any case.
#[must_use]
pub fn is_javascript(name: &str) -> bool {
    let extension = std::path::Path::new(name).extension();
    extension.is_some_and(|found| found.eq_ignore_ascii_case(SCRIPT_EXTENSION))
}

impl ScriptFault {
    /// The lines of the loaded source the fault's stack ran through,
    /// innermost first; empty when the engine knows none.
    #[must_use]
    pub fn lines(&self) -> &[usize] {
        match self {
            Self::Syntax { lines, .. } | Self::Thrown { lines, .. } => lines,
            _ => &[],
        }
    }

    /// The stable code the trader reads beside the message.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Syntax { .. } => "JS_SYNTAX",
            Self::Thrown { .. } => "JS_THROWN",
            Self::OutOfFuel => "JS_OUT_OF_FUEL",
            Self::OutOfTime { .. } => "JS_OUT_OF_TIME",
            Self::Late => "JS_LATE",
            Self::OutOfMemory => "JS_OUT_OF_MEMORY",
            Self::MissingHook { .. } => "JS_MISSING_HOOK",
            Self::BadValue { .. } => "JS_BAD_VALUE",
            Self::Host { .. } => "JS_HOST",
        }
    }
}

/// A script engine: turns a source into a loaded [`Script`]. `Sync`, because
/// the shell lends one engine to every thread that runs scripts; each loaded
/// [`Script`] stays on the thread that loaded it.
pub trait ScriptRuntime: Sync {
    /// Runs `source`'s top level under `limits` and keeps the result for
    /// hook calls. A line in a fault counts from `source`'s first line.
    fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault>;

    /// Like [`Self::load`], for a script whose first call is yet to come: a shell
    /// that owns threads returns before the source ran, and never waits. What
    /// the load comes to is then the answer of that call, and counts in its
    /// time; until that call or a drop, nothing ends one that runs too long.
    /// A source whose last thread was told to stop may be refused until it did,
    /// a moment later: begin it again then. The default loads at once.
    ///
    /// # Errors
    ///
    /// The fault that ended the load, or why none was begun.
    fn load_ahead(
        &self,
        source: &str,
        limits: ScriptLimits,
    ) -> Result<Box<dyn Script>, ScriptFault> {
        self.load(source, limits)
    }

    /// Runs `job` off the caller's frame, such as an armed script's warm-up.
    /// The job loads its own scripts and never touches the caller's. The
    /// default runs it at once, on the caller's thread; a shell that owns
    /// threads runs it on one of its own.
    fn detach(&self, job: Box<dyn FnOnce() + Send>) {
        job();
    }
}

/// Waits for the answer of a call begun with [`Script::begin`], until the
/// instant it is given at the latest.
pub type Begun = Box<dyn FnOnce(Instant) -> Result<Value, ScriptFault>>;

/// A loaded script.
pub trait Script {
    /// Calls the global function `hook` with `input` as its one argument and
    /// returns what it returns; `undefined` comes back as `null`. The call
    /// may spend `fuel` work units.
    fn call(&mut self, hook: &str, input: &Value, fuel: u64) -> Result<Value, ScriptFault>;

    /// Begin the script's last [`Self::call`] and let the caller go on, so
    /// several scripts work at the same time. The default runs it at once, on
    /// the caller's thread and without a time to answer by; a shell that owns
    /// threads and a clock keeps both.
    fn begin(mut self: Box<Self>, hook: &str, input: Value, fuel: u64) -> Begun {
        let answer = self.call(hook, &input, fuel);
        Box::new(move |_| answer)
    }
}

#[cfg(test)]
#[path = "script_runtime_tests.rs"]
mod script_runtime_tests;
