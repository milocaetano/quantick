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

#: Closes remembered, and lost ones still looked for, those for a day.
REMEMBERED = 64
LOOK_FOR_LOST_S = 24 * 60 * 60.0

#: `TRADE_RETCODE_PLACED`, `_DONE`, `_DONE_PARTIAL`, and `_TIMEOUT`, which may
#: still have reached the broker.
MAY_FILL = frozenset((10008, 10009, 10010, 10012))

#: Package errors that say `order_send` handed nothing over: invalid
#: parameters, wrong version, not authorised, unsupported, trading off, no
#: connection to the terminal.
NEVER_SENT = frozenset((-2, -5, -6, -7, -8, -10003, -10004))

#: The package's `RES_S_OK`: `None` beside it is an empty answer, not a failure.
#: Whether an unknown ticket answers so, or like a failure, is `DEMO_RUN.md`'s.
ANSWERED = 1

#: `ORDER_STATE_CANCELED`, `_PARTIAL`, `_REJECTED`, `_EXPIRED`: the rest of
#: the order will never fill.
ENDED = frozenset((2, 3, 5, 6))

#: `ORDER_STATE_FILLED`: as good a proof as its deals.
FILLED = 4


@dataclass(eq=False)
class SentClose:
    symbol: str
    side: int
    #: 0 until known: a timeout answers without a ticket.
    order: int
    volume: float
    comment: str
    #: The position's `identifier`, by which history knows it.
    identifier: int
    #: The account it was sent on; `None` when that is not certain.
    login: int | None
    #: When it was sent, or last listed.
    seen_at: float
    #: Since when every look found nothing; `None` after one that failed or
    #: found a trace.
    nothing_since: float | None = None
    #: The last look failed somewhere: what it did not find may be there.
    unread: bool = False
    #: When it was given up as lost.
    lost_at: float = 0.0

    def overdue(self) -> bool:
        """Out of sight so long that its missing end needs a hand."""
        return time.monotonic() - self.seen_at >= UNKNOWN_AFTER_S

    def of(self, login: int | None) -> bool:
        """Whether it may be of the account `login`."""
        return None in (self.login, login) or self.login == login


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


def login_of(terminal) -> int | None:
    """0 is no account: a close must not be taken for another account's."""
    info = terminal.account_info()
    return None if info is None else int(info.login) or None


class OwnCloses:
    """Outlives a connection to quantick, like the remembered replies."""

    def __init__(self) -> None:
        self.sent: deque[SentClose] = deque(maxlen=REMEMBERED)
        #: Told as unknown, and looked for in case they show up after all.
        self.lost: deque[SentClose] = deque(maxlen=REMEMBERED)
        self.looked_at = float("-inf")

    def remember(self, terminal, trade: dict, order: int, identifier: int, login: int | None) -> None:
        """`login` is the one read before the send."""
        close = SentClose(
            trade["symbol"],
            trade["type"],
            order,
            trade["volume"],
            trade["comment"],
            identifier,
            login if login == login_of(terminal) else None,
            time.monotonic(),
        )
        self.sent.append(close)

    def unseen(self, terminal, orders) -> list[tuple[SentClose, float]]:
        """This account's closes that are not accounted for, on any symbol,
        each with the volume that neither its deals, its order record nor
        `orders`, the listed ones, explain. To be asked before the position is
        read: a fill in between then counts twice, never not at all."""
        waiting, login = [], login_of(terminal)
        for close in [c for c in self.sent if c.of(login)]:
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
        if close.unread:
            close.nothing_since = None
        rows, history, deals = orders or (), history or (), deals or ()
        if not close.order:
            # By its request id, which is the order's comment.
            named = [int(o.ticket) for o in (*rows, *history) if close.comment and o.comment == close.comment]
            named += [int(d.order) for d in deals if close.comment and d.comment == close.comment]
            if not named:
                return Look(close.volume, 0.0, False)
            close.order = named[0]
            close.nothing_since = None
        rows = [o for o in rows if int(o.ticket) == close.order]
        if rows:
            close.seen_at = time.monotonic()
        history = [o for o in history if int(o.ticket) == close.order]
        deals = [d for d in deals if int(d.order) == close.order]
        left = close.volume - sum(float(d.volume) for d in deals)
        if history and int(history[0].state) == FILLED:
            left = 0.0
        elif history and int(history[0].state) in ENDED:
            left -= float(history[0].volume_current)
        trace = bool(rows or history or deals)
        if trace:
            close.nothing_since = None
        return Look(round(left, 8), sum(float(o.volume_current) for o in rows), trace)

    def news(self, terminal) -> tuple[list[SentClose], list[SentClose]]:
        """The closes found to be of unknown outcome, and the lost ones that
        showed up after all."""
        now = time.monotonic()
        if not (self.sent or self.lost) or now - self.looked_at < LOOK_EVERY_S:
            return [], []
        watched = now - self.looked_at <= WATCH_GAP_S and self.connected(terminal)
        self.looked_at = now
        orders, login = ask(terminal, terminal.orders_get), login_of(terminal)
        unknown, late = [], []
        for close in [c for c in self.lost if c.of(login)]:
            look = self.look(terminal, close, orders)
            if look.trace:
                self.lost.remove(close)
                self.sent.append(close)
                late.append(close)
            elif now - close.lost_at >= LOOK_FOR_LOST_S:
                self.lost.remove(close)
        for close in list(self.sent):
            if not close.of(login):
                close.nothing_since = None
                continue
            look = self.look(terminal, close, orders)
            if look.left <= 0.0:
                self.sent.remove(close)
            elif look.trace or close.unread:
                continue
            elif not watched:
                close.nothing_since = None
            elif close.nothing_since is None:
                close.nothing_since = now
            elif now - close.nothing_since >= UNKNOWN_AFTER_S:
                self.sent.remove(close)
                close.lost_at = now
                self.lost.append(close)
                unknown.append(close)
        return unknown, late

    def connected(self, terminal) -> bool:
        info = terminal.terminal_info()
        return info is not None and bool(info.connected) and login_of(terminal) is not None
