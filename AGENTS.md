# AGENTS.md — quantick

Read [CLAUDE.md](CLAUDE.md) and the [Codex workflow](.agents/references/codex-compatibility.md) before implementation or review, including direct requests.
Load only relevant `.agents/skills/` adapters.
[Checks](CONTRIBUTING.md); [rationale](docs/agentic-development.md); [index](docs/README.md).

**App access:** connect over MCP as [crates/mcp/README.md](crates/mcp/README.md#running) says; call `quantick_describe` first.

## Start at a table row

- Broker, data source or feature: [a plugin](docs/plugins/README.md), never a new crate.
- Settings on/off switch: `setting_switches!` in `crates/control-wire/src/settings_sections.rs`.
- Price-view or footprint setting: `PANE_SETTINGS` in `crates/stores/src/pane_setting.rs`.
- Order-flow band key: `BAND_KEYS` in `crates/ui-model/src/pane_header/scene.rs`.
- Drawing tool an agent places: the table in `crates/control-handlers/src/annotate/tools.rs`.

[Dock one](docs/architecture/docking-shape.md#dock-one) and [What each addition costs](docs/architecture/docking-shape.md#what-each-addition-costs) have the edits left beside each row.

## The map

`crates/` workspace. Ranks and every other per-crate fact: `RANK` in `guards/src/graph.rs`.

| Crate | What it owns |
| --- | --- |
| `ui-egui` | egui painting and input. |
| `shell-runtime` | The shell's non-egui runtime: workers, sound, wall clock, file dialogs, file homes; runs UI commands. |
| `backtest` | Recorded sessions to performance. |
| `mcp` | The MCP adapter; stdout carries MCP frames only. |
| `cli` | Headless command line over the core: bars, replay, control reads. |
| `guards` | Caps and scans. |
| `control-handlers` | Port handlers; `control-wire`: schemas, UI rows. |
| `stores` | Cockpit documents; alert observer cache. |
| `ui-model` | UI contracts and catalog. |
| `session` | The tab: panes, paging, drafts. |
| `drawings` | Chart marks: store, update, scenes; anchored studies. |
| `alerts` | Alerts and sounds. |
| `appearance` | Colors, typography, scene paint list. |
| `chart` | Chart model; indicator sessions. |
| `strategy` | Regions, brackets, `SignalAlarm`, presets, drawing anchors, the `ScriptRuntime` port. |
| `script-js` | The QuickJS engine behind `ScriptRuntime`; linked only by `shell-runtime`. |
| `script-lint` | Syntax errors and unknown names of a script, without running it. |
| `control-local` | Instance directory and loopback client. |
| `control-host` | Projections, admission, idempotency, event journal; told the time. |
| `gateway` | Shell-layer loopback control listener, threads, clock. |
| `indicators` | The `Indicator` trait, `ta.*` kernels, script drawings. |
| `replay` | Recorded sessions, playback clock; told the time. Test support: `replay::test_support`. |
| `paper` | Paper account, risk, journal and report. |
| `sim` | `TradingVenue` impl; fills only on tape, never quotes. |
| `trading` | Orders, `TradingVenue` port, rates. |
| `broker-mt5` | MT5 broker `TradingVenue`; owns one socket. |
| `broker-plugin` | `TradingVenue` over an execution plugin: entries, cancels and exits, one exit at a time; told the time. |
| `feed` | `FeedEvent`/`FeedCommand`, adapters. |
| `feed-binance`, `feed-hyperliquid`, `feed-mt5`, `feed-plugin` | Produce trades. |
| `plugin-protocol` | The provider plugin wire: manifest, messages, execution types; links no sibling. |
| `plugin-api` | What a plugin built into quantick links: its doors, the order gate, the top bar's lamp, a form's rows, the texts quantick keeps for it, and a lock's message and question, plain data; links no sibling. |
| `plugin-conformance` | The execution contract as tests: a fake core, a fake broker and plugin, scenarios for its rules; dev-only. |
| `sources` | Feed config vocabulary and history reach. |
| `orderflow` | Heatmaps over `orderflow-core`; told the time. |
| `orderflow-core` | Liquidity history, grouping, flow read and bar timeline from L2 and prints; told the time. |
| `engine` | Trades in, bars out; civil dates. |
| `orderbook` | L2 book core. |
| `control` | Control-plane contracts and `fake` ports. |
| `workspace` | Layout documents and pane membership. |
| `chart-interaction` | Pane state, menus, quick ranges, anchors. |
| `layers` | Layer visibility and persistence. |
| `backpressure` | Owner-to-worker admission (never drop); told the time. |
| `operability` | Behaviour matrix and drift. |
| `platform` | Shell-layer OS windows, dialogs, sound. |
| `test-support` | Self-removing test scratch. |

`plugins/`: two are built in (workspace members), two are programs apart that speak [the provider protocol](docs/plugins/PROTOCOL.md).

| Folder | What it is |
| --- | --- |
| `trade-notes` | Built in: a short written note for a trade; links `plugin-api` alone. |
| `trading-lock` | Built in: the trading lock's lamp, day card and rule words; links `plugin-api` alone. |
| `cedro` | Rust program: B3 market data from Cedro Crystal. |
| `metatrader` | Python program: market data from a MetaTrader 5 terminal. |
