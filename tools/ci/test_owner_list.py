#!/usr/bin/env python3
"""Tests for owner_list.py: python tools/ci/test_owner_list.py"""

from datetime import datetime, timedelta, timezone
import json
import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import owner_list  # noqa: E402

NOW = datetime(2026, 12, 25, 12, tzinfo=timezone.utc)


def ago(hours):
    return (NOW - timedelta(hours=hours)).isoformat().replace("+00:00", "Z")


def run(conclusion, hours):
    return {"status": "COMPLETED" if conclusion else "IN_PROGRESS", "conclusion": conclusion,
            "startedAt": ago(hours), "completedAt": ago(hours) if conclusion else None}


def pull(number=7, title="t", draft=False, mergeable="MERGEABLE", armed=None, pushed=5,
         runs=(("SUCCESS", 5),)):
    suites = [{"checkRuns": {"nodes": [run(*fields)]}} for fields in runs]
    return {"number": number, "title": title, "isDraft": draft, "mergeable": mergeable,
            "baseRefName": "main", "headRefName": "fix/x", "isCrossRepository": False,
            "headRepositoryOwner": {"login": "o"},
            "autoMergeRequest": armed and {"enabledAt": ago(armed)},
            "commits": {"nodes": [{"commit": {"committedDate": ago(pushed),
                                              "checkSuites": {"nodes": suites}}}]}}


def repository(*prs, issues=(), asked=(), listed=()):
    return {"list": {"nodes": list(listed)}, "issues": {"nodes": list(issues)},
            "asked": {"nodes": list(asked)},
            "pullRequests": {"totalCount": len(prs), "nodes": list(prs)}}


def sections(body):
    """{first word of each heading: its text}"""
    return {part.split()[0]: part for part in body.split("## ")[1:]}


class OwnerList(unittest.TestCase):
    def test_each_pr_lands_in_its_section(self):
        cases = [
            ("green, unarmed, 5 h", pull(), "Ready"),
            ("green for under 2 h", pull(runs=[("SUCCESS", 1)]), None),
            ("a newer green outranks an old red", pull(runs=[("SUCCESS", 5), ("FAILURE", 6)]), "Ready"),
            ("green and armed", pull(armed=1), None),
            ("conflict", pull(mergeable="CONFLICTING"), "Blocked"),
            ("draft conflict", pull(draft=True, mergeable="CONFLICTING"), "Blocked"),
            ("red for 5 h", pull(runs=[("FAILURE", 5)]), "Blocked"),
            ("red for 3 h", pull(runs=[("FAILURE", 3)]), None),
            ("red for 3 h but armed", pull(armed=4, runs=[("FAILURE", 3)]), "Blocked"),
            ("a draft is red by design", pull(draft=True, runs=[("FAILURE", 5)]), None),
            ("armed and green but still open", pull(armed=5), "Blocked"),
            ("armed, check running", pull(armed=5, runs=[(None, 1)]), None),
            ("armed, no check at all", pull(armed=5, runs=[]), "Blocked"),
            ("armed long ago, pushed just now", pull(armed=5, pushed=0, runs=[]), None),
            ("conflict not known yet", pull(mergeable="UNKNOWN"), None),
            ("old draft", pull(draft=True, pushed=25), "Idle"),
        ]
        for name, pr, expected in cases:
            with self.subTest(name):
                found = [key for key, text in sections(owner_list.render(repository(pr), NOW)).items()
                         if "| [#7]" in text]
                self.assertEqual([expected] if expected else [], found)

    def test_waiting_is_oldest_first_and_never_called_ready(self):
        issue = {"number": 1, "title": "new", "createdAt": ago(1), "body": "Do A.\nDefault: B."}
        asked = {"number": 7, "title": "old", "createdAt": ago(30), "headRefName": "fix/x",
                 "body": "<!-- hint -->\n## Goal\n\nDo C."}
        parts = sections(owner_list.render(repository(pull(pushed=25), issues=[issue], asked=[asked]), NOW))
        self.assertLess(parts["Waiting"].index("`Do C.`"), parts["Waiting"].index("`Do A.`"))
        self.assertNotIn("Default", parts["Waiting"])
        self.assertIn("None.", parts["Ready"])
        self.assertIn("None.", owner_list.render(
            repository(pull(draft=True, pushed=25), asked=[asked]), NOW).split("## Idle")[1])

    def test_foreign_text_stays_inert(self):
        body = owner_list.render(repository(pull(title="a`b | @someone\n#12 <img>")), NOW)
        self.assertIn("| `a'b / @someone #12 <img>` |", body)

    def test_publish_writes_only_the_bots_own_issue(self):
        def listed(number, pinned, kind="Bot", login="github-actions"):
            return {"number": number, "isPinned": pinned,
                    "author": {"__typename": kind, "login": login}}

        patch = ("api", "-X", "PATCH", f"repos/{owner_list.REPO}/issues/3")
        create = ("api", f"repos/{owner_list.REPO}/issues")
        cases = [("pinned", [listed(3, True)], [patch]),
                 ("unpinned", [listed(3, False)], [patch, ("issue", "pin", "3")]),
                 ("none", [], [create, ("issue", "pin", "9")]),
                 ("a person's issue comes first", [listed(1, True, "User", "o"), listed(3, True)], [patch])]
        for name, nodes, expected in cases:
            with self.subTest(name), mock.patch.object(
                    owner_list, "gh", return_value=json.dumps({"number": 9})) as gh:
                owner_list.publish(repository(listed=nodes), "text")
                calls = [call.args for call in gh.call_args_list]
                self.assertEqual(expected, [args[:len(want)] for args, want in zip(calls, expected)])
                self.assertEqual(len(expected), len(calls))


if __name__ == "__main__":
    unittest.main()
