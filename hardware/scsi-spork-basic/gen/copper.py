#!/usr/bin/env python3
"""Copper of the Basic board that is laid on purpose, for ../../scsi-spork/gen/route.py. Run with KiCad's Python:

    copper.py <function of route.py> <arguments>

F.Cu and B.Cu signals, In1 ground, In2 +3V3 with areas for TERMPWR, USB 5 V and the terminator supply.
"""
import os
import sys

sys.path.append(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..', 'scsi-spork', 'gen'))

import route as R  # noqa: E402

F, B = R.F, R.B
DY = -13.0  # the processor's surroundings are those of Luxus, this much further to the rear


def up(*points):
    return [p if isinstance(p, str) else (p[0], round(p[1] + DY, 3)) for p in points]


R.SENSE = []
R.THERMAL = [('U1', '81', 3, 3, 1.1)]
R.CAPPED = False  # plain vias in the exposed pad, open to the pad and tented on the bottom
VIAS = []


def lay(net, layer, width, *points, via=False):
    """A track; via=True ends it in a via."""
    R.PATHS.append((net, layer, [(width, list(points))]))
    if via:
        VIAS.append((net, *points[-1], 1, 1, 0))


R.PATHS = []
# drive power: fuse, clamp, diodes to VSYS and TERMPWR
# from the 5 V contact of the Molex header (6.38, 12.65) and that of the Berg header (10.26, 10.05)
lay('DRV_5V_IN', F, 2.4, (6.38, 12.65), (6.38, 14.6), 'F1.1')
lay('DRV_5V_IN', F, 1.6, (10.26, 10.05), (6.38, 12.65))
lay('DRV_5V', F, 2.4, 'F1.2', 'D1.1')
lay('DRV_5V', F, 2.0, 'F1.2', 'D2.2')
lay('DRV_5V', F, 1.6, 'D2.2', 'D3.2')
lay('DRV_5V', F, 1.0, 'D1.1', 'C1.1')
lay('TPWR_D', B, 1.5, (5.0, 32.0), (7.4, 34.4), (7.4, 47.0), 'JP1.1')
lay('TPWR_D', F, 1.5, 'D3.1', (5.0, 32.0))
VIAS += [('TPWR_D', 4.6, 31.8, 2, 2, 0.8)]
lay('TPWR_D', F, 1.5, 'D6.1', (11.0, 47.4), (9.4, 49.0), 'JP1.1')
# VSYS: diodes, terminator supply, converter
lay('VSYS', F, 2.0, 'D2.1', (10.3, 33.5), (13.0, 36.2), (13.0, 40.6), (14.0, 41.6), (20.0, 41.6))
lay('VSYS', F, 1.6, (20.0, 41.6), (21.25, 40.4), 'U4.3')
lay('VSYS', F, 2.0, (20.0, 41.6), 'D5.1')
lay('VSYS', F, 1.5, 'D5.1', (25.6, 43.4), (27.2, 45.0))
lay('VSYS', F, 0.6, (27.2, 45.0), 'U3.4')
lay('VSYS', F, 1.0, 'D2.1', 'C3.1')
lay('VSYS', F, 1.0, 'C4.1', (24.95, 43.4))
lay('BUCK_SW', F, 0.9, 'U3.3', (32.2, 46.55), 'L1.1')
lay('+3V3', F, 2.0, 'L1.2', (40.2, 47.2))
lay('+3V3', F, 1.5, 'C10.1', 'C11.1')
VIAS += [('+3V3', 39.4, 46.4, 2, 3, 0.8)]
# U50 feeds the diodes and C2 through In2
lay('USB_5V', F, 0.4, 'C2.1', (60.85, 80.55), via=True)
lay('USB_FUSED', F, 2.0, 'F2.2', 'D4.1')
lay('USB_5V', F, 1.6, 'D6.2', (18.2, 47.4), 'D5.2')
lay('USB_5V', F, 1.6, 'D5.2', (25.4, 47.8))
VIAS += [('USB_5V', 25.0, 47.4, 2, 2, 0.8)]
# TERMPWR: connector, area on In2, fuse, jumper; into the board through U2
# J1.26 is through-hole and connects directly to the plane at the rear edge.
lay('TERMPWR', F, 2.0, 'F3.2', (21.5, 51.5))
lay('TERMPWR', F, 1.0, (21.5, 52.3), 'C5.1')
VIAS += [('TERMPWR', 20.7, 50.7, 3, 3, 0.8)]
lay('TPWR_J', F, 1.5, 'JP1.2', 'F3.1')
lay('TPWR_IN', F, 1.5, 'JP1.3', (9.0, 55.0), (11.6, 57.6), 'D7.1')
# terminator supply: tab of U4 to its area
lay('+2V85', F, 2.4, 'U4.2b', (30.6, 37.0))
VIAS += [('+2V85', 29.8, 35.8, 3, 4, 0.8)]
# USB connector: the two supply contacts joined on B.Cu, clamp in U5
lay('USB_VBUS', F, 1.5, 'F2.1', (55.8, 81.5), (55.8, 90.2))
lay('USB_VBUS', F, 0.4, (55.8, 90.6), (56.1, 91.67), (57.55, 91.67), 'J22.B9')
lay('USB_VBUS', F, 0.4, 'J22.B9', (57.55, 93.3), (57.9, 93.87), via=True)
lay('USB_VBUS', F, 0.4, 'J22.A9', (62.45, 93.3), (62.1, 93.87), via=True)
lay('USB_VBUS', B, 0.6, (57.9, 93.87), (62.1, 93.87))
lay('USB_VBUS', F, 0.3, 'U5.5', (60.0, 87.6), via=True)
lay('USB_VBUS', B, 0.3, (60.0, 87.6), (56.0, 87.6))
VIAS += [('USB_VBUS', 56.0, 87.6, 1, 1, 0)]
lay('USB_CC2', F, 0.15, 'J22.B5', (61.75, 91.6), 'R7.1', (61.99, 89.9), (60.95, 88.9), 'U5.6')
lay('USB_CC1', F, 0.15, 'J22.A5', (58.75, 91.6), 'R6.1', (58.2, 89.7), (59.05, 88.9), 'U5.4')

# Processor: supply pins through a via each to the plane, +1V1 through a ring under the package
for n, p in ((5, (58.2, 65.0)), (15, (54.2, 65.0)), (24, (52.1, 66.4)), (50, (55.6, 72.85)), (59, (59.6, 73.0)), (60, (59.6, 73.0)),
             (64, (59.9, 71.6)), (68, (59.9, 69.8)), (69, (59.9, 69.8)), (76, (59.9, 66.8))):
    lay('+3V3', F, 0.2, f'U1.{n}', *up(*([(55.8, 73.1)] if n == 50 else []), p), via=n not in (60, 69))
lay('+3V3', F, 0.2, 'U1.29', *up((50.4, 68.4), (49.6, 67.6), (49.6, 67.3)), via=True)
lay('+1V1', F, 0.2, 'U1.10', *up((56.2, 66)))
lay('+1V1', F, 0.2, 'U1.32', *up((53.4, 69.6), (53.85, 69.15)))
lay('+1V1', F, 0.2, 'U1.51', *up((56.2, 72)))
lay('+1V1', F, 0.25, *up((56.2, 66), (53.85, 66), (53.85, 71.15), (53, 72), (51.45, 73.6)), via=True)
lay('+1V1', F, 0.25, *up((53, 72), (56.2, 72)))
lay('+1V1', B, 0.5, *up((51.45, 73.6), (50.1, 75), (48.2, 75)), via=True)
lay('+1V1', F, 0.5, (48.2, 62.0), (47.2, 61.65), 'U7.5', 'C18.1')
lay('+3V3', F, 0.2, 'U1.41', 'C29.1', *up((51.4, 75.3)), via=True)
lay('GND', F, 0.2, 'C29.2', *up((51.4, 76.08)), via=True)
lay('VREG_AVDD', F, 0.2, 'U1.61', 'C23.1', *up((62.6, 73.5), (64.3, 73.5)), 'R14.2')
lay('+3V3', F, 0.3, 'C33.1', *up((62.95, 66.77)), via=True)
lay('GND', F, 0.2, 'C33.2', *up((62.97, 67.43)), via=True)
lay('+3V3', F, 0.2, 'C32.1', *up((63.95, 69.6)), via=True)
lay('+3V3', F, 0.15, 'U1.68', *up((61.58, 70), (61.58, 70.3), (61.9, 70.6)), 'C22.1')
lay('GND', F, 0.15, 'U1.65', *up((60.4, 71.1), (58.1, 71.1), (57.5, 70.5)))
lay('USB_DM', F, 0.15, 'U1.66', *up((61.37, 70.8), (61.82, 71.25), (62.55, 71.25), (63.5, 72.2)), 'R8.2')
# ways out of the pins that other signals would enclose: each ends in a via
for net, *pts in (
        ('USB_DP', 'U1.67', (60.3, 70.4), (59.9, 70.55)),
        ('SD_CD_N', 'U1.39', (50.6, 72.4), (50.4, 72.6), (50.4, 73.25), (50.64, 73.5), (50.64, 77), (50.85, 77.2)),
        ('UART_TX', 'U1.40', (50.95, 73), (50.95, 73.95), (51.5, 74.5)), ('DB3', 'U1.80', (60.05, 65.1)), ('DB2', 'U1.79', (59.35, 65.6)),
        ('DB1', 'U1.78', (60.0, 66.13)), ('DB0', 'U1.77', (61.45, 66.4), (61.75, 66.1)), ('DB_DIR', 'U1.7', (57.4, 65)),
        ('BSY_IN', 'U1.16', (53.8, 64.7), (53.5, 65)), ('RST_IN', 'U1.18', (52.8, 65.05)), ('SWDIO', 'U1.34', (50.3, 70.34)),
        ('SWCLK', 'U1.33', (50.7, 69.95), (50.45, 69.86), (50.0, 69.77)), ('RUN', 'U1.35', (50.6, 70.85), (49.9, 70.85), (49.6, 70.55)),
        ('ARB_A1', 'U1.44', (53.4, 73.35), (53.9, 72.85)), ('NET_MISO', 'U1.49', (55.35, 73.3), (54.95, 72.85)),
        ('SD_D0', 'U1.28', (51.7, 68.0), (52.0, 68.2)), ('SD_CMD', 'U1.27', (52.3, 67.6), (52.65, 67.75)), ('SD_CLK', 'U1.26', (53, 67.2), (53.3, 67.3))):
    lay(net, F, 0.15, *up(*pts), via=True)
# the lower pins side by side between C29 and C21, three data lines of the card beside the processor
for net, *pts in (
        ('SD_WP', 'U1.42', (52.6, 77)), ('ARB_A0', 'U1.43', (53, 77)), ('ARB_A2', 'U1.45', (53.8, 77)), ('LED_STATUS_N', 'U1.46', (54.2, 77)),
        ('I2C_SDA', 'U1.47', (54.6, 74.4), (54.48, 74.55), (54.48, 77)), ('I2C_SCL', 'U1.48', (55, 74.42), (54.77, 74.72), (54.77, 77)),
        ('SD_D1', 'U1.36', (49.5, 71.25), (49.15, 71.6), (49.15, 74)), ('SD_D2', 'U1.37', (49.95, 71.65), (49.6, 72.0), (49.6, 74)),
        ('SD_D3', 'U1.38', (50.4, 72.0), (50.05, 72.35), (50.05, 74))):
    lay(net, F, 0.15, *up(*pts))
lay('GND', F, 0.3, 'J30.3', (37.075, 72.0), via=True)
lay('GND', F, 0.3, 'J30.6', (30.375, 72.0), via=True)
R.VIAS = VIAS
R.FAST = (*R.FAST, 'SD_CMD')  # routed first
R.merge.__defaults__ = (','.join(R.FAST), 'lock')

R.AREAS = [
    ('+2V85', [(27.4, 7.0), (61.6, 7.0), (61.6, 12.2), (64.8, 12.2), (64.8, 7.0), (78.6, 7.0), (78.6, 9.9), (80.4, 9.9), (80.4, 7.0), (97.0, 7.0), (97.0, 31.6), (33.0, 31.6), (33.0, 41.0), (27.4, 41.0)]),
    ('TERMPWR', [(20.0, 0.6), (64.4, 0.6), (64.4, 11.8), (62.0, 11.8), (62.0, 3.9), (26.5, 3.9), (26.5, 29.0), (23.0, 32.5), (23.0, 53.0), (20.0, 53.0)]),
    ('USB_5V', [(24.0, 46.0), (27.0, 46.0), (27.0, 71.8), (62.5, 71.8), (62.5, 83.0), (60.0, 83.0), (60.0, 75.2), (54.6, 75.2), (54.6, 74.4), (24.0, 74.4)]),
]
R.CLASSES = {
    'SdBus': (0.15, 0.13, ['SD_CLK', 'SD_CLK_R', 'SD_CMD', 'SD_D0', 'SD_D1', 'SD_D2', 'SD_D3']),
    'Qspi': (0.15, 0.13, ['QSPI_SS', 'QSPI_SCLK', 'QSPI_SD0', 'QSPI_SD1', 'QSPI_SD2', 'QSPI_SD3', 'PSRAM_CS']),
    'Supply': (0.5, 0.13, ['VSYS', 'TERMPWR', 'USB_VBUS', 'USB_FUSED', 'USB_5V', 'DRV_5V', 'DRV_5V_IN', 'TPWR_D', 'TPWR_J', 'TPWR_IN', 'BUCK_SW']),
    'Plane': (0.2, 0.13, ['+3V3', '+2V85', '+1V1']),
    'SmallSupply': (0.3, 0.13, ['VREG_AVDD']),
}

if __name__ == '__main__':
    getattr(R, sys.argv[1])(*sys.argv[2:])
