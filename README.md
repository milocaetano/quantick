<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="logo/logo-dark.png">
    <img src="logo/logo.png" alt="quantick" width="360">
  </picture>
</p>

<h2 align="center">Watch aggression hit the book, print by print.</h2>

<p align="center">
  Liquidity heatmap, aggression bubbles and footprint on tick, volume and imbalance bars.<br>
  Paper-trade and backtest on the same bars you read live, on one deterministic Rust engine.<br>
  <sub>Open-source desktop order-flow platform · MIT · local · no account, no API key</sub>
</p>

<p align="center">
  <a href="https://github.com/milocaetano/quantick/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/milocaetano/quantick/ci.yml?branch=main&style=flat-square&label=CI" alt="CI"></a>
  <img src="https://img.shields.io/badge/license-MIT-12C68C?style=flat-square" alt="MIT license">
  <img src="https://img.shields.io/badge/Windows%20%7C%20Linux-30363d?style=flat-square" alt="Windows and Linux">
</p>

<p align="center">
  <a href="img/orderflow-tape-heatmap.png"><img src="img/orderflow-live.gif" alt="Live BTCUSDT order flow in quantick: tick bars and the tape walk through the L2 liquidity heatmap while green buy and red sell aggression bubbles, sized by volume, print on the book" width="100%"></a>
</p>

> **Status:** in active development and used daily on crypto and Brazilian (B3) futures. APIs still change. **Orders are paper by default**; routing to a MetaTrader 5 account exists but is off until enabled in configuration.

## What it is

Quantick is a desktop program for reading order flow: who traded, at what price, and how the resting orders in the book reacted. It runs on your machine, reads public market data, and keeps what it saves in local files.

- **Bars that measure activity, not the clock.** A 1-minute bar at the open and one at lunch can hold fifty times different trading. Tick, deal, volume, dollar, imbalance and Renko bars close on activity, so delta stays comparable bar to bar (Ané & Geman, 2000; López de Prado, *Advances in Financial Machine Learning*). Time bars from seconds to monthly are there too.
- **Order flow in the book.** The [L2 liquidity heatmap](docs/liquidity-map.md) shows resting depth over time. Aggression bubbles mark the prints that hit it, sized by volume, and the footprint splits each bar by price into buy and sell volume. A tape lists the prints as they arrive.
- **Replay.** [Market replay](docs/market-replay.md) plays a recorded session back print by print at up to 50x. Replay is a data source like a live venue, so the chart does not know the difference.
- **Indicators in Pine.** Scripts in a [Pine v5 dialect](docs/pine-dialect.md) run on the activity bars; 31 ship with the app and you can drop in your own `.pine` files. Drawings, workspaces and themes round out the chart.
- **Paper trading and backtest.** A simulated account places, brackets and cancels orders against the live or replayed tape and journals every close. The backtest harness reads recorded sessions and reports performance from the same fill logic.
- **MetaTrader 5.** A bridge expert advisor feeds B3 and other MT5 instruments in; routing real orders exists but stays off until you enable it.
- **Drivable by an agent.** A local MCP server lets Claude Code, Codex or any MCP client read the chart, and act on it only at the permission level you grant: [crates/mcp/README.md](crates/mcp/README.md).

What you see is what you backtest: the chart, the paper account and the backtest share one deterministic engine and one order and fill core, so there is no second bar builder to drift.

| Source | Trades | L2 depth | Account needed |
| --- | --- | --- | --- |
| Binance spot and USD-M perpetuals | yes | spot only | no, public data |
| Hyperliquid perpetuals | yes | up to 20 levels | no, public data |
| MetaTrader 5 (for example B3 mini index and mini dollar) | yes | DOM | a broker account and a Windows terminal running the bridge EA |

Feeds and symbols are configuration, not code: [`crates/ui-egui/config/feeds.toml`](crates/ui-egui/config/feeds.toml).

## A first session

1. Run the app (below). It opens on the public Binance `BTCUSDT` feed.
2. The heatmap and bubbles are off by default; turn them on from the chart toolbar. The heatmap needs a source that streams depth.
3. Add an indicator from the **INDICATORS** toolbar menu. The shipped scripts are adx, atr, bollinger_bands, cci, cmf, copilot, cvd, delta_histogram, donchian_channels, ema, exhaustion_reversal, force_bar, hma, keltner_channels, macd, mfi, momentum, obv, range_box, renko_poc_flip, rma, roc, rsi, sma, stochastic, stochastic_rsi, vwap_cumulative, vwma, williams_r, wma and zigzag, all in [`crates/ui-egui/scripts`](crates/ui-egui/scripts).
4. Open **File → Market Replay…** (`Ctrl+R`), pick a folder of recorded sessions and press **Play session** to watch one build print by print.
5. The Trading panel places simulated orders. Every close is journaled to a local folder, and the report window reads that journal back.

### Words you will meet

| Term | Meaning here |
| --- | --- |
| Aggression | A trade that crosses the spread: a market buy lifting the ask or a market sell hitting the bid. |
| Delta | Buy volume minus sell volume over a bar. |
| Footprint | A bar split by price level into the buy and sell volume traded at each. |
| L2 depth, DOM | The resting orders at each price level on both sides of the book. |
| Tape | The list of individual trades in arrival order. |
| Imbalance bar | A bar that closes when the running sum of signed trades (+1 per buy, −1 per sell, or signed volume or dollars) grows past a threshold, so one-sided aggression closes bars quickly. |
| Source | Anything that delivers trades to the chart: a live venue or a replayed recording. |

## Quick start

Install [rustup](https://rustup.rs/); `rust-toolchain.toml` pins the compiler and rustup fetches it on the first cargo command. Prebuilt Windows binaries appear only as draft releases until a maintainer publishes one; otherwise you build from source in one command.

```sh
git clone https://github.com/milocaetano/quantick.git
cd quantick
cargo run --release -p quantick-ui-egui
```

A native window (it needs a graphical display) opens on Binance's public `BTCUSDT` feed. The heatmap and bubbles are off by default: turn them on from the chart toolbar. CI builds and tests Linux and Windows; macOS is untested.

To open elsewhere, set `QUANTICK_DEFAULT_FEED` and `QUANTICK_DEFAULT_SYMBOL` (for example `hyperliquid` and `BTC`). For your own catalog, point `QUANTICK_CONFIG` at a TOML file or put `quantick.toml` in the working directory; it replaces the built-in catalog, so start from a copy of `feeds.toml`, which also documents the MetaTrader 5 bridge, L2 options and logging.

To connect an agent: `cargo build --release -p quantick-mcp`, then `target/release/quantick-mcp setup --client claude` (or `codex`) prints the registration command; enable **Tools → Local agent access** in the app.

## How it is built

Quantick is a Cargo workspace of 43 small crates in [`crates/`](crates/). The rule that shapes everything: **higher crates use lower ones, never the reverse**, and every crate sits at a rank. The one-page [architecture](docs/architecture.md) has the full rank diagram; in short:

```text
ui-egui          the desktop window: egui painting and input
shell-runtime    what the window needs that is not painting: worker threads, sound, file dialogs, the wall clock
gateway, ui-model, cli
control-handlers what each control-plane call does, over ports the window implements
session, backtest, control-wire, stores, drawings, chart, feed, paper, strategy
sim, pine, mcp, alerts, feed-binance, feed-hyperliquid, broker-mt5 ...
engine, orderbook, orderflow, indicators, trading, replay, sources, workspace ...
```

- **A headless core.** Most crates below `ui-egui` are headless: no window, network, async or wall clock. The feed crates, `broker-mt5`, `gateway`, `platform` and `shell-runtime` are the exceptions that own threads, sockets and the OS. The [`engine`](crates/engine) crate takes raw trades in and gives alternative bars out; the same trades always give the same bars, which is what the golden tests check. [`session`](crates/session) holds one tab's decisions, and [`paper`](crates/paper) and [`sim`](crates/sim) hold the simulated money path.
- **One shell layer.** `ui-egui` paints and reads input. Thread spawns, file dialogs, sound and the folders your files live in sit in [`shell-runtime`](crates/shell-runtime), so the painting crate stays the thin part. [ADR 0001](docs/architecture/decisions/0001-shell-layer-and-painter-extraction.md) says why.
- **Replay is a source, not a mode.** Replay, Binance, Hyperliquid and MetaTrader all deliver `FeedEvent` values on one channel. The window asks a source what it can do (trades, depth, history) and never asks whether it is a replay.
- **The control plane.** Every action a trader can take has a named call with a readable result. The desktop window, the headless [`cli`](crates/cli) and the [MCP adapter](crates/mcp/README.md) all go through the same handlers, so an agent and a hand use the same path.
- **Guards.** The [`guards`](crates/guards) crate fails the build on a dependency that points up the ranks, a module cycle, a file over its size ceiling and similar structural rules. `cargo run -p quantick-guards` runs them; CONTRIBUTING lists the rest of the checks.

The design rules every change must keep (determinism, one engine for chart, backtest and bot, data honesty, local-only) are in [CLAUDE.md](CLAUDE.md#non-negotiable-design-rules).

Outside `crates/`: [`bridge/mt5`](bridge/mt5) is the MetaTrader 5 expert advisor and its Python side, [`plugins`](plugins) holds provider plugins, [`schemas/control`](schemas/control) the published control-plane schemas, [`fuzz`](fuzz) the parser and decoder fuzz targets, and [`tools`](tools) the CI and capture helpers.

## How a trade travels

1. A feed thread (`feed` and the `feed-*` venue crates) puts `FeedEvent` values on a channel.
2. The tab's session (`session`) drains that channel and hands each trade to the paper account, every pane and the strategy alarms, in a fixed order.
3. Each pane folds the trade into its series through `chart`, which asks the `engine` bar builder whether a bar closed. A closed bar goes to the indicator worker.
4. `ui-egui` paints the bars, the footprint and the heatmap from that state.

The backtest builds its bars with the same engine builders, which is why a backtest bar and a chart bar are the same bar. The step-by-step version, with file names, is in [docs/architecture.md](docs/architecture.md#how-a-trade-flows).

## The crates

| Group | Crates | What they own |
| --- | --- | --- |
| Bars and order flow | [`engine`](crates/engine), [`orderbook`](crates/orderbook), [`orderflow`](crates/orderflow), [`indicators`](crates/indicators) | Raw trades in, alternative bars out; local book state; liquidity history and the heatmap projections; the indicator runtime |
| Scripting | [`pine`](crates/pine) | The Pine v5 subset frontend |
| Chart | [`chart`](crates/chart), [`chart-interaction`](crates/chart-interaction), [`drawings`](crates/drawings), [`layers`](crates/layers), [`alerts`](crates/alerts), [`appearance`](crates/appearance) | Bar state and geometry; interaction state; drawings; layer visibility; price alerts; themes |
| Trading | [`trading`](crates/trading), [`sim`](crates/sim), [`paper`](crates/paper), [`strategy`](crates/strategy), [`backtest`](crates/backtest), [`broker-mt5`](crates/broker-mt5) | The order vocabulary and venue port; the deterministic simulator; the paper account; the strategy kernel; the backtest harness; MetaTrader 5 execution |
| Data sources | [`feed`](crates/feed), [`feed-binance`](crates/feed-binance), [`feed-hyperliquid`](crates/feed-hyperliquid), [`feed-mt5`](crates/feed-mt5), [`feed-plugin`](crates/feed-plugin), [`sources`](crates/sources), [`replay`](crates/replay) | The feed host and venue adapters; provider plugins; what a source can do; recorded sessions |
| State | [`session`](crates/session), [`workspace`](crates/workspace), [`stores`](crates/stores) | One tab's decisions; workspace documents; versioned local stores |
| Control plane | [`control`](crates/control), [`control-wire`](crates/control-wire), [`control-host`](crates/control-host), [`control-handlers`](crates/control-handlers), [`control-local`](crates/control-local), [`gateway`](crates/gateway), [`mcp`](crates/mcp), [`operability`](crates/operability) | Contracts, wire shapes, admission and journal, handlers, local transport, the loopback listener, the MCP adapter, and the list of every supported behaviour |
| Shell | [`ui-model`](crates/ui-model), [`ui-egui`](crates/ui-egui), [`shell-runtime`](crates/shell-runtime), [`platform`](crates/platform), [`cli`](crates/cli), [`backpressure`](crates/backpressure) | Headless UI models; the window; its runtime; OS calls; the command line; bounded worker queues |
| Repository | [`guards`](crates/guards), [`test-support`](crates/test-support) | Structural checks; shared test helpers |

## Configuration

- `QUANTICK_CONFIG` points at a TOML file that replaces the built-in feed catalogue; without it the app reads `quantick.toml` in the working directory, then the built-in [`feeds.toml`](crates/ui-egui/config/feeds.toml).
- `QUANTICK_DEFAULT_FEED` and `QUANTICK_DEFAULT_SYMBOL` choose where the window opens.
- `QUANTICK_INDICATORS_DIR` is where your own `.pine` scripts live (default `./indicators`).
- Presets for bubbles and the footprint are in [`config/`](config/README.md). Stores are versioned local files; the app never writes your hand-edited `quantick.toml`.
- A second family of `QUANTICK_*` variables exists only in harness builds, for scripted captures. A harness build's `quantick-app --dump-hook-registry` lists them, and a default build reads only the documented operator settings.

## Build, run and test

Install [rustup](https://rustup.rs/). `rust-toolchain.toml` pins the compiler (1.98.0) and rustup fetches it on the first cargo command.

```sh
cargo build --workspace
cargo test --workspace
cargo run --release -p quantick-ui-egui     # the desktop app
```

The other binaries are `quantick-cli` (bars, a replayed session and a control-plane read with no window), `quantick-backtest` (recorded sessions in, performance out) and `quantick-mcp` (the agent adapter). CI builds and tests Linux and Windows. [CONTRIBUTING.md](CONTRIBUTING.md) lists the full check set to run before a commit: formatting, clippy with warnings denied, the guards and the tests.

## Testing

- **Engine code is test-first.** Fixture trades go in, expected bars are stored beside them, and the builder is changed until they match. Those golden files live in each crate's `tests/fixtures/`; the engine's are under [`crates/engine/tests`](crates/engine/tests).
- **Unit tests sit beside the code** in a sibling `*_tests.rs` file; larger flows are integration tests in a crate's `tests/` folder.
- **The command line has goldens too.** `quantick-cli` output for fixed sessions is compared with stored files in `crates/cli/tests/fixtures/`.
- **Parsers and decoders are fuzzed.** [`fuzz/`](fuzz/README.md) holds `cargo-fuzz` targets for the Pine parser and the Binance, Hyperliquid and MetaTrader decoders.
- **Structure is tested too.** The [`guards`](crates/guards) crate checks dependency direction, module cycles, file sizes and similar rules on every pull request.

## Where to start reading the code

1. [`docs/architecture.md`](docs/architecture.md): the crate map, where a new indicator, bar type or UI surface goes, and how one trade travels from a feed thread to a painted bar.
2. [`crates/engine/src/lib.rs`](crates/engine/src/lib.rs) and `bar_registry/`: the bar builders. Start here to see what a bar is.
3. [`crates/session`](crates/session): how a tab drains a feed, folds trades into panes and reads history.
4. [`crates/ui-egui/src`](crates/ui-egui/src): the window, `pane/` for the chart and `surfaces/` for the panels.
5. [`docs/glossary.md`](docs/glossary.md) for the terms, and [`docs/README.md`](docs/README.md) for the rest of the documentation.

## Documentation

| For | Read |
| --- | --- |
| The layers and where a feature goes | [docs/architecture.md](docs/architecture.md) |
| Why the structure is the way it is | [Architecture decision records](docs/architecture/decisions/) |
| Terms | [docs/glossary.md](docs/glossary.md) |
| Replay, the heatmap, Pine | [market-replay](docs/market-replay.md), [liquidity-map](docs/liquidity-map.md), [pine-dialect](docs/pine-dialect.md) |
| Paper trading | [docs/ux/paper-trading.md](docs/ux/paper-trading.md) |
| The control plane and agent access | [docs/control-plane/](docs/control-plane/), [crates/mcp/README.md](crates/mcp/README.md) |
| The MetaTrader 5 bridge | [bridge/mt5/README.md](bridge/mt5/README.md) |
| Everything else | [docs/README.md](docs/README.md) |

## What an agent can and cannot do

An agent connects through `quantick-mcp --profile <profile>`. The profile is a ceiling: the window intersects it with the scopes the trader ticked under **Tools → Local agent access**, and a tick is never implied. Each tier holds everything below it.

| Profile | Adds | MCP tools |
| --- | --- | --- |
| `observer` (default) | Reads bars, layout, scene, health and the event journal | `quantick_describe`, `quantick_get_snapshot`, `quantick_get_chart_window`, `quantick_get_scene`, `quantick_get_diagnostics`, `quantick_read_events`, `quantick_wait_for_change`, `quantick_search_capabilities`, `quantick_invoke` |
| `analyst` | Private reads: paper account, the trader's own labels, notes and scripts, logs, evidence bundles, screenshots. Still read-only | + `quantick_capture_evidence`, `quantick_capture_chart` |
| `annotator` | Labels, arrows, zones and the other drawings; notifications; Pine scripts | + `quantick_annotate`, `quantick_remove_annotation`, `quantick_notify`, `quantick_attach_script`, `quantick_detach_script` |
| `cockpit` | Layout, alerts, feed reconnect; recovery, alert deletion and indicators only with their own flag and tick | same tools; the rest through `quantick_invoke` |
| `trader` | `trade.*`: place, bracket and cancel orders | none: no connection can hold it |

An agent cannot:

- place an order. Nothing grants `trader`: the access panel does not offer it, its `trade` permission is denied by default, and `quantick-mcp` never asks for it.
- start Quantick. `quantick_describe` lists the running instances, or none with a next step.
- arm a drawing tool, the brush included, so its next click is the trader's ([issue 401](https://github.com/milocaetano/quantick/issues/401)).

Every capability the app registers, 240 of them with 20 that need `trade`, is listed by `quantick_describe` with its input and output schema. The UI behaviour matrix maps each of the 223 behaviours a trader can reach to its capability; 20 have none, each with a recorded reason (4 `authority`, 6 `ui_only_by_decision`, 10 pending in issue 401). Both are rendered on demand ([how](docs/control-plane/README.md#on-demand-outputs)), and tests fail when the registry and the table disagree. The contract is [docs/control-plane/control-contract.md](docs/control-plane/control-contract.md).

## Contributing

Start at [CONTRIBUTING.md](CONTRIBUTING.md): build, checks, branches and commits. Most changes here are written by AI agents for one maintainer; [AGENTS.md](AGENTS.md) and [docs/agentic-development.md](docs/agentic-development.md) describe that process, and you do not need them to send a PR.

## Paper by default, local only

Orders fill against a simulated paper account unless you enable `[broker.metatrader]` (`enabled = false` by default). A real account is then armed only by holding its row in the Trading panel for about a second, and every route disarms on restart, a lost link, a terminal logged into another account, or a chart whose source cannot route orders. Agents cannot place broker orders unless `allow_agent_orders` is set, and today cannot place any order at all: that needs the `trader` profile, which nothing grants (the access panel does not offer it and the MCP adapter never requests it). quantick runs on your machine and keeps your data in local files.

Not yet built: depth replay for the heatmap, routing to other brokers, Python bindings and a C API.

## License

MIT, provided as is, without warranty. Nothing here is financial advice.

Bookmap, ATAS, Sierra Chart, NinjaTrader, Quantower and MetaTrader are trademarks of their owners; quantick is not affiliated with them.
