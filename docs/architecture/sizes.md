# What the sizes mean

Numbers measured on `origin/main` at `3e4d75112` (2026-12-09). They drift; the
commands below remeasure them. The point is to show where the code lives, not
to claim a ratio is good.

## Measurements

"Production" means the lines that ship in the binary, counted by
`quantick-guards`: everything outside `#[cfg(test)]` modules, `tests/`,
`tests.rs` and `*_tests.rs`. "Test" is all physical `.rs` lines of the group
minus production, so it includes test helpers.

| Group (crates) | Production | Test |
| --- | ---: | ---: |
| Engine and domain core: engine, orderflow, orderbook, indicators, pine, chart, replay, sources, stores, strategy, trading, sim, paper, session, layers, drawings, chart-interaction, alerts, appearance, backpressure, workspace | 201,897 | 193,821 |
| Control plane: control, control-handlers, control-host, control-local, operability, mcp | 66,373 | 38,298 |
| Headless UI models: ui-model | 28,184 | 26,238 |
| App shell: ui-egui | 62,244 | 98,253 |

The whole workspace is 404,352 production lines (including feeds, gateway,
platform, backtest and guards, which are in no row above). `ui-egui` is 15% of it.

**Shell and egui.** `quantick-guards --report` prints `ui-egui.lines.without_egui`:
12,189 of `ui-egui`'s 62,244 production lines live in files or items that do not
paint or build widgets. So 50,055 lines (80%) are egui and eframe
painting and widgets, which is what a shell is. The 12,189 are not yet moved
out; the `app-ui-free` and `app-lines` ratchets only let the numbers tighten.

**Shell tests.** Most of `ui-egui`'s 98,253 test lines test egui drawing and the
wiring to the gateway and the control plane. The logic itself is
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

- `control-handlers` (48,337 production lines) is a hub: it depends on 21
  other quantick crates and touches almost every domain. It is a handler per
  capability, not one tangled module, but it is the crate most likely to
  conflict with every change.
- Some `ui-egui` tests still duplicate owner-crate tests. They are being moved
  down to the owner crates, and until that finishes the shell test figure
  overstates what only the shell can test. The `ui-test-lines` ratchet
  (`crates/guards/src/ui_tests.rs`) caps that figure, drawn from the same
  "Test" lines as the table less blank, `use` and `mod x;` lines, so a split
  by behaviour leaves it flat and it only falls; `ui-test-files` caps each test file
  at 1,000 lines, and the files over it are signed exceptions that `--tighten`
  lowers or drops as they are split.
- The 12,189 non-egui `ui-egui` lines are not all misplaced. Part of them is wiring
  that must stay in the shell layer: only it may link the `feed` runtime, so
  the adapters that hand a tab's feed link to the headless owners live there,
  in `ui-egui` or, without egui, in `shell-runtime`. The rest is logic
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
