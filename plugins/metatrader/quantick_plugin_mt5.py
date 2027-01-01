#!/usr/bin/env python3
"""MetaTrader 5 market data provider plugin for Quantick.

Speaks Quantick Provider Plugin Protocol v1 (NDJSON over local loopback TCP)
and attaches to a running MetaTrader 5 terminal through the optional
``MetaTrader5`` Python package. Supports multiple subscribed symbols over a
single connection while preserving MT5 market-data semantics:

- ``tape`` detection (``trades`` vs broker-quoted CFD ``quotes``)
- Depth of Market snapshots and incremental deltas (limit levels only)
- ``tick_size`` and exact decimal price formatting
- Historical OHLCV candles with adaptive ``copy_rates_from`` paging
- History paging (``load_older``) with millisecond-safe boundaries
- Session deal counter (``deal_counter``) for ``trades:N`` bars
- ``server_utc_offset_s`` conversion between MT5 server wall time and UTC
- Aggressor side inference (``tick_rule`` default or ``flags``)
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass, field
from decimal import Decimal
import json
from pathlib import Path
import select
import socket
import sys
import time
from typing import Any, Protocol

try:
    import tomllib
except ImportError:  # pragma: no cover - Python 3.10 fallback
    tomllib = None  # type: ignore[assignment]

PLUGIN_ID = "metatrader5"
PLUGIN_VERSION = "0.1.0"
PROTOCOL_VERSION = 1

# MT5 tick flag bits.
FLAG_BID = 2
FLAG_ASK = 4
FLAG_LAST = 8
FLAG_VOLUME = 16
FLAG_BUY = 32
FLAG_SELL = 64

# MT5 copy_ticks modes.
COPY_TICKS_ALL = 1
COPY_TICKS_INFO = 2
COPY_TICKS_TRADE = 4

# MT5 book entry types (limit orders only; market rows are excluded).
BOOK_TYPE_SELL = 1
BOOK_TYPE_BUY = 2

# MT5 timeframe constants (matching MetaTrader5 package values).
TIMEFRAME_M1 = 1
TIMEFRAME_M5 = 5
TIMEFRAME_M15 = 15
TIMEFRAME_M30 = 30
TIMEFRAME_H1 = 16385
TIMEFRAME_H4 = 16388
TIMEFRAME_D1 = 16408

INTERVAL_TO_TIMEFRAME: dict[int, tuple[int, int]] = {
    60_000: (TIMEFRAME_M1, 60),
    300_000: (TIMEFRAME_M5, 300),
    900_000: (TIMEFRAME_M15, 900),
    1_800_000: (TIMEFRAME_M30, 1800),
    3_600_000: (TIMEFRAME_H1, 3600),
    14_400_000: (TIMEFRAME_H4, 14400),
    86_400_000: (TIMEFRAME_D1, 86400),
}

# Protocol & polling bounds matching MT5 bridge semantics.
OFFSET_GRID_S = 15 * 60
TAPE_PROBE_DAYS = 30
SESSION_GAP_MS = 60 * 60 * 1000
SESSION_WALK_MAX_SPAN_MS = 48 * 60 * 60 * 1000
SESSION_WALK_MAX_WINDOWS = SESSION_WALK_MAX_SPAN_MS // SESSION_GAP_MS
OPENING_REACH_WINDOW_S = 4 * 60 * 60
OPENING_REACH_MAX_CALLS = 48
D1_INTERVAL_MS = 86_400_000

TICKS_PER_PUMP_ROUND = 4096
MAX_PUMP_ROUNDS = 16
MAX_TICKS_PER_REQUEST = 4_194_304

BOOK_UNAVAILABLE_RETRY_MS = 5_000.0
BOOK_CONFIRM_INTERVAL_MS = 50.0

RATES_PAGE_BARS = 20_000
RATES_MIN_PAGE_BARS = 1_000
RATES_MAX_PAGES = 64
RATES_DEFAULT_MAX_BARS = 200_000
MT5_INVALID_PARAMS = -2

LOAD_OLDER_FIRST_WINDOW_S = 300
LOAD_OLDER_MAX_WINDOW_S = 4 * 60 * 60
LOAD_OLDER_WINDOW_GROWTH = 4
LOAD_OLDER_MAX_PAGES = 24
LOAD_OLDER_MAX_TICKS = 200_000

MAX_COMMAND_LINE_BYTES = 64 * 1024
COMMAND_READ_BYTES = 4096
MAX_COMMAND_READS = 16

BASE_CAPABILITIES: dict[str, bool] = {
    "book_capture": True,
    "history_paging": True,
    "traded_volume": True,
    "deal_counter": True,
    "ohlcv_history": True,
    "ohlcv_aggressor_split": False,
    "native_candle_intervals": False,
    "order_routing": False,
}


def log(event_code: str, **fields: Any) -> None:
    """Emit one structured JSON log line to stderr."""
    payload = {"event_code": event_code, **fields}
    print(json.dumps(payload, separators=(",", ":")), file=sys.stderr, flush=True)


def format_price(value: float, digits: int) -> str:
    """Format a price with exactly ``digits`` decimal places."""
    if digits <= 0:
        return str(int(round(value)))
    return f"{value:.{digits}f}"


def exact_decimal(value: float) -> str:
    """Format a float with trailing zeros trimmed (for tick sizes and settlements)."""
    text = f"{value:.10f}".rstrip("0").rstrip(".")
    return text if text and text != "-0" else "0"


def volume_text(volume: float) -> str:
    """Whole contracts print as integers; fractional lots keep decimals."""
    if abs(volume - round(volume)) < 1e-9:
        return str(int(round(volume)))
    return exact_decimal(volume)


def _opt_str(msg: dict[str, Any], key: str, default: str = "") -> str:
    """Read an optional string field, treating JSON ``null`` as absent."""
    val = msg.get(key)
    if val is None:
        return default
    return str(val)


def _opt_int(msg: dict[str, Any], key: str, default: int) -> int:
    """Read an optional integer field, treating JSON ``null`` as absent."""
    val = msg.get(key)
    if val is None:
        return default
    if isinstance(val, bool):
        raise TypeError(f"expected integer for '{key}', got bool")
    return int(val)


# ---------------------------------------------------------------------------
# Backend data models & interface
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class SymbolInfo:
    """Normalized subset of MT5 SymbolInfo fields."""

    name: str
    digits: int
    trade_tick_size: float = 0.0
    ticks_bookdepth: int = 0
    visible: bool = True
    basis: str = ""
    description: str = ""
    session_deals: int | None = None
    session_price_settlement: float = 0.0


@dataclass(frozen=True)
class TickRecord:
    """Normalized MT5 tick record."""

    time_msc: int
    bid: float
    ask: float
    last: float
    volume: float
    flags: int


@dataclass(frozen=True)
class BookEntry:
    """Normalized MT5 DOM entry."""

    entry_type: int
    price: float
    volume: float


@dataclass(frozen=True)
class RateBar:
    """Normalized MT5 OHLCV bar."""

    time_s: int
    open: float
    high: float
    low: float
    close: float
    tick_volume: int
    real_volume: int


class Mt5Backend(Protocol):
    """Pluggable interface to MetaTrader 5 (live DLL or deterministic fake)."""

    def is_available(self) -> tuple[bool, str | None]:
        """Return (True, None) if package is importable, else (False, reason)."""

    def initialize(self) -> bool:
        """Attach to the local MT5 terminal."""

    def shutdown(self) -> None:
        """Detach cleanly from the terminal."""

    def terminal_connected(self) -> bool:
        """Return True if the terminal is currently attached and responsive."""

    def last_error(self) -> tuple[int, str]:
        """Return the terminal's last (code, message) error pair."""

    def symbol_info(self, symbol: str) -> SymbolInfo | None:
        """Return symbol metadata or None if unknown."""

    def symbol_select(self, symbol: str, enable: bool) -> bool:
        """Enable or disable a symbol in Market Watch."""

    def symbol_info_tick(self, symbol: str) -> TickRecord | None:
        """Return the latest tick for ``symbol`` or None."""

    def symbols_get(self, group: str | None = None) -> list[SymbolInfo]:
        """Return available symbols."""

    def copy_ticks_from(
        self, symbol: str, from_s: int, count: int, flags: int
    ) -> list[TickRecord] | None:
        """Fetch up to ``count`` ticks starting at ``from_s`` (server seconds)."""

    def copy_ticks_range(
        self, symbol: str, from_s: int, to_s: int, flags: int
    ) -> list[TickRecord] | None:
        """Fetch ticks in ``[from_s, to_s]`` (server seconds)."""

    def copy_rates_from(
        self, symbol: str, timeframe: int, from_s: int, count: int
    ) -> list[RateBar] | None:
        """Fetch up to ``count`` bars ending at ``from_s`` (server seconds)."""

    def market_book_add(self, symbol: str) -> bool:
        """Subscribe to DOM updates for ``symbol``."""

    def market_book_release(self, symbol: str) -> bool:
        """Unsubscribe from DOM updates for ``symbol``."""

    def market_book_get(self, symbol: str) -> list[BookEntry] | None:
        """Read the current DOM snapshot for ``symbol``."""


class LiveMt5Backend:
    """Production backend wrapping the official ``MetaTrader5`` Python package."""

    def __init__(self) -> None:
        try:
            import MetaTrader5 as mt5_mod  # type: ignore[import-not-found]
        except ImportError:
            self._mt5: Any = None
        else:
            self._mt5 = mt5_mod
        self._initialized = False

    def is_available(self) -> tuple[bool, str | None]:
        if self._mt5 is None:
            return (
                False,
                "MetaTrader5 Python package is not installed (run: pip install MetaTrader5)",
            )
        return (True, None)

    def initialize(self) -> bool:
        if self._mt5 is None:
            return False
        if self._initialized and self._mt5.terminal_info() is not None:
            return True
        ok = bool(self._mt5.initialize())
        self._initialized = ok
        return ok

    def shutdown(self) -> None:
        if self._mt5 is not None and self._initialized:
            try:
                self._mt5.shutdown()
            finally:
                self._initialized = False

    def terminal_connected(self) -> bool:
        if self._mt5 is None or not self._initialized:
            return False
        return self._mt5.terminal_info() is not None

    def last_error(self) -> tuple[int, str]:
        if self._mt5 is None:
            return (-1, "MetaTrader5 package not installed")
        err = self._mt5.last_error()
        try:
            return (int(err[0]), str(err[1]))
        except (TypeError, IndexError, ValueError):
            return (-1, str(err))

    @staticmethod
    def _wrap_symbol(raw: Any) -> SymbolInfo:
        deals_raw = getattr(raw, "session_deals", None)
        return SymbolInfo(
            name=str(getattr(raw, "name", "")),
            digits=int(getattr(raw, "digits", 0)),
            trade_tick_size=float(getattr(raw, "trade_tick_size", 0.0) or 0.0),
            ticks_bookdepth=int(getattr(raw, "ticks_bookdepth", 0) or 0),
            visible=bool(getattr(raw, "visible", True)),
            basis=str(getattr(raw, "basis", "") or ""),
            description=str(getattr(raw, "description", "") or ""),
            session_deals=None if deals_raw is None else int(deals_raw),
            session_price_settlement=float(
                getattr(raw, "session_price_settlement", 0.0) or 0.0
            ),
        )

    @staticmethod
    def _wrap_tick_obj(raw: Any) -> TickRecord:
        vol_real = float(getattr(raw, "volume_real", 0.0) or 0.0)
        vol = vol_real if vol_real > 0 else float(getattr(raw, "volume", 0) or 0)
        return TickRecord(
            time_msc=int(raw.time_msc),
            bid=float(raw.bid),
            ask=float(raw.ask),
            last=float(raw.last),
            volume=vol,
            flags=int(raw.flags),
        )

    @staticmethod
    def _wrap_ticks_array(raw: Any) -> list[TickRecord]:
        out: list[TickRecord] = []
        has_vol_real = (
            hasattr(raw, "dtype")
            and raw.dtype is not None
            and raw.dtype.names is not None
            and "volume_real" in raw.dtype.names
        )
        for row in raw:
            vol_real = float(row["volume_real"]) if has_vol_real else 0.0
            vol = vol_real if vol_real > 0 else float(row["volume"])
            out.append(
                TickRecord(
                    time_msc=int(row["time_msc"]),
                    bid=float(row["bid"]),
                    ask=float(row["ask"]),
                    last=float(row["last"]),
                    volume=vol,
                    flags=int(row["flags"]),
                )
            )
        return out

    def symbol_info(self, symbol: str) -> SymbolInfo | None:
        if self._mt5 is None:
            return None
        raw = self._mt5.symbol_info(symbol)
        return None if raw is None else self._wrap_symbol(raw)

    def symbol_select(self, symbol: str, enable: bool) -> bool:
        if self._mt5 is None:
            return False
        return bool(self._mt5.symbol_select(symbol, enable))

    def symbol_info_tick(self, symbol: str) -> TickRecord | None:
        if self._mt5 is None:
            return None
        raw = self._mt5.symbol_info_tick(symbol)
        return None if raw is None else self._wrap_tick_obj(raw)

    def symbols_get(self, group: str | None = None) -> list[SymbolInfo]:
        if self._mt5 is None:
            return []
        raw = self._mt5.symbols_get(group=group) if group else self._mt5.symbols_get()
        if not raw:
            return []
        return [self._wrap_symbol(item) for item in raw]

    def copy_ticks_from(
        self, symbol: str, from_s: int, count: int, flags: int
    ) -> list[TickRecord] | None:
        if self._mt5 is None:
            return None
        raw = self._mt5.copy_ticks_from(symbol, from_s, count, flags)
        if raw is None:
            return None
        return self._wrap_ticks_array(raw)

    def copy_ticks_range(
        self, symbol: str, from_s: int, to_s: int, flags: int
    ) -> list[TickRecord] | None:
        if self._mt5 is None:
            return None
        raw = self._mt5.copy_ticks_range(symbol, from_s, to_s, flags)
        if raw is None:
            return None
        return self._wrap_ticks_array(raw)

    def copy_rates_from(
        self, symbol: str, timeframe: int, from_s: int, count: int
    ) -> list[RateBar] | None:
        if self._mt5 is None:
            return None
        raw = self._mt5.copy_rates_from(symbol, timeframe, from_s, count)
        if raw is None:
            return None
        return [
            RateBar(
                time_s=int(row["time"]),
                open=float(row["open"]),
                high=float(row["high"]),
                low=float(row["low"]),
                close=float(row["close"]),
                tick_volume=int(row["tick_volume"]),
                real_volume=int(row["real_volume"]),
            )
            for row in raw
        ]

    def market_book_add(self, symbol: str) -> bool:
        if self._mt5 is None:
            return False
        return bool(self._mt5.market_book_add(symbol))

    def market_book_release(self, symbol: str) -> bool:
        if self._mt5 is None:
            return False
        return bool(self._mt5.market_book_release(symbol))

    def market_book_get(self, symbol: str) -> list[BookEntry] | None:
        if self._mt5 is None:
            return None
        raw = self._mt5.market_book_get(symbol)
        if raw is None:
            return None
        entries: list[BookEntry] = []
        for item in raw:
            vol_dbl = float(getattr(item, "volume_dbl", 0.0) or 0.0)
            vol = vol_dbl if vol_dbl > 0 else float(getattr(item, "volume", 0) or 0)
            entries.append(
                BookEntry(
                    entry_type=int(item.type),
                    price=float(item.price),
                    volume=vol,
                )
            )
        return entries


# ---------------------------------------------------------------------------
# Tick mapping, cursors, book diffing, and UTC offset cache
# ---------------------------------------------------------------------------


def unsent_ticks(
    ticks: list[TickRecord], cursor_msc: int, sent_at_cursor: int
) -> tuple[list[TickRecord], int, int]:
    """Return ticks strictly after ``(cursor_msc, sent_at_cursor)`` and new cursor."""
    fresh: list[TickRecord] = []
    seen_at_cursor = 0
    for tick in ticks:
        msc = tick.time_msc
        if msc < cursor_msc:
            continue
        if msc == cursor_msc:
            seen_at_cursor += 1
            if seen_at_cursor <= sent_at_cursor:
                continue
            sent_at_cursor += 1
        else:
            cursor_msc, sent_at_cursor, seen_at_cursor = msc, 1, 1
        fresh.append(tick)
    return fresh, cursor_msc, sent_at_cursor


def page_start_index(ticks: list[TickRecord], end: int, wanted: int) -> int:
    """Keep a millisecond timestamp group whole at a newest-first page boundary."""
    start = max(0, end - wanted)
    if start == 0:
        return 0
    stamp = ticks[start].time_msc
    if ticks[start - 1].time_msc != stamp:
        return start
    right = start
    while right < end and ticks[right].time_msc == stamp:
        right += 1
    if right < end:
        return right
    while start > 0 and ticks[start - 1].time_msc == stamp:
        start -= 1
    return start


class TickRuleMapper:
    """Deterministic tick -> normalized trade mapper (``tick_rule`` or ``flags``)."""

    def __init__(
        self,
        *,
        digits: int,
        tape: str,
        side_mode: str = "tick_rule",
        server_utc_offset_s: int = 0,
    ) -> None:
        self.digits = digits
        self.tape = tape
        self.side_mode = side_mode
        self.offset_ms = server_utc_offset_s * 1000
        self.prev_price: Decimal | None = None
        self.prev_side: str | None = None

    def set_offset_s(self, offset_s: int) -> None:
        self.offset_ms = offset_s * 1000

    def reset(self) -> None:
        """Clear tick-rule memory before a fresh backfill or re-subscribe."""
        self.prev_price = None
        self.prev_side = None

    def clone_fresh(self) -> TickRuleMapper:
        """Return an isolated mapper for out-of-order history blocks."""
        return TickRuleMapper(
            digits=self.digits,
            tape=self.tape,
            side_mode=self.side_mode,
            server_utc_offset_s=self.offset_ms // 1000,
        )

    def map_tick(
        self, tick: TickRecord, seq: int, *, deal_count: int | None = None
    ) -> dict[str, Any] | None:
        """Map one MT5 tick into a canonical ``PluginTradeWire`` dict, or None if dropped."""
        utc_ms = tick.time_msc - self.offset_ms
        if self.tape == "quotes":
            if tick.bid <= 0 or tick.ask <= 0:
                return None
            mid = (tick.bid + tick.ask) / 2.0
            price_str = format_price(mid, self.digits)
            price_dec = Decimal(price_str)
            side, _ = self._infer_tick_rule(price_dec)
            if side is None:
                return None
            return {
                "timestamp_ms": utc_ms,
                "price": price_str,
                "quantity": "1",
                "side": side,
                "trade_id": str(seq),
                "deal_count": None,
            }

        # Trades tape: require LAST flag, positive price, and positive volume.
        if (tick.flags & FLAG_LAST) == 0:
            return None
        if tick.last <= 0 or tick.volume <= 0:
            return None

        price_str = format_price(tick.last, self.digits)
        price_dec = Decimal(price_str)

        if self.side_mode == "flags":
            has_buy = (tick.flags & FLAG_BUY) != 0
            has_sell = (tick.flags & FLAG_SELL) != 0
            if has_buy == has_sell:
                return None
            side = "buy" if has_buy else "sell"
            self.prev_price = price_dec
            self.prev_side = side
        else:
            side, _ = self._infer_tick_rule(price_dec)
            if side is None:
                return None

        return {
            "timestamp_ms": utc_ms,
            "price": price_str,
            "quantity": volume_text(tick.volume),
            "side": side,
            "trade_id": str(seq),
            "deal_count": deal_count,
        }

    def _infer_tick_rule(self, price: Decimal) -> tuple[str | None, str]:
        if self.prev_price is None:
            self.prev_price = price
            return (None, "tick_rule")
        if price > self.prev_price:
            self.prev_price = price
            self.prev_side = "buy"
            return ("buy", "tick_rule")
        if price < self.prev_price:
            self.prev_price = price
            self.prev_side = "sell"
            return ("sell", "tick_rule")
        if self.prev_side is not None:
            return (self.prev_side, "carried")
        return (None, "tick_rule")


def build_book_maps(
    entries: list[BookEntry], digits: int
) -> tuple[dict[str, str], dict[str, str], bool]:
    """Convert raw MT5 DOM entries into bid/ask price->qty maps (limit levels only).

    Returns ``(bids_map, asks_map, has_liquidity)``.
    """
    bid_totals: dict[Decimal, float] = {}
    ask_totals: dict[Decimal, float] = {}
    for entry in entries:
        if entry.price <= 0 or entry.volume <= 0:
            continue
        if entry.entry_type == BOOK_TYPE_BUY:
            bucket = bid_totals
        elif entry.entry_type == BOOK_TYPE_SELL:
            bucket = ask_totals
        else:
            continue
        price_key = Decimal(format_price(entry.price, digits))
        bucket[price_key] = bucket.get(price_key, 0.0) + entry.volume

    # Reject crossed books (best bid >= best ask), common during pre-open auctions.
    if bid_totals and ask_totals and max(bid_totals) >= min(ask_totals):
        return ({}, {}, False)

    has_liquidity = any(v > 0 for v in bid_totals.values()) or any(
        v > 0 for v in ask_totals.values()
    )
    bids_map = {
        format_price(float(p), digits): volume_text(v)
        for p, v in sorted(bid_totals.items(), reverse=True)
    }
    asks_map = {
        format_price(float(p), digits): volume_text(v)
        for p, v in sorted(ask_totals.items())
    }
    return (bids_map, asks_map, has_liquidity)


def diff_book_side(
    prev: dict[str, str], current: dict[str, str], *, descending: bool
) -> list[dict[str, str]]:
    """Compute incremental delta levels ``[{"price": ..., "quantity": ...}, ...]``."""
    changed: list[tuple[Decimal, str, str]] = []
    for price, qty in current.items():
        if prev.get(price) != qty:
            changed.append((Decimal(price), price, qty))
    for price in prev:
        if price not in current:
            changed.append((Decimal(price), price, "0"))
    changed.sort(key=lambda item: item[0], reverse=descending)
    return [{"price": price, "quantity": qty} for _, price, qty in changed]


class OffsetCache:
    """Persistent cache for measured broker server UTC offsets."""

    def __init__(self, path: Path | None = None) -> None:
        self.path = path

    def read(self, symbol: str) -> int | None:
        if self.path is None:
            return None
        try:
            data = json.loads(self.path.read_text("utf-8"))
            return int(data[symbol]["utc_offset_s"])
        except (OSError, ValueError, KeyError, TypeError):
            return None

    def write(self, symbol: str, offset_s: int) -> None:
        if self.path is None:
            return
        try:
            data = json.loads(self.path.read_text("utf-8"))
            if not isinstance(data, dict):
                data = {}
        except (OSError, ValueError):
            data = {}
        data[symbol] = {"utc_offset_s": offset_s}
        try:
            self.path.parent.mkdir(parents=True, exist_ok=True)
            self.path.write_text(json.dumps(data, indent=2), "utf-8")
        except OSError:
            pass


# ---------------------------------------------------------------------------
# Per-symbol subscription state
# ---------------------------------------------------------------------------


@dataclass
class SymbolState:
    """Mutable market-data state for one subscribed symbol."""

    symbol: str
    digits: int
    tick_size: str | None
    book_levels: int
    tape: str
    deal_counter_enabled: bool
    offset_s: int
    mapper: TickRuleMapper
    tape_subscribed: bool = False
    book_subscribed: bool = False
    book_depth: int | None = None
    seq: int = 0
    cursor_msc: int = 0
    sent_at_cursor: int = 0
    last_deals: int | None = None
    earliest_ms: int | None = None
    earliest_known: bool = False
    settlement_said: tuple[str | None, int] | None = None
    settlement_checked: float = 0.0
    book_seq: int = 0
    last_bids: dict[str, str] = field(default_factory=dict)
    last_asks: dict[str, str] = field(default_factory=dict)
    book_has_snapshot: bool = False
    last_book_ms: float = 0.0
    book_retry_at_ms: float = 0.0
    book_print_msc: int | None = None
    book_print_seen_ms: float = 0.0
    last_book_stamp_ms: int = 0
    # The terminal was reattached: ticks past the cursor are recovered, not live.
    catching_up: bool = False

    def tick_flags(self) -> int:
        return COPY_TICKS_TRADE if self.tape == "trades" else COPY_TICKS_ALL

    def capabilities_payload(self) -> dict[str, bool]:
        caps = dict(BASE_CAPABILITIES)
        caps["book_capture"] = self.book_levels > 0
        if self.tape == "quotes":
            caps["traded_volume"] = False
            caps["deal_counter"] = False
        else:
            caps["traded_volume"] = True
            caps["deal_counter"] = self.deal_counter_enabled
        return caps


# ---------------------------------------------------------------------------
# Plugin host session
# ---------------------------------------------------------------------------


@dataclass
class PluginConfig:
    """Runtime configuration for the MT5 provider plugin."""

    host: str = "127.0.0.1"
    port: int = 0
    secret_file: str = ""
    utc_offset_s: int | None = None
    side_mode: str = "tick_rule"
    tick_poll_ms: float = 20.0
    book_poll_ms: float = 5.0
    book_min_interval_ms: float = 20.0
    backfill_minutes: int = 720
    backfill_max_ticks: int = 200_000
    rates_max_bars: int = RATES_DEFAULT_MAX_BARS
    settlement_check_s: float = 5.0
    clock_cache: Path | None = None


class Mt5PluginSession:
    """Single-connection Quantick Provider Plugin Protocol v1 session."""

    def __init__(
        self,
        sock: socket.socket,
        token: str,
        backend: Mt5Backend,
        config: PluginConfig,
    ) -> None:
        self.sock = sock
        self.token = token
        self.backend = backend
        self.config = config
        self.offset_cache = OffsetCache(config.clock_cache)
        self.symbols: dict[str, SymbolState] = {}
        self.inbox = b""
        self.outbox = bytearray()
        self.running = True
        self._terminal_ready = False
        self._unavailable_notified = False

    # -- Wire framing -------------------------------------------------------

    def send(self, message: dict[str, Any]) -> None:
        line = json.dumps(message, separators=(",", ":")).encode("utf-8") + b"\n"
        self.outbox.extend(line)

    def flush(self) -> None:
        if not self.outbox:
            return
        self.sock.sendall(self.outbox)
        self.outbox.clear()

    def send_notice(
        self,
        *,
        level: str,
        headline: str | None = None,
        next_step: str | None = None,
        symbol: str | None = None,
        unlisted: str | None = None,
    ) -> None:
        self.send(
            {
                "type": "notice",
                "level": level,
                "symbol": symbol,
                "headline": headline,
                "next_step": next_step,
                "unlisted": unlisted,
            }
        )

    # -- Startup & terminal readiness ---------------------------------------

    def start(self) -> None:
        """Send protocol v1 ``hello`` and probe terminal availability."""
        self.send(
            {
                "type": "hello",
                "protocol": PROTOCOL_VERSION,
                "plugin_id": PLUGIN_ID,
                "version": PLUGIN_VERSION,
                "secret": self.token,
                "data_mode": "realtime",
                "capabilities": dict(BASE_CAPABILITIES),
            }
        )
        self.ensure_terminal_ready(notify_if_unavailable=True)
        self.flush()

    def ensure_terminal_ready(
        self, *, notify_if_unavailable: bool = False, symbol: str | None = None
    ) -> bool:
        available, reason = self.backend.is_available()
        if not available:
            self._terminal_ready = False
            if notify_if_unavailable or not self._unavailable_notified:
                self._unavailable_notified = True
                self.send_notice(
                    level="attention",
                    headline="MetaTrader5 Python package is not installed",
                    next_step=reason or "Install it with: pip install MetaTrader5",
                    symbol=symbol,
                )
            return False

        if self._terminal_ready and self.backend.terminal_connected():
            return True

        if self.backend.initialize():
            # Symbols already held mean the terminal was lost and is back.
            for held in self.symbols.values():
                held.catching_up = True
            self._terminal_ready = True
            self._unavailable_notified = False
            return True

        self._terminal_ready = False
        err_code, err_msg = self.backend.last_error()
        if notify_if_unavailable or not self._unavailable_notified:
            self._unavailable_notified = True
            self.send_notice(
                level="attention",
                headline="MetaTrader 5 terminal is unavailable",
                next_step=(
                    f"Open and log in to MetaTrader 5 "
                    f"(error {err_code}: {err_msg})"
                ),
                symbol=symbol,
            )
        return False

    # -- Symbol discovery & metadata ----------------------------------------

    def _measure_utc_offset_s(self, symbol: str) -> int:
        if self.config.utc_offset_s is not None:
            return self.config.utc_offset_s
        tick = self.backend.symbol_info_tick(symbol)
        if tick is not None and tick.time_msc > 0:
            raw = tick.time_msc / 1000.0 - time.time()
            # If the tick is within 24 hours of local wall time, snap to 15-min grid.
            if abs(raw) <= 24 * 3600:
                snapped = int(round(raw / OFFSET_GRID_S) * OFFSET_GRID_S)
                self.offset_cache.write(symbol, snapped)
                return snapped
        cached = self.offset_cache.read(symbol)
        if cached is not None:
            return cached
        return 0

    def _detect_tape(self, symbol: str, offset_s: int) -> str:
        since = int(time.time() + offset_s) - TAPE_PROBE_DAYS * 86400
        trades = self.backend.copy_ticks_from(symbol, max(0, since), 1, COPY_TICKS_TRADE)
        return "trades" if trades else "quotes"

    def _ensure_symbol_state(
        self, symbol: str, side_mode_override: str | None = None
    ) -> SymbolState | None:
        if symbol in self.symbols:
            state = self.symbols[symbol]
            if side_mode_override in ("tick_rule", "flags"):
                state.mapper.side_mode = side_mode_override
            return state

        info = self.backend.symbol_info(symbol)
        if info is None:
            self.send_notice(
                level="attention",
                headline=f"Symbol '{symbol}' not found",
                next_step="Verify the contract symbol in MetaTrader 5 Market Watch",
                symbol=symbol,
                unlisted=symbol,
            )
            return None
        if not info.visible and not self.backend.symbol_select(symbol, True):
            self.send_notice(
                level="attention",
                headline=f"Could not select symbol '{symbol}'",
                next_step="Enable the symbol in MetaTrader 5 Market Watch",
                symbol=symbol,
            )
            return None

        offset_s = self._measure_utc_offset_s(symbol)
        tape = self._detect_tape(symbol, offset_s)
        deal_counter_enabled = tape == "trades" and info.session_deals is not None
        tick_size = exact_decimal(info.trade_tick_size) if info.trade_tick_size > 0 else None
        side_mode = (
            side_mode_override
            if side_mode_override in ("tick_rule", "flags")
            else self.config.side_mode
        )
        mapper = TickRuleMapper(
            digits=info.digits,
            tape=tape,
            side_mode=side_mode,
            server_utc_offset_s=offset_s,
        )
        state = SymbolState(
            symbol=symbol,
            digits=info.digits,
            tick_size=tick_size,
            book_levels=info.ticks_bookdepth,
            tape=tape,
            deal_counter_enabled=deal_counter_enabled,
            offset_s=offset_s,
            mapper=mapper,
        )
        self.symbols[symbol] = state
        return state

    def _emit_symbol_capabilities(self, state: SymbolState) -> None:
        self.send(
            {
                "type": "symbol_capabilities",
                "symbol": state.symbol,
                "data_mode": "realtime",
                "capabilities": state.capabilities_payload(),
            }
        )

    # -- Settlement / quote_reference ---------------------------------------

    def _check_settlement(self, state: SymbolState, *, force: bool = False) -> None:
        now_mono = time.monotonic()
        if (
            not force
            and state.settlement_said is not None
            and now_mono - state.settlement_checked < self.config.settlement_check_s
        ):
            return
        state.settlement_checked = now_mono
        info = self.backend.symbol_info(state.symbol)
        value = info.session_price_settlement if info is not None else 0.0
        price = exact_decimal(value) if value > 0 else None
        server_now_ms = int((time.time() + state.offset_s) * 1000)
        said = (price, server_now_ms // D1_INTERVAL_MS)
        if said == state.settlement_said:
            return
        state.settlement_said = said
        if price is None:
            return
        self.send(
            {
                "type": "quote_reference",
                "symbol": state.symbol,
                "timestamp_ms": server_now_ms - state.offset_s * 1000,
                "prev_close": price,
                "open": None,
                "high": None,
                "low": None,
                "last": None,
            }
        )

    # -- Command dispatch ---------------------------------------------------

    def handle_command(self, msg: dict[str, Any]) -> None:
        msg_type = msg.get("type")
        if msg_type == "ping":
            seq = _opt_int(msg, "seq", 0)
            self.send({"type": "pong", "seq": seq})
            return

        if msg_type == "shutdown":
            self.running = False
            return

        if msg_type == "subscribe_tape":
            self._handle_subscribe_tape(msg)
            return

        if msg_type == "unsubscribe_tape":
            symbol = _opt_str(msg, "symbol").strip()
            state = self.symbols.get(symbol)
            if state is not None:
                state.tape_subscribed = False
            return

        if msg_type == "subscribe_book":
            self._handle_subscribe_book(msg)
            return

        if msg_type == "unsubscribe_book":
            symbol = _opt_str(msg, "symbol").strip()
            state = self.symbols.get(symbol)
            if state is not None and state.book_subscribed:
                self.backend.market_book_release(symbol)
                state.book_subscribed = False
                state.book_depth = None
                state.book_has_snapshot = False
                state.last_bids.clear()
                state.last_asks.clear()
            return

        if msg_type == "fetch_ohlcv":
            self._handle_fetch_ohlcv(msg)
            return

        if msg_type == "load_older":
            self._handle_load_older(msg)
            return

        if msg_type == "list_symbols":
            self._handle_list_symbols(msg)
            return

        self.send_notice(
            level="attention",
            headline="Unsupported plugin command",
            next_step=f"Ignored unsupported command type '{msg_type}'",
        )

    # -- Tape subscribe & backfill ------------------------------------------

    def _handle_subscribe_tape(self, msg: dict[str, Any]) -> None:
        symbol = _opt_str(msg, "symbol").strip()
        if not symbol:
            return
        if not self.ensure_terminal_ready(notify_if_unavailable=True, symbol=symbol):
            return

        side_mode = _opt_str(msg, "side_mode").strip() or None
        state = self._ensure_symbol_state(symbol, side_mode_override=side_mode)
        if state is None:
            return

        state.tape_subscribed = True
        state.catching_up = False
        state.mapper.reset()
        self._emit_symbol_capabilities(state)
        self._check_settlement(state, force=True)

        backfill_count_raw = msg.get("backfill_count")
        backfill_cap = (
            max(1, min(_opt_int(msg, "backfill_count", self.config.backfill_max_ticks), self.config.backfill_max_ticks))
            if backfill_count_raw is not None
            else self.config.backfill_max_ticks
        )
        ticks = self._fetch_backfill_ticks(state, self.config.backfill_minutes, backfill_cap)
        trades: list[dict[str, Any]] = []
        for tick in ticks:
            state.seq += 1
            mapped = state.mapper.map_tick(tick, state.seq)
            if mapped is not None:
                trades.append(mapped)

        if ticks:
            state.cursor_msc = ticks[-1].time_msc
            state.sent_at_cursor = sum(1 for t in ticks if t.time_msc == state.cursor_msc)
        elif not state.cursor_msc:
            state.cursor_msc = int(time.time() + state.offset_s) * 1000
            state.sent_at_cursor = 0

        self.send(
            {
                "type": "tape_backfill",
                "symbol": symbol,
                "trades": trades,
                "complete": True,
            }
        )

    def _fetch_backfill_ticks(
        self, state: SymbolState, backfill_minutes: int, max_ticks: int | None = None
    ) -> list[TickRecord]:
        now_s = int(time.time() + state.offset_s)
        flags = state.tick_flags()

        # Find the newest print the terminal holds (handles weekends / closed markets).
        newest_ms: int | None = None
        cursor_s = now_s
        for _ in range(OPENING_REACH_MAX_CALLS):
            if cursor_s <= 0:
                break
            from_s = max(0, cursor_s - OPENING_REACH_WINDOW_S)
            found = self.backend.copy_ticks_range(state.symbol, from_s, cursor_s, flags)
            if found is None:
                return []
            if found:
                newest_ms = found[-1].time_msc
                break
            cursor_s = from_s

        if newest_ms is None:
            return []

        width_s = max(backfill_minutes * 60, SESSION_GAP_MS // 1000)
        cap = max(1, max_ticks if max_ticks is not None else self.config.backfill_max_ticks)
        windows: list[list[TickRecord]] = []
        held = 0
        cursor_ms = newest_ms + 1
        span_floor_ms = newest_ms - SESSION_WALK_MAX_SPAN_MS

        for _ in range(SESSION_WALK_MAX_WINDOWS + 1):
            if cursor_ms <= 0 or cursor_ms <= span_floor_ms:
                break
            to_s = -(-cursor_ms // 1000)
            from_s = max(0, cursor_ms // 1000 - width_s, span_floor_ms // 1000)
            found = self.backend.copy_ticks_range(state.symbol, from_s, to_s, flags)
            if found is None:
                break
            fresh = [t for t in found if t.time_msc < cursor_ms]
            if not fresh:
                break
            edge = self._session_edge_in(fresh, SESSION_GAP_MS)
            if edge:
                windows.append(fresh[edge:])
                break
            windows.append(fresh)
            held += len(fresh)
            cursor_ms = from_s * 1000
            width_s = SESSION_GAP_MS // 1000
            if held >= cap:
                break

        ticks = [t for win in reversed(windows) for t in win]
        if len(ticks) > cap:
            ticks = ticks[page_start_index(ticks, len(ticks), cap) :]
        return ticks

    @staticmethod
    def _session_edge_in(ticks: list[TickRecord], gap_ms: int) -> int:
        edge = 0
        for idx in range(1, len(ticks)):
            if ticks[idx].time_msc - ticks[idx - 1].time_msc >= gap_ms:
                edge = idx
        return edge

    # -- Book subscribe & polling -------------------------------------------

    def _handle_subscribe_book(self, msg: dict[str, Any]) -> None:
        symbol = _opt_str(msg, "symbol").strip()
        if not symbol:
            return
        if not self.ensure_terminal_ready(notify_if_unavailable=True, symbol=symbol):
            return

        state = self._ensure_symbol_state(symbol)
        if state is None:
            return

        depth_raw = msg.get("depth")
        state.book_depth = (
            max(1, _opt_int(msg, "depth", 20)) if depth_raw is not None else None
        )

        if not state.book_subscribed:
            if not self.backend.market_book_add(symbol):
                err_code, err_msg = self.backend.last_error()
                self.send_notice(
                    level="attention",
                    headline=f"Depth of Market unavailable for '{symbol}'",
                    next_step=(
                        f"Check that your broker provides DOM for '{symbol}' "
                        f"(error {err_code}: {err_msg})"
                    ),
                    symbol=symbol,
                )
                return
            state.book_subscribed = True
            state.book_has_snapshot = False
            state.last_bids.clear()
            state.last_asks.clear()
            state.book_retry_at_ms = 0.0

        self._poll_book_symbol(state, force_snapshot=True)

    def _book_stamp_utc_ms(self, state: SymbolState) -> int:
        now_perf_ms = time.perf_counter() * 1000.0
        tick = self.backend.symbol_info_tick(state.symbol)
        if tick is not None and tick.time_msc != state.book_print_msc:
            state.book_print_msc = tick.time_msc
            state.book_print_seen_ms = now_perf_ms
        if state.book_print_msc is None:
            server_ms = int((time.time() + state.offset_s) * 1000)
        else:
            server_ms = state.book_print_msc + int(now_perf_ms - state.book_print_seen_ms)
        state.last_book_stamp_ms = max(state.last_book_stamp_ms, server_ms)
        return state.last_book_stamp_ms - state.offset_s * 1000

    def _poll_book_symbol(
        self, state: SymbolState, *, force_snapshot: bool = False
    ) -> None:
        if not state.book_subscribed:
            return
        now_ms = time.perf_counter() * 1000.0
        if not force_snapshot:
            if now_ms < state.book_retry_at_ms:
                return
            if now_ms - state.last_book_ms < self.config.book_min_interval_ms:
                return

        raw_book = self.backend.market_book_get(state.symbol)
        if not raw_book:
            state.book_retry_at_ms = now_ms + BOOK_UNAVAILABLE_RETRY_MS
            return
        state.book_retry_at_ms = 0.0

        bids_map, asks_map, has_liquidity = build_book_maps(raw_book, state.digits)
        if state.book_depth is not None:
            bids_map = dict(list(bids_map.items())[: state.book_depth])
            asks_map = dict(list(asks_map.items())[: state.book_depth])
        if not bids_map and not asks_map:
            state.book_retry_at_ms = now_ms + BOOK_UNAVAILABLE_RETRY_MS
            return
        if not has_liquidity:
            state.book_retry_at_ms = now_ms + BOOK_UNAVAILABLE_RETRY_MS

        utc_ms = self._book_stamp_utc_ms(state)

        if not state.book_has_snapshot or force_snapshot:
            state.book_seq += 1
            state.book_has_snapshot = True
            state.last_bids = bids_map
            state.last_asks = asks_map
            state.last_book_ms = now_ms
            self.send(
                {
                    "type": "book_snapshot",
                    "symbol": state.symbol,
                    "timestamp_ms": utc_ms,
                    "sequence": state.book_seq,
                    "bids": [
                        {"price": p, "quantity": q} for p, q in bids_map.items()
                    ],
                    "asks": [
                        {"price": p, "quantity": q} for p, q in asks_map.items()
                    ],
                }
            )
            return

        bid_deltas = diff_book_side(state.last_bids, bids_map, descending=True)
        ask_deltas = diff_book_side(state.last_asks, asks_map, descending=False)
        changed = bool(bid_deltas or ask_deltas)
        if not changed and now_ms - state.last_book_ms < BOOK_CONFIRM_INTERVAL_MS:
            return

        state.book_seq += 1
        state.last_bids = bids_map
        state.last_asks = asks_map
        state.last_book_ms = now_ms
        self.send(
            {
                "type": "book_delta",
                "symbol": state.symbol,
                "timestamp_ms": utc_ms,
                "sequence": state.book_seq,
                "bids": bid_deltas,
                "asks": ask_deltas,
            }
        )

    # -- Live tick & deal_counter pumping -----------------------------------

    def _pump_tape_symbol(self, state: SymbolState) -> None:
        if not state.tape_subscribed:
            return
        rounds = 0
        count = TICKS_PER_PUMP_ROUND
        flags = state.tick_flags()
        while rounds < MAX_PUMP_ROUNDS:
            rounds += 1
            ticks = self.backend.copy_ticks_from(
                state.symbol, state.cursor_msc // 1000, count, flags
            )
            if ticks is None:
                if not self.backend.terminal_connected():
                    self._terminal_ready = False
                    self.send_notice(
                        level="reconnecting",
                        headline="Lost connection to MetaTrader 5 terminal",
                        next_step="Ensure MetaTrader 5 is running and logged in",
                        symbol=state.symbol,
                    )
                return
            if not ticks:
                state.catching_up = False
                return

            deals: int | None = None
            if state.deal_counter_enabled:
                info = self.backend.symbol_info(state.symbol)
                deals = None if info is None else info.session_deals

            fresh, state.cursor_msc, state.sent_at_cursor = unsent_ticks(
                ticks, state.cursor_msc, state.sent_at_cursor
            )
            mapped_batch: list[dict[str, Any]] = []
            for tick in fresh:
                state.seq += 1
                mapped = state.mapper.map_tick(tick, state.seq)
                if mapped is not None:
                    mapped_batch.append(mapped)

            if state.catching_up and mapped_batch:
                self.send(
                    {
                        "type": "recovered_trades",
                        "symbol": state.symbol,
                        "trades": mapped_batch,
                    }
                )
            elif len(mapped_batch) == 1:
                self.send(
                    {
                        "type": "trade",
                        "symbol": state.symbol,
                        "trade": mapped_batch[0],
                    }
                )
            elif len(mapped_batch) > 1:
                self.send(
                    {
                        "type": "trades_batch",
                        "symbol": state.symbol,
                        "trades": mapped_batch,
                    }
                )

            if deals is not None and deals != state.last_deals and mapped_batch:
                state.last_deals = deals
                self.send(
                    {
                        "type": "deal_counter",
                        "symbol": state.symbol,
                        "timestamp_ms": mapped_batch[-1]["timestamp_ms"],
                        "deals": deals,
                    }
                )

            if len(ticks) < count:
                state.catching_up = False
                return
            if not fresh:
                if count >= MAX_TICKS_PER_REQUEST:
                    return
                count = min(count * 2, MAX_TICKS_PER_REQUEST)

    # -- OHLCV history ------------------------------------------------------

    def _handle_fetch_ohlcv(self, msg: dict[str, Any]) -> None:
        request_id = _opt_int(msg, "request_id", 0)
        symbol = _opt_str(msg, "symbol").strip()
        interval_ms = _opt_int(msg, "interval_ms", 60_000)
        span_ms = _opt_int(msg, "span_ms", 30 * 86_400_000)
        if not symbol:
            return
        if not self.ensure_terminal_ready(notify_if_unavailable=True, symbol=symbol):
            self._send_ohlcv_response(request_id, symbol, interval_ms, [], True)
            return

        state = self._ensure_symbol_state(symbol)
        if state is None:
            self._send_ohlcv_response(request_id, symbol, interval_ms, [], True)
            return

        timeframe, step_s = INTERVAL_TO_TIMEFRAME.get(interval_ms, (TIMEFRAME_M1, 60))
        actual_interval_ms = step_s * 1000
        now_server_s = int(time.time() + state.offset_s)
        before_ms_raw = msg.get("before_ms")
        to_server_s = (
            (_opt_int(msg, "before_ms", 0) + state.offset_s * 1000) // 1000
            if before_ms_raw is not None
            else now_server_s
        )
        from_server_s = max(0, to_server_s - max(step_s, span_ms // 1000))
        max_bars = self.config.rates_max_bars

        bars, _ = self._fetch_rates_paged(
            state,
            timeframe=timeframe,
            step_s=step_s,
            from_s=from_server_s,
            to_s=to_server_s,
            max_bars=max(1, max_bars),
        )

        quotes_only = state.tape == "quotes"
        out_candles: list[dict[str, Any]] = []
        for bar in bars:
            volume = bar.tick_volume if quotes_only else bar.real_volume
            if volume <= 0:
                volume = bar.tick_volume
            if volume <= 0:
                continue
            open_time_ms = bar.time_s * 1000 - state.offset_s * 1000
            out_candles.append(
                {
                    "open_time_ms": open_time_ms,
                    "close_time_ms": open_time_ms + actual_interval_ms - 1,
                    "open": format_price(bar.open, state.digits),
                    "high": format_price(bar.high, state.digits),
                    "low": format_price(bar.low, state.digits),
                    "close": format_price(bar.close, state.digits),
                    "volume": str(volume),
                    "buy_volume": None,
                    "sell_volume": None,
                    "trade_count": bar.tick_volume,
                }
            )

        self._send_ohlcv_response(
            request_id, symbol, actual_interval_ms, out_candles, True
        )

    def _send_ohlcv_response(
        self,
        request_id: int,
        symbol: str,
        interval_ms: int,
        candles: list[dict[str, Any]],
        is_last: bool,
    ) -> None:
        self.send(
            {
                "type": "ohlcv_history",
                "request_id": request_id,
                "symbol": symbol,
                "interval_ms": interval_ms,
                "candles": candles,
                "is_last": is_last,
            }
        )

    def _fetch_rates_paged(
        self,
        state: SymbolState,
        *,
        timeframe: int,
        step_s: int,
        from_s: int,
        to_s: int,
        max_bars: int,
    ) -> tuple[list[RateBar], bool]:
        by_time: dict[int, RateBar] = {}
        anchor = to_s
        page_bars = min(RATES_PAGE_BARS, max(RATES_MIN_PAGE_BARS, max_bars))
        partial = False
        pages = 0

        while pages < RATES_MAX_PAGES:
            chunk = self.backend.copy_rates_from(state.symbol, timeframe, anchor, page_bars)
            pages += 1
            while (
                chunk is None
                and self.backend.last_error()[0] == MT5_INVALID_PARAMS
                and page_bars > RATES_MIN_PAGE_BARS
            ):
                page_bars = max(page_bars // 2, RATES_MIN_PAGE_BARS)
                chunk = self.backend.copy_rates_from(
                    state.symbol, timeframe, anchor, page_bars
                )
            if chunk is None:
                partial = bool(by_time)
                break
            if not chunk:
                break
            for bar in chunk:
                by_time[bar.time_s] = bar
            oldest = chunk[0].time_s
            if oldest <= from_s:
                break
            if len(chunk) < page_bars:
                break
            if len(by_time) >= max_bars:
                break
            anchor = oldest - step_s
        else:
            partial = bool(by_time)

        ordered = [by_time[t] for t in sorted(by_time) if t >= from_s]
        if len(ordered) > max_bars:
            ordered = ordered[-max_bars:]
            partial = True
        return (ordered, partial)

    # -- History paging (load_older) ----------------------------------------

    def _earliest_tick_ms(self, state: SymbolState) -> int | None:
        if state.earliest_known:
            return state.earliest_ms
        found = self.backend.copy_ticks_from(state.symbol, 0, 1, COPY_TICKS_ALL)
        if not found:
            state.earliest_known = True
            return None
        claimed = found[0].time_msc
        to_s = claimed // 1000
        from_s = max(0, to_s - SESSION_WALK_MAX_SPAN_MS // 1000)
        below = self.backend.copy_ticks_range(state.symbol, from_s, to_s, COPY_TICKS_ALL)
        state.earliest_known = True
        if below and any(t.time_msc < claimed for t in below):
            return None
        state.earliest_ms = claimed
        return claimed

    def _handle_load_older(self, msg: dict[str, Any]) -> None:
        request_id = _opt_int(msg, "request_id", 0)
        symbol = _opt_str(msg, "symbol").strip()
        before_utc_ms = _opt_int(msg, "before_ms", 0)
        requested = _opt_int(msg, "count", 2000)
        if not symbol:
            return
        if not self.ensure_terminal_ready(notify_if_unavailable=True, symbol=symbol):
            self._send_history_prepended(request_id, symbol, [], False)
            return

        state = self._ensure_symbol_state(symbol)
        if state is None:
            self._send_history_prepended(request_id, symbol, [], False)
            return

        wanted = max(1, min(requested, LOAD_OLDER_MAX_TICKS))
        before_server_ms = before_utc_ms + state.offset_s * 1000
        floor_ms = self._earliest_tick_ms(state)
        flags = state.tick_flags()

        pages: list[list[TickRecord]] = []
        held = 0
        cursor_ms = before_server_ms
        window_s = LOAD_OLDER_FIRST_WINDOW_S
        calls = 0

        while held < wanted and calls < LOAD_OLDER_MAX_PAGES:
            if floor_ms is not None and cursor_ms <= floor_ms:
                break
            if cursor_ms <= 0:
                break
            calls += 1
            to_s = -(-cursor_ms // 1000)
            from_s = max(0, cursor_ms // 1000 - window_s)
            found = self.backend.copy_ticks_range(state.symbol, from_s, to_s, flags)
            if found is None:
                break
            fresh = [t for t in found if t.time_msc < cursor_ms]
            if fresh:
                pages.append(fresh)
                held += len(fresh)
                window_s = LOAD_OLDER_FIRST_WINDOW_S
            else:
                window_s = min(
                    window_s * LOAD_OLDER_WINDOW_GROWTH, LOAD_OLDER_MAX_WINDOW_S
                )
            cursor_ms = from_s * 1000

        ticks = [t for page in reversed(pages) for t in page]
        trimmed = page_start_index(ticks, len(ticks), wanted)
        if trimmed:
            ticks = ticks[trimmed:]

        exhausted = floor_ms is not None and cursor_ms <= floor_ms and trimmed == 0

        # Use an isolated mapper so paged history does not corrupt live tick-rule state.
        hist_mapper = state.mapper.clone_fresh()
        trades: list[dict[str, Any]] = []
        for tick in ticks:
            state.seq += 1
            mapped = hist_mapper.map_tick(tick, state.seq)
            if mapped is not None:
                trades.append(mapped)

        self._send_history_prepended(request_id, symbol, trades, exhausted)

    def _send_history_prepended(
        self,
        request_id: int,
        symbol: str,
        trades: list[dict[str, Any]],
        exhausted: bool,
    ) -> None:
        self.send(
            {
                "type": "history_prepended",
                "request_id": request_id,
                "symbol": symbol,
                "trades": trades,
                "exhausted": exhausted,
            }
        )

    # -- Symbol list --------------------------------------------------------

    def _handle_list_symbols(self, msg: dict[str, Any]) -> None:
        request_id = _opt_int(msg, "request_id", 0)
        if not self.ensure_terminal_ready(notify_if_unavailable=True):
            self.send(
                {
                    "type": "symbols_list",
                    "request_id": request_id,
                    "symbols": [],
                }
            )
            return

        infos = self.backend.symbols_get()
        query = _opt_str(msg, "query").strip().lower()
        items: list[dict[str, Any]] = []
        for info in infos:
            if query and query not in info.name.lower() and query not in info.description.lower():
                continue
            items.append(
                {
                    "symbol": info.name,
                    "description": info.description or None,
                    "exchange": None,
                    "tick_size": (
                        exact_decimal(info.trade_tick_size)
                        if info.trade_tick_size > 0
                        else None
                    ),
                }
            )

        self.send(
            {
                "type": "symbols_list",
                "request_id": request_id,
                "symbols": items,
            }
        )

    # -- Inbound socket pumping & main loop ---------------------------------

    def pump_commands(self) -> None:
        for _ in range(MAX_COMMAND_READS):
            readable, _, _ = select.select([self.sock], [], [], 0)
            if not readable:
                break
            chunk = self.sock.recv(COMMAND_READ_BYTES)
            if not chunk:
                self.running = False
                return
            self.inbox += chunk
            if len(self.inbox) > MAX_COMMAND_LINE_BYTES and b"\n" not in self.inbox:
                self.inbox = b""
                self.send_notice(
                    level="attention",
                    headline="Dropped oversized inbound command line",
                    next_step="Keep plugin commands under 64 KiB",
                )
                return
            while b"\n" in self.inbox:
                raw_line, self.inbox = self.inbox.split(b"\n", 1)
                if not raw_line.strip():
                    continue
                try:
                    msg = json.loads(raw_line.decode("utf-8"))
                except (UnicodeDecodeError, json.JSONDecodeError):
                    self.send_notice(
                        level="attention",
                        headline="Ignored malformed JSON command from host",
                        next_step="Verify host NDJSON framing",
                    )
                    continue
                if isinstance(msg, dict):
                    try:
                        self.handle_command(msg)
                    except (TypeError, ValueError) as exc:
                        self.send_notice(
                            level="attention",
                            headline="Ignored command with invalid field",
                            next_step=str(exc),
                        )
                    if not self.running:
                        return

    def run_loop(self) -> None:
        """Main event loop polling commands, ticks, DOM, and settlements."""
        self.start()
        tick_interval = self.config.tick_poll_ms / 1000.0
        book_interval = self.config.book_poll_ms / 1000.0
        next_tick = next_book = time.perf_counter()
        try:
            while self.running:
                self.pump_commands()
                if not self.running:
                    break
                now = time.perf_counter()
                if self._terminal_ready:
                    if now >= next_tick:
                        for state in list(self.symbols.values()):
                            if state.tape_subscribed:
                                self._pump_tape_symbol(state)
                                self._check_settlement(state)
                        next_tick = now + tick_interval
                    if now >= next_book:
                        for state in list(self.symbols.values()):
                            if state.book_subscribed:
                                self._poll_book_symbol(state)
                        next_book = now + book_interval
                self.flush()
                idle = min(next_tick, next_book) - time.perf_counter()
                if idle > 0:
                    # Wait on socket readability up to the next poll deadline.
                    select.select([self.sock], [], [], min(idle, 0.02))
        finally:
            self.close()

    def close(self) -> None:
        for state in self.symbols.values():
            if state.book_subscribed:
                try:
                    self.backend.market_book_release(state.symbol)
                except Exception:
                    pass
                state.book_subscribed = False
        try:
            self.flush()
        except OSError:
            pass
        self.backend.shutdown()


# ---------------------------------------------------------------------------
# CLI & configuration loading
# ---------------------------------------------------------------------------


def load_config_file(path: str | None) -> dict[str, Any]:
    if not path:
        return {}
    file_path = Path(path)
    raw = file_path.read_bytes()
    if file_path.suffix.lower() == ".toml":
        if tomllib is None:
            raise RuntimeError("TOML config requires Python 3.11+")
        data = tomllib.loads(raw.decode("utf-8"))
    else:
        data = json.loads(raw.decode("utf-8"))
    return data if isinstance(data, dict) else {}


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Quantick Provider Plugin Protocol v1 adapter for MetaTrader 5"
    )
    parser.add_argument("--host", default="127.0.0.1", help="Quantick plugin host address")
    parser.add_argument("--port", type=int, required=True, help="Quantick plugin host port")
    parser.add_argument("--secret-file", required=True, help="Path to hex auth token file")
    parser.add_argument("--config", default=None, help="Optional JSON or TOML config file")
    parser.add_argument("--utc-offset-s", type=int, default=None, help="Explicit server_time - UTC offset in seconds")
    parser.add_argument("--side-mode", choices=("tick_rule", "flags"), default=None, help="Aggressor side inference mode")
    parser.add_argument("--tick-poll-ms", type=float, default=None, help="Tick polling interval in milliseconds")
    parser.add_argument("--book-poll-ms", type=float, default=None, help="DOM polling interval in milliseconds")
    parser.add_argument("--book-min-interval-ms", type=float, default=None, help="Minimum interval between DOM updates in ms")
    parser.add_argument("--clock-cache", default=None, help="Path to UTC offset cache file")
    return parser


def run_plugin(
    argv: list[str] | None = None,
    backend: Mt5Backend | None = None,
) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)
    file_cfg = load_config_file(args.config)

    token = Path(args.secret_file).read_text("utf-8").strip()
    cache_path_raw = args.clock_cache or file_cfg.get("clock_cache")
    config = PluginConfig(
        host=args.host,
        port=args.port,
        secret_file=args.secret_file,
        utc_offset_s=(
            args.utc_offset_s
            if args.utc_offset_s is not None
            else file_cfg.get("utc_offset_s")
        ),
        side_mode=args.side_mode or str(file_cfg.get("side_mode", "tick_rule")),
        tick_poll_ms=float(
            args.tick_poll_ms
            if args.tick_poll_ms is not None
            else file_cfg.get("tick_poll_ms", 20.0)
        ),
        book_poll_ms=float(
            args.book_poll_ms
            if args.book_poll_ms is not None
            else file_cfg.get("book_poll_ms", 5.0)
        ),
        book_min_interval_ms=float(
            args.book_min_interval_ms
            if args.book_min_interval_ms is not None
            else file_cfg.get("book_min_interval_ms", 20.0)
        ),
        backfill_minutes=int(file_cfg.get("backfill_minutes", 720)),
        backfill_max_ticks=int(file_cfg.get("backfill_max_ticks", 200_000)),
        rates_max_bars=int(file_cfg.get("rates_max_bars", RATES_DEFAULT_MAX_BARS)),
        clock_cache=Path(cache_path_raw) if cache_path_raw else None,
    )

    active_backend: Mt5Backend = backend if backend is not None else LiveMt5Backend()
    try:
        with socket.create_connection((config.host, config.port), timeout=10.0) as sock:
            sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            session = Mt5PluginSession(sock, token, active_backend, config)
            session.run_loop()
        return 0
    except KeyboardInterrupt:
        return 0
    except OSError as exc:
        log("PLUGIN_MT5_SOCKET_ERROR", error=str(exc))
        return 1


if __name__ == "__main__":
    raise SystemExit(run_plugin())
