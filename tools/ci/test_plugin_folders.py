#!/usr/bin/env python3
"""Which plugin folder runs where: python tools/ci/test_plugin_folders.py"""

from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))

import plugin_folders  # noqa: E402


class PluginFolders(unittest.TestCase):
    def test_a_diff_runs_only_the_plugins_it_can_affect(self):
        dirs, crates = {"plugins/a", "crates/wire"}, {"wire"}
        for case, changed, affected, expected in [
                ("no diff", None, set(), True),
                ("its folder", ["plugins/a/src/lib.rs"], set(), True),
                ("a dependency", ["crates/wire/src/lib.rs"], set(), True),
                ("below a dependency", ["crates/base/src/lib.rs"], {"wire"}, True),
                ("the workflow", [".github/workflows/ci.yml"], set(), True),
                ("another plugin", ["plugins/ab/src/lib.rs"], {"other"}, False),
                ("unrelated", ["crates/other/src/lib.rs"], {"other"}, False)]:
            with self.subTest(case):
                self.assertEqual(expected, plugin_folders.wanted(changed, affected, dirs, crates))

    def test_only_a_folder_that_names_windows_needs_it(self):
        for name, text, expected in [
                ("lib.rs", "#[cfg(windows)]\nmod pipe;\n", True),
                ("lib.rs", "use std::os::windows::process::CommandExt;\n", True),
                ("Cargo.toml", "windows-sys = \"0.61\"\n", True),
                ("lib.rs", "// sliding windows\nfor w in v.windows(2) {}\n", False)]:
            with self.subTest(text=text), tempfile.TemporaryDirectory() as folder:
                Path(folder, name).write_text(text, encoding="utf-8")
                self.assertEqual(expected, plugin_folders.needs_windows(Path(folder)))


if __name__ == "__main__":
    unittest.main()
