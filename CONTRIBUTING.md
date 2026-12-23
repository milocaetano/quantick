# Contributing to Quantick

Quantick is a desktop program for reading order flow: who traded, at what price, and how the resting orders in the book reacted. One deterministic Rust engine builds the bars for the chart, the paper account and the backtest, so what you see is what you test. The [README](README.md) has the tour.

Ideas, questions and design talk go to [Discussions](https://github.com/milocaetano/quantick/discussions). Bugs and scoped features go to [Issues](https://github.com/milocaetano/quantick/issues). A pull request needs no permission, but for anything bigger than a fix, open an issue first so work is not duplicated.

quantick is dual-licensed: [AGPL-3.0-only](LICENSE) and a [commercial license](LICENSE-COMMERCIAL.md). By opening a pull request you license your contribution under the AGPL-3.0-only and grant the maintainer the right to also license it under commercial terms.

## Check your work with one command

```sh
sh tools/verify.sh --no-ci
```

It checks formatting, runs the repository guards, then runs clippy and the tests of the crates your branch touches. It prints one verdict and names what failed. Run it before you push. CI runs the same checks over the whole workspace, so a green local run is the best predictor of a green PR. Without `--no-ci` it also waits for the PR's CI and reports that.

## Set up

You need [rustup](https://rustup.rs/), `git`, and `sh` (on Windows, Git Bash provides it). The Rust version is pinned in `rust-toolchain.toml`; rustup installs it, with `clippy` and `rustfmt`, on your first cargo command. CI builds and tests Linux and Windows; macOS is untested.

```sh
git clone https://github.com/milocaetano/quantick.git
cd quantick
cargo build --workspace
```

The first build is long, because the workspace has many crates and a large graphics stack. On Linux the window needs a desktop session; if a build stops on a missing system library, install the development package its error names. Several builds at once can starve a machine: see [docs/dev-machine.md](docs/dev-machine.md).

## Run the app

```sh
cargo run --release -p quantick-ui-egui
```

The window opens on Binance's public `BTCUSDT` feed; no account or key is needed. To open on another market, or to use your own list of feeds, give it a config file. This one offers two Binance symbols:

```toml
default_feed = "binance"
default_symbol = "ETHUSDT"

[[feeds]]
id = "binance"
name = "Binance"
provider = "binance"
symbols = ["BTCUSDT", "ETHUSDT"]
```

Save it as `quantick.toml` in the folder you run from, or point `QUANTICK_CONFIG` at it. It replaces the built-in catalog, [`feeds.toml`](crates/ui-egui/config/feeds.toml), which documents every option. The other programs are `quantick-cli` (bars and replays with no window), `quantick-backtest` and `quantick-mcp`.

## Run the tests

```sh
cargo test -p quantick-engine                  # one crate
cargo test -p quantick-engine bar_registry     # one crate, tests matching a name
cargo test --workspace                         # everything
cargo run -p quantick-guards                   # the repository rules
```

Crate names are the folder names with a `quantick-` prefix. Unit tests sit beside the code in `*_tests.rs` files; larger flows are in a crate's `tests/` folder.

## The crate map

Quantick is a workspace of small crates in [`crates/`](crates/). One rule shapes it: **a higher crate may use a lower one, never the reverse**, and the guards enforce it. Each crate's rank is `RANK` in [`crates/guards/src/graph.rs`](crates/guards/src/graph.rs); [AGENTS.md](AGENTS.md) says what each crate owns.

## Your first change: add an indicator

A feature is **a new file plus one registration line**, not edits spread through the app. Scripts are JavaScript first, Pine a fallback ([ADR 0005](docs/architecture/decisions/0005-javascript-for-scripts-pine-for-imported-indicators.md)), so a JavaScript indicator is the smallest real change:

1. Create `crates/ui-egui/scripts/<name>.js`. Copy `renko_poc_flip.js` and change the logic; the script API is `crates/indicators/src/quantick.d.ts`.
2. Add one `(name, include_str!(...))` pair to `EMBEDDED_SCRIPTS` in `crates/stores/src/script_library/catalog.rs`. The menu title comes from the script's `indicator("...")` line.
3. Run `cargo test -p quantick-stores`, then `cargo run --release -p quantick-ui-egui` and add it from the **INDICATORS** menu; the `script.check` call reports a script's errors by line.

Every other kind of feature (bar type, native indicator, feed, UI surface, control call) has its port in [new-extension](.claude/skills/new-extension/SKILL.md). If no port fits, say so in the PR rather than editing across the app.

## Making a change

1. **Branch** off `main`: `feat/<what>`, `fix/<what>` or `docs/<what>`.
2. **Engine code is test-first**: write fixture trades and the bars you expect, then implement until green.
3. **Run** `sh tools/verify.sh --no-ci`.
4. **Commit** in English, conventional style, imperative: `feat: add a Stochastic RSI script`. Also `fix:`, `docs:`, `test:`, `refactor:`.
5. **Open a pull request** and fill in the template. `Closes #N` links the issue.
6. **CI runs.** A PR merges by itself once the required `ci-ok` check is green. If `main` moved, run `sh tools/merge_main.sh`, which also regenerates generated files that would otherwise need a hand merge. Never force-push a branch under review.

Everything in the repository is English: code, comments, messages, UI text, docs and commit messages.

## I changed X, run Y

| You changed | Also run |
| --- | --- |
| Rust in one crate | `cargo test -p quantick-<crate>`, then the verify command |
| Bars, the engine or a golden file | `cargo test -p quantick-engine`; review the golden diff by eye, never regenerate to make red go away |
| A Pine script or the Pine frontend | `cargo test -p quantick-pine -p quantick-stores` |
| A feed decoder | its crate's tests; the [fuzz targets](fuzz/README.md) if you touched a parser |
| MetaTrader files in `bridge/mt5` or `tools/mt5` | `python3 bridge/mt5/tests/test_*.py` and `python3 tools/mt5/test_export_session.py` |
| Only prose | nothing local; CI checks it |

## A guard failed: what now

A failing guard names the file, the rule and the fix. The common ones:

| Message mentions | Meaning | Do this |
| --- | --- | --- |
| a dependency or rank | a crate depends on a higher one | move the code down a crate; see [docs/architecture.md](docs/architecture.md) |
| a module cycle | two modules use each other | move the shared piece to a third module |
| a size ceiling | a file or crate grew past its cap | split the file into a new one; do not raise the cap |
| language | text outside English landed | translate it; proper names and recorded fixtures are exempt |
| string errors | a `Result<_, String>` in production | return a typed error |

Some limits are **ratchets**: they only go down. All baselines, allowlists and exemptions live in one manifest (`crates/guards/manifest.txt`) under `[policy]` sections, and branch-local deltas live in `crates/guards/raises/` named `<policy>--<branch>.txt`. If you made something smaller, run `cargo run -p quantick-guards -- --tighten` and commit the file it writes. If you must raise one, add `crates/guards/raises/<policy>--<branch>.txt` (such as `crates/guards/raises/app-lines--<branch>.txt` holding `crates/ui-egui +N` and a comment saying why). Never edit `crates/guards/manifest.txt` directly for a raise. `cargo run -q -p quantick-guards -- --report` prints how big each part is today. Terms are in the [glossary](docs/glossary.md).

## What CI runs

- **Classify.** Decides what a change needs: a full build, or only prose checks for a docs-only change.
- **Gate.** Fast checks on every change: formatting, the guards and ratchet deltas, generated files, workflow rules, and the Python tests.
- **Rust build.** Lint with clippy (warnings are errors), build, and test the whole workspace, the command-line goldens among the tests. A draft runs only the gate until it is ready or labelled `full-ci`.
- **Extras.** The headless core builds for `wasm32` and the fuzz targets type-check; the fuzz targets run daily.
- **Windows.** The workspace tests on Windows.
- **Supply chain.** `cargo deny` checks licenses, bans and advisories.
- **`ci-ok`.** The one check branch protection requires; it is green only when the rest are.

Lint levels live in `[workspace.lints]` in the root `Cargo.toml`. Fix a lint that fires; do not allow it.

## What not to touch

- **Real-broker settings.** `[broker.metatrader]` in the config stays `enabled = false`. Quantick trades paper by default, and a real account is armed by hand in the app. A change that routes a real order, or turns that setting on, is not a drive-by.
- **Secrets.** Never commit a key, token or account number.
- **Generated files and baselines.** Regenerate generated files with `tools/merge_main.sh`, and never edit a baseline file directly (see above).

## Why there are guards

The repository has many automatic checks for a reason: one engine feeds the chart, the backtest and live trading, so a bug in it lands everywhere at once, and the maintainer trades with it. [docs/agentic-development.md](docs/agentic-development.md#why-this-much-process) explains each gate and the risk it covers.

Contributors who work with AI agents follow a longer process, described in [AGENTS.md](AGENTS.md). You do not need it to send a PR.
