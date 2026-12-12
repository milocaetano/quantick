# Development guide

For a Rust developer arriving cold. It covers building, testing, where code
lives and how a change reaches `main`. Rules and rationale live in
[CONTRIBUTING.md](../CONTRIBUTING.md) and [START_HERE.md](START_HERE.md).

## Prerequisites

- [rustup](https://rustup.rs/). `rust-toolchain.toml` pins the compiler and the
  `clippy` and `rustfmt` components; rustup installs them on the first cargo run.
- A graphical display to run the app. Everything else builds and tests headless.
- Optional: `python` (the CI helper scripts in `tools/`), and the `gh` CLI for
  pull requests.

## Build and run

```sh
cargo build --workspace                    # everything
cargo run --release -p quantick-ui-egui    # the desktop app (binary: quantick-app)
```

The first build compiles all dependencies and takes minutes. Without a config
the app opens on the built-in feed catalog. To use your own, set
`QUANTICK_CONFIG` to a TOML file or put `quantick.toml` in the working
directory; start from `crates/ui-egui/config/feeds.toml`.

Two other binaries: `cargo run -p quantick-mcp` (the MCP server, see
`crates/mcp/README.md`) and `cargo run -p quantick-backtest` (the backtest runner).

## Run the tests

Fast loop while editing:

```sh
cargo check -p quantick-engine                     # type-check one crate
cargo test -p quantick-orderflow footprint         # one crate, filtered by name
cargo test -p quantick-guards                      # the repository rule checks
```

Full set, the same as CI:

```sh
cargo fmt --all -- --check
find crates/control-handlers/src -name '*.rs' -type f -exec rustfmt --edition 2024 --check {} +
cargo clippy --workspace --all-targets
cargo test --workspace
```

`cargo check` is not a substitute for `clippy`. Lint levels live in
`[workspace.lints]` in the root `Cargo.toml`, so a warning is already an error.
`sh tools/verify.sh` runs the guards, the affected tests and the PR's CI and
prints one verdict. Building several things at once on a small machine:
[dev-machine.md](dev-machine.md).

## Where things live

Crates are in `crates/`, named `quantick-<folder>`. Dependencies point one way,
down this list; a lower layer never uses a higher one.

- **App shell**: `ui-egui` draws the window and reads input. It is the only
  crate that links egui. `platform` wraps OS windows, dialogs and sound.
- **Scripting and indicators**: `pine` runs Pine-style scripts; `indicators`
  holds the built-in ones.
- **Data feeds**: `feed` runs threads and the clock; `feed-binance`,
  `feed-hyperliquid`, `feed-mt5` and `feed-plugin` are the venues; `broker-mt5`
  talks to MetaTrader 5; `gateway` owns the local control listener.
- **Control plane** (how tools and agents drive the app): `control` defines the
  typed requests; `control-handlers` runs them; `control-local` and
  `control-host` are the two ends; `mcp` exposes them over MCP; `operability`
  describes what is callable.
- **Trading and simulation**: `trading` (orders, positions), `paper` (paper
  account), `sim` (simulated venue), `strategy`, `backtest`.
- **Chart and UI logic, no drawing**: `chart`, `chart-interaction`, `drawings`,
  `layers`, `appearance`, `ui-model`, `alerts`, `workspace`, `session`.
- **Data in and out**: `sources`, `replay`, `stores`, `backpressure`.
- **Core**: `engine` builds bars from trades; `orderflow` and `orderbook` hold
  footprint and depth maths.
- **Tooling**: `guards` (repository rules as tests), `test-support` (fixtures,
  dev-only).

The exact ranks are the `RANK` table in `crates/guards/src/graph.rs`. Design
rules are in [CLAUDE.md](../CLAUDE.md#non-negotiable-design-rules).

## How a change flows

1. Branch from `main`: `feat/<name>`, `fix/<name>` or `docs/<name>`.
2. Engine changes start with a test: fixture trades and the expected bars.
3. Run the fast loop, then the full set above.
4. Open a pull request, conventional and imperative in English
   (`fix: ...`). Reference the issue with `Closes #N`.
5. CI runs on the PR (`.github/workflows/ci.yml`); the `ci-ok` job summarises it.
   Main checks:
   - **Format and clippy**: style and lints stay uniform.
   - **Guard tests** (`cargo test -p quantick-guards`): layer rules, file size
     caps, headless crates staying free of UI, network and wall clock.
   - **Generated-file drift**: checked-in generated files (control-plane schemas)
     match their source.
   - **Tests on Linux and Windows**: the app is built and tested on both.
   - **Supply chain** (`cargo deny`): dependency licenses and bans.
   - **Python tool tests and lint** for `tools/` and `bridge/mt5/`.
6. After review and green CI, the PR merges. To bring your branch up to date
   with `main`, run `sh tools/merge_main.sh`; it also regenerates generated files.

A pull request that only changes prose may skip the Rust jobs.

## Glossary

- **Ratchet**: a limit that may only tighten, for example a file-size cap that
  can be lowered but not raised without a recorded reason.
- **Tighten**: lower a ratchet's stored number to the current measurement, with
  `cargo run -p quantick-guards -- --tighten`.
- **Guard**: a test in `crates/guards` that checks a repository rule, such as
  the dependency direction.
- **Baseline fragment**: a small file in a `*-baseline.d/` directory recording
  one branch's change to a ratchet, so two branches do not edit the same file.
- **Docking / extension**: adding a feature as a new file plus one registration
  line, instead of editing central app code.
- **Lane**: one independent stream of work, usually one branch handled by one
  person or agent.
- **Headless**: code with no window, network, async or wall clock, so it runs
  and tests anywhere.
- **Control plane**: the typed request interface through which tools, scripts
  and agents read and drive the app, as the UI does.
- **Golden test**: a test comparing output to a stored expected result for fixed
  input, so any change in behaviour shows up as a diff.
