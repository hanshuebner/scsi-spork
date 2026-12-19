#!/usr/bin/env python3
"""install.py IMAGE: installs a firmware image through the web interface
(TST-13, WEB-172e, WEB-172f, PLT-114 to PLT-116).

Sets `[web] allow-unsigned-firmware` over the console (BCF-21; the WiFi
link cannot set it), uploads IMAGE in the page's pieces to
/api/firmware/upload, waits for the board's check, starts the
installation and waits until the board answers with the image's version,
then looks for `Firmware <version> installed` in the board's log.
hil/install.sh writes the board configuration back. Prints one Markdown
table row per check. Exit code: 0 all pass, 1 a check failed, 2 rig
failure.
"""
import os
import re
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cdrom  # noqa: E402
from cdrom import check, download, web  # noqa: E402
from wifi import BoardFailure, RigFailure, answer, board_set, console, failure_row, restart  # noqa: E402

# The page's first piece (WEB-56) and later requests (WEB-170).
FIRST = {'rp2040': 3584, 'rp2350': 7680}
REQUEST = 1 << 20


def record(img):
    """The identification record's version (PLT-114a)."""
    for at in range(0, 4096 - 72 + 1, 16):
        if img[at:at + 8] == b'SPORKFW1':
            return img[at + 32:at + 64].split(b'\0')[0].decode()
    raise RigFailure('the image has no identification record')


def status():
    st, s = web('/api/status', timeout=10)
    if st != 200:
        raise AssertionError(f'/api/status: HTTP {st}')
    return s


def send(img, chip):
    off = 0
    while off < len(img):
        n = min(FIRST[chip] if off == 0 else REQUEST, len(img) - off)
        st, j = web(f'/api/firmware/upload?offset={off}&size={len(img)}', img[off:off + n], timeout=120)
        assert st == 200 and j and not j.get('error'), f'upload at {off}: HTTP {st} {j}'
        off = j['received']
        if j.get('done'):
            break
    end = time.time() + 60
    while time.time() < end:
        st, c = web('/api/firmware/check', timeout=10)
        if st == 200 and c['state'] in ('checked', 'refused', 'none'):
            return c
        time.sleep(0.5)
    raise AssertionError('the check does not end')


def main():
    path = sys.argv[1]
    img = open(path, 'rb').read()
    version = record(img)
    chip = os.environ.get('HIL_BOARD', 'rp2040')
    cdrom.PREFIX = ''
    board_set(('web.password', cdrom.PASSWORD))
    # A bool goes unquoted; board_set quotes its values as strings.
    out = console(3, ':set web.allow-unsigned-firmware true\r')
    if re.search(r'not a value|unknown|expected', answer(out, ':set web.allow-unsigned-firmware true')):
        raise RigFailure('the console did not take web.allow-unsigned-firmware')
    restart()
    cdrom.wait_web()
    before = status()
    if not before.get('update', {}).get('install'):
        raise RigFailure('the board does not install from the web interface')

    checked = {}

    def upload():
        t0 = time.time()
        c = send(img, chip)
        assert c['state'] == 'checked', f'refused: {c}'
        assert c.get('allowed'), f'not allowed: {c}'
        assert c.get('version') == version, f'the check names {c.get("version")}, the image {version}'
        checked['t'] = time.time() - t0
        return f'{len(img)} bytes in {checked["t"]:.1f} s, version {version}, {c.get("signed", "unsigned")}'
    check('WEB-172f PLT-114 TST-13 the upload and the board\'s check', upload)
    if 't' not in checked:
        return 1

    def install():
        boot = before.get('boot')
        t0 = time.time()
        try:
            st, j = web('/api/firmware/install', b'', timeout=10)
        except OSError as e:
            # The board answers before it stops WiFi (PLT-115); a lost
            # answer is a failure, and the installation may run anyway.
            raise AssertionError(f'install: no answer ({e})') from e
        assert st == 200 and j and not j.get('error'), f'install: HTTP {st} {j}'
        time.sleep(5)
        end = t0 + 180
        while time.time() < end:
            try:
                s = status()
            except Exception:
                time.sleep(2)
                continue
            if s.get('boot') != boot:
                got = s['firmware']['version']
                assert got == version, f'the board restarted with {got}'
                return f'the board answers with {got} after {time.time() - t0:.0f} s'
            time.sleep(2)
        raise AssertionError('the board does not answer after 180 s; it may be in BOOTSEL')
    check('PLT-115 PLT-116 TST-13 installed through the web interface', install)

    def logged():
        text = download('/log.txt').decode(errors='replace')
        line = f'Firmware {version} installed'
        assert line in text, f'no "{line}" in log.txt'
        return line
    check('PLT-116 TST-13 the new firmware logs its installation', logged)
    return 1 if cdrom.failures else 0


if __name__ == '__main__':
    try:
        sys.exit(main())
    except RigFailure as e:
        sys.exit(failure_row('firmware installation', e))
    except (OSError, ValueError, KeyError) as e:
        # A request that ran into a restart or a reset connection, or an
        # answer without the expected fields: the board's, with a row.
        sys.exit(failure_row('firmware installation', BoardFailure(f'{type(e).__name__}: {e}')))
