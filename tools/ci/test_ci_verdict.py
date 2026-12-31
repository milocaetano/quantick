#!/usr/bin/env python3
"""CI verdict refs, end to end over a local bare origin: python tools/ci/test_ci_verdict.py"""

import json
import os
from pathlib import Path
import re
import socket
import subprocess
import tempfile
import unittest
from unittest import mock

import ci_verdict

ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = (ROOT / ".github/workflows/ci-verdict.yml").read_text(encoding="utf-8")
REPO = "owner/repo"


def run(id=1, conclusion="success", ended="10", **fields):
    status = "completed" if conclusion else "in_progress"
    return {"id": id, "run_attempt": 1, "status": status, "conclusion": conclusion,
            "updated_at": f"2026-01-01T00:{ended}:00Z", "event": "pull_request", "head_branch": "x",
            "path": ".github/workflows/ci.yml", "head_repository": {"full_name": REPO}, **fields}


class Decision(unittest.TestCase):
    def test_what_each_set_of_runs_says(self):
        for name, runs, expected in [
            ("green", [run()], "ok"),
            ("red", [run(conclusion="failure")], "fail"),
            ("timed out", [run(conclusion="timed_out")], "fail"),
            ("broken workflow file", [run(conclusion="startup_failure")], "fail"),
            ("replaced while waiting", [run(conclusion="cancelled")], "cancelled"),
            ("skipped judges nothing", [run(conclusion="skipped")], "cancelled"),
            ("running", [run(conclusion=None)], None),
            ("a label's run fails while the full run goes on",
             [run(1, None), run(2, "failure")], None),
            ("the full run ends after the label's run",
             [run(1, "success", "20"), run(2, "failure", "10")], "ok"),
            ("a later run ends red", [run(1, "success", "10"), run(2, "failure", "20")], "fail"),
            ("no run", [], None),
        ]:
            with self.subTest(name):
                found = ci_verdict.verdict(runs)
                self.assertEqual(found and found[0], expected)

    def test_which_runs_count(self):
        for name, fields, expected in [
            ("pull request", {}, True),
            ("push to main", {"event": "push", "head_branch": "main"}, True),
            ("push to another branch", {"event": "push"}, False),
            ("another event", {"event": "workflow_dispatch", "head_branch": "main"}, False),
            ("fork", {"head_repository": {"full_name": "other/repo"}}, False),
            ("deleted fork", {"head_repository": None}, False),
            ("another workflow named CI", {"path": ".github/workflows/other.yml"}, False),
        ]:
            with self.subTest(name):
                self.assertEqual(ci_verdict.counts(run(**fields), REPO, "main"), expected)

    def test_the_event_and_the_list_agree_on_the_newest_state(self):
        rerun = run(conclusion=None, run_attempt=2)
        for name, listed, own, expected in [
            ("list lags behind the event", [run(conclusion=None)], run(), "ok"),
            ("list misses the run", [], run(), "ok"),
            ("a re-run already started", [rerun], run(conclusion="failure"), None),
            ("a late `requested` event", [run()], run(conclusion=None), "ok"),
        ]:
            with self.subTest(name):
                found = ci_verdict.verdict(ci_verdict.with_event_run(listed, own))
                self.assertEqual(found and found[0], expected)


class Refs(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.origin, self.clone = self.folder / "origin.git", self.folder / "clone"
        self.git("init", "-q", "--bare", "-b", "dev", str(self.origin), cwd=self.folder)
        self.git("clone", "-q", str(self.origin), str(self.clone), cwd=self.folder)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(self.clone)
        self.sha = self.commit("feat: first (#7)")
        self.git("push", "-q", "origin", "HEAD:refs/heads/dev")

    def git(self, *args, cwd=None, **env):
        return subprocess.run(("git", *args), cwd=cwd or self.clone, check=True, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                              env={**os.environ, **env}).stdout.strip()

    def commit(self, message, **env):
        self.git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty",
                 "-m", message, **env)
        return self.git("rev-parse", "HEAD")

    def publish(self, own, listed=None):
        event = self.folder / "event.json"
        event.write_text(json.dumps({"workflow_run": {**own, "head_sha": self.sha},
                                     "repository": {"full_name": REPO, "default_branch": "main"}}))
        with mock.patch.dict(os.environ, GITHUB_EVENT_PATH=str(event)), \
                mock.patch.object(ci_verdict, "list_runs", return_value=listed or [own]), \
                mock.patch("builtins.print"):
            ci_verdict.publish()

    def verdicts(self):
        return [line.split()[1] for line in self.git("ls-remote", "origin", "refs/ci/*").splitlines()]

    def wait(self, *args, **env):
        done = subprocess.run(("sh", (ROOT / "tools/wait_ci.sh").as_posix(), *args), text=True,
                              stdout=subprocess.PIPE, cwd=self.clone,
                              env={**os.environ, "WAIT_CI_INTERVAL": "0", "WAIT_CI_TIMEOUT": "20", **env})
        self.assertEqual(len(done.stdout.splitlines()), 1, done.stdout)
        return done.returncode, done.stdout

    def test_each_outcome_replaces_the_last_and_the_script_reads_it(self):
        for own, state, code, text in [
            (run(41, "failure"), "fail", 1, "gh run view 41 --log-failed"),
            (run(42, "cancelled"), "cancelled", 2, "cancelled: "),
            (run(43), "ok", 0, "ok: "),
        ]:
            with self.subTest(state):
                self.publish(own)
                self.assertEqual(self.verdicts(), [f"refs/ci/{state}/{self.sha}"])
                got, line = self.wait("HEAD")
                self.assertEqual(got, code)
                self.assertIn(text, line)

    def test_a_new_run_clears_the_old_verdict_and_a_fork_writes_nothing(self):
        self.publish(run(1, "failure"))
        self.publish(run(2, None), [run(1, "failure"), run(2, None)])
        self.assertEqual(self.verdicts(), [])
        self.publish(run(3, head_repository={"full_name": "other/repo"}))
        self.assertEqual(self.verdicts(), [])

    def test_a_fetch_or_clone_never_brings_the_refs(self):
        self.publish(run())
        self.git("fetch", "-q", "origin")
        self.git("clone", "-q", str(self.origin), "second", cwd=self.folder)
        for clone in (self.clone, self.folder / "second"):
            self.assertEqual(self.git("for-each-ref", "refs/ci", cwd=clone), "")
            self.assertNotIn("ci/", self.git("branch", "-a", cwd=clone) + self.git("tag", cwd=clone))

    def test_the_sweep_deletes_only_old_verdicts(self):
        old = "a" * 40
        note = self.commit("old", GIT_COMMITTER_DATE="2020-01-01T00:00:00Z")
        self.git("push", "-q", "origin", f"{note}:refs/ci/ok/{old}")
        self.publish(run())
        with mock.patch("builtins.print"):
            ci_verdict.sweep()
        self.assertEqual(self.verdicts(), [f"refs/ci/ok/{self.sha}"])

    def test_the_script_never_hangs_without_a_verdict(self):
        code, line = self.wait("HEAD", WAIT_CI_TIMEOUT="0")
        self.assertEqual(code, 2)
        self.assertIn("no verdict ref appeared", line)
        self.commit("feat: not pushed")
        code, line = self.wait("HEAD")
        self.assertEqual(code, 2)
        self.assertIn("push it first", line)
        self.git("push", "-q", "origin", f"HEAD:refs/ci/ok/{self.git('rev-parse', 'HEAD')}")
        self.assertEqual(self.wait("HEAD")[0], 0, "a verdict counts once its branch is gone")
        self.assertEqual(self.wait("no-such-commit")[0], 2)

    def test_a_conflict_with_the_base_ends_the_wait(self):
        def write(text):
            (self.clone / "file").write_text(text)
            self.git("add", "file")
            return self.commit(text)

        self.git("checkout", "-q", "-b", "x")
        branch = write("branch")
        self.git("push", "-q", "origin", "x", "x:refs/pull/8/head", "x:refs/heads/other")
        self.git("checkout", "-q", "dev")
        self.assertIn("timeout", self.wait(branch, WAIT_CI_TIMEOUT="0")[1])
        self.assertIn("timeout", self.wait("--merged", "8", WAIT_CI_TIMEOUT="0")[1])
        write("dev")
        self.git("push", "-q", "origin", "dev")
        for args in ((branch,), ("--merged", "8")):
            with self.subTest(args):
                code, line = self.wait(*args)
                self.assertEqual(code, 2)
                self.assertIn("conflict: ", line)
        for sha, base in ((branch, "other"), (branch, "unknown"), ("0" * 40, "dev")):
            with self.subTest(sha=sha, base=base):
                self.assertIn("timeout", self.wait(sha, WAIT_CI_TIMEOUT="0", QUANTICK_BASE=base)[1])

    def test_a_server_that_never_answers_ends_the_wait(self):
        with socket.create_server(("127.0.0.1", 0)) as silent:
            self.git("remote", "set-url", "origin", f"http://127.0.0.1:{silent.getsockname()[1]}/x.git")
            for args in ((self.sha,), ("--merged", "99")):
                with self.subTest(args):
                    code, line = self.wait(*args, WAIT_CI_TIMEOUT="0", GIT_HTTP_LOW_SPEED_TIME="1")
                    self.assertEqual(code, 2)
                    self.assertRegex(line, "did not answer|git fetch failed")

    def test_a_merge_is_read_from_the_base(self):
        for message in ("Merge pull request #8 from owner/branch", "fix: follow #9 (#10)"):
            self.commit(message)
        self.git("push", "-q", "origin", "HEAD:refs/heads/dev")
        for number, code in (("7", 0), ("8", 0), ("10", 0), ("9", 2), ("1", 2)):
            with self.subTest(number):
                self.assertEqual(self.wait("--merged", number, WAIT_CI_TIMEOUT="0")[0], code)
        self.commit("fix: hotfix (#11)")
        self.git("push", "-q", "origin", "HEAD:refs/heads/main")
        self.assertEqual(self.wait("--merged", "11", WAIT_CI_TIMEOUT="0")[0], 2)
        self.assertEqual(self.wait("--merged", "11", WAIT_CI_TIMEOUT="0", QUANTICK_BASE="main")[0], 0)


class Workflow(unittest.TestCase):
    def test_the_write_token_never_meets_pull_request_code(self):
        self.assertEqual(re.findall(r"^ +ref: (.+)$", WORKFLOW, re.MULTILINE),
                         ["${{ github.event.repository.default_branch }}"])
        self.assertEqual(re.findall(r"^ +run: (.+)$", WORKFLOW, re.MULTILINE),
                         ["python3 tools/ci/ci_verdict.py publish", "python3 tools/ci/ci_verdict.py sweep"])
        self.assertIn("head_repository.full_name == github.repository", WORKFLOW)
        self.assertIn("permissions: {}", WORKFLOW)

    def test_it_follows_the_ci_workflow(self):
        ci = (ROOT / ci_verdict.CI_PATH).read_text(encoding="utf-8")
        self.assertRegex(ci, r"(?m)^name: CI$")
        self.assertIn("workflows: [CI]", WORKFLOW)


if __name__ == "__main__":
    unittest.main()
