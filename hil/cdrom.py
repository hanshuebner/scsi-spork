#!/usr/bin/env python3
"""cdrom.py: the emulated CD-ROM drive against the Linux host (TST-10).

Puts CD images on the board's SD card through the web interface, serves
them at SCSI ID 5 and reads them through the Linux CD-ROM driver and raw
SCSI commands on the AHA-2940UW:

- A: an ISO 9660 image (CD5.iso): INQUIRY, READ CAPACITY, every sector
  and every file against the image, READ TOC, writes refused.
- B: a cue sheet with a data track and two audio tracks (CD5.cue,
  CD5.bin): the TOC against the cue sheet, READ CD of audio sectors, the
  data track against its image.
- C: an image directory (CD5/) with two discs: eject refused while
  removal is prevented, eject, the empty drive, the next disc.

A board serves one tape or CD-ROM at a time, so tape and CD entries of the
card's root (TPn, CDn) are renamed aside for the run and back at its end;
a run that died leaves them as hilheld-<name>, which the next run puts
back first. The web interface gets a random password for the run over the
USB console and a restart; hil/cdrom.sh writes the board configuration
back afterwards.
Prints one Markdown table row per check. Exit code: 0 all pass, 1 a check
failed, 2 rig failure.
"""
import base64
import glob
import hashlib
import json
import os
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import kernlog  # noqa: E402
import wifi  # noqa: E402
from wifi import BoardFailure, RigFailure, board_set, failure_row, priv, restart, sh  # noqa: E402

BOARD = 'http://' + os.environ.get('BOARD_IP', '10.99.0.2')
HELD = 'hilheld-'
TRASH = 'hilcd-'
PASSWORD = secrets.token_urlsafe(15)
failures = 0
# Put before every check name; hil/debug.py runs the suite with debug on.
PREFIX = ''


# ---- The web interface ----

def web(path, data=None, timeout=60, method=None):
    req = urllib.request.Request(BOARD + path, data=data,
                                 method=method or ('POST' if data is not None else 'GET'))
    req.add_header('Authorization', 'Basic ' + base64.b64encode(b'hil:' + PASSWORD.encode()).decode())
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            st, body = r.status, json.loads(r.read() or b'null')
            restarting = r.headers.get('X-Spork-Restarting') == '1'
            answered = time.time()
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read() or b'null')
    except OSError as e:
        # Name the request, so a failure says which step met a board that
        # did not answer.
        raise type(e)(f'{req.get_method()} {path.split("?")[0]} at {time.strftime("%H:%M:%S")}: {e}') from e
    if restarting:
        wait_restarted(since=answered)
    return st, body


def wait_restarted(limit=90, since=None):
    """After an answer the board restarts after (PLT-057b, WEB-132): waits
    until the web interface answers from a start after `since` (the time
    of that answer), by its uptime: the old instance may answer for a
    moment before it restarts."""
    since = since or time.time()
    time.sleep(1)
    end = time.time() + limit
    while time.time() < end:
        req = urllib.request.Request(BOARD + '/api/status')
        req.add_header('Authorization', 'Basic ' + base64.b64encode(b'hil:' + PASSWORD.encode()).decode())
        try:
            with urllib.request.urlopen(req, timeout=5) as r:
                up = json.loads(r.read() or b'{}').get('uptime_ms', 0) / 1000
                if r.status == 200 and up < time.time() - since + 1:
                    return
        except (OSError, urllib.error.URLError, ValueError):
            pass
        time.sleep(0.5)
    raise RigFailure(f'the board did not answer for {limit} s after restarting to load')


def board_log():
    st, j = web('/api/log', timeout=10)
    return (j or {}).get('text') if st == 200 else None


wifi.BOARD_LOG = board_log


def call(path, data=b''):
    st, body = web(path, data)
    if st != 200:
        raise RigFailure(f'{path.split("?")[0]}: HTTP {st} {body}')
    return body


def q(path):
    return urllib.parse.quote(path, safe='')


def upload(local, path):
    data = open(local, 'rb').read()
    call(f'/api/files/upload?path={q(path)}&offset=0&size={len(data)}&replace=1', data)


def rename(path, to):
    call(f'/api/files/rename?path={q(path)}&to={q(to)}')


def delete(path):
    call(f'/api/files/delete?path={q(path)}')


def entries(d='/'):
    return call(f'/api/files?dir={q(d)}', None)['entries']


def download(path, timeout=120):
    req = urllib.request.Request(f'{BOARD}/api/files/download?path={q(path)}')
    req.add_header('Authorization', 'Basic ' + base64.b64encode(b'hil:' + PASSWORD.encode()).decode())
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return r.read()


START = time.time()
# Linux reads ahead into the audio tracks of a mixed disc and gets the
# Blank Check of CDR-12; these lines belong to that and are expected. With
# both boards reading their discs at once, Linux rate-limits them and logs
# how many it left out ("blk_print_req_error: 10 callbacks suppressed",
# naming no adapter).
EXPECTED = re.compile(r'critical target error, dev sr|Buffer I/O error on dev sr'
                      r'|(blk_print_req_error|buffer_io_error): \d+ callbacks suppressed')


def host_errors():
    """SCSI errors in the host's kernel log since the suite started."""
    # short-monotonic: kernlog.py needs the sub-second stamps to give a
    # card-state dump's lines to the adapter that wrote it.
    def log(*span):
        return subprocess.run(['journalctl', '-k', '-q', '--no-pager', '-o', 'short-monotonic', *span],
                              capture_output=True, text=True).stdout.splitlines()

    # The other board's adapter may log meanwhile (hil/kernlog.py); the
    # hour before the suite names the hosts of devices attached before it.
    lines = kernlog.own(log('--since', f'@{int(START)}'), host(),
                        history=log('--since', f'@{int(START) - 3600}', '--until', f'@{int(START)}'))
    bad = [l for l in lines
           if re.search(r'parity|busfree|bus reset|offline|dropping|timed out|timeout|error', l, re.I)
           and 'usb' not in l.lower() and not EXPECTED.search(l)]
    assert not bad, f'{len(bad)} SCSI error lines in the kernel log: {bad[0][-120:]}'
    return 'none'


def wait_web():
    end = time.time() + 60
    while time.time() < end:
        try:
            if web('/api/status', timeout=5)[0] == 200:
                return
        except OSError:
            pass
        time.sleep(1)
    raise BoardFailure('the web interface does not answer with the run\'s password')


# ---- The card ----

MEDIA = re.compile(r'^(TP|CD)[0-9A-Fa-f]', re.I)


def put_back(leftovers=False):
    """Undoes what a run left: test files deleted, held entries renamed back.
    With `leftovers`, at the end of a run, while the card's own tape and CD
    entries are held, any other one is a test file a failed check did not
    retire, and goes too."""
    delete_trash()
    if leftovers:
        for e in entries():
            if MEDIA.match(e['n']):
                retire('/' + e['n'])
        delete_trash()
    for e in entries():
        if e['n'].startswith(HELD):
            rename('/' + e['n'], e['n'][len(HELD):])


def delete_trash():
    for e in entries():
        if e['n'].startswith(TRASH):
            if e['d']:
                for f in entries('/' + e['n']):
                    delete(f'/{e["n"]}/{f["n"]}')
            delete('/' + e['n'])


def hold():
    held = []
    for e in entries():
        if MEDIA.match(e['n']):
            rename('/' + e['n'], HELD + e['n'])
            held.append(e['n'])
    return held


def retire(*paths):
    """Renames test images out of the target's way (renaming works on an
    open image; it reloads), for deletion at the end."""
    for p in paths:
        rename(p, TRASH + os.path.basename(p))


# ---- The host side ----

SDEV = None


def host():
    """The SCSI host number of the board's adapter (hil/lib.sh, SCSI_PCI)."""
    pci = os.environ.get('SCSI_PCI', '0000:04:07.0')
    for p in glob.glob(f'/sys/bus/pci/devices/{pci}/host*'):
        return os.path.basename(p)[4:]
    raise RigFailure(f'no SCSI adapter at {pci}')


def attach():
    """Rescans ID 5; returns (sr device, sg device)."""
    priv('--id', '5', 'delete')
    time.sleep(1)
    priv('--id', '5', 'scan')
    end = time.time() + 20
    while time.time() < end:
        sr = glob.glob(f'{SDEV}/block/sr*')
        sg = glob.glob(f'{SDEV}/scsi_generic/sg*')
        if sr and sg:
            sr, sg = '/dev/' + os.path.basename(sr[0]), '/dev/' + os.path.basename(sg[0])
            if os.access(sr, os.R_OK) and os.access(sg, os.R_OK | os.W_OK):
                return sr, sg
        time.sleep(0.5)
    raise RigFailure('ID 5 did not attach as a CD-ROM drive the hil user can open')


def open_id(i, write=False, kind='sd', timeout=20):
    """The block device of ID i on the board's own adapter, opened: a file
    descriptor checked after opening to be the device sysfs places at
    H:0:i:0. Both boards' adapters share the sdX and srN names, and Linux
    gives a name to the next device as soon as its device goes away, so a
    name looked up a moment earlier may open the other board's disk."""
    end = time.time() + timeout
    while True:
        b = glob.glob(f'/sys/bus/scsi/devices/{host()}:0:{i}:0/block/{kind}*')
        if b:
            try:
                fd = os.open('/dev/' + os.path.basename(b[0]), os.O_RDWR if write else os.O_RDONLY)
            except OSError:
                fd = None
            if fd is not None:
                st = os.fstat(fd)
                try:
                    want = open(f'{b[0]}/dev').read().strip()
                except OSError:
                    want = None
                if want == f'{os.major(st.st_rdev)}:{os.minor(st.st_rdev)}':
                    return fd
                os.close(fd)
        if time.time() > end:
            raise RigFailure(f'ID {i}: no {kind} device on this board\'s adapter that the hil user can open')
        time.sleep(0.5)


def dd_id(i, *args, data_in=None, kind='sd', timeout=300):
    """dd on ID i's device of this board (open_id): writes data_in when
    given (oflag=direct applies to the device, in whole blocks), else
    returns what it reads (iflag=direct)."""
    fd = open_id(i, write=data_in is not None, kind=kind)
    try:
        if data_in is not None:
            # fullblock: a read from the pipe may return less than bs
            # while the writer is still filling it, and dd would write the
            # short block and stop after `count` reads.
            r = subprocess.run(['dd', *args, 'iflag=fullblock', 'status=none'], input=data_in, stdout=fd,
                               stderr=subprocess.PIPE, timeout=timeout)
            out = b''
        else:
            r = subprocess.run(['dd', *args, 'status=none'], stdin=fd, stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, timeout=timeout)
            out = r.stdout
    finally:
        os.close(fd)
    assert r.returncode == 0, f'dd on ID {i}: {r.stderr.decode().strip()[-150:]}'
    return out


def raw(sg, cdb, read=0):
    """A raw command; returns (data, sense text)."""
    with tempfile.NamedTemporaryFile() as f:
        a = ['sg_raw', '-t', '30']
        if read:
            a += ['-r', str(read), '-o', f.name]
        r = sh(*a, sg, *[f'{b:02x}' for b in cdb])
        data = open(f.name, 'rb').read() if read else b''
    return data, r.stdout + r.stderr


def ready(sg):
    """TEST UNIT READY until it reports GOOD (a disc change reports NOT
    READY once, CDR-64)."""
    for _ in range(10):
        _, out = raw(sg, [0, 0, 0, 0, 0, 0])
        if 'Good' in out:
            return
        time.sleep(0.3)
    raise AssertionError('TEST UNIT READY does not report GOOD')


def toc(sg):
    data, out = raw(sg, [0x43, 0, 0, 0, 0, 0, 0, 0x03, 0x24, 0], 804)
    assert 'Good' in out, f'READ TOC failed: {out.strip()[-120:]}'
    n = int.from_bytes(data[:2], 'big') + 2
    tracks = []
    for i in range(4, n, 8):
        d = data[i:i + 8]
        tracks.append((d[2], int.from_bytes(d[4:8], 'big'), 'data' if d[1] & 4 else 'audio'))
    return tracks


def sha(b):
    return hashlib.sha256(b).hexdigest()


def read_dev(sr, count):
    """count 2048-byte sectors of ID 5's CD-ROM drive (sr names its device
    in messages only; open_id finds this board's)."""
    return dd_id(5, 'bs=2048', f'count={count}', 'iflag=direct', kind='sr', timeout=120)


def volume(sg):
    data, out = raw(sg, [0x28, 0, 0, 0, 0, 16, 0, 0, 1, 0], 2048)
    assert 'Good' in out, f'READ(10) of sector 16 failed: {out.strip()[-120:]}'
    return data[40:72].decode(errors='replace').strip()


# ---- The images ----

def msf(lba):
    lba += 150
    b = lambda v: (v // 10) << 4 | v % 10  # noqa: E731
    return bytes([b(lba // 4500), b(lba // 75 % 60), b(lba % 75)])


def make_images(d):
    exp = {}
    for name, vol, n in (('A', 'SPORKA', 5), ('B', 'SPORKB', 3)):
        src = os.path.join(d, 'src' + name)
        os.makedirs(os.path.join(src, 'sub'))
        files = {}
        for i in range(n):
            rel = f'sub/f{i}.bin' if i % 2 else f'f{i}.bin'
            data = os.urandom(37000 + i * 91011)
            open(os.path.join(src, rel), 'wb').write(data)
            files[rel] = sha(data)
        iso = os.path.join(d, name + '.iso')
        r = sh('xorriso', '-as', 'mkisofs', '-quiet', '-V', vol, '-o', iso, src)
        if r.returncode != 0:
            raise RigFailure(f'xorriso: {r.stderr.strip()[-200:]}')
        exp[name] = {'volume': vol, 'files': files, 'iso': open(iso, 'rb').read()}
    iso = exp['A']['iso']
    raw_data = b''.join(b'\x00' + b'\xff' * 10 + b'\x00' + msf(i) + b'\x01' + iso[i * 2048:(i + 1) * 2048] + bytes(288)
                        for i in range(len(iso) // 2048))
    t1 = len(iso) // 2048
    a2, gap, a3 = os.urandom(300 * 2352), os.urandom(150 * 2352), os.urandom(200 * 2352)
    open(os.path.join(d, 'CD5.bin'), 'wb').write(raw_data + a2 + gap + a3)

    def mm(lba):
        return f'{lba // 4500:02d}:{lba // 75 % 60:02d}:{lba % 75:02d}'
    open(os.path.join(d, 'CD5.cue'), 'w').write(
        'FILE "CD5.bin" BINARY\n'
        '  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n'
        f'  TRACK 02 AUDIO\n    INDEX 01 {mm(t1)}\n'
        f'  TRACK 03 AUDIO\n    INDEX 00 {mm(t1 + 300)}\n    INDEX 01 {mm(t1 + 450)}\n')
    exp['T'] = {'toc': [(1, 0, 'data'), (2, t1, 'audio'), (3, t1 + 450, 'audio'),
                       # The lead-out takes the last track's control (CDR-25).
                       (0xAA, t1 + 650, 'audio')],
                'audio': {t1: a2[:2352], t1 + 299: a2[-2352:], t1 + 450: a3[:2352]}}
    return exp


# ---- The checks ----

def check(name, f):
    global failures
    try:
        detail = f()
        print(f'| {PREFIX}{name} | PASS | {detail} |', flush=True)
    except AssertionError as e:
        failures += 1
        print(f'| {PREFIX}{name} | **FAIL** | {e} |', flush=True)


def phase_a(d, exp):
    upload(os.path.join(d, 'A.iso'), '/CD5.iso')
    call('/api/reload')
    sr, sg = attach()
    a = exp['A']
    blocks = len(a['iso']) // 2048

    def inquiry():
        typ = open(f'{SDEV}/type').read().strip()
        vendor = open(f'{SDEV}/vendor').read().strip()
        model = open(f'{SDEV}/model').read().strip()
        assert typ == '5', f'peripheral device type {typ}, expected 5'
        r = sh('sg_readcap', sg)
        assert f'Last LBA={blocks - 1} ' in r.stdout and 'block length=2048' in r.stdout, r.stdout.strip()
        return f'type 5, {vendor} {model}, {blocks} blocks of 2048 bytes'

    def sectors():
        ready(sg)
        got = read_dev(sr, blocks)
        assert sha(got) == sha(a['iso']), f'{len(got)} bytes read, contents differ from the image'
        return f'{blocks} sectors equal to the image'

    def files():
        priv('--id', '5', 'cd-mount')
        try:
            mnt = '/run/spork-hil/mnt-' + os.environ.get('SCSI_PCI', '0000:04:07.0')
            got = {}
            for root, _, names in os.walk(mnt):
                for n in names:
                    p = os.path.join(root, n)
                    got[os.path.relpath(p, mnt)] = sha(open(p, 'rb').read())
        finally:
            priv('--id', '5', 'umount')
        assert got == a['files'], f'files differ: {sorted(got)} against {sorted(a["files"])}'
        return f'ISO 9660 mounted, {len(got)} files equal, volume {a["volume"]}'

    def read_toc():
        t = toc(sg)
        assert t == [(1, 0, 'data'), (0xAA, blocks, 'data')], f'TOC {t}'
        return f'one data track, lead-out at {blocks}'

    def writes():
        _, out = raw(sg, [0x2A, 0, 0, 0, 0, 0, 0, 0, 1, 0])
        assert 'Data Protect' in out, f'WRITE(10): {out.strip()[-120:]}'
        return 'WRITE(10) fails with DATA PROTECT'

    check('CDR-1 INQUIRY and READ CAPACITY of an ISO image', inquiry)
    check('CDR-11 every sector of an ISO image', sectors)
    check('CDR-1 files of an ISO image through the Linux driver', files)
    check('CDR-24 READ TOC of an ISO image', read_toc)
    check('CDR-40 writes refused', writes)
    retire('/CD5.iso')


def phase_b(d, exp):
    upload(os.path.join(d, 'CD5.bin'), '/CD5.bin')
    upload(os.path.join(d, 'CD5.cue'), '/CD5.cue')
    call('/api/reload')
    sr, sg = attach()
    t = exp['T']

    def read_toc():
        ready(sg)
        got = toc(sg)
        assert got == t['toc'], f'TOC {got}, expected {t["toc"]}'
        return 'tracks ' + ', '.join(f'{n} {k} at {lba}' for n, lba, k in got[:-1]) + f', lead-out at {got[-1][1]}'

    def audio():
        for lba, want in t['audio'].items():
            h = lba.to_bytes(4, 'big')
            data, out = raw(sg, [0xBE, 0x04, *h, 0, 0, 1, 0x10, 0, 0], 2352)
            assert 'Good' in out and data == want, f'READ CD of LBA {lba}: {out.strip()[-100:]}'
        return f'READ CD of {len(t["audio"])} audio sectors equal to the image'

    def data_track():
        blocks = len(exp['A']['iso']) // 2048
        got = read_dev(sr, blocks)
        assert sha(got) == sha(exp['A']['iso']), 'the data track differs from its image'
        return f'{blocks} sectors of the MODE1/2352 track equal to the ISO image'

    check('CDR-7 CDR-25 READ TOC of a cue sheet with audio tracks', read_toc)
    check('CDR-16 READ CD of audio tracks', audio)
    check('CDR-11 the data track of a cue sheet', data_track)
    retire('/CD5.cue', '/CD5.bin')


def phase_c(d, exp):
    call('/api/files/mkdir?path=' + q('/CD5'))
    upload(os.path.join(d, 'A.iso'), '/CD5/1-A.iso')
    upload(os.path.join(d, 'B.iso'), '/CD5/2-B.iso')
    call('/api/reload')
    _, sg = attach()

    def first():
        ready(sg)
        v = volume(sg)
        assert v == 'SPORKA', f'volume {v}, expected SPORKA'
        return 'the image directory serves 1-A.iso first'

    def prevented():
        raw(sg, [0x1E, 0, 0, 0, 1, 0])
        _, out = raw(sg, [0x1B, 0, 0, 0, 2, 0])
        raw(sg, [0x1E, 0, 0, 0, 0, 0])
        assert 'Medium removal prevented' in out, f'eject while prevented: {out.strip()[-120:]}'
        return 'eject after PREVENT MEDIUM REMOVAL fails with 05/5302'

    def eject():
        _, out = raw(sg, [0x1B, 0, 0, 0, 2, 0])
        assert 'Good' in out, f'eject: {out.strip()[-120:]}'
        _, out = raw(sg, [0, 0, 0, 0, 0, 0])
        assert 'Medium not present' in out, f'TEST UNIT READY after eject: {out.strip()[-120:]}'
        ready(sg)
        v = volume(sg)
        assert v == 'SPORKB', f'volume {v} after eject, expected SPORKB'
        # log.txt holds every line of this boot (PLT-073); the ring the
        # log API serves is short with debug on. Lines wait up to 2 s.
        named = False
        for _ in range(10):
            time.sleep(1)
            if b'disc /CD5/2-B.iso' in download('/log.txt'):
                named = True
                break
        assert named, 'log.txt does not name 2-B.iso'
        return 'eject GOOD, then 02/3A00, then the next disc 2-B.iso'

    check('CFG-090 CD-ROM image directory', first)
    check('CDR-60 eject refused while removal is prevented', prevented)
    check('CDR-61 CDR-63 CFG-092 PLT-073b eject moves to the next disc', eject)
    retire('/CD5')


def phase_d(d, exp):
    """More tapes and CD-ROMs than media slots (PLT-155, WEB-104e): the
    RP2040 serves the tape at ID 2 and the CD-ROM at ID 5, the RP2350 the
    CD-ROM alone; the tape at ID 6 finds no room on both. A host that
    polls the drive keeps 2 s without a command from coming (PLT-073)."""
    two = call('/api/status', None)['chip'] == 'RP2040'
    # Its own name: phase A's CD5.iso waits as hilcd-CD5.iso.
    upload(os.path.join(d, 'A.iso'), '/CD5-d.iso')
    rec = (512).to_bytes(4, 'little')
    open(os.path.join(d, 'TP6.tap'), 'wb').write(rec + bytes(512) + rec + bytes(4) + b'\xff' * 4)
    tapes = ['/TP2.tap', '/TP6.tap'] if two else ['/TP6.tap']
    for t in tapes:
        upload(os.path.join(d, 'TP6.tap'), t)
    call('/api/reload')
    _, sg = attach()

    def no_room():
        devs = {x['id']: x for x in call('/api/config/check', b'\n\n')['model']['devices']}
        t = devs[6]
        assert (t['state'], t['type'], t['image']) == ('noroom', 'tape', '/TP6.tap'), \
            f'ID 6: {t["state"]}, {t["type"]}, {t["image"]}'
        assert devs[5]['state'] == 'name', f'ID 5: {devs[5]["state"]}'
        load = call('/api/status', None)['load']
        un = [(u['id'], u['device'], u['path']) for u in load['unserved']]
        assert un == [(6, 'tape', '/TP6.tap')], f'status lists as not served: {un}'
        assert load['media_slots'] == (2 if two else 1), f'{load["media_slots"]} media slots'
        e = {x['n']: x for x in entries()}
        assert e['TP6.tap']['open'] is None, f'TP6.tap open by ID {e["TP6.tap"]["open"]}'
        if not two:
            return 'one slot: ID 5 CD-ROM; ID 6 not served, tape, /TP6.tap, not open, listed on the status page'
        assert devs[2]['state'] == 'name', f'ID 2: {devs[2]["state"]}'
        assert e['TP2.tap']['open'] == 2, f'TP2.tap open by {e["TP2.tap"]["open"]}'
        return 'two slots: ID 2 tape and ID 5 CD-ROM; ID 6 not served, tape, /TP6.tap, not open, listed on the status page'

    def recorded():
        # TEST UNIT READY every 0.5 s: the bus never idles for 2 s. The
        # text written after 6 s is recorded 5 s later at the latest;
        # with debug on, every command adds a line meanwhile.
        def poll(seconds):
            end = time.time() + seconds
            while time.time() < end:
                raw(sg, [0, 0, 0, 0, 0, 0])
                time.sleep(0.5)
        poll(6)
        written = len(download('/log.txt'))
        poll(6.5)
        e = next(x for x in entries() if x['n'] == 'log.txt')
        assert e['s'] >= written, f'directory entry {e["s"]} bytes, {written} written 6.5 s before'
        return f'{e["s"]} bytes recorded while the host polls every 0.5 s ({written} written 6.5 s before)'

    check('PLT-155 WEB-81a WEB-104e media slots; a tape without one is listed as not served', no_room)
    check('PLT-073 the size is recorded while a host polls', recorded)
    retire('/CD5-d.iso', *tapes)


def main():
    global SDEV
    SDEV = f'/sys/bus/scsi/devices/{host()}:0:5:0'
    if not shutil.which('xorriso'):
        raise RigFailure('xorriso is not installed')
    # The password takes effect after a restart (BCF-80).
    board_set(('web.password', PASSWORD))
    restart()
    wait_web()
    put_back()
    held = hold()
    d = tempfile.mkdtemp()
    try:
        exp = make_images(d)
        for phase in (phase_a, phase_b, phase_c, phase_d):
            phase(d, exp)
        check('TST-10 TGT-42c no bus errors on the host', host_errors)
    finally:
        shutil.rmtree(d, ignore_errors=True)
        try:
            priv('--id', '5', 'umount')
            priv('--id', '5', 'delete')
        except RigFailure:
            pass
        put_back(leftovers=True)
        back = {e['n'] for e in entries()}
        missing = [h for h in held if h not in back]
        if missing:
            raise RigFailure(f'not renamed back: {missing}')
    return 1 if failures else 0


if __name__ == '__main__':
    try:
        sys.exit(main())
    except RigFailure as e:
        sys.exit(failure_row('CD-ROM suite', e))
    except (OSError, ValueError, KeyError) as e:
        # A request that ran into a restart or a reset connection, or an
        # answer without the expected fields: the board's, with a row.
        sys.exit(failure_row('CD-ROM suite', BoardFailure(f'{type(e).__name__}: {e}')))
