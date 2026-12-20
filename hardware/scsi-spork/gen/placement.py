#!/usr/bin/env python3
"""Placement: connectors, chips and large parts at chosen positions, small parts next to the pins they serve.

Coordinates in mm, seen from above: X from the left edge, Y from the rear edge of the board, where the
mating faces of the SCSI and power connectors are (the connector end of a 3.5 inch drive, SFF-8301), towards the front. Writes placement.json for build_pcb.py.
"""
import json
import math
import os

import design
from footprints import KICAD
from sexp import child, children, parse

WIDTH, REAR, FRONT = 101.6, 0.0, 146.0
PARTS_FROM = 14.55  # the rear connectors take the space up to here
NOTCH = 5.5, 8.0  # depth and length of the cut-outs for the side screws, 28.5 and 130.1 mm from the connector end
SIDE_HOLES = 28.5, 130.1
GAP = 0.25
PRETTY = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'scsi-spork.pretty')

# ---------------------------------------------------------------------------------------------------
# Front edge, left to right: LEDs, reset, SD card, USB, network; in the order in which the RP2350B
# brings the signals out, so the buses do not cross.
# ref: (x, y, rotation) of the footprint origin
# Keep the reviewed positions during the small-part pass so its ordering stays stable.
REVIEWED = {
    'C8': (39.25, 68.5, 0),
    'C13': (40.5, 88.5, 0),
    'C130': (63.5, 120.25, -90),
    'C131': (60.5, 59.25, 90),
    'C132': (32.25, 93.5, -90),
    'R14': (23.25, 75.5, -90),
    'R16': (25.75, 80.75, 180),
    'R23': (22.5, 65.5, 90),
    'R87': (66.75, 77.75, 0),
    'R107': (59, 115.25, -90),
    'R210': (60, 116, 90),
    'R211': (66.5, 61, 0),
    'R212': (32.25, 95.75, 90),
    'R213': (32.55, 91.3, -90),
    'JP3': (93.9, 51.6, 90),
}

FIXED = {
    'J1': (32.72, REAR + 13.28, 90), 'J10': (21.65, REAR + 12.65, 0), 'J11': (14.4, 20.9, 180),
    # CD audio between the drive power input and the SCSI connector, for the cable from the sound card
    'J40': (22.6, 19.0, 0),
    **{f'H{k + 1}': (3.175 if k % 2 == 0 else 98.425, (41.28, 85.73, 117.48)[k // 2], 0) for k in range(6)},
    'J43': (10.0, 113.0, 0),
    'SW2': (23.85, FRONT - 1.9, 0), 'J30': (42.5, FRONT - 5.5, 0), 'J22': (64.2, FRONT - 3.2, 0),
    # jumpers and headers in one block, each with room for its labels
    'C11': (30.25, 85.75, 0),
    'TP50': (59.0, 52.0, 0), 'C15': (28.25, 74.75, 90), 'C16': (29.75, 70.0, 180), 'C17': (26.25, 73.75, 90),
    'JP1': (80.2, 57.6, 0), 'J3': (91.2, 57.6, 0), 'JP2': (80.2, 68.3, 0), 'J20': (91.2, 68.3, 0),
    'J21': (93.2, 79.0, 0), 'J41': (83.0, 79.0, 0),
    # jack and wireless module share their place, a board carries one of them: the module's left pads lie between the jack's pins
    'J60': (74.58, FRONT - 17.0, 0), 'M1': (88.0, FRONT - 8.25, 180),
}
# Body outlines that replace the courtyard: RM2 (its courtyard includes the antenna keep-out) and the socket
# (its courtyard includes the card).
BODY = {'M1': (-8, -8.3, 8, 9), 'J30': (-15.75, -25.3, 15.8, 5.5)}
# Front row at the edge next to the reset button: power, status, activity. Behind power and status, the
# termination power and terminator LEDs. The pitch leaves 1.3 mm of front panel between 3 mm light pipes.
# Anode net: (label, x, y).
LED_X, LED_Y, LED_PITCH, LED_BACK = 8.7, FRONT - 1.5, 4.3, 6.1
LEDS = {'LED_PWR_A': ('PWR', LED_X, LED_Y), 'LED_STATUS_A': ('STAT', LED_X + LED_PITCH, LED_Y),
        'LED_ACT_A': ('ACT', LED_X + 2 * LED_PITCH, LED_Y),
        'LED_TPWR_A': ('TPWR', LED_X, LED_Y - LED_BACK), 'LED_TERM_A': ('TERM', LED_X + LED_PITCH, LED_Y - LED_BACK)}
# Chips and large parts by the centre of their outline: ref: (x, y, rotation or None to let the nets decide)
CENTRE = {
    'U50': (60.5, 118.7, 180), 'U51': (63.5, 61, 0), 'U52': (27.75, 95, 0),
    'J51': (19.0, 28.6, 0),
    # SCSI bus: ESD at the connector, then terminators, then drivers and receivers, in the order of the lines
    'U12': (36.5, 17.4, None), 'U13': (46.7, 17.4, None), 'U14': (74.5, 17.4, None), 'U15': (84.6, 17.4, None),
    'U16': (93.2, 17.4, None), 'U26': (36.5, 27.0, None), 'U27': (46.7, 27.0, None), 'U28': (74.5, 27.0, None),
    'U29': (84.6, 27.0, None), 'U30': (92.2, 27.0, None), 'U19': (55.0, 27.0, None), 'U20': (62.6, 27.0, None),
    'U17': (43.5, 39.2, None), 'U18': (56.8, 39.2, None), 'U25': (64.4, 39.2, None), 'U22': (71.2, 39.2, None),
    'U23': (78.0, 39.2, None), 'U24': (84.8, 39.2, None), 'U21': (91.8, 39.2, None),
    # drive power for the pass-through: input below, output up to J51
    'U41': (26.0, 43.5, None), 'U42': (12.0, 43.5, None), 'U43': (19.0, 38.6, None), 'R142': (26.0, 37.6, 90),
    'R148': (12.0, 37.6, 90), 'D13': (26.0, 50.2, 0), 'D15': (11.4, 50.2, 0),
    # power inputs, TERMPWR, limiter, hold-up, 3.3 V: top to bottom
    'F1': (11.0, 55.2, 0), 'D1': (19.0, 55.2, 0), 'U2': (17.0, 62.0, None), 'R10': (24.6, 62.0, 0),
    # external activity LED below the LEDs
    'J23': (19.0, 132.5, 270), 'R200': (16.6, 127.9, 0), 'Q20': (19.7, 128.5, 0), 'Q21': (24.1, 129.7, 0), 'R201': (24.6, 133.1, 0),
    'F3': (73.4, 57.2, 90), 'D3': (9.4, 66.0, 0), 'U3': (15.8, 70.6, None),
    'U4': (33.6, 56.6, None), 'D4': (33.6, 61.6, 0), 'F4': (33.6, 66.8, 0), 'U6': (33.8, 74.6, 0),
    'U31': (17.4, 78.4, None), 'Q4': (24.6, 83.6, None), 'U32': (18.0, 89.0, None), 'L2': (12.4, 92.0, None), 'U34': (9.4, 81.0, None),
    'U33': (25.0, 70.2, None), 'U5': (30.4, 88.6, None), 'L1': (36.4, 88.6, None), 'U7': (25.4, 78.4, 0),
    # processor: SCSI side to the rear, SD to the left, memory and USB to the right, network to the front
    'U1': (56.0, 69.0, 270), 'U9': (70.4, 65.6, None), 'U11': (70.2, 74.4, None), 'Y1': (45.2, 69.2, None), 'R31': (48.4, 70.2, 180), 'C20': (48.2, 67.9, 90), 'R168': (47.25, 66.5, 90), 'C34': (52.05, 75.6, 270),
    'U10': (46.4, 77.4, None), 'D7': (40.6, 57.0, 90.0), 'Q2': (40.6, 61.6, None), 'Q1': (40.4, 65.8, None), 'SW1': (90.4, 114.9, 0),
    # SD card: translators directly behind the socket
    'U37': (53.9, 109.0, None), 'U36': (44.7, 109.0, None), 'U35': (59.3, 107.8, None), 'Q7': (59.3, 103.4, None), 'Q5': (38.6, 95.6, None), 'Q6': (59.3, 112.4, None),
    # user area on the right: battery, Qwiic and BOOTSEL; expanders and RTC to its left
    'BT1': (90.2, 102.0, 90), 'J42': (81.4, 114.9, 0),
    'U40': (71.4, 87.6, None), 'Y2': (71.4, 82.2, None), 'U38': (57.4, 96.4, None), 'U39': (68.4, 96.4, None),
    # USB
    'U8': (64.2, 133.4, None), 'F2': (60.4, 123.6, 90), 'D2': (66.0, 123.6, 0),
    # network
    'U44': (67.8, 110.8, None), 'Y3': (67.4, 102.8, None), 'U45': (73.6, 122.74, 0), 'D17': (63.1, 102.6, None),
    # the Ethernet pairs run from the controller through these to the jack
    'R156': (66.3, 118.0, 270), 'R157': (63.6, 117.2, 0), 'R158': (68.9, 118.9, 0), 'R159': (66.3, 120.0, 90),
    'C101': (76.5, 119.3, 0), 'C102': (76.5, 120.45, 0),
    # audio
    'U46': (22.0, 119.4, None), 'U47': (28.6, 112.0, None), 'U48': (11.4, 122.6, None),
}
CELL = (24.6, 104.6, 270)
# Chips between the bus and the processor: their long sides face both.
BETWEEN = {'U17', 'U18', *(f'U{k}' for k in range(19, 31))}
NAME, FRAME = 'scsi-spork', True  # project name; printed frame in the 3D model
REV = 'A'  # board revision, printed on the bottom silkscreen
LAYERS = 4  # copper layers
# Parts with a layout rule: (part, net, pin it must be next to), most critical first.
RULES = """
Q22 TERM_ON J3.1
C113 AUD_CAPP U46.2|C115 AUD_VNEG U46.5|C114 AUD_LDO U46.18|C120 AUD_3V3 U46.1|C121 AUD_3V3 U46.8|C122 AUD_3V3 U46.20
R163 AUD_L U46.6|R164 AUD_R U46.7|C116 AUD_LINE_L R163.2|C117 AUD_LINE_R R164.2
C13 +3V3 L1.2|C14 +3V3 L1.2|R19 BUCK_FB U5.5|R18 BUCK_FB U5.5|C12 BUCK_FB U5.5
C61 VLIM U32.4|C64 VBK U32.9|C63 VCAP U32.6|C65 VBK U32.10|C66 VBK U32.9|R94 HOLD_OSEL U32.1|R95 HOLD_VCHG U32.12|R96 HOLD_ICHG U32.11
C60 VSYS U31.1|R90 LIM_SET U31.5|R91 LIM_SET U31.5|R11 TPWR_LIM U4.5|C7 TPWR_SW U4.6
C130 USB_FUSED U50.1|R210 USB_FUSED_ILIM U50.5|C131 TPWR_FUSED U51.1|R211 TPWR_FUSED_ILIM U51.5|C132 +3V3 U52.14
C1 DRV_5V U2.7|C2 USB_5V U2.2|R7 PMUX_ILIM U2.10|C3 PMUX_SS U2.11|R4 PMUX_OV1 U2.5|R2 PMUX_PR1 U2.6|R6 PMUX_OV2 U2.4|C5 VSYS R10.2|C6 VSYS R10.2
C4 TPWR_IN U3.1|C18 +2V85 U6.2|C8 TERMPWR F4.2
C87 DRV_12V_IN U41.5|C91 DRV_5V_IN U42.5|R146 DUT12_EN_ILM U41.9|R151 DUT5_EN_ILM U42.9|C89 DUT12_EN_DVDT U41.7|C93 DUT5_EN_DVDT U42.7|C90 DUT12_EN_ITMR U41.10|C94 DUT5_EN_ITMR U42.10|R144 DUT12_PGTH U41.4|R150 DUT5_PGTH U42.4|C88 DUT_12V_SW U41.6|C92 DUT_5V_SW U42.6|C95 +3V3 U43.4
C21 XTAL_O Y1.3|C24 +1V1 U1.10|C25 +1V1 U1.32|C26 +1V1 U1.51|C28 VREG_AVDD U1.61|C27 +3V3 U1.64
C30 +3V3 U1.5|C31 +3V3 U1.15|C32 +3V3 U1.24|C33 +3V3 U1.29|C35 +3V3 U1.50|C36 +3V3 U1.60|C37 +3V3 U1.69|C38 +3V3 U1.76|C39 +3V3 U1.59|C40 +3V3 U9.8|C41 +3V3 U11.8|C23 +1V1 U10.5|C22 +3V3 U10.1|R33 CORE_FB U10.4|R32 CORE_FB U10.4|R34 CORE_FB U10.4
R29 USB_DM U1.66|R30 USB_DP U1.67|R39 QSPI_SS U9.1|R40 QSPI_SS U9.1|R36 PSRAM_CS U11.1|R27 USB_CC1 J22.A5|R28 USB_CC2 J22.B5|C42 RUN U1.35
C43 +3V3 U17.7|C44 +3V3 U17.18|C45 +3V3 U17.31|C46 +3V3 U17.42|C47 +3V3 U18.16|C48 +3V3 U19.14|C49 +3V3 U20.14
C50 +3V3 U21.14|C51 +3V3 U22.14|C52 +3V3 U23.14|C53 +3V3 U24.14|C54 +3V3 U25.14|C55 +2V85 U26.14|C56 +2V85 U27.14|C57 +2V85 U28.14|C58 +2V85 U29.14|C59 +2V85 U30.14
C75 VBK U35.1|C76 SD_VIO U35.5|R109 SD_VIO_FB U35.4|R108 SD_VIO_FB U35.4|C77 +3V3 U36.1|C79 SD_VIO U36.16|C78 +3V3 U37.1|C80 SD_VIO U37.16|R114 SD_CLK_B U36.11|C74 SD_VDD J30.4|C73 SD_VDD J30.4
C96 ETH_XI Y3.1|C97 ETH_XO Y3.3|R153 ETH_XI Y3.1|R154 ETH_EXRES U44.10|C98 ETH_TOCAP U44.20|C99 ETH_1V2 U44.22|C107 +3V3A U44.4|C108 +3V3A U44.8|C109 +3V3A U44.11|C110 +3V3A U44.15|C111 +3V3A U44.17|C112 +3V3A U44.21|C105 +3V3 U44.28
C100 ETH_TCT J60.4|C103 ETH_RCT J60.5
C127 VSYS U48.6|C126 VSYS U48.6|C118 VSYS U47.3|C119 AUD_3V3 U47.2|C123 AUD_3V3 U46.8|FB2 SPK_P U48.5|FB3 SPK_N U48.8
C81 +3V3 U38.24|C82 +3V3 U39.24|C83 RTC_OSCI Y2.1|C84 RTC_VDD U40.8|C85 +3V3 M1.14|C86 +3V3 M1.14|C19 +3V3 U7.8|C9 ADC_TERMPWR U7.4|C10 ADC_TERMV U7.5|C71 ADC_HOLDUP U7.6
C67 PFAIL_IN U33.3|C68 +3V3 U33.6|C69 RESERVE_IN U34.3|C70 +3V3 U34.6
"""
# Labels on the silkscreen: (text, x, y, alignment). The areas below are kept free for them.
LABELS = [*[(t, x, y - 1.6, 'C') for t, x, y in LEDS.values()],
          ('CD AUDIO', 19.6, 22.6, 'R'), ('ACT LED', 19.0, 134.8, 'C'), ('+', 22.6, 132.5, 'C'), ('SPEAKER', 15.1, 113.4, 'L'), ('RESET', 23.85, 141.1, 'C'),
          ('5V', 4.2, 15.15, 'C'), ('12V', 24.6, 15.15, 'C'),
          ('5V', 11.9, 34.5, 'C'), ('12V', 26.6, 34.5, 'C'),
          ('CR1220', 75.6, 99.4, 'L'),
          ('TERMPWR', 78.6, 55.0, 'L'), ('ON', 82.4, 58.87, 'L'), ('OFF', 82.4, 61.41, 'L'),
          ('TERMINATOR', 89.6, 55.0, 'L'), ('ON', 93.4, 58.87, 'L'), ('OFF', 93.4, 61.41, 'L'), ('open: AUTO', 93.4, 63.8, 'L'),
          ('DIRECT', 78.6, 65.75, 'L'), ('ON', 82.4, 69.57, 'L'), ('OFF', 82.4, 72.11, 'L'),
          ('SWD', 89.6, 65.75, 'L'), ('SWCLK', 93.4, 68.3, 'L'), ('GND', 93.4, 70.84, 'L'), ('SWDIO', 93.4, 73.38, 'L'),
          ('UART', 91.6, 76.4, 'L'), ('TX', 95.4, 79.0, 'L'), ('GND', 95.4, 81.54, 'L'),
          ('QWIIC', 81.4, 111.2, 'C'), ('BOOTSEL', 90.4, 111.2, 'C'),
          ('EXPANSION', 84.27, 76.4, 'C'),
          *[(t, 81.0, 79.0 + 2.54 * k, 'R') for k, t in enumerate(('3V3', 'SDA', 'IRQ', 'SP0', 'SP2', 'GND'))],
          *[(t, 87.5, 79.0 + 2.54 * k, 'L') for k, t in enumerate(('VSYS', 'SCL', 'TX', 'SP1', 'SP3', 'GND'))]]
# Exits of the high-current copper: above and below the eFuses, around the input selector and the main shunt.
KEEPOUT = [(x + a, y0, x + b, y1, 'F') for x in (12.0, 26.0) for a, y0, b, y1 in ((-1.1, 39.9, 1.1, 42.0), (-0.7, 45.0, 2.9, 49.0), (1.3, 42.0, 2.15, 45.0))]
# the LED labels and the label of the activity LED header
KEEPOUT += [(LED_X - 1.6, y - 2.5, LED_X + 2 * LED_PITCH + 1.5, y - 0.8, 'F') for y in (LED_Y, LED_Y - LED_BACK)]
KEEPOUT += [(15.9, 134.3, 22.1, 135.5, 'F')]
KEEPOUT += [(23.8, 84.9, 28.1, 87.8, 'F')]  # VBK to the buck input
KEEPOUT += [(29.6, 77.3, 32, 79.0, 'F'), (66.5, 54.7, 69.8, 56.4, 'F')]
KEEPOUT += [(37.2, 89.2, 44.8, 92.5, 'F')]
KEEPOUT += [(16.2, 56.9, 19.3, 60.4, 'F'), (18.5, 60.4, 19.3, 63.0, 'F'), (15.0, 63.6, 16.7, 67.0, 'F'), (22.2, 58.6, 24.2, 60.7, 'F'), (25.0, 63.0, 28.0, 65.3, 'F')]
# The crystal's lines to the processor, and the SD card lines leaving it.
KEEPOUT += [(48.9, 68.1, 50.6, 84.0, 'F'), (47.0, 82.0, 49.0, 84.6, 'F'), (49.0, 66.6, 50.3, 68.1, 'F')]
# TERMPWR leaving the SCSI connector.
KEEPOUT += [(61.4, 14.55, 65.0, 17.2, 'F')]
# The Ethernet pairs, and the ways out of the processor's lower pins.
KEEPOUT += [(64.6, 115.7, 67.9, 122.5, 'F'), (67.4, 119.6, 75.9, 122.3, 'F'), (73.1, 122.0, 74.1, 130.3, 'F'), (76.9, 119.0, 81.3, 120.9, 'F'), (80.5, 120.0, 81.3, 126.0, 'F'),
            (50.4, 76.7, 55.2, 77.7, 'F')]
# Corridor of the SD card bus between processor and level translators.
KEEPOUT += [(45.6, 84.0, 52.4, 97.0, 'F'), (43.0, 92.5, 53.4, 105.7, 'F'), (53.4, 100.65, 54.7, 105.7, 'F'), (5.9, 127.3, 27.1, 128.75, 'F'), (7.2, 132.6, 14.4, 134.3, 'F'), (14.9, 112.5, 21.6, 114.3, 'F'),
           (18.7, 140.3, 23.9, 141.9, 'F'), (77.8, 53.9, 101.0, 74.9, 'F'), (77.4, 74.9, 101.0, 93.6, 'F'), (74.5, 93.6, 101.0, 118.4, 'F'), (70.25, FRONT - 5, WIDTH, FRONT, 'FB')]  # RM2 antenna: no copper
KEEPOUT += [(x0, y - NOTCH[1] / 2 - 0.3, x0 + NOTCH[0] + 0.3, y + NOTCH[1] / 2 + 0.3, 'FB')
            for y in SIDE_HOLES for x0 in (0, WIDTH - NOTCH[0] - 0.3)]


def turn(x, y, a):
    c, s = round(math.cos(math.radians(a)), 6), round(math.sin(math.radians(a)), 6)
    return x * c + y * s, -x * s + y * c


def spin(b, a):
    p = [turn(x, y, a) for x in (b[0], b[2]) for y in (b[1], b[3])]
    return min(q[0] for q in p), min(q[1] for q in p), max(q[0] for q in p), max(q[1] for q in p)


def load(fp):
    lib, name = fp.split(':')
    node = parse(open(os.path.join(PRETTY if lib == 'scsi-spork' else os.path.join(KICAD, lib + '.pretty'),
                                   name + '.kicad_mod')).read())
    xs, ys = [], []
    for k in node[1:]:
        if isinstance(k, list) and k[0] in ('fp_line', 'fp_rect', 'fp_poly', 'fp_circle') and 'CrtYd' in child(k, 'layer')[1]:
            if k[0] == 'fp_circle':
                c, e = child(k, 'center'), child(k, 'end')
                r = math.hypot(float(e[1]) - float(c[1]), float(e[2]) - float(c[2]))
                xs += [float(c[1]) - r, float(c[1]) + r]
                ys += [float(c[2]) - r, float(c[2]) + r]
            for c in k[1:]:
                for q in ([c] if c[0] in ('start', 'end') else c[1:] if c[0] == 'pts' else []):
                    if k[0] != 'fp_circle':
                        xs.append(float(q[1]))
                        ys.append(float(q[2]))
    holes = []
    for p in children(node, 'pad'):
        if 'thru_hole' in p[2]:
            at, size = child(p, 'at'), child(p, 'size')
            r = max(float(size[1]), float(size[2])) / 2 + 0.2
            holes.append((float(at[1]) - r, float(at[2]) - r, float(at[1]) + r, float(at[2]) + r))
    return (min(xs), min(ys), max(xs), max(ys)) if xs else (-1, -1, 1, 1), holes


def hit(a, b):
    return a[0] < b[2] and b[0] < a[2] and a[1] < b[3] and b[1] < a[3]


class Board:
    def __init__(self, parts):
        self.parts = parts
        self.taken = {'F': [], 'B': []}
        for x0, y0, x1, y1, sides in KEEPOUT:
            for s in sides:
                self.taken[s].append((x0, y0, x1, y1, '-'))
        self.out = {}
        self.pads = {}  # net -> [(x, y, ref, pin)]

    def shape(self, ref, a):
        box, holes = load(self.parts[ref][0].footprint)
        if ref.startswith('TP') and ref[2:].isdigit():
            # a test point keeps the room for its label, the signal name in 0.8 mm text, on its right
            width = 0.75 * len(next(iter(self.parts[ref][0].nets.values()))) + 0.4
            return (box[0], min(box[1], -0.7), box[2] + width, max(box[3], 0.7)), holes
        return spin(BODY.get(ref, box), a), [spin(h, a) for h in holes]

    def pins(self, ref, x, y, a):
        part = self.parts[ref][0]
        for num, px, py in footprint_pads(part.footprint):
            net = part.nets.get(num)
            if net:
                dx, dy = turn(px, py, a)
                yield num, net, x + dx, y + dy

    def put(self, ref, x, y, a):
        b, holes = self.shape(ref, a)
        box = (x + b[0], y + b[1], x + b[2], y + b[3])
        for o in self.taken['F']:
            if hit(box, o) and {ref, o[4]} not in ({'J10', 'J11'},) and o[4] != '-':
                print(f'overlap: {ref} {[round(v, 1) for v in box]} {o[4]} {[round(v, 1) for v in o[:4]]}')
        self.taken['F'].append((*box, ref))
        for h in holes:
            self.taken['B'].append((x + h[0], y + h[1], x + h[2], y + h[3], ref))
        self.out[ref] = dict(x=round(x, 3), y=round(y, 3), rot=a, side='F', box=[round(v, 2) for v in box])
        for num, net, px, py in self.pins(ref, x, y, a):
            self.pads.setdefault(net, []).append((px, py, ref, num))

    def centre(self, ref, cx, cy, a):
        b, _ = self.shape(ref, a)
        return cx - (b[0] + b[2]) / 2, cy - (b[1] + b[3]) / 2

    def near(self, ref, targets, gap):
        """Free position with the least weighted distance. targets: [(own net, x, y, weight)]"""
        if ref in REVIEWED:
            return REVIEWED[ref]
        best = None
        cx = sum(t[1] * t[3] for t in targets) / sum(t[3] for t in targets)
        cy = sum(t[2] * t[3] for t in targets) / sum(t[3] for t in targets)
        for reach in (6, 12, 24, 48):
            local = [o for o in self.taken['F'] if hit((cx - reach - 12, cy - reach - 12, cx + reach + 12, cy + reach + 12), o)]
            for a in (0, 90, 180, 270):
                b, _ = self.shape(ref, a)
                own = {}
                for num, net, px, py in self.pins(ref, 0, 0, a):
                    own.setdefault(net, []).append((px, py))
                steps = int(reach / 0.25)
                for i in range(-steps, steps + 1):
                    x = round((cx + i * 0.25) * 4) / 4
                    if x + b[0] < 0.6 or x + b[2] > WIDTH - 0.6:
                        continue
                    for k in range(-steps, steps + 1):
                        y = round((cy + k * 0.25) * 4) / 4
                        if y + b[1] < PARTS_FROM or y + b[3] > FRONT - 0.6:
                            continue
                        cost = 0
                        for net, tx, ty, w in targets:
                            cost += w * min(abs(x + px - tx) + abs(y + py - ty) for px, py in own[net])
                            if best and cost >= best[0]:
                                break
                        if best and cost >= best[0]:
                            continue
                        box = (x + b[0] - gap, y + b[1] - gap, x + b[2] + gap, y + b[3] + gap)
                        if not any(hit(box, o) for o in local):
                            best = (cost, x, y, a)
            if best:
                return best[1:]
        raise RuntimeError(f'no room for {ref}')


_pads = {}


def footprint_pads(fp):
    if fp not in _pads:
        lib, name = fp.split(':')
        node = parse(open(os.path.join(PRETTY if lib == 'scsi-spork' else os.path.join(KICAD, lib + '.pretty'),
                                       name + '.kicad_mod')).read())
        _pads[fp] = [(p[1], float(child(p, 'at')[1]), float(child(p, 'at')[2])) for p in children(node, 'pad') if p[1]]
    return _pads[fp]


RAILS = {'GND', '+3V3', 'VSYS', 'VBK', '+2V85', '+1V1', '+3V3A', 'AUD_3V3', 'SD_VIO', 'TERMPWR'}


def wires(b, ref, x, y, a, others):
    """Length of the signal connections from a part to the nearest pads of the others."""
    total = 0
    for num, net, px, py in b.pins(ref, x, y, a):
        if net not in RAILS:
            near = [abs(px - q[0]) + abs(py - q[1]) for q in others.get(net, []) if q[2] != ref]
            total += min(near) if near else 0
    return total


def main():
    parts = {p.ref: (p, s.name) for s in design.pr.sheets for p in s.parts if not p.ref.startswith('#')}
    b = Board(parts)
    place = {r: (x, y, a) for r, (x, y, a) in FIXED.items()}
    for ref, (p, _) in parts.items():
        if p.value == '10F 2.7V':
            CENTRE[ref] = CELL
    for ref, (p, _) in parts.items():
        for n in p.nets.values():
            if n in LEDS and ref[0] == 'D':
                place[ref] = (*LEDS[n][1:], 0)
    rot = {r: 0 if c[2] is None else c[2] for r, c in CENTRE.items()}
    for _ in range(4):  # turn the chips so that their signals point at each other
        for ref, (cx, cy, a) in CENTRE.items():
            if a is not None:
                continue
            others = {}
            for r in list(CENTRE) + list(place):
                if r != ref:
                    xy = place[r] if r in place else (*b.centre(r, *CENTRE[r][:2], rot[r]), rot[r])
                    for num, net, px, py in b.pins(r, *xy):
                        others.setdefault(net, []).append((px, py, r, num))
            w0, h0 = (lambda q: (q[2] - q[0], q[3] - q[1]))(b.shape(ref, 0)[0])
            turns = (90, 270) if ref in BETWEEN else (0, 90, 180, 270)
            rot[ref] = min(turns, key=lambda t: wires(b, ref, *b.centre(ref, cx, cy, t), t, others))
    for ref, (x, y, a) in place.items():
        b.put(ref, x, y, a)
    for ref, (cx, cy, _) in CENTRE.items():
        b.put(ref, *b.centre(ref, cx, cy, rot[ref]), rot[ref])

    def pad(name):
        ref, num = name.split('.')
        return next((x, y) for n, net, x, y in b.pins(ref, b.out[ref]['x'], b.out[ref]['y'], b.out[ref]['rot']) if n == num)

    def ground(x, y, ref):
        own = [q for q in b.pads.get('GND', []) if q[2] == ref]
        return min(own, key=lambda q: abs(q[0] - x) + abs(q[1] - y))[:2] if own else None

    report = []
    for line in RULES.replace('\n', '|').split('|'):
        if not line.strip():
            continue
        ref, net, target = line.split()
        part = parts[ref][0]
        assert net in part.nets.values(), (ref, net, part.nets)
        x, y = pad(target)
        targets = [(net, x, y, 3)]
        other = next((n for n in part.nets.values() if n and n != net), None)
        if other == 'GND':
            g = ground(x, y, target.split('.')[0])
            if g:
                targets.append(('GND', *g, 1))
        elif other and other not in RAILS and b.pads.get(other):
            q = min(b.pads[other], key=lambda q: abs(q[0] - x) + abs(q[1] - y))
            targets.append((other, q[0], q[1], 1.5 if ref == 'C113' else 0.5))
        b.put(ref, *b.near(ref, targets, 0.02))
        mine = min(math.hypot(px - x, py - y) for n, nn, px, py in b.pins(ref, *(b.out[ref][k] for k in ('x', 'y', 'rot'))) if nn == net)
        report.append((ref, part.value, net, target, round(mine, 1)))
    # everything else: next to the parts it connects to, the best connected first
    rest = [r for r in parts if r not in b.out and r != 'TP50']
    while rest:
        def known(r):
            return sum(1 for n in set(parts[r][0].nets.values()) if n and n not in RAILS and b.pads.get(n))
        ref = max(rest, key=lambda r: (known(r), r[0] != 'T'))
        rest.remove(ref)
        nets = [n for n in dict.fromkeys(parts[ref][0].nets.values()) if n]
        targets = []
        signal = [n for n in nets if n not in RAILS and b.pads.get(n)]
        sheet = [(o['x'], o['y']) for r, o in b.out.items() if parts[r][1] == parts[ref][1] and r[0] == 'U']
        sheet = sheet or [(o['x'], o['y']) for r, o in b.out.items() if parts[r][1] == parts[ref][1]]
        mx, my = sum(q[0] for q in sheet) / len(sheet), sum(q[1] for q in sheet) / len(sheet)
        for n in signal:
            same = [q for q in b.pads[n] if parts[q[2]][1] == parts[ref][1]] or b.pads[n]
            last = targets[0][1:3] if targets else (mx, my)
            q = min(same, key=lambda q: abs(q[0] - last[0]) + abs(q[1] - last[1]))
            targets.append((n, q[0], q[1], 1))
        if not targets:
            n = next(n for n in nets)
            q = min((q for q in b.pads.get(n, [(mx, my)])), key=lambda q: abs(q[0] - mx) + abs(q[1] - my))
            targets.append((n, q[0], q[1], 1))
        b.put(ref, *b.near(ref, targets, 0.3 if ref[0] == 'T' else 0.12))
    # the ground loop for a probe's ground clip: in the middle of the test points
    tps = [o for r, o in b.out.items() if r.startswith('TP') and r[2:].isdigit()]
    if 'TP50' in parts and 'TP50' not in b.out and tps:
        cx, cy = sum(o['x'] for o in tps) / len(tps), sum(o['y'] for o in tps) / len(tps)
        b.put('TP50', *b.near('TP50', [('GND', cx, cy, 1)], 0.5))
    print(len(b.out), 'placed,', round(sum((q[2] - q[0]) * (q[3] - q[1]) for q in b.taken['F'] if q[4] != '-') / WIDTH / (FRONT - REAR) * 100), '% occupied')
    far = sorted(report, key=lambda r: -r[4])
    print('rules:', len(report), ' median', sorted(r[4] for r in report)[len(report) // 2], 'mm; farthest:', far[:22])
    info = {r: dict(b.out[r], footprint=p.footprint, value=p.value, dnp=p.dnp, hand=getattr(p, 'hand', False), sheet=s,
                    nets={k: v for k, v in p.nets.items() if v}) for r, (p, s) in parts.items()}
    json.dump(dict(name=NAME, rev=REV, frame=FRAME, layers=LAYERS, width=WIDTH, rear=REAR, front=FRONT, notch=NOTCH, side_holes=SIDE_HOLES, labels=LABELS, parts=info, rules=report),
              open(os.path.join(os.environ.get('TMPDIR', '/tmp'), 'placement.json'), 'w'), indent=1)


if __name__ == '__main__':
    main()
