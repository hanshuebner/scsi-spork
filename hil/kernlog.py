#!/usr/bin/env python3
"""kernlog.py: the host's kernel log lines that belong to one SCSI host.

The rig's two boards run their suites at the same time, each on its own
adapter; an error check of one must not count the other's lines. A line
belongs to host H when it names H (`H:0:<id>:<lun>`, `scsiH`, `hostH`),
or a block or generic device (`sdX`, `srN`, `sgN`, `stN`) that the last
line before it naming a host and the device, in the log or the earlier
lines given as history, attached to host H, or that sysfs places on host
H when no line attached it. Lines that name another host or its
devices are dropped. A line that names no host or device belongs to the
host of the line before it when it follows within 50 ms (the adapter's
card-state dumps span many lines); other such lines are kept.

    kernlog.py HOST < kernel.log      prints the lines of HOST
"""
import os
import re
import sys

STAMP = re.compile(r'^\[\s*(\d+\.\d+)\]')
ADDR = re.compile(r'\b(\d+):0:\d+:\d+\b|\bscsi(\d+)\b|\bhost(\d+)\b')
DEV = re.compile(r'\b(sd[a-z]+|sr\d+|sg\d+|st\d+)\b')


def sysfs_host(dev):
    """The SCSI host number of a present device, from sysfs; None when absent."""
    for cls in ('block', 'scsi_generic', 'scsi_tape'):
        path = f'/sys/class/{cls}/{dev}/device'
        if os.path.exists(path):
            m = re.search(r'/host(\d+)/', os.path.realpath(path))
            return m.group(1) if m else None
    return None


def own(lines, host, history=()):
    host = str(host)
    owner = {}
    for line in history:
        m = ADDR.search(line)
        if m:
            h = next(g for g in m.groups() if g)
            for d in DEV.findall(line):
                owner[d] = h
    out = []
    last_host, last_t = None, None
    for line in lines:
        t = STAMP.match(line)
        t = float(t.group(1)) if t else None
        m = ADDR.search(line)
        devs = DEV.findall(line)
        if m:
            h = next(g for g in m.groups() if g)
            # A name belongs to the host that attached it last before
            # this line: names come back for other devices (run 589: a
            # board's USB drive as sdb, later a SCSI disk of host 0).
            for d in devs:
                owner[d] = h
        elif devs:
            hs = {owner.get(d) or owner.setdefault(d, sysfs_host(d)) for d in devs}
            h = hs.pop() if len(hs) == 1 and None not in hs else None
        elif last_host is not None and t is not None and last_t is not None and t - last_t <= 0.05:
            h = last_host
        else:
            h = None
        if h is not None:
            last_host, last_t = h, t
        elif t is not None:
            last_t = t
        if h is None or h == host:
            out.append(line)
    return out


if __name__ == '__main__':
    sys.stdout.write(''.join(own(sys.stdin.readlines(), sys.argv[1])))
