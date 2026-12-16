#!/usr/bin/env python3
"""3D models of the parts the KiCad library has no model for, from manufacturer drawings.

Run with: uv run --no-project --python 3.12 --with build123d python models.py
Units are mm, +Y points up the footprint, Z = 0 is the top of the board. Outlines and
heights follow the datasheets; details are simplified.
"""
import os

from build123d import Axis, Box, Color, Compound, Cylinder, Location, Polygon, chamfer, export_step, extrude

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '3dmodels')
BLACK, GREY, STEEL = Color(0.08, 0.08, 0.09), Color(0.35, 0.35, 0.37), Color(0.78, 0.79, 0.8)
GOLD, TIN, WHITE = Color(0.85, 0.68, 0.25), Color(0.8, 0.8, 0.78), Color(0.93, 0.92, 0.88)
GREEN, YELLOW, BLUE, PRINT = Color(0.1, 0.6, 0.2), Color(0.95, 0.8, 0.1), Color(0.1, 0.25, 0.6), Color(0.95, 0.5, 0.15)


def box(x0, y0, z0, x1, y1, z1, color=None):
    s = Location(((x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2)) * Box(x1 - x0, y1 - y0, z1 - z0)
    s.color = color
    return s


def cyl(x, y, z, r, h, axis='z', color=None):
    rot = {'z': (0, 0, 0), 'x': (0, 90, 0), 'y': (90, 0, 0)}[axis]
    s = Location((x, y, z), rot) * Cylinder(r, h)
    s.color = color
    return s


def cut(a, *tools):
    color = a.color
    for t in tools:
        a = a - t
    a.color = color
    return a


def save(name, *solids):
    parts = []
    for s in solids:
        for k in s.solids():
            k.color = s.color
            parts.append(k)
    export_step(Compound(label=name, children=parts), os.path.join(OUT, name + '.step'))
    print(name)


def qfn(name, w, h, t, pads):
    body = box(-w / 2, -h / 2, 0.02, w / 2, h / 2, t, BLACK)
    dot = cyl(-w / 2 + 0.12 * w, h / 2 - 0.12 * h, t, 0.04 * min(w, h) + 0.08, 0.02, color=GREY)
    save(name, body, dot, *[box(x0, y0, 0, x1, y1, 0.2, TIN) for x0, y0, x1, y1 in pads])


def sides(w, h, n, pitch, ln, wd):
    """Pads on the four sides (n per side) as boxes flush with the body."""
    out = []
    for k in range(n):
        p = (k - (n - 1) / 2) * pitch
        out += [(-w / 2 - 0.01, p - wd / 2, -w / 2 + ln, p + wd / 2), (w / 2 - ln, p - wd / 2, w / 2 + 0.01, p + wd / 2),
                (p - wd / 2, -h / 2 - 0.01, p + wd / 2, -h / 2 + ln), (p - wd / 2, h / 2 - ln, p + wd / 2, h / 2 + 0.01)]
    return out


def mate_n_lok_cavity(h):
    c, e, k = 1.65, 10.59, 3.3
    return extrude(Polygon((-e, -k), (e, -k), (e, k - c), (e - c, k), (-e + c, k), (-e, k - c), align=None), h)


def mate_n_lok():
    """TE 350211-1: mating face up, pin 1 at the origin, pins towards -X, bevelled corners at +Y.
    TE 641737-1: mating face to +Y, pin 1 at the origin, pins towards -X, bevelled corners down."""
    w, d, h = 23.24, 8.26, 9.53
    x0 = -7.62
    body = cut(box(x0 - w / 2, -d / 2, 0, x0 + w / 2, d / 2, h, WHITE), Location((x0, 0, 1.6)) * mate_n_lok_cavity(h))
    save('TE_350211-1_Vertical', body, *[box(x0 + s * 12.16 - 0.54, -1.6, 0, x0 + s * 12.16 + 0.54, 1.6, 2.6, WHITE) for s in (-1, 1)],
         *[box(x0 + x - 0.65, -d / 2 - 1.39, 0, x0 + x + 0.65, -d / 2, 2.6, WHITE) for x in (-10.9, -5.1, 0, 5.1, 10.2)],
         *[c for i in range(4) for c in (cyl(-5.08 * i, 0, 4.9, 1.05, 6.6, color=TIN), cyl(-5.08 * i, 0, -2.0, 0.75, 4.2, color=TIN))])
    body = cut(box(x0 - w / 2, 0.4, 0, x0 + w / 2, 12.65, 8.76, WHITE), Location((x0, 3.2, 4.6), (-90, 0, 0)) * mate_n_lok_cavity(11))
    save('TE_641737-1', body, *[cyl(x0 + s * 10.16, 2.54, -1.6, 1.2, 3.2, color=WHITE) for s in (-1, 1)],
         *[box(x0 + s * 5.08 - 1.5, 9.2, -3.4, x0 + s * 5.08 + 1.5, 10.4, 0, WHITE) for s in (-1, 1)],
         *[c for i in range(4) for c in (cyl(-5.08 * i, 7.2, 4.6, 1.05, 8, 'y', TIN), box(-5.08 * i - 0.5, -0.25, -3.5, -5.08 * i + 0.5, 0.25, 4.9, TIN))])


def main():
    os.makedirs(OUT, exist_ok=True)
    qfn('QFN-80_10x10mm', 10, 10, 0.85, sides(10, 10, 20, 0.4, 0.4, 0.2))
    qfn('VQFN-16_4x4mm', 4, 4, 0.95, sides(4, 4, 4, 0.65, 0.5, 0.3))
    qfn('VQFN-HR-12_2x2.5mm', 2, 2.5, 0.95, [(s * 1.0 - 0.45 * (s > 0), y - 0.15, s * 1.0 + 0.45 * (s < 0), y + 0.15)
                                            for s in (-1, 1) for y in (-0.35, 0.35)])
    qfn('WSON-12_3x2mm', 2, 3, 0.75, [(s - 0.35 * (s > 0), y * 0.5 - 1.375, s + 0.35 * (s < 0), y * 0.5 - 1.125)
                                     for s in (-1, 1) for y in range(6)])
    qfn('VQFN-HR-10_2x2mm', 2, 2, 0.95, [(s - 0.4 * (s > 0), y - 0.1, s + 0.4 * (s < 0), y + 0.1)
                                        for s in (-1, 1) for y in (-0.7, -0.225, 0.225, 0.7)])
    save('Fuse_1812', box(-1.75, -1.6, 0.02, 1.75, 1.6, 1.0, GREEN), box(-2.25, -1.6, 0, -1.75, 1.6, 1.0, TIN),
         box(1.75, -1.6, 0, 2.25, 1.6, 1.0, TIN))
    # Littelfuse Nano2 451/452/453: 6.10 x 2.69 x 2.69 mm, end caps 1.0 mm.
    save('Fuse_Nano2', box(-2.05, -1.3, 0.05, 2.05, 1.3, 2.6, WHITE), box(-3.05, -1.345, 0, -2.05, 1.345, 2.69, TIN),
         box(2.05, -1.345, 0, 3.05, 1.345, 2.69, TIN))
    save('TS-1187A', box(-2.55, -2.55, 0, 2.55, 2.55, 1.1, STEEL), cyl(0, 0, 1.3, 1.2, 0.5, color=BLACK),
         box(-3.25, -2.1, 0, -2.55, -1.6, 0.2, TIN), box(2.55, -2.1, 0, 3.25, -1.6, 0.2, TIN),
         box(-3.25, 1.6, 0, -2.55, 2.1, 0.2, TIN), box(2.55, 1.6, 0, 3.25, 2.1, 0.2, TIN))
    shell = chamfer(box(-4.47, -3.7, 0, 4.47, 3.65, 3.16).edges().filter_by(Axis.Y), 1.0)
    shell.color = STEEL
    save('USB-C_16P', cut(shell, box(-4.17, -4, 0.3, 4.17, 2.2, 2.86)), box(-3.35, -3.0, 1.25, 3.35, 2.2, 1.95, BLACK),
         *[box(x - 0.3, -0.4 - d, -1.4, x + 0.3, 0.4 - d, 1, STEEL) for x in (-4.32, 4.32) for d in (-3.13, 1.05)])
    jack = cut(box(-3.58, -17.26, 0.1, 12.46, 4.04, 13.5, STEEL), box(-1.46, -18, 2.6, 10.34, -5, 10.8))
    save('HR911105A', jack, box(-3.0, -17.4, 1.2, -0.6, -17.2, 3.2, GREEN), box(9.5, -17.4, 1.2, 11.9, -17.2, 3.2, YELLOW),
         *[cyl(1.27 * i, 2.54 * (i % 2), -1.4, 0.25, 3, color=TIN) for i in range(8)])
    save('RM2', box(-7.25, -8.25, 0, 7.25, 8.25, 0.8, GREEN), box(-6.4, -7.4, 0.8, 6.4, 2.7, 2.55, STEEL),
         box(-6, 4.2, 0.8, 6, 4.8, 0.84, GOLD), box(-6, 6.8, 0.8, 6, 7.4, 0.84, GOLD),
         *[box(x, 4.8, 0.8, x + 0.6, 6.8, 0.84, GOLD) for x in (-6, -2, 2, 5.4)])
    contacts = (-13.1, -9.75, -8.05, -5.625, -3.125, -0.625, 1.075, 2.725, 4.375, 6.875, 9.375)
    save('SD-111', cut(box(-14.1, -5.5, 0.05, 14.4, 23.7, 2.8, STEEL), box(-12.1, -6, 0.4, 12.1, 21, 2.55)),
         box(-12, -10.5, 0.42, 12, 21, 2.52, BLACK), *[box(x - 0.2, 23.7, 0, x + 0.2, 24.9, 0.2, TIN) for x in contacts])
    save('TE_171826-4', box(-5, -16.6, 0.0, 5, -9.2, 1.2, WHITE), box(-5, -9.2, 0, 5, -4.2, 6.7, WHITE),
         *[box(x - 0.32, -16.4, 3.4, x + 0.32, -9, 4.04, TIN) for x in (-3.75, -1.25, 1.25, 3.75)],
         *[box(x - 0.32, -5.45, -3.2, x + 0.32, -4.81, 4.04, TIN) for x in (-3.75, -1.25, 1.25, 3.75)])
    save('EDLC_D10_L30_Horizontal', cyl(0, 3 + 15, 5.2, 5, 30, 'y', BLUE), cyl(0, 3 + 30.1, 5.2, 4.2, 0.2, 'y', STEEL),
         *[cyl(x, 1.5, 5.2, 0.3, 3.6, 'y', TIN) for x in (-2.5, 2.5)], *[cyl(x, 0, 1.2, 0.3, 8, color=TIN) for x in (-2.5, 2.5)])
    save('SKRTLAE010', box(-2.25, -1.35, 0, 2.25, 1.35, 3.4, STEEL), box(-1.4, -2.04, 1.0, 1.4, -1.35, 2.6, BLACK))
    ring = cut(cyl(0, 0.6, 2, 7.5, 4, color=BLACK), cyl(0, 0.6, 2.9, 6.4, 4))
    foot = cut(box(-7.25, -7.2, 0, 7.25, -3.6, 4, BLACK), cyl(0, 0.6, 2.9, 6.4, 4))
    save('KH-CR1220-2', ring, foot, cyl(0, 0.6, 2.1, 6.25, 2.0, color=STEEL),
         box(-0.9, -9.75, 0, 0.9, -7.2, 0.2, TIN), box(-0.9, 8.1, 0, 0.9, 9.75, 0.2, TIN))
    # Molex 70543-0003 after the CJT A2547WV-4P drawing: body 12.70 x 5.09 x 11.43 mm, walls 0.8 mm, ramp in front.
    shell = cut(box(-2.54, -2.54, 0, 10.16, 2.55, 11.43, BLACK), box(-1.74, -1.74, 1.6, 9.36, 1.75, 11.5),
                box(0.0, -2.6, 4.0, 7.62, -1.7, 11.5))
    save('Molex_70543-0003', shell, box(0.0, -4.09, 0, 7.62, -2.54, 3.3, BLACK),
         *[box(2.54 * k - 0.32, -0.32, -3.3, 2.54 * k + 0.32, 0.32, 9.8, GOLD) for k in range(4)])
    mate_n_lok()
    # Printed spacer rails between the board and the drive bay, in board coordinates: X from the left edge,
    # Y negative towards the front. Threads for the 6-32 bay screws go into the rails.
    z0, z1 = -5.4, -1.6
    rail, side = [], (28.5, 130.1)
    for x0, x1, b0, b1 in ((0, 6.6, 0, 5.2), (95.0, 101.6, 96.4, 101.6)):
        rail.append(box(x0, -134, z0, x1, -24.6, z1, PRINT))
        rail += [box(b0, -y - 3.8, z1, b1, -y + 3.8, 4.4, PRINT) for y in side]  # bosses in the board's notches
    holes = [cyl(x, y, -3.5, 1.4, 5) for x in (3.175, 98.425) for y in (-41.28, -85.73, -117.48)]
    holes += [cyl(x, -y, 0.95, 1.4, 12, 'x') for x in (0, 101.6) for y in side]
    save('Frame_sketch', *[cut(r, *holes) for r in rail])


if __name__ == '__main__':
    main()
