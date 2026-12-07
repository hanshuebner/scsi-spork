#!/usr/bin/env python3
"""debug.py: the board with debug logging on (TST-11).

Saves `system.debug = true` in the board configuration over the USB
console, so debug logging stays on across the restart the CD-ROM suite
makes, then runs:

- the CD-ROM suite (hil/cdrom.py), its checks named `debug: …`;
- 8 MiB written to the SD card image at ID 4 and read back in 4 KiB
  commands, 2048 each way, compared;
- `log.txt` from the card: one command line (`ID 4 from n: CDB …`) for
  each of those writes and reads, and lines of the CD-ROM suite's
  commands at ID 5, so the log keeps up with the commands (PLT-073,
  PLT-074);
- the host's kernel log: no SCSI errors during the run.

Called by hil/debug.sh, which holds the board lock and writes the board
configuration back afterwards. Prints one Markdown table row per check.
Exit code: 0 all pass, 1 a check failed, 2 rig failure.
"""
import glob
import os
import re
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cdrom  # noqa: E402
from wifi import RigFailure, console, priv  # noqa: E402

BLOCKS = 2048
START = time.time()


def disk4():
    priv('--id', '4', 'delete')
    time.sleep(1)
    priv('--id', '4', 'scan')
    end = time.time() + 20
    while time.time() < end:
        b = glob.glob(f'/sys/bus/scsi/devices/{cdrom.host()}:0:4:0/block/sd*')
        if b and os.access('/dev/' + os.path.basename(b[0]), os.R_OK | os.W_OK):
            return '/dev/' + os.path.basename(b[0])
        time.sleep(0.5)
    raise RigFailure('ID 4 (the SD card image) does not attach')


def small_commands():
    dev = disk4()
    data = os.urandom(BLOCKS * 4096)
    t0 = time.time()
    w = subprocess.run(['dd', f'of={dev}', 'bs=4096', f'count={BLOCKS}', 'oflag=direct', 'status=none'],
                       input=data, capture_output=True, timeout=300)
    t1 = time.time()
    rd = subprocess.run(['dd', f'if={dev}', 'bs=4096', f'count={BLOCKS}', 'iflag=direct', 'status=none'],
                        capture_output=True, timeout=300)
    t2 = time.time()
    priv('--id', '4', 'delete')
    assert w.returncode == 0 and rd.returncode == 0, f'dd: {(w.stderr + rd.stderr).decode().strip()[-150:]}'
    assert rd.stdout == data, 'data read back differs'
    return (f'{BLOCKS} writes and {BLOCKS} reads of 4 KiB equal; '
            f'{(t1 - t0) / BLOCKS * 1e6:.0f} us per write, {(t2 - t1) / BLOCKS * 1e6:.0f} us per read')


def log_lines():
    # log.txt is written once no command has come for 2 s (PLT-073).
    time.sleep(6)
    text = cdrom.download('/log.txt').decode(errors='replace')
    writes = len(re.findall(r'DBG ID 4 from \d+: CDB 2A 00 ', text))
    reads = len(re.findall(r'DBG ID 4 from \d+: CDB 28 00 ', text))
    cd = len(re.findall(r'DBG ID 5 from \d+: CDB ', text))
    assert writes == BLOCKS, f'{writes} WRITE(10) lines for ID 4, expected {BLOCKS}'
    assert reads >= BLOCKS, f'{reads} READ(10) lines for ID 4, expected at least {BLOCKS}'
    assert cd > 0, 'no command lines for ID 5'
    return f'log.txt {len(text) // 1024} KiB: {writes} WRITE(10) and {reads} READ(10) lines for ID 4, {cd} command lines for ID 5'


def main():
    out = console(3, ':set system.debug true\r')
    if not re.search(r'system\.debug', out) or re.search(r'not a value|unknown|expected', out):
        raise RigFailure('the console did not take system.debug')
    cdrom.PREFIX = 'debug: '
    rc = cdrom.main()
    cdrom.check('PLT-074 small commands with debug logging on', small_commands)
    cdrom.check('PLT-073 PLT-074 a log line for every command', log_lines)
    cdrom.check('TGT-42c no bus errors on the host after the small commands', cdrom.host_errors)
    return 1 if rc or cdrom.failures else 0


if __name__ == '__main__':
    try:
        sys.exit(main())
    except RigFailure as e:
        print(f'| debug pass | RIG FAILURE | {e} |')
        sys.exit(2)
