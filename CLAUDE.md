# quantick

Desktop order-flow trading on one deterministic Rust engine. The core is the product: keep it small and sound, like a kernel; shells come and go.

Rule authority. Rationale: `docs/agentic-development.md`; map: `AGENTS.md`; gates: `.claude/hooks/README.md`.

## Architecture

- **Dependency direction is one-way.** `ui-egui` → `pine` → `indicators` → `engine`; `sim` → `trading` → `engine`; `control-local`, `control-host` → `control`; every edge points to a lower rank in `RANK` (`guards/src/graph.rs`). No module cycles (`guards/src/cycle.rs`).
- **Leaves stay leaves** — nothing links `ui-egui`, `backtest`, `mcp`, `cli`, `guards`; `test-support` is dev-only.
- **Everything below the shell layer is headless** — no UI, no network, no async, no wall clock. That is `ui-model`, `alerts`, `appearance`, `backpressure`, `chart`, `chart-interaction`, `drawings`, `engine`, `orderbook`, `orderflow`, `trading`, `control`, `control-local`, `control-host`, `control-handlers`, `control-wire`, `operability`, `indicators`, `pine`, `replay`, `session`, `sim`, `sources`, `stores`, `paper`, `layers`, `workspace` and `strategy`, and it binds third-party crates; `guards/src/headless.rs` scans all but network. `replay` and `strategy` are told the time, never read it. `backtest` and `mcp` are headless, except `backtest`'s stderr stopwatch.
- **`feed`, `feed-*`, `broker-mt5` and `gateway` are the exception** — `feed` owns the runtimes, threads and clock, the venues stamp arrival; neither crosses `FeedEvent`. `gateway` owns the loopback control listener; only typed requests, statuses and lifecycle events cross. `platform` binds OS windows, dialogs and sound: safe calls, no egui or domain. Only the shell layer (`ui-egui`; later `shell-runtime`) links `feed`, `gateway`, `platform`. `control-local` dials only loopback.
- **`feed-binance`, `feed-hyperliquid`, `feed-mt5` and `feed-plugin` never depend on each other** or `pine`. A feed produces trades.
- **`guards` has no dependencies at all.**
- **Replay is a source, not a chart mode** — same `FeedEvent` channel a live venue uses. UI gates on `FeedCapabilities`, never on "is it a replay?".
- Feeds and symbols come from config (`ui-egui/config/feeds.toml`, `QUANTICK_CONFIG` or `./quantick.toml`), never code.

## Non-negotiable design rules

- **Determinism** — same trades in, same bars out. In the engine: no wall clock, no randomness, no iteration-order-dependent output (`BTreeMap`/`Vec` over `HashMap`). Golden tests over fixed fixtures.
- **One engine, three consumers** — chart, backtest and bot share the aggregator. Never fork bar-building per consumer.
- **Data honesty** — inferred or incomplete data is labelled, never silently patched: a depth reduction is an "unattributed L2 reduction", never a cancellation.
- **Desktop and local today, a portable core always** — no web app, mobile or cloud ships yet; a real-broker venue stays off until enabled in config. The core assumes no shell: a mobile or web port is a new thin shell over the same core, never a rewrite.
- **Operable without a hand** — nothing ships mouse-only: a named call, a readable result, a registry entry; menu rows via `chart.pane_menu.invoke`; capabilities for what no row does.
- **English is the repository's language** — identifiers, comments, doc comments, log/error/panic messages, UI strings, test names, assertion text, `.pine` scripts, config comments, everything under `docs/`, and branch names, commit messages and PR titles and bodies. Sessions with the trader happen in any language; the rule starts where something lands in the repo. Four exemptions, each where the foreign text *is* the data or the name: proper names of real people and products (`López de Prado`; B3's *mini índice* / *mini dólar*); localisation resources and language-detector word lists; a fixture reproducing text a real system emits; a marked, attributed quotation. The code, comment and test name around one stay English. Pre-existing lines are grandfathered — the finding is a line a diff *authors*. This bullet is the rule's single owner: `guards/src/language.rs` enforces the mechanical half.

## Keeping the trunk small

- **A capability docks as a new file plus one registration line** — not a field, an init, a draw call and a hotkey in `QuantickApp`. No port to dock against? Build one: `.claude/skills/new-extension/SKILL.md`.
- **Copy the target shape, not the code beside it** — a new state change is one command its headless owner executes (`session/src/paper_command.rs`), sent by MCP (`control-handlers/src/trade.rs`) and by UI in one line (`ui-egui/src/app/chrome/toolbar.rs`); `ui-egui` keeps painting, widgets and input; other wiring is the shell layer's. Legacy: `apply_menu_command_on`'s window arms. Owner tests decide; `ui-egui` tests wiring only.
- **Ratchets only tighten** — `guards` caps a file at 1,500 production lines (signed exceptions in `size-baseline.txt`: raising one lowers another), `ui-egui` lines that never name `egui`/`eframe` (they belong below it), and this file, `AGENTS.md` and Markdown under `.claude/skills/`, `.agents/`, `docs/workflow/`, where only deleting prose buys room. Never exceed a ceiling or sit over 200 lines below it — `--tighten` writes the new number. A `SKILL.md` states each rule once; detail goes to `references/`.

## Workflow

- Engine code is test-first: fixture trades and expected bars first.
- Task branches `feat/` `fix/` `docs/`; integration branches `feature/`. Conventional commits, imperative.
- **One goal, one worktree** — cut from updated target under `../quantick-worktrees/`, never in the main checkout or a shared writer's tree: `git fetch origin && git worktree add -b <prefix>/<slug> ../quantick-worktrees/<prefix>-<slug> origin/main`, then `cargo build -p quantick-guards` in it. After the merge, from the main checkout: `git worktree remove ../quantick-worktrees/<prefix>-<slug> && git branch -d <prefix>/<slug>`.
- **Process belongs to the skill that runs it** — verification, review and the PR flow live in `implement` (`feature` for integration branches); `CONTRIBUTING.md` holds the checks.
- **Auto-merge lands PRs on `main`** once `ci-ok` is green; Copilot gates nothing. After handoff an agent enables it on its own PR; it merges by hand only under a `feature` grant, never bypasses protection or force-pushes.
- **Name the subagent model at the call** — retrieval `haiku`, checklist application `sonnet`, open judgement (bugs, docking, design) the default strong model.
