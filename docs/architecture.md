# Architecture in one page

quantick is a Cargo workspace of small crates in `crates/`. This page says
how the crates stack, how a trade reaches the chart and where tests live.
Deeper design notes are in [architecture/](architecture/).
[AGENTS.md](../AGENTS.md) says what every crate owns, and the
[glossary](glossary.md) defines the terms used here.

## The layers

Higher crates use lower ones, never the reverse. Each crate's rank is in
`RANK` in [`crates/guards/src/graph.rs`](../crates/guards/src/graph.rs). Every
dependency edge must point to a strictly lower rank, so no cycle can form; the
`guards` crate fails the build on a reverse edge or a module cycle.

Top to bottom, with examples; the table is the authority:

- **Shell** (ranks 9 and 8): `ui-egui` paints and reads input, `shell-runtime` wires it to threads and the OS.
- **Commands and window models** (7 and 6): for example `ui-model`, `control-handlers`.
- **The tab and the call types** (5): `session`, `control-wire`.
- **Charts, saved state and feeds** (4 and 3): for example `stores`, `chart`, `feed`.
- **Parts they build on** (2 and 1): for example `sim`, `indicators`, `feed-binance`.
- **Base** (0): for example `engine`, `orderbook`, `control`.

## Where a feature goes

A feature docks at a port; [what each addition costs](architecture/docking-shape.md#what-each-addition-costs)
lists the files per kind. The recipes are in
[.claude/skills/new-extension/SKILL.md](../.claude/skills/new-extension/SKILL.md);
[CONTRIBUTING.md](../CONTRIBUTING.md#your-first-change-add-an-indicator) walks
through one.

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
- `cargo run -q -p quantick-guards` checks the repository rules; `cargo test --workspace`
  does not run them.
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
- **Panics.** `[workspace.lints.clippy]` in `Cargo.toml` denies
  `unwrap_used`, `expect_used`, `panic` and `unreachable`; `clippy.toml` lets
  tests use the first three. Outside tests and test-support modules, only the
  dev-only `guards` and `test-support` crates opt out of `unwrap_used`. Some
  attributes in production files opt out of one of the other three, each with a
  `reason`. Eleven crates share `crates/engine/src/invariant.rs`; `appearance`,
  `control-local` and `workspace` keep their own. To list the attributes:
  `git grep -nE 'clippy::(expect_used|panic|unreachable)\b' -- 'crates/*/src/*.rs' ':!*_tests.rs' ':!*/tests.rs' ':!*/tests/*' ':!*test_support*' ':!crates/guards' ':!crates/test-support' | grep -v 'deny('`.
- **Dependencies of one crate.** A crate's `Cargo.toml` entries are not its
  dependency count: dev-only entries, and normal ones re-listed with a test
  feature, add lines. `cargo tree -p quantick-control-handlers --edges normal --depth 1`
  lists the real ones; at 3fa607dca that was 27, 21 of them workspace crates.
