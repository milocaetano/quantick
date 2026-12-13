# ADR 0002: control-handlers' ports stay; the owner-first lane stops

- Status: proposed, 2026-12-12. It recommends stopping the lane, for the
  orchestrator of #1682 to accept or reject at the re-grade.
- Measured at: `origin/main` `eadfb8563`.

## Context

The owner-first lane of #1682 moves decisions out of `quantick-control-handlers`
(rank 6, about 33.3k production lines) into the headless crates that own the
state, leaving a thin dock: Spec, `Call`, wire parsing, refusal to
`ControlError`. A family ships only if it is net ≤ 0 production lines across the
repo, or fixes a real bug.

| Family | Owner | Outcome |
|---|---|---|
| unused dependencies | — | #1724: internal dependencies 22 → 18, 0 production lines |
| canvas | workspace | #1726 merged: control-handlers −516, total −3 |
| chart_settings | session | parked: +171 net (command, refusal and tab mirror enums for a 13-line UI duplicate) |
| drawing_scope | drawings | parked: the suspected UI bypass is not one; both inspector toggles end in the store's layout rule |
| bubble_scale | orderflow | parked: the rule is keyed by a wire twin of orderflow's target; conversions in ~6 places outweigh ~70 lines |
| contract_roll | session | parked: +3 to +16 net; the rule reads its facts through `MarketTabHost` |
| workspace_book | session | colour popover and save-as diversion moved: control-handlers −117, total −2; the write-failure transaction stays (host persist hooks and `ControlError`) |

The parked families share one cause: what remains is written against
control-handlers' own port traits. This note asks whether those ports could move
below rank 6 so that the logic over them follows.

## The ports

control-handlers holds 108 traits (1,271 lines), 17 of them `lent_host!` hosts,
and 82 hand-written `Call` impls (2,405 lines). The ports that hold the rest of
the crate:

| Port | Signatures name | Code written against it | Lowest possible home |
|---|---|---|---|
| `TabDirectory` | nothing | 11 files, 5,555 lines | workspace (1) |
| `OpenTabs` | `stores::AppConfig` | 17 files, 5,070 lines | stores (4) |
| `JournalAccess` | control-host, control | 44 files, 17,112 lines | control-host: still control vocabulary |
| `AddressedPanePort` | `ControlError`, `WireU64` | 19 files, 2,619 lines | needs `ControlError` in its owner |
| `MarketTab`, `MarketTabHost` | session, sources, stores, local `ScriptTab` | 10 files, 4,058 lines | session (5) |
| `PaperOwner`, `PaperHost` | paper, session, local results | 8 files, 3,130 lines | session (5) |
| `CanvasOwner`, `CanvasHost` | workspace; defaults return `ControlError` and wire results | 3 files, 1,044 lines | workspace (1), host splits |
| annotate ports | drawings, chart-interaction | 3 files, 1,696 lines | drawings (4) |
| `ReplayTransportPort`, `ReplayHost` | replay, `PathBuf` | 2 files, 557 lines | replay (1) |
| `WorkspaceOwner`, `WorkspaceBookHost` | session, stores, engine, local `OwnerFault` | 3 files, 1,914 lines | session (5) |
| orderflow ports | orderflow, wire snapshots | 2 files, 1,659 lines | needs wire mirrors |

The file and line counts overlap: one file names several ports.

## What blocks a move

- **Same rank.** control-wire and session are both rank 5 and cannot see each
  other. Every port that returns a wire snapshot or result needs a domain
  mirror in its owner, or has to stay. This mirror cost parked chart_settings.
- **`ControlError`.** About 14 ports return it. quantick-control is rank 0, so
  moving them is legal. But no owner crate links `control` today, and moving
  these ports would teach every owner the control-plane error vocabulary.
- **The hub moves, it does not shrink.** `MarketTab`, `PaperOwner`,
  `WorkspaceOwner` and the layout ports can only land in session, the one crate
  that sees session, stores, sources and paper together. Session already has 14
  internal dependencies.
- **The orphan rule.** `Call` stays in control-handlers, so all 82 impls stay
  there. Each blanket `impl<H: WorkspaceLender> XHost for H` must sit with its
  `XHost`. A port whose default bodies call handler-only code
  (`CanvasHost`, `PaperOwner`) has to split.

## Outcome estimate

The ports are thin. The handler bodies are mostly wire parsing, `ControlError`
refusals, Specs and wire↔domain mapping. `replay.rs` is typical: 299 lines, of
which about 11 are logic over its port. Of control-handlers' 740 top-level
functions (13,271 lines), 526 (10,335 lines) touch control vocabulary. The
control-free rest is 214 functions and 2,936 lines, and about 660 of those
are tests or control infrastructure (`retry_matrix`, `spec_text`).

| Measure | Bar | Estimate |
|---|---|---|
| control-handlers lines leaving | ≥ 5,000 | about 1,800–2,300 (estimate) |
| internal dependencies removed | ≥ 4 | 0 from the move. Each one in use is still named by mapping code that stays. The four that do go are dead manifest entries (#1724). |
| total net | ≤ +200 | about +400, between +100 and +1,500, priced at the +3 to +171 per family the parked attempts showed (estimate) |

## Decision

**Stop the owner-first lane.** Neither half of the bar is met: about 2k lines
would leave against 5k, no dependency leaves, and the repo would grow.

## What reviewers would and would not gain

Moving the ports would not reduce how often control-handlers changes. A new
capability still needs a wire DTO in control-wire and a Spec and `Call` in
control-handlers, and the port method would then also live in session: three
crates touched instead of two. Fan-in stays the same, because no dependency
leaves. Owners already test their decisions directly. Handler tests still need
a host, and the fake host would move with the ports.

What reviewers do gain from this lane is already shipping:
- the dead dependencies removed (#1724);
- canvas decided in workspace, with the UI calling it directly (#1726);
- C1's local markers (#1722), which keep a later `Call` move legal if one is
  ever wanted.

## Consequences

- control-handlers stays the dock for the control plane: wire parsing, Specs,
  `Call` impls, refusal mapping, and ports over owner state. Its size reflects
  its number of capabilities, not misplaced decisions.
- A new decision lands in its owner from the start, as canvas now does; the
  parked families remain correct where they are.
- Reopen this only if a measured change in the inputs makes the bar reachable,
  for example control-wire moving below session's rank, which would remove the
  mirror cost.
