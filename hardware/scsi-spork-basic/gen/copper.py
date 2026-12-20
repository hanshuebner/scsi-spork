#!/usr/bin/env python3
"""Copper of the Basic board that is laid on purpose, for ../../scsi-spork/gen/route.py. Run with KiCad's Python:

    copper.py <function of route.py> <arguments>

Two layers: signals and supplies on both, ground poured on both. Every SMD ground pad gets its own via to the
bottom pour, so the autorouter leaves ground alone.
"""
import math
import os
import sys

sys.path.append(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..', 'scsi-spork', 'gen'))

import pcbnew  # noqa: E402
import route as R  # noqa: E402
from pcbnew import FromMM, ToMM, VECTOR2I  # noqa: E402

F, B = R.F, R.B
DY = -13.0  # the processor's surroundings are those of Luxus, this much further to the rear


def up(*points):
    return [p if isinstance(p, str) else (p[0], round(p[1] + DY, 3)) for p in points]


R.SENSE = []
R.THERMAL = [('U1', '81', 3, 3, 1.1)]
R.CAPPED = False  # plain vias in the exposed pad, open to the pad and tented on the bottom
R.UNROUTED = ('GND',)
VIAS = []


def lay(net, layer, width, *points, via=False):
    """A track; via=True ends it in a via."""
    R.PATHS.append((net, layer, [(width, list(points))]))
    if via:
        VIAS.append((net, *points[-1], 1, 1, 0))


R.PATHS = []
# Processor: supply pins through a via each, +1V1 through a ring under the package
for n, p in ((5, (58.2, 65.0)), (15, (54.2, 65.0)), (24, (52.1, 66.4)), (50, (55.6, 72.85)), (59, (59.6, 73.0)), (60, (59.6, 73.0)),
             (64, (59.9, 71.6)), (68, (59.9, 69.8)), (69, (59.9, 69.8)), (76, (59.9, 66.8))):
    lay('+3V3', F, 0.2, f'U1.{n}', *up(*([(55.8, 73.1)] if n == 50 else []), p), via=n not in (60, 69))
lay('+3V3', F, 0.2, 'U1.29', *up((50.4, 68.4), (49.6, 67.6), (49.6, 67.3)), via=True)
# the capacitors of the top-edge supply pins stand in line with them
for pin, cap, net in ((5, 'C22', '+3V3'), (10, 'C16', '+1V1'), (15, 'C23', '+3V3')):
    lay(net, F, 0.2, f'U1.{pin}', f'{cap}.1')
lay('+1V1', F, 0.2, 'U1.10', *up((56.2, 66)))
lay('+1V1', F, 0.2, 'U1.32', *up((53.4, 69.6), (53.85, 69.15)))
lay('+1V1', F, 0.2, 'U1.51', *up((56.2, 72)))
lay('+1V1', F, 0.25, *up((56.2, 66), (53.85, 66), (53.85, 71.15), (53, 72), (51.45, 73.6)), via=True)
lay('+1V1', F, 0.25, *up((53, 72), (56.2, 72)))
lay('+1V1', B, 0.5, *up((51.45, 73.6), (50.1, 75), (48.2, 75)), via=True)
lay('+1V1', F, 0.5, (48.2, 62.0), (47.2, 61.65), 'U5.5', 'C15.1')
lay('+3V3', F, 0.2, 'U1.41', 'C26.1', *up((51.4, 75.3)), via=True)
lay('GND', F, 0.2, 'C26.2', *up((51.4, 76.08)), via=True)
lay('VREG_AVDD', F, 0.2, 'U1.61', 'C20.1', *up((62.6, 73.5), (64.3, 73.5)), 'R10.2')
lay('+3V3', F, 0.3, 'C30.1', *up((62.95, 66.77)), via=True)
lay('GND', F, 0.2, 'C30.2', *up((62.97, 67.43)), via=True)
lay('+3V3', F, 0.2, 'C29.1', *up((63.95, 69.6)), via=True)
lay('+3V3', F, 0.15, 'U1.68', *up((61.58, 70), (61.58, 70.3), (61.9, 70.6)), 'C19.1')
# C19 between the flash and USB lines: its ground through C29 to a via on the open side
lay('GND', F, 0.2, 'C19.2', 'C29.2', (64.05, 57.48), via=True)
# C18, C27 and C30 inside the fan-out of the processor: their ground on B.Cu to the vias of its exposed pad
lay('GND', F, 0.2, 'C18.2', 'C27.2', (56.73, 64.05), via=True)
lay('GND', B, 0.25, (56.73, 64.05), (57.1, 57.1))
lay('GND', B, 0.25, *up((62.97, 67.43)), (57.1, 54.9))
lay('GND', F, 0.15, 'U1.65', *up((60.4, 71.1), (58.1, 71.1), (57.5, 70.5)))
lay('USB_DM', F, 0.15, 'U1.66', *up((61.37, 70.8), (61.82, 71.25), (62.55, 71.25), (63.5, 72.2)), 'R4.2')
# ways out of the pins that other signals would enclose: each ends in a via
for net, *pts in (
        ('USB_DP', 'U1.67', (60.3, 70.4), (59.9, 70.55)),
        ('SD_CD_N', 'U1.39', (50.6, 72.4), (50.4, 72.6), (50.4, 73.25), (50.64, 73.5), (50.64, 77), (50.85, 77.2)),
        ('UART_TX', 'U1.40', (50.95, 73), (50.95, 73.95), (51.5, 74.5)), ('SWDIO', 'U1.34', (50.3, 70.34)),
        ('SWCLK', 'U1.33', (50.7, 69.95), (50.45, 69.86), (50.0, 69.77)), ('RUN', 'U1.35', (50.6, 70.85), (49.9, 70.85), (49.6, 70.55)),
        ('ARB_A1', 'U1.44', (53.4, 73.35), (53.9, 72.85)), ('NET_MISO', 'U1.49', (55.35, 73.3), (54.95, 72.85)),
        ('SD_D0', 'U1.28', (51.7, 68.0), (52.0, 68.2)), ('SD_CMD', 'U1.27', (52.3, 67.6), (52.65, 67.75)), ('SD_CLK', 'U1.26', (53, 67.2), (53.3, 67.3))):
    lay(net, F, 0.15, *up(*pts), via=True)
# the lower pins side by side between C26 and C18, three data lines of the card beside the processor
for net, *pts in (
        ('SD_WP', 'U1.42', (52.6, 77)), ('ARB_A0', 'U1.43', (53, 77)), ('ARB_A2', 'U1.45', (53.8, 77)), ('LED_STATUS_N', 'U1.46', (54.2, 77)),
        ('I2C_SDA', 'U1.47', (54.6, 74.4), (54.48, 74.55), (54.48, 77)), ('I2C_SCL', 'U1.48', (55, 74.42), (54.77, 74.72), (54.77, 77)),
        ('SD_D1', 'U1.36', (49.5, 71.25), (49.15, 71.6), (49.15, 74)), ('SD_D2', 'U1.37', (49.95, 71.65), (49.6, 72.0), (49.6, 74)),
        ('SD_D3', 'U1.38', (50.4, 72.0), (50.05, 72.35), (50.05, 74))):
    lay(net, F, 0.15, *up(*pts))
# USB connector: the two supply contacts joined on B.Cu
lay('USB_VBUS', F, 0.4, 'J22.B9', (57.55, 93.3), (57.9, 93.87), via=True)
lay('USB_VBUS', F, 0.4, 'J22.A9', (62.45, 93.3), (62.1, 93.87), via=True)
lay('USB_VBUS', B, 0.6, (57.9, 93.87), (62.1, 93.87))
lay('GND', F, 0.3, 'J30.3', (37.075, 72.0), via=True)
lay('GND', F, 0.3, 'J30.6', (30.375, 72.0), via=True)
R.VIAS = VIAS
R.FAST = (*R.FAST, 'SD_CMD')  # routed first
R.merge.__defaults__ = (','.join(R.FAST), 'lock')

R.AREAS = []
R.CLASSES = {
    'SdBus': (0.15, 0.13, ['SD_CLK', 'SD_CLK_R', 'SD_CMD', 'SD_D0', 'SD_D1', 'SD_D2', 'SD_D3']),
    'Qspi': (0.15, 0.13, ['QSPI_SS', 'QSPI_SCLK', 'QSPI_SD0', 'QSPI_SD1', 'QSPI_SD2', 'QSPI_SD3', 'PSRAM_CS']),
    'Supply': (0.5, 0.13, ['VSYS', 'TERMPWR', 'USB_VBUS', 'DRV_5V', 'TPWR_D', 'TPWR_J', 'TPWR_IN']),
    'Plane': (0.2, 0.13, ['+3V3', '+2V85', '+1V1']),
    'SmallSupply': (0.3, 0.13, ['VREG_AVDD']),
}

VIA_R, GAP, STUB = R.VIA / 2, 0.15, 0.3


FANOUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'routing', 'fanout.txt')


def stub(b, c, v):
    """Ground track from a pad's centre c to a via at v."""
    t = pcbnew.PCB_TRACK(b)
    t.SetStart(c), t.SetEnd(v), t.SetWidth(FromMM(STUB)), t.SetLayer(F), t.SetNet(b.FindNet('GND')), t.SetLocked(True)
    b.Add(t)
    via = pcbnew.PCB_VIA(b)
    via.SetPosition(v), via.SetWidth(FromMM(R.VIA)), via.SetDrill(FromMM(R.DRILL)), via.SetNet(b.FindNet('GND'))
    via.SetLocked(True)
    b.Add(via)
    return t, via


def fanout(b):
    """A ground via beside every SMD ground pad that has none, on a short track, clear of other copper. The stored
    routing was routed around the vias in routing/fanout.txt, so those are laid when the file exists; otherwise
    they are found, pad by pad in the order of the references, and written to it."""
    if os.path.exists(FANOUT):
        with open(FANOUT) as f:
            for line in f:
                cx, cy, vx, vy = (FromMM(float(q)) for q in line.split())
                stub(b, VECTOR2I(cx, cy), VECTOR2I(vx, vy))
        print('ground vias at pads from', os.path.relpath(FANOUT))
        return
    edge = pcbnew.SHAPE_POLY_SET()
    b.GetBoardPolygonOutlines(edge, False)
    edge.Deflate(FromMM(VIA_R + 0.3), pcbnew.CORNER_STRATEGY_CHAMFER_ALL_CORNERS, 5000)
    keepouts = [z for z in [*b.Zones(), *(z for f in b.GetFootprints() for z in f.Zones())] if z.GetIsRuleArea()]
    copper = [*b.GetTracks(), *b.GetPads()]
    added = []

    def mm(p):
        return ToMM(p.x) - R.OX, ToMM(p.y) - R.OY

    def clear(points, reach, net_ok):
        """No other copper within reach (mm) of the points, on either layer."""
        for i in copper:
            if net_ok(i):
                continue
            box = i.GetBoundingBox()
            box.Inflate(FromMM(reach + 0.1))
            for p in points:
                if not box.Contains(p):
                    continue
                for la in (F, B):
                    if i.IsOnLayer(la) and i.GetEffectiveShape(la).Collide(p, FromMM(reach)):
                        return False
        return True

    count = 0
    stubs = []
    for f in sorted(b.GetFootprints(), key=lambda f: f.GetReference()):
        if f.GetReference() == 'U1':
            continue
        pads = [p for p in f.Pads() if p.GetNetname() == 'GND' and p.GetAttribute() == pcbnew.PAD_ATTRIB_SMD]
        if not pads:
            continue
        centre = f.GetBoundingBox(False).GetCenter()
        many = len(f.Pads()) > 4
        for pad in pads:
            c = pad.GetPosition()
            if any(math.hypot(ToMM(c.x - v.x), ToMM(c.y - v.y)) < 1.2 for v in added) or any(
                    t.GetNetname() == 'GND' and (t.GetStart() == c or t.GetEnd() == c) for t in b.GetTracks()):
                continue
            ax, ay = ToMM(c.x - centre.x), ToMM(c.y - centre.y)
            base = math.atan2(ay, ax) if (ax or ay) else 0.0
            # along the long axis of the pad, pointing away from the part's centre
            turn = -pad.GetOrientation().AsRadians() + (0 if pad.GetSize().x >= pad.GetSize().y else math.pi / 2)
            if math.cos(turn - base) < 0:
                turn += math.pi
            base = turn
            order = [base + math.pi, base] if many else [base, base + math.pi]  # chips: under the body first
            angles = [a + math.radians(d) for a in order for d in (0, 30, -30, 60, -60, 90, -90)]
            done = False
            for dist in (0.8, 1.0, 1.2, 1.5, 1.8, 2.2):
                for a in angles:
                    v = VECTOR2I(c.x + FromMM(dist * math.cos(a)), c.y + FromMM(dist * math.sin(a)))
                    if not edge.Contains(v) or any(z.Outline().Contains(v) for z in keepouts):
                        continue
                    if any(math.hypot(ToMM(v.x - u.x), ToMM(v.y - u.y)) < R.VIA + 0.3 for u in added):
                        continue
                    if not clear([v], VIA_R + GAP, lambda i: i.GetNetname() == 'GND' and i.Type() == pcbnew.PCB_TRACE_T):
                        continue
                    steps = [VECTOR2I(c.x + (v.x - c.x) * k // 8, c.y + (v.y - c.y) * k // 8) for k in range(9)]
                    if not clear(steps, STUB / 2 + GAP, lambda i: i.GetNetname() == 'GND'):
                        continue
                    copper.extend(stub(b, c, v))
                    stubs.append((c, v))
                    added.append(v)
                    count += 1
                    done = True
                    break
                if done:
                    break
            if not done:
                print('no ground via for', f.GetReference(), pad.GetNumber(), [round(q, 2) for q in mm(c)])
    with open(FANOUT, 'w') as f:
        f.writelines(' '.join(f'{ToMM(q):.4f}' for q in (c.x, c.y, v.x, v.y)) + '\n' for c, v in stubs)
    print(count, 'ground vias at pads')


def prepare(src, dst):
    import wx
    app = wx.App(False)  # noqa: F841
    r = R.Router(src)
    r.rules()
    r.supplies()
    fanout(r.b)
    pcbnew.SaveBoard(dst, r.b)


def finish(src, stored, dst):
    """Add the stored tracks, pour ground on both layers and stitch it, then delete loose ends. The pours come
    first, so the vias at the ground pads reach the bottom pour before loose ends are looked for."""
    import wx
    app = wx.App(False)  # noqa: F841
    r = R.Router(src)
    with open(stored) as f:
        for net, kind, x, y, *rest in (line.split() for line in f):
            if kind == 'via':
                r.via(net, float(x), float(y), locked=False)
            else:
                r.track(net, {'F.Cu': F, 'B.Cu': B}[kind], max(float(rest[2]), 0.1), R.at(float(x), float(y)),
                        R.at(float(rest[0]), float(rest[1])), locked=False)
    edge = pcbnew.SHAPE_POLY_SET()
    r.b.GetBoardPolygonOutlines(edge, False)
    edge.Deflate(FromMM(0.4), pcbnew.CORNER_STRATEGY_CHAMFER_ALL_CORNERS, 5000)
    pours = [r.zone('GND', F, edge, 0, 'GND top', 0.15), r.zone('GND', B, edge, 0, 'GND bottom', 0.15)]
    for z in pours:
        z.SetIslandRemovalMode(pcbnew.ISLAND_REMOVAL_MODE_NEVER)
    r.fill()
    R.stitch(r.b, 'GND', pours)
    for z in pours:
        z.SetIslandRemovalMode(pcbnew.ISLAND_REMOVAL_MODE_ALWAYS)
    r.fill()
    R.tidy(r.b)
    r.fill()
    pcbnew.SaveBoard(dst, r.b)


R.prepare, R.finish = prepare, finish

if __name__ == '__main__':
    getattr(R, sys.argv[1])(*sys.argv[2:])
