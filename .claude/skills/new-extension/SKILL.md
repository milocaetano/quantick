---
name: new-extension
description: Recipe for adding a capability (feed, bar type, indicator, layer, panel, crate) that docks via a port. Use when scaffolding a module.
---

# New extension — ship a package, not a patch

Take the first that carries the feature ([why](../../../CLAUDE.md#keeping-the-trunk-small)): a script, else a plugin. Core work, a basic tool included, takes [one table row](../../../AGENTS.md#start-at-a-table-row) where one fits, else a trunk port.
In the trunk, dock at a port; [what each addition costs](../../../docs/architecture/docking-shape.md#what-each-addition-costs) lists the files.

## 1. Pick the docking port

| Adding a… | Port | Registration |
| --- | --- | --- |
| User feature off the chart | `Plugin` doors (`crates/plugin-api/src/plugin.rs`) | a folder under `plugins/`, a workspace member that `control-handlers` links, one line in `control-handlers/src/built_in.rs` |
| Market data source | `FeedEvent` channel + `FeedCapabilities` | new `feed-*` crate; entry in `crates/ui-egui/config/feeds.toml`. A data-provider plugin is its own program under `plugins/` (`cedro`, `metatrader`; [protocol](../../../docs/plugins/PROTOCOL.md)) |
| Broker | execution plugin | [references/broker.md](references/broker.md) |
| Bar/aggregation type | `BarBuilder` + `BarDefinition` (`crates/engine/src/bar_registry.rs`) | a file under `bar_registry/definitions/` plus one `register!` line in its `mod.rs` |
| Indicator | `Indicator` trait (commit/preview + rollback) | a `.js` script (data only; `script.api`, `script.check`, `script.save`), else a native file under `crates/indicators/src/native/` plus one `pub use` and one `NATIVES` entry (stable id like `native.sma`, the menu label printed verbatim, a `fn() -> Box<dyn Indicator>`) — nothing in `ui-egui` |
| Chart layer / overlay | `LayerDescriptor` (`persistence` keeps the switch) + render `Package` | descriptor in `crates/layers/src/builtins.rs`; module in `ui-egui/src/pane/render_registry/` plus one `PACKAGES` entry |
| Panel / dock tab | dock tab set | new `ui-egui` module, one tab registration |
| UI surface with its own state or decisions (popup, toast, panel, chrome slot) | `ui-model` `Model` + `ui-egui` `View` | model file in `crates/ui-model/src/`, view file in `crates/ui-egui/src/surfaces/`, one `surface_catalog!` line. Static text or a control on an existing surface only edits that view |
| Control call | `crate::call::Call` (exemplar `strategy_desk.rs`) | a wire block and readback, one `impl Call` and its `dock_call` line ([references/control-call.md](references/control-call.md)) |
| Look / preset | config (`bubbles.toml`, drawing presets) | data only |
| Sim/backtest behaviour | `sim` fill model + metrics | `sim`, consumed by chart and runner alike |

Scripts are JavaScript only ([ADR 0005](../../../docs/architecture/decisions/0005-javascript-is-the-only-script-language.md)). Write one with `script.api`, check it with `script.check`, keep it with `script.save` and arm an alarm or strategy with `script.enable`.
An id no build ships becomes an error slot naming it, never a substitute.

**The shape to copy** — a surface: a model in `crates/ui-model/src/` owns `State`, `Intent`, `Effects` and a pure `update` (no egui, no clock); a dumb `View` in `crates/ui-egui/src/surfaces/` paints state and emits intents; one entry in `crates/ui-model/src/catalog.rs` declares both, the slot and the effect conversion ([references/headless-ui.md](references/headless-ui.md)); a port: `TradingVenue` in `crates/trading/src/venue.rs`; a decision: the pure plan in `crates/feed/src/ohlcv_plan.rs` (inputs handed in, no clock or socket).
State owners implement ports; a split-borrow adapter (`LayoutAdapter`) only when state spans `ui-egui` types.

**No port fits?** [Stay local](../../../CLAUDE.md#keeping-the-trunk-small).
`DockTab` is a closed enum: extend it only where it already applies, and justify a second variant of anything new in the PR.

## 2. Obey the frame

Gate on capabilities (`FeedCapabilities`), never identities — a consumer `match` arm on a source/type enum means the port is broken.

## 3. Additive by default

- New options default to today's behaviour; existing files get registration lines, not rewrites.
- Config *presence* never activates anything — the user or an explicit hook does.
- Tunables: named config or unit-suffixed constants (`_MS`, `_PX`, `_TICKS`).

## 4. Performance is part of the port

Declare the rate class up front:

- **Per-trade / per-depth** — zero allocation, no locks, bounded work per event; a per-tick allocation means redesign before code.
- **Per-frame** — recompute only what changed; cache projections, invalidate on event; batch into the existing meshes.
- **Rare** — clarity wins.

A hot-path package proves its budget before the PR (fixture bench or `APP_HEALTH_SUMMARY` vs. `main`, dense tape).
Feed arithmetic saturates, never panics.

## 5. Born testable, born drivable

- A visible surface gets its hook (`ui-harness`) and passes its QA before the PR.
