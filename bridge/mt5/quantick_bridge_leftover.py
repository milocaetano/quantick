"""The bridge a latched kill switch leaves behind when quantick dies, and how a
later bridge takes the account over from it.

Two closes of one position turn it, so only one of them may send. A file per
account and magic says which, by locks that the system frees when a process
ends. A bridge with its quantick holds a slot of it and does nothing else for
the file. One left behind locks every slot around each send: it cannot once
another bridge has one, and ends.
"""
from __future__ import annotations

import errno
import hashlib
import json
import os
import tempfile
import time

import quantick_bridge_kill as base
from quantick_bridge_core import log

if os.name == "nt":
    import ctypes
    import msvcrt
else:
    import fcntl

#: The locks, far behind what is written: every slot, and the one byte that only
#: a bridge left behind holds, for as long as it works.
SLOTS, SLOTS_AT, ONLY_AT = 64, 4096, 4095
#: How long one try for a lock may take. A send takes far less.
LOOK_S = 0.25
#: With quantick gone: seconds between two looks, and how long the terminal may
#: be away before the bridge ends.
POLL_S = 0.25
TERMINAL_GONE_S = 30.0


class Over(Exception):
    """A bridge left behind has nothing more to do."""


class Place:
    """This process's place in the file of the account logged in."""

    def __init__(self, folder: str | None = None) -> None:
        self.folder = folder or os.path.join(os.environ.get("LOCALAPPDATA") or tempfile.gettempdir(), "Quantick", "bridge")
        self.me = {"pid": os.getpid(), "started": started()}
        self.file: int | None = None
        self.who: tuple | None = None
        #: The byte held: a slot's, or `ONLY_AT`.
        self.held: int | None = None
        self.alone = False
        #: Until when a close by a bridge left behind may still fill.
        self.until = 0.0
        #: Since when another holds the lock wanted, and what it had written.
        self.stuck: tuple[float, dict] | None = None

    def take(self, who: tuple) -> bool:
        """Take a slot. False while a bridge left behind is in the middle of a
        send: for as long as a close may take to fill, then it hangs and is
        ended. If the file cannot be used, this bridge goes on without."""
        if self.who == who and self.held is not None:
            return True
        try:
            self.open(who)
            if not self.got(range(SLOTS_AT, SLOTS_AT + SLOTS)):
                self.until = self.stuck[0] + base.UNSEEN_REST_S
                return False
        except OSError as error:
            if not self.alone:
                log("EXEC_KILL_SWITCH_ALONE", folder=self.folder, reason=str(error), action="go_on")
            self.alone = True
        return True

    def work(self, who: tuple) -> bool:
        """For a bridge left behind: whether it is the only one. `Over` once a
        bridge with its quantick is there."""
        self.open(who)
        if self.held is None and not self.got([ONLY_AT]):
            return False
        with self:
            self.write()
        return True

    def open(self, who: tuple) -> None:
        if self.who == who and self.file is not None:
            return
        if self.file is not None:
            os.close(self.file)  # its locks go with it
        self.file = self.held = self.stuck = None
        self.until = 0.0
        os.makedirs(self.folder, exist_ok=True)
        name = hashlib.sha256(repr(who).encode()).hexdigest()[:32]
        self.file = os.open(os.path.join(self.folder, name), os.O_RDWR | os.O_CREAT | getattr(os, "O_BINARY", 0), 0o600)
        self.who = who

    def got(self, wanted) -> bool:
        """Hold one of the bytes `wanted`, and learn of the last close sent."""
        deadline = time.monotonic() + LOOK_S
        while (at := next((at for at in wanted if self.lock(at)), None)) is None:
            now, said = time.monotonic(), self.read()
            if self.stuck is None or self.stuck[1] != said:
                self.stuck = now, said
            elif now - self.stuck[0] >= base.UNSEEN_REST_S:
                if not end(said):
                    raise OSError("another bridge hangs and could not be ended")
                log("EXEC_KILL_SWITCH_STUCK_BRIDGE_ENDED", pid=said["pid"])
                self.stuck = None
                continue
            if now >= deadline:
                return False
            time.sleep(0.01)
        self.held, self.stuck, said = at, None, self.read()
        if said.get("pid") != self.me["pid"] or said.get("started") != self.me["started"]:
            age = time.time() - said.get("sent", 0.0)
            recent = abs(age) < base.UNSEEN_REST_S  # below 0 the clock was set back
            self.until = time.monotonic() + base.UNSEEN_REST_S - max(age, 0.0) if recent else 0.0
        return True

    def lock(self, at: int, size: int = 1, free: bool = False) -> bool:
        """Lock or free bytes; False while another process has one of them."""
        os.lseek(self.file, at, os.SEEK_SET)
        try:
            if os.name == "nt":
                msvcrt.locking(self.file, msvcrt.LK_UNLCK if free else msvcrt.LK_NBLCK, size)
            else:
                fcntl.lockf(self.file, fcntl.LOCK_UN if free else fcntl.LOCK_EX | fcntl.LOCK_NB, size, at)
        except OSError as error:
            if error.errno in (errno.EACCES, errno.EAGAIN, errno.EDEADLK):
                return False
            raise
        return True

    def __enter__(self) -> None:
        """No bridge with its quantick is there, and none comes until the end."""
        if not self.lock(SLOTS_AT, SLOTS):
            raise Over

    def __exit__(self, *_) -> None:
        self.lock(SLOTS_AT, SLOTS, free=True)

    def read(self) -> dict:
        os.lseek(self.file, 0, os.SEEK_SET)
        try:
            said = json.loads(os.read(self.file, 512))
            whole = {key: int(said[key]) for key in ("pid", "started")}
            return {**whole, **{key: float(said[key]) for key in ("sent", "at")}}
        except (ValueError, TypeError, LookupError, OverflowError):
            return {}

    def write(self, sent: float | None = None) -> None:
        """This process works here, and when the last close was sent."""
        sent = self.read().get("sent", 0.0) if sent is None else sent
        os.lseek(self.file, 0, os.SEEK_SET)
        os.write(self.file, json.dumps({**self.me, "sent": sent, "at": time.time()}).ljust(256).encode())

    def leave(self, closing: dict) -> None:
        """Quantick is gone: say what is on its way, then give up the slot."""
        if self.held is not None:
            last = max((time.time() - time.monotonic() + close.since for close in closing.values()), default=0.0)
            self.write(max(last, self.read().get("sent", 0.0)))
            self.lock(self.held, free=True)
            self.held = None


class Leftover(base.KillSwitch):
    """The kill switch of a bridge whose quantick died. The same sweep."""

    def __init__(self, kill: base.KillSwitch) -> None:
        self.__dict__ = kill.__dict__
        # By account, the first and the last look that found nothing of its own
        # there, with none between that did.
        self.flat: dict[tuple, list[float]] = {}

    def meet(self, here: dict) -> bool:
        if not (self.owed or self.covers(here)):
            return True
        return self.place.work((here["login"], here["server"], self.magic))

    def follow_closes(self, orders, positions, book: tuple) -> None:
        super().follow_closes(orders, positions, book)
        if any(int(one.magic) == self.magic for one in (*orders, *positions)):
            self.flat.pop(book[:2], None)
        else:
            self.flat.setdefault(book[:2], [time.monotonic(), 0.0])[1] = time.monotonic()

    def send(self, terminal, trade: dict, what: str) -> tuple[int | None, int]:
        with self.place:
            if self.resumed():
                raise Over
            before = self.place.read().get("sent", 0.0)
            if what == "close":
                self.place.write(time.time())
            retcode, order = base.KillSwitch.send(terminal, trade, what)
            if what == "close":
                taken = order or retcode is None or retcode in base.TAKEN + base.UNCLEAR
                self.place.write(time.time() if taken else before)
        return retcode, order

    def resumed(self) -> bool:
        """The halt file was there and is gone."""
        return bool(self.path) and not self.unsaved and not os.path.exists(self.path)

    def is_flat(self) -> bool:
        """Every account halted was seen with nothing of its own, for as long as
        anything sent may take to show."""
        looks = [self.flat.get((a["login"], a["server"]), (0.0, 0.0)) for a in self.accounts]
        return not (self.owed or self.unread) and all(last - first >= base.UNSEEN_REST_S for first, last in looks)


def outlive_app(kill: base.KillSwitch, terminal) -> None:
    """Quantick is gone and nobody can reach this process. Latched, it goes on
    until all is flat, a later quantick has its own bridge, somebody resumed or
    the terminal is gone. It dials nobody."""
    kill.app_left()
    kill.refresh()
    if not kill.latched or kill.place is None:
        return
    try:
        kill.place.leave(kill.closing)
        left, seen = Leftover(kill), time.monotonic()
        while not (left.resumed() or left.is_flat()) and time.monotonic() - seen < TERMINAL_GONE_S:
            if terminal.terminal_info() is not None:
                seen = time.monotonic()
            left.refresh()
            left.sweep(terminal)
            time.sleep(POLL_S)
    except (Over, OSError):
        pass  # as without a latch


def started(process: object = None) -> int:
    """When a process, or this one, started: with its id, that names it."""
    if os.name != "nt":
        return 0
    times = [ctypes.c_uint64() for _ in range(4)]
    ctypes.windll.kernel32.GetProcessTimes(process or ctypes.c_void_p(-1), *map(ctypes.byref, times))
    return times[0].value


def end(said: dict) -> bool:
    """End the process that wrote `said`. Only on Windows, as the terminal."""
    if os.name != "nt" or not said:
        return False
    windows = ctypes.WinDLL("kernel32")
    windows.OpenProcess.restype = ctypes.c_void_p
    # To end it, to ask when it started, to wait for its end.
    process = ctypes.c_void_p(windows.OpenProcess(0x0001 | 0x1000 | 0x100000, False, said["pid"]))
    if not process:
        return False
    try:
        same = started(process) == said["started"]
        return bool(same and windows.TerminateProcess(process, 1) and windows.WaitForSingleObject(process, 1000) == 0)
    finally:
        windows.CloseHandle(process)
