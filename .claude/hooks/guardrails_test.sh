#!/bin/sh
# Tests for .claude/hooks/guardrails.sh.
#
# The guard-rails are the only thing standing between a long agent session and
# a commit on the wrong checkout, so they need the same bar as the rest of the
# repo: a test that fails without the behaviour. Run from anywhere:
#
#   sh .claude/hooks/guardrails_test.sh
#
# The hook cases build throwaway git repos under a temp dir and remove them.
# The blocks after `repo_root` is set read this repository's own files.
#
# POSIX sh, no jq, so it runs under Git Bash on Windows and dash in CI.

set -u

script_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
GUARDRAILS="$script_dir/guardrails.sh"

# Which copy of the script `run` invokes: the real one, except where the
# fixture's own main checkout must be the one its rules protect.
GUARDRAILS_UNDER_TEST="$GUARDRAILS"

passed=0
failed=0

# A loaded Windows machine can take longer than the gate's 7 s default to
# spawn its way through a case; the deadline's own case sets 1.
QUANTICK_GATE_DEADLINE=50
export QUANTICK_GATE_DEADLINE

# An interactive Claude Code session, whoever runs the suite.
CLAUDECODE=1
export CLAUDECODE
unset CLAUDE_CODE_SESSION_ATTENDED

# --- fixture ----------------------------------------------------------------

root=$(mktemp -d)
trap 'git -C "$root/mainco" worktree remove --force "$root/wt" >/dev/null 2>&1; rm -rf "$root"' EXIT

git init -b main -q "$root/mainco"
git -C "$root/mainco" config user.email t@t
git -C "$root/mainco" config user.name t
# The fixture, not the harness, is where the noise belongs: without this,
# git's "LF will be replaced by CRLF" warnings on Windows reach the
# captured output and fail correct cases. Discarding stderr in `run`
# instead would hide every diagnostic guardrails.sh ever emits.
git -C "$root/mainco" config core.autocrlf false
git -C "$root/mainco" config core.safecrlf false
mkdir -p "$root/mainco/src"
echo one > "$root/mainco/src/a.txt"
git -C "$root/mainco" add -A
git -C "$root/mainco" commit -qm "first"
# A remote-tracking ref without a remote.
git -C "$root/mainco" update-ref refs/remotes/origin/main HEAD

git -C "$root/mainco" worktree add -q -b feat/x "$root/wt" >/dev/null 2>&1
echo two > "$root/wt/src/a.txt"
mkdir -p "$root/wt/.claude"
git -C "$root/wt" add -A
git -C "$root/wt" commit -qm "second"

head_sha=$(git -C "$root/wt" rev-parse HEAD)

# --- harness ----------------------------------------------------------------

# run <name> <mode> <stdin-json> <expect: deny|ask|silent> [substring]
#
# The optional fifth argument asserts the output carries a given string. It is a
# parameter rather than a second helper because a second helper skipped the
# exit-status and payload-shape checks.
run() {
    name=$1
    mode=$2
    payload=$3
    expect=$4
    want=${5:-}

    # stderr is captured on purpose. It is the only channel guardrails.sh
    # has for explaining itself, and a diagnostic it prints while still
    # emitting a well-formed decision is a defect the suite should see.
    # The fixture silences git's own CRLF warnings above so this stays
    # signal rather than noise.
    out=$(printf '%s' "$payload" | sh "$GUARDRAILS_UNDER_TEST" "$mode" 2>&1)
    status=$?

    actual=silent
    case "$out" in
        *'"permissionDecision":"deny"'*) actual=deny ;;
        # Neither yes nor no: the gate could not determine something and said
        # so. Distinguished from `silent` on purpose -- the whole point of the
        # decision is that a count nobody could take does not read as zero.
        *'"permissionDecision":"ask"'*) actual=ask ;;
    esac

    if [ "$status" -ne 0 ]; then
        printf 'FAIL %s: exited %s (guard-rails must always exit 0)\n' "$name" "$status"
        failed=$((failed + 1))
        return
    fi
    if [ "$actual" != "$expect" ]; then
        printf 'FAIL %s: expected %s, got %s\n  output: %s\n' "$name" "$expect" "$actual" "$out"
        failed=$((failed + 1))
        return
    fi

    # The payload has to be JSON the harness can parse, and every mode emits it
    # on one line. A raw newline inside a JSON string value is an invalid
    # control character: the decision is discarded and the normal permission
    # flow takes over, which for `pr-gate` means the merge runs. Checking only
    # for the substring `"deny"` cannot see that — a gate that had silently
    # stopped denying still reported every case green.
    if [ -n "$out" ]; then
        if [ "$(printf '%s' "$out" | wc -l)" -ne 0 ]; then
            printf 'FAIL %s: payload spans multiple lines, so it is not parseable JSON\n  output: %s\n' "$name" "$out"
            failed=$((failed + 1))
            return
        fi
        case "$out" in
            '{'*'}') ;;
            *)
                printf 'FAIL %s: payload is not a JSON object\n  output: %s\n' "$name" "$out"
                failed=$((failed + 1))
                return
                ;;
        esac
    fi

    if [ -n "$want" ]; then
        case "$out" in
            *"$want"*) ;;
            *)
                printf 'FAIL %s: output did not carry "%s"\n  output: %s\n' "$name" "$want" "$out"
                failed=$((failed + 1))
                return
                ;;
        esac
    fi

    passed=$((passed + 1))
}

json_path() { printf '{"tool_name":"Write","tool_input":{"file_path":"%s"}}' "$1"; }
json_bash() { printf '{"tool_name":"%s","permission_mode":"%s","cwd":"%s","tool_input":{"command":"%s"}}' "${3:-Bash}" "${MODE:-auto}" "$1" "$2"; }
json_patch() {
    printf '%s%s%s%s%s' \
        '{"tool_name":"apply_patch","cwd":"' "$1" \
        '","tool_input":{"command":"*** Begin Patch\n*** Update File: ' "$2" \
        '\n*** End Patch"}}'
}
json_patch_two() {
    printf '%s%s%s%s%s%s%s' \
        '{"tool_name":"apply_patch","cwd":"' "$1" \
        '","tool_input":{"command":"*** Begin Patch\n*** Update File: ' "$2" \
        '\n*** Update File: ' "$3" '\n*** End Patch"}}'
}
json_patch_move() {
    printf '%s%s%s%s%s' \
        '{"tool_name":"apply_patch","cwd":"' "$1" \
        '","tool_input":{"command":"*** Begin Patch\n*** Update File: ' "$2" \
        '\n*** Move to: ' "$3" '\n*** End Patch"}}'
}

# --- worktree-guard ---------------------------------------------------------

run "write into the main checkout on main is denied" \
    worktree-guard "$(json_path "$root/mainco/src/a.txt")" deny

run "a file that does not exist yet is still denied" \
    worktree-guard "$(json_path "$root/mainco/src/deep/new.txt")" deny

run "agent working files under .claude are allowed" \
    worktree-guard "$(json_path "$root/mainco/.claude/GOAL.md")" silent

run "write into a linked worktree is allowed" \
    worktree-guard "$(json_path "$root/wt/src/a.txt")" silent

run "a Codex patch into the main checkout is denied" \
    worktree-guard "$(json_patch "$root/mainco" "src/a.txt")" deny

run "a Codex patch into a linked worktree is allowed" \
    worktree-guard "$(json_patch "$root/wt" "src/a.txt")" silent

run "every file in a multi-file Codex patch is guarded" \
    worktree-guard "$(json_patch_two "$root/wt" "$root/wt/src/a.txt" "$root/mainco/src/a.txt")" deny

run "a Codex patch move destination is guarded" \
    worktree-guard "$(json_patch_move "$root/wt" "$root/wt/src/a.txt" "$root/mainco/src/a.txt")" deny

run "a payload without file_path fails open" \
    worktree-guard '{"tool_name":"Bash","tool_input":{"command":"ls"}}' silent

run "a path outside any repo fails open" \
    worktree-guard "$(json_path "$root/loose.txt")" silent

out=$(printf '%s' "$(json_path "$root/mainco/src/a.txt")" |
    QUANTICK_ALLOW_MAIN_WRITES=1 sh "$GUARDRAILS" worktree-guard)
if [ -z "$out" ]; then
    passed=$((passed + 1))
else
    printf 'FAIL the env override is honoured\n  output: %s\n' "$out"
    failed=$((failed + 1))
fi

# From here the script runs from the fixture's own main checkout, so that
# checkout is the one its rules protect, whatever it has checked out.
mkdir -p "$root/mainco/.claude/hooks" "$root/mainco/docs/his" "$root/other"
cp "$GUARDRAILS" "$root/mainco/.claude/hooks/guardrails.sh"
GUARDRAILS_UNDER_TEST="$root/mainco/.claude/hooks/guardrails.sh"
echo tracked > "$root/mainco/docs/a.md"
git -C "$root/mainco" add docs/a.md
echo his > "$root/mainco/docs/his/note.md"
echo loose > "$root/mainco/scratch.txt"
git init -b feat/own -q "$root/other"

git -C "$root/mainco" checkout -q --detach
for written in src/a.txt SRC/A.TXT src/new.rs src/deep/new.rs docs/a.md docs/new.md; do
    run "a write of $written in the detached main checkout is denied" \
        worktree-guard "$(json_path "$root/mainco/$written")" deny "one goal, one worktree"
done
for written in docs/his/note.md docs/his/new.md docs/fresh/new.md scratch.txt .claude/GOAL.md; do
    run "a write of the untracked $written in the main checkout is allowed" \
        worktree-guard "$(json_path "$root/mainco/$written")" silent
done
run "another repository's task branch is not this main checkout" \
    worktree-guard "$(json_path "$root/other/a.txt")" silent
run "no edit tool writes the owner's private files" \
    worktree-guard "$(json_path "$root/mainco/cedro.txt")" deny "private file"
git -C "$root/mainco" checkout -q main

# --- pr-gate: destructive commands ------------------------------------------

# judge <tool> <cwd> <expect> <text the decision carries> <command>...
# `<NL>` in a command stands for a line break.
judge() {
    judge_tool=$1 judge_cwd=$2 judge_expect=$3 judge_want=$4
    shift 4
    for judged in "$@"; do
        run "$judge_tool $judge_expect: $judged" pr-gate \
            "$(json_bash "$judge_cwd" "$(printf '%s' "$judged" | sed 's/\\/\\\\/g; s/"/\\"/g; s/<NL>/\\n/g')" "$judge_tool")" "$judge_expect" "$judge_want"
    done
}
wt=$root/wt
mainco=$root/mainco

judge Bash "$wt" deny "No force-push" \
    "git push --force" "git push -uf origin feat/x" "cd $wt && git push --force-with-lease origin feat/x" \
    "git -C $wt push origin +feat/x" "echo a; bash -c 'git push -f'" \
    "echo \"\$(cat <<'E'<NL>x (y)<NL>E<NL>git push --force)\"" "echo \"\$(cd $wt<NL>git push --force)\"" "OUT=\"\$(cd \"$wt\" && git push --force 2>&1)\"; echo \"\$OUT\""
judge Bash "$wt" deny "Nobody pushes to" \
    "git push origin main" "git push origin HEAD:main" "git push origin feat/x:refs/heads/main" "git push origin heads/main" "git push --all" \
    "git push origin :" "git -C $mainco push" "cd $mainco && git push -u origin HEAD" \
    "git push origin dev" "git push origin HEAD:dev" "git push origin feat/x:refs/heads/dev" "git push origin --delete dev"
judge Bash "$wt" silent "" \
    "git push" "git push -u origin feat/x" "git push -u origin HEAD 2>&1 | tail -3" "git push --follow-tags origin main:feat/x" \
    "git commit -m 'never git push --force origin main'" "git log --grep 'push --force'" \
    "git push -u origin chore/dev-branch" "git push origin chore/dev"
git -C "$root/wt" checkout -q -b dev
judge Bash "$wt" deny "Nobody pushes to" "git push" "git push -u origin HEAD"
git -C "$root/wt" checkout -q feat/x
git -C "$root/wt" branch -q -D dev
judge Bash "$wt" deny "past its hooks" "git commit --no-verify -m x" "git commit -nm x" "git add -A && git commit -am x -n" "git commit \"-n\" -m x" "git commit -m x \\<NL>-n" "git commit -asqvn -m x"
judge Bash "$wt" silent "" "git commit -m '-n and --no-verify are refused'" "git commit -mnotes" "git commit --amend --no-edit"
judge Bash "$mainco" deny "main checkout" \
    "git reset --hard" "git reset --hard origin/main" "git clean -fdx" "git checkout -- ." "git restore ." \
    "cd docs && git restore ." "(cd $wt && git status); git reset --hard" "cd $wt && git -C $mainco reset --hard" \
    "echo \"\$(git reset --hard)\""
judge Bash "$mainco" silent "" \
    "cd $wt && git reset --hard origin/main" "git -C $wt clean -fd" "(cd $wt; git checkout -- .)" \
    "git clean -nd" "git reset --soft HEAD" "git restore --staged ." "git checkout -- src/a.txt" "cd $root/other && git reset --hard"
judge Bash "$wt" deny "trading in" \
    "taskkill //IM quantick-app.exe //F" "pkill -f quantick" "kill \$(pgrep quantick)" "pgrep quantick | xargs kill -9" \
    "tasklist | tr -s ' ' | grep src/quantick/target | cut -d' ' -f2 | xargs kill" "PID=\"\$(pgrep quantick)\"; kill \"\$PID\"" \
    "powershell -NoProfile -Command \"Get-Process quantick* | Stop-Process\""
judge Bash "$wt" silent "" \
    "kill 4242" "kill \$!" "taskkill //PID 4242 //F" "kill 4242; pgrep quantick" "cd /c/src/quantick && kill 4242" \
    "grep -rn 'Stop-Process -Name quantick' docs" "sleep 9 & P=\$!; grep quantick log.txt; kill \$P" "cargo test -p quantick-trading kill"
judge Bash "$mainco" deny "private file" \
    "echo a >> cedro.txt" "rm -f cedro.txt" "mv C:/src/quantick/quantick-real.toml /tmp/x" "cp ../bak/cedro.txt ./cedro.txt" "sed -i s/a/b/ cedro.txt" \
    "cd $mainco<NL>rm cedro.txt" "f=cedro.txt; echo x > \$f" "cp ../bak/cedro.txt ." "rm \$(pwd)/cedro.txt" "echo x > \$(pwd)/cedro.txt" "f=\$(pwd)/cedro.txt; rm \$f" \
    "f=\"\$(git rev-parse --show-toplevel)/cedro.txt\"; sed -i s/a/b/ \"\$f\"" "find . -name cedro.txt -delete" \
    "python - <<'E'<NL>s=open('cedro.txt').read()<NL>open('cedro.txt','w').write(s)<NL>E" "python -c \"import os; os.remove('cedro.txt')\"" \
    "python -c \"Path('cedro.txt').write_text('x')\"" "rm cedro*" "git show HEAD:a > cedro.txt" "echo \"\$(rm cedro.txt)\"" "python -c \"open('cedro.txt', 'w')\""
judge Bash "$mainco" silent "" \
    "cat cedro.txt" "cp quantick-real.toml ../bak/quantick-real.toml" "python -c \"open('cedro.txt').read()\" > /tmp/out" "grep -n user cedro.txt 2>/dev/null | head -1" \
    "QUANTICK_CONFIG=$mainco/quantick-real.toml target/release/quantick-app > app.log 2>&1" "git commit -m 'rm cedro.txt is refused'" \
    "git commit -m 'docs: login -> cedro.txt'" "grep -o quantick-real.toml docs/a.md" "sed -n '/api-in/p' cedro.txt" \
    "python - <<'E'<NL>t=open('cedro.txt').read().replace('a','b')<NL>open('out.txt','w').write(t)<NL>E" "f=cedro.txt; head -1 \$f > /tmp/u" \
    "rm -f \$(ls logs/*.log)<NL>export QUANTICK_CONFIG=C:/src/quantick/quantick-real.toml<NL>./target/release/quantick-app.exe" \
    "rm -f \$(ls logs/*.log); python login.py cedro.txt" "sed -i s/a/b/ /tmp/t/quantick-real.toml"

judge PowerShell "$wt" deny "through the Bash tool" \
    "Set-Location $wt; gh pr merge 42 --auto --squash --match-head-commit $head_sha" "GH.exe pr merge 42" \
    "gh api -X PUT repos/o/r/pulls/1/merge" "git push -u origin feat/x" "& 'git' -C 'C:\\a b' push --force" \
    "Start-Process git -ArgumentList 'push','--force'" "git commit --no-verify -m x" "git commit -nF msg.txt" \
    "git commit -am \"fix(engine): a; b\" -n" "git -C \"\$(git rev-parse --show-toplevel)\" push --force" "git -C (Get-Location) push" \
    "git -C \${wt} push" "git reset --hard" "git clean -fd" "git checkout -- ." "git restore ."
judge PowerShell "$wt" silent "" \
    "git status; git log -n 5" "git commit -m 'fix(ui): a push button'; git log -n 3" "gh pr view 42 --json state" "gh pr checks 42 --watch" "gh pr create --fill" "gh pr ready 42" \
    "git stash push" "git checkout feat/x" "Get-ChildItem C:\\src\\quantick"
judge PowerShell "$wt" deny "trading in" \
    "# it's frozen<NL>Stop-Process -Name quantick* -Force" "Write-Host \"\$(Stop-Process -Name quantick-app)\"" "Stop-Process -Name quantick* -Force" "Get-Process quantick-app | Stop-Process" "(Get-Process quantick*).Kill()" \
    "\$p = Get-Process | Where-Object { \$_.Name -like 'quantick*' }; \$p | Stop-Process" "Stop-Process -Id (Get-Process quantick-app).Id" \
    "taskkill /IM quantick-app.exe /F" "\$n = 'quantick-app'; Stop-Process -Name \$n" \
    "Get-Process | Where-Object { \$_.Path -like 'C:\\src\\quantick\\*' } | Stop-Process" \
    "Get-CimInstance Win32_Process -Filter \"Name='quantick-app.exe'\" | Remove-CimInstance" "if (\$x) {# don't<NL>Stop-Process -Name quantick-app }" \
    "[System.Diagnostics.Process]::GetProcessesByName('quantick-app') | ForEach-Object { \$_.Kill() }"
judge PowerShell "$wt" silent "" \
    "Stop-Process -Id 4242 -Force; Get-Process quantick*" "Stop-Process -Id (Get-Content C:\\src\\quantick-worktrees\\a\\pid.txt)" \
    "\$p = Start-Process C:\\src\\quantick\\target\\debug\\quantick-app.exe -PassThru; Stop-Process -Id \$p.Id"
judge PowerShell "$mainco" deny "private file" \
    "\$x = 1<NL>Set-Content .\\cedro.txt x" "\$f = '.\\cedro.txt'; Remove-Item \$f" "Remove-Item (Join-Path \$root 'cedro.txt')" \
    "[IO.File]::AppendAllText((Join-Path \$root 'cedro.txt'), 'x')" "[IO.File]::Copy('C:\\tmp\\a', 'C:\\src\\quantick\\cedro.txt', \$true)" "[IO.File]::WriteAllText('C:\\src\\quantick\\cedro.txt', \$s)" "Remove-Item quantick-real.toml" "Copy-Item C:\\x quantick-real.toml -Force" "'a' > cedro.txt" "Write-Host \"\$(Clear-Content cedro.txt)\""
judge PowerShell "$mainco" silent "" \
    "\$l = Get-Content cedro.txt; Set-Content C:\\tmp\\login.txt \$l" "[IO.File]::Copy('cedro.txt', 'C:\\tmp\\a')" \
    "Remove-Item (Get-ChildItem *.log); \$env:QUANTICK_CONFIG = '.\\quantick-real.toml'; .\\quantick-app.exe" \
    "Get-Content .\\cedro.txt" "Copy-Item quantick-real.toml C:\\x" "if (-not (Test-Path .\\cedro.txt)) { Write-Host 'missing' }" \
    "Stop-Process -Id 4242; \$env:QUANTICK_CONFIG = Join-Path \$root 'quantick-real.toml'; Start-Process target\\release\\quantick-app.exe" \
    "git commit -m 'docs: describe cedro.txt'"
GUARDRAILS_UNDER_TEST="$GUARDRAILS"

# --- pr-gate ----------------------------------------------------------------
#
# Creating a PR and marking it ready are free; a merge is only head-pinned
# auto-merge.
for client in Bash exec_command; do
    for free in "cargo test --workspace" "gh pr create --fill" "gh pr create --draft --fill" \
        "gh pr ready 42" "gh pr ready" "gh pr ready 42 --undo" "cd $root/wt && gh pr ready 42" "gh pr create --draft --fill && gh pr ready"; do
        run "$client runs freely: $free" \
            pr-gate "$(json_bash "$root/wt" "$free" "$client")" silent
    done
done

run "an immediate main merge is refused" \
    pr-gate "$(json_bash "$root/wt" "gh pr merge 42 --squash")" deny "No agent merges by hand"
run "a cd prefix does not make an immediate main merge the agent's" \
    pr-gate "$(json_bash "$root/wt" "cd $root/wt && gh pr merge 42 --squash")" deny "No agent merges by hand"
run "a ready beside a merge is judged as the merge" \
    pr-gate "$(json_bash "$root/wt" "gh pr ready 42 && gh pr merge 42 --squash")" deny "No agent merges by hand"

# --- pr-gate: every spelling that runs the gated command --------------------
#
# A reached gate denies an unpinned merge. Each case is a way the shell runs
# `gh pr merge` that a split on `&&`, `||` and `;` alone did not see.
# `\n` is a JSON escape: the payload carries a newline.
for spelling in \
    "cat body.md | gh pr merge 42" \
    "echo hi\\ngh pr merge 42" \
    "bash -c 'gh pr merge 42'" \
    "sh -lc \\\"cd $root/wt && gh pr merge 42\\\"" \
    "bash -c \\\"sh -c 'gh pr merge 42'\\\"" \
    "env GH_TOKEN=x gh pr merge 42" \
    "GH_PROMPT_DISABLED=1 gh pr merge 42" \
    "eval 'gh pr merge 42'" \
    "/c/tools/GH.exe pr merge 42" \
    "gh\\tpr merge 42" \
    "{ gh pr merge 42; }" \
    "x=\$(gh pr merge 42)" \
    "echo \`gh pr merge 42\`" \
    "sleep 1 & gh pr merge 42" \
    "false || gh pr merge 42" \
    "! gh pr merge 42" \
    "if true; then gh pr merge 42; fi" \
    "for i in 1; do gh pr merge 42; done" \
    "while false; do :; done; until gh pr merge 42; do :; done" \
    "time -p gh pr merge 42" \
    "nohup gh pr merge 42" \
    "exec -a x gh pr merge 42" \
    "command -p gh pr merge 42" \
    "builtin gh pr merge 42" \
    "sudo -u me gh pr merge 42" \
    "env -i -u HOME gh pr merge 42" \
    "env -C /tmp gh pr merge 42" \
    "env -S 'gh pr merge 42'" \
    "timeout -s KILL 60 gh pr merge 42" \
    "nice -n 5 gh pr merge 42" \
    "stdbuf -o L gh pr merge 42" \
    "winpty gh pr merge 42" \
    "gh -R o/r pr merge 42" \
    "echo \$((1<<1))\\ngh pr merge 42" \
    "bash <<'EOF'\\ngh pr merge 42\\nEOF" \
    "source /dev/stdin <<'EOF'\\ngh pr merge 42\\nEOF"; do
    run "the gate sees: $spelling" \
        pr-gate "$(json_bash "$root/wt" "$spelling")" deny "No agent merges by hand"
done

# Quoted text and heredoc bodies are data: a commit message may name any
# command, on any line, apostrophes included.
for message in \
    "git commit -m 'first line\\ngh pr merge 42 is the user'\\\\''s'" \
    "git commit -F - <<'EOF'\\nfix: thing\\ngh pr merge 42\\nit's fine\\nEOF" \
    "git commit -m \\\"see \\\\\\\"gh pr create\\\\\\\" && gh pr ready\\\"" \
    "git commit -m \\\"use sh for hooks\\\" -F - <<'EOF'\\ngh pr merge 42\\nEOF" \
    "git commit -m \\\"\$(cat <<'EOF'\\nfix: one \\\" quote\\ngh pr merge 42\\nEOF\\n)\\\"" \
    "git commit -m \\\"shift a << b\\\" -m \\\"gh pr merge 42\\\""; do
    run "a commit message is not a statement: $message" \
        pr-gate "$(json_bash "$root/wt" "$message")" silent
done

# `gh api` reaches the merge endpoint with none of the flags the
# gate reads, so it never carries them. Reads stay ungated.
for api in \
    "gh api -X PUT repos/o/r/pulls/42/merge" \
    "gh api graphql -f query='mutation { enablePullRequestAutoMerge(input: {pullRequestId: 1}) { clientMutationId } }'" \
    "gh api graphql -f query='mutation { mergePullRequest(input: {pullRequestId: 1}) { clientMutationId } }'" \
    "gh api graphql -f query='mutation { enqueuePullRequest(input: {pullRequestId: 1}) { clientMutationId } }'" \
    "gh api graphql --input q.json" \
    "gh api graphql -F query=@merge.graphql" \
    "gh api -XPUT repos/o/r/pulls/42/merge" \
    "bash -c 'gh api -X PUT repos/o/r/pulls/42/merge'"; do
    run "gh api cannot ship a PR: $api" \
        pr-gate "$(json_bash "$root/wt" "$api")" deny "gh api"
done
for api in \
    "gh api repos/o/r/pulls/42" \
    "gh api repos/o/r/pulls/42 --jq .draft" \
    "gh api graphql -f query='mutation { markPullRequestReadyForReview(input: {pullRequestId: 1}) { clientMutationId } }'" \
    "gh api repos/o/r/pulls/42/merge" \
    "gh api repos/o/r/pulls/42/comments -f body=draft"; do
    run "gh api that ships nothing is not gated: $api" \
        pr-gate "$(json_bash "$root/wt" "$api")" silent
done

# The cases below are written as the shell reads them; `json_cmd` escapes
# them into the payload, so a quote or backslash in a case is the shell's.
json_cmd() {
    json_bash "$1" "$(printf '%s' "$2" |
        sed 's/\\/\\\\/g; s/"/\\"/g' |
        awk 'BEGIN { ORS = "" } { if (NR > 1) printf "\\n"; print }')"
}

# Spellings the shell runs as a merge that a word-level reading misses: a
# quoted heredoc delimiter, bare arithmetic, `$'...'`, a leading redirect, a
# function body, `coproc`, long wrapper options, `-c --`, shell option
# arguments, `env --split-string` and `cmd //c`. Each still reaches the
# main-merge refusal.
for spelling in \
    'cat <<\EOF
hi
EOF
gh pr merge 42 --admin' \
    'cat <<E"O"F
hi
EOF
gh pr merge 42' \
    '((a=1<<2))
gh pr merge 42 --admin' \
    "echo \$'it\\'s' ; gh pr merge 42 --admin" \
    '>/dev/null gh pr merge 42 --admin' \
    '2>&1 gh pr merge 42' \
    'function f { gh pr merge 42; }; f' \
    'coproc gh pr merge 42' \
    'env --unset FOO gh pr merge 42' \
    'env --chdir /tmp gh pr merge 42' \
    'timeout --signal KILL 5 gh pr merge 42' \
    "bash -c -- 'gh pr merge 42'" \
    "bash -O extglob -c 'gh pr merge 42'" \
    "env --split-string='gh pr merge 42'" \
    "cmd //c 'gh pr merge 42'" \
    "pwsh -Command 'gh pr merge 42'"; do
    run "the gate sees the merge in: $spelling" \
        pr-gate "$(json_cmd "$root/wt" "$spelling")" deny "No agent merges by hand"
done

# A `<<` that may be no heredoc hides no line: a shift, a here-string, a
# heredoc without its end line, or a shift whose operand is a later line.
for opener in 'git commit -m "$((1<<2))"' 'git commit -m "$(( 1 << 2 ))"' \
    'git commit -m "$(( (1) + (x << 2) ))"' '(( x << 2 ))' 'if (( x << 2 )); then :; fi' \
    'a[1<<2]=3' 'echo ${x:1<<2}' 'cat <<< hi' 'git commit -m "$(cat <<< hi)"' \
    "git commit -F - <<'EOF'
fix: thing" \
    'git commit -m "$(cat <<EOF
fix: thing
EOF)"' \
    "git commit -F - <<'EOF'
it's \"
EOF
git commit -m \"\$((1<<2))\""; do
    run "no line is skipped after: $opener" \
        pr-gate "$(json_cmd "$root/wt" "$opener
gh pr merge 7 --admin")" deny
done
run "a line that ends a false heredoc hides no merge" \
    pr-gate "$(json_cmd "$root/wt" 'git commit -m "$((1<<x))"
gh pr merge 7 --admin
x')" deny "No agent merges by hand"
run "a quote opened below a shift hides no merge" \
    pr-gate "$(json_cmd "$root/wt" 'git commit -m "$((1<<x))"
echo "
x
"; gh pr merge 7 --admin')" deny
for opener in 'git commit -m "$((1<<2))"' "git commit -m \"\$(let 'x=1<<2'; echo \$x)\""; do
    run "a shift hides no force-push: $opener" \
        pr-gate "$(json_cmd "$root/wt" "$opener
git push --force")" deny "No force-push"
done
shift_in_quotes="git commit -m \"\$(let 'x=1<<2')\""
for rest in '
echo ok; gh pr merge 7 --admin' "
git commit -m 'a b'
gh pr merge 7 --admin" "
git commit -m 'a b'
git push --force" "; git commit -m 'a b'; gh pr merge 7 --admin"; do
    run "a shift in single quotes hides nothing after it: $rest" \
        pr-gate "$(json_cmd "$root/wt" "$shift_in_quotes$rest")" deny
done
for end in "'EOF'" EOF; do
    run "a heredoc message ended by $end stays a message" \
        pr-gate "$(json_cmd "$root/wt" "git commit -F - <<$end
fix: don't merge
gh pr merge 7 --admin
EOF")" silent
done
run "a heredoc message after closed arithmetic stays a message" \
    pr-gate "$(json_cmd "$root/wt" "echo \$((1<<2)) \"\$((1+(2)))\" && git commit -F - <<'EOF'
fix: thing
gh pr merge 7 --admin
EOF")" silent

# Found by the independent test agent: gh takes flags between `pr` and its
# subcommand, and `xargs` hides the subcommand.
for spelling in 'gh pr -R o/r merge 42 --squash' 'gh pr --repo=o/r merge 42 --squash'; do
    run "flags before the subcommand: $spelling" \
        pr-gate "$(json_cmd "$root/wt" "$spelling")" deny "No agent merges by hand"
done
run "xargs hides the gh subcommand, so the gate asks" \
    pr-gate "$(json_cmd "$root/wt" 'echo merge 42 --squash | xargs gh pr')" ask "cannot tell"
run "xargs beside a gated statement is refused" \
    pr-gate "$(json_cmd "$root/wt" 'echo 42 | xargs -I{} gh pr merge {} --squash')" deny "Run the gated command alone"

# Second test-agent round: the denylists became allowlists. A gh group gh
# does not ship is an alias or extension and asks; ref and merge API writes ship.
run "a gh alias defined and run in one command asks" \
    pr-gate "$(json_cmd "$root/wt" "gh alias set mm 'pr merge' && gh mm 42")" ask "cannot tell"
run "a gh alias imported from a heredoc asks" \
    pr-gate "$(json_cmd "$root/wt" "gh alias import - <<'EOF'
mm: pr merge
EOF
gh mm 42")" ask "cannot tell"
run "gh with only its own flags stays silent" \
    pr-gate "$(json_cmd "$root/wt" 'gh --version')" silent
run "gh api with a quoted method still moves a branch" \
    pr-gate "$(json_cmd "$root/wt" "gh api -X 'DELETE' repos/o/r/git/refs/heads/main")" deny "gh api"
for api in \
    'gh api -X PATCH repos/o/r/git/refs/heads/main -f sha=abc' \
    'gh api repos/o/r/merges -f base=main -f head=x'; do
    run "gh api cannot move a branch: $api" \
        pr-gate "$(json_cmd "$root/wt" "$api")" deny "gh api"
done
# Third test-agent round: GraphQL and the contents API move branches too.
for api in \
    "gh api graphql -f query='mutation{mergeBranch(input:{base:\"main\"}){clientMutationId}}'" \
    "gh api graphql -f query='mutation{updateRefs(input:{refUpdates:[]}){clientMutationId}}'" \
    "gh api graphql -f query='mutation{createCommitOnBranch(input:{}){clientMutationId}}'" \
    "gh api -X PUT repos/o/r/contents/a.txt -f message=m -f content=YQ=="; do
    run "gh api cannot move a branch: $api" \
        pr-gate "$(json_cmd "$root/wt" "$api")" deny "gh api"
done
run "a GraphQL query stays ungated" \
    pr-gate "$(json_cmd "$root/wt" "gh api graphql -f query='query{viewer{login}}'")" silent
run "gh api reads a file" \
    pr-gate "$(json_cmd "$root/wt" 'gh api repos/o/r/contents/a.txt')" silent
run "gh api reads a ref" \
    pr-gate "$(json_cmd "$root/wt" 'gh api repos/o/r/git/refs/heads/main')" silent

for api in \
    "gh api graphql -f query='mutation{merge''PullRequest(input:{})}'" \
    'gh api graphql -f query="$(cat /tmp/m.graphql)"' \
    'gh api graphql -f query="$Q"' \
    "gh api /graphql -f query='mutation{mergePullRequest(input:{})}'" \
    "gh api https://api.github.com/graphql -f query='mutation{enqueuePullRequest(input:{})}'"; do
    run "gh api cannot ship a PR: $api" \
        pr-gate "$(json_cmd "$root/wt" "$api")" deny "gh api"
done

# Recognition is not proof: a gated spelling left in text the splitter did not
# read as a statement asks the user, and beside a gated statement it refuses.
# Text inside a `git` statement is a commit message and passes.
run "an unrecognised mention of a gated call asks" \
    pr-gate "$(json_cmd "$root/wt" 'echo "gh pr merge 42"')" ask "cannot tell"
run "an unrecognised gated call beside a gated statement is refused" \
    pr-gate "$(json_cmd "$root/wt" 'gh pr create --draft --fill; echo "gh pr merge 42"')" deny "Run the gated command alone"
for beside in 'gh pr new --fill && echo "gh pr merge 42"' \
    'gh pr create --title x --body "$(gh pr merge 42 --admin)"' \
    'gh pr create --title x --body "$(gh api -X PUT repos/o/r/pulls/42/merge)"' \
    'gh pr create --fill; git commit -m "`gh pr merge 42`"' \
    'gh pr ready 42; echo "gh pr merge 42"' 'gh pr ready 42; gh mm 42' \
    'gh pr ready "$(gh pr merge 42 --admin)"'; do
    run "a create or a ready carries no gated call: $beside" \
        pr-gate "$(json_cmd "$root/wt" "$beside")" deny "Run the gated command alone"
done
run "a create may read GitHub for its body" \
    pr-gate "$(json_cmd "$root/wt" 'gh pr create --title x --body "$(gh api repos/o/r/pulls/42)"')" silent
run "a PR body read from a heredoc is the PR's text" \
    pr-gate "$(json_cmd "$root/wt" "gh pr create --draft --body \"\$(cat <<'EOF'
Then gh pr merge 42.
EOF
)\"")" silent
run "a gh alias heredoc may be a program and is rescanned" \
    pr-gate "$(json_cmd "$root/wt" "gh alias set --shell ship - <<'EOF'
gh pr merge 42
EOF
gh ship")" ask "cannot tell"
run "a git statement's own text is a commit message" \
    pr-gate "$(json_cmd "$root/wt" 'git commit -m "mentions gh pr merge 42"')" silent

# An unpinned merge to main is refused before `gh` runs, so the hook's timeout
# cannot let it through: a `gh` that would hang, and the denial still names it.
GUARDRAILS_UNDER_TEST="$GUARDRAILS"
mkdir -p "$root/slowgh"
printf '#!/bin/sh\n: > "%s/gh-called"\nsleep 30\n' "$root" > "$root/slowgh/gh"
chmod +x "$root/slowgh/gh"
slow_path=$PATH
PATH="$root/slowgh:$PATH"
run "a main merge is refused before any gh call" \
    pr-gate "$(json_bash "$root/wt" "gh pr merge 42 --squash")" deny "No agent merges by hand"
PATH=$slow_path
if [ -e "$root/gh-called" ]; then
    printf 'FAIL the main-merge refusal ran gh first\n'
    failed=$((failed + 1))
else
    passed=$((passed + 1))
fi

# A `gh` that answers `pr view` from the fixture, sleeping first when the
# fixture holds `slow`.
mkdir -p "$root/bin" "$root/grant"
cat > "$root/bin/gh" <<'STUB'
#!/bin/sh
[ ! -f "${QUANTICK_GRANT_FIXTURE:?}/slow" ] || sleep 4
case "${1:-} ${2:-}" in
    'pr view') cat "$QUANTICK_GRANT_FIXTURE/identity" ;;
    *) exit 64 ;;
esac
STUB
chmod +x "$root/bin/gh"
grant_path=$PATH
PATH="$root/bin:$PATH"
export QUANTICK_GRANT_FIXTURE="$root/grant"

# --- pr-gate: auto-merge into dev or main -----------------------------------
#
# An agent enables auto-merge pinned to its reviewed HEAD, alone, on its own
# open PR; the ruleset's `ci-ok` holds it until CI is green. Into dev it runs,
# into main it asks the owner. Every other merge form stays refused.
main_tip=$(git -C "$root/wt" rev-parse origin/main)
main_identity() {
    printf '%s feat/x %s OPEN %s false\n' "$1" "$2" "$3" > "$root/grant/identity"
}
main_identity dev "$head_sha" false
for allowed in \
    "gh pr merge 42 --auto --merge --match-head-commit $head_sha" \
    "gh pr merge 42 --auto --squash --match-head-commit $head_sha" \
    "gh pr merge 42 --squash --match-head-commit '$head_sha' --auto" \
    "gh pr merge 42 --auto --squash --match-head-commit $head_sha 2>&1" \
    "gh pr merge 42 --auto --squash --match-head-commit $head_sha 2>&1 | tail -5" \
    "gh pr merge 42 --auto --squash --match-head-commit $head_sha | tail -n 20" \
    "cd $root/wt && gh pr merge 42 --auto --squash --match-head-commit $head_sha 2>&1 | tail" \
    "cd $root/wt && gh pr merge 42 --auto --merge --match-head-commit $head_sha"; do
    run "enables head-pinned auto-merge into dev: $allowed" \
        pr-gate "$(json_bash "$root/wt" "$allowed")" silent
done
for refused in \
    "gh pr merge 42 --merge --match-head-commit $head_sha" \
    "gh pr merge 42 --squash" \
    "gh pr merge 42 --auto --merge" \
    "gh pr merge 42 --auto --match-head-commit $head_sha" \
    "gh pr merge 42 --auto --rebase --match-head-commit $head_sha" \
    "gh pr merge 42 --auto --merge --match-head-commit $main_tip" \
    "gh pr merge 42 --auto --squash --squash --match-head-commit $head_sha" \
    "gh pr merge --auto --merge --match-head-commit $head_sha" \
    "gh pr merge 42 --admin --merge" \
    "gh pr merge 42 --auto --merge --match-head-commit $head_sha --admin" \
    "gh pr merge 42 --auto --merge --match-head-commit $head_sha --no-verify" \
    "gh pr merge 42 --auto --squash --match-head-commit \$(git rev-parse HEAD)" \
    "gh pr merge 42 --auto --squash --match-head-commit \`git rev-parse HEAD\`" \
    "gh pr merge 42 --auto --merge --match-head-commit $head_sha --repo o/r" \
    "gh pr -R o/r merge 42 --auto --merge --match-head-commit $head_sha" \
    "gh pr merge 42 --auto --merge --match-head-commit $head_sha && echo x" \
    "gh pr merge 42 --auto --merge --match-head-commit $head_sha; echo x" \
    "gh pr merge 42 --auto --merge --match-head-commit $head_sha | sh" \
    "gh pr merge 42 --auto --merge --match-head-commit $head_sha | tail -5; echo x" \
    "cd $root/wt && cd $root/wt && gh pr merge 42 --auto --merge --match-head-commit $head_sha"; do
    run "refuses the merge form: $refused" \
        pr-gate "$(json_bash "$root/wt" "$refused")" deny "No agent merges by hand"
done
# One line and one merge: nothing shares a command with the pinned form.
pinned="gh pr merge 42 --auto --squash --match-head-commit $head_sha"
in_wt="cd $root/wt && $pinned"
for refused in \
    "gh pr merge 42 --admin\\n$in_wt" \
    "gh pr merge 42 --admin\\r\\n$in_wt" \
    "gh pr merge 42 --admin\\n\\n  $in_wt" \
    "$in_wt\\ngh pr merge 42 --admin" \
    "$in_wt\\r\\ngh pr merge 42 --admin" \
    "$pinned\\ngh pr merge 42 --admin" \
    "$pinned\\n$in_wt" \
    "echo x\\n$in_wt" \
    "\\n$in_wt" \
    "$in_wt\\necho x" \
    "$in_wt\\n. /tmp/x" \
    "$in_wt \\\\\\n --admin" \
    "git commit -m \\\"a\\n$in_wt\\n\\\"; gh pr merge 42 --admin" \
    "git commit -m 'a\\n$in_wt\\n'; gh pr merge 42 --admin" \
    "gh pr merge 42 --admin --body 'a\\n$in_wt\\n'" \
    "gh pr merge 42 --admin <<'EOF'\\n$in_wt\\nEOF" \
    "bash <<'EOF'\\ngh pr merge 42 --admin\\n$in_wt\\nEOF" \
    "gh pr merge 42 --admin; $in_wt" \
    "gh pr merge 42 --admin && $in_wt" \
    "gh pr merge 42 --admin || $in_wt" \
    "gh pr merge 42 --admin | $in_wt" \
    "gh pr merge 42 --admin & $in_wt" \
    "$in_wt; gh pr merge 42 --admin" \
    "$in_wt && gh pr merge 42 --admin" \
    "$in_wt || gh pr merge 42 --admin" \
    "$in_wt | gh pr merge 42 --admin" \
    "$in_wt & gh pr merge 42 --admin" \
    "$in_wt --admin" \
    "$in_wt --disable-auto" \
    "cd \$(gh\${IFS}pr\${IFS}merge\${IFS}42) && $pinned" \
    "cd \`x\` && $pinned" \
    "cd <(x) && $pinned"; do
    run "refuses beside the pinned merge: $refused" \
        pr-gate "$(json_bash "$root/wt" "$refused")" deny "No agent merges by hand"
done
run "a commit message with a pinned merge on its own line stays a message" \
    pr-gate "$(json_bash "$root/wt" "git commit -F - <<'EOF'\\nfix: thing\\n$in_wt\\nEOF")" silent
run "a merge from a directory that is not there is refused" \
    pr-gate "$(json_bash "$root/none" "gh pr merge 42 --admin")" deny "No agent merges by hand"
pinned_merge="gh pr merge 42 --auto --squash --match-head-commit $head_sha"
main_identity main "$head_sha" false
run "asks the owner before auto-merge into main" \
    pr-gate "$(json_bash "$root/wt" "$pinned_merge")" ask "PR #42 would auto-merge into"
for MODE in default acceptEdits plan; do
    run "asks in $MODE mode" pr-gate "$(json_bash "$root/wt" "$pinned_merge")" ask
done
# Nobody to ask, or a host that runs the command on `ask`: refused.
for MODE in bypassPermissions dontAsk ""; do
    payload=$(json_bash "$root/wt" "$pinned_merge")
    # `json_bash` fills an empty mode in: take the field out.
    [ -n "$MODE" ] || payload=$(printf '%s' "$payload" | sed 's/"permission_mode":"auto",//')
    run "refuses into main in mode '$MODE'" pr-gate "$payload" deny "cannot ask the owner"
done
unset MODE
run "refuses into main under Codex" \
    pr-gate "$(json_bash "$root/wt" "$pinned_merge" | sed 's/^{/{"turn_id":"t1",/')" deny "cannot ask the owner"
unset CLAUDECODE
run "refuses into main outside Claude Code" \
    pr-gate "$(json_bash "$root/wt" "$pinned_merge")" deny "cannot ask the owner"
CLAUDECODE=1
export CLAUDECODE
CLAUDE_CODE_SESSION_ATTENDED=0
export CLAUDE_CODE_SESSION_ATTENDED
run "refuses into main in an unattended session" \
    pr-gate "$(json_bash "$root/wt" "$pinned_merge")" deny "cannot ask the owner"
unset CLAUDE_CODE_SESSION_ATTENDED
main_identity main "$head_sha" true
run "does not offer the owner a draft" pr-gate "$(json_bash "$root/wt" "$pinned_merge")" deny "Auto-merge names"

# An armed auto-merge follows its PR to a new base.
for moved in "gh pr edit 42 --base main" "gh pr edit 42 -B 'main'" "gh pr edit --base=main" "gh pr edit 42 -Bmain" \
    "gh -R o/r pr edit 42 --base main" "cd $root/wt && gh pr edit 42 --base \$BASE" \
    "gh api -X PATCH repos/o/r/pulls/42 -f base=main" "gh api repos/o/r/pulls/42 --field base=main" \
    "gh api -X PATCH repos/o/r/pulls/42 --input body.json" \
    "gh api -X PATCH repos/o/r/pulls/42 -fbase=main" "gh api -X PATCH repos/o/r/pulls/42 --field=base=main" \
    "gh api -X PATCH repos/o/r/pulls/42 --raw-field=base=main" "gh api -X PATCH repos/o/r/pulls/42 -F base=@f.txt"; do
    run "refuses moving a PR onto main: $moved" \
        pr-gate "$(json_cmd "$root/wt" "$moved")" deny "not moved onto"
done
run "refuses a GraphQL move of a PR's base" \
    pr-gate "$(json_cmd "$root/wt" "gh api graphql -f query='mutation{updatePullRequest(input:{baseRefName:\"main\"}){clientMutationId}}'")" deny "gh api"
for kept in "gh pr edit 42 --base dev" "gh pr edit 42 --title x" "gh api repos/o/r/pulls/42" \
    "gh api repos/o/r/pulls/42 --jq .base.ref" "gh api -X PATCH repos/o/r/pulls/42 -f base=dev" \
    "gh api repos/o/r/pulls -f base=main -f head=x -f title=t"; do
    run "leaves alone: $kept" pr-gate "$(json_cmd "$root/wt" "$kept")" silent
done
run "refuses moving a base in PowerShell" \
    pr-gate "$(json_bash "$root/wt" "gh pr edit 42 --base main" PowerShell)" deny "through the Bash tool"

# Stopping a merge is free, alone.
for stop in "gh pr merge 42 --disable-auto" "cd $root/wt && gh pr merge 42 --disable-auto 2>&1 | tail -3"; do
    run "stops an auto-merge: $stop" pr-gate "$(json_bash "$root/wt" "$stop")" silent
done
for refused in "gh pr merge --disable-auto" "gh pr merge 42 --disable-auto --admin" \
    "gh pr merge 42 --disable-auto --squash" "gh pr merge 42 --disable-auto; gh pr merge 42 --admin" \
    "gh pr merge 42 --disable-auto\\ngh pr merge 42 --admin"; do
    run "refuses beside --disable-auto: $refused" \
        pr-gate "$(json_bash "$root/wt" "$refused")" deny "No agent merges by hand"
done

main_identity feature/demo "$head_sha" false
run "auto-merge refuses a PR into another base" \
    pr-gate "$(json_bash "$root/wt" "gh pr merge 42 --auto --merge --match-head-commit $head_sha")" deny "Auto-merge names"
main_identity dev "$main_tip" false
run "auto-merge refuses a PR at another head" \
    pr-gate "$(json_bash "$root/wt" "gh pr merge 42 --auto --merge --match-head-commit $head_sha")" deny "Auto-merge names"
main_identity dev "$head_sha" true
run "auto-merge refuses a draft PR" \
    pr-gate "$(json_bash "$root/wt" "gh pr merge 42 --auto --merge --match-head-commit $head_sha")" deny "Auto-merge names"
printf 'dev feat/x %s OPEN false true\n' "$head_sha" > "$root/grant/identity"
run "auto-merge refuses a PR from a fork" \
    pr-gate "$(json_bash "$root/wt" "gh pr merge 42 --auto --merge --match-head-commit $head_sha")" deny "Auto-merge names"
main_identity dev "$head_sha" false

# The payload's cwd is the session's; a leading `cd` names the directory the
# gate judges.
run "a leading cd sends the gate to the worktree" \
    pr-gate "$(json_bash "$root/mainco" "cd $root/wt && gh pr merge 42 --auto --merge --match-head-commit $head_sha")" silent
run "without a cd the gate judges the session cwd" \
    pr-gate "$(json_bash "$root/mainco" "gh pr merge 42 --auto --merge --match-head-commit $head_sha")" deny "No agent merges by hand"

# The harness lets a command through when a hook outlives its timeout, so a
# deep check past the gate's own deadline is refused, never passed.
: > "$root/grant/slow"
QUANTICK_GATE_DEADLINE=1
run "a deep check past its deadline is refused" \
    pr-gate "$(json_bash "$root/wt" "gh pr merge 42 --auto --merge --match-head-commit $head_sha")" deny "Retry it"
QUANTICK_GATE_DEADLINE=50
rm -f "$root/grant/slow"
unset QUANTICK_GRANT_FIXTURE
PATH=$grant_path

# Only `gh pr` or `gh api` reach the deep check; a quote or `$` alone does not.
run "a command naming no gh pr or gh api exits early" \
    pr-gate "$(json_bash "$root/wt" "echo \\\"\$HOME\\\" 'x' | grep -c review")" silent

# The blocks below read the repository the script sits in, not a fixture.
repo_root=$(CDPATH='' cd -- "$script_dir/../.." && pwd)

# --- full_ci.sh and ci.yml must name the same jobs --------------------------
#
# full_ci.sh requires check runs by job name, and ci.yml gives those names.
# Rename a job on one side only and `ci-ok` waits for a check that can never
# exist.
workflow="$repo_root/.github/workflows/ci.yml"
full_ci_checks=$(sed -n "s/^FULL_CI_CHECKS='\([^']*\)'.*/\1/p" "$script_dir/full_ci.sh")
if [ -z "$full_ci_checks" ]; then
    printf 'FAIL full_ci.sh declares no FULL_CI_CHECKS\n'
    failed=$((failed + 1))
fi
for check in $full_ci_checks; do
    if grep -q "^  $check:\$" "$workflow"; then
        passed=$((passed + 1))
    else
        printf 'FAIL full_ci.sh requires check %s, which ci.yml defines no job for\n' "$check"
        failed=$((failed + 1))
    fi
done
# --- Claude and Codex must expose the same repository workflows ------------

skill_parity() {
    parity_root=$1
    [ -d "$parity_root/.claude/skills" ] || return 1
    [ -d "$parity_root/.agents/skills" ] || return 1

    claude_skills=$(
        for skill_file in "$parity_root"/.claude/skills/*/SKILL.md; do
            [ -f "$skill_file" ] || continue
            basename "$(dirname "$skill_file")"
        done | sort
    )
    codex_skills=$(
        for skill_file in "$parity_root"/.agents/skills/*/SKILL.md; do
            [ -f "$skill_file" ] || continue
            basename "$(dirname "$skill_file")"
        done | sort
    )
    [ "$claude_skills" = "$codex_skills" ] || return 1

    for skill in $claude_skills; do
        adapter="$parity_root/.agents/skills/$skill/SKILL.md"
        grep -qF -- "../../../.claude/skills/$skill/SKILL.md" "$adapter" || return 1
        grep -qF -- "../../references/codex-compatibility.md" "$adapter" || return 1
        grep -qE -- "^name:[[:space:]]*$skill$" "$adapter" || return 1
    done
}

if skill_parity "$repo_root"; then
    passed=$((passed + 1))
else
    printf 'FAIL .claude/skills and .agents/skills do not expose the same canonical workflows\n'
    failed=$((failed + 1))
fi

# Pin the failure direction too. A comparison that accidentally ignored one
# tree would report the real repository green and this deliberately incomplete
# fixture green as well.
parity_fixture="$root/parity"
mkdir -p "$parity_fixture/.claude/skills/one" \
    "$parity_fixture/.agents/skills/one" \
    "$parity_fixture/.agents/references"
printf '%s\n' '---' 'name: one' 'description: fixture' '---' \
    > "$parity_fixture/.claude/skills/one/SKILL.md"
printf '%s\n' '---' 'name: one' 'description: fixture' '---' \
    '../../../.claude/skills/one/SKILL.md' \
    '../../references/codex-compatibility.md' \
    > "$parity_fixture/.agents/skills/one/SKILL.md"
if skill_parity "$parity_fixture"; then
    passed=$((passed + 1))
else
    printf 'FAIL the complete skill-parity fixture was rejected\n'
    failed=$((failed + 1))
fi
mkdir -p "$parity_fixture/.claude/skills/two"
printf '%s\n' '---' 'name: two' 'description: missing from Codex' '---' \
    > "$parity_fixture/.claude/skills/two/SKILL.md"
if skill_parity "$parity_fixture"; then
    printf 'FAIL skill parity accepted a Claude workflow with no Codex adapter\n'
    failed=$((failed + 1))
else
    passed=$((passed + 1))
fi

# A rule guards only the tools its matcher names.
if tr -d '\n' < "$repo_root/.claude/settings.json" | grep -q '"matcher": "Bash|PowerShell",[^]]*pr-gate'; then
    passed=$((passed + 1))
else
    printf 'FAIL .claude/settings.json does not run pr-gate for both shells\n'
    failed=$((failed + 1))
fi

# The lifecycle configuration must keep delegating every mode to the one
# canonical script. The hook runner validates the JSON when the project layer
# is trusted; this test owns the repository-specific agreement.
codex_hooks="$repo_root/.codex/hooks.json"
if [ ! -f "$codex_hooks" ]; then
    printf 'FAIL .codex/hooks.json does not exist\n'
    failed=$((failed + 1))
else
    validate_json() {
        if command -v python3 >/dev/null 2>&1 && python3 --version >/dev/null 2>&1; then
            python3 -m json.tool "$1" >/dev/null
        elif command -v python >/dev/null 2>&1 && python --version >/dev/null 2>&1; then
            python -m json.tool "$1" >/dev/null
        elif command -v py >/dev/null 2>&1 && py -3 --version >/dev/null 2>&1; then
            py -3 -m json.tool "$1" >/dev/null
        else
            return 2
        fi
    }
    validate_json "$codex_hooks"
    json_status=$?
    case "$json_status" in
        0) passed=$((passed + 1)) ;;
        2) ;;
        *)
            printf 'FAIL .codex/hooks.json is not valid JSON\n'
            failed=$((failed + 1))
            ;;
    esac

    # One per Codex hook: worktree-guard, pr-gate.
    codex_hook_count=2
    windows_commands=$(grep -c -- '"commandWindows"' "$codex_hooks")
    if [ "$windows_commands" -eq "$codex_hook_count" ]; then
        passed=$((passed + 1))
    else
        printf 'FAIL Codex hooks define %s Windows commands, expected %s\n' "$windows_commands" "$codex_hook_count"
        failed=$((failed + 1))
    fi

    # Codex already runs `commandWindows` in PowerShell. A nested
    # `powershell.exe -Command "..."` has its `$` variables expanded empty by
    # the outer shell, so every hook exits 0 and the gate silently fails open.
    # Each command must also hand the guardrail's exit code back.
    nested_shells=$(grep -c -- '"commandWindows": "powershell' "$codex_hooks")
    forwarded_exits=$(grep -c -- '"commandWindows": .*exit \$LASTEXITCODE",' "$codex_hooks")
    if [ "$nested_shells" -eq 0 ] && [ "$forwarded_exits" -eq "$codex_hook_count" ]; then
        passed=$((passed + 1))
    else
        printf 'FAIL Codex Windows hooks nest PowerShell (%s) or drop the exit code (%s of %s forward it)\n' "$nested_shells" "$forwarded_exits" "$codex_hook_count"
        failed=$((failed + 1))
    fi

    for mode in worktree-guard pr-gate; do
        if grep -qF -- '.claude/hooks/guardrails.sh' "$codex_hooks" &&
            grep -qF -- "$mode" "$codex_hooks"; then
            passed=$((passed + 1))
        else
            printf 'FAIL Codex hooks do not delegate %s to guardrails.sh\n' "$mode"
            failed=$((failed + 1))
        fi
    done
fi

# --- full_ci.sh: the verdict itself ------------------------------------------
#
# These cases run the real script against a
# fake `gh` that answers the check-runs query with what the script's own jq
# filter would print for the check named in the URL. The filter itself was
# checked against GitHub when it was written: it keeps GitHub Actions runs,
# drops skipped ones and takes the newest.
full_ci_root="$root/full-ci"
mkdir -p "$full_ci_root/bin"
# The stub answers whatever check name the URL asks for, from a fixture file
# of that name. It used to answer `ci` and `windows` by name and exit 64 for
# anything else, which meant splitting the verification across more jobs turned
# every case here into "GitHub could not list" — a suite failing for a reason
# having nothing to do with what it grades. The names come from full_ci.sh now,
# the same place the script itself reads them.
cat > "$full_ci_root/bin/gh" <<'STUB'
#!/bin/sh
fixture=${QUANTICK_FULL_CI_FIXTURE:?}
[ "${1:-}" = api ] || exit 64
check=${2##*check_name=}
check=${check%%&*}
[ -f "$fixture/$check" ] || exit 64
# The filter is applied by the real gh; keep it so a case can read it.
printf '%s\n' "$@" > "$fixture/last-args"
answer=$(cat "$fixture/$check")
case "$answer" in
    unknown-commit) echo 'gh: No commit found for SHA: 0 (HTTP 422)' >&2; exit 1 ;;
    offline) echo 'gh: connection refused' >&2; exit 1 ;;
esac
printf '%s\n' "$answer"
STUB
chmod +x "$full_ci_root/bin/gh"
# No `rust-skip` run unless a case says so: the gate built Rust.
printf 'missing\n' > "$full_ci_root/rust-skip"

# Every job green unless a case says otherwise: the cases below are about the
# Linux verdict and the Windows verdict, and none of them should have to name
# each harness job to say "and the rest passed".
full_ci_case() {
    for full_ci_check in $full_ci_checks; do
        printf 'completed:success\n' > "$full_ci_root/$full_ci_check"
    done
    # The latest gate belongs to run 41; a case's rust-skip names its own run.
    printf 'completed:success 41\n' > "$full_ci_root/gate"
    printf '%s\n' "$2" > "$full_ci_root/ci"
    printf '%s\n' "$3" > "$full_ci_root/windows"
    full_ci_out=$(QUANTICK_FULL_CI_FOR_REUSE="${full_ci_reuse:-}" QUANTICK_FULL_CI_FIXTURE="$full_ci_root" \
        PATH="$full_ci_root/bin:$PATH" sh "$script_dir/full_ci.sh" verify "$root/wt" 2>&1)
    full_ci_status=$?
    if [ "$full_ci_status" -eq "$4" ]; then
        case "$full_ci_out" in
            *"$5"*) passed=$((passed + 1)); return ;;
        esac
    fi
    printf 'FAIL full_ci.sh %s: expected exit %s with "%s", got %s: %s\n' \
        "$1" "$4" "$5" "$full_ci_status" "$full_ci_out"
    failed=$((failed + 1))
}

full_ci_case "both green" completed:success completed:success 0 ""
full_ci_case "only skipped runs are no full CI" missing completed:success 1 "No ci run has a verdict"
full_ci_case "a red windows fails" completed:success completed:failure 1 "windows run at"
full_ci_case "a running ci is not green" in_progress:none completed:success 1 "still in_progress"
full_ci_case "an unpushed head has no CI" unknown-commit completed:success 1 "is not on GitHub"
full_ci_case "an unreachable GitHub is unknown, not red" offline completed:success 2 "could not list"
full_ci_case "an unreadable answer is unknown" "" completed:success 2 "unreadable"

# Every name in FULL_CI_CHECKS is required, not only the two platforms the
# cases above vary. Redden each one in turn: a name that can go red without
# this loop going red is a name the gate does not really require.
for full_ci_check in $full_ci_checks; do
    for full_ci_other in $full_ci_checks; do
        printf 'completed:success\n' > "$full_ci_root/$full_ci_other"
    done
    printf 'completed:failure\n' > "$full_ci_root/$full_ci_check"
    full_ci_out=$(QUANTICK_FULL_CI_FIXTURE="$full_ci_root" PATH="$full_ci_root/bin:$PATH" \
        sh "$script_dir/full_ci.sh" verify "$root/wt" 2>&1)
    full_ci_status=$?
    case "$full_ci_status:$full_ci_out" in
        1:*"$full_ci_check run at"*) passed=$((passed + 1)) ;;
        *)
            printf 'FAIL full_ci.sh a red %s fails: got %s: %s\n' \
                "$full_ci_check" "$full_ci_status" "$full_ci_out"
            failed=$((failed + 1))
            ;;
    esac
done

# A green `rust-skip` is the gate saying the head needs no Rust build. It lets
# a job after `gate` have no verdict, or an older run's cancelled one, and
# excuses nothing else.
printf 'completed:success 41\n' > "$full_ci_root/rust-skip"
full_ci_case "rust-skip lets skipped jobs pass" missing missing 0 ""
full_ci_case "rust-skip does not excuse a red job" missing "completed:failure 40" 1 "windows run at"
full_ci_case "rust-skip does not excuse a running job" "in_progress:none 40" missing 1 "still in_progress"
# A run superseded at this head leaves cancelled jobs a prose run never
# replaces (its own are skipped); they are no verdict either way.
full_ci_case "rust-skip excuses an older run's cancelled job" "completed:cancelled 40" missing 0 ""
full_ci_case "rust-skip does not excuse its own run's cancelled job" "completed:cancelled 41" missing 1 "concluded cancelled"
printf 'missing\n' > "$full_ci_root/rust-skip"
full_ci_case "an older cancelled job without rust-skip stays red" "completed:cancelled 40" completed:success 1 "concluded cancelled"
printf 'completed:success 41\n' > "$full_ci_root/rust-skip"
full_ci_case "reset" completed:success completed:success 0 ""
printf 'missing\n' > "$full_ci_root/gate"
full_ci_out=$(QUANTICK_FULL_CI_FIXTURE="$full_ci_root" PATH="$full_ci_root/bin:$PATH" \
    sh "$script_dir/full_ci.sh" verify "$root/wt" 2>&1)
case "$?:$full_ci_out" in
    1:*"No gate run has a verdict"*) passed=$((passed + 1)) ;;
    *) printf 'FAIL full_ci.sh rust-skip excused a missing gate: %s\n' "$full_ci_out"; failed=$((failed + 1)) ;;
esac
for full_ci_rust_skip in missing "completed:failure 41" "in_progress:none 41"; do
    printf '%s\n' "$full_ci_rust_skip" > "$full_ci_root/rust-skip"
    full_ci_case "a $full_ci_rust_skip rust-skip excuses nothing" missing completed:success 1 "No ci run has a verdict"
done
# Only the latest gate's own run may excuse: an older prose run's rust-skip
# says nothing about a newer run that built Rust for a new base. A run id
# GitHub did not give never matches, not even another missing one.
for full_ci_rust_skip in "completed:success 40" "completed:success"; do
    printf '%s\n' "$full_ci_rust_skip" > "$full_ci_root/rust-skip"
    full_ci_case "a rust-skip from run '$full_ci_rust_skip' excuses nothing" missing completed:success 1 "No ci run has a verdict"
done
printf 'completed:success 41\n' > "$full_ci_root/rust-skip"

# The gate's reuse question takes no excuse: only real green runs are reused.
full_ci_reuse=1
full_ci_case "a reuse read takes no rust-skip excuse" missing completed:success 1 "No ci run has a verdict"
full_ci_case "a reuse read passes on real green runs" completed:success completed:success 0 ""
full_ci_reuse=''
printf 'missing\n' > "$full_ci_root/rust-skip"

# Reuse reads drop queued and running runs in the filter itself.
full_ci_completed() {
    QUANTICK_FULL_CI_FOR_REUSE=$1 QUANTICK_FULL_CI_FIXTURE="$full_ci_root" \
        PATH="$full_ci_root/bin:$PATH" sh "$script_dir/full_ci.sh" verify "$root/wt" >/dev/null 2>&1
    grep -c '.status == "completed"' "$full_ci_root/last-args"
}
full_ci_case "reset" completed:success completed:success 0 ""
if [ "$(full_ci_completed 1)" = 1 ] && [ "$(full_ci_completed '')" = 0 ]; then
    passed=$((passed + 1))
else
    printf 'FAIL full_ci.sh QUANTICK_FULL_CI_FOR_REUSE does not filter on status\n'
    failed=$((failed + 1))
fi

printf '\n%s passed, %s failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
