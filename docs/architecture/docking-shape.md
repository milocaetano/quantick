# One docking shape for every family

**Summary.** Today a capability docks through one of about 15 mechanisms that together ask an agent to learn about 45 concepts; alerts alone reaches its state by three different paths.
The proposal: VS Code's *contribution points plus a command registry*, with three nouns: **command** (a typed state change), **provider** (an ops-table trait impl in a named table) and **contribution** (a data row pointing at a command); a family is one `Family` impl that docks all three in one row.
It removes about 30 concepts, cuts the UI path by about 3 hops and leaves the MCP transport hops, which are load-bearing; C1 moves from 5.15 to about 5.7, not more.

Measured at `8c876be56` with `grep -rn` over `crates/`. Proposal, not decision; the maintainer decides.

## 1. Inventory

| Mechanism | Families (count, examples) | Concepts to dock one new capability | Where |
| --- | --- | --- | --- |
| `UiCommand` + `execute` arms | 15 variants: alerts open, trade, canvas, desk, workspace | `UiCommand` variant, `UiCommandPort`, `execute` arm, `ui_command_host!` bound list | `crates/ui-model/src/command.rs:29`, `crates/shell-runtime/src/ui_commands.rs:82` |
| Surface effects to the window | 10 `HostEffect` arms: alerts, market palette, strategy popup, toast | `Model::Effects`, `HostEffect` arm, `LateEffects` field, `frame_calls` arm | `crates/ui-model/src/late_effects.rs:60`, `crates/ui-egui/src/app/frame_calls.rs:113` |
| Typed MCP `Call` | 90 `impl Call`, 126 `dock_call` lines: trade, desk, layout, replay | `Call`, `CallSpec`/`Spec`, `dock_call`, family `register` fn, `control_families!` row | `crates/control-handlers/src/call.rs:81`, `crates/control-wire/src/manifest.rs:19` |
| Hand-written MCP handler | 57 `.register(` sites in 28 files: alerts, notify, widgets, palette | descriptor, `parse`/`answer`/`journal_answer`, local `action!`/`mutation!` macros, `register` fn | same files |
| Host/Owner/lend | 17 `lent_host!` uses; 42 `*Host` traits (25 in control-handlers, 8 of them hand-written); 15 `*Owner` traits; 27 port impls on `WorkspaceOwners` | owner port, `*Host` trait, `lent_host!`, `WorkspaceLender`, port impl on `WorkspaceOwners`, `impl From` | `crates/control-handlers/src/lend.rs`, `crates/shell-runtime/src/workspace_owners/window.rs` |
| Operability rows | 51 `BEHAVIOURS`, 45 `READBACKS` tables | `UiBehaviour`, `Readback`, `ui: BEHAVIOURS` flag | each handler file; `retry_matrix/rows.rs` |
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

**Pattern: VS Code contribution points plus a command registry.** It wins over the alternatives because quantick already *is* that pattern in halves: `ActionRegistry` is the command registry, `CapabilityDescriptor` is the command's published contract, `plugin.toml` is a manifest, and `MarkTool`/`Indicator`/`TradingVenue` are Linux-style ops tables. Bevy plugins assume one ECS world; Elm owns the UI half only (we keep it for surfaces); a bare mediator has no answer for menus or providers. A Linux driver maps to a `Family` impl: one struct, registered in one place.

| Noun | In-process (Rust) | Registered by | Replaces |
| --- | --- | --- | --- |
| **Command** | `impl Command for Pause { type Family = Alerts; type Input; type Answer; const SPEC; fn run(input, owner: &mut Owner<Alerts>, cx) }`; its id is a typed `CommandId<Input>` const in `control-wire` | `Family::commands` | `UiCommand`, `execute` arms, `HostEffect` command arms, hand-written handlers, `alert_by_hand` |
| **Provider** | an impl of the kind's ops trait (`MarkTool`, `Indicator`, `BarBuilder`, feed source, `TradingVenue`, `OperatorDescriptor`, render `Package`) | `provide!(KIND: [item, ...])` writing `const KIND: &[&'static dyn Trait]` | `register!`, `register_drawing_tools!`, `NATIVES`, `PACKAGES`, `ProviderKind` match arms |
| **Contribution** | a data row naming a command id: menu row, hotkey, `UiBehaviour`, `Readback`, layer, surface slot | `Family::contributions` | `RowId` arms, `MenuCommand`, the manifest's `ui: BEHAVIOURS` flag |
| **Family** | `impl Family for Alerts { type Owner<'a> = dyn AlertDefinitionsPort + 'a; fn commands(..); fn contributions(); }` | one `control_families!` row | the per-family `register` fn and `*Host` trait |

**Upcalls keep their direction.** A command in `control-handlers` (rank 6) sees only `Owner<F>`, a port declared at rank 6 or below. One generic trait replaces the 25 host traits and `lent_host!`: `trait Lend<F: Family> { fn lend(&mut self) -> Box<F::Owner<'_>>; }` with a single blanket `impl<H: WorkspaceLender, F: Family> Lend<F> for H where for<'a> H::Calls<'a>: Into<Box<F::Owner<'a>>>`, the bound `lent_host!` already compiles today. `WorkspaceLender::calls` still does the split borrow once per call, in the shell (rank 8/9). The UI names a command by its `control-wire` id (rank 5, which `ui-model` already links) and emits `Effects::Invoke`; the shell drains it into the same registry as the `HumanUi` actor, so hand and agent journal the same row.

**Not the measured no-gos.** Owner ports and `WorkspaceLender` stay: only the per-family *host* name goes, so the borrow split is unchanged, and a call needing two owners keeps today's answer, a combined port (`DeskOwner: SettingsOwner + DealRecordingPort`). The registry is not inverted: the shell still builds it, from `control_families!`.

**Rust check.** `Command` has associated types and a const, so it is not object safe; it need not be: `dock` erases it into a `fn` pointer, as `dock_call` does now. Commands stay generic over the host `H` (monomorphised, no `dyn` on the hot path); owners and providers are `dyn` (`MarkTool: Sync` already is). Orphan rule: `Command`, `Family`, `Lend` and the marker types are all local to `control-handlers`, so every impl and the one blanket are coherent; the shell implements foreign ports on its local `WorkspaceOwners`, as today. In-process, `Invoke` carries the typed input boxed; JSON appears only at the MCP and plugin edges. Per-trade and per-frame work never becomes a command.

**Third-party plugins: same nouns, different transport.** `plugin.toml` schema 2 declares all three:
`[[commands]] id = "plugin.cedro.reconnect"`, `[[contributes.menu]] label = "Reconnect Cedro", command = "plugin.cedro.reconnect"`, `[[providers]] kind = "feed"` (today's `capabilities = ["market_data"]`). Host side, each declared command docks as a proxy `Command` whose `run` sends an `invoke` frame over the existing loopback NDJSON session (`crates/feed-plugin`), the menu row becomes a contribution, and the feed provider is today's `ProviderKind::Plugin` path unchanged. Authority: proxy commands dock under module `plugin.<id>` and pass the same `control-host` admission (grants, profile ceilings, idempotency, journal) as MCP; a plugin calling core commands goes through the gateway as an `Agent` actor with a ceiling no wider than MCP's agent profile, so it can never hold more than MCP grants. An `execution` provider is offered only when `[broker.*] enabled` (`crates/paper/src/route.rs:123`), arms only by hand, and every route still passes the trading lock.

## 3. Alerts, end to end

| Today | Hop |
| --- | --- |
| UI pause | `ui-egui/src/surfaces/alerts/manager.rs:188` button → `ui-model/src/late_effects.rs:73` `HostEffect::Alerts` fold → `ui-egui/src/app/alerts_runtime.rs:107` → `ui-egui/src/app/frame_calls.rs:113` `apply_late_effects` → `frame_calls.rs:165` `lend_gateway` → `shell-runtime/src/control_hosting/gateway/local_action.rs:267` `alert_by_hand` → `control-handlers/src/lend.rs:41` blanket `alerts()` → `ui-egui/src/app/workspace_calls.rs:43` `calls()` → `control-handlers/src/alerts.rs:118` `apply` → `shell-runtime/src/workspace_owners/window.rs:328` → `stores/src/alerts.rs:132`: **11 hops** |
| UI open | `ui-egui/src/app/chrome/menu_bar.rs:178` → `shell-runtime/src/ui_commands.rs:93` → `control-handlers/src/alerts.rs:90` → lend → `window.rs:318`: a **second** UI path |
| MCP pause | `mcp/src/tools.rs:185` → `mcp/src/link.rs:56` → gateway listener → `shell-runtime/src/control_hosting/gateway.rs:435` drain → `local_action.rs:130` handler → `alerts.rs:210` `mutation!` → lend (2 hops) → `alerts.rs:118` → `window.rs:328` → `stores/src/alerts.rs:132`: **11 hops** |
| Concepts | `Model::Effects`, `HostEffect`, `LateEffects`, `lend_gateway`, `alert_by_hand`, `UiCommand`, `execute` arm, `register` + `action!`, `mutation!`, `command_of`, `AlertsHost`, `lent_host!`, `WorkspaceLender`, `AlertDefinitionsPort`, `control_families!` row, `BEHAVIOURS`: **16** |

| Target | Hop |
| --- | --- |
| UI pause and open | view intent → model `update` → `Effects::Invoke(alerts::PAUSE, input)` → shell drain → `registry.invoke` (admission, journal as `HumanUi`) → `Pause::run` → `Lend<Alerts>` → `AlertRuntime::command`: **8 hops**, one path for every alert act |
| MCP pause | `tools.rs` → `link.rs` → gateway → drain → `registry.invoke` → `Pause::run` → `Lend<Alerts>` → `AlertRuntime::command`: **8 hops**; the last four shared with the UI |
| Concepts | `Model`/`Effects::Invoke`, `Command`, `CommandId`, `Family` (with `Owner` and contributions), `Lend`, `AlertDefinitionsPort`, `control_families!` row: **7** |

## 4. Migration, family by family

Each step ships alone. The guard is one new ratchet, `crates/guards/src/docking.rs`, in `size.rs` style: per-token counts in `manifest.txt` that only go down, plus a list of converted families whose files must hold zero old tokens.

| Step | What moves | Guard refuses | Risk | Net lines |
| --- | --- | --- | --- | --- |
| 1 | Carve `Command`, `Family`, `Lend<F>`, `CommandId`, `Effects::Invoke` and the shell drain; no family moves | the ratchet starts, counting `lent_host!`, `trait \w+Host` in control-handlers, `UiCommand` variants, `.register(`/`register_outside_replay(` outside `call.rs`, `HostEffect` command arms | low | +250 |
| 2 | Alerts (pilot): 13 handlers, `alert_by_hand`, `OpenAlerts`, `HostEffect` alert commands | in `alerts.rs`: `lent_host!`, `register_outside_replay`, `action!`/`mutation!`; `UiCommand::OpenAlerts` anywhere | medium: journal rows must not change (golden on `alerts.changed`) | −150 |
| 3 | Trade, kill, account, lock | `PaperHost`; `UiCommand::Trade` | high: trading lock; every lock test must pass unchanged | −200 |
| 4 | Remaining 13 `UiCommand` variants, then delete the enum and `ui_command_host!` | the token `UiCommand` | medium | −300 |
| 5 | The remaining hand-written `.register(` sites (57 today, alerts and trade included) | `.register(` in control-handlers outside `call.rs` = 0 | medium: published schemas must not drift (contract snapshot) | −600 |
| 6 | Remaining hosts; delete `lent_host!` | `lent_host!`, `pub trait \w+Host\b` in control-handlers | low | −400 |
| 7 | Menu rows and `BEHAVIOURS`/`READBACKS` become contributions | `RowId` arms in `window_act_of_row`, `MenuCommand::Ui`, the `ui: BEHAVIOURS` flag | low | −150 |
| 8 | Providers: `register!`, `register_drawing_tools!`, `NATIVES`, `PACKAGES`, `OPERATORS`, layer builtins under `provide!`; `ProviderKind` match arms behind a table | `macro_rules! register` and `const [A-Z_]+: &\[` provider tables not written by `provide!` | low: golden bars and scenes | ±0 |
| 9 | Plugin manifest schema 2 and proxy commands; delete the test-only `ControlModule` | `ControlModule` outside `control/src/fake.rs` | medium: authority tests per actor | +400 |

Total about −1,150 net lines over nine steps.

## 5. Future fit

| Future need | Docks as | New mechanism? |
| --- | --- | --- |
| Thin web/wasm and mobile shells | a shell implements `WorkspaceLender` and drains `Invoke`; all three nouns live below it | none; each shell still needs its own feed runtime (`feed` owns threads), which is a port, not a docking concept |
| A closed AI plugin speaking only MCP | an MCP client; commands *are* its tools | none |
| Agent-written locks, alarms, strategies in JS | a provider kind per role behind a neutral API, as `pine` provides indicators; actions only through commands | none for docking; the JS engine, its sandbox and a told clock are new code, and a script may tighten the trading lock, never loosen it |
| More feeds and venues | a provider row, or a plugin `[[providers]]` | none |
| A live broker | a `TradingVenue` provider, behind `[broker.*] enabled` and arming by hand | none |

## 6. Effect on C1 (5.15/10)

- **Concepts:** about 45 docking concepts become about 15 (the three nouns, `Family`, `Lend`, `CommandId`, `provide!`, the surface trio, and the provider ops traits, which stay). Pub traits fall by about 27 (25 hosts, `UiCommandHost`, `UiCommandPort`): 240 to about 213, about 11%. Crates stay 43; this shape does not merge crates.
- **Hops:** the UI path drops from about 11 to 8 and the click-to-port count from about 6 to 4, and every family takes the *same* hops. The MCP hops do not drop: link, gateway thread and frame drain cross a process and a thread, and the lend hop is the borrow split. Those are load-bearing.
- **Honest estimate:** concepts sub-grade up about one point, indirection up about half a point, C1 to about 5.7. The larger win is not in the score: learning one family teaches all of them, and a plugin uses the same three nouns.
