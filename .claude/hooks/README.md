# Agent guardrails

These hooks make the harness enforce two rules: work happens in a worktree,
and a code-review covers the exact change before a PR leaves draft.

Wired for Claude Code in `.claude/settings.json` and for Codex in
`.codex/hooks.json`; both call `guardrails.sh` (POSIX sh, no `jq`). Codex's
`commandWindows` lines call Git's `sh.exe` directly, since a nested
`powershell.exe -Command` fails open, and Codex project hooks need one-time
trust in its `/hooks` screen
([Codex hooks contract](https://learn.chatgpt.com/docs/hooks)).

| Mode | Event | Acts on | Effect |
| --- | --- | --- | --- |
| `worktree-guard` | `PreToolUse` | `Edit`, `Write`, `NotebookEdit`, `apply_patch` | Denies the write when it lands in the main checkout while that checkout is on `main`. |
| `pr-gate` | `PreToolUse` | `Bash`, `exec_command` | Denies a non-draft `gh pr create`, `gh pr ready` and `gh pr merge` until a current `code-review-ok` matches the exact change; draft creation is ungated, except on an `implement` branch. Ready and merge also name the PR number and want full CI at the exact head. It also prints the read-cost advisory below, never as part of the gate. |
| `commit-reminder` | `PostToolUse` | `Bash` | Cannot block (the commit already landed). After a `git commit` on a branch ahead of `origin/main`, says the gate is coming: a draft opens freely, and leaving draft wants `code-review-ok` (an `implement` branch owes it before any PR). |
| `guard-watch` | `PostToolUse` | `Edit`, `Write`, `apply_patch` | Cannot block. Runs the already-built `target/debug/quantick-guards --file` over each file just written, never cargo, and reports what the repository guards found. Silent when nothing was found, when the binary has not been built, or when the file is outside a repository. |
| `review-verdict` | `PostToolUse`, `SubagentStop` | `SubagentHandback` | Cannot block. Records `code-review-ok` from a review subagent's `REVIEW-VERDICT` line; see the `implement` tier. Claude Code only. |
| `machine-check` | `SessionStart` | the machine's cargo config | Cannot block. When cargo has no `build.jobs` cap, tells the session to bring [the machine setup](../../docs/dev-machine.md) to the user and run it only with their consent; silent once a cap exists. Fires on `startup` only. |

## Non-main bases: `mission-base`

A task that targets a `feat/*` or `feature/*` branch records
`<branch> origin/<target> <parent issue|none> <grant|none>` in its git dir's
`mission-base` (a legacy name), read by
`mission_base.sh`. A `/feature` child names its parent issue and merge grant;
its key binds the target ref and tip as well as the diff. Invalid records fail
closed; ready verifies the PR base/head, and merge additionally requires the
persisted grant, current base, passing CI and the explicit head-pinned
command. Auto-merge and queue shortcuts into these bases stay the user's.
GitHub branch protections are the security boundary.

## Where the gate sits

A draft PR ships nothing - it cannot be merged - so it opens with no marker.
Leaving draft is where work leaves the branch: a non-draft `gh pr create`,
`gh pr ready` and `gh pr merge` each want a current `code-review-ok`, the
exact-diff key recorded from the code-review skill's verdict. Ready and merge must name the PR
number and want full CI green at the exact HEAD (see *Full CI at the exact
head*). No agent merges to `main` by hand: after handoff it may run
`gh pr merge <n> --auto --merge|--squash --match-head-commit <reviewed HEAD>`,
alone or behind one `cd <worktree> &&`, on its own open non-draft PR into
`main` (`mission_base.sh check-pr ... auto-merge`), and GitHub merges once
the PR's protections pass. Any other merge form into `main` (immediate,
unpinned, `--admin`, `--rebase`, another repository, compound) is refused, as
are `gh api` merges; force-push and direct pushes are GitHub's to refuse. A
`/feature` base keeps its identity, grant and CI check. No other review gates a
PR.

The pinned forms compare by string equality after stripping **one** leading
`cd <dir> &&` (a directory without spaces), the directory the gate judges;
a second `cd`, `;`, `||` or trailing command fails the comparison. Running
`gh pr merge` or `gh pr ready` through the PowerShell tool, which the `Bash`
matcher does not cover, is prohibited: a denial is reported to the
coordinator, never routed around.

## Full CI at the exact head

One full CI run is the jobs in `FULL_CI_CHECKS` (`.claude/hooks/full_ci.sh`):
`gate`, `ci`, `linux-tests` and `harness` on Linux, `windows`, `windows-tests`,
`windows-heavy-tests` and `windows-app-tests` on Windows, in parallel once
`classify` picks the head's mode: `build`, `prose` (only Markdown or `docs/`
paths that no crate names, into the default branch) or `reused` (a `full-ci` draft
flipped to ready whose full jobs are already green at this head). Anything
but `build` skips the Rust jobs and runs `rust-skip`. `gate` is the fast
part: fmt, guards, generated-file drift, this hook suite and the cargo-free
Python suites.

| Event | Runs |
| --- | --- |
| Push to a draft PR | `gate`, then `fast` |
| Push to a draft labelled `full-ci`, or adding that label | `gate`, then `fast` (push only) plus the nine full jobs |
| Draft flipped to ready | `gate`, then the nine full jobs, unless `gate` finds them already green at this head |
| Push to a ready PR, push to `main` | `gate`, then the nine full jobs |
| Any of these on a prose-only pull request | `gate`, then `rust-skip` |
| An unrelated label | `read-cost`; every other job posts skipped |

**The verdict.** `full_ci.sh verify <worktree> [<sha>]` is the one definition.
It reads the check runs GitHub Actions posted for the exact commit, drops
skipped ones, and requires the newest run of every job in `FULL_CI_CHECKS` to
have concluded `success`. Skipped is no verdict, with one exception: a green
`rust-skip` from the same run as the latest `gate` excuses a job after `gate`
with no verdict or one cancelled by a superseded run, never a red or running
job, a missing `gate`, or a newer run whose `gate` built Rust. Exit 2 means
GitHub could not answer, and the gate turns that into `ask`, never a pass; a
commit GitHub has never seen is not green.

`pr-gate` calls it for `gh pr ready` and `gh pr merge`, after the code-review
marker, against the reviewed local HEAD. The denial names the way through:
`gh pr edit <pr> --add-label full-ci`, wait for the full jobs, retry. The
integration merge check accepts `skipping` as well as `pass`, since the
draft-only `fast` job is skipped on every ready head.

## The review marker

The `code-review-ok` marker lives in the worktree's own git dir, so it is
per-branch and never committed. It holds a hash of the branch's diff, not a
timestamp: edit a tracked file after a review and the
gate denies and names both values. A rebase that leaves the diff unchanged
keeps it valid; `origin/main` advancing alone stales nothing. When the change
cannot be identified (no `origin/main`, unrelated histories) the gate falls
back to the commit sha. The gate proves a review was *recorded*, not that it
was *good*.

Both host configurations resolve `guardrails.sh` from the git root where the
session started, so a branch editing the script tests it with
`guardrails_test.sh`; the hook changes for sessions started after it merges.

`pr-gate` splits the command into shell statements, unwrapping wrappers and
nested shells, and rescans the flattened rest, so a quoted commit message
passes. An agent's write of `code-review-ok` is denied, and `gh api` merge,
draft and ref writes are refused outright. Not detected, by design: a program
read from a file, a command word or marker name built at run time, aliases and
functions defined earlier in the session, a misread inside a `git` statement's
own text, and anything run through the PowerShell tool; text piped into a
shell or interpreter (`echo … | sh`, `python -c`) is caught only by the
flattened scan. The markers are workflow evidence, not a security boundary; GitHub's
protections own enforcement. `worktree-guard` likewise does not see writes
driven from a shell.

## The read-cost advisory

When a `feat/` or `fix/` branch's read cost (`tools/read_cost/report.py`)
exceeds the ceiling in `docs/quality/read-cost/ledger.md`, `pr-gate` prints
it and the largest files pulled in by reference alone, as advice, never a
permission decision; anything undetermined within 10 seconds is silent. CI
posts the same number as a sticky PR comment; feature PRs owe no ledger row.

## Fail-open by design

Anything `guardrails.sh` cannot determine exits 0 and normal permissions apply:
no edit path or patch header, a path outside a repository, or a failed `git`
query. The rules it protects are also written in `CLAUDE.md`.

## Overrides

- `QUANTICK_ALLOW_MAIN_WRITES=1` in the environment before launching disables
  `worktree-guard`, for the rare deliberate edit on the main checkout.
- `.claude/GOAL.md` is always allowed because it is untracked working state.
  It is never archived. Skills, settings, and hooks are tracked artifacts and
  receive the normal worktree protection.
- `pr-gate` has **no override**. It matches the gated command at the start of
  *any* statement, so a command that writes the workflow out unquoted is
  denied too: an `echo … && gh pr create …` line, or a heredoc body that a
  shell on the same line may read. Keep the phrase out of the *command*:
  `git commit -F <file>` with the message in a file, or prose written through
  the file tools rather than a shell redirect.

## Declaring a tier

`implement` declares its tier by writing **the branch's own name and
`implement`** into `mission-tier` (a legacy name) beside the marker in the
worktree's git dir, so it is per-branch and never committed:

```sh
cd "$WT" && echo "$(git branch --show-current) implement" > "$(git rev-parse --absolute-git-dir)/mission-tier"
```

The file holds **`<branch> <tier>`**, so a reused worktree never inherits a
tier. A declaration naming another branch, a detached head, a one-field file
and any word but `implement` all declare nothing.

## The `implement` tier

A branch that declares `implement` owes `code-review-ok`, the
exact-diff key, before **any** PR, draft included, and again at ready and merge. The agent never
writes it; Claude Code's auto-mode classifier denies that write.
The `review-verdict` mode does, from the review subagent's report (a background
review's `SubagentHandback` message, a foreground fork's last message). Its
last `REVIEW-VERDICT: pass|fail <worktree> <HEAD>` line counts only while that
worktree still sits at that HEAD, whatever its tier: `pass` writes
`review_key`, the key pr-gate computes, so a later commit leaves it stale;
`fail` removes the record; no line changes nothing. Codex has no such event,
and pr-gate refuses an agent's own write of the marker, so under Codex the user
runs the recording command pr-gate prints, outside the agent. Against `main` or a plain
target no full-CI check is asked for to open or ready a PR; the `main` auto-merge
owes it like every merge. Into a `feature/*` base with a parent issue (a `/feature` child), the general gate applies:
the same marker, full CI at the exact head and, for a merge, the persisted
grant. A plain
`/implement` PR into a `feat/*` or `feature/*` branch records
`<branch> origin/<target> none none` in `mission-base`: the review and its key
measure against that target, `gh pr create` must name `--base <target>`, and the
merge stays the user's unless the user lists that exact target, one branch per
line, in the common git dir's `agent-merge-grant`. A listed target lets the
agent run `gh pr merge` once every PR check passes or is skipped; `main` is
never grantable.

## Tests

```sh
sh .claude/hooks/guardrails_test.sh
```

Builds throwaway git repos under a temp dir, exercises every mode including
the fail-open paths, and reports zero failures when intact; CI runs it in
`gate`. Its last block requires this file to name every marker and the tier
file `guardrails.sh` reads, and to tell an agent to write no other.

## If a hook does not fire

The command hooks need `sh` on `PATH`; on Windows that comes with Git. Check
with `sh --version`. Hook configuration is read at session start, so an edit
to `settings.json` needs a new session before it takes effect.
