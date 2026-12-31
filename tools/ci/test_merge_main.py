#!/usr/bin/env python3
"""Tests for when tools/merge_main.sh refuses: python tools/ci/test_merge_main.py

Each case is a throwaway clone with stub `cargo` and `gh` first on PATH.
"""

import os
import subprocess
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "merge_main.sh")
FLAG = "--fixes-red-check"


class MergeMain(unittest.TestCase):
    def run_case(self, args=(), pushed=True, conflict=False, github="MERGEABLE", marker=False, base="dev"):
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as root:
            stubs, repo = os.path.join(root, "bin"), os.path.join(root, "repo")
            os.mkdir(stubs)
            for name, body in (("cargo", "exit 0"), ("gh", f'[ "$3" = work ] && echo {github}')):
                path = os.path.join(stubs, name)
                with open(path, "w", newline="\n") as stub:
                    stub.write(f"#!/bin/sh\n{body}\n")
                os.chmod(path, 0o755)
            env = dict(os.environ, PATH=stubs + os.pathsep + os.environ["PATH"], GIT_CONFIG_GLOBAL=os.devnull)
            env.pop("QUANTICK_BASE", None)
            if base != "dev":
                env["QUANTICK_BASE"] = base
            for role in ("AUTHOR", "COMMITTER"):
                env |= {f"GIT_{role}_NAME": "t", f"GIT_{role}_EMAIL": "t@example.com"}

            def git(*command, cwd=repo):
                return subprocess.run(("git", *command), cwd=cwd, env=env, check=True, capture_output=True, text=True).stdout

            def commit(name, text):
                with open(os.path.join(repo, name), "w") as file:
                    file.write(text)
                git("add", "-A")
                git("commit", "-qm", text)

            git("init", "-q", "--bare", "-b", base, "origin.git", cwd=root)
            git("clone", "-q", "origin.git", "repo", cwd=root)
            git("checkout", "-qB", base)
            os.makedirs(os.path.join(repo, "schemas", "control"))
            commit("schemas/control/a.json", "{}")
            git("push", "-q", "origin", base)
            git("checkout", "-qb", "work")
            commit("work.txt", "work")
            if pushed:
                git("push", "-q", "origin", "work")
            git("checkout", "-q", base)
            commit("work.txt" if conflict else "base.txt", "base")
            git("push", "-q", "origin", base)
            git("checkout", "-q", "work")
            if marker:
                open(os.path.join(repo, ".git", "merge-main-regenerate"), "w").close()
            done = subprocess.run(("sh", SCRIPT, *args), cwd=repo, env=env, capture_output=True, text=True)
            behind = int(git("rev-list", "--count", f"HEAD..origin/{base}"))
            merging = os.path.exists(os.path.join(repo, ".git", "MERGE_HEAD"))
            return done, "merged" if not behind else "merging" if merging else "untouched"

    def test_when_it_merges_and_when_it_refuses(self):
        rows = (
            ("a needless merge after the push", {}, 1, "untouched", "Refused"),
            ("the first merge before the push", {"pushed": False}, 0, "merged", ""),
            ("a text conflict", {"conflict": True}, 1, "merging", "work.txt"),
            ("a conflict only GitHub sees", {"github": "CONFLICTING"}, 0, "merged", ""),
            ("GitHub has no answer", {"github": "UNKNOWN"}, 1, "untouched", "Refused"),
            ("a red check with a reason", {"args": (FLAG, "gate: fixed by #1")}, 0, "merged", "gate: fixed by #1"),
            ("a red check without a reason", {"args": (FLAG,)}, 2, "untouched", "needs a reason"),
            ("an unknown flag", {"args": ("--force",)}, 2, "untouched", "usage"),
            ("an unfinished earlier run", {"marker": True}, 0, "merged", ""),
            ("a hotfix merges main", {"base": "main", "pushed": False}, 0, "merged", ""),
        )
        for name, case, code, state, text in rows:
            with self.subTest(name):
                done, left = self.run_case(**case)
                output = done.stdout + done.stderr
                self.assertEqual((done.returncode, left), (code, state), output)
                self.assertIn(text, output)


if __name__ == "__main__":
    unittest.main()
