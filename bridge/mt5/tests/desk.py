"""A broker account that several real bridge processes share, and what starts
those processes. For `test_outlives_app.py`; no tests of its own.

`Desk` serves one terminal over a socket and is the only place its state lives.
A bridge is the real script in a process of its own (`python desk.py ...`),
its terminal package a stand-in that passes every call to the `Desk`.
"""

from __future__ import annotations

import importlib
import json
import os
import signal
import socket
import subprocess
import sys
import threading
import time
import types
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from harness import BRIDGE_DIR  # noqa: E402  (it also keeps the real package out)

MAGIC = 7_710_001
SECRET = "0123456789abcdef" * 4
#: The bridge's waits, in the same proportion and short enough for a test.
QUICK = {
    "quantick_bridge_kill": {
        "HALT_RETRY_S": 0.1, "CLOSE_RESTING_S": 0.6, "UNSEEN_FIRST_S": 1.2, "UNSEEN_REST_S": 2.4,
    },
    "quantick_bridge_leftover": {"POLL_S": 0.03, "TERMINAL_GONE_S": 1.0},
}


def ns(**fields):
    return types.SimpleNamespace(**fields)


class Desk:
    """One netting account. A close fills `delay` seconds after it was sent and
    is listed nowhere until then; what fills is applied to what is open then."""

    last_login = 1_000_000

    def __init__(self, folder: Path, delay: float = 0.0, **net: float) -> None:
        Desk.last_login += 1
        self.account = {"login": Desk.last_login, "server": "Stand-in", "margin_mode": 1}
        self.folder, self.delay = Path(folder) / str(Desk.last_login), delay
        self.folder.mkdir()
        self.halt_file = self.folder / "kill-switch.halt"
        (self.folder / "secret").write_text(SECRET)
        self.lock = threading.RLock()
        self.net = net or {"WINZ26": 2.0}
        self.foreign = {"DOLZ26": 1.0}
        self.orders = {900: "WDOZ26", 901: "WINZ26"}
        self.due: list[tuple[float, str, float]] = []
        #: Every close and cancel taken, by the process that sent it.
        self.sent: list[tuple[int, dict]] = []
        self.turned = self.refuses = False
        #: How long the terminal takes to answer a send.
        self.answers_after = 0.0
        self.running = True
        #: Bridges whose terminal answers nothing any more.
        self.blind: set[int] = set()
        self.connected: set[int] = set()
        self.met: set[int] = set()
        self.on_send = lambda pid: None
        self.server = socket.create_server(("127.0.0.1", 0))  # a port the system picks
        threading.Thread(target=self.serve, daemon=True).start()

    def halt(self, *others: dict) -> None:
        named = [{key: a[key] for key in ("login", "server")} for a in (self.account, *others)]
        self.halt_file.write_text("halted\n" + json.dumps(named) + "\n")

    def settle(self) -> None:
        for fill in [f for f in self.due if f[0] <= time.monotonic()]:
            self.due.remove(fill)
            before = self.net.get(fill[1], 0.0)
            self.net[fill[1]] = after = before + fill[2]
            self.turned = self.turned or before * after < 0 or before == 0

    def flat(self) -> bool:
        with self.lock:
            self.settle()
            return not any(self.net.values()) and not self.due

    def senders(self) -> set[int]:
        return {pid for pid, _ in self.sent}

    # -- the terminal ------------------------------------------------------

    def serve(self) -> None:
        while True:
            link, _ = self.server.accept()
            threading.Thread(target=self.answer, args=(link,), daemon=True).start()

    def answer(self, link: socket.socket) -> None:
        pid = 0
        try:
            with link, link.makefile("rw", encoding="ascii") as lines:
                pid = int(lines.readline())
                self.connected.add(pid)
                self.met.add(pid)
                for line in lines:
                    name, args = json.loads(line)
                    if name == "order_send":
                        reply = self.order_send(pid, args)
                    else:
                        with self.lock:
                            self.settle()
                            reply = getattr(self, name)(args) if self.running and pid not in self.blind else None
                    lines.write(json.dumps(reply) + "\n")
                    lines.flush()
        except OSError:
            pass
        finally:
            self.connected.discard(pid)

    def account_info(self, _args):
        fixed = {"company": "", "trade_mode": 0, "balance": 1.0, "currency": "BRL"}
        return {**fixed, **self.account}

    def terminal_info(self, _args):
        return {"data_path": str(self.folder)}

    def symbol_info(self, _args):
        return {"digits": 0, "visible": True}

    def symbol_info_tick(self, _args):
        return {"bid": 100.0, "ask": 105.0, "time_msc": 1}

    def history_deals_get(self, _args):
        return []

    history_orders_get = history_deals_get

    def positions_get(self, args):
        held = [(net, symbol, MAGIC) for symbol, net in self.net.items()] + [(net, symbol, 5) for symbol, net in self.foreign.items()]
        found = [
            {"ticket": 79 if magic != MAGIC else 77 if net > 0 else 78, "symbol": symbol, "type": int(net < 0), "volume": abs(net), "magic": magic,
             "price_open": 100.0, "sl": 0.0, "tp": 0.0, "time_msc": 1}
            for net, symbol, magic in held if net
        ]
        return self.wanted(found, args)

    def orders_get(self, args):
        found = [
            {"ticket": ticket, "symbol": symbol, "type": 2, "volume_current": 1.0, "magic": MAGIC,
             "price_open": 90.0, "sl": 0.0, "tp": 0.0, "time_setup_msc": 1}
            for ticket, symbol in self.orders.items()
        ]
        return self.wanted(found, args)

    @staticmethod
    def wanted(found, args):
        return [line for line in found if all(line[key] == value for key, value in args.items())]

    def order_send(self, pid, trade):
        with self.lock:
            self.sent.append((pid, trade))
            code = 10018 if self.refuses else 10009
            if code == 10009 and trade["action"] == 8:
                self.orders.pop(trade["order"], None)
            elif code == 10009:
                volume = trade["volume"] if trade["type"] == 0 else -trade["volume"]
                self.due.append((time.monotonic() + self.delay, trade["symbol"], volume))
        self.on_send(pid)
        time.sleep(self.answers_after)
        return {"retcode": code, "comment": "", "order": 0, "deal": 0, "volume": 0.0, "price": 0.0}


def wait_for(true, what: str, seconds: float = 25.0) -> bool:
    deadline = time.monotonic() + seconds
    while not true():
        if time.monotonic() > deadline:
            raise TimeoutError(what)
        time.sleep(0.01)
    return True


def end(pid: int) -> None:
    """As the system or a user ends a process: at once, with no last word."""
    try:
        os.kill(pid, getattr(signal, "SIGKILL", signal.SIGTERM))
    except OSError:
        pass  # it ended first


def freeze(pid: int, thaw: bool = False) -> None:
    """Stop a process where it is, as a hang does, or let it go on."""
    if os.name != "nt":
        os.kill(pid, signal.SIGCONT if thaw else signal.SIGSTOP)
        return
    import ctypes  # noqa: PLC0415

    windows, inner = ctypes.WinDLL("kernel32"), ctypes.WinDLL("ntdll")
    windows.OpenProcess.restype = ctypes.c_void_p
    process = ctypes.c_void_p(windows.OpenProcess(0x0800, False, pid))  # PROCESS_SUSPEND_RESUME
    assert process.value and (inner.NtResumeProcess if thaw else inner.NtSuspendProcess)(process) == 0, pid
    windows.CloseHandle(process)


class App:
    """A quantick in a process of its own, so that its death is a real one: it
    listens, starts its bridge as the app does and reads its output."""

    def __init__(self, desk: Desk, state: Path | None = None, launcher: str = "", magic: int = MAGIC) -> None:
        self.desk, self.launcher, self.known = desk, launcher, set(desk.connected)
        self.process = python(
            "app", desk, launcher, str(magic),
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, env={**os.environ, **({"LOCALAPPDATA": str(state)} if state else {})},
        )
        self.started = self.hears()
        self.bridge = self.started
        self.asked = 0

    def hears(self):
        return json.loads(self.process.stdout.readline())

    def meet(self) -> "App":
        """Until the bridge has dialled and answered."""
        before = self.known
        reply = self.ask(type="watch", symbol="WINZ26", halts_by_account=True)
        assert reply.get("watching") == "WINZ26", reply
        if self.launcher:
            # What was started only starts the bridge.
            self.bridge = max(self.desk.connected - before)
        return self

    def ask(self, **request) -> dict:
        self.asked += 1
        self.process.stdin.write(json.dumps({"id": f"r-{self.asked}", **request}).encode() + b"\n")
        self.process.stdin.flush()
        return self.hears()

    def close_position(self, volume: str = "2") -> dict:
        here = {key: self.desk.account[key] for key in ("login", "server")}
        return self.ask(type="close", position=77, volume=volume, deviation=1, magic=MAGIC, account=here, exit=True)

    def die(self) -> None:
        self.process.kill()
        self.process.wait()


def python(role: str, desk: Desk, *args: str, **pipes) -> subprocess.Popen:
    port = str(desk.server.getsockname()[1])
    return subprocess.Popen([sys.executable, __file__, role, port, str(desk.folder), *args], **pipes)


def start_bridge(
    desk_port: str, folder: str, port: int, script: str = "exec", launcher: str = "", magic: str = str(MAGIC), **pipes
) -> subprocess.Popen:
    started = [launcher, f"-{sys.version_info.major}.{sys.version_info.minor}"] if launcher else [sys.executable]
    args = [*started, __file__, script, desk_port, folder, "--port", str(port), "--retry-seconds", "0.1"]
    if script == "exec":
        args += ["--secret-file", f"{folder}/secret", "--halt-file", f"{folder}/kill-switch.halt", "--magic", magic, "--poll-ms", "10"]
    else:
        args += ["--symbol", "WINZ26", "--utc-offset-s", "0", "--clock-cache", f"{folder}/clock.json"]
    return subprocess.Popen(args, stdin=subprocess.DEVNULL, **pipes)


def be_app(desk_port: str, folder: str, launcher: str, magic: str) -> None:
    server = socket.create_server(("127.0.0.1", 0))
    port = server.getsockname()[1]
    bridge = start_bridge(desk_port, folder, port, launcher=launcher, magic=magic, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    print(json.dumps(bridge.pid), flush=True)
    link, _ = server.accept()
    deaf = threading.Event()

    def read(pipe):
        while not deaf.is_set() and pipe.readline():
            pass
        pipe.close()

    for pipe in (bridge.stdout, bridge.stderr):
        threading.Thread(target=read, args=(pipe,), daemon=True).start()
    lines = link.makefile("rb")
    for request in sys.stdin.buffer:
        if b"end_bridge" in request:
            bridge.kill()  # as the app does when it is closed
            print(json.dumps(bridge.wait()), flush=True)
            break
        if b"stop_reading" in request:
            deaf.set()
            print("{}", flush=True)
            continue
        if b"hang_up" in request:
            link.shutdown(socket.SHUT_RDWR)
            server.close()
            print("{}", flush=True)
            continue
        link.sendall(request)
        wanted = json.loads(request)["id"]
        for line in lines:
            if line.startswith(b"{") and json.loads(line).get("id") == wanted:
                print(line.decode().strip(), flush=True)
                break


def be_bridge(script: str, desk_port: str, folder: str, *args: str) -> None:
    """The real script, its terminal this stand-in and never the real one."""
    link = socket.create_connection(("127.0.0.1", int(desk_port)))
    lines = link.makefile("rw", encoding="ascii")
    lines.write(f"{os.getpid()}\n")

    def call(name, args):
        lines.write(json.dumps([name, args]) + "\n")
        lines.flush()
        return json.loads(lines.readline(), object_hook=lambda fields: ns(**fields))

    terminal = types.ModuleType("MetaTrader5")
    terminal.stand_in = True
    for name in ("account_info", "terminal_info", "symbol_info", "symbol_info_tick", "history_deals_get", "history_orders_get", "positions_get", "orders_get"):
        setattr(terminal, name, lambda *_, name=name, **wanted: call(name, wanted))
    terminal.order_send = lambda trade: call("order_send", trade)
    terminal.initialize = terminal.symbol_select = lambda *_: True
    terminal.last_error = lambda: (-1, "stand-in")
    terminal.shutdown = lambda: None
    sys.modules["MetaTrader5"] = terminal
    sys.path.insert(0, str(BRIDGE_DIR))
    for name, waits in QUICK.items():
        module = importlib.import_module(name)
        for constant, seconds in waits.items():
            assert hasattr(module, constant), constant
            setattr(module, constant, seconds)
    bridge = importlib.import_module("quantick_bridge_exec" if script == "exec" else "quantick_bridge")
    assert bridge.mt5.stand_in and importlib.import_module("quantick_bridge_core").mt5 is terminal
    sys.argv = [bridge.__file__, *args]
    sys.exit(bridge.main())


if __name__ == "__main__":
    be_app(*sys.argv[2:]) if sys.argv[1] == "app" else be_bridge(*sys.argv[1:])
