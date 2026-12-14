# Start here

You do not need to read the process documents to send a good pull request. Skip
`AGENTS.md`, `.claude/` and `docs/workflow/`: they exist for AI coding agents.

- **Build and run.** Install [rustup](https://rustup.rs/); `rust-toolchain.toml`
  pins the compiler. Then `cargo run --release -p quantick-ui-egui`. Without a
  config it opens on the built-in feed catalog.
- **Test one crate.** `cargo test -p quantick-engine`, or add a filter:
  `cargo test -p quantick-orderflow footprint`. Crate names are the folders in
  `crates/` with a `quantick-` prefix.
- **A small PR needs** `cargo fmt --all -- --check`, `cargo clippy --workspace
  --all-targets`, and the tests of the crates you touched. CI runs everything
  else, so you never have to run the whole workspace by hand.
- **Guards tell you if you broke a rule.** `cargo run -p quantick-guards` checks
  the architecture and size rules in a few seconds and prints what failed, why
  and how to fix it. You can ignore them until one fires. If one fails because
  you made something smaller, `cargo run -p quantick-guards -- --tighten`
  records the new number for you.
- **Where a feature goes.** [architecture.md](architecture.md) is the one-page map.
- **Taking over the repository.** [handover.md](handover.md): build, test, the five usual breakages and who owns each gate.
- **Where the rules live.** Design rules: [CLAUDE.md](../CLAUDE.md)'s first two
  sections. Crate sizes: [architecture/sizes.md](architecture/sizes.md). Checks
  and branches: [CONTRIBUTING.md](../CONTRIBUTING.md).

The core idea in one line: a headless, deterministic engine in the lower crates
turns trades into bars; `crates/ui-egui` is a thin desktop shell over it. If your
change needs a window, it goes in `ui-egui`; if it needs a decision, it goes below.

## Glossary

- **Crate rank**: each crate's level in `RANK` (`crates/guards/src/graph.rs`). A
  crate may only depend on crates of a lower rank, so no cycle can form.
- **Headless**: code with no window, network, async or wall clock, so it runs and
  tests anywhere. Everything below the desktop shell is headless.
- **Shell**: the desktop app (`ui-egui`, with `platform`, `feed` and `gateway`),
  the only code allowed threads, sockets and OS windows.
- **Guard**: a check in `crates/guards` that fails the build when a repository
  rule breaks, such as the dependency direction or a file-size cap.
- **Ratchet**: a guard whose limit may only go down; raising one needs a
  recorded reason. To **tighten** is to lower it to the current measurement.
- **Baseline fragment**: a small file in a `*-baseline.d/` folder that records
  one branch's change to a ratchet, so two branches never edit the same file.
- **Docking**: adding a feature as a new file plus one registration line,
  instead of edits spread through the app.
- **Golden test**: a test that compares output for fixed input with a stored
  expected file, so any behaviour change shows up as a diff.
- **Control plane**: the typed interface through which scripts and AI agents
  (over MCP) read and drive the app, the same way the UI does.
