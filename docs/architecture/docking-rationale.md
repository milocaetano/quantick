# Why docking has this shape

Background to [How a capability docks](docking-shape.md), which holds the rules. Paths are under `crates/`.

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

## What is converted

Every family. The guard needs no list of families or handler files, so a new file is held to the same rules with no row to add. It caps host traits in `control-handlers`, `HostEffect` arms and the fields of `QuantickApp`, and refuses each token in `BANNED` in one folder's production code, outside the few files that ban excepts.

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
