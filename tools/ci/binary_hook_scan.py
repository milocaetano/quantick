#!/usr/bin/env python3
"""Assert that the default binary names no harness hook.

The shipped bytes, not the source. A default `cargo build --workspace` has
just produced `target/debug/quantick-app` and nothing has rebuilt it with a
feature, so every harness `QUANTICK_*` name the source declares must be absent
from it, and the composition root's own declared configuration must be present
— the control that proves the scan can see a name at all. No description may be
in it either: the text belongs to harness builds.

This used to be a heredoc inside `ci.yml` that called `re.search` once per
registry name. That is one pass over a half-gigabyte binary per name, and the
lookbehind in the pattern defeated the literal-prefix optimisation, so each
pass walked the file a byte at a time: 122 names, about nine seconds each,
eighteen minutes for a step whose whole job is a set comparison. It now reads
the binary once, collecting every `QUANTICK_*` run that begins at a boundary,
and compares sets. The verdict is unchanged — see `boundary_names` for why the
one-pass form and the per-name lookbehind accept exactly the same names.
"""

import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import hook_declarations  # noqa: E402  (sibling script, not a package)

PREFIX = b"QUANTICK_"
# The character class the old per-name pattern used on both sides.
NAME_BYTES = frozenset(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_")

# Prose, not a read: a published control wire description names the hook a
# capture drives the button with, so the string is in the default binary
# without the hook being readable there.
PROSE_ONLY = frozenset({"QUANTICK_LOAD_OLDER"})

DEFAULT_BINARY = pathlib.Path("target/debug/quantick-app")
# The composition root: its hooks are operator configuration, in every build.
LAUNCH = "crates/ui-egui/src/launch.rs"


def boundary_names(binary):
    """Every `QUANTICK_*` name in `binary` that stands on its own.

    The old form asked, per name N, whether some occurrence of N was preceded
    and followed by no name character. Equivalently: whether N is a maximal
    run of name characters that starts at a boundary. A run is maximal by
    construction here, because the scan consumes name characters to the end,
    so the trailing condition holds for free; the leading condition is the one
    byte tested below. Any other occurrence of N inside a longer run is
    preceded by a name character, which is exactly what the old lookbehind
    rejected, so neither form counts it.

    `bytes.find` is a memory-speed substring search, and the names are few, so
    this is one pass over the file rather than one pass per name.
    """
    found = set()
    start = binary.find(PREFIX)
    while start != -1:
        end = start + len(PREFIX)
        while end < len(binary) and binary[end] in NAME_BYTES:
            end += 1
        if start == 0 or binary[start - 1] not in NAME_BYTES:
            found.add(binary[start:end].decode("ascii"))
        start = binary.find(PREFIX, end)
    return found


def verdict(binary, declarations):
    """Return `(configuration, hooks, missing, present, described)`.

    `described` looks for the longest line of each configuration hook's
    description: those rows alone are compiled into a default build.
    """
    configuration = {hook.name for hook in declarations if hook.owner == LAUNCH}
    hooks = {hook.name for hook in declarations} - configuration
    names = boundary_names(binary)
    missing = sorted(name for name in configuration if name.encode() not in binary)
    present = sorted((hooks - PROSE_ONLY) & names)
    described = sorted(
        hook.name
        for hook in declarations
        if hook.owner == LAUNCH and max(hook.lines, key=len).encode() in binary
    )
    return configuration, hooks, missing, present, described


def main():
    configuration, hooks, missing, present, described = verdict(
        DEFAULT_BINARY.read_bytes(), hook_declarations.workspace()
    )
    if not configuration or missing:
        print(f"configuration missing from the binary: {missing}", file=sys.stderr)
        return 1
    if not hooks:
        print("no harness hook declaration was found to scan for", file=sys.stderr)
        return 1
    if present:
        print(f"harness hooks in the default binary: {present}", file=sys.stderr)
        return 1
    if described:
        print(f"hook descriptions in the default binary: {described}", file=sys.stderr)
        return 1
    print(
        f"{len(configuration)} configuration names present, "
        f"{len(hooks)} harness hooks and every description absent"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
