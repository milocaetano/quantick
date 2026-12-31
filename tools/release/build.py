#!/usr/bin/env python
"""Build quantick with the plugins it ships beside the executable.

A local release build, extra arguments going to cargo:

    python tools/release/build.py
    python tools/release/build.py --debug --features harness

release.yml packs the same plugins into a package folder, each with the licence
notices of what it links:

    python tools/release/build.py --package <folder> --about <about.toml> [--target <triple>]
    python tools/release/build.py --list
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

# The plugins quantick ships, each a folder of `plugins/` with its own workspace.
SHIPPED = ["hyperliquid", "binance"]

ROOT = Path(__file__).resolve().parents[2]
NOTICES = "THIRD-PARTY-NOTICES"


def run(*command):
    subprocess.run(command, cwd=ROOT, check=True)


def output(*command):
    done = subprocess.run(command, cwd=ROOT, check=True, capture_output=True, encoding="utf-8")
    return done.stdout


def program(plugin):
    """The executable a plugin's manifest starts, as this system names it."""
    text = (ROOT / "plugins" / plugin / "plugin.toml").read_text(encoding="utf-8")
    name = re.search(r'^command = \["([^"]+)"\]', text, re.MULTILINE).group(1)
    return name + (".exe" if os.name == "nt" else "")


def target_dir():
    metadata = output("cargo", "metadata", "--no-deps", "--format-version", "1")
    return Path(json.loads(metadata)["target_directory"])


def ship(plugin, into, cargo_args):
    """Build `plugin` and put it in `into/plugins/<id>/`."""
    manifest = ROOT / "plugins" / plugin / "Cargo.toml"
    built = target_dir() / "plugins"
    run("cargo", "build", "--locked", "--manifest-path", str(manifest), "--target-dir", str(built), *cargo_args)
    folder = into / "plugins" / plugin
    folder.mkdir(parents=True, exist_ok=True)
    profile = "release" if "--release" in cargo_args else "debug"
    shutil.copy2(built / profile / program(plugin), folder / program(plugin))
    shutil.copy2(manifest.parent / "plugin.toml", folder / "plugin.toml")
    return folder


def write_notices(plugin, folder, about, target):
    """The licence texts of the crates `plugin` links, checked against its tree."""
    manifest = str(ROOT / "plugins" / plugin / "Cargo.toml")
    notices = folder / NOTICES
    only = ["--target", target] if target else []
    run("cargo", "about", "generate", "--locked", "--fail", *only, "--config", about,
        "--manifest-path", manifest, "--output-file", str(notices), "tools/release/notices.hbs")
    tree = output("cargo", "tree", "--locked", "--manifest-path", manifest, *only,
                  "--edges", "normal,no-proc-macro", "--prefix", "none")
    linked = set()
    for line in tree.splitlines():
        found = re.match(r"(?!quantick-)(\S+) v(\S+)", line)
        if found:
            name, version = found.groups()
            linked.add(f"- {name} {version}: https://crates.io/crates/{name}/{version}")
    if not linked:
        sys.exit(f"cargo tree listed no dependency of {plugin}")
    missing = linked - set(notices.read_text(encoding="utf-8").splitlines())
    if missing:
        sys.exit(f"no licence text for, in {plugin}:\n" + "\n".join(sorted(missing)))


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--package", type=Path, help="pack the plugins into this folder")
    parser.add_argument("--about", help="the cargo-about settings, for --package")
    parser.add_argument("--target", help="the triple the notices are for")
    parser.add_argument("--list", action="store_true", help="print the files a package holds")
    parser.add_argument("--debug", action="store_true", help="a debug build")
    options, cargo_args = parser.parse_known_args()
    profile = [] if options.debug else ["--release"]
    if options.list:
        for plugin in SHIPPED:
            for name in (program(plugin), "plugin.toml", NOTICES):
                print(f"plugins/{plugin}/{name}")
    elif options.package:
        if not options.about:
            parser.error("--package needs --about: a package ships its licence notices")
        for plugin in SHIPPED:
            folder = ship(plugin, options.package.resolve(), profile + cargo_args)
            write_notices(plugin, folder, options.about, options.target)
    else:
        run("cargo", "build", "-p", "quantick-ui-egui", *profile, *cargo_args)
        # `--features` and the like are the app's own.
        jobs = [argument for argument in cargo_args if argument.startswith(("-j", "--jobs=", "--locked", "--offline"))]
        for plugin in SHIPPED:
            folder = ship(plugin, target_dir() / ("debug" if options.debug else "release"), profile + jobs)
            print(f"shipped {folder}")


if __name__ == "__main__":
    main()
