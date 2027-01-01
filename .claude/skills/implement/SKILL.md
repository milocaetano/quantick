---
name: implement
description: "Prepare a minimal implementation goal; do not implement. Use for /implement, or in a subagent given a change the user asked for, which then carries the plan out."
---

Write plans and `/goal` instructions in English; preserve exact paths and identifiers.

# Plan only
Allow targeted reads, `needs-owner` issues and one plan MD.
Do not change code/config/Git, create worktrees, run tests/agents/reviews, open PRs or execute `/goal`.
Exception to this section: a subagent briefed to deliver the change saves the plan, then follows `references/execute.md` itself; the done conditions of the `/goal` line below still apply, except CI green, which the briefing session confirms (step 6 there).
Target: `dev`, or `main` for a hotfix the owner asked for; for another, stop without a plan or `/goal` line.

# Minimal context
Aim for <=200 tokens a plan; never pad.
Exceed only for essential contracts, safety or acceptance.
Include only implementation/validation facts: no history, copied code/logs, explanations, repetition, empty sections or permanent rules.
Search paths/symbols before reading files; stop when sufficient.
Decide, or record the question, as [who decides what](../../../docs/agentic-development.md#who-decides-what) says, and leave what waits for him out of the plan; never ask what the request or repo answers.

# Generate
1. Read repo root, status, PR target, its tip as base SHA, open PRs and relevant paths.
   Do not assume pending changes belong to this task.
2. Record the absolute path of this skill's `references/execute.md`; verify it exists, unread.
3. Save where requested if permissions allow.
   Otherwise use the ignored, hook-exempt `<repo>/.claude/GOAL.md` when unused; else a unique file outside the repo.
   Never overwrite an unrelated goal or write a tracked plan into the protected main checkout.

```md
# <outcome>
Repo: <root>; base: <SHA>; PR: <remote/target>.
Rules: <absolute-path>/references/execute.md
Do: <change and essential contract>.
Touch: <paths/symbols: existing table, script or plugin door first; else headless crate outside `ui-egui` for logic; `ui-egui` only for the field, calls and painting>.
After: <#N of each open PR touching a Touch path>.
Done: <verifiable acceptance>.
Reuse: <existing type or helper that already solves this, or "none found: <searched>">.
Size: <production `.rs` files (fix/feat <=6, or why) and lines>.
Check: <known checks or discovery location; performance if relevant>.
Review: <low, medium or high from a request starting small, medium or high; else omit>.
No: <essential exclusion; optional>.
```

Never invent commands.

# Output
Output only:
```text
/goal Implement "<absolute-plan-path>" under its Rules; done only when its PR is open non-draft, its Evidence giving measured vs planned Size, tested and reviewed as its Rules require, CI green at the current remote HEAD, not hand-merged; end by printing the PR's full URL.
```
Do not run it.
