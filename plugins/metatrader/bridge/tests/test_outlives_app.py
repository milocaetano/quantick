"""When quantick dies: a latched order bridge goes on flattening, any other one
ends, and it and the next bridge never close one position twice.

Every process here is a real one, killed as the system kills it, over the
stand-in account of `desk.py`. Never the real terminal, a fixed port or the
user's own folders. The cases run side by side; the whole suite is under a
minute.

Run directly (`python plugins/metatrader/bridge/tests/test_outlives_app.py`) or through
`cargo test -p quantick-feed-mt5 --test bridge_paging`.
"""

from __future__ import annotations

import hashlib
import os
import shutil
import sys
import tempfile
import time
import traceback
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

FOLDER = Path(tempfile.mkdtemp(prefix="quantick-outlives-"))
# Before anything reads it: where the bridges meet.
os.environ["LOCALAPPDATA"] = str(FOLDER)

from desk import MAGIC, QUICK, App, Desk, end, freeze, start_bridge, wait_for  # noqa: E402
from harness import BRIDGE_DIR, check, run_tests  # noqa: E402

sys.path.insert(0, str(BRIDGE_DIR))

import quantick_bridge_leftover as leftover  # noqa: E402

REST = QUICK["quantick_bridge_kill"]["UNSEEN_REST_S"]
DESKS: list[Desk] = []


def a_desk(delay=0.0, **net) -> Desk:
    DESKS.append(Desk(FOLDER, delay, **net))
    return DESKS[-1]


def gone(desk: Desk, pid: int) -> bool:
    return wait_for(lambda: pid in desk.met and pid not in desk.connected, f"bridge {pid} to end")


def left_behind(desk: Desk) -> int:
    """A latched bridge whose app has died, with nothing it can close yet."""
    desk.refuses = True
    desk.halt()
    app = App(desk).meet()
    wait_for(lambda: desk.sent, "a first close")
    app.die()
    desk.sent.clear()
    wait_for(lambda: desk.sent, "a close with the app gone")
    return app.bridge


def let_fill(desk: Desk) -> None:
    with desk.lock:
        desk.sent.clear()
        desk.refuses = False


def closes(desk: Desk) -> list[tuple[int, str]]:
    return [(pid, trade["symbol"]) for pid, trade in desk.sent if trade["action"] == 1]


# -- one bridge -----------------------------------------------------------------


def latched_it_flattens_then_ends():
    desk = a_desk(0.2, WINZ26=2.0, WDOZ26=-3.0)
    app = App(desk).meet()
    desk.refuses = True
    desk.halt()
    wait_for(lambda: desk.sent, "a first close")
    app.die()
    let_fill(desk)
    gone(desk, app.bridge)
    check("flat, orders gone, each closed once", desk.flat() and not desk.orders and len(closes(desk)) == 2, desk.sent)
    check("and not another program's", desk.foreign == {"DOLZ26": 1.0}, desk.foreign)


def not_latched_it_ends_at_once():
    desk = a_desk()
    app = App(desk).meet()
    app.die()
    gone(desk, app.bridge)
    check("not latched: nothing sent", desk.sent == [], desk.sent)


def one_whose_output_nobody_reads_goes_on_and_ends_though_the_app_lives():
    desk = a_desk()
    desk.refuses = True
    desk.halt()
    app = App(desk).meet()
    app.ask(type="stop_reading")
    let_fill(desk)
    gone(desk, app.bridge)
    check("flat, and the app is still there", app.process.poll() is None and desk.flat() and len(closes(desk)) == 1, desk.sent)
    app.die()


def the_price_bridge_ends_with_the_app():
    desk = a_desk()
    desk.halt()
    price = start_bridge(str(desk.server.getsockname()[1]), str(desk.folder), 9, "price", stdout=-1, stderr=-1)
    price.stdout.close()
    price.stderr.close()
    check("the price bridge ended", price.wait(20) != 0 and desk.sent == [], price.returncode)


def a_resume_ends_it_and_leaves_the_position():
    desk = a_desk()
    pid = left_behind(desk)
    desk.halt_file.unlink()
    gone(desk, pid)
    check("resumed: the position is still there", desk.net == {"WINZ26": 2.0}, desk.net)


def a_terminal_that_is_gone_ends_it():
    desk = a_desk()
    pid = left_behind(desk)
    desk.running = False
    gone(desk, pid)
    check("the terminal is gone: nothing changed", desk.net == {"WINZ26": 2.0}, desk.net)


def it_waits_for_the_other_account_the_halt_names():
    desk = a_desk()
    second = {**desk.account, "server": "Stand-in 2"}
    desk.halt(second)
    app = App(desk).meet()
    app.die()
    wait_for(desk.flat, "the first account flat")
    time.sleep(REST * 1.5)
    check("the first is flat, the second not seen: still there", app.bridge in desk.connected)
    with desk.lock:
        desk.account, desk.net = second, {"WINZ26": -1.0}
    gone(desk, app.bridge)
    check("the second is flat too", desk.flat() and not desk.turned, desk.net)


def crash_after_crash_leaves_one():
    desk = a_desk()
    last = left_behind(desk)
    for _ in range(3):
        app = App(desk).meet()
        gone(desk, last)
        app.die()
        last = app.bridge
    check("only the last is left", desk.connected == {last}, desk.connected)
    let_fill(desk)
    gone(desk, last)
    check("and it did the work", desk.flat() and len(closes(desk)) == 1, desk.sent)


def it_never_dials_the_next_app():
    desk = a_desk()
    left_behind(desk)
    app = App(desk).meet()  # its own bridge dials it, and only that one
    reply = app.ask(type="halt", accounts=[])
    check("the new app is served by its own bridge", reply["halted"], reply)
    app.die()


# -- two bridges ----------------------------------------------------------------


def an_old_and_a_new_bridge(delay):
    desk = a_desk(delay)
    old = left_behind(desk)
    app = App(desk).meet()
    check("a trader's close goes to the broker beside the old one", app.close_position()["retcode"] == 10018)
    let_fill(desk)
    wait_for(desk.flat, "flat")
    gone(desk, old)
    check(f"fills after {delay} s: closed once", len(closes(desk)) == 1 and not desk.turned, desk.sent)
    app.die()


def the_one_left_behind_killed_while_it_sends(delay):
    """The next bridge waits for a close nobody answers for."""
    desk = a_desk(delay)
    old, killed = left_behind(desk), []

    def kill_it(pid):
        if not killed and closes(desk):
            killed.append(pid)
            end(pid)

    desk.on_send = kill_it
    let_fill(desk)
    wait_for(lambda: killed, "it to be killed")
    app = App(desk).meet()
    refused = app.close_position() if delay > 1 else {}
    check("a close beside the dead one's is refused", delay <= 1 or "already closing" in refused["error"], refused)
    wait_for(desk.flat, "flat")
    time.sleep(delay + 0.2)
    check(f"killed while sending, fills after {delay} s: closed once", killed == [old] and len(closes(desk)) == 1 and not desk.turned, desk.sent)
    app.die()


def a_close_that_vanished_is_sent_again_after_the_wait():
    desk = a_desk()
    old, sent_at = left_behind(desk), []

    def lose_it(pid):
        if pid == old and closes(desk) and not sent_at:
            sent_at.append(time.monotonic())
            desk.due.clear()
            end(pid)

    desk.on_send = lose_it
    let_fill(desk)
    wait_for(lambda: sent_at, "its close")
    app = App(desk).meet()
    wait_for(desk.flat, "flat")
    took = time.monotonic() - sent_at[0]
    check("by the next bridge, not before and soon after", REST - 0.1 <= took < REST + 0.8, took)
    app.die()


def with_nothing_on_its_way_the_next_bridge_waits_for_nothing(gone_first):
    desk = a_desk()
    old = left_behind(desk)
    if gone_first:
        end(old)
    app = App(desk).meet()
    let_fill(desk)
    since = time.monotonic()
    wait_for(desk.flat, "flat")
    check("at once", time.monotonic() - since < REST / 4 and not desk.turned, time.monotonic() - since)
    gone(desk, old)
    app.die()


def resumed_while_the_old_ones_close_is_on_its_way():
    desk = a_desk(1.5)
    old = left_behind(desk)
    let_fill(desk)
    wait_for(lambda: closes(desk), "the old one's close")
    app = App(desk).meet()
    refused = app.ask(type="resume")
    check("not resumed", refused["halted"] is True and "still open" in refused["error"], refused)
    refused = app.close_position()
    check("a close beside it is refused", refused["retcode"] is None and "already closing" in refused["error"], refused)
    gone(desk, old)
    wait_for(desk.flat, "flat")
    check("closed once", len(closes(desk)) == 1 and not desk.turned, desk.sent)
    check("flat, but it may not be over", app.ask(type="resume")["halted"] is True)
    wait_for(lambda: not app.ask(type="resume")["halted"], "the resume")
    with desk.lock:
        desk.net["WINZ26"], desk.turned = 2.0, False
    check("a new position closes as always", app.close_position()["retcode"] == 10009)
    app.die()


def freeze_between_locks(desk, pid):
    """Where it holds the next bridge up for nothing."""
    look = leftover.Place()
    look.open((desk.account["login"], desk.account["server"], MAGIC))
    while not freeze(pid) and not look.lock(leftover.SLOTS_AT):
        freeze(pid, thaw=True)
        time.sleep(0.02)
    os.close(look.file)


def the_next_quantick_dies_too_beside_one_that_hangs():
    """The last bridge ends the one that hangs, not itself, which wrote last."""
    desk = a_desk()
    old = left_behind(desk)
    freeze_between_locks(desk, old)
    app = App(desk).meet()
    let_fill(desk)
    wait_for(desk.flat, "its close")
    with desk.lock:
        desk.net["WINZ26"], desk.refuses = 2.0, True
    app.die()
    time.sleep(0.2)
    let_fill(desk)
    wait_for(desk.flat, "flat")
    check("by the later one, and the other is gone", {pid for pid, _ in closes(desk)} == {app.bridge} and old not in desk.connected, desk.sent)


def usual_start() -> float:
    """How long an app and its bridge take to start here, beside no other."""
    desk = a_desk()
    since = time.monotonic()
    app = App(desk).meet()
    took = time.monotonic() - since
    app.die()
    gone(desk, app.bridge)
    return took


def one_left_behind_that_hangs(sending, thaws):
    """It keeps nobody waiting for longer than its own close may take."""
    usual = usual_start()
    desk = a_desk(0.3, WINZ26=2.0)
    old, frozen = left_behind(desk), []

    def hang(pid):
        if not frozen and pid == old and closes(desk):
            frozen.append(pid)
            desk.due.clear()  # the broker never fills it
            freeze(pid)

    if sending:
        desk.on_send = hang
        let_fill(desk)
        wait_for(lambda: frozen, "it to hang")
    else:
        freeze_between_locks(desk, old)
        let_fill(desk)
    since = time.monotonic()
    app = App(desk).meet()
    first = app.close_position()
    if sending:
        check("by hand", "already closing" in first["error"], first)
    else:
        # On a busy machine the new bridge's own sweep may close before the hand
        # does. Refused with no close of its own sent, it waits for the hung one.
        swept = [pid for pid, _ in closes(desk)] == [app.bridge]
        late = swept and any(why in first.get("error", "") for why in ("already closing", "is not open"))
        check("by hand, or closed by the new bridge", first["retcode"] == 10009 or late, (first, desk.sent))
    wait_for(desk.flat, "flat")
    took = time.monotonic() - since - usual
    check(f"hangs {'as it sends' if sending else 'between closes'}: soon enough", took < (REST * 1.6 if sending else REST / 2), took)
    # Only the close that vanished and the one after it.
    check("closed once", len(closes(desk)) == (2 if sending else 1) and not desk.turned, desk.sent)
    if sending:
        gone(desk, old)  # ended by the next bridge: awake again it would send
    elif thaws:
        freeze(old, thaw=True)
        gone(desk, old)
        check("awake again it closes nothing", desk.flat() and not desk.turned, desk.sent)
    app.die()
    gone(desk, app.bridge)  # it did not leave the work to the one that hangs
    end(old)


def two_left_behind(first_hangs):
    """Both quanticks die at once: one bridge works, the other is there if it hangs."""
    desk = a_desk(0.2)
    desk.refuses = True
    desk.halt()
    apps = [App(desk).meet(), App(desk).meet()]
    wait_for(lambda: len(desk.senders()) == 2, "both to sweep")
    for app in apps:
        app.die()
    time.sleep(0.5)
    desk.sent.clear()
    time.sleep(0.5)
    check("only one of them sends", len(desk.senders()) == 1, desk.senders())
    if first_hangs and len(desk.connected) == 2:
        # Else the first saw the second's quantick still alive, and ended.
        freeze(min(desk.senders()))
    let_fill(desk)
    wait_for(desk.flat, "flat")
    time.sleep(0.4)
    check("closed once", len(closes(desk)) == 1 and not desk.turned, desk.sent)
    for app in apps:
        gone(desk, app.bridge)


def beside_a_quantick_that_lives_it_ends():
    desk = a_desk()
    desk.refuses = True
    desk.halt()
    one, two = App(desk).meet(), App(desk).meet()
    one.die()
    gone(desk, one.bridge)
    let_fill(desk)
    wait_for(desk.flat, "flat")
    check("the other one did it", closes(desk) == [(two.bridge, "WINZ26")] and not desk.turned, desk.sent)
    two.die()


def without_a_usable_file_all_is_as_before():
    desk = a_desk()
    state = desk.folder / "a-file"
    state.write_text("")  # where a folder must be
    app = App(desk, state=state).meet()
    desk.halt()
    since = time.monotonic()
    wait_for(desk.flat, "flat")
    check("at once, once", time.monotonic() - since < REST / 2 and len(closes(desk)) == 1, (desk.sent, time.monotonic() - since))
    with desk.lock:
        desk.net["WINZ26"], desk.refuses, desk.turned = 2.0, True, False
    wait_for(lambda: len(closes(desk)) > 1, "a close of the next one")
    app.die()
    let_fill(desk)
    gone(desk, app.bridge)
    check("left behind it sends nothing and ends", desk.net == {"WINZ26": 2.0} and not closes(desk), (desk.net, desk.sent))


def a_damaged_file_says_nothing(text):
    desk = a_desk()
    name = hashlib.sha256(repr((desk.account["login"], desk.account["server"], MAGIC)).encode()).hexdigest()[:32]
    file = Path(leftover.Place().folder) / name
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_bytes(text)
    app = App(desk).meet()
    since = time.monotonic()
    check("by hand", app.close_position()["retcode"] == 10009 and time.monotonic() - since < REST / 4, desk.sent)
    app.die()


def the_next_bridge_while_a_close_fills(how, delay, positions):
    """However the one before ended, also with no time for a last word."""
    desk = a_desk(delay, **{f"S{n}": 2.0 for n in range(positions)})
    app = App(desk).meet()
    desk.halt()
    wait_for(lambda: closes(desk), "a close")
    if how == "quantick is closed":
        app.ask(type="end_bridge")
    elif how == "the bridge is killed":
        end(app.bridge)
    app.die()
    desk.orders[950] = "S0"
    after = App(desk).meet()
    since = time.monotonic()
    wait_for(lambda: not desk.orders, "the working order cancelled")
    check(f"{how}: a working order is cancelled at once", time.monotonic() - since < REST / 4, time.monotonic() - since)
    wait_for(desk.flat, "flat")
    time.sleep(delay + 0.2)
    check(f"{how}, fills after {delay} s: closed once each", len(closes(desk)) == positions and not desk.turned, desk.sent)
    after.die()


def the_file_tells_nobody_whose_account_it_is():
    desk = a_desk()
    desk.halt()
    app = App(desk).meet()
    wait_for(desk.flat, "flat")
    app.die()
    folder = Path(leftover.Place().folder)
    files = []
    for name in os.listdir(folder):
        file = os.open(folder / name, os.O_RDONLY)
        files.append((name, os.read(file, 256)))
        os.close(file)
    login, server = str(desk.account["login"]), desk.account["server"]
    check("neither login nor server", files and not any(login in f"{f}" or server in f"{f}" for f in files), files)


def quantick_dies_in_the_middle_of_a_pass():
    """The rest of it is for whoever comes next, not for both."""
    desk = a_desk(0.3, **{f"S{n}": 2.0 for n in range(6)})
    desk.answers_after = 0.25
    app = App(desk).meet()
    desk.halt()
    wait_for(lambda: closes(desk), "the first close")
    app.die()
    after = App(desk).meet()
    wait_for(desk.flat, "flat")
    time.sleep(0.5)
    check("each closed once", len(closes(desk)) == 6 and not desk.turned, desk.sent)
    after.die()


def a_quantick_that_lives_for_a_moment_beside_one_left_behind():
    """It closes and is gone before the one left behind looks again."""
    desk = a_desk(0.5)
    old = left_behind(desk)
    freeze_between_locks(desk, old)
    let_fill(desk)
    app = App(desk).meet()
    wait_for(lambda: closes(desk), "its close")
    end(app.bridge)
    app.die()
    freeze(old, thaw=True)
    wait_for(desk.flat, "flat")
    time.sleep(0.7)
    check("closed once", len(closes(desk)) == 1 and not desk.turned, desk.sent)
    end(old)


def a_quantick_that_dies_as_it_starts():
    desk = a_desk()
    desk.halt()
    app = App(desk)
    app.die()
    wait_for(desk.flat, "flat")
    check("closed once", len(closes(desk)) == 1 and not desk.turned, desk.sent)


def two_quanticks_die_with_a_close_on_its_way():
    for first in (0, 1):
        desk = a_desk(0.5)
        apps = [App(desk).meet(), App(desk).meet()]
        desk.blind = {apps[1 - first].bridge}
        desk.halt()
        wait_for(lambda: closes(desk), "a close")
        for app in apps[::-1] if first else apps:
            app.die()
        desk.blind = set()
        wait_for(desk.flat, "flat")
        time.sleep(1.2)
        check(f"both gone, {first} had sent: closed once", len(closes(desk)) == 1 and not desk.turned, desk.sent)


def a_terminal_that_answers_slowly_is_not_gone():
    desk = a_desk()
    pid = left_behind(desk)
    desk.answers_after = 1.3  # longer than a terminal may be away
    desk.sent.clear()
    wait_for(lambda: desk.sent, "a slow send")
    time.sleep(1.6)
    check("still there", pid in desk.connected)
    desk.answers_after = 0.0
    let_fill(desk)
    wait_for(desk.flat, "flat")


def the_holder_killed_before_its_close_was_taken():
    desk = a_desk(WINZ26=2.0)
    holder = left_behind(desk)
    app = App(desk).meet()
    end(holder)
    let_fill(desk)
    wait_for(desk.flat, "the other one to take over")
    check("the other one closed it once", closes(desk) == [(app.bridge, "WINZ26")] and not desk.turned, desk.sent)
    app.die()


def two_accounts_do_not_wait_for_each_other():
    stuck, desk = a_desk(), a_desk()
    pid = left_behind(stuck)
    desk.halt()
    app = App(desk).meet()
    wait_for(desk.flat, "the other account flat")
    check("the first is still at it", pid in stuck.connected)
    app.die()


def one_bridge_alone_waits_for_a_close_asked_for_no_longer_than_before():
    desk = a_desk()
    app = App(desk).meet()
    check("half is closed by hand", app.close_position(volume="1")["retcode"] == 10009)
    asked = time.monotonic()
    desk.halt()
    wait_for(desk.flat, "flat")
    check("the rest soon after", time.monotonic() - asked < REST * 0.7 and not desk.turned, time.monotonic() - asked)
    app.die()


def a_halt_cleared_by_hand_after_a_refused_close_leaves_nothing_behind():
    desk = a_desk()
    desk.refuses = True
    desk.halt()
    app = App(desk).meet()
    wait_for(lambda: desk.sent, "a first close")
    app.close_position()
    check("not resumed: it is still open", app.ask(type="resume")["halted"] is True)
    desk.halt_file.unlink()
    app.die()
    gone(desk, app.bridge)
    desk.refuses = False
    app = App(desk).meet()
    check("a later close goes out", app.close_position()["retcode"] == 10009)
    app.die()


def an_app_that_takes_its_secret_along_as_it_crashes():
    desk = a_desk()
    desk.refuses = True
    desk.halt()
    app = App(desk).meet()
    (desk.folder / "secret").unlink()
    app.ask(type="hang_up")
    time.sleep(0.5)
    app.die()
    let_fill(desk)
    wait_for(desk.flat, "flat")
    check("it went on", len(closes(desk)) == 1, desk.sent)


def one_left_behind_with_another_magic_is_no_reason_to_end():
    desk = a_desk()
    desk.refuses, desk.foreign = True, {}
    desk.halt()
    other = App(desk, magic=5).meet()
    other.die()
    ours = App(desk).meet()
    ours.die()
    let_fill(desk)
    wait_for(desk.flat, "flat")
    check("closed once", len([c for c in closes(desk) if c[1] == "WINZ26"]) == 1 and not desk.turned, desk.sent)


def started_through_the_launcher(latched):
    """Then what the app started is not the bridge, only waits for it."""
    desk = a_desk(0.2)
    desk.refuses = True
    if latched:
        desk.halt()
    app = App(desk, launcher="py").meet()
    check("two processes", app.bridge != app.started, app.bridge)
    app.die()
    if latched:
        time.sleep(0.3)
        let_fill(desk)
        wait_for(desk.flat, "flat")
        check("it went on", len(closes(desk)) == 1, desk.sent)
    gone(desk, app.bridge)
    check("not latched: nothing sent", latched or not desk.sent, desk.sent)


def closing_the_app_ends_it(launcher):
    desk = a_desk()
    desk.refuses = True
    desk.halt()
    app = App(desk, launcher=launcher).meet()
    wait_for(lambda: desk.sent, "a first close")
    app.ask(type="end_bridge")
    wait_for(lambda: app.bridge not in desk.connected, "the bridge to end", 5)
    app.die()


def test_a_file_that_cannot_be_written_holds_no_close_back():
    place = leftover.Place(str(FOLDER / "unit"))
    place.take(("a", "b", 1))
    with place.closing():
        pass
    sent = place.read()["sent"]
    with place.closing() as refused:
        check("said before it", place.read()["sent"] >= sent)
        refused.append(1)
    check("refused: as it was", place.read()["sent"] == sent, place.read())
    os.close(place.file)
    done = []
    with place.closing() as refused:
        done.append("sent")
        refused.append(1)
    check("sent all the same", done == ["sent"])


CASES = [
    (a_halt_cleared_by_hand_after_a_refused_close_leaves_nothing_behind,), (one_bridge_alone_waits_for_a_close_asked_for_no_longer_than_before,),
    (an_app_that_takes_its_secret_along_as_it_crashes,), (without_a_usable_file_all_is_as_before,), *((a_damaged_file_says_nothing, text) for text in (b'{"sent": [', b'{"pid": 1, "started": 1, "sent": "x", "at": 0, "works": [1, 1]}', b"x" * 4000)),
    (latched_it_flattens_then_ends,), (not_latched_it_ends_at_once,), (the_price_bridge_ends_with_the_app,),
    (one_whose_output_nobody_reads_goes_on_and_ends_though_the_app_lives,), (a_resume_ends_it_and_leaves_the_position,),
    (a_terminal_that_is_gone_ends_it,), (it_waits_for_the_other_account_the_halt_names,), (crash_after_crash_leaves_one,),
    (it_never_dials_the_next_app,), (the_holder_killed_before_its_close_was_taken,), (two_accounts_do_not_wait_for_each_other,),
    (resumed_while_the_old_ones_close_is_on_its_way,), (a_close_that_vanished_is_sent_again_after_the_wait,),
    *((the_next_bridge_while_a_close_fills, how, delay, positions) for how in ("quantick is closed", "the bridge is killed", "quantick is killed")
      for delay, positions in ((0.0, 1), (1.2, 1), (1.2, 4))), (the_file_tells_nobody_whose_account_it_is,),
    (a_quantick_that_lives_for_a_moment_beside_one_left_behind,), (a_quantick_that_dies_as_it_starts,),
    (quantick_dies_in_the_middle_of_a_pass,), (two_quanticks_die_with_a_close_on_its_way,), (a_terminal_that_answers_slowly_is_not_gone,),
    (beside_a_quantick_that_lives_it_ends,), (one_left_behind_with_another_magic_is_no_reason_to_end,), (two_left_behind, False),
    *((an_old_and_a_new_bridge, delay) for delay in (0.0, 0.15, 0.4)),
    *((the_one_left_behind_killed_while_it_sends, delay) for delay in (0.0, 0.3, 1.5) * 2),
    *((with_nothing_on_its_way_the_next_bridge_waits_for_nothing, gone_first) for gone_first in (True, False)),
    *((one_left_behind_that_hangs, False, thaws) for thaws in (True, False)), (closing_the_app_ends_it, ""),
]
if os.name == "nt":
    # Elsewhere there is no terminal, and one that hangs is not ended.
    CASES += [(the_next_quantick_dies_too_beside_one_that_hangs,), (one_left_behind_that_hangs, True, False), (two_left_behind, True)]
if os.name == "nt" and shutil.which("py"):
    CASES += [(started_through_the_launcher, True), (started_through_the_launcher, False), (closing_the_app_ends_it, "py")]


def test_real_processes():
    def run(case):
        try:
            case[0](*case[1:])
        except Exception:  # noqa: BLE001  one case must not hide the others
            check(f"{case[0].__name__}{case[1:]}", False, traceback.format_exc())

    with ThreadPoolExecutor(8) as pool:
        list(pool.map(run, CASES))


if __name__ == "__main__":
    try:
        code = run_tests(globals())
    finally:
        for one in DESKS:
            for left in list(one.connected):
                end(left)
        time.sleep(0.3)
        shutil.rmtree(FOLDER, ignore_errors=True)
    raise SystemExit(code)
