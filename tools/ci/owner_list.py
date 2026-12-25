#!/usr/bin/env python3
"""The one list of what waits for the owner and what is stuck.

    python tools/ci/owner_list.py --dry-run    # print the issue body, write nothing

Without --dry-run it rewrites, reopens and pins the oldest issue labelled
`owner-list` that the Actions bot wrote, or creates it when there is none. It
writes to nothing else. .github/workflows/owner-list.yml runs it.
"""

import argparse
from datetime import datetime, timedelta, timezone
import json
import os
import subprocess
import sys
import time

REPO = os.environ.get("GITHUB_REPOSITORY", "milocaetano/quantick")
TITLE = "What waits for the owner and what is stuck"
READY_AFTER = timedelta(hours=2)
RED_AFTER = timedelta(hours=4)
IDLE_AFTER = timedelta(hours=24)
# GitHub works out conflicts only once asked, so a first answer is often UNKNOWN.
MERGEABLE_WAIT_SECONDS = 30

QUERY = """query($owner: String!, $name: String!) {
  repository(owner: $owner, name: $name) {
    list: issues(labels: ["owner-list"], first: 20, orderBy: {field: CREATED_AT, direction: ASC}) {
      nodes { number isPinned author { __typename login } }
    }
    issues(states: OPEN, labels: ["needs-owner"], first: 100) {
      nodes { number title createdAt body }
    }
    asked: pullRequests(states: OPEN, labels: ["needs-owner"], first: 100) {
      nodes { number title createdAt body headRefName }
    }
    pullRequests(states: OPEN, first: 100) {
      totalCount
      nodes {
        number title isDraft mergeable baseRefName headRefName
        isCrossRepository headRepositoryOwner { login }
        autoMergeRequest { enabledAt }
        commits(last: 1) { nodes { commit {
          committedDate
          checkSuites(last: 10) { nodes {
            checkRuns(last: 3, filterBy: {checkName: "ci-ok"}) {
              nodes { status conclusion startedAt completedAt }
            }
          } }
        } } }
      }
    }
  }
}"""


def gh(*args, stdin=None):
    return subprocess.run(["gh", *args], input=stdin, stdout=subprocess.PIPE, check=True,
                          encoding="utf-8").stdout


def fetch():
    owner, name = REPO.split("/")
    ask = ("api", "graphql", "-f", f"query={QUERY}", "-f", f"owner={owner}", "-f", f"name={name}")
    repo = json.loads(gh(*ask))["data"]["repository"]
    if any(pr["mergeable"] == "UNKNOWN" for pr in repo["pullRequests"]["nodes"]):
        time.sleep(MERGEABLE_WAIT_SECONDS)
        repo = json.loads(gh(*ask))["data"]["repository"]
    return repo


def when(text):
    return datetime.fromisoformat(text.replace("Z", "+00:00"))


def age(delta):
    hours = int(delta.total_seconds() // 3600)
    return f"{hours} h" if hours < 48 else f"{hours // 24} days"


def quoted(text, limit=100):
    """Someone else's text as inline code, so it cannot mention, link or break the table."""
    text = " ".join(text.replace("`", "'").replace("|", "/").split())
    return f"`{text if len(text) <= limit else text[:limit - 3] + '...'}`" if text else ""


def link(number, kind="pull"):
    # This host keeps GitHub from writing a "mentioned" event on every item listed.
    return f"[#{number}](https://redirect.github.com/{REPO}/{kind}/{number})"


def recommendation(body):
    lines = (line.strip() for line in (body or "").splitlines())
    return next((line for line in lines if line and not line.startswith(("#", "<!--"))), "")


def ci_ok(commit):
    """("green" | "red" | "running" | "missing", when it finished) for the newest ci-ok."""
    runs = [run for suite in commit["checkSuites"]["nodes"] for run in suite["checkRuns"]["nodes"]]
    if not runs:
        return "missing", None
    if any(run["status"] != "COMPLETED" for run in runs):
        return "running", None
    newest = max(runs, key=lambda run: run["startedAt"])
    return ("green" if newest["conclusion"] == "SUCCESS" else "red"), when(newest["completedAt"])


def blocked_reasons(pr, pushed, state, finished, now):
    armed = pr["autoMergeRequest"]
    reasons = []
    if pr["mergeable"] == "CONFLICTING":
        reasons.append(f"conflicts with {quoted(pr['baseRefName'])}")
    # A draft's ci-ok is red by design (ci.yml), so it says nothing there.
    if state == "red" and not pr["isDraft"] and (armed or now - finished > RED_AFTER):
        reasons.append(f"`ci-ok` red for {age(now - finished)}")
    if armed:
        waited = now - when(armed["enabledAt"])
        # `ci-ok` does not exist until the jobs it waits on end, so a fresh push has none.
        settled = now - max(pushed, when(armed["enabledAt"])) > RED_AFTER
        if reasons or pr["isDraft"] or (state != "running" and settled):
            reasons.append(f"auto-merge armed {age(waited)} ago and cannot land")
    return reasons


def table(heading, columns, rows):
    if not rows:
        return [f"## {heading}", "", "None.", ""]
    return [f"## {heading} ({len(rows)})", "", f"| {' | '.join(columns)} |",
            "|" + " --- |" * len(columns), *(f"| {' | '.join(row)} |" for row in rows), ""]


def render(repo, now):
    asked = [(item, kind) for key, kind in (("issues", "issues"), ("asked", "pull"))
             for item in repo[key]["nodes"]]
    asked.sort(key=lambda pair: pair[0]["createdAt"])
    waiting = [(link(item["number"], kind), quoted(item["title"]),
                quoted(item.get("headRefName", "")), age(now - when(item["createdAt"])),
                quoted(recommendation(item["body"]), 200)) for item, kind in asked]
    asked_prs = {item["number"] for item in repo["asked"]["nodes"]}

    ready, blocked, idle, unknown = [], [], [], []
    prs = repo["pullRequests"]
    dated = [(when(pr["commits"]["nodes"][0]["commit"]["committedDate"]), pr) for pr in prs["nodes"]]
    for pushed, pr in sorted(dated, key=lambda pair: pair[0]):
        state, finished = ci_ok(pr["commits"]["nodes"][0]["commit"])
        branch = pr["headRefName"]
        if pr["isCrossRepository"]:
            branch = f"{(pr['headRepositoryOwner'] or {}).get('login', 'deleted fork')}:{branch}"
        row = (link(pr["number"]) + (" draft" if pr["isDraft"] else ""), quoted(pr["title"]),
               quoted(branch), age(now - pushed))
        if pr["mergeable"] == "UNKNOWN":
            unknown.append(link(pr["number"]))
        reasons = blocked_reasons(pr, pushed, state, finished, now)
        if reasons:
            blocked.append((*row, "; ".join(reasons)))
        elif (state == "green" and pr["mergeable"] == "MERGEABLE" and not pr["isDraft"]
              and not pr["autoMergeRequest"] and pr["number"] not in asked_prs
              and now - finished > READY_AFTER):
            ready.append((*row, age(now - finished)))
        elif now - pushed > IDLE_AFTER and pr["number"] not in asked_prs:
            idle.append(row)

    columns = ("PR", "Title", "Branch", "Last commit")
    lines = [f"Updated {now:%Y-%m-%d %H:%M} UTC by `.github/workflows/owner-list.yml`, which "
             "rewrites this text; edits here are lost. Ages count from that time.", ""]
    lines += table("Waiting for the owner",
                   ("Item", "Title", "Branch", "Open for", "Recommendation"), waiting)
    lines += table("Ready but not landing", (*columns, "Green for"), ready)
    lines += table("Blocked", (*columns, "Why"), blocked)
    lines += table("Idle for over a day, not listed above", columns, idle)
    if unknown:
        lines += [f"GitHub had not yet said whether these conflict: {', '.join(unknown)}.", ""]
    if prs["totalCount"] > len(prs["nodes"]):
        lines += [f"Only {len(prs['nodes'])} of {prs['totalCount']} open PRs were read.", ""]
    return "\n".join(lines)


def publish(repo, body):
    bot = {"__typename": "Bot", "login": "github-actions"}
    issue = next((item for item in repo["list"]["nodes"] if item["author"] == bot), None)
    if issue:
        gh("api", "-X", "PATCH", f"repos/{REPO}/issues/{issue['number']}", "--input", "-",
           "--silent", stdin=json.dumps({"body": body, "state": "open"}))
    else:
        fields = {"title": TITLE, "body": body, "labels": ["owner-list"]}
        issue = json.loads(gh("api", f"repos/{REPO}/issues", "--input", "-",
                              stdin=json.dumps(fields)))
    if not issue.get("isPinned"):
        gh("issue", "pin", str(issue["number"]), "--repo", REPO)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--dry-run", action="store_true", help="print the body, write nothing")
    args = parser.parse_args()
    repo = fetch()
    body = render(repo, datetime.now(timezone.utc))
    if args.dry_run:
        sys.stdout.reconfigure(encoding="utf-8")
        print(body)
    else:
        publish(repo, body)


if __name__ == "__main__":
    main()
