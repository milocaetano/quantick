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

#: After this long a close that nothing shows is of unknown outcome: it is said
#: so and holds nothing back any more.
UNKNOWN_AFTER_S = 30.0

#: Closes remembered; each is settled or forgotten within `UNKNOWN_AFTER_S`.
REMEMBERED = 64

#: `TRADE_RETCODE_PLACED`, `_DONE`, `_DONE_PARTIAL`, and `_TIMEOUT`, which may
#: still have reached the broker.
MAY_FILL = frozenset((10008, 10009, 10010, 10012))

#: Package errors that say `order_send` handed nothing over: invalid
#: parameters, wrong version, not authorised, unsupported, trading
#: off, no connection to the terminal.
NEVER_SENT = frozenset((-2, -5, -6, -7, -8, -10003, -10004))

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
    #: When it was sent, or last listed as working.
    seen_at: float

    def is_old(self) -> bool:
        return time.monotonic() - self.seen_at >= UNKNOWN_AFTER_S


class OwnCloses:
    """Outlives a connection to quantick, like the remembered replies."""

    def __init__(self) -> None:
        self.sent: deque[SentClose] = deque(maxlen=REMEMBERED)

    def remember(self, trade: dict, order: int, identifier: int) -> None:
        now = time.monotonic()
        close = SentClose(
            trade["position"], trade["type"], order, trade["volume"], trade["comment"], identifier, now
        )
        self.sent.append(close)

    def note_listed(self, orders) -> None:
        """Every state's working orders: what is listed now was seen now."""
        for close in self.sent:
            for o in orders:
                if int(o.ticket) == close.order or (close.comment and getattr(o, "comment", "") == close.comment):
                    close.order = int(o.ticket)
                    close.seen_at = time.monotonic()

    def unseen(self, terminal, position: int, orders) -> list[tuple[SentClose, float]]:
        """The closes sent for the position ticket `position` that are not
        accounted for, each with the volume that neither its deals, its order
        record nor `orders`, the listed ones, explain. To be asked before the
        position is read: a fill in between then counts twice, never not at
        all. While `orders` could not be read (`None`), one past the time limit
        holds no exit back."""
        waiting = []
        for close in [c for c in self.sent if c.position == position]:
            if orders is None and close.is_old():
                continue
            listed = self.listed(terminal, close, orders or ())
            left = self.not_dealt(terminal, close)
            if left <= 0.0:
                self.sent.remove(close)
                continue
            left = round(left - listed, 8)
            if left > 0.0:
                waiting.append((close, left))
        return waiting

    def listed(self, terminal, close: SentClose, orders) -> float:
        """What of `close` still works, found by its request id when the
        answer named no ticket."""
        if not close.order and close.comment:
            history = terminal.history_orders_get(position=close.identifier) or ()
            named = [int(o.ticket) for o in (*orders, *history) if getattr(o, "comment", "") == close.comment]
            close.order = named[0] if named else 0
        return sum(float(o.volume_current) for o in orders if close.order and int(o.ticket) == close.order)

    def not_dealt(self, terminal, close: SentClose) -> float:
        if not close.order:
            return close.volume
        can_fill = close.volume
        history = terminal.history_orders_get(ticket=close.order)
        if history and int(history[0].state) == FILLED:
            return 0.0
        if history and int(history[0].state) in ENDED:
            can_fill -= float(history[0].volume_current)
        deals = terminal.history_deals_get(ticket=close.order) or ()
        return round(can_fill - sum(float(d.volume) for d in deals), 8)

    def forget_unknown(self, terminal) -> list[int]:
        """The order tickets of closes of unknown outcome, 0 for one without,
        each told once. One still working is not among them, so this waits for
        a list of orders that can be read."""
        old = [close for close in self.sent if close.is_old()]
        orders = terminal.orders_get() if old else None
        if orders is None:
            return []
        unknown = []
        for position in {close.position for close in old}:
            waiting = [close for close, _ in self.unseen(terminal, position, orders)]
            for close in [c for c in old if c in waiting]:
                self.sent.remove(close)
                unknown.append(close.order)
        return unknown
