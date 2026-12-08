# What the sizes mean

Numbers measured on `origin/main` at `0a1389f10` (2026-12-07). They drift; the
commands below remeasure them. The point is to show where the code lives, not
to claim a ratio is good.

## Measurements

"Production" means the lines that ship in the binary, counted by
`quantick-guards`: everything outside `#[cfg(test)]` modules, `tests/`,
`tests.rs` and `*_tests.rs`. "Test" is all physical `.rs` lines of the group
minus production, so it includes test helpers.

| Group (crates) | Production | Test |
| --- | ---: | ---: |
| Engine and domain core: engine, orderflow, orderbook, indicators, pine, chart, replay, sources, stores, strategy, trading, sim, paper, session, layers, drawings, chart-interaction, alerts, appearance, backpressure, workspace | 194,437 | 187,052 |
| Control plane: control, control-handlers, control-host, control-local, operability, mcp | 66,340 | 38,126 |
| Headless UI models: ui-model | 25,240 | 23,827 |
| App shell: app | 66,190 | 104,409 |

The whole workspace is 394,788 production lines (including feeds, gateway,
platform, backtest and guards, which are in no row above). `app` is 16% of it.

**App and egui.** `quantick-guards --report` prints `app.lines.without_egui`:
12,357 of `app`'s 66,190 production lines live in files or items that do not
paint or build widgets. So about 54,000 lines (81%) are egui and eframe
painting and widgets, which is what a shell is. The 12,357 are not yet moved
out; the `app-ui-free` and `app-lines` ratchets only let the numbers tighten.

**App tests.** Most of `app`'s 104,000 test lines test egui drawing and the
wiring to the gateway and the control plane: by a rough text match, about 95%
sit in files that mention egui, eframe or the gateway. The logic itself is
tested in the owner crates (engine, orderflow, session, ui-model, ...), where
tests need no window.

## The control plane

Quantick can be operated without a hand: every capability a human reaches by
mouse also has a named call, a readable result and a registry entry, so an
agent can drive and observe the whole app over MCP. `control` holds the
contracts, `control-handlers` the implementations, `control-host` and
`control-local` the transport, `mcp` the server. It is large because it
mirrors the feature surface of the whole product, once per capability. The
generated list is
[control-plane/capability-inventory.md](../control-plane/capability-inventory.md).

## Known weak spots

- `control-handlers` (48,338 production lines) is a hub: it depends on 21
  other quantick crates and touches almost every domain. It is a handler per
  capability, not one tangled module, but it is the crate most likely to
  conflict with every change.
- Some `app` tests still duplicate owner-crate tests. They are being moved
  down to the owner crates, and until that finishes the app test figure
  overstates what only the shell can test.
- The 12,357 non-egui `app` lines are not all misplaced. Part of them is wiring
  that must stay in the shell layer: only it may link the `feed` runtime, so
  the adapters that hand a tab's feed link to the headless owners live there,
  in `app` until `shell-runtime` exists. The rest is logic
  that belongs in a headless crate, and it moves when a change touches it.
- The rule files and CI are heavy for a newcomer. [START_HERE.md](../START_HERE.md)
  says what you can ignore.

Where shell wiring and chart painting go next: [ADR 0001](decisions/0001-shell-layer-and-painter-extraction.md).

## Remeasure

```sh
cargo build -p quantick-guards
cargo run -q -p quantick-guards -- --report | grep -E "crate.lines|without_egui"
# test lines: physical lines of a crate's .rs files minus its crate.lines row
find crates/<name> -name '*.rs' | xargs cat | wc -l
```
