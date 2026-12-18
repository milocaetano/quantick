# ADR 0001: the shell layer and painter extraction

- Status: accepted, 2026-12-08
- Decided by: a panel of five architects reviewing blind, each through one lens
  (kernel, devil's advocate, safety, cost, outside reviewer), under authority the
  trader delegated for architecture decisions.
- Measured at: `origin/main` `47f910ef2`.

## Context

`CLAUDE.md` called `app` the thin desktop shell, but its rules also pinned every
piece of non-egui shell wiring inside it:

- `feed`, `gateway` and `platform` could be linked "for `app` alone"
  (`CONSUMED_ONLY_BY` in `crates/guards/src/graph.rs`), so code that owns threads,
  feed links, the control listener or OS calls had nowhere else to live.
- "Copy the target shape" said "`app` keeps fields, calls, input, egui", which
  agents read as "non-egui fields and calls stay in `app`".
- The `app-ui-free` remedy sent non-egui code to "a headless crate", and wiring
  that owns threads cannot be headless, so agents called it unmovable.
- The `single-consumer` remedy said to fold a crate whose one consumer is `app`
  back into `app`, and `APP_DEPENDENCY_CEILING` charged the first step of any
  move out of `app` as a new sibling link.

A new contributor reads this contradiction first: the rules say "thin" and also
force I/O into the shell. Separately, chart painting runs two ways. Part of it is
headless scenes (`appearance::ScenePrim`, blitted by `app/src/scene_painter.rs`),
and about 57% is still egui painter code inside `app`.

Two moves were on the table:

- **A**: a `shell-runtime` crate that takes the shell's non-egui wiring out of
  `app` (workers, audio, stores, paper account, control hosting, and later the
  `Tab`/`ChartPane`/`PaperTrading` types).
- **B**: painter extraction. Each chart surface's egui painter becomes a headless
  builder that emits `ScenePrim`s, and `app` only blits them.

## Decision

**C: both ship, and painter extraction is the main line.** Four of five lenses
voted C.

| Lens | Vote | First |
| --- | --- | --- |
| kernel | C | B |
| devil's advocate | B | B |
| safety | C | B |
| cost | C | A |
| outside reviewer | C | A |

Every lens agreed on three points:

- Painter extraction starts with `pane/render_registry/axes.rs`. Each painter PR
  passes a headless scene golden and a 0-changed-pixel diff on a fixed replay
  tape.
- Painters reuse the existing `appearance::ScenePrim` path. No new layer is added.
- The `Tab`/`ChartPane`/`PaperTrading` move is held. Its extension traits and
  `pub` fields would cost more than they buy. It reopens only when a second shell
  exists. The types still stay, but the 2026-12-16 amendment lets wiring around
  them leave `ui-egui`.

### The shell layer

The shell layer is the set of crates that may link `feed`, `gateway` and
`platform`. Today it is `app`; later it is `app` plus `shell-runtime`. It is named
once, as `SHELL_LAYER` in `crates/guards/src/graph.rs`, so the layer's
membership is one entry there (a new crate still needs its `RANK` and map row).

- `app` keeps egui painting, widgets and input.
- Non-egui shell wiring (threads, feed links, the control listener, OS calls)
  lives in the shell layer: in `app` today, and in `shell-runtime` once it exists.
- Everything below the shell layer stays headless. Determinism and the one-way
  dependency direction are unchanged.
- `APP_DEPENDENCY_CEILING` counts the shell layer's links outside the layer, each
  once. The `app` → `shell-runtime` edge is free, so a stepwise move never pays
  for a link. While the layer is `app` alone, the count equals `app`'s own, so
  the number did not change.
- A shell-layer crate that only `app` links signs one `single-consumer` exemption
  line saying its second consumer is the next shell. It is not folded back.

### Order

1. **R0, rules.** This record, the `CLAUDE.md` and `AGENTS.md` wording, and the
   guard remedies and `SHELL_LAYER`. No crate is created and no production
   behaviour changes.
2. **P1–P5, painters, on cold files:** axes, dividers, `pointer_compass` plus
   loading, `frame_stages`, and `orderflow_view/frame`.
3. **R1–R2, `shell-runtime` with cold tiers only:** workers, audio, stores, paper
   account and control hosting, about 3.1k lines, with a line ceiling that only
   tightens.
   Started 2026-12-16: the crate exists with its fences (ADR 0003).
4. **No stop line.** After P1–P5 the busy surfaces (`draw_chart`, `pane_header`,
   `tab/canvas` and the rest of the roughly 6–7k movable painting lines) get
   dedicated painter PRs, sequenced so they do not collide. The trader chose
   this explicitly: he accepts the cost to finish painting the right way.

## Safety fences for R1

These land with the PR that creates `shell-runtime`, not later:

- **Trading-lock paths.** A test shows the trading-lock, day and paper-state file
  paths are identical before and after the move. The test-scratch location is
  injected by the caller and is never a `cfg(test)` inside `shell-runtime`, so an
  `app` test can never reach the trader's real files and a release build can
  never point the lock at scratch.
- **Test features stay in dev tables.** A guard keeps `shell-runtime`'s test-only
  features (such as `test-support` or a scenario harness) out of every
  non-dev dependency table, because a workspace build unifies features.
- **No egui in the runtime.** A guard bans the UI toolkit in `shell-runtime` with
  the headless guard's matcher (`headless::UI_TOOLKIT`), so the crate cannot turn
  into `app` without a window.
- The runtime is a library the shell calls once per frame. It may spawn workers
  behind channels but never owns the drain or order-routing loop, and the lock
  handle stays single-threaded.
- `durable-write` scans the shell-layer crates, so a raw file write that moves
  out of `app` does not leave the scan.

## Consequences

- The rules match the code: non-egui wiring has a legal home outside egui, and
  no remedy sends it back into `app`.
- Expected numbers, which the panel holds loosely: `app` production lines from
  66.1k to about 58–60k; egui's share of chart painting from about 57% to about
  20%.
- Every painter that moves is reusable by any shell, web included. The runtime
  serves a native second shell only, because `feed` links tokio.
- The largest remaining cost is still the roughly 96k `app` test lines, which
  neither move touches.

## Rejected options

- **A first, including the `Tab`/`ChartPane`/`PaperTrading` move.** It needs
  about 120 egui methods behind extension traits and `pub` fields reached by more
  than 100 test files. A reviewer reads both as a smell, and it helps a native
  shell only. Held until a second shell exists. See the 2026-12-16 amendment for
  the wiring that may leave without these types.
- **B alone, no runtime crate** (the devil's advocate). A crate whose only
  consumer is `app` can read as "`app` with a manifest", and `app` plus the
  runtime adds up to the same total. Answered by capping the runtime to cold
  tiers, making painters the main line, and fixing the rules first: the
  contradiction in the rules is what a new contributor reads first, and today it
  plants thread and file-system code in `app` on every feature PR.
- **D, keep moving code piecemeal under the old rules.** Those moves kept failing
  because the rules sent the code back into `app`.
- **A stop line after P5,** with later painters riding on feature PRs (the cost
  lens). Overruled by the trader, who wants the remaining painting done in
  dedicated PRs.

## Amendment, 2026-12-16: wiring generic over `TabShell`

Decided by the project's coordinator. `Tab`, `ChartPane` and `PaperTrading` do
not move, but wiring that reads only `PaneCore` and other non-egui state of
`quantick_session::tab::Tab<S: TabShell>` may become generic over `S: TabShell`
and leave `ui-egui`, as `control-handlers`' `tab_doors.rs` already does.

- Read adapters move to their headless owner, the crate whose port they
  implement (`control-handlers` or `ui-model`).
- Shell adapters that read the clock, entropy or operator paths move to
  `shell-runtime`.
- The egui surfaces they borrow (toast, dock, rail, favorites, inspector,
  inline edit) are reached through small chrome ports that `ui-egui`
  implements.

No new holder type is needed: `Tab` already keeps its egui state behind
`S::Ui` and `S::Pane`, so the seam exists.
