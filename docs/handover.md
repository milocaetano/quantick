# Maintainer handover

For someone taking over the repository. It links the owners of each topic and
does not repeat them. Commands run from the repository root on a clean
checkout, unless marked **Windows**, **MT5** or **Linux/macOS**.

## Build, test, release

| Task | Command |
| --- | --- |
| Install the compiler | [rustup](https://rustup.rs/); `rust-toolchain.toml` pins 1.98.0 with `clippy` and `rustfmt` |
| Build the app | `cargo build --release -p quantick-ui-egui` (needs a graphical display to run) |
| Run it | `cargo run --release -p quantick-ui-egui` |
| Build the MCP server | `cargo build --release -p quantick-mcp` |
| Test one crate | `cargo test -p quantick-engine` |
| Pre-commit loop | the five commands in [CONTRIBUTING.md](../CONTRIBUTING.md#checks) |
| Repository rules | `cargo run -q -p quantick-guards` |
| Guards' own tests | `cargo test -p quantick-guards` |
| Hook suite | `sh .claude/hooks/guardrails_test.sh` |
| Python suites | `python3 tools/ci/test_ratchet_delta.py`, `python3 tools/ci/test_workflow_policy.py`, `python3 tools/mt5/test_export_session.py` |
| Supply chain | `cargo deny check bans licenses advisories` (needs `cargo install cargo-deny`) |
| Fuzz one target | `cargo install cargo-fuzz`, then `cargo +nightly fuzz run pine_parse` (**Linux/macOS**; targets in [fuzz/README.md](../fuzz/README.md)) |
| Set up a parallel-build machine | **Windows**: `powershell -NoProfile -ExecutionPolicy Bypass -File tools/dev_machine/setup.ps1 -Check` ([dev-machine.md](dev-machine.md)) |

The MT5 bridge (`bridge/mt5`, `plugins/metatrader`) needs a MetaTrader 5
terminal on **Windows**, and is the one part CI cannot exercise end to end.

## Releasing

[release.yml](../.github/workflows/release.yml) runs only when a tag `v*` is
pushed, never on a PR or on `main`. It builds `quantick-app.exe` with the pinned
toolchain on a Windows runner, zips it with `quantick.example.toml` (the feed catalog; rename it `quantick.toml`
next to the exe to replace the built-in one), `LICENSE` and `README.md`,
writes a SHA-256 file, and uploads both to a **draft** GitHub Release named
after the tag. Nothing is published until a human does it.

1. On an up-to-date `main` whose CI is green; push the tag only after that (the workflow refuses a tag that is
   not on `main` or has no green `ci-ok`): `git tag v0.1.0 origin/main`, then
   `git push origin v0.1.0` (pick the next version).
2. Wait for the "Release" run to finish: `gh run list --workflow release.yml`.
3. Review the draft under the repository's Releases page (`gh release view v0.1.0`):
   the zip, the `.sha256` (`Get-FileHash <zip> -Algorithm SHA256` must match),
   and the generated notes. Unzip it and start `quantick-app.exe` once.
4. Publish: `gh release edit v0.1.0 --draft=false`. A failed run can be re-run; it finds the draft by tag and uploads over it. To discard: `gh release delete v0.1.0`,
   then `git push origin :refs/tags/v0.1.0`.

Windows only; Linux and macOS users build from source. The workflow can only be exercised by a real tag push; its first run is the first proof.

## Five ways the build or CI breaks

1. **The toolchain moved or is the wrong one.** `rust-toolchain.toml` outranks
   `rustup default`, so `rustup default nightly` does nothing. Nightly-only
   flags (fuzz, `-Z`) need `cargo +nightly ...`. Raise the pin deliberately:
   change `channel`, run the checks, fix the new lints (the file's own comment
   says how). A new warning is a denied error through `[workspace.lints]` in
   `Cargo.toml`.
2. **A guard fails.** `cargo run -q -p quantick-guards` names the file, the
   rule and the fix. If you made something smaller, run it with `--tighten`
   and commit what it writes. If you must raise a limit, add a fragment in the
   baseline's `.d/` folder; never edit the baseline file
   ([CONTRIBUTING.md](../CONTRIBUTING.md#repository-checks)).
3. **"baseline changed outside a downward fold".** The aggregate ratchet
   (`tools/ci/ratchet_delta.py --base <sha>`, CI step "Aggregate ratchet
   delta") compares the raw bytes of a baseline that has `.d` fragments, so
   even a header-only edit fails. Undo the edit, or fold downward with
   `cargo run -q -p quantick-guards -- --tighten --fold`.
4. **Generated files drift after a merge.** The capability inventory, the
   retry and UI-behaviour matrices, the hook registry and `schemas/control`
   are generated from code; a clean text merge can still leave them stale.
   Never hand-merge them: `sh tools/merge_main.sh` merges `origin/main` and
   regenerates, and `sh tools/merge_main.sh --continue` finishes after you
   resolve the hand-written conflicts. Drift tests: the "Generated-file drift"
   step in [ci.yml](../.github/workflows/ci.yml).
5. **A dependency advisory or duplicate appears.** `cargo deny check bans
   licenses advisories` runs in the `ci` job; the daily `advisories` job in
   [supply-chain.yml](../.github/workflows/supply-chain.yml) catches new
   advisories against unchanged code. Fix by bumping in `Cargo.lock`; an
   `ignore` in [deny.toml](../deny.toml) needs a reason and a tracking issue.
   A merge that adds a dependency a second time shows up as a duplicate key
   in a crate's `Cargo.toml`: delete the extra line.

Two lookalikes that are not breakage. A `ci-ok` failure next to a success on
the same head is the cancelled duplicate of a superseded run: read the newest
run (`gh run list --branch <branch>`). Some UI tests are timing-sensitive
(`every_divider_closes_by_dragging_in_*`, `a_dragged_menu_button_lifts_and_swaps_a_docked_chart`
in `ui-egui`, and `a_reconnect_withdraws_the_last_sessions_settlement` in
`feed`): rerun the failed job once before debugging; a repeat is a real failure.

## Where a change docks

| Change | Start at |
| --- | --- |
| Which crate owns it, one-page map | [architecture.md](architecture.md) |
| Crate ranks and allowed edges | `RANK` in `crates/guards/src/graph.rs` |
| A new feed, bar type, indicator, layer or panel | [new-extension skill](../.claude/skills/new-extension/SKILL.md) |
| A new state change (command) | [CLAUDE.md](../CLAUDE.md#keeping-the-trunk-small) |
| An indicator or Pine feature | [pine-dialect.md](pine-dialect.md), [indicators/](indicators/) |
| An MCP or control-plane call | [control-plane/](control-plane/) |
| A feed or the replay source | [market-replay.md](market-replay.md), `crates/feed*` |
| Chart look and themes | [appearance.md](appearance.md) |
| Crate size limits | [architecture/sizes.md](architecture/sizes.md) |
| A quality budget (latency, session length) | [quality/](quality/) |
| Terms (ratchet, fragment, docking) | [START_HERE.md glossary](START_HERE.md#glossary) |

## Who or what owns each gate

No `CODEOWNERS` file is tracked (`git ls-files | grep -i codeowners` is empty), although
[CLAUDE.md](../CLAUDE.md#workflow) mentions owner-gated paths: check the
repository's GitHub settings for them. The settings that make a
check required (branch protection, required reviews) live in GitHub, not in
files here, so read them in the repository settings; this page cannot prove
them. What the repository itself defines:

| Gate | Owner in the repo | What it decides |
| --- | --- | --- |
| Architecture, size, language, instruction budgets | `crates/guards` (`cargo run -q -p quantick-guards`) | dependency direction, file caps, ratchets |
| Aggregate ratchets | `tools/ci/ratchet_delta.py` | baselines only go down |
| Which CI jobs run | `classify` job and `tools/ci/` in [ci.yml](../.github/workflows/ci.yml); policy test `tools/ci/test_workflow_policy.py` | prose-only PRs skip the Rust jobs |
| Merge readiness | `ci-ok` job, the one aggregate check | all full jobs green |
| Agent PR gate | `.claude/hooks/guardrails.sh`, [hooks/README.md](../.claude/hooks/README.md) | worktree use, review marker, head-pinned auto-merge |
| Supply chain | `deny.toml`, `supply-chain.yml` | advisories, bans, licences |
| Review | One independent agent review per PR, at a level sized by risk ([execute.md](../.claude/skills/implement/references/execute.md)) | acceptance, checks and size, recorded in the PR body |
| Merge | GitHub auto-merge, armed on the PR with `gh pr merge <n> --auto --match-head-commit <sha>` | lands on `main` when protections pass |

Why the process looks like this, and what it does not claim:
[agentic-development.md](agentic-development.md#what-this-does-not-claim).
