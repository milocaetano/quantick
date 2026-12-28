#!/usr/bin/env python3
"""Cases for the default-binary hook scan.

The scan itself reads a half-gigabyte artifact, so these run against bytes
built here. The first class of case is the one that matters: the fast one-pass
scan must accept exactly the names the per-name lookbehind accepted, because
the whole claim of the rewrite is that it changed the cost and not the
verdict. `reference_present` is that old form, kept as an oracle.
"""

import random
import re
import sys
import unittest

sys.path.insert(0, str(__import__("pathlib").Path(__file__).resolve().parent))

import binary_hook_scan as scan  # noqa: E402
from hook_declarations import ROOT, declared, workspace  # noqa: E402


def reference_present(binary, names):
    """The pre-rewrite test, verbatim in behaviour: one lookbehind per name."""
    return sorted(
        name
        for name in names
        if re.search(
            rb"(?<![A-Z0-9_])" + name.encode() + rb"(?![A-Z0-9_])",
            binary,
        )
    )


LAUNCH = """
quantick_feed::hooks::declare_hooks![
    /// `=<toml>`: the config file, never the user's `QUANTICK_CAPTURE`
    /// run
    "QUANTICK_CONFIG",
    /// feeds
    "QUANTICK_FEEDS"
];
    let other = "QUANTICK_NOT_DECLARED";
"""

HARNESS = """
/// crate::hooks::declare_hooks!["QUANTICK_EXAMPLE"];
quantick_operability::declare_hooks![
    /// a harness hook
    "QUANTICK_CAPTURE",
    /// a harness hook named in published prose
    "QUANTICK_LOAD_OLDER",
];
"""

DECLARATIONS = declared(LAUNCH, scan.LAUNCH) + declared(HARNESS, "crates/feed/src/lib.rs")


class BoundaryNames(unittest.TestCase):
    def test_a_name_on_its_own_is_found(self):
        self.assertIn("QUANTICK_CAPTURE", scan.boundary_names(b"\x00QUANTICK_CAPTURE\x00"))

    def test_a_name_at_offset_zero_is_found(self):
        self.assertIn("QUANTICK_CAPTURE", scan.boundary_names(b"QUANTICK_CAPTURE\x00"))

    def test_a_name_continued_on_the_right_is_a_different_name(self):
        found = scan.boundary_names(b"\x00QUANTICK_CAPTUREX\x00")
        self.assertNotIn("QUANTICK_CAPTURE", found)
        self.assertIn("QUANTICK_CAPTUREX", found)

    def test_a_name_preceded_by_a_name_character_is_rejected(self):
        self.assertEqual(set(), scan.boundary_names(b"\x00XQUANTICK_CAPTURE\x00"))

    def test_a_lowercase_neighbour_is_not_a_name_character(self):
        # The class the old pattern used is upper case, digits and underscore,
        # so a lowercase byte is a boundary like any other.
        self.assertIn("QUANTICK_CAPTURE", scan.boundary_names(b"xQUANTICK_CAPTUREx"))

    def test_several_names_in_one_buffer(self):
        buffer = b"\x00QUANTICK_A\x00padding\x00QUANTICK_B\x00"
        self.assertEqual({"QUANTICK_A", "QUANTICK_B"}, scan.boundary_names(buffer))


class MatchesTheOldScan(unittest.TestCase):
    """Random buffers, both forms, same answer."""

    def test_randomised_equivalence(self):
        names = [f"QUANTICK_{letter}" for letter in "ABCDEFGH"]
        neighbours = [b"", b"\x00", b"X", b"_", b"9", b"x", b"\xff"]
        rng = random.Random(20260919)
        for _ in range(200):
            pieces = []
            for _ in range(rng.randrange(0, 12)):
                name = rng.choice(names).encode()
                pieces.append(rng.choice(neighbours) + name + rng.choice(neighbours))
            binary = b"\x00".join(pieces)
            fast = sorted(set(names) & scan.boundary_names(binary))
            self.assertEqual(reference_present(binary, names), fast, binary)


class Declarations(unittest.TestCase):
    def test_a_row_is_a_name_with_the_lines_above_it(self):
        self.assertEqual(
            [
                ("QUANTICK_CONFIG", "a.rs",
                 (" `=<toml>`: the config file, never the user's `QUANTICK_CAPTURE`", " run")),
                ("QUANTICK_FEEDS", "a.rs", (" feeds",)),
            ],
            declared(LAUNCH, "a.rs"),
        )

    def test_the_workspace_parse_finds_every_declared_name(self):
        # A coarse second count: a name alone on its line, in a declaring file.
        names = [
            name
            for path in ROOT.glob("crates/*/src/**/*.rs")
            if (source := path.read_text(encoding="utf-8")).count("declare_hooks![\n    ///")
            for name in re.findall(r'^    "(QUANTICK_[A-Z0-9_]+)",?$', source, re.MULTILINE)
        ]
        self.assertGreater(len(names), 100)
        self.assertEqual(sorted(names), [hook.name for hook in workspace()])


class Verdict(unittest.TestCase):
    def test_a_clean_binary_passes(self):
        binary = b"\x00QUANTICK_CONFIG\x00QUANTICK_FEEDS\x00"
        configuration, hooks, missing, present, described = scan.verdict(binary, DECLARATIONS)
        self.assertEqual({"QUANTICK_CONFIG", "QUANTICK_FEEDS"}, configuration)
        self.assertEqual({"QUANTICK_CAPTURE", "QUANTICK_LOAD_OLDER"}, hooks)
        self.assertEqual(([], [], []), (missing, present, described))

    def test_a_harness_hook_in_the_binary_is_reported(self):
        binary = b"\x00QUANTICK_CONFIG\x00QUANTICK_FEEDS\x00QUANTICK_CAPTURE\x00"
        _, _, missing, present, _ = scan.verdict(binary, DECLARATIONS)
        self.assertEqual([], missing)
        self.assertEqual(["QUANTICK_CAPTURE"], present)

    def test_the_prose_hook_is_exempt(self):
        binary = b"\x00QUANTICK_CONFIG\x00QUANTICK_FEEDS\x00QUANTICK_LOAD_OLDER\x00"
        self.assertEqual([], scan.verdict(binary, DECLARATIONS)[3])

    def test_missing_configuration_is_reported(self):
        self.assertEqual(
            ["QUANTICK_FEEDS"], scan.verdict(b"\x00QUANTICK_CONFIG\x00", DECLARATIONS)[2]
        )

    def test_a_description_in_the_binary_is_reported(self):
        binary = b"\x00QUANTICK_CONFIG\x00QUANTICK_FEEDS feeds\n\x00"
        self.assertEqual(["QUANTICK_FEEDS"], scan.verdict(binary, DECLARATIONS)[4])


if __name__ == "__main__":
    unittest.main(verbosity=2)
