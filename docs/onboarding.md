# Onboarding

Quantick is a desktop order-flow trading app: tick, volume and imbalance bars, an L2 heatmap, a footprint, paper trading and backtest, all built by one deterministic Rust engine. Read this page first; [CLAUDE.md](../CLAUDE.md) holds the rules every change keeps.

## The crates

A crate may use only lower ranks: `RANK` in [`crates/guards/src/graph.rs`](../crates/guards/src/graph.rs). Each crate in one line is in [AGENTS.md](../AGENTS.md).

## Build, run, test

```sh
cargo build --workspace                   # build
cargo run --release -p quantick-ui-egui   # run; opens on Binance BTCUSDT, no account needed
sh tools/verify.sh --no-ci                # fmt, guards, clippy and the tests of touched crates
```

## Where to change X

A feature docks at a port, and [the files it touches](architecture/docking-shape.md#what-each-addition-costs) depend on the kind; the port for each kind (script, indicator, bar type, feed, surface, control call) is in [new-extension](../.claude/skills/new-extension/SKILL.md). Three places it does not cover:

| To change | Go to |
| --- | --- |
| A toolbar button | a `ToolbarAction` and the call it sends in `crates/ui-model/src/chrome/toolbar.rs` ([how it runs](architecture/docking-shape.md)), the button in `crates/ui-egui/src/toolbar.rs`, its key in the call's `BEHAVIOURS` row in `crates/control-handlers` |
| A trading-lock rule | `crates/paper/src/trading_lock.rs` and its numbers in `trading_lock/rule_fields.rs` |
| Painting | a headless scene in `crates/chart/src/*_scene.rs` emitting `appearance::scene::ScenePrim`; `crates/ui-egui/src/scene_painter.rs` blits it; colours in `crates/appearance/themes/dark.toml` |

Why the gates exist: [what each one prevents, with the commit that shows it](agentic-development.md#what-each-gate-prevents).

## Read next

[architecture.md](architecture.md) · [glossary.md](glossary.md) · [CONTRIBUTING.md](../CONTRIBUTING.md) · [control plane](control-plane/README.md) · [ADRs](architecture/decisions/) · [all docs](README.md)
