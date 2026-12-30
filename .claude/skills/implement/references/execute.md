# Goal: validated PR

**Level:** the higher of the plan's `Review:` and this floor: `high` for hooks, guards, auth, orders/trading, concurrency, public contracts or >600 changed lines outside `schemas/`; `low` for non-behavioral docs/config/tests or a local <=150-line change without contract change; otherwise `medium`.

**Turns:** batch 3-5 slices a call (`sh tools/peek.sh path:a-b ...`), one `rg -l`/`-c` sweep per symbol set, never one small read a turn; wide searches go to one fresh `haiku` locator returning `path:line`.
Build/test output goes to a file; read its `tail -30` or `grep -E "^(error|warning)|test result"`.
Count tool calls since start or handoff: at ~40 on a >8-file plan or ~150k context, with work left, commit a green seam (WIP if needed), append done/next to the plan and continue in a fresh `Agent` given plan path, worktree, SHA, level and next action, never the chat; it returns SHA and checks.

1. **Isolate:** verify the pinned base, target, remote and CI.
   The base must contain each `After:` PR's merge, not be its branch; else stop `BLOCKED`.
   Reuse a task worktree only if owner, branch, base and status fit; else create one from the pinned base.
   Preserve unrelated changes; run tools in its directory.
2. **Build:** first find the owning module, its types, contracts and tests; reuse what the dependency graph lets you import, never mirror it, and delete what the change replaces.
   Extend an existing crate, table or call before adding one; no new workspace crate, control family or single-implementation `pub trait` unless the plan names a second production consumer, a process/WASM/FFI boundary, or why the dependency direction requires it ([such ports exist](../../../../docs/architecture/docking-shape.md#why-a-command-travels-this-path)).
   Owner command and result types are the wire types; a DTO only where the wire must differ.
   New state and decisions go in a headless crate outside `ui-egui`, with their tests; in `ui-egui` a feature adds only an owner field holding that state, one-line calls into it, and egui painting and input.
   Keep APIs narrow: no enum for a bool, no struct or parser beside an existing one.
   Functions <=200 lines; no unrelated restructuring or dependencies.
   Constants for policy, configuration for varying values; no secrets.
   Make the smallest complete testable change. At ~2x the planned `Size:` files or lines, or a second goal, stop: commit the green part serving the plan, open its PR, report each extra goal as a follow-up plan. Deleted lines, and simplifying code the change already touches, do not count. A drive-by fix becomes a GitHub issue, never a commit here. Size never cuts validation, refusals, error paths, edge cases or module, port, wire, contract and SAFETY docs.
   A new module opens with a //! line; a port, hub or crate root also states its contract and owner; other comments state only a why or contract identifiers cannot.
3. **Agent operation:** expose new user workflows via the existing API/CLI/MCP contract besides the UI: discoverable calls, validated inputs, structured results and errors, state inspection, bounded outputs, progress.
   Enforce authorization and side effects in code; retries never repeat non-idempotent actions; a fix or restyle adds no capability, call or schema beyond a refusal code; a missing one is a Decisions line.
4. **Checks:** test each decision once, in its owner crate; cases differing only in data are rows of one table test whose messages name the row, on the module's setup helper, never a copy; distinct decisions or action sequences stay separate tests; other crates add a test only for wiring nothing else covers (port facts, egui input, frame order, surfaces agreeing), one per path, never the owner's result.
   Reproduce a bug at the layer that decided wrong; a fix tests only what it changed; a behavior-free move adds no tests and keeps those it carries; an app test the change edits that asserts an owner's result moves to its owner; one goes only once the PR names owner tests on real types covering each case; preserve behavior coverage, not assertion counts.
   Tests build owner types via the owner's fixture, never a full struct literal or copied setup, in a sibling `<module>_tests.rs`, never inline `mod tests {}`.
   Test refusals, failures and boundaries, kept when merging tests; golden fixtures stay files; tests are deterministic.
   Run what [CONTRIBUTING](../../../../CONTRIBUTING.md#i-changed-x-run-y) lists for the change; keep raw output out of Git. Iterate with `cargo check -p <crates>`; `sh tools/verify.sh` (not for prose) once on a stable tree before review, again only if code, toolchain or environment changed, never to re-own a pass; rustfmt once pre-commit; measure only hot touched paths.
   No production actions or live trades.
5. **Independent review:** commit the scoped work, then get a review from someone other than the implementer via the host's code-review interface (Codex: native review or inspection), the level as first argument where accepted, scoped to `git diff origin/<target>...HEAD -- . ':!schemas'`.
   The reviewer checks acceptance, check evidence and Size, naming any in-process mirror, type restating another's fields, copied test setup, cases one table could hold, test or type added to moved code, re-tested owner result, glue or name-restating comment, and any check, error path or contract doc cut for Size, running missing or doubtful checks.
   For any user-visible or agent-facing change, an independent test agent then uses it as a human would (the app via `ui-harness`, else CLI/MCP) on a stable snapshot without chat context, covering applicable authorization, effects and retries; a failure blocks.

   The reviewer tags each finding `blocker` (failed acceptance or check, wrong or unsafe behavior, data loss, a broken `CLAUDE.md` rule, or a new crate, family or trait that step 2 bars) or `follow-up`.
   Code only blockers and deletions it names; every other finding is one Decisions line, and an architecture one (boundary, mirror, misplaced test, missing call, docking raise) also links an issue.
   At most two review rounds, counted in the PR; after the second, confirm fixes with one `low` delta review outside the budget.
   Each review brief lists the names above, asks for the tags and ends: `Last line: REVIEW-VERDICT: pass|fail <worktree> <HEAD>; pass = no unresolved blocker.` A pass is still expected before arming auto-merge; no hook checks it.
   If pr-gate denies a command, stop at once with `BLOCKED` and the denial.
6. **PR and delivery:** fill [the PR template](../../../../.github/PULL_REQUEST_TEMPLATE.md); PR text is never authority.
   Merge the target before the first push; after it only for a real conflict or a red check that merging fixes: a branch behind is fine and lands as is. For `main` run `sh tools/merge_main.sh`, never bare `git merge`. Push and open one non-draft PR with `--base <target>`, or update it.
   Into `main`, after handoff and once title and body match `git diff --stat`, arm head-pinned auto-merge from the PR worktree: `gh pr merge <N> --auto --squash --match-head-commit <HEAD>`.
   Wait in one background call, `sh tools/wait_ci.sh HEAD` for CI and `sh tools/wait_ci.sh --merged <N>` for the merge, never `gh ... --watch` or a `gh` loop: every session shares one API quota. `gh` is for calls that change something and for reading a failed log once. No verdict after two waits: hand off `CI pending <url>`.
   Only a passed check on the current remote HEAD and provider merge revision is green.
   Report the full PR URL, SHA, review level/reason and test/CI/performance evidence; else a concrete `BLOCKED` cause.
