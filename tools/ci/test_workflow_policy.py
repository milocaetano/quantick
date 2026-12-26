#!/usr/bin/env python3
"""Who runs when, read from the real workflow: python tools/ci/test_workflow_policy.py

Evaluates ci.yml's `if:` and `concurrency:` expressions against event
fixtures, so a predicate that stops matching the policy in
.claude/hooks/README.md ("Full CI at the exact head") fails here, not on a
pull request.
"""

from pathlib import Path
import re
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))

import run_job_tests as split  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
FULL = (ROOT / ".claude/hooks/full_ci.sh").read_text(encoding="utf-8")
JOBS = WORKFLOW.split("\njobs:\n", 1)[1]
SUPPLY_CHAIN = (ROOT / ".github/workflows/supply-chain.yml").read_text(encoding="utf-8")
MANIFEST = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
RUST_SETUP = (ROOT / ".github/actions/rust-setup/action.yml").read_text(encoding="utf-8")
FUZZ_MANIFEST = (ROOT / "fuzz/Cargo.toml").read_text(encoding="utf-8")


def expression(source, event):
    """Evaluate the workflow's small expression subset against an event fixture."""
    source = re.sub(r"(?:github|needs)\.[\w.*-]+", lambda m: repr(event[m[0]]), source)
    source = source.replace("&&", " and ").replace("||", " or ")
    source = re.sub(r"!(?!=)", " not ", source)
    return eval(" ".join(source.splitlines()), {"__builtins__": {}, "format": str.format,
                                                "contains": lambda values, value: value in values})


def event(name="pull_request", number=7, run=100, draft=False, action="synchronize",
          labels=(), label="", mode="build"):
    return {"github.workflow": "CI", "github.event_name": name,
            "github.event.pull_request.number": number, "github.run_id": run,
            "github.event.pull_request.draft": draft, "github.event.action": action,
            "github.event.pull_request.labels.*.name": labels,
            "github.event.label.name": label,
            "needs.classify.outputs.mode": mode}


def scalar(body, key):
    match = re.search(rf"^ +{re.escape(key)}: (.+)$", body, re.MULTILINE)
    if match is None:
        raise AssertionError(f"missing {key}")
    return match[1]


def folded_if(body):
    """A job's `if:`, inline or folded (`>-`), as one expression."""
    match = re.search(r"^    if: (?:&[\w-]+ )?>-\n(.*?)^    [\w-]+:", body, re.MULTILINE | re.DOTALL)
    if match:
        return match[1]
    inline = scalar(body, "if")
    # `*full-ci` is the YAML alias of the predicate `ci` anchors.
    return FULL_PREDICATE if inline == "*full-ci" else inline


JOB_BODIES = dict(re.findall(r"^  ([\w-]+):\n(.*?)(?=^  [\w-]+:\n|\Z)", JOBS, re.MULTILINE | re.DOTALL))
REQUIRED = re.search(r"^FULL_CI_CHECKS='([^']+)'", FULL, re.MULTILINE)[1].split()
RUST_JOBS = [job for job in REQUIRED if job != "gate"]
FULL_PREDICATE = re.search(r"^    if: &full-ci >-\n(.*?)^    [\w-]+:", JOB_BODIES["ci"],
                           re.MULTILINE | re.DOTALL)[1]


class WorkflowPolicy(unittest.TestCase):
    def test_only_superseded_pr_runs_cancel(self):
        policy = WORKFLOW.split("\nconcurrency:\n", 1)[1].split("\nenv:\n", 1)[0]
        group = scalar(policy, "group")
        cancel = scalar(policy, "cancel-in-progress")[3:-3]

        def evaluated(fixture):
            return re.sub(r"\$\{\{(.*?)\}\}", lambda m: str(expression(m[1], fixture)), group)

        self.assertTrue(expression(cancel, event()))
        self.assertEqual(evaluated(event(run=100)), evaluated(event(run=101)))
        self.assertNotEqual(evaluated(event(number=7)), evaluated(event(number=8)))
        unrelated = event(action="labeled", label="unrelated")
        self.assertFalse(expression(cancel, unrelated))
        self.assertNotEqual(evaluated(event()), evaluated(unrelated))
        self.assertTrue(expression(cancel, event(action="labeled", label="full-ci")))
        # Pushes to main share one group and never cancel: the run in progress
        # finishes and GitHub keeps only the newest one waiting.
        push = event(name="push", action="", run=100)
        self.assertFalse(expression(cancel, push))
        self.assertEqual(evaluated(push), evaluated(event(name="push", action="", run=101)))
        self.assertNotEqual(evaluated(push), evaluated(event()))
        self.assertNotEqual(evaluated(push), evaluated(unrelated))
        self.assertIn("\n  push:\n    branches: [main]\n", WORKFLOW)
        for name in ("workflow_dispatch", "schedule"):
            with self.subTest(event=name):
                self.assertFalse(expression(cancel, event(name=name)))
                self.assertNotEqual(evaluated(event(name=name, run=100)),
                                    evaluated(event(name=name, run=101)))

    def test_required_jobs_are_every_gated_job(self):
        self.assertEqual("gate", REQUIRED[0])
        self.assertEqual(set(REQUIRED) | {"classify", "rust-skip", "ci-ok"},
                         set(JOB_BODIES))
        self.assertIn("RUST_SKIP_CHECK='rust-skip'", FULL)

    def test_ci_ok_waits_on_every_full_job_and_never_skips(self):
        # A branch rule reads a skipped job as passing, so the one check it can
        # require runs on every event and waits on the whole verdict.
        body = JOB_BODIES["ci-ok"]
        needs = re.search(r"^    needs: \[(.*)\]$", body, re.MULTILINE)[1].split(", ")
        self.assertEqual(["classify", *REQUIRED, "rust-skip"], needs)
        self.assertEqual("always()", scalar(body, "if"))
        self.assertIn('sh .claude/hooks/full_ci.sh verify . "$HEAD_SHA"', body)

    def test_every_rust_job_waits_on_the_mode_alone(self):
        for name in RUST_JOBS:
            with self.subTest(job=name):
                body = JOB_BODIES[name]
                self.assertEqual("classify", scalar(body, "needs"))
                self.assertNotRegex(body, r"(?:always|failure|cancelled)\s*\(")
                self.assertNotIn("continue-on-error:", body)
                # No step of a full job is conditional, so a green job ran them all.
                self.assertNotRegex(body, r"(?m)^ {6,}(?:- )?if:")
        for name in set(REQUIRED) - {"gate", "ci"}:
            with self.subTest(job=name):
                self.assertEqual("*full-ci", scalar(JOB_BODIES[name], "if"))

    def test_the_gate_and_classify_run_on_every_validating_event(self):
        self.assertEqual(folded_if(JOB_BODIES["gate"]), folded_if(JOB_BODIES["classify"]))
        gate = folded_if(JOB_BODIES["gate"])
        for fixture, expected in [(event(name="push"), True), (event(), True),
                                  (event(draft=True), True),
                                  (event(action="ready_for_review"), True),
                                  (event(action="labeled", label="full-ci"), True),
                                  (event(action="labeled", label="unrelated"), False)]:
            with self.subTest(event=fixture):
                self.assertEqual(expected, expression(gate, fixture))

    def test_no_edit_event_starts_a_run(self):
        types = re.search(r"^    types: \[(.*)\]$", WORKFLOW, re.MULTILINE)[1].split(", ")
        self.assertNotIn("edited", types)

    def test_only_a_pr_into_the_default_branch_can_be_prose(self):
        decide = JOB_BODIES["classify"].split("name: Decide what this head needs", 1)[1]
        self.assertIn('elif [ "$BASE_REF" = "$DEFAULT_BRANCH" ]; then\n'
                      '              mode=$(python3 tools/ci/prose_only.py', decide)
        self.assertEqual("${{ github.event.repository.default_branch }}", scalar(decide, "DEFAULT_BRANCH"))
        self.assertEqual("${{ github.event.pull_request.base.ref }}", scalar(decide, "BASE_REF"))

    def test_the_gate_carries_the_fast_checks(self):
        gate = JOB_BODIES["gate"]
        # It waits on classify for the mode alone, and on nothing else.
        self.assertEqual("classify", scalar(gate, "needs"))
        self.assertNotIn("continue-on-error:", gate)
        self.assertIn("fetch-depth: 0", gate)
        # Only the drift step may be skipped, so a green gate ran all the rest.
        self.assertEqual(1, len(re.findall(r"(?m)^ {6,}(?:- )?if:", gate)))
        profile = "--config tools/ci/test-profile.toml"
        for step in ("cargo fmt --all -- --check || status=1",
                     "-exec rustfmt --edition 2024 --check {} + || status=1",
                     "        run: cargo run -q -p quantick-guards\n",
                     "cargo test -p quantick-guards",
                     "        run: cargo clippy --workspace --all-targets\n",
                     f"cargo test {profile} -p quantick-control -p quantick-operability\n",
                     f"cargo test {profile} -p quantick-control-wire --lib",
                     f"cargo test {profile} -p quantick-control-handlers --lib -- ui_behaviour_matrix::",
                     "sh .claude/hooks/guardrails_test.sh",
                     "python3 -m unittest discover tools/ci",
                     "command: check bans licenses advisories\n",
                     "crates=$(cargo run -q -p quantick-guards -- --wasm-crates)\n"
                     "          cargo check --target wasm32-unknown-unknown $crates\n",
                     "cargo test --target wasm32-wasip1 -p quantick-engine --test '*'\n",
                     "        run: cargo check --manifest-path fuzz/Cargo.toml --target-dir target/fuzz\n",
                     "        run: python3 tools/ci/run_job_tests.py\n"):
            with self.subTest(step=step):
                self.assertTrue(step in gate, step)
        # Format, then the compile verdict, come before everything else.
        self.assertLess(gate.index("cargo fmt --all"), gate.index("cargo clippy"))
        self.assertLess(gate.index("cargo clippy"), gate.index("cargo run -q -p quantick-guards"))
        # The guard and drift steps fail before the slower suites start.
        self.assertLess(gate.index("cargo test -p quantick-guards"), gate.index("guardrails_test.sh"))

    def test_classify_decides_the_mode_without_cargo_and_nothing_waits_on_gate(self):
        classify = JOB_BODIES["classify"]
        self.assertNotRegex(classify, r"(?m)^    (?:needs|continue-on-error):")
        self.assertIn("fetch-depth: 0", classify)
        self.assertIn('python3 tools/ci/prose_only.py --base "$BASE_SHA" --head "$HEAD_SHA" --search HEAD',
                      classify)
        self.assertNotIn("cargo", classify)
        self.assertNotIn("rust-setup", classify)
        self.assertNotIn("Decide what this head needs", JOB_BODIES["gate"])
        # `ci-ok` sums up the verdict, so it is the one job that waits on it.
        for name, body in JOB_BODIES.items():
            if name == "ci-ok":
                continue
            with self.subTest(job=name):
                self.assertNotRegex(body, r"(?m)^    needs: .*\bgate\b")

    def test_the_gate_owns_its_cache_alone(self):
        owners = [name for name, body in JOB_BODIES.items() if "cache-key: gate" in body]
        self.assertEqual(["gate"], owners)
        self.assertIn('save-cache: "true"', JOB_BODIES["gate"])

    def test_every_cache_has_one_writer_and_every_windows_job_its_own(self):
        writers = {}
        for name, body in JOB_BODIES.items():
            if "rust-setup" not in body:
                continue
            key = re.search(r"^ +cache-key: (.+)$", body, re.MULTILINE)
            key = key[1] if key else "linux"
            writers.setdefault(key, [])
            if 'save-cache: "true"' in body:
                writers[key].append(name)
        # release.yml restores `windows`, the app's libraries.
        self.assertEqual({"gate": ["gate"], "linux": ["harness"],
                          "windows": ["windows-app-tests"], "windows-tests": ["windows-tests"],
                          "windows-heavy-tests": ["windows-heavy-tests"],
                          "windows-transport": ["windows"]}, writers)
        # Only a green push to main writes one.
        self.assertIn("save-if: ${{ inputs.save-cache == 'true' && github.event_name == 'push' && "
                      "github.ref == 'refs/heads/main' }}", RUST_SETUP)
        self.assertIn('cache-on-failure: "false"', RUST_SETUP)

    def test_the_app_is_tested_with_and_without_the_harness(self):
        # Linux tests it with the harness, Windows without.
        for crate in ("ui-egui", "drawings"):
            linux = split.command(split.JOB_OF[split.LINUX][crate])
            self.assertIn(f"quantick-{crate}/harness", linux[-1].split(","))
            windows = split.JOB_OF[split.WINDOWS].get(crate, split.REST[split.WINDOWS])
            self.assertNotIn("--features", split.command(windows))
        # A test only a build without a feature has would run on no Linux job.
        # `not(any(feature = ..., test))` is fine: no test build compiles it.
        for crate in ("ui-egui", "drawings"):
            for path in (ROOT / "crates" / crate).rglob("*.rs"):
                with self.subTest(path=path.name):
                    self.assertNotRegex(path.read_text(encoding="utf-8"), r"\bnot\(\s*feature\b")

    def test_no_gate_names_an_old_harness_feature(self):
        # `--features harness` does not turn the old names on, so code behind
        # one would be missing from the capture binary without an error.
        old = re.compile(r'feature\s*=\s*"(?:quick-range|drawing|control|scenario)-harness"')
        for path in (ROOT / "crates").rglob("*.rs"):
            with self.subTest(path=path.name):
                self.assertNotRegex(path.read_text(encoding="utf-8"), old)

    def test_no_network_fetch_holds_the_rust_jobs(self):
        self.assertNotIn("pipx", JOB_BODIES["gate"])
        self.assertIn("pipx run ruff check --select F tools/ bridge/mt5/", JOB_BODIES["ci"])

    def test_every_job_in_the_split_runs_its_tests(self):
        # A row naming a job that never runs the script, or one of the other
        # platform, would drop the crate.
        listed = {(job, platform) for platform, rows in split.JOB_OF.items()
                  for job in (split.REST[platform], *rows.values())}
        line = "      - name: Test\n        run: python3 tools/ci/run_job_tests.py\n"
        self.assertEqual(listed, {(name, scalar(body, "runs-on")) for name, body in JOB_BODIES.items()
                                  if (body + "\n").count(line) == 1})
        self.assertEqual(len(listed), WORKFLOW.count("run_job_tests.py\n"))

    def test_fmt_runs_once_on_linux(self):
        linux_fmt = [name for name, body in JOB_BODIES.items()
                     if "cargo fmt --all -- --check" in body and "windows-latest" not in body]
        self.assertEqual(["gate"], linux_fmt)

    def test_clippy_runs_once_in_the_gate_with_warnings_denied(self):
        lint = [(name, line.strip()) for name, body in JOB_BODIES.items()
                for line in body.splitlines() if re.match(r"\s*(?:- )?(?:run: )?cargo clippy\b", line)]
        self.assertEqual([("gate", "run: cargo clippy --workspace --all-targets")], lint)
        # The deny level is the workspace's own lint table, not a flag.
        self.assertRegex(MANIFEST, r'(?m)^\[workspace\.lints\.rust\]\nwarnings = "deny"$')

    def test_full_jobs_preserve_event_coverage(self):
        fixtures = [(event(name="push"), True), (event(), True),
                    (event(draft=True), False),
                    (event(draft=True, labels=("full-ci",)), True),
                    (event(action="ready_for_review"), True),
                    (event(draft=True, action="labeled", label="full-ci"), True),
                    (event(action="labeled", label="unrelated"), False)]
        for fixture, expected in fixtures:
            with self.subTest(event=fixture):
                self.assertEqual(expected, expression(FULL_PREDICATE, fixture))

    def test_a_head_that_needs_no_build_runs_no_rust_job(self):
        for mode in ("prose", "reused"):
            for fixture in (event(mode=mode), event(draft=True, mode=mode),
                            event(action="ready_for_review", labels=("full-ci",), mode=mode),
                            event(draft=True, action="labeled", label="full-ci", mode=mode)):
                with self.subTest(mode=mode, event=fixture):
                    for name in RUST_JOBS:
                        self.assertFalse(expression(folded_if(JOB_BODIES[name]), fixture), name)
                    self.assertTrue(expression(folded_if(JOB_BODIES["rust-skip"]), fixture))
        self.assertFalse(expression(folded_if(JOB_BODIES["rust-skip"]), event()))
        self.assertEqual("classify", scalar(JOB_BODIES["rust-skip"], "needs"))

    def test_drift_runs_on_main_and_wherever_linux_tests_does_not(self):
        # linux-tests' workspace run covers the drift tests too, so
        # a pull request's gate skips them only where that job runs. On main
        # both run: main's gate writes the cache a draft's drift step restores.
        gate = JOB_BODIES["gate"]
        drift = re.search(r"- name: Generated-file drift\n        if: >-\n(.*?)^        run:",
                          gate, re.MULTILINE | re.DOTALL)[1]
        for mode in ("build", "prose", "reused"):
            for fixture in (event(name="push", mode=mode), event(mode=mode),
                            event(draft=True, mode=mode),
                            event(draft=True, labels=("full-ci",), mode=mode),
                            event(action="ready_for_review", mode=mode),
                            event(action="labeled", label="full-ci", labels=("full-ci",), mode=mode),
                            event(draft=True, action="labeled", label="full-ci",
                                  labels=("full-ci",), mode=mode)):
                with self.subTest(event=fixture):
                    self.assertTrue(expression(folded_if(gate), fixture))
                    on_main = fixture["github.event_name"] == "push"
                    self.assertEqual(on_main or not expression(FULL_PREDICATE, fixture),
                                     expression(drift, fixture))
        # None of the crates it leaves to other jobs is one the drift step tests.
        for crate in ("control", "operability", "control-wire", "control-handlers"):
            self.assertNotIn(crate, split.JOB_OF[split.LINUX])

    def test_every_test_job_compiles_with_the_ci_profile(self):
        # A job without it compiles for minutes longer and stays green.
        self.assertIn("tools/ci/test-profile.toml", split.command("ci"))
        for name in RUST_JOBS:
            for command in re.findall(r"run: (cargo (?:test|build) .*)", JOB_BODIES[name]):
                if command == "cargo build --workspace":
                    continue  # binary_hook_scan.py reads what the default profile builds.
                with self.subTest(job=name, command=command):
                    self.assertIn(" --config tools/ci/test-profile.toml ", command)

    def test_no_job_runs_on_drafts_alone(self):
        # The draft-only job is gone: a draft runs gate, and the full jobs
        # once it is ready or labelled `full-ci`.
        for name in set(JOB_BODIES) - {"classify", "gate", "rust-skip", "ci-ok"}:
            with self.subTest(job=name):
                self.assertFalse(expression(folded_if(JOB_BODIES[name]), event(draft=True)))

    def test_the_nightly_fuzz_runs_every_target(self):
        targets = re.findall(r'^\[\[bin\]\]\nname = "([\w-]+)"', FUZZ_MANIFEST, re.MULTILINE)
        self.assertIn("control_request_decode", targets)
        matrix = re.search(r"^        target:\n((?:          - [\w-]+\n)+)", SUPPLY_CHAIN, re.MULTILINE)[1]
        self.assertEqual(sorted(targets), sorted(re.findall(r"- ([\w-]+)", matrix)))
        # A pull request type-checks them and runs none.
        self.assertIn("cargo check --manifest-path fuzz/Cargo.toml", JOB_BODIES["gate"])
        self.assertNotIn("fuzz run", WORKFLOW)

    def test_ready_after_a_full_ci_label_reuses_only_a_finished_green_run(self):
        decide = JOB_BODIES["classify"].split("name: Decide what this head needs", 1)[1]
        self.assertIn('[ "$ACTION" = ready_for_review ] && [ "$FULL_CI_LABELLED" = true ]', decide)
        self.assertIn('QUANTICK_FULL_CI_FOR_REUSE=1 sh .claude/hooks/full_ci.sh verify . "$HEAD_SHA"',
                      decide)
        self.assertIn("contains(github.event.pull_request.labels.*.name, 'full-ci')",
                      scalar(decide, "FULL_CI_LABELLED"))
        self.assertIn("checks: read", JOB_BODIES["classify"])


if __name__ == "__main__":
    unittest.main()
