"""Attach to a MetaTrader 5 terminal that is already running, never another.

`MetaTrader5.initialize()` launches the terminal when it has to, and takes no
argument that says not to. A read of symbols or of past days must open nothing,
so it asks Windows which terminals run and names one of those to `initialize`.
"""
from __future__ import annotations

import os

#: Said in place of the package's error when no terminal runs.
NOT_OPEN = "the terminal is not open"
#: The 64-bit terminal. `terminal.exe` is MetaTrader 4's name too.
TERMINAL_EXE = "terminal64.exe"


def attached(mt5, paths):
    """Each of `paths` that `mt5` attaches to, detached before the next."""
    for path in paths:
        if mt5.initialize(path):
            yield path
            mt5.shutdown()


def attach(mt5, symbol: str | None = None) -> tuple[int | None, str] | None:
    """Initialize `mt5` on a running terminal, the first that lists `symbol`
    when several run, else the first. `None` once attached, else the
    `(code, message)` to report; `code` is `None` when no terminal runs.
    """
    paths = running_terminals()
    if not paths:
        return None, NOT_OPEN
    first = None
    # Not `attached`: the terminal chosen stays attached.
    for path in paths:
        if not mt5.initialize(path):
            continue
        if symbol is None or len(paths) == 1 or mt5.symbol_info(symbol) is not None:
            return None
        first = first or path
        mt5.shutdown()
    # None lists it: the caller says so, of the first.
    if first is not None and mt5.initialize(first):
        return None
    return mt5.last_error()


def running_terminals(name: str = TERMINAL_EXE) -> list[str]:
    """The full paths of the running programs called `name`, sorted. None off
    Windows, the only system the package exists for.
    """
    if os.name != "nt":
        return []
    import ctypes
    from ctypes import wintypes

    class Entry(ctypes.Structure):
        _fields_ = [
            ("size", wintypes.DWORD),
            ("usage", wintypes.DWORD),
            ("pid", wintypes.DWORD),
            ("heap", ctypes.c_size_t),
            ("module", wintypes.DWORD),
            ("threads", wintypes.DWORD),
            ("parent", wintypes.DWORD),
            ("priority", wintypes.LONG),
            ("flags", wintypes.DWORD),
            ("exe", wintypes.WCHAR * 260),
        ]

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
    kernel.CreateToolhelp32Snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
    kernel.Process32FirstW.argtypes = [wintypes.HANDLE, ctypes.POINTER(Entry)]
    kernel.Process32NextW.argtypes = [wintypes.HANDLE, ctypes.POINTER(Entry)]
    kernel.OpenProcess.restype = wintypes.HANDLE
    kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel.QueryFullProcessImageNameW.argtypes = [
        wintypes.HANDLE,
        wintypes.DWORD,
        wintypes.LPWSTR,
        ctypes.POINTER(wintypes.DWORD),
    ]
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]

    snapshot = kernel.CreateToolhelp32Snapshot(0x2, 0)  # TH32CS_SNAPPROCESS
    if snapshot == wintypes.HANDLE(-1).value:
        return []
    paths = set()
    try:
        entry = Entry(size=ctypes.sizeof(Entry))
        more = kernel.Process32FirstW(snapshot, ctypes.byref(entry))
        while more:
            if entry.exe.lower() == name.lower():
                # PROCESS_QUERY_LIMITED_INFORMATION: the path and nothing else.
                process = kernel.OpenProcess(0x1000, False, entry.pid)
                if process:
                    path = ctypes.create_unicode_buffer(32_768)
                    length = wintypes.DWORD(len(path))
                    if kernel.QueryFullProcessImageNameW(process, 0, path, ctypes.byref(length)):
                        paths.add(path.value)
                    kernel.CloseHandle(process)
            more = kernel.Process32NextW(snapshot, ctypes.byref(entry))
    finally:
        kernel.CloseHandle(snapshot)
    return sorted(paths)
