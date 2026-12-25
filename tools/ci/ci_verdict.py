#!/usr/bin/env python3
"""Publish CI results as git refs; run by .github/workflows/ci-verdict.yml.

    ci_verdict.py publish   write the verdict of the commit the event names
    ci_verdict.py sweep     delete verdicts older than 14 days

`refs/ci/<state>/<sha>` says how CI ended at <sha>; the state is in STATES.
The ref points at an empty commit made here, not at <sha>: its subject is the
run's URL and its date is what `sweep` reads. It also keeps the push free of
workflow files, which this token may not push.
"""

import json
import os
import re
import subprocess
import sys
import time

STATES = ("ok", "fail", "cancelled")
CI_PATH = ".github/workflows/ci.yml"
MAX_AGE_DAYS = 14
# Ended without judging the commit.
NO_JUDGEMENT = ("cancelled", "skipped", "stale", "neutral", "action_required")


def counts(run, repo, default_branch):
    """Whether a run is this repository's own CI, for a pull request or the default branch."""
    return ((run.get("head_repository") or {}).get("full_name") == repo
            and run["path"].split("@")[0] == CI_PATH
            and (run["event"] == "pull_request"
                 or (run["event"] == "push" and run["head_branch"] == default_branch)))


def verdict(runs):
    """(state, run) of a commit from all its CI runs, or None while one is unfinished.

    `ci-ok` always runs and fails unless every other job is accounted for, so
    a run concludes `success` only when `ci-ok` passed. The run that finished
    last speaks: a run started by an unrelated label fails at once while the
    full run is still going.
    """
    if not runs or any(run["status"] != "completed" for run in runs):
        return None
    last = max(runs, key=lambda run: (run["updated_at"], run["id"]))
    if last["conclusion"] == "success":
        return "ok", last
    return ("cancelled" if last["conclusion"] in NO_JUDGEMENT else "fail"), last


def with_event_run(listed, own):
    """The listed runs, with the event's own run no older than the event says."""
    same = [run for run in listed if run["id"] == own["id"]]
    if any(run["run_attempt"] > own["run_attempt"] or run["status"] == "completed" for run in same):
        return listed
    return [run for run in listed if run["id"] != own["id"]] + [own]


def git(*args, stdin=None):
    return subprocess.run(("git", *args), check=True, text=True, input=stdin,
                          stdout=subprocess.PIPE).stdout.strip()


def list_runs(repo, sha):
    """Every CI run at a commit: one call, on the workflow token's own quota."""
    for delay in (5, 20, None):
        answer = subprocess.run(
            ("gh", "api", f"repos/{repo}/actions/workflows/ci.yml/runs?head_sha={sha}&per_page=100"),
            text=True, stdout=subprocess.PIPE)
        if answer.returncode == 0:
            return json.loads(answer.stdout)["workflow_runs"]
        if delay is None:
            raise SystemExit("GitHub could not list the CI runs; no verdict written.")
        time.sleep(delay)


def write(sha, found, repo):
    """Make the commit's verdict refs say `found`, and nothing else."""
    present = [line.split()[1] for line in git("ls-remote", "origin", f"refs/ci/*/{sha}").splitlines()]
    target = f"refs/ci/{found[0]}/{sha}" if found else None
    specs = [f":{ref}" for ref in present if ref != target]
    if found:
        tree = git("mktree", stdin="")
        note = git("-c", "user.name=ci-verdict", "-c", "user.email=ci-verdict@localhost", "commit-tree", tree,
                   "-m", f"https://github.com/{repo}/actions/runs/{int(found[1]['id'])}")
        specs.append(f"+{note}:{target}")
    if specs:
        git("push", "--quiet", "--atomic", "origin", *specs)
    print(target or "CI is not finished at this commit: no verdict")


def publish():
    with open(os.environ["GITHUB_EVENT_PATH"], encoding="utf-8") as file:
        event = json.load(file)
    own, repo = event["workflow_run"], event["repository"]["full_name"]
    branch, sha = event["repository"]["default_branch"], own["head_sha"]
    if not re.fullmatch(r"[0-9a-f]{40}", sha):
        raise SystemExit("The event names no commit.")
    if not counts(own, repo, branch):
        print("Not this repository's own CI run: nothing written")
        return
    runs = with_event_run(list_runs(repo, sha), own)
    write(sha, verdict([run for run in runs if counts(run, repo, branch)]), repo)


def sweep(now=None):
    oldest = (now or time.time()) - MAX_AGE_DAYS * 86400
    git("fetch", "--quiet", "--no-tags", "--depth=1", "origin", "+refs/ci/*:refs/ci/*")
    dated = (line.split() for line in
             git("for-each-ref", "--format=%(refname) %(committerdate:unix)", "refs/ci/").splitlines())
    old = [ref for ref, date in dated if int(date) < oldest]
    for start in range(0, len(old), 200):
        git("push", "--quiet", "origin", *(f":{ref}" for ref in old[start:start + 200]))
    print(f"Deleted {len(old)} old verdicts")


if __name__ == "__main__":
    {"publish": publish, "sweep": sweep}[sys.argv[1]]()
