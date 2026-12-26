# ADR 0001: the shell layer and painter extraction

Status: accepted, 2026-12-08, by a blind five-lens architecture panel; amended 2026-12-16.

The rules called `app` (now `ui-egui`) a thin shell but pinned all non-egui wiring inside it. Decision: both moves ship, painters first. Each chart painter becomes a headless builder that emits `appearance::ScenePrim`s, proven by a scene golden and a 0-changed-pixel diff, and `ui-egui` only blits them. The **shell layer** (`SHELL_LAYER` in `crates/guards/src/graph.rs`) is the set of crates that may link `feed`, `gateway` and `platform`: `ui-egui` plus `shell-runtime`. `ui-egui` keeps egui painting, widgets and input; non-egui wiring (threads, feed links, the control listener, OS calls) lives in the shell layer; everything below it stays headless. `APP_DEPENDENCY_CEILING` counts the layer's outside links once, so the `ui-egui` → `shell-runtime` edge is free. `Tab`, `ChartPane` and `PaperTrading` stay in `ui-egui` until a second shell exists; since the 2026-12-16 amendment, wiring that reads only non-egui `Tab` state may leave generic over `S: TabShell` (read adapters to their headless owner, clock, entropy or path adapters to `shell-runtime`, egui surfaces reached through small chrome ports). There is no stop line after the first five painters: the busy surfaces (`draw_chart`, `pane_header`, `tab/canvas`) get dedicated painter PRs, by the trader's explicit choice. Rejected: moving `Tab` first, painters alone, and a stop line after the first five painters.

## Safety fences for R1

- The trading-lock, day and paper-state file paths are pinned by a test; test scratch is injected by the caller, never a `cfg(test)` inside `shell-runtime`.
- A guard keeps `shell-runtime`'s test-only features out of every non-dev dependency table.
- A guard bans the UI toolkit in `shell-runtime` (`headless::UI_TOOLKIT`).
- The runtime is a library the shell calls once per frame; it may spawn workers behind channels but never owns the drain or order-routing loop, and the lock handle stays single-threaded.
- `durable-write` scans every shell-layer crate.

Since 2026-12-15: `Tab` is in `crates/session/src/tab.rs`. Since 2026-12-26: `SHELL_LAYER` is gone; the `Window` and `ShellRuntime` kinds on the `RANK` rows in `crates/guards/src/graph.rs` say who is in the shell layer.
