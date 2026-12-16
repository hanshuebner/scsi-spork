#!/usr/bin/env python3
"""cardprep.py: the rig card's contents for the smoke suite (TST-7).

The smoke suite reads and writes a 64 MB disk image at ID 4. This script
makes sure the card in the board has one: when ID 4 is missing, it
creates HD40_512.hda (64 MB, zero filled) through the web interface,
applies the configuration and waits for ID 4 with 131072 blocks. Any card
with a file system will do; nothing else on it is changed.

Runs with the board's own configuration (WiFi, BOARD_IP from hil/lib.sh)
and sets a random web password for the run over the console first, as
the CD-ROM suite does; the caller saves and restores the board
configuration around it. Exit code: 0 ID 4 ready, 1 the card has another
image at ID 4, 2 the board or its web interface does not answer.
"""

import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cdrom import PASSWORD, call, wait_web, web  # noqa: E402
from wifi import RigFailure, board_set, restart  # noqa: E402

IMAGE, SIZE = '/HD40_512.hda', 64 * 1024 * 1024


def id4():
    return next((t for t in call('/api/status', None)['targets'] if t.get('id') == 4), None)


def main():
    board_set(('web.password', PASSWORD))
    restart()
    wait_web()
    t = id4()
    if t:
        if t.get('blocks') != SIZE // 512:
            print(f'ID 4 is {t.get("medium", {}).get("path")} with {t.get("blocks")} blocks, not {SIZE // 512}')
            return 1
        print(f'ID 4 ready: {t.get("medium", {}).get("path")}')
        return 0
    st, r = web('/api/images/create', f'{IMAGE}\n{SIZE}'.encode())
    if st != 200 or (r or {}).get('error'):
        raise RigFailure(f'creating {IMAGE}: HTTP {st} {r}')
    start = time.time()
    while True:
        c = call('/api/images/state', None).get('create')
        if not c or c.get('state') != 'writing':
            break
        if time.time() - start > 900:
            raise RigFailure(f'{IMAGE}: {c.get("done")} of {SIZE} bytes after 900 s')
        time.sleep(2)
    if c and c.get('state') != 'done':
        raise RigFailure(f'{IMAGE}: {c.get("state")} {c.get("error")}')
    call('/api/reload')
    for _ in range(60):
        t = id4()
        if t and t.get('blocks') == SIZE // 512:
            print(f'{IMAGE} created in {time.time() - start:.0f} s, ID 4 ready')
            return 0
        time.sleep(1)
    raise RigFailure(f'{IMAGE} created, but ID 4 does not appear')


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (RigFailure, OSError) as e:
        print(f'card preparation: {e}')
        sys.exit(2)
