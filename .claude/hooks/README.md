# Agent guardrails

These hooks make the harness enforce three rules: work happens in a worktree,
no command destroys shared work, stops the owner's app or changes his private
files, and no agent merges by hand. That an independent review happened is a
rule of the `implement` skill; no hook checks it.

Wired for Claude Code in `.claude/settings.json` and for Codex in
`.codex/hooks.json`; both call `guardrails.sh` (POSIX sh, no `jq`). Codex's
`commandWindows` lines call Git's `sh.exe` directly, since a nested
`powershell.exe -Command` fails open, and Codex project hooks need one-time
trust in its `/hooks` screen
([Codex hooks contract](https://learn.chatgpt.com/docs/hooks)).

| Mode | Event | Acts on | Effect |
| --- | --- | --- | --- |
| `worktree-guard` | `PreToolUse` | `Edit`, `Write`, `NotebookEdit`, `apply_patch` | Denies a write to tracked source, or a new file beside it, in the main checkout, whatever it has checked out. Untracked files, ignored files and folders git tracks nothing of stay writable. Always denies `cedro.txt` and `quantick-real.toml`. |
| `pr-gate` | `PreToolUse` | `Bash`, `PowerShell`, `exec_command` | Denies destructive commands (see *Destructive commands*). Merge is only head-pinned auto-merge into `main`. `gh pr ready` names the PR number and wants full CI at the exact head, except on an `implement` branch. `gh pr create` is free. Fails closed at a 7 s deadline. |

## Where the gate sits

Opening a PR, draft or not, is free. `gh pr ready` must name the PR number and
wants full CI green at the exact HEAD, except on an `implement` branch (see
*Full CI at the exact head*). No agent merges by hand: after handoff it may run
`gh pr merge <n> --auto --merge|--squash --match-head-commit <reviewed HEAD>`
on its own open non-draft PR into `main`, and the ruleset's required `ci-ok`
holds the merge until CI is green. Any other merge form (immediate,
unpinned, `--admin`, `--no-verify`, `--rebase`, another repository, a `$( )`
sha, compound) is refused, as are `gh api` merges.

The pinned merge is read after stripping **one** leading `cd <dir> &&` (a
directory without spaces), the directory the gate judges, and a trailing
`2>&1` or `| tail [-n] [-N]`; its flags may come in any order and the sha may
be quoted. A second `cd`, `;`, `||`, `$`, another pipe or any other word is
refused.

The PowerShell tool's text is matched, not parsed: `gh pr merge|ready`, a
writing `gh api`, `git push` and the git commands below are denied there in
any form and belong in the Bash tool, `cd <worktree> && <command>`. A denial
is reported to the coordinator, never routed around.

## Destructive commands

`pr-gate` denies these in both shells; each denial says what to do instead.

| Denied | Still allowed |
| --- | --- |
| `git push` with force in any form, or to `main` | a push to a task branch |
| `git commit --no-verify` or `-n` | the same words in the message |
| `git reset --hard`, `git clean -f`, `git checkout -- .`, `git restore .` in the main checkout | the same in a linked worktree or another repository |
| Stopping a process picked by the name or folder `quantick*` | stopping one by its number |
| Writing, moving or deleting `cedro.txt` or `quantick-real.toml` | reading them, and launching with `QUANTICK_CONFIG=<path>` |

The directory is the payload's `cwd`, followed through `cd`, `pushd`, `( )` and
`git -C`; one held in a variable, or not there yet, counts as no move. Not
covered: a name built at run time or held in a script's own variable, a
private file piped into `rm`, other ways to drop changes (`git checkout
-f`, `git switch -f`, `git stash`), `core.hooksPath`, and shell commands run
through the Monitor tool.

## Full CI at the exact head

One full CI run is the jobs in `FULL_CI_CHECKS` (`.claude/hooks/full_ci.sh`):
`gate`, `ci`, `linux-tests` and `harness` on Linux, `windows`, `windows-tests`,
`windows-heavy-tests` and `windows-app-tests` on Windows, in parallel once
`classify` picks the head's mode: `build`, `prose` (only Markdown or `docs/`
paths that no crate names, into the default branch) or `reused` (a `full-ci` draft
flipped to ready whose full jobs are already green at this head). Anything
but `build` skips the Rust jobs and runs `rust-skip`. `gate` is the fast
part: fmt, clippy over the whole workspace, guards, generated-file drift, this
hook suite, the cargo-free Python suites, cargo-deny, the wasm32 check and engine goldens, the fuzz
type-check and the `broker-mt5` tests.

| Event | Runs |
| --- | --- |
| Push to a draft PR | `gate` |
| Push to a draft labelled `full-ci`, or adding that label | `gate` and the seven full jobs |
| Draft flipped to ready | `gate` and the seven full jobs, unless `classify` finds them already green at this head |
| Push to a ready PR | `gate` and the seven full jobs |
| Push to `main` | the same, one run at a time: while one runs only the newest push waits, so one run may cover several merges |
| Any of these on a prose-only pull request | `gate` and `rust-skip` |

**The verdict.** `full_ci.sh verify <worktree> [<sha>]` is the one definition.
It reads the check runs GitHub Actions posted for the exact commit, drops
skipped ones, and requires the newest run of every job in `FULL_CI_CHECKS` to
have concluded `success`. Skipped is no verdict, with one exception: a green
`rust-skip` from the same run as the latest `gate` excuses a job beside `gate`
with no verdict or one cancelled by a superseded run, never a red or running
job, a missing `gate`, or a newer run whose `gate` built Rust. Exit 2 means
GitHub could not answer, and the gate turns that into `ask`, never a pass; a
commit GitHub has never seen is not green.

`pr-gate` calls it for `gh pr ready` against the local HEAD. The denial names
the way through: `gh pr edit <pr> --add-label full-ci`, wait for the full jobs, retry. A merge
owes no such check here: the ruleset's required `ci-ok` holds auto-merge.

## What the gate reads

Both host configurations resolve `guardrails.sh` from the git root where the
session started, so a branch editing the script tests it with
`guardrails_test.sh`; the hook changes for sessions started after it merges.

`pr-gate` splits the command into shell statements, unwrapping wrappers and
nested shells, and rescans the flattened rest, so a quoted commit message
passes. `gh api` merge, draft and ref writes are refused outright. Not
detected, by design: `gh`, `pr` or `api` spelled with quotes, `$`, escapes,
globs or a path (only a command naming `gh` before `pr` or `api` is read), a
program read from a file, a command word built at run time, aliases and
functions defined earlier in the session (`git -c alias.*` too), and a misread
inside a `git` statement's own text; text piped into a
shell or interpreter (`echo … | sh`, `python -c`) is caught only by the
flattened scan. The gate is a guard rail, not a security boundary; GitHub's
protections own enforcement. `worktree-guard` likewise does not see writes
driven from a shell.

## Fail-open by design, except the deadline

Anything `guardrails.sh` cannot determine exits 0 and normal permissions apply:
no edit path or patch header, a path outside a repository, or a failed `git`
query. One exception: the harness lets a command through when a hook outlives
its timeout, so `pr-gate` runs its deep check under its own 7 s deadline
(`QUANTICK_GATE_DEADLINE` sets 1 to 50 s; the test suite uses 50) and denies with "Retry it" when the
check is not done; the settings timeout is 60 s, so the gate decides. Only a
command naming `gh` before `pr` or `api` runs under that
deadline. The other rules ask GitHub nothing, so they run without it.

## Overrides

- `QUANTICK_ALLOW_MAIN_WRITES=1` in the environment before launching disables
  `worktree-guard`, for the rare deliberate edit on the main checkout; the
  private files stay protected.
- `.claude/GOAL.md` is always allowed because it is untracked working state.
  It is never archived. Skills, settings, and hooks are tracked artifacts and
  receive the normal worktree protection.
- `pr-gate` has **no override**. It matches the gated command at the start of
  *any* statement, so a command that writes the workflow out unquoted is
  denied too: an `echo … && gh pr merge …` line, or a heredoc body that a
  shell on the same line may read. Keep the phrase out of the *command*:
  `git commit -F <file>` with the message in a file, or prose written through
  the file tools rather than a shell redirect.

## Declaring a tier

`implement` declares its tier by writing **the branch's own name and
`implement`** into `mission-tier` (a legacy name) in the worktree's
git dir, so it is per-branch and never committed:

```sh
cd "$WT" && echo "$(git branch --show-current) implement" > "$(git rev-parse --absolute-git-dir)/mission-tier"
```

The file holds **`<branch> <tier>`**, so a reused worktree never inherits a
tier. A declaration naming another branch, a detached head, a one-field file
and any word but `implement` all declare nothing. The tier does one thing: an
`implement` branch goes ready without the full-CI check, since `ci-ok` holds
its auto-merge.

## Tests

```sh
sh .claude/hooks/guardrails_test.sh
```

Builds throwaway git repos under a temp dir, exercises every mode including
the fail-open paths, and reports zero failures when intact; CI runs it in
`gate`. It also requires this file and the `implement` skill to write the tier
file exactly as `guardrails.sh` reads it.

## If a hook does not fire

The command hooks need `sh` on `PATH`; on Windows that comes with Git. Check
with `sh --version`. Hook configuration is read at session start, so an edit
to `settings.json` needs a new session before it takes effect.
