# Creating a plugin

A new broker, data source or feature is a plugin: one folder that says what it offers in `plugin.toml`. quantick starts it, asks it and paints what it answers. It never reaches into quantick, and quantick never knows it by name.

## Which kind

1. It needs a network, a device, files or another application (a broker, data, orders, a download): a **program**, in any language, in its own process.
2. Anything else (screen, indicator, alarm, strategy, lock, drawing on a chart): **scripts**, in JavaScript, run inside quantick.
3. It needs both: one folder with both (not built yet).
4. Neither fits: stop and propose one door. Never a DLL, a new crate, or code compiled into quantick.

| | Scripts | Program |
|---|---|---|
| Can reach | only the calls quantick lists | everything the user can: installing one means trusting it |
| Read | [PANELS.md](PANELS.md) for a screen, [quantick.d.ts](../../crates/indicators/src/quantick.d.ts) for a chart | [PROTOCOL.md](PROTOCOL.md); orders also [EXECUTION.md](EXECUTION.md) and [CORE.md](CORE.md) |
| Copy | no example yet | [`plugins/cedro`](../../plugins/cedro) |

quantick finds a folder at `plugins/<id>/` in its data folder (`QUANTICK_DATA_DIR` moves it).

Do not copy what is compiled into quantick: the `feed-*` and `broker-*` crates, `plugins/trade-notes` and `plugins/trading-lock`.

## Shipped with quantick

quantick also reads `plugins/<id>/` beside its executable, read only. A program there is on until the user turns it off; an upgrade replaces the folder and keeps the switch and the data folder; the user's own folder of the same id is used instead. [`tools/release/build.py`](../../tools/release/build.py) lists what ships, packs it in a release and, run without arguments, builds the app with it locally.

## Rules

Every plugin

1. All of it is in its folder: code, words, look, tests and a README. The id never changes.
2. Its pull request changes nothing outside the folder. A door it lacks comes first, in a pull request of its own.
3. A door is generic: another plugin could use it unchanged, and no name in it comes from the feature.
4. Missing, late or inferred data is said, never filled in.
5. With the plugin off, removed or broken, quantick starts, opens every saved workspace and says what is missing.
6. No password, account or token in the folder, a log line or a notice.

Scripts

7. Use only documented names, and pass `script.check` where it applies.
8. Answer shapes; quantick paints. On a chart a drawing is anchored at a time and a price, never a pixel.
9. The same input gives the same answer: no clock, no randomness.
10. A screen never sends an order, an account call or a grant.

Programs

11. A Rust program links `quantick-plugin-protocol` and no other quantick crate (`plugin-conformance` in its tests and the [`plugins/kit`](../../plugins/kit) library aside), and never copies its types.
12. Send trades that are waiting together as one `trades_batch`, and book changes at most once every 16 ms. Never hold a trade back to fill a batch.
13. Answer `ping` always, and exit when the connection closes.
14. An unsupported ability is reported as `false`.
15. Installing grants no trading: the user does, in the config file. Order safety stays in quantick, and an order program passes every `plugin-conformance` scenario.

Messages and names

16. A published message, field, shape or key is never renamed, removed or given another meaning. Add an optional one.

## A new kind of chart

Try in this order: an indicator drawing on the chart there is; rows by price on that chart (door not built); a rule that says only after which trade a bar ends, quantick building the bar (door not built); a pane with its own axes (last resort, door not built). quantick always owns axes, zoom, crosshair and orders, and never waits for the plugin to drag.

## Not built yet

Open each with the first plugin that needs it, then delete its line here.

- Scripts and a program in one folder.
- A program that is neither market data nor orders.
- A little saved data for scripts, kept over a reinstall. A program has [a folder of its own](PROTOCOL.md#data-folder).
- A screen call beyond those [PANELS.md](PANELS.md#what-a-press-may-ask) lists. quantick decides which are allowed and what each may touch.
- A form and calls for the [settings](PROTOCOL.md#settings) a manifest declares.
- A notice naming a saved tab whose feed is gone (rule 5): only the log says it.
- `replay` as a part, and the chart doors above.
