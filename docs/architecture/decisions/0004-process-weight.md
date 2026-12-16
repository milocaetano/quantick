# ADR 0004: process weight, what to keep, merge or drop

- Status: implemented in part (#1761, #1765), accepted 2026-12-13. The trader
  accepted the safe subset: drop the telemetry and merge the duplicates.
  `app_lines` stays, and the sunsets are not adopted. See "Accepted subset"
  below.
- Measured at: `origin/main` `5d2dda253`.

## Context

Process weight is measurable friction on every feature PR:

- 141 `app_lines` baseline fragments were signed in the 30 days since
  2026-11-13, each a PR that grew past the ratchet.
- `crates/guards` is 21,508 lines, with 17 baseline, allowlist and exemption
  files.
- CI runs Python meta-jobs (read-cost, edit-loop, the prose classifier, the
  ratchet delta).
- The documentation is spread out, and the jargon is heavy.

#1750 already took the jargon off the human path. This record inventories the
rest and proposes what to cut.

## How "catches" were measured

No CI history survives in Git, so two proxies are used, both over the 30 days
since 2026-11-13:

- **Fragments**: baseline fragments added under `crates/guards/*-baseline.d/`.
  A fragment is a PR that grew past a ratchet and signed for the growth. That
  is friction a reviewer can see, not a prevented regression.
- **Fixes**: commits whose subject says the change answers a guard's finding
  (it fixes, splits, moves or trims something for that guard). Tighten and fold
  commits are excluded. The count is a floor: a PR that fixed a finding before
  its first push leaves no trace.

"Lines" means production plus test lines of the guard's own modules. Shared
infrastructure (`ratchet`, `fold`, `report`, `exemption`, `lib`, `main`, the
guards' own integration tests) is about 4.8k lines and is counted separately.

## Inventory: guards

| Guard | What it prevents | Last fix or catch (proxy) | Fragments in 30 days | Lines | Group |
|---|---|---|---|---|---|
| `graph` | reverse crate edges; links to `feed`, `gateway` and `platform` from outside the shell | 2026-12-08, shell-layer rule (ADR 0001) | — | 1,435 | keep |
| `cycle` | module cycles inside a crate (budget 3) | 2026-12-12, speaker lifecycle moved to `platform` | — | 1,035 | keep |
| `headless` | UI, network, async or wall clock below the shell | 2026-12-12, wall clock pinned in a test frame | — | 1,051 | keep |
| `size` | a file over 1,500 production lines (budget 0, no exceptions left) | many; the most-cited rule | — | 1,371 | keep, drop its baseline file |
| `language` | non-English text in repository files | 2026-12-11 | — | 263 | keep |
| `encoding` | BOM or non-UTF-8 sources | rare | — | 242 | keep |
| `durable_write` | raw writes to the trader's files outside the durable helper | 2026-12-04, introduced with real findings | — | 444 | keep |
| `generated` | hand edits to generated indexes | frequent (82 subjects mention regeneration) | — | 1,033 | keep |
| `context` | growth of agent instruction files | 2026-11-26 | 6 | 1,021 | keep, absorb `instruction_links` |
| `instruction_links` | dead local links in instruction files | 2026-11-24 | — | 291 | merge into `context` |
| `single_consumer` | a crate only one other crate links, unsigned | 2026-12-08 | — | 272 | merge into `graph` |
| `test_modules` | inline `mod tests {}` (budget 0; the migration finished 2026-12-13) | 2026-12-13 | 15 | 278 | keep as a zero rule, drop its baseline file |
| `direct_paint` | egui painter calls outside `scene_painter.rs` | migration; 10 calls left in 3 files | 11 | 586 | finish the last 10, then a zero rule (about 60 lines), drop its baseline file |
| `ui_free` | egui-free code piling up in `ui-egui` | 2026-12-12 (signing, not fixing) | 76 | 1,088 | keep, fold its exemptions file into the baseline |
| `app_lines` | `ui-egui`'s absolute size | none that `size` or `ui_free` did not also report | **141** | 226 | **drop** |
| `window_reach` | the window reaching into owners' state | 2026-12-11 | 32 | 660 | keep (migration ratchet) |
| `extension_boundary` | root types growing past their caps; port shapes drifting | 2026-12-05 | 48 | 984 | keep, merge its two baseline files into one |
| `impl_spread` | one type's `impl` blocks spread across files (budget 4) | 2026-12-06 (a fix to the guard itself) | — | 1,528 | merge with `struct_width` into one type-size guard |
| `struct_width` | structs with dozens of fields (200 measured, 253 signed) | none found | 13 | 489 | merge with `impl_spread` |
| `panic_hygiene` | panic sites and string errors in production (316) | 2026-12-11, deny in zero crates | 30 | 419 | keep until a crate reaches 0, then move that crate to clippy's `unwrap_used`, `expect_used` and `panic` |
| `evidence` | agent goal and evidence files committed to Git | 2026-11-27 | — | 241 | **drop**, replaced by about six `.gitignore` lines (one negation keeps the allowed file); a forced `git add -f` would no longer be caught |
| `blast_radius` | report only: where a diff deposited its lines | none, ever (last change 2026-09-05) | — | 639 | **drop** |
| `delta` | merge-base comparison for aggregate ratchets | infrastructure | — | 643 | keep while the aggregate ratchets exist |
| `scratch` | tests that spell `temp_dir()` themselves instead of the self-removing scratch | 2026-12-07, scratch paths shared through `test-support` | — | 351 | keep |
| `scratch_dir` | test scratch helper | infrastructure | — | 99 | keep |

Nothing here duplicates clippy or cargo-deny today. Clippy has no file-size,
dependency-direction, headless, cycle, language or generated-file check.
`panic_hygiene` is the only partial overlap: clippy can deny panic sites, but it
cannot ratchet a count down, so the move to clippy happens one crate at a time,
as each crate reaches zero.

## Inventory: CI meta-jobs

| Job | What it prevents | Gates the merge? | Last catch | Python lines | Group |
|---|---|---|---|---|---|
| `classify` (`prose_only.py`) | full Rust CI on prose-only PRs | yes, but it only routes | n/a (it saves runner time) | 203 | keep |
| `gate`: `ratchet_delta.py` | PR-level aggregate growth past the ratchets | yes | 2026-11-25 | 194 | keep while aggregate ratchets exist |
| `gate`: `test_workflow_policy.py` | edits to the workflow that break its own invariants | yes | 2026-11-25 | 237 | keep |
| `read-cost` and `read-cost-ledger` | nothing: they measure agent read cost and post a sticky comment | **no** (not in `ci-ok`'s `needs`) | none, telemetry | 2,222 | **drop from PR CI**; keep the tool, run it by hand |
| `edit-loop` workflow | nothing: it measures editing cost on `main` and by hand | **no** | none, telemetry | 2,582 | **drop the workflow**; keep the tool, run it by hand |
| `binary_hook_scan.py` | a reused binary skipping a hook-relevant change | yes | none since 2026-09-19 | 237 | keep, review in 60 days |
| `windows_test_coverage.py` | a Windows test selector silently dropping a test | yes | none since 2026-09-19 | 469 | keep, review in 60 days |
| `affected_crates.py` | nothing; it scopes tests to the crates touched | yes | n/a (it saves runner time) | 471 | keep |
| `supply-chain` (cargo-deny advisories, fuzz) | vulnerable or banned dependencies | scheduled | — | 0 | keep |

## Accepted subset

The trader accepted two of the proposed steps and nothing else:

1. **Drop the telemetry.** Delete `blast_radius`, `evidence` (replaced by
   `.gitignore` lines), the `read-cost` and `read-cost-ledger` jobs, the
   `edit-loop` workflow, and the Python, baselines, hook advisory and docs
   that only they use. The tools are deleted, not kept for hand runs.
2. **Merge the duplicates.** `single_consumer` into `graph`,
   `instruction_links` into `context`, `impl_spread` with `struct_width`,
   the two `extension_boundary` baselines, and `ui-free-exemptions.txt` into
   the `ui-free` baseline. Each merged guard must still fail every case either
   old guard failed.

Not adopted:

- `app_lines` stays, with its baseline, its job and its docs.
- `size`, `test_modules` and `direct_paint` keep their baseline files.
- No other guard is weakened, and no ratchet is raised.

The proposal below is kept as written, for the record.

## Decision (proposed)

**Drop**:

- `app_lines`: 141 signatures in 30 days, and every one is a toll on a feature
  PR rather than a catch. `size` and `ui_free` keep the shape.
- `blast_radius`: a report nobody reads.
- `evidence`: replaced by about six `.gitignore` lines.
- The `read-cost` and `edit-loop` jobs. They gate nothing, and their tools stay
  runnable by hand.

**Merge**:

- `single_consumer` into `graph`;
- `instruction_links` into `context`;
- `impl_spread` and `struct_width` into one type-size guard;
- the two `extension_boundary` baselines into one file;
- `ui-free-exemptions.txt` into the `ui-free` baseline.

**Sunset to zero rules, with no baseline file**: `size`, `test_modules`, and
`direct_paint` once its last 10 calls are gone.

**Keep** everything else.

## Measured outcome if fully adopted

| Measure | Today | After | Change |
|---|---|---|---|
| `crates/guards` lines | 21,508 | about 19,100 (estimate) | about −2.4k (−11%) |
| Baseline, allowlist and exemption files | 17 | 10 | −7 |
| Guards registered in `quantick-guards` | 22 | 17 | −5 |
| CI jobs on a PR (`ci.yml`) | 15 | 13 | −2 (`read-cost`, `read-cost-ledger`) |
| Workflows | 3 | 2 | −1 (`edit-loop`) |
| Python under `tools/` that CI runs | about 6.6k | about 1.8k | about −4.8k |
| Signatures a feature PR typically owes | app-lines + ui-free | ui-free | −1 |

The guards estimate is broken down as follows:

| Change | Lines |
|---|---|
| Drop `blast_radius`, `evidence` and `app_lines` | −1,106 |
| Turn `direct_paint` into a zero rule | about −520 |
| Merge `impl_spread` and `struct_width` | about −400 |
| Merge `single_consumer` into `graph` | about −120 |
| Merge `instruction_links` into `context` | about −100 |
| Simplify `test_modules` and `size` to zero rules | about −150 |

The guards stay the bulk of the weight, and that is intended: most of their
lines enforce the design rules that `CLAUDE.md` names as non-negotiable, and no
off-the-shelf linter checks those. The visible cut is in what a contributor
meets: one fewer signature per feature PR, 7 fewer baseline files, and no
telemetry jobs on a PR.

## Order, as proposed

Each step is one PR with net ≤ 0 lines, and each reverts cleanly.

1. `.gitignore` replaces `evidence`; drop `blast_radius`.
2. Drop `app_lines` and its baseline, and update `CONTRIBUTING.md`'s fragment
   example to `ui-free`.
3. Drop the `read-cost` jobs and the `edit-loop` workflow. The tools and their
   READMEs stay.
4. The merges: `single_consumer` into `graph`, `instruction_links` into
   `context`, the type-size guard, and the baseline files.
5. Finish `direct_paint`'s last 10 calls, then turn the three zero ratchets into
   plain rules.

## Rejected options

- **Replace the guards with clippy.** Clippy has none of the dependency,
  headless, size, cycle, language or generated-file rules.
- **Drop the migration ratchets** (`window_reach`, `extension_boundary`,
  `ui_free`). They are mid-migration, and removing them would let the shapes
  they are draining grow back.
- **Squash or slim the CI job graph further.** The Linux and Windows split is
  what keeps the verdict under 15 minutes (`perf(ci)` history, 2026-09-19).
