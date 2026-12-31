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
from dataclasses import dataclass
from decimal import Decimal

from quantick_bridge_core import Output, const, log

#: The defaults of `magic` and `deviation_points` in `[broker.metatrader]`.
DEFAULT_MAGIC = 7_710_001
DEFAULT_DEVIATION = 10

#: Seconds between two looks at the account while latched; seconds the first
#: close of a position may rest listed before it is cancelled and its remainder
#: sent again, and the longest for any, each twice the one before; failed cancel
#: passes on a symbol after which its positions close anyway.
HALT_RETRY_S = 1.0
CLOSE_RESTING_S = 3.0
RESTING_LAST_S = 48.0
CANCEL_TRIES = 3
#: The first wait for a close of the sweep's that the terminal does not list,
#: and the longest for any, each twice the one before. A second close beside one
#: that still fills turns the position; the slowest fill on record took 1.5 s.
UNSEEN_FIRST_S = 6.0
UNSEEN_REST_S = 12.0

#: The terminal's codes for a request it took, a part of it included, and
#: every refusal's code here.
TAKEN = (10008, 10009, 10010)
#: Its codes for a request whose fate is not known yet.
UNCLEAR = (10011, 10012, 10023, 10028, 10031)
#: What the sweep's own closes say, and with the magic nothing else does: a
#: request of quantick says its id, and an order placed by hand has no magic.
COMMENT = "quantick kill switch"
HALTED = "kill.halted"
#: The terminal's `trade_mode` numbers, by documented value.
TRADE_MODES = {0: "demo", 1: "contest", 2: "real"}


@dataclass
class Close:
    """A close this bridge sent, and what the lists showed of it since."""

    #: Its ticket, 0 while neither the answer nor a list named one.
    order: int
    #: The type and volume of the position when it was last seen to change.
    shape: tuple[int, float]
    #: From when its wait is counted.
    since: float
    #: How many were sent in a row for the same position without a trace.
    tries: int = 1
    #: It was listed; and, gone from the list, when the pass after is due.
    seen: bool = False
    gone: float = 0.0
    #: How long it may rest listed.
    rest: float = CLOSE_RESTING_S
    #: The sweep sends no other beside it.
    held: bool = True
    #: Quantick asked for it; else it is the sweep's.
    asked: bool = False
    #: The ticket of the position, and whether a resume came since.
    position: int = 0
    resumed: bool = False
    #: It, one before it or a part was seen to fill, or its wait began short.
    filled: bool = False

    def of_another(self, ticket: int) -> bool:
        """Whether it was for a position closed since: the one open now came
        after a resume. Before one, another ticket is a position it turned."""
        return self.resumed and self.position != ticket

    def wait(self) -> float:
        """How long it may still fill without being listed."""
        first = CLOSE_RESTING_S if self.asked or self.filled else UNSEEN_FIRST_S
        return min(first * 2 ** min(self.tries - 1, 9), UNSEEN_REST_S)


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
        # The closes sent, the sweep's and quantick's, by `close_key`: a halt
        # must know what was on its way before it.
        self.closing: dict[tuple, Close] = {}
        # How long the next close may rest listed, where one rested too long.
        self.rests: dict[tuple, float] = {}
        self.cancel_fails: dict[str, int] = {}
        # By ticket, since when an order is listed though its cancel was taken.
        self.cancelled: dict[int, float] = {}
        # By account, the first and the last look while latched that found
        # nothing of its own there, with none between that did.
        self.flat: dict[tuple, list[float]] = {}
        # The account the last pass looked at; None: it could not.
        self.looked = None
        # What the next bridge of the account is told; None: nothing.
        self.place = None
        self.left_behind = False

    def meet(self, here: dict) -> bool:
        """Learn, once, of the last close sent on this account before this
        bridge started, and end one left behind. Whether this one may sweep."""
        if self.place is not None:
            self.place.take((here["login"], here["server"], self.magic))
        return True

    def handover(self) -> bool:
        """Whether a close by the bridge before this one may still fill."""
        return self.place is not None and time.monotonic() < self.place.until

    def inherit(self, book: tuple, positions) -> None:
        """Hold what it may be closing as if this bridge had sent that close."""
        if not self.handover():
            return
        since = self.place.until - UNSEEN_REST_S
        for position in positions:
            known = self.closing.get(close_key(book, position))
            if int(position.magic) == self.magic and (known is None or known.since < since):
                # Three in a row: that is its longest wait.
                left = Close(0, shape_of(position), since, tries=3, position=int(position.ticket))
                self.closing[close_key(book, position)] = left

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
        swept = here is not None and any(same_account(here, one) for one in self.accounts)
        return swept or (self.older_app is True and (self.older_halt or not self.accounts))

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

    def look(self, who: tuple, orders, positions, last: tuple | None) -> None:
        """Note whether anything of its own is open on the account `who`. The
        count starts again after a pass that did not look at that account, or
        after a long time without any, and something open ends every count it
        may belong to."""
        now, self.looked = time.monotonic(), who
        if any(int(one.magic) == self.magic for one in (*orders, *positions)):
            for key in [k for k in self.flat if k[:2] == who[:2] and (k[2] == who[2] or None in (k[2], who[2]))]:
                del self.flat[key]
        elif who in self.flat and last == who and now - self.flat[who][1] < UNSEEN_REST_S:
            self.flat[who][1] = now
        else:
            self.flat[who] = [now, now]

    def is_flat(self, account: dict) -> bool:
        """Whether nothing of its own was seen there for as long as anything
        sent before may take to show. A look without the mode `account` names
        may have been at its namesake, so it does not count."""
        named = account.get("trade_mode")
        return any(
            (login, server) == (account["login"], account["server"]) and named in (None, mode) and last - first >= UNSEEN_REST_S
            for (login, server, mode), (first, last) in self.flat.items()
        )

    def unfinished(self, terminal) -> str | None:
        """Why the latch may not go yet: something of its own is open on the
        account logged in, may still open there, or that is not known of it or
        of another account halted, also by another bridge on the same file."""
        if self.path and os.path.exists(self.path):
            self.unread = True
            self.refresh()
        here, orders, positions = account_of(terminal), terminal.orders_get(), terminal.positions_get()
        if self.unread:
            return "the halt file cannot be read, so the accounts it is for are not known"
        if here is None or orders is None or positions is None or account_of(terminal) != here:
            return "what is open at the broker cannot be read"
        own = [[one for one in lines if int(one.magic) == self.magic] for lines in (positions, orders)]
        if any(own):
            where = ", ".join(sorted({one.symbol for lines in own for one in lines}))
            left = "" if self.covers(here) else "; the kill switch is not for this account, close them yourself"
            return f"still open at the broker: {len(own[0])} position(s), {len(own[1])} order(s) on {where}{left}"
        if not self.is_flat(here):
            return f"nothing is open, but not for {UNSEEN_REST_S:g} seconds yet: a close or an order sent before may still fill"
        unseen = next((a for a in self.accounts if not self.is_flat(a)), None)
        if unseen is None:
            return None
        namesake = (unseen["login"], unseen["server"]) == (here["login"], here["server"])
        mode = f" ({unseen.get('trade_mode')})" if namesake else ""
        todo = "the terminal does not say demo or real" if namesake and "trade_mode" not in here else "log in to it"
        return f"account {unseen['login']} at {unseen['server']}{mode} was not seen flat for {UNSEEN_REST_S:g} seconds: {todo}"

    def resume(self, terminal) -> str | None:
        """Clear the latch; why not, while its work is unfinished or its file
        cannot be removed."""
        if self.latched and (why := self.unfinished(terminal)) is not None:
            log("EXEC_KILL_SWITCH_RESUME_REFUSED", reason=why, action="stay_latched")
            return why
        if self.path and os.path.exists(self.path):
            try:
                os.remove(self.path)
            except OSError as error:
                log("EXEC_KILL_SWITCH_FILE_KEPT", halt_file=self.path, reason=str(error), action="stay_latched")
                return f"the halt file could not be removed ({error}): still halted"
        self.latched = self.older_halt = self.owed = self.unread = self.unsaved = False
        self.accounts = []
        self.flat.clear()
        # A resume does not call back the closes on their way.
        for close in self.closing.values():
            close.resumed = True
        self.rests.clear()
        self.cancel_fails.clear()
        self.cancelled.clear()
        log("EXEC_KILL_SWITCH_RESUMED", halt_file=self.path)
        return None

    def refusal(
        self, terminal, kind: str, trade: dict | None = None, long: bool | None = None, closes: tuple | None = None
    ) -> str | None:
        """Why a request may not run while latched, or `None` when it may:
        no entry, no order price move, no held stop loosened, removed or
        moved on a side it cannot name, no close beside the sweep's own."""
        if (self.latched or self.handover()) and self.sweep_closes(closes):
            return f"{HALTED}: the kill switch is already closing this position, wait for it - not executed"
        if not self.latched or kind not in ("submit", "modify", "sltp"):
            return None
        if kind == "submit":
            return f"{HALTED}: the kill switch is latched; no new entries until it is resumed - not executed"
        if kind == "modify":
            found = terminal.orders_get(ticket=trade["order"])
            current = found[0] if found else None
            if current is not None and float(trade["price"]) != float(current.price_open):
                return f"{HALTED}: the kill switch is latched; an order's price may not move - not executed"
        else:
            found = terminal.positions_get(ticket=trade["position"])
            current = found[0] if found else None
        held = float(current.sl) if current is not None else 0.0
        wanted = float(trade.get("sl") or 0.0)
        if held > 0.0 and wanted != held and (
            wanted == 0.0 or long is None or (long and wanted < held) or (not long and wanted > held)
        ):
            return f"{HALTED}: the kill switch is latched; a stop may only move toward the price - not executed"
        return None

    def names(self, terminal, request: dict) -> tuple | None:
        """The `close_key`, shape and ticket of the position a `close` is for."""
        ticket = request.get("position")
        book, found = book_of(terminal), terminal.positions_get(ticket=ticket) if type(ticket) is int else None
        if book and found:
            self.meet({"login": book[0], "server": book[1]})
            self.inherit(book, found)
        return (close_key(book, found[0]), shape_of(found[0]), ticket) if book and found else None

    def sweep_closes(self, named: tuple | None) -> bool:
        """Whether a close of the sweep's own may still fill, one being cancelled
        included. Never longer than its longest wait: the passes that end it may
        have stopped."""
        close = self.closing.get(named[0]) if named else None
        if close is None or close.of_another(named[2]):
            return False
        longest = close.wait() if close.resumed else UNSEEN_REST_S + close.rest - CLOSE_RESTING_S
        return (close.held or close.seen and not close.gone) and not close.asked and time.monotonic() - close.since < longest

    def asked(self, named: tuple | None, retcode: int | None, order: int) -> None:
        """Remember a close quantick asked for: the sweep waits for it as for
        its own."""
        if named and (order or retcode is None or retcode in TAKEN + UNCLEAR):
            key, shape, ticket = named
            before = self.closing.get(key)
            tries = 1 if before is None or before.of_another(ticket) else before.tries
            self.closing[key] = Close(order, shape, time.monotonic(), tries, asked=True, position=ticket)

    def sweep(self, terminal) -> None:
        """While latched, once a second: cancel own working orders (a close
        resting too long among them), and on a symbol with none left, or
        whose cancels keep failing or change nothing, close own positions not
        already closing. Only on an account the halt is for: looked at again
        before each send. What is left then waits for the next pass, which
        reads it afresh."""
        if not self.latched:
            # Old enough to be over: no halt from here on waits for it. One that
            # was listed may be leaving the list just then.
            now = time.monotonic()
            self.closing = {
                key: close for key, close in self.closing.items()
                if now - close.since < (UNSEEN_REST_S if close.seen and close.resumed else close.wait())
            }
            return
        if time.monotonic() < self.next_sweep_at:
            return
        self.next_sweep_at = time.monotonic() + HALT_RETRY_S
        if self.unsaved:
            self.save()
        here = account_of(terminal)
        if here is not None and not self.meet(here):
            return
        read_at, last, self.looked = time.monotonic(), self.looked, None
        all_orders, all_positions = terminal.orders_get(), terminal.positions_get()
        if all_orders is None or all_positions is None:
            log("EXEC_KILL_SWITCH_READ_FAILED", mt5_error=str(terminal.last_error()), action="retry")
            return
        if here is None or account_of(terminal) != here:
            return  # logged out, or the lists may be another account's
        self.look((here["login"], here["server"], here.get("trade_mode")), all_orders, all_positions, last)
        if self.owed:
            self.owed = False
            self.accounts += [here] if here not in self.accounts else []
            self.save()
        if not self.covers(here):
            return
        book = book_of(terminal)
        if book is None or book[:2] != (here["login"], here["server"]):
            return
        self.inherit(book, all_positions)
        self.follow_closes(all_orders, all_positions, book)
        if self.place is not None and any(c.seen and not c.gone for key, c in self.closing.items() if key[:3] == book):
            self.tell_next()
        own = [p for p in all_positions if int(p.magic) == self.magic]
        open_now = {close_key(book, p) for p in own}
        # With nothing left to close, a close still listed would open.
        mine = {c.order for key, c in self.closing.items() if c.held and key in open_now}
        orders = [o for o in all_orders if int(o.magic) == self.magic and int(o.ticket) not in mine]
        own = [p for p in own if not self.is_closing(book, p, orders)]
        failed, cancelled = set(), {}
        for at, order in enumerate(orders):
            if not self.still(terminal, here, orders[at:], own):
                return
            retcode, _ = self.send(terminal, {"action": const(terminal, "TRADE_ACTION_REMOVE", 8), "order": int(order.ticket)}, "cancel")
            if retcode not in TAKEN:
                failed.add(order.symbol)
            if retcode in TAKEN or order.ticket in self.cancelled:
                cancelled[order.ticket] = self.cancelled.get(order.ticket, time.monotonic())
        self.cancel_fails = {s: self.cancel_fails.get(s, 0) + 1 for s in failed}
        self.cancelled = cancelled
        # A market order still listed may be a close nobody knows any more.
        stuck = {t for t, since in cancelled.items() if read_at - since >= CLOSE_RESTING_S}
        waiting = {
            o.symbol for o in orders
            if self.cancel_fails.get(o.symbol, 0) < CANCEL_TRIES and (o.ticket not in stuck or int(o.type) < 2)
        }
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
            key, shape = close_key(book, position), shape_of(now[0])
            before = self.closing.pop(key, None)
            if order or retcode is None or retcode in TAKEN + UNCLEAR:
                again = before is not None and not before.seen and before.shape == shape
                self.closing[key] = Close(order, shape, time.monotonic(), before.tries + 1 if again else 1, position=ticket, filled=again and (before.filled or before.asked))

    def is_closing(self, book: tuple, position, orders: list) -> bool:
        """Whether a close of `position` may still fill: one held, or one listed
        that could not be cancelled."""
        close = self.closing.get(close_key(book, position))
        if close is not None and close.held:
            return True
        known = close.order if close is not None else 0
        return any(int(o.ticket) == known or self.closes(o, position) for o in orders)

    def follow_closes(self, orders, positions, book: tuple) -> None:
        """What the lists say of each close sent. It holds the next one until it
        is known to be over or its wait ran out."""
        now, listed = time.monotonic(), {int(o.ticket) for o in orders}
        found = {close_key(book, p): p for p in positions if int(p.magic) == self.magic}
        self.rests = {key: rest for key, rest in self.rests.items() if key[:3] != book or key in found}
        for key, close in list(self.closing.items()):
            if key[:3] != book:
                continue  # the lists are another account's
            position = found.get(key)
            if position is not None and close.of_another(int(position.ticket)):
                del self.closing[key]
                continue
            if position is not None:
                close.resumed = False  # from here on another ticket is a turn again
            if close.tries == 1 and (position is None or close.shape != shape_of(position)):
                close.filled = True  # what is open from here on is not what it was for
            if position is not None and close.shape != shape_of(position):
                # A fill of this one or of an earlier one: another may follow.
                if close.shape[0] != int(position.type):
                    # It turned: fills are slow here, so the wait stays as long
                    # as it was, and what is listed would now add to it.
                    close.order, close.seen = 0, False
                else:
                    close.tries, close.filled = 1, True
                close.shape, close.since = shape_of(position), now
            if position is not None and close.order not in listed:
                others = {c.order for c in self.closing.values() if c is not close}
                close.order = next((int(o.ticket) for o in orders if int(o.ticket) not in others and self.closes(o, position)), close.order)
            if close.order in listed:
                if not close.seen:
                    # Known now: from here on it rests like any other.
                    close.seen, close.tries, close.since = True, 1, now
                    close.rest = self.rests.get(key, CLOSE_RESTING_S)
                close.gone = 0.0
                close.held = now - close.since < close.rest and not self.too_much(orders, position, close, book)
                if now - close.since >= close.rest:
                    # It may only be slow: the next one gets longer.
                    self.rests[key] = min(close.rest * 2, RESTING_LAST_S)
            elif close.seen:
                # Gone from the list: the position may still read as before it.
                # Not over with a pass that a second halt brings right after.
                close.held = not close.gone or now < close.gone
                close.gone = close.gone or self.next_sweep_at
            else:
                close.held = now - close.since < close.wait()
            if position is None and not close.held:
                del self.closing[key]

    def too_much(self, orders, position, close: Close, book: tuple) -> bool:
        """Whether what is listed would turn the position, which something else
        made smaller. On a hedging account a close turns none."""
        if position is None or book[2]:
            return False
        listed = (o for o in orders if int(o.ticket) == close.order or self.closes(o, position))
        return sum(float(o.volume_current) for o in listed) > float(position.volume) + 1e-9

    def closes(self, order, position) -> bool:
        """Whether `order` is a close of `position` that names it. A terminal may
        name the position only once the order fills: then its words count."""
        market = int(order.type) == 1 - int(position.type)  # the other side's
        if not market or int(order.magic) != self.magic or order.symbol != position.symbol:
            return False
        named = int(getattr(order, "position_id", 0) or 0)
        ours = getattr(order, "comment", "") == COMMENT
        return named in (int(position.ticket), int(getattr(position, "identifier", 0))) if named else ours

    def still(self, terminal, here: dict, orders: list, positions: list) -> bool:
        """Whether the account swept is still the one logged in. One that
        cannot be read is not: nothing is sent on a guess. With quantick gone
        since the last send, the bridge left behind goes on, not this pass."""
        if Output.lost and not self.left_behind:
            return False
        now = account_of(terminal)
        if now != here:
            left = {"orders": [int(o.ticket) for o in orders], "positions": [int(p.ticket) for p in positions]}
            log("EXEC_KILL_SWITCH_PAUSED", reason="account_unread" if now is None else "account_changed", left=left, action="retry")
        return now == here

    def tell_next(self) -> None:
        """A close still listed may fill any moment: the next bridge waits for
        it as for one sent just now."""
        with self.place.closing():
            pass

    def noted(self, terminal, trade: dict):
        """Send, but tell the next bridge first when a halted one closes: it
        waits as long as this may fill, however this process ends."""
        if self.place is None or not self.latched or trade["action"] != const(terminal, "TRADE_ACTION_DEAL", 1):
            return terminal.order_send(trade)
        with self.place.closing() as refused:
            result = terminal.order_send(trade)
            if result is not None and not int(result.order) and int(result.retcode) not in TAKEN + UNCLEAR:
                refused.append(result)
        return result

    def send(self, terminal, trade: dict, what: str) -> tuple[int | None, int]:
        result = self.noted(terminal, trade)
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


def book_of(terminal) -> tuple | None:
    """The account logged in, and whether it hedges."""
    info = terminal.account_info()
    if info is None or not int(info.login):
        return None
    hedging = int(getattr(info, "margin_mode", 0)) == const(terminal, "ACCOUNT_MARGIN_MODE_RETAIL_HEDGING", 2)
    return int(info.login), str(info.server), hedging


def close_key(book: tuple, position) -> tuple:
    """What a close is for, on the account and its kind in `book`. On a netting
    account that is the symbol: a late fill can turn its position, which then
    has another ticket."""
    return (*book, position.symbol, int(position.ticket) if book[2] else 0)


def shape_of(position) -> tuple[int, float]:
    return int(position.type), float(position.volume)


def account_of(terminal) -> dict | None:
    """The account logged in, as a halt names it; without `trade_mode` while
    that is not read."""
    info = terminal.account_info()
    if info is None or not int(info.login):
        return None
    name = {"login": int(info.login), "server": str(info.server)}
    mode = TRADE_MODES.get(getattr(info, "trade_mode", None))
    return {**name, "trade_mode": mode} if mode else name


def accounts_in(value: object) -> list[dict]:
    """The accounts a request or the file names; anything else names none."""
    lines = value if isinstance(value, list) else []
    return [
        {
            "login": line["login"],
            "server": line["server"],
            **({"trade_mode": line["trade_mode"]} if line.get("trade_mode") in TRADE_MODES.values() else {}),
        }
        for line in lines
        if isinstance(line, dict) and type(line.get("login")) is int and 0 < line["login"] < 2**64
        and isinstance(line.get("server"), str)
    ]


def same_account(one: dict, other: dict | None) -> bool:
    """Whether both may be one account: a demo and a real account may share
    login and server, and a mode either side lacks parts none."""
    if other is None or (one["login"], one["server"]) != (other["login"], other["server"]):
        return False
    modes = one.get("trade_mode"), other.get("trade_mode")
    return None in modes or modes[0] == modes[1]


def filling(terminal, info) -> int:
    """The filling a close may use: return on an exchange-executed symbol,
    else immediate-or-cancel (a part fill is taken), else fill-or-kill."""
    modes = int(getattr(info, "filling_mode", 0) or 0)
    if info is None or not modes or int(getattr(info, "trade_exemode", 3)) == 3:
        return const(terminal, "ORDER_FILLING_RETURN", 2)
    if modes & 2:
        return const(terminal, "ORDER_FILLING_IOC", 1)
    return const(terminal, "ORDER_FILLING_FOK", 0)
