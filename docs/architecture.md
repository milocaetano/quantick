# Architecture in one page

quantick is a Cargo workspace of small crates in `crates/`. This page is the
newcomer's map: how the crates stack, where a new feature goes, how a trade
reaches the chart and where tests live. Deeper design notes are in
[architecture/](architecture/). [AGENTS.md](../AGENTS.md) says what every crate
owns, and the [glossary](glossary.md) defines the terms used here.

## The layers

Higher crates use lower ones, never the reverse. This diagram is copied from
`RANK` in `crates/guards/src/graph.rs`, which is the authority.

```text
rank 9  ui-egui                         the desktop window (egui painting, input)
rank 8  shell-runtime                   the window's non-egui runtime (workers, sound, homes)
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
  `EMBEDDED_SCRIPTS` (for example `"rsi.pine"`) and one `ScriptMetadata` in
  `POPULAR_INDICATORS`.
- **An indicator** (native Rust): add a file such as
  `crates/indicators/src/native/ema.rs`, then one `pub use` and one `Native`
  entry in `NATIVES` in `crates/indicators/src/native/mod.rs`.
- **A bar type**: a file such as `crates/engine/src/bar_registry/definitions/dollar.rs`
  plus one row in the `register!` block of `definitions/mod.rs`
  (`dollar => DOLLAR,`).
- **A UI surface**: a model in `crates/ui-model/src/`, a view in
  `crates/ui-egui/src/surfaces/`, one row in `crates/ui-model/src/catalog.rs`
  (see [headless-ui.md](../.claude/skills/new-extension/references/headless-ui.md)).

## How a trade flows

1. A feed thread (`crates/feed` and the `feed-*` venues) puts `FeedEvent`
   values on a channel; the type is in `crates/sources/src/feed_event.rs`.
2. `crates/session/src/tab_core/drain.rs` reads it; `FeedEvent::Live(trade)`
   calls `live_trade`, implemented in `crates/session/src/tab/feed.rs`.
3. That goes through `ingest_live_trade_observed` and
   `ingest_live_trade_with_stages` (same file) to
   `TabMarket::execute_live_trade` (`crates/session/src/market.rs`), which runs
   the stages in the order `LiveTradePlan::stages()` gives
   (`crates/chart-interaction/src/live_trade_plan.rs`): paper account (`PaperTrade`), every pane
   (`PaneTrades`, which also feeds the alert observer and queues strategy
   closes) and strategy alarms (`StrategyEvaluation`).
4. Each pane folds the trade in `fold_pane`
   (`crates/session/src/pane_live_trade.rs`), which calls
   `PaneCore::ingest_live_trade_observed` (`crates/session/src/pane_core.rs`).
   That records order flow, calls `Series::ingest_live`
   (`crates/session/src/series.rs`) and sends each closed bar to the indicator
   worker as `IndicatorCommand::BarClosed`.
5. `Series::ingest_live` calls `ChartState::ingest_live`
   (`crates/chart/src/state.rs`), which folds the print (`fold_print` in
   `footprint_series.rs`) through the engine's `BarBuilder`
   (`crates/engine/src/builder.rs`). Chart and backtest both build bars with
   the engine's builders (`crates/backtest/src/bars.rs` uses `BUILTIN_BARS`).
6. `ui-egui` paints the bars: the candle painter is
   `crates/ui-egui/src/pane/render_registry/candles.rs`, listed in `PACKAGES`
   in `render_registry/mod.rs`.

## Where tests live

- Unit tests sit beside the code in a sibling file, declared as
  `#[cfg(test)] #[path = "deals_tests.rs"] mod deals_tests;` (see
  `crates/engine/src/deals.rs`).
- Golden tests compare output with a stored file: fixtures such as
  `crates/engine/tests/fixtures/calendar_day_trades.csv` and
  `calendar_day_expected.csv`. CI also runs the engine's integration tests,
  these goldens included, as wasm32-wasip1 modules under wasmtime.
- The repository rules are tests too: `cargo run -q -p quantick-guards`, and
  `cargo test --workspace` for everything else.
- Portability is tested, not assumed: CI checks the headless core for
  `wasm32-unknown-unknown` and runs `quantick-cli`, a shell with no UI, feed
  or network, against the goldens in `crates/cli/tests/fixtures/`.

## Counts you can check

Each count below names the command that reproduces it. A row such as
`graph.edges` is a line of `cargo run -q -p quantick-guards -- --report`;
read the number there, because it moves with every merge.

- **Size and shape.** `crate.lines.<crate>` is a crate's production lines,
  `crate.lines.total` the workspace's and `crate.lines.ui-egui_percent` the
  window crate's share. `graph.edges` and `graph.max_depth` measure the
  dependency graph between workspace crates.
- **egui-free code in `ui-egui`.** `ratchet.app-ui-free.measured` is the
  production lines there that name neither `egui` nor `eframe`: whole files,
  plus the items of files that name them rarely, with test modules left out;
  a comment does not count as naming them. The guard is
  `crates/guards/src/ui_free.rs`.
  Most of `crates/ui-egui/src` is tests: at 3fa607dca it held 560 `.rs`
  files, and 258 were production
  (`git ls-files 'crates/ui-egui/src/*.rs' | grep -vcE '/tests/|/tests\.rs$|_tests\.rs$|_tests/'`).
  The egui-free files are mostly window adapters and module wiring.
- **Panics.** `[workspace.lints.clippy]` in `Cargo.toml` denies
  `unwrap_used`, `expect_used`, `panic` and `unreachable`; `clippy.toml` lets
  tests use the first three. Outside tests and test-support modules, only the
  dev-only `guards` and `test-support` crates opt out of `unwrap_used`. At 3fa607dca, 84 attributes
  in 50 production files opted out of one of the other three, each with a
  `reason`; 13 crates keep all of theirs in an `invariant.rs` file. To list
  them:
  `git grep -nE 'clippy::(expect_used|panic|unreachable)\b' -- 'crates/*/src/*.rs' ':!*_tests.rs' ':!*/tests.rs' ':!*/tests/*' ':!*test_support*' ':!crates/guards' ':!crates/test-support' | grep -v 'deny('`.
- **Dependencies of one crate.** A crate's `Cargo.toml` entries are not its
  dependency count: dev-only entries, and normal ones re-listed with a test
  feature, add lines. `cargo tree -p quantick-control-handlers --edges normal --depth 1`
  lists the real ones; at 3fa607dca that was 27, 21 of them workspace crates.
