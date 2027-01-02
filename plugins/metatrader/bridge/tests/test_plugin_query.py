"""The plugin's one-shot reads, against a fake terminal.

Run: python plugins/metatrader/bridge/tests/test_plugin_query.py
"""
import contextlib
import io
import json
import sys
import types
import unittest

from harness import BRIDGE_DIR, FakeTerminal

sys.path.insert(0, str(BRIDGE_DIR))

import quantick_bridge  # noqa: E402
import quantick_bridge_attach  # noqa: E402
import quantick_bridge_core  # noqa: E402
import quantick_bridge_rates  # noqa: E402
import quantick_plugin_query as query  # noqa: E402

OFFSET_S = -10_800


class Terminal(FakeTerminal):
    TIMEFRAME_M5 = 5

    def initialize(self, _path):
        return True

    def shutdown(self):
        pass

    def symbol_info(self, _symbol):
        return types.SimpleNamespace(digits=0, visible=True)

    def symbols_get(self):
        return [types.SimpleNamespace(name="WIN$N", description="Mini index", trade_tick_size=5.0)]


def run(terminal, argv, running=("terminal64.exe",)):
    listed, quantick_bridge_attach.running_terminals = (
        quantick_bridge_attach.running_terminals,
        lambda: list(running),
    )
    saved = []
    for module in (query, quantick_bridge_core, quantick_bridge_rates, quantick_bridge):
        saved.append((module, module.mt5))
        module.mt5 = terminal
    measured, quantick_bridge.measure_utc_offset_s = (
        quantick_bridge.measure_utc_offset_s,
        lambda _symbol, _override: OFFSET_S,
    )
    out = io.StringIO()
    try:
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()):
            code = query.main(argv)
    finally:
        quantick_bridge.measure_utc_offset_s = measured
        for module, mt5 in saved:
            module.mt5 = mt5
        quantick_bridge_attach.running_terminals = listed
    return code, json.loads(out.getvalue()) if out.getvalue() else None


class PluginQueryTests(unittest.TestCase):
    def test_symbols_are_the_terminals_list(self):
        code, answer = run(Terminal(0, 0), ["symbols"])
        self.assertEqual(code, 0)
        self.assertEqual(
            answer["symbols"],
            [{"symbol": "WIN$N", "description": "Mini index", "tick_size": "5"}],
        )

    def test_candles_are_in_utc_and_end_before_before_ms(self):
        newest_server_s = 1_800_000_000
        newest_utc_ms = (newest_server_s - OFFSET_S) * 1000
        code, answer = run(
            Terminal(10, newest_server_s),
            ["candles", "--symbol", "WIN$N", "--interval-ms", "60000",
             "--span-ms", "180000", "--before-ms", str(newest_utc_ms)],
        )
        self.assertEqual(code, 0)
        self.assertEqual(answer["interval_ms"], 60_000)
        self.assertEqual(
            [row[0] for row in answer["candles"]],
            [newest_utc_ms - 180_000, newest_utc_ms - 120_000, newest_utc_ms - 60_000],
        )

    def test_no_package_is_an_error_not_an_empty_list(self):
        code, answer = run(None, ["symbols"])
        self.assertEqual((code, answer), (2, None))


if __name__ == "__main__":
    unittest.main()
