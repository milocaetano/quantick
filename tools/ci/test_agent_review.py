#!/usr/bin/env python3
"""Tests for agent_review.py: python3 tools/ci/test_agent_review.py"""

import contextlib
import io
import json
import os
import re
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import agent_review  # noqa: E402

WORKFLOW = os.path.join(HERE, "..", "..", ".github", "workflows", "agent-review.yml")

DIFF = """\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,4 @@
 fn a() {}
-fn b() {}
+fn b() -> u8 { 1 }
+++ looks like a header
 fn c() {}
@@ -10 +11,2 @@ fn tail
-old
+new
+newer
\\ No newline at end of file
diff --git a/gone.txt b/gone.txt
deleted file mode 100644
--- a/gone.txt
+++ /dev/null
@@ -1,2 +0,0 @@
-one
-two
diff --git "a/odd name.md" "b/odd name.md"
new file mode 100644
--- /dev/null
+++ "b/odd name.md"
@@ -0,0 +1 @@
+hello
"""


def verdict(verdict="APPROVE", statuses=None, findings=()):
    statuses = statuses or {key: "pass" for key in agent_review.CHECKLIST}
    return {"verdict": verdict, "summary": "Looks fine.",
            "checklist": [{"item": key, "status": status, "note": f"{key} note"}
                          for key, status in statuses.items()],
            "findings": list(findings)}


def finding(path="src/lib.rs", line=2, severity="follow-up", body="Name it."):
    return {"path": path, "line": line, "severity": severity, "body": body}


class RightLines(unittest.TestCase):
    def test_anchors_are_new_side_lines_shown_in_the_diff(self):
        # A form feed splits a line for splitlines(), ending the first hunk
        # early so its last added line reads as a "+++ b/x" header.
        form_feed = "+++ b/f\n@@ -0,0 +1,2 @@\n+a\x0c+b\n+++ b/x\n@@ -10,0 +11 @@\n+q\n"
        # Without the "\r" strip, an empty context line is no line at all.
        crlf = ("+++ b/f\r\n@@ -1,3 +1,3 @@\r\n a\r\n\r\n+b\r\n-c\r\n"
                "+++ b/g\r\n@@ -0,0 +1 @@\r\n+z\r\n")
        rows = [
            ("files, hunks, deletion, quoted path", DIFF,
             {"src/lib.rs": {1, 2, 3, 4, 11, 12}, "odd name.md": {1}}),
            ("form feed inside a line", form_feed, {"f": {1, 2, 11}}),
            ("CRLF line ends", crlf, {"f": {1, 2, 3}, "g": {1}}),
        ]
        for name, diff, expected in rows:
            with self.subTest(name):
                self.assertEqual(agent_review.right_lines(diff), expected, name)


class Decide(unittest.TestCase):
    def test_only_a_clean_approve_approves(self):
        all_pass = {key: "pass" for key in agent_review.CHECKLIST}
        rows = [
            ("clean approve", verdict(), "APPROVE"),
            ("follow-ups only", verdict(findings=[finding()]), "APPROVE"),
            ("n/a items", verdict(statuses={**all_pass, "schema_contract": "n/a"}), "APPROVE"),
            ("model requests changes", verdict("REQUEST_CHANGES"), "REQUEST_CHANGES"),
            ("a blocker", verdict(findings=[finding(severity="blocker")]), "REQUEST_CHANGES"),
            ("an unsure item", verdict(statuses={**all_pass, "determinism": "unsure"}),
             "REQUEST_CHANGES"),
            ("a failed item", verdict(statuses={**all_pass, "rank_guard": "fail"}),
             "REQUEST_CHANGES"),
            ("a missing item", verdict(statuses={k: "pass" for k in list(all_pass)[1:]}),
             "REQUEST_CHANGES"),
        ]
        for name, answer, expected in rows:
            with self.subTest(name):
                self.assertEqual(agent_review.decide(answer)[0], expected, name)


class ParseVerdict(unittest.TestCase):
    def test_malformed_answers_are_refused(self):
        good = verdict(findings=[finding()])
        rows = [
            ("empty output", ""),
            ("not JSON", "APPROVE"),
            ("not an object", "[]"),
            ("unknown verdict", json.dumps({**good, "verdict": "COMMENT"})),
            ("no summary", json.dumps({k: v for k, v in good.items() if k != "summary"})),
            ("unknown checklist item", json.dumps(
                {**good, "checklist": [{"item": "vibes", "status": "pass", "note": ""}]})),
            ("unknown status", json.dumps(
                {**good, "checklist": [{"item": "headless", "status": "ok", "note": ""}]})),
            ("line not an integer", json.dumps({**good, "findings": [finding(line="2")]})),
            ("line a boolean", json.dumps({**good, "findings": [finding(line=True)]})),
            ("unknown severity", json.dumps({**good, "findings": [finding(severity="nit")]})),
            ("an item reported twice", json.dumps(
                {**good, "checklist": [{"item": "determinism", "status": "fail", "note": ""}]
                 + good["checklist"]})),
        ]
        for name, raw in rows:
            with self.subTest(name):
                with self.assertRaises(agent_review.VerdictError, msg=name):
                    agent_review.parse_verdict(raw)


class BuildReview(unittest.TestCase):
    def test_places_what_it_can_and_records_model_verdict_and_head(self):
        answer = verdict(findings=[finding(line=3, severity="blocker", body="Wall clock."),
                                   finding(line=99, body="Off the diff."),
                                   finding(path="gone.txt", line=1, body="Deleted.")])
        review = agent_review.build_review(answer, DIFF, "model-x", "abc123")

        self.assertEqual(review["commit_id"], "abc123")
        self.assertEqual(review["event"], "REQUEST_CHANGES")
        self.assertEqual(review["comments"], [{"path": "src/lib.rs", "line": 3, "side": "RIGHT",
                                               "body": "**blocker**: Wall clock."}])
        body = review["body"]
        self.assertIn(agent_review.MARKER, body)
        self.assertIn("model `model-x` - verdict `REQUEST_CHANGES` - head `abc123`", body)
        self.assertIn("downgraded because 1 blocker finding(s)", body)
        self.assertIn("`src/lib.rs:99` **follow-up**: Off the diff.", body)
        self.assertIn("`gone.txt:1` **follow-up**: Deleted.", body)
        for title in agent_review.CHECKLIST.values():
            self.assertIn(f"| {title} | pass |", body)

    def test_flat_moves_every_finding_into_the_body(self):
        answer = verdict(findings=[finding(line=3, body="Placeable.")])
        review = agent_review.build_review(answer, DIFF, "m", "s", flat=True)

        self.assertEqual((review["event"], review["comments"]), ("APPROVE", []))
        self.assertIn("`src/lib.rs:3` **follow-up**: Placeable.", review["body"])

    def test_body_stays_under_the_cap(self):
        answer = verdict(findings=[finding(body="x" * 1000)] * 100)
        body = agent_review.build_review(answer, DIFF, "m", "s", flat=True)["body"]

        self.assertLessEqual(len(body), agent_review.BODY_LIMIT + len("\n\n(truncated)"))
        self.assertTrue(body.endswith("(truncated)"))


class Cli(unittest.TestCase):
    def run_cli(self, raw, diff=DIFF):
        with tempfile.TemporaryDirectory() as tmp:
            verdict_file = os.path.join(tmp, "verdict.json")
            diff_file = os.path.join(tmp, "pr.diff")
            with open(verdict_file, "w", encoding="utf-8") as handle:
                handle.write(raw)
            if diff is not None:
                with open(diff_file, "w", encoding="utf-8") as handle:
                    handle.write(diff)
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = agent_review.main(["--verdict", verdict_file, "--diff", diff_file,
                                          "--model", "m", "--head-sha", "s",
                                          "--run-url", "https://run/1"])
        return code, json.loads(out.getvalue()), err.getvalue()

    def test_no_usable_verdict_requests_changes(self):
        code, review, err = self.run_cli("", diff=None)

        self.assertEqual((code, review["event"], review["comments"]),
                         (agent_review.NO_VERDICT, "REQUEST_CHANGES", []))
        self.assertIn("no usable verdict", review["body"])
        self.assertIn("https://run/1", review["body"])
        self.assertIn("no JSON verdict", err)

    def test_a_verdict_becomes_its_review(self):
        code, review, _ = self.run_cli(json.dumps(verdict()))

        self.assertEqual((code, review["event"]), (0, "APPROVE"))


class Schema(unittest.TestCase):
    def test_workflow_schema_enumerates_the_same_vocabulary(self):
        with open(WORKFLOW, encoding="utf-8") as handle:
            schema = json.loads(re.search(r"--json-schema '([^']+)'", handle.read())[1])
        props = schema["properties"]
        item = props["checklist"]["items"]["properties"]
        found = props["findings"]["items"]["properties"]

        self.assertEqual(props["verdict"]["enum"], ["APPROVE", "REQUEST_CHANGES"])
        self.assertEqual(item["item"]["enum"], list(agent_review.CHECKLIST))
        self.assertEqual(item["status"]["enum"], list(agent_review.STATUSES))
        self.assertEqual(found["severity"]["enum"], list(agent_review.SEVERITIES))


if __name__ == "__main__":
    unittest.main()
