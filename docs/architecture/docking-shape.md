# How a capability docks

Every capability is one named call. An agent reaches it through the gateway and the trader's hand through the window, and both run the same handler, so they get the same checks, the same refusals and the same journal row. The guard `crates/guards/src/docking.rs` keeps the older ways from coming back.

## Dock one

1. **Name it** in `crates/control-wire/src/<family>.rs`: the input type, the id, and a `CommandId<Input>` const if a surface will send it. The const ties the id to the input its call decodes, so a surface cannot send the wrong one.
2. **Write the call** in `crates/control-handlers/src/<family>.rs`: `impl<H: Lend<MyFamily> + ?Sized> Call<H> for MyInput`, with a `CallSpec` and `run`. `CallSpec::traced` puts the call in a replay's control trace, `journaled` does that and leaves one journal row for each success, and `untraced` does neither. A call that journals only when something moved records its own row inside `run`.
3. **Dock it** in the family's free `register` fn with `dock_call`. Use `dock_command` when it has a `CommandId`, so the two cannot name different calls.
4. **Send it by hand** as an `Invoke`: a surface returns `HostEffect::Hand(invoke)`, a menu row or shortcut records `MenuCommand::Invoke`, and window code calls `shell_runtime::hand_calls::run` or `run_all`, which toasts a refusal. If the hand may do what an agent may not, check `cx.by_hand()` in the call and test both.
5. **List what an agent reads**: `READBACKS` and `BEHAVIOURS` beside the call.

A new family also needs:

- an owner port, the trait its calls act through;
- a marker with `impl Family`, whose `Lent<'a>` is `Box<dyn Port + 'a>`, or an `Option` of it where a window may have none;
- the port's impl on what the shell lends, and its conversion into `Lent`;
- one row in `control_families!` (`crates/control-wire/src/manifest.rs`).

It needs no host trait. One blanket impl in `crates/control-handlers/src/lend.rs` lends every family from any window that lends its calls. `alerts.rs` is a whole family to copy; `script_alarms.rs` is one call.

## Why it has this shape

- **Calls are generic over the host `H`.** Handing `run` only its owner would be simpler, but some calls borrow two owners or read the tabs as well. With two families in one bound, name the one you mean: `Lend::<F>::lend(host)`.
- **`register` is a free fn, not a `Family` method.** Each family needs different bounds, and a trait method bounded only by `Lend<Self>` cannot carry them (E0276).
- **The lend stays a hop.** It splits the window's borrow for the length of one call. A type that lends its calls cannot also implement `Lend<F>` by hand (E0119), so only a test fake that is not a lender does.
- **Direction holds.** A handler sees only ports declared at its rank or below; the shell implements them above it.
- **Per-trade and per-frame work is never a call.** A call goes through admission, JSON and the control trace, which a hot path cannot afford.

## What is converted

Every family except trade, listed file by file in `CONVERTED`. Three of the older ways are finished: a `lent_host!` host trait, a `UiCommand` variant and a handler registered by hand. The guard refuses them everywhere but trade's own file and the `UiCommand` declaration, and no raise lifts that.

## What stays, and why

**Trade.** Orders, the account, the kill switch and the lock dock through `PaperHost`, and the window sends them as `UiCommand::Trade`. They were left out on purpose: a change there needs its own review of every lock test. `session_journal_export.rs` docks from trade's `register`, so it stays with it.

**Owner ports named `*Host`.** `MarketTabHost`, `ScriptStrategyHost` and `StrategyDeskHost` lend one tab by index beside plain reads, and `NativeWindowHost` has default bodies for a shell with one window. None is a per-family copy of the lend. `StandardHost` only names the bounds the whole registry needs.

**Edits an owner makes while it paints.** A drag or a typed value changes state on every frame it moves: chart style, footprint and indicator settings, a chart pane's pan and zoom, the order-flow panel's width, folds and close button. The owner applies them directly. A call for each frame would flood the trace and could land a frame late.

**Effects local to the window.** Prompts, rename boxes, pickers, menus, sound auditions, the native title bar and dragging tabs change nothing an agent needs to repeat. Some `HostEffect` arms carry them, and alert edits use their own so that the answer returns to the editor that asked.

**`HostEffect::MarketPalette`.** The palette sends a call wherever one matches exactly. Picking an open tab and rolling a contract do not match: `layout.market_tab.select` names a window and brings it forward, and the roll by hand leaves no status note. Keeping the trader's clicks unchanged was preferred.

**Acts with no exact call.**

- Hiding or locking every drawing, because `annotate.drawings.set_all` only shows or unlocks all.
- Edits to one drawing from its bar, the manager or the rail, because the calls add journal rows a hand edit does not leave today.
- A pane header's layer, view, window, lights and sample controls, which save the asset's settings by a different path from the calls.
- Reconnect and Reload in the feed notice. They run before the frame settles paper orders, and a call would run after.
- Workspace rows, which open prompts and already journal as the hand through the same operations the calls use.
- Adding a script from the indicator picker, opening a recorded file, undoing a drawing, and deleting a layout, which has no call because no policy admits a destructive one yet.

Convert one of these only when the call matches in effect, target, order, toast, refusal and saved state. If it does not, change the call first.

## Not calls

- **Providers** are implementations picked from a table: drawing tools, bar types, indicators, render packages, alert operators, feeds and venues. Each kind keeps its own trait and table, named in `.claude/skills/new-extension/SKILL.md`.
- **Order-flow history lives on a worker thread.** A read of it must come from a snapshot the worker published, never from a request to the worker: `run` answers in the same call, and an answer that depended on when the worker replied would not be reproducible. `FlowRead` in `orderflow-core` is the contract for such a read and has no production reader yet.
- **A plugin's commands**, if they come, are known only at run time, so they cannot be `Call` impls. They must still enter the same registry and pass the same grants, and a plugin must never hold more than an agent may or arm trading.
