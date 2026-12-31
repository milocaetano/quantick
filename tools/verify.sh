#!/bin/sh
# Verify the committed branch and print one short verdict. It blocks until
# done, so a caller runs it once (an agent, as one background command) and
# never polls.
#
#   sh tools/verify.sh            format, guards, clippy and tests on the affected
#                                 crates, then the PR's CI
#   sh tools/verify.sh --no-ci    the local stages only
#   sh tools/verify.sh --ci-only  the PR's CI only
#
# Stages: `cargo fmt` (plus the macro-generated modules it cannot reach);
# `quantick-guards`; `cargo clippy` and `cargo test` on the crates the diff from the
# merge base with origin/dev (QUANTICK_BASE) can affect (tools/ci/affected_crates.py);
# then `tools/wait_ci.sh` on this HEAD, which
# must be pushed (a draft without the `full-ci` label is red by design). CI
# runs only when the local stages pass. Full logs stay in a
# temporary directory whose path is printed first; the verdict names every failing test, so the
# caller never reads a log to learn what failed. Exits non-zero on any
# failure. VERIFY_CI_TIMEOUT (seconds, default 1500) bounds the CI watch,
# because a hung CI job has no timeout of its own.
set -u

cd "$(git rev-parse --show-toplevel)"

local_stages=1
ci_stage=1
case "${1:-}" in
"") ;;
--no-ci) ci_stage=0 ;;
--ci-only) local_stages=0 ;;
*)
    echo "usage: sh tools/verify.sh [--no-ci | --ci-only]" >&2
    exit 2
    ;;
esac

logs=$(mktemp -d "${TMPDIR:-/tmp}/verify.XXXXXX")
echo "logs: $logs"
verdict=""
failed=0

report() {
    verdict="$verdict
$1"
}

if [ "$local_stages" = 1 ]; then
    # Macro-generated module declarations need explicit rustfmt inputs, which
    # `cargo fmt` does not reach.
    if { cargo fmt --all -- --check &&
        find crates/control-handlers/src crates/control-wire/src -name '*.rs' -type f \
            -exec rustfmt --edition 2024 --check {} +; } >"$logs/fmt.log" 2>&1; then
        report "format: pass"
    else
        failed=1
        report "format: FAIL (run cargo fmt --all)"
        report "$(grep -E '^Diff in' "$logs/fmt.log" | head -n 5)"
    fi

    if env -u QUANTICK_BUBBLES cargo run -q -p quantick-guards >"$logs/guards.log" 2>&1; then
        report "guards: pass"
    else
        failed=1
        report "guards: FAIL"
        # Findings are the lines that name a file; fall back to the tail.
        findings=$(grep -E '^[^ ]+:[0-9]+|^(error|FAIL)' "$logs/guards.log" || tail -n 5 "$logs/guards.log")
        report "$findings"
    fi

    # A Windows Store alias named python exists but cannot run scripts.
    python=python
    python -c '' >/dev/null 2>&1 || python=python3
    git fetch -q origin "${QUANTICK_BASE:-dev}"
    base=$(git merge-base HEAD "origin/${QUANTICK_BASE:-dev}")
    if ! packages=$("$python" tools/ci/affected_crates.py --base "$base" --cargo-args 2>"$logs/affected.log"); then
        failed=1
        report "tests: FAIL (crate selection)"
        report "$(tail -n 5 "$logs/affected.log")"
    elif [ -z "$packages" ]; then
        # Plain `cargo test` would test the whole workspace.
        report "tests: none affected"
    else
        # shellcheck disable=SC2086 # one -p flag per word
        if env -u QUANTICK_BUBBLES cargo clippy -q --all-targets $packages >"$logs/clippy.log" 2>&1; then
            report "clippy: pass ($packages)"
        else
            failed=1
            report "clippy: FAIL ($packages)"
            report "$(grep -E '^(warning|error)' "$logs/clippy.log" | sort -u | head -n 5)"
        fi
        # shellcheck disable=SC2086 # one -p flag per word
        if env -u QUANTICK_BUBBLES cargo test --no-fail-fast $packages >"$logs/tests.log" 2>&1; then
            passed=$(grep -cE '^test result: ok' "$logs/tests.log")
            report "tests: pass ($passed test runs; $packages)"
        else
            failed=1
            report "tests: FAIL ($packages)"
            failing=$(grep -E '^test .* \.\.\. FAILED$|^error(\[E[0-9]+\])?:' "$logs/tests.log" | sort -u)
            [ -n "$failing" ] || failing=$(tail -n 5 "$logs/tests.log")
            report "$failing"
        fi
    fi
fi

if [ "$ci_stage" = 1 ] && [ "$failed" = 0 ]; then
    if ci=$(WAIT_CI_TIMEOUT="${VERIFY_CI_TIMEOUT:-1500}" sh tools/wait_ci.sh HEAD); then
        report "ci: pass ($ci)"
    else
        failed=1
        report "ci: FAIL ($ci)"
    fi
fi

if [ "$failed" = 0 ]; then
    echo "VERIFY: pass$verdict"
else
    echo "VERIFY: FAIL$verdict"
fi
exit "$failed"
