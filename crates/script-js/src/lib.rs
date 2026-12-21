//! JavaScript on QuickJS-NG, behind `quantick_strategy::script_runtime`.
//!
//! [`QuickJs`] keeps the port's contract this way:
//!
//! - Each loaded script gets its own engine runtime, so its memory cap and its
//!   fuel are its own.
//! - The context is built without `Date`, `Performance`, `WeakRef` and
//!   `Promise`, and `Math.random` and `queueMicrotask` are deleted before the source runs. QuickJS
//!   itself has no timers and no I/O; those live in its libc layer, which is
//!   not linked.
//! - Fuel is counted in the engine's interrupt polls. QuickJS polls about once
//!   every ten thousand bytecode steps, so one unit is a fixed slice of work,
//!   the same on every run. Spent fuel raises an exception the script cannot
//!   catch.
//! - Values cross as JSON text, through `JSON.parse` and `JSON.stringify`.
//!
//! QuickJS is C, and does not build for wasm32: this crate is never linked by
//! a crate on the wasm32 list. `CONSUMED_ONLY_BY` in
//! `crates/guards/src/graph.rs` lets only the shell runtime link it.

use std::cell::Cell;
use std::rc::Rc;

use quantick_strategy::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};
use rquickjs::context::intrinsic::{Eval, Json, MapSet, RegExp, RegExpCompiler, TypedArrays};
use rquickjs::{Context, Ctx, Function, Runtime, Value};

/// The QuickJS-NG engine.
#[derive(Debug, Clone, Copy, Default)]
pub struct QuickJs;

/// Globals the base objects carry that would let a script read something other
/// than its input. Deleted before the source runs.
const REMOVED_GLOBALS: &str = "delete Math.random; delete globalThis.queueMicrotask;";

/// The message QuickJS throws when an allocation passes the memory limit.
const OUT_OF_MEMORY: &str = "out of memory";

impl ScriptRuntime for QuickJs {
    fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        let runtime = Runtime::new().map_err(|_| ScriptFault::OutOfMemory)?;
        runtime.set_memory_limit(limits.memory_bytes);
        let fuel = Fuel::new(limits.fuel);
        let polls = fuel.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || polls.burn())));
        let context =
            Context::custom::<(Eval, RegExpCompiler, RegExp, Json, MapSet, TypedArrays)>(&runtime)
                .map_err(|_| ScriptFault::OutOfMemory)?;
        fuel.refill();
        context.with(|ctx| {
            ctx.eval::<(), _>(REMOVED_GLOBALS)
                .and_then(|()| ctx.eval::<(), _>(source))
                .map_err(|error| fault(&ctx, error, &fuel, Stage::Load))
        })?;
        Ok(Box::new(Loaded {
            context,
            fuel,
            _runtime: runtime,
        }))
    }
}

/// A source QuickJS has run, with the runtime that owns its heap.
struct Loaded {
    context: Context,
    fuel: Fuel,
    _runtime: Runtime,
}

impl Script for Loaded {
    fn call(
        &mut self,
        hook: &str,
        input: &serde_json::Value,
    ) -> Result<serde_json::Value, ScriptFault> {
        let text = serde_json::to_string(input).map_err(|error| ScriptFault::BadValue {
            message: error.to_string(),
        })?;
        self.fuel.refill();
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
                return ScriptFault::Thrown { message };
            };
            let name: String = exception.get("name").unwrap_or_default();
            let message = exception.message().unwrap_or_default();
            if message == OUT_OF_MEMORY {
                ScriptFault::OutOfMemory
            } else if name == "SyntaxError" && stage == Stage::Load {
                ScriptFault::Syntax { message }
            } else {
                ScriptFault::Thrown {
                    message: format!("{name}: {message}"),
                }
            }
        }
        rquickjs::Error::Allocation => ScriptFault::OutOfMemory,
        other => ScriptFault::BadValue {
            message: other.to_string(),
        },
    }
}

/// The fuel one load or one call may burn, shared with the interrupt handler.
#[derive(Clone)]
struct Fuel {
    full: u64,
    left: Rc<Cell<u64>>,
    spent: Rc<Cell<bool>>,
}

impl Fuel {
    fn new(full: u64) -> Self {
        Self {
            full,
            left: Rc::new(Cell::new(full)),
            spent: Rc::new(Cell::new(false)),
        }
    }

    fn refill(&self) {
        self.left.set(self.full);
        self.spent.set(false);
    }

    /// One interrupt poll: burns a unit, and asks the engine to stop once
    /// none is left.
    fn burn(&self) -> bool {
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
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
