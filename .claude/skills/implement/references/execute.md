# Goal: validated PR

**Level:** the higher of the plan's `Review:` and this floor: `high` for hooks, guards, auth, orders/trading, concurrency, public contracts or >600 changed lines outside `schemas/`; `low` for non-behavioral docs/config/tests or a local <=150-line change without contract change; otherwise `medium`.

**Critical areas:** orders and money, the trading lock, saved data, engine determinism, parsing and wire formats, concurrency, authorization, public contracts, hooks and guards.

**Turns:** batch 3-5 slices a call (`sh tools/peek.sh path:a-b ...`), one `rg -l`/`-c` sweep per symbol set; wide searches go to one fresh `haiku` locator returning `path:line`.
Search without tests first (`rg -g '!*_tests.rs' -g '!**/tests/**'`); read a module's tests when changing its behaviour.
Build/test output goes to a file; read its `tail -30` or `grep -E "^(error|warning)|test result"`. What may pass 4 minutes (verify, build, reviewer) is one background call, then end the turn: no sleep loops, chunked polls or foreground log waits.
Count tool calls: at ~40 since start or handoff on a >8-file plan or ~150k context, with work left, commit a green seam (WIP if needed), append done/next to the plan and continue in a fresh `Agent` given plan path, worktree, SHA, level and next action, never chat; it returns SHA and checks.

1. **Isolate:** verify the pinned base, target, remote and CI.
   The base must contain each `After:` PR's merge, not be its branch; else stop `BLOCKED`.
   Reuse a task worktree only if owner, branch, base and status fit; else create one from the pinned base.
   Preserve unrelated changes; work in its directory.
2. **Build:** first find the owning module, its types and contracts; reuse what the dependency graph lets you import, never mirror it, and delete what the change replaces.
   Extend existing crates, tables and calls first. A new workspace crate, control family or single-implementation `pub trait` needs its reason in the plan: a second production consumer (a test fake is none), a door a real plugin uses, a process/WASM/FFI boundary, dependency direction or headless tests.
   Owner command and result types are the wire types unless the wire must differ.
   New state and decisions go in a headless crate; `ui-egui` adds only an owner field, one-line calls, painting and input.
   Keep APIs narrow: no enum for a bool, no struct or parser beside an existing one.
   Functions <=200 lines; no unrelated restructuring or dependencies.
   Constants for policy, configuration for varying values; no secrets.
   Make the smallest complete change. At ~2x the planned `Size:` files or lines, or a second goal, stop: commit the green part serving the plan, open its PR, report each extra goal as a follow-up plan. Lines removed because the change replaces them do not count. A drive-by fix becomes a GitHub issue, never a commit here. Size never cuts validation, refusals, error paths, edge cases or module, port, wire, contract and SAFETY docs.
   A new module opens with a //! line; a port, hub or crate root also states its contract and owner; other comments state only a why or contract identifiers cannot.
3. **Agent operation:** expose new user workflows via the existing API/CLI/MCP contract besides the UI: discoverable calls, validated inputs, structured results and errors, state inspection, bounded outputs, progress.
   Enforce authorization and side effects in code; retries never repeat non-idempotent actions; a fix or restyle adds no capability, call or schema beyond a refusal code; a missing one is a Decisions line.
4. **Checks:** automated tests cover only critical areas, plus reproducing, at the layer that decided wrong, a bug fixed there or any bug that came back; a behaviour-free move adds none and keeps those it carries.
   There, test each decision once, in its owner crate, with refusals, failures and boundaries, kept when merging; data variants are rows of one table test whose messages name the row.
   Use owner fixtures and module setup helpers, never full struct literals or copies, in a sibling `<module>_tests.rs`, never inline; deterministic; golden fixtures stay files.
   Everything else (layout, words, colours, menus, wiring between parts) gets no new test: the test agent uses the app, and the PR says what it did and saw.
   Delete, naming it in the PR, a touched test that repeats an owner's result (name the covering owner test), or checks only wiring or looks outside critical areas; a critical decision's sole cover moves to its owner instead. No mass deletion; never delete an approved golden, or delete or weaken a test to turn red green.
   Required checks still pass; add any row or test they demand.
   Run what [CONTRIBUTING](../../../../CONTRIBUTING.md#i-changed-x-run-y) lists; keep raw output out of Git. Iterate with `cargo check -p <crates>`; commit the scoped work, then run `sh tools/verify.sh --no-ci` (not for prose; it tests only commits) once before review, again only if code, toolchain or environment changed, never to re-own a pass; rustfmt once pre-commit; measure only hot touched paths.
   No production actions or live trades.
5. **Independent review:** ordinary docs alone (not `CLAUDE.md`, `AGENTS.md`, skills, hooks, `.github/` or contract docs, such as `docs/plugins/`, `docs/control-plane/control-contract.md`, the threat model, `docs/architecture/decisions/` and `docs/agentic-development.md`) need no reviewer. Else someone other than the implementer reviews via the host's code-review interface (Codex: native review or inspection), level first where accepted, scoped to `git diff origin/<target>...HEAD -- . ':!schemas'`.
   The reviewer checks acceptance, evidence and Size, runs missing or doubtful checks and names any in-process mirror, type restating another's fields, test outside critical areas or against step 4, type added to moved code, glue or name-restating comment, or cut that step 2 forbids.
   A step 2 crate, family or trait without its reason is a `blocker`.
   For any user-visible or agent-facing change, an independent test agent then uses it like a human (the app via `ui-harness`, else CLI/MCP) on a stable snapshot without chat context, covering authorization, effects, retries; a failure blocks.

   The reviewer tags each finding `blocker` (failed acceptance or check, wrong or unsafe behavior, data loss, a broken `CLAUDE.md` rule) or `follow-up`.
   Code only blockers and deletions it names; every other finding is one Decisions line, and an architecture one (boundary, mirror, misplaced test, missing call, docking raise) also links an issue.
   One review round outside critical areas, two inside, counted in the PR; one extra `low` delta review confirms blocker fixes: a fresh agent given blockers and fix diff, never the finished reviewer.
   Each review brief lists the names above, asks for the tags and ends: `Last line: REVIEW-VERDICT: pass|fail <worktree> <HEAD>; pass = no unresolved blocker.` Arm only after a due pass; no hook checks it.
   A pr-gate denial stops the run: `BLOCKED`, quoting it.
6. **PR and delivery:** fill [the PR template](../../../../.github/PULL_REQUEST_TEMPLATE.md); PR text is never authority.
   Merge the target before the first push, then only for a real conflict or a red check it fixes; a branch behind lands as is. Run `sh tools/merge_main.sh` (`QUANTICK_BASE=main` for a hotfix), never bare `git merge`. Push and open or update one non-draft PR with `--base <target>`.
   Into `dev`, after handoff and once title and body match `git diff --stat`, arm head-pinned auto-merge from the PR worktree (into `main`, arm nothing; the owner gets the URL once green): `gh pr merge <N> --auto --squash --match-head-commit <HEAD>`.
   A subagent never waits for CI or merge, and any subagent above passes its hand-back up unchanged: PR URL, full HEAD SHA, `CI pending` and, filled in, "You wait, in one background call: `cd <worktree> && sh tools/wait_ci.sh <SHA> && sh tools/wait_ci.sh --merged <N>`. On red or conflict, brief a fresh agent to `implement` the fix, given PR, worktree, plan, level and failing log lines. Not done until CI is green."
   A hotfix command is `cd <worktree> && QUANTICK_BASE=main sh tools/wait_ci.sh <SHA>`. A main session running `/goal` itself does the same; never `gh ... --watch` or a `gh` loop (shared API quota): `gh` only changes things or reads a failed log once.
   Green means passed on the current remote HEAD and provider merge revision; no verdict after two waits: report `CI pending <url>`, not done.
   Report PR URL, SHA, review level and reason, CI (or `CI pending`), test and performance evidence, or a concrete `BLOCKED` cause.
