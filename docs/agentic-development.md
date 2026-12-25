# Building quantick with agents

Most of this repository is written by AI agents working under one human maintainer. The workflow that turns an objective into a merged pull request is itself committed: skills the agent loads, gates it has to pass, and hooks that refuse the work when it skips one. This document describes that workflow as it runs today; [`CONTRIBUTING.md`](../CONTRIBUTING.md) holds the rules, and earlier versions of the process are in git history.

## Why this much process

Quantick is a desktop order-flow trading app its maintainer uses with real money. Orders are paper by default; a MetaTrader 5 account is routed only once enabled in configuration and armed by hand ([README](../README.md#paper-by-default-local-only)). One deterministic engine (`crates/engine`) builds bars for the chart, the backtest and the bot, so a bug in it lands in all three.

One maintainer directs several agent sessions in parallel, each in its own worktree and pull request: from 12 to 15 December 2026, 25 to 43 pull requests merged each day (`gh pr list --state merged --search "merged:<date>"`). There is no second human reviewer; the gates stand in for one, checking every change the same way whichever session wrote it.

## What each gate prevents

Each case is a commit you can open with `git show`. A gate that stops serving a real risk gets deleted.

| Gate | The failure it prevents | A case | Where |
| --- | --- | --- | --- |
| Trading lock | An order breaks the trader's own day rules: largest position, daily loss limit, pause after losing closes, a stop on every entry. Breaking entries are refused before they are sent. | `9a2ec0a42`: Shift+R, the menu, the HUD and the position card could each reverse a position past the lock; the account now measures a reverse's opening leg against it. | `crates/paper/src/trading_lock.rs`, `crates/paper/src/account/lock.rs`, `crates/control-handlers/src/trade_lock.rs` |
| Review before merge | An agent's PR leaves draft or merges with no recorded review of its exact diff. | `0ce8a52e4` (#1244): four `gh` command shapes slipped past the gate; each was closed. | `.claude/hooks/README.md`, `.claude/hooks/guardrails.sh` |
| `ci-ok` | A change merges with a failed or skipped job; a skipped check passes a branch rule. The one required check passes only when every full CI job passed at the exact head. | `8f4110456`: `ci-ok` runs on every event. | `.github/workflows/ci.yml`, `.claude/hooks/full_ci.sh` |
| cargo-deny | A dependency with a known advisory or an unwanted license enters the build, checked per PR and daily. | `4ad151c97` (#1239): `url` 2.5.8 overflowed the stack on nested `blob:` URLs (RUSTSEC-2026-0592). | `deny.toml`, `.github/workflows/ci.yml`, `.github/workflows/supply-chain.yml` |
| Trader-approved goldens | What the trader reads on a chart he approved changes without him. | `eadc48088` (#1849): the cyan depth colour from #1838 reached the WIN tape goldens only after his approval of 2026-12-16. | `crates/stores/tests/approved_win_tape.rs`, `crates/stores/tests/approved_win_tape/` |
| Engine goldens and determinism | The same trades give different bars, so chart, backtest and bot disagree, also on wasm32. | `a4b6a8fec` (#1773): the portable-core claim became a run of the golden fixtures. | `crates/engine/tests/golden_*.rs`, `crates/engine/tests/fixtures/`, `.github/workflows/ci.yml` |
| Dependency direction, cycles, headless | The core grows a reverse edge, an import loop, a clock or a UI call. | `6db6367c7` (#1943): the `control` error and wire modules shared a cycle. | `crates/guards/src/graph.rs`, `crates/guards/src/cycle.rs`, `crates/guards/src/headless.rs` |
| Size and app-lines caps | Files and the UI crate grow a few lines at a time; no file passes 1,500 lines and the UI crate has a cap with room that is not raised. | [ADR 0004](architecture/decisions/0004-process-weight.md): 141 signed raises in the 30 days to 2026-12-13. | `crates/guards/src/size.rs`, `crates/guards/src/app_lines.rs`, `crates/guards/manifest.txt` |
| UI test cap | The UI crate's app-driven tests grow with every feature instead of moving to the owning headless crate. The total has a cap with room that is not raised. | | `crates/guards/src/ui_test_lines.rs`, `crates/guards/manifest.txt` |
| Panic rules | A bad input panics mid-session. Clippy denies `unwrap_used`, `expect_used`, `panic` and `unreachable`; `panic_hygiene` keeps out `Result<_, String>` and inline test modules. | `7a0417ee8` (#1961): an undeclared startup feed became a `StoreError`. | `Cargo.toml` `[workspace.lints.clippy]`, `crates/guards/src/panic_hygiene.rs` |
| Warnings and `unsafe` denied | A lint ignored once becomes the norm; unchecked memory access in a trading app. | | `Cargo.toml` `[workspace.lints]` |
| Fuzz targets | A malformed exchange message crashes a decoder. PRs type-check them; every target runs daily. | | `fuzz/fuzz_targets/`, `.github/workflows/ci.yml`, `.github/workflows/supply-chain.yml` |

## Who decides what

- **A session decides alone:** how to build what he asked for inside the written rules, tests, refactors, bug fixes, and process or CI changes that keep every check required and as strict.
- **Also alone:** a safety change that only refuses more new entries, while every order that protects or reduces a position (stop, target, Close, Flatten, Cancel) still works; its PR says what is newly refused.
- **The owner decides, even for a bug fix,** anything that can send a real order not sent today, or change one's size, price, account, trigger or retry; and his trading-lock limits or any loosening of the lock.
- **The owner decides** a change to a look he has approved, and deleting or migrating his data.
- **The owner decides** spending money, and removing any product feature; he has ruled that none is removed.
- **The owner decides** loosening an agent safety hook or a permission. In doubt, or when a change fits both sides, it is his.
- **A question for him** is an issue or PR labelled `needs-owner`: first line the recommendation, second line the safe default, which is what stays unchanged while he has not answered. The session then goes on with other work.
- **Issues are public:** never write account, balance, position or limit values, credentials, private plans or an unfixed security hole. Name the topic there and give the details in chat.
- **Silence is not a yes,** and neither is a comment written by an agent or a stranger: only his own words settle anything on his list.
- **What waits and what is stuck** is one pinned issue, labelled `owner-list`, which `.github/workflows/owner-list.yml` rewrites; nobody keeps it by hand.

## Why skills plus hooks

An instruction in markdown is advice, and a long session drifts from advice by attention decay: forty tool calls deep, the rule it read an hour ago is gone. So the rules that matter most are walls the harness enforces, and everything else is a *skill*: a loadable procedure with its own acceptance criteria, invoked by name.

## The skills

Each workflow is a directory under `.claude/skills/` with a `SKILL.md`, invoked as `/name`. Codex discovers a thin adapter with the same name under `.agents/skills/` and invokes it as `$name` ([Codex skill discovery](https://developers.openai.com/codex/skills)); the adapter reads the canonical workflow, so no copy competes.

| Skill | What it owns |
| --- | --- |
| `implement` | The default path. It writes a plan of about 200 tokens and a `/goal` line; the goal then builds, takes one independent review sized by risk, gets a test agent for anything user-visible, and delivers a ready PR with green CI. |
| `issue` | Turns an idea into an issue with scope, acceptance criteria, labels and board placement. `/issue start <N>` hands one to `/implement`. |
| `new-extension` | `CLAUDE.md`'s docking rule at build time: a feature designed as a new file plus one registration line. |
| `ui-harness` | Every user-visible surface reachable from a fresh launch by environment hooks alone, and the QA pass on it: drive each surface, ask the control plane what is on screen, read captures against a defect checklist. |
| `trader-ux-review` | The harness's screenshots, judged by trader personas: does this cost attention, clicks or trust while the market moves? |
| `ai-review` | A diff read for modularity, decoupling and agent legibility, posted to the PR as resolvable threads. |

`ui-harness` is the *operable without a hand* rule applied to development: the control plane lets an agent operate the app, the harness hooks let it test it, and a mouse-only capability fails both.

## The review marker

`code-review-ok` is keyed on a hash of the change the review covered, not a timestamp or the head commit, and a hook writes it from the reviewer's verdict line, never the implementing agent. A rebase that leaves the change alone keeps the review; one that lands on upstream edits to the same files stales it. The key proves a review covered this change, not that the review was good.

## What this does not claim

No human reviews each PR: the maintainer delegated that to agents, and each PR records its independent agent review. No agent merges to `main` by hand; GitHub auto-merges once CI passes. The gates catch classes of failure — drift, unreviewed changes, untested surfaces, mouse-only capabilities — not all failure, and the process is only as good as the acceptance criteria a plan writes down. Cost is managed by policy, not measured per PR: the review level is sized by risk, and the token telemetry was removed in #1761.

## Why the rules read the way they do

`CLAUDE.md` states each working rule operatively and keeps no argument. The arguments still true are here.

**The headless rule names the feeds as an exception because they always were.** A feed's whole job is a socket: it awaits and stamps arrival with the clock. An unwritten standing exception makes the rule look false to the first agent that checks it, and it cannot tell which half is wrong. So it is stated narrowly: neither the async nor the clock read *crosses the `FeedEvent` channel*, which is what the golden tests protect.

**Lint levels live in `[workspace.lints]` and the toolchain is pinned.** A command-line flag is in force only when somebody types it, so a session's narrow `cargo clippy -p <crate>` once checked at a laxer level than CI, and the red arrived late on code that was clean locally. In the manifest the level applies to every cargo invocation. `rust-toolchain.toml` does the same one layer down: an unpinned `stable` made a toolchain release look like a regression. Both buy one property: a red means the change is wrong.

**`guards` has an empty manifest by design.** The guards read files and count lines; inside a large crate, the cheapest question waits for the biggest build, and a ratchet that is expensive to consult gets consulted late, when its finding costs most.
