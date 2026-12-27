"""What the bridges of one account and magic tell each other, and the bridge a
latched kill switch leaves behind when quantick dies.

Two closes of one position turn it. So a bridge that is halted writes the time
of each close into a file before it sends it, and the next one, however soon it
starts, waits until that close can no longer fill.

Only one bridge left behind may send, and none beside one with its quantick.
Locks on the same file say so, which the system frees when a process ends. A
bridge with its quantick holds a slot and never waits for another such bridge.
One left behind locks every slot around each send: it cannot once another bridge
has one, and ends.
"""
from __future__ import annotations

import contextlib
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

    def take(self, who: tuple) -> None:
        """Take a slot. Until a bridge left behind is out of the middle of a
        send, what it closes counts as on its way: for as long as a close may
        take to fill, then it hangs and is ended. If the file cannot be used,
        this bridge goes on without."""
        if self.who == who and self.held is not None:
            return
        try:
            self.open(who)
            if not self.got(range(SLOTS_AT, SLOTS_AT + SLOTS)):
                self.until = self.stuck[0] + base.UNSEEN_REST_S
        except OSError as error:
            if not self.alone:
                log("EXEC_KILL_SWITCH_ALONE", reason=type(error).__name__, errno=error.errno, action="go_on")
            self.alone = True

    def work(self, who: tuple) -> bool:
        """For a bridge left behind: whether it is the only one. `Over` once a
        bridge with its quantick is there."""
        self.open(who)
        if self.held is None and not self.got([ONLY_AT]):
            return False
        with self:
            # One may have come, sent a close and gone since the last look.
            self.learn()
            self.write(self.said(self.read().get("sent", 0.0), works=True))
            if not self.mine(self.read()):
                raise Over  # nothing can be written here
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
                if not end(*said.get("works", (0, 0))):
                    raise OSError("another bridge hangs and could not be ended")
                log("EXEC_KILL_SWITCH_STUCK_BRIDGE_ENDED", pid=said["works"][0])
                self.stuck = None
                continue
            if now >= deadline:
                return False
            time.sleep(0.01)
        self.held, self.stuck = at, None
        self.learn()
        return True

    def mine(self, said: dict) -> bool:
        return said.get("pid") == self.me["pid"] and said.get("started") == self.me["started"]

    def learn(self) -> None:
        """Until when the last close by another bridge may still fill."""
        said = self.read()
        if not self.mine(said):
            age = time.time() - said.get("sent", 0.0)
            recent = abs(age) < base.UNSEEN_REST_S  # below 0 the clock was set back
            self.until = time.monotonic() + base.UNSEEN_REST_S - max(age, 0.0) if recent else 0.0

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

    def raw(self) -> bytes:
        os.lseek(self.file, 0, os.SEEK_SET)
        return os.read(self.file, 256)

    def read(self) -> dict:
        try:
            said = json.loads(self.raw())
            whole = {key: int(said[key]) for key in ("pid", "started")}
            whole["works"] = [int(part) for part in said["works"]]
            return {**whole, **{key: float(said[key]) for key in ("sent", "at")}}
        except (ValueError, TypeError, LookupError, OverflowError):
            return {}

    def said(self, sent: float, works: bool = False) -> bytes:
        """This process, when a close was last sent, and which bridge left behind
        `works` here, last seen now: the only one another may have to end."""
        who = list(self.me.values()) if works else self.read().get("works", [0, 0])
        return json.dumps({**self.me, "sent": sent, "at": time.time(), "works": who}).encode()

    def write(self, text: bytes) -> None:
        """A file that cannot be written holds no close back."""
        with contextlib.suppress(OSError):
            os.lseek(self.file, 0, os.SEEK_SET)
            os.write(self.file, text.ljust(256))

    @contextlib.contextmanager
    def closing(self):
        """Around a close: says before it that one goes out now. Yields a list;
        with anything in it the close was refused, and what stood there before
        stands again."""
        refused: list = []
        before = mine = None
        with contextlib.suppress(OSError):
            if self.held is not None:
                before, mine = self.raw(), self.said(time.time())
                self.write(mine)
        yield refused
        with contextlib.suppress(OSError):
            if refused and before is not None and self.raw().rstrip() == mine:
                self.write(before)

    def leave(self) -> None:
        """Quantick is gone: give up the slot."""
        if self.held is not None:
            self.lock(self.held, free=True)
            self.held = None


class Leftover(base.KillSwitch):
    """The kill switch of a bridge whose quantick died. The same sweep."""

    def __init__(self, kill: base.KillSwitch) -> None:
        self.__dict__ = kill.__dict__
        self.left_behind = True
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

    def still(self, terminal, here: dict, orders: list, positions: list) -> bool:
        """Also whether no other bridge was here since this pass began."""
        return super().still(terminal, here, orders, positions) and self.place.mine(self.place.read())

    def send(self, terminal, trade: dict, what: str) -> tuple[int | None, int]:
        with self.place:
            if self.resumed():
                raise Over
            return super().send(terminal, trade, what)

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
        kill.place.leave()
        left, away = Leftover(kill), 0
        # Looks are counted, not time: one slow answer is no closed terminal.
        while not (left.resumed() or left.is_flat()) and away * POLL_S < TERMINAL_GONE_S:
            away = away + 1 if terminal.terminal_info() is None else 0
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


def end(pid: int, since: int) -> bool:
    """End the process `pid` that started at `since`. Only on Windows, as the
    terminal."""
    if os.name != "nt" or not pid:
        return False
    windows = ctypes.WinDLL("kernel32")
    windows.OpenProcess.restype = ctypes.c_void_p
    # To end it, to ask when it started, to wait for its end.
    process = ctypes.c_void_p(windows.OpenProcess(0x0001 | 0x1000 | 0x100000, False, pid))
    if not process:
        return False
    try:
        same = started(process) == since
        return bool(same and windows.TerminateProcess(process, 1) and windows.WaitForSingleObject(process, 1000) == 0)
    finally:
        windows.CloseHandle(process)
