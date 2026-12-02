#!/usr/bin/env python3
"""soak.py MINUTES [SEED]: load and robustness test against the board on the
rig, for unattended runs (overnight). Holds no lock itself: run it under
`flock -o /run/lock/spork-board.lock`, in slices, so the HIL runner gets the
board in between.

Rounds, chosen at random until MINUTES are up:
- data: random offsets, sizes and alignments written and read back with
  O_DIRECT on the RAM disk (ID 3) and the card image (ID 4);
- rate: a new min_period for ID 3 and ID 4 (50, 100, 200 ns or async);
- commands: INQUIRY, MODE SENSE (all pages, both lengths), MODE SELECT of
  the MODE SENSE data, REQUEST SENSE, TEST UNIT READY, READ CAPACITY;
- garbage: random CDBs (unknown opcodes, random fields and allocation
  lengths), each must end with a status, never hang;
- tape: records, filemarks, rewinds and spacing on ID 5 with read-back.

Every failure is printed with the round number, its kind and details; at
the end a summary line. Exit status 1 if anything failed. A target that
stops answering ends the run (exit 2).
"""

import mmap
import os
import random
import subprocess
import sys
import time



def adapter():
    """SCSI host number of the AHA-2940UW (driver aic7xxx)."""
    for name in sorted(os.listdir("/sys/class/scsi_host")):
        try:
            if open(f"/sys/class/scsi_host/{name}/proc_name").read().strip() == "aic7xxx":
                return int(name[4:])
        except OSError:
            pass
    sys.exit("no aic7xxx adapter")


H = adapter()
HOST = f"/sys/class/scsi_host/host{H}"


def dev_of(addr):
    try:
        return "/dev/" + os.listdir(f"/sys/bus/scsi/devices/{addr}/block")[0]
    except OSError:
        return None


def sg_of(addr):
    try:
        return "/dev/" + os.listdir(f"/sys/bus/scsi/devices/{addr}/scsi_generic")[0]
    except OSError:
        return None


def tape_of(addr):
    try:
        names = os.listdir(f"/sys/bus/scsi/devices/{addr}/scsi_tape")
        return "/dev/n" + sorted(n for n in names if n.startswith("st"))[0]
    except (OSError, IndexError):
        return None


def sudo(*args, data=None, timeout=60):
    return subprocess.run(["sudo", "-n", *args], input=data, capture_output=True, timeout=timeout)


def scan(target):
    addr = f"{H}:0:{target}:0"
    if not os.path.exists(f"/sys/bus/scsi/devices/{addr}"):
        sudo("tee", f"{HOST}/scan", data=f"0 {target} 0".encode())
    return addr


def set_rate(target, ns):
    spi = f"/sys/class/spi_transport/target{H}:0:{target}"
    if not os.path.exists(spi):
        return
    if ns == 0:
        sudo("tee", f"{spi}/offset", data=b"0")
    else:
        sudo("tee", f"{spi}/offset", data=b"8")
        sudo("tee", f"{spi}/min_period", data=str(ns // 4).encode())
    sudo("tee", f"{spi}/revalidate", data=b"1")


class Soak:
    def __init__(self, minutes, seed):
        self.end = time.time() + minutes * 60
        self.rng = random.Random(seed)
        self.seed = seed
        self.failures = 0
        self.rounds = 0
        self.counts = {}

    def fail(self, kind, detail):
        self.failures += 1
        print(f"FAIL round {self.rounds} {kind}: {detail}", flush=True)

    def data(self, target):
        dev = dev_of(scan(target))
        if not dev:
            return self.fail("data", f"ID {target} has no block device")
        size = int(open(f"/sys/block/{os.path.basename(dev)}/size").read()) * 512
        length = self.rng.choice([512, 1024, 4096, 8192, 32768, 65536, 131072, 262144])
        length = min(length, size)
        offset = self.rng.randrange(0, size - length + 1, 512)
        payload = os.urandom(length)
        buf = mmap.mmap(-1, length)
        buf.write(payload)
        try:
            fd = os.open(dev, os.O_RDWR | os.O_DIRECT)
            try:
                os.pwritev(fd, [buf], offset)
                back = mmap.mmap(-1, length)
                os.preadv(fd, [back], offset)
            finally:
                os.close(fd)
        except OSError as e:
            return self.fail("data", f"ID {target} {length} B at {offset}: {e}")
        if back[:] != payload:
            first = next(i for i in range(length) if back[i] != payload[i])
            self.fail("data", f"ID {target} {length} B at {offset}: differs from byte {first}")

    def rate(self):
        ns = self.rng.choice([0, 200, 200, 100, 50])
        for t in (3, 4):
            set_rate(t, ns)

    def commands(self, target):
        sg = sg_of(scan(target))
        if not sg:
            return self.fail("commands", f"ID {target} has no sg device")
        cdbs = [
            "12 00 00 00 24 00", "12 00 00 00 ff 00", "00 00 00 00 00 00",
            "03 00 00 00 12 00", "25 00 00 00 00 00 00 00 00 00",
            "1a 00 3f 00 ff 00", "1a 08 3f 00 ff 00", "5a 00 3f 00 00 00 00 01 00 00",
        ]
        for cdb in self.rng.sample(cdbs, 4):
            r = sudo("sg_raw", "-b", "-r", "255", sg, *cdb.split(), timeout=30)
            if r.returncode not in (0, 97, 98, 99) and b"Sense" not in r.stderr:
                self.fail("commands", f"ID {target} {cdb}: rc {r.returncode} {r.stderr[:120]!r}")
        # MODE SENSE data back in MODE SELECT (TGT-172).
        r = sudo("sg_raw", "-b", "-r", "255", sg, "1a", "00", "3f", "00", "ff", "00", timeout=30)
        data = r.stdout
        if r.returncode == 0 and len(data) >= 4:
            sel = bytearray(data[: data[0] + 1])
            sel[0] = 0
            n = len(sel)
            path = f"/tmp/soak-select-{os.getpid()}.bin"
            with open(path, "wb") as f:
                f.write(sel)
            r = sudo("sg_raw", "-s", str(n), "-i", path, sg, "15", "10", "00", "00", f"{n:02x}", "00",
                     timeout=30)
            os.unlink(path)
            if r.returncode != 0:
                self.fail("mode round trip", f"ID {target}: {r.stderr[:160]!r}")

    def garbage(self, target):
        sg = sg_of(scan(target))
        if not sg:
            return self.fail("garbage", f"ID {target} has no sg device")
        group = self.rng.choice([6, 10, 12, 16])
        op = self.rng.randrange(256)
        # Leave media-changing and destructive commands alone.
        if op in (0x04, 0x07, 0x0a, 0x0b, 0x10, 0x15, 0x1b, 0x2a, 0x2e, 0x35, 0x3b, 0x55,
                  0x8a, 0x8e, 0xaa, 0xae, 0x41, 0x93, 0x19, 0x01, 0x91, 0x9e, 0x3f, 0xea, 0xd0,
                  0xd1, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda):
            return
        cdb = [op] + [self.rng.randrange(256) for _ in range(group - 1)]
        r = sudo("sg_raw", "-b", "-r", "512", "-t", "20", sg, *[f"{b:02x}" for b in cdb], timeout=40)
        if b"timed out" in r.stderr.lower() or r.returncode == 124:
            self.fail("garbage", f"ID {target} CDB {bytes(cdb).hex()}: no status")
        if not self.alive(target):
            self.fail("garbage", f"ID {target} stopped answering after {bytes(cdb).hex()}")
            sys.exit(self.summary(2))

    def tape(self):
        addr = scan(5)
        nst = tape_of(addr)
        if not nst:
            return
        records = [os.urandom(self.rng.choice([80, 512, 2048, 10240, 32768])) for _ in range(self.rng.randrange(1, 6))]
        mt = lambda *a: sudo("mt", "-f", nst, *a, timeout=120)
        mt("setblk", "0")
        mt("rewind")
        # One open device for all records: st writes a filemark on close.
        script = (
            "import os,sys\n"
            "fd=os.open(sys.argv[1],os.O_RDWR)\n"
            "data=sys.stdin.buffer.read()\n"
            "sizes=[int(x) for x in sys.argv[2:]]\n"
            "p=0\n"
            "for n in sizes:\n"
            "    os.write(fd,data[p:p+n]); p+=n\n"
            "os.close(fd)\n"
        )
        r = sudo("python3", "-c", script, nst, *[str(len(x)) for x in records],
                 data=b"".join(records), timeout=120)
        if r.returncode != 0:
            return self.fail("tape", f"write: {r.stderr[-160:]!r}")
        mt("rewind")
        script = (
            "import os,sys\n"
            "fd=os.open(sys.argv[1],os.O_RDONLY)\n"
            "out=sys.stdout.buffer\n"
            "for _ in range(int(sys.argv[2])):\n"
            "    b=os.read(fd,65536); out.write(len(b).to_bytes(4,'little')+b)\n"
            "os.close(fd)\n"
        )
        r = sudo("python3", "-c", script, nst, str(len(records)), timeout=120)
        got, p = [], 0
        while p + 4 <= len(r.stdout):
            n = int.from_bytes(r.stdout[p:p + 4], "little")
            got.append(r.stdout[p + 4:p + 4 + n])
            p += 4 + n
        for i, rec in enumerate(records):
            if i >= len(got) or got[i] != rec:
                n = len(got[i]) if i < len(got) else -1
                return self.fail("tape", f"record {i}: read {n} B, wrote {len(rec)} B")
        mt("rewind")

    def alive(self, target):
        sg = sg_of(f"{H}:0:{target}:0")
        if not sg:
            return False
        r = sudo("sg_turs", sg, timeout=30)
        return r.returncode in (0, 2)

    def summary(self, code):
        kinds = ", ".join(f"{k} {v}" for k, v in sorted(self.counts.items()))
        print(f"soak: seed {self.seed}, {self.rounds} rounds ({kinds}), {self.failures} failures", flush=True)
        return code

    def run(self):
        kinds = [("data3", 5), ("data4", 4), ("rate", 1), ("cmd3", 2), ("cmd4", 1),
                 ("garbage3", 2), ("garbage4", 1), ("tape", 1)]
        names = [k for k, _ in kinds]
        weights = [w for _, w in kinds]
        while time.time() < self.end:
            self.rounds += 1
            kind = self.rng.choices(names, weights)[0]
            self.counts[kind] = self.counts.get(kind, 0) + 1
            try:
                {
                    "data3": lambda: self.data(3),
                    "data4": lambda: self.data(4),
                    "rate": self.rate,
                    "cmd3": lambda: self.commands(3),
                    "cmd4": lambda: self.commands(4),
                    "garbage3": lambda: self.garbage(3),
                    "garbage4": lambda: self.garbage(4),
                    "tape": self.tape,
                }[kind]()
            except subprocess.TimeoutExpired as e:
                self.fail(kind, f"timeout: {e.cmd}")
                if not (self.alive(3) or self.alive(4)):
                    sys.exit(self.summary(2))
        for t in (3, 4):
            set_rate(t, 200)
        return self.summary(1 if self.failures else 0)


if __name__ == "__main__":
    minutes = float(sys.argv[1]) if len(sys.argv) > 1 else 20
    seed = int(sys.argv[2]) if len(sys.argv) > 2 else int(time.time())
    sys.exit(Soak(minutes, seed).run())
