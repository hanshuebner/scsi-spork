#!/usr/bin/env python3
"""wifi.py [auth|dhcp|all] [CASE...]: the board's WiFi client against test
networks on the lab access point (spork-lab-ap.service; TST-9).

Each case starts a network on the lab adapter through the privileged
helper (ap-case, dhcp-case), with a random network name and password made
for the run, sets the board over its USB console, restarts it and checks
the outcome: joined and answering at 10.99.0.2, or the expected log line
(NET-7, NET-7a, NET-11 to NET-13, WEB-30). Prints one Markdown table row
per case. Called by hil/wifi.sh, which holds the board lock and restores
the board's configuration afterwards; this script restores the lab access
point. Exit code: 0 all pass, 1 a case failed, 2 rig failure.
"""
import glob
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


def console(secs, *keys):
    """The board's USB console: sends keys (\\r ends a line) with a pause
    and returns what the board printed within secs, quoted values masked."""
    # The console goes away for a moment while the board restarts.
    fd = None
    end = time.time() + 15
    while fd is None:
        devs = sorted(glob.glob(os.environ.get('TTY', '/dev/serial/by-id/usb-scsi-spork_scsi-spork_E6614103E77F932F-*')))
        try:
            fd = os.open(devs[0], os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK) if devs else None
        except OSError:
            fd = None
        if fd is None:
            if time.time() > end:
                raise RigFailure('no USB console of the board for 15 s')
            time.sleep(0.5)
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

        pump(1.0)
        for k in keys:
            os.write(fd, k.encode())
            if not pump(0.7):
                break
        pump(max(0.0, end - time.time()))
    finally:
        os.close(fd)
    text = out.decode(errors='replace').replace('\r', '')
    return re.sub(r'"[^"]*"', '"…"', text)


def q(s):
    return '"' + s.replace('\\', '\\\\').replace('"', '\\"') + '"'


def board_set(*settings):
    """:set KEY VALUE lines; a refused value is a test failure of the script."""
    out = console(2 + 2 * len(settings), *[f':set {k} {q(v)}\r' for k, v in settings])
    bad = re.search(r'not a value|not a number|unknown|too long|expected', out)
    if bad:
        raise RigFailure(f'the console refused a setting: {bad.group(0)}')


def board_unset(*keys):
    console(2 + 2 * len(keys), *[f':unset {k}\r' for k in keys])


def restart():
    console(1, 'r', 'y')
    return time.time()


def answers(ip, timeout):
    end = time.time() + timeout
    while time.time() < end:
        if sh('ping', '-c', '1', '-W', '1', ip).returncode == 0:
            return True
        time.sleep(0.5)
    return False


def wifi_lines(log, n):
    return ' / '.join([l.split('] ')[-1].strip() for l in log.splitlines() if 'WiFi' in l][-n:])


def board_mac():
    m = re.search(r'MAC ([0-9a-f]{2}(?::[0-9a-f]{2}){5})', console(1))
    if not m:
        raise RigFailure('the board logged no WiFi MAC address')
    return m.group(1)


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


def auth_case(mac, case):
    name, sec, security, kind, expect = case
    password = {'hex': secrets.token_hex(32), 'empty': ''}.get(kind, secrets.token_urlsafe(15))
    board_pw = 'x' + secrets.token_urlsafe(15) if kind == 'wrong' else password
    priv('dhcp-case', '86400', BOARD, '0', mac)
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
    board_set(('wifi.ssid', NAME), ('wifi.password', board_pw), ('wifi.security', security))
    t0 = restart()
    if expect == 'join':
        if answers(BOARD, 45):
            r = sh('ping', '-c', '20', '-i', '0.2', BOARD).stdout.splitlines()[-1]
            return True, f'answers {time.time() - t0:.0f} s after the restart; ping {r.split("=")[-1].strip()}'
        return False, 'no answer in 45 s: ' + wifi_lines(console(1), 4) + ' / access point: ' + \
            ' / '.join(priv('ap-log').splitlines()[-4:])
    end = time.time() + 40
    while time.time() < end:
        m = re.search(expect, console(1))
        if m:
            return True, f'logged "{m.group(0)}" {time.time() - t0:.0f} s after the restart'
        time.sleep(2)
    return False, 'expected log line missing: ' + wifi_lines(console(1), 3)


# ---- DHCP (WEB-30, NET-13) ---------------------------------------------

class Trace:
    """DHCP messages on the lab adapter while it runs."""

    def __init__(self, secs):
        self.p = subprocess.Popen(PRIV + ['dhcp-trace', str(secs)], stdout=subprocess.PIPE,
                                  stderr=subprocess.DEVNULL, text=True)
        self.lines = []
        self.t = threading.Thread(target=lambda: self.lines.extend(
            (time.time(), l) for l in self.p.stdout), daemon=True)
        self.t.start()
        time.sleep(1)

    def wait(self):
        self.p.wait()
        self.t.join(2)

    def messages(self):
        return [(t, m.group(1)) for t, l in self.lines if (m := re.search(r'DHCP-Message[^:]*: (\w+)', l))]

    def hostname(self):
        for _, l in self.lines:
            m = re.search(r'Hostname[^:]*: "?([^"\s]*)"?', l)
            if m:
                return m.group(1)


def lab_network(mac, password, lease=86400, router=False, ip=BOARD):
    priv('dhcp-case', str(lease), ip, '1' if router else '0', mac)
    priv('ap-case', stdin=f'ssid={NAME}\n{WPA2}\nwpa_passphrase={password}\n')
    time.sleep(2)


def dhcp_cases(mac):
    password = secrets.token_urlsafe(15)
    lab_network(mac, password)
    board_set(('wifi.ssid', NAME), ('wifi.password', password), ('wifi.security', 'wpa2'))
    out = []

    for router in (False, True):
        priv('dhcp-case', '86400', BOARD, '1' if router else '0', mac)
        tr = Trace(40)
        t0 = restart()
        ok = answers(BOARD, 35)
        dt = time.time() - t0
        tr.wait()
        addr = [l for l in console(1).splitlines() if 'WiFi: address' in l][-1:]
        gw = bool(addr) and 'gateway 10.99.0.1' in addr[0]
        host = tr.hostname()
        out.append((f'host name, router option {"on" if router else "off"}', ok and bool(host) and gw == router,
                    f'answers {dt:.0f} s after the restart; host name option {host!r}; '
                    f'{addr[0].split("] ")[-1] if addr else "no address logged"}'))

    priv('dhcp-case', '40', BOARD, '0', mac)
    t0 = restart()
    if answers(BOARD, 45):
        tr = Trace(152)
        r = sh('ping', '-c', '150', '-i', '1', '-W', '1', BOARD).stdout
        tr.wait()
        got = int(re.search(r'(\d+) received', r).group(1))
        reqs = [round(t - t0) for t, m in tr.messages() if m == 'Request']
        acks = sum(1 for _, m in tr.messages() if m == 'ACK')
        out.append(('lease renewal', got >= 147 and len(reqs) >= 5 and acks >= len(reqs),
                    f'40 s lease: {got}/150 pings answered; {len(reqs)} renewals, {acks} ACKs'))
    else:
        out.append(('lease renewal', False, 'no answer after the restart'))

    tr = Trace(130)
    priv('dhcp-case', '40', '10.99.0.3', '0', mac)
    t0 = time.time()
    moved = answers('10.99.0.3', 120)
    dt = time.time() - t0
    old = sh('ping', '-c', '3', '-W', '1', BOARD).returncode == 0
    web = sh('curl', '-s', '-m', '5', '-o', '/dev/null', '-w', '%{http_code}', 'http://10.99.0.3/').stdout
    tr.p.terminate()
    out.append(('address change at renewal', moved and not old and web in ('200', '401'),
                f'answers at 10.99.0.3 after {dt:.0f} s, old address {"still answers" if old else "silent"}, '
                f'web page HTTP {web}'))

    priv('dhcp-off')
    t0 = restart()
    warned = None
    while time.time() < t0 + 50:
        if 'no address from DHCP after 30 s' in console(1):
            warned = time.time() - t0
            break
        time.sleep(2)
    priv('dhcp-case', '86400', BOARD, '0', mac)
    t1 = time.time()
    ok = answers(BOARD, 60)
    a = f'log line after {warned:.0f} s' if warned is not None else 'no 30 s log line'
    b = f'answers {time.time() - t1:.0f} s after the server starts' if ok else 'no answer 60 s after the server starts'
    out.append(('no DHCP server at the start', warned is not None and ok, f'{a}; {b}'))

    board_set(('web.wifi-address', '10.99.0.50'), ('web.wifi-netmask', '255.255.255.0'),
              ('web.wifi-gateway', '10.99.0.1'))
    tr = Trace(30)
    t0 = restart()
    ok = answers('10.99.0.50', 25)
    dt = time.time() - t0
    tr.wait()
    msgs = [m for _, m in tr.messages()]
    board_unset('web.wifi-address', 'web.wifi-netmask', 'web.wifi-gateway')
    restart()
    back = answers(BOARD, 45)
    out.append(('static address', ok and not msgs and back,
                f'10.99.0.50 answers after {dt:.0f} s, DHCP messages {len(msgs)}; '
                f'after unset on DHCP at {BOARD} again: {"yes" if back else "NO"}'))
    return out


def main():
    what = sys.argv[1] if len(sys.argv) > 1 else 'all'
    pick = sys.argv[2:]
    failures = 0
    try:
        mac = board_mac()
        if what in ('auth', 'all'):
            for case in AUTH:
                if pick and not any(p in case[0] for p in pick):
                    continue
                ok, detail = auth_case(mac, case)
                failures += not ok
                print(f'| WiFi: {case[0]} | {"PASS" if ok else "**FAIL**"} | {detail} |', flush=True)
        if what in ('dhcp', 'all'):
            for name, ok, detail in dhcp_cases(mac):
                if pick and not any(p in name for p in pick):
                    continue
                failures += not ok
                print(f'| DHCP: {name} | {"PASS" if ok else "**FAIL**"} | {detail} |', flush=True)
    except RigFailure as e:
        print(f'| WiFi rig | **RIG FAILURE** | {e} |', flush=True)
        return 2
    finally:
        try:
            priv('ap-restore')
        except RigFailure as e:
            print(f'| WiFi rig | **RIG FAILURE** | {e} |', flush=True)
    return 1 if failures else 0


if __name__ == '__main__':
    sys.exit(main())
