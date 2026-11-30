#!/usr/bin/env python3
"""Tests for agent_review.py: python3 tools/ci/test_agent_review.py"""

import contextlib
import io
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import agent_review  # noqa: E402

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
        self.assertEqual(agent_review.right_lines(DIFF),
                         {"src/lib.rs": {1, 2, 3, 4, 11, 12}, "odd name.md": {1}})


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

    def test_cli_writes_nothing_for_a_malformed_verdict(self):
        with tempfile.TemporaryDirectory() as tmp:
            verdict_file = os.path.join(tmp, "verdict.json")
            diff_file = os.path.join(tmp, "pr.diff")
            with open(verdict_file, "w", encoding="utf-8") as handle:
                handle.write("")
            with open(diff_file, "w", encoding="utf-8") as handle:
                handle.write(DIFF)
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = agent_review.main(["--verdict", verdict_file, "--diff", diff_file,
                                          "--model", "m", "--head-sha", "s"])
        self.assertEqual((code, out.getvalue()), (1, ""))
        self.assertIn("no JSON verdict", err.getvalue())


if __name__ == "__main__":
    unittest.main()
