# Delivery evidence and validation

This contract owns where execution evidence lives and which local checks a change needs.
It changes no review role, merge authority or outcome.

## Keep execution evidence out of Git

Do not commit execution evidence or `GOAL-archive-*`.
Keep raw output temporary or in GitHub/CI; summarize it in the PR.
`.claude/GOAL.md` stays ignored and is deleted after PASS.
Reusable fixtures, contracts and docs are exempt.

## Validation follows changed inputs

Full required CI at the final PR head is mandatory in every path.
A missing, pending, failed or skipped check never counts as green.
Draft fast CI is a signal; ready needs `ci` and `windows` at the exact head (`.claude/hooks/README.md`).
Local verification is:

| Changes since the last verified tree | Required local work |
| --- | --- |
| Runtime, tests/fixtures, schemas, dependencies, runtime/build configuration, hooks, scripts, generated inputs, or uncertain impact | Applicable targeted regression checks and the full ordered fmt/clippy/build/test loop before commit. |
| Only prose, skill instructions or instruction-budget metadata, with no executable/runtime-config/contract/test-input changes | Repository guards, diff hygiene, changed relative links and skill validation when applicable. Workflow/authority/validation changes additionally require the shared hook suite and independent behavioral exercises. |
| Only an evidence/goal-record correction after successful code verification | Inspect the entire delta and referenced artifacts; run guards, diff hygiene and affected links/record checks. Reuse runtime evidence only under the proof below. |

A Markdown extension alone proves nothing: a changed contract, test-used snippet, fixture, generated input or build-consumed document uses the first row.
Instruction changes with operational consequences use the second row's behavioral proof, never the evidence-only row.
Review level or line count alone never requires rerunning runtime checks on a verified prose delta; review obligations stand.

For evidence reuse record: successful command outputs and their source tree, the exact verified commit/tree and current tree, unchanged base, the full name/status diff plus inspected content, relevant toolchain/dependency/config and environment identity, and why no tested input changed.
Check tracked and relevant untracked/generated inputs, not just a filename filter.
With unknown inputs, a base change, relevant environment change or a current related failure, rerun the affected verification under the first row.
Never turn a failed run into a pass or silently relabel prior evidence as current execution.
Report `reused from <tree>` separately from `run at <tree>`.
Evidence reuse is not review reuse: current review keys, independent verdicts and final-head CI are still due.
