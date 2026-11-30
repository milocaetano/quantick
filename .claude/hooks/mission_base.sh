#!/bin/sh
# Reads the branch-bound `mission-base` record: which non-main branch a task
# targets, its /feature parent issue and merge grant. Local records are workflow
# evidence, not a security boundary; GitHub protections own enforcement.
set -eu

operation=${1:-}
context_dir=${2:-.}
context_git=$(git -C "$context_dir" rev-parse --absolute-git-dir)
context_branch=$(git -C "$context_dir" symbolic-ref --quiet --short HEAD)
context_file="$context_git/mission-base"
context_base=origin/main
context_parent=none
context_grant=none

fail() { printf '%s\n' "$1" >&2; exit 1; }

if [ -e "$context_file" ]; then
    [ "$(wc -l < "$context_file" | tr -d ' ')" = 1 ] || fail 'Invalid mission-base record.'
    read -r recorded_branch context_base context_parent context_grant extra < "$context_file"
    [ "$recorded_branch" = "$context_branch" ] && [ -z "$extra" ] || fail 'The mission-base record belongs to another branch or is malformed.'
    case "$context_base" in
        origin/feature/?*|origin/feat/?*) ;;
        origin/campaign/*) fail 'campaign/* bases were retired with the campaign skill; retarget the task to main, feat/* or feature/*.' ;;
        *) fail 'The base must be an explicit origin/feature or origin/feat branch.' ;;
    esac
    git check-ref-format "refs/remotes/$context_base" >/dev/null || fail 'Invalid base ref.'
    # A plain /implement PR names no parent and so can hold no merge grant. A
    # feat/* base is only ever that; feature/* is that or a /feature child.
    if [ "$context_parent" = none ]; then
        [ "$context_grant" = none ] || fail 'A base without a parent issue cannot carry a merge grant.'
    else
        case "$context_base" in origin/feat/*) fail 'A feat base takes no parent issue.' ;; esac
        printf '%s\n' "$context_parent" | grep -Eq '^https://github.com/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/issues/[0-9]+$' || fail 'The parent must be an issue URL.'
    fi
    if [ "$context_grant" != none ]; then
        printf '%s\n' "$context_grant" | grep -Eq '^https://github.com/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/issues/[0-9]+(#issuecomment-[0-9]+)?$' || fail 'The merge grant must reference a persisted user decision.'
    fi
    git -C "$context_dir" rev-parse --verify "$context_base^{commit}" >/dev/null 2>&1 || fail 'The base is unavailable; fetch and reconcile.'
fi

case "$operation" in
    base) printf '%s\n' "$context_base" ;;
    key)
        context_tip=$(git -C "$context_dir" rev-parse --verify "$context_base^{commit}")
        git -C "$context_dir" merge-base "$context_base" HEAD >/dev/null
        # Preserve legacy main review keys, which a parent-free target shares:
        # a merge there lands the reviewed diff, so the target moving stales
        # nothing.
        # /feature child keys additionally bind the target ref and its tip, so
        # another child merge invalidates reviews.
        if [ "$context_parent" = none ]; then
            git -C "$context_dir" diff "$context_base...HEAD" | git -C "$context_dir" hash-object --stdin
        else
            context_diff=$(git -C "$context_dir" diff "$context_base...HEAD" | git -C "$context_dir" hash-object --stdin)
            printf '%s\n%s\n%s\n' "$context_base" "$context_tip" "$context_diff" | git -C "$context_dir" hash-object --stdin
        fi
        ;;
    check-pr)
        context_pr=${3:-}
        context_action=${4:-ready}
        case "$context_pr" in ''|*[!0-9]*) fail 'Name one explicit PR number.' ;; esac
        # Into main an agent only enables head-pinned auto-merge; GitHub merges.
        if [ "$context_action" = merge ]; then
            [ "$context_base" != origin/main ] || fail 'No agent merges to main by hand; enable head-pinned auto-merge.'
            [ "$context_grant" != none ] || fail 'No persisted authorization for agent merges.'
        elif [ "$context_action" = auto-merge ]; then
            [ "$context_base" = origin/main ] || fail 'Auto-merge is for PRs into main only.'
        fi
        cd "$context_dir"
        context_head=$(git rev-parse HEAD)
        context_remote=$(gh pr view "$context_pr" --json baseRefName,headRefName,headRefOid,state,isDraft,isCrossRepository,baseRefOid,mergeStateStatus --jq '[.baseRefName,.headRefName,.headRefOid,.state,(.isDraft|tostring),(.isCrossRepository|tostring),.baseRefOid,.mergeStateStatus] | join(" ")') || fail 'Cannot verify the PR target and head.'
        set -- $context_remote
        [ "$#" = 8 ] || fail 'Incomplete PR identity.'
        [ "$1" = "${context_base#origin/}" ] && [ "$2" = "$context_branch" ] && [ "$3" = "$context_head" ] && [ "$4" = OPEN ] && [ "$6" = false ] || fail 'PR target or head differs from this reviewed task.'
        # A main review key is the diff alone, and GitHub's protections judge
        # the branch against main's tip when auto-merge fires.
        [ "$context_action" = auto-merge ] || [ "$7" = "$(git rev-parse "$context_base")" ] || fail 'The remote base advanced; fetch and review again.'
        [ "$context_action" = ready ] || [ "$5" = false ] || fail 'A draft PR cannot be integrated.'
        if [ "$context_action" = merge ]; then
            [ "$8" = CLEAN ] || fail 'GitHub has not confirmed a clean, unblocked merge.'
            git merge-base --is-ancestor "$context_base" HEAD || fail 'Update the task from its base and validate again.'
            context_checks=$(gh pr checks "$context_pr" --json bucket --jq '.[].bucket') || fail 'PR checks are not green.'
            [ -n "$context_checks" ] || fail 'No CI evidence is registered for the PR.'
            # `skipping` carries no verdict (the draft-only fast job); pr-gate
            # has already required full CI at this head through full_ci.sh.
            [ -z "$(printf '%s\n' "$context_checks" | grep -v -e '^pass$' -e '^skipping$')" ] || fail 'PR checks are not all passing.'
        fi
        ;;
    feature)
        # A /feature child: its base is a feature/* branch whose parent issue
        # carries the feature marker. Only then does the implement tier suffice.
        case "$context_base" in origin/feature/?*) ;; *) fail 'Not a feature integration base.' ;; esac
        context_body=$(cd "$context_dir" && gh issue view "$context_parent" --json body --jq .body) || fail 'Cannot read the feature parent issue.'
        case "$context_body" in *'<!-- quantick-feature:v1 -->'*) ;; *) fail 'The parent issue is not a feature parent.' ;; esac
        ;;
    implement-target)
        # A plain /implement PR into a feat/* or feature/* branch: a record
        # exists and names no parent, so only the user, or an agent under an
        # `agent-merge-grant`, merges it; auto-merge is for main only.
        [ -e "$context_file" ] && [ "$context_parent" = none ] || fail 'Not a plain implement target.'
        ;;
    *) fail 'Usage: mission_base.sh base|key|feature|implement-target|check-pr WORKTREE [PR ready|merge|auto-merge]' ;;
esac
