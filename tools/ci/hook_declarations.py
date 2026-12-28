#!/usr/bin/env python3
"""The launch hooks the source declares, read without building anything.

    python tools/ci/hook_declarations.py [word]...

Prints one line per `declare_hooks!` row, name order: name, owner file and
description, as a harness build's `quantick-app --dump-hook-registry` does.
With words, only the lines holding every one of them, case ignored.
"""

import pathlib
import re
import sys
from typing import NamedTuple

ROOT = pathlib.Path(__file__).resolve().parents[2]
MACRO = re.compile(r"^(?:\w+::)*declare_hooks!\[\n(.*?)^\];", re.DOTALL | re.MULTILINE)
ROW = re.compile(r'((?:^ *///.*\n)+) *"(QUANTICK_[A-Z0-9_]+)"', re.MULTILINE)


class Hook(NamedTuple):
    name: str
    owner: str
    # The description's source lines, as the compiler stores them.
    lines: tuple


def declared(source, owner):
    """The hooks the `declare_hooks!` lists in one file's `source` declare."""
    return [
        Hook(name, owner, tuple(line.strip().removeprefix("///") for line in docs.splitlines()))
        for body in MACRO.findall(source)
        for docs, name in ROW.findall(body)
    ]


def workspace(root=ROOT):
    """Every declared hook, in name order."""
    hooks = []
    for path in sorted(root.glob("crates/*/src/**/*.rs")):
        source = path.read_text(encoding="utf-8")
        if "declare_hooks![" in source:
            hooks += declared(source, path.relative_to(root).as_posix())
    return sorted(hooks)


def main(words):
    sys.stdout.reconfigure(encoding="utf-8")
    for hook in workspace():
        line = f"{hook.name} ({hook.owner}): {' '.join(' '.join(hook.lines).split())}"
        if all(word.lower() in line.lower() for word in words):
            print(line)


if __name__ == "__main__":
    main(sys.argv[1:])
