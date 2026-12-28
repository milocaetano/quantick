//! JavaScript on QuickJS-NG, behind `quantick_indicators::script_runtime`.
//!
//! [`QuickJs`] keeps the port's contract this way:
//!
//! - Each loaded script gets its own engine runtime, so its memory cap and its
//!   fuel are its own.
//! - The context is built without `Date`, `Performance` and `WeakRef`. `Proxy`
//!   is there for the host prelude, which takes it away from the script.
//! - **A script never has a promise.** QuickJS turns a spent limit inside
//!   promise code into a rejection and runs on, and without the promise type an
//!   `async` function ends the process. So a source with `async`, `await` or
//!   `import` is refused at its line, `eval`, `Function` and the function
//!   constructors are deleted so no code is built past that check, and every
//!   builtin that answers a promise is deleted with `Math.random` and
//!   `queueMicrotask`. The type itself stays, so a promise nobody foresaw is
//!   an idle object, not an abort. QuickJS itself has no timers and no I/O;
//!   those live in its libc layer, which is not linked.
//! - Fuel is counted in the engine's interrupt polls. QuickJS polls once every
//!   ten thousand branches and calls, so one unit is a fixed slice of work,
//!   the same on every run. Spent fuel raises an exception the script cannot
//!   catch.
//! - A host that also bounds a call in time loads through
//!   [`QuickJs::load_until`]: the engine asks the host's stop check at every
//!   poll and every allocation larger than one arena chunk, and a yes ends
//!   the call with `OutOfTime`. A builtin does not poll, so one that
//!   allocates as it runs, such as `join`, ends at its next large
//!   allocation; one that does not, such as a long search, runs to its end,
//!   so the shell runtime pairs the check with a thread and a deadline. A
//!   stop asked for while the engine itself is built holds once it is.
//! - Values cross as JSON text, through `JSON.parse` and `JSON.stringify`.
//! - A thrown or syntax error's lines are read off the exception's stack:
//!   the frames in the loaded source, whose file QuickJS names `eval_script`.
//!   Frames of code the script built itself with `eval` or `Function` name
//!   another file and are left out. Spent fuel names no line: QuickJS saves a
//!   frame's place only at calls and throws, so the poll that stops a loop
//!   reads the first line of the function around it.
//!
//! QuickJS is C, and does not build for wasm32: this crate is never linked by
//! a crate on the wasm32 list. Its row in `RANK`
//! (`crates/guards/src/graph.rs`) lets only the shell runtime link it.

use std::cell::Cell;
use std::ptr;
use std::rc::Rc;

use quantick_indicators::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};
use rquickjs::allocator::{Allocator, RustAllocator};
use rquickjs::context::intrinsic::{
    Eval, Json, MapSet, Promise, Proxy, RegExp, RegExpCompiler, TypedArrays,
};
use rquickjs::{Context, Ctx, Function, Runtime, Value};

/// The QuickJS-NG engine.
#[derive(Debug, Clone, Copy, Default)]
pub struct QuickJs;

/// What the base objects carry that a script must not have: a way to read
/// something other than its input, to build code, or to make a promise. Taken
/// away before the source runs: a builtin is deleted, and the `constructor` of
/// each kind of function, which builds code from a string, is pinned undefined.
const REMOVED_GLOBALS: &str = "delete Math.random; delete globalThis.queueMicrotask;
    delete globalThis.Promise; delete globalThis.AsyncDisposableStack;
    delete Array.fromAsync; delete Atomics.waitAsync;
    delete globalThis.eval; delete globalThis.Function;
    for (const kind of [() => {}, function* () {}, async () => {}, async function* () {}]) {
        Object.defineProperty(Object.getPrototypeOf(kind), 'constructor',
            { value: undefined, writable: false, configurable: false });
    }";

/// The message QuickJS throws when an allocation passes the memory limit.
const OUT_OF_MEMORY: &str = "out of memory";

/// The file name QuickJS gives the source a load evaluates, as its stack
/// frames print it: `at body (eval_script:3:5)`.
const SOURCE_FILE: &str = "eval_script:";

impl ScriptRuntime for QuickJs {
    fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        Self::load_until(source, limits, || false)
    }
}

impl QuickJs {
    /// Loads like [`ScriptRuntime::load`], and also ends the load or any
    /// later call with [`ScriptFault::OutOfTime`] at the first interrupt poll
    /// or large allocation where `stop` answers yes. `stop` runs on the
    /// thread that loads.
    ///
    /// # Errors
    ///
    /// The fault that ended the load.
    pub fn load_until(
        source: &str,
        limits: ScriptLimits,
        stop: impl Fn() -> bool + 'static,
    ) -> Result<Box<dyn Script>, ScriptFault> {
        // QuickJS turns a spent limit inside promise code into a rejection and
        // runs on, for ever. So no source that could make a promise is run.
        if let Some(found) = quantick_script_lint::first_promise(source) {
            return Err(ScriptFault::Syntax {
                message: found.message,
                lines: vec![usize::try_from(found.line).unwrap_or(usize::MAX)],
            });
        }
        // A refused allocation ends the process while QuickJS builds its own
        // objects, which is bounded work: a stop waits until they are there.
        let built = Rc::new(Cell::new(false));
        let ready = Rc::clone(&built);
        let fuel = Fuel::new(Rc::new(move || ready.get() && stop()));
        let runtime = Runtime::new_with_alloc(Stoppable(fuel.clone()))
            .map_err(|_| ScriptFault::OutOfMemory)?;
        runtime.set_memory_limit(limits.memory_bytes);
        let polls = fuel.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || polls.burn())));
        let context = Context::custom::<(
            Eval,
            RegExpCompiler,
            RegExp,
            Json,
            MapSet,
            Proxy,
            TypedArrays,
            Promise,
        )>(&runtime)
        .map_err(|_| ScriptFault::OutOfMemory)?;
        built.set(true);
        fuel.refill(limits.fuel);
        if fuel.halted() {
            return Err(ScriptFault::OutOfTime { measured: None });
        }
        context.with(|ctx| {
            ctx.eval::<(), _>(REMOVED_GLOBALS)
                .and_then(|()| ctx.eval::<(), _>(source))
                .map_err(|error| fault(&ctx, error, &fuel, Stage::Load))
        })?;
        Ok(Box::new(Loaded { context, fuel }))
    }
}

/// A source QuickJS has run. The context keeps its runtime, and so its heap,
/// alive.
struct Loaded {
    context: Context,
    fuel: Fuel,
}

impl Script for Loaded {
    fn call(
        &mut self,
        hook: &str,
        input: &serde_json::Value,
        fuel: u64,
    ) -> Result<serde_json::Value, ScriptFault> {
        let text = serde_json::to_string(input).map_err(|error| ScriptFault::BadValue {
            message: error.to_string(),
        })?;
        self.fuel.refill(fuel);
        let output = self.context.with(|ctx| {
            let function: Value = ctx
                .globals()
                .get(hook)
                .map_err(|error| fault(&ctx, error, &self.fuel, Stage::Call))?;
            let Some(function) = function.into_function() else {
                return Err(ScriptFault::MissingHook {
                    hook: hook.to_owned(),
                });
            };
            call_with_json(&ctx, &function, text)
                .map_err(|error| fault(&ctx, error, &self.fuel, Stage::Call))
        })?;
        match output {
            None => Ok(serde_json::Value::Null),
            Some(json) => serde_json::from_str(&json).map_err(|error| ScriptFault::BadValue {
                message: error.to_string(),
            }),
        }
    }
}

/// Parses `text` in the script's context, calls `function` with it and
/// returns its result as JSON text, `None` for `undefined`.
fn call_with_json<'js>(
    ctx: &Ctx<'js>,
    function: &Function<'js>,
    text: String,
) -> rquickjs::Result<Option<String>> {
    let input = ctx.json_parse(text)?;
    let output: Value = function.call((input,))?;
    ctx.json_stringify(output)?
        .map(|json| json.to_string())
        .transpose()
}

/// Where a fault happened: only a load can fail to parse.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Load,
    Call,
}

/// Names what went wrong, reading the pending exception off `ctx`.
fn fault(ctx: &Ctx<'_>, error: rquickjs::Error, fuel: &Fuel, stage: Stage) -> ScriptFault {
    if fuel.stopped() {
        let _ = ctx.catch();
        return ScriptFault::OutOfTime { measured: None };
    }
    if fuel.spent() {
        let _ = ctx.catch();
        return ScriptFault::OutOfFuel;
    }
    match error {
        rquickjs::Error::Exception => {
            let thrown = ctx.catch();
            if thrown.is_null() {
                // QuickJS throws `null` when the heap cannot hold even its
                // out-of-memory error. A script throwing `null` itself reads
                // the same, and is a fault either way.
                return ScriptFault::OutOfMemory;
            }
            let Some(exception) = thrown.as_exception() else {
                let message = ctx
                    .json_stringify(thrown)
                    .ok()
                    .flatten()
                    .and_then(|json| json.to_string().ok())
                    .unwrap_or_else(|| "a value that is not an Error".to_owned());
                return ScriptFault::Thrown {
                    message,
                    lines: Vec::new(),
                };
            };
            let lines = lines(&thrown);
            let name: String = exception.get("name").unwrap_or_default();
            let message = exception.message().unwrap_or_default();
            if name == "InternalError" && message == OUT_OF_MEMORY {
                ScriptFault::OutOfMemory
            } else if name == "SyntaxError" && stage == Stage::Load {
                ScriptFault::Syntax { message, lines }
            } else {
                ScriptFault::Thrown {
                    message: format!("{name}: {message}"),
                    lines,
                }
            }
        }
        rquickjs::Error::Allocation => ScriptFault::OutOfMemory,
        other => ScriptFault::BadValue {
            message: other.to_string(),
        },
    }
}

/// The lines of the loaded source `thrown`'s stack ran through, innermost
/// first.
fn lines(thrown: &Value<'_>) -> Vec<usize> {
    let stack: Option<String> = (thrown.as_object()).and_then(|error| error.get("stack").ok());
    let Some(stack) = stack else {
        return Vec::new();
    };
    (stack.lines())
        .filter_map(|frame| {
            let (_, at) = frame.split_once(SOURCE_FILE)?;
            let digits = at.split(':').next()?;
            digits.parse().ok()
        })
        .collect()
}

/// The fuel one load or one call may burn and the host's stop check, shared
/// with the interrupt handler.
#[derive(Clone)]
struct Fuel {
    left: Rc<Cell<u64>>,
    spent: Rc<Cell<bool>>,
    stop: Rc<dyn Fn() -> bool>,
    stopped: Rc<Cell<bool>>,
}

impl Fuel {
    fn new(stop: Rc<dyn Fn() -> bool>) -> Self {
        Self {
            left: Rc::new(Cell::new(0)),
            spent: Rc::new(Cell::new(false)),
            stop,
            stopped: Rc::new(Cell::new(false)),
        }
    }

    fn refill(&self, fuel: u64) {
        self.left.set(fuel);
        self.spent.set(false);
        self.stopped.set(false);
    }

    /// Asks the host's stop check, and marks the call stopped on a yes.
    fn halted(&self) -> bool {
        let halted = (self.stop)();
        if halted {
            self.stopped.set(true);
        }
        halted
    }

    /// One interrupt poll: asks the engine to stop when the host says so,
    /// else burns a unit and asks it to stop once none is left.
    fn burn(&self) -> bool {
        if self.halted() {
            return true;
        }
        match self.left.get().checked_sub(1) {
            Some(left) => {
                self.left.set(left);
                false
            }
            None => {
                self.spent.set(true);
                true
            }
        }
    }

    fn spent(&self) -> bool {
        self.spent.get()
    }

    fn stopped(&self) -> bool {
        self.stopped.get()
    }
}

/// The engine's allocator, refusing an allocation larger than
/// [`ARENA_CHUNK`] once the host's stop check says yes: builtins allocate
/// between interrupt polls.
struct Stoppable(Fuel);

/// The most QuickJS takes for one chunk of its small-object arenas:
/// `JS_ARENA_SIZE` in rquickjs-sys's `quickjs.c`, to re-read on upgrade. Never
/// refused: a catchable `null` replaces the uncatchable error a stop throws
/// when there is no room to build that error, so a script catching it in a
/// loop could run on.
const ARENA_CHUNK: usize = 4096;

impl Stoppable {
    fn refuses(&self, size: usize) -> bool {
        size > ARENA_CHUNK && self.0.halted()
    }
}

// The trait is unsafe to implement: every allocation it does not refuse
// comes from `RustAllocator`, and a refusal is a null pointer, which the
// trait allows.
#[allow(unsafe_code)]
unsafe impl Allocator for Stoppable {
    fn alloc(&mut self, size: usize) -> *mut u8 {
        if self.refuses(size) {
            return ptr::null_mut();
        }
        RustAllocator.alloc(size)
    }

    fn calloc(&mut self, count: usize, size: usize) -> *mut u8 {
        if self.refuses(count.saturating_mul(size)) {
            return ptr::null_mut();
        }
        RustAllocator.calloc(count, size)
    }

    unsafe fn dealloc(&mut self, ptr: *mut u8) {
        // SAFETY: the engine frees only what this allocator returned, which
        // `RustAllocator` allocated.
        unsafe { RustAllocator.dealloc(ptr) }
    }

    unsafe fn realloc(&mut self, ptr: *mut u8, new_size: usize) -> *mut u8 {
        // A shrink is never refused: the memory cap never refuses one either,
        // so the engine may count on it.
        // SAFETY: as in `dealloc`.
        if new_size > unsafe { RustAllocator::usable_size(ptr) } && self.refuses(new_size) {
            return ptr::null_mut();
        }
        // SAFETY: as in `dealloc`.
        unsafe { RustAllocator.realloc(ptr, new_size) }
    }

    unsafe fn usable_size(ptr: *mut u8) -> usize {
        // SAFETY: as in `dealloc`.
        unsafe { RustAllocator::usable_size(ptr) }
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
