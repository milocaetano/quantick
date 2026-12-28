#!/usr/bin/env python3
"""Run the crate tests of the CI job this runs in: python3 tools/ci/run_job_tests.py

This file is the one list of which job tests which crate. To move a crate, edit
its row. A crate without a row, a new one included, is tested by its platform's
REST job, so every crate has exactly one job per platform.
"""

import os
import subprocess
import sys

LINUX = "ubuntu-latest"
WINDOWS = "windows-latest"

REST = {LINUX: "linux-tests", WINDOWS: "windows-tests"}

JOB_OF = {
    LINUX: {
        "broker-mt5": "gate",
        "drawings": "harness",
        "orderflow": "ci",
        "ui-egui": "harness",
    },
    WINDOWS: {
        "chart": "windows-heavy-tests",
        "control-handlers": "windows-app-tests",
        "control-local": "windows",
        "feed": "windows-heavy-tests",
        "feed-binance": "windows-heavy-tests",
        "feed-hyperliquid": "windows-heavy-tests",
        "feed-mt5": "windows-heavy-tests",
        "feed-plugin": "windows-heavy-tests",
        "guards": "windows-heavy-tests",
        "indicators": "windows-heavy-tests",
        "orderflow": "windows",
        "stores": "windows-app-tests",
        "ui-egui": "windows-app-tests",
        "workspace": "windows-heavy-tests",
    },
}

FEATURES = {"harness": "quantick-ui-egui/harness,quantick-drawings/harness"}


def command(job):
    """The `cargo test` command of one job; KeyError when the list has no such job."""
    cargo = ["cargo", "test", "--config", "tools/ci/test-profile.toml", "--no-fail-fast"]
    for platform, rows in JOB_OF.items():
        if job == REST[platform]:
            others = [crate for crate, owner in rows.items() if owner != job]
            return cargo + ["--workspace"] + [arg for crate in others for arg in ("--exclude", f"quantick-{crate}")]
        mine = [arg for crate, owner in rows.items() if owner == job for arg in ("-p", f"quantick-{crate}")]
        if mine:
            return cargo + mine + (["--features", FEATURES[job]] if job in FEATURES else [])
    raise KeyError(job)


if __name__ == "__main__":
    arguments = command(os.environ["GITHUB_JOB"]) + ["--", "--show-output"]
    print(" ".join(arguments), flush=True)
    sys.exit(subprocess.run(arguments).returncode)
