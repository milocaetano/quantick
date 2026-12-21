# One docking shape for every family

**Summary.** Today a capability docks through one of about 15 mechanisms that together ask an agent to learn about 45 concepts; alerts alone reaches its state by three different paths.
The proposal: VS Code's *contribution points plus a command registry*, with three nouns: **command** (today's `Call`), **provider** (an ops-table trait impl in a named table) and **contribution** (a data row naming a command); a family is one `Family` impl that docks all three from one row.
It removes about 28 concepts, one handler hop on each path and the UI's second path; the transport and lend hops stay because they are load-bearing. C1 moves from 5.15 to about 5.6, not more.

Measured at `8c876be56` with `grep -rn` over `crates/`, non-test code; Lend snippets compiled on stable. Proposal, not decision; the maintainer decides.

## 1. Inventory

| Mechanism | Families (count, examples) | Concepts to dock one new capability | Where |
| --- | --- | --- | --- |
| `UiCommand` + `execute` arms | 15 variants: alerts open, trade, canvas, desk, workspace | `UiCommand` variant, `UiCommandPort`, `execute` arm, `ui_command_host!` bound list | `crates/ui-model/src/command.rs:29`, `crates/shell-runtime/src/ui_commands.rs:82` |
| Surface effects to the window | 10 `HostEffect` arms: alerts, market palette, strategy popup, toast | `Model::Effects`, `HostEffect` arm, `LateEffects` field, `frame_calls` arm | `crates/ui-model/src/late_effects.rs:56,73`, `crates/ui-egui/src/app/frame_calls.rs:113` |
| Typed MCP `Call` | 88 `impl Call`; 126 non-test lines matching `dock_call(_with)?::<`: trade, desk, layout, replay | `Call`, `CallSpec`/`Spec`, `dock_call`, family `register` fn, `control_families!` row | `crates/control-handlers/src/call.rs:81`, `crates/control-wire/src/manifest.rs:19` |
| Hand-written MCP handler | 36 `.register(` and 25 `register_outside_replay(` (61, 4 of them in `call.rs`): alerts, notify, widgets, palette | descriptor, `parse`/`answer`/`journal_answer`, local `action!`/`mutation!` macros, `register` fn | 29 files in `crates/control-handlers/src` |
| Host/Owner/lend | 17 `lent_host!` uses; 42 `*Host` traits (25 in control-handlers, 8 of them hand-written); 15 `*Owner` traits; 27 port impls on `WorkspaceOwners` | owner port, `*Host` trait, `lent_host!`, `WorkspaceLender`, port impl on `WorkspaceOwners`, `impl From` | `crates/control-handlers/src/lend.rs`, `crates/shell-runtime/src/workspace_owners/window.rs` |
| Operability rows | 52 `BEHAVIOURS`, 45 `READBACKS` tables | `UiBehaviour`, `Readback`, `ui: BEHAVIOURS` flag | each handler file; `retry_matrix/rows.rs` |
| Window menu | 60 `RowId` refs, `MenuCommand` | `RowId` variant, `window_act_of_row` arm, `MenuCommand` arm | `crates/control-wire/src/window_menu.rs:16`, `crates/ui-egui/src/app/menu_bar/commands.rs:29` |
| Surfaces | 28 production catalog rows (49 with test probes) | `Model`, `View`, `surface_catalog!` row | `crates/ui-model/src/catalog.rs:8` |
| Drawing tools | about 25 | `MarkTool`, `register_drawing_tools!` | `crates/drawings/src/tools/mod.rs:28` |
| Bar types | 7 | `BarBuilder`, `BarDefinition`, `register!` | `crates/engine/src/bar_registry/definitions/mod.rs:3` |
| Native indicators | `NATIVES` entries | `Indicator`, `NATIVES` row, `pub use` | `crates/indicators/src/native/mod.rs` |
| Render packages, layers, alert operators | `PACKAGES`, 25 `LayerDescriptor`s, `OPERATORS` | `Package`, `LayerDescriptor`, `OperatorDescriptor` tables | `ui-egui/src/pane/render_registry/mod.rs:142`, `layers/src/builtins.rs`, `alerts/src/operators.rs:42` |
| Feeds and venues | 5 `ProviderKind`s, plugins, `TradingVenue` | `feed-*` crate, `ProviderKind` variant, `FeedEvent`, `FeedCapabilities`, `feeds.toml`; plugin: `plugin.toml` + protocol v1 | `crates/sources/src/config.rs:24`, `crates/feed-plugin`, `docs/plugins/PROTOCOL.md` |
| `orderflow` / `orderflow-core` | none of its own: settings dock through `OrderflowSettingsHost`, paint through `PACKAGES`; a new heatmap edits the engine | the traits `FlowRead`, `CaptureSettings`, `ConfigDoor` | `crates/orderflow-core/src/flow_read.rs:155` |
| `ControlModule` | 0 in production: `cfg(any(test, feature = "fake"))` | none (a dead "public port") | `crates/control/src/registry.rs:262` |

## 2. The target shape

**Pattern: VS Code contribution points plus a command registry.** It wins because quantick already *is* that pattern in halves: `ActionRegistry` is the command registry, `CapabilityDescriptor` the published contract, `plugin.toml` a manifest, and `MarkTool`/`Indicator`/`TradingVenue` Linux-style ops tables. Bevy plugins assume one ECS world; Elm owns the UI half only (kept for surfaces); a bare mediator has no answer for menus or providers. A Linux driver maps to a `Family` impl: one struct, registered in one place.

| Noun | In-process (Rust) | Registered by | Replaces |
| --- | --- | --- | --- |
| **Command** | today's `Call<H>`, unchanged, bound `H: Lend<Alerts>` instead of `H: AlertsHost`; `Input` gains `Serialize`; its id is a typed `CommandId<Input>` const in `control-wire` | the family's free `register` fn, named in its `control_families!` row as `actions: [register]` is today | `UiCommand` + `execute` arms, `HostEffect` command arms, the 61 hand-written handlers, `alert_by_hand` |
| **Provider** | an impl of the kind's ops trait (`MarkTool`, `Indicator`, `BarBuilder`, feed source, `TradingVenue`, `OperatorDescriptor`, render `Package`) | `provide!(KIND: [item, ...])` writing `const KIND: &[&'static dyn Trait]` | `register!`, `register_drawing_tools!`, `NATIVES`, `PACKAGES`, `ProviderKind` match arms |
| **Contribution** | a data row naming a command id: menu row, hotkey, `UiBehaviour`, `Readback`, layer, surface slot | `Family::CONTRIBUTIONS`, a `const` slice | `RowId` arms, `MenuCommand`, the manifest's `ui: BEHAVIOURS` flag |
| **Family** | `impl Family for Alerts { type Owner<'a> = dyn AlertDefinitionsPort + 'a; type Lent<'a> = Box<Self::Owner<'a>>; const CONTRIBUTIONS: .. }` | one `control_families!` row | the per-family `*Host` trait and `lent_host!` |

**Commands stay generic over the host `H`.** `run(input, host: &mut H, cx)` with `H: Lend<F>`, as `Call::run` is now. Handing `run` only the owner would be simpler, but breaks calls that need host extras or two lends; so it is not proposed. With `H: Lend<A> + Lend<B>`, `host.lend()` is ambiguous and is written `Lend::<A>::lend(host)`. Registration stays a free `register` fn per family, not a `Family` method: a trait method bounded only by `H: Lend<Self>` fails with E0276 for the many `register` fns that need more (appearance's `OpenTabs`, desk's `TabDirectory`, `AddressedPanePort`, `SceneLens`, varying `A: JournalAccess`/`NotifyAccess`), while a free fn carries its own bounds and is already what the manifest row names. No concept is added.

**Upcalls keep their direction.** A command in `control-handlers` (rank 6) sees only ports declared at rank 6 or below. One trait, `trait Lend<F: Family> { fn lend(&mut self) -> F::Lent<'_>; }`, has one blanket `impl<H: WorkspaceLender, F: Family> Lend<F> for H where for<'a> H::Calls<'a>: Into<F::Lent<'a>>`. `Lent` is a GAT, so `Option` lends (`CanvasHost`, `DeskHost`, `MarketPaletteHost`, `WidgetHost`, `WorkspaceBookHost`) set `type Lent<'a> = Option<Box<..>>`; fakes that relied on the default `None` now write that one-line body. `WorkspaceLender::calls` still does the split borrow once per call, in the shell (rank 8/9). The UI names a command by its `control-wire` id (rank 5, already linked by `ui-model`) and emits `Effects::Invoke`; `shell-runtime` (not `ui-egui`, which the `ui_free` ratchet guards) drains it into the same registry as the `HumanUi` actor, so hand and agent journal the same row.

**What `Lend` does not replace.** It replaces the 17 `lent_host!` traits plus `DrawingDefaultsHost` (`Lent = &mut dyn PresetHost`) and `HomeTabHost` (`Lent = HomeTab<'a>`). Host extras move: `CanvasHost::open_window_menu`, `layout_picker` and `act_on_canvas` and `MarketPaletteHost::listed_markets` become commands (writes) or owner-port methods (reads). `StrategyDeskHost` and `ScriptStrategyHost` become `Lend<MarketTab>` bounds; `SwitchHost` becomes a combined owner port, as `DeskOwner: SettingsOwner + DealRecordingPort` is. `MarketTabHost` (`&self` reads), `NativeWindowHost` (default bodies, no blanket) and `StrategyDescribeHost` (direct bound) stay as owner ports: about 20 host traits go, about 5 remain. `lent_host!`'s `impl From;` arm (`From<T> for Box<dyn Port>`) cannot be generic over `F`, so one `From<WorkspaceOwners<'a>> for <F as Family>::Lent<'a>` per family survives, in the shell beside its port impl.

**Not the measured no-gos.** Owner ports and `WorkspaceLender` stay; only the per-family *host* name goes, so the borrow split is unchanged, and a call needing two owners keeps a combined port. The registry is not inverted: the shell still builds it, from `control_families!`.

**Rust check.** `Call` has associated types and a const, so it is not object safe and need not be: `dock_call` erases it into a `fn` pointer. Commands are monomorphised over `H`; owners and providers are `dyn` (`MarkTool: Sync` already is). Orphan rule: `Family`, `Lend` and the markers are local to `control-handlers`; the shell implements foreign ports and `From` on its local `WorkspaceOwners`. Coherence caveat: with the generic blanket, a type that is a `WorkspaceLender` cannot also hand-implement `Lend<F>` for a family its `Calls` does not meet (E0119, reproduced); no such type exists today, and test fakes that are not lenders implement `Lend<F>` directly. `Invoke` carries the typed input boxed in-process; JSON appears only at the MCP and plugin edges. Per-trade and per-frame work never becomes a command.

**Reading worker-owned data: a published snapshot, not a request.** `FlowRead` (`orderflow-core/src/flow_read.rs:155`) has no consumer: `LiquidityHistory` lives on the book worker thread, commands and UI reads run synchronously on the UI thread against the published `BookPublished`, and indicators see only bars. The worker already swaps `BookPublished` whole, its heavy fields behind `Arc` (`orderflow/src/engine/published.rs:193`). Option (a) adds one more field of that kind: a read-only snapshot that implements `FlowRead`, cut at the same publication, with `FLOW_READ_VERSION` and `complete_through_ms` in its `meta`. Option (b), an async request through the worker, is rejected. `Call::run` returns its answer within the same call, so a request would need a pending state, a reply message and a timeout for every read, and its answer would depend on when the worker got to it, not on the trades it holds.
- *Fit:* a `Flow` family sets `type Owner<'a> = dyn FlowRead + 'a; type Lent<'a> = Option<&'a dyn FlowRead>`. The lend is `None` while capture is off, as `CanvasHost`'s is today. A read command is then an ordinary `Call` with `H: Lend<Flow>`; its input is a `FlowWindow` plus the `skip` and cap that `FlowReadEnd::Truncated` already returns. `control-handlers` (rank 6) already links `orderflow` (rank 2) and would add `orderflow-core` (rank 1), a downward edge. The window lends the snapshot it holds, so no thread hop is added.
- *Indicators:* the snapshot is an input the host hands an indicator beside its bars, never a command, and it adds no provider kind.
- *Determinism:* the snapshot is immutable and every answer names the instant it covers, so replaying the same capture to the same instant gives the same items. To keep each publication cheap, the snapshot has to share settled history through `Arc` and copy only the open tail; `LiquidityHistory` does not store it that way today. The publication itself is the orderflow owner's change, made in `orderflow`, not part of this migration.

**Third-party plugins: same nouns, different transport.** `plugin.toml` schema 2 declares all three: `[[commands]] id = "plugin.cedro.reconnect"`, `[[contributes.menu]] label = "Reconnect Cedro", command = "plugin.cedro.reconnect"`, `[[providers]] kind = "feed"` (today's `capabilities = ["market_data"]`, consumed as `ProviderKind::Plugin`, unchanged). A plugin command cannot be a `Call` (its `SPEC`, `Input` and `Answer` are compile-time, and `dock_call` makes one `fn` per type), so it docks through the host's existing runtime path (`manifest.rs:12`, as `strategy_describe::register` does) with a descriptor built from `plugin.toml`; because `ActionHandler` is a non-capturing `fn` that is not told which capability ran (`control-host/src/actions.rs:23`), it gains a `&CapabilityId` argument, and the one proxy handler routes by that id against an owner port `PluginLink`, declared in `control-handlers` (rank 6) and implemented in `shell-runtime` over a send handle `feed` exposes from `feed-plugin`'s hub; `invoke`/`result` frames are their own message pair, never a `FeedEvent`. The noun stays *command*; only its Rust carrier differs. The menu row is a contribution.
- *Authority:* proxy commands dock under module `plugin.<id>` and pass the same `control-host` admission (grants, ceilings, idempotency, journal) as MCP. A plugin calling core commands is a gateway client: at launch the supervisor mints a per-run gateway credential for seat `plugin.<id>` and passes it through an owner-only file, as `--secret-file` does (`hello.secret` keeps authenticating the feed session only). Its profile is new, default-deny with per-plugin grants by the trader, and capped at MCP's agent ceiling, so it never holds more than MCP grants.
- *Orders:* protocol v1 already advertises `"execution"` (`PROTOCOL.md:63`). A plugin venue is offered only when `[broker.plugin.<id>] enabled` is true, a new key on the `[broker.metatrader] enabled` rule (`feeds.toml:404`, `route.rs:123`); it is wrapped in `Guarded` (`paper/src/account/venues.rs:183`) like every venue, so the trading lock applies; and arming keeps `Actor::Trader` only (`route.rs:449`: `AgentCannotArm`).

## 3. Alerts, end to end (hops counted from the same start: the button, or the MCP tool call)

| Today | Hop |
| --- | --- |
| UI pause | `ui-egui/src/surfaces/alerts/manager.rs:188` → `ui-model/src/late_effects.rs:73` → `ui-egui/src/app/alerts_runtime.rs:107` → `ui-egui/src/app/frame_calls.rs:113` → `frame_calls.rs:165` `lend_gateway` → `shell-runtime/src/control_hosting/gateway/local_action.rs:267` `alert_by_hand` → `control-handlers/src/lend.rs:41` → `ui-egui/src/app/workspace_calls.rs:43` → `control-handlers/src/alerts.rs:118` `apply` → `shell-runtime/src/workspace_owners/window.rs:328` → `stores/src/alerts.rs:132`: **11 hops**, port at hop 10 |
| UI open | `ui-egui/src/app/chrome/menu_bar.rs:178` → `shell-runtime/src/ui_commands.rs:93` → `control-handlers/src/alerts.rs:88-89` → lend → `window.rs:318`: a **second** UI path |
| MCP pause | `mcp/src/tools.rs:185` → `mcp/src/link.rs:56` → gateway listener → `shell-runtime/src/control_hosting/gateway.rs:435` drain → `local_action.rs:130` → `alerts.rs:210` `mutation!` → `lend.rs:41` → `workspace_calls.rs:43` → `alerts.rs:118` → `window.rs:328` → `stores/src/alerts.rs:132`: **11 hops** |
| Concepts | `Model::Effects`, `HostEffect`, `LateEffects`, `lend_gateway`, `alert_by_hand`, `UiCommand`, `execute` arm, `register` + `action!`, `mutation!`, `command_of`, `AlertsHost`, `lent_host!`, `WorkspaceLender`, `AlertDefinitionsPort`, `control_families!` row, `BEHAVIOURS`: **16** |

| Target | Hop |
| --- | --- |
| UI pause and open | view → model `update` → `Effects::Invoke(alerts::PAUSE, input)` → `shell-runtime` drain → `registry.invoke` (admission, journal as `HumanUi`) → `Pause::run` → `Lend<Alerts>` → `calls()` → port impl → `AlertRuntime::command`: **10 hops**, port at hop 9, one path for every alert act |
| MCP pause | `tools.rs` → `link.rs` → gateway → drain → `registry.invoke` → `Pause::run` → `Lend<Alerts>` → `calls()` → port impl → `AlertRuntime::command`: **10 hops**; the last six shared with the UI |
| Concepts | `Model`/`Effects::Invoke`, `Call`, `CommandId`, `Family` (with `Lent` and contributions), `Lend`, `AlertDefinitionsPort`, `control_families!` row: **7** |

## 4. Migration, family by family

Each step ships alone. The guard is one new ratchet, `crates/guards/src/docking.rs`, in `size.rs` style: per-token counts in `manifest.txt` that only go down, plus a list of converted families whose files must hold zero old tokens.

| Step | What moves | Guard refuses | Risk | Net lines |
| --- | --- | --- | --- | --- |
| 1 | Carve `Family` (with `Lent`), `Lend<F>`, `CommandId`, `Effects::Invoke`, the `shell-runtime` drain; add `Serialize` to `Call::Input` | the ratchet starts, counting `lent_host!`, `trait \w+Host` in control-handlers, `UiCommand` variants, `.register(`/`register_outside_replay(` outside `call.rs`, `HostEffect` command arms | low | +250 |
| 2 | Alerts (pilot): 13 handlers, `alert_by_hand`, `OpenAlerts`, `HostEffect` alert commands | in `alerts.rs`: `lent_host!`, `register_outside_replay`, `action!`/`mutation!`; `UiCommand::OpenAlerts` anywhere | medium: `alerts.changed` journal rows must not change (golden) | about 0: 7 `mutation!` one-liners become 7 struct-plus-impl `Call`s |
| 3 | Trade, kill, account, lock | `PaperHost`; `UiCommand::Trade` | high: every trading-lock test passes unchanged | −150 |
| 4 | Remaining 13 `UiCommand` variants, then delete the enum and `ui_command_host!` | the token `UiCommand` | medium | −300 |
| 5 | The remaining hand-written handlers (61 registrations today) become `Call`s | `.register(`/`register_outside_replay(` in control-handlers outside `call.rs` = 0 | medium: schemas must not drift (contract snapshot) | about 0 |
| 6 | The 88 `Call` impls' `H: *Host` bounds become `H: Lend<F>`; remaining lends and host extras move (section 2); delete `lent_host!` | `lent_host!`; `pub trait \w+Host\b` above the count of kept owner ports | low | −300 |
| 7 | Menu rows and `BEHAVIOURS`/`READBACKS` become contributions | `RowId` arms in `window_act_of_row`, `MenuCommand::Ui`, the `ui: BEHAVIOURS` flag | low | −150 |
| 8 | Providers: `register!`, `register_drawing_tools!`, `NATIVES`, `PACKAGES`, `OPERATORS`, layer builtins under `provide!`; `ProviderKind` match arms behind a table | `macro_rules! register` and `const [A-Z_]+: &\[` provider tables not written by `provide!` | low: golden bars and scenes | ±0 |
| 9 | Plugin manifest schema 2, `PluginLink`, runtime-registered plugin commands, the `&CapabilityId` argument on `ActionHandler` (after step 5, so it touches the `dock_call` erasure and the few runtime handlers), plugin profile; delete `ControlModule` from `control/src/registry.rs:262`, its fakes and `control/tests/registry_contract.rs:208` | the token `ControlModule` anywhere | medium: authority tests per actor | +550 |

Net: roughly −100, an upper bound; it could land near zero. The gain is concepts, not lines.

## 5. Future fit

| Future need | Docks as | New mechanism? |
| --- | --- | --- |
| Thin web/wasm and mobile shells | a shell implements `WorkspaceLender` and drains `Invoke`; all three nouns live below it | none; each shell still needs its own feed runtime (`feed` owns threads), a port, not a docking concept |
| A closed AI plugin speaking only MCP | an MCP client; commands *are* its tools | none |
| Agent-written locks, alarms, strategies in JS | a provider kind per role behind a neutral API, as `pine` provides indicators; actions only through commands | none for docking; the JS engine, its sandbox and a told clock are new code, and a script may tighten the trading lock, never loosen it |
| More feeds and venues | a provider row, or a plugin `[[providers]]` | none |
| A live broker | a `TradingVenue` provider, `Guarded`, behind its `[broker.*] enabled` key and arming by hand | none |

## 6. Effect on C1 (5.15/10)

- **Concepts:** about 45 docking concepts become about 17 (the three nouns, `Family`, `Lend`, `CommandId`, `provide!`, the surface trio, the per-family owner port and `From`, and the provider ops traits, which stay). Pub traits: about 20 hosts plus `UiCommandHost` and `UiCommandPort` go, `Family` and `Lend` arrive: 240 to about 220, about 8%. Crates stay 43; this shape merges none.
- **Hops:** the handler hops drop on both paths (11 to 10 from the button to the store, but the UI's second path disappears and every family takes the same hops); the transport hops (link, gateway thread, frame drain) and the lend hop (the borrow split) stay because they are load-bearing. Indirection barely moves.
- **Honest estimate:** the repo has no rubric for combining C1's sub-grades, so this is judgement: concepts up about one point, indirection up a little, C1 to about 5.6. The larger win is not in the score: learning one family teaches all of them, and a plugin uses the same three nouns.
