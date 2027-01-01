# Maintainer handover

For someone taking over the repository: releasing, and what breaks the build. Build, run, test and where to change code are in [CONTRIBUTING.md](../CONTRIBUTING.md). Extra suites: `cargo test -p quantick-guards`, `sh .claude/hooks/guardrails_test.sh`, `cargo deny check bans licenses advisories`, and the fuzz targets in [fuzz/README.md](../fuzz/README.md) (**Linux/macOS**). The MT5 bridge (`plugins/metatrader/bridge`, `plugins/metatrader`) needs a MetaTrader 5 terminal on **Windows** and is the one part CI cannot exercise end to end.

## Releasing

[release.yml](../.github/workflows/release.yml) runs when a tag `v*` is
pushed, never on a PR or on `main`. On a Windows runner it builds the app and `quantick-mcp.exe`, packs them
with the MetaTrader scripts, the licences and `quantick.example.toml` (the feed catalog; rename it `quantick.toml`
next to the exe to replace the built-in one) into a zip and a per-user installer
([quantick.iss](../tools/release/quantick.iss)), checks both, and uploads them with their SHA-256 files to a
**draft** GitHub Release named after the tag. Nothing is published until a human does it.

Dry run: `gh workflow run release.yml` does the same without a tag or a release, and keeps the files for three days as
the run's `windows-release`, `windows-symbols` and `linux-release` artifacts.

The draft also carries `quantick-<version>-symbols.zip`, that build's `.pdb` files, for maintainers. Unpacked beside
that release's `quantick-app.exe` they put function names in any crash report it writes from then on. For a report a
user already sent, whose frames are bare addresses, run `cdb -z quantick-app.exe -y .` there: `x quantick_app!*run_files::stamp`
gives an address to use in `ln <that address> + <frame address> - <the report's "stamp function at">`, which names the frame.

1. Tag an up-to-date `main` whose CI is green with `v` plus the version in `Cargo.toml` (the workflow refuses a tag that is
   not on `main` or has no green `ci-ok`, or another version): `git tag v0.1.0 origin/main`, then
   `git push origin v0.1.0`. A commit whose waiting run was replaced by a newer merge has no
   `ci-ok` of its own: tag a newer green commit, or rerun the replaced run first.
2. Wait for the "Release" run to finish: `gh run list --workflow release.yml`.
3. Review the draft under the repository's Releases page (`gh release view v0.1.0`):
   the zip, the installer, each `.sha256` (`Get-FileHash <file> -Algorithm SHA256` must match),
   and the generated notes. Install it and start Quantick once: no console window
   opens, and the run's log is in `Documents/Quantick/logs`. Unpack the Linux package on a Linux desktop and start
   `quantick-app` once too.
4. Publish: `gh release edit v0.1.0 --draft=false`. A failed run can be re-run; it finds the draft by tag and uploads over it, and stops if the tag is already published. To discard: `gh release delete v0.1.0`,
   then `git push origin :refs/tags/v0.1.0`.

The same run builds a Linux x86_64 `.tar.gz`, without the Windows-only MetaTrader scripts or a symbols file, and attaches it with its SHA-256 file
to the same draft (check it with `sha256sum --check`). macOS users build from source.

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
   Never hand-merge them: on a pushed branch,
   `sh tools/merge_main.sh --fixes-red-check "<reason>"` merges `main` and
   regenerates them. Drift tests:
   `cargo test -p quantick-control -p quantick-control-handlers`, which CI runs
   in the `linux-tests` job of [ci.yml](../.github/workflows/ci.yml).
4. **A dependency advisory or duplicate appears.** `cargo deny check bans
   licenses advisories` runs in the `gate` job; the daily `advisories` job in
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

One lookalike that is not breakage. A `ci-ok` failure next to a success on
the same head is the cancelled duplicate of a superseded run: read the newest
run (`gh run list --branch <branch>`).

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
| Agent PR gate | `.claude/hooks/guardrails.sh`, [hooks/README.md](../.claude/hooks/README.md) | worktree use, destructive commands, head-pinned auto-merge |
| Supply chain | `deny.toml`, `supply-chain.yml` | advisories, bans, licences |
| Review | One independent agent review per PR beyond ordinary docs, at a level sized by risk ([execute.md](../.claude/skills/implement/references/execute.md)) | acceptance, checks and size, recorded in the PR body |
| Merge | GitHub auto-merge, armed on the PR with `gh pr merge <n> --auto --match-head-commit <sha>` | lands on `main` when protections pass |

Why the process looks like this, and what it does not claim:
[agentic-development.md](agentic-development.md#what-this-does-not-claim).
