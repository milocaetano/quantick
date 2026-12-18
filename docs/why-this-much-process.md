# Why this much process

A one-person repository with guards, hooks, review markers, approved goldens and ratchets looks heavy. This page gives the context the gates were built for. Every claim below names a file you can open.

## What Quantick is today

- A desktop order-flow trading app that its maintainer uses for live trading with real money. Orders are paper by default; a MetaTrader 5 account is routed only once enabled in configuration and armed by hand in the Trading panel ([README](../README.md#paper-by-default-local-only)).
- One deterministic engine (`crates/engine`) that builds bars for the chart, the backtest and the bot alike. A bug in it shows up in all three at once.

## Who writes the code

One maintainer directs several AI agent sessions that work in parallel, each in its own worktree and pull request. From 12 to 15 December 2026, between 25 and 43 pull requests were merged each day (`gh pr list --state merged --search "merged:<date>"`). There is no second human reviewer. The gates stand in for one: they check every change the same way, at any hour, whichever session wrote it.

## Each gate and the risk it covers

| Gate | Risk it covers | Where |
| --- | --- | --- |
| Trading lock | An order breaks the trader's own day rules: largest position, daily loss limit, pause after losing closes, a stop on every entry. Entries that break a rule are refused before they are sent. | `crates/paper/src/trading_lock.rs`, `crates/paper/src/account/lock.rs`, `crates/control-handlers/src/trade_lock.rs` |
| Trader-approved goldens | A change quietly alters what the trader reads on a chart he approved. The pinned output changes only with his approval. | `crates/stores/tests/approved_win_tape.rs`, `crates/stores/tests/approved_win_tape/` |
| Engine goldens and determinism | The same trades give different bars, so chart, backtest and bot disagree. Fixed trade fixtures must give fixed bars, also on wasm32. | `crates/engine/tests/golden_*.rs`, `crates/engine/tests/fixtures/`, `.github/workflows/ci.yml` |
| Dependency direction and headless guards | The core grows a reverse dependency, a cycle, a clock or a UI call, and stops being a portable, testable core. | `crates/guards/src/graph.rs`, `crates/guards/src/cycle.rs`, `crates/guards/src/headless.rs` |
| Size and app-lines ratchets | Files and the UI crate grow a few lines at a time until no one can review them. No file passes 1,500 lines; the UI crate's limit only goes down unless a raise is signed. | `crates/guards/src/size.rs`, `crates/guards/src/app_lines.rs`, `crates/guards/app-lines-baseline.txt` |
| UI test ratchets | Agents copy the UI crate's app-driven tests, so its test code grows with every feature instead of moving to the headless crate that owns the behaviour. The total and each test file over 1,000 lines only go down. | `crates/guards/src/ui_tests.rs`, `crates/guards/ui-test-lines-baseline.txt`, `crates/guards/ui-test-files-baseline.txt` |
| Panic rules | A bad input panics and takes the trading session down. Clippy denies `unwrap_used`, `expect_used`, `panic` and `unreachable` workspace-wide; `panic_hygiene` only keeps `Result<_, String>` out. | `[workspace.lints.clippy]` in `Cargo.toml`, `crates/guards/src/panic_hygiene.rs` |
| Warnings and `unsafe` denied | A lint ignored once becomes the norm; unchecked memory access in a trading app. | `[workspace.lints]` in `Cargo.toml` |
| Review before merge | An agent ships a change no one else read. An agent's pull request leaves draft or merges only after a recorded review of its exact diff, and an agent never merges into `main` by hand. | `.claude/hooks/README.md`, `.claude/hooks/guardrails.sh` |
| `ci-ok` | A change merges with a failed or skipped job. The one required check passes only when every full CI job passed at the exact head. | `.github/workflows/ci.yml`, `.claude/hooks/full_ci.sh` |
| cargo-deny | A dependency with a known advisory or an unwanted license enters the build. Checked on every pull request that changes code, and daily. | `deny.toml`, `.github/workflows/ci.yml`, `.github/workflows/supply-chain.yml` |
| Fuzz targets | A malformed exchange message or Pine script crashes a decoder or the parser. Short runs on every pull request that changes code, longer runs daily. | `fuzz/fuzz_targets/`, `.github/workflows/ci.yml`, `.github/workflows/supply-chain.yml` |

A gate that stops serving a real risk gets deleted. The gates are not the goal; a safe, correct app is.
