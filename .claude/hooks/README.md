# Agent guardrails

Two rules in CLAUDE.md were enforceable only by an agent remembering them:
work happens in a worktree, and a code-review covers the exact change before a
PR leaves draft. An instruction in markdown is advice a long session can drift
away from. A hook is a wall. These make the harness enforce both.

Wired for Claude Code in `.claude/settings.json` and for Codex in
`.codex/hooks.json`; both call `guardrails.sh` (POSIX sh, no `jq`) and are
covered by `guardrails_test.sh`. Codex runs each `commandWindows` in
PowerShell itself, so those lines call Git's `sh.exe` directly and return its
exit code; a nested `powershell.exe -Command` loses its variables and fails
open. Codex project hooks require one-time trust in
its `/hooks` screen, as required by the
[Codex hooks contract](https://learn.chatgpt.com/docs/hooks).

| Mode | Event | Acts on | Effect |
| --- | --- | --- | --- |
| `worktree-guard` | `PreToolUse` | `Edit`, `Write`, `NotebookEdit`, `apply_patch` | Denies the write when it lands in the main checkout while that checkout is on `main`. |
| `pr-gate` | `PreToolUse` | `Bash`, `exec_command` | Denies a non-draft `gh pr create`, `gh pr ready` and `gh pr merge` until a current `code-review-ok` matches the exact change; draft creation is ungated, except on an `implement` branch. Ready and merge also name the PR number and want full CI at the exact head. Alongside the gate, and never as part of it, it prints the read-cost advisory described below. |
| `commit-reminder` | `PostToolUse` | `Bash` | Cannot block (the commit already landed). After a `git commit` on a branch ahead of `origin/main`, says the gate is coming: a draft opens freely, and leaving draft wants `code-review-ok` (an `implement` branch owes it before any PR). |
| `guard-watch` | `PostToolUse` | `Edit`, `Write`, `apply_patch` | Cannot block, and is not meant to. Runs the already-built `quantick-guards` binary over each file just written and reports what the repository guards found. Silent when nothing was found, when the binary has not been built, or when the file is outside a repository. |
| `review-verdict` | `PostToolUse`, `SubagentStop` | `SubagentHandback` | Cannot block. Records `code-review-ok` from a review subagent's `REVIEW-VERDICT` line; see the `implement` tier. Claude Code only. |
| `machine-check` | `SessionStart` | the machine's cargo config | Cannot block. When cargo has no `build.jobs` cap, tells the session to bring [the machine setup](../../docs/dev-machine.md) to the user and run it only with their consent; silent once a cap exists. Fires on `startup` only. |

## Non-main bases: `mission-base`

A task that targets a `feat/*` or `feature/*` branch records
`<branch> origin/<target> <parent issue|none> <grant|none>` in its git dir's
`mission-base` (the name predates the retired `mission` skill), read by
`mission_base.sh`. A `/feature` child names its parent issue and merge grant;
its key binds the target ref and tip as well as the diff. Invalid records fail
closed; ready verifies the PR base/head, and merge additionally requires the
persisted grant, current base, passing CI and the explicit head-pinned
command. Auto-merge and queue shortcuts into these bases stay the user's;
main takes the auto-merge in *Where the gate sits*. `mission_base_test.sh`
exercises these boundaries with real git fixtures and fake GitHub responses
through both client payloads; the main guardrail suite invokes it in CI. GitHub branch protections are the security boundary.

## Why `guard-watch` never blocks and never builds

The other three modes are gates. This one is a courier.

The repository guards — the size, context and cycle ratchets, the language scan, the encoding
check — are the cheapest checks in the codebase and used to be the slowest to
consult, because they lived under `crates/app/tests/` and cargo built the
largest crate in the repo before it could answer. Four minutes of link for
five seconds of work, on a warm `target/`. So a crossed ceiling surfaced at
the end of a full suite run, long after the edit that caused it, and the
author paid another full run to confirm the fix. Moving the guards into
`crates/guards`, which depends on nothing, is what made the answer cheap; this
mode is what makes it arrive on time.

Three properties keep it off the critical path, and all three are load-bearing:

- **It never denies.** `PostToolUse` cannot — the edit has already landed —
  and that is the right shape. `cargo test --workspace` is still the gate.
  Moving the *news* earlier is the whole intent; moving the *gate* earlier
  would make an advisory check into a thing that stops work over its own bugs.
- **It never invokes cargo.** It runs `target/debug/quantick-guards` directly.
  Going through `cargo run` would contend for the build lock with a build the
  agent is already running, and could trigger a compile of its own behind an
  edit. No binary means no output — the guards still run in the suite, so
  nothing is lost, only delayed to where it was before.
- **It reads one file.** `--file` checks that path against the baseline
  instead of walking the repo: about 40ms, against the few seconds a full scan
  costs. That is the difference between a hook you leave on and one you
  disable.

The relative path handed to the binary comes from `git rev-parse
--show-prefix`, not from subtracting the toplevel out of the absolute path.
Under Git Bash the payload spells a path the way the host writes it and
`--show-toplevel` answers the way git does, so `/tmp/x/src/a.rs` and
`C:/Users/.../Temp/x` describe the same tree and share no prefix. The
subtraction produced no match, which reads exactly like a clean file — the
failure mode this repo's guards exist to prevent, reproduced in the hook that
reports them.

## Where the gate sits

A draft PR ships nothing - it cannot be merged - so it opens with no marker.
Leaving draft is where work leaves the branch: a non-draft `gh pr create`,
`gh pr ready` and `gh pr merge` each want a current `code-review-ok`, the
exact-diff key recorded from the code-review skill's verdict (see the
`implement` tier for how it is written). Ready and merge must name the PR
number - full CI and the integration checks are read for one PR, never a
guessed one - and want full CI green at the exact HEAD (see *Full CI at the
exact head*). No agent merges to `main` by hand: after handoff it may run
`gh pr merge <n> --auto --merge|--squash --match-head-commit <reviewed HEAD>`,
alone or behind one `cd <worktree> &&`, on its own open non-draft PR into
`main` (`mission_base.sh check-pr ... auto-merge`), and GitHub merges once
the PR's protections pass. Any other merge form into `main` (immediate,
unpinned, `--admin`, `--rebase`, another repository, compound) is refused, as
are `gh api` merges; force-push and direct pushes are GitHub's to refuse. A
`/feature` base keeps its identity, grant and CI check. No other review gates a
PR: the `mission`, `ship`, `arch-review` and `delivery-review` skills, and
the completion command that read their reports, are retired.

### The one prefix the pinned forms allow

An integration merge, its `gh pr ready` and the `main` auto-merge are pinned by
string equality — the explicit PR number, `--auto` into `main` only, `--merge`
or `--squash`, `--match-head-commit` with the reviewed HEAD, and nothing else —
so that no second statement can ride on the
first's authorization. That pin wanted the command bare, and the agent shell
cannot send it bare.

Claude Code's `Bash` tool resets its working directory between calls. Every
command therefore reaches its task worktree through a leading `cd <dir> &&`,
which is why `effective_dir` reads the directory from exactly there. Both
spellings were denied, and the gate was unsatisfiable in both directions: on
2026-09-11, integrating PR #382, `cd <wt> && gh pr merge 382 --merge
--match-head-commit 01a001c7…` was denied as a compound command, while the bare
form would have been judged against the main checkout and denied as a merge to
main.

So `bare_statement` strips **one** leading `cd <dir> &&` before the comparison,
reading the directory with the pattern `effective_dir` already uses — the
directory the gate judges and the directory it strips can never disagree. Only
the prefix is forgiven. A second `cd`, a `;`, a `||`, a trailing `&& echo x`,
`--auto` outside `main`, `--admin` and `--repo` all survive the strip and fail
the same equality check. A
directory containing a space is outside that pattern in both functions, so the
honest form would be denied there — the worktrees this workflow creates under
`../quantick-worktrees/` never carry one, and widening the pattern is a change
with its own review.

**A gate you cannot satisfy is a gate with a hole behind it**, and that is the
whole reason this is worth a change rather than a workaround. The `Bash`
matcher does not cover Claude Code's PowerShell tool, so an agent that finds
the honest command denied is one keystroke from a spelling nothing inspects.
Running `gh pr merge` or `gh pr ready` through that tool is prohibited: a
denial is reported to the coordinator, never routed around.

## Full CI at the exact head

One full CI run is eight jobs in `.github/workflows/ci.yml`: `gate`, `ci`,
`linux-tests` and `harness` on Linux, `windows`, `windows-tests`, `windows-heavy-tests` and
`windows-app-tests` on Windows, all in parallel once the ~20 s `classify` job
has decided the head's mode. An agent
iterating on a draft still needs a signal sooner than the full verdict, and
readiness needs the full verdict anyway, so the two are separated rather than
one being traded for the other.

`gate` is the fast part of every run: fmt, the guard tests with the aggregate
ratchets, the generated-file drift tests of the control schemas and the UI
behaviour matrix, this hook suite, the workflow policy and every cargo-free
Python suite. It builds nothing but the guards and two small owner crates, so a
broken rule is red in minutes. It runs beside the Rust jobs rather than in
front of them: in front, its ~2.3 minutes sat on every run's critical path. A
red `gate` still blocks readiness, since `FULL_CI_CHECKS` requires it.
`classify`, a checkout and no cargo, decides the head's mode, which every Rust
job reads through `needs: classify`:

- `build`, the default, and always on a push to `main`;
- `prose`, when `tools/ci/prose_only.py` finds only Markdown or `docs/` paths
  that no crate names: the same path search the draft `fast` job uses to pick
  crates, so a doc a test opens builds;
- `reused`, on the flip to ready of a draft labelled `full-ci`, when every job
  in `FULL_CI_CHECKS` already finished green at this exact head in real runs.

The prose search covers the crates of both the PR head and the merge revision,
since a test newer on the base reads its doc once merged. Only a PR into the
default branch can be `prose`: GitHub retargets a stacked PR by itself when its
base merges and fires no event, and a diff that was prose against a feature
branch can hold code against `main`. An unrelated label skips `gate` and
`classify` and therefore everything, so no newer `gate` verdict lands over the
real one.
`edited` is not a trigger: every title or body edit would post skipped checks.

Anything but `build` skips every Rust job and runs `rust-skip`, whose log says
which. `tools/ci/test_workflow_policy.py` evaluates the workflow's own `if:` and
`concurrency:` expressions against event fixtures, so the table below is
tested, not only written.

It was two serial jobs, 43 minutes on Linux and 15 on Windows, and the time sat
in work nothing could overlap inside one runner. Eighteen Linux minutes were a
single Python step that scanned the debug binary once per registry name; it
reads the binary once now (`tools/ci/binary_hook_scan.py`). Fifteen more were
the app's harness feature builds — every feature set relinks `quantick-app`,
and eleven of them end to end is eleven relinks — now three jobs beside `ci`.
On Windows, `cargo test --workspace` was 8m 53s of 15m 08s, and one crate owns
most of it, so it became complementary selectors.

That left a 10m 39s critical path, and its cost was debug info rather than
optimisation: cargo's default emits a full PDB or full DWARF for every unit,
and a runner needs one thing out of it, the file and line in a failing test's
backtrace. `CARGO_PROFILE_DEV_DEBUG: line-tables-only` in the workflow's `env`
emits exactly that and took the longest job to 6m 08s. It is set there rather
than in `Cargo.toml` so the profile the chart runs under is untouched.

What remained was one shape: a job is as long as the longest single `cargo`
run inside it. So `ci` handed `cargo test --workspace` to `linux-tests`, the
non-app Windows run was dealt across `windows-tests` and
`windows-heavy-tests`. The harness feature sets went the other way: every set
lists the same tests, so `harness` runs them once under `--features harness`
and only compiles the other sets with `cargo check --all-targets`.

The split that
could rot silently is the Windows one — `cargo test --workspace` found new
crates by itself, and three selectors do not — so
`tools/ci/windows_test_coverage.py` reads the selectors back out of `ci.yml`,
takes the member list from `cargo metadata`, and fails on a crate no share
tests and on a crate two shares both test. A share is a step named `Test`, so
the named Windows diagnostic that runs one crate again under `--nocapture`
counts as coverage without counting as a share. It runs in `ci`.

| Event | Runs |
| --- | --- |
| Push to a draft PR | `gate`, then `fast` |
| Push to a draft labelled `full-ci`, or adding that label | `gate`, then `fast` (push only) plus the nine full jobs |
| Draft flipped to ready | `gate`, then the nine full jobs, unless `gate` finds them already green at this head |
| Push to a ready PR, push to `main` | `gate`, then the nine full jobs |
| Any of these on a prose-only pull request | `gate`, then `rust-skip` |
| An unrelated label | `read-cost`; every other job posts skipped |

`fast` runs `cargo clippy --all-targets` and `cargo test` over the crates `tools/ci/affected_crates.py` selects: the
crates owning a changed file or naming it by path, every crate depending on
those through normal, dev or build edges, and always `quantick-guards`. The
graph is read from `cargo metadata`, never a hand list; a workspace-wide cargo
input (root `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `.cargo/`)
selects everything. The script's log line for each crate says why it ran. Its
tests compare the closure for every crate with `cargo tree --invert`, and run
in the `ci` job. The hook suite and the cargo-free Python tools run in `gate`
before `fast` starts; no Windows build runs on a draft without the label.

The flip does not re-run full CI when the labelled draft already finished it
green at that head. Skipping it silently was tried once: the flip's run posted
skipped `ci` and `windows`, and GitHub's check list showed only those, hiding
the green run from whoever merges. So the skip is never silent: the flip's run
still runs `gate`, and `rust-skip` posts a green check saying the full run at
this head was reused. `gate` asks with `QUANTICK_FULL_CI_FOR_REUSE=1`, so
its own run's pending jobs read as missing rather than as the latest and no
`rust-skip` excuse counts; a run still going, red or cancelled is not reused,
a prose head reports `prose`, and the flip builds.

**The verdict.** `full_ci.sh verify <worktree> [<sha>]` is the one definition.
It reads the check runs GitHub Actions posted for the exact commit, drops
skipped ones, and requires the newest run of every job in `FULL_CI_CHECKS` to
have concluded `success`. The list names each job rather than summarising them,
so splitting the work across runners cannot quietly drop a check: a job
nothing requires is a job that can disappear without anyone noticing, and
`guardrails_test.sh` fails when a name in that list has no job in `ci.yml`.
Skipped is no verdict: a head with nothing but skipped full jobs has no full
CI, with one exception the gate owns. A green `rust-skip` from the same run as
the latest `gate` lets a job after `gate` have no verdict, or a `cancelled` one
left by an older run that a newer one superseded at the head (the prose run's
own jobs are skipped, so nothing else would replace it). It excuses no red or
running job, no job cancelled in the gate's own run, never a missing `gate`,
and never a newer run whose `gate` built Rust. It reads per commit, not through `gh pr checks`,
because a later skipped run for the same head (adding an unrelated label
posts one) must not hide the green one. Exit 2 means GitHub could not answer, and the
gate turns that into `ask`, never a pass. A commit GitHub has never seen was
never pushed, which is a known answer: not green.

`pr-gate` calls it for `gh pr ready` and `gh pr merge`, after the code-review
marker, against the reviewed local HEAD. The denial names the way
through: `gh pr edit <pr> --add-label full-ci`, wait for the full jobs, retry.
The integration merge check accepts `skipping` as well as `pass`: the
draft-only `fast` job is skipped on every ready head, and without the named
`FULL_CI_CHECKS` requirement beside it that tolerance would be a hole.

Nothing in GitHub's ruleset requires a status check today, so this gate is
where full CI is enforced for agents, and a human merge still sees the checks
on the PR.

## The review marker

The `code-review-ok` marker lives in the worktree's own git dir, so it is
per-branch and never committed. Storing a hash of the change rather than a
timestamp is what makes the gate honest: edit a tracked file after a review and
that hash no longer matches, so the gate denies and names both values. A marker
that only said "a review happened" would pass while the newest work went
unreviewed.

**Why the change and not the commit.** Keying on `rev-parse HEAD` meant a
rebase, an amend or a reword stale a review that was still perfectly valid, and
the cost of that is real: the branch that introduced this paid for five review
rounds, several of which re-graded a diff nothing had touched. Keying on the
diff is also *stricter* in the one case the sha form missed — a rebase that
lands the branch on top of upstream edits to the very files it changes now
stales the marker, which is exactly the case most deserving of a second look.
`origin/main` advancing on its own does not stale anything, because the merge
base does not move when `HEAD` does not.

When the change cannot be identified at all — no `origin/main`, unrelated
histories — the gate falls back to the commit sha, which is what it keyed on
before. That is stricter than failing open, and such a checkout is outside this
workflow anyway: every review in it measures against that same ref.

The gate proves a review was *recorded*, not that it was *good*. Nothing can
prove the latter from outside the review. What it does remove is the failure
this repo actually hits: forgetting entirely, or reviewing and then pushing
three more commits.

### The gate runs from the session checkout

Both host configurations resolve `guardrails.sh` from the git root where the
session started, not from a worktree named inside a later command. A branch
editing the script therefore tests it directly with `guardrails_test.sh`; the
hook behavior changes for sessions started from that branch or after it merges.

## Why the filtering lives in the script

Hook config supports an `if` field with permission-rule syntax to narrow a
matcher (`"if": "Bash(gh pr create:*)"`). These hooks do not use it. A matcher
that silently fails to match leaves a gate that looks armed and is not, which
is worse than no gate, and the exact syntax was not verifiable from the docs.
Each mode inspects the tool payload itself and exits immediately when the
command is not its business, so the cost on unrelated calls is one `sed` and
the behaviour is covered by tests.

### What `pr-gate` can and cannot see

`shell_statements` decodes the payload's JSON escapes and splits the command
into the statements the shell would run, outside quotes, on `&&`, `||`, `;`,
`|`, `&`, `(`, `)`, a backtick and a line break (never inside quotes,
`$'…'`, `((…))` or a redirect such as `>|`, `>&`, `&>`). From each it strips
control-flow keywords (`if`, `then`, `else`, `elif`, `do`, `while`, `until`),
`{`, `!`, `function NAME`, `coproc`, leading redirects, the wrappers `time`,
`nohup`, `winpty`, `exec`, `command`, `builtin`, `sudo`, `env`, `timeout`,
`nice`, `stdbuf` and `xargs` with their short and long options, option
arguments and duration, and `VAR=value` words. It joins line continuations,
inside quotes too, reduces a command word spelled with quotes, `$'…'`, a path
or `.exe` to its lower-case name, moves `gh`'s flags (before `pr` or between
`pr` and `merge`) behind its subcommand, reads `gh pr new` as
`gh pr create`, marks a `gh` run by `xargs` as unknown (its subcommand may
come from stdin), and unwraps
`bash -c` / `sh -lc` (any shell, any option cluster holding `c`, `--` and
option arguments allowed), `env -S`, `cmd /c`, `pwsh -c` and `eval`,
splitting their script the same way. `runs_command` and `gh_statement` match
the gated command at the start of one of those statements, so a pipe, a
newline, a wrapper, a loop or a nested shell reaches the gate, and a quoted
commit message naming `gh pr merge` does not.

A heredoc body is data and is dropped, inside `"$(cat <<'EOF' …)"` too
(`git commit -F - <<'EOF'` may name any command, and an apostrophe or quote in
it no longer unbalances anything), unless a shell or `source` named unquoted
on the same line could read it as a script.

An agent's write of `code-review-ok` is denied: a redirect of any descriptor
to it, an assignment naming it, or any program naming it that is not a known
reader (`cat`, `head`, `tail`, `less`, `more`, `ls`, `stat`, `wc`, `grep`,
`rg`, `test`, `[`, `file`, the `*sum` tools, `rm`, `diff`, `cmp`, `echo`,
`printf`; `sed` is not one, since `w` writes). `git` and `gh pr|issue|release|gist` carry
messages, so for them an option naming it counts, attached or as the next
word, unless the option carries message text (`-m`, `-b`, `-t`, `-n`, or a
prefix of `--message`, `--body`, `--title`, `--notes`); git accepts
`--out=` for `--output=`. The name is compared unquoted, without braces and case-insensitively
(NTFS ignores case), and a glob on the `code-review` stem counts.

`gh api` reaches the same endpoints with none of the flags the gate reads, so
it is denied outright for a PUT to `pulls/<n>/merge`, a `draft=` field or a
PATCH with `--input` on `pulls/<n>`, a write to `git/refs`, `merges` or
`contents/`, and a GraphQL call (`graphql`, `/graphql` or a URL) naming the
merge, auto-merge, enqueue, ready-for-review, `mergeBranch`, `updateRef(s)`,
`deleteRef` or `createCommitOnBranch` mutations, quotes removed, or taking its query
from `--input`, `query=@file` or an expansion. Reads stay ungated. A `gh`
group gh does not ship is an alias or an extension, and `gh alias` /
`gh extension` define them; either may run `pr merge`, so it is unknown and
the gate asks.

Recognition is not proof, so the parser does not get the last word. The text
it did not read as a gated statement, flattened (quotes, escapes, `$`,
backticks, braces and commas removed, lower-cased), is scanned again for
`gh pr merge|ready|create|new`, a `gh api` merge, GraphQL or draft call, and a
marker write. A hit with no gated statement asks the user; beside one it is
denied, since the two cannot share one check. Statements already judged, the heredocs `gh pr|issue|release|gist` read as text, and
`git` statements with their heredocs, are not rescanned: their text is a
commit message. This is what turns a spelling the splitter misreads into a
question rather than a pass.

A merge under an `agent-merge-grant` must be the head-pinned form, run alone,
on this branch's own PR into the granted target (`mission_base.sh check-pr`).

Still not detected, by design: a program read from a file, a command word or
marker name built by expansion at run time (`G=gh; $G pr merge`,
`$'\x67h'`), aliases and functions defined earlier in the session, a misread
inside a `git` statement's own text, and anything run through the PowerShell
tool, which pr-gate does not match (see the PowerShell note in
`guardrails_test.sh`). Text piped into a shell or another interpreter
(`echo … | sh`, `python -c`) is caught only by the flattened scan. The markers are workflow
evidence, not a security boundary; GitHub's protections own enforcement.

A merge whose branch targets `main` in any form but the pinned auto-merge is
refused before any marker read or network call: the hook runs under a 10 s
timeout, and a hook that times out lets the command through.

### What worktree-guard does not see

It guards Claude file tools and Codex `apply_patch`; for the latter it reads
every Add, Update, Delete, or Move destination header from
`tool_input.command`. A write driven from a shell — `Set-Content`, `sed -i`, a
script, or a redirect — remains unguarded because reliably deriving its targets
requires parsing the shell.

## The read-cost advisory

`pr-gate` carries one thing that is not a gate. Before it decides anything —
including on a draft, where it decides nothing at all — it asks
`tools/read_cost/report.py` how many production lines this branch asks a
reader to hold: the files it changed, plus the files those directly
reference. If the branch is a `feat/` or `fix/` branch and the number is over
the ceiling recorded in `docs/quality/read-cost/ledger.md`, the hook prints
that number and the largest files the branch pulls in *by reference alone* —
the ones it never edits and a reader still has to open, which is the only part
of the number detaching something would lower.

The advice is printed as `systemMessage` and `additionalContext`, never as a
permission decision. A draft `gh pr create` is included while detaching a
reference is cheap. When the gate denies, the denial is what the caller sees;
the advice returns on the attempt that passes.

Silence covers everything it cannot determine — no `python3` or `python` that
runs, no calculator in the worktree, no recorded ceiling, a measurement that
fails or outlives its 10-second budget, a review base it cannot resolve, or a
branch whose prefix the ceiling was never about. The budget matters: the
calculator takes a third of a second on an ordinary branch and 24 seconds on
the largest branch in the ledger, and a stall in front of `gh pr create` costs
more than the line it would have printed, which the pull request comment
prints anyway. It is the whole advisory's budget, not one per interpreter, and
nothing is measured in front of a denial: the advice rides the pass. The ceiling is the median of the feature rows in the ledger,
and a warning on a `docs/` branch would cite a number that came from somewhere
else. On Windows the interpreter matters: `python3` is on PATH as the
Microsoft Store alias, which resolves, prints "Python was not found" and exits
49, so the hook takes the first name that actually runs rather than the first
it finds.

CI posts the measurement as one sticky PR comment. After main pushes, the
existing `read-cost-ledger` job generates rows from main history and uploads
the ledger as an artifact for a separate maintenance PR. Feature PRs never
owe a ledger row. The ceiling moves only in its own deliberate change;
`python tools/read_cost/ledger.py median` prints what the rows suggest.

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

- `pr-gate` has **no override**, and that is a real cost rather than a design
  boast. `runs_command` matches the gated command at the start of *any*
  statement, so a command that writes the workflow out unquoted is denied
  too: an `echo … && gh pr create …` line, or a heredoc body that a shell on
  the same line may read. A quoted `git commit -m` message, or a heredoc fed
  to `git commit -F -`, gets through.

  The workaround is to keep the phrase out of the *command*: `git commit -F
  <file>` with the message in a file, or write prose through the file tools
  rather than a shell redirect. Several commits on the branch that added this
  paragraph had to be made exactly that way, including the one adding it.

  A skip file was tried and reverted. It worked, but the denial that printed
  its creation command was the same denial an agent sees when it simply has
  not run the reviews — which hands the kill switch to precisely the caller
  with a motive to use it, permanently and for the whole branch. An override
  scoped to the command that tripped it, rather than to the branch, is the
  shape worth building. It is not built here.

## Declaring a tier

`implement` declares its tier for a branch by writing **the branch's own name
and `implement`** into `mission-tier` (the name predates the retired `mission`
skill and its `small`..`max` tiers), beside the marker in the worktree's git
dir - so it is per-branch, never committed, and discovered exactly the way the
marker is:

```sh
cd "$WT" && echo "$(git branch --show-current) implement" > "$(git rev-parse --absolute-git-dir)/mission-tier"
```

The file holds **`<branch> <tier>`**, and the branch half is load-bearing: a
bare tier word would outlive its goal, and a worktree reused for a second branch
would inherit a tier it never declared - measured on the first version of this
file. A declaration naming another branch, a detached head, a one-field file and
any word but `implement` all declare nothing.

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
owes it like every merge. The trade is deliberate: the tier exists to make a goal
cheap in tokens, and what protects `main` past the review is CI on the PR and
its protections. Into a `feature/*` base with a parent issue (a `/feature` child), the general gate applies:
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

Builds throwaway git repos under a temp dir, exercises all four modes
including the fail-open paths, and cleans up after itself. CI runs it as its
own step. Intact, it reports zero failures.

The check that the cases test the behaviour and not the harness: replace
`guardrails.sh` with `exit 0` and roughly half the cases go red. No exact
total is written down here on purpose — it moves with every case added, CI
compares it against nothing, and a number nobody verifies is a line that
quietly becomes false. The neutered run's total differs from the intact one
besides, which is worth knowing before it sends someone bug-hunting: a
neutered script defines no `*MARKER*` constant, so the loops that iterate it
have nothing to iterate and their cases vanish, while the "no `MARKER`
constants found" case appears in their place. Count failures, not the
denominator.

The `pr-gate` cases assert the text of the denial, not only that it denied:
missing, stale, corrupt and borrowed markers each name what is wrong.

Each separator, keyword, wrapper, unwrapping, `gh api` form, marker-write
tool and read listed above has its own case, as do the commit messages that
must pass and a hand merge to `main` refused while a `gh` on `PATH` would hang
(the case also proves it never ran). A spelling listed as not detected has no
case, because a documented coverage claim is read as coverage.

### What the last block actually proves

It leaves the fixture repos alone and reads this repository, which is the one
place the suite is not hermetic — see the note in its header and in `ci.yml`.
Three properties, and it is worth being exact about them because an
overstatement here is a false sense of cover:

- Every marker `guardrails.sh` defines is named by this file.
- `implement`'s rules and this file name the tier file the gate reads.
- Every marker name the prose tells an agent to **write** is one the script
  reads. This is anchored on the recording command's shape rather than on the
  marker names, because the first version grepped for the current names to
  decide which files to inspect — so a file that renamed its marker dropped
  out of the set, and the one-sided rename it exists to catch went green.

## If a hook does not fire

The command hooks need `sh` on `PATH`; on Windows that comes with Git. Check
with `sh --version`. Hook configuration is read at session start, so an edit
to `settings.json` needs a new session before it takes effect.
