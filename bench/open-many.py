"""E5: time 64 first opens of 256 KiB files, excluding interpreter startup."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import sys
from threading import Barrier
from time import perf_counter

files = sorted(Path(sys.argv[1]).glob("*.pack"))
workers = int(sys.argv[2])
barrier = Barrier(workers + 1)


def opens(batch):
    barrier.wait()
    times = []
    for filename in batch:
        before = perf_counter()
        fd = os.open(filename, os.O_RDONLY)
        times.append((perf_counter() - before) * 1000)
        os.close(fd)
    return times


with ThreadPoolExecutor(workers) as pool:
    tasks = [pool.submit(opens, files[i::workers]) for i in range(workers)]
    start = perf_counter()
    timings = [time for task in tasks for time in task.result()]
    print(json.dumps({"wall_ms": (perf_counter() - start) * 1000, "open_ms": timings}))
