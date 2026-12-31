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
  <sub>Open-source desktop order-flow platform · AGPL-3.0 · local · no account, no API key</sub>
</p>

<p align="center">
  <a href="https://github.com/milocaetano/quantick/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/milocaetano/quantick/ci.yml?branch=main&style=flat-square&label=CI" alt="CI"></a>
  <img src="https://img.shields.io/badge/license-AGPL--3.0-12C68C?style=flat-square" alt="AGPL-3.0 license">
  <img src="https://img.shields.io/badge/Windows%20%7C%20Linux-30363d?style=flat-square" alt="Windows and Linux">
</p>

<p align="center">
  <a href="img/orderflow-tape-heatmap.png"><img src="img/orderflow-live.gif" alt="Live BTCUSDT order flow in quantick: tick bars and the tape walk through the L2 liquidity heatmap while green buy and red sell aggression bubbles, sized by volume, print on the book" width="100%"></a>
</p>

> **Status:** in active development and used daily on crypto and Brazilian (B3) futures. APIs still change. **Orders are paper by default**; routing to a MetaTrader 5 account exists but is off until enabled in configuration.

**New to the code?** Read [CONTRIBUTING.md](CONTRIBUTING.md) first: how to build, run and test, the crate map, and where to change what. Three claims you can check:

- The same trades give the same bars: [`crates/engine/tests/golden_*.rs`](crates/engine/tests), which CI also runs on wasm32 (`gate` in [`ci.yml`](.github/workflows/ci.yml)).
- Crates depend one way only: [`crates/guards/src/graph.rs`](crates/guards/src/graph.rs) fails CI otherwise, in a crate with no dependencies of its own.
- A click and an agent's call run the same handler; [`docking-rationale.md`](docs/architecture/docking-rationale.md) shows the path and lists the acts that do not take it.

## What it is

Quantick is a desktop program for reading order flow: who traded, at what price, and how the resting orders in the book reacted. It runs on your machine, reads public market data, and keeps what it saves in local files.

- **Bars that measure activity, not the clock.** A 1-minute bar at the open and one at lunch can hold fifty times different trading. Tick, deal, volume, dollar, imbalance and Renko bars close on activity, so delta stays comparable bar to bar (Ané & Geman, 2000; López de Prado, *Advances in Financial Machine Learning*). Time bars from seconds to monthly are there too.
- **Order flow in the book.** The [L2 liquidity heatmap](docs/liquidity-map.md) shows resting depth over time. Aggression bubbles mark the prints that hit it, sized by volume, and the footprint splits each bar by price into buy and sell volume. A tape lists the prints as they arrive.
- **Replay.** [Market replay](docs/market-replay.md) plays a recorded session back print by print at up to 50x. Replay is a data source like a live venue, so the chart does not know the difference.
- **Scripted indicators.** Scripts run on the activity bars, written in JavaScript ([ADR 0005](docs/architecture/decisions/0005-javascript-is-the-only-script-language.md)). The bundled ones are in [`crates/ui-egui/scripts`](crates/ui-egui/scripts); your own go in your indicators folder. Drawings, workspaces and themes round out the chart.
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
2. The heatmap and bubbles are on from the start. To hide one, right-click the order-flow chart and untick it under **chart layers**; the tape beside it has its own switches. The heatmap needs a source that streams depth.
3. Add an indicator with the **Indicators** button above the chart.
4. Open **window menu > Market Replay…** (`Ctrl+R`; the window menu is the **⋮** button at the top right), press **Browse…**, pick the `examples/replay` folder beside this file and press **Play session**. The session opens paused: in the bar at the bottom of the window, press **Play** (`Space`) and pick a speed, **1×** to **50×**. This sample is computer-generated, not a real market or trading day, and has no book depth, so the heatmap shows nothing.

   **Browse…** remembers the folder, so pick your own later. Recorded sessions come from MetaTrader 5 (the **Get data** tab downloads days) or from any CSV in the [documented format](docs/market-replay.md#session-file-format); the crypto feeds are not recorded.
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

Install [rustup](https://rustup.rs/); `rust-toolchain.toml` pins the compiler and rustup fetches it on the first cargo command. Prebuilt Windows and Linux binaries appear only as draft releases until a maintainer publishes one; otherwise you build from source.

```sh
git clone https://github.com/milocaetano/quantick.git
cd quantick
```

Try the engine first, with no window: print the bars of a small sample session. This builds far fewer crates than the app.

```sh
cargo run -p quantick-cli -- replay crates/cli/tests/fixtures/session.csv tick:3
```

Then run the app:

```sh
cargo run --release -p quantick-ui-egui
```

`python tools/release/build.py` builds the app together with the plugins a release ships, beside it in `target/release/`.

The first app build is long: many crates and a large graphics stack. On Ubuntu, first install [the packages CI uses](.github/actions/rust-setup/action.yml):

```sh
sudo apt-get update
sudo apt-get install -y --no-install-recommends libxkbcommon-dev libwayland-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
```

A native window (it needs a graphical display) opens on Binance's public `BTCUSDT` feed. CI builds and tests Linux and Windows; macOS is untested. On Windows a release build opens no console: its log is in `Documents/Quantick/logs`. To capture its version in Windows PowerShell 5.1, pipe it: `$version = .\quantick-app.exe --version | Out-String`.

If no data arrives (Binance refuses some countries), open on Hyperliquid, in PowerShell:

```powershell
$env:QUANTICK_DEFAULT_FEED="hyperliquid"; $env:QUANTICK_DEFAULT_SYMBOL="BTC"; cargo run --release -p quantick-ui-egui
```

or in sh:

```sh
QUANTICK_DEFAULT_FEED=hyperliquid QUANTICK_DEFAULT_SYMBOL=BTC cargo run --release -p quantick-ui-egui
```

To connect an agent: `cargo build --release -p quantick-mcp`, then `target/release/quantick-mcp setup --client claude` (or `codex`) prints the registration command; enable **window menu > Settings > Local agent access** in the app.

## How it is built

Quantick is a Cargo workspace of small crates in [`crates/`](crates/). The rule that shapes everything: **higher crates use lower ones, never the reverse**. Each crate's rank is `RANK` in [`crates/guards/src/graph.rs`](crates/guards/src/graph.rs); [AGENTS.md](AGENTS.md) says what each crate owns, and `cargo run -q -p quantick-guards -- --report` prints their sizes.

- **A headless core.** Most crates below `ui-egui` are headless: no window, network, async or wall clock. The feed crates, `broker-mt5`, `gateway`, `platform` and `shell-runtime` are the exceptions that own threads, sockets and the OS. The [`engine`](crates/engine) crate takes raw trades in and gives alternative bars out. [`session`](crates/session) holds one tab's decisions, and [`paper`](crates/paper) and [`sim`](crates/sim) hold the simulated money path.
- **One shell layer.** `ui-egui` paints and reads input. Thread spawns, file dialogs, sound and the folders your files live in sit in [`shell-runtime`](crates/shell-runtime), so the painting crate stays the thin part. [ADR 0001](docs/architecture/decisions/0001-shell-layer-and-painter-extraction.md) says why.
- **Replay is a source, not a mode.** Replay, Binance, Hyperliquid and MetaTrader all deliver `FeedEvent` values on one channel. The window asks a source what it can do (trades, depth, history) and never asks whether it is a replay.
- **The control plane.** Actions are named calls with a readable result. The desktop window, the headless [`cli`](crates/cli) and the [MCP adapter](crates/mcp/README.md) use the same handlers.
- **Guards.** The [`guards`](crates/guards) crate fails the build on a dependency that points up the ranks, a module cycle, a file over its size ceiling and similar structural rules. `cargo run -p quantick-guards` runs them; CONTRIBUTING lists the rest of the checks.

The design rules every change must keep (determinism, one engine for chart, backtest and bot, data honesty, local-only) are in [CLAUDE.md](CLAUDE.md#non-negotiable-design-rules).

Outside `crates/`: [`bridge/mt5`](bridge/mt5) is the MetaTrader 5 expert advisor and its Python side, [`plugins`](plugins) holds provider plugins, [`schemas/control`](schemas/control) the published control-plane schemas, [`fuzz`](fuzz) the parser and decoder fuzz targets, and [`tools`](tools) the CI and capture helpers.

## How a trade travels

1. A feed thread (`feed` and the `feed-*` venue crates) puts `FeedEvent` values on a channel.
2. The tab's session (`session`) drains that channel and hands each trade to the paper account, every pane and the strategy alarms, in a fixed order.
3. Each pane folds the trade into its series through `chart`, which asks the `engine` bar builder whether a bar closed. A closed bar goes to the indicator worker.
4. `ui-egui` paints the bars, the footprint and the heatmap from that state.

The backtest builds its bars with the same engine builders, which is why a backtest bar and a chart bar are the same bar. The step-by-step version, with file names, is in [docs/architecture.md](docs/architecture.md#how-a-trade-flows).

## Configuration

- `QUANTICK_CONFIG` points at a TOML file that replaces the built-in feed catalogue; without it the app reads `quantick.toml` in the working directory, then the built-in [`feeds.toml`](crates/ui-egui/config/feeds.toml). Start from a copy of that file; its comments explain the options.
- `QUANTICK_DEFAULT_FEED` and `QUANTICK_DEFAULT_SYMBOL` choose where the window opens.
- `QUANTICK_INDICATORS_DIR` is where your own `.js` scripts live (default `./indicators`).
- Presets for bubbles and the footprint are in [`config/`](config/README.md). Stores are versioned local files; the app never writes your hand-edited `quantick.toml`.
- A second family of `QUANTICK_*` variables exists only in harness builds, for scripted captures. A harness build's `quantick-app --dump-hook-registry` lists them, and a default build reads only the documented operator settings.

## Testing

- **Engine code is test-first.** Fixture trades go in, expected bars are stored beside them, and the builder is changed until they match. Those golden files live in each crate's `tests/fixtures/`; the engine's are under [`crates/engine/tests`](crates/engine/tests).
- **Unit tests sit beside the code** in a sibling `*_tests.rs` file; larger flows are integration tests in a crate's `tests/` folder.
- **The command line has goldens too.** `quantick-cli` output for fixed sessions is compared with stored files in `crates/cli/tests/fixtures/`.
- **Parsers and decoders are fuzzed.** [`fuzz/`](fuzz/README.md) holds `cargo-fuzz` targets for the Binance and MetaTrader decoders; the Hyperliquid plugin tests its own.

## Documentation

[CONTRIBUTING.md](CONTRIBUTING.md) first, then [docs/architecture.md](docs/architecture.md) and the [ADRs](docs/architecture/decisions/); [docs/README.md](docs/README.md) indexes the rest, including [paper trading](docs/ux/paper-trading.md), the [control plane](docs/control-plane/) and the [MetaTrader 5 bridge](bridge/mt5/README.md).

## What an agent can and cannot do

An agent connects through `quantick-mcp --profile <profile>`, from read-only `observer` (the default) up to `cockpit`. The profile is a ceiling: the window grants only the scopes the trader ticks under **window menu > Settings > Manage clients…**. An agent cannot place an order, start Quantick or arm a drawing tool ([issue 401](https://github.com/milocaetano/quantick/issues/401)).

Profiles, tools and setup are in [crates/mcp/README.md](crates/mcp/README.md). `quantick_describe` lists every capability with its schemas, and the [control plane](docs/control-plane/README.md#on-demand-outputs) renders the capability registry and behaviour matrix on demand.

## Contributing

Start at [CONTRIBUTING.md](CONTRIBUTING.md): build, checks, branches and commits. Most changes here are written by AI agents for one maintainer; [AGENTS.md](AGENTS.md) and [docs/agentic-development.md](docs/agentic-development.md) describe that process, and you do not need them to send a PR.

## Paper by default, local only

Orders fill against a simulated paper account unless you enable `[broker.metatrader]` (`enabled = false` by default). A real account is then armed only by holding its row in the Trading panel for about a second, and every route disarms on restart, a lost link, a terminal logged into another account, or a chart whose source cannot route orders. Agents cannot place broker orders unless `allow_agent_orders` is set, and today cannot place any order at all: that needs the `trader` profile, which nothing grants (the access panel does not offer it and the MCP adapter never requests it). quantick runs on your machine and keeps your data in local files.

Not yet built: depth replay for the heatmap, routing to other brokers, Python bindings and a C API.

## License

GNU AGPL-3.0-only, provided as is, without warranty. Nothing here is financial advice.

To ship quantick inside a closed or white-label product without the AGPL's obligations, take a commercial license: see [LICENSE-COMMERCIAL.md](LICENSE-COMMERCIAL.md).

Bookmap, ATAS, Sierra Chart, NinjaTrader, Quantower and MetaTrader are trademarks of their owners; quantick is not affiliated with them.
