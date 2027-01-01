#!/usr/bin/env python3
"""dayna.py: the network device against the Linux host and the lab
network (NET-, TST-9). Puts an empty NE6.hda on the board's SD card
through the web interface, restarts the board, and drives the DaynaPORT
at SCSI ID 6 with raw commands from the Linux host:
- INQUIRY and the MAC address (NET-17, NET-20);
- an ARP request for the lab gateway sent through the device, the
  gateway's answer received through it (NET-15, NET-16, NET-18, NET-19,
  NET-51);
- an ICMP echo to the gateway and its reply;
- the board's own web interface and ping answer during that traffic
  (NET-51);
- reception off after disable (NET-23);
- the WiFi vendor commands: scan, its results, the association (NET-31 to
  NET-35).
The board keeps its lab address: the run sets `[wifi] mac-address` to the
chip's own MAC, whose lease the lab access point holds, so NET-9's
default does not apply. hil/dayna.sh writes the board configuration back
afterwards.

Prints one Markdown table row per check. Exit code: 0 all pass, 1 a check
failed, 2 rig failure.
"""
import glob
import os
import struct
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cdrom  # noqa: E402
from cdrom import call, delete, entries, host, rename, upload, wait_web  # noqa: E402
from wifi import BoardFailure, RigFailure, Trace, board_mac, board_set, failure_row, priv, restart, sh  # noqa: E402

ID = 6
IMAGE = f'/NE{ID}.hda'
AMIGA = f'/AM{ID}.hda'


def trash(image):
    return 'hilnet-' + image[1:]
BOARD_IP = os.environ.get('BOARD_IP', '10.99.0.4')
GATEWAY = '10.99.0.1'
# The host behind the device: an address of the lab network no one uses.
HOST_IP = os.environ.get('DAYNA_HOST_IP', '10.99.0.250')

failures = 0


def check(name, f):
    global failures
    try:
        detail = f()
        print(f'| {name} | PASS | {detail} |', flush=True)
    except AssertionError as e:
        failures += 1
        print(f'| {name} | **FAIL** | {e} |', flush=True)


# ---- The host side ----

SDEV = None


def attach():
    """Rescans the device's ID; returns its sg device."""
    priv('--id', str(ID), 'delete')
    time.sleep(1)
    priv('--id', str(ID), 'scan')
    end = time.time() + 20
    while time.time() < end:
        sg = glob.glob(f'{SDEV}/scsi_generic/sg*')
        if sg:
            sg = '/dev/' + os.path.basename(sg[0])
            if os.access(sg, os.R_OK | os.W_OK):
                return sg
        time.sleep(0.5)
    raise RigFailure(f'ID {ID} did not attach as a processor device the hil user can open')


def raw(sg, cdb, read=0, data=None):
    """A raw command; returns (data, sg_raw's report)."""
    with tempfile.NamedTemporaryFile() as fi, tempfile.NamedTemporaryFile() as fo:
        a = ['sg_raw', '-t', '20']
        if read:
            a += ['-r', str(read), '-o', fo.name]
        if data is not None:
            fi.write(data)
            fi.flush()
            a += ['-s', str(len(data)), '-i', fi.name]
        r = sh(*a, sg, *[f'{b:02x}' for b in cdb])
        got = open(fo.name, 'rb').read() if read else b''
    return got, r.stdout + r.stderr


def good(out):
    return 'Good' in out or 'status=0' in out.replace(' ', '')


# ---- Frames ----

def ip(a):
    return bytes(int(x) for x in a.split('.'))


def csum(b):
    if len(b) % 2:
        b += b'\0'
    s = sum(struct.unpack(f'!{len(b) // 2}H', b))
    s = (s >> 16) + (s & 0xffff)
    s += s >> 16
    return ~s & 0xffff


def arp_request(mac, sender, target):
    return (b'\xff' * 6 + mac + b'\x08\x06'
            + struct.pack('!HHBBH', 1, 0x0800, 6, 4, 1)
            + mac + ip(sender) + b'\0' * 6 + ip(target))


def echo_request(mac, gw_mac, sender, target, ident, seq):
    payload = b'spork-dayna-test' * 4
    icmp = struct.pack('!BBHHH', 8, 0, 0, ident, seq) + payload
    icmp = icmp[:2] + struct.pack('!H', csum(icmp)) + icmp[4:]
    hdr = struct.pack('!BBHHHBBH4s4s', 0x45, 0, 20 + len(icmp), ident, 0, 64, 1, 0,
                      ip(sender), ip(target))
    hdr = hdr[:10] + struct.pack('!H', csum(hdr)) + hdr[12:]
    return gw_mac + mac + b'\x08\x00' + hdr + icmp


def send(sg, frame):
    n = len(frame)
    _, out = raw(sg, [0x0A, 0, 0, n >> 8, n & 0xff, 0], data=frame)
    assert good(out), f'WRITE(6) of {n} bytes: {out.strip()[-120:]}'


def receive(sg, want, secs=5):
    """Reads packets until `want(frame)` holds; returns the frame."""
    end = time.time() + secs
    seen = 0
    while time.time() < end:
        d, out = raw(sg, [0x08, 0, 0, 0x06, 0x00, 0x80], 1536)
        assert good(out), f'READ(6): {out.strip()[-120:]}'
        n = int.from_bytes(d[:2], 'big') if len(d) >= 6 else 0
        if n == 0:
            time.sleep(0.05)
            continue
        seen += 1
        frame = d[6:6 + n - 4]
        if want(frame):
            return frame
    raise AssertionError(f'not received within {secs} s ({seen} other packets)')


# ---- The checks ----
# (DaynaPORT at ID 6, then the Amiga network device there.)

def main():
    global SDEV
    SDEV = f'/sys/bus/scsi/devices/{host()}:0:{ID}:0'
    for t in ('sg_raw',):
        if not subprocess.run(['sh', '-c', f'command -v {t}'], capture_output=True).stdout:
            raise RigFailure(f'{t} is not installed')
    if subprocess.run(['ping', '-c', '1', '-W', '1', HOST_IP], capture_output=True).returncode == 0:
        raise RigFailure(f'{HOST_IP}, the test host address, answers on the lab network')
    chip_mac = board_mac()
    if not chip_mac:
        raise RigFailure('the console does not name the chip\'s MAC address')
    # The password and the MAC address take effect after a restart (BCF-80).
    board_set(('web.password', cdrom.PASSWORD), ('wifi.mac-address', chip_mac))
    restart()
    wait_web()
    for image in (IMAGE, AMIGA):
        names = {e['n'] for e in entries()}
        if trash(image) in names:
            delete('/' + trash(image))
        if image[1:] in names:
            cleanup(image)
    with tempfile.NamedTemporaryFile() as f:
        upload(f.name, IMAGE)
    try:
        # The board's DHCP messages after the restart with the device.
        trace = Trace(45)
        restart()
        wait_web()
        sg = attach()
        run_checks(sg, bytes(int(x, 16) for x in chip_mac.split(':')))
        trace.wait()

        def client_id():
            lines = [l for _, a, l in trace.lines if a == chip_mac and 'Client-ID' in l]
            assert lines, 'no DHCP message of the board with a client identifier'
            assert all('spork-' in l for l in lines), f'client identifier: {lines[-1].strip()[-60:]}'
            return f'{len(lines)} DHCP messages name the board spork-…'
        check('NET-52 the board\'s own DHCP client identifier', client_id)
    finally:
        cleanup(IMAGE)
    # The Amiga network device at the same ID.
    with tempfile.NamedTemporaryFile() as f:
        upload(f.name, AMIGA)
    try:
        restart()
        wait_web()
        sg = attach()
        run_amiga(sg, bytes(int(x, 16) for x in chip_mac.split(':')))
    finally:
        cleanup(AMIGA)
    return 1 if failures else 0


def cleanup(image):
    """Takes the image away; errors here do not hide the run's own. An
    open image renames (the board reloads) and then deletes."""
    try:
        priv('--id', str(ID), 'delete')
    except RigFailure:
        pass
    try:
        rename(image, trash(image))
        call('/api/reload')
        time.sleep(3)
        delete('/' + trash(image))
    except (RigFailure, OSError) as e:
        print(f'| network device suite cleanup | RIG FAILURE | {e} |', flush=True)


def run_checks(sg, chip_mac):
    def inquiry():
        d, out = raw(sg, [0x12, 0, 0, 0, 36, 0], 36)
        assert good(out), out.strip()[-120:]
        assert d[0] == 0x03 and d[8:13] == b'Dayna' and d[16:25] == b'SCSI/Link', d[:36]
        return f'type {d[0]:02x}, {d[8:16].decode().strip()} {d[16:32].decode().strip()} {d[32:36].decode()}'
    check('NET-17 INQUIRY: Dayna SCSI/Link, processor', inquiry)

    mac = {}

    def mac_address():
        d, out = raw(sg, [0x09, 0, 0, 0, 18, 0], 18)
        assert good(out) and len(d) == 18, out.strip()[-120:]
        assert d[:6] == chip_mac, f'{d[:6].hex(":")} instead of {chip_mac.hex(":")}'
        assert d[6:] == b'\0' * 12
        mac['m'] = d[:6]
        return f'{d[:6].hex(":")}, the chip\'s ([wifi] mac-address), counters 0'
    check('NET-20 NET-8 MAC address', mac_address)
    m = mac.get('m', chip_mac)

    _, out = raw(sg, [0x0E, 0, 0, 0, 0, 0x80])
    assert good(out), out
    gw = {}

    def arp():
        t0 = time.time()
        send(sg, arp_request(m, HOST_IP, GATEWAY))
        f = receive(sg, lambda f: f[12:14] == b'\x08\x06' and f[20:22] == b'\0\x02'
                    and f[28:32] == ip(GATEWAY) and f[38:42] == ip(HOST_IP))
        gw['m'] = f[22:28]
        return f'the gateway answers in {(time.time() - t0) * 1000:.0f} ms'
    check('NET-16 NET-18 NET-19 NET-51 ARP for the gateway through the device', arp)

    def ping():
        assert 'm' in gw, 'no gateway MAC (ARP failed)'
        t0 = time.time()
        for seq in range(1, 4):
            send(sg, echo_request(m, gw['m'], HOST_IP, GATEWAY, 0x5350, seq))
            receive(sg, lambda f: f[12:14] == b'\x08\x00' and f[23] == 1 and f[34] == 0
                    and f[26:30] == ip(GATEWAY) and f[30:34] == ip(HOST_IP)
                    and f[38:40] == struct.pack('!H', 0x5350) and f[40:42] == struct.pack('!H', seq))
        return f'3 echo replies in {(time.time() - t0) * 1000:.0f} ms'
    check('NET-51 ICMP echo to the gateway through the device', ping)

    def board_alongside():
        r = subprocess.run(['ping', '-c', '3', '-i', '0.3', '-W', '2', BOARD_IP], capture_output=True, text=True)
        assert r.returncode == 0, 'the board does not answer ping'
        st = call('/api/status', None)
        assert 'chip' in st, st
        return 'ping and /api/status answer'
    check('NET-51 the board\'s own address beside the device', board_alongside)

    def disable():
        _, out = raw(sg, [0x0E, 0, 0, 0, 0, 0])
        assert good(out), out
        # A broadcast of the lab network that came before the disable is
        # still queued: NET-23 empties the queue on enable.
        for _ in range(21):
            d, out = raw(sg, [0x08, 0, 0, 0x06, 0x00, 0x80], 1536)
            assert good(out), out
            if d[:6] == b'\0' * 6:
                break
        else:
            raise AssertionError('more packets than the queue holds after disable')
        send(sg, arp_request(m, HOST_IP, GATEWAY))
        time.sleep(1)
        d, out = raw(sg, [0x08, 0, 0, 0x06, 0x00, 0x80], 1536)
        assert good(out) and d[:6] == b'\0' * 6, f'a packet after disable: {d[:6].hex()}'
        return 'READ(6) empty after disable'
    check('NET-23 disabled reception queues nothing', disable)

    def scan():
        d, out = raw(sg, [0x1C, 0x01, 0, 0, 1, 0], 1)
        assert good(out) and d == b'\x01', f'SCAN: {d.hex()} {out.strip()[-80:]}'
        t0 = time.time()
        while time.time() - t0 < 20:
            d, _ = raw(sg, [0x1C, 0x02, 0, 0, 1, 0], 1)
            if d == b'\x01':
                break
            time.sleep(0.5)
        else:
            raise AssertionError('COMPLETE stays 0 for 20 s')
        d, out = raw(sg, [0x1C, 0x03, 0, 0x03, 0x00, 0], 0x300)
        assert good(out), out.strip()[-120:]
        n = int.from_bytes(d[:2], 'big')
        assert n % 74 == 0 and 0 < n <= 740, f'{n} bytes of entries'
        ssids = [d[2 + i:2 + i + 64].split(b'\0')[0] for i in range(0, n, 74)]
        i, out = raw(sg, [0x1C, 0x04, 0, 0, 76, 0], 76)
        assert good(out) and i[:2] == b'\0\x4a', f'INFO: {i[:2].hex()}'
        cur = i[2:66].split(b'\0')[0]
        # The network names stay out of the results (TST-9).
        assert cur in ssids, 'INFO names a network the scan did not find'
        assert i[73] != 0, 'INFO without a channel'
        assert i[74] & 1, 'INFO: the lab network asks for a passphrase, flag bit 0 clear'
        rssi = int.from_bytes(i[72:73], 'big', signed=True)
        return f'{n // 74} networks in {time.time() - t0:.1f} s; INFO names one of them, RSSI {rssi} dBm, channel {i[73]}'
    check('NET-31 NET-32 NET-33 NET-35 scan, results and the association', scan)


def run_amiga(sg, chip_mac):
    def inquiry():
        d, out = raw(sg, [0x12, 0, 0, 0, 56, 0], 56)
        assert good(out), out.strip()[-120:]
        assert d[0] == 0x03 and d[8:16] == b'AmigaNET' and d[16:25] == b'SCSI/Link', d[:36]
        assert d[36:42] == b'spork ', f'firmware identification {d[36:56]}'
        return f'{d[8:16].decode()} {d[16:32].decode().strip()} {d[32:36].decode()}, {d[36:56].rstrip(bytes(1)).decode()}'
    check('NET-40 INQUIRY: AmigaNET SCSI/Link with the firmware identification', inquiry)

    def mac_and_limits():
        d, out = raw(sg, [0x1C, 0x09, 0, 0, 6, 0], 6)
        assert good(out) and d == chip_mac, f'MAC {d.hex(":")}'
        d, out = raw(sg, [0x1C, 0x0B, 0, 0, 12, 0], 12)
        assert good(out) and len(d) == 12, out.strip()[-120:]
        room, batch = int.from_bytes(d[:2], 'big'), int.from_bytes(d[2:4], 'big')
        assert batch == 16 and room >= 1520 and d[6:] == chip_mac, d.hex()
        return f'MAC {d[6:].hex(":")}, receive buffer {room} bytes, 16 packets per batch'
    check('NET-44 MAC address and limits', mac_and_limits)

    _, out = raw(sg, [0x0E, 0, 0, 0, 0, 0x80])
    assert good(out), out
    gw = {}

    def batch_arp():
        f = arp_request(chip_mac, HOST_IP, GATEWAY)
        body = b'\x00\x01' + len(f).to_bytes(2, 'big') + f
        _, out = raw(sg, [0x0A, 0, 0x40, len(body) >> 8, len(body) & 0xff, 0], data=body)
        assert good(out), f'batch WRITE: {out.strip()[-120:]}'
        end = time.time() + 5
        while time.time() < end:
            d, out = raw(sg, [0x08, 0, 0x40, 0x06, 0x00, 0], 0x600)
            assert good(out), f'batch READ: {out.strip()[-120:]}'
            count, at = int.from_bytes(d[:2], 'big'), 4
            for _ in range(count):
                n = int.from_bytes(d[at:at + 2], 'big')
                p = d[at + 2:at + 2 + n]
                at += 2 + n
                if p[12:14] == b'\x08\x06' and p[20:22] == b'\0\x02' and p[28:32] == ip(GATEWAY):
                    gw['m'] = p[22:28]
                    return f'batch of {count} packets with the gateway\'s answer'
            time.sleep(0.05)
        raise AssertionError('no ARP answer in a batch READ within 5 s')
    check('NET-41 NET-43 batch WRITE and READ: ARP for the gateway', batch_arp)

    def alternate_ping():
        assert 'm' in gw, 'no gateway MAC (ARP failed)'
        f = echo_request(chip_mac, gw['m'], HOST_IP, GATEWAY, 0x414d, 1)
        _, out = raw(sg, [0x0A, 0, 0, len(f) >> 8, len(f) & 0xff, 0], data=f)
        assert good(out), f'WRITE: {out.strip()[-120:]}'
        end = time.time() + 5
        while time.time() < end:
            d, out = raw(sg, [0x1C, 0x08, 0xA8, 0x06, 0x00, 0], 0x600)
            assert good(out), f'alternate read: {out.strip()[-120:]}'
            n = int.from_bytes(d[:2], 'big')
            assert len(d) >= 90 and (len(d) - 90) % 24 == 0, f'{len(d)} bytes, not padded'
            p = d[6:6 + n]
            if n and p[12:14] == b'\x08\x00' and p[23] == 1 and p[34] == 0 and p[26:30] == ip(GATEWAY):
                return f'echo reply in a padded alternate read of {len(d)} bytes'
            time.sleep(0.05)
        raise AssertionError('no echo reply within 5 s')
    check('NET-42 NET-43 WRITE and padded alternate read: ICMP echo', alternate_ping)


if __name__ == '__main__':
    try:
        sys.exit(main())
    except RigFailure as e:
        sys.exit(failure_row('network device suite', e))
    except (OSError, ValueError, KeyError) as e:
        # A request that ran into a restart or a reset connection, or an
        # answer without the expected fields: the board's, with a row.
        sys.exit(failure_row('network device suite', BoardFailure(f'{type(e).__name__}: {e}')))
