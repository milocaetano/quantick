# Maintainer handover

For someone taking over the repository: releasing, and what breaks the build. Build, run, test and where to change code are in [onboarding.md](onboarding.md). Extra suites: `cargo test -p quantick-guards`, `sh .claude/hooks/guardrails_test.sh`, `cargo deny check bans licenses advisories`, and the fuzz targets in [fuzz/README.md](../fuzz/README.md) (**Linux/macOS**). The MT5 bridge (`bridge/mt5`, `plugins/metatrader`) needs a MetaTrader 5 terminal on **Windows** and is the one part CI cannot exercise end to end.

## Releasing

[release.yml](../.github/workflows/release.yml) runs only when a tag `v*` is
pushed, never on a PR or on `main`. It builds `quantick-app.exe` with the pinned
toolchain on a Windows runner, zips it with `quantick.example.toml` (the feed catalog; rename it `quantick.toml`
next to the exe to replace the built-in one), `LICENSE` and `README.md`,
writes a SHA-256 file, and uploads both to a **draft** GitHub Release named
after the tag. Nothing is published until a human does it.

1. On an up-to-date `main` whose CI is green; push the tag only after that (the workflow refuses a tag that is
   not on `main` or has no green `ci-ok`): `git tag v0.1.0 origin/main`, then
   `git push origin v0.1.0` (pick the next version). A commit whose waiting run was replaced by a newer merge has no
   `ci-ok` of its own: tag a newer green commit, or rerun the replaced run first.
2. Wait for the "Release" run to finish: `gh run list --workflow release.yml`.
3. Review the draft under the repository's Releases page (`gh release view v0.1.0`):
   the zip, the `.sha256` (`Get-FileHash <zip> -Algorithm SHA256` must match),
   and the generated notes. Unzip it and start `quantick-app.exe` once.
4. Publish: `gh release edit v0.1.0 --draft=false`. A failed run can be re-run; it finds the draft by tag and uploads over it. To discard: `gh release delete v0.1.0`,
   then `git push origin :refs/tags/v0.1.0`.

Windows only; Linux and macOS users build from source. The workflow can only be exercised by a real tag push; its first run is the first proof.

## Four ways the build or CI breaks

1. **The toolchain moved or is the wrong one.** `rust-toolchain.toml` outranks
   `rustup default`, so `rustup default nightly` does nothing. Nightly-only
   flags (fuzz, `-Z`) need `cargo +nightly ...`. Raise the pin deliberately:
   change `channel`, run the checks, fix the new lints (the file's own comment
   says how). A new warning is a denied error through `[workspace.lints]` in
   `Cargo.toml`.
2. **A guard fails.** `cargo run -q -p quantick-guards` names the file, the
   rule and the fix; the caps are in
   [CONTRIBUTING.md](../CONTRIBUTING.md#a-guard-failed-what-now).
3. **Generated files drift after a merge.** The schemas committed under
   `schemas/control` are generated from code; a clean text merge can still leave them stale.
   Never hand-merge them: `sh tools/merge_main.sh` merges `origin/main` and
   regenerates, and `sh tools/merge_main.sh --continue` finishes after you
   resolve the hand-written conflicts. Drift tests:
   `cargo test -p quantick-control -p quantick-control-handlers`, which CI runs
   in the `linux-tests` job of [ci.yml](../.github/workflows/ci.yml).
4. **A dependency advisory or duplicate appears.** `cargo deny check bans
   licenses advisories` runs in the `ci` job; the daily `advisories` job in
   [supply-chain.yml](../.github/workflows/supply-chain.yml) catches new
   advisories against unchanged code. Fix by bumping in `Cargo.lock`; an
   `ignore` in [deny.toml](../deny.toml) needs a reason and a tracking issue.
   A merge that adds a dependency a second time shows up as a duplicate key
   in a crate's `Cargo.toml`: delete the extra line.

When `main` is red, the run may cover several merges: a run in progress
finishes, but only the newest waiting one is kept. To find the culprit, rerun
the replaced runs of the skipped commits (`gh run list --workflow ci.yml
--branch main`, then `gh run rerun <run-id>`), one at a time and only while no
`main` run is waiting: whatever queues last replaces the waiting run, even that
of a newer commit. Before a rerun, clear the old result with
`git push origin --delete refs/ci/<fail|cancelled>/<sha>`; then wait with
`sh tools/wait_ci.sh <sha>`, which reads git and not the API.

Two lookalikes that are not breakage. A `ci-ok` failure next to a success on
the same head is the cancelled duplicate of a superseded run: read the newest
run (`gh run list --branch <branch>`). Some UI tests are timing-sensitive
(`every_divider_closes_by_dragging_in_*`, `a_dragged_menu_button_lifts_and_swaps_a_docked_chart`
in `ui-egui`, and `a_reconnect_withdraws_the_last_sessions_settlement` in
`feed`): rerun the failed job once before debugging; a repeat is a real failure.

## Who or what owns each gate

No `CODEOWNERS` file is tracked. The settings that make a
check required (branch protection, required reviews) live in GitHub, not in
files here, so read them in the repository settings; this page cannot prove
them. What the repository itself defines:

| Gate | Owner in the repo | What it decides |
| --- | --- | --- |
| Architecture, size, language | `crates/guards` (`cargo run -q -p quantick-guards`) | dependency direction, caps, docking counts |
| Guards in CI | `gate` job in [ci.yml](../.github/workflows/ci.yml) | runs every guard over the PR merged into its target |
| Which CI jobs run | `classify` job and `tools/ci/` in [ci.yml](../.github/workflows/ci.yml); policy test `tools/ci/test_workflow_policy.py` | prose-only PRs skip the Rust jobs |
| Merge readiness | `ci-ok` job, the one aggregate check | all full jobs green |
| Agent PR gate | `.claude/hooks/guardrails.sh`, [hooks/README.md](../.claude/hooks/README.md) | worktree use, review marker, head-pinned auto-merge |
| Supply chain | `deny.toml`, `supply-chain.yml` | advisories, bans, licences |
| Review | One independent agent review per PR, at a level sized by risk ([execute.md](../.claude/skills/implement/references/execute.md)) | acceptance, checks and size, recorded in the PR body |
| Merge | GitHub auto-merge, armed on the PR with `gh pr merge <n> --auto --match-head-commit <sha>` | lands on `main` when protections pass |

Why the process looks like this, and what it does not claim:
[agentic-development.md](agentic-development.md#what-this-does-not-claim).
