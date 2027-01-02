"""Reads attach only to a running terminal: `initialize` would launch one.

Run: python plugins/metatrader/bridge/tests/test_attach.py
"""
import contextlib
import io
import json
import os
import sys
import tempfile
import types
import unittest
from pathlib import Path

from harness import BRIDGE_DIR

sys.path.insert(0, str(BRIDGE_DIR))
sys.path.insert(0, str(BRIDGE_DIR.parent / "tools"))

import export_session  # noqa: E402
import quantick_bridge_attach as attaching  # noqa: E402
import quantick_bridge_core  # noqa: E402
import quantick_plugin_query as query  # noqa: E402
import record_ticks  # noqa: E402


class Package(types.SimpleNamespace):
    """A `MetaTrader5` package that notes every `initialize`."""

    def __init__(self, attaches=(), lists=None):
        super().__init__()
        self.asked = []
        self.attaches = attaches
        self.lists = lists or {}

    def initialize(self, path=None):
        self.asked.append(path)
        return path in self.attaches

    def symbol_info(self, symbol):
        return True if symbol in self.lists.get(self.asked[-1], ()) else None

    def symbols_get(self):
        return [types.SimpleNamespace(name=name, description="", trade_tick_size=0)
                for name in self.lists.get(self.asked[-1], ())]

    def last_error(self):
        return (-10005, "IPC timeout")

    def shutdown(self):
        pass


@contextlib.contextmanager
def machine(package, running):
    """`package` as `MetaTrader5`, on a machine running the terminals given."""
    saved = (attaching.running_terminals, query.mt5, quantick_bridge_core.mt5,
             sys.modules.get("MetaTrader5"), sys.argv)
    attaching.running_terminals = lambda: list(running)
    query.mt5 = quantick_bridge_core.mt5 = package
    sys.modules["MetaTrader5"] = package
    said = io.StringIO()
    try:
        with contextlib.redirect_stderr(said), contextlib.redirect_stdout(io.StringIO()):
            yield said
    finally:
        (attaching.running_terminals, query.mt5, quantick_bridge_core.mt5,
         sys.modules["MetaTrader5"], sys.argv) = saved


class AttachTests(unittest.TestCase):
    def test_no_terminal_running_is_said_and_initialize_is_never_called(self):
        candles = ["candles", "--symbol", "WING27", "--interval-ms", "60000", "--span-ms", "60000"]
        with tempfile.TemporaryDirectory() as tmp:
            ticks = ["record_ticks.py", "--out", str(Path(tmp) / "ticks.ndjson")]

            def record():
                sys.argv = ticks
                return record_ticks.main()

            def download():
                with self.assertRaises(SystemExit) as stopped:
                    export_session.load_mt5()
                return stopped.exception.code

            for row, read in [
                ("symbols", lambda: query.main(["symbols"])),
                ("candles", lambda: query.main(candles)),
                ("past days", download),
                ("recorded ticks", record),
            ]:
                package = Package()
                with machine(package, []) as said:
                    self.assertEqual(read(), 2, row)
                self.assertEqual(package.asked, [], row)
                self.assertIn(attaching.NOT_OPEN, said.getvalue(), row)
            with machine(Package(), []) as said:
                with self.assertRaises(SystemExit):
                    export_session.load_mt5()
            self.assertEqual(json.loads(said.getvalue())["headline"], attaching.NOT_OPEN)

    def test_only_running_terminals_are_named_until_one_attaches(self):
        running = ["C:/A/terminal64.exe", "C:/B/terminal64.exe", "C:/C/terminal64.exe"]
        package = Package(attaches=running[1:])
        with machine(package, running):
            self.assertIsNone(attaching.attach(package))
        self.assertEqual(package.asked, running[:2])

        package = Package()
        with machine(package, running[:1]):
            self.assertEqual(attaching.attach(package), (-10005, "IPC timeout"))
        self.assertEqual(package.asked, running[:1])

    def test_a_symbol_of_the_second_terminal_is_listed_and_read_there(self):
        first, second = running = ["C:/A/terminal64.exe", "C:/B/terminal64.exe"]
        lists = {first: ["WDO$N", "WIN$N"], second: ["WIN$N", "WING27"]}
        package = Package(attaches=running, lists=lists)
        with machine(package, running):
            found = query.symbols(None)["symbols"]
        self.assertEqual([one["symbol"] for one in found], ["WDO$N", "WIN$N", "WING27"])

        for symbol, attached_to in [("WING27", second), ("WIN$N", first), ("XYZ", first)]:
            package = Package(attaches=running, lists=lists)
            with machine(package, running):
                self.assertIsNone(attaching.attach(package, symbol), symbol)
            self.assertEqual(package.asked[-1], attached_to, symbol)

    @unittest.skipUnless(os.name == "nt", "the package is Windows only")
    def test_a_running_program_is_listed_with_its_path(self):
        import ctypes
        from ctypes import wintypes

        # The kernel's own name for this process: `sys.executable` may be a link.
        kernel = ctypes.WinDLL("kernel32")
        kernel.GetCurrentProcess.restype = wintypes.HANDLE
        kernel.QueryFullProcessImageNameW.argtypes = [
            wintypes.HANDLE, wintypes.DWORD, wintypes.LPWSTR, ctypes.POINTER(wintypes.DWORD)]
        image = ctypes.create_unicode_buffer(32_768)
        length = wintypes.DWORD(len(image))
        self.assertTrue(kernel.QueryFullProcessImageNameW(
            kernel.GetCurrentProcess(), 0, image, ctypes.byref(length)))
        name = os.path.basename(image.value)
        self.assertIn(image.value, attaching.running_terminals(name), name)
        self.assertEqual(attaching.running_terminals("no-such-program.exe"), [])


if __name__ == "__main__":
    unittest.main()
