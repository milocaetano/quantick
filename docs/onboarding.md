# Onboarding

Quantick is a desktop order-flow trading app: tick, volume and imbalance bars, an L2 heatmap, a footprint, paper trading and backtest, all built by one deterministic Rust engine. Read this page first; [CLAUDE.md](../CLAUDE.md) holds the rules every change keeps.

## The crates, in five lines

- `engine`, `orderbook`, `orderflow`, `indicators`, `pine`: trades in, bars, book state and indicators out. Headless and deterministic.
- `chart`, `drawings`, `appearance`, `session`, `workspace`, `stores`: chart state, scenes, themes, one tab's decisions, saved documents.
- `trading`, `sim`, `paper`, `strategy`, `backtest`, `broker-mt5`: orders, fills, the paper account and trading lock, backtests.
- `feed`, `feed-*`, `sources`, `replay`: data sources; replay is a source like a live venue.
- `control*`, `gateway`, `mcp`, `cli`: named calls for every action. `ui-model`, `shell-runtime`, `ui-egui`, `platform`: the window; `ui-egui` keeps painting, widgets and input.

A crate may use only lower ranks (`RANK` in `crates/guards/src/graph.rs`). The full map is [architecture.md](architecture.md); each crate in one line is in [AGENTS.md](../AGENTS.md).

## Build, run, test

```sh
cargo build --workspace                   # build
cargo run --release -p quantick-ui-egui   # run; opens on Binance BTCUSDT, no account needed
sh tools/verify.sh --no-ci                # fmt, guards, clippy and the tests of touched crates
```

## Where to change X

| To change | Go to |
| --- | --- |
| A Pine indicator | `crates/ui-egui/scripts/<name>.pine`, listed in `crates/stores/src/script_library/catalog.rs` |
| A native indicator | `crates/indicators/src/native/`, one entry in `NATIVES` in its `mod.rs` |
| A bar type | `crates/engine/src/bar_registry/definitions/`, one row in its `register!` block |
| A toolbar button | the named call it sends, run by `crates/shell-runtime/src/hand_calls.rs` ([how](architecture/docking-shape.md)), one line in `crates/ui-egui/src/app/chrome/toolbar.rs` |
| A capability (control/MCP call) | one `impl Call` plus its `dock_call` line in `crates/control-handlers/src/` ([recipe](../.claude/skills/new-extension/references/control-call.md)) |
| A feed | a `feed-*` crate and an entry in `crates/ui-egui/config/feeds.toml` |
| A trading-lock rule | `crates/paper/src/trading_lock.rs` and its numbers in `trading_lock/rule_fields.rs` |
| Painting | a headless scene in `crates/chart/src/*_scene.rs` emitting `appearance::scene::ScenePrim`; `crates/ui-egui/src/scene_painter.rs` blits it; colours in `crates/appearance/themes/dark.toml` |

Anything else docks through a port: [new-extension](../.claude/skills/new-extension/SKILL.md).

Why the gates exist: [what each one prevents, with the commit that shows it](agentic-development.md#what-each-gate-prevents).

## Read next

[architecture.md](architecture.md) · [glossary.md](glossary.md) · [CONTRIBUTING.md](../CONTRIBUTING.md) · [control plane](control-plane/README.md) · [pine-dialect.md](pine-dialect.md) · [ADRs](architecture/decisions/) · [all docs](README.md)
