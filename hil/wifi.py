#!/usr/bin/env python3
"""wifi.py [auth|dhcp|scan|all] [CASE...]: the boards' WiFi client against test
networks on the lab access point (spork-lab-ap.service; TST-9).

Each case starts a network on the lab adapter through the privileged
helper (ap-case, dhcp-case), with a random network name and password made
for the run, sets every board over its USB console, restarts them and
checks the outcome on each at the same time: joined and answering at its
address, or the expected log line (NET-7, NET-7a, NET-11 to NET-13,
WEB-30); the scan cases check that "Find networks" lists the test network
while joined and with no network set (WEB-155, WEB-155a). The boards come from WIFI_BOARDS (`name,TTY,IP;…`), or the one
board of TTY and BOARD_IP. Prints one Markdown table row per case and
board. Called by hil/wifi.sh, which holds the boards' locks and restores
their configurations afterwards; this script restores the lab access
point. Exit code: 0 all pass, 1 a case failed, 2 rig failure.

The other suites use console(), board_set() and the rest for the board of
TTY and BOARD_IP.
"""
import glob
import json
import os
import re
import secrets
import select
import struct
import subprocess
import sys
import termios
import threading
import time
import fcntl

# The board's SCSI adapter (hil/lib.sh, SCSI_PCI) for the disk subcommands.
PRIV = ['sudo', '-n', '/usr/local/libexec/spork-hil-priv', '--pci', os.environ.get('SCSI_PCI', '0000:04:07.0')]
BOARD = os.environ.get('BOARD_IP', '10.99.0.2')
NAME = 'spork-case-' + secrets.token_hex(3)


def sh(*a, **k):
    return subprocess.run(a, capture_output=True, text=True, **k)


def priv(*a, stdin=None):
    r = subprocess.run(PRIV + list(a), input=stdin, capture_output=True, text=True)
    if r.returncode != 0:
        raise RigFailure(f'spork-hil-priv {a[0]}: {r.stderr.strip()[:200]}')
    return r.stdout


class RigFailure(Exception):
    pass


class BoardFailure(RigFailure):
    """The board stopped answering on a link the rig itself does not
    break (its USB console, its web interface): a fault of the board or
    its firmware, which fails the run, not the rig."""


# The suite's way to read the board's RAM log (`/api/log` with its
# password), set by hil/cdrom.py; failure_row keeps the log of a board
# failure in hil-out/board-failure.log, for its `Start:` line (PLT-003).
BOARD_LOG = None


def keep_board_log(suite):
    if BOARD_LOG is None:
        return
    end = time.time() + 30
    while time.time() < end:
        try:
            text = BOARD_LOG()
        except Exception:
            text = None
        if text:
            os.makedirs('hil-out', exist_ok=True)
            with open('hil-out/board-failure.log', 'a') as f:
                f.write(f'---- {suite}, {time.strftime("%H:%M:%S")} ----\n')
                for line in text.splitlines():
                    if not re.search(r'ssid|pass|psk|join|network "|"spork-', line, re.I):
                        f.write(line + '\n')
            return
        time.sleep(2)


def failure_row(suite, e):
    """The summary row of a suite that stopped on `e`, and its exit
    code: 1 for a board failure, 2 for a rig failure."""
    if isinstance(e, BoardFailure):
        print(f'| {suite} | **BOARD FAILURE** | {e} |', flush=True)
        keep_board_log(suite)
        return 1
    print(f'| {suite} | RIG FAILURE | {e} |', flush=True)
    return 2


def answer(out, line):
    """What the console printed after the last echo of `line`: the answer
    to that line command alone. The console replays the boot log on
    connect, whose lines (an unknown card manufacturer, say) must not
    count as the command's error."""
    # The echo starts a line; the log's "Console: :set …" lines do not.
    m = None
    for m in re.finditer(r'(?m)^' + re.escape(line), out):
        pass
    return out[m.end():] if m else ''


def console(secs, *keys, tty=None):
    """The board's USB console: sends keys (\\r ends a line) with a pause
    and returns what the board printed within secs, quoted values masked."""
    # The console goes away for a moment while the board restarts, also
    # right after it opened (the board restarts 0.3 s after its answer,
    # PLT-115): a session that fails before its first key starts again.
    end = time.time() + 15
    while True:
        try:
            return session(secs, keys, tty)
        except Retry:
            if time.time() > end:
                raise BoardFailure('no USB console of the board for 15 s')
            time.sleep(0.5)


class Retry(Exception):
    pass


def session(secs, keys, tty):
    devs = sorted(glob.glob(tty or os.environ.get('TTY', '/dev/serial/by-id/usb-scsi-spork_scsi-spork_E6614103E77F932F-*')))
    try:
        fd = os.open(devs[0], os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK) if devs else None
    except OSError:
        fd = None
    if fd is None:
        raise Retry()
    sent = False
    try:
        a = termios.tcgetattr(fd)
        a[0] = 0
        a[1] = 0
        a[2] = termios.CS8 | termios.CREAD | termios.CLOCAL | termios.HUPCL
        a[3] = 0
        termios.tcsetattr(fd, termios.TCSANOW, a)
        fcntl.ioctl(fd, 0x5417, struct.pack('I', 2))  # TIOCMBIC DTR
        time.sleep(0.3)
        fcntl.ioctl(fd, 0x5416, struct.pack('I', 2))  # TIOCMBIS DTR
        out = b''
        end = time.time() + secs

        def pump(t):
            nonlocal out
            stop = time.time() + t
            while time.time() < stop:
                r, _, _ = select.select([fd], [], [], 0.1)
                if r:
                    try:
                        d = os.read(fd, 4096)
                    except OSError:
                        return False
                    if not d:
                        return False
                    out += d
            return True

        if not pump(1.0) and not out:
            raise Retry()
        for k in keys:
            os.write(fd, k.encode())
            sent = True
            if not pump(0.7):
                break
        pump(max(0.0, end - time.time()))
    except OSError:
        if sent:
            raise
        raise Retry()
    finally:
        try:
            os.close(fd)
        except OSError:
            pass
    text = out.decode(errors='replace').replace('\r', '')
    return re.sub(r'"[^"]*"', '"…"', text)


def q(s):
    return '"' + s.replace('\\', '\\\\').replace('"', '\\"') + '"'


def board_set(*settings, tty=None):
    """:set KEY VALUE lines; a refused value is a test failure of the script."""
    out = console(2 + 2 * len(settings), *[f':set {k} {q(v)}\r' for k, v in settings], tty=tty)
    bad = re.search(r'not a value|not a number|unknown (key|name|table|device|command)|too long|expected', out)
    if bad:
        raise RigFailure(f'the console refused a setting: {bad.group(0)}')


def board_unset(*keys, tty=None):
    console(2 + 2 * len(keys), *[f':unset {k}\r' for k in keys], tty=tty)


def restart(tty=None):
    console(1, 'r', 'y', tty=tty)
    t = time.time()
    # The old console goes away after the answer (PLT-115).
    time.sleep(1.0)
    return t


def answers(ip, timeout):
    end = time.time() + timeout
    while time.time() < end:
        if sh('ping', '-c', '1', '-W', '1', ip).returncode == 0:
            return True
        time.sleep(0.5)
    return False


def wifi_lines(log, n):
    return ' / '.join([l.split('] ')[-1].strip() for l in log.splitlines() if 'WiFi' in l][-n:])


def board_mac(tty=None):
    m = re.search(r'MAC ([0-9a-f]{2}(?::[0-9a-f]{2}){5})', console(1, tty=tty))
    if not m:
        raise RigFailure('the board logged no WiFi MAC address')
    return m.group(1)


class Board:
    """One board of the suite: its console, its address on the lab network
    (ip), the address the address-change case moves it to (ip + 1) and its
    static address (10.99.0.50 + index)."""

    def __init__(self, name, tty, ip, index):
        self.name, self.tty, self.ip = name, tty, ip
        a, b = ip.rsplit('.', 1)
        self.moved = f'{a}.{int(b) + 1}'
        self.static = f'{a}.{50 + index}'
        self.mac = None

    def console(self, secs, *keys):
        return console(secs, *keys, tty=self.tty)

    def set(self, *settings):
        board_set(*settings, tty=self.tty)

    def unset(self, *keys):
        board_unset(*keys, tty=self.tty)

    def restart(self):
        return restart(tty=self.tty)


def boards_from_env():
    spec = os.environ.get('WIFI_BOARDS', '')
    if spec:
        return [Board(*part.split(','), i) for i, part in enumerate(spec.split(';')) if part]
    return [Board(os.environ.get('HIL_BOARD', 'board'),
                  os.environ.get('TTY', '/dev/serial/by-id/usb-scsi-spork_scsi-spork_E6614103E77F932F-*'), BOARD, 0)]


def each(boards, fn):
    """fn(board) on every board at the same time; the results in order. A
    RigFailure on one board is raised after all have finished."""
    res = [None] * len(boards)
    errs = []

    def run(i, b):
        try:
            res[i] = fn(b)
        except RigFailure as e:
            errs.append(RigFailure(f'{b.name}: {e}'))
        except Exception as e:  # noqa: BLE001 - reported as a rig failure
            errs.append(RigFailure(f'{b.name}: {type(e).__name__}: {e}'))

    ts = [threading.Thread(target=run, args=(i, b)) for i, b in enumerate(boards)]
    for t in ts:
        t.start()
    for t in ts:
        t.join()
    if errs:
        raise errs[0]
    return res


def dhcp_case(boards, lease, router=False, moved=False):
    """The case's DHCP server: a fixed address for each board."""
    args = []
    for b in boards:
        args += [b.moved if moved else b.ip, b.mac]
    priv('dhcp-case', str(lease), args[0], '1' if router else '0', *args[1:])


# ---- security (NET-7, NET-7a, NET-13) ----------------------------------

WPA2 = 'wpa=2\nwpa_key_mgmt=WPA-PSK\nrsn_pairwise=CCMP'
SAE = 'wpa=2\nwpa_key_mgmt=SAE\nrsn_pairwise=CCMP\nieee80211w=2\nsae_pwe=2'
TRANSITION = 'wpa=2\nwpa_key_mgmt=WPA-PSK SAE\nrsn_pairwise=CCMP\nieee80211w=1\nsae_pwe=2'

# name, access point security, board security, password kind, expectation
AUTH = [
    ('WPA2 / wpa2', WPA2, 'wpa2', 'pass', 'join'),
    ('WPA2 / wpa2-aes', WPA2, 'wpa2-aes', 'pass', 'join'),
    ('WPA+WPA2 mixed / wpa2', 'wpa=3\nwpa_key_mgmt=WPA-PSK\nwpa_pairwise=TKIP CCMP\nrsn_pairwise=CCMP', 'wpa2', 'pass', 'join'),
    ('WPA TKIP only / wpa2', 'wpa=1\nwpa_key_mgmt=WPA-PSK\nwpa_pairwise=TKIP', 'wpa2', 'pass', 'join'),
    ('open / no password', '', 'wpa2', 'empty', 'join'),
    ('WPA2 64-digit key / wpa2', WPA2, 'wpa2', 'hex', 'join'),
    ('WPA2 PMF required / wpa2-aes', 'wpa=2\nwpa_key_mgmt=WPA-PSK-SHA256\nrsn_pairwise=CCMP\nieee80211w=2', 'wpa2-aes', 'pass', 'join'),
    ('WPA3 SAE / wpa3', SAE, 'wpa3', 'pass', 'join'),
    ('WPA3 SAE hunting-and-pecking / wpa3', SAE.replace('sae_pwe=2', 'sae_pwe=0'), 'wpa3', 'pass', 'join'),
    ('WPA3 SAE PMF optional / wpa3-wpa2', 'wpa=2\nwpa_key_mgmt=SAE\nrsn_pairwise=CCMP\nieee80211w=1\nsae_pwe=0', 'wpa3-wpa2', 'pass', 'join'),
    ('WPA3 transition / wpa3-wpa2', TRANSITION, 'wpa3-wpa2', 'pass', 'join'),
    ('WPA3 transition / wpa2', TRANSITION, 'wpa2', 'pass', 'join'),
    ('hidden WPA2 / wpa2', WPA2 + '\nignore_broadcast_ssid=1', 'wpa2', 'pass', 'join'),
    ('WPA3 SAE / wpa2 (wrong security)', SAE, 'wpa2', 'pass', r'connection failed|authentication failed'),
    ('WPA2 / wrong password', WPA2, 'wpa2', 'wrong', r'authentication failed'),
    ('no access point', None, 'wpa2', 'pass', r'network not found'),
]


def auth_case(boards, case):
    """One security case on every board at once: [(ok, detail)] per board."""
    name, sec, security, kind, expect = case
    password = {'hex': secrets.token_hex(32), 'empty': ''}.get(kind, secrets.token_urlsafe(15))
    board_pw = 'x' + secrets.token_urlsafe(15) if kind == 'wrong' else password
    dhcp_case(boards, 86400)
    if sec is None:
        priv('ap-off')
    else:
        conf = f'ssid={NAME}\n'
        if sec:
            conf += sec + '\n'
            if 'SAE' in sec:
                conf += f'sae_password={password}\n'
            if 'WPA-PSK' in sec:
                conf += f'wpa_psk={password}\n' if kind == 'hex' else f'wpa_passphrase={password}\n'
        priv('ap-case', stdin=conf)
        time.sleep(2)

    def one(b):
        b.set(('wifi.ssid', NAME), ('wifi.password', board_pw), ('wifi.security', security))
        t0 = b.restart()
        if expect == 'join':
            if answers(b.ip, 45):
                r = sh('ping', '-c', '20', '-i', '0.2', b.ip).stdout.splitlines()[-1]
                return True, f'answers {time.time() - t0:.0f} s after the restart; ping {r.split("=")[-1].strip()}'
            return False, 'no answer in 45 s: ' + wifi_lines(b.console(1), 4) + ' / access point: ' + \
                ' / '.join(priv('ap-log').splitlines()[-4:])
        end = time.time() + 40
        while time.time() < end:
            m = re.search(expect, b.console(1))
            if m:
                return True, f'logged "{m.group(0)}" {time.time() - t0:.0f} s after the restart'
            time.sleep(2)
        return False, 'expected log line missing: ' + wifi_lines(b.console(1), 3)

    return each(boards, one)


# ---- DHCP (WEB-30, NET-13) ---------------------------------------------

class Trace:
    """DHCP messages on the lab adapter while it runs, by client MAC."""

    def __init__(self, secs):
        self.p = subprocess.Popen(PRIV + ['dhcp-trace', str(secs)], stdout=subprocess.PIPE,
                                  stderr=subprocess.DEVNULL, text=True)
        self.lines = []
        self.t = threading.Thread(target=self._read, daemon=True)
        self.t.start()
        time.sleep(1)

    def _read(self):
        # tcpdump -vv: a packet starts with its BOOTP/DHCP line; its
        # Client-Ethernet-Address line names the board.
        mac = None
        for l in self.p.stdout:
            if 'BOOTP/DHCP' in l:
                mac = None
            m = re.search(r'Client-Ethernet-Address ([0-9a-f]{2}(?::[0-9a-f]{2}){5})', l)
            if m:
                mac = m.group(1)
            self.lines.append((time.time(), mac, l))

    def wait(self):
        self.p.wait()
        self.t.join(2)

    def messages(self, mac):
        return [(t, m.group(1)) for t, a, l in self.lines
                if a == mac and (m := re.search(r'DHCP-Message[^:]*: (\w+)', l))]

    def hostname(self, mac):
        for _, a, l in self.lines:
            m = re.search(r'Hostname[^:]*: "?([^"\s]*)"?', l)
            if a == mac and m:
                return m.group(1)


def dhcp_cases(boards):
    """The DHCP cases on every board at once: [(case, [(ok, detail)])]."""
    password = secrets.token_urlsafe(15)
    dhcp_case(boards, 86400)
    priv('ap-case', stdin=f'ssid={NAME}\n{WPA2}\nwpa_passphrase={password}\n')
    time.sleep(2)
    each(boards, lambda b: b.set(('wifi.ssid', NAME), ('wifi.password', password), ('wifi.security', 'wpa2')))
    out = []

    for router in (False, True):
        dhcp_case(boards, 86400, router=router)
        tr = Trace(40)

        def joined(b):
            t0 = b.restart()
            return answers(b.ip, 35), time.time() - t0

        up = each(boards, joined)
        tr.wait()

        def check(b, ok, dt):
            addr = [l for l in b.console(1).splitlines() if 'WiFi: address' in l][-1:]
            gw = bool(addr) and 'gateway 10.99.0.1' in addr[0]
            host = tr.hostname(b.mac)
            return (ok and bool(host) and gw == router,
                    f'answers {dt:.0f} s after the restart; host name option {host!r}; '
                    f'{addr[0].split("] ")[-1] if addr else "no address logged"}')

        out.append((f'host name, router option {"on" if router else "off"}',
                    each(boards, lambda b: check(b, *up[boards.index(b)]))))

    dhcp_case(boards, 40)
    t0s = each(boards, lambda b: b.restart())
    up = each(boards, lambda b: answers(b.ip, 45))
    tr = Trace(152)
    pings = each(boards, lambda b: sh('ping', '-c', '150', '-i', '1', '-W', '1', b.ip).stdout if up[boards.index(b)] else '')
    tr.wait()

    def renewal(b):
        i = boards.index(b)
        if not up[i]:
            return False, 'no answer after the restart'
        got = int(re.search(r'(\d+) received', pings[i]).group(1))
        reqs = [round(t - t0s[i]) for t, m in tr.messages(b.mac) if m == 'Request']
        acks = sum(1 for _, m in tr.messages(b.mac) if m == 'ACK')
        return (got >= 147 and len(reqs) >= 5 and acks >= len(reqs),
                f'40 s lease: {got}/150 pings answered; {len(reqs)} renewals, {acks} ACKs')

    out.append(('lease renewal', each(boards, renewal)))

    tr = Trace(130)
    dhcp_case(boards, 40, moved=True)
    t0 = time.time()

    def move(b):
        moved = answers(b.moved, 120)
        dt = time.time() - t0
        old = sh('ping', '-c', '3', '-W', '1', b.ip).returncode == 0
        web = sh('curl', '-s', '-m', '5', '-o', '/dev/null', '-w', '%{http_code}', f'http://{b.moved}/').stdout
        return (moved and not old and web in ('200', '401'),
                f'answers at {b.moved} after {dt:.0f} s, old address {"still answers" if old else "silent"}, '
                f'web page HTTP {web}')

    out.append(('address change at renewal', each(boards, move)))
    tr.p.terminate()

    priv('dhcp-off')

    def no_server(b):
        t0 = b.restart()
        while time.time() < t0 + 50:
            if 'no address from DHCP after 30 s' in b.console(1):
                return time.time() - t0
            time.sleep(2)
        return None

    warned = each(boards, no_server)
    dhcp_case(boards, 86400)
    t1 = time.time()

    def server_back(b):
        w = warned[boards.index(b)]
        ok = answers(b.ip, 60)
        a = f'log line after {w:.0f} s' if w is not None else 'no 30 s log line'
        c = f'answers {time.time() - t1:.0f} s after the server starts' if ok else 'no answer 60 s after the server starts'
        return w is not None and ok, f'{a}; {c}'

    out.append(('no DHCP server at the start', each(boards, server_back)))

    tr = Trace(30)

    def static(b):
        b.set(('web.wifi-address', b.static), ('web.wifi-netmask', '255.255.255.0'),
              ('web.wifi-gateway', '10.99.0.1'))
        t0 = b.restart()
        ok = answers(b.static, 25)
        return ok, time.time() - t0

    st = each(boards, static)
    tr.wait()

    def back(b):
        ok, dt = st[boards.index(b)]
        msgs = tr.messages(b.mac)
        b.unset('web.wifi-address', 'web.wifi-netmask', 'web.wifi-gateway')
        b.restart()
        again = answers(b.ip, 45)
        return (ok and not msgs and again,
                f'{b.static} answers after {dt:.0f} s, DHCP messages {len(msgs)}; '
                f'after unset on DHCP at {b.ip} again: {"yes" if again else "NO"}')

    out.append(('static address', each(boards, back)))
    return out


# ---- network scan (WEB-155, WEB-155a) -----------------------------------

def serial(b):
    """The board's USB serial number, from its console's device name."""
    m = re.search(r'scsi-spork_([0-9A-F]+)-', b.tty)
    if not m:
        raise RigFailure(f'no USB serial number in {b.tty}')
    return m.group(1)


def scan_json(args, timeout=55):
    """GET /api/wifi/scan with curl's ARGS: the JSON answer, or None."""
    r = sh('curl', '-s', '-m', str(timeout), *args)
    try:
        return json.loads(r.stdout)
    except ValueError:
        return None


def scan_result(j):
    """(the case network is listed, detail) for a scan's answer."""
    if j is None:
        return False, 'no JSON answer'
    if 'error' in j:
        return False, f'error: {j["error"]}'
    nets = j.get('networks', [])
    ours = [n for n in nets if n.get('ssid') == NAME]
    what = f'{len(nets)} networks' + (' (start-up scan)' if j.get('boot') else '')
    if not ours:
        return False, f'{what}, the test network not among them'
    n = ours[0]
    return True, f'{what}; the test network on channel {n.get("ch")}, {n.get("rssi")} dBm, {n.get("security")}'


def scan_cases(boards):
    """The scans on every board at once: [(case, [(ok, detail)])]. The
    test network runs throughout; each board must list it."""
    password = secrets.token_urlsafe(15)
    web = 'w' + secrets.token_urlsafe(15)
    dhcp_case(boards, 86400)
    priv('ap-case', stdin=f'ssid={NAME}\n{WPA2}\nwpa_passphrase={password}\n')
    time.sleep(2)
    out = []

    def joined(b):
        b.set(('wifi.ssid', NAME), ('wifi.password', password), ('wifi.security', 'wpa2'),
              ('web.password', web))
        t0 = b.restart()
        if not answers(b.ip, 45):
            return False, 'no answer in 45 s: ' + wifi_lines(b.console(1), 4)
        ok, detail = scan_result(scan_json(['-u', f'admin:{web}', f'http://{b.ip}/api/wifi/scan']))
        return ok, f'{detail}; asked {time.time() - t0:.0f} s after the restart'

    out.append(('while joined', each(boards, joined)))

    # No network set: the chip is off until the scan starts it (WEB-155);
    # an RP2040 answers with its start-up scan (WEB-155a). The board's web
    # interface is on its USB network link.
    def no_network(b):
        b.unset('wifi.ssid')
        b.restart()
        end = time.time() + 30
        iface = None
        while iface is None:
            try:
                iface = priv('usb-link', serial(b)).strip()
            except RigFailure:
                if time.time() > end:
                    raise
                time.sleep(1)
        end = time.time() + 20
        while sh('curl', '-s', '-m', '2', '--interface', iface, '-o', '/dev/null',
                 'http://10.83.0.1/api/status').returncode != 0:
            if time.time() > end:
                return False, f'no web interface on the USB link ({iface}) in 20 s'
            time.sleep(1)
        ok, detail = scan_result(scan_json(['--interface', iface, 'http://10.83.0.1/api/wifi/scan']))
        line = [l for l in b.console(1).splitlines() if 'scan found' in l or 'scan without' in l][-1:]
        return ok, detail + (f'; log: {line[0].split("] ")[-1].strip()}' if line else '')

    out.append(('no network set', each(boards, no_network)))
    return out


def main():
    what = sys.argv[1] if len(sys.argv) > 1 else 'all'
    pick = sys.argv[2:]
    failures = 0
    boards = boards_from_env()

    def rows(kind, name, results):
        nonlocal failures
        for b, (ok, detail) in zip(boards, results):
            failures += not ok
            label = f'{kind}: {name}' + (f' ({b.name})' if len(boards) > 1 else '')
            print(f'| {label} | {"PASS" if ok else "**FAIL**"} | {detail} |', flush=True)

    try:
        for b, mac in zip(boards, each(boards, lambda b: board_mac(tty=b.tty))):
            b.mac = mac
        if what in ('auth', 'all'):
            for case in AUTH:
                if pick and not any(p in case[0] for p in pick):
                    continue
                rows('WiFi', case[0], auth_case(boards, case))
        if what in ('dhcp', 'all'):
            for name, results in dhcp_cases(boards):
                if pick and not any(p in name for p in pick):
                    continue
                rows('DHCP', name, results)
        if what in ('scan', 'all'):
            for name, results in scan_cases(boards):
                if pick and not any(p in name for p in pick):
                    continue
                rows('Scan', name, results)
    except RigFailure as e:
        return failure_row('WiFi rig', e)
    finally:
        try:
            priv('ap-restore')
        except RigFailure as e:
            print(f'| WiFi rig | **RIG FAILURE** | {e} |', flush=True)
    return 1 if failures else 0


if __name__ == '__main__':
    sys.exit(main())
