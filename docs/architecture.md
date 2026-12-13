# Architecture in one page

quantick is a Cargo workspace of small crates in `crates/`. This page is the
newcomer's map: how the crates stack, where a new feature goes, how a trade
reaches the chart and where tests live. [AGENTS.md](../AGENTS.md) lists what
every crate owns; [development.md](development.md) covers build and checks.

## The layers

Higher crates use lower ones, never the reverse. Ranks are copied from `RANK`
in `crates/guards/src/graph.rs`; the real table is the one that can fail.

```text
rank 8  ui-egui                         the desktop window (egui painting, input)
rank 7  gateway  ui-model  cli          control listener, UI logic, headless shell
rank 6  control-handlers                what each control call does
rank 5  control-wire  session  backtest
rank 4  drawings  stores
rank 3  chart  feed  paper  strategy
rank 2  pine  sim  mcp  alerts  chart-interaction  broker-mt5
        feed-binance  feed-hyperliquid  feed-plugin
rank 1  indicators  trading  replay  sources  orderflow  workspace
        control-host  control-local  feed-mt5
rank 0  engine  orderbook  control  appearance  layers  backpressure
        operability  platform  test-support  guards
```

**The rank rule.** Every dependency edge must point to a strictly lower rank, so
no cycle can form. The `guards` crate fails the build on a reverse edge or a
module cycle.

## Where a feature goes

A feature is a new file plus one registration line, not edits spread through
`ui-egui`. The full recipe is
[.claude/skills/new-extension/SKILL.md](../.claude/skills/new-extension/SKILL.md).

- **An indicator** (script): add `crates/ui-egui/scripts/<name>.pine`, then list
  it in `crates/stores/src/script_library/catalog.rs`: one pair in
  `EMBEDDED_SCRIPTS` (line 5, e.g. `"rsi.pine"`) and one `ScriptMetadata` in
  `POPULAR_INDICATORS` (line 142).
- **An indicator** (native Rust): add a file such as
  `crates/indicators/src/native/ema.rs`, then one `pub use` and one `Native`
  entry in `NATIVES` in `crates/indicators/src/native/mod.rs` (line 77).
- **A bar type**: a file such as `crates/engine/src/bar_registry/definitions/dollar.rs`
  plus one line in `definitions/mod.rs` (`dollar => DOLLAR,`).
- **A UI surface**: a model in `crates/ui-model/src/`, a view in
  `crates/ui-egui/src/surfaces/`, one `surface_catalog!` line.

## How a trade flows

1. A feed thread (`crates/feed` and the `feed-*` venues) turns exchange
   messages into `FeedEvent` values on a channel. The type lives in
   `crates/sources/src/feed_event.rs`.
2. `crates/session/src/tab_core/drain.rs` reads the channel; a
   `FeedEvent::Live(trade)` goes to `live_trade`.
3. The `ui-egui` tab (`crates/ui-egui/src/tab/feed.rs`) hands it to the chart
   model, `ChartState::ingest_live` in `crates/chart/src/state.rs`.
4. `ChartState` pushes the trade through the engine's `BarBuilder` trait
   (`crates/engine/src/builder.rs`). The same builders serve the chart and the
   backtest.
5. Bars and marks become paint lists in `crates/appearance`, which `ui-egui`
   draws.

## Where tests live

- Unit tests sit beside the code in a sibling file, declared as
  `#[cfg(test)] #[path = "deals_tests.rs"] mod deals_tests;` (see
  `crates/engine/src/deals.rs`).
- Golden tests compare output with a stored file: fixtures such as
  `crates/engine/tests/fixtures/calendar_day_trades.csv` and
  `calendar_day_expected.csv`.
- The repository rules are tests too: `cargo run -q -p quantick-guards`, and
  `cargo test --workspace` for everything else.

## Glossary

- **Headless**: no window, network, async or wall clock, so it tests anywhere.
- **Dock**: add a feature as a new file plus one registration line.
- **Guard**: a check in `crates/guards` for a repository rule.
- **Ratchet**: a limit that may only tighten, such as a file-size cap.
- **Golden**: a test against a stored expected result for fixed input.
