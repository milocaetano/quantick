# How a capability docks

Every capability is one named call. An agent reaches it through the gateway and the trader's hand through the window, and both run the same handler, so they get the same checks, the same refusals and the same journal row. The guard `crates/guards/src/docking.rs` keeps the ways around it from growing.

## Dock one

1. **Name it** in `crates/control-wire/src/<family>.rs`: the input type, the id, and a `CommandId<Input>` const if a surface will send it. The const ties the id to the input its call decodes, so a surface cannot send the wrong one. Build the spec's id from it (`id: MY_COMMAND.id`), so the two cannot name different calls. `define_capability!` declares the id, the types and the spec in one block (a `CommandId` const goes beside it) and tests the types itself, so the wire test catalogue needs no edit; a type declared by hand adds its name to `crates/control-wire/tests/common/catalog.rs`, and a test fails until it does.
2. **Write the call** in `crates/control-handlers/src/<family>.rs`: `impl<H: Lend<MyFamily> + ?Sized> Call<H> for MyInput`, with a `CallSpec` and `run`. `CallSpec::traced` puts the call in a replay's control trace, `journaled` does that and leaves one journal row for each success, and `untraced` does neither. A call that journals only when something moved records its own row inside `run`.
3. **Dock it** in the family's free `register` fn with `dock_call`. What the spec cannot say (a version, a schema, a posture) goes in the call's `PUBLISH`.
4. **Send it by hand** as an `Invoke`: a surface returns `HostEffect::Hand(invoke)`, a menu row or shortcut records `MenuCommand::Invoke`, and window code calls `Hand::invoke`, or `hand_calls::run_all` when a refusal should be toasted. If the hand may do what an agent may not, check `cx.by_hand()` in the call and test both.
   Every one of these is the same path; see [One path from the hand](#one-path-from-the-hand).
5. **List what an agent reads**: a `READBACKS` row in the family's wire or handler file. A `BEHAVIOURS` row only for a hotkey, menu row, tool or button, for an act that takes several calls, or for an exclusion.

A drawing tool an agent can place needs none of these steps: add one row to the table in `crates/control-handlers/src/annotate/tools.rs`, which gives it the id, the call, the matrix row and the readback, and add the tool to the test its `proof` names. The tool itself is still its own file in `crates/drawings/src/tools/`, named in `register_drawing_tools!`.

A pane setting kept on the price view or the footprint needs none of these steps either: add one row to `PANE_SETTINGS` in `crates/stores/src/pane_setting.rs`, and to `SETTABLE_SETTINGS` beside it for a price-view switch an agent may set. An agent then reads it by id in `chart.summary` `panes[].settings` with no other file to edit; do not add a typed wire field for it.

An on/off switch in the Settings window needs none of these steps either: add one row to `setting_switches!` in `crates/control-wire/src/settings_sections.rs`, and name it in the description of `settings.set` in `crates/control-handlers/src/desk.rs`, which an agent reads. The row gives it its line on the page, its name in `settings.set` and in the answer, its saved value and its row of the behaviour matrix. The desk saves it by name, only while it is off its default; the three switches that had a field in the file before the table keep it. The code that acts on it reads `switches.on(..)`, and an agent reads it from the answer of a `settings.set` that names nothing. A switch whose value belongs to another owner, as the two history switches do, also adds that owner to `shown_switches` and to `settle`.

A bare key at the right end of the order-flow band, beside the gear and the lamp, is one row of `BAND_KEYS` in `crates/ui-model/src/pane_header/scene.rs`. With its state on `OrderFlowPanel` and its call already docked, a key that sets the panel directly, as the lamp does, costs 3 source files (8 before the table): that row, the `PanelControl` variant and state in `crates/workspace/src/orderflow_panel.rs`, and the `scene_row` arm an agent reads in `crates/control-handlers/src/orderflow_settings.rs`. A key that sends its call, as the gear does and a new one should unless [What stays, and why](#what-stays-and-why) excuses it, costs 6 (11 before): a new `PaneAsk` adds `pane_ask.rs`, `command.rs` and `canvas_wiring.rs`.

A new family also needs:

- an owner port, the trait its calls act through;
- a marker with `impl Family`, whose `Lent<'a>` is `Box<dyn Port + 'a>`, never an `Option`: a window has every owner it lends;
- the port's impl on what the shell lends, and its conversion into `Lent`;
- one row in `control_families!` (`crates/control-wire/src/manifest.rs`);
- one `+ Lend<MyFamily>` line in `StandardHost` (`crates/control-handlers/src/standard.rs`), the list of what the whole registry needs.

It needs no host trait. One blanket impl in `crates/control-handlers/src/lend.rs` lends every family from any window that lends its calls. `alerts.rs` is a whole family to copy; `script_alarms.rs` is one call.

## What each addition costs

Production files, tests aside; paths are under `crates/`, here and in the next section.

| Addition | Edits | Where to check |
| --- | --- | --- |
| A call on an owner that already has the operation | 2 files, 4 edits: the wire block (input, answer, id, spec) and the readback row in `control-wire`; `impl Call` and the `dock_call` line in `control-handlers`. A `BEHAVIOURS` row too when the hand reaches it | `chart.price_axis.open.set`, in the `price_axis.rs` of both crates |
| An on/off Settings switch | 2 files, saving included (11 before the table): its row in `setting_switches!` in `control-wire/src/settings_sections.rs`, and its name in the description of `settings.set` in `control-handlers/src/desk.rs`; plus the behaviour it sets, which reads `switches.on(..)` from `WorkspaceRuntime` | `PerfReadings` |
| Any other Settings row on state the window owns, on the existing `settings.set` call | 8 files in 5 crates: `control-wire` (`settings_sections.rs`), `control-handlers` (`settings.rs`, `desk.rs`), `shell-runtime` (the field, `workspace_owners.rs`, `workspace_owners/desk.rs`), `ui-model` (`settings_window.rs`), `ui-egui` (`app.rs`). Saving it adds 3 files: `arrangement_adapter.rs`, `tab_record.rs`, `arrangement_document.rs` | `git grep -nE 'record_deals\|RecordDeals' -- 'crates/*.rs'` |
| A new call on state the window owns | the first row, plus a method on the owner port, its impl under `shell-runtime/src/workspace_owners/`, the field lent in `workspace_owners.rs` and in `ui-egui/src/app.rs` | the same grep |
| A bare key on the order-flow band whose call exists | 3 files when it sets the panel directly, 6 when it sends the call; [Dock one](#dock-one) names them | `BAND_KEYS` in `ui-model/src/pane_header/scene.rs` |
| A toolbar button whose call exists | 4 files: a `ToolbarAction` variant and its `invoke` arm in `ui-model/src/chrome/toolbar.rs`, its arm in the exhaustive match of `ui-egui/src/app/chrome/toolbar.rs`, the button in `ui-egui/src/toolbar.rs` or under `toolbar/`, its key in the call's `BEHAVIOURS` row in `control-handlers` | `git grep -n PaperReverse -- crates` |
| A pane setting on the price view or footprint | 1 file, `stores/src/pane_setting.rs`: the setting and its entry in `PANE_SETTINGS` (and `SETTABLE_SETTINGS`), plus the behaviour it sets | `PRICE_AXIS` |
| A bar type | a definition file and one `register!` line in `engine/src/bar_registry/definitions/`; a new `BarBuilder` is its own file, exported in `lib.rs` | `definitions/renko.rs`, `renko.rs` |

## Why a command travels this path

One layer switch from a pane's menu:

| Step | Where | What it is for |
| --- | --- | --- |
| The menu's choice becomes a typed call | `settle_pane_asks` in `ui-egui/src/app/canvas_wiring.rs`, `layer_call` in `control-wire/src/layers.rs` | the input type and the id cannot disagree |
| `run_all` sends it as `Human` | `run_all` in `shell-runtime/src/hand_calls.rs`, `invoke` in `ui-egui/src/app/control_host/mod.rs` | a refusal reaches the toast |
| `invoke_local_action` calls `prepare` | `invoke_local_action` in `shell-runtime/src/control_hosting/gateway/local_action.rs` | the one entry for every origin |
| Look up, validate | `prepare` in `control-handlers/src/local_invoke.rs` | an unknown id or a bad input stops here |
| Resolve | `prepare` in `local_invoke.rs` | "the bar under the pointer" becomes a named bar; only `dock_resolved` calls change their input |
| Write the intent | `prepare` in `local_invoke.rs` | the trace has the act before it happens; only for a traced call on a replaying tab |
| Run | `run` for `SetVisibilityInput` in `control-handlers/src/layers.rs` | refuse a blocked layer, journal the result |
| Lend the owner | `run` in `layers.rs`, `lend` in `lend.rs`, `switch_chart_layer` in `shell-runtime/src/workspace_owners/style.rs` | the window is borrowed for one call |
| Finish | `finish` in `local_invoke.rs` | check the answer, write the result line |

The hand, MCP and a replay share it from `invoke_local_action` on: an agent's request enters at `execute_on_ui` in `shell-runtime/src/control_hosting/gateway.rs`, after its permission check, and a replayed trace at `service_replay_trace` in `local_action.rs`.

**Traits.** `Lend` has one production impl, the blanket in `lend.rs`; other `impl` headers name `Lend` only as a bound. A `control-handlers` trait with one production impl is not by itself a spare layer. `shell-runtime` or `ui-egui` implements it for a type `control-handlers` cannot name, or `control-handlers` does: a fake then runs a handler without a window or a session tab, or the trait names a set of bounds or hides a type parameter, as `Aliased`, `IndicatorOwner`, `StandardHost`, `TradeDesk` and `WorkerReadPort` do.

**Launch hooks.** `QUANTICK_*` names are declared with `declare_hooks!`; `python tools/ci/hook_declarations.py [word]...` lists them with their owner files. Those in `ui-egui/src/launch.rs` are operator settings that every build reads; the others exist only in harness builds, for scripted captures. Some of those run a registered call as an agent, through `run_hook_action`: as `Op::Call` in `ui-model/src/launch_scenario.rs`, and `QUANTICK_CONTROL_ANNOTATE` and `QUANTICK_CONTROL_NOTIFY`. Others act as the hand, among them `QUANTICK_CONTROL_MARK`, `QUANTICK_CANVAS_ACTS`, `QUANTICK_WINDOW`, `QUANTICK_DISCIPLINE=window`, `QUANTICK_STRATEGY_DESCRIBE` and a row picked by `QUANTICK_PANE_MENU`. `QUANTICK_CONTROL_EVIDENCE` runs a registered read. Most others set a path, a fault, a budget, scripted input or what the first frames show; each row describes its hook.

## One path from the hand

Every act by hand that has an exact call goes through one entry: `Hand::invoke(Invoke)`, in `crates/shell-runtime/src/hand_calls.rs`. A call is exact when it does what the click did, journal and trace rows included. The window's implementation runs `control_action` as `Human`, which lends the gateway and runs the registered handler. `Hand` takes no origin, so code holding it can only act as the trader.

The caller decides what becomes of the answer, and the code shows which it chose:

- **The trader is told.** `run_all` runs calls and toasts each refusal. `toast_refusal` does the same for one answer, for a caller that also uses it.
- **The caller stays silent.** It writes `_ = window.invoke(call)`. Most toolbar buttons, the trade buttons and keys (the desk toasts its own refusal), replay transport, the palette's shortcuts and Esc on a running history drop the answer, refusal included. Silence is a choice at that call, not something the entry does.
- **Another place shows it.** The alert editor shows its own refusal, and the Settings window's theme menu keeps one that `settings_call` also toasts; the mark logs its own; the discipline window shows why a Save or Restore was refused, and saves nothing.
- **There is no access to call through.** With control access not installed, or without an identity, the discipline window applies Save and Restore to the lock itself, with no journal row.

The other names a reader meets are not second paths:

- `HostEffect::Hand` carries an `Invoke` from a surface that is still painting; the frame hands it to `run_all` once painting ends.
- `strategy_desk` and `market_palette` pick the call for an act and send it through `Hand::invoke`, or hand the act to its owner when no call expresses it. `window_act` always has a call, and so does every row Settings draws but the Agent access ones, which only the window carries out.
- An agent's request and a replayed trace are not the hand; nor is a launch hook, except those that act as the hand, such as the ones named under [launch hooks](#why-a-command-travels-this-path). Hooks that run a call as an agent go through `run_hook_action` to `control_action`; requests and traces already hold the gateway and call its `invoke_local_action`, where every origin meets.

Adding an indicator shows the route. The picker's choice reaches `apply_toolbar_action` through the frame's late effects, `indicator_ops::toolbar_act` names the call for the focused pane, and `Hand::invoke` runs it. A refusal is toasted; an add that lands unfolds the legend.

Some acts stay on an owner, for one of two reasons. Either no exact call exists: a script from the picker, hiding an indicator that is not saved, not loaded or in error, removing one that is neither saved nor an operator's overlay, and the recorder's folder and day. Or the nearest call adds a journal row the click does not leave: the `orders` notice opens the account list, and `dock.tab.open` would journal it. The code that sends such an act names its owner. The rest are listed under [What stays, and why](#what-stays-and-why).

## Why it has this shape

- **Calls are generic over the host `H`.** Handing `run` only its owner would be simpler, but some calls borrow two owners or read the tabs as well. With two families in one bound, name the one you mean: `Lend::<F>::lend(host)`.
- **`register` is a free fn, not a `Family` method.** Each family needs different bounds, and a trait method bounded only by `Lend<Self>` cannot carry them (E0276).
- **The lend stays a hop.** It splits the window's borrow for the length of one call. A type that lends its calls cannot also implement `Lend<F>` by hand (E0119), so only a test fake that is not a lender does.
- **Direction holds.** A handler sees only ports declared at its rank or below; the shell implements them above it.
- **Per-trade and per-frame work is never a call.** A call goes through admission, JSON and the control trace, which a hot path cannot afford.

## What is converted

Every family. The guard needs no list of families or handler files, so a new file is held to the same rules with no row to add. It caps host traits in `control-handlers`, `HostEffect` arms and the fields of `QuantickApp`, and refuses each token in `BANNED` in one folder's production code, outside the few files that ban excepts.

The trader's own trades leave no row in a replay's trace (`ReplayTrace::AgentsOnly`): a rerun must not place his practice again. Nor does placing, sizing or folding a chart, or loading older candles, by hand, which never left one. An agent's are recorded.

## What stays, and why

**Owner ports named `*Host`.** `MarketTabHost`, `ScriptStrategyHost` and `StrategyDeskHost` lend one tab by index beside plain reads, and `NativeWindowHost` has default bodies for a shell with one window. None is a per-family copy of the lend. `StandardHost` is not one of them: it only names the bounds the whole registry needs, and the cap has room for it.

**Edits an owner makes while it paints.** A drag or a typed value changes state on every frame it moves: chart style, footprint and indicator settings, a chart pane's pan and zoom, the order-flow panel's width, folds and close button. The owner applies them directly. A call for each frame would flood the trace and could land a frame late.

**Effects local to the window.** Prompts, rename boxes, pickers, menus, sound auditions, the native title bar and dragging tabs change nothing an agent needs to repeat. Some `HostEffect` arms carry them, and alert edits use their own so that the answer returns to the editor that asked.

**`HostEffect::MarketPalette`.** The palette sends a call for every act but a roll, which by hand leaves no status note. Keeping the trader's clicks unchanged was preferred.

**Trades from the ticket, the position card and the discipline window.** Their calls exist, but these widgets still send to the tab's desk themselves ([#2179](https://github.com/milocaetano/quantick/issues/2179)).

**Acts with no exact call.**

- Hiding or locking every drawing, because `annotate.drawings.set_all` only shows or unlocks all.
- Edits to one drawing from its bar, the manager or the rail, because the calls add journal rows a hand edit does not leave today.
- A pane header's layer, view, window and bubble-size controls, which save the asset's settings by a different path from the calls.
- A pane header's white or dark ground lamp, because its call would add a trace row to a hand press and flip the ground one frame later.
- Reconnect and Reload in the feed notice. They run before the frame settles paper orders, and a call would run after.
- Workspace rows, which open prompts and already journal as the hand through the same operations the calls use.
- Show where the desk is saved, which opens the system file manager; the threat model refuses an agent starting a process.
- Open a recent desk, which reads a file by path; the threat model refuses an agent an arbitrary file.
- Arming a drawn strategy from its popup (`HostEffect::StrategyPopup`). `strategy.script.arm` arms a script, not a preset form on a drawing, and `strategy.desk.arm` and `.duplicate` only act on a strategy that already exists.
- Adding a script from the indicator picker, opening a recorded file, undoing a drawing, and deleting a layout, which has no call because no policy admits a destructive one yet.

Convert one of these only when the call matches in effect, target, order, toast, refusal and saved state. If it does not, change the call first.

## Not calls

- **Providers** are implementations picked from a table: drawing tools, bar types, indicators, render packages, alert operators, feeds and venues. Each kind keeps its own trait and table, named in `.claude/skills/new-extension/SKILL.md`.
- **Order-flow history lives on a worker thread.** A read of it must come from a snapshot the worker published, never from a request to the worker: `run` answers in the same call, and an answer that depended on when the worker replied would not be reproducible. `FlowRead` in `orderflow-core` is the contract for such a read and has no production reader yet.
- **The order gate** (`OrderGate` in `crates/plugin-api/src/lib.rs`) is the question a trading lock answers before an entry goes. Any other extension that is late or absent is skipped; this one is not. While a lock that should be on has no answer, an entry, or a stop moved away, is refused with the reason and what to do (`crates/paper/src/trading_lock/required.rs`). An exit never asks. The gate answers in the same call, so it must never wait.
- **A lamp in the top bar** (`TopBar` in `crates/plugin-api/src/top_bar.rs`) is a built-in plugin's folder under `plugins/`, a workspace member that `control-handlers` links, and one line in `crates/control-handlers/src/built_in.rs`; `plugin.list` names it with its doors and calls. It answers with plain data; quantick draws it, lays the kill switch over it and sends the card's buttons as the trader's hand, only the calls the plugin lists.
- **A plugin's texts** (`Storage` in `crates/plugin-api/src/storage.rs`): the plugin says which it takes; quantick keeps them in one file per plugin (`crates/stores/src/plugin_records.rs`) and answers `plugin.storage.*`, which name the plugin by id. The plugin never sees the file.
- **A plugin's commands**, if they come, are known only at run time, so they cannot be `Call` impls. They must still enter the same registry and pass the same grants, and a plugin must never hold more than an agent may or arm trading.
