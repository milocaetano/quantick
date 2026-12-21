use quantick_strategy::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};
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
    load(source).call(hook, &input)
}

#[test]
fn a_runaway_loop_is_stopped_by_fuel_and_cannot_catch_it() {
    let source = "function spin() { while (true) {} }
                  function hide() { try { while (true) {} } catch (e) { return 'caught'; } }
                  function ok() { return 1; }";
    let mut script = load(source);
    for hook in ["spin", "hide"] {
        assert_eq!(
            script.call(hook, &Value::Null),
            Err(ScriptFault::OutOfFuel),
            "{hook}"
        );
    }
    assert_eq!(
        script.call("ok", &Value::Null),
        Ok(json!(1)),
        "the next call gets its fuel back"
    );
    assert_eq!(
        QuickJs.load("while (true) {}", LIMITS).err(),
        Some(ScriptFault::OutOfFuel),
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
            script.call("bomb", &Value::Null),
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
        again.call("onBar", &input),
        Ok(first.clone()),
        "a second load"
    );
    assert_eq!(
        again.call("onBar", &input),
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
            ScriptFault::Thrown { message } => kind == "Thrown" && message.contains("boom"),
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
        match script.call(hook, &Value::Null) {
            Err(ScriptFault::Thrown { message }) => {
                assert!(message.contains(needle), "{row}: {message}");
            }
            other => panic!("{row}: {other:?}"),
        }
    }
    for hook in ["absent", "notAFunction"] {
        assert_eq!(
            script.call(hook, &Value::Null),
            Err(ScriptFault::MissingHook {
                hook: hook.to_owned()
            }),
            "{hook}"
        );
    }
}

/// The worst stop of a runaway under the hook limits the host uses, for ADR
/// 0005's record. Timing, not behaviour: run on a release build with
/// `cargo test --release -p quantick-script-js -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement; prints its numbers"]
fn measure_the_worst_runaway_stop_under_the_hook_limits() {
    use quantick_strategy::script::HOOK_LIMITS;
    let bodies = [
        ("empty loop", "while (true) {}"),
        ("counter", "let n = 0; while (true) { n += 1; }"),
        (
            "function calls",
            "const f = (x) => x + 1; let n = 0; while (true) { n = f(n); }",
        ),
        (
            "string growth",
            "let s = ''; while (true) { s += 'x'; if (s.length > 4096) s = ''; }",
        ),
        (
            "array growth",
            "const a = []; while (true) { a.push({ n: a.length }); }",
        ),
        (
            "sort",
            "const a = []; for (let i = 0; i < 20000; i++) a.push((i * 7919) % 10007); while (true) { a.slice().sort((x, y) => x - y); }",
        ),
        (
            "regexp",
            "const r = /(a+)+b/; while (true) { r.test('aaaaaaaaaaaaaaaaaaaaaaaaaaaa'); }",
        ),
        (
            "one megabyte copies",
            "const s = 'x'.repeat(1 << 20); let n = 0; while (true) { n += (s + n).length; }",
        ),
        (
            "joins of 65,536 items",
            "const a = Array(1 << 16).fill('ab'); while (true) { a.join(''); }",
        ),
        (
            "deep regexp",
            "const r = /(a|a)*b/; const s = 'a'.repeat(28); while (true) { r.test(s); }",
        ),
    ];
    for (row, body) in bodies {
        let source = format!("function spin() {{ {body} }}");
        let mut script = QuickJs.load(&source, HOOK_LIMITS).expect(row);
        let mut times: Vec<u128> = (0..3)
            .map(|_| {
                let start = std::time::Instant::now();
                let fault = script.call("spin", &Value::Null);
                assert!(fault.is_err(), "{row}");
                start.elapsed().as_micros()
            })
            .collect();
        times.sort_unstable();
        let fault = script.call("spin", &Value::Null).err();
        println!(
            "{row}: p50 {} us, max {} us, {fault:?}",
            times[times.len() / 2],
            times[times.len() - 1]
        );
    }
}
