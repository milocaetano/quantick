# Contributing to quantick

Ideas, questions and code are all welcome.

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

New here? Start with the one-page [docs/architecture.md](docs/architecture.md). A longer walkthrough, the crate map and a glossary are in [docs/development.md](docs/development.md). Running several builds at once? See [docs/dev-machine.md](docs/dev-machine.md).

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

While editing, `cargo check -p <crate>` and `cargo test -p <crate> <filter>` are faster, but `check` does not replace `clippy`. These checks are required before a code commit, for everyone. For prose-only changes see [the delivery contract](docs/workflow/delivery.md#validation-follows-changed-inputs); full CI on the final head is required for every PR.

Lint levels live in `[workspace.lints]` in the root `Cargo.toml`, so a warning is an error everywhere. Fix a lint that fires instead of allowing it. If it truly cannot be fixed, record it in that table with a reason and a link to the follow-up.

CI also runs `sh .claude/hooks/guardrails_test.sh`, `python3 tools/mt5/test_export_session.py`, `python3 bridge/mt5/tests/test_*.py`, `ruff check --select F` over `tools/mt5/` and `bridge/mt5/`, and `cargo deny check bans licenses` when `Cargo.lock` changes. Run what your change touches, and follow a PR with `gh pr checks <n> --watch`.

To bring your branch up to date, run `sh tools/merge_main.sh`; it also regenerates generated files that would otherwise need a hand merge. `sh tools/verify.sh` runs the repository checks, the affected tests and the PR's CI, then prints one verdict.

## Repository checks

The repository also enforces size, dependency and language limits through `cargo run -p quantick-guards`, and some limits may only tighten (the glossary in [docs/development.md](docs/development.md#glossary) defines the terms). The guard names the file and rule it objects to. Its edit-time hook is silent until the guards are built in your worktree, so silence is not a pass.

- A limit you must raise gets a new file named for your branch in that baseline's `.d/` directory (for example `crates/guards/app-lines-baseline.d/<branch>.txt` holding `crates/ui-egui +N`, `!budget +N` and a comment saying why), never an edit to the baseline file. These `.d/` files are the fragments; existing ones are not edited.
- When a guard asks for `--tighten`, run `cargo run -p quantick-guards -- --tighten` and commit what it writes. A zero-slack guard asks for it on any shrink; a stale entry is dropped by hand, as its finding says. If a merge from `main` leaves your cut (the file `--tighten` wrote for your branch) over its ceiling, delete that file and run it again. `--tighten --fold` merges fragments into the baselines; if it is interrupted, restore the affected baseline and fragment files from Git.
- PR growth is measured against the merge base with `python tools/ci/ratchet_delta.py --base origin/main`.
- Per-file size ceilings and the instruction-file budget are absolute.

More detail: [.claude/hooks/README.md](.claude/hooks/README.md), [docs/workflow/](docs/workflow/) and [docs/agentic-development.md](docs/agentic-development.md).
