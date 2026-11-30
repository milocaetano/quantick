#!/bin/sh
# Hermetic mission-base boundary tests. No real GitHub mutation or credentials.
set -eu
script_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
helper="$script_dir/mission_base.sh"
temp_parent=$(CDPATH='' cd -- "${TMPDIR:-/tmp}" && pwd)
fixture=$(mktemp -d "$temp_parent/quantick-mission-base.XXXXXX")
cleanup() {
    case "$fixture" in "$temp_parent"/quantick-mission-base.*)
        [ -f "$fixture/fixture-owner" ] && rm -rf "$fixture" ;;
    esac
}
trap cleanup EXIT
touch "$fixture/fixture-owner"
mkdir -p "$fixture/repo" "$fixture/bin" "$fixture/hooks"
git init -q -b main "$fixture/repo"
git -C "$fixture/repo" config user.name fixture
git -C "$fixture/repo" config user.email fixture@example.invalid
git -C "$fixture/repo" config core.autocrlf false
printf 'base\n' > "$fixture/repo/data"
git -C "$fixture/repo" add data
git -C "$fixture/repo" commit -qm baseline
base=$(git -C "$fixture/repo" rev-parse HEAD)
git -C "$fixture/repo" update-ref refs/remotes/origin/main "$base"
git -C "$fixture/repo" update-ref refs/remotes/origin/feature/test "$base"
git -C "$fixture/repo" checkout -qb feat/child
printf 'child\n' >> "$fixture/repo/data"
git -C "$fixture/repo" commit -qam child
head=$(git -C "$fixture/repo" rev-parse HEAD)
git_dir=$(git -C "$fixture/repo" rev-parse --absolute-git-dir)
cp "$script_dir/guardrails.sh" "$helper" "$fixture/hooks/"
# Full CI at the exact head is pr-gate's own requirement, covered by
# guardrails_test.sh; here it is green so the mission-base boundaries are isolated.
cat > "$fixture/hooks/full_ci.sh" <<'STUB'
#!/bin/sh
exit 0
STUB
cat > "$fixture/bin/gh" <<'STUB'
#!/bin/sh
case "$1 $2" in
    'pr view') cat "$(dirname "$0")/identity" ;;
    'pr checks') cat "$(dirname "$0")/checks" ;;
    *) exit 1 ;;
esac
STUB
chmod +x "$fixture/bin/gh"
PATH="$fixture/bin:$PATH"
export PATH
passed=0
context() {
    printf 'feat/child origin/feature/test https://github.com/owner/repo/issues/1 %s\n' "$1" > "$git_dir/mission-base"
}
identity() {
    printf '%s feat/child %s OPEN false false %s CLEAN\n' "$1" "$2" "$3" > "$fixture/bin/identity"
}
allow() {
    description=$1; shift
    if "$@" > "$fixture/output" 2>&1; then passed=$((passed + 1));
    else printf 'FAIL %s\n' "$description"; cat "$fixture/output"; exit 1; fi
}
reject() {
    description=$1; shift
    if "$@" > "$fixture/output" 2>&1; then printf 'FAIL %s unexpectedly passed\n' "$description"; exit 1;
    else passed=$((passed + 1)); fi
}
gate() {
    payload=$(printf '{"tool_name":"%s","cwd":"%s","tool_input":{"command":"%s"}}' "$1" "$fixture/repo" "$2")
    output=$(printf '%s' "$payload" | sh "$fixture/hooks/guardrails.sh" pr-gate)
    case "$3" in
        allow) [ -z "$output" ] ;;
        deny) printf '%s' "$output" | grep -q '"permissionDecision":"deny"' ;;
    esac || return 1
    if [ -n "${4:-}" ]; then printf '%s' "$output" | grep -qF -- "$4"; fi
}
# The one review every branch owes, recorded at the current /feature child key.
stamp() {
    sh "$helper" key "$fixture/repo" > "$git_dir/code-review-ok"
}

allow 'default base remains main' test "$(sh "$helper" base "$fixture/repo")" = origin/main
reject 'no agent merges main by hand' sh "$helper" check-pr "$fixture/repo" 42 merge
identity main "$head" "$head"
allow 'main auto-merge names its own open PR, whatever main tip' sh "$helper" check-pr "$fixture/repo" 42 auto-merge
printf 'main feat/child %s OPEN true false %s CLEAN\n' "$head" "$base" > "$fixture/bin/identity"
reject 'main auto-merge refuses a draft PR' sh "$helper" check-pr "$fixture/repo" 42 auto-merge
identity feature/test "$head" "$base"
reject 'main auto-merge refuses a PR into another base' sh "$helper" check-pr "$fixture/repo" 42 auto-merge
identity main "$base" "$base"
reject 'main auto-merge refuses another head' sh "$helper" check-pr "$fixture/repo" 42 auto-merge
context none
identity feature/test "$head" "$base"
printf 'pass\npass\n' > "$fixture/bin/checks"
allow 'feature child ready does not require merge authority' sh "$helper" check-pr "$fixture/repo" 42 ready
reject 'missing feature merge grant' sh "$helper" check-pr "$fixture/repo" 42 merge
context https://github.com/owner/repo/issues/1#issuecomment-2
allow 'authorized feature child merge with green CI' sh "$helper" check-pr "$fixture/repo" 42 merge
reject 'auto-merge is for main only' sh "$helper" check-pr "$fixture/repo" 42 auto-merge
identity main "$head" "$base"
reject 'retargeted PR cannot borrow feature authorization' sh "$helper" check-pr "$fixture/repo" 42 merge
identity feature/test "$base" "$base"
reject 'another head cannot borrow review' sh "$helper" check-pr "$fixture/repo" 42 merge
identity feature/test "$head" "$head"
reject 'remote base advance requires refresh' sh "$helper" check-pr "$fixture/repo" 42 merge
identity feature/test "$head" "$base"
printf 'pending\n' > "$fixture/bin/checks"
reject 'pending CI blocks merge' sh "$helper" check-pr "$fixture/repo" 42 merge
: > "$fixture/bin/checks"
reject 'absent CI is not green' sh "$helper" check-pr "$fixture/repo" 42 merge
printf 'pass\nfail\n' > "$fixture/bin/checks"
reject 'a failed check blocks merge' sh "$helper" check-pr "$fixture/repo" 42 merge
# The draft-only fast job is skipped on every ready head; skipped is no verdict.
printf 'pass\nskipping\n' > "$fixture/bin/checks"
allow 'a skipped fast job does not block merge' sh "$helper" check-pr "$fixture/repo" 42 merge
printf 'pass\n' > "$fixture/bin/checks"
old_key=$(sh "$helper" key "$fixture/repo")
old_diff=$(git -C "$fixture/repo" diff origin/feature/test...HEAD)
base_tree=$(git -C "$fixture/repo" rev-parse "$base^{tree}")
advanced=$(printf 'independent base advance\n' | git -C "$fixture/repo" commit-tree "$base_tree" -p "$base")
git -C "$fixture/repo" update-ref refs/remotes/origin/feature/test "$advanced"
new_key=$(sh "$helper" key "$fixture/repo")
allow 'fixture advances base without changing task diff' test "$old_diff" = "$(git -C "$fixture/repo" diff origin/feature/test...HEAD)"
allow 'feature base advancement stales key' test "$old_key" != "$new_key"
git -C "$fixture/repo" update-ref refs/remotes/origin/feature/test "$base"
printf 'feat/other origin/feature/test https://github.com/owner/repo/issues/1 none\n' > "$git_dir/mission-base"
reject 'context from another branch cannot be reused' sh "$helper" base "$fixture/repo"
context https://github.com/owner/repo/issues/1#issuecomment-2
stamp

# The clients share the policy; their tool names do not change its decision.
for client in Bash exec_command; do
    rm "$git_dir/code-review-ok"
    for action in ready merge; do
        allow "$client feature child $action denies a missing code-review" gate "$client" "gh pr $action 42" deny code-review-ok
    done
    # The /feature child key binds the target tip: the same diff reviewed against an
    # older tip is stale.
    printf '%s\n' "$old_key" > "$git_dir/code-review-ok"
    git -C "$fixture/repo" update-ref refs/remotes/origin/feature/test "$advanced"
    identity feature/test "$head" "$advanced"
    allow "$client base tip stales the code-review" gate "$client" 'gh pr ready 42' deny code-review-ok
    allow "$client base tip also blocks the feature merge" gate "$client" "gh pr merge 42 --merge --match-head-commit $head" deny code-review-ok
    git -C "$fixture/repo" update-ref refs/remotes/origin/feature/test "$base"
    identity feature/test "$head" "$base"
    stamp
    git -C "$fixture/repo" update-ref refs/remotes/origin/feature/other "$base"
    printf 'feat/child origin/feature/other https://github.com/owner/repo/issues/1 https://github.com/owner/repo/issues/1#issuecomment-2\n' > "$git_dir/mission-base"
    identity feature/other "$head" "$base"
    allow "$client equivalent base ref stales the code-review" gate "$client" 'gh pr ready 42' deny code-review-ok
    allow "$client changed target also blocks the feature merge" gate "$client" "gh pr merge 42 --merge --match-head-commit $head" deny code-review-ok
    context https://github.com/owner/repo/issues/1#issuecomment-2
    identity feature/test "$head" "$base"
    stamp
    allow "$client feature child merge" gate "$client" "gh pr merge 42 --merge --match-head-commit $head" allow
    context none
    allow "$client a current code-review cannot supply feature merge authority" gate "$client" "gh pr merge 42 --merge --match-head-commit $head" deny 'authorization or CI'
    context https://github.com/owner/repo/issues/1#issuecomment-2
    printf 'pending\n' > "$fixture/bin/checks"
    allow "$client a current code-review cannot replace green CI" gate "$client" "gh pr merge 42 --merge --match-head-commit $head" deny 'authorization or CI'
    printf 'pass\n' > "$fixture/bin/checks"
    allow "$client auto-merge denied" gate "$client" "gh pr merge 42 --auto" deny
    allow "$client head-pinned auto-merge into a feature branch denied" gate "$client" "gh pr merge 42 --auto --merge --match-head-commit $head" deny
    allow "$client admin override denied" gate "$client" "gh pr merge 42 --admin" deny
    allow "$client alternate repository denied" gate "$client" "gh pr merge 42 --merge --match-head-commit $head --repo other/repo" deny
    allow "$client compound merges denied" gate "$client" "gh pr merge 42 --merge --match-head-commit $head && gh pr merge 99 --merge" deny
    allow "$client retarget before merge denied" gate "$client" "gh pr edit 42 --base main && gh pr merge 42 --merge --match-head-commit $head" deny
    allow "$client ready cannot borrow another repository" gate "$client" 'gh pr ready 42 --repo other/repo' deny
    allow "$client feature child ready accepts exact target" gate "$client" 'gh pr ready 42' allow
    # The agent's Bash tool resets its working directory between calls, so the
    # pinned statement reaches the task worktree only behind a single
    # `cd <dir> &&`. One prefix is accepted; anything beside the statement is
    # not, because a second statement would share the first's authorization.
    allow "$client cd-prefixed feature merge" \
        gate "$client" "cd $fixture/repo && gh pr merge 42 --merge --match-head-commit $head" allow
    allow "$client cd-prefixed feature ready" \
        gate "$client" "cd $fixture/repo && gh pr ready 42" allow
    allow "$client cd-prefixed merge cannot carry a second statement" \
        gate "$client" "cd $fixture/repo && gh pr merge 42 --merge --match-head-commit $head && echo x" deny
    allow "$client only one cd prefix is stripped" \
        gate "$client" "cd $fixture/hooks && cd $fixture/repo && gh pr merge 42 --merge --match-head-commit $head" deny
    allow "$client a cd prefix on a semicolon is not the accepted form" \
        gate "$client" "cd $fixture/repo ; gh pr merge 42 --merge --match-head-commit $head" deny
    allow "$client cd-prefixed ready cannot carry a second statement" \
        gate "$client" "cd $fixture/repo && gh pr ready 42 && gh pr merge 99 --merge" deny
    allow "$client a cd prefix does not excuse an alternate repository" \
        gate "$client" "cd $fixture/repo && gh pr merge 42 --merge --match-head-commit $head --repo other/repo" deny
    allow "$client a cd prefix does not excuse auto-merge" \
        gate "$client" "cd $fixture/repo && gh pr merge 42 --auto" deny
    rm "$git_dir/mission-base"
    stamp
    identity main "$head" "$base"
    allow "$client a reviewed branch enables head-pinned auto-merge into main" \
        gate "$client" "gh pr merge 42 --auto --merge --match-head-commit $head" allow
    allow "$client a reviewed branch cannot merge main by hand" \
        gate "$client" "gh pr merge 42 --merge --match-head-commit $head" deny 'by hand'
    allow "$client main auto-merge without a head pin denied" gate "$client" 'gh pr merge 42 --auto --merge' deny 'by hand'
    allow "$client main auto-merge with --admin denied" \
        gate "$client" "gh pr merge 42 --auto --merge --match-head-commit $head --admin" deny 'by hand'
    identity feature/test "$head" "$base"
    allow "$client main auto-merge of a PR into another base denied" \
        gate "$client" "gh pr merge 42 --auto --merge --match-head-commit $head" deny 'Auto-merge names'
    context https://github.com/owner/repo/issues/1#issuecomment-2
    stamp
done
allow 'a feature branch is an integration base' test "$(sh "$helper" base "$fixture/repo")" = origin/feature/test
# Every branch owes the same code-review, so an implement worker's record is
# what a /feature child owes, beside green CI and the grant.
printf 'feat/child implement\n' > "$git_dir/mission-tier"
stamp
allow 'implement evidence merges into a feature branch under its grant' \
    gate Bash "gh pr merge 42 --merge --match-head-commit $head" allow
rm "$git_dir/mission-tier"
stamp
allow 'an untiered feature child merges on the code-review' gate Bash "gh pr merge 42 --merge --match-head-commit $head" allow
rm "$git_dir/mission-base"
printf 'feat/child implement\n' > "$git_dir/mission-tier"
stamp
identity main "$head" "$base"
allow 'implement evidence enables head-pinned auto-merge into main' \
    gate Bash "gh pr merge 42 --auto --squash --match-head-commit $head" allow
allow 'an implement branch cannot merge main by hand' \
    gate Bash "gh pr merge 42 --squash --match-head-commit $head" deny 'by hand'
rm "$git_dir/mission-tier"
context https://github.com/owner/repo/issues/1#issuecomment-2
identity feature/test "$head" "$base"
# A plain /implement PR into a feat/* or feature/* branch: no parent, no grant.
git -C "$fixture/repo" update-ref refs/remotes/origin/feat/test "$base"
for target in feat/test feature/test; do
    printf 'feat/child origin/%s none none\n' "$target" > "$git_dir/mission-base"
    printf 'feat/child implement\n' > "$git_dir/mission-tier"
    rm -f "$git_dir/code-review-ok"
    allow "$target is the review base" test "$(sh "$helper" base "$fixture/repo")" = "origin/$target"
    allow "$target needs the code-review first" gate Bash "gh pr create --base $target" deny code-review-ok
    sh "$helper" key "$fixture/repo" > "$git_dir/code-review-ok"
    allow "$target opens its PR after review" gate Bash "gh pr create --base $target" allow
    allow "$target accepts the equals form" gate Bash "gh pr create --base=$target" allow
    allow "$target accepts the short form" gate Bash "gh pr create -B $target" allow
    allow "$target accepts the attached short form" gate Bash "gh pr create -B$target" allow
    allow "$target accepts an unindented continuation" gate Bash "gh pr create \\\\\\n--base $target" allow
    allow "$target ignores the verb inside a message" gate Bash "git commit -m \\\"note; gh pr create is next\\\"" allow
    allow "$target refuses the default main base" gate Bash 'gh pr create --title x' deny "--base $target"
    allow "$target refuses another base" gate Bash 'gh pr create --base main' deny "--base $target"
    allow "$target refuses a longer name" gate Bash "gh pr create --base $target-2" deny "--base $target"
    allow "$target refuses a compound create on the default base" \
        gate Bash 'gh pr create --title x --draft && gh pr ready 42' deny "--base $target"
    allow "$target refuses the flag named in a title" \
        gate Bash "gh pr create --title \\\"Note --base $target here\\\"" deny "--base $target"
    allow "$target refuses a second base" \
        gate Bash "gh pr create --base $target --base main" deny "--base $target"
    identity "$target" "$head" "$base"
    allow "$target marks its own PR ready" gate Bash 'gh pr ready 42' allow
    identity main "$head" "$base"
    allow "$target refuses ready on a PR into another base" gate Bash 'gh pr ready 42' deny "$target"
    allow "$target refuses ready with no PR number" gate Bash 'gh pr ready' deny "$target"
    identity "$target" "$head" "$base"
    unrelated=$(git -C "$fixture/repo" -c user.name=t -c user.email=t@example.test commit-tree "HEAD^{tree}" -m unrelated)
    git -C "$fixture/repo" update-ref "refs/remotes/origin/$target" "$unrelated"
    git -C "$fixture/repo" rev-parse HEAD > "$git_dir/code-review-ok"
    allow "$target refuses the sha fallback" gate Bash "gh pr create --base $target" deny 'no fallback approval'
    git -C "$fixture/repo" update-ref "refs/remotes/origin/$target" "$base"
    sh "$helper" key "$fixture/repo" > "$git_dir/code-review-ok"
    allow "$target merge stays the user's" \
        gate Bash "gh pr merge 42 --merge --match-head-commit $head" deny "Merge to $target"
    allow "$target refuses head-pinned auto-merge" \
        gate Bash "gh pr merge 42 --auto --merge --match-head-commit $head" deny "Merge to $target"
    sibling=$(git -C "$fixture/repo" -c user.name=t -c user.email=t@example.test commit-tree "$base^{tree}" -p "$base" -m sibling)
    git -C "$fixture/repo" update-ref "refs/remotes/origin/$target" "$sibling"
    allow "$target advancing keeps the review of an unchanged diff" gate Bash "gh pr create --base $target" allow
    git -C "$fixture/repo" update-ref "refs/remotes/origin/$target" "$base"
    rm "$git_dir/mission-tier" "$git_dir/code-review-ok"
    allow "$target without the tier still owes the code-review" gate Bash 'gh pr ready 42' deny code-review-ok
    printf 'feat/child implement\n' > "$git_dir/mission-tier"
    printf '{"hook_event_name":"SubagentStop","last_assistant_message":"REVIEW-VERDICT: pass %s %s"}' "$fixture/repo" "$head" |
        sh "$fixture/hooks/guardrails.sh" review-verdict
    allow "$target records the verdict under its own key" \
        test "$(cat "$git_dir/code-review-ok")" = "$(sh "$helper" key "$fixture/repo")"
    rm "$git_dir/mission-tier"
done
printf 'feat/child origin/feat/test https://github.com/owner/repo/issues/1 none\n' > "$git_dir/mission-base"
reject 'a feat base takes no parent' sh "$helper" base "$fixture/repo"
printf 'feat/child origin/feature/test none https://github.com/owner/repo/issues/1#issuecomment-2\n' > "$git_dir/mission-base"
reject 'no parent cannot carry a grant' sh "$helper" base "$fixture/repo"
# The ref exists, so only the retirement can refuse it, and it says so.
git -C "$fixture/repo" update-ref refs/remotes/origin/campaign/test "$base"
printf 'feat/child origin/campaign/test https://github.com/owner/repo/issues/1 none\n' > "$git_dir/mission-base"
reject 'a retired campaign base is refused' sh "$helper" base "$fixture/repo"
cp "$fixture/output" "$fixture/refusal"
allow 'the refusal names the retirement' grep -q 'campaign/\* bases were retired' "$fixture/refusal"
printf 'feat/child origin/feature/test https://github.com/owner/repo/issues/1 none\n' > "$git_dir/mission-base"
reject 'a feature child is not a plain implement target' sh "$helper" implement-target "$fixture/repo"
printf '%s mission-base tests passed\n' "$passed"
