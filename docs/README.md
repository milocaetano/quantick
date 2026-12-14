# Documentation index

New here? Read in this order: [`../README.md`](../README.md),
[`START_HERE.md`](START_HERE.md), [`architecture.md`](architecture.md),
[`handover.md`](handover.md) and [`../CONTRIBUTING.md`](../CONTRIBUTING.md).
Design records live in [`design/`](design/) and [`architecture/`](architecture/);
the agent process is in [`agentic-development.md`](agentic-development.md) and
[`workflow/`](workflow/), and a human contributor does not need it.

The documents in this tree, grouped by what they are for. Design records
state their own status in their first lines. **No document here tells you what
has shipped** — for that, ask the code: the registry under
`crates/ui-egui/src/control/` is authoritative for what exists, and the two indexes
that describe it are generated from it rather than written beside it. What a
document does own is the rules the code must satisfy, and
[`control-plane/README.md`](control-plane/README.md) §Precedence draws that
line for the control plane: the contract owns wire rules, the code owns what is
registered.

## The control plane and the MCP adapter

How an agent operates Quantick: the wire contract, the transport, the trust
boundary.

| Document | What it settles |
| --- | --- |
| [`control-plane/README.md`](control-plane/README.md) | The directory's own index, its precedence order and its change policy |
| [`mcp-control-plane-development-plan.md`](design/mcp-control-plane-development-plan.md) | Scope, principles and target architecture — intent; the contract owns details |
| [`control-plane/control-contract.md`](control-plane/control-contract.md) | Identifier, schema, revision, authority, limit, tool-surface, determinism and trade-annotation rules |
| [`control-plane/adr-0001-local-transport-and-instance-discovery.md`](control-plane/adr-0001-local-transport-and-instance-discovery.md) | Why the transport is an authenticated loopback socket and how a client discovers a running instance |
| [`control-plane/observer-threat-model.md`](control-plane/observer-threat-model.md) | Assets, trust boundaries, threats and required controls for the first profile |
| [`control-plane/capability-inventory.md`](control-plane/capability-inventory.md) | Every registered capability — identifier, version, module, permissions. Generated from the registry and guarded against drift |

The per-PR evidence records and finished studies live in git history.

The generated wire schemas live outside this tree, in
[`../schemas/control/`](../schemas/control/).

## Building the project with agents

[Delivery evidence and validation](workflow/delivery.md) owns where execution
evidence lives and proportional validation.

The [architecture preparation plan](architecture/foundation.md) records the
audited ownership boundaries, [ordered refactoring tasks](architecture/preparation-tasks.md)
and [baseline evidence](architecture/baseline.md) for future extensible content,
external agents and window-independent workspaces. It is a design milestone,
not a claim that those features have shipped.

| Document | What it covers |
| --- | --- |
| [`agentic-development.md`](agentic-development.md) | The skills, the review gate and the hooks that enforce it — how work actually moves from objective to merged PR here |
| [`../CLAUDE.md`](../CLAUDE.md) | The working rules, authoritative for any agent changing this repository |
| [`../.claude/hooks/README.md`](../.claude/hooks/README.md) | The guardrail hooks — the six modes, which two are gates (`worktree-guard`, `pr-gate`) and which four only report, why they fail open, and how to override them |

## Appearance

[Theme authoring and live application](appearance.md) defines the versioned TOML
contract, Dark/Light fixtures, ownership and validation. The
[classified appearance inventory](design/appearance-inventory.md) maps paint consumers
to their owners and records intentional renderer/authored-value exclusions.

## Scripting and indicators

| Document | What it covers |
| --- | --- |
| [`pine-dialect.md`](pine-dialect.md) | The Quantick Pine reference: the Pine v5 subset, the order-flow builtins, what is deliberately absent |
| [`indicator-system-plan.md`](design/indicator-system-plan.md) | The indicator runtime's design record (implemented, M1–M5) |

## Using the chart

| Document | What it covers |
| --- | --- |
| [`liquidity-map.md`](liquidity-map.md) | The L2 liquidity heatmap and aggression bubbles: data-honesty rules, settings, memory budgets, environment variables |
| [`market-replay.md`](market-replay.md) | Replaying recorded sessions: the transport bar, the session file format, importing MT5 recordings |
| [`candle-appearance.md`](candle-appearance.md) | Candle presets, colours and paint order |

## Chart and order-flow design

| Document | What it covers |
| --- | --- |
| [`deal-recording.md`](design/deal-recording.md) | Trades bars on MetaTrader B3: why a tick is not a deal, where the count comes from feed by feed, and the recording that lets a day reopen |
| [`footprint-design.md`](footprint-design.md) | Footprint / candle tape reading, distilled from a survey of ATAS, Sierra Chart, Bookmap, exocharts and Quantower |

## User experience

| Document | What it covers |
| --- | --- |
| [`ux/ui-design-model.md`](ux/ui-design-model.md) | The shell: status bar, toolbar, icon set, right dock, tool rail (phases 1–5 implemented) |
| [`ux/native-market-titlebar.md`](ux/native-market-titlebar.md) | Native market title strip, overflow, window presentation and desktop gesture authority |
| [`ux/market-shelf-onboarding.md`](ux/market-shelf-onboarding.md) | First run and opening more charts: the pinned Home tab, the `+` "Open a market" palette, My markets; prototypes beside it |
| [`ux/window-menu-and-workspace-tabs.md`](ux/window-menu-and-workspace-tabs.md) | Chrome-style tabs in the title bar, the `⋮` window menu that replaces File/View/Workspace/Tools/Help, and a workspace per market tab with drawings scoped by asset, workspace and layout; the vocabulary Market tab / Workspace / Market settings / Desk; prototype [`ux/window-menu-prototype.html`](ux/window-menu-prototype.html) |
| [`ux/paper-trading.md`](ux/paper-trading.md) | The paper-trading surface: drag-to-create brackets, the trades ledger |
| [`ux/strategy-anchors.md`](ux/strategy-anchors.md) | The semi-automatic operation and the division of labour between trader and machine |
| [`drawing-toolbar-ux.md`](drawing-toolbar-ux.md) | The drawing toolbar and inspector redesign (specification) |
| [`ux/drawing-tools-2026-08.md`](ux/drawing-tools-2026-08.md) | The design review that reshaped the drawing rail into a price-action toolbox |
| [`ux/drawing-tools-ux-spec.html`](ux/drawing-tools-ux-spec.html) | The detailed interaction target for user-authored chart objects: toolbox, non-modal inspector, selection, lock/visibility/delete semantics, keyboard grammar and the Fibonacci level editor. Pre-dates the English rule and is allowlisted by the language guard |
| [`ux/img/`](ux/img/) | The shell diagrams `ui-design-model.md` refers to as part of the spec, not decoration |
| [`ux/ux-audit-2026-08.md`](ux/ux-audit-2026-08.md) | The August 2026 audit of the whole `crates/ui-egui` surface — six reviewers; the per-area reports live in git history |
