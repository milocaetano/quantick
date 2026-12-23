"""Closes this bridge sent that the terminal does not show yet.

Between a close's answer and the position it takes down there is a moment in
which the terminal lists neither the order nor a smaller position. A second
close sized then would open the other side. So each sent close is remembered,
and what of it is neither dealt nor ended is taken off the next. Only its own
deals and order record settle it: a smaller position can be another order's.
"""

from __future__ import annotations

import time
from collections import deque
from dataclasses import dataclass

#: A close without a trace for this long is of unknown outcome: it is said so
#: and holds nothing back any more. Only time in which every lookup answered,
#: with nothing, counts.
UNKNOWN_AFTER_S = 30.0

#: Between two looks at the closes still open, and the longest gap between two
#: looks that still counts as watching.
LOOK_EVERY_S = 1.0
WATCH_GAP_S = 5.0

#: Closes remembered, and lost ones still looked for.
REMEMBERED = 64

#: `TRADE_RETCODE_PLACED`, `_DONE`, `_DONE_PARTIAL`, and `_TIMEOUT`, which may
#: still have reached the broker.
MAY_FILL = frozenset((10008, 10009, 10010, 10012))

#: Package errors that say `order_send` handed nothing over: invalid
#: parameters, wrong version, not authorised, unsupported, trading off, no
#: connection to the terminal.
NEVER_SENT = frozenset((-2, -5, -6, -7, -8, -10003, -10004))

#: The package's `RES_S_OK`: `None` beside it is an empty answer, not a failure.
ANSWERED = 1

#: `ORDER_STATE_CANCELED`, `_PARTIAL`, `_REJECTED`, `_EXPIRED`: the rest of
#: the order will never fill.
ENDED = frozenset((2, 3, 5, 6))

#: `ORDER_STATE_FILLED`: as good a proof as its deals.
FILLED = 4


@dataclass(eq=False)
class SentClose:
    position: int
    side: int
    #: 0 until known: a timeout answers without a ticket.
    order: int
    volume: float
    comment: str
    #: The position's `identifier`, by which history knows it.
    identifier: int
    #: Since when every look found nothing; `None` after one that failed or
    #: found a trace.
    nothing_since: float | None = None
    #: The last look failed somewhere: what it did not find may be there.
    unread: bool = False


@dataclass
class Look:
    #: The volume neither dealt nor ended, and how much of it is listed.
    left: float
    listed: float
    trace: bool


def ask(terminal, lookup, **what):
    """The rows, or `None` when the terminal could not say."""
    rows = lookup(**what)
    if rows is None and terminal.last_error()[0] == ANSWERED:
        return ()
    return rows


class OwnCloses:
    """Outlives a connection to quantick, like the remembered replies."""

    def __init__(self) -> None:
        self.sent: deque[SentClose] = deque(maxlen=REMEMBERED)
        #: Told as unknown, and looked for in case they show up after all.
        self.lost: deque[SentClose] = deque(maxlen=REMEMBERED)
        self.looked_at = float("-inf")

    def remember(self, trade: dict, order: int, identifier: int) -> None:
        close = SentClose(trade["position"], trade["type"], order, trade["volume"], trade["comment"], identifier)
        self.sent.append(close)

    def unseen(self, terminal, position: int, orders) -> list[tuple[SentClose, float]]:
        """The closes sent for the position ticket `position` that are not
        accounted for, each with the volume that neither its deals, its order
        record nor `orders`, the listed ones, explain. To be asked before the
        position is read: a fill in between then counts twice, never not at
        all."""
        waiting = []
        for close in [c for c in self.sent if c.position == position]:
            look = self.look(terminal, close, orders)
            if look.left <= 0.0:
                self.sent.remove(close)
                continue
            left = round(look.left - look.listed, 8)
            if left > 0.0:
                waiting.append((close, left))
        return waiting

    def look(self, terminal, close: SentClose, orders) -> Look:
        """All three places a close can show: `orders`, history and deals."""
        asked = {"ticket": close.order} if close.order else {"position": close.identifier}
        history = ask(terminal, terminal.history_orders_get, **asked)
        deals = ask(terminal, terminal.history_deals_get, **asked)
        close.unread = orders is None or history is None or deals is None
        rows, history, deals = orders or (), history or (), deals or ()
        if not close.order:
            # By its request id, which is the order's comment.
            named = [int(o.ticket) for o in (*rows, *history) if close.comment and o.comment == close.comment]
            named += [int(d.order) for d in deals if close.comment and d.comment == close.comment]
            if not named:
                return Look(close.volume, 0.0, False)
            close.order = named[0]
        rows = [o for o in rows if int(o.ticket) == close.order]
        history = [o for o in history if int(o.ticket) == close.order]
        deals = [d for d in deals if int(d.order) == close.order]
        left = close.volume - sum(float(d.volume) for d in deals)
        if history and int(history[0].state) == FILLED:
            left = 0.0
        elif history and int(history[0].state) in ENDED:
            left -= float(history[0].volume_current)
        return Look(round(left, 8), sum(float(o.volume_current) for o in rows), bool(rows or history or deals))

    def news(self, terminal) -> tuple[list[int], list[int]]:
        """The order tickets, 0 for one without, of closes found to be of
        unknown outcome, and of lost ones that showed up after all."""
        now = time.monotonic()
        if not (self.sent or self.lost) or now - self.looked_at < LOOK_EVERY_S:
            return [], []
        watched = now - self.looked_at <= WATCH_GAP_S and self.connected(terminal)
        self.looked_at = now
        orders = ask(terminal, terminal.orders_get)
        unknown, late = [], []
        for close in list(self.lost):
            look = self.look(terminal, close, orders)
            if look.trace:
                self.lost.remove(close)
                self.sent.append(close)
                close.nothing_since = None
                late.append(close.order)
        for close in list(self.sent):
            look = self.look(terminal, close, orders)
            if look.left <= 0.0:
                self.sent.remove(close)
            elif look.trace or close.unread or not watched:
                close.nothing_since = None
            elif close.nothing_since is None:
                close.nothing_since = now
            elif now - close.nothing_since >= UNKNOWN_AFTER_S:
                self.sent.remove(close)
                self.lost.append(close)
                unknown.append(close.order)
        return unknown, late

    def connected(self, terminal) -> bool:
        info = terminal.terminal_info()
        return info is not None and bool(info.connected) and terminal.account_info() is not None
