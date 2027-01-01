#!/usr/bin/env python3
"""What the `metatrader5` plugin starts instead of the bridge itself.

    python quantick_plugin_bridge.py --exit-with PID --symbol WINQ26 --port 9100
    python quantick_plugin_bridge.py --exit-with PID query symbols
    python quantick_plugin_bridge.py --exit-with PID export --symbol WINQ26 ...

The first form is `quantick_bridge.py`, the second `quantick_plugin_query.py`,
the third `../tools/export_session.py`, each with its own arguments. Each ends when process PID does, however it
ends: a killed plugin leaves no bridge running.
"""
from __future__ import annotations

import os
import sys
import threading
import time

#: The access right that only lets a process be waited for.
SYNCHRONIZE = 0x00100000
INFINITE = 0xFFFFFFFF


def exit_with(pid: int) -> None:
    """End this process once process `pid` has ended.

    A thread that watches the process, not one that reads stdin: on Windows a
    read left pending on a pipe can hang the load of the libraries MetaTrader5
    needs.
    """
    if os.name == "nt":
        import ctypes
        from ctypes import wintypes

        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel.OpenProcess.restype = wintypes.HANDLE
        kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
        kernel.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
        handle = kernel.OpenProcess(SYNCHRONIZE, False, pid)
        if not handle:
            os._exit(0)  # already gone

        def wait() -> None:
            kernel.WaitForSingleObject(handle, INFINITE)
            os._exit(0)

    else:

        def wait() -> None:
            while os.getppid() == pid:
                time.sleep(0.2)
            os._exit(0)

    threading.Thread(target=wait, daemon=True).start()


def main(argv: list[str]) -> int:
    if argv[:1] == ["--exit-with"]:
        exit_with(int(argv[1]))
        argv = argv[2:]
    if argv[:1] == ["query"]:
        import quantick_plugin_query

        return quantick_plugin_query.main(argv[1:])
    if argv[:1] == ["export"]:
        tools = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "tools")
        sys.path.insert(0, os.path.normpath(tools))
        import export_session

        sys.argv = [export_session.__file__, *argv[1:]]
        return export_session.main()
    import quantick_bridge

    sys.argv = [quantick_bridge.__file__, *argv]
    return quantick_bridge.main()


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
