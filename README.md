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

- **Bars that measure activity, not the clock.** A 1-minute bar at the open and one at lunch can hold fifty times different trading. Tick, deal, volume, dollar, imbalance and Renko bars close on activity, so delta stays comparable bar to bar (Ané & Geman, 2000; López de Prado, *Advances in Financial Machine Learning*). Time bars from seconds to monthly are there too.
- **What you see is what you backtest.** The chart, the paper account and the backtest share one deterministic engine and one order and fill core, so there is no second bar builder to drift.
- **Order flow in the book.** The [L2 liquidity heatmap](docs/liquidity-map.md), aggression bubbles, footprint, the tape, indicators in a [Pine v5 dialect](docs/pine-dialect.md), drawings, [market replay](docs/market-replay.md), a paper journal, workspaces and themes.
- **Drivable by an agent.** A local MCP server lets Claude Code, Codex or any MCP client read the chart, and act on it only at the permission level you grant: [crates/mcp/README.md](crates/mcp/README.md).

| Source | Trades | L2 depth | Account needed |
| --- | --- | --- | --- |
| Binance spot and USD-M perpetuals | yes | spot only | no, public data |
| Hyperliquid perpetuals | yes | up to 20 levels | no, public data |
| MetaTrader 5 (for example B3 mini index and mini dollar) | yes | DOM | a broker account and a Windows terminal running the bridge EA |

Feeds and symbols are configuration, not code: [`crates/ui-egui/config/feeds.toml`](crates/ui-egui/config/feeds.toml).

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

Every capability the app registers, 240 of them with 20 that need `trade`, is in the generated [capability inventory](docs/control-plane/capability-inventory.md). The [UI behaviour matrix](docs/control-plane/ui-behaviour-matrix.md) maps each of the 223 behaviours a trader can reach to its capability; 20 have none, each with a recorded reason (4 `authority`, 6 `ui_only_by_decision`, 10 pending in issue 401). Both files are generated and fail CI when they drift. The contract is [docs/control-plane/control-contract.md](docs/control-plane/control-contract.md).

## Test

```sh
cargo test -p quantick-engine           # one crate
cargo test --workspace                  # everything
cargo run -p quantick-guards            # the architecture and size rules
```

The full pre-commit list is in [CONTRIBUTING.md](CONTRIBUTING.md#checks).

## The crates

A Cargo workspace in `crates/`, each named `quantick-<folder>`. Dependencies point one way, and everything below the desktop shell is headless: no UI, network, async or wall clock.

- **Core:** `engine` (bars), `orderbook`, `orderflow`, `indicators`, `pine`.
- **Trading:** `trading`, `sim`, `paper`, `strategy`, `backtest`, `broker-mt5`.
- **Chart and workspace:** `chart`, `chart-interaction`, `drawings`, `layers`, `workspace`, `appearance`.
- **Feeds and replay:** `feed`, `feed-binance`, `feed-hyperliquid`, `feed-mt5`, `replay`, `sources`.
- **Agent control plane:** `control`, `control-host`, `control-handlers`, `control-local`, `mcp`.
- **Shells:** `ui-egui` (the desktop app) and `cli` (headless, no UI or network).

[docs/architecture.md](docs/architecture.md) has the full layer diagram and where a feature goes.

## Where to go next

1. [docs/START_HERE.md](docs/START_HERE.md): the short path for a new contributor, with the glossary.
2. [docs/architecture.md](docs/architecture.md): the one-page map.
3. [docs/handover.md](docs/handover.md): build, release, and the usual ways CI breaks.
4. [CONTRIBUTING.md](CONTRIBUTING.md): branches, commits and checks.

[docs/README.md](docs/README.md) indexes the rest. Most changes here are written by AI agents for one maintainer; [AGENTS.md](AGENTS.md) and [docs/agentic-development.md](docs/agentic-development.md) describe that process, [docs/why-this-much-process.md](docs/why-this-much-process.md) says why it exists, and you do not need it to send a pull request.

## Paper by default, local only

Orders fill against a simulated paper account unless you enable `[broker.metatrader]` (`enabled = false` by default). A real account is then armed only by holding its row in the Trading panel for about a second, and every route disarms on restart, a lost link, a terminal logged into another account, or a chart whose source cannot route orders. Agents cannot place broker orders unless `allow_agent_orders` is set, and today cannot place any order at all: that needs the `trader` profile, which nothing grants (the access panel does not offer it and the MCP adapter never requests it). quantick runs on your machine and keeps your data in local files.

Not yet built: depth replay for the heatmap, routing to other brokers, Python bindings and a C API.

## License

MIT, provided as is, without warranty. Nothing here is financial advice.

Bookmap, ATAS, Sierra Chart, NinjaTrader, Quantower and MetaTrader are trademarks of their owners; quantick is not affiliated with them.
