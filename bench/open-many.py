"""E5: time 64 first opens of 256 KiB files, excluding interpreter startup."""
import json
import os
from pathlib import Path
import sys
from threading import Barrier, Thread
from time import perf_counter

files = sorted(Path(sys.argv[1]).glob("*.pack"))
workers = int(sys.argv[2])
barrier = Barrier(workers + 1, timeout=10)
batches = [[] for _ in range(workers)]


def opens(index):
    barrier.wait()
    for filename in files[index::workers]:
        before = perf_counter()
        fd = os.open(filename, os.O_RDONLY)
        batches[index].append((perf_counter() - before) * 1000)
        os.close(fd)


threads = [Thread(target=opens, args=(i,)) for i in range(workers)]
for thread in threads:
    thread.start()
start = perf_counter()
barrier.wait()
for thread in threads:
    thread.join()
print(json.dumps({"wall_ms": (perf_counter() - start) * 1000, "open_ms": sum(batches, [])}))
