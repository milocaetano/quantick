# ADR 0006: Plugins and execution venues

Status: accepted, 2026-12-23, the trader.

**Definition.** A plugin is a named provider with a descriptor (id, name, capabilities `market_data` and `execution`), reached only through a port: `FeedEvent` plus `FeedCapabilities` for data, `BrokerVenue` plus `BrokerConnector` for orders. It starts nothing until it is enabled and first asked for. How it is hosted (child process over NDJSON, built-in bridge listener, in-process socket client) is private to its connector.

**Fast Trade is a venue crate, not a process plugin.** It lives in `crates/broker-openfast`, beside `broker-mt5`. Open Fast is already a local line protocol. A process in between adds a hop where an order's outcome can be lost. An order protocol over NDJSON would have one user. Plugin protocol v1 gets no order messages. Protocol facts: [docs/brokers/openfast.md](../../brokers/openfast.md).

**Config grants, the switch only takes away.** `[broker.<id>] enabled` in the config file grants an execution venue; the default is off. `plugins-state.toml` holds an off switch per plugin id, built-in ids included. Effective = granted and not switched off, applied at config load.

**One venue per run.** One execution venue is enabled per run; config validation refuses two.

**The venue says whether a chart can route.** `BrokerConnector::route_block` answers, not the feed. A symbol table maps the chart symbol to the execution symbol.

**Not unified.**
- The two wire machines and their transports.
- The duplicate MetaTrader data paths (the built-in feed and `plugins/metatrader`).
- MetaTrader execution from another feed's chart.

**Protective orders on Open Fast.**
- A protective stop is `ORDERSENDSTOP` alone, or `ORDERSENDOCO` when there is a target. It is sent on the entry's fill and moved with `ORDEREDIT`.
- Never a separate stop and limit together.
- `ORDERSENDOSO` is rejected: its exits cannot be edited, it has no market entry, and it is unobserved.
- A protective order never exceeds the open position.

**Flatten.** `POSFLATTEN` is never repeated blindly: a repeat racing the first fill could reverse the position. A repeat is allowed only after a fresh `ORDERMASS` and `POS` read shows the position still open and nothing closing it.
