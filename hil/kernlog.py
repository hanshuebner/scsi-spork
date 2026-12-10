#!/usr/bin/env python3
"""kernlog.py: the host's kernel log lines that belong to one SCSI host.

The rig's two boards run their suites at the same time, each on its own
adapter; an error check of one must not count the other's lines. A line
belongs to host H when it names H (`H:0:<id>:<lun>`, `scsiH`, `hostH`),
or a block or generic device (`sdX`, `srN`, `sgN`, `stN`) that a line of
the same log attached to host H. Lines that name another host or its
devices are dropped; lines that name no host or device are kept.

    kernlog.py HOST < kernel.log      prints the lines of HOST
"""
import re
import sys

ADDR = re.compile(r'\b(\d+):0:\d+:\d+\b|\bscsi(\d+)\b|\bhost(\d+)\b')
DEV = re.compile(r'\b(sd[a-z]+|sr\d+|sg\d+|st\d+)\b')


def own(lines, host):
    host = str(host)
    owner = {}
    for line in lines:
        m = ADDR.search(line)
        if m:
            h = next(g for g in m.groups() if g)
            for d in DEV.findall(line):
                owner[d] = h
    out = []
    for line in lines:
        m = ADDR.search(line)
        if m:
            if next(g for g in m.groups() if g) == host:
                out.append(line)
            continue
        devs = DEV.findall(line)
        if devs and all(owner.get(d, host) != host for d in devs):
            continue
        out.append(line)
    return out


if __name__ == '__main__':
    sys.stdout.write(''.join(own(sys.stdin.readlines(), sys.argv[1])))
