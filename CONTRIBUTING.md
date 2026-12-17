# Contributing to quantick

Ideas, questions and code are all welcome.

**Reading order for a first pull request:** the [README](README.md) for what quantick is, the one-page [architecture](docs/architecture.md) for where a change goes, then this page. Everything else is for the area you touch or for AI agents, and you do not need it to send a PR.

- **Ideas, questions, design discussion**: [Discussions](https://github.com/milocaetano/quantick/discussions)
- **Bugs and scoped features**: [Issues](https://github.com/milocaetano/quantick/issues)

## Build and test

Install [rustup](https://rustup.rs/). `rust-toolchain.toml` pins the Rust version, and rustup installs it (with `clippy` and `rustfmt`) on your first cargo command. CI reads the same file.

```sh
git clone https://github.com/milocaetano/quantick.git
cd quantick
cargo build --workspace
cargo test --workspace
```

Terms like ratchet and guard are in the [glossary](docs/glossary.md). The app is `cargo run --release -p quantick-ui-egui`; the other binaries are `cargo run -p quantick-mcp` (the MCP server, see `crates/mcp/README.md`) and `cargo run -p quantick-backtest` (the backtest runner). Running several builds at once? See [docs/dev-machine.md](docs/dev-machine.md).

## Making a change

1. **Start from an issue.** Pick one from the current milestone (`good first issue` is a good entry point) or open one, and comment so work is not duplicated.
2. **Branch** off `main`: `feat/<desc>`, `fix/<desc>` or `docs/<desc>`.
3. **Engine code is test-first.** Write fixture trades and expected bars, then implement until green.
4. **Run the checks** below.
5. **Commit** in English, conventional style, imperative mood: `feat: ...`, `fix: ...`, `docs: ...`, `test: ...`.
6. **Open a pull request** that references the issue (`Closes #N`). CI runs the same checks, and a PR with red CI is not merged.

The non-negotiable design rules are in [`CLAUDE.md`](CLAUDE.md#non-negotiable-design-rules); a PR that breaks them is not merged.

## Checks

Before a code commit:

```sh
cargo fmt --all -- --check
# Macro-generated module declarations need explicit rustfmt inputs.
find crates/control-handlers/src crates/control-wire/src -name '*.rs' -type f -exec rustfmt --edition 2024 --check {} +
cargo clippy --workspace --all-targets
cargo build --workspace
cargo test --workspace
```

While editing, `cargo check -p <crate>` and `cargo test -p <crate> <filter>` are faster, but `check` does not replace `clippy`. `sh tools/verify.sh` runs the guards, the affected tests and the PR's CI and prints one verdict. These checks are required before a code commit; a prose-only change needs none of them, and CI checks every PR either way.

Lint levels live in `[workspace.lints]` in the root `Cargo.toml`, so a warning is an error everywhere. Fix a lint that fires instead of allowing it. If it truly cannot be fixed, record it in that table with a reason and a link to the follow-up.

CI also runs `sh .claude/hooks/guardrails_test.sh`, `python3 tools/mt5/test_export_session.py`, `python3 bridge/mt5/tests/test_*.py`, `ruff check --select F` over `tools/mt5/` and `bridge/mt5/`, and `cargo deny check bans licenses advisories`. Run what your change touches.

To bring your branch up to date, run `sh tools/merge_main.sh`; it also regenerates generated files that would otherwise need a hand merge.

## Repository checks

`cargo run -p quantick-guards` also enforces size, dependency and language limits. Some limits are ratchets: they may only go down. A failing guard names the file, the rule and the fix; the terms are in the [glossary](docs/glossary.md). `cargo run -q -p quantick-guards -- --report` prints how big each part of the code is today.

- If you made something smaller, run `cargo run -p quantick-guards -- --tighten` and commit what it writes.
- If you must raise a limit, add a baseline fragment named for your branch in that baseline's `.d/` folder (for example `crates/guards/app-lines-baseline.d/<branch>.txt` holding `crates/ui-egui +N` and a comment saying why; a baseline of several entries also takes `!budget +N`). Never edit the baseline file itself.

AI agents follow a longer process (agent reviews and automated merge checks) that starts at [AGENTS.md](AGENTS.md); [docs/why-this-much-process.md](docs/why-this-much-process.md) says why it exists. You do not need it to send a PR.
