# quantick

Desktop order-flow trading on one deterministic Rust engine. The core is the product: keep it small and sound, like a kernel; shells come and go.

Rule authority. Rationale: `docs/agentic-development.md`; map: `AGENTS.md`; gates: `.claude/hooks/README.md`.

## Architecture

- **Dependency direction is one-way.** `ui-egui` → `indicators` → `engine`; `sim` → `trading` → `engine`; `control-local`, `control-host` → `control`; every edge points to a lower `RANK` (`guards/src/graph.rs`). No module cycles (`guards/src/cycle.rs`).
- **Leaves stay leaves** — nothing links `ui-egui`, `backtest`, `mcp`, `cli`, `guards`; `test-support` and `plugin-conformance` are dev-only.
- **Everything below the shell layer is headless** — no UI, no network, no async, no wall clock. That is `ui-model`, `alerts`, `cli`, `appearance`, `backpressure`, `broker-plugin`, `chart`, `chart-interaction`, `drawings`, `engine`, `orderbook`, `orderflow`, `orderflow-core`, `trading`, `control`, `control-*`, `operability`, `indicators`, `plugin-protocol`, `plugin-api`, `replay`, `session`, `sim`, `sources`, `stores`, `paper`, `layers`, `workspace`, `strategy`, `script-js` and `script-lint`, and binds third-party crates; `guards/src/headless.rs` scans all but network. `replay` and `strategy` are told the time, never read it. `backtest` and `mcp` are headless, except `backtest`'s stderr stopwatch.
- **`feed`, `feed-*`, `broker-mt5` and `gateway` are the exception** — `feed` owns the runtimes, threads and clock, the venues stamp arrival; neither crosses `FeedEvent`. `gateway` owns the loopback control listener; only typed requests, statuses and lifecycle events cross. `platform` binds OS windows, dialogs and sound: safe calls, no egui or domain. Only `shell-runtime` links `gateway`; only it and `ui-egui` link `feed` and `platform`. `control-local` dials only loopback.
- **`feed-mt5` and `plugin-host` never depend on each other**. A feed produces trades.
- **`guards` has no dependencies at all.**
- **Replay is a source, not a chart mode** — same `FeedEvent` channel a live venue uses. UI gates on `FeedCapabilities`, never on "is it a replay?".
- Feeds and symbols come from config (`ui-egui/config/feeds.toml`, `QUANTICK_CONFIG` or `./quantick.toml`), never code. A new data source or broker is a [plugin](docs/plugins/README.md), never a crate.

## Non-negotiable design rules

- **Determinism** — same trades in, same bars out. In the engine: no wall clock, no randomness, no iteration-order-dependent output (`BTreeMap`/`Vec` over `HashMap`). Golden tests over fixed fixtures.
- **One engine, three consumers** — chart, backtest and bot share the aggregator. Never fork bar-building per consumer.
- **Data honesty** — inferred or incomplete data is labelled, never silently patched: a depth reduction is an "unattributed L2 reduction", never a cancellation.
- **Desktop and local today, a portable core always** — no web app, mobile or cloud ships yet; a real-broker venue stays off until enabled in config. The core assumes no shell: a mobile or web port is a new thin shell over the same core, never a rewrite.
- **Operable without a hand** — nothing ships mouse-only: a named call, a readable result, a registry entry; menu rows via `chart.pane_menu.invoke`; capabilities for what no row does.
- **English is the repository's language** — identifiers, comments, doc comments, log/error/panic messages, UI strings, test names, assertion text, scripts, config comments, everything under `docs/`, and branch names, commit messages and PR titles and bodies. Sessions with the trader happen in any language; the rule starts where something lands in the repo. Four exemptions, each where the foreign text *is* the data or the name: proper names of real people and products (`López de Prado`; B3's *mini índice* / *mini dólar*); localisation resources and language-detector word lists; a fixture reproducing text a real system emits; a marked, attributed quotation. The code, comment and test name around one stay English. Pre-existing lines are grandfathered — the finding is a line a diff *authors*. This bullet is the rule's single owner: `guards/src/language.rs` enforces the mechanical half.

## Keeping the trunk small

- **A core with the basic tools** — a new feature is a JavaScript script when one can carry it (indicator, alarm, strategy, lock rule), else a plugin in its own `plugins/` folder, as [the guide](docs/plugins/README.md) says. A missing door is opened first, in the same goal and a pull request of its own: generic, only as wide as that plugin needs, reusing the forms, card and questions that exist, nothing in quantick named after the feature. The trunk takes fixes, core work and doors; working screens stay as they are.
- **A capability docks at a port, in the files `docs/architecture/docking-shape.md` lists for its kind** — not a field, an init, a draw call and a hotkey in `QuantickApp`. No port fits? Keep it local and small; add a docking port only with its second implementation, or as the door a real plugin needs.
- **Copy the target shape, not the code beside it** — an act by hand goes through `Hand::invoke` (`shell-runtime/src/hand_calls.rs`) to its `control-handlers` call, the same one MCP reaches through the loopback gateway; `ui-egui` imports `control-handlers` only to implement its host ports or call pure reads, and keeps painting, widgets and input. Owner tests decide, where `implement` asks for them; `ui-egui` wiring outside critical areas gets none.
- **Caps have room** — `guards` bans a file over 1,500 production lines and caps `ui-egui`. At a cap, move code below the shell; only the owner's explicit request raises one, never an agent on its own. A `SKILL.md` states each rule once; detail goes to `references/`.

## Workflow

- **Every fix or feature goes through `implement`, unasked** — when the user asks for a change to the repo, the main conversation briefs one subagent per goal to deliver it to its PR with the `implement` skill, never waiting for `/implement`. A session that orchestrates others does the same: every brief to deliver a change, to a subagent or another session, names `implement`, and it follows each goal to its PR instead of coding by hand. A subagent briefed to deliver a change runs `implement` itself; a separate session briefed to deliver one hands it to its own subagent, since a main conversation only plans. Questions and analysis stay in the conversation; a typed `/implement` still only writes the plan.
- Engine code is test-first: fixture trades and expected bars first.
- Task branches `feat/` `fix/` `refactor/` `test/` `docs/` `chore/`; integration branches `feature/`. Conventional commits, imperative.
- **One goal, one worktree** — cut from updated target under `../quantick-worktrees/`, never in the main checkout or a shared writer's tree: `git fetch origin && git worktree add -b <prefix>/<slug> ../quantick-worktrees/<prefix>-<slug> origin/dev`. After the merge, from the main checkout: `git worktree remove ../quantick-worktrees/<prefix>-<slug> && git branch -d <prefix>/<slug>`.
- **Process belongs to the skill that runs it** — verification, review and the PR flow live in `implement`; `CONTRIBUTING.md` holds the checks.
- **Every PR targets `dev`**, where auto-merge lands it once `ci-ok` is green; Copilot gates nothing. After handoff an agent enables it on its own PR; `main`, which the owner trades on, takes a merge only with his yes for that PR. An agent never merges by hand, bypasses protection or force-pushes. After a hotfix on `main`, merge `origin/main` into a branch off `dev` and land its PR by merge commit.
- **Name the subagent model at the call** — retrieval `haiku`, checklist application `sonnet`, open judgement (bugs, docking, design) the default strong model.
