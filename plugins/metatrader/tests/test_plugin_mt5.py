"""Unit and loopback integration tests for the MetaTrader 5 provider plugin."""

from __future__ import annotations

import json
from pathlib import Path
import socket
import sys
import tempfile
import threading
import time
import tomllib
import unittest
from typing import Any

PLUGIN_DIR = Path(__file__).resolve().parents[1]
if str(PLUGIN_DIR) not in sys.path:
    sys.path.insert(0, str(PLUGIN_DIR))

import quantick_plugin_mt5 as plugin  # noqa: E402


class FakeMt5Backend:
    """Deterministic in-memory MT5 backend for CI tests without a terminal."""

    def __init__(
        self,
        *,
        package_available: bool = True,
        terminal_ready: bool = True,
        symbols: dict[str, plugin.SymbolInfo] | None = None,
        ticks: dict[str, list[plugin.TickRecord]] | None = None,
        rates: dict[tuple[str, int], list[plugin.RateBar]] | None = None,
        books: dict[str, list[plugin.BookEntry]] | None = None,
        max_rates_page: int = 20_000,
    ) -> None:
        self.package_available = package_available
        self.terminal_ready = terminal_ready
        self.initialized = False
        self.shutdown_called = False
        self.symbols: dict[str, plugin.SymbolInfo] = dict(symbols or {})
        self.ticks: dict[str, list[plugin.TickRecord]] = {
            k: list(v) for k, v in (ticks or {}).items()
        }
        self.rates: dict[tuple[str, int], list[plugin.RateBar]] = {
            k: list(v) for k, v in (rates or {}).items()
        }
        self.books: dict[str, list[plugin.BookEntry]] = {
            k: list(v) for k, v in (books or {}).items()
        }
        self.max_rates_page = max_rates_page
        self.book_subscriptions: set[str] = set()
        self.book_released: list[str] = []
        self._last_error: tuple[int, str] = (1, "Success")
        self._lock = threading.Lock()

    def is_available(self) -> tuple[bool, str | None]:
        if not self.package_available:
            return (False, "MetaTrader5 package is not installed")
        return (True, None)

    def initialize(self) -> bool:
        if not self.package_available or not self.terminal_ready:
            self._last_error = (-10005, "IPC timeout: terminal closed")
            return False
        self.initialized = True
        return True

    def shutdown(self) -> None:
        self.shutdown_called = True
        self.initialized = False

    def terminal_connected(self) -> bool:
        return self.package_available and self.terminal_ready and self.initialized

    def last_error(self) -> tuple[int, str]:
        return self._last_error

    def symbol_info(self, symbol: str) -> plugin.SymbolInfo | None:
        with self._lock:
            return self.symbols.get(symbol)

    def symbol_select(self, symbol: str, enable: bool) -> bool:
        with self._lock:
            return symbol in self.symbols

    def symbol_info_tick(self, symbol: str) -> plugin.TickRecord | None:
        with self._lock:
            seq = self.ticks.get(symbol, [])
            return seq[-1] if seq else None

    def symbols_get(self, group: str | None = None) -> list[plugin.SymbolInfo]:
        with self._lock:
            return list(self.symbols.values())

    def _filter_flags(
        self, records: list[plugin.TickRecord], flags: int
    ) -> list[plugin.TickRecord]:
        if flags == plugin.COPY_TICKS_TRADE:
            return [r for r in records if (r.flags & plugin.FLAG_LAST) != 0]
        return list(records)

    def copy_ticks_from(
        self, symbol: str, from_s: int, count: int, flags: int
    ) -> list[plugin.TickRecord] | None:
        if not self.terminal_connected():
            return None
        with self._lock:
            records = self._filter_flags(self.ticks.get(symbol, []), flags)
            from_ms = from_s * 1000
            matched = [r for r in records if r.time_msc >= from_ms]
            return matched[:count]

    def copy_ticks_range(
        self, symbol: str, from_s: int, to_s: int, flags: int
    ) -> list[plugin.TickRecord] | None:
        if not self.terminal_connected():
            return None
        with self._lock:
            records = self._filter_flags(self.ticks.get(symbol, []), flags)
            from_ms = from_s * 1000
            to_ms = to_s * 1000 + 999
            return [r for r in records if from_ms <= r.time_msc <= to_ms]

    def copy_rates_from(
        self, symbol: str, timeframe: int, from_s: int, count: int
    ) -> list[plugin.RateBar] | None:
        if not self.terminal_connected():
            return None
        if count > self.max_rates_page:
            self._last_error = (plugin.MT5_INVALID_PARAMS, "Terminal: Invalid params")
            return None
        with self._lock:
            bars = self.rates.get((symbol, timeframe), [])
            eligible = [b for b in bars if b.time_s <= from_s]
            return eligible[-count:] if count > 0 else []

    def market_book_add(self, symbol: str) -> bool:
        if not self.terminal_connected() or symbol not in self.symbols:
            self._last_error = (-1, "Book unavailable")
            return False
        with self._lock:
            self.book_subscriptions.add(symbol)
        return True

    def market_book_release(self, symbol: str) -> bool:
        with self._lock:
            self.book_subscriptions.discard(symbol)
            self.book_released.append(symbol)
        return True

    def market_book_get(self, symbol: str) -> list[plugin.BookEntry] | None:
        with self._lock:
            return list(self.books.get(symbol, []))

    # -- Helpers for tests to mutate live market state ----------------------

    def push_ticks(
        self, symbol: str, new_ticks: list[plugin.TickRecord], session_deals: int | None = None
    ) -> None:
        with self._lock:
            self.ticks.setdefault(symbol, []).extend(new_ticks)
            if session_deals is not None and symbol in self.symbols:
                old = self.symbols[symbol]
                self.symbols[symbol] = plugin.SymbolInfo(
                    name=old.name,
                    digits=old.digits,
                    trade_tick_size=old.trade_tick_size,
                    ticks_bookdepth=old.ticks_bookdepth,
                    visible=old.visible,
                    basis=old.basis,
                    description=old.description,
                    session_deals=session_deals,
                    session_price_settlement=old.session_price_settlement,
                )

    def set_book(self, symbol: str, entries: list[plugin.BookEntry]) -> None:
        with self._lock:
            self.books[symbol] = list(entries)


class MockPluginHost:
    """Loopback TCP server simulating the Quantick Plugin Host."""

    def __init__(self) -> None:
        self._server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self._server.bind(("127.0.0.1", 0))
        self._server.listen(1)
        self.port = self._server.getsockname()[1]
        self._conn: socket.socket | None = None
        self._inbox = b""
        self._accepted = threading.Event()
        self._accept_thread = threading.Thread(target=self._accept, daemon=True)
        self._accept_thread.start()

    def _accept(self) -> None:
        try:
            conn, _ = self._server.accept()
            conn.settimeout(3.0)
            self._conn = conn
            self._accepted.set()
        except OSError:
            pass

    def wait_connected(self, timeout: float = 3.0) -> None:
        if not self._accepted.wait(timeout):
            raise TimeoutError("Plugin did not connect to mock host")

    def send(self, msg: dict[str, Any]) -> None:
        assert self._conn is not None
        self._conn.sendall(
            json.dumps(msg, separators=(",", ":")).encode("utf-8") + b"\n"
        )

    def recv(self, timeout: float = 3.0) -> dict[str, Any]:
        assert self._conn is not None
        self._conn.settimeout(timeout)
        while b"\n" not in self._inbox:
            chunk = self._conn.recv(4096)
            if not chunk:
                raise EOFError("Plugin closed connection")
            self._inbox += chunk
        line, self._inbox = self._inbox.split(b"\n", 1)
        return json.loads(line.decode("utf-8"))

    def recv_until(
        self, predicate, *, timeout: float = 3.0
    ) -> tuple[dict[str, Any], list[dict[str, Any]]]:
        deadline = time.monotonic() + timeout
        seen: list[dict[str, Any]] = []
        while time.monotonic() < deadline:
            remaining = max(0.05, deadline - time.monotonic())
            msg = self.recv(timeout=remaining)
            seen.append(msg)
            if predicate(msg):
                return (msg, seen)
        raise TimeoutError(f"Timed out waiting for message; seen={seen}")

    def close(self) -> None:
        if self._conn is not None:
            try:
                self._conn.close()
            except OSError:
                pass
        try:
            self._server.close()
        except OSError:
            pass


class PluginMt5TestCase(unittest.TestCase):
    """End-to-end protocol tests over loopback TCP with FakeMt5Backend."""

    def setUp(self) -> None:
        self._tmpdir = tempfile.TemporaryDirectory()
        self.secret_path = Path(self._tmpdir.name) / "plugin.secret"
        self.token = "a1b2c3d4e5f60718293a4b5c6d7e8f90"
        self.secret_path.write_text(self.token + "\n", encoding="utf-8")
        self.host = MockPluginHost()
        self._plugin_thread: threading.Thread | None = None
        self._exit_code: int | None = None

    def tearDown(self) -> None:
        self.host.close()
        if self._plugin_thread is not None and self._plugin_thread.is_alive():
            self._plugin_thread.join(timeout=3.0)
        self._tmpdir.cleanup()

    def start_plugin(
        self,
        backend: FakeMt5Backend,
        extra_args: list[str] | None = None,
    ) -> dict[str, Any]:
        argv = [
            "--host",
            "127.0.0.1",
            "--port",
            str(self.host.port),
            "--secret-file",
            str(self.secret_path),
            "--tick-poll-ms",
            "10",
            "--book-poll-ms",
            "5",
            "--book-min-interval-ms",
            "5",
            *(extra_args or []),
        ]

        def _runner() -> None:
            self._exit_code = plugin.run_plugin(argv=argv, backend=backend)

        self._plugin_thread = threading.Thread(target=_runner, daemon=True)
        self._plugin_thread.start()
        self.host.wait_connected()
        return self.host.recv()

    def shutdown_plugin(self) -> int:
        self.host.send({"type": "shutdown"})
        assert self._plugin_thread is not None
        self._plugin_thread.join(timeout=3.0)
        self.assertFalse(self._plugin_thread.is_alive(), "Plugin did not exit on shutdown")
        assert self._exit_code is not None
        return self._exit_code

    # -- Tests --------------------------------------------------------------

    def test_plugin_manifest_is_valid_toml(self) -> None:
        manifest_path = PLUGIN_DIR / "plugin.toml"
        data = tomllib.loads(manifest_path.read_text("utf-8"))
        self.assertEqual(data["schema"], 1)
        self.assertEqual(data["id"], "metatrader5")
        self.assertEqual(data["short_name"], "MT5")
        self.assertEqual(data["chip"], "5")
        self.assertEqual(data["capabilities"], ["market_data"])
        self.assertTrue(data["single_connection"])
        self.assertTrue(data["bridged"])
        self.assertEqual(data["command"], ["python", "quantick_plugin_mt5.py"])

    def test_hello_auth_ping_pong_and_shutdown(self) -> None:
        backend = FakeMt5Backend()
        hello = self.start_plugin(backend, ["--utc-offset-s", "-10800"])

        self.assertEqual(hello["type"], "hello")
        self.assertEqual(hello["protocol"], 1)
        self.assertEqual(hello["plugin_id"], "metatrader5")
        self.assertEqual(hello["version"], "0.1.0")
        self.assertEqual(hello["secret"], self.token)
        self.assertEqual(hello["data_mode"], "realtime")
        self.assertTrue(hello["capabilities"]["book_capture"])
        self.assertTrue(hello["capabilities"]["history_paging"])
        self.assertTrue(hello["capabilities"]["traded_volume"])
        self.assertTrue(hello["capabilities"]["deal_counter"])
        self.assertTrue(hello["capabilities"]["ohlcv_history"])
        self.assertFalse(hello["capabilities"]["ohlcv_aggressor_split"])
        self.assertFalse(hello["capabilities"]["native_candle_intervals"])
        self.assertFalse(hello["capabilities"]["order_routing"])

        self.host.send({"type": "ping", "seq": 42})
        pong = self.host.recv()
        self.assertEqual(pong, {"type": "pong", "seq": 42})

        rc = self.shutdown_plugin()
        self.assertEqual(rc, 0)
        self.assertTrue(backend.shutdown_called)

    def test_subscribe_tape_trades_backfill_live_and_deal_counter(self) -> None:
        offset_s = -10800
        now_server_ms = int((time.time() + offset_s) * 1000)
        t0 = now_server_ms - 5_000
        t1 = now_server_ms - 4_000
        t2 = now_server_ms - 3_000

        # All ticks carry BUY flag (known B3 pathology); tick_rule must still infer sell on downtick.
        initial_ticks = [
            plugin.TickRecord(t0, 0.0, 0.0, 125000.0, 2.0, plugin.FLAG_LAST | plugin.FLAG_BUY),
            plugin.TickRecord(t1, 0.0, 0.0, 125005.0, 5.0, plugin.FLAG_LAST | plugin.FLAG_BUY),
            plugin.TickRecord(t2, 0.0, 0.0, 125000.0, 3.0, plugin.FLAG_LAST | plugin.FLAG_BUY),
        ]
        backend = FakeMt5Backend(
            symbols={
                "WIN$N": plugin.SymbolInfo(
                    name="WIN$N",
                    digits=0,
                    trade_tick_size=5.0,
                    ticks_bookdepth=20,
                    session_deals=100,
                    session_price_settlement=124850.0,
                )
            },
            ticks={"WIN$N": initial_ticks},
        )
        self.start_plugin(backend, ["--utc-offset-s", str(offset_s)])

        self.host.send({"type": "subscribe_tape", "symbol": "WIN$N", "backfill_count": None})
        caps, _ = self.host.recv_until(lambda m: m["type"] == "symbol_capabilities")
        self.assertEqual(caps["symbol"], "WIN$N")
        self.assertEqual(caps["data_mode"], "realtime")
        self.assertTrue(caps["capabilities"]["traded_volume"])
        self.assertTrue(caps["capabilities"]["deal_counter"])
        self.assertTrue(caps["capabilities"]["book_capture"])

        ref, _ = self.host.recv_until(lambda m: m["type"] == "quote_reference")
        self.assertEqual(ref["symbol"], "WIN$N")
        self.assertEqual(ref["prev_close"], "124850")
        self.assertIsNone(ref["open"])
        self.assertIsNone(ref["high"])
        self.assertIsNone(ref["low"])
        self.assertIsNone(ref["last"])
        self.assertIsInstance(ref["timestamp_ms"], int)

        backfill, _ = self.host.recv_until(lambda m: m["type"] == "tape_backfill")
        self.assertEqual(backfill["symbol"], "WIN$N")
        self.assertTrue(backfill["complete"])
        # First tick establishes context; ticks 2 and 3 map to buy (uptick) and sell (downtick).
        self.assertEqual(len(backfill["trades"]), 2)
        self.assertEqual(backfill["trades"][0]["price"], "125005")
        self.assertEqual(backfill["trades"][0]["quantity"], "5")
        self.assertEqual(backfill["trades"][0]["side"], "buy")
        self.assertEqual(backfill["trades"][0]["timestamp_ms"], t1 - offset_s * 1000)
        self.assertIsInstance(backfill["trades"][0]["trade_id"], str)
        self.assertIsNone(backfill["trades"][0]["deal_count"])
        self.assertEqual(backfill["trades"][1]["price"], "125000")
        self.assertEqual(backfill["trades"][1]["side"], "sell")

        # Push live ticks and advance session_deals counter.
        t3 = now_server_ms - 1_000
        t4 = now_server_ms - 500
        backend.push_ticks(
            "WIN$N",
            [
                plugin.TickRecord(t3, 0.0, 0.0, 125010.0, 4.0, plugin.FLAG_LAST | plugin.FLAG_BUY),
                plugin.TickRecord(t4, 0.0, 0.0, 125010.0, 6.0, plugin.FLAG_LAST | plugin.FLAG_BUY),
            ],
            session_deals=107,
        )
        batch, _ = self.host.recv_until(lambda m: m["type"] == "trades_batch")
        self.assertEqual(batch["symbol"], "WIN$N")
        self.assertEqual(len(batch["trades"]), 2)
        self.assertEqual(batch["trades"][0]["side"], "buy")
        self.assertEqual(batch["trades"][1]["side"], "buy")

        dc, _ = self.host.recv_until(lambda m: m["type"] == "deal_counter")
        self.assertEqual(dc["symbol"], "WIN$N")
        self.assertEqual(dc["deals"], 107)
        self.assertEqual(dc["timestamp_ms"], t4 - offset_s * 1000)

        # Single live tick emits canonical `trade` envelope with nested `trade` object.
        t5 = now_server_ms - 200
        backend.push_ticks(
            "WIN$N",
            [plugin.TickRecord(t5, 0.0, 0.0, 125005.0, 1.0, plugin.FLAG_LAST | plugin.FLAG_BUY)],
        )
        single, _ = self.host.recv_until(lambda m: m["type"] == "trade")
        self.assertEqual(single["symbol"], "WIN$N")
        self.assertEqual(single["trade"]["price"], "125005")
        self.assertEqual(single["trade"]["quantity"], "1")
        self.assertEqual(single["trade"]["side"], "sell")
        self.assertEqual(single["trade"]["timestamp_ms"], t5 - offset_s * 1000)

        self.assertEqual(self.shutdown_plugin(), 0)

    def test_ticks_missed_while_the_terminal_was_away_are_recovered_not_live(self) -> None:
        now_ms = int(time.time() * 1000)

        def tick(age_ms: int, price: float) -> plugin.TickRecord:
            return plugin.TickRecord(
                now_ms - age_ms, 0.0, 0.0, price, 1.0, plugin.FLAG_LAST | plugin.FLAG_BUY
            )

        backend = FakeMt5Backend(
            symbols={"WIN$N": plugin.SymbolInfo(name="WIN$N", digits=0, trade_tick_size=5.0)},
            ticks={"WIN$N": [tick(5_000, 125000.0), tick(4_000, 125005.0)]},
        )
        self.start_plugin(backend, ["--utc-offset-s", "0"])
        self.host.send({"type": "subscribe_tape", "symbol": "WIN$N", "backfill_count": None})
        self.host.recv_until(lambda m: m["type"] == "tape_backfill")

        backend.terminal_ready = False
        self.host.recv_until(lambda m: m.get("level") == "reconnecting")
        backend.push_ticks("WIN$N", [tick(3_000, 125010.0)])
        backend.terminal_ready = True
        # Any command that needs the terminal attaches it again.
        self.host.send({"type": "fetch_ohlcv", "request_id": 1, "symbol": "WIN$N",
                        "interval_ms": 60_000, "span_ms": 60_000})
        prints = ("trade", "trades_batch", "recovered_trades")
        missed, _ = self.host.recv_until(lambda m: m["type"] in prints)
        self.assertEqual(missed["type"], "recovered_trades")
        self.assertEqual([t["price"] for t in missed["trades"]], ["125010"])

        backend.push_ticks("WIN$N", [tick(1_000, 125015.0)])
        live, _ = self.host.recv_until(lambda m: m["type"] in prints)
        self.assertEqual(live["type"], "trade")
        self.assertEqual(self.shutdown_plugin(), 0)

    def test_subscribe_tape_quotes_cfd_narrows_symbol_capabilities(self) -> None:
        now_ms = int(time.time() * 1000)
        # CFD ticks have BID/ASK only (no LAST bit, zero volume).
        cfd_ticks = [
            plugin.TickRecord(now_ms - 3000, 2350.10, 2350.30, 0.0, 0.0, plugin.FLAG_BID | plugin.FLAG_ASK),
            plugin.TickRecord(now_ms - 2000, 2350.30, 2350.50, 0.0, 0.0, plugin.FLAG_BID | plugin.FLAG_ASK),
        ]
        backend = FakeMt5Backend(
            symbols={
                "XAUUSD": plugin.SymbolInfo(
                    name="XAUUSD",
                    digits=2,
                    trade_tick_size=0.01,
                    ticks_bookdepth=0,
                    session_deals=0,
                )
            },
            ticks={"XAUUSD": cfd_ticks},
        )
        self.start_plugin(backend, ["--utc-offset-s", "0"])

        self.host.send({"type": "subscribe_tape", "symbol": "XAUUSD"})
        caps, _ = self.host.recv_until(lambda m: m["type"] == "symbol_capabilities")
        self.assertEqual(caps["symbol"], "XAUUSD")
        self.assertEqual(caps["data_mode"], "realtime")
        self.assertFalse(caps["capabilities"]["traded_volume"])
        self.assertFalse(caps["capabilities"]["deal_counter"])
        self.assertFalse(caps["capabilities"]["book_capture"])

        backfill, _ = self.host.recv_until(lambda m: m["type"] == "tape_backfill")
        self.assertEqual(len(backfill["trades"]), 1)
        trade = backfill["trades"][0]
        self.assertEqual(trade["price"], "2350.40")
        self.assertEqual(trade["quantity"], "1")
        self.assertEqual(trade["side"], "buy")
        self.assertIsNone(trade["deal_count"])

        self.assertEqual(self.shutdown_plugin(), 0)

    def test_subscribe_book_snapshot_and_delta(self) -> None:
        backend = FakeMt5Backend(
            symbols={
                "WIN$N": plugin.SymbolInfo(
                    name="WIN$N",
                    digits=0,
                    trade_tick_size=5.0,
                    ticks_bookdepth=20,
                )
            },
            books={
                "WIN$N": [
                    plugin.BookEntry(plugin.BOOK_TYPE_BUY, 125000.0, 10.0),
                    plugin.BookEntry(plugin.BOOK_TYPE_BUY, 124995.0, 25.0),
                    plugin.BookEntry(plugin.BOOK_TYPE_SELL, 125005.0, 8.0),
                    # Market order row (type=3) must be excluded.
                    plugin.BookEntry(3, 125000.0, 99.0),
                ]
            },
        )
        self.start_plugin(backend, ["--utc-offset-s", "-10800"])

        self.host.send({"type": "subscribe_book", "symbol": "WIN$N", "depth": 20})
        snap, _ = self.host.recv_until(lambda m: m["type"] == "book_snapshot")
        self.assertEqual(snap["symbol"], "WIN$N")
        self.assertEqual(snap["sequence"], 1)
        self.assertIsInstance(snap["timestamp_ms"], int)
        self.assertEqual(
            snap["bids"],
            [
                {"price": "125000", "quantity": "10"},
                {"price": "124995", "quantity": "25"},
            ],
        )
        self.assertEqual(snap["asks"], [{"price": "125005", "quantity": "8"}])

        # Mutate DOM: update 125000 bid qty, remove 124995 bid, add 125010 ask.
        backend.set_book(
            "WIN$N",
            [
                plugin.BookEntry(plugin.BOOK_TYPE_BUY, 125000.0, 15.0),
                plugin.BookEntry(plugin.BOOK_TYPE_SELL, 125005.0, 8.0),
                plugin.BookEntry(plugin.BOOK_TYPE_SELL, 125010.0, 12.0),
            ],
        )
        delta, _ = self.host.recv_until(
            lambda m: m["type"] == "book_delta" and (m["bids"] or m["asks"])
        )
        self.assertEqual(delta["symbol"], "WIN$N")
        self.assertGreater(delta["sequence"], 1)
        self.assertIsInstance(delta["timestamp_ms"], int)
        self.assertEqual(
            delta["bids"],
            [
                {"price": "125000", "quantity": "15"},
                {"price": "124995", "quantity": "0"},
            ],
        )
        self.assertEqual(delta["asks"], [{"price": "125010", "quantity": "12"}])

        self.host.send({"type": "unsubscribe_book", "symbol": "WIN$N"})
        self.host.send({"type": "ping", "seq": 99})
        self.host.recv_until(lambda m: m["type"] == "pong" and m.get("seq") == 99)
        self.assertIn("WIN$N", backend.book_released)

        self.assertEqual(self.shutdown_plugin(), 0)

    def test_fetch_ohlcv_with_adaptive_page_halving(self) -> None:
        offset_s = -10800
        base_s = 1_700_000_000
        bars = [
            plugin.RateBar(base_s + i * 60, 125000 + i, 125010 + i, 124990 + i, 125005 + i, 50, 100 + i)
            for i in range(5)
        ]
        # Force page halving by capping FakeMt5Backend.max_rates_page below RATES_PAGE_BARS.
        backend = FakeMt5Backend(
            symbols={
                "WIN$N": plugin.SymbolInfo(name="WIN$N", digits=0, trade_tick_size=5.0)
            },
            ticks={
                "WIN$N": [
                    plugin.TickRecord(
                        int((time.time() + offset_s) * 1000) - 1000,
                        0.0,
                        0.0,
                        125000.0,
                        1.0,
                        plugin.FLAG_LAST | plugin.FLAG_BUY,
                    )
                ]
            },
            rates={("WIN$N", plugin.TIMEFRAME_M1): bars},
            max_rates_page=2_500,
        )
        self.start_plugin(backend, ["--utc-offset-s", str(offset_s)])

        self.host.send(
            {
                "type": "fetch_ohlcv",
                "request_id": 7,
                "symbol": "WIN$N",
                "interval_ms": 60_000,
                "span_ms": 300_000,
                "before_ms": (base_s + 300 - offset_s) * 1000,
            }
        )
        reply, _ = self.host.recv_until(lambda m: m["type"] == "ohlcv_history")
        self.assertEqual(reply["request_id"], 7)
        self.assertEqual(reply["symbol"], "WIN$N")
        self.assertEqual(reply["interval_ms"], 60_000)
        self.assertTrue(reply["is_last"])
        self.assertEqual(len(reply["candles"]), 5)
        first = reply["candles"][0]
        expected_open_ms = (base_s - offset_s) * 1000
        self.assertEqual(first["open_time_ms"], expected_open_ms)
        self.assertEqual(first["close_time_ms"], expected_open_ms + 59_999)
        self.assertEqual(first["open"], "125000")
        self.assertEqual(first["volume"], "100")
        self.assertIsNone(first["buy_volume"])
        self.assertIsNone(first["sell_volume"])
        self.assertEqual(first["trade_count"], 50)

        self.assertEqual(self.shutdown_plugin(), 0)

    def test_load_older_history_prepended_and_exhausted(self) -> None:
        offset_s = -10800
        base_server_ms = int((time.time() + offset_s) * 1000) - 60_000
        ticks = [
            plugin.TickRecord(base_server_ms - 10_000, 0.0, 0.0, 125000.0, 1.0, plugin.FLAG_LAST | plugin.FLAG_BUY),
            plugin.TickRecord(base_server_ms - 8_000, 0.0, 0.0, 125005.0, 2.0, plugin.FLAG_LAST | plugin.FLAG_BUY),
            plugin.TickRecord(base_server_ms - 6_000, 0.0, 0.0, 125000.0, 3.0, plugin.FLAG_LAST | plugin.FLAG_SELL),
            plugin.TickRecord(base_server_ms, 0.0, 0.0, 125010.0, 4.0, plugin.FLAG_LAST | plugin.FLAG_BUY),
        ]
        backend = FakeMt5Backend(
            symbols={"WIN$N": plugin.SymbolInfo(name="WIN$N", digits=0, trade_tick_size=5.0)},
            ticks={"WIN$N": ticks},
        )
        self.start_plugin(backend, ["--utc-offset-s", str(offset_s)])

        before_utc_ms = base_server_ms - offset_s * 1000
        self.host.send(
            {
                "type": "load_older",
                "request_id": 8,
                "symbol": "WIN$N",
                "before_ms": before_utc_ms,
                "count": 100,
            }
        )
        reply, _ = self.host.recv_until(lambda m: m["type"] == "history_prepended")
        self.assertEqual(reply["request_id"], 8)
        self.assertEqual(reply["symbol"], "WIN$N")
        self.assertTrue(reply["exhausted"])
        # Only ticks strictly older than before_ms; first establishes tick-rule context, next two map.
        self.assertEqual(len(reply["trades"]), 2)
        self.assertEqual(reply["trades"][0]["price"], "125005")
        self.assertEqual(reply["trades"][0]["side"], "buy")
        self.assertEqual(reply["trades"][1]["price"], "125000")
        self.assertEqual(reply["trades"][1]["side"], "sell")

        self.assertEqual(self.shutdown_plugin(), 0)

    def test_list_symbols(self) -> None:
        backend = FakeMt5Backend(
            symbols={
                "WIN$N": plugin.SymbolInfo(name="WIN$N", digits=0, trade_tick_size=5.0, description="B3 Mini Index"),
                "XAUUSD": plugin.SymbolInfo(name="XAUUSD", digits=2, trade_tick_size=0.01, description="Gold Spot"),
            }
        )
        self.start_plugin(backend, ["--utc-offset-s", "0"])

        self.host.send({"type": "list_symbols", "request_id": 9, "query": "win"})
        reply, _ = self.host.recv_until(lambda m: m["type"] == "symbols_list")
        self.assertEqual(reply["request_id"], 9)
        self.assertEqual(len(reply["symbols"]), 1)
        self.assertEqual(
            reply["symbols"][0],
            {
                "symbol": "WIN$N",
                "description": "B3 Mini Index",
                "exchange": None,
                "tick_size": "5",
            },
        )

        self.assertEqual(self.shutdown_plugin(), 0)

    def test_missing_terminal_emits_attention_notice_without_crashing(self) -> None:
        backend = FakeMt5Backend(package_available=True, terminal_ready=False)
        hello = self.start_plugin(backend)
        self.assertEqual(hello["type"], "hello")

        notice, _ = self.host.recv_until(lambda m: m["type"] == "notice")
        self.assertEqual(notice["level"], "attention")
        self.assertIn("terminal", notice["headline"].lower())
        self.assertIsNone(notice["symbol"])
        self.assertIsNone(notice["unlisted"])

        # Plugin stays alive and responsive to ping and shutdown.
        self.host.send({"type": "ping", "seq": 101})
        pong = self.host.recv()
        self.assertEqual(pong, {"type": "pong", "seq": 101})

        self.assertEqual(self.shutdown_plugin(), 0)

    def test_missing_package_emits_attention_notice_without_crashing(self) -> None:
        backend = FakeMt5Backend(package_available=False, terminal_ready=False)
        hello = self.start_plugin(backend)
        self.assertEqual(hello["type"], "hello")

        notice, _ = self.host.recv_until(lambda m: m["type"] == "notice")
        self.assertEqual(notice["level"], "attention")
        self.assertIn("package", notice["headline"].lower())

        self.assertEqual(self.shutdown_plugin(), 0)

    def test_null_and_invalid_command_fields_do_not_crash(self) -> None:
        offset_s = -10800
        now_server_ms = int((time.time() + offset_s) * 1000)
        backend = FakeMt5Backend(
            symbols={
                "WIN$N": plugin.SymbolInfo(name="WIN$N", digits=0, trade_tick_size=5.0),
                "XAUUSD": plugin.SymbolInfo(name="XAUUSD", digits=2, trade_tick_size=0.01),
            },
            ticks={
                "WIN$N": [
                    plugin.TickRecord(
                        now_server_ms - 5_000,
                        0.0,
                        0.0,
                        125000.0,
                        2.0,
                        plugin.FLAG_LAST | plugin.FLAG_BUY,
                    ),
                    plugin.TickRecord(
                        now_server_ms - 4_000,
                        0.0,
                        0.0,
                        125005.0,
                        3.0,
                        plugin.FLAG_LAST | plugin.FLAG_BUY,
                    ),
                ]
            },
        )
        self.start_plugin(backend, ["--utc-offset-s", str(offset_s)])

        # JSON null in list_symbols must treat query as absent (not "none").
        self.host.send({"type": "list_symbols", "request_id": 11, "query": None})
        sym_reply, _ = self.host.recv_until(lambda m: m["type"] == "symbols_list")
        self.assertEqual(sym_reply["request_id"], 11)
        self.assertEqual(len(sym_reply["symbols"]), 2)

        # JSON null in load_older must use defaults without raising TypeError.
        self.host.send(
            {
                "type": "load_older",
                "request_id": 12,
                "symbol": "WIN$N",
                "before_ms": None,
                "count": None,
            }
        )
        older_reply, _ = self.host.recv_until(lambda m: m["type"] == "history_prepended")
        self.assertEqual(older_reply["request_id"], 12)

        # JSON null in subscribe_tape and fetch_ohlcv must use defaults cleanly.
        self.host.send(
            {
                "type": "subscribe_tape",
                "symbol": "WIN$N",
                "backfill_count": None,
            }
        )
        bf_reply, _ = self.host.recv_until(lambda m: m["type"] == "tape_backfill")
        self.assertEqual(bf_reply["symbol"], "WIN$N")

        self.host.send(
            {
                "type": "fetch_ohlcv",
                "request_id": 13,
                "symbol": "WIN$N",
                "interval_ms": None,
                "span_ms": None,
                "before_ms": None,
            }
        )
        ohlcv_reply, _ = self.host.recv_until(lambda m: m["type"] == "ohlcv_history")
        self.assertEqual(ohlcv_reply["request_id"], 13)

        # Invalid numeric fields emit an attention notice and never crash the session.
        self.host.send(
            {
                "type": "load_older",
                "request_id": 14,
                "symbol": "WIN$N",
                "before_ms": 1000,
                "count": "not-a-number",
            }
        )
        warn1, _ = self.host.recv_until(
            lambda m: m["type"] == "notice" and m.get("level") == "attention"
        )
        self.assertIn("invalid", warn1["headline"].lower())

        self.host.send(
            {
                "type": "fetch_ohlcv",
                "request_id": 15,
                "symbol": "WIN$N",
                "interval_ms": True,
                "span_ms": 60_000,
            }
        )
        warn2, _ = self.host.recv_until(
            lambda m: m["type"] == "notice" and m.get("level") == "attention"
        )
        self.assertIn("invalid", warn2["headline"].lower())

        # Plugin remains healthy and responsive.
        self.host.send({"type": "ping", "seq": 202})
        pong, _ = self.host.recv_until(
            lambda m: m["type"] == "pong" and m.get("seq") == 202
        )
        self.assertEqual(pong["seq"], 202)

        self.assertEqual(self.shutdown_plugin(), 0)

    def test_zero_volume_book_entries_skipped_and_resubscribe_resets_mapper(self) -> None:
        bids, asks, has_liq = plugin.build_book_maps(
            [
                plugin.BookEntry(plugin.BOOK_TYPE_BUY, 125000.0, 0.0),
                plugin.BookEntry(plugin.BOOK_TYPE_BUY, 124995.0, 5.0),
                plugin.BookEntry(plugin.BOOK_TYPE_SELL, 125005.0, 0.0),
                plugin.BookEntry(plugin.BOOK_TYPE_SELL, 125010.0, 4.0),
            ],
            digits=0,
        )
        self.assertTrue(has_liq)
        self.assertEqual(bids, {"124995": "5"})
        self.assertEqual(asks, {"125010": "4"})

        now_ms = int(time.time() * 1000)
        backend = FakeMt5Backend(
            symbols={"WIN$N": plugin.SymbolInfo(name="WIN$N", digits=0, trade_tick_size=5.0)},
            ticks={
                "WIN$N": [
                    plugin.TickRecord(now_ms - 4_000, 0.0, 0.0, 125000.0, 2.0, plugin.FLAG_LAST | plugin.FLAG_BUY),
                    plugin.TickRecord(now_ms - 3_000, 0.0, 0.0, 125005.0, 3.0, plugin.FLAG_LAST | plugin.FLAG_BUY),
                ]
            },
        )
        self.start_plugin(backend, ["--utc-offset-s", "0"])

        self.host.send({"type": "subscribe_tape", "symbol": "WIN$N"})
        first_bf, _ = self.host.recv_until(lambda m: m["type"] == "tape_backfill")
        # First tick sets tick-rule context; only the second tick emits.
        self.assertEqual(len(first_bf["trades"]), 1)

        # Unsubscribe and re-subscribe: mapper resets, so backfill produces the same 1 trade
        # rather than leaking the previous 125005 price into the first 125000 tick.
        self.host.send({"type": "unsubscribe_tape", "symbol": "WIN$N"})
        self.host.send({"type": "subscribe_tape", "symbol": "WIN$N"})
        second_bf, _ = self.host.recv_until(lambda m: m["type"] == "tape_backfill")
        self.assertEqual(len(second_bf["trades"]), 1)
        self.assertEqual(second_bf["trades"][0]["price"], "125005")
        self.assertEqual(second_bf["trades"][0]["side"], "buy")

        self.assertEqual(self.shutdown_plugin(), 0)


if __name__ == "__main__":
    unittest.main()
