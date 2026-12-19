"""The execution bridge's kill switch: a latch that lives outside quantick.

The latch is a sentinel file (``--halt-file``). The bridge checks it every
pass and writes it itself on a ``halt`` request, so a halt survives a restart
of quantick or of this bridge; only a ``resume`` request removes it. While it
is latched the bridge refuses every entry and every stop moved away from the
price, cancels every working order with its own magic, on every symbol, then
closes every position with its own magic at market, again on every symbol,
and retries what is still open until nothing of its own is left. Orders and
positions with another magic are never touched.
"""
from __future__ import annotations

import os
import time

from quantick_bridge_core import _volume_text, const, log

#: Stamped on the bridge's own orders when quantick names no other. Mirrors
#: the default `magic` of `[broker.metatrader]`.
DEFAULT_MAGIC = 7_710_001

#: Slippage a kill-switch close accepts, in points, when quantick names none.
#: Mirrors the default `deviation_points` of `[broker.metatrader]`.
DEFAULT_DEVIATION = 10

#: Seconds between two sweeps while something of its own is still open: a
#: close the terminal refused (a closed market, a requote) is tried again
#: without flooding it.
HALT_RETRY_S = 1.0

#: The refusal every blocked request names.
HALTED = "kill.halted"


class KillSwitch:
    """The latch, shared by every connection of one bridge process."""

    def __init__(self, path: str | None = None, magic: int = DEFAULT_MAGIC, deviation: int = DEFAULT_DEVIATION) -> None:
        self.path = path
        self.magic = magic
        self.deviation = deviation
        self.latched = False
        # While latched: something of its own may still be open.
        self.sweeping = False
        self.next_sweep_at = 0.0

    def refresh(self) -> None:
        """Latch when the file is there; a file nobody removed stays a halt."""
        if not self.latched and self.path and os.path.exists(self.path):
            self.trip("halt_file")

    def trip(self, cause: str) -> None:
        self.latched = True
        self.sweeping = True
        self.next_sweep_at = 0.0
        log("EXEC_KILL_SWITCH_LATCHED", cause=cause, halt_file=self.path, magic=self.magic)

    def halt(self) -> None:
        if self.path:
            try:
                os.makedirs(os.path.dirname(os.path.abspath(self.path)), exist_ok=True)
                with open(self.path, "w", encoding="ascii") as file:
                    file.write("halted\n")
            except OSError as error:
                # Latched in memory all the same; only a restart would lose it.
                log("EXEC_KILL_SWITCH_FILE_UNWRITTEN", halt_file=self.path, reason=str(error))
        if not self.latched:
            self.trip("halt_request")

    def resume(self) -> None:
        if self.path and os.path.exists(self.path):
            # Left in place when it cannot go, it latches again next pass.
            try:
                os.remove(self.path)
            except OSError as error:
                log("EXEC_KILL_SWITCH_FILE_KEPT", halt_file=self.path, reason=str(error))
        self.latched = self.sweeping = False
        log("EXEC_KILL_SWITCH_RESUMED", halt_file=self.path)

    def refusal(self, terminal, kind: str, trade: dict | None = None, long: bool | None = None) -> str | None:
        """Why a request may not run while latched, or `None` when it may.

        Cancels and closes always run. A stop change runs unless it moves a
        stop away from the price or removes it; a modify that moves an
        order's own price is no protection and is refused."""
        if not self.latched or kind not in ("submit", "modify", "sltp"):
            return None
        if kind == "submit":
            return f"{HALTED}: the kill switch is latched; no new entries until it is resumed"
        if kind == "modify":
            found = terminal.orders_get(ticket=trade["order"])
            current = found[0] if found else None
            if current is not None and float(trade["price"]) != float(current.price_open):
                return f"{HALTED}: the kill switch is latched; an order's price may not move"
        else:
            found = terminal.positions_get(ticket=trade["position"])
            current = found[0] if found else None
        held = float(current.sl) if current is not None else 0.0
        wanted = float(trade.get("sl") or 0.0)
        loosens = held > 0.0 and (wanted == 0.0 or (long is True and wanted < held) or (long is False and wanted > held))
        if loosens:
            return f"{HALTED}: the kill switch is latched; a stop may only move toward the price"
        return None

    def sweep(self, terminal) -> None:
        """Cancel own working orders, then close own positions, on every
        symbol; again a moment later while any is still there."""
        if not self.latched or not self.sweeping or time.monotonic() < self.next_sweep_at:
            return
        orders = [o for o in terminal.orders_get() or () if int(o.magic) == self.magic]
        positions = [p for p in terminal.positions_get() or () if int(p.magic) == self.magic]
        if not orders and not positions:
            self.sweeping = False
            log("EXEC_KILL_SWITCH_FLAT", magic=self.magic)
            return
        self.next_sweep_at = time.monotonic() + HALT_RETRY_S
        for order in orders:
            self.send(terminal, {"action": const(terminal, "TRADE_ACTION_REMOVE", 8), "order": int(order.ticket)}, "cancel")
        for position in positions:
            closing_buy = int(position.type) != const(terminal, "POSITION_TYPE_BUY", 0)
            tick = terminal.symbol_info_tick(position.symbol)
            if tick is None:
                log("EXEC_KILL_SWITCH_NO_PRICE", symbol=str(position.symbol), position=int(position.ticket), action="retry")
                continue
            trade = {
                "action": const(terminal, "TRADE_ACTION_DEAL", 1),
                "symbol": position.symbol,
                "volume": float(position.volume),
                "type": const(terminal, "ORDER_TYPE_BUY", 0) if closing_buy else const(terminal, "ORDER_TYPE_SELL", 1),
                "position": int(position.ticket),
                "price": float(tick.ask if closing_buy else tick.bid),
                "deviation": self.deviation,
                "magic": self.magic,
                "comment": "quantick kill switch",
                "type_filling": const(terminal, "ORDER_FILLING_RETURN", 2),
            }
            self.send(terminal, trade, "close")

    @staticmethod
    def send(terminal, trade: dict, what: str) -> None:
        result = terminal.order_send(trade)
        retcode = None if result is None else int(result.retcode)
        comment = str(terminal.last_error()) if result is None else str(result.comment)
        ticket = trade.get("order", trade.get("position"))
        log("EXEC_KILL_SWITCH_SENT", what=what, ticket=ticket, retcode=retcode, comment=comment)

    def own_elsewhere(self, terminal, watched: str) -> list[dict]:
        """Own exposure on every symbol but the watched one: net volume
        (bought positive), positions and working orders, per symbol."""
        by_symbol: dict[str, list] = {}
        for p in terminal.positions_get() or ():
            if int(p.magic) == self.magic and p.symbol != watched:
                line = by_symbol.setdefault(str(p.symbol), [0.0, 0, 0])
                buy = int(p.type) == const(terminal, "POSITION_TYPE_BUY", 0)
                line[0] += float(p.volume) if buy else -float(p.volume)
                line[1] += 1
        for o in terminal.orders_get() or ():
            if int(o.magic) == self.magic and o.symbol != watched:
                by_symbol.setdefault(str(o.symbol), [0.0, 0, 0])[2] += 1
        return [
            {"symbol": symbol, "net_volume": _volume_text(net), "positions": positions, "orders": orders}
            for symbol, (net, positions, orders) in sorted(by_symbol.items())
        ]
