# Lessons: what made a change expensive, and the rule it left

Agents write almost every change here, so cost is the files and tokens an agent spends per change. When a fix or feature comes out wide, this log keeps one entry: the case, its cause, its cost, and the rule that now prevents a repeat. Wide refactors are not logged, because they are a cost paid once so that later changes stay narrow.

Measure production `.rs` files only, leaving out tests, fixtures, generated schemas and docs. Over the last 60 merged fix and feat PRs (#1582 to #1882) the median was 4 production files for a fix and 7 for a feature. The target is 6 or fewer.

## 2026-12-16 — #1838: a Cedro fix touched 146 files

- **Cause:** three goals in one branch, which grew to 76 commits.
- **Cost:** 80 production files and +5,342 lines. Review could no longer separate the fix from the rest.
- **Rule:** at about twice the planned production files or lines, or at a second independent goal, stop. Ship the green part that serves the planned goal and open each extra goal as its own plan (#1847, `implement` execute rules).

## 2026-12-16 — #1856: one line of logic cost 9 production files

- **Cause:** a launch value travelled five hops (launch env, app field, control state field, frame stage, frame call) to reach a consumer that could take it at boot. Every hook also had a generated twin of its hand-written document.
- **Cost:** 17 files for a one-line behaviour change.
- **Rule:** use a launch value where boot already holds what it needs (#1890). Keep one hand-written hook document (#1889, −775 lines).
- **Note:** the coordinator first blamed "two env readers". Five independent reviews showed that split is the release/harness safety line. Check a diagnosis before acting on it.

## 2026-12-17 — #1843: one per-chart option touched 90 files

- **Cause:** four goals in one PR. The pane settings registry held only on/off settings, so a three-way choice hand-built its menu intent, submenu and apply arm. The schema gate counted a new `oneOf` branch as breaking, which forced a v1/v2 split.
- **Cost:** 47 production files, of which 8 held the real logic. Plus 10 generated schemas.
- **Rule:** one goal per PR. Choice settings dock in the registry. Adding an input variant is additive (in progress).

## 2026-12-17 — #1882: a third copy of "value in force over time"

- **Cause:** the plan did not ask whether a type already solved the problem. `HeatScaleLog` and `BboTrail` already did.
- **Cost:** a third hand-written step log (+132 lines) that the next "past marks never change" fix would copy again.
- **Rule:** every plan names what it reuses, or "none found" together with what it searched (`Reuse:` line, in progress).

## 2026-12-17 — stale PR bodies (#1856, #1843)

- **Cause:** a PR body was copied from another PR and never re-read.
- **Cost:** history that describes the wrong change, which misleads every later reader and reviewer.
- **Rule:** before arming auto-merge, re-read the body against the diff (in progress).

## 2026-12-17 — the wrong ruler

- **Cause:** the coordinator quoted a median of 11 files per feature, counted from all files rather than production code.
- **Cost:** urgency and spend aimed at a problem that was half the size claimed.
- **Rule:** count production `.rs` files only, and have a skeptic re-measure before a campaign starts.
