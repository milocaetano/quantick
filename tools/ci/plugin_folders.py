#!/usr/bin/env python3
"""Check every folder under plugins/, none of them by name.

    python tools/ci/plugin_folders.py

  * its own Cargo workspace: format, clippy, build and test, `--locked`, then
    its tests/test_*.py;
  * a member of the root workspace: its tests alone, so it gets no feature or
    crate another member turns on;
  * no Cargo.toml: it needs a plugin.toml, and its tests/test_* run.

crates/stores/tests/plugin_manifests.rs loads every plugin.toml. A folder whose
Rust names Windows runs on a Windows runner, every other one elsewhere. With
BASE_SHA set, a folder the diff cannot affect is skipped.
"""

import json
import os
from pathlib import Path
import re
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import affected_crates  # noqa: E402  (sibling script, not a package)

ROOT = Path(__file__).resolve().parents[2]
# A change to how plugins are checked checks them all.
RUNS_ALL = ("rust-toolchain.toml", ".github/workflows/ci.yml",
            "tools/ci/plugin_folders.py", "tools/ci/test-profile.toml")
WINDOWS = re.compile(r"cfg(_attr)?\(.*\bwindows\b|windows-sys|winapi|os::windows")


def needs_windows(folder):
    return any(WINDOWS.search(path.read_text(encoding="utf-8"))
               for pattern in ("*.rs", "Cargo.toml") for path in folder.rglob(pattern)
               if "target" not in path.relative_to(folder).parts)


def wanted(changed, affected, dirs, crates):
    """Whether a diff can affect the plugin built from `dirs` and `crates`;
    `changed` is None when there is no diff to judge by."""
    if changed is None or crates & set(affected):
        return True
    return any(path in RUNS_ALL or path.startswith(tuple(f"{d}/" for d in dirs))
               for path in changed)


def relative(path):
    return Path(path).resolve().relative_to(ROOT).as_posix()


def cargo_metadata(folder):
    """(own workspace?, the folder's package names, the directories they build from)."""
    meta = json.loads(subprocess.run(
        ("cargo", "metadata", "--format-version", "1", "--no-deps",
         "--manifest-path", str(folder / "Cargo.toml")),
        cwd=ROOT, check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout)
    inside = [p for p in meta["packages"] if Path(p["manifest_path"]).resolve().is_relative_to(folder)]
    dirs = {relative(Path(p["manifest_path"]).parent) for p in inside}
    dirs |= {relative(d["path"]) for p in inside for d in p["dependencies"] if d.get("path")}
    return Path(meta["workspace_root"]).resolve() == folder, [p["name"] for p in inside], dirs


def commands(folder):
    """(directories it builds from, the commands that check it)."""
    name = relative(folder)
    if (folder / "Cargo.toml").is_file():
        own, packages, dirs = cargo_metadata(folder)
        if not own:
            return dirs, [["cargo", "test", "--locked", "-p", package] for package in packages]
        manifest = ["--manifest-path", f"{name}/Cargo.toml"]
        build = manifest + ["--locked", "--workspace", "--target-dir", "target/plugins"]
        scripts = sorted(folder.glob("tests/test_*.py"))
        return dirs, [["cargo", "fmt", *manifest, "--all", "--", "--check"],
                      ["cargo", "clippy", *build, "--all-targets", "--", "-D", "warnings"],
                      ["cargo", "build", *build],
                      ["cargo", "test", *build],
                      *([sys.executable, relative(path)] for path in scripts)]
    if not (folder / "plugin.toml").is_file():
        raise SystemExit(f"{name} has no Cargo.toml and no plugin.toml")
    tests = sorted(path for path in folder.glob("tests/test_*") if path.is_file())
    unknown = [path.name for path in tests if path.suffix != ".py"]
    if unknown:
        raise SystemExit(f"{name}: no runner for {', '.join(unknown)}")
    return {name}, [[sys.executable, relative(path)] for path in tests]


def main():
    folders = [f for f in sorted((ROOT / "plugins").iterdir())
               if f.is_dir() and needs_windows(f) == (os.name == "nt")]
    if not folders:
        print("no plugin folder for this platform")
        return 0
    changed, affected, packages = None, set(), {}
    base = os.environ.get("BASE_SHA")
    if base:
        _, packages = affected_crates.metadata_workspace()
        # A plugin's prose builds nothing.
        changed = [p for p in affected_crates.changed_paths(ROOT, base, "HEAD")
                   if not (p.startswith("plugins/") and p.endswith(".md"))]
        affected = affected_crates.affected(changed, packages, affected_crates.git_referrers(ROOT, "HEAD"))
    failed = []
    for folder in folders:
        dirs, runs = commands(folder)
        crates = {n for n, info in packages.items() if info["dir"] in dirs}
        if not wanted(changed, affected, dirs, crates):
            print(f"== {relative(folder)}: the diff cannot affect it", flush=True)
            continue
        print(f"== {relative(folder)}: {len(runs)} command(s)", flush=True)
        for command in runs:
            print(" ".join(command), flush=True)
            if subprocess.run(command, cwd=ROOT).returncode:
                failed.append(f"{relative(folder)}: {' '.join(command)}")
    for line in failed:
        print(f"FAILED {line}", file=sys.stderr)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
