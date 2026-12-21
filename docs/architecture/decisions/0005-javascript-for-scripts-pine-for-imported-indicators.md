# ADR 0005: JavaScript for scripts, Pine for imported indicators

Status: accepted, 2026-12-21, the trader; measured at `ac475e83f`.

**Decision.** JavaScript is the scripting language for alarms, strategies, our own indicators and, later, trading locks. Pine exists only to import and run TradingView indicators. A JavaScript alarm or strategy may read an imported indicator's value as an input; its own logic is never Pine.

**Why this is written down.** JavaScript was decided on 2026-11-19, but the decision was never written into the repository. Without it, the script alarms and strategies were built on Pine: Pine was the scripting language the code already had, and nothing in the repository said otherwise. This ADR is that missing record.

**What holds it.** The `graph` guard allowlists the crates that may link `pine` (`PINE_CONSUMERS` in `crates/guards/src/graph.rs`): `chart` and `control-wire`, which run imported indicators, and `strategy` and `backtest` until the Pine alarm and strategy runtime is removed. The list only shrinks: a new consumer fails, and so does an entry whose crate no longer links `pine`.

**Until the JavaScript runtime lands.** The Pine alarm and strategy paths keep working; nothing new is built on them.
