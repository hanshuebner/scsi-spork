#!/usr/bin/env python3
"""cardbench.py DEV [-w] [--access-only] [--only KEY,...] [--json FILE]: a disk image on the
SD card measured from the host (TST-14, TST-15).

Throughput: sequential O_DIRECT reads (and writes with -w) of 512 B,
4 KiB, 32 KiB and 256 KiB requests, 4 MiB to 32 MiB per size, in MB/s.

Access time: single O_DIRECT requests of 512 B and 4 KiB at random
positions across the whole device, the time from the request to its
completion in ms (median and 95th percentile). It is the time a host
waits for a block it has not asked for before: the command, the card's
read of the block and the data phase. Writes (with -w) write random data
at random positions, so the device's contents are lost.

Prints one line per measurement and with --json writes them as
`sd-<read|write>-<bytes>` (MB/s) and `sd-access-<read|write>-<bytes>-ms`
(median, ms) for hil/perf.py and hil/refbench.sh. A measurement whose
request fails is printed as failed and written as null; the exit code is
then 1. --only measures just the named metrics; `cardbench.py --keys [-w]`
prints the names of all.
"""
import json
import mmap
import os
import random
import statistics
import sys
import time

THROUGHPUT = {512: 4 << 20, 4096: 8 << 20, 32768: 16 << 20, 262144: 32 << 20}
ACCESS_SIZES = (512, 4096)
ACCESSES = 300


def throughput(fd, size, bs, total, write):
    buf = mmap.mmap(-1, bs)
    if write:
        buf.write(os.urandom(bs))
    total = min(total, size // bs * bs)
    t0 = time.monotonic()
    for off in range(0, total, bs):
        (os.pwritev if write else os.preadv)(fd, [buf], off)
    return total / (time.monotonic() - t0) / 1e6


def access(fd, size, bs, write, rnd):
    buf = mmap.mmap(-1, bs)
    if write:
        buf.write(os.urandom(bs))
    t = []
    for _ in range(ACCESSES):
        off = rnd.randrange(size // bs) * bs
        a = time.perf_counter()
        (os.pwritev if write else os.preadv)(fd, [buf], off)
        t.append((time.perf_counter() - a) * 1000)
    t.sort()
    return statistics.median(t), t[int(len(t) * 0.95)]


def keys(write):
    modes = ('read', 'write') if write else ('read',)
    return ([f'sd-{m}-{bs}' for bs in THROUGHPUT for m in modes]
            + [f'sd-access-{m}-{bs}-ms' for bs in ACCESS_SIZES for m in modes])


def main(argv):
    write = '-w' in argv
    if argv[:1] == ['--keys']:
        print(','.join(keys(write)))
        return 0
    dev = argv[0]
    only = set(argv[argv.index('--only') + 1].split(',')) if '--only' in argv else None
    only_access = '--access-only' in argv
    out = argv[argv.index('--json') + 1] if '--json' in argv else None
    size = int(open(f'/sys/block/{os.path.basename(os.path.realpath(dev))}/size').read()) * 512
    fd = os.open(dev, (os.O_RDWR if write else os.O_RDONLY) | os.O_DIRECT)
    modes = ('read', 'write') if write else ('read',)
    got = {}
    failed = False

    def run(key, f, show):
        nonlocal failed
        if only is not None and key not in only:
            return
        try:
            v = f()
        except OSError as e:
            failed = True
            got[key] = None
            print(f'{key}: failed: {e.strerror}')
            return
        got[key] = round(v if isinstance(v, float) else v[0], 2)
        print(show(v))

    try:
        # The reads first: a firmware whose writes fail may fail
        # everything after them.
        for mode in modes:
            if not only_access:
                for bs, total in THROUGHPUT.items():
                    run(f'sd-{mode}-{bs}', lambda: throughput(fd, size, bs, total, mode == 'write'),
                        lambda v: f'{mode:5} bs={bs:>6}: {v:6.2f} MB/s')
            rnd = random.Random(1)
            for bs in ACCESS_SIZES:
                run(f'sd-access-{mode}-{bs}-ms', lambda: access(fd, size, bs, mode == 'write', rnd),
                    lambda v: f'{mode:5} access bs={bs:>6}: {v[0]:6.2f} ms median, {v[1]:6.2f} ms p95')
    finally:
        os.close(fd)
    if out:
        with open(out, 'w') as f:
            json.dump(got, f, indent=2)
    return 1 if failed else 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
