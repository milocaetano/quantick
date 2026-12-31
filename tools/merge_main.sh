#!/bin/sh
# Merge the pull request's base into the current branch and regenerate every
# generated file instead of hand-merging it. The base is origin/dev;
# QUANTICK_BASE=main for a hotfix. "main" below means that base.
#
#   sh tools/merge_main.sh             fetch and merge the base
#   sh tools/merge_main.sh --continue  after the hand-written conflicts are
#                                      resolved and staged: regenerate, commit
#   sh tools/merge_main.sh --fixes-red-check "<check, and what main fixes>"
#
# Once the branch is pushed, a merge restarts its whole CI, so a plain run
# refuses unless main conflicts with the branch here or on GitHub.
#
# Generated files are produced from the code: the documents committed under
# schemas/control (the core contracts and the schemas the MCP adapter embeds;
# the rest are written there on demand and ignored by git). When the branch and
# main each change one, each side generated it from its own code, so even a clean
# text merge differs from what the merged code generates and the drift tests
# fail. So after every merge they are all regenerated from the merged
# sources, last, and staged into the merge commit. A conflict in one of them
# is never resolved by hand: main's side is taken, then overwritten.
set -eu

cd "$(git rev-parse --show-toplevel)"

base=${QUANTICK_BASE:-dev}
schemas=schemas/control
marker="$(git rev-parse --absolute-git-dir)/merge-main-regenerate"

generated() {
    case "$1" in
    "$schemas"/*) return 0 ;;
    *) return 1 ;;
    esac
}

reason=""
case "${1:-}" in
"" | --continue) ;;
--fixes-red-check)
    reason="${2:-}"
    if [ -z "$reason" ]; then
        echo "--fixes-red-check needs a reason: the red check, and what main fixes." >&2
        exit 2
    fi
    echo "Merging $base for a red check: $reason"
    ;;
*)
    echo "usage: sh tools/merge_main.sh [--continue | --fixes-red-check \"<reason>\"]" >&2
    exit 2
    ;;
esac

needless() {
    [ -z "$reason" ] || return 1
    # An unfinished run of this script is finished, not refused.
    [ ! -f "$marker" ] || return 1
    branch=$(git symbolic-ref -q --short HEAD) || return 1
    git rev-parse -q --verify "refs/remotes/origin/$branch" >/dev/null || return 1
    ! git merge-base --is-ancestor "origin/$base" HEAD || return 1
    # Exit 0 is a clean merge; a conflict, or a git too old to tell, merges.
    git merge-tree --write-tree HEAD "origin/$base" >/dev/null 2>&1 || return 1
    [ "$(gh pr view "$branch" --json mergeable -q .mergeable 2>/dev/null)" != CONFLICTING ]
}

if [ "${1:-}" != "--continue" ]; then
    git fetch origin
    if needless; then
        echo "Refused: this branch is pushed and merges cleanly, so it lands as is. If merging main fixes a red check, pass --fixes-red-check \"<check, and what main fixes>\"." >&2
        exit 1
    fi
    git merge --no-commit --no-ff "origin/$base" || true
    # The marker outlives the merge: a merge committed by hand before
    # regeneration leaves it, and the next run regenerates below.
    if git rev-parse -q --verify MERGE_HEAD >/dev/null; then
        : >"$marker"
    fi
fi

regenerate() {
    # The public-contract writer fails whenever it rewrote a file, by design;
    # its verdict is the check after it, which must pass.
    env -u QUANTICK_BUBBLES cargo test -q -p quantick-control --test schema_snapshots -- \
        --ignored regenerate_public_contracts >/dev/null 2>&1 || true
    env -u QUANTICK_BUBBLES cargo test -q -p quantick-control --test schema_snapshots -- \
        generated_public_contracts_match_committed_files
    env -u QUANTICK_BUBBLES cargo test -q -p quantick-control-handlers --lib -- \
        --ignored regenerate_observer_schemas
    rm -f "$marker"
}

if ! git rev-parse -q --verify MERGE_HEAD >/dev/null; then
    if [ -f "$marker" ]; then
        # The merge was committed by hand before regeneration.
        regenerate
        if [ -n "$(git status --porcelain -- "$schemas")" ]; then
            echo "The merge was committed with stale generated files; they are regenerated now: commit them." >&2
            exit 1
        fi
        exit 0
    fi
    if git merge-base --is-ancestor "origin/$base" HEAD; then
        exit 0
    fi
    echo "No merge in progress: git refused the merge (see above)." >&2
    exit 1
fi

# One path per line, unexpanded, whatever characters a name holds.
others=""
unmerged=$(git diff --name-only --diff-filter=U)
set -f
old_ifs=$IFS
IFS='
'
for path in $unmerged; do
    # Index stages present: 2 is this branch's side, 3 is main's.
    stages=$(git ls-files -u -- "$path" | cut -f1 | cut -d' ' -f3 | tr -d '\n')
    if ! generated "$path"; then
        others="$others
$path"
    elif [ "$stages" = 123 ] || [ "$stages" = 23 ]; then
        # Both sides edited it: either parses, and regeneration overwrites it.
        git checkout --theirs -- "$path"
    else
        # One side deleted it with its registry entry; a file the merged
        # registry still names is written again by regeneration.
        git rm -q -- "$path"
    fi
done
IFS=$old_ifs
set +f
if [ -n "$others" ]; then
    echo "Resolve and stage these by hand, then run: sh tools/merge_main.sh --continue" >&2
    echo "$others" >&2
    exit 1
fi

regenerate
git add -A -- "$schemas"
git commit --no-edit
