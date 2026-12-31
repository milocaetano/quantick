#!/bin/sh
# Wait for CI, or for a merge, through git alone: no GitHub API call.
#
#   sh tools/wait_ci.sh [<sha>|HEAD]   until CI has a verdict at the commit
#   sh tools/wait_ci.sh --merged <N>   until pull request N is on its base
#
# Prints one line. Exit 0: green, or merged. 1: CI failed. 2: no verdict
# (cancelled, not pushed, in conflict with its base, timed out). QUANTICK_BASE is
# the pull request's base (default dev, main for a hotfix). WAIT_CI_TIMEOUT (seconds, default 1500)
# bounds the wait and WAIT_CI_INTERVAL (default 30) spaces the looks.
#
# .github/workflows/ci-verdict.yml writes the refs this reads,
# `refs/ci/<ok|fail|cancelled>/<sha>`. They serve waiting only: the required
# `ci-ok` check decides what merges.
set -u
export GIT_TERMINAL_PROMPT=0
# git gives up on a server that stops answering, so the timeout below holds.
export GIT_HTTP_LOW_SPEED_LIMIT=1 GIT_HTTP_LOW_SPEED_TIME="${GIT_HTTP_LOW_SPEED_TIME:-30}"

interval=${WAIT_CI_INTERVAL:-30}
timeout=${WAIT_CI_TIMEOUT:-1500}
base=${QUANTICK_BASE:-dev}
deadline=$(($(date +%s) + timeout))

say() {
    code=$1
    shift
    echo "$*"
    exit "$code"
}

# Sleeps, or exits 2 with the message in $2 when the time is up.
pause() {
    [ "$(date +%s)" -lt "$deadline" ] || say 2 "$2"
    sleep "$1"
}

# Whether $2 cannot merge into $1 by itself: GitHub then starts no CI and merges
# nothing. An unknown commit is no conflict.
conflicts() {
    for side in "$1" "$2"; do
        git rev-parse --quiet --verify "$side^{commit}" >/dev/null || return 1
    done
    git merge-tree --write-tree "$1" "$2" >/dev/null 2>&1
    [ $? -eq 1 ]
}

if [ "${1:-}" = --merged ]; then
    pr=${2:-}
    case "$pr" in
    '' | *[!0-9]*) say 2 "usage: sh tools/wait_ci.sh --merged <N>" ;;
    esac
    while :; do
        problem=""
        git fetch --quiet origin "$base" 2>/dev/null || problem="; the last git fetch failed"
        # First parents only: a branch's own commits may cite a number too.
        merged=$(git log "origin/$base" --first-parent -500 --format='%h %s' |
            grep -E "\(#$pr\)\$|^[0-9a-f]+ Merge pull request #$pr from " | head -n 1)
        [ -z "$merged" ] || say 0 "merged: $merged"
        if git fetch --quiet --no-tags origin "refs/pull/$pr/head" 2>/dev/null &&
            conflicts "origin/$base" FETCH_HEAD; then
            say 2 "conflict: #$pr cannot merge into $base; merge origin/$base into its branch"
        fi
        pause "$interval" "timeout: #$pr is not on origin/$base after ${timeout}s$problem"
    done
fi

case "${1:-HEAD}" in
-*) say 2 "usage: sh tools/wait_ci.sh [<sha>|HEAD] | --merged <N>" ;;
esac
pushed=yes
if sha=$(git rev-parse --quiet --verify "${1:-HEAD}^{commit}"); then
    [ -n "$(git for-each-ref --count=1 --contains "$sha" refs/remotes/origin)" ] || pushed=no
else
    # A full sha this clone has not fetched can still have a verdict.
    sha=${1:-}
    printf '%s\n' "$sha" | grep -qxE '[0-9a-f]{40}' || say 2 "unknown commit: $sha"
fi

confirmed=no
looked=no
while :; do
    problem="no verdict ref appeared (did CI start? it needs an open pull request without conflicts, and ci-verdict.yml on main)"
    if refs=$(git ls-remote origin "refs/ci/*/$sha" 2>/dev/null); then
        case "$refs" in
        '')
            [ "$pushed" = yes ] || say 2 "not pushed: $sha is on no branch of origin; push it first"
            confirmed=yes
            # Once: a conflict that comes later does not stop a CI already going.
            if [ "$looked" = no ]; then
                looked=yes
                git fetch --quiet origin "$base" 2>/dev/null
                ! conflicts "origin/$base" "$sha" ||
                    say 2 "conflict: $sha cannot merge into $base, and no CI starts on a conflict; merge origin/$base into it"
            fi
            ;;
        *refs/ci/fail/* | *refs/ci/cancelled/*)
            # A red verdict on the first look may belong to a run that a new
            # one is replacing, so it is read twice.
            if [ "$confirmed" = yes ]; then
                ref=$(printf '%s\n' "$refs" | awk 'NR == 1 { print $2 }')
                git fetch --quiet --no-tags --no-write-fetch-head origin "$ref" 2>/dev/null
                run=$(git log -1 --format=%s "${refs%%[!0-9a-f]*}" 2>/dev/null)
                clear="if a newer run is going, clear this first: git push origin --delete $ref"
                case "$ref" in
                refs/ci/fail/*) say 1 "fail: $sha; once: gh run view ${run##*/} --log-failed; $clear" ;;
                *) say 2 "cancelled: $sha has no verdict; $run; $clear" ;;
                esac
            fi
            confirmed=yes
            pause "$((interval * 2))" "timeout: $refs"
            ;;
        *) say 0 "ok: $sha" ;;
        esac
    else
        problem="origin did not answer the last git ls-remote"
    fi
    pause "$interval" "timeout: $sha after ${timeout}s; $problem"
done
