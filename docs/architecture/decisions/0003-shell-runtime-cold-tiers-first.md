# ADR 0003: create the `shell-runtime` crate, cold tiers first

- Status: decided, 2026-12-16. Proposed on 2026-12-13 as "do not create the
  crate"; the maintainer decided on 2026-12-16 to create `shell-runtime` with
  cold tiers first. See "Maintainer decision" below.
- Measured at: `origin/main` `1f17107c1`.

## Context

`ui-egui` is a wiring hub: it has 24 internal production dependencies (see
"Production dependencies" below). One proposed fix is to move the wiring into a
`shell-runtime` crate, so that `ui-egui` depends only on `ui-model` plus the
crates its painters need. ADR 0001 already makes room for that crate in the
shell layer, but scopes it to cold tiers of about 3.1k lines. ADR 0001 also
holds the `Tab`/`ChartPane`/`PaperTrading` move until a second shell exists.

This note measures whether a larger move would clear the bar the orchestrator
set:

- `ui-egui` production dependencies drop to 12 or fewer;
- at least 15k `ui-egui` lines (production plus tests) move, each with its
  wiring tests;
- every step is a pure move with net change of +50 lines or less (one exception:
  see the 2026-12-16 amendment).

The bar is not met on either of its first two counts.

## Measurements

Every number below comes from a file-by-file scan of `crates/ui-egui/src`. A
file counts as test code when it is named `*_tests.rs` or `tests.rs`, or sits
under a `tests/` directory. A file "names the toolkit" when it mentions `egui`,
`eframe` or `egui_phosphor`. Item-level numbers come from `quantick-guards
--report`.

| Measure | Lines |
|---|---|
| Production, per the guard's `crate.lines` | 61,779 |
| Production items that never name the toolkit (`ui-egui.lines.without_egui`) | 11,841 |
| Production files that never name the toolkit | 7,118 |
| ...of which bind no shell type by an `impl` (a raw count; adapters that borrow `QuantickApp` fields still pass it) | 6,231 |
| Test files | 95,932 |
| ...of which never name the toolkit | 3,860 |
| `app/tests` alone (107 of its 128 files build a `QuantickApp`) | 70,394 |

The guard's figure (11,841) is the most any move could take. ADR 0001's safety
fence keeps the toolkit out of `shell-runtime`, so no item that names it can
move.

### Production dependencies

`ui-egui` has 24 internal production dependencies, plus 8 more that appear only
in `[dev-dependencies]`. Each row below counts the files that name a crate,
production files that name the toolkit included.

| Crate | Files | Files naming the toolkit | Why it stays in `ui-egui` |
|---|---|---|---|
| ui-model | 151 | 123 | the view model every surface draws |
| appearance | 67 | 65 | `ScenePrim`, theme |
| chart | 66 | 59 | geometry, viewport, bar state |
| workspace | 54 | 42 | canvas layout the docking surfaces draw |
| engine | 45 | 39 | `Bar`, `Trade`, `Side` the painters read |
| drawings | 43 | 33 | the mark store the drawing surfaces paint |
| chart-interaction | 33 | 32 | pointer and gesture input |
| paper | 38 | 31 | the ticket, HUD and report it draws |
| layers | 26 | 21 | chart layers painted |
| orderflow | 25 | 21 | footprint and book views |
| alerts | 11 | 9 | the alert panel |
| trading | 9 | 8 | `Position`, `ClosedTrade`, `Bracket` on the ticket |
| strategy | 8 | 6 | the strategy desk's presets and armed state |
| indicators | 3 | 2 | `PlotSpec`, `IndicatorDescriptor` in the indicator panel |
| control-handlers | 78 | 51 | the "UI sends in one line" calls the CLAUDE.md target shape prescribes; re-measured after the pane doors moved to `control-handlers`, 31 of the 78 are production files |
| session | 41 | 29 | the pane core and tab state that `Tab`/`ChartPane` hold |
| stores | 51 | 29 | `Tab`/`ChartPane` fields and the workspace runtime |
| feed | 34 | 26 | `Tab` holds the feed link; `OHLCV_BASE_INTERVAL_MS`, `FeedGap` and `ReplayRequest` are read by surfaces |

The first 14 rows are the types the surfaces read: their widgets, scene
builders and report rows. With the
`shell-runtime` edge added, those alone give at least **15** production
dependencies. Keeping `control-handlers` and the `Tab`/`ChartPane` fields
(`session`, `stores`, `feed`) gives about **19**.

Re-exporting those types through `ui-model` or `shell-runtime` would lower the
Cargo count without reducing the coupling. A reviewer counts that as
laundering, so this note rejects it.

### Lines that could move

| Tier | Production | Tests that move with it | Blocker |
|---|---|---|---|
| ADR 0001's cold tiers: workers, audio, `store_home`, `workspace_store`, `paper_account`, `paper_state`, and `control/` and `app/control_host` without the toolkit | about 3.1k | about 1.3k (`control/contract`, `indicator_worker`, `audio`, `store_home`, `app/control_host` tests) | none |
| Adapters and `*_wiring` files under `app/` that never name the toolkit (`layout_wiring`, `arrangement_adapter`, `paper_wiring`, `workspace_restore` and others, about 2.9k) | about 2.9k | under 0.2k | They implement `control-handlers` ports over borrowed `QuantickApp`/`Tab` fields. They can leave only if those types leave, which ADR 0001 holds. The 2026-12-16 amendment below lets them leave generic over `TabShell` instead. |
| Other egui-free items inside files that do name the toolkit | up to about 5.8k | none of their own | Taking them out splits files item by item. That is a rewrite, not a pure move. |
| `app/tests` | — | 0 of 70.4k | 107 of its 128 files build `QuantickApp`, an `eframe::App`, and drive frames. |

A realistic move is the first tier, about 3.1k + 1.3k ≈ **4.4k** lines. Taking
the second tier as well still needs the held `Tab` move and reaches only about
**7.5k**. The ceiling is every egui-free item plus every egui-free test file:
11.8k + 3.9k ≈ **15.7k**. That clears 15k only if the held `Tab` move happens
and files are split item by item, and neither of those is a pure move.

## Decision

**Stop: do not create `shell-runtime` as a fix for the reviewers' finding.**

| Bar | Needed | Best case | Realistic |
|---|---|---|---|
| `ui-egui` production dependencies | ≤ 12 | 15 | about 19–21 |
| Lines moved with their tests | ≥ 15k | about 15.7k, but not as pure moves | about 4.4k |

The dependency count cannot be met by moving code, and the line count is met
only at the ceiling, by steps that break the pure-move rule. The dependency floor is set by what
the surfaces read, not by wiring. Most of the test mass is egui frame tests of
`QuantickApp`, and those stay with it whatever moves.

### What a move would cost

A step-by-step plan is recorded here so the numbers can be checked. It is not
recommended.

1. Create the crate with ADR 0001's fences: the lock-path test, the dev-table
   test-feature guard, the toolkit ban, and the `durable-write` scan. Add
   `SHELL_LAYER` and `RANK` entries and the map row. About +60 lines of manifest
   and guard rows, which is the only step over +50.
2. Workers: `indicator_worker`, `orderflow_worker`, `worker_progress`, with
   their tests. About 0.5k.
3. `audio`, `store_home`, `workspace_store`, `paper_state`. About 0.5k.
4. `paper_account` and `paper_account/export`. About 0.4k.
5. `control/` without the toolkit: contract, evidence, feed, registry and the
   rest. About 1.3k, plus about 0.5k of tests.
6. `app/control_host`, without the toolkit. About 0.3k of tests and its egui-free
   half.

None of these steps drops a production dependency from `ui-egui`. `feed`,
`platform`, `gateway` and `control-host` are still named by files that name the
toolkit (`tab.rs`, `toolbar.rs`, `app/chrome.rs`, `control/gateway/panel.rs` and
others), and the `ui-egui` → `shell-runtime` edge adds one.

## Maintainer decision

On 2026-12-16 the maintainer decided to create `shell-runtime` now, with cold
tiers first, as ADR 0001's order describes. The measurements above still hold:
the crate is not a fix for the dependency count, and `APP_DEPENDENCY_CEILING`
stays at 24 because it counts the whole shell layer as one.

The first step moved the coldest non-egui pieces out of `ui-egui`, each with
its owner tests: `audio` and the alarm clips, `metrics` (the wall clock and its
test pin), the indicator and book worker spawns, `workspace_picker` and
`workspace_store`, the paper and replay homes, and the strategy-describe
provider. `store_home`, `paper_state` and the trading-lock handle stay in
`ui-egui`: they own the test scratch and the frame's drain, which the runtime
is injected with and never owns.

ADR 0001's safety fences landed with the crate:

- a test pins the trading-lock, day, paper-state and journal paths, and the
  scratch is injected by `ui-egui` (`store_home::SCRATCH`), never a `cfg(test)`
  inside the runtime;
- `graph` keeps the runtime's `test-support` feature out of every non-dev table
  (`DEV_ONLY_FEATURES`);
- `headless` bans the UI toolkit in the runtime's source and manifest
  (`TOOLKIT_FREE_CRATES`);
- `durable-write` scans every shell-layer crate.

The later tiers (`paper_account`, `control/` and `app/control_host` without the
toolkit) follow in their own changes.

## Consequences

- ADR 0001 stands. `shell-runtime` remains the legal home for non-egui wiring
  when a feature needs one. It is not created now to answer the dependency
  finding, because doing so would not change the count.
- The reviewers' gap has two parts:
  - **Test mass.** It is mostly 70k lines of `QuantickApp` frame tests. The
    lever is the owner-first rule ("owner tests decide; the shell tests wiring
    only"), applied by moving decision tests to their headless owners. That is a
    separate piece of work, measured by test lines removed from `app/tests`, not by a new
    crate.
  - **Dependency count.** Painting is not what holds it. ADR 0001's painter
    extraction has largely landed (#1658–#1665, #1717): the direct-paint
    ratchet measures 10 egui painter calls, in 3 files. The domain crates are named by widgets and surfaces, not by
    painters: a ticket reads `EntryKind` and `Position`, the report rows read
    `ClosedTrade`, and the indicator panel edits `InputSpec`.
- If the orchestrator still wants the dependency count to drop, the lever is
  view structs that the owner builds for each widget. That brings back the
  mirror-type cost that parked chart_settings in ADR 0002, so a dropped row
  costs lines, one surface family at a time.

## Amendment, 2026-12-16: adapters leave without the `Tab` move

Decided by the project's coordinator, alongside the matching amendment to ADR
0001. The `*_wiring` and adapter files above no longer wait for `Tab`,
`ChartPane` or `PaperTrading` to leave, and those types stay in place. An
adapter that reads only `PaneCore` and other non-egui `Tab` state becomes
generic over `S: TabShell`, as `control-handlers`' `tab_doors.rs` does. Read
adapters move to their headless owner, the crate whose port they implement
(`control-handlers` or `ui-model`); adapters that read the clock, entropy or
operator paths move to `shell-runtime`. The egui surfaces they borrow are
reached through small chrome ports that `ui-egui` implements.

A step may exceed the +50-line net bar only when it introduces one of those
chrome ports, and its pull request must say so.
