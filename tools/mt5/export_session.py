"""Export one MetaTrader 5 session as a quantick replay recording.

Run once per download, then exit — this is deliberately *not* the streaming
bridge. A tape export moves tens of millions of ticks and hundreds of
megabytes; sharing the live bridge's socket with that would mean a download
could stall, or take down, a chart someone is trading on. A separate process
also needs no EA attached to a chart: it talks to the already-running,
already-logged-in terminal through the official MetaTrader5 package, and no
credentials are read, stored or written anywhere.

It writes the two files `quantick-replay` reads:

    <out>/<SYMBOL>/<YYYY-MM-DD>.csv           the tape, one executed trade per row
    <out>/<SYMBOL>/<YYYY-MM-DD>.context.csv   minute candles for the sessions before it

Usage:
  python tools/mt5/export_session.py --symbol WINQ26 --day 2026-08-12 \
      --context-sessions 5 --out <replay folder>

  python tools/mt5/export_session.py --probe --symbol WINQ26 --out <replay folder>

`--probe` writes no files: it reports which symbols match and which days the
broker actually holds data for, which is what lets the interface grey out a day
before the trader clicks it instead of failing afterwards.

Every diagnostic line is a single JSON object with an `event_code`, so the app
(or a human with jq) reads progress without scraping prose. Progress is
reported as it goes, so a caller can show a bar and cancel by killing this
process: nothing is left half-written, because each file is built beside its
destination and moved into place only once it is whole.
"""
from __future__ import annotations

import argparse
import json
import os
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path

SCHEMA_VERSION = 1

#: MQL5 tick flags — the same vocabulary the bridge and the Rust decoder use.
TICK_FLAG_BUY = 32
TICK_FLAG_SELL = 64

#: What one context candle covers. A minute, as every quantick provider
#: delivers: 2m/5m/15m are folds over these, computed in the app.
CONTEXT_INTERVAL_MS = 60_000

#: How many calendar days back a probe looks for tradable days.
PROBE_WINDOW_DAYS = 120

#: Where the live bridge used to remember the clock offset it measured: inside
#: the checkout this script sits in. Read, never written, from here: the bridge
#: owns that measurement.
LEGACY_BRIDGE_CACHE_PATH = (
    Path(__file__).resolve().parents[2]
    / "bridge"
    / "mt5"
    / ".quantick_bridge_cache.json"
)

#: The clock caches to consult, in order. `--clock-cache` puts the durable home
#: in front; without it only the legacy location is read, which is what a bare
#: command line has always done.
#:
#: Why this matters at all: after the close there is no fresh tick to measure
#: from, and an export with no offset refuses outright. A cache tied to one
#: checkout means the same terminal, the same broker and the same trader can
#: download from one folder and be refused from another — the difference
#: invisible from the interface.
BRIDGE_CACHE_PATHS = [LEGACY_BRIDGE_CACHE_PATH]

# What Quantick asks on screen when no clock can be measured, answered as
# `--utc-offset-s`.
BROKER_CLOCK_QUESTION = {
    "key": "utc-offset-s",
    "label": "Broker clock",
    "note": "quantick could not measure it — the market is closed. This is what "
    "the times in the file will be written in, so it is stated, not measured. "
    "B3 brokers run at -03:00.",
    "choices": [
        {"value": str(hours * 3600), "label": label}
        for hours, label in [
            (-3, "-03:00"),
            (-5, "-05:00"),
            (0, "UTC"),
            (1, "+01:00"),
            (2, "+02:00"),
            (3, "+03:00"),
            (8, "+08:00"),
        ]
    ],
}

#: The durable home, once `--clock-cache` states one. Named rather than read
#: back out of the list above by position: "index 0 is the durable one" is a
#: contract nothing enforces.
CLOCK_CACHE: Path | None = None

#: Ticks accumulated before a progress line is emitted. Small enough that a bar
#: moves visibly on a slow export, large enough that reporting is not the cost.
PROGRESS_EVERY = 250_000

#: Below this many flagged prints a lopsided day proves nothing — a handful of
#: trades can legitimately all be buys. A full session of them cannot.
ONE_SIDED_PROOF_PRINTS = 1_000

#: Largest share of the flagged prints the minority side may hold while the
#: flags still count as one-sided. The B3 broker probed on 2026-07-23 stamped
#: BUY on literally every tick, but a broker stamping 99.9% of one side is
#: telling the same lie with a few typos in it.
ONE_SIDED_MINORITY_MAX_SHARE = 0.005


def flags_are_one_sided(flag_buys: int, flag_sells: int) -> bool:
    """Whether a day's venue flags read as a stamped constant, not a market."""
    flagged = flag_buys + flag_sells
    if flagged < ONE_SIDED_PROOF_PRINTS:
        return False
    return min(flag_buys, flag_sells) <= flagged * ONE_SIDED_MINORITY_MAX_SHARE


def spread_side(price: float, bid: float, ask: float) -> str:
    """The side of the spread a price printed on, or "" without evidence."""
    if ask > 0 and price >= ask:
        return "B"
    if bid > 0 and price <= bid:
        return "S"
    return ""


def fill_missing_sides(prints: list) -> tuple[list, int]:
    """Decide every print left without a side, honestly and deterministically.

    An undecided print falls back to the price's side of the spread, then to
    the last decided side; leading prints with nothing before them inherit the
    first decided side. Returns the completed prints and how many were
    inferred. Raises ``ValueError`` when no print at all can be decided — a
    made-up side would chart a lie, so the caller must refuse to export.
    """
    filled = []
    inferred = 0
    carried = ""
    for stamp, price, bid, ask, volume, side in prints:
        if not side:
            side = spread_side(price, bid, ask) or carried
            if side:
                inferred += 1
        if side:
            carried = side
        filled.append((stamp, price, bid, ask, volume, side))
    first_decided = next((side for *_, side in filled if side), "")
    if not first_decided:
        raise ValueError("no print carries a decidable side")
    for index, (stamp, price, bid, ask, volume, side) in enumerate(filled):
        if side:
            break
        inferred += 1
        filled[index] = (stamp, price, bid, ask, volume, first_decided)
    return filled, inferred


def rederive_sides(prints: list) -> tuple[list, int]:
    """Re-derive every side with the tick rule, ignoring the venue's flags.

    Uptick bought, downtick sold, unchanged keeps the last direction — the
    same policy the live bridge defaults to (`side_source = "tick_rule"` in
    feeds.toml), so a replayed day and a lived day read the same. Prints
    before any price movement fall back to the spread, then inherit the first
    decided side. Raises ``ValueError`` when the whole day is undecidable.
    """
    rederived = []
    previous_price = None
    carried = ""
    for stamp, price, bid, ask, volume, _ in prints:
        if previous_price is None or price == previous_price:
            side = carried or spread_side(price, bid, ask)
        elif price > previous_price:
            side = "B"
        else:
            side = "S"
        if side:
            carried = side
        previous_price = price
        rederived.append((stamp, price, bid, ask, volume, side))
    filled, _ = fill_missing_sides(rederived)
    inferred = sum(1 for *_, side in filled if side)
    return filled, inferred


def emit(event_code: str, **fields) -> None:
    """Print one structured JSON diagnostic line to stderr."""
    print(
        json.dumps({"event_code": event_code, "schema_version": SCHEMA_VERSION, **fields}),
        file=sys.stderr,
        flush=True,
    )


def refuse(
    event_code: str, headline: str, every_day: bool = False, **fields
) -> None:
    """A failure Quantick shows: what happened, and the `fix` beside it."""
    emit(event_code, replay="failed", headline=headline, every_day=every_day, **fields)


def load_mt5():
    """Attach to the running terminal, or explain what to do about it."""
    try:
        import MetaTrader5 as mt5
    except ImportError:
        refuse(
            "EXPORT_PKG_MISSING",
            "the MetaTrader 5 Python package is not installed",
            every_day=True,
            fix="pip install MetaTrader5",
        )
        raise SystemExit(2) from None

    if not mt5.initialize():
        code, message = mt5.last_error()
        refuse(
            "EXPORT_ATTACH_FAILED",
            "quantick could not reach the MetaTrader 5 terminal",
            every_day=True,
            last_error_code=code,
            last_error_msg=message,
            fix="open and log in to the MetaTrader 5 terminal, then try again",
        )
        raise SystemExit(2)
    return mt5


def offset_from_any_cached_symbol() -> tuple[int, str] | None:
    """An offset the live bridge measured, for any symbol on this terminal.

    Server time minus UTC is a property of the *broker's server*, not of one
    instrument: every symbol on a terminal is stamped by the same clock. The
    bridge caches per symbol because that is where it measures; reading any
    entry back is therefore sound, and it is what makes exporting work outside
    market hours — which is when a trader actually downloads a replay.
    """
    for path in BRIDGE_CACHE_PATHS:
        try:
            cache = json.loads(path.read_text("utf-8"))
        except Exception:  # noqa: BLE001 - no cache is a normal first run
            continue
        for cached_symbol, entry in sorted(cache.items()):
            try:
                return int(entry["utc_offset_s"]), cached_symbol
            except (KeyError, TypeError, ValueError):
                continue
    return None


def server_utc_offset_s(mt5, symbol: str, override: int | None) -> int:
    """Server time minus UTC, in seconds.

    Measured by the live bridge's own routine rather than a second way here:
    the two must agree, or a downloaded day would sit an hour away from the
    same day streamed live and the seam would be invisible.
    """
    if override is not None:
        emit("EXPORT_UTC_OFFSET", source="explicit", server_utc_offset_s=override)
        return override

    sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "bridge" / "mt5"))
    try:
        from quantick_bridge import measure_utc_offset_s, set_clock_cache

        # If the market is open this measures a fresh offset, and the bridge
        # writes it down. Point it at the same durable home the app reads, or
        # a measurement made during an export would be remembered where only
        # this checkout can find it.
        if CLOCK_CACHE is not None:
            set_clock_cache(str(CLOCK_CACHE))
        offset = measure_utc_offset_s(symbol, None)
        emit("EXPORT_UTC_OFFSET", source="bridge", server_utc_offset_s=offset)
        return offset
    except Exception:  # noqa: BLE001 - a quiet market is the common case
        pass

    # The bridge refuses without a fresh tick. Exports happen after the close,
    # so fall back to what it measured earlier on this same terminal.
    cached = offset_from_any_cached_symbol()
    if cached is not None:
        offset, measured_on = cached
        emit(
            "EXPORT_UTC_OFFSET",
            source="bridge_cache",
            server_utc_offset_s=offset,
            measured_on_symbol=measured_on,
            note="server time is one clock for every symbol on this terminal",
        )
        return offset

    refuse(
        "EXPORT_UTC_OFFSET_UNMEASURED",
        "quantick does not know this broker's clock offset yet",
        every_day=True,
        ask=BROKER_CLOCK_QUESTION,
        fix="connect this symbol live once so the clock offset is measured, "
        "or pass --utc-offset-s (B3 brokers use -10800)",
    )
    raise SystemExit(2)


def fmt_price(value: float, digits: int) -> str:
    """Format a price at the symbol's own precision.

    Fixed decimals, not `%g`: six significant digits is plenty for an index
    future and silently lossy for a five-decimal FX pair, and a replay that
    rounds prices is a replay that fills at prices the market never showed.
    """
    return f"{value:.{digits}f}"


def fmt_volume(value: float) -> str:
    """Format a quantity without trailing zeros, and without rounding."""
    text = f"{value:.8f}".rstrip("0").rstrip(".")
    return text or "0"


def offset_label(offset_s: int) -> str:
    """`-10800` → `-03:00`, the spelling the replay format declares."""
    sign = "-" if offset_s < 0 else "+"
    total = abs(offset_s) // 60
    return f"{sign}{total // 60:02d}:{total % 60:02d}"


def server_day_bounds(day: str, offset_s: int) -> tuple[datetime, datetime]:
    """The UTC instants MT5 wants for one *server-local* calendar day.

    MetaTrader stamps ticks in server time but `copy_ticks_range` takes naive
    UTC datetimes, so a day is bracketed by shifting the wall clock rather than
    by trusting either clock alone.
    """
    start = datetime.strptime(day, "%Y-%m-%d").replace(tzinfo=timezone.utc)
    return start, start + timedelta(days=1)


def resolve_symbol(mt5, symbol: str) -> int:
    """Make sure the terminal will serve this symbol; return its price digits."""
    info = mt5.symbol_info(symbol)
    if info is None:
        refuse(
            "EXPORT_SYMBOL_UNKNOWN",
            f"the terminal does not serve {symbol}",
            every_day=True,
            symbol=symbol,
            fix="check the spelling against the terminal's Market Watch; "
            "expired contracts are often hidden until 'Show all' is on",
        )
        raise SystemExit(3)
    if not mt5.symbol_select(symbol, True):
        code, message = mt5.last_error()
        refuse(
            "EXPORT_SYMBOL_UNAVAILABLE",
            f"the terminal does not serve {symbol}",
            every_day=True,
            symbol=symbol,
            last_error_code=code,
            last_error_msg=message,
            fix="add the symbol to Market Watch in the terminal, then try again",
        )
        raise SystemExit(3)
    return int(info.digits)


def probe(mt5, symbol: str, offset_s: int) -> int:
    """Report the days this broker actually holds data for, and write nothing."""
    resolve_symbol(mt5, symbol)
    now = datetime.now(timezone.utc) + timedelta(seconds=offset_s)
    since = now - timedelta(days=PROBE_WINDOW_DAYS)
    rates = mt5.copy_rates_range(symbol, mt5.TIMEFRAME_D1, since, now)
    days = []
    if rates is not None:
        days = [
            datetime.fromtimestamp(int(r["time"]), timezone.utc).strftime("%Y-%m-%d")
            for r in rates
            if r["tick_volume"] > 0
        ]
    emit(
        "EXPORT_DAYS_AVAILABLE",
        replay="days",
        symbol=symbol,
        window_days=PROBE_WINDOW_DAYS,
        days=[{"day": day, "detail": "trades"} for day in days],
        note="days the broker holds daily bars for; a day absent here has no tape either",
    )
    return 0


def write_atomically(path: Path, body: str) -> int:
    """Write beside the destination, then move into place.

    A cancelled download must not leave a half-written CSV that the session
    browser would then list as a playable day.
    """
    path.parent.mkdir(parents=True, exist_ok=True)
    scratch = path.with_suffix(path.suffix + ".part")
    scratch.write_text(body, encoding="utf-8", newline="")
    os.replace(scratch, path)
    return path.stat().st_size


def export_tape(
    mt5, symbol: str, day: str, offset_s: int, digits: int, out: Path
) -> tuple[Path, int]:
    """Write the day's executed trades as a quantick-replay tick file."""
    start, end = server_day_bounds(day, offset_s)
    ticks = mt5.copy_ticks_range(symbol, start, end, mt5.COPY_TICKS_TRADE)
    if ticks is None:
        code, message = mt5.last_error()
        refuse(
            "EXPORT_TAPE_FAILED",
            "the terminal served no ticks for that day",
            symbol=symbol,
            day=day,
            last_error_code=code,
            last_error_msg=message,
            fix="the terminal served no ticks for this day; pick another day, "
            "or open the symbol's chart once so the terminal downloads its history",
        )
        raise SystemExit(4)

    # First pass: parse, keep every print. Sides are decided *after* the whole
    # day is seen, because MT5 aggressor flags are broker-dependent: the B3
    # broker probed on 2026-07-23 stamped BUY on every tick, and a whole
    # session of flags on one side is that broker lying, not a market that
    # never sold. The live bridge defaults to the tick rule for exactly this
    # reason (see `[metatrader] side_source` in feeds.toml); an export that
    # trusted those flags would replay a one-sided tape as if it were fact.
    prints: list[tuple[datetime, float, float, float, float, str]] = []
    flag_buys = 0
    flag_sells = 0
    for tick in ticks:
        price = tick["last"]
        # A tick with no traded price is a quote update that COPY_TICKS_TRADE
        # let through; it is not a print and must not become a bar.
        if price <= 0:
            continue
        stamp = datetime.fromtimestamp(int(tick["time_msc"]) / 1000.0, timezone.utc)
        flags = int(tick["flags"])
        bid, ask = tick["bid"], tick["ask"]
        if flags & TICK_FLAG_BUY:
            side = "B"
            flag_buys += 1
        elif flags & TICK_FLAG_SELL:
            side = "S"
            flag_sells += 1
        else:
            side = ""
        volume = tick["volume_real"] or tick["volume"]
        prints.append((stamp, price, bid, ask, volume, side))
        if len(prints) % PROGRESS_EVERY == 0:
            emit(
                "EXPORT_TAPE_PROGRESS",
                replay="progress",
                symbol=symbol,
                day=day,
                trades=len(prints),
            )

    if not prints:
        refuse(
            "EXPORT_TAPE_EMPTY",
            f"{symbol} has no trades on {day}",
            symbol=symbol,
            day=day,
            fix="this day has no executed trades — a holiday, a weekend, or "
            "before the contract started trading. Pick another day.",
        )
        raise SystemExit(4)

    # Held rather than re-asked below: the summary has to report what was
    # *decided*, and asking the predicate twice is how the two drift apart.
    one_sided_flags = flags_are_one_sided(flag_buys, flag_sells)
    if one_sided_flags:
        # The flags are untrustworthy for this whole day. Re-derive every side
        # with the tick rule — uptick bought, downtick sold, unchanged keeps
        # the last direction — the same safe default the live bridge charts
        # with, so a replayed day and a lived day read on one policy.
        side_source = "tick_rule"
        emit(
            "EXPORT_TAPE_SIDES_ONE_SIDED",
            symbol=symbol,
            day=day,
            flag_buys=flag_buys,
            flag_sells=flag_sells,
            action="infer_sides_by_tick_rule",
            note="a whole session flagged on one side is a broker stamping a "
            "constant, not a market; sides are inferred like the live bridge does",
        )
        try:
            prints, inferred_sides = rederive_sides(prints)
        except ValueError:
            emit(
                "EXPORT_TAPE_SIDES_UNDECIDABLE",
                symbol=symbol,
                day=day,
                fix="the whole day traded at one price with no usable quotes; "
                "sides cannot be inferred, and a made-up side would chart a lie",
            )
            raise SystemExit(4) from None
    else:
        # The venue answered for most prints; the ones it skipped fall back to
        # the price's side of the spread, then to the last decided side — an
        # inference, counted and declared below rather than passed off as the
        # exchange's own answer. The replay format rightly refuses an empty
        # side, so a print no rule can decide must fail here, loudly, not
        # hours later when the session is opened.
        try:
            prints, inferred_sides = fill_missing_sides(prints)
        except ValueError:
            emit(
                "EXPORT_TAPE_SIDES_UNDECIDABLE",
                symbol=symbol,
                day=day,
                fix="no print carries a venue flag or a usable quote; "
                "sides cannot be inferred, and a made-up side would chart a lie",
            )
            raise SystemExit(4) from None
        # Data honesty: the header must not claim the venue answered when it
        # did not, so any inference downgrades the whole file to the weaker
        # declaration.
        side_source = (
            "venue_flags_with_bid_ask_fallback" if inferred_sides else "venue_flags"
        )

    rows: list[str] = [
        "# quantick-replay 1",
        f"# symbol={symbol}",
        f"# timezone={offset_label(offset_s)}",
        f"# side_source={side_source}",
        "# source=MetaTrader 5 COPY_TICKS_TRADE, exported by quantick",
        "Date,Time,Price,Bid,Ask,Volume,Side",
    ]
    written = 0
    for stamp, price, bid, ask, volume, side in prints:
        rows.append(
            "{d},{t}.{ms:03d},{p},{b},{a},{v},{s}".format(
                d=f"{stamp:%Y-%m-%d}",
                t=f"{stamp:%H:%M:%S}",
                ms=stamp.microsecond // 1000,
                p=fmt_price(price, digits),
                # Empty, never zero: a quote the export does not have is
                # absent, and a zero would read as a price of zero.
                b=fmt_price(bid, digits) if bid > 0 else "",
                a=fmt_price(ask, digits) if ask > 0 else "",
                v=fmt_volume(volume),
                s=side,
            )
        )
        written += 1

    # Zero when the flags were thrown away: on a stamped day the venue answered
    # for every print and none of those answers survived into the file, so
    # reporting the count it stamped would credit it for work the tick rule did.
    emit(
        "EXPORT_TAPE_SIDES",
        symbol=symbol,
        side_source=side_source,
        venue_flagged=0 if one_sided_flags else flag_buys + flag_sells,
        inferred=inferred_sides,
    )

    path = out / symbol / f"{day}.csv"
    size = write_atomically(path, "\n".join(rows) + "\n")
    emit(
        "EXPORT_TAPE_WRITTEN",
        replay="progress",
        trades=written,
        symbol=symbol,
        day=day,
        path=str(path),
        ticks=written,
        bytes=size,
    )
    return path, written


def export_context(
    mt5, symbol: str, day: str, sessions: int, offset_s: int, digits: int, out: Path
) -> Path | None:
    """Write minute candles for the `sessions` trading days before `day`."""
    if sessions <= 0:
        return None
    start, _ = server_day_bounds(day, offset_s)
    # Ask by calendar span and count *trading* days from what comes back:
    # weekends and holidays are not the trader's arithmetic to do.
    since = start - timedelta(days=sessions * 3 + 10)
    rates = mt5.copy_rates_range(symbol, mt5.TIMEFRAME_M1, since, start)
    if rates is None or len(rates) == 0:
        code, message = mt5.last_error()
        emit(
            "EXPORT_CONTEXT_EMPTY",
            symbol=symbol,
            last_error_code=code,
            last_error_msg=message,
            note="the replay still plays; the chart opens at the first print",
        )
        return None

    wanted = sorted(
        {datetime.fromtimestamp(int(r["time"]), timezone.utc).date() for r in rates},
        reverse=True,
    )[:sessions]
    keep = set(wanted)
    # Short is a fact, not a failure: a contract younger than the span asked
    # for genuinely has fewer sessions. It is declared so the app can tell that
    # apart from a fetch that stopped early.
    complete = len(wanted) >= sessions

    rows = [
        "# quantick-context 1",
        f"# symbol={symbol}",
        f"# timezone={offset_label(offset_s)}",
        f"# interval_ms={CONTEXT_INTERVAL_MS}",
        f"# complete={str(complete).lower()}",
        "# source=MetaTrader 5 broker candles (no order flow)",
        "Date,Time,Open,High,Low,Close,Volume,Trades",
    ]
    candles = 0
    for rate in rates:
        stamp = datetime.fromtimestamp(int(rate["time"]), timezone.utc)
        if stamp.date() not in keep:
            continue
        volume = rate["real_volume"] or rate["tick_volume"]
        rows.append(
            "{d},{t}.000,{o},{h},{l},{c},{v},0".format(
                d=f"{stamp:%Y-%m-%d}",
                t=f"{stamp:%H:%M:%S}",
                o=fmt_price(rate["open"], digits),
                h=fmt_price(rate["high"], digits),
                l=fmt_price(rate["low"], digits),
                c=fmt_price(rate["close"], digits),
                v=fmt_volume(volume),
            )
        )
        candles += 1

    path = out / symbol / f"{day}.context.csv"
    size = write_atomically(path, "\n".join(rows) + "\n")
    emit(
        "EXPORT_CONTEXT_WRITTEN",
        replay="context",
        symbol=symbol,
        path=str(path),
        candles=candles,
        sessions=len(wanted),
        sessions_requested=sessions,
        complete=complete,
        bytes=size,
    )
    return path


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--symbol", required=True, help="MT5 symbol, e.g. WINQ26")
    parser.add_argument("--day", help="session day to export, YYYY-MM-DD")
    parser.add_argument(
        "--context-sessions",
        type=int,
        default=5,
        help="trading days of minute candles to fetch before --day (0 for none)",
    )
    parser.add_argument("--out", required=True, help="replay folder to write into")
    parser.add_argument(
        "--probe",
        action="store_true",
        help="report available days and write nothing",
    )
    parser.add_argument(
        "--utc-offset-s",
        type=int,
        default=None,
        help="server time minus UTC, in seconds (B3 brokers use -10800)",
    )
    parser.add_argument(
        "--clock-cache",
        default=None,
        help="file the bridge remembers the broker clock in; consulted before the legacy one",
    )
    args = parser.parse_args()

    if not args.probe and not args.day:
        parser.error("--day is required unless --probe is given")

    # Quantick names its data folder; the live bridge leaves the clock there.
    data_dir = os.environ.get("QUANTICK_PLUGIN_DATA_DIR")
    if not args.clock_cache and data_dir:
        args.clock_cache = str(Path(data_dir) / "mt5-clock.json")

    # In front of the legacy path, not instead of it: a trader whose clock was
    # measured before the cache moved must not be asked to measure it again.
    if args.clock_cache:
        global CLOCK_CACHE  # noqa: PLW0603 — one setting, stated once at startup
        CLOCK_CACHE = Path(args.clock_cache)
        BRIDGE_CACHE_PATHS.insert(0, CLOCK_CACHE)

    mt5 = load_mt5()
    try:
        offset_s = server_utc_offset_s(mt5, args.symbol, args.utc_offset_s)
        if args.probe:
            return probe(mt5, args.symbol, offset_s)

        out = Path(args.out)
        emit(
            "EXPORT_STARTED",
            symbol=args.symbol,
            day=args.day,
            context_sessions=args.context_sessions,
            out=str(out),
        )
        digits = resolve_symbol(mt5, args.symbol)
        tape, ticks = export_tape(mt5, args.symbol, args.day, offset_s, digits, out)
        context = export_context(
            mt5, args.symbol, args.day, args.context_sessions, offset_s, digits, out
        )
        emit(
            "EXPORT_DONE",
            replay="done",
            symbol=args.symbol,
            day=args.day,
            tape=str(tape),
            context=str(context) if context else None,
            ticks=ticks,
        )
        return 0
    finally:
        mt5.shutdown()


if __name__ == "__main__":
    raise SystemExit(main())
