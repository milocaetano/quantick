# ADR 0005: JavaScript is the only script language

Status: accepted, 2026-12-21, the trader; measured at `ac475e83f`. Amended 2026-12-22, the trader: Pine is removed.

**Decision.** JavaScript is the scripting language for indicators, alarms, strategies and, later, trading locks. Loading or saving a `.pine` file is refused, and a saved chart that names one shows an error slot saying so.

**Why this is written down.** JavaScript was decided on 2026-11-19, but the decision was never written into the repository. Without it, the script alarms and strategies were built on Pine: Pine was the scripting language the code already had, and nothing in the repository said otherwise. This ADR is that missing record.

## Addendum, 2026-12-21: the runtime

**Engine.** QuickJS-NG through `rquickjs`, in `script-js`, behind the `ScriptRuntime` port in `strategy`. QuickJS is C and does not build for wasm32, so the `graph` guard lets only `shell-runtime` link it; every crate on CI's wasm32 list stays engine-free. The shell layer's dependency ceiling rose from 23 to 24 for this link.

**Measured.** Release build, Windows, one script, 100,000 calls of a small `onBar` hook that reads two decimal-string prices and returns the next state: p50 5 to 9 µs, p99 10 to 23 µs over three runs, including the JSON crossing. With fuel 1,000, a runaway loop stops in 18 ms when its body is empty, 130 ms when it increments a counter and 190 ms when it calls a function (p50 of 20 runs each). QuickJS polls for an interrupt at branches and calls, not at every step, so a fuel unit bounds work, not time: 18 to 190 µs here. A growing-array bomb under a 16 MiB cap stops in 55 to 115 ms. Loading a script takes about 0.4 ms.

**Consequence.** The order path's 50 µs budget holds. A host picks fuel for the heaviest loop it will tolerate; the stop time scales with fuel.

## Addendum, 2026-12-21: alarms and strategies run on it

**Shape.** A `.js` file in the strategy library is armed on the kernel's trigger, runner, alarm and order path, so a JavaScript order meets the trading lock and the simulator-only rule. A script is `meta`, `params` and the hooks `onBar`, `onTimer` and `onFill`; a hook returns data (the next state, a ring or an order intent) and the host acts on it. The contract was `crates/strategy/src/quantick.d.ts`, now `crates/indicators/src/quantick.d.ts`; it reserved `onOrder` and `status` for the trading locks.

**Hook limits.** Fuel 8 and a 4 MiB heap per load and per hook call (`HOOK_LIMITS`). Release build, Windows, worst of 3 runs per runaway: an empty loop stops in 0.2 ms, a counter in 1.5 ms, function calls in 1.8 ms, a sort in 4.8 ms, a growing array in 7.9 ms (memory cap), one-megabyte string copies in 11 ms, and a growing string, the slowest, in 20 ms. Fuel 1,000 had let the same loops run 18 to 190 ms; at fuel 10 the growing string took 30 ms.

**The limit.** QuickJS polls the interrupt handler once every 10,000 branches and calls, and a builtin does not poll while it runs. A runaway whose every branch calls a long builtin, such as joining a 65,536-item array, stopped only after 39 s at fuel 8. Fuel bounds work in branches, not time; closing this gap needs a shorter poll interval in the engine or the hooks off the thread that paints the chart.

## Addendum, 2026-12-21: a deadline on every load and hook call

**Choice.** Each loaded script runs on its own thread, owned by `shell-runtime`, and a load or hook call that spends 20 ms of its thread's CPU time answers `OutOfTime` (`JS_OUT_OF_TIME`) and disarms the script. The engine's interrupt handler also asks a stop check from the host, and the engine's allocator refuses every allocation larger than one arena chunk once it says yes, so an abandoned thread ends at its next poll or large allocation: the join loop ends within one join, not 4.5 s of joins later in a debug build.

**Why not a shorter poll interval.** Fuel counts polls. The join loop polls about once per join, so stopping it in 20 ms by fuel would leave a hook about 40 branches, far below the 80,000 a hook walking 500 bars needs. And no poll interval reaches inside one builtin: `'a'.repeat(1 << 20).indexOf('a'.repeat(1 << 19) + 'b')` fits the 4 MiB heap and runs for minutes in one call. Patching QuickJS would also be a lasting fork. A deadline bounds every case with no change to the engine.

**What stays deterministic.** `strategy` reads no clock; the deadline lives in the shell. A script that finishes well inside its fuel gives the same results as before. Only a runaway's fault, out of fuel or out of time, may depend on the machine. The deadline counts CPU time, so a busy machine's preemption does not disarm a well-behaved script; a thread the OS leaves without a core for 5 s of wall time ends labelled `JS_HOST`, never silently. At most four abandoned threads may still be inside a builtin before a new load is refused.

**Measured.** Release build, Windows, a machine busy with other builds, through `script_runtime()`: the join loop stops in 20.4 to 20.9 ms (it ran 39 to 50 s), the one long search in 20.6 ms, and every other runaway in 20.6 ms or less. A small hook call costs 13 to 16 µs p50, the thread crossing included (5 to 9 µs before).

## Addendum, 2026-12-21: our own indicators

**Shape.** A `.js` file in the indicator library is an indicator: `meta.kind` is `"indicator"`, `meta.plots` names its plots, each scalar `params` value becomes an input, and `onBar` returns the next state and a value per plot. It draws through the same plot columns as a Pine indicator. The contract is `crates/indicators/src/quantick.d.ts`.

**The port moved.** `chart` cannot link `strategy` (same rank), so the `ScriptRuntime` port and its contract moved to `indicators`; `strategy` re-exports it. The port is `Sync`, so the shell lends one engine to the indicator thread.

**Warmup.** One hook call runs `onBar` over up to 64 bars inside the engine. A batch that faults is run again one bar per call on a fresh load, so a heavy script never misses the deadline only for being batched. The state crosses through JSON after every bar either way, so both give the same rows. Release build, Windows, a JavaScript EMA, through `script_runtime()`: 10,000 bars warm up in 145 ms (14.5 µs a bar) on the indicator thread, against 367 ms at one call a bar; a batch of 64 takes about 1 ms of its 20 ms deadline.

## Addendum, 2026-12-21: one Pine-style body

**Shape.** Indicators, alarms and strategies are one kind of script, with Pine's model in plain JavaScript: a body the host runs once per closed bar, opened by `indicator()` or `strategy()`, with `input.*`, the series `close[0]`, `close[1]` and so on, `state`, `plot`, `alert` and a pure `ta` prelude. It replaces `meta`, `params` and the `onBar`, `onTimer` and `onFill` hooks, the shapes the two addenda above describe. An alarm is any script armed on the alarm form; in a `strategy()`, an alert's side is the entry intent. One host, `crates/indicators/src/javascript.rs`, runs it for the chart and for `strategy`; the contract is `crates/indicators/src/quantick.d.ts`. There is no Pine parser, transpiler or runtime in it.

**Series in the heap.** The prelude keeps a 500-bar window of each series inside the engine and each call pushes only its new bars, so depth costs nothing per call and every bar carries `poc`. The host keeps a copy and resends it after a fresh load.

**Fuel per bar, lines in faults.** A call now names its own fuel, 8 per bar it runs, so one bar has the hook budget above whether it is batched or not. A throw or a syntax error carries the lines its stack ran through, and the host reports the trader's: `JS_THROWN line 3: ...`. A runaway names no line: QuickJS saves a frame's place only at calls and throws, so the poll that stops a loop reads the first line of the function around it, and a deadline miss is answered from another thread.

## Addendum, 2026-12-22: a deadline per bar

A call given n bars' fuel now gets n deadlines, at most 200 ms. One 20 ms for a whole call faulted healthy scripts on slow machines: after a fault, the reload call resends the 500-bar window and runs 64 bars, 6.9 ms on a fast idle machine, past 20 ms on a busy laptop. Only indicator warmup batches, on the indicator thread, get more than two; alarms and strategies run one bar a call. `JS_OUT_OF_TIME` now names the CPU time spent and the limit.

## Addendum, 2026-12-27: `lock()`, a script asked about one order

**Shape.** `lock(title, { bars: { "1m": 5 } }, (ask) => answer)` is loaded like the other scripts but runs over no bars: the host asks it about one order and it answers nothing, `{ warn }`, `{ trim, reason }` or `{ refuse }`. `crates/indicators/src/javascript/lock.rs` runs it; nothing in the app asks one yet.

**No memory by a fresh engine.** Each question runs on an engine that ran nothing before, loaded ahead when the last answer is in. Freezing the engine's objects instead would leave roads open, such as a script's own top-level code. The cost is one load a question, off the order's path.

**Unknown facts.** A fact the host does not know is `{ unknown: "why" }`, and reading anything else from it throws, so a script that forgets to check faults instead of letting the order go.

## Addendum, 2026-12-27: one stuck script stops no other

**What cannot be ended.** A builtin that neither polls nor allocates, such as a long search, runs on after the script was given up: on its own thread, on one core, until it is done or the process ends. Some never are done.

**Bounded by text.** This replaces the count of four threads above. A text with such a thread is not loaded again until the thread ends; the others are. Once four different texts are stuck, no script is loaded. Watched locks are counted apart from every other script. A load waits up to 200 ms first, since most threads told to stop end within a millisecond. Only loads are refused, so four is no cap on the threads: every script already loaded can still add one, and the 16 watched locks, asked at the same time, up to 16. None adds a second while its first runs.

**30 ms for all the locks of one order.** They are asked at the same time, each on its own thread; what is not answered 30 ms after the question began is dropped and reads `JS_LATE`, never as nothing to say. Measured with `measure_a_whole_question` on six logical cores of a Core i5-12400F, development build, below normal priority, one busy thread per core:

| Locks, bars each | Questions | Median | Worst | Past 30 ms |
|---|---|---|---|---|
| 1, 5 | 1,115 | 0.6 ms | 28.8 ms | 0 |
| 4, 5 | 304 | 0.9 ms | 20.4 ms | 0 |
| 16, 5 | 77 | 2.3 ms | 19.2 ms | 0 |
| 16, 100 | 52 | 14 ms | 28.1 ms | 0 |
| 4, 500 | 177 | 21 ms | 36.7 ms | 11 |

With nothing else running, 16 locks of 500 bars take 42 ms, so they never fit. A shorter limit would drop healthy answers: waiting for a core alone costs up to 28 ms. Loading the engines for the next question takes 2 ms a lock, and about 25 ms on the busy cores.

## Addendum, 2026-12-28: a lock script can count

**Where it is asked.** After the trading lock let an order go, and before the order leaves: on the simulator, live or on a recording, and since 2026-12-30 (the owner's yes of 2026-12-29) on demo and real accounts. The strictest answer stands, and a trim goes through the trading lock again. The close and flatten calls, a cancel, a tighter stop and the kill switch do not reach the question, so nothing of a script can delay them. What grows is the trading lock's measure: an exit is not asked about, and one still resting once the position it reduced is gone is asked about then, and cancelled if refused. A stop of the position is asked about whenever it moves away, within a profit too, where the trading lock's own rules are not.

**No answer refuses.** A lock that is late, broken, stuck, missing or answers nonsense refuses a new entry and leaves a loosened stop where it was, naming itself and the way back. The order path waits at most the 30 ms above, for all locks together.

**Loosening waits, as the trading lock's does.** Counting starts at once. Ending it, a new text or new inputs start with the next session date once the day has a trade, a lock or an open position; what an agent changes always does, unless it is a tighter input. The list in force is kept in `watched-locks.toml`, so a restart changes nothing.

**Grant.** Switching it asks for the script grant, as watching does, since it only ever holds orders back. On a demo or real account it needs no grant of its own, for the same reason.

**Record.** `lock-decisions.jsonl` keeps each question, what every lock read and said, and what became of the order; each script text stands in it once. Two files of 4 MiB at most.

**What an order costs.** Placing one on the simulator with 0, 1, 4 and 16 counting locks takes 0.02, 0.6, 0.9 and 2.0 ms in the median when they read no bars, and 0.03, 1.1, 1.9 and 5.3 ms when each reads fifty; the worst of 1,600 took 7.2 ms (`what_an_order_costs`, development build, Core i5-12400F).
