"""Sequential O_DIRECT reads (and writes with -w) of a block device in one
process: throughput per request size."""
import mmap
import os
import sys
import time

dev = sys.argv[1]
write = "-w" in sys.argv
mode = "write" if write else "read"
size = int(open(f"/sys/block/{os.path.basename(dev)}/size").read()) * 512
fd = os.open(dev, (os.O_RDWR if write else os.O_RDONLY) | os.O_DIRECT)
for bs in (512, 4096, 32768, 131072, 262144):
    if bs > size:
        continue
    buf = mmap.mmap(-1, bs)
    total, t0 = 0, time.monotonic()
    while time.monotonic() - t0 < 3:
        for off in range(0, size - bs + 1, bs):
            n = os.pwritev(fd, [buf], off) if write else os.preadv(fd, [buf], off)
            total += n
    dt = time.monotonic() - t0
    print(f"{mode:5} bs={bs:>6}: {total / dt / 1e6:6.2f} MB/s")
