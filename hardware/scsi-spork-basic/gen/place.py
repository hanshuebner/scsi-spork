#!/usr/bin/env python3
"""Placement of the Basic board: positions and rules for the engine in ../../scsi-spork/gen/placement.py.

Coordinates in mm, seen from above: X from the left edge, Y from the rear edge with the connectors' mating faces.
The bus interface has the X positions of Luxus, the surroundings of the processor are those of Luxus 13 mm further to the rear.
"""
import design
import placement as P

P.NAME, P.FRAME = design.NAME, False
P.WIDTH, P.REAR, P.FRONT = 100.0, 0.0, 100.0
P.SIDE_HOLES = ()
HOLES = [(x, y) for y in (41.28, 85.73) for x in (2.375, 97.625)]  # SFF-8301, middle of the board = middle of the drive

# Keep the reviewed positions during the small-part pass so its ordering stays stable.
P.REVIEWED = {
    'C2': (62.5, 81.25, 0),
    'C59': (57, 74.25, 0),
    'C60': (64.25, 66.75, 0),
    'R1': (58.25, 62.75, 90),
    'R210': (53.75, 74.5, -90),
}

P.FIXED = {
    'J1': (32.72, 13.28, 90), 'J10': (14.0, 16.64, 180),
    **{f'H{k + 1}': (*h, 0) for k, h in enumerate(HOLES)},
    # front edge: LEDs, reset, SD card, USB, radio
    'SW2': (15.3, P.FRONT - 1.9, 0), 'J30': (36.0, P.FRONT - 5.5, 0), 'J22': (60.0, P.FRONT - 3.2, 0), 'M1': (84.0, P.FRONT - 8.25, 180),
    # jumpers and headers: TERMPWR next to its parts, the others on the right
    'TP50': (66.25, 43.75, 0),  # ground loop among the test points, clear of the early USB and SD lines
    'JP1': (8.0, 49.0, 0), 'J3': (81.0, 47.6, 0), 'J20': (91.0, 50.5, 0), 'J21': (91.0, 61.5, 0), 'JP2': (81.0, 58.0, 0),
    'J23': (12.0, 80.0, 90),
}
P.BODY = {'M1': (-8, -8.3, 8, 9), 'J30': (-15.75, -25.3, 15.8, 5.5), **{f'H{k}': (-4.2, -4.2, 4.2, 4.2) for k in range(1, 5)}}
# One row at the front edge, at the pitch of Luxus: power, status, activity. Anode net: (label, x, y).
P.LED_X, P.LED_Y, P.LED_PITCH = 2.1, P.FRONT - 1.5, 4.3
P.LEDS = {n: (t, P.LED_X + k * P.LED_PITCH, P.LED_Y) for k, (n, t) in enumerate((('LED_PWR_A', 'PWR'), ('LED_STATUS_A', 'STAT'), ('LED_ACT_A', 'ACT')))}
P.BETWEEN = {f'U{k}' for k in range(14, 28)}
P.CENTRE = {
    # bus: ESD at the connector, terminators and arbitration drivers, then drivers and receivers
    'U9': (36.5, 17.4, None), 'U10': (46.7, 17.4, None), 'U11': (74.5, 17.4, None), 'U12': (84.6, 17.4, None), 'U13': (93.2, 17.4, None),
    'U23': (36.5, 27.0, None), 'U24': (46.7, 27.0, None), 'U16': (55.0, 27.0, None), 'U17': (62.6, 27.0, None), 'U25': (74.5, 27.0, None),
    'U26': (84.6, 27.0, None), 'U27': (92.2, 27.0, None),
    'U14': (43.5, 37.0, None), 'U15': (56.8, 37.0, None), 'U22': (64.4, 37.0, None), 'U19': (71.2, 37.0, None), 'U20': (78.0, 37.0, None),
    'U21': (84.4, 37.0, None), 'U18': (90.5, 37.0, None),
    # processor
    'U1': (56.0, 56.0, 270), 'U6': (70.4, 52.6, None), 'U8': (70.2, 61.4, None), 'Y1': (45.2, 56.2, None), 'R10': (48.4, 57.2, 180), 'C15': (48.2, 54.9, 90),
    'C29': (52.05, 62.6, 270), 'U7': (44.6, 62.6, None),
    # beside the processor as on Luxus
    'C22': (62.25, 57.25, 90), 'C32': (63.25, 57.0, 270), 'R8': (63.5, 60.5, 90), 'R9': (62.0, 63.25, 90), 'R14': (65.0, 59.25, 270), 'C33': (62.25, 54.25, 270),
    # power: the inputs and TERMPWR on the left, the 3.3 V converter towards the processor
    'F1': (10.3, 19.8, 270), 'D1': (18.0, 22.0, 0), 'D2': (10.3, 27.8, 90), 'D3': (5.0, 27.8, 90),
    'U4': (24.4, 37.0, 0), 'D5': (22.5, 45.4, 270), 'U3': (28.8, 47.5, 180), 'L1': (34.4, 47.2, 0),
    'D6': (14.5, 45.5, 0), 'F3': (16.6, 51.5, 0), 'D7': (14.5, 57.6, 0), 'U2': (20.6, 58.8, None),
    'C3': (13.9, 30.6, 0), 'C4': (26.0, 41.7, 0), 'C5': (21.5, 54.6, 270), 'C10': (37.8, 50.6, 270), 'C11': (37.8, 43.8, 90),
    # USB
    'U50': (55.0, 71.8, 180), 'U52': (61, 70, 0),
    'F2': (56.2, 78.4, 90), 'D4': (63.6, 78.4, 0), 'U5': (60.0, 87.6, None),
    'SW1': (91.0, 76.0, 0), 'J42': (80.6, 76.6, 0),
    # external activity LED
    'Q20': (8.0, 75.2, 0), 'Q21': (13.0, 75.2, 0), 'R200': (8.0, 72.4, 0), 'R201': (18.4, 77.0, 90),
}
P.RULES = """
Q22 TERM_ON J3.1
C8 VSYS U3.4|R4 BUCK_FB U3.5|R3 BUCK_FB U3.5|C9 BUCK_FB U3.5
C59 USB_FUSED U50.1|R210 USB_FUSED_ILIM U50.5|C60 +3V3 U52.14
C12 VSYS U4.3|C13 +2V85 U4.2|C14 +2V85 U4.2|C1 DRV_5V D1.1|C2 USB_5V U50.6|C7 TPWR_IN U2.1
C16 XTAL_O Y1.3|C19 +1V1 U1.10|C20 +1V1 U1.32|C21 +1V1 U1.51|C23 VREG_AVDD U1.61
C25 +3V3 U1.5|C26 +3V3 U1.15|C27 +3V3 U1.24|C28 +3V3 U1.29|C30 +3V3 U1.50|C31 +3V3 U1.60|C34 +3V3 U1.59|C35 +3V3 U6.8|C36 +3V3 U8.8
C18 +1V1 U7.5|C17 +3V3 U7.1|R12 CORE_FB U7.4|R11 CORE_FB U7.4|R13 CORE_FB U7.4
R18 QSPI_SS U6.1|R19 QSPI_SS U6.1|R15 PSRAM_CS U8.1|R6 USB_CC1 J22.A5|R7 USB_CC2 J22.B5|C37 RUN U1.35|R45 SD_CLK U1.26
C38 +3V3 U14.7|C39 +3V3 U14.18|C40 +3V3 U14.31|C41 +3V3 U14.42|C42 +3V3 U15.16|C43 +3V3 U16.14|C44 +3V3 U17.14
C45 +3V3 U18.14|C46 +3V3 U19.14|C47 +3V3 U20.14|C48 +3V3 U21.14|C49 +3V3 U22.14
C51 +3V3 J30.4|C50 +3V3 J30.4|C52 +3V3 M1.14|C53 +3V3 M1.14
C54 +2V85 U23.14|C55 +2V85 U24.14|C56 +2V85 U25.14|C57 +2V85 U26.14|C58 +2V85 U27.14
"""
P.LABELS = [*[(t, x, y - 1.6, 'C') for t, x, y in P.LEDS.values()],
            ('RESET', 15.3, 95.1, 'C'), ('5V', 6.38, 15.4, 'C'), ('TERMINATOR', 79.4, 45.0, 'L'), ('ON', 83.2, 48.87, 'L'), ('OFF', 83.2, 51.41, 'L'),
            ('TERMPWR', 3.0, 46.4, 'L'), ('OUT', 10.2, 50.27, 'L'), ('IN', 10.2, 52.81, 'L'),
            ('DIRECT', 79.4, 55.4, 'L'), ('SWD', 89.4, 47.9, 'L'), ('UART', 89.4, 58.9, 'L'),
            ('QWIIC', 80.6, 73.0, 'C'), ('ACT LED', 13.27, 82.6, 'C'), ('+', 9.8, 80.0, 'C'), ('BOOTSEL', 91.0, 72.3, 'C')]
P.KEEPOUT = [
    (61.4, 14.55, 65.0, 17.2, 'F'),  # TERMPWR leaving J1
    (29.2, 34.4, 32.0, 39.6, 'F'),  # the vias of the terminator supply
    (48.9, 55.1, 50.6, 63.5, 'F'), (49.0, 53.6, 50.3, 55.1, 'F'),  # the lines of the crystal, the SD card lines beside the processor
    (50.4, 63.7, 55.2, 64.7, 'F'),  # ways out of the lower pins
    (68.0, P.FRONT - 5, P.WIDTH, P.FRONT, 'FB'),  # antenna
    (0.3, P.LED_Y - 2.5, P.LED_X + 2 * P.LED_PITCH + 1.5, P.LED_Y - 0.8, 'F'), (12.8, 94.5, 17.8, 96.1, 'F'), (2.6, 45.7, 10.0, 47.1, 'F'), (24.2, 46.4, 26.5, 49.2, 'F'), (38.7, 45.2, 41.2, 49.2, 'F'), (9.8, 49.3, 13.0, 53.6, 'F'),
    (79.0, 44.0, 96.0, 66.5, 'F'), (78.0, 72.0, 96.0, 80.0, 'F'),
]

if __name__ == '__main__':
    P.main()
