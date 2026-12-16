#!/usr/bin/env python3
"""SD card survey (TST-16): rank cards by the access times that matter to
the firmware, on a computer with a card reader (macOS or Linux).

Writes a test file into a directory on the mounted card, measures with the
operating system's cache bypassed (F_NOCACHE on macOS, O_DIRECT on Linux):

- sequential write and read of the file in 256 KiB requests (MB/s), with
  the data compared;
- 300 reads of 512 bytes and 300 of 4 KiB at random positions (median,
  95th percentile, ms);
- the same for writes into the file, which is already allocated, so only
  data blocks change.

Removes the file at the end (unless --keep) and appends one JSON line per
card to --out. Needs only free space on the card; nothing else on it is
touched. Standard library only.

    python3 tools/sdcard-survey.py --label 07-sandisk-max-64 /Volumes/CARD

--batch numbers the cards itself (one more than the highest number in
--out) and asks for one card after the other: insert the card, it is
measured as soon as its volume mounts, ejected, and the next number is
asked for. Ctrl-C ends the series.

    python3 tools/sdcard-survey.py --batch
"""

import argparse
import hashlib
import json
import mmap
import os
import random
import statistics
import subprocess
import sys
import time

DARWIN = sys.platform == "darwin"
CHUNK = 256 * 1024
NAME = "spork-survey.bin"


def open_direct(path, flags):
    if not DARWIN:
        flags |= os.O_DIRECT
    fd = os.open(path, flags, 0o644)
    if DARWIN:
        import fcntl

        fcntl.fcntl(fd, getattr(fcntl, "F_NOCACHE", 48), 1)
        fcntl.fcntl(fd, getattr(fcntl, "F_RDAHEAD", 45), 0)
    return fd


def full_sync(fd):
    if DARWIN:
        import fcntl

        fcntl.fcntl(fd, getattr(fcntl, "F_FULLFSYNC", 51))
    else:
        os.fsync(fd)


def ms_stats(times):
    times = sorted(times)
    return {
        "median": round(statistics.median(times) * 1000, 3),
        "p95": round(times[int(len(times) * 0.95) - 1] * 1000, 3),
        "max": round(times[-1] * 1000, 3),
    }


def random_offsets(rng, size, length, count):
    blocks = (size - length) // 512
    return [rng.randrange(blocks) * 512 for _ in range(count)]


def survey(directory, size_mb, count, seed):
    path = os.path.join(directory, NAME)
    size = size_mb * 1024 * 1024
    buf = mmap.mmap(-1, CHUNK)  # page aligned, as O_DIRECT needs
    view = memoryview(buf)
    rng = random.Random(seed)
    result = {}

    # Sequential write of random data.
    digest = hashlib.sha256()
    fd = open_direct(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC)
    try:
        start = time.perf_counter()
        for off in range(0, size, CHUNK):
            data = rng.randbytes(CHUNK)
            digest.update(data)
            buf[:] = data
            os.pwrite(fd, view, off)
        full_sync(fd)
        result["seq-write-mbs"] = round(size / (time.perf_counter() - start) / 1e6, 2)
    finally:
        os.close(fd)

    # Sequential read, compared with what was written.
    check = hashlib.sha256()
    fd = open_direct(path, os.O_RDONLY)
    try:
        start = time.perf_counter()
        for off in range(0, size, CHUNK):
            if os.preadv(fd, [view], off) != CHUNK:
                raise SystemExit(f"short read at {off}")
            check.update(view)
        result["seq-read-mbs"] = round(size / (time.perf_counter() - start) / 1e6, 2)
        result["data-equal"] = check.digest() == digest.digest()

        for length in (512, 4096):
            part = view[:length]
            times = []
            for off in random_offsets(rng, size, length, count):
                t = time.perf_counter()
                os.preadv(fd, [part], off)
                times.append(time.perf_counter() - t)
            result[f"read-{length}-ms"] = ms_stats(times)
    finally:
        os.close(fd)

    # Random writes in place.
    fd = open_direct(path, os.O_WRONLY)
    try:
        for length in (512, 4096):
            part = view[:length]
            times = []
            for off in random_offsets(rng, size, length, count):
                t = time.perf_counter()
                os.pwrite(fd, part, off)
                times.append(time.perf_counter() - t)
            result[f"write-{length}-ms"] = ms_stats(times)
        full_sync(fd)
    finally:
        os.close(fd)
    return path, result


def report(label, result):
    print(f"{label}: data {'equal' if result['data-equal'] else 'DIFFERENT'}")
    print(f"  sequential  write {result['seq-write-mbs']:7.2f} MB/s   read {result['seq-read-mbs']:7.2f} MB/s")
    for kind in ("read", "write"):
        for length in (512, 4096):
            s = result[f"{kind}-{length}-ms"]
            print(f"  random {kind:5} {length:5} B  median {s['median']:7.3f} ms  p95 {s['p95']:7.3f}  max {s['max']:7.3f}")
    if result["read-512-ms"]["median"] < 0.05:
        print("  warning: reads under 50 µs come from a cache, not from the card")


def measure(args, directory, label, extra=None):
    """Survey one card, append its record; True when the data compared equal."""
    path, result = survey(directory, args.size_mb, args.count, args.seed)
    if not args.keep:
        os.remove(path)
    record = {"label": label, "platform": sys.platform, "time": time.strftime("%Y-%m-%dT%H:%M:%S")}
    record.update(extra or {})
    record.update(result)
    with open(args.out, "a") as f:
        f.write(json.dumps(record) + "\n")
    report(label, result)
    return result["data-equal"]


def volumes():
    """Mount points of removable volumes."""
    if DARWIN:
        return {os.path.join("/Volumes", v) for v in os.listdir("/Volumes")
                if not os.path.islink(os.path.join("/Volumes", v))}
    found = set()
    with open("/proc/mounts") as f:
        for line in f:
            mnt = line.split()[1].replace("\\040", " ")
            if mnt.startswith(("/media/", "/run/media/")):
                found.add(mnt)
    return found


def eject(volume):
    cmd = ["diskutil", "eject", volume] if DARWIN else ["umount", volume]
    if subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode:
        print(f"  could not eject {volume}; eject it by hand")


def next_number(out):
    highest = 0
    try:
        with open(out) as f:
            for line in f:
                label = json.loads(line).get("label", "")
                head = label.split("-")[0]
                if head.isdigit():
                    highest = max(highest, int(head))
    except FileNotFoundError:
        pass
    return highest + 1


def batch(args):
    number = args.start or next_number(args.out)
    known = volumes()
    print(f"Results go to {args.out}. Ctrl-C ends the series.")
    try:
        while True:
            print(f"\nInsert card {number:02d} (write {number:02d} on it).")
            while True:
                new = volumes() - known
                if new:
                    break
                time.sleep(0.5)
                known &= volumes()  # a volume removed and inserted again counts as new
            volume = sorted(new)[0]
            time.sleep(1)  # let the mount settle
            label = f"{number:02d}"
            print(f"Card {label} is {volume}; measuring…")
            try:
                measure(args, volume, label, {"volume": os.path.basename(volume)})
            except (OSError, SystemExit) as e:
                print(f"  card {label} failed: {e}")
            eject(volume)
            print(f"Remove card {label}.")
            while volume in volumes():
                time.sleep(0.5)
            known = volumes()
            number += 1
    except KeyboardInterrupt:
        print("\nSeries ended.")


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("directory", nargs="?", help="a directory on the mounted card")
    p.add_argument("--label", help="the card's label, e.g. 07-sandisk-max-64")
    p.add_argument("--batch", action="store_true", help="number the cards and ask for one after the other")
    p.add_argument("--start", type=int, help="with --batch: the first card's number")
    p.add_argument("--size-mb", type=int, default=128, help="test file size (default 128)")
    p.add_argument("--count", type=int, default=300, help="random requests per size")
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--out", default="sdcard-survey.jsonl", help="JSON lines file to append to")
    p.add_argument("--keep", action="store_true", help="leave the test file on the card")
    args = p.parse_args()

    if args.batch:
        batch(args)
    elif args.directory and args.label:
        if not measure(args, args.directory, args.label):
            sys.exit(1)
    else:
        p.error("give DIRECTORY and --label, or --batch")


if __name__ == "__main__":
    main()
