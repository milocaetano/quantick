"""The execution bridge's kill switch: the halt file latches it, the latch
flattens the bridge's own orders and positions on every symbol and nobody
else's, blocks entries and loosened stops, and only a resume clears it.

Run directly (`python bridge/mt5/tests/test_kill_switch.py`) or through
`cargo test -p quantick-feed-mt5 --test bridge_paging`, which runs every suite
in this folder.
"""

from __future__ import annotations

import shutil
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from harness import check, run_tests  # noqa: E402  (after the path insert)
from test_exec import MAGIC, SYMBOL, FakeBroker, exe, ns, submit  # noqa: E402

OTHER = "WDOZ26"
FOREIGN = 4242


def order(ticket, symbol=SYMBOL, magic=MAGIC, kind=2, price=125000.0, sl=0.0):
    return ns(ticket=ticket, symbol=symbol, type=kind, volume_current=1.0, price_open=price, sl=sl, tp=0.0,
              magic=magic, time_setup_msc=1_000, type_time=1, time_expiration=0)


def held(ticket, symbol=SYMBOL, magic=MAGIC, side=0, volume=2.0, sl=0.0):
    return ns(ticket=ticket, symbol=symbol, type=side, volume=volume, price_open=125000.0, sl=sl, tp=0.0,
              magic=magic, time_msc=1_000)


def latched_session(broker, folder):
    """A socketless session whose kill switch keeps its file in `folder`."""
    kill = exe.KillSwitch(str(Path(folder) / "state" / "kill-switch.halt"), MAGIC, 10)
    s = exe.ExecSession(None, broker, exe.ReplyCache(), "instance-k", "0" * 64, SYMBOL, kill)
    s.lines = []
    s.send = s.lines.append
    s.read_requests = lambda: []
    s.flush = lambda: None
    return s


def a_folder():
    return tempfile.mkdtemp(prefix="quantick-kill-")


def test_the_halt_file_cancels_then_closes_own_exposure_on_every_symbol():
    folder = a_folder()
    try:
        broker = FakeBroker()
        broker.orders = [order(601), order(602, OTHER), order(603, magic=FOREIGN)]
        broker.positions = [held(77), held(78, OTHER, side=1), held(79, magic=FOREIGN)]
        s = latched_session(broker, folder)
        Path(s.kill.path).parent.mkdir(parents=True)
        Path(s.kill.path).write_text("halted\n")
        s.pump()
        removes = [t["order"] for t in broker.sent if t["action"] == FakeBroker.TRADE_ACTION_REMOVE]
        closes = [(t["symbol"], t["position"], t["type"]) for t in broker.sent if t["action"] == FakeBroker.TRADE_ACTION_DEAL]
        check("own pendings on both symbols cancelled", removes == [601, 602], broker.sent)
        check("own positions on both symbols closed the other way", closes == [(SYMBOL, 77, 1), (OTHER, 78, 0)], broker.sent)
        check("cancels before closes", [t["action"] for t in broker.sent] == [8, 8, 1, 1], broker.sent)
        check("foreign tickets untouched", all(t.get("order", t.get("position")) not in (603, 79) for t in broker.sent), broker.sent)
        check("the state says halted", s.lines[-1]["halted"] is True, s.lines[-1])
        # The terminal refused the closes: the positions are still there, and
        # the next pass a moment later tries again, but never in the same pass.
        sent = len(broker.sent)
        s.pump()
        check("no resend within the retry pause", len(broker.sent) == sent, broker.sent)
        s.kill.next_sweep_at = 0.0
        broker.orders = [order(603, magic=FOREIGN)]
        s.pump()
        check("only the closes are retried", [t["position"] for t in broker.sent[sent:]] == [77, 78], broker.sent[sent:])
        broker.positions = [held(79, magic=FOREIGN)]
        s.kill.next_sweep_at = 0.0
        sent = len(broker.sent)
        s.pump()
        s.kill.next_sweep_at = 0.0
        s.pump()
        check("flat: nothing more is sent", len(broker.sent) == sent and not s.kill.sweeping, broker.sent[sent:])
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def test_a_submit_is_refused_while_halted():
    folder = a_folder()
    try:
        broker = FakeBroker()
        s = latched_session(broker, folder)
        reply = s.answer({"type": "halt", "id": "h-1"})
        check("the halt is answered", reply["halted"] is True and reply["retcode"] is None, reply)
        check("the halt file is written", Path(s.kill.path).exists(), s.kill.path)
        refused = s.answer(submit("market"))
        check("refused with the code", refused["code"] == "kill.halted" and refused["retcode"] is None, refused)
        check("never sent", broker.sent == [], broker.sent)
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def test_a_stop_may_tighten_but_never_loosen_while_halted():
    folder = a_folder()
    try:
        broker = FakeBroker()
        broker.positions = [held(77, sl=124800.0)]
        s = latched_session(broker, folder)
        s.answer({"type": "halt", "id": "h-1"})

        def sltp(request_id, sl, tp=None):
            return s.answer({"type": "sltp", "id": request_id, "symbol": SYMBOL, "position": 77, "sl": sl, "tp": tp, "magic": MAGIC})

        check("a long's stop moved down is refused", sltp("s-1", "124700")["code"] == "kill.halted", broker.sent)
        check("a removed stop is refused", sltp("s-2", None)["code"] == "kill.halted", broker.sent)
        check("a long's stop moved up runs", sltp("s-3", "124900")["retcode"] == 10009, broker.sent)
        check("a target edit with the stop kept runs", sltp("s-4", "124800", "125100")["retcode"] == 10009, broker.sent)
        broker.orders = [order(601, kind=2, sl=124800.0)]
        moved = s.answer({"type": "modify", "id": "m-1", "order": 601, "price": "124900", "sl": "124800", "tp": None})
        check("an order's price may not move", moved.get("code") == "kill.halted", moved)
        cancel = s.answer({"type": "cancel", "id": "c-1", "order": 601})
        check("a cancel still runs", cancel["retcode"] == 10009, cancel)
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def test_the_latch_survives_a_restart_and_only_resume_clears_it():
    folder = a_folder()
    try:
        broker = FakeBroker()
        first = latched_session(broker, folder)
        first.answer({"type": "halt", "id": "h-1"})
        restarted = latched_session(broker, folder)
        restarted.pump()
        check("a new process reads the file and latches", restarted.kill.latched and restarted.lines[-1]["halted"], restarted.lines)
        reply = restarted.answer({"type": "resume", "id": "r-1"})
        check("resume answers unlatched", reply["halted"] is False, reply)
        check("resume removes the file", not Path(restarted.kill.path).exists(), restarted.kill.path)
        again = latched_session(broker, folder)
        again.pump()
        check("a later restart stays unlatched", not again.kill.latched and again.lines[-1]["halted"] is False, again.lines)
        check("entries run again", again.answer(submit("market"))["retcode"] == 10009, broker.sent)
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def test_state_reports_own_exposure_on_other_symbols():
    broker = FakeBroker()
    broker.positions = [held(77), held(78, OTHER, side=1, volume=3.0), held(79, OTHER, magic=FOREIGN)]
    broker.orders = [order(601, OTHER), order(602, "PETR4"), order(603, "PETR4", magic=FOREIGN)]
    state = latched_session(broker, "never-written").build_state()
    check("unlatched by default", state["halted"] is False, state)
    check(
        "own exposure elsewhere, per symbol, foreign left out",
        state["own_elsewhere"] == [
            {"symbol": "PETR4", "net_volume": "0", "positions": 0, "orders": 1},
            {"symbol": OTHER, "net_volume": "-3", "positions": 1, "orders": 1},
        ],
        state["own_elsewhere"],
    )


if __name__ == "__main__":
    sys.exit(run_tests(dict(globals())))
