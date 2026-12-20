#!/usr/bin/env python3
"""Copper of the board that is laid on purpose: rules, planes, supply paths. Run with KiCad's Python.

    route.py prepare in.kicad_pcb out.kicad_pcb

Layers: F.Cu signals, In1 ground (unbroken), In2 +3V3 with areas for the terminator supply and the
USB 5 V feed, B.Cu signals. Coordinates as in placement.py.
"""
import subprocess
import sys

import pcbnew
import wx
from pcbnew import FromMM, ToMM, VECTOR2I

OX, OY = 50.0, 40.0
F, B, IN1, IN2 = pcbnew.F_Cu, pcbnew.B_Cu, pcbnew.In1_Cu, pcbnew.In2_Cu
VIA, DRILL = 0.5, 0.3

# Supply paths: net, layer, [(width, [points])]. A point is (x, y) or 'REF.PIN'.
PATHS = [
    # drive power in: 5 V on top, 12 V below, as the two connectors bring them crossed
    ('DRV_5V_IN', F, [(3, ['J10.4', (6.41, 17.5), (7.8, 20.4)]), (1.6, ['J11.1', (7.4, 'J11.1')]),
                      (0.3, [(12.25, 44.5), (12.25, 45.6)]), (1.2, [(12.6, 46), (14.3, 45.4)]), (1, [(14.3, 45.4), 'C91.1']),
                      (1.6, [(12.8, 46.6), (9.4, 50.2)]), (2.6, ['D15.1', (9.1, 53), 'F1.1'])]),
    ('DRV_5V_IN', B, [(3, ['J10.4', (6.41, 17.5), (7.6, 20.7), (7.6, 33.5), (8.2, 37), (8.2, 44), (9.1, 47), (9.1, 52.4)])]),
    # 12 V passes J40 on its left and below its pins
    ('DRV_12V_IN', B, [(3, ['J10.1', (21.65, 13.3)]), (2.4, [(21.65, 13.3), (20.33, 14.62), (20.33, 21.0)]),
                       (3, [(20.33, 21.0), (22.83, 23.5), (30.4, 23.5), (30.4, 37)]),
                       (2.5, [(30.4, 37), (28.96, 41), (29.34, 43.3), (29.34, 44.8), (28.5, 46.9)]),
                       (3, [(28, 47), (28, 47.6)]),
                       (1.6, ['J11.4', (20.33, 'J11.4')])]),
    ('DRV_12V_IN', F, [(0.3, [(26.25, 44.5), (26.25, 45.6)]), (1.2, [(26.6, 46), (28.3, 45.4)]), (0.95, [(28.3, 45.4), 'C87.1']),
                       (2, [(27.6, 47.4), (26.6, 47.4), 'D13.1'])]),
    # switched drive power: switch, shunt, pass-through connector
    ('DUT_5V_SW', F, [(0.3, [(11.75, 42.5), (11.75, 41)]), (1.6, [(11.9, 41), 'R148.1']), (1.5, ['R148.1', 'D16.1']),
                      (0.3, [(11.75, 44.5), (11.75, 45.2), 'C92.1'])]),
    ('DUT_5V', F, [(2.4, ['R148.2', (11.6, 33), 'J51.4'])]),
    ('DUT_12V_SW', F, [(0.3, [(25.75, 42.5), (25.75, 41)]), (1.6, [(25.9, 41), 'R142.1']),
                       (0.3, [(25.75, 44.5), (25.75, 45.2), (25, 46)]), (1, [(24.7, 46.2), 'D14.1']), (1, ['C88.1', (21.7, 46)])]),
    ('DUT_12V', F, [(2.4, ['R142.2', (26.4, 33), 'J51.1'])]),
    # board supply: fuses, input selector, main shunt
    ('DRV_5V', F, [(2.4, ['F1.2', 'D1.1']), (1.2, ['D1.1', (17.3, 57.5), (17.3, 59.6)]), (0.4, [(17.35, 59.9), 'U2.7']),
                   (0.3, [(17.35, 60.5), (17.8, 60.7), (19.2, 60.7), 'C1.1'])]),
    ('USB_FUSED', F, [(2, ['F2.2', 'D2.1'])]),
    ('USB_5V', F, [(0.4, ['U2.2', (17.4, 63.8)]), (0.8, ['C2.1', (17.55, 65.1)])]),
    ('VSYS_IN', F, [(0.4, ['U2.8', 'U2.1', (16.6, 63.5), (16.1, 64.4)]), (1, [(15.8, 64.8), (15.7, 66.6)]), (1.6, [(23.1, 59.6), 'R10.1'])]),
    ('VSYS_IN', B, [(1.8, [(15.7, 66.2), (16.4, 66.9), (20, 66.9), (23.1, 63.8), (23.1, 59.6)])]),
    ('VSYS', F, [(1.5, ['C6.1', 'R10.2', 'C5.1']), (1.5, ['R10.2', (26.3, 64.6)]), (0.8, [(31.2, 55.7), 'U4.1']),
                 (1.2, [(31, 78.3), 'U6.3']), (1, ['U6.3', 'C15.1']), (1, [(21.9, 79), 'C60.1']), (0.8, ['C60.1', 'U31.1'])]),
    ('VSYS', B, [(1.2, [(26.6, 64.6), (29.8, 61), (31.2, 57), (31.2, 55.3)]), (1.5, [(26.3, 64.6), (28.6, 69), (31, 74), (31, 78.3)]),
                 (1.2, [(31, 78.3), (21.9, 79)])]),
    # bus power out of the board and into it
    ('TPWR_SW', F, [(0.8, ['U4.6', 'C7.1']), (1, [(35, 55.5), (36.6, 55.1), (37.6, 56.1), (37.6, 60.2), (36.3, 61.5)])]),
    ('TPWR_D', F, [(2, ['D4.1', 'F4.1'])]),
    ('TERMPWR', F, [(1.5, ['F4.2', 'C8.1']), (1.2, ['F4.2', (37.6, 66.8)])]),
    ('TERMPWR', B, [(1.5, [(63.2, 15.7), (67.8, 20.1), (67.8, 56.2), (65.8, 58.2), (42.2, 58.2), (37.7, 62.7), (37.7, 67)]),
                    (1.5, [(67.8, 51.5), (78, 51.5), (80.2, 53.7), 'JP1.1'])]),
    ('TPWR_J', F, [(1.4, ['F3.1', 'JP1.2'])]),
    ('TPWR_IN', F, [(0.6, ['U51.6', (64.6375, 56.0), (65, 56)]), (1, [(12, 69.2), 'C4.1']), (0.6, ['C4.1', 'U3.1']), (1.4, ['D3.1', (7.4, 67.8)])]),
    ('TPWR_IN', B, [(1.5, [(65, 56), (41, 56), (37.5, 52.5), (13.5, 52.5), (11.7, 54.3), (11.7, 68.8)]), (1, [(11.7, 66), (9.5, 67.8), (7.2, 67.8)])]),
    # hold-up
    ('VLIM', F, [(0.8, ['U31.6', (14.4, 80.2)]), (1, [(13.5, 89), 'C61.1']), (0.3, ['C61.1', (16.3, 89.35), 'U32.4']), (1.2, [(13.6, 75.7), 'R93.1'])]),
    ('VLIM', B, [(1.2, [(13.6, 75.5), (14.3, 78), (14.3, 80.6), (13.4, 84), (13.4, 89.4)])]),
    ('VBK', F, [(0.25, ['U32.9', 'C64.1']), (1.2, ['C64.1', 'C66.1']), (1.5, ['C66.1', (24.6, 87.2), (27.2, 85.9), 'C11.1']), (1, ['C11.1', 'U5.4']),
                (1.2, [(13.9, 73.1), 'R93.2'])]),
    ('VBK', B, [(1.2, [(13.4, 73.1), (17, 74), (20, 77), (20, 83.6), (23.9, 87.5)])]),
    ('VCAP', F, [(0.25, ['U32.6', 'C63.1']), (0.8, ['C63.1', (17, 94)]), (1.6, [(17, 95), (11.2, 95)]), (2.4, ['L2.1', (10.9, 97), 'C62.1'])]),
    ('HOLD_SW', F, [(0.25, ['U32.5', (16.3, 89.85)]), (0.4, [(16.2, 89.95), (15.4, 90.5)]), (1, [(15.3, 90.65), 'L2.2'])]),
    # 3.3 V and terminator supply
    ('BUCK_SW', F, [(0.9, ['U5.3', (33.2, 87.7), 'L1.1'])]),
    ('+3V3', F, [(2, ['C14.1', 'L1.2', 'C13.1']), (1.8, ['C14.1', (40.4, 85.6)])]),
    ('+2V85', F, [(2.4, ['U6.2b', (38.8, 74.6)]), (0.4, ['C17.1', (27.5, 74.73), (29.2, 74.73), 'U6.2'])]),
]
# SD card bus between processor and level translators, side by side on F.Cu over the ground plane. The three
# lines of the upper pins pass under the crystal's lines on B.Cu.
PATHS += [(net, B, [(0.15, [(x, y), (x, y1 - 0.5), (x - 0.5, y1), (x1, y1)])])
          for net, x, y, x1, y1 in (('SD_D0', 52.0, 68.2, 48.9, 82.6), ('SD_CMD', 52.65, 67.75, 48.15, 83.35))]
PATHS += [(net, F, [(0.15, [pin, (xm, ym), (x, y)])]) for net, pin, xm, ym, x, y in (
    ('SD_D0', 'U1.28', 51.7, 68.0, 52.0, 68.2), ('SD_CMD', 'U1.27', 52.3, 67.6, 52.65, 67.75))]
PATHS += [(net, F, [(0.15, [(x, y0), (x, y), (x1, y + abs(x - x1)), pin])]) for net, x, y0, y, x1, pin in (
    ('SD_CLK_R', 47.4, 84.1, 92.9, 43.725, 'U36.6'), ('SD_CMD', 48.15, 83.35, 94.2, 45.025, 'U36.4'), ('SD_D0', 48.9, 82.6, 98.7, 52.275, 'U37.7'),
    ('SD_D1', 49.45, 74.3, 98.3, 52.925, 'U37.6'), ('SD_D2', 49.9, 74.3, 97.9, 53.575, 'U37.5'), ('SD_D3', 50.35, 74.3, 97.5, 54.225, 'U37.4'))]
PATHS += [(net, F, [(0.15, [pin, (x + 0.35, y - 0.35), (x, y), (x, 74), (x + 0.3, 74.3)])]) for net, pin, x, y in (
    ('SD_D1', 'U1.36', 49.15, 71.6), ('SD_D2', 'U1.37', 49.6, 72.0), ('SD_D3', 'U1.38', 50.05, 72.35))]
# Ways out for the pins that the fast signals would enclose: each ends in a via.
PATHS += [(net, F, [(0.15, pts)]) for net, pts in (
    ('SD_CMD_DIR', ['U1.39', (50.6, 72.4), (50.4, 72.6), (50.4, 73.25), (50.64, 73.5), (50.64, 77), (50.85, 77.2)]),
    ('UART_TX', ['U1.40', (50.95, 73), (50.95, 73.95), (51.5, 74.5)]),
    ('DB3', ['U1.80', (60.05, 65.1)]), ('DB2', ['U1.79', (59.35, 65.6)]), ('DB1', ['U1.78', (60.0, 66.13)]),
    ('DB0', ['U1.77', (61.45, 66.4), (61.75, 66.1)]),
    ('DB_DIR', ['U1.7', (57.4, 65)]), ('BSY_IN', ['U1.16', (53.8, 64.7), (53.5, 65)]), ('SWDIO', ['U1.34', (50.3, 70.34)]),
    ('SWCLK', ['U1.33', (50.7, 69.95), (50.45, 69.86), (50.0, 69.77)]),
    ('I2S_BCLK', ['U1.44', (53.4, 73.35), (53.9, 72.85)]), ('NET_MISO', ['U1.49', (55.35, 73.3), (54.95, 72.85)]))]
# The lower pins leave side by side between C34 and C26.
PATHS += [(net, F, [(0.15, pts)]) for net, pts in (
    ('SD_DAT_DIR', ['U1.42', (52.6, 77)]), ('I2S_DATA', ['U1.43', (53, 77)]), ('I2S_LRCLK', ['U1.45', (53.8, 77)]),
    ('IRQ_N', ['U1.46', (54.2, 77)]), ('I2C_SDA', ['U1.47', (54.6, 74.4), (54.48, 74.55), (54.48, 77)]),
    ('I2C_SCL', ['U1.48', (55, 74.42), (54.77, 74.72), (54.77, 77)]))]
PATHS += [('+3V3', F, [(0.2, ['U1.41', 'C34.1', (51.4, 75.3)])]), ('GND', F, [(0.2, ['C34.2', (51.4, 76.08)])])]
PATHS += [('VREG_AVDD', F, [(0.2, ['U1.61', 'C28.1'])]), ('+3V3', F, [(0.3, ['C38.1', (62.95, 66.77)])])]
PATHS += [('SD_CLK', F, [(0.11, ['U1.26', (50.2, 67.2), (49.74, 66.74), (49.22, 66.74), (49.01, 66.95), (47.31, 66.95), 'R168.1'])]),
          ('SD_CLK_R', F, [(0.15, ['R168.2', (46.45, 65.99)])]),
          ('SD_CLK_R', B, [(0.15, [(46.45, 65.99), (46.45, 83.15), (47.4, 84.1)])])]
# TERMPWR leaves J1 between the pins of the odd row, on both layers. Pin 25 in the middle leaves on F.Cu to the right.
PATHS += [('TERMPWR', layer, [(0.5, ['J1.26', (63.2 + d, 12.01), (63.2 + d, 14.65), (63.2 + d / 4, 15.7)])]) for layer, d in ((F, -1.27), (B, -1.27), (B, 1.27))]
# Supply pins of the processor: +3V3 through a via each to the plane, +1V1 through a ring under the package.
PATHS += [('+3V3', F, [(0.2, [f'U1.{n}', *([(55.8, 73.1)] if n == 50 else []), p])]) for n, p in (
    (5, (58.2, 65.0)), (15, (54.2, 65.0)), (24, (52.1, 66.4)), (50, (55.6, 72.85)), (59, (59.6, 73.0)), (60, (59.6, 73.0)),
    (64, (59.9, 71.6)), (68, (59.9, 69.8)), (69, (59.9, 69.8)), (76, (59.9, 66.8)))]
PATHS += [('+3V3', F, [(0.2, ['U1.29', (50.4, 68.4), (49.6, 67.6), (49.6, 67.3)])]),
          ('+1V1', F, [(0.2, ['U1.10', (56.2, 66)]), (0.2, ['U1.32', (53.4, 69.6), (53.85, 69.15)]), (0.2, ['U1.51', (56.2, 72)]),
                       (0.25, [(56.2, 66), (53.85, 66), (53.85, 71.15), (53, 72), (51.45, 73.55)]), (0.25, [(53, 72), (56.2, 72)]),
                       (0.5, [(48.7, 75), 'C23.1', 'U10.5'])]),
          ('+1V1', B, [(0.5, [(51.45, 73.6), (50.1, 75), (48.7, 75)])]),
          ('VSYS_IN', F, [(0.2, ['U3.6', (15.83, 69.95), (15.83, 71.1), 'U3.3'])])]
# USB supply from the connector to its fuse, the two supply contacts joined on B.Cu; its clamp in U8
PATHS += [('USB_VBUS', F, [(1.5, ['F2.1', (60, 126.5), (60, 136.2)]), (0.4, [(60, 136.6), (60.3, 137.67), (61.75, 137.67), 'J22.B9']),
                           (0.4, ['J22.B9', (61.75, 139.3), (62.1, 139.87)]), (0.4, ['J22.A9', (66.65, 139.3), (66.3, 139.87)]),
                           (0.3, ['U8.5', (64.2, 133.4)])]),
          ('USB_VBUS', B, [(0.6, [(62.1, 139.87), (66.3, 139.87)]), (0.3, [(64.2, 133.4), (60.2, 133.4)])])]
# Ethernet pairs: 100 ohm, 0.2 mm wide and apart over the ground plane. TXN goes around pin 1 of the jack, RDP reaches its pin on B.Cu.
PATHS += [(net, F, [(0.2, pts)]) for net, pts in (
    ('ETH_TXN', ['U44.1', (65.05, 121.4), (65.75, 122.1), (68.0, 122.1), (68.9, 121.2), (73.16, 121.2), (73.4, 121.44), (73.4, 129.65), (73.95, 130.2), (75.25, 130.2), (75.82, 129.63), 'J60.2']),
    ('ETH_TXP', ['U44.2', (65.55, 121.33), (65.92, 121.7), (67.83, 121.7), (68.73, 120.8), (73.33, 120.8), (73.8, 121.27), (73.8, 127.24), (74.56, 128), 'J60.1']),
    ('ETH_TXN', ['R157.2', (65.05, 117.2)]), ('ETH_TXP', ['R156.2', (65.55, 118.51)]), ('+3V3A', ['R156.1', (66.55, 117.2), 'U44.4']),
    ('ETH_TXN', ['U45.3', (73.4, 123.69)]), ('ETH_TXP', ['U45.4', (73.8, 123.69)]),
    ('ETH_RXN', ['U44.5', (67.05, 120.05), (67.45, 120.45), 'C102.1']), ('ETH_RXP', ['U44.6', (67.55, 119.78), (67.82, 120.05), (75.0, 120.05), (75.75, 119.3), 'C101.1']),
    ('ETH_RXN', ['R159.2', (67.05, 119.49)]), ('ETH_RXP', ['R158.1', (67.55, 118.9)]), ('ETH_RXN', ['U45.6', (74.74, 120.45)]),
    ('ETH_RXP', [(70.9, 120.05), (70.9, 119.45)]), ('ETH_RXP', [(71.3, 121.89), 'U45.1']), ('ETH_RCT', ['R159.1', (66.3, 121.15)]),
    ('ETH_RDN', ['C102.2', (80.45, 120.45), (80.9, 120.9), 'J60.6']), ('ETH_RDP', ['C101.2', (77.9, 119.3)]))]
PATHS += [('ETH_RDP', B, [(0.2, [(77.9, 119.3), (77.1, 120.1), 'J60.3'])]), ('ETH_RXP', B, [(0.2, [(70.9, 119.45), (71.3, 119.85), (71.3, 121.89)])])]
# The expander's right row leaves through vias below the chip.
U38_ROW = [(n, net, round(99.975 - 0.65 * (n - 13), 3)) for n, net in (
    (13, 'LED_ACT_N'), (14, 'WL_ON'), (15, 'ETH_RST_N'), (16, 'AMP_SD_N'), (17, 'ILIM_FULL'), (18, 'DUT12_EN'), (19, 'DUT5_EN'), (20, 'SP0'), (21, 'GND'),
    (22, 'I2C_SCL'), (23, 'I2C_SDA'))]
PATHS += [(net, F, [(0.15, [f'U38.{n}', (59.1, y)])]) for n, net, y in U38_ROW]
PATHS += [('GND', F, [(0.15, ['U1.65', (60.4, 71.1), (58.1, 71.1), (57.5, 70.5)])]),
          ('GND', F, [(0.2, ['C81.2', (61.4, 94.3)])]), ('+3V3', F, [(0.2, ['C37.1', (63.95, 69.6)])])]
# Short links in tight places
PATHS += [('GND', F, [(0.2, ['U37.9', (51.62, 110.5)]), (0.3, ['J30.3', (43.575, 118)]), (0.3, ['J30.6', (36.875, 118)])]), ('SD_VIO', F, [(0.3, ['R120.1', 'R121.1'])]), ('SD_CLK_B', F, [(0.15, ['U36.11', 'R114.1'])]), ('BOOTSEL_SW', F, [(0.15, ['R40.2', (65.25, 66.6)])]),
          ('USB_DM', F, [(0.15, ['U1.66', (61.37, 70.8), (61.82, 71.25), (62.55, 71.25), (63.5, 72.2), 'R29.2'])]), ('GND', F, [(0.2, ['C38.2', (62.97, 67.43)])]),
          ('VREG_AVDD', F, [(0.2, ['C28.1', (62.6, 73.5), (64.3, 73.5), 'R35.2'])]),
          ('DUT12_EN', F, [(0.15, ['U41.1', (27.65, 44.3)])]), ('GND', F, [(0.2, ['U41.2', (27.6, 43.62)])]),
          ('DUT5_EN', F, [(0.15, ['U42.1', (13.65, 44.3)])]), ('GND', F, [(0.2, ['U42.2', (13.6, 43.62)])]),
          ('DUT_PG', F, [(0.15, ['U41.3', (27.25, 43.275), (27.6, 42.95)]), (0.15, ['U42.3', (13.25, 43.275), (13.6, 42.95)])]), ('RST_IN', F, [(0.15, ['U1.18', (52.8, 65.05)])]),
          ('RUN', F, [(0.15, ['U1.35', (50.6, 70.85), (49.9, 70.85), (49.6, 70.55)])]),
          ('USB_DP', F, [(0.15, ['U1.67', (60.3, 70.4), (59.9, 70.55)])]), ('+3V3', F, [(0.15, ['U1.68', (61.58, 70), (61.58, 70.3), (61.9, 70.6), 'C27.1'])]),
          ('NET_MISO', F, [(0.15, ['M1.5', (95.6, 134.45), (97.21, 134.45), 'R131.2'])])]
# Groups of vias: net, x0, y0, columns, rows, pitch
VIAS = [
    ('DRV_5V_IN', 6.6, 20.0, 3, 3, 0.9), ('DRV_5V_IN', 7.9, 51.9, 4, 2, 0.8), ('DRV_12V_IN', 26.9, 46.7, 3, 3, 0.9),
    ('USB_5V', 16.9, 65.27, 3, 1, 0.65), ('VSYS_IN', 15.35, 65, 2, 3, 0.75),
    ('VSYS_IN', 22.7, 59.1, 2, 2, 0.8), ('VSYS', 25.5, 64.2, 3, 2, 0.8), ('VSYS', 31.2, 55.3, 1, 2, 0.8), ('VSYS', 30.2, 78.3, 3, 1, 0.8),
    ('VSYS', 21.9, 78.6, 1, 2, 0.8), ('TERMPWR', 37.3, 66, 2, 3, 0.8), ('TPWR_IN', 65, 55.6, 2, 2, 0.8), ('TPWR_IN', 11.7, 68.5, 1, 2, 0.8),
    ('TPWR_IN', 7, 67.8, 2, 1, 0.8), ('VLIM', 14.3, 79.9, 1, 2, 0.8), ('VLIM', 13.5, 88.6, 1, 2, 0.8), ('VLIM', 13.6, 75.4, 1, 2, 0.8),
    ('VBK', 13.2, 73.1, 2, 1, 0.8), ('VBK', 23.6, 87.2, 2, 2, 0.7), ('+3V3', 39.9, 85.1, 2, 2, 0.8), ('+3V3', 41.3, 85.1, 1, 2, 0.8),
    ('+2V85', 38.5, 73.4, 2, 4, 0.8), ('TERMPWR', 62.8, 15.7, 2, 1, 0.8),
    *[('+3V3', x, y, 1, 1, 0) for x, y in ((58.2, 65.0), (54.2, 65.0), (52.1, 66.4), (55.6, 72.85), (59.6, 73.0), (59.9, 71.6),
                                           (59.9, 69.8), (59.9, 66.8), (49.6, 67.3))],
    *[(n, x, y, 1, 1, 0) for n, x, y in (('SD_CMD_DIR', 50.85, 77.2), ('UART_TX', 51.5, 74.5), ('DB3', 60.05, 65.1), ('DB2', 59.35, 65.6),
                                         ('DB1', 60.0, 66.13), ('DB0', 61.75, 66.1), ('+3V3', 62.95, 66.77), ('DB_DIR', 57.4, 65), ('BSY_IN', 53.5, 65),
                                         ('SWDIO', 50.3, 70.34), ('SWCLK', 50.0, 69.77), ('I2S_BCLK', 53.9, 72.85), ('NET_MISO', 54.95, 72.85))],
    ('USB_VBUS', 62.1, 139.87, 1, 1, 0), ('USB_VBUS', 66.3, 139.87, 1, 1, 0), ('USB_VBUS', 64.2, 133.4, 1, 1, 0), ('USB_VBUS', 60.2, 133.4, 1, 1, 0),
    ('ETH_RXP', 70.9, 119.45, 1, 1, 0), ('ETH_RXP', 71.3, 121.89, 1, 1, 0), ('ETH_RCT', 66.3, 121.15, 1, 1, 0), ('ETH_RDP', 77.9, 119.3, 1, 1, 0), ('+3V3', 51.4, 75.3, 1, 1, 0), ('GND', 51.4, 76.08, 1, 1, 0),
    ('+1V1', 51.45, 73.6, 1, 1, 0), ('+1V1', 48.7, 75, 1, 1, 0),
    *[(n, x, y, 1, 1, 0) for n, x, y in (('SD_D0', 52.0, 68.2), ('SD_D0', 48.9, 82.6), ('SD_CMD', 52.65, 67.75), ('SD_CMD', 48.15, 83.35),
                                         ('SD_CLK_R', 46.45, 65.99), ('SD_CLK_R', 47.4, 84.1))],
]
VIAS += [(net, x, y, 1, 1, 0) for net, x, y in (('DUT12_EN', 27.65, 44.3), ('GND', 27.6, 43.62), ('DUT_PG', 27.6, 42.95), ('DUT5_EN', 13.65, 44.3), ('GND', 13.6, 43.62), ('DUT_PG', 13.6, 42.95), ('RST_IN', 52.8, 65.05), ('RUN', 49.6, 70.55))]
VIAS += [(net, 59.1, y, 1, 1, 0) for _, net, y in U38_ROW] + [('USB_DP', 59.9, 70.55, 1, 1, 0), ('GND', 51.62, 110.5, 1, 1, 0), ('GND', 43.575, 118, 1, 1, 0), ('BOOTSEL_SW', 65.25, 66.6, 1, 1, 0), ('GND', 62.97, 67.43, 1, 1, 0), ('GND', 36.875, 118, 1, 1, 0),
         ('GND', 61.4, 94.3, 1, 1, 0),
                                                                    ('+3V3', 63.95, 69.6, 1, 1, 0)]
# Sense lines of the current monitor: from the inner edge of the shunt's pad to a point between the pads, see SENSE
PATHS += [('DUT_12V_SW', F, [(0.15, ['R142.1', (26.0, 37.8)])]), ('VSYS_IN', F, [(0.15, ['R10.1', (24.2, 61.6)])]), ('VSYS', F, [(0.15, ['R10.2', (25.0, 62.4)])])]
# Areas on In2, cut out of the +3V3 plane
AREAS = [
    ('+2V85', [(32.0, 8.5), (97, 8.5), (97, 31.6), (41.6, 31.6), (41.6, 77), (28.6, 77), (28.6, 69.2), (36, 69.2), (36, 31.6), (32, 31.6)]),
    ('USB_5V', [(16.5, 64.6), (18.7, 64.6), (21.2, 67), (21.2, 96.6), (41, 96.6), (62.7, 117.8), (62.7, 121.6), (60.2, 121.6), (60.2, 118.9),
                (40, 99.2), (18.6, 99.2), (18.6, 68), (16.5, 66)]),
]
CLASSES = {  # class: (track, clearance, nets)
    'SdBus': (0.15, 0.13, ['SD_CLK', 'SD_CLK_R', 'SD_CMD', 'SD_D0', 'SD_D1', 'SD_D2', 'SD_D3']),
    'Qspi': (0.15, 0.13, ['QSPI_SS', 'QSPI_SCLK', 'QSPI_SD0', 'QSPI_SD1', 'QSPI_SD2', 'QSPI_SD3', 'PSRAM_CS']),
    'Ethernet': (0.2, 0.13, ['ETH_TXP', 'ETH_TXN', 'ETH_RXP', 'ETH_RXN', 'ETH_RDP', 'ETH_RDN']),
    'Supply': (0.5, 0.13, ['VSYS', 'VSYS_IN', 'VBK', 'VLIM', 'VCAP', 'SD_VDD', 'TERMPWR', 'USB_VBUS', 'USB_FUSED', 'TPWR_FUSED', 'USB_5V', 'DRV_5V', 'TPWR_D',
                           'TPWR_SW', 'TPWR_IN', 'TPWR_J', 'SPK_P', 'SPK_N', 'SPK_OUT_P', 'SPK_OUT_N']),
    'Plane': (0.2, 0.13, ['+3V3', '+2V85', '+1V1']),
    'SmallSupply': (0.3, 0.13, ['+3V3A', 'AUD_3V3', 'SD_VIO', 'VREG_AVDD', 'RTC_VDD', 'VBAT', 'ETH_1V2', 'ETH_TOCAP',
                                'AUD_VNEG', 'AUD_CAPP', 'AUD_CAPM', 'AUD_LDO']),
}

# Ground vias in exposed pads: part, pad, columns, rows, pitch
THERMAL = [('U1', '81', 3, 3, 1.1), ('U43', '17', 2, 2, 0.9), ('U32', '13', 1, 3, 0.8)]
CAPPED = True  # the vias in the exposed pads are filled and capped, so no solder runs into them


def at(x, y):
    return VECTOR2I(FromMM(OX + x), FromMM(OY + y))


class Router:
    def __init__(self, path):
        self.b = pcbnew.LoadBoard(path)
        self.pads = {}
        for f in self.b.GetFootprints():
            for p in f.Pads():
                key = f'{f.GetReference()}.{p.GetNumber()}'
                if key in self.pads:
                    key += 'b'
                self.pads.setdefault(key, p)

    def net(self, name):
        n = self.b.FindNet(name)
        assert n, name
        return n

    def point(self, p, net):
        if isinstance(p, tuple) and isinstance(p[1], str):  # beside a pad
            return VECTOR2I(at(p[0], 0).x, self.point(p[1], net).y)
        if isinstance(p, str):
            pad = self.pads[p]
            assert pad.GetNetname() == net, (p, pad.GetNetname(), net)
            return pad.GetPosition()
        return at(*p)

    def track(self, net, layer, width, a, b, locked=True):
        t = pcbnew.PCB_TRACK(self.b)
        t.SetStart(a)
        t.SetEnd(b)
        t.SetWidth(FromMM(width))
        t.SetLayer(layer)
        t.SetNet(self.net(net))
        t.SetLocked(locked)
        self.b.Add(t)

    def via(self, net, x, y, dia=VIA, drill=DRILL, locked=True):
        v = pcbnew.PCB_VIA(self.b)
        v.SetPosition(at(x, y))
        v.SetWidth(FromMM(dia))
        v.SetDrill(FromMM(drill))
        v.SetNet(self.net(net))
        v.SetLocked(locked)
        self.b.Add(v)
        return v

    def zone(self, net, layer, outline, priority=0, name='', clearance=0.2, solid=False):
        z = pcbnew.ZONE(self.b)
        z.SetLayer(layer)
        z.SetNet(self.net(net))
        z.SetZoneName(name or net)
        z.SetAssignedPriority(priority)
        z.SetLocalClearance(FromMM(clearance))
        z.SetMinThickness(FromMM(0.2))
        z.SetThermalReliefGap(FromMM(0.2))
        z.SetThermalReliefSpokeWidth(FromMM(0.25))
        if solid:
            z.SetPadConnection(pcbnew.ZONE_CONNECTION_FULL)
        o = z.Outline()
        if isinstance(outline, list):
            o.NewOutline()
            for p in outline:
                o.Append(at(*p))
        else:
            o.Append(outline)  # a SHAPE_POLY_SET
        self.b.Add(z)
        return z

    def rules(self):
        ds = self.b.GetDesignSettings()
        ds.m_MinClearance, ds.m_TrackMinWidth = FromMM(0.127), FromMM(0.09)
        ds.m_ViasMinSize, ds.m_MinThroughDrill = FromMM(0.5), FromMM(0.3)
        ds.m_MinResolvedSpokes = 1
        ds.m_CopperEdgeClearance, ds.m_HoleClearance = FromMM(0.25), FromMM(0.2)
        ds.m_ViasMinAnnularWidth = FromMM(0.1)
        ns = ds.m_NetSettings
        d = ns.GetDefaultNetclass()
        d.SetClearance(FromMM(0.13)), d.SetTrackWidth(FromMM(0.15)), d.SetViaDiameter(FromMM(VIA)), d.SetViaDrill(FromMM(DRILL))
        for name, (w, c, nets) in CLASSES.items():
            nc = pcbnew.NETCLASS(name)
            nc.SetClearance(FromMM(c)), nc.SetTrackWidth(FromMM(w)), nc.SetViaDiameter(FromMM(VIA)), nc.SetViaDrill(FromMM(DRILL))
            ns.SetNetclass(name, nc)
            for n in nets:
                self.net(n)
                ns.SetNetclassPatternAssignment(n, name)
        self.b.SynchronizeNetsAndNetClasses(True)

    def planes(self):
        if self.b.GetCopperLayerCount() < 4:  # two layers: ground is poured on both by finish
            return
        self.b.SetLayerType(IN1, pcbnew.LT_POWER)
        self.b.SetLayerType(IN2, pcbnew.LT_POWER)
        edge = pcbnew.SHAPE_POLY_SET()
        self.b.GetBoardPolygonOutlines(edge, False)
        edge.Deflate(FromMM(0.4), pcbnew.CORNER_STRATEGY_CHAMFER_ALL_CORNERS, 5000)
        self.zone('GND', IN1, edge, name='GND plane')
        rest = pcbnew.SHAPE_POLY_SET(edge)
        for net, pts in AREAS:
            self.zone(net, IN2, pts, 2, net + ' area')
            cut = pcbnew.SHAPE_POLY_SET()
            cut.NewOutline()
            for p in pts:
                cut.Append(at(*p))
            cut.Inflate(FromMM(0.25), pcbnew.CORNER_STRATEGY_ALLOW_ACUTE_CORNERS, 5000)
            rest.BooleanSubtract(cut)
        self.zone('+3V3', IN2, rest, 1, '+3V3 plane')

    def supplies(self):
        for net, layer, runs in PATHS:
            for width, pts in runs:
                q = [self.point(p, net) for p in pts]
                for a, b in zip(q, q[1:]):
                    self.track(net, layer, width, a, b)
        for net, x0, y0, nx, ny, pitch in VIAS:
            for i in range(nx):
                for k in range(ny):
                    self.via(net, x0 + i * pitch, y0 + k * pitch)
        for ref, num, nx, ny, pitch in THERMAL:
            p = self.pads[f'{ref}.{num}'].GetPosition()
            for i in range(nx):
                for k in range(ny):
                    v = self.via('GND', ToMM(p.x) - OX + (i - (nx - 1) / 2) * pitch, ToMM(p.y) - OY + (k - (ny - 1) / 2) * pitch)
                    if CAPPED:
                        v.SetFillingMode(pcbnew.FILLING_MODE_FILLED)
                        v.SetCappingMode(pcbnew.CAPPING_MODE_CAPPED)

    def fill(self):
        pcbnew.ZONE_FILLER(self.b).Fill(self.b.Zones())


def split_at_joins(b, tracks):
    """Split tracks where a via or the end of another track of their net touches them, so that each join ends the
    tracks it connects. The cuts lie on the center line and leave the copper as it is. Returns the number of cuts."""
    nets, joins, count = {t.GetNetCode() for t in tracks}, {}, 0
    for t in b.GetTracks():
        if t.GetNetCode() not in nets:
            continue
        if t.Type() == pcbnew.PCB_VIA_T:
            joins.setdefault(t.GetNetCode(), []).append((VECTOR2I(t.GetPosition()), t.GetWidth(F) / 2))
        else:
            for q in (t.GetStart(), t.GetEnd()):
                joins.setdefault(t.GetNetCode(), []).append((VECTOR2I(q), t.GetWidth() / 2))
    for t in tracks:
        if t.Type() != pcbnew.PCB_TRACE_T:
            continue
        a, e = VECTOR2I(t.GetStart()), VECTOR2I(t.GetEnd())
        dx, dy = e.x - a.x, e.y - a.y
        n2 = dx * dx + dy * dy
        if not n2:
            continue
        margin = FromMM(0.01) / n2 ** 0.5
        cuts = {}
        for q, r in joins.get(t.GetNetCode(), []):
            u = ((q.x - a.x) * dx + (q.y - a.y) * dy) / n2
            if margin < u < 1 - margin:
                px, py = round(a.x + u * dx), round(a.y + u * dy)
                if (q.x - px) ** 2 + (q.y - py) ** 2 <= (r + t.GetWidth() / 2) ** 2:
                    cuts[(px, py)] = u
        if not cuts:
            continue
        points = [a, *(VECTOR2I(*p) for p in sorted(cuts, key=cuts.get)), e]
        t.SetEnd(points[1])
        for p, q in zip(points[1:], points[2:]):
            n = pcbnew.PCB_TRACK(b)
            n.SetStart(p), n.SetEnd(q), n.SetWidth(t.GetWidth()), n.SetLayer(t.GetLayer()), n.SetNet(t.GetNet())
            n.SetLocked(t.IsLocked())
            b.Add(n)
        count += len(cuts)
    return count


def tidy(b):
    """Delete loose ends: tracks with an open end and vias joined on one layer only, while every connection stays made.
    A loose end that carries a connection on its way is split at its joins first, and its open piece goes."""
    def data(t):
        via = t.Type() == pcbnew.PCB_VIA_T
        return (via, t.GetNetname(), t.GetLayer(), VECTOR2I(t.GetStart()), VECTOR2I(t.GetEnd()),
                t.GetWidth(F) if via else t.GetWidth(), t.GetDrillValue() if via else 0, t.IsLocked())

    def key(t):
        return (t.GetNetname(), t.GetLayer(), t.GetStart().x, t.GetStart().y, t.GetEnd().x, t.GetEnd().y)

    def through(v):
        """The tracks of the via's net that it touches away from their ends."""
        p, r = v.GetPosition(), v.GetWidth(F) / 2
        return [t for t in b.GetTracks() if t.Type() == pcbnew.PCB_TRACE_T and t.GetNetCode() == v.GetNetCode()
                and t.GetStart() != p and t.GetEnd() != p and t.HitTest(p, int(r))]
    keep = set()
    b.BuildConnectivity()
    count = b.GetConnectivity().GetUnconnectedCount(False)
    while True:
        c = b.GetConnectivity()
        t = next((t for t in b.GetTracks() if key(t) not in keep and c.TestTrackEndpointDangling(t, True)), None)
        if t is None:
            return
        k, (via, net, layer, start, end, width, drill, locked) = key(t), data(t)
        b.Delete(t)
        b.BuildConnectivity()
        left = b.GetConnectivity().GetUnconnectedCount(False)
        if left > count:
            t = pcbnew.PCB_VIA(b) if via else pcbnew.PCB_TRACK(b)
            t.SetStart(start), t.SetEnd(end), t.SetWidth(width), t.SetNet(b.FindNet(net)), t.SetLocked(locked)
            t.SetDrill(drill) if via else t.SetLayer(layer)
            b.Add(t)
            if not split_at_joins(b, through(t) if via else [t]):
                keep.add(k)
            b.BuildConnectivity()
        else:
            count = left  # a removed stub was an open end of its own


def stitch(b, net, zones, reach=4.0):
    """Ground vias: one into every separate area of the pours, then one wherever none is within reach (mm)."""
    r, gap, step = VIA / 2, 0.15, 0.25
    cells = {}

    def keep_off(x0, y0, x1, y1, item):
        for i in range(int(x0 // 2), int(x1 // 2) + 1):
            for k in range(int(y0 // 2), int(y1 // 2) + 1):
                cells.setdefault((i, k), []).append(item)
    gnd = []
    for i in [*b.GetTracks(), *b.GetPads()]:
        own, hole = i.GetNetname() == net, 0
        pad = isinstance(i, pcbnew.PAD)
        if pad:
            hole = ToMM(max(i.GetDrillSize().x, i.GetDrillSize().y))
        elif i.Type() == pcbnew.PCB_VIA_T:
            hole = DRILL
        if own and hole:
            gnd.append((ToMM(i.GetPosition().x), ToMM(i.GetPosition().y)))
        if own and not pad and not hole:
            continue
        box, m = i.GetBoundingBox(), r + gap + 0.1
        keep_off(*(ToMM(v) for v in (box.GetLeft() - FromMM(m), box.GetTop() - FromMM(m), box.GetRight() + FromMM(m), box.GetBottom() + FromMM(m))), (i, pad or hole))
    edge = pcbnew.SHAPE_POLY_SET()
    b.GetBoardPolygonOutlines(edge, False)
    edge.Deflate(FromMM(r + 0.35), pcbnew.CORNER_STRATEGY_CHAMFER_ALL_CORNERS, 5000)
    keepouts = [z for z in [*b.Zones(), *(z for f in b.GetFootprints() for z in f.Zones())] if z.GetIsRuleArea()]
    new = []

    def free(x, y):
        p = VECTOR2I(FromMM(x), FromMM(y))
        if not edge.Contains(p) or any(z.Outline().Contains(p) for z in keepouts):
            return False
        if any((x - u) ** 2 + (y - v) ** 2 < 0.7 ** 2 for u, v in new):
            return False
        for i, _ in cells.get((int(x // 2), int(y // 2)), []):
            for la in (F, B):
                if i.IsOnLayer(la) and i.GetEffectiveShape(la).Collide(p, FromMM(r + gap)):
                    return False
            if isinstance(i, pcbnew.PAD) and i.GetAttribute() == pcbnew.PAD_ATTRIB_NPTH and i.HitTest(p, FromMM(r + 0.25)):
                return False
        return True

    def points(poly):
        box = poly.BBox()
        y = ToMM(box.GetTop()) // step * step
        while y < ToMM(box.GetBottom()):
            x = ToMM(box.GetLeft()) // step * step
            while x < ToMM(box.GetRight()):
                if poly.Contains(VECTOR2I(FromMM(x), FromMM(y))):
                    yield x, y
                x += step
            y += step

    def add(x, y):
        v = pcbnew.PCB_VIA(b)
        v.SetPosition(VECTOR2I(FromMM(x), FromMM(y)))
        v.SetWidth(FromMM(VIA)), v.SetDrill(FromMM(DRILL)), v.SetNet(b.FindNet(net))
        b.Add(v)
        new.append((x, y))
    areas = []
    for z in zones:
        fill = z.GetFilledPolysList(z.GetLayer())
        for k in range(fill.OutlineCount()):
            one = pcbnew.SHAPE_POLY_SET()
            one.AddOutline(fill.COutline(k))
            for h in range(fill.HoleCount(k)):
                one.AddHole(fill.CHole(k, h))
            areas.append((one.Area(), one))
    for _, one in sorted(areas, key=lambda a: a[0]):
        if not any(one.Contains(VECTOR2I(FromMM(x), FromMM(y)), -1, FromMM(0.3)) for x, y in gnd + new):
            c = one.BBox().Centre()
            for x, y in sorted(points(one), key=lambda q: (q[0] - ToMM(c.x)) ** 2 + (q[1] - ToMM(c.y)) ** 2):
                if free(x, y):
                    add(x, y)
                    break
    for _, one in areas:
        for x, y in points(one):
            if all((x - u) ** 2 + (y - v) ** 2 > reach ** 2 for u, v in gnd + new) and free(x, y):
                add(x, y)
    print(len(new), 'ground vias added')


def store(src, path):
    """Write the routed tracks, those that are not laid by this script, to a text file."""
    app = wx.App(False)  # noqa: F841
    rows = []
    for t in pcbnew.LoadBoard(src).GetTracks():
        if not t.IsLocked():
            x = [f'{ToMM(v) - o:.4f}' for p in (t.GetStart(), t.GetEnd()) for v, o in ((p.x, OX), (p.y, OY))]
            rows.append(f'{t.GetNetname()} via {x[0]} {x[1]}' if t.Type() == pcbnew.PCB_VIA_T
                        else f'{t.GetNetname()} {t.GetLayerName()} {" ".join(x)} {ToMM(t.GetWidth()):.3f}')
    with open(path, 'w') as f:
        f.write('\n'.join(sorted(rows)) + '\n')


def finish(src, stored, dst):
    """Add the stored tracks, pour ground on the outer layers, set ground vias, fill."""
    app = wx.App(False)  # noqa: F841
    r = Router(src)
    with open(stored) as f:
        for net, kind, x, y, *rest in (line.split() for line in f):
            if kind == 'via':
                r.via(net, float(x), float(y), locked=False)
            else:
                r.track(net, {'F.Cu': F, 'B.Cu': B, 'In2.Cu': IN2}[kind], max(float(rest[2]), 0.1), at(float(x), float(y)), at(float(rest[0]), float(rest[1])), locked=False)
    edge = pcbnew.SHAPE_POLY_SET()
    r.b.GetBoardPolygonOutlines(edge, False)
    edge.Deflate(FromMM(0.4), pcbnew.CORNER_STRATEGY_CHAMFER_ALL_CORNERS, 5000)
    tidy(r.b)
    pours = [r.zone('GND', F, edge, 0, 'GND top', 0.15), r.zone('GND', B, edge, 0, 'GND bottom', 0.15)]
    for z in pours:
        z.SetIslandRemovalMode(pcbnew.ISLAND_REMOVAL_MODE_NEVER)
    r.fill()
    stitch(r.b, 'GND', pours)
    for z in pours:
        z.SetIslandRemovalMode(pcbnew.ISLAND_REMOVAL_MODE_ALWAYS)
    r.fill()
    tidy(r.b)  # with the planes filled around the final copper
    r.fill()
    pcbnew.SaveBoard(dst, r.b)


def prepare(src, dst):
    app = wx.App(False)  # KiCad looks up its paths through it  # noqa: F841
    r = Router(src)
    r.rules()
    r.planes()
    r.supplies()
    r.fill()
    pcbnew.SaveBoard(dst, r.b)


UNROUTED = ()  # nets the autorouter leaves to the pours
FAST = ('QSPI_', 'PSRAM_CS', 'SD_CLK', 'SD_CMD_C', 'SD_D0', 'SD_D1', 'SD_D2', 'SD_D3', 'USB_C_D', 'USB_D', 'ETH_TX', 'ETH_RX', 'ETH_RD', 'XIN', 'XTAL_O', 'XOUT', 'ETH_X')


def dsn(src, dst, only='', *extra):
    """Board for the autorouter. With only=fast the other signals are obstacles without a net."""
    app = wx.App(False)  # noqa: F841
    b = pcbnew.LoadBoard(src)
    for f in list(b.GetFootprints()):
        if f.GetReference() == 'FRAME':
            b.Delete(f)
            continue
        if only:
            for p in f.Pads():
                n = p.GetNetname()
                if not n.startswith(FAST):
                    p.SetNetCode(0)
        for p in f.Pads():
            if p.GetNetname() in UNROUTED:
                p.SetNetCode(0)
    pcbnew.SaveBoard(dst + '.kicad_pcb', b)
    pcbnew.ExportSpecctraDSN(b, dst + '.dsn')


def merge(src, routed, ses, dst, names=','.join(FAST), lock='lock'):
    """Take the routed tracks of the nets whose names start with one of names from a session into the board."""
    app = wx.App(False)  # noqa: F841
    r = pcbnew.LoadBoard(routed)
    assert pcbnew.ImportSpecctraSES(r, ses)
    b = pcbnew.LoadBoard(src)

    def key(t):
        return (t.Type(), t.GetLayer(), t.GetNetname(), *sorted((p.x // 2000, p.y // 2000) for p in (t.GetStart(), t.GetEnd())))
    have = {key(t) for t in b.GetTracks()}
    n = 0
    for t in r.GetTracks():
        if t.GetNetname() and t.GetNetname().startswith(tuple(names.split(','))) and key(t) not in have:
            c = pcbnew.PCB_VIA(b) if t.Type() == pcbnew.PCB_VIA_T else pcbnew.PCB_TRACK(b)
            if t.Type() == pcbnew.PCB_VIA_T:
                c.SetPosition(t.GetPosition())
                c.SetWidth(t.GetWidth(F))
                c.SetDrill(t.GetDrillValue())
            else:
                c.SetStart(t.GetStart())
                c.SetEnd(t.GetEnd())
                c.SetWidth(t.GetWidth())
                c.SetLayer(t.GetLayer())
            c.SetNet(b.FindNet(t.GetNetname()))
            c.SetLocked(lock == 'lock')
            b.Add(c)
            n += 1
    pcbnew.SaveBoard(dst, b)
    print(n, 'tracks and vias merged')


def resume(src, routed, dst, drop):
    """Take the autorouter's tracks from an earlier board, except the nets in drop and what touches other copper."""
    app = wx.App(False)  # noqa: F841
    b, old = pcbnew.LoadBoard(src), pcbnew.LoadBoard(routed)
    fixed = [(i, i.GetBoundingBox(), i.GetNetname()) for i in [*b.GetTracks(), *b.GetPads()]]
    gap, left, n = FromMM(0.131), 0, 0
    for t in old.GetTracks():
        net = t.GetNetname()
        if t.IsLocked() or net in drop.split(','):
            continue
        box = t.GetBoundingBox()
        box.Inflate(gap)
        via = t.Type() == pcbnew.PCB_VIA_T
        layers = (F, B) if via else (t.GetLayer(),)
        if any(o != net and box.Intersects(bb) and any(
                i.IsOnLayer(la) and i.GetEffectiveShape(la).Collide(t.GetEffectiveShape(la), gap) for la in layers)
               for i, bb, o in fixed):
            left += 1
            continue
        c = pcbnew.PCB_VIA(b) if via else pcbnew.PCB_TRACK(b)
        if via:
            c.SetPosition(t.GetPosition()), c.SetWidth(t.GetWidth(F)), c.SetDrill(t.GetDrillValue())
        else:
            c.SetStart(t.GetStart()), c.SetEnd(t.GetEnd()), c.SetWidth(t.GetWidth()), c.SetLayer(t.GetLayer())
        c.SetNet(b.FindNet(net))
        b.Add(c)
        n += 1
    pcbnew.SaveBoard(dst, b)
    print(n, 'tracks and vias kept,', left, 'in the way of new copper')


def gaps(src, dst, program, rounds='60'):
    """Close the connections left open with the program built from gaps.cpp. It also routes anew what is too close to other copper."""
    app = wx.App(False)  # noqa: F841
    b = pcbnew.LoadBoard(src)
    code = {n: k for k, n in enumerate(sorted({i.GetNetname() for i in [*b.GetTracks(), *b.GetPads()]} | {''}))}
    plain = {n for n in code if n and not n.startswith(FAST) and n not in {m for c in CLASSES.values() for m in c[2]}
             and n not in ('GND', 'DRV_5V_IN', 'DRV_12V_IN', 'DUT_5V', 'DUT_12V', 'DUT_5V_SW', 'DUT_12V_SW', 'BUCK_SW', 'HOLD_SW')}
    lines = [f'net {k} {int(n in plain)}' for n, k in code.items()]
    for t in b.GetTracks():  # the width finish gives them
        if t.Type() != pcbnew.PCB_VIA_T and t.GetWidth() < FromMM(0.1):
            t.SetWidth(FromMM(0.1))
    copper = [(i, i.GetBoundingBox(), i.GetNetname()) for i in [*b.GetTracks(), *b.GetPads()]]
    near = []
    for t in b.GetTracks():
        if t.Type() == pcbnew.PCB_VIA_T or t.IsLocked() or t.GetNetname() not in plain:
            continue
        box, la = t.GetBoundingBox(), t.GetLayer()
        box.Inflate(FromMM(0.13))
        if any(n != t.GetNetname() and box.Intersects(bb) and i.IsOnLayer(la)
               and i.GetEffectiveShape(la).Collide(t.GetEffectiveShape(la), FromMM(0.1295)) for i, bb, n in copper):
            near.append(t)
    del copper
    for t in near:
        b.Delete(t)
    print(len(near), 'tracks too close to other copper')

    def xy(p):
        return f'{ToMM(p.x) - OX:.4f} {ToMM(p.y) - OY:.4f}'

    def outline(poly, k=0):
        o = poly.COutline(k)
        return f'{o.PointCount()} ' + ' '.join(xy(o.CPoint(i)) for i in range(o.PointCount()))
    tracks = list(b.GetTracks())
    for k, t in enumerate(tracks):
        via = t.Type() == pcbnew.PCB_VIA_T
        if not via and not t.IsOnLayer(F) and not t.IsOnLayer(B):
            continue
        layers, r = (3, ToMM(t.GetWidth(F)) / 2) if via else (1 if t.IsOnLayer(F) else 2, ToMM(t.GetWidth()) / 2)
        soft = t.GetNetname() in plain and not t.IsLocked()
        lines.append(f'seg {k} {code[t.GetNetname()]} {layers} {int(soft)} {xy(t.GetStart())} {xy(t.GetEnd())} {r:.4f}')
    for p in b.GetPads():
        layers = int(p.IsOnLayer(F)) + 2 * int(p.IsOnLayer(B))
        if layers:
            poly = pcbnew.SHAPE_POLY_SET()
            p.TransformShapeToPolygon(poly, F if layers & 1 else B, 0, 5000, pcbnew.ERROR_OUTSIDE)
            lines.append(f'pad -1 {code[p.GetNetname()]} {layers} {outline(poly)} {xy(p.GetPosition())}')
    for k, (_, _, (x, y)) in enumerate(SENSE):  # the start of a sense line is a place to connect to
        if f'SENSE_{k}' in code:
            corners = ' '.join(f'{x + u:.4f} {y + v:.4f}' for u, v in ((-0.07, -0.07), (0.07, -0.07), (0.07, 0.07), (-0.07, 0.07)))
            lines.append(f'pad -1 {code[f"SENSE_{k}"]} 1 4 {corners} {x:.4f} {y:.4f}')
    edge = pcbnew.SHAPE_POLY_SET()
    b.GetBoardPolygonOutlines(edge, False)
    o = edge.COutline(0)
    for i in range(o.PointCount()):
        lines.append(f'edge {xy(o.CPoint(i))} {xy(o.CPoint((i + 1) % o.PointCount()))} 0')
    for z in [*b.Zones(), *(z for f in b.GetFootprints() for z in f.Zones())]:
        if z.GetIsRuleArea():
            lines.append('keep ' + outline(z.Outline()))
    with open(dst + '.txt', 'w') as f:
        f.write('\n'.join(lines) + '\n')
    names = {k: n for n, k in code.items()}
    cut, still = 0, []
    for q in (line.split() for line in subprocess.run([program, dst + '.txt', rounds], stdout=subprocess.PIPE, check=True).stdout.decode().splitlines()):
        if q[0] == 'cut':
            b.Delete(tracks[int(q[1])])
            cut += 1
        elif q[0] == 'open':
            still.append(names[int(q[1])])
        else:
            c = pcbnew.PCB_VIA(b) if q[0] == 'via' else pcbnew.PCB_TRACK(b)
            c.SetNet(b.FindNet(names[int(q[1])]))
            if q[0] == 'via':
                c.SetPosition(at(float(q[2]), float(q[3]))), c.SetWidth(FromMM(VIA)), c.SetDrill(FromMM(DRILL))
            else:
                c.SetLayer((F, B)[int(q[2])]), c.SetWidth(FromMM(0.138)), c.SetStart(at(*map(float, q[3:5]))), c.SetEnd(at(*map(float, q[5:7])))
            b.Add(c)
    pcbnew.SaveBoard(dst, b)
    print(cut, 'tracks moved; still open:', still or 'none')


# Lines of the current monitor that start between the pads of the shunt: pin, shunt pad, end of the short track from PATHS
SENSE = [('U43.12', 'R142.1', (26.0, 37.8)), ('U43.2', 'R10.1', (24.2, 61.6)), ('U43.1', 'R10.2', (25.0, 62.4))]


def sense(src, dst, program):
    """Give every sense pin its own line from the pad of the shunt. The line is a net of its own while it is routed."""
    app = wx.App(False)  # noqa: F841
    b = pcbnew.LoadBoard(src)
    pads = {f'{f.GetReference()}.{p.GetNumber()}': p for f in b.GetFootprints() for p in f.Pads()}
    real = {}
    for k, (pin, shunt, start) in enumerate(SENSE):
        pad, net = pads[pin], pads[pin].GetNetname()
        assert net == pads[shunt].GetNetname()
        # the branch from the pin to the first junction or pad
        ends, here, cut = [(pad.GetPosition(), F)], [pad], 0
        while len(ends) == 1:
            q, la = ends.pop()
            near = [t for t in b.GetTracks() if t.GetNetname() == net and t.IsOnLayer(la) and t.HitTest(q)]
            others = [p for n, p in pads.items() if n != pin and p.GetNetname() == net and p.IsOnLayer(la) and p.HitTest(q)]
            if len(near) != 1 and here != [pad] or others or not near or any(t.IsLocked() for t in near):
                break
            for t in near:
                if t.Type() == pcbnew.PCB_VIA_T:
                    ends.append((VECTOR2I(t.GetPosition()), B if la == F else F))
                else:
                    far = t.GetEnd() if (t.GetStart() - q).EuclideanNorm() < (t.GetEnd() - q).EuclideanNorm() else t.GetStart()
                    ends.append((VECTOR2I(far), la))
                b.Delete(t)
                cut += 1
            here = []
        own = pcbnew.NETINFO_ITEM(b, f'SENSE_{k}')
        b.Add(own)
        real[f'SENSE_{k}'] = net, pin
        pad.SetNet(own)
        for t in list(b.GetTracks()):
            if t.GetNetname() == net and t.IsLocked() and t.Type() != pcbnew.PCB_VIA_T and min((at(*start) - e).EuclideanNorm() for e in (t.GetStart(), t.GetEnd())) < 1000:
                b.Delete(t)  # finish lays it again
        print(pin, cut, 'tracks and vias removed')
    pcbnew.SaveBoard(dst, b)
    gaps(dst, dst, program)
    b = pcbnew.LoadBoard(dst)
    for t in b.GetTracks():
        if t.GetNetname() in real:
            t.SetNet(b.FindNet(real[t.GetNetname()][0]))
    for f in b.GetFootprints():
        for p in f.Pads():
            if p.GetNetname() in real:
                p.SetNet(b.FindNet(real[p.GetNetname()][0]))
    pcbnew.SaveBoard(dst, b)


if __name__ == '__main__':
    globals()[sys.argv[1]](*sys.argv[2:])
