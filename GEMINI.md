# GEMINI.md — quantick

@[CLAUDE.md](CLAUDE.md)

## Gemini / Antigravity compatibility

Canonical skills in `.claude/skills/` own workflow, gates, evidence, and done; the thin adapters in `.agents/skills/` are auto-discovered by Antigravity. When running in Gemini / Antigravity, use these host mappings instead of `.agents/references/codex-compatibility.md`:

- **`implement` (plan-only):** Follow `.claude/skills/implement/SKILL.md` and only prepare the plan. Keep the final `/goal ...` output line intact (do not replace `/goal` with `Create a Codex goal:`). Resolve `Rules:` from `.claude/skills/implement/references/execute.md` (verify existence without reading it during planning). Do not implement or execute `/goal` during preparation.
- **Execution:** An explicit request to implement, fix, or create a PR (or a `/goal` execution) follows `.claude/skills/implement/references/execute.md` with these mappings.
- **`/name` and `Skill(name)`:** Load and follow the matching canonical skill in `.claude/skills/<name>/SKILL.md` (via `.agents/skills/<name>/SKILL.md`), resolving sibling `references/` relative to that canonical directory only when needed.
- **`AskUserQuestion`:** Use `ask_question` for multi-option decisions (plain text for simple yes/no).
- **`Agent`:** Use `invoke_subagent` with a fresh subagent given only its dossier (never the conversation history). Map model tiers: `haiku` → `flash_lite`, `sonnet` → `flash`, strong/open judgement → `inherit` (or `pro`). Do not pass Claude model names.
- **`/code-review`:** Run an independent subagent via `invoke_subagent` scoped to the named diff — never self-review. Preserve review level, `blocker` / `follow-up` tags, and the final `REVIEW-VERDICT: pass|fail <worktree> <HEAD>` line. Antigravity does not run Claude's `review-verdict` hook: the user records the `code-review-ok` marker as `.claude/hooks/README.md` instructs; agents never write it or emulate that hook.
- **Checks and shell:** Run canonical checks (e.g., `sh tools/verify.sh` via Git Bash on Windows) once and track background tasks by ID; reuse passing evidence across handoffs rather than rerunning merely to own it. Translate POSIX shell examples without changing order, worktree, markers, or failure semantics.
