# ADR 0005: JavaScript for scripts, Pine for imported indicators

Status: accepted, 2026-12-21, the trader; measured at `ac475e83f`.

**Decision.** JavaScript is the scripting language for alarms, strategies, our own indicators and, later, trading locks. Pine exists only to import and run TradingView indicators. A JavaScript alarm or strategy may read an imported indicator's value as an input; its own logic is never Pine.

**Why this is written down.** JavaScript was decided on 2026-11-19, but the decision was never written into the repository. Without it, the script alarms and strategies were built on Pine: Pine was the scripting language the code already had, and nothing in the repository said otherwise. This ADR is that missing record.

**What holds it.** The `graph` guard allowlists the crates that may link `pine` (`PINE_CONSUMERS` in `crates/guards/src/graph.rs`): `chart` and `control-wire`, which run imported indicators, and `strategy` and `backtest` until the Pine alarm and strategy runtime is removed. The list only shrinks: a new consumer fails, and so does an entry whose crate no longer links `pine`.

**Until the JavaScript runtime lands.** The Pine alarm and strategy paths keep working; nothing new is built on them.

## Addendum, 2026-12-21: the runtime

**Engine.** QuickJS-NG through `rquickjs`, in `script-js`, behind the `ScriptRuntime` port in `strategy`. QuickJS is C and does not build for wasm32, so the `graph` guard lets only `shell-runtime` link it; every crate on CI's wasm32 list stays engine-free. The shell layer's dependency ceiling rose from 23 to 24 for this link.

**Measured.** Release build, Windows, one script, 100,000 calls of a small `onBar` hook that reads two decimal-string prices and returns the next state: p50 5 to 9 µs, p99 10 to 23 µs over three runs, including the JSON crossing. With fuel 1,000, a runaway loop stops in 18 ms when its body is empty, 130 ms when it increments a counter and 190 ms when it calls a function (p50 of 20 runs each). QuickJS polls for an interrupt at branches and calls, not at every step, so a fuel unit bounds work, not time: 18 to 190 µs here. A growing-array bomb under a 16 MiB cap stops in 55 to 115 ms. Loading a script takes about 0.4 ms.

**Consequence.** The order path's 50 µs budget holds. A host picks fuel for the heaviest loop it will tolerate; the stop time scales with fuel.
