#!/usr/bin/env python3
"""Turn the agent reviewer's structured verdict into one GitHub review.

    python3 tools/ci/agent_review.py --verdict FILE --diff FILE --model ID --head-sha SHA

`.github/workflows/agent-review.yml` runs the model with a read-only token and
`--json-schema`; this script, in a job the model never ran in, decides the
event and writes the `POST /repos/{owner}/{repo}/pulls/{n}/reviews` payload to
stdout. The model only proposes: the event is APPROVE only when it said
APPROVE, every checklist item is reported and none failed or was unsure, and
no finding is a blocker. Anything else, a malformed answer included, is
REQUEST_CHANGES or an error, never a silent approval. A finding becomes an
inline comment only on a line the PR's diff shows on its new side, because
GitHub refuses the whole review over one comment it cannot place; the rest go
in the body.
"""

import argparse
import json
import re
import sys

APPROVE = "APPROVE"
REQUEST_CHANGES = "REQUEST_CHANGES"
# The fixed checklist, in the order the body reports it. The workflow's
# `--json-schema` enumerates the same keys.
CHECKLIST = {
    "determinism": "Determinism",
    "headless": "Headless below app",
    "rank_guard": "Rank guard (dependency direction)",
    "schema_contract": "Schema byte-identity or declared contract change",
    "tests_prove_behaviour": "Tests prove behaviour",
    "no_guard_loosened": "No guard or hook loosened",
}
STATUSES = ("pass", "fail", "unsure", "n/a")
SEVERITIES = ("blocker", "follow-up")
MARKER = "<!-- agent-review -->"
# GitHub caps a review body at 65,536 characters.
BODY_LIMIT = 60000
HUNK = re.compile(r"^@@ -\d+(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")


class VerdictError(ValueError):
    """The model's answer does not have the shape the workflow asked for."""


def right_lines(diff):
    """{path: set of new-side line numbers} a review comment can anchor to."""
    anchors = {}
    path = None
    old_left = new_left = 0
    line = 0
    for text in diff.splitlines():
        if old_left > 0 or new_left > 0:
            # Inside a hunk the counts, not the first character, end it, so an
            # added line that reads "+++ x" is a line, not a file header.
            if text.startswith("\\"):
                continue
            kind = text[:1]
            if kind in ("+", " ", ""):
                if path is not None:
                    anchors.setdefault(path, set()).add(line)
                line += 1
                new_left -= 1
                if kind != "+":
                    old_left -= 1
            elif kind == "-":
                old_left -= 1
            continue
        if text.startswith("diff --git "):
            path = None
        elif text.startswith("+++ "):
            target = text[4:].strip()
            if target.startswith('"') and target.endswith('"'):
                target = target[1:-1]
            path = target[2:] if target.startswith("b/") else None
        else:
            match = HUNK.match(text)
            if match:
                old_left = int(match[1] if match[1] is not None else 1)
                line = int(match[2])
                new_left = int(match[3] if match[3] is not None else 1)
    return anchors


def parse_verdict(raw):
    """The structured output, checked field by field."""
    try:
        answer = json.loads(raw)
    except (TypeError, json.JSONDecodeError) as error:
        raise VerdictError(f"the reviewer returned no JSON verdict: {error}") from None
    if not isinstance(answer, dict):
        raise VerdictError("the verdict is not a JSON object")
    if answer.get("verdict") not in (APPROVE, REQUEST_CHANGES):
        raise VerdictError(f"unknown verdict {answer.get('verdict')!r}")
    if not isinstance(answer.get("summary"), str):
        raise VerdictError("the verdict has no summary")
    checklist = answer.get("checklist")
    if not isinstance(checklist, list):
        raise VerdictError("the verdict has no checklist")
    for item in checklist:
        if not isinstance(item, dict) or item.get("item") not in CHECKLIST \
                or item.get("status") not in STATUSES or not isinstance(item.get("note"), str):
            raise VerdictError(f"malformed checklist entry {item!r}")
    findings = answer.get("findings")
    if not isinstance(findings, list):
        raise VerdictError("the verdict has no findings list")
    for finding in findings:
        if not isinstance(finding, dict) or not isinstance(finding.get("path"), str) \
                or not isinstance(finding.get("line"), int) or isinstance(finding.get("line"), bool) \
                or finding.get("severity") not in SEVERITIES or not isinstance(finding.get("body"), str):
            raise VerdictError(f"malformed finding {finding!r}")
    return answer


def decide(answer):
    """(event, reasons): the reasons say why an APPROVE was not kept."""
    reported = {item["item"]: item["status"] for item in answer["checklist"]}
    reasons = []
    if answer["verdict"] != APPROVE:
        reasons.append("the reviewer requested changes")
    missing = [key for key in CHECKLIST if key not in reported]
    if missing:
        reasons.append("checklist items not reported: " + ", ".join(missing))
    doubtful = [key for key, status in reported.items() if status in ("fail", "unsure")]
    if doubtful:
        reasons.append("checklist items failed or unsure: " + ", ".join(sorted(doubtful)))
    blockers = sum(1 for finding in answer["findings"] if finding["severity"] == "blocker")
    if blockers:
        reasons.append(f"{blockers} blocker finding(s)")
    return (REQUEST_CHANGES if reasons else APPROVE), reasons


def finding_text(finding):
    return f"**{finding['severity']}**: {finding['body']}"


def build_review(answer, diff, model, head_sha):
    """The reviews API payload for one verdict on one head."""
    event, reasons = decide(answer)
    anchors = right_lines(diff)
    comments, unplaced = [], []
    for finding in answer["findings"]:
        if finding["line"] in anchors.get(finding["path"], ()):
            comments.append({"path": finding["path"], "line": finding["line"], "side": "RIGHT",
                             "body": finding_text(finding)})
        else:
            unplaced.append(finding)
    reported = {item["item"]: item for item in answer["checklist"]}
    lines = [MARKER,
             f"**Agent review** - model `{model}` - verdict `{event}` - head `{head_sha}`", ""]
    if answer["verdict"] == APPROVE and event != APPROVE:
        lines += ["The reviewer proposed APPROVE; downgraded because "
                  + "; ".join(reasons) + ".", ""]
    lines += [answer["summary"].strip(), "", "| Check | Status | Note |", "| --- | --- | --- |"]
    for key, title in CHECKLIST.items():
        item = reported.get(key, {"status": "missing", "note": ""})
        note = item["note"].replace("\n", " ").replace("|", "\\|")
        lines.append(f"| {title} | {item['status']} | {note} |")
    if unplaced:
        lines += ["", "Findings not on a line of this diff:"]
        lines += [f"- `{f['path']}:{f['line']}` {finding_text(f)}" for f in unplaced]
    body = "\n".join(lines)
    if len(body) > BODY_LIMIT:
        body = body[:BODY_LIMIT] + "\n\n(truncated)"
    return {"commit_id": head_sha, "event": event, "body": body, "comments": comments}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--verdict", required=True, help="file holding the structured output")
    parser.add_argument("--diff", required=True, help="the PR's unified diff")
    parser.add_argument("--model", required=True)
    parser.add_argument("--head-sha", required=True)
    args = parser.parse_args(argv)
    with open(args.verdict, encoding="utf-8") as handle:
        raw = handle.read()
    with open(args.diff, encoding="utf-8", errors="replace") as handle:
        diff = handle.read()
    try:
        review = build_review(parse_verdict(raw), diff, args.model, args.head_sha)
    except VerdictError as error:
        print(f"agent_review: {error}", file=sys.stderr)
        return 1
    json.dump(review, sys.stdout)
    return 0


if __name__ == "__main__":
    sys.exit(main())
