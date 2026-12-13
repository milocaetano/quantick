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
  and how to fix it. You can ignore them until one fires. If a file-size or
  baseline guard fails because you shrank something, `--tighten` writes the new
  number for you.
- **Where a feature goes.** [architecture.md](architecture.md) is the one-page map.
- **Where the rules live.** Architecture and the one-way dependency direction:
  [CLAUDE.md](../CLAUDE.md), the "Architecture" and "Non-negotiable design
  rules" sections. What the crate sizes mean:
  [architecture/sizes.md](architecture/sizes.md). Checks and branch workflow:
  [CONTRIBUTING.md](../CONTRIBUTING.md).

The core idea in one line: a headless, deterministic engine in the lower crates
turns trades into bars; `crates/ui-egui` is a thin desktop shell over it. If your
change needs a window, it goes in `ui-egui`; if it needs a decision, it goes below.
