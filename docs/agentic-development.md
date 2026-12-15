# Building quantick with agents

Most of this repository is written by AI agents working under a human
maintainer. Here that means something narrow and checkable: the workflow that
turns an objective into a merged pull request is itself committed to the
repository, as skills the agent loads, gates it has to pass, and hooks that
refuse the work when it skips one.

This document describes that workflow as it runs today. It is not a rule for
contributors — [`CONTRIBUTING.md`](../CONTRIBUTING.md) is — and it changes
nothing about what the code has to prove. Earlier versions of the process, and
why each was replaced, are in git history.

## Why skills plus hooks

An instruction written in markdown is advice. A long agent session drifts away
from advice — not maliciously, just by attention decay: it is forty tool calls
deep, the objective has narrowed to the bug in front of it, and the rule about
worktrees was in a file it read an hour ago.

So the rules that matter most are walls the harness enforces, and everything
else is a *skill*: a loadable procedure with its own acceptance criteria,
invoked by name.

## The skills

Each workflow is a directory under `.claude/skills/` with a `SKILL.md`. Claude
Code invokes it as `/name`. Codex discovers the thin adapter with the same name
under `.agents/skills/` and invokes it as `$name`, following the
[Codex skill discovery contract](https://developers.openai.com/codex/skills);
the adapter reads the canonical workflow, so the two agents do not own
competing copies.

| Skill | What it owns |
| --- | --- |
| `implement` | The default path. It writes a plan of about 200 tokens and a `/goal` line, and does nothing else. The goal then builds, takes one independent review at a level set by risk, gets a test agent for anything user-visible, and delivers a ready PR with green CI. |
| `feature` | `implement` for work too large for one PR. It splits the work into the fewest child goals, cutting only at a crate or port boundary, fixes their shared design up front, and judges the combined result as one PR. |
| `issue` | Turns an idea into an issue with scope, acceptance criteria, labels and board placement. `/issue start <N>` picks one up and hands it to `/implement`. |
| `new-extension` | The build-time form of `CLAUDE.md`'s docking rule: a feature designed as a new file plus one registration line from the start. |
| `ui-harness` | Every user-visible surface reachable from a fresh launch by environment hooks alone, zero clicks, and the QA pass built on it: it drives each affected surface, asks the live control plane what the application believes is on screen, and reads captures against a defect checklist. |
| `trader-ux-review` | The harness's screenshots, judged by trader personas: does this cost attention, clicks or trust while the market is moving? |
| `ai-review` | A diff read as an AI engineer would — modularity, decoupling, agent readiness and legibility — posted to the PR as resolvable threads. |

`ui-harness` is the product's *operable without a hand* rule applied to the
development loop: the control plane lets an agent operate the application, the
harness hooks let it *test* it, and a capability reachable only by mouse fails
both.

## The gates

Three things stand between a change and `main`, and none of them is the agent's
own judgement that it is finished:

- **The checks** in [`CONTRIBUTING.md`](../CONTRIBUTING.md#checks), which CI
  runs on every PR and on every push to `main`. A PR with red CI does not merge.
- **One independent review sized by risk**, plus a test agent for anything
  user-visible or agent-facing, under the rules in
  [`execute.md`](../.claude/skills/implement/references/execute.md).
- **The hooks** in [`.claude/hooks/README.md`](../.claude/hooks/README.md),
  which deny work outside a worktree and a PR without a recorded review.

One design point in those hooks is worth pulling out, because it is what makes
the review gate honest rather than decorative:

> `code-review-ok` is keyed on **a hash of the change the review covered**, not
> a timestamp, a boolean or the head commit, and a hook writes it from the
> reviewer's verdict line, never the implementing agent.

A rebase or an amend that leaves the change alone keeps the review; a rebase
that lands the branch on upstream edits to the very files it changes stales it,
which is when a second look is worth most. The key proves a review covered this
change; it cannot prove the review was *good*.

## The goal record

A goal's plan stays outside Git (ignored `.claude/GOAL.md` or a file beside the
worktrees). After delivery, the PR body keeps the outcome, the measured size and
the review and CI evidence. `.gitignore` keeps goal files, evidence folders and
`docs/` dossiers out of `git add`, so raw execution records do not accumulate in
the repository.

## What this does not claim

No human reviews each PR: the maintainer delegated that supervision to agents,
and each PR records its independent agent review in the PR body. No agent
merges to `main` by hand either; GitHub auto-merges a PR once CI passes. The
gates catch classes of failure — drift, unreviewed changes, untested surfaces,
mouse-only capabilities — not all failure. And the process is only as good as
the acceptance criteria a plan writes down, which is a human judgement at the
start of every session.

Cost is managed by policy, not measured per PR: the review level is sized by
risk, and the token telemetry was removed in #1761.

## Why the rules read the way they do

`CLAUDE.md` states each working rule operatively and keeps no argument. The
arguments still true are here.

**The headless rule names the feeds as an exception because they always were.**
A feed's whole job is a socket: it awaits and it stamps arrival with the clock.
A rule with a standing exception nobody wrote down is worse than a narrower
rule, because the first agent to check it finds the rule false and cannot tell
which half is wrong. So the exception is stated narrowly: what determinism
depends on is that neither the async nor the clock read *crosses the
`FeedEvent` channel*. That is the property the golden tests protect.

**Lint levels live in `[workspace.lints]` and the toolchain is pinned.** A flag
on a command line is in force only when somebody types that command, so the
narrow `cargo clippy -p <crate>` a session runs between edits once checked at a
laxer level than CI, and the red arrived late on code that was clean locally.
In the manifest the level applies to every cargo invocation.
`rust-toolchain.toml` does the same one layer down: an unpinned `stable` made a
toolchain release look like a regression. Both buy one property: a red means
the change is wrong.

**`guards` has an empty manifest by design.** The guards read files and count
lines. Living inside the largest crate meant building it before the cheapest
question could be answered; a ratchet is meant to fire while you work, and one
that is expensive to consult gets consulted late, when its finding costs most.

**The edit loop is `cargo check`, not the gate.** An agent with no name for the
fast path runs the slow one on every edit. A one-package `cargo check` skips
codegen and linking and answers in well under a minute, where a workspace build
takes many.

**Reviews diff against `origin/main`.** `git fetch` moves `origin/main` and
leaves the local `main` ref behind, so `main...HEAD` in a worktree credits other
branches' merged work to the branch under review.
