use quantick_indicators::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};
use serde_json::{Value, json};

use crate::QuickJs;

/// Room for every well-behaved script below, small enough that a runaway
/// stops in milliseconds.
const LIMITS: ScriptLimits = ScriptLimits {
    fuel: 1_000,
    memory_bytes: 16 * 1024 * 1024,
};

fn load(source: &str) -> Box<dyn Script> {
    QuickJs.load(source, LIMITS).expect("the source loads")
}

fn call(source: &str, hook: &str, input: Value) -> Result<Value, ScriptFault> {
    load(source).call(hook, &input, LIMITS.fuel)
}

#[test]
fn a_runaway_loop_is_stopped_by_fuel_and_cannot_catch_it() {
    let source = "function spin() { while (true) {} }
                  function hide() { try { while (true) {} } catch (e) { return 'caught'; } }
                  function ok() { return 1; }";
    let mut script = load(source);
    for hook in ["spin", "hide"] {
        let fault = script.call(hook, &Value::Null, LIMITS.fuel);
        assert!(
            matches!(&fault, Err(ScriptFault::OutOfFuel)),
            "{hook}: {fault:?}"
        );
    }
    assert_eq!(
        script.call("ok", &Value::Null, LIMITS.fuel),
        Ok(json!(1)),
        "the next call gets its fuel back"
    );
    assert!(
        matches!(
            QuickJs.load("while (true) {}", LIMITS).err(),
            Some(ScriptFault::OutOfFuel)
        ),
        "a runaway top level"
    );
}

#[test]
fn an_allocation_bomb_is_stopped_by_the_memory_cap() {
    let limits = ScriptLimits {
        fuel: u64::MAX,
        ..LIMITS
    };
    for (row, body) in [
        (
            "growing strings",
            "const a = []; while (true) { a.push('x'.repeat(65536) + a.length); }",
        ),
        (
            "growing array",
            "const a = []; while (true) { a.push({ n: a.length }); }",
        ),
    ] {
        let source = format!("function bomb() {{ {body} }}");
        let mut script = QuickJs.load(&source, limits).expect(row);
        assert_eq!(
            script.call("bomb", &Value::Null, LIMITS.fuel),
            Err(ScriptFault::OutOfMemory),
            "{row}"
        );
    }
}

#[test]
fn the_sandbox_has_no_clock_randomness_timers_or_io() {
    let source = "function kinds(names) {
                      return names.map(n => n.split('.').reduce((o, k) => o === undefined ? o : o[k], globalThis))
                                  .map(v => typeof v);
                  }";
    let names = [
        "Date",
        "Math.random",
        "performance",
        "setTimeout",
        "setInterval",
        "queueMicrotask",
        "Promise",
        "WeakRef",
        "FinalizationRegistry",
        "std",
        "os",
        "require",
        "fetch",
    ];
    let kinds = call(source, "kinds", json!(names)).expect("kinds");
    for (name, kind) in names.iter().zip(kinds.as_array().expect("an array")) {
        assert_eq!(kind, "undefined", "{name} is reachable");
    }
}

#[test]
fn the_same_input_gives_the_same_output_and_state_is_the_hosts() {
    let source = "function onBar(input) {
                      const seen = input.state.seen + 1;
                      const keys = {}; keys.b = 1; keys.a = 2;
                      return { state: { seen }, price: input.price, keys, hash: JSON.stringify(input).length * 31 % 97 };
                  }";
    let input = json!({ "state": { "seen": 4 }, "price": "125430.5" });
    let first = call(source, "onBar", input.clone()).expect("first");
    let mut again = load(source);
    assert_eq!(
        again.call("onBar", &input, LIMITS.fuel),
        Ok(first.clone()),
        "a second load"
    );
    assert_eq!(
        again.call("onBar", &input, LIMITS.fuel),
        Ok(first.clone()),
        "a second call on one load"
    );
    assert_eq!(
        first["state"],
        json!({ "seen": 5 }),
        "the next state comes back out"
    );
    assert_eq!(
        first["price"],
        json!("125430.5"),
        "a decimal string stays exact"
    );
}

#[test]
fn errors_become_typed_faults() {
    let at_load = [
        ("syntax", "function (", "SyntaxError"),
        ("top-level throw", "throw new Error('boom')", "Thrown"),
    ];
    for (row, source, kind) in at_load {
        let fault = QuickJs.load(source, LIMITS).err().expect(row);
        let matched = match &fault {
            ScriptFault::Syntax { .. } => kind == "SyntaxError",
            ScriptFault::Thrown { message, .. } => kind == "Thrown" && message.contains("boom"),
            _ => false,
        };
        assert!(matched, "{row}: {fault:?}");
    }
    let mut script = load(
        "function fails() { throw new TypeError('bad bar'); }
         function throwsText() { throw 'plain'; }
         function parses() { return JSON.parse('{'); }
         function claimsMemory() { throw new Error('out of memory'); }
         var notAFunction = 3;",
    );
    let at_call = [
        ("an Error", "fails", "TypeError: bad bar"),
        ("a non-Error value", "throwsText", "\"plain\""),
        ("a syntax error inside a call", "parses", "SyntaxError"),
        (
            "an Error that only says out of memory",
            "claimsMemory",
            "Error: out of memory",
        ),
    ];
    for (row, hook, needle) in at_call {
        match script.call(hook, &Value::Null, LIMITS.fuel) {
            Err(ScriptFault::Thrown { message, .. }) => {
                assert!(message.contains(needle), "{row}: {message}");
            }
            other => panic!("{row}: {other:?}"),
        }
    }
    for hook in ["absent", "notAFunction"] {
        assert_eq!(
            script.call(hook, &Value::Null, LIMITS.fuel),
            Err(ScriptFault::MissingHook {
                hook: hook.to_owned()
            }),
            "{hook}"
        );
    }
}

/// QuickJS does not survive a refused allocation while its own objects are
/// built: a stop asked for then holds from the first line of code on.
#[test]
fn a_stop_asked_for_at_any_moment_of_a_load_is_an_answer_and_no_crash() {
    let source = "const a = []; for (let i = 0; i < 5e4; i++) a.push('x' + i); a.join('');";
    for yes_from in 0..400_u32 {
        let asked = std::cell::Cell::new(0);
        let stop = move || asked.replace(asked.get() + 1) >= yes_from;
        match QuickJs::load_until(source, LIMITS, stop) {
            Ok(_) => assert!(yes_from > 0, "a stop from the start is heard"),
            Err(fault) => assert_eq!(fault, ScriptFault::OutOfTime { measured: None }),
        }
    }
}

/// QuickJS polls once every ten thousand calls, so a stop that waited for a
/// poll would let thousands of joins run first.
#[test]
fn the_hosts_stop_check_ends_a_call_out_of_time_inside_a_builtin() {
    use std::cell::Cell;
    use std::rc::Rc;

    // Asked at each large allocation once armed; yes from the hundredth ask,
    // about ten joins in. Every join asks, so fewer joins than asks run.
    let asks = Rc::new(Cell::new(None::<u32>));
    let check = Rc::clone(&asks);
    let stop = move || {
        let asked = check.get().map(|n| n + 1);
        check.set(asked);
        asked.is_some_and(|n| n >= 100)
    };
    let source = "let joins = 0;
                  function count() { return joins; }
                  function spin() { const a = Array(1 << 16).fill('ab'); while (true) { a.join(''); joins += 1; } }";
    let mut script = QuickJs::load_until(source, LIMITS, stop).expect("loads");
    asks.set(Some(0));
    assert_eq!(
        script.call("spin", &Value::Null, LIMITS.fuel),
        Err(ScriptFault::OutOfTime { measured: None }),
        "told while inside builtins"
    );
    asks.set(None);
    let joins = script.call("count", &Value::Null, LIMITS.fuel);
    let joins = joins.expect("counts").as_u64().expect("a count");
    assert!(
        (1..100).contains(&joins),
        "{joins} joins ran before the stop"
    );
}

#[test]
fn a_fault_names_the_lines_of_the_loaded_source_its_stack_ran_through() {
    let mut script = load(
        "function outer() {\n  return inner();\n}\nfunction inner() {\n  throw new TypeError('bad');\n}",
    );
    let rows = [("a throw two calls deep", "outer", vec![5, 2])];
    for (row, hook, expected) in rows {
        let fault = script.call(hook, &Value::Null, LIMITS.fuel).expect_err(row);
        assert_eq!(fault.lines(), expected.as_slice(), "{row}: {fault:?}");
    }
    let fault = QuickJs
        .load("let a = 1;\nlet = = 2;", LIMITS)
        .err()
        .expect("syntax");
    assert!(matches!(fault, ScriptFault::Syntax { .. }), "{fault:?}");
    assert_eq!(fault.lines(), [2], "the line a syntax error stopped at");
}

/// Promise code outlives its limits, and without the promise type it ends the
/// process: the source is refused at its line and never run.
#[test]
fn a_source_that_would_make_a_promise_is_refused_at_its_line() {
    for source in [
        "import('x');",
        "async function f() {} f();",
        "(async () => { await 1; })();",
        "async function* g() { for (;;) {} } for (;;) { g().next(); }",
        "for (;;) { import({ toString() { for (;;) {} } }); }",
    ] {
        let fault = QuickJs
            .load(&format!("const a = 1;\n{source}"), LIMITS)
            .err();
        assert!(
            matches!(&fault, Some(ScriptFault::Syntax { lines, .. }) if lines == &[2]),
            "{source}: {fault:?}"
        );
    }
    assert_eq!(
        call("function f() { return 'await'; }", "f", Value::Null),
        Ok(json!("await"))
    );
}

/// Nothing is left to build code with, past the check of the source, or to
/// make a promise with.
#[test]
fn a_script_cannot_build_code_or_reach_a_promise() {
    let source = "function reach() {
        return [typeof eval, typeof Function, typeof Promise, typeof Array.fromAsync,
            typeof Atomics.waitAsync, typeof AsyncDisposableStack,
            typeof (() => {}).constructor, typeof (function* () {}).constructor,
            typeof Object.getPrototypeOf(function* () {}).constructor,
            typeof Math.max.constructor, typeof (class {}).constructor];
    }";
    assert_eq!(
        call(source, "reach", Value::Null),
        Ok(json!(vec!["undefined"; 11]))
    );
    for built in [
        "(() => {}).constructor('return 1')();",
        "(function* () {}).constructor('yield 1')().next();",
        "Object.getPrototypeOf(function* () {}).constructor('yield 1')().next();",
        "Math.max.constructor('return 1')();",
    ] {
        let fault = QuickJs.load(built, LIMITS).err();
        assert!(
            matches!(&fault, Some(ScriptFault::Thrown { message, .. }) if message.contains("TypeError")),
            "{built}: {fault:?}"
        );
    }
    // Pinned: a script cannot give the constructors back.
    let restore =
        "Object.defineProperty(Object.getPrototypeOf(() => {}), 'constructor', { value: Object });";
    assert!(QuickJs.load(restore, LIMITS).is_err());
}

/// The names `script-lint` accepts beyond the script model's are exactly the
/// engine's own globals, so the list cannot drift from the sandbox. `Proxy` is
/// the host prelude's, gone before a script's body runs.
#[test]
fn the_checker_knows_exactly_the_engines_globals() {
    let source = "function names() { return Object.getOwnPropertyNames(globalThis); }";
    let names = call(source, "names", Value::Null).expect("the engine answers");
    let mut engine: Vec<&str> = (names.as_array().expect("a list").iter())
        .filter_map(Value::as_str)
        .filter(|name| !["names", "Proxy"].contains(name))
        .collect();
    engine.sort_unstable();
    assert_eq!(engine, quantick_script_lint::JS_GLOBALS);
}
