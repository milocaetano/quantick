# ADR 0006: Plugins and execution venues

Status: accepted, 2026-12-23, the trader.

**Definition.** A plugin is a named provider with a descriptor (id, name, capabilities `market_data` and `execution`), reached only through a port: `FeedEvent` plus `FeedCapabilities` for data, `BrokerVenue` plus `BrokerConnector` for orders. It starts nothing until it is enabled and first asked for. How it is hosted (child process over NDJSON, built-in bridge listener, in-process socket client) is private to its connector.

**A folder of scripts is a plugin too** (added 2026-12-29). A plugin is a feed or broker program, or a folder of scripts: `plugin.toml` with `capabilities = ["scripts"]` and no command, and `.js` files run by quantick's script engine. It has no port and starts nothing; its scripts join the script library, read-only. A lock made from one runs from quantick's saved copy of the text.

**New ones live in `plugins/`** (added 2026-12-31). A new data source, broker or feature is a [plugin folder](../../plugins/README.md), never a crate or code compiled into quantick.

**A provider can live outside this repository.** It is its own process, behind the documented protocol; Fast Trade is one. The core carries a generic [execution extension](../../plugins/EXECUTION.md#execution-extension) and one `PluginVenue` that serves `BrokerVenue` over it. MetaTrader stays built in, behind `BrokerVenue`.

**Config grants, the switch only takes away.** `[broker.plugins.<id>] enabled` in the config file grants an execution plugin; the default is off. MetaTrader keeps `[broker.metatrader]`. `plugins-state.toml` holds an off switch per plugin id, built-in ids included. Effective = granted and not switched off, applied at config load.

**One venue per run.** One execution venue is enabled per run; config validation refuses two.

**The venue says whether a chart can route.** `BrokerConnector::route_block` answers, not the feed. A symbol table maps the chart symbol to the execution symbol.

**The core's venue owns order safety, for every plugin.**
- A flatten is never repeated blindly: a repeat racing the first fill could reverse the position. A repeat is allowed only after a fresh snapshot shows the position still open and nothing closing it.
- A protective order never exceeds the open position.

**Not unified.**
- The MetaTrader wire machine and `PluginVenue`, and their transports.
- The duplicate MetaTrader data paths (the built-in feed and `plugins/metatrader`).
- MetaTrader execution from another feed's chart.
