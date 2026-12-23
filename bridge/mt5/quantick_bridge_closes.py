"""Closes this bridge sent that the terminal does not show yet.

Between a close's answer and the position it takes down there is a moment in
which the terminal lists neither the order nor a smaller position. A second
close sized then would open the other side. So each sent close is remembered,
and what of it neither the position nor a deal shows is taken off the next.
"""

from __future__ import annotations

import time
from collections import deque
from dataclasses import dataclass

#: After this long a close that nothing shows is of unknown outcome.
UNKNOWN_AFTER_S = 30.0

#: Closes remembered: one per press, and all but the last few are settled.
REMEMBERED = 64

#: `TRADE_RETCODE_PLACED`, `_DONE`, `_DONE_PARTIAL`, and `_TIMEOUT`, which may
#: still have reached the broker.
MAY_FILL = frozenset((10008, 10009, 10010, 10012))

#: `ORDER_STATE_CANCELED`, `_PARTIAL`, `_REJECTED`, `_EXPIRED`: the rest of
#: the order will never fill.
ENDED = frozenset((2, 3, 5, 6))


@dataclass(eq=False)
class SentClose:
    position: int
    side: int
    order: int
    volume: float
    #: What the position holds once this close, and those before it, filled.
    leaves: float
    sent_at: float


class OwnCloses:
    """Outlives a connection to quantick, like the remembered replies."""

    def __init__(self) -> None:
        self.sent: deque[SentClose] = deque(maxlen=REMEMBERED)

    def remember(self, trade: dict, leaves: float, retcode: int, order: int) -> None:
        if retcode in MAY_FILL:
            close = SentClose(trade["position"], trade["type"], order, trade["volume"], leaves, time.monotonic())
            self.sent.append(close)

    def unseen(self, terminal, position, side: int, listed: dict[int, float]) -> list[tuple[SentClose, float]]:
        """The closes of `position` not shown in full, each with the volume
        that neither it, a deal nor the working orders `listed` account for."""
        waiting = []
        for close in list(self.sent):
            if close.position != int(position.ticket):
                continue
            left = self.unshown(terminal, position, close) if close.side == side else 0.0
            if left <= 0.0:
                self.sent.remove(close)
                continue
            left = round(left - listed.get(close.order, 0.0), 8)
            if left > 0.0:
                waiting.append((close, left))
        return waiting

    def unshown(self, terminal, position, close: SentClose) -> float:
        by_position = round(min(close.volume, float(position.volume) - close.leaves), 8)
        if by_position <= 0.0 or not close.order:
            return by_position
        identifier = int(getattr(position, "identifier", 0) or position.ticket)
        deals = terminal.history_deals_get(position=identifier) or ()
        can_fill = close.volume
        history = terminal.history_orders_get(ticket=close.order)
        if history and int(history[0].state) in ENDED:
            can_fill -= float(history[0].volume_current)
        dealt = sum(float(d.volume) for d in deals if int(d.order) == close.order)
        return round(min(by_position, can_fill - dealt), 8)

    def give_up(self, waiting: list[tuple[SentClose, float]]) -> list[SentClose]:
        """Forget those of unknown outcome, once their refusal says so."""
        unknown = [close for close, _ in waiting if time.monotonic() - close.sent_at >= UNKNOWN_AFTER_S]
        for close in unknown:
            self.sent.remove(close)
        return unknown
