# How a capability docks

Every capability is one named call. An agent reaches it through the gateway and the trader's hand through the window, and both run the same handler, so they get the same checks, the same refusals and the same journal row. The guard `crates/guards/src/docking.rs` keeps the ways around it from growing.

The path a call travels, the reasons and the acts that stay on an owner are in [docking-rationale.md](docking-rationale.md); read it only when you need them.

## Dock one

1. **Name it** in `crates/control-wire/src/<family>.rs`: the input type, the id, and a `CommandId<Input>` const if a surface will send it. The const ties the id to the input its call decodes, so a surface cannot send the wrong one. Build the spec's id from it (`id: MY_COMMAND.id`), so the two cannot name different calls. `define_capability!` declares the id, the types and the spec in one block (a `CommandId` const goes beside it) and tests the types itself, so the wire test catalogue needs no edit; a type declared by hand adds its name to `crates/control-wire/tests/common/catalog.rs`, and a test fails until it does.
2. **Write the call** in `crates/control-handlers/src/<family>.rs`: `impl<H: Lend<MyFamily> + ?Sized> Call<H> for MyInput`, with a `CallSpec` and `run`. `CallSpec::traced` puts the call in a replay's control trace, `journaled` does that and leaves one journal row for each success, and `untraced` does neither. A call that journals only when something moved records its own row inside `run`.
3. **Dock it** in the family's free `register` fn with `dock_call`. What the spec cannot say (a version, a schema, a posture) goes in the call's `PUBLISH`.
4. **Send it by hand** as an `Invoke`: a surface returns `HostEffect::Hand(invoke)`, a menu row or shortcut records `MenuCommand::Invoke`, and window code calls `Hand::invoke`, or `hand_calls::run_all` when a refusal should be toasted. If the hand may do what an agent may not, check `cx.by_hand()` in the call and test both.
   Every one of these is the same path; see [One path from the hand](docking-rationale.md#one-path-from-the-hand).
5. **List what an agent reads**: a `BEHAVIOURS` row only for a hotkey, menu row, tool or button, for an act that takes several calls, or for an exclusion. A call whose lost answer could cost money, protection or access also gets a `READBACKS` row in the family's wire or handler file; `retry_matrix::needs_row` decides which, and a test fails until the row is there.

A drawing tool an agent can place needs none of these steps: add one row to the table in `crates/control-handlers/src/annotate/tools.rs`, which gives it the id, the call and the matrix row, and add the tool to `LATER_SHAPES` in `annotate_tests.rs`. The tool itself is still its own file in `crates/drawings/src/tools/`, named in `register_drawing_tools!`.

A pane setting kept on the price view or the footprint needs none of these steps either: add one row to `PANE_SETTINGS` in `crates/stores/src/pane_setting.rs`, and to `SETTABLE_SETTINGS` beside it for a price-view switch an agent may set. An agent then reads it by id in `chart.summary` `panes[].settings` with no other file to edit; do not add a typed wire field for it.

An on/off switch in the Settings window needs none of these steps either: add one row to `setting_switches!` in `crates/control-wire/src/settings_sections.rs`, and name it in the description of `settings.set` in `crates/control-handlers/src/desk.rs`, which an agent reads. The row gives it its line on the page, its name in `settings.set` and in the answer, its saved value and its row of the behaviour matrix. The desk saves it by name, only while it is off its default; the three switches that had a field in the file before the table keep it. The code that acts on it reads `switches.on(..)`, and an agent reads it from the answer of a `settings.set` that names nothing. A switch whose value belongs to another owner, as the two history switches do, also adds that owner to `shown_switches` and to `settle`.

A bare key at the right end of the order-flow band, beside the gear and the lamp, is one row of `BAND_KEYS` in `crates/ui-model/src/pane_header/scene.rs`. With its state on `OrderFlowPanel` and its call already docked, a key that sets the panel directly, as the lamp does, costs 3 source files (8 before the table): that row, the `PanelControl` variant and state in `crates/workspace/src/orderflow_panel.rs`, and the `scene_row` arm an agent reads in `crates/control-handlers/src/orderflow_settings.rs`. A key that sends its call, as the gear does and a new one should unless [What stays, and why](docking-rationale.md#what-stays-and-why) excuses it, costs 6 (11 before): a new `PaneAsk` adds `pane_ask.rs`, `command.rs` and `canvas_wiring.rs`.

A new family also needs:

- an owner port, the trait its calls act through;
- a marker with `impl Family`, whose `Lent<'a>` is `Box<dyn Port + 'a>`, never an `Option`: a window has every owner it lends;
- the port's impl on what the shell lends, and its conversion into `Lent`;
- one row in `control_families!` (`crates/control-wire/src/manifest.rs`);
- one `+ Lend<MyFamily>` line in `StandardHost` (`crates/control-handlers/src/standard.rs`), the list of what the whole registry needs.

It needs no host trait. One blanket impl in `crates/control-handlers/src/lend.rs` lends every family from any window that lends its calls. `alerts.rs` is a whole family to copy; `script_alarms.rs` is one call.

Per-trade and per-frame work is never a call. A call goes through admission, JSON and the control trace, which a hot path cannot afford.

The trader's own trades leave no row in a replay's trace (`ReplayTrace::AgentsOnly`): a rerun must not place his practice again. Nor does placing, sizing or folding a chart, or loading older candles, by hand, which never left one. An agent's are recorded.

Convert an act that [stays on an owner](docking-rationale.md#what-stays-and-why) only when the call matches in effect, target, order, toast, refusal and saved state. If it does not, change the call first.

## What each addition costs

Production files, tests aside; paths are under `crates/`.

| Addition | Edits | Where to check |
| --- | --- | --- |
| A call on an owner that already has the operation | 2 files, 3 edits: the wire block (input, answer, id, spec) in `control-wire`; `impl Call` and the `dock_call` line in `control-handlers`. A `BEHAVIOURS` row too when the hand reaches it, and a readback row where step 5 asks | `chart.price_axis.open.set`, in the `price_axis.rs` of both crates |
| An on/off Settings switch | 2 files, saving included (11 before the table): its row in `setting_switches!` in `control-wire/src/settings_sections.rs`, and its name in the description of `settings.set` in `control-handlers/src/desk.rs`; plus the behaviour it sets, which reads `switches.on(..)` from `WorkspaceRuntime` | `PerfReadings` |
| Any other Settings row on state the window owns, on the existing `settings.set` call | 8 files in 5 crates: `control-wire` (`settings_sections.rs`), `control-handlers` (`settings.rs`, `desk.rs`), `shell-runtime` (the field, `workspace_owners.rs`, `workspace_owners/desk.rs`), `ui-model` (`settings_window.rs`), `ui-egui` (`app.rs`). Saving it adds 3 files: `arrangement_adapter.rs`, `tab_record.rs`, `arrangement_document.rs` | `git grep -nE 'progressive_history\|ProgressiveHistory' -- 'crates/*.rs'` |
| A new call on state the window owns | the first row, plus a method on the owner port, its impl under `shell-runtime/src/workspace_owners/`, the field lent in `workspace_owners.rs` and in `ui-egui/src/app.rs` | the same grep |
| A bare key on the order-flow band whose call exists | 3 files when it sets the panel directly, 6 when it sends the call; [Dock one](#dock-one) names them | `BAND_KEYS` in `ui-model/src/pane_header/scene.rs` |
| A toolbar button whose call exists | 4 files: a `ToolbarAction` variant and its `invoke` arm in `ui-model/src/chrome/toolbar.rs`, its arm in the exhaustive match of `ui-egui/src/app/chrome/toolbar.rs`, the button in `ui-egui/src/toolbar.rs` or under `toolbar/`, its key in the call's `BEHAVIOURS` row in `control-handlers` | `git grep -n PaperReverse -- crates` |
| A pane setting on the price view or footprint | 1 file, `stores/src/pane_setting.rs`: the setting and its entry in `PANE_SETTINGS` (and `SETTABLE_SETTINGS`), plus the behaviour it sets | `PRICE_AXIS` |
| A bar type | a definition file and one `register!` line in `engine/src/bar_registry/definitions/`; a new `BarBuilder` is its own file, exported in `lib.rs` | `definitions/renko.rs`, `renko.rs` |

## Not calls

- **Providers** are implementations picked from a table: drawing tools, bar types, indicators, render packages, alert operators, feeds and venues. Each kind keeps its own trait and table, named in `.claude/skills/new-extension/SKILL.md`. A new feed or venue is a [plugin](../plugins/README.md), not a row.
- **Order-flow history lives on a worker thread.** A read of it must come from a snapshot the worker published, never from a request to the worker: `run` answers in the same call, and an answer that depended on when the worker replied would not be reproducible. `FlowRead` in `orderflow-core` is the contract for such a read and has no production reader yet.
- **The order gate** (`OrderGate` in `crates/plugin-api/src/lib.rs`) is the question a trading lock answers before an entry goes. Any other extension that is late or absent is skipped; this one is not. While a lock that should be on has no answer, an entry, or a stop moved away, is refused with the reason and what to do (`crates/paper/src/trading_lock/required.rs`). An exit never asks. The gate answers in the same call, so it must never wait.
- **A lamp in the top bar** (`TopBar` in `crates/plugin-api/src/top_bar.rs`) is a door of the plugins compiled into quantick, which take no new one ([guide](../plugins/README.md)); `plugin.list` names it with its doors and calls. It answers with plain data; quantick draws it, lays the kill switch over it and sends the card's buttons as the trader's hand, only the calls the plugin lists.
- **A plugin's texts** (`Storage` in `crates/plugin-api/src/storage.rs`): the plugin says which it takes; quantick keeps them in one file per plugin (`crates/stores/src/plugin_records.rs`) and answers `plugin.storage.*`, which name the plugin by id. The plugin never sees the file.
- **A plugin's commands**, if they come, are known only at run time, so they cannot be `Call` impls. They must still enter the same registry and pass the same grants, and a plugin must never hold more than an agent may or arm trading.
