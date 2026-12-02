"""Read process-level counters at a local benchmark boundary on Windows."""

import ctypes
from ctypes import wintypes
from functools import cache
import os


class MemoryCounters(ctypes.Structure):
    _fields_ = [
        ("size", wintypes.DWORD),
        ("page_faults", wintypes.DWORD),
        ("peak_working_set", ctypes.c_size_t),
        ("working_set", ctypes.c_size_t),
        ("peak_paged_pool", ctypes.c_size_t),
        ("paged_pool", ctypes.c_size_t),
        ("peak_nonpaged_pool", ctypes.c_size_t),
        ("nonpaged_pool", ctypes.c_size_t),
        ("pagefile", ctypes.c_size_t),
        ("peak_pagefile", ctypes.c_size_t),
        ("private_bytes", ctypes.c_size_t),
    ]


class IoCounters(ctypes.Structure):
    _fields_ = [
        ("read_operations", ctypes.c_uint64),
        ("write_operations", ctypes.c_uint64),
        ("other_operations", ctypes.c_uint64),
        ("read_bytes", ctypes.c_uint64),
        ("write_bytes", ctypes.c_uint64),
        ("other_bytes", ctypes.c_uint64),
    ]


@cache
def _windows_api():
    if os.name != "nt":
        raise OSError("local performance counters require Windows")

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    psapi = ctypes.WinDLL("psapi", use_last_error=True)
    handle = wintypes.HANDLE
    boolean = wintypes.BOOL
    dword = wintypes.DWORD
    filetime = ctypes.POINTER(wintypes.FILETIME)

    kernel.OpenProcess.argtypes = [dword, boolean, dword]
    kernel.OpenProcess.restype = handle
    kernel.CloseHandle.argtypes = [handle]
    kernel.CloseHandle.restype = boolean
    kernel.GetProcessTimes.argtypes = [handle, filetime, filetime, filetime, filetime]
    kernel.GetProcessTimes.restype = boolean
    kernel.GetProcessIoCounters.argtypes = [handle, ctypes.POINTER(IoCounters)]
    kernel.GetProcessIoCounters.restype = boolean
    psapi.GetProcessMemoryInfo.argtypes = [handle, ctypes.POINTER(MemoryCounters), dword]
    psapi.GetProcessMemoryInfo.restype = boolean
    return kernel, psapi


def _filetime_ns(value: wintypes.FILETIME) -> int:
    return ((value.dwHighDateTime << 32) | value.dwLowDateTime) * 100


def collect_process_counters(pid: int) -> dict[str, int]:
    """Return cumulative counters for a live process owned by this user."""
    kernel, psapi = _windows_api()
    query_limited_information = 0x1000
    vm_read = 0x0010
    process = kernel.OpenProcess(query_limited_information | vm_read, False, pid)
    if not process:
        raise ctypes.WinError(ctypes.get_last_error())

    try:
        created = wintypes.FILETIME()
        exited = wintypes.FILETIME()
        kernel_time = wintypes.FILETIME()
        user_time = wintypes.FILETIME()
        io = IoCounters()
        memory = MemoryCounters()
        memory.size = ctypes.sizeof(memory)
        if not kernel.GetProcessTimes(process, created, exited, kernel_time, user_time):
            raise ctypes.WinError(ctypes.get_last_error())
        if not kernel.GetProcessIoCounters(process, ctypes.byref(io)):
            raise ctypes.WinError(ctypes.get_last_error())
        if not psapi.GetProcessMemoryInfo(process, ctypes.byref(memory), memory.size):
            raise ctypes.WinError(ctypes.get_last_error())

        return {
            "cpu_ns": _filetime_ns(kernel_time) + _filetime_ns(user_time),
            "working_set_bytes": memory.working_set,
            "peak_working_set_bytes": memory.peak_working_set,
            "private_bytes": memory.private_bytes,
            "logical_read_bytes": io.read_bytes,
            "logical_write_bytes": io.write_bytes,
        }
    finally:
        kernel.CloseHandle(process)

