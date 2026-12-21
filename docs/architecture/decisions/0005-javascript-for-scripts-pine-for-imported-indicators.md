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

## Addendum, 2026-12-21: alarms and strategies run on it

**Shape.** A `.js` file in the strategy library is armed like a `.pine` one, on the same trigger, runner, alarm and order path, so a JavaScript order meets the trading lock and the simulator-only rule. A script is `meta`, `params` and the hooks `onBar`, `onTimer` and `onFill`; a hook returns data (the next state, a ring or an order intent) and the host acts on it. The contract is `crates/strategy/src/quantick.d.ts`; it reserves `onOrder` and `status` for the trading locks.

**Hook limits.** Fuel 8 and a 4 MiB heap per load and per hook call (`HOOK_LIMITS`). Release build, Windows, worst of 3 runs per runaway: an empty loop stops in 0.2 ms, a counter in 1.5 ms, function calls in 1.8 ms, a sort in 4.8 ms, a growing array in 7.9 ms (memory cap), one-megabyte string copies in 11 ms, and a growing string, the slowest, in 20 ms. Fuel 1,000 had let the same loops run 18 to 190 ms; at fuel 10 the growing string took 30 ms.

**The limit.** QuickJS polls the interrupt handler once every 10,000 branches and calls, and a builtin does not poll while it runs. A runaway whose every branch calls a long builtin, such as joining a 65,536-item array, stopped only after 39 s at fuel 8. Fuel bounds work in branches, not time; closing this gap needs a shorter poll interval in the engine or the hooks off the thread that paints the chart.
