"""The execution bridge's kill switch: the halt file latches it, the latch
flattens the bridge's own orders and positions on every symbol and nobody
else's, blocks entries and loosened stops, and only a resume clears it.

Run directly (`python plugins/metatrader/bridge/tests/test_kill_switch.py`) or through
`cargo test -p quantick-feed-mt5 --test bridge_paging`, which runs every suite
in this folder.
"""

from __future__ import annotations

import json
import os
import shutil
import sys
import tempfile
import types
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from harness import check, run_tests  # noqa: E402  (after the path insert)
from test_exec import MAGIC, SYMBOL, FakeBroker, exe, ns, submit  # noqa: E402

import quantick_bridge_kill as kill_module  # noqa: E402  (on the path test_exec set)

OTHER = "WDOZ26"
FOREIGN = 4242
HERE = {"login": 1234567, "server": "Broker-DEMO"}
THERE = {"login": 7654321, "server": "Broker-REAL"}
#: As the stand-in terminal, a demo account, is named.
HERE_DEMO = {**HERE, "trade_mode": "demo"}


def order(ticket, symbol=SYMBOL, magic=MAGIC, kind=2, price=125000.0, sl=0.0):
    return ns(ticket=ticket, symbol=symbol, type=kind, volume_current=1.0, price_open=price, sl=sl, tp=0.0,
              magic=magic, time_setup_msc=1_000, type_time=1, time_expiration=0)


def held(ticket, symbol=SYMBOL, magic=MAGIC, side=0, volume=2.0, sl=0.0):
    return ns(ticket=ticket, symbol=symbol, type=side, volume=volume, price_open=125000.0, sl=sl, tp=0.0,
              magic=magic, time_msc=1_000)


def latched_session(broker, folder):
    """A socketless session whose kill switch keeps its file in `folder`,
    or only in memory without one."""
    path = None if folder is None else str(Path(folder) / "state" / "kill-switch.halt")
    kill = exe.KillSwitch(path, MAGIC, 10)
    s = exe.ExecSession(None, broker, exe.ReplyCache(), "instance-k", "0" * 64, SYMBOL, kill)
    s.lines = []
    s.send = s.lines.append
    s.read_requests = lambda: []
    s.flush = lambda: None
    return s


def a_folder():
    return tempfile.mkdtemp(prefix="quantick-kill-")


def again(s):
    """The next pass, as if the retry pause had run out."""
    s.kill.next_sweep_at = 0.0
    for close in s.kill.closing.values():
        close.gone = min(close.gone, kill_module.time.monotonic())
    s.pump()


def rested(s):
    """As if what is seen flat had been for as long as a resume wants."""
    for look in s.kill.flat.values():
        look[0] -= kill_module.UNSEEN_REST_S


def test_the_halt_file_cancels_then_closes_own_exposure_on_every_symbol():
    folder = a_folder()
    try:
        broker = FakeBroker()
        broker.orders = [order(601), order(602, OTHER), order(603, magic=FOREIGN)]
        broker.positions = [held(77), held(78, OTHER, side=1), held(79, magic=FOREIGN)]
        s = latched_session(broker, folder)
        Path(s.kill.path).parent.mkdir(parents=True)
        Path(s.kill.path).write_text(f"halted\n{json.dumps([HERE])}\n")
        s.pump()
        check("own pendings on both symbols cancelled, nothing closed yet", [(t["action"], t["order"]) for t in broker.sent] == [(8, 601), (8, 602)], broker.sent)
        check("the state says halted", s.lines[-1]["halted"] is True, s.lines[-1])
        sent = len(broker.sent)
        s.pump()
        check("nothing again within the retry pause", len(broker.sent) == sent, broker.sent)
        broker.orders = [order(603, magic=FOREIGN)]
        again(s)
        closes = [(t["symbol"], t["position"], t["type"], t["type_filling"]) for t in broker.sent[sent:]]
        check("then own positions on both symbols closed the other way", closes == [(SYMBOL, 77, 1, 2), (OTHER, 78, 0, 2)], closes)
        check("foreign tickets untouched", all(t.get("order", t.get("position")) not in (603, 79) for t in broker.sent), broker.sent)
        # The closes are still working (ticket 501): left alone, never cancelled or doubled.
        broker.orders = [order(603, magic=FOREIGN), order(501, kind=1), order(501, OTHER, kind=0)]
        sent = len(broker.sent)
        again(s)
        check("a working close is neither cancelled nor sent again", len(broker.sent) == sent, broker.sent[sent:])
        # Gone without closing the position: sent again, one pass later.
        broker.orders = [order(603, magic=FOREIGN)]
        again(s)
        check("the position may still read as before", len(broker.sent) == sent, broker.sent[sent:])
        again(s)
        check("a close gone with the position still open is sent again", [t["position"] for t in broker.sent[sent:]] == [77, 78], broker.sent[sent:])
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def test_a_failed_read_is_never_taken_as_flat():
    broker = FakeBroker()
    broker.positions = [held(77)]
    s = latched_session(broker, None)
    s.answer({"type": "halt", "id": "h-0"})
    real = broker.positions_get
    broker.positions_get = lambda symbol=None, ticket=None: None
    s.pump()
    check("nothing sent on an unknown account", broker.sent == [], broker.sent)
    check("own exposure elsewhere unknown, not empty", s.lines[-1].get("own_elsewhere_unknown") is True, s.lines[-1])
    broker.positions_get = real
    again(s)
    check("the next read sweeps", [t["position"] for t in broker.sent] == [77], broker.sent)


def test_a_position_missing_from_the_list_is_closed_once_it_is_back():
    for hidden_from, passes in ((0, 1), (0, 40), (1, 1), (1, 40)):
        broker = FakeBroker()
        broker.orders, broker.positions = [order(601)], [held(77)]
        listed, hidden = broker.positions_get, []
        broker.positions_get = lambda symbol=None, ticket=None: () if hidden else listed(symbol=symbol, ticket=ticket)
        s = latched_session(broker, None)
        s.answer({"type": "halt", "id": "h-0"})
        for at in range(hidden_from + passes):
            if at == hidden_from:
                hidden.append(True)
            again(s)
            broker.orders = []
        case = f"hidden from pass {hidden_from} for {passes}"
        check(f"the order is cancelled, nothing closed: {case}", [t["action"] for t in broker.sent] == [8], broker.sent)
        hidden.clear()
        again(s)
        closes = [t["position"] for t in broker.sent if t["action"] == 1]
        check(f"listed again, it is closed: {case}", closes == [77], broker.sent)
        broker.positions = []
        again(s)
        check(f"and once: {case}", len(broker.sent) == 2, broker.sent)


def test_exposure_that_appears_later_is_swept_and_a_second_halt_looks_at_once():
    broker = FakeBroker()
    s = latched_session(broker, None)
    s.answer({"type": "halt", "id": "h-1"})
    s.pump()
    check("flat: nothing to send", broker.sent == [], broker.sent)
    broker.orders = [order(605, OTHER)]
    again(s)
    check("an own order that shows up later is cancelled", [t.get("order") for t in broker.sent] == [605], broker.sent)
    broker.orders = []
    broker.positions = [held(80, OTHER)]
    s.kill.next_sweep_at = float("inf")
    s.answer({"type": "halt", "id": "h-2"})
    s.pump()
    check("a second halt looks at the account at once", [t.get("position") for t in broker.sent[1:]] == [80], broker.sent)


def test_no_price_means_no_close_until_one_comes():
    broker = FakeBroker()
    broker.positions = [held(77)]
    broker.tick = None
    s = latched_session(broker, None)
    s.answer({"type": "halt", "id": "h-0"})
    s.pump()
    check("no close without a price", broker.sent == [], broker.sent)
    broker.tick = ns(bid=124995.0, ask=125000.0)
    again(s)
    check("closed once a price comes", [t["position"] for t in broker.sent] == [77], broker.sent)


def test_a_close_uses_a_filling_the_symbol_allows():
    broker = FakeBroker()
    broker.positions = [held(77)]
    broker.info = ns(digits=0, filling_mode=3, trade_exemode=2)
    s = latched_session(broker, None)
    s.answer({"type": "halt", "id": "h-0"})
    s.pump()
    check("immediate-or-cancel over fill-or-kill where return is not allowed", broker.sent[0]["type_filling"] == 1, broker.sent)


def test_a_close_resting_too_long_is_cancelled_and_its_remainder_closed():
    broker = FakeBroker()
    broker.positions = [held(77, volume=2.0)]
    s = latched_session(broker, None)
    s.answer({"type": "halt", "id": "h-0"})
    s.pump()
    broker.orders = [order(501, kind=1)]  # part filled, the rest resting
    broker.positions = [held(77, volume=1.0)]
    again(s)
    check("left alone while young", len(broker.sent) == 1, broker.sent)
    for close in s.kill.closing.values():
        close.since -= kill_module.CLOSE_RESTING_S + 1
    again(s)
    check("cancelled once it rested too long", [(t["action"], t.get("order")) for t in broker.sent[1:]] == [(8, 501)], broker.sent)
    broker.orders = []
    again(s)
    again(s)
    check("the remainder closed", [(t.get("position"), t.get("volume")) for t in broker.sent[2:]] == [(77, 1.0)], broker.sent)


def test_a_frozen_order_does_not_strand_the_position():
    broker = FakeBroker()
    broker.orders = [order(601)]
    broker.positions = [held(77)]
    real = broker.order_send

    def frozen(request):
        if request["action"] == FakeBroker.TRADE_ACTION_REMOVE:
            broker.sent.append(dict(request))
            return ns(retcode=10029, comment="Order or position frozen", order=0, deal=0, volume=0.0, price=0.0)
        return real(request)

    broker.order_send = frozen
    s = latched_session(broker, None)
    s.answer({"type": "halt", "id": "h-0"})
    s.pump()
    again(s)
    check("cancel only while it may still go", [t["action"] for t in broker.sent] == [8, 8], broker.sent)
    again(s)
    check("then closed anyway, the cancel still tried", [t["action"] for t in broker.sent[2:]] == [8, 1], broker.sent)


def test_a_submit_is_refused_while_halted():
    folder = a_folder()
    try:
        broker = FakeBroker()
        s = latched_session(broker, folder)
        reply = s.answer({"type": "halt", "id": "h-1"})
        check("the halt is answered, on disk", reply["halted"] is True and reply["durable"] is True and reply["retcode"] is None, reply)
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
        broker.positions = [held(78, side=1, sl=125200.0)]

        def short_stop(request_id, sl):
            return s.answer({"type": "sltp", "id": request_id, "symbol": SYMBOL, "position": 78, "sl": sl, "tp": None, "magic": MAGIC})

        check("a short's stop moved up is refused", short_stop("s-5", "125300").get("code") == "kill.halted", broker.sent)
        check("a short's stop moved down runs", short_stop("s-6", "125100")["retcode"] == 10009, broker.sent)
        unknown_side = s.kill.refusal(broker, "sltp", {"position": 78, "sl": 125100.0}, None)
        check("an unknown side may not move a held stop", unknown_side and unknown_side.startswith("kill.halted"), unknown_side)
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def test_a_halt_and_a_submit_in_one_batch():
    broker = FakeBroker()
    s = latched_session(broker, None)
    s.read_requests = lambda: [{"type": "halt", "id": "h-1"}, submit("market")]
    s.pump()
    replies = [line for line in s.lines if line["type"] == "reply"]
    check("the halt first, in memory only without a file", replies[0]["halted"] is True and replies[0]["durable"] is False, replies)
    check("the submit after it refused", replies[1].get("code") == "kill.halted", replies)
    check("never sent", broker.sent == [], broker.sent)


def test_a_halt_whose_file_cannot_be_written_says_so():
    folder = a_folder()
    try:
        s = latched_session(FakeBroker(), folder)
        Path(s.kill.path).mkdir(parents=True)  # a folder where the file should go
        reply = s.answer({"type": "halt", "id": "h-1"})
        check("latched, but not durable", reply["halted"] is True and reply["durable"] is False, reply)
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def test_a_resume_that_cannot_remove_the_file_stays_halted():
    folder = a_folder()
    real = kill_module.os
    try:
        s = latched_session(FakeBroker(), folder)
        s.answer({"type": "halt", "id": "h-1"})
        s.pump()
        rested(s)

        def refuse(_path):
            raise PermissionError("in use")

        kill_module.os = types.SimpleNamespace(path=os.path, makedirs=os.makedirs, remove=refuse)
        reply = s.answer({"type": "resume", "id": "r-1"})
        check("still halted, and why", reply["halted"] is True and "could not be removed" in reply.get("error", ""), reply)
        check("entries still refused", s.answer(submit("market")).get("code") == "kill.halted", s.lines)
    finally:
        kill_module.os = real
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
        rested(restarted)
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
    broker.positions = [
        held(77), held(78, OTHER, side=1, volume=3.0), held(79, OTHER, magic=FOREIGN),
        held(81, "BTCUSD", volume=0.1), held(82, "BTCUSD", volume=0.205),
    ]
    broker.orders = [order(601, OTHER), order(602, "PETR4"), order(603, "PETR4", magic=FOREIGN)]
    state = latched_session(broker, None).build_state()
    check("unlatched by default", state["halted"] is False, state)
    check(
        "own exposure elsewhere, per symbol, foreign left out",
        state["own_elsewhere"] == [
            {"symbol": "BTCUSD", "net_volume": "0.305", "positions": 2, "orders": 0},
            {"symbol": "PETR4", "net_volume": "0", "positions": 0, "orders": 1},
            {"symbol": OTHER, "net_volume": "-3", "positions": 1, "orders": 1},
        ],
        state["own_elsewhere"],
    )


def another(broker, login=7654321, server="Broker-REAL"):
    """The terminal logged in to another account."""
    broker.account = ns(**{**vars(broker.account), "login": login, "server": server})


def test_a_halt_sends_nothing_on_another_account_and_says_whose_it_is():
    for name, login, server in (
        ("another login", 7654321, "Broker-DEMO"),
        ("the same login on another server", 1234567, "Broker-REAL"),
    ):
        for how in ("the same bridge", "a new bridge", "the app asks again"):
            folder = a_folder()
            try:
                case = f"{name}, {how}"
                broker = FakeBroker()
                s = latched_session(broker, folder)
                s.answer({"type": "halt", "id": "h-1", "accounts": [HERE]})
                first = broker.account
                another(broker, login, server)
                broker.positions, broker.orders = [held(77), held(78, OTHER)], [order(601)]
                if how == "a new bridge":
                    s = newer_app(broker, folder)
                if how == "the app asks again":  # as it does whenever its link returns
                    s.answer({"type": "halt", "id": "h-2", "accounts": [HERE]})
                s.pump()
                broker.orders = []
                again(s)
                check(f"nothing sent: {case}", broker.sent == [], broker.sent)
                state = s.lines[-1]
                check(f"still halted: {case}", state["halted"] is True, state)
                whose = {"login": 1234567, "server": "Broker-DEMO"}
                check(f"it names the account: {case}", state.get("halted_on") == [whose], state)
                broker.account = first
                again(s)
                closed = [t.get("position") for t in broker.sent]
                check(f"back on the first account it closes: {case}", closed[-2:] == [77, 78], closed)
            finally:
                shutil.rmtree(folder, ignore_errors=True)


def test_a_halt_closes_on_its_own_account_after_a_log_out_and_a_restart():
    folder = a_folder()
    try:
        broker = FakeBroker()
        s = latched_session(broker, folder)
        s.answer({"type": "halt", "id": "h-1"})
        account, broker.account = broker.account, None
        s.pump()
        broker.account, broker.positions = account, [held(77)]
        again(s)
        check("closed after the log-in", [t["position"] for t in broker.sent] == [77], broker.sent)
        restarted = latched_session(broker, folder)
        restarted.pump()
        check("and by a new bridge", [t["position"] for t in broker.sent] == [77, 77], broker.sent)
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def closed(broker):
    return [t.get("position") for t in broker.sent]


def test_a_halt_pressed_on_a_second_account_halts_both():
    folder = a_folder()
    try:
        broker = FakeBroker()
        broker.positions = [held(77)]
        s = latched_session(broker, folder)
        s.answer({"type": "halt", "id": "h-1", "accounts": [HERE]})
        first = broker.account
        another(broker)
        s.pump()
        check("nothing before the press", broker.sent == [], broker.sent)
        s.answer({"type": "halt", "id": "h-2", "accounts": [HERE, THERE]})
        s.pump()
        check("closed on the second", closed(broker) == [77], broker.sent)
        check("both are named", s.lines[-1]["halted_on"] == [HERE, THERE], s.lines[-1])
        broker.account = first
        restarted = latched_session(broker, folder)
        restarted.pump()
        check("and on the first, after a restart", closed(broker) == [77, 77], broker.sent)
        check("entries refused", restarted.answer(submit("market")).get("code") == "kill.halted", broker.sent)
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def test_a_file_that_names_no_account_sends_nothing_until_the_halt_is_pressed_again():
    for text in ("halted\n", "", "halted\n[{", 'halted\n{"login": 1234567}\n', 'halted\n[{"login": "1234567", "server": "Broker-DEMO"}]\n',
                 'halted\n[{"login": true, "server": "S"}, {"login": -7, "server": "S"}]\n'):
        folder = a_folder()
        try:
            broker = FakeBroker()
            broker.positions = [held(77)]
            s = newer_app(broker, folder)
            Path(s.kill.path).parent.mkdir(parents=True)
            Path(s.kill.path).write_text(text)
            s.pump()
            s.answer({"type": "halt", "id": "h-2", "accounts": []})  # the app holds it, and knows none
            again(s)
            check(f"nothing sent: {text!r}", broker.sent == [], broker.sent)
            check(f"halted on no known account: {text!r}", s.lines[-1]["halted"] is True and s.lines[-1]["halted_on"] == [], s.lines[-1])
            check(f"entries refused: {text!r}", s.answer(submit("market")).get("code") == "kill.halted", broker.sent)
            s.answer({"type": "halt", "id": "h-3", "accounts": [HERE]})
            s.pump()
            check(f"pressed again, it closes: {text!r}", closed(broker) == [77], broker.sent)
        finally:
            shutil.rmtree(folder, ignore_errors=True)


def test_an_older_app_that_halts_while_nobody_is_logged_in_means_the_first_to_log_in():
    folder = a_folder()
    try:
        broker = FakeBroker()
        broker.positions = [held(77)]
        account, broker.account = broker.account, None
        s = latched_session(broker, folder)
        s.answer({"type": "halt", "id": "h-1"})
        s.pump()
        check("nothing sent while logged out", broker.sent == [], broker.sent)
        restarted = latched_session(broker, folder)
        broker.account = account
        again(s)
        check("closed on the first account", closed(broker) == [77], broker.sent)
        another(broker)
        s.kill.app_left()
        again(s)
        check("and on no other once the app is gone", closed(broker) == [77], broker.sent)
        restarted.pump()
        check("the file names it since", restarted.lines[-1]["halted_on"] == [HERE_DEMO], restarted.lines[-1])
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def older_app(broker, folder):
    """A session with a quantick from before halts named accounts."""
    s = latched_session(broker, folder)
    s.answer({"type": "watch", "id": "w-1", "symbol": SYMBOL})
    return s


def newer_app(broker, folder):
    s = latched_session(broker, folder)
    s.answer({"type": "watch", "id": "w-1", "symbol": SYMBOL, "halts_by_account": True})
    return s


def test_a_halt_pressed_in_any_app_closes_on_the_account_logged_in():
    files = (None, "halted\n", f"halted\n{json.dumps([HERE])}\n", f"halted\n{json.dumps([THERE])}\n")
    for app, named in ((older_app, {}), (newer_app, {"accounts": [THERE]})):
        for text in files:
            folder = a_folder()
            try:
                case = f"{app.__name__}, {text!r}"
                broker = FakeBroker()
                another(broker)
                broker.positions = [held(77)]
                if text is not None:
                    (Path(folder) / "state").mkdir()
                    (Path(folder) / "state" / "kill-switch.halt").write_text(text)
                s = app(broker, folder)
                s.answer({"type": "halt", "id": "h-1", **named})
                again(s)
                check(f"closed: {case}", closed(broker) == [77], broker.sent)
                check(f"and said to be halted: {case}", s.lines[-1]["halted"] is True, s.lines[-1])
                s.kill.app_left()
                broker.positions = [held(78, OTHER)]
                again(s)
                check(f"and with the app gone: {case}", closed(broker) == [77, 78], broker.sent)
            finally:
                shutil.rmtree(folder, ignore_errors=True)


def test_a_file_without_an_account_closes_only_for_an_older_app_that_is_connected():
    for app, closes in ((older_app, [77]), (newer_app, [])):
        folder = a_folder()
        try:
            broker = FakeBroker()
            broker.positions = [held(77)]
            (Path(folder) / "state").mkdir()
            (Path(folder) / "state" / "kill-switch.halt").write_text("halted\n")
            alone = latched_session(broker, folder)
            alone.pump()
            check("no app: nothing sent", broker.sent == [], broker.sent)
            s = app(broker, folder)
            s.pump()
            check(f"{app.__name__}", closed(broker) == closes, broker.sent)
            s.kill.app_left()
            again(s)
            check(f"{app.__name__} gone: nothing more", closed(broker) == closes, broker.sent)
        finally:
            shutil.rmtree(folder, ignore_errors=True)


def test_an_older_app_on_another_account_gets_no_sweep_and_waits_for_none_until_it_halts():
    folder = a_folder()
    try:
        broker = FakeBroker()
        newer_app(broker, folder).answer({"type": "halt", "id": "h-1", "accounts": [HERE]})
        first = broker.account
        another(broker)
        broker.positions = [held(77)]
        s = older_app(broker, folder)
        s.pump()
        check("nothing sent", broker.sent == [], broker.sent)
        check("not told: its exits would wait for a sweep", s.lines[-1]["halted"] is False, s.lines[-1])
        there, broker.account = broker.account, None
        s.pump()
        check("nor while logged out", s.lines[-1]["halted"] is False, s.lines[-1])
        broker.account = there
        refused = s.answer(submit("market"))
        check("an entry is refused in words, without the code that latches it", "kill switch" in refused["error"] and "code" not in refused, refused)
        broker.account = first
        again(s)
        check("told and closed on the first account", s.lines[-1]["halted"] is True and closed(broker) == [77], broker.sent)
        s.answer({"type": "halt", "id": "h-2"})
        another(broker)
        broker.positions = [held(78)]
        again(s)
        check("once it halted, any account is swept, as before", closed(broker) == [77, 78], broker.sent)
        check("and told", s.lines[-1]["halted"] is True, s.lines[-1])
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def test_an_older_app_is_not_told_of_another_accounts_halt_before_it_says_what_it_is():
    folder = a_folder()
    try:
        broker = FakeBroker()
        newer_app(broker, folder).answer({"type": "halt", "id": "h-1", "accounts": [HERE]})
        another(broker)
        s = latched_session(broker, folder)
        s.pump()  # the state right after the hello, no request read yet
        check("not told", s.lines[-1]["halted"] is False, s.lines[-1])
        s.answer({"type": "watch", "id": "w-1", "symbol": SYMBOL})
        s.pump()
        check("nor after its watch", s.lines[-1]["halted"] is False, s.lines[-1])
        s.answer({"type": "watch", "id": "w-2", "symbol": SYMBOL, "halts_by_account": True})
        s.pump()
        check("a newer one is", s.lines[-1]["halted"] is True, s.lines[-1])
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def test_an_older_app_that_halts_logged_out_beside_a_named_account_halts_the_next_too():
    for app_stays in (True, False):
        folder = a_folder()
        try:
            broker = FakeBroker()
            newer_app(broker, folder).answer({"type": "halt", "id": "h-1", "accounts": [HERE]})
            another(broker)
            broker.positions = [held(77)]
            there, broker.account = broker.account, None
            s = older_app(broker, folder)
            s.answer({"type": "halt", "id": "h-2"})
            s.pump()
            if not app_stays:
                s.kill.app_left()
            broker.account = there
            again(s)
            check(f"closed, app stays: {app_stays}", closed(broker) == [77], broker.sent)
            restarted = latched_session(broker, folder)
            restarted.pump()
            check("and written", restarted.lines[-1]["halted_on"] == [HERE, {**THERE, "trade_mode": "demo"}], restarted.lines[-1])
        finally:
            shutil.rmtree(folder, ignore_errors=True)


def test_an_account_that_changes_while_the_lists_are_read_is_not_swept():
    broker = FakeBroker()
    s = latched_session(broker, None)
    s.answer({"type": "halt", "id": "h-1", "accounts": [HERE]})
    first = broker.account
    another(broker)
    broker.positions = [held(77)]
    real = broker.positions_get

    def switches(symbol=None, ticket=None):
        broker.account = first
        return real(symbol=symbol, ticket=ticket)

    broker.positions_get = switches
    s.kill.sweep(broker)
    check("the other account's list is not sent here", broker.sent == [], broker.sent)
    s.kill.next_sweep_at = 0.0
    s.kill.sweep(broker)
    check("the next look closes", closed(broker) == [77], broker.sent)


def after_sends(broker, count, account):
    """The terminal answers `account` once `count` more requests were sent."""
    real, first, sent = broker.order_send, broker.account, len(broker.sent)

    def counted(request):
        result = real(request)
        if len(broker.sent) == sent + count:
            broker.account = account
        return result

    broker.order_send = counted
    return first


def a_halted_book(orders):
    broker = FakeBroker()
    broker.orders = [order(601 + n) for n in range(orders)]
    broker.positions = [held(77), held(78, OTHER)]
    s = latched_session(broker, None)
    s.answer({"type": "halt", "id": "h-1", "accounts": [HERE]})
    return broker, s


def carried_out(broker):
    """Everything sent so far has left the lists."""
    broker.orders = [o for o in broker.orders if o.ticket not in what(broker)]
    broker.positions = [p for p in broker.positions if p.ticket not in what(broker)]


def what(broker):
    return [t.get("position", t.get("order")) for t in broker.sent]


def test_a_bridge_killed_between_two_closes_is_finished_by_the_next_one():
    folder = a_folder()
    try:
        broker = FakeBroker()
        broker.positions = [held(77), held(78, OTHER)]
        s = latched_session(broker, folder)
        s.answer({"type": "halt", "id": "h-1", "accounts": [HERE]})
        real = broker.order_send

        def dies(request):
            real(request)
            raise KeyboardInterrupt

        broker.order_send = dies
        try:
            s.pump()
        except KeyboardInterrupt:
            pass
        check("killed after the first", closed(broker) == [77], broker.sent)
        broker.order_send, broker.positions = real, [held(78, OTHER)]
        latched_session(broker, folder).pump()
        check("the next bridge sends the rest", closed(broker) == [77, 78], broker.sent)
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def test_an_account_that_changes_between_two_sends_gets_none_of_the_rest():
    for name, login, server in (("login", 7654321, "Broker-DEMO"), ("server", 1234567, "Broker-REAL")):
        for orders, first_sent, rest in ((2, [601], [602, 78, 77]), (0, [77], [78])):
            broker, s = a_halted_book(orders)
            first = broker.account
            another(broker, login, server)
            there, broker.account = broker.account, first
            after_sends(broker, 1, there)
            s.pump()
            again(s)
            again(s)
            check(f"nothing after the change: {name}", what(broker) == first_sent, broker.sent)
            check("still halted", s.lines[-1]["halted"] is True, s.lines[-1])
            broker.account = first
            for _ in range(3):
                carried_out(broker)
                again(s)
            check(f"back on its own it finishes: {name}", what(broker) == first_sent + rest, broker.sent)


def test_an_account_not_read_between_two_sends_pauses_the_sweep():
    for passes in (0, 1, 5):
        for orders, first_sent, rest in ((2, [601], [602, 78, 77]), (0, [77], [78])):
            broker, s = a_halted_book(orders)
            first = after_sends(broker, 1, None)
            s.pump()
            for _ in range(passes):
                again(s)
            check("nothing on a guess", what(broker) == first_sent, broker.sent)
            broker.account = first
            for _ in range(3):
                carried_out(broker)
                again(s)
            check(f"the rest goes by itself after {passes}", what(broker) == first_sent + rest, broker.sent)


def test_a_close_sent_just_before_a_pause_is_not_sent_twice():
    answers = {
        "accepted and working": ns(retcode=10008, comment="placed", order=501, deal=0, volume=0.0, price=0.0),
        "accepted without a ticket": ns(retcode=10009, comment="done", order=0, deal=0, volume=0.0, price=0.0),
        "timed out": ns(retcode=10012, comment="timeout", order=0, deal=0, volume=0.0, price=0.0),
        "no answer": None,
    }
    for code in kill_module.UNCLEAR:
        answers[f"{code}, its order not listed"] = ns(retcode=code, comment="", order=501, deal=0, volume=0.0, price=0.0)
    for name, answer in answers.items():
        broker, s = a_halted_book(0)
        broker.result = answer
        first = after_sends(broker, 1, None)
        s.pump()
        broker.account = first
        broker.orders = [order(501, kind=1)] if answer is not None and answer.order and "not listed" not in name else []
        again(s)
        again(s)
        check(f"77 once: {name}", what(broker) == [77, 78], broker.sent)
        if name == "no answer" or "not listed" in name:
            for close in s.kill.closing.values():
                close.since -= kill_module.UNSEEN_FIRST_S + 1
            again(s)
            check("again once it is known to be open still", what(broker)[2:] == [77, 78], broker.sent)


def swept_for(seconds, broker, each=lambda second: None):
    """A halt swept once a second for `seconds`, `each` told the second first:
    what was sent, each with its second."""
    real, clock = kill_module.time, [1_000.0]
    kill_module.time = ns(monotonic=lambda: clock[0])
    try:
        s = latched_session(broker, None)
        s.answer({"type": "halt", "id": "h-1", "accounts": [HERE]})
        out = []
        for second in range(seconds):
            clock[0], before = 1_000.0 + 1.01 * second, len(broker.sent)
            each(second)
            s.kill.sweep(broker)
            out += [(second, sent) for sent in broker.sent[before:]]
        return out
    finally:
        kill_module.time = real


def unticketed(retcode=10009):
    return ns(retcode=retcode, comment="", order=0, deal=0, volume=0.0, price=0.0)


def test_the_sweeps_own_listed_close_without_a_ticket_is_left_to_fill():
    named = {"position_id": 77, "comment": ""}
    identified = {"position_id": 9077, "comment": ""}
    in_words = {"position_id": 0, "comment": "quantick kill switch"}
    for name, marks in (("by the position", named), ("by its identifier", identified), ("by its words", in_words)):
        broker = FakeBroker()
        broker.result = unticketed()
        broker.positions = [ns(**vars(held(77)), identifier=9077)]

        def fills_late(second):
            broker.orders = [ns(**{**vars(order(900, kind=1)), **marks})] if second in (1, 2) else []
            if second == 3:
                broker.positions = []

        sent = swept_for(10, broker, fills_late)
        check(f"one close and no cancel: {name}", [(at, t["action"]) for at, t in sent] == [(0, 1)], sent)


def test_an_order_that_is_not_the_sweeps_close_is_still_cancelled():
    ours = {"position_id": 0, "comment": "quantick kill switch"}
    for name, other in {
        "an entry": ns(**vars(order(900, kind=2)), **ours),
        "a market order the position's way": ns(**vars(order(900, kind=0)), **ours),
        "of another position": ns(**vars(order(900, kind=1)), position_id=5, comment=""),
        "of another symbol": ns(**vars(order(900, OTHER, kind=1)), **ours),
        "unnamed": order(900, kind=1),
    }.items():
        broker = FakeBroker()
        broker.result = unticketed()
        broker.positions = [held(77)]

        def listed(second):
            broker.orders = [other] if second == 1 else []

        sent = swept_for(2, broker, listed)
        check(f"cancelled: {name}", [(t["action"], t.get("order")) for _, t in sent] == [(1, None), (8, 900)], sent)


def test_an_order_placed_by_hand_is_never_the_sweeps_close_whatever_it_says():
    broker = FakeBroker()
    broker.result = unticketed()
    broker.positions = [held(77)]
    broker.orders = [ns(**vars(order(900, magic=0, kind=1)), position_id=77, comment="quantick kill switch")]
    s = latched_session(broker, None)
    s.answer({"type": "halt", "id": "h-1", "accounts": [HERE]})
    s.kill.sweep(broker)
    again(s)
    check("not taken for it", [c.order for c in s.kill.closing.values()] == [0], s.kill.closing)
    check("nor touched", [t["action"] for t in broker.sent] == [1], broker.sent)


class SlowNetting(FakeBroker):
    """An account of one position per symbol whose closes are never listed and
    fill `delay` seconds after they were sent, whatever is open by then."""

    def __init__(self, delay):
        super().__init__()
        self.delay, self.second, self.net, self.due = delay, 0, 2.0, []
        self.show()

    def show(self):
        ticket, side = (77, 0) if self.net > 0 else (78, 1)
        self.positions = [held(ticket, side=side, volume=abs(self.net))] if self.net else []

    def tell(self, second):
        self.second = second
        for at, volume in [d for d in self.due if d[0] <= second]:
            self.due.remove((at, volume))
            self.net += volume
        self.show()

    def order_send(self, request):
        volume = request["volume"] if request["type"] == 0 else -request["volume"]
        self.due.append((self.second + self.delay, volume))
        return super().order_send(request)


def test_a_position_turned_by_a_late_fill_is_not_closed_again_at_once():
    for delay, sends in ((1, [(0, 77)]), (4, [(0, 77)]), (5.5, [(0, 77)]), (8, [(0, 77), (6, 77), (26, 78)])):
        broker = SlowNetting(delay)
        sent = swept_for(60, broker, broker.tell)
        check(f"filled after {delay} s: what was sent", [(at, t["position"]) for at, t in sent] == sends, sent)
        check(f"filled after {delay} s: in all, and flat", sum(t["volume"] for _, t in sent) == 2.0 * len(sends) and broker.net == 0, (sent, broker.net))


def pressed(broker, presses, seconds=40):
    """Half a second at a time: `presses` are requests by the half second they
    arrive in, each pass answers them, then sweeps. The replies by request id."""
    real, clock = kill_module.time, [1_000.0]
    kill_module.time = ns(monotonic=lambda: clock[0])
    try:
        s = latched_session(broker, None)
        replies = {}
        for half in range(seconds * 2):
            clock[0] = 1_000.0 + 0.5 * half
            broker.tell(half / 2)
            for request in presses.get(half, []):
                replies[request["id"]] = s.answer(request)
            s.kill.sweep(broker)
        return replies
    finally:
        kill_module.time = real


def told(broker, at):
    """The seconds in which something was sent."""
    real = broker.order_send
    broker.order_send = lambda trade: at.append((broker.second, trade["position"])) or real(trade)
    return broker


HALT = {"type": "halt", "id": "h", "accounts": [HERE]}


def a_close(name="c", volume="2"):
    return {"type": "close", "id": name, "position": 77, "volume": volume, "deviation": 10, "magic": MAGIC, "account": HERE, "exit": True}


def test_quantick_and_the_sweep_never_close_the_same_position_twice():
    for name, presses in (
        ("the halt, then the close", {0: [HALT], 1: [a_close()]}),
        ("the close, then the halt, in one pass", {0: [a_close(), HALT]}),
        ("the close, then the halt", {0: [a_close()], 1: [HALT]}),
        ("the halt, a close, and the lock's", {0: [HALT], 1: [a_close()], 2: [a_close("d")]}),
    ):
        for delay in (0.5, 1, 1.5, 2, 2.5):
            broker = SlowNetting(delay)
            replies = pressed(broker, presses)
            sent = [t["volume"] for t in broker.sent]
            check(f"{name}, filled after {delay} s: closed once", sent == [2.0] and broker.net == 0, (sent, broker.net))
            if broker.sent[0]["comment"] == kill_module.COMMENT and delay > 1:
                check("the refusal says so", replies["c"].get("code") == "kill.halted" and "not executed" in replies["c"]["error"], replies["c"])


RESUME = {"type": "resume", "id": "r"}


def test_a_close_on_its_way_is_remembered_across_a_resume_and_repeated_halts():
    again_at = lambda *halves: {half: [{**HALT, "id": f"h-{half}"}] for half in halves}  # noqa: E731
    for name, presses in (
        ("halt, resume, halt", {0: [HALT], 1: [RESUME], **again_at(2)}),
        ("all in one pass", {0: [HALT], 1: [RESUME, {**HALT, "id": "h-2"}]}),
        ("twice", {0: [HALT], 1: [RESUME, {**HALT, "id": "h-2"}], 2: [RESUME, {**HALT, "id": "h-3"}]}),
        ("a halt every half second", again_at(*range(8))),
        ("a close, a halt, a resume, a halt", {0: [a_close(), HALT], 1: [RESUME], **again_at(2)}),
    ):
        # Off the list, a fill shows within a second: later, one is sent again.
        for delay, listed in ((0.5, ()), (1.5, ()), (2.5, ()), (1.0, (0.5,)), (1.5, (0.5, 1.0)), (2.0, (0.5, 1.0, 1.5))):
            broker = SlowNetting(delay)
            real = broker.tell

            def tell(second, broker=broker, real=real, listed=listed):
                real(second)
                broker.orders = [order(501, kind=1)] if second in listed and broker.net else []

            broker.tell = tell
            replies = pressed(broker, presses)
            sent = [t.get("volume") for t in broker.sent]
            check(f"{name}, filled after {delay} s, listed at {listed}: closed once", sent == [2.0] and broker.net == 0, (broker.sent, replies))


def test_a_resume_is_refused_until_nothing_is_open_and_none_may_still_open():
    def late_entry(broker):
        # Off the list at 6 s; its fill shows half a second later.
        broker.orders = [order(601)] if broker.second < 6 else []
        if broker.second == 6.5:
            broker.net = 2.0
            broker.show()

    for name, delay, each, cleared in (
        # The first look after the fill, and 12 s from there.
        ("filled after 1 s", 1, None, 13.5),
        ("filled after 5 s", 5, None, 17.5),
        ("never", 99, None, None),
        ("an entry that fills late", 0.5, late_entry, 20.5),
    ):
        broker = SlowNetting(delay)
        real = broker.tell

        def tell(second, broker=broker, real=real, each=each):
            real(second)
            if each:
                each(broker)

        broker.tell = tell
        broker.order_send = lambda trade, broker=broker, send=broker.order_send: send(trade) if trade["action"] == 1 else ns(
            retcode=10013, comment="", order=0, deal=0, volume=0.0, price=0.0)
        replies = pressed(broker, {0: [HALT], **{half: [{**RESUME, "id": f"r-{half}"}] for half in range(1, 60)}}, 30)
        freed = next((half / 2 for half in range(1, 60) if not replies[f"r-{half}"]["halted"]), None)
        check(f"{name}: freed at {cleared}", freed == cleared and not broker.net or freed is None and broker.net, (freed, broker.net))
        early = [replies[f"r-{half}"] for half in range(1, 60) if freed is None or half / 2 < freed]
        check(f"{name}: refused with the reason before", all(r["retcode"] is None and "still" in r["error"] for r in early), early)


def test_a_refused_resume_says_what_is_in_the_way():
    folder = a_folder()
    broker = FakeBroker()
    login = broker.account
    refuses = ns(retcode=10018, comment="closed", order=0, deal=0, volume=0.0, price=0.0)
    s = latched_session(broker, folder)
    s.answer({**HALT, "accounts": [HERE, THERE]})
    tries = []

    def resumed(error):
        tries.append(error)
        return s.answer({"type": "resume", "id": f"r-{len(tries)}"})

    def refused(name, error):
        reply = resumed(error)
        check(f"{name}: refused, still halted", reply["halted"] is True and s.kill.latched and Path(s.kill.path).exists(), reply)
        check(f"{name}: says so", reply["retcode"] is None and error in reply.get("error", ""), reply)

    try:
        broker.result, broker.positions = refuses, [held(77, OTHER)]
        again(s)
        refused("a position on another symbol the broker does not close", f"still open at the broker: 1 position(s), 0 order(s) on {OTHER}")
        broker.positions, broker.orders = [], [order(601)]
        again(s)
        refused("a resting order", "0 position(s), 1 order(s)")
        broker.positions, broker.orders = [held(80, magic=FOREIGN)], [order(602, magic=0)]
        refused("just gone", "may still fill")
        again(s)
        rested(s)
        def busy(*_args, **_named):
            raise PermissionError("in use")

        kill_module.open = busy
        refused("a halt file that cannot be read", "the halt file cannot be read")
        del kill_module.open
        real, broker.positions_get = broker.positions_get, lambda **_: None
        refused("lists that cannot be read", "cannot be read")
        broker.positions_get = lambda **_: another(broker) or ()
        refused("another account by the time they were read", "cannot be read")
        broker.positions_get, broker.account = real, None
        refused("nobody logged in", "cannot be read")
        broker.account = login
        refused("an account halted and not seen since", "account 7654321 at Broker-REAL was not seen flat for 12 seconds")
        another(broker)
        refused("the other account, right after its login", "may still fill")
        again(s)
        rested(s)
        added = latched_session(broker, folder)
        added.kill.halt(broker, [{"login": 5, "server": "Third"}])
        refused("an account another bridge halted in the same file", "account 5 at Third was not seen flat")
        broker.account = ns(**{**vars(login), "login": 5, "server": "Third"})
        again(s)
        rested(s)
        reply = resumed(None)
        check("all flat, another program's own left alone: resumed", reply["halted"] is False and "error" not in reply and not Path(s.kill.path).exists(), reply)
        s.answer({**HALT, "id": "h-2"})
        refused("halted again: what was seen before counts no more", "may still fill")
    finally:
        kill_module.__dict__.pop("open", None)
        shutil.rmtree(folder, ignore_errors=True)


def test_the_wait_starts_again_after_a_while_without_a_look():
    broker = SlowNetting(0.5)
    login, tell = broker.account, broker.tell

    def away(second):
        tell(second)
        broker.account = None if 5 <= second < 15 else login

    broker.tell = away
    replies = pressed(broker, {0: [HALT], **{half: [{**RESUME, "id": f"r-{half}"}] for half in range(1, 60)}}, 30)
    freed = next(half / 2 for half in range(1, 60) if not replies[f"r-{half}"]["halted"])
    check("12 s from the first look after it", freed == 27.5, freed)


def test_a_slow_terminal_does_not_keep_the_wait_from_ending():
    broker = FakeBroker()
    broker.positions = []
    s = latched_session(broker, None)
    clock, real = [1000.0], kill_module.time
    kill_module.time = types.SimpleNamespace(monotonic=lambda: clock[0])
    try:
        s.kill.halt(broker, None)
        for _ in range(4):
            s.kill.sweep(broker)
            clock[0] += 5.0
        why = s.kill.unfinished(broker)
        check("looks 5 s apart are looks in a row", why is None, why)
        broker.positions = [held(77, OTHER), held(78, SYMBOL, magic=FOREIGN)]
        why = s.kill.unfinished(broker)
        check("what is open is named", why == f"still open at the broker: 1 position(s), 0 order(s) on {OTHER}", why)
        s.kill.older_halt, s.kill.accounts = False, [THERE]
        why = s.kill.unfinished(broker)
        check("and that it is not closed on this account", why is not None and "not for this account" in why, why)
    finally:
        kill_module.time = real


def test_a_close_is_waited_for_as_long_after_a_resume_as_before():
    """Whatever let the resume through."""
    at = []
    broker = told(SlowNetting(5.5), at)
    tell = broker.tell
    broker.tell = lambda second: (setattr(broker, "net", broker.net + 1.0) if second == 4.5 else None, tell(second))
    checked, kill_module.KillSwitch.unfinished = kill_module.KillSwitch.unfinished, lambda *_: None
    try:
        pressed(broker, {0: [HALT], 8: [RESUME], 10: [{**HALT, "id": "h-2"}]}, 9)
    finally:
        kill_module.KillSwitch.unfinished = checked
    check("no second close beside the first", at[:1] == [(0, 77)] and all(second > 5.5 for second, _ in at[1:]) and broker.net == 1.0, (at, broker.net))


def test_a_second_halt_waits_for_no_close_that_is_over():
    at = []
    broker = told(SlowNetting(0.5), at)
    # Flat at 0.5; a new position is opened by 15.0.
    tell = broker.tell
    broker.tell = lambda second: tell(second) if second != 15.0 else (setattr(broker, "net", -2.0), tell(second))
    replies = pressed(broker, {0: [HALT], 28: [RESUME], 30: [{**HALT, "id": "h-2"}]})
    check("a new position is closed at once", at == [(0, 77), (15.0, 78)] and broker.net == 0 and not replies["r"]["halted"], (at, replies))

    at = []
    broker = told(SlowNetting(99), at)
    pressed(broker, {0: [HALT], 1: [RESUME], 6: [{**HALT, "id": "h-2"}]}, seconds=7)
    check("one that never filled is over after 6 s", at == [(0, 77), (6.0, 77)], at)

    at = []
    broker = told(SlowNetting(0.5), at)
    real = broker.order_send
    broker.order_send = lambda trade: real(trade) and ns(retcode=10018, comment="", order=0, deal=0, volume=0.0, price=0.0)
    broker.tell = lambda second: broker.due.clear() or setattr(broker, "second", second)
    pressed(broker, {0: [HALT], 1: [RESUME], 2: [{**HALT, "id": "h-2"}]}, seconds=3)
    check("a sure refusal holds nothing back", at == [(0, 77), (1.0, 77), (2.0, 77)], at)


def test_an_order_still_listed_after_its_cancel_was_taken_does_not_hold_the_close_for_good():
    for taken in ([True] * 99, [True, False] * 50):
        broker = SlowNetting(0.5)
        broker.orders, cancels, closes = [order(601)], [], []
        answers, real = iter(taken), broker.order_send

        def order_send(trade, broker=broker, real=real, answers=answers, cancels=cancels, closes=closes):
            if trade["action"] != kill_module.const(broker, "TRADE_ACTION_REMOVE", 8):
                closes.append(broker.second)
                return real(trade)
            cancels.append(broker.second)
            return ns(retcode=10009 if next(answers) else 10013, comment="", order=0, deal=0, volume=0.0, price=0.0)

        broker.order_send = order_send
        # Pressed again and again, that is no reason to be faster.
        pressed(broker, {half: [{**HALT, "id": f"h-{half}"}] for half in range(4)}, seconds=8)
        check("cancelled again every second", len(cancels) >= 7, cancels)
        check("closed once, 3 s after the first", closes == [3.0] or closes == [3.5], closes)


class Resting(SlowNetting):
    """Closes rest listed until they fill, `delay` seconds each in turn; a
    cancel is answered done and changes nothing, or, with `cancels`, takes the
    close away that many seconds later, unless it filled first."""

    def __init__(self, *delays, cancels=None):
        super().__init__(0)
        self.delays, self.next, self.taken = list(delays), 500, []
        self.cancels, self.ends = cancels, []

    def tell(self, second):
        for at, line in [end for end in self.ends if end[0] <= second]:
            self.ends.remove((at, line))
            if line in self.orders and line.until > at:
                self.orders.remove(line)
                self.due.remove(line.fill)
        super().tell(second)
        self.orders = [o for o in self.orders if o.until > second]

    def order_send(self, trade):
        if trade["action"] == 1:
            self.delay = self.delays.pop(0) if self.delays else 0.5
            self.next += 1
            self.taken.append((self.second, trade["volume"]))
            super().order_send(trade)
            line = order(self.next, kind=trade["type"])
            line.until, line.fill, line.comment, line.volume_current = self.second + self.delay, self.due[-1], trade.get("comment", ""), trade["volume"]
            self.orders = [*self.orders, line]
        elif self.cancels is not None:
            self.ends += [(self.second + self.cancels, o) for o in self.orders if o.ticket == trade["order"]]
        return ns(retcode=10009, comment="", order=self.next, deal=0, volume=0.0, price=0.0)


def test_a_close_that_rests_and_is_not_known_any_more_still_holds_the_next():
    broker = Resting(12)
    pressed(broker, {0: [a_close()], 8: [HALT]})
    check("pressed, halted after 4 s: closed once", broker.taken == [(0, 2.0)] and broker.net == 0, broker.taken)
    broker = Resting(12, 1)
    pressed(broker, {0: [a_close("c", "1"), a_close("d", "1")], 1: [HALT]})
    check("closed in two parts, then halted: no third", broker.taken == [(0, 1.0), (0, 1.0)] and broker.net == 0, broker.taken)


def test_a_listed_close_that_is_only_slow_gets_to_fill_and_a_stuck_one_is_replaced():
    never = 999
    for name, delays, taken, slowly in (
        ("3 s", [3] * 9, [0], [0]),
        ("8 s", [8] * 9, [0, 6, 15], [0, 8]),
        ("15 s", [15] * 9, [0, 6, 15, 30], [0, 8, 19]),
        ("30 s", [30] * 9, [0, 6, 15, 30, 57], [0, 8, 19, 36, 65]),
        ("the first is stuck", [never, 1], [0, 6], [0, 8]),
        ("three are stuck", [never] * 3 + [1], [0, 6, 15, 30], [0, 8, 19, 36]),
        ("all are stuck: from 48 s on the wait grows no more", [never] * 9, [0, 6, 15, 30, 57, 108, 159], [0, 8, 19, 36, 65, 118]),
    ):
        for cancels, expected in ((0, taken), (2.5, slowly)):
            broker = Resting(*delays, cancels=cancels)
            pressed(broker, {0: [HALT]}, 165)
            check(f"{name}, a cancel takes {cancels} s: when each close goes", [at for at, _ in broker.taken] == expected, broker.taken)
            check(f"{name}, a cancel takes {cancels} s: never turned", broker.net == (2.0 if delays[-1] == never else 0), broker.net)


def test_the_longer_wait_ends_with_the_position_and_not_with_a_refusal():
    broker = Resting(999, 999, 1, 999, 1, cancels=0)
    tell = broker.tell
    broker.tell = lambda second: (setattr(broker, "net", 2.0) if second == 30 else None, tell(second))
    pressed(broker, {0: [HALT]}, 60)
    gaps = [b[0] - a[0] for a, b in zip(broker.taken, broker.taken[1:])]
    check("a new position's first close waits 3 s again", len(gaps) == 4 and gaps[3] == gaps[0] and broker.net == 0, broker.taken)
    broker, refused = Resting(999, 999, 999, cancels=0), []
    real = broker.order_send

    def order_send(trade):
        if trade["action"] == 1 and len(broker.taken) == 1 and not refused:
            refused.append(broker.second)
            return ns(retcode=10018, comment="closed", order=0, deal=0, volume=0.0, price=0.0)
        return real(trade)

    broker.order_send = order_send
    pressed(broker, {0: [HALT]}, 30)
    check("a refusal between two closes shortens no wait", len(broker.taken) == 3 and broker.taken[2][0] - broker.taken[1][0] >= 6 + 3, broker.taken)


def test_a_close_beside_a_listed_one_is_refused_until_that_is_gone():
    for half in (2, 8, 9, 14, 30):
        broker = Resting(999, 8, cancels=2.5)
        replies = pressed(broker, {0: [HALT], half: [a_close()]})
        check(f"asked for after {half / 2} s", replies["c"].get("code") == "kill.halted" and broker.net == 0 and len(broker.taken) == 2, (replies["c"], broker.taken))


def test_a_listed_close_for_more_than_is_open_is_cancelled_at_once():
    broker, nets = Resting(999, 8, 1, cancels=0), []
    tell = broker.tell

    def an_opposite_entry_fills_late(second):
        broker.net -= 1.0 if second == 11.5 else 0
        tell(second)
        nets.append(broker.net)

    broker.tell = an_opposite_entry_fills_late
    pressed(broker, {0: [HALT]})
    check("what is left is closed, and never more", min(nets) == 0 == nets[-1] and broker.taken == [(0, 2.0), (6, 2.0), (14, 1.0)], (broker.taken, nets))


def test_which_listed_closes_count_as_too_much():
    words = {"position_id": 0, "comment": kill_module.COMMENT}
    named = {"position_id": 77, "comment": ""}
    for name, hedges, marks, cancelled in (
        ("two that name nobody, netting", 0, words, [500, 501]),
        ("two that name it, netting", 0, named, [500, 501]),
        ("one for each of two positions that name nobody, hedging", 2, words, []),
    ):
        broker = FakeBroker()
        broker.account.margin_mode = hedges
        broker.positions = [held(77), held(78)][: 2 if hedges else 1]
        broker.orders = [ns(**{**vars(order(ticket, kind=1)), "volume_current": 2.0}, **marks) for ticket in (500, 501)]
        s = latched_session(broker, None)
        book = kill_module.book_of(broker)
        for ticket, position in zip((500, 501), broker.positions):
            shape = kill_module.shape_of(position)
            s.kill.closing[kill_module.close_key(book, position)] = kill_module.Close(ticket, shape, kill_module.time.monotonic(), position=int(position.ticket))
        s.answer(HALT)
        s.kill.sweep(broker)
        check(name, [t.get("order") for t in broker.sent] == cancelled, broker.sent)


def test_on_a_hedging_account_a_listed_close_is_not_taken_for_another_positions():
    broker = FakeBroker()
    broker.account.margin_mode = 2
    broker.positions = [held(77, volume=4.0), held(78, volume=2.0)]
    real, line = broker.order_send, ns(**vars(order(577, kind=1)), position_id=0, comment=kill_module.COMMENT)
    broker.order_send = lambda trade: real(trade) and ns(retcode=10009, comment="", order=500 + trade.get("position", 0), deal=0, volume=0.0, price=0.0)
    line.volume_current = 4.0
    sent = swept_for(8, broker, lambda second: setattr(broker, "orders", [line] if 0 < second < 4 else []))
    check("the one not listed waits its 6 s", [at for at, t in sent if t.get("position") == 78] == [0, 6], sent)


def test_the_next_bridge_waits_for_a_close_the_last_one_left_listed():
    """The last one ends in the second in which the close is off the list and
    the position does not show its fill yet, or while it is still listed."""
    leftover = sys.modules["quantick_bridge_leftover"]
    for name, ends, fills in (("just filled", 28.0, 27.5), ("still listed", 27.5, 29.0)):
        for left_behind in (False, True):
            broker, clock, folder = Resting(999, 999, fills - 15.0, cancels=0), [1_000.0], a_folder()
            tell = broker.tell

            def late(second, broker=broker, tell=tell, fills=fills):
                shown = broker.positions
                tell(second)
                if fills <= second < fills + 1.0:
                    broker.positions = shown  # the list first, the position after

            real = kill_module.time
            kill_module.time = leftover.time = ns(monotonic=lambda: clock[0], time=lambda: 1e9 + clock[0], sleep=lambda _: None)

            def a_bridge(pid):
                s = latched_session(broker, folder)
                s.kill.place = leftover.Place(folder)
                s.kill.place.me = {"pid": pid, "started": 1}
                s.answer({**HALT, "id": f"h-{pid}"})
                return s.kill

            try:
                kill = a_bridge(1)
                for half in range(80):
                    clock[0] = 1_000.0 + half / 2
                    late(half / 2)
                    if half / 2 == 14.0 and left_behind:
                        kill.place.leave()
                        kill = leftover.Leftover(kill)
                    if half / 2 == ends:
                        os.close(kill.place.file)
                        kill = a_bridge(2)
                    kill.sweep(broker)
                os.close(kill.place.file)
            finally:
                kill_module.time = leftover.time = real
                shutil.rmtree(folder, ignore_errors=True)
            check(f"{name}, the last left behind: {left_behind}", [at for at, _ in broker.taken] == [0, 6, 15] and broker.net == 0, (broker.taken, broker.net))


def test_a_bridge_left_behind_never_writes_over_a_close_of_another():
    leftover, folder = sys.modules["quantick_bridge_leftover"], a_folder()
    broker = Resting(999)
    kill = latched_session(broker, folder).kill
    kill.place = leftover.Place(folder)
    kill.halt(broker, [HERE])
    kill.sweep(broker)
    kill.place.leave()
    behind, other = leftover.Leftover(kill), leftover.Place(folder)
    other.me = {"pid": 2, "started": 1}
    behind.next_sweep_at = 0.0
    read = broker.positions_get

    def hangs(**named):
        broker.positions_get = read
        other.take((HERE["login"], HERE["server"], MAGIC))
        with other.closing():
            pass
        other.leave()
        return read(**named)

    broker.positions_get = hangs
    try:
        behind.sweep(broker)
        check("the other's close is still noted", other.mine(other.read()), other.read())
        check("and nothing is sent in that pass", not behind.still(broker, HERE, [], []) and len(broker.taken) == 1, broker.taken)
    finally:
        os.close(other.file)
        os.close(kill.place.file)
        shutil.rmtree(folder, ignore_errors=True)


def test_what_a_resume_leaves_behind_ends_with_the_position():
    s = latched_session(FakeBroker(), None)
    key = (1, "x", False, SYMBOL, 0)
    s.kill.closing[key] = kill_module.Close(0, (0, 2.0), 0.0, tries=4, position=77, resumed=True)
    s.kill.asked((key, (0, 2.0), 78), 10009, 0)
    check("a new position's close does not wait as long as the last one's", s.kill.closing[key].tries == 1, s.kill.closing)


def test_a_slow_cancel_is_no_order_that_stays():
    broker = SlowNetting(0.5)
    broker.orders = [order(601), order(602, OTHER)]
    clock, closes = [0.0], []

    def order_send(trade):
        clock[0] += 4
        closes.append(trade["action"])
        return ns(retcode=10009, comment="", order=0, deal=0, volume=0.0, price=0.0)

    broker.order_send = order_send
    s = latched_session(broker, None)
    real, kill_module.time = kill_module.time, ns(monotonic=lambda: 1_000.0 + clock[0])
    try:
        s.answer(HALT)
        s.kill.sweep(broker)
        check("nothing is closed before the lists were read again", closes == [8, 8], closes)
    finally:
        kill_module.time = real


def test_a_close_quantick_asked_for_holds_back_only_the_sweep_and_not_for_long():
    broker = SlowNetting(1)
    replies = pressed(broker, {0: [a_close("c", "1"), HALT, a_close("d", "1")]})
    check("two parts of quantick's both go", [t["volume"] for t in broker.sent] == [1.0, 1.0] and broker.net == 0, (broker.sent, replies))
    for name, answer in (("refused", ns(retcode=10018, comment="closed", order=0, deal=0, volume=0.0, price=0.0)), ("lost", None)):
        broker = FakeBroker()
        broker.positions, broker.result, at = [held(77)], answer, []
        broker.tell = lambda second: at.extend([second] * (len(broker.sent) - len(at)))
        replies = pressed(broker, {0: [a_close(), HALT]}, 4)
        check(f"{name}: the sweep's follows", at[:2] == ([0.5, 0.5] if name == "refused" else [0.5, 3.5]), at)
        broker.sent.clear()
    broker = SlowNetting(0.5)
    broker.net = 3.0
    pressed(broker, {0: [a_close("c", "1")], 8: [HALT]}, 5)
    check("one long over delays no halt", [t["volume"] for t in broker.sent] == [1.0, 2.0] and broker.net == 0, (broker.sent, broker.net))
    for half, closed in ((2, 4.0), (5, 5.5), (7, 3.5), (11, 5.5)):
        broker, at = SlowNetting(0.5), []
        pressed(told(broker, at), {0: [a_close("c", "1")], half: [HALT]}, 12)
        check(f"half filled, halted after {half / 2} s: the rest waits 3 s at most", at == [(0, 77), (closed, 77)] and broker.net == 0, at)
    for half, closed in ((4, 5.0), (7, 3.5), (11, 5.5)):
        at = []
        broker = told(SlowNetting(0.5), at)
        tell = broker.tell
        broker.tell = lambda second: tell(second) if second != 1.5 else (setattr(broker, "net", -2.0), tell(second))
        pressed(broker, {0: [a_close()], half: [HALT]}, 12)
        check(f"closed, opened the other way, halted after {half / 2} s: no wait of six", at == [(0, 77), (closed, 78)] and broker.net == 0, at)
    for opened, net, closed in ((1.0, -2.0, 4.0), (2.5, -2.0, 6.0), (4.0, -2.0, 4.0), (2.5, 2.0, 3.0), (4.0, 2.0, 4.0)):
        at = []
        broker = told(SlowNetting(0.5), at)
        broker.tell = lambda second, tell=broker.tell: tell(second) if second != opened else (setattr(broker, "net", net), tell(second))
        pressed(broker, {0: [HALT]}, 12)
        check(f"halted, flat, {net} opened after {opened} s: no wait of six", [second for second, _ in at] == [0, closed] and broker.net == 0, at)
    for half in (6, 8):
        at = []
        broker = told(SlowNetting(0.5), at)
        broker.order_send = lambda trade, real=broker.order_send: real({**trade, "volume": 1.0})
        pressed(broker, {0: [HALT], 1: [RESUME], half: [{**HALT, "id": "h-2"}]}, 6)
        check(f"half filled, halted again after {half / 2} s: the rest waits as with one halt", [second for second, _ in at] == [0, 4.0], at)
    broker, at = SlowNetting(99), []
    pressed(told(broker, at), {0: [a_close(), HALT]}, 34)
    check("asked for and never filled: 3, 6, then 12", [second for second, _ in at] == [0, 3, 9, 21, 33], at)
    broker, at = SlowNetting(2.5), []
    broker.order_send = lambda trade, real=broker.order_send: at.append(broker.second) or broker.due.append((3.5, -1.0)) or real({**trade, "volume": 1.0}) if not at else at.append(broker.second) or real(trade)
    pressed(broker, {0: [a_close(), HALT]}, 12)
    check("filled in two parts, the last after 3.5 s: one close", at == [0] and broker.net == 0, (at, broker.net))
    broker = FakeBroker()
    broker.positions, refused = [held(77)], ns(retcode=10018, comment="closed", order=0, deal=0, volume=0.0, price=0.0)
    broker.result, broker.tell = refused, lambda second: None
    replies = pressed(broker, {1: [HALT], 2: [a_close()]}, 2)
    check("the sweep's refused by the broker, quantick's still goes", replies["c"]["retcode"] == 10018, replies)


def test_on_a_hedging_account_each_position_waits_for_its_own_close():
    broker = FakeBroker()
    broker.account.margin_mode = 2
    broker.positions = [held(77), held(78, side=1)]
    broker.result = None
    sent = swept_for(8, broker)
    check("each has its own wait", [(at, t["position"]) for at, t in sent] == [(0, 77), (0, 78), (6, 77), (6, 78)], sent)


def test_a_close_whose_cancel_keeps_failing_is_never_doubled():
    broker = FakeBroker()
    broker.positions = [held(77)]
    done, busy = broker.result, ns(retcode=10029, comment="frozen", order=0, deal=0, volume=0.0, price=0.0)

    def frozen(second):
        broker.result = busy if second else done
        broker.orders = [order(501, kind=1)] if second else []

    sent = swept_for(30, broker, frozen)
    check("one close", [at for at, t in sent if t["action"] == 1] == [0], sent)
    check("its cancel is tried", len(sent) > 5, sent)


def test_closes_that_are_not_listed_wait_longer_each_time_until_one_is_refused():
    for name, answer in (("taken with a ticket", FakeBroker().result), ("no answer", None), ("timed out", unticketed(10012)), ("no ticket", unticketed())):
        broker = FakeBroker()
        broker.result = answer
        broker.positions = [held(77, volume=2.0)]
        sent = swept_for(60, broker)
        check(f"{name}: 2 contracts, each at least as long as the last", [(at, t["volume"]) for at, t in sent] == [(at, 2.0) for at in (0, 6, 18, 30, 42, 54)], sent)
    clear = FakeBroker().result
    refused = ns(retcode=10018, comment="closed", order=0, deal=0, volume=0.0, price=0.0)
    for name, answer, after in (("taken", clear, [18]), ("refused", refused, [7, 13])):
        broker = FakeBroker()
        broker.positions = [held(77)]

        def answers(second):
            broker.result = answer if second == 6 else None

        sent = swept_for(20, broker, answers)
        check(f"the wait after it was {name}", [at for at, _ in sent] == [0, 6, *after], sent)
    for name, changed in (("side", held(77, side=1)), ("size", held(77, volume=1.0)), ("neither", held(77))):
        broker = FakeBroker()
        broker.result = None

        def changes(second):
            broker.positions = [held(77) if second < 5 else changed]

        sent = swept_for(12, broker, changes)
        after = {"side": 8, "size": 8, "neither": 6}[name]
        check(f"the wait counts from when the {name} changed", [at for at, _ in sent] == [0, after], sent)


def test_a_position_that_changed_while_earlier_sends_blocked_is_read_again():
    for name, now, closes in (
        ("gone", [], [77]),
        ("smaller", [held(78, OTHER, volume=1.0)], [77, 78]),
        ("larger", [held(78, OTHER, volume=3.0)], [77, 78]),
        ("the other way", [held(78, OTHER, side=1)], [77]),
        ("not read", None, [77]),
    ):
        broker, s = a_halted_book(0)
        real = broker.order_send

        def blocks(request):
            broker.positions_get = lambda symbol=None, ticket=None: now
            return real(request)

        broker.order_send = blocks
        s.kill.sweep(broker)
        check(f"{name}: what is closed", closed(broker) == closes, broker.sent)
        volume = 1.0 if name == "smaller" else 2.0
        check(f"{name}: never more than is open", all(t["volume"] == volume for t in broker.sent[1:]), broker.sent)


def test_a_file_that_cannot_be_replaced_keeps_the_halt_it_had():
    folder = a_folder()
    real = kill_module.os
    try:
        broker = FakeBroker()
        s = latched_session(broker, folder)
        s.answer({"type": "halt", "id": "h-1", "accounts": [HERE]})

        def refuse(_from, _to):
            raise PermissionError("in use")

        kill_module.os = types.SimpleNamespace(path=os.path, makedirs=os.makedirs, replace=refuse)
        reply = s.answer({"type": "halt", "id": "h-2", "accounts": [HERE, THERE]})
        check("the second is not durable", reply["durable"] is False and reply["halted"] is True, reply)
        kill_module.os = real
        restarted = latched_session(broker, folder)
        restarted.pump()
        check("the first still is", restarted.lines[-1]["halted_on"] == [HERE], restarted.lines[-1])
        again(s)
        restarted = latched_session(broker, folder)
        restarted.pump()
        check("the second is written once it can be", restarted.lines[-1]["halted_on"] == [HERE, THERE], restarted.lines[-1])
    finally:
        kill_module.os = real
        shutil.rmtree(folder, ignore_errors=True)


def test_a_file_that_cannot_be_read_now_is_read_later_and_never_replaced():
    folder = a_folder()
    try:
        broker = FakeBroker()
        latched_session(broker, folder).answer({"type": "halt", "id": "h-1", "accounts": [HERE]})
        broker.positions = [held(77)]
        s = latched_session(broker, folder)

        def busy(*_args, **_named):
            raise PermissionError("in use")

        kill_module.open = busy
        s.pump()
        reply = s.answer({"type": "halt", "id": "h-2", "accounts": [THERE]})
        check("halted, and nothing sent yet", reply["halted"] is True and broker.sent == [], broker.sent)
        del kill_module.open
        again(s)
        check("closed once the file is read", closed(broker) == [77], broker.sent)
        restarted = latched_session(broker, folder)
        restarted.pump()
        check("and both are in it", sorted(a["login"] for a in restarted.lines[-1]["halted_on"]) == [1234567, 7654321], restarted.lines[-1])
    finally:
        kill_module.__dict__.pop("open", None)
        shutil.rmtree(folder, ignore_errors=True)


def test_a_halt_is_written_once_an_unreadable_file_is_gone():
    folder = a_folder()
    try:
        broker = FakeBroker()
        latched_session(broker, folder).answer({"type": "halt", "id": "h-1", "accounts": [THERE]})
        s = latched_session(broker, folder)

        def busy(*_args, **_named):
            raise PermissionError("in use")

        kill_module.open = busy
        s.answer({"type": "halt", "id": "h-2", "accounts": [HERE]})
        del kill_module.open
        os.remove(s.kill.path)
        again(s)
        restarted = latched_session(broker, folder)
        restarted.pump()
        check("written", restarted.kill.accounts == [HERE], restarted.kill.accounts)
    finally:
        kill_module.__dict__.pop("open", None)
        shutil.rmtree(folder, ignore_errors=True)


def test_a_terminal_that_answers_login_zero_is_logged_out():
    broker = FakeBroker()
    first = broker.account
    another(broker, login=0, server="")
    broker.positions = [held(77)]
    s = older_app(broker, None)
    s.answer({"type": "halt", "id": "h-1"})
    s.pump()
    check("nothing sent, no account named", broker.sent == [] and s.lines[-1]["account"] is None, s.lines[-1])
    broker.account = first
    again(s)
    check("the first to log in is meant", s.kill.accounts == [HERE_DEMO] and closed(broker) == [77], broker.sent)


def test_a_halt_on_demo_closes_nothing_on_the_real_namesake():
    broker = FakeBroker()
    broker.positions = [held(77)]
    broker.account.trade_mode = 2
    s = latched_session(broker, None)
    s.answer({"type": "halt", "id": "h-1", "accounts": [HERE_DEMO]})
    s.pump()
    check("the real account is left alone", broker.sent == [], broker.sent)
    broker.account.trade_mode = 0
    again(s)
    check("the demo account is closed", closed(broker) == [77], broker.sent)


def test_a_look_with_the_mode_unread_is_not_a_flat_reading_of_a_named_mode():
    broker = FakeBroker()
    broker.account.trade_mode = 9
    s = latched_session(broker, None)
    s.answer({"type": "halt", "id": "h-1", "accounts": [HERE_DEMO]})
    s.pump()
    rested(s)
    reply = s.answer({"type": "resume", "id": "r-1"})
    check("still halted: it may be the real namesake", reply["halted"] and f"{HERE['server']} (demo) was not seen flat" in reply["error"], reply)
    check("and says what is missing", "demo or real" in reply["error"] and "log in" not in reply["error"], reply)
    broker.account.trade_mode = 0
    again(s)
    rested(s)
    reply = s.answer({"type": "resume", "id": "r-2"})
    check("cleared once read as demo and seen flat", reply["halted"] is False, reply)


def test_own_exposure_seen_with_the_mode_unread_ends_an_older_flat_reading():
    broker = FakeBroker()
    s = latched_session(broker, None)
    s.answer({"type": "halt", "id": "h-1", "accounts": [HERE_DEMO]})
    s.pump()
    rested(s)
    broker.account.trade_mode = 9
    broker.positions = [held(77)]
    again(s)
    broker.positions = []
    again(s)
    rested(s)
    reply = s.answer({"type": "resume", "id": "r-1"})
    check("the demo reading from before it is gone", reply["halted"], reply)


def test_a_resume_forgets_every_account():
    broker = FakeBroker()
    s = latched_session(broker, None)
    s.answer({"type": "halt", "id": "h-1", "accounts": [HERE, THERE]})
    s.pump()
    another(broker)
    again(s)
    rested(s)
    s.answer({"type": "resume", "id": "r-1"})
    broker.positions = [held(77)]
    s.answer({"type": "halt", "id": "h-2", "accounts": [HERE]})
    s.pump()
    check("only the account halted since", s.lines[-1]["halted_on"] == [HERE] and broker.sent == [], s.lines[-1])


if __name__ == "__main__":
    sys.exit(run_tests(dict(globals())))
