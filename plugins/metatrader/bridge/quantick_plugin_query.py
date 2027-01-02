"""One read of the terminal for the `metatrader5` plugin: its symbol list, or
one symbol's candles. Prints one JSON object on stdout and ends; what went
wrong is the bridge's usual line on stderr. It reads only: no order, no
subscription.
"""
from __future__ import annotations

import argparse
import json
import time

import quantick_bridge
import quantick_bridge_attach
from quantick_bridge_core import BridgeExit, log, mt5, select_symbol
from quantick_bridge_rates import RatesMixin

#: The timeframes quantick asks for: milliseconds and the package's constant.
TIMEFRAMES = ((60_000, "TIMEFRAME_M1"), (86_400_000, "TIMEFRAME_D1"))


class Reader(RatesMixin):
    """The bridge's candle paging, without a session."""

    def __init__(self, symbol: str, max_bars: int) -> None:
        self.symbol = symbol
        self.args = argparse.Namespace(rates_max_bars=max_bars)


def require_package() -> None:
    if mt5 is None:
        log("BRIDGE_NO_MT5_PACKAGE", hint="pip install MetaTrader5")
        raise BridgeExit


def refuse_attach(failed) -> None:
    log("BRIDGE_TERMINAL_ATTACH_FAILED", mt5_error=str(failed))
    raise BridgeExit


def symbols(args: argparse.Namespace) -> dict:
    """The symbols of every running terminal, each name once."""
    require_package()
    paths = quantick_bridge_attach.running_terminals()
    listed, answered, failed = {}, False, None
    for _ in quantick_bridge_attach.attached(mt5, paths):
        answered = True
        found = mt5.symbols_get()
        if found is None:
            failed = mt5.last_error()
            continue
        for info in found:
            listed.setdefault(info.name, info)
    if not answered:
        refuse_attach(mt5.last_error() if paths else (None, quantick_bridge_attach.NOT_OPEN))
    if not listed and failed is not None:
        log("BRIDGE_SYMBOLS_FAILED", mt5_error=str(failed))
        raise BridgeExit
    return {
        "symbols": [
            {
                "symbol": info.name,
                "description": info.description or None,
                "tick_size": (
                    quantick_bridge.exact_price(info.trade_tick_size)
                    if info.trade_tick_size > 0
                    else None
                ),
            }
            for info in listed.values()
        ]
    }


def candles(args: argparse.Namespace) -> dict:
    require_package()
    failed = quantick_bridge_attach.attach(mt5, args.symbol)
    if failed is not None:
        refuse_attach(failed)
    select_symbol(args.symbol)
    quantick_bridge.set_clock_cache(args.clock_cache)
    offset_s = quantick_bridge.measure_utc_offset_s(args.symbol, None)
    # The asked interval, else the widest one that builds it, else M1.
    interval_ms, name = next(
        (frame for frame in reversed(TIMEFRAMES) if args.interval_ms % frame[0] == 0),
        TIMEFRAMES[0],
    )
    info = mt5.symbol_info(args.symbol)
    now_s = int(time.time() + offset_s)
    to_s = now_s if args.before_ms is None else args.before_ms // 1000 + offset_s
    from_s = max(0, to_s - max(interval_ms, args.span_ms) // 1000)
    rates, _, partial = Reader(args.symbol, args.limit).fetch_rates(
        from_s, to_s, timeframe=getattr(mt5, name), step_s=interval_ms // 1000
    )
    if not rates and mt5.last_error()[0] < 0:
        log("BRIDGE_RATES_FAILED", symbol=args.symbol, mt5_error=str(mt5.last_error()))
        raise BridgeExit
    if len(rates) > args.limit:
        rates, partial = rates[-args.limit :], True
    rows = []
    for rate in rates:
        open_ms = (int(rate["time"]) - offset_s) * 1000
        if args.before_ms is not None and open_ms >= args.before_ms:
            continue
        # A quote-only symbol prints no volume: its tick count, as the bridge's
        # own candle block has it.
        volume = int(rate["real_volume"]) or int(rate["tick_volume"])
        prices = [f"{rate[key]:.{info.digits}f}" for key in ("open", "high", "low", "close")]
        rows.append([open_ms, *prices, str(volume)])
    return {"interval_ms": interval_ms, "candles": rows, "partial": partial}


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("symbols").set_defaults(run=symbols)
    one = commands.add_parser("candles")
    one.add_argument("--symbol", required=True)
    one.add_argument("--interval-ms", type=int, required=True)
    one.add_argument("--span-ms", type=int, required=True)
    one.add_argument("--before-ms", type=int, default=None)
    one.add_argument("--limit", type=int, default=200_000)
    one.add_argument("--clock-cache", default=None)
    one.set_defaults(run=candles)
    args = parser.parse_args(argv)
    try:
        print(json.dumps(args.run(args), separators=(",", ":")))
    except BridgeExit:
        return 2
    finally:
        if mt5 is not None:
            mt5.shutdown()
    return 0
