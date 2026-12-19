#!/usr/bin/env python3
"""audio.py: CD audio played to the I2S output (TST-10, CDR-41 to CDR-55,
PLT-140 to PLT-143).

Runs against the loopback build of the RP2350 (hil/audio.sh): it plays
over I2S on GPIO 16 and 17 and reads its own output back with a second
state machine, and when the output has been silent for a second after
audio it logs `CD audio loopback: N frames, CRC-32 X` over the frames it
read, silence left out. The suite puts an audio disc of random samples
on the card (CD5.cue, CD5.bin: two audio tracks), plays it with the
audio commands at SCSI ID 5 and compares each logged count and CRC with
those of the samples the drive should have played, routed through the
channel selection and volume of mode page 0Eh (CDR-55, PLT-142):

- PLT-141: the log names the output.
- CDR-45, CDR-52, CDR-53, PLT-143: track 1 played whole: status 11h with
  the position moving while it plays, 13h once at the end, every frame.
- CDR-47: track 1 again, paused for half a second and resumed: every
  frame, none twice.
- CDR-55, PLT-142: track 2 with the channels swapped and port 0 at half
  volume.
- CDR-48: STOP PLAY/SCAN a second into track 1 ends the output.

Called by hil/audio.sh, which holds the board lock and writes the board
configuration back. Prints one Markdown table row per check. Exit code:
0 all pass, 1 a check failed, 2 rig failure.
"""
import os
import re
import shutil
import struct
import sys
import tempfile
import time
import zlib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cdrom  # noqa: E402
from cdrom import check, raw  # noqa: E402
from wifi import BoardFailure, RigFailure, board_set, failure_row, priv, restart  # noqa: E402

TRACK1 = 300
TRACK2 = 200
FRAMES = 588
LOOPBACK = re.compile(r'CD audio loopback: (\d+) frames, CRC-32 ([0-9a-f]{8})')


# ---- What the output should play ----

def tdiv(a, b):
    """Integer division towards zero, as in Rust."""
    q = abs(a) // abs(b)
    return q if (a >= 0) == (b > 0) else -q


def mix(ports, max_volume, l, r):
    """One frame routed to the outputs (CDR-55, PLT-142; spork_cdrom
    Ports::mix)."""
    out = []
    for channel, volume in ports:
        sel = [s for bit, s in ((1, l), (2, r)) if channel & bit]
        if not sel:
            out.append(0)
            continue
        gain = volume * min(max_volume, 100) // 100
        out.append(tdiv(tdiv(sum(sel), len(sel)) * gain, 255))
    return out


def expected(pcm, ports=((1, 0xFF), (2, 0xFF)), max_volume=100):
    """Frame count and CRC-32 of what the loopback check reads for the
    samples `pcm`: frames of silence left out."""
    crc, n = 0, 0
    for (l, r) in struct.iter_unpack('<hh', pcm):
        ol, orr = mix(ports, max_volume, l, r)
        w = (ol & 0xFFFF) << 16 | (orr & 0xFFFF)
        if w:
            crc = zlib.crc32(struct.pack('<I', w), crc)
            n += 1
    return n, f'{crc:08x}'


# ---- The drive ----

def be(v, n):
    return list(v.to_bytes(n, 'big'))


def play(sg, lba, count):
    _, out = raw(sg, [0x45, 0, *be(lba, 4), 0, *be(count, 2), 0])
    assert 'Good' in out, f'PLAY AUDIO(10) failed: {out.strip()[-120:]}'


def sub_channel(sg):
    """Audio status and absolute LBA from READ SUB-CHANNEL, current
    position (CDR-51)."""
    data, out = raw(sg, [0x42, 0, 0x40, 0x01, 0, 0, 0, 0, 16, 0], 16)
    assert 'Good' in out, f'READ SUB-CHANNEL failed: {out.strip()[-120:]}'
    return data[1], int.from_bytes(data[8:12], 'big')


def pause(sg, resume):
    _, out = raw(sg, [0x4B, 0, 0, 0, 0, 0, 0, 0, 1 if resume else 0, 0])
    assert 'Good' in out, f'PAUSE/RESUME failed: {out.strip()[-120:]}'


def stop(sg):
    _, out = raw(sg, [0x4E, 0, 0, 0, 0, 0, 0, 0, 0, 0])
    assert 'Good' in out, f'STOP PLAY/SCAN failed: {out.strip()[-120:]}'


def ports(sg, p):
    """MODE SELECT(10) of page 0Eh with output ports 0 and 1 as
    (channel, volume) (CDR-71)."""
    page = [0x0E, 0x0E, 0x04, 0, 0, 0, 0, 0, p[0][0], p[0][1], p[1][0], p[1][1], 0, 0, 0, 0]
    params = [0] * 8 + page
    with tempfile.NamedTemporaryFile() as f:
        f.write(bytes(params))
        f.flush()
        r = cdrom.sh('sg_raw', '-t', '30', '-s', str(len(params)), '-i', f.name, sg,
                     *[f'{b:02x}' for b in [0x55, 0x10, 0, 0, 0, 0, 0, 0, len(params), 0]])
    assert 'Good' in r.stdout + r.stderr, f'MODE SELECT failed: {(r.stdout + r.stderr).strip()[-120:]}'


def wait_end(sg, limit):
    """Polls READ SUB-CHANNEL until the play operation completes: the
    statuses seen while playing and the positions, then the status after
    the completed one."""
    seen, positions = set(), []
    end = time.time() + limit
    while time.time() < end:
        st, lba = sub_channel(sg)
        if st == 0x13:
            after, _ = sub_channel(sg)
            return seen, positions, after
        seen.add(st)
        positions.append(lba)
        time.sleep(0.25)
    raise AssertionError(f'no completion within {limit} s; statuses {sorted(seen)}')


# ---- The board's log ----

def loopback_lines():
    st, j = cdrom.web('/api/log')
    if st != 200:
        raise RigFailure(f'/api/log: HTTP {st}')
    return LOOPBACK.findall((j or {}).get('text', ''))


def next_report(before, limit=15):
    """The loopback check's next report after the `before` reports."""
    end = time.time() + limit
    while time.time() < end:
        lines = loopback_lines()
        if len(lines) > before:
            n, crc = lines[before]
            return int(n), crc
        time.sleep(0.5)
    raise AssertionError('no report of the loopback check in the log')


# ---- The disc ----

def make_disc(d):
    def samples(sectors):
        # Random samples, none a frame of silence.
        b = bytearray(os.urandom(sectors * 2352))
        for i in range(0, len(b), 4):
            if b[i:i + 4] == b'\0\0\0\0':
                b[i] = 1
        return bytes(b)
    t1, t2 = samples(TRACK1), samples(TRACK2)
    open(os.path.join(d, 'CD5.bin'), 'wb').write(t1 + t2)
    open(os.path.join(d, 'CD5.cue'), 'w').write(
        'FILE "CD5.bin" BINARY\n'
        '  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n'
        f'  TRACK 02 AUDIO\n    INDEX 01 00:{TRACK1 // 75:02d}:{TRACK1 % 75:02d}\n')
    return t1, t2


def main():
    cdrom.SDEV = f'/sys/bus/scsi/devices/{cdrom.host()}:0:5:0'
    board_set(('web.password', cdrom.PASSWORD))
    restart()
    cdrom.wait_web()
    cdrom.put_back()
    held = cdrom.hold()
    d = tempfile.mkdtemp()
    try:
        t1, t2 = make_disc(d)
        cdrom.upload(os.path.join(d, 'CD5.bin'), '/CD5.bin')
        cdrom.upload(os.path.join(d, 'CD5.cue'), '/CD5.cue')
        cdrom.call('/api/reload')
        _, sg = cdrom.attach()
        cdrom.ready(sg)
        whole = expected(t1)

        def output():
            st, j = cdrom.web('/api/log')
            text = (j or {}).get('text', '')
            m = re.search(r'CD audio: I2S on GPIO \d+ to \d+, \d+ Hz[^\n]*', text)
            assert m, 'no line of the audio output in the log'
            return m.group(0)

        def played():
            ports(sg, ((1, 0xFF), (2, 0xFF)))
            before = len(loopback_lines())
            play(sg, 0, TRACK1)
            seen, positions, after = wait_end(sg, 20)
            got = next_report(before)
            assert seen <= {0x11}, f'statuses while playing {sorted(seen)}'
            assert positions == sorted(positions) and positions[-1] > positions[0], \
                f'positions {positions[:3]} … {positions[-3:]}'
            assert after == 0x15, f'status {after:02x} after the completion'
            assert got == whole, f'loopback {got}, expected {whole}'
            return f'{got[0]} frames, CRC-32 {got[1]}, positions {positions[0]} to {positions[-1]}'

        def paused():
            before = len(loopback_lines())
            play(sg, 0, TRACK1)
            time.sleep(1.5)
            pause(sg, False)
            st, at = sub_channel(sg)
            time.sleep(0.5)
            st2, at2 = sub_channel(sg)
            pause(sg, True)
            wait_end(sg, 20)
            got = next_report(before)
            assert (st, st2) == (0x12, 0x12) and at == at2, f'paused: {st:02x} at {at}, then {st2:02x} at {at2}'
            assert got == whole, f'loopback {got}, expected {whole}'
            return f'paused at {at}; {got[0]} frames, CRC-32 {got[1]}'

        def routed():
            p = ((2, 0x80), (1, 0xFF))
            ports(sg, p)
            want = expected(t2, p)
            before = len(loopback_lines())
            play(sg, TRACK1, TRACK2)
            wait_end(sg, 20)
            got = next_report(before)
            ports(sg, ((1, 0xFF), (2, 0xFF)))
            assert got == want, f'loopback {got}, expected {want}'
            return f'right channel at half volume on the left, left on the right: {got[0]} frames, CRC-32 {got[1]}'

        def stopped():
            before = len(loopback_lines())
            play(sg, 0, TRACK1)
            time.sleep(1.0)
            stop(sg)
            st, _ = sub_channel(sg)
            n, _ = next_report(before)
            # A second of audio and what the ring held when it stopped.
            assert st == 0x15, f'status {st:02x} after STOP PLAY/SCAN'
            assert 0 < n < 1.6 * 44100, f'{n} frames played'
            return f'{n} frames played before the stop'

        check('PLT-141 the log names the audio output', output)
        check('CDR-45 CDR-52 CDR-53 PLT-143 a track played to the output', played)
        check('CDR-47 pause and resume continue the track', paused)
        check('CDR-55 PLT-142 channel selection and volume', routed)
        check('CDR-48 STOP PLAY/SCAN ends the output', stopped)
        check('TST-10 TGT-42c no bus errors on the host', cdrom.host_errors)
        cdrom.retire('/CD5.cue', '/CD5.bin')
    finally:
        shutil.rmtree(d, ignore_errors=True)
        try:
            priv('--id', '5', 'delete')
        except RigFailure:
            pass
        cdrom.put_back(leftovers=True)
        back = {e['n'] for e in cdrom.entries()}
        missing = [h for h in held if h not in back]
        if missing:
            raise RigFailure(f'not renamed back: {missing}')
    return 1 if cdrom.failures else 0


if __name__ == '__main__':
    try:
        sys.exit(main())
    except RigFailure as e:
        sys.exit(failure_row('CD audio suite', e))
    except (OSError, ValueError, KeyError) as e:
        # A request that ran into a restart or a reset connection, or an
        # answer without the expected fields: the board's, with a row.
        sys.exit(failure_row('CD audio suite', BoardFailure(f'{type(e).__name__}: {e}')))
