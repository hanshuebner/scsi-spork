#!/usr/bin/env python3
"""modes.py: the card modes and the conversion between them (TST-12).

Starts from compatible mode, puts a test disk HD5_512.hda on the card and
converts the card to native mode and back twice: first with the web
interface to native mode and the console to compatible mode, then the
other way round. After every conversion it checks the mode in the status
and on the console, the names of the renamed files, and that IDs 4 and 5
answer the Linux host with their sizes and the data written before. In
native mode it takes ID 5 off the bus with `enabled = false`, shows that
a file named HD5_512.hda puts no device at ID 5 without a table, and that
a table naming it does.

At the end the test disk is deleted, the card's files get their names
back and its card configuration is written back; hil/modes.sh writes the
board configuration back. Prints one Markdown table row per check.
Exit code: 0 all pass, 1 a check failed, 2 rig failure.
"""
import glob
import os
import re
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cdrom  # noqa: E402
from cdrom import call, check, delete, entries, rename, upload, web  # noqa: E402
from wifi import BoardFailure, RigFailure, board_set, console, failure_row, priv, restart  # noqa: E402

TEST = 'HD5_512.hda'
TEST_SECTORS = 2048
ASIDE = 'hilmodes-'
PATTERN = 65536
data = {}
# The test disk's contents as uploaded, to tell a lost write from other
# damage when ID 5 reads back different.
uploaded = b''


def q(s):
    return urllib.parse.quote(s, safe='')


def get(path, timeout=60):
    # A conversion restarts the board several times (plan, run, load); a
    # GET that meets a restart is asked again for up to 30 s.
    end = time.time() + 30
    while True:
        try:
            st, body = web(path, timeout=timeout)
            break
        except (ConnectionError, TimeoutError, urllib.error.URLError):
            if time.time() > end:
                raise
            time.sleep(1)
    if st != 200:
        raise RigFailure(f'{path.split("?")[0]}: HTTP {st} {body}')
    return body


def status():
    return get('/api/status')


def targets():
    """SCSI ID -> the path of its medium, for the IDs that answer."""
    return {t['id']: (t.get('medium') or {}).get('path') for t in status()['targets']}


def wait_targets(present=(), absent=(), timeout=60):
    end = time.time() + timeout
    while True:
        t = targets()
        if all(i in t for i in present) and not any(i in t for i in absent):
            return t
        if time.time() > end:
            raise AssertionError(f'targets {sorted(t)}; expected {sorted(present)} and not {sorted(absent)}')
        time.sleep(1)


# ---- The host side ----

def disk(i, need=True):
    """Removes ID i from Linux and scans it again: its block device, or
    None when it does not answer and `need` is false."""
    priv('--id', str(i), 'delete')
    time.sleep(1)
    priv('--id', str(i), 'scan')
    end = time.time() + (20 if need else 6)
    while time.time() < end:
        b = glob.glob(f'/sys/bus/scsi/devices/{cdrom.host()}:0:{i}:0/block/sd*')
        if b and os.access('/dev/' + os.path.basename(b[0]), os.R_OK | os.W_OK):
            return '/dev/' + os.path.basename(b[0])
        time.sleep(0.5)
    if need:
        raise AssertionError(f'ID {i} does not attach as a disk')
    return None


def sectors(dev):
    return int(open(f'/sys/block/{os.path.basename(dev)}/size').read())


def dd(*args, data_in=None):
    r = subprocess.run(['dd', *args, 'status=none'], input=data_in, capture_output=True, timeout=120)
    assert r.returncode == 0, f'dd: {r.stderr.decode().strip()[-150:]}'
    return r.stdout


def write_pattern(i):
    dev = disk(i)
    data[i] = os.urandom(PATTERN)
    cdrom.dd_id(i, f'bs={PATTERN}', 'count=1', 'oflag=direct', data_in=data[i])
    return dev


def same(i, size):
    """ID i answers with `size` sectors and the data the host wrote."""
    dev = disk(i)
    n = sectors(dev)
    assert n == size, f'ID {i}: {n} sectors, expected {size}'
    got = cdrom.dd_id(i, f'bs={PATTERN}', 'count=1', 'iflag=direct')
    priv('--id', str(i), 'delete')
    assert got == data[i], f'ID {i}: the data written before reads back different ({difference(i, got)})'
    return f'ID {i} {n} sectors, data unchanged'


def difference(i, got):
    """Which of the pattern's sectors differ and what they hold instead:
    the uploaded test disk (the write is lost), zeros or other data. The
    board's log goes to $MODES_LOG for the diagnosis."""
    n = PATTERN // 512
    bad = [k for k in range(n) if got[k * 512:(k + 1) * 512] != data[i][k * 512:(k + 1) * 512]]
    old = sum(1 for k in bad if i == 5 and got[k * 512:(k + 1) * 512] == uploaded[k * 512:(k + 1) * 512])
    zero = sum(1 for k in bad if got[k * 512:(k + 1) * 512] == bytes(512))
    where = os.environ.get('MODES_LOG')
    if where:
        try:
            st, j = web('/api/log')
            with open(where, 'a') as f:
                f.write(f'---- ID {i} differs ----\n')
                for line in (j or {}).get('text', '').splitlines():
                    if not any(w in line.lower() for w in ('ssid', 'pass', 'psk', 'network "')):
                        f.write(line + '\n')
        except OSError:
            pass
    return (f'{len(bad)} of {n} sectors from {bad[0] if bad else "-"}: '
            f'{old} as uploaded, {zero} zeros, {len(bad) - old - zero} other')


# ---- The card configuration ----

def config():
    return get('/api/config')


def put_config(text):
    c = config()
    st, j = web(f'/api/config?rev={c["rev"]}&apply=1', ('\n\n' + text).encode(), timeout=60)
    if st != 200 or not j or j.get('error') or j.get('conflict'):
        raise AssertionError(f'card configuration not saved: HTTP {st} {j}')


def without_table(text, table):
    out, skip = [], False
    for line in text.splitlines(keepends=True):
        s = line.strip()
        if s.startswith('['):
            skip = s == f'[{table}]'
        if not skip:
            out.append(line)
    return ''.join(out)


def with_line(text, table, line):
    """`line` added as the first key of `[table]`."""
    lines = text.splitlines(keepends=True)
    i = next(n for n, l in enumerate(lines) if l.strip() == f'[{table}]')
    lines.insert(i + 1, line + '\n')
    return ''.join(lines)


# ---- The conversions ----

def wait_converted(to, timeout=180):
    end = time.time() + timeout
    while time.time() < end:
        s = status()
        c = s['config']['convert']
        if not c['running'] and s['config']['mode'] == to and c['outcome'].startswith(f'Converted to {to} mode'):
            return c['outcome']
        if not c['running'] and c['outcome'] and not c['outcome'].startswith('Converted'):
            raise AssertionError(f'conversion to {to} mode: {c["outcome"]}')
        time.sleep(1)
    raise AssertionError(f'no outcome of the conversion to {to} mode after {timeout} s')


def convert_web(to):
    """The plan and the conversion through the web interface (WEB-145):
    (renames, outcome). Each request restarts the board, whose start-up
    plans or runs it (SCF-81, SCF-85); `web` waits for it."""
    st, j = web(f'/api/convert/plan?to={to}', b'', timeout=60)
    assert st == 200 and j and j.get('restarting'), f'plan request: HTTP {st} {j}'
    st, plan = web(f'/api/convert/plan?to={to}&from=0', timeout=60)
    assert st == 200 and plan and not plan.get('error'), f'plan: HTTP {st} {plan}'
    fp = plan['fingerprint']
    while plan.get('next') is not None:
        st, k = web(f'/api/convert/plan?to={to}&from={plan["next"]}&fingerprint={fp}', timeout=60)
        assert st == 200 and k and not k.get('error'), f'plan page: HTTP {st} {k}'
        for key in ('renames', 'devices', 'notes', 'quirks'):
            plan[key] = (plan.get(key) or []) + (k.get(key) or [])
        plan['next'] = k.get('next')
    assert not plan.get('blocked'), f'plan blocked: {plan.get("notes")}'
    st, j = web(f'/api/convert/run?to={to}&fingerprint={fp}', b'', timeout=60)
    assert st == 200 and j and j.get('restarting'), f'run: HTTP {st} {j}'
    return [tuple(r) for r in plan['renames']], wait_converted(to)


def convert_console(to):
    """The plan and the conversion through the console (SCF-90): each
    line restarts the board, and the plan comes into the log, which the
    console shows when it attaches again."""
    t = time.time()
    out = console(20, f':convert {to}\r')
    assert 'planning after a restart' in out, f'no plan request: {out.strip()[-160:]}'
    cdrom.wait_restarted(since=t)
    out = console(5)
    at = out.rfind(f'Conversion to {to} mode:')
    end = out.find(f'Type :convert {to} y to convert', at)
    assert at >= 0 and end > at, f'the console showed no plan: {out.strip()[-200:]}'
    renames = re.findall(r'\s(/[^\r\n]*?) -> (/[^\r\n]*?)\r?$', out[at:end], re.M)
    t = time.time()
    out = console(20, f':convert {to} y\r')
    assert 'converting after a restart' in out, f'no run: {out.strip()[-160:]}'
    cdrom.wait_restarted(since=t)
    return renames, wait_converted(to)


def converted(to, via, expect):
    """One conversion with its checks; `expect` maps the test disk's and
    ID 4's paths before to their names after."""
    renames, outcome = (convert_web if via == 'web' else convert_console)(to)
    hidden = [n for _, n in renames if os.path.basename(n).startswith('.')]
    assert not hidden, f'renamed to hidden names: {hidden}'
    got = dict(renames)
    for old, new in expect.items():
        assert got.get(old) == new, f'{old} renamed to {got.get(old)}, expected {new}'
    out = console(3, ':mode\r')
    # The console's log lines may come in between (`card mode: Console:
    # :mode` then `native; configuration: …`).
    m = re.findall(r'(native|compatible); configuration', out)
    assert m and m[-1] == to, f':mode says {" ".join(out.split())[-80:]}'
    t = wait_targets(present=(4, 5))
    names = {n['n'] for n in entries()}
    assert all(t[i] for i in (4, 5)), f'targets {t}' 
    for new in expect.values():
        assert new.lstrip('/') in names, f'{new} is not on the card'
    return t, f'{outcome}; via the {via}; ' + ', '.join(f'{o} -> {n}' for o, n in renames)


def native_checks(t):
    """Native mode: enabled, names without meaning, a table that names
    the file (SCF-15, SCF-62, SCF-60)."""
    text = config()['text']

    def off():
        assert '[device.5]' in text, 'no [device.5] after the conversion'
        put_config(with_line(text, 'device.5', 'enabled = false'))
        wait_targets(present=(4,), absent=(5,))
        assert disk(5, need=False) is None, 'ID 5 answers the host with enabled = false'
        return 'ID 5 does not answer'
    check('SCF-15 TST-12 native: enabled = false takes ID 5 off the bus', off)

    def by_name():
        put_config(without_table(text, 'device.5'))
        # From round 2 on the native name is TEST already (SCF-99).
        if os.path.basename(t[5]) != TEST:
            rename(t[5], TEST)
        call('/api/reload')
        wait_targets(present=(4,), absent=(5,))
        assert disk(5, need=False) is None, f'ID 5 answers the host with {TEST} and no table'
        return f'{TEST} on the card, no [device.5]: ID 5 does not answer'
    check('SCF-62 TST-12 native: a file name puts no device at an ID', by_name)

    def table():
        put_config(config()['text'].rstrip('\n') + f'\n\n[device.5]\nimage = "/{TEST}"\ntype = "fixed"\n')
        wait_targets(present=(4, 5))
        return same(5, TEST_SECTORS)
    check('SCF-60 TST-12 native: a table that names the file puts it at ID 5', table)


def main():
    cdrom.PREFIX = ''
    # The password takes effect after a restart (BCF-80).
    board_set(('web.password', cdrom.PASSWORD))
    restart()
    cdrom.wait_web()
    s = status()
    if s['config']['convert']['journal']:
        raise RigFailure('a conversion journal is on the card (WEB-146)')
    if s['config']['mode'] != 'compatible':
        raise RigFailure(f'the card is in {s["config"]["mode"]} mode; the suite starts from compatible mode')
    cfg = config()
    start_source = s['config']['source']
    start_targets = {i: p for i, p in targets().items()}
    leftover = re.compile(r'^(' + re.escape(ASIDE) + r'.*|_*(HD5_512|scsi5-fixed).*\.hda)$')
    # A run that failed may leave one open at ID 5: renamed out of
    # discovery and reloaded, it can go.
    gone = [e['n'] for e in entries() if leftover.match(e['n'])]
    for n in gone:
        rename('/' + n, cdrom.TRASH + n)
    if gone:
        call('/api/reload')
        wait_targets(present=(4,), absent=(5,))
        cdrom.delete_trash()
    start_names = {e['n'] for e in entries()}
    if 4 not in start_targets or 5 in start_targets:
        raise RigFailure(f'expected a disk at ID 4 and nothing at ID 5; targets {sorted(start_targets)}')
    id4 = start_targets[4]
    size4 = None
    try:
        global uploaded
        uploaded = os.urandom(TEST_SECTORS * 512)
        with tempfile.NamedTemporaryFile() as f:
            f.write(uploaded)
            f.flush()
            upload(f.name, '/' + TEST)
        call('/api/reload')

        def compatible():
            nonlocal size4
            wait_targets(present=(4, 5))
            dev = write_pattern(5)
            n = sectors(dev)
            assert n == TEST_SECTORS, f'ID 5: {n} sectors, expected {TEST_SECTORS}'
            size4 = sectors(write_pattern(4))
            return f'ID 5 {TEST} {n} sectors by its name; ID 4 {id4} {size4} sectors'
        check('CFG-073 TST-12 compatible: the test disk answers at ID 5 by its name', compatible)
        if size4 is None:
            return 1

        # SCF-83: the native names; SCF-88: the names back in compatible
        # mode, prefix, ID, and the block size when it is not the default.
        to_native = {f'/{TEST}': '/scsi5-fixed.hda', id4: '/scsi4-fixed.hda'}
        # The media per mode of the first round: the second gives the same
        # names (SCF-99), except for the test disk, which native_checks
        # renames.
        first = {}

        def as_first(mode, t):
            if mode not in first:
                first[mode] = t
                return ''
            diff = {i: (first[mode].get(i), t.get(i)) for i in set(first[mode]) | set(t)
                    if i != 5 and first[mode].get(i) != t.get(i)}
            assert not diff, f'{mode} names differ from the first round: {diff}'
            return '; the same names as in round 1'
        for rnd, (there, back) in enumerate((('web', 'console'), ('console', 'web')), 1):
            t = {}

            def native():
                nonlocal t
                t, detail = converted('native', there, to_native if rnd == 1 else {})
                same(4, size4)
                same(5, TEST_SECTORS)
                return detail + '; IDs 4 and 5 unchanged' + as_first('native', t)
            check(f'SCF-81 SCF-82 SCF-83 SCF-99 TST-12 round {rnd}: to native mode through the {there}', native)
            if 5 not in t:
                return 1
            native_checks(t)

            def compat():
                t, detail = converted('compatible', back, {})
                # The names assign the IDs again (SCF-88, CFG-073).
                for i in (4, 5):
                    assert os.path.basename(t[i]).upper().startswith(f'HD{i}'), f'ID {i} at {t[i]}'
                same(4, size4)
                same(5, TEST_SECTORS)
                return detail + '; IDs 4 and 5 unchanged' + as_first('compatible', t)
            check(f'SCF-88 SCF-99 TST-12 round {rnd}: to compatible mode through the {back}', compat)
            if cdrom.failures:
                return 1
            # The second round compares its names with the first's.
            to_native = {}
        sector_format()
    finally:
        try:
            restore(start_targets, start_source, cfg)
        except AssertionError as e:
            raise RigFailure(f'the card is not as before: {e}')

    def end():
        t = targets()
        assert t == start_targets, f'targets {t}, before {start_targets}'
        names = {e['n'] for e in entries()}
        logs = re.compile(r'^(last)?log[0-9]*\.txt$')
        diff = {n for n in names ^ start_names if not logs.match(n)}
        assert not diff, f'card root differs from before: {sorted(diff)}'
        mode = status()['config']['mode']
        assert mode == 'compatible', f'{mode} mode at the end'
        return f'compatible mode, the same files and devices as before: {sorted(t)}'
    check('TST-12 the card as before the suite', end)
    return 1 if cdrom.failures else 0


# Card sectors before the file system, where SD cards keep the 4 MiB
# alignment gap: a 1 MiB disk there (SCF-95).
RANGE = (2048, 4095)


def sector_format():
    """SCF-95 to SCF-98: ID 5 on a range of card sectors before the file
    system, from a `[device.5]` table with `sector-sd-begin` and
    `sector-sd-end`. The range lies clear of the file system, so the card
    configuration stays editable and puts the card back; a conversion is
    refused."""
    before = config()
    if before.get('source') != 'spork.toml':
        raise RigFailure(f'the card configuration comes from {before.get("source")}, not spork.toml')
    first, last = RANGE
    try:
        def ranged():
            put_config(before['text'] + f'\n[device.5]\nsector-sd-begin = {first}\nsector-sd-end = {last}\n')
            # The test disk answers at ID 5 before: wait for the mode.
            end = time.time() + 60
            while (mode := status()['config']['mode']) != 'sector format' and time.time() < end:
                time.sleep(1)
            assert mode == 'sector format', f'{mode} mode'
            dev = disk(5)
            n = sectors(dev)
            assert n == last - first + 1, f'ID 5: {n} sectors, expected {last - first + 1}'
            data = os.urandom((last - first + 1) * 512)
            cdrom.dd_id(5, 'bs=65536', 'oflag=direct', data_in=data)
            got = cdrom.dd_id(5, 'bs=65536', 'iflag=direct')
            assert got == data, 'the range reads back different'
            st, j = web('/api/convert/plan?to=native', b'', timeout=60)
            refused = st != 200 or not j or not j.get('restarting')
            assert refused, f'a conversion was accepted: HTTP {st} {j}'
            return (f'ID 5 on card sectors {first} to {last}, sector format mode, '
                    f'1 MiB written and read back, conversion refused ({(j or {}).get("error", st)})')
        check('SCF-95 SCF-96 SCF-98 TST-12 sector format: ID 5 on a range of card sectors', ranged)
    finally:
        try:
            priv('--id', '5', 'delete')
        except RigFailure:
            pass
        put_config(before['text'])
        call('/api/reload')
        time.sleep(2)
        if status()['config']['mode'] != 'compatible':
            raise RigFailure('the card is not back in compatible mode after the sector format check')


def restore(start_targets, start_source, cfg):
    """Puts the card back as far as it goes; a failure here is a rig
    failure, since the next runs depend on the card."""
    try:
        priv('--id', '5', 'delete')
    except RigFailure:
        pass
    s = status()
    if s['config']['mode'] != 'compatible':
        convert_web('compatible')
    t = targets()
    if 5 in t and t[5]:
        rename(t[5], ASIDE + os.path.basename(t[5]))
    for e in entries():
        if e['n'] == TEST:
            rename('/' + TEST, ASIDE + TEST)
    if start_source == 'spork.toml':
        put_config(cfg['text'])
    else:
        st, j = web_delete('/api/config')
        if st != 200:
            raise RigFailure(f'card configuration not removed: HTTP {st} {j}')
    call('/api/reload')
    time.sleep(2)
    t = targets()
    for i, orig in start_targets.items():
        cur = t.get(i)
        if not cur or not orig or cur == orig:
            continue
        if os.path.dirname(cur) == os.path.dirname(orig):
            rename(cur, os.path.basename(orig))
        elif os.path.basename(cur) == os.path.basename(orig):
            # An image directory: its entry keeps its name, the folder moved.
            rename(os.path.dirname(cur), os.path.basename(os.path.dirname(orig)))
    call('/api/reload')
    time.sleep(2)
    # The test disk, also as a file the conversion took out of discovery
    # with a leading `_` (SCF-88).
    test = re.compile(r'^(' + re.escape(ASIDE) + r'.*|_+(HD5_512|scsi5-fixed).*\.hda)$')
    for e in entries():
        if test.match(e['n']):
            delete('/' + e['n'])


def web_delete(path):
    return cdrom.web(path, method='DELETE')


if __name__ == '__main__':
    try:
        sys.exit(main())
    except RigFailure as e:
        sys.exit(failure_row('card mode suite', e))
    except (OSError, ValueError, KeyError) as e:
        # A request that ran into a restart or a reset connection, or an
        # answer without the expected fields: the board's, with a row.
        sys.exit(failure_row('card mode suite', BoardFailure(f'{type(e).__name__}: {e}')))
