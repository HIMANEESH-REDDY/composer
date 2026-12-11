"""Windows admission control for the pinned local CPU encoder.

No process termination, model unloading, or persistent OS changes.
This is admission control, not a memory reservation or global scheduler.
"""
import ctypes
import sys

NIGHTJAR_MIN_FREE_BYTES = 1536 * 1024 * 1024

def windows_available_memory():
    if sys.platform != "win32":
        return None

    class MemoryStatus(ctypes.Structure):
        _fields_ = [
            ("length", ctypes.c_uint32),
            ("load", ctypes.c_uint32),
            ("total_phys", ctypes.c_uint64),
            ("avail_phys", ctypes.c_uint64),
            ("total_page_file", ctypes.c_uint64),
            ("avail_page_file", ctypes.c_uint64),
            ("total_virtual", ctypes.c_uint64),
            ("avail_virtual", ctypes.c_uint64),
            ("avail_extended_virtual", ctypes.c_uint64),
        ]

    status = MemoryStatus()
    status.length = ctypes.sizeof(status)
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    query = kernel.GlobalMemoryStatusEx
    query.argtypes = [ctypes.POINTER(MemoryStatus)]
    query.restype = ctypes.c_int
    if not query(ctypes.byref(status)):
        raise ctypes.WinError(ctypes.get_last_error())
    return min(status.avail_phys, status.avail_page_file)

def require_nightjar_headroom(probe=windows_available_memory):
    available = probe()
    if available is None:
        return  # No platform-specific admission claim outside Windows.
    if available < NIGHTJAR_MIN_FREE_BYTES:
        raise RuntimeError(
            "COMPOSER_MEMORY_PRESSURE: "
            f"{available // (1024 * 1024)} MiB available; "
            f"require {NIGHTJAR_MIN_FREE_BYTES // (1024 * 1024)} MiB "
            "before local NightJar inference. Retry when other workloads finish."
        )


# The same bounded transport serves the one-shot and session backends.
def semantic_requests(payload):
    import json
    from pathlib import Path
    session = payload.startswith("@session:")
    if session:
        with Path(payload[len("@session:"):]).open("rb") as handle:
            raw = handle.read(4 * 1024 * 1024 + 1)
        if len(raw) > 4 * 1024 * 1024:
            raise ValueError("semantic session input exceeds limit")
        requests = json.loads(raw)
    else:
        requests = [json.loads(payload)]
    if not isinstance(requests, list) or not 1 <= len(requests) <= 512:
        raise ValueError("invalid semantic session batch count")
    for row in requests:
        if not isinstance(row, list) or len(row) != 2:
            raise ValueError("invalid semantic request")
        query, docs = row
        if (not isinstance(query, str) or not 1 <= len(query) <= 512
            or not isinstance(docs, list) or not 1 <= len(docs) <= 8
            or any(not isinstance(d, str) or len(d) > 2048 for d in docs)):
            raise ValueError("invalid semantic inference batch")
    return session, requests


def peak_working_set_bytes():
    if sys.platform == "win32":
        class Counters(ctypes.Structure):
            _fields_ = [("cb", ctypes.c_uint32), ("faults", ctypes.c_uint32)] + [
                (name, ctypes.c_size_t) for name in (
                    "peak_working_set", "working_set", "quota_peak_paged",
                    "quota_paged", "quota_peak_nonpaged", "quota_nonpaged",
                    "pagefile", "peak_pagefile",
                )
            ]
        counter = Counters()
        counter.cb = ctypes.sizeof(counter)
        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel.GetCurrentProcess.restype = ctypes.c_void_p
        psapi = ctypes.WinDLL("psapi", use_last_error=True)
        fn = psapi.GetProcessMemoryInfo
        fn.argtypes = [ctypes.c_void_p, ctypes.POINTER(Counters), ctypes.c_uint32]
        fn.restype = ctypes.c_int
        if fn(kernel.GetCurrentProcess(), ctypes.byref(counter), counter.cb):
            return counter.peak_working_set
        return None
    try:
        import resource
        value = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
        return value if sys.platform == "darwin" else value * 1024
    except (ImportError, OSError):
        return None


def emit_semantic_results(is_session, requests, infer, started):
    import json
    import time
    results = []
    for query, docs in requests:
        # Recheck host memory during long sessions; do not keep allocating
        # inference tensors when another workload consumes available memory.
        require_nightjar_headroom()
        results.append(infer(query, docs))
    if is_session:
        print(json.dumps({
            "batches": results,
            "model_loads": 1,
            "elapsed_seconds": time.monotonic() - started,
            "peak_working_set_bytes": peak_working_set_bytes(),
        }, allow_nan=False))
    else:
        print(json.dumps(results[0], allow_nan=False))
