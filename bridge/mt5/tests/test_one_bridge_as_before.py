"""A bridge with its quantick does nothing new for one left behind: the same
calls to the terminal and lines to quantick, in the same order, at the same
moments, as the bridge from before `quantick_bridge_leftover.py` made.

`one_bridge_as_before.json` holds what that bridge did over the sessions below,
on a clock that only moves when the bridge sleeps. Written by
`python test_one_bridge_as_before.py --record <that bridge's folder>`, from
pull request 2672. A change of these sessions that is meant records them again.

Run directly or through `cargo test -p quantick-feed-mt5 --test bridge_paging`.
"""

from __future__ import annotations

import contextlib
import hashlib
import json
import os
import shutil
import sys
import tempfile
import types
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from harness import BRIDGE_DIR, check, run_tests  # noqa: E402  (it also keeps the real package out)

RECORD = Path(sys.argv[2]) if sys.argv[1:2] == ["--record"] else None
KNOWN = Path(__file__).with_name("one_bridge_as_before.json")
FOLDER = Path(tempfile.mkdtemp(prefix="quantick-one-"))
os.environ["LOCALAPPDATA"] = str(FOLDER)

ns = types.SimpleNamespace
terminal = types.ModuleType("MetaTrader5")
terminal.stand_in = True
sys.modules["MetaTrader5"] = terminal
sys.path.insert(0, str(RECORD or BRIDGE_DIR))

import quantick_bridge_core as core  # noqa: E402
import quantick_bridge_exec as exe  # noqa: E402
import quantick_bridge_kill as kill  # noqa: E402
import quantick_bridge_transport as transport  # noqa: E402

assert exe.mt5 is terminal and core.mt5.stand_in

MAGIC = 7_710_001
HERE = {"login": 1234567, "server": "Stand-in"}


class Clock:
    now = 0.0

    @classmethod
    def sleep(cls, seconds):
        cls.now += seconds


Clock.as_time = ns(monotonic=lambda: 5_000.0 + Clock.now, time=lambda: 1_763_380_800.0 + Clock.now, sleep=Clock.sleep)


class Account:
    """What is sent fills `delay` seconds later, `None` never; it is listed for
    `listed` seconds. Refused until `accepts`."""

    def __init__(self, delay=1.5, listed=0.0, accepts=0.0, hedges=False, positions=(), orders=()):
        self.delay, self.listed, self.accepts, self.hedges = delay, listed, accepts, hedges
        self.positions = {ticket: [symbol, net] for ticket, symbol, net in positions}
        self.orders = {ticket: [symbol, 2, 1.0, "", 1e9] for ticket, symbol in orders}
        self.due, self.next, self.calls = [], 500, []
        for name in ("account_info", "terminal_info", "symbol_info", "symbol_info_tick", "symbol_select", "positions_get",
                     "orders_get", "history_deals_get", "history_orders_get", "order_send", "last_error", "initialize", "shutdown"):
            setattr(terminal, name, self.told(name))

    def told(self, name):
        def call(*args, **named):
            self.settle()
            self.calls.append([round(Clock.now, 3), name, args, named])
            return getattr(self, name)(*args, **named)

        return call

    def settle(self):
        for at, ticket, symbol, volume in [d for d in self.due if d[0] <= Clock.now]:
            self.due.remove((at, ticket, symbol, volume))
            key = ticket if self.hedges and ticket else next((t for t, (s, _) in self.positions.items() if s == symbol), None)
            held = self.positions.setdefault(key or 100 + len(self.calls), [symbol, 0.0])
            held[1] += volume
            self.positions = {t: p for t, p in self.positions.items() if p[1]}

    def initialize(self):
        return True

    def shutdown(self):
        return None

    def last_error(self):
        return (-1, "stand-in")

    def symbol_select(self, *_):
        return True

    def terminal_info(self):
        return ns(data_path="")

    def account_info(self):
        return ns(**HERE, company="", trade_mode=0, margin_mode=2 if self.hedges else 0, balance=1.0, currency="BRL")

    def symbol_info(self, _symbol):
        return ns(digits=0, trade_tick_size=5.0, visible=True)

    def symbol_info_tick(self, _symbol):
        return ns(bid=100.0, ask=105.0, time_msc=1)

    def history_deals_get(self, *_):
        return []

    def history_orders_get(self, ticket=None):
        return [ns(state=4)]

    def positions_get(self, symbol=None, ticket=None):
        return [
            ns(ticket=t, symbol=s, type=int(net < 0), volume=abs(net), magic=MAGIC, price_open=100.0, sl=0.0, tp=0.0, time_msc=1)
            for t, (s, net) in self.positions.items() if (symbol is None or s == symbol) and (ticket is None or t == ticket)
        ]

    def orders_get(self, symbol=None, ticket=None):
        return [
            ns(ticket=t, symbol=s, type=kind, volume_current=v, magic=MAGIC, price_open=90.0, sl=0.0, tp=0.0, time_setup_msc=1, type_time=1, comment=c)
            for t, (s, kind, v, c, until) in self.orders.items()
            if Clock.now < until and (symbol is None or s == symbol) and (ticket is None or t == ticket)
        ]

    def order_send(self, trade):
        code, order = 10009 if Clock.now >= self.accepts else 10018, 0
        if code == 10009 and trade["action"] == 8:
            self.orders.pop(trade["order"], None)
        elif code == 10009 and trade["action"] == 1:
            self.next += 1
            volume = trade["volume"] if trade["type"] == 0 else -trade["volume"]
            if self.delay is not None:
                self.due.append((Clock.now + self.delay, trade.get("position"), trade["symbol"], volume))
            if self.listed:
                order = self.next
                self.orders[order] = [trade["symbol"], trade["type"], trade["volume"], trade["comment"], Clock.now + self.listed]
        return ns(retcode=code, comment="", order=order, deal=0, volume=0.0, price=0.0)


class Link:
    """Quantick's end: each request at its second; `None` hangs up, and after
    the last second somebody ends the bridge."""

    said: list = []

    def __init__(self, script, end):
        self.script, self.end = script, end

    def readable(self, *_):
        return ([self], [], []) if Clock.now >= self.end or (self.script and self.script[0][0] <= Clock.now) else ([], [], [])

    def recv(self, _size):
        if Clock.now >= self.end:
            raise KeyboardInterrupt
        _, request = self.script.pop(0)
        return b"" if request is None else json.dumps(request).encode() + b"\n"

    def sendall(self, data):
        for line in data.decode().splitlines():
            if line.startswith("{") and "exec_hello" not in line:
                Link.said.append([round(Clock.now, 3), json.loads(line)])

    def setsockopt(self, *_):
        pass

    def __enter__(self):
        return self

    def __exit__(self, *_):
        return False


def ask(what, name, /, **fields):
    return {"type": what, "id": name, "magic": MAGIC, "account": HERE, **fields}


def a_close(name, position=77, volume="2"):
    return ask("close", name, position=position, volume=volume, deviation=10, exit=True)


WATCH = {"type": "watch", "id": "w", "symbol": "WINZ26", "halts_by_account": True}
HALT = ask("halt", "h", accounts=[HERE])
RESUME = ask("resume", "r")
LONG = {"positions": [(77, "WINZ26", 2.0)]}
BOOK = {"positions": [(77, "WINZ26", 2.0), (78, "WDOZ26", -3.0)], "orders": [(90, "WINZ26"), (91, "WDOZ26"), (92, "DOLZ26")]}
ENTRY = ask("submit", "e", symbol="WINZ26", side="buy", kind="market", volume="2", deviation=10)

#: What the account is, what quantick asks at which second, how many seconds.
SESSIONS = {
    "entries, stops and exits": (LONG, [
        (0, WATCH), (1, ENTRY), (4, a_close("c-1", volume="1")), (7, a_close("c-2")), (12, ask("cancel", "x", order=90)),
        (13, ask("submit", "l", symbol="WINZ26", side="buy", kind="limit", price="95", volume="1", deviation=10)),
    ], 20),
    "two closes fast": (LONG, [(0, WATCH), (1, a_close("c-1", volume="1")), (1.1, a_close("c-2", volume="1"))], 6),
    "a close the broker refuses, then again": ({**LONG, "accepts": 2}, [(0, WATCH), (1, a_close("c-1")), (2.5, a_close("c-2"))], 8),
    "a halt on a full book": (BOOK, [(0, WATCH), (1, HALT)], 20),
    "a halt while the broker refuses": ({**BOOK, "accepts": 6}, [(0, WATCH), (1, HALT), (3, a_close("c"))], 20),
    "closes that never fill": ({**LONG, "delay": None}, [(0, WATCH), (1, HALT), (5, a_close("c"))], 50),
    "a close that rests": ({**LONG, "delay": 8, "listed": 8}, [(0, WATCH), (1, HALT)], 20),
    "a close, then a halt at once": (LONG, [(0, WATCH), (1, a_close("c", volume="1")), (1.2, HALT)], 12),
    "a halt, then a close beside it": (LONG, [(0, WATCH), (1, HALT), (1.5, a_close("c"))], 12),
    "a halt, a resume, a new position": (LONG, [(0, WATCH), (1, HALT), (8, RESUME), (9, ENTRY), (11, a_close("c", position=None))], 16),
    "a second halt": (LONG, [(0, WATCH), (1, HALT), (8, RESUME), (9, ENTRY), (12, {**HALT, "id": "h-2"})], 20),
    "a resume, and a new position closed at once": (
        {**LONG, "delay": 0.1}, [(0, WATCH), (1, HALT), (1.3, RESUME), (1.4, ENTRY), (2, a_close("c", position=None))], 8),
    "a resume, a new position, a halt at once": (
        {**LONG, "delay": 0.1}, [(0, WATCH), (1, HALT), (1.3, RESUME), (1.4, ENTRY), (2, {**HALT, "id": "h-2"})], 8),
    "a halt pressed three times on a full book": (BOOK, [(0, WATCH), *((1 + 0.3 * n, {**HALT, "id": f"h-{n}"}) for n in range(3))], 12),
    "the link lost while halted": ({**LONG, "accepts": 5}, [(0, WATCH), (1, HALT), (2, None), (2, WATCH), (3, {**HALT, "id": "h-2"})], 15),
    "the link lost, not halted": (LONG, [(0, WATCH), (1, a_close("c", volume="1")), (2, None), (2, WATCH), (5, a_close("d"))], 12),
    "halted from the start": (BOOK, [("file", None), (0, WATCH)], 20),
    "an account that hedges": ({"hedges": True, "positions": [(77, "WINZ26", 2.0), (79, "WINZ26", -1.0)]}, [(0, WATCH), (1, a_close("c")), (1.2, HALT)], 15),
}


def played(name) -> dict:
    account, script, seconds = SESSIONS[name]
    script = list(script)
    folder = FOLDER / hashlib.sha256(name.encode()).hexdigest()[:8]
    folder.mkdir()
    # Every session as if hours after the last: what one noted is over.
    Clock.as_time.monotonic = lambda start=5_000.0 * (1 + list(SESSIONS).index(name)): start + Clock.now
    Clock.now, Link.said = 0.0, []
    if script[0][0] == "file":
        script.pop(0)
        (folder / "halt").write_text("halted\n" + json.dumps([HERE]) + "\n")
    (folder / "secret").write_text("0" * 64)
    book = Account(**account)
    if any(request and request.get("position", 0) is None for _, request in script):
        # The position opened meanwhile has a ticket nobody knows before.
        script = [(at, {**r, "position": 0} if r and r.get("position", 0) is None else r) for at, r in script]
        real = book.positions_get
        book.positions_get = lambda symbol=None, ticket=None: real(symbol) if ticket == 0 else real(symbol, ticket)
    links = [Link(script, seconds)]
    for module in {core, exe, kill, transport, sys.modules.get("quantick_bridge_leftover", core)}:
        module.time = Clock.as_time
    exe.socket = ns(create_connection=lambda *_, **__: links[0], IPPROTO_TCP=6, TCP_NODELAY=1, timeout=TimeoutError)
    # That bridge took every resume: what follows one that is taken is the same.
    kill.KillSwitch.unfinished = lambda *_: None
    transport.select = ns(select=links[0].readable)
    sys.argv = ["bridge", "--secret-file", str(folder / "secret"), "--halt-file", str(folder / "halt"), "--magic", str(MAGIC), "--symbol", "WINZ26"]
    with open(os.devnull, "w") as nowhere, contextlib.redirect_stderr(nowhere):
        code = exe.main()
    all_of_it = json.dumps([code, book.calls, Link.said], sort_keys=True, default=vars)
    sends = [[at, args[0].get("order", args[0].get("position")), args[0].get("volume")] for at, call, args, _ in book.calls if call == "order_send"]
    return {"sends": sends, "calls": len(book.calls), "all": hashlib.sha256(all_of_it.encode()).hexdigest()}


def test_one_bridge_does_what_it_did_before():
    known = json.loads(KNOWN.read_text(encoding="utf-8"))
    check("the same sessions", list(known) == list(SESSIONS), list(known))
    for name in SESSIONS:
        now = played(name)
        check(f"{name}: {len(now['sends'])} sends, {now['calls']} calls", now == known[name] and now["calls"] > 100, (now, known[name]))


if __name__ == "__main__":
    try:
        if RECORD:
            lines = [f"  {json.dumps(name)}: {json.dumps(played(name))}" for name in SESSIONS]
            KNOWN.write_text("{\n" + ",\n".join(lines) + "\n}\n", encoding="utf-8", newline="\n")
            sys.exit(0)
        code = run_tests(dict(globals()))
    finally:
        shutil.rmtree(FOLDER, ignore_errors=True)
    sys.exit(code)
