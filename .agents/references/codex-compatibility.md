# Codex compatibility

[CLAUDE.md](../../CLAUDE.md) owns architecture; canonical skills own workflow, gates, evidence and done.
Adapters load those owners from the active checkout, never summarize or copy them.
Resolve references relative to the canonical file that names them; load them only when its workflow calls for them.

## Plan or execute

- `$implement` loads its [canonical planner](../../.claude/skills/implement/SKILL.md) and only prepares a plan.
  Replace only the final `/goal` prefix with `Create a Codex goal:`; preserve the rest.
  Resolve `Rules:` from that canonical skill directory, verifying existence without reading execution rules.
  Do not implement or call `create_goal` during preparation.
- An explicit request to implement, fix or create a PR authorizes execution without another planning handoff.
  Use a supplied plan or record its missing execution facts, then follow [execute.md](../../.claude/skills/implement/references/execute.md) with these mappings.
  A fresh goal or worker reads both; only an explicit goal request permits `create_goal`.
- `$feature` loads its [canonical workflow](../../.claude/skills/feature/SKILL.md), including serial lanes for work without trader-visible behaviour.

## Host mechanics

- `/name` and `Skill(name)` mean Codex `$name`.
- `AskUserQuestion` means Codex user input under the session policy.
- `Agent` means a fresh Codex subagent (`fork_turns: "none"`) given only its dossier.
  Select an available model at the call: fast for retrieval, balanced for checklists, strongest for judgment; do not pass Claude model names.
- `/code-review` means native review or an independent subagent inspecting the named diff, never the implementer's self-review.
  Preserve the level, findings and verdict line.
  Codex has no `review-verdict` hook: the user records the marker as [pr-gate instructs](../../.claude/hooks/README.md#the-implement-tier); agents never write it or emulate that hook.
- Run canonical background checks once in a resumable command session; retain its ID.
  Before handing off, the command's owner collects its verdict and passes the revision and log paths; never assume session IDs transfer or rerun checks merely to own their evidence.
- Translate POSIX examples without changing order, worktree, markers or failure.
- `.codex/hooks.json` runs shared guardrails without adding permissions.
