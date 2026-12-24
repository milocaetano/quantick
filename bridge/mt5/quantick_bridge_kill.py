"""The execution bridge's kill switch: a latch that lives outside quantick.

The latch is a sentinel file (``--halt-file``), checked every pass, written on
``halt`` and removed only on ``resume``, so a halt survives a restart of either
side. It holds the accounts it stands for and sweeps no other. What it refuses
and sweeps is the "Kill switch" section of PROTOCOL.md.
"""
from __future__ import annotations

import json
import os
import time
from decimal import Decimal

from quantick_bridge_core import const, log

#: The defaults of `magic` and `deviation_points` in `[broker.metatrader]`.
DEFAULT_MAGIC = 7_710_001
DEFAULT_DEVIATION = 10

#: Seconds between two looks at the account while latched; seconds a sweep's
#: close may rest working before it is cancelled and its remainder sent again;
#: failed cancel passes on a symbol after which its positions close anyway.
HALT_RETRY_S = 1.0
CLOSE_RESTING_S = 3.0
CANCEL_TRIES = 3
#: The longest wait after unclear closes in a row, each twice the one before.
#: The slowest fill on record took 1.5 seconds.
UNCLEAR_REST_S = 12.0

#: The terminal's codes for a request it took, a part of it included, and
#: every refusal's code here.
TAKEN = (10008, 10009, 10010)
#: Its codes for a request whose fate is not known yet.
UNCLEAR = (10011, 10012, 10023, 10028, 10031)
#: What the sweep's own closes say, and with the magic nothing else does: a
#: request of quantick says its id, and an order placed by hand has no magic.
COMMENT = "quantick kill switch"
HALTED = "kill.halted"


class KillSwitch:
    """The latch, shared by every connection of one bridge process."""

    def __init__(self, path: str | None = None, magic: int = DEFAULT_MAGIC, deviation: int = DEFAULT_DEVIATION) -> None:
        self.path = path
        self.magic = magic
        self.deviation = deviation
        self.latched = False
        # The accounts halted. None while latched: not known, so nothing is swept.
        self.accounts: list[dict] = []
        # The quantick connected is older and names no account; `None` until it
        # says. If it halted since it connected, any account is swept, as it expects.
        self.older_app: bool | None = None
        self.older_halt = False
        # It halted while logged out: the next account to log in is meant.
        self.owed = False
        # The file is there and could not be read: read again, never replaced.
        # The file lacks something held here: written again until it does not.
        self.unread = self.unsaved = False
        self.next_sweep_at = 0.0
        # The sweep's own closes, by position ticket: (order, since when, not
        # seen listed yet); the order is 0 while neither answer nor list named one.
        self.closing: dict[int, tuple[int, float, bool]] = {}
        # Unclear closes in a row of a position as it still is, by its ticket:
        # (how many, its type, its volume).
        self.unclear: dict[int, tuple[int, int, float]] = {}
        self.cancel_fails: dict[str, int] = {}

    def refresh(self) -> None:
        if (self.latched and not self.unread) or not self.path or not (self.unread or os.path.exists(self.path)):
            return
        try:
            with open(self.path, encoding="utf-8-sig") as file:
                text = file.read()
            self.unread = False
            self.accounts += [a for a in accounts_in(json.loads(text.partition("\n")[2])) if a not in self.accounts]
        except FileNotFoundError:
            self.unread = False
            return
        except (OSError, ValueError) as error:
            self.unread = isinstance(error, OSError)
            if not self.latched:
                log("EXEC_KILL_SWITCH_ACCOUNT_UNKNOWN", halt_file=self.path, reason=str(error), action="sweep_nothing")
        if not self.latched:
            self.trip("halt_file")

    def trip(self, cause: str) -> None:
        self.latched = True
        self.next_sweep_at = 0.0
        log("EXEC_KILL_SWITCH_LATCHED", cause=cause, halt_file=self.path, magic=self.magic)

    def halt(self, terminal, named: object = None) -> bool:
        """Latch for the accounts `named` and sweep at once; whether the latch
        reached its file. An older quantick names none: the account logged in
        is meant. Its press and its repeat on a new link read the same."""
        self.refresh()
        self.older_app = named is None
        if named is None:
            self.older_halt = True
            named = [account_of(terminal)]
            self.owed = self.owed or named == [None]
        self.accounts += [a for a in accounts_in(named) if a not in self.accounts]
        durable = self.save()
        self.trip("halt_request")
        return durable

    def app_left(self) -> None:
        self.older_app, self.older_halt = None, False

    def covers(self, here: dict | None) -> bool:
        """Whether the account logged in is swept."""
        return here in self.accounts or (self.older_app is True and (self.older_halt or not self.accounts))

    def save(self) -> bool:
        """Write the latch and its accounts, whole or not at all."""
        durable = bool(self.path) and not self.unread
        if durable:
            try:
                os.makedirs(os.path.dirname(os.path.abspath(self.path)), exist_ok=True)
                with open(f"{self.path}.new", "w", encoding="ascii") as file:
                    file.write("halted\n" + json.dumps(self.accounts) + "\n")
                os.replace(f"{self.path}.new", self.path)
            except OSError as error:
                durable = False
                log("EXEC_KILL_SWITCH_FILE_UNWRITTEN", halt_file=self.path, reason=str(error))
        self.unsaved = not durable
        return durable

    def resume(self) -> str | None:
        """Clear the latch; why not, when its file cannot be removed."""
        if self.path and os.path.exists(self.path):
            try:
                os.remove(self.path)
            except OSError as error:
                log("EXEC_KILL_SWITCH_FILE_KEPT", halt_file=self.path, reason=str(error), action="stay_latched")
                return f"the halt file could not be removed ({error}): still halted"
        self.latched = self.older_halt = self.owed = self.unread = self.unsaved = False
        self.accounts = []
        self.closing.clear()
        self.unclear.clear()
        self.cancel_fails.clear()
        log("EXEC_KILL_SWITCH_RESUMED", halt_file=self.path)
        return None

    def refusal(self, terminal, kind: str, trade: dict | None = None, long: bool | None = None) -> str | None:
        """Why a request may not run while latched, or `None` when it may:
        no entry, no order price move, no held stop loosened, removed or
        moved on a side it cannot name."""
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
        if held > 0.0 and wanted != held and (
            wanted == 0.0 or long is None or (long and wanted < held) or (not long and wanted > held)
        ):
            return f"{HALTED}: the kill switch is latched; a stop may only move toward the price"
        return None

    def sweep(self, terminal) -> None:
        """While latched, once a second: cancel own working orders (a close
        resting too long among them), and on a symbol with none left, or
        whose cancels keep failing, close own positions not already closing.
        Only on an account the halt is for: looked at again before each send.
        What is left then waits for the next pass, which reads it afresh."""
        if not self.latched or time.monotonic() < self.next_sweep_at:
            return
        self.next_sweep_at = time.monotonic() + HALT_RETRY_S
        if self.unsaved:
            self.save()
        here = account_of(terminal)
        all_orders, all_positions = terminal.orders_get(), terminal.positions_get()
        if all_orders is None or all_positions is None:
            log("EXEC_KILL_SWITCH_READ_FAILED", mt5_error=str(terminal.last_error()), action="retry")
            return
        if here is None or account_of(terminal) != here:
            return  # logged out, or the lists may be another account's
        if self.owed:
            self.owed = False
            self.accounts += [here] if here not in self.accounts else []
            self.save()
        if not self.covers(here):
            return
        self.follow_closes(all_orders, all_positions)
        mine = {t for t, *_ in self.closing.values()}
        orders = [o for o in all_orders if int(o.magic) == self.magic and int(o.ticket) not in mine]
        own = [p for p in all_positions if int(p.magic) == self.magic and int(p.ticket) not in self.closing]
        failed = set()
        for at, order in enumerate(orders):
            if not self.still(terminal, here, orders[at:], own):
                return
            retcode, _ = self.send(terminal, {"action": const(terminal, "TRADE_ACTION_REMOVE", 8), "order": int(order.ticket)}, "cancel")
            if retcode not in TAKEN:
                failed.add(order.symbol)
        self.cancel_fails = {s: self.cancel_fails.get(s, 0) + 1 for s in failed}
        waiting = {o.symbol for o in orders if self.cancel_fails.get(o.symbol, 0) < CANCEL_TRIES}
        for at, position in enumerate(own):
            ticket = int(position.ticket)
            if position.symbol in waiting:
                continue
            # The sends before this one took their time: a stop may have filled.
            now = terminal.positions_get(ticket=ticket)
            if not now or int(now[0].type) != int(position.type):
                log("EXEC_KILL_SWITCH_POSITION_CHANGED", position=ticket, read=now is not None, action="retry")
                continue
            tick = terminal.symbol_info_tick(position.symbol)
            if tick is None:
                log("EXEC_KILL_SWITCH_NO_PRICE", symbol=str(position.symbol), position=ticket, action="retry")
                continue
            closing_buy = int(position.type) != const(terminal, "POSITION_TYPE_BUY", 0)
            trade = {
                "action": const(terminal, "TRADE_ACTION_DEAL", 1),
                "symbol": position.symbol,
                "volume": min(float(position.volume), float(now[0].volume)),
                "type": const(terminal, "ORDER_TYPE_BUY", 0) if closing_buy else const(terminal, "ORDER_TYPE_SELL", 1),
                "position": ticket,
                "price": float(tick.ask if closing_buy else tick.bid),
                "deviation": self.deviation,
                "magic": self.magic,
                "comment": COMMENT,
                "type_filling": filling(terminal, terminal.symbol_info(position.symbol)),
            }
            if not self.still(terminal, here, [], own[at:]):
                return
            retcode, order = self.send(terminal, trade, "close")
            if order or retcode is None or retcode in TAKEN + UNCLEAR:
                self.closing[ticket] = (order, time.monotonic(), True)
            if retcode is None or retcode in UNCLEAR or (retcode in TAKEN and not order):
                again = self.unclear.get(ticket, (0,))[0] + 1
                self.unclear[ticket] = (again, int(now[0].type), float(now[0].volume))
            else:
                self.unclear.pop(ticket, None)

    def follow_closes(self, orders, positions) -> None:
        """Find the sweep's closes among the listed `orders`, by the position
        they name too, and let go of those that are over: listed before and
        gone, or older than their wait."""
        now, listed = time.monotonic(), {int(o.ticket) for o in orders}
        for position in positions:
            ticket = int(position.ticket)
            if self.unclear.get(ticket, ())[1:] != (int(position.type), float(position.volume)):
                self.unclear.pop(ticket, None)
            if ticket not in self.closing or self.closing[ticket][0] in listed:
                continue
            for order in orders:
                if self.closes(order, position):
                    self.closing[ticket] = (int(order.ticket), now, True)
                    break
        for ticket, (order, since, _) in self.closing.items():
            if order in listed:
                # Known now: from here on it rests like any other.
                since = now if self.unclear.pop(ticket, None) else since
                self.closing[ticket] = (order, since, False)
        self.closing = {
            p: c for p, c in self.closing.items()
            if c[1] > now - self.rest_of(p) and (c[2] or c[0] in listed)
        }

    def rest_of(self, ticket: int) -> float:
        doublings = min(self.unclear.get(ticket, (1,))[0] - 1, 9)
        return min(CLOSE_RESTING_S * 2**doublings, UNCLEAR_REST_S)

    def closes(self, order, position) -> bool:
        """Whether `order` is the sweep's close of `position`. A terminal may
        name the position only once the order fills: then its words count."""
        market = int(order.type) == 1 - int(position.type)  # the other side's
        if not market or int(order.magic) != self.magic or order.symbol != position.symbol:
            return False
        named = int(getattr(order, "position_id", 0) or 0)
        ours = getattr(order, "comment", "") == COMMENT
        return named in (int(position.ticket), int(getattr(position, "identifier", 0))) if named else ours

    @staticmethod
    def still(terminal, here: dict, orders: list, positions: list) -> bool:
        """Whether the account swept is still the one logged in. One that
        cannot be read is not: nothing is sent on a guess."""
        now = account_of(terminal)
        if now != here:
            left = {"orders": [int(o.ticket) for o in orders], "positions": [int(p.ticket) for p in positions]}
            log("EXEC_KILL_SWITCH_PAUSED", reason="account_unread" if now is None else "account_changed", left=left, action="retry")
        return now == here

    @staticmethod
    def send(terminal, trade: dict, what: str) -> tuple[int | None, int]:
        result = terminal.order_send(trade)
        retcode = None if result is None else int(result.retcode)
        comment = str(terminal.last_error()) if result is None else str(result.comment)
        ticket = trade.get("order", trade.get("position"))
        log("EXEC_KILL_SWITCH_SENT", what=what, ticket=ticket, retcode=retcode, comment=comment)
        return retcode, 0 if result is None else int(result.order)

    def own_elsewhere(self, terminal, watched: str) -> list[dict] | None:
        """Own exposure per symbol but the watched one; `None` unknown."""
        positions, orders = terminal.positions_get(), terminal.orders_get()
        if positions is None or orders is None:
            return None
        by_symbol: dict[str, list] = {}
        for p in positions:
            if int(p.magic) == self.magic and p.symbol != watched:
                line = by_symbol.setdefault(str(p.symbol), [Decimal(0), 0, 0])
                buy = int(p.type) == const(terminal, "POSITION_TYPE_BUY", 0)
                volume = Decimal(repr(float(p.volume)))  # exact, never rounded
                line[0] += volume if buy else -volume
                line[1] += 1
        for o in orders:
            if int(o.magic) == self.magic and o.symbol != watched:
                by_symbol.setdefault(str(o.symbol), [Decimal(0), 0, 0])[2] += 1
        return [
            {"symbol": symbol, "net_volume": format(net.normalize(), "f"), "positions": count, "orders": pending}
            for symbol, (net, count, pending) in sorted(by_symbol.items())
        ]


def account_of(terminal) -> dict | None:
    """The account logged in, as a halt names it."""
    info = terminal.account_info()
    return None if info is None or not int(info.login) else {"login": int(info.login), "server": str(info.server)}


def accounts_in(value: object) -> list[dict]:
    """The accounts a request or the file names; anything else names none."""
    lines = value if isinstance(value, list) else []
    return [
        {"login": line["login"], "server": line["server"]}
        for line in lines
        if isinstance(line, dict) and type(line.get("login")) is int and 0 < line["login"] < 2**64
        and isinstance(line.get("server"), str)
    ]


def filling(terminal, info) -> int:
    """The filling a close may use: return on an exchange-executed symbol,
    else immediate-or-cancel (a part fill is taken), else fill-or-kill."""
    modes = int(getattr(info, "filling_mode", 0) or 0)
    if info is None or not modes or int(getattr(info, "trade_exemode", 3)) == 3:
        return const(terminal, "ORDER_FILLING_RETURN", 2)
    if modes & 2:
        return const(terminal, "ORDER_FILLING_IOC", 1)
    return const(terminal, "ORDER_FILLING_FOK", 0)
