#!/usr/bin/env python3
"""Placement of the Basic board: positions and rules for the engine in ../../scsi-spork/gen/placement.py.

Coordinates in mm, seen from above: X from the left edge, Y from the rear edge with the connectors' mating faces.
The processor's surroundings are those of Luxus 13 mm further to the rear. The bus chips stand in two rows
between the SCSI connector and the processor, each below the connector contacts of its lines.
"""
import design
import placement as P

P.NAME, P.REV, P.FRAME, P.LAYERS = design.NAME, design.REV, False, 2
P.WIDTH, P.REAR, P.FRONT = 100.0, 0.0, 100.0
P.SIDE_HOLES = ()
HOLES = [(x, y) for y in (41.28, 85.73) for x in (2.375, 97.625)]  # SFF-8301, middle of the board = middle of the drive

P.REVIEWED = {}

P.FIXED = {
    'J1': (32.72, 13.28, 90), 'J10': (14.0, 16.64, 180),
    **{f'H{k + 1}': (*h, 0) for k, h in enumerate(HOLES)},
    # front edge: LEDs, reset, SD card, USB, radio
    'J30': (36.0, P.FRONT - 5.5, 0), 'J22': (60.0, P.FRONT - 3.2, 0), 'M1': (84.0, P.FRONT - 8.25, 180),
    # jumpers and headers: TERMPWR next to its parts, the others on the right
    'JP1': (8.0, 49.0, 0), 'J3': (81.0, 47.6, 0), 'J20': (91.0, 50.5, 0), 'J21': (91.0, 61.5, 0), 'JP2': (81.0, 58.0, 0),
    'J23': (12.0, 80.0, 90),
    'C21': (59.75, 65.5, -90),  # +3V3 bulk below the processor
}
P.BODY = {'M1': (-8, -8.3, 8, 9), 'J30': (-15.75, -25.3, 15.8, 5.5), **{f'H{k}': (-4.2, -4.2, 4.2, 4.2) for k in range(1, 5)}}
# One row at the front edge, at the pitch of Luxus: power, status, activity. Anode net: (label, x, y).
P.LED_X, P.LED_Y, P.LED_PITCH = 2.1, P.FRONT - 1.5, 4.3
P.LEDS = {n: (t, P.LED_X + k * P.LED_PITCH, P.LED_Y) for k, (n, t) in enumerate((('LED_PWR_A', 'PWR'), ('LED_STATUS_A', 'STAT'), ('LED_ACT_A', 'ACT')))}
P.BETWEEN = {f'U{k}' for k in range(7, 19)}
ROW1, ROW2 = 23.0, 34.0
P.CENTRE = {
    # bus, first row: terminators under the contacts of their lines, the arbitration drivers between data and control
    'U14': (36.5, ROW1, None), 'U15': (46.7, ROW1, None), 'U9': (55.0, ROW1, None), 'U10': (62.6, ROW1, None),
    'U16': (74.5, ROW1, None), 'U17': (84.6, ROW1, None), 'U18': (92.2, ROW1, None),
    # second row: data transceiver and decoder, BSY/SEL/RST drivers and receivers, role transceiver
    'U7': (43.6, ROW2, None), 'U8': (56.8, ROW2, None), 'U12': (64.3, ROW2, None), 'U13': (71.1, ROW2, None), 'U11': (84.5, ROW2, None),
    # processor
    'U1': (56.0, 56.0, 270), 'U4': (70.4, 52.6, None), 'U6': (70.2, 61.4, None), 'Y1': (45.2, 56.2, None), 'R6': (48.4, 57.2, 180), 'C12': (48.2, 54.9, 90),
    'C26': (52.05, 62.6, 270), 'U5': (44.6, 62.6, None), 'C18': (55.75, 62.25, 0),
    # top edge: each supply pin's capacitor in line with it, far enough out for the bus lines to fan out between them
    'C22': (58.2, 48.2, 90), 'C16': (56.2, 48.2, 90), 'C23': (54.2, 48.2, 90),
    # beside the processor as on Luxus
    'C19': (62.25, 57.25, 90), 'C29': (63.25, 57.0, 270), 'R4': (63.5, 60.5, 90), 'R5': (62.0, 63.25, 90), 'R10': (65.0, 59.25, 270), 'C30': (62.25, 54.25, 270),
    # power: drive power (D1, D3 to TERMPWR) and TERMPWR on the left, the regulators towards the bus and the processor
    'D1': (10.3, 27.8, 90), 'D3': (5.0, 27.8, 90), 'U3': (24.4, ROW2, 0), 'D2': (22.5, 45.4, 270), 'U2': (29.0, 46.5, 0),
    'F1': (16.6, 51.5, 0), 'D4': (16.6, 57.6, 0),
    'SW1': (91.0, 76.0, 0), 'J42': (80.6, 76.6, 0), 'SW2': (16.5, 96.0, 0),
    # external activity LED
    'Q20': (8.0, 75.2, 0), 'Q21': (13.0, 75.2, 0), 'R200': (8.0, 72.4, 0), 'R201': (18.4, 77.0, 90),
}
P.RULES = """
Q22 TERM_ON J3.1
C6 VSYS U2.3|C7 +3V3 U2.2|C8 +3V3 U2.2|C9 VSYS U3.3|C10 +2V85 U3.2|C11 +2V85 U3.2
C1 DRV_5V D1.2|C2 USB_VBUS D2.2|C3 VSYS D1.1|C4 VSYS D2.1|C5 TERMPWR F1.2
C13 XTAL_O Y1.3|C17 +1V1 U1.32|C20 VREG_AVDD U1.61
C24 +3V3 U1.24|C25 +3V3 U1.29|C27 +3V3 U1.50|C28 +3V3 U1.60|C31 +3V3 U1.59|C32 +3V3 U4.8|C33 +3V3 U6.8
C15 +1V1 U5.5|C14 +3V3 U5.1|R8 CORE_FB U5.4|R7 CORE_FB U5.4|R9 CORE_FB U5.4
R14 QSPI_SS U4.1|R15 QSPI_SS U4.1|R11 PSRAM_CS U6.1|R2 USB_CC1 J22.A5|R3 USB_CC2 J22.B5|C34 RUN U1.35|R41 SD_CLK U1.26
C35 +3V3 U7.7|C36 +3V3 U7.18|C37 +3V3 U7.31|C38 +3V3 U7.42|C39 +3V3 U8.16|C40 +3V3 U9.14|C41 +3V3 U10.14
C42 +3V3 U11.7|C43 +3V3 U11.18|C44 +3V3 U11.31|C45 +3V3 U11.42|C46 +3V3 U12.14|C47 +3V3 U13.14
C49 +3V3 J30.4|C48 +3V3 J30.4|C50 +3V3 M1.14|C51 +3V3 M1.14
C52 +2V85 U14.14|C53 +2V85 U15.14|C54 +2V85 U16.14|C55 +2V85 U17.14|C56 +2V85 U18.14
"""
P.LABELS = [*[(t, x, y - 1.6, 'C') for t, x, y in P.LEDS.values()],
            ('RESET', 16.5, 92.4, 'C'), ('5V', 6.38, 15.4, 'C'), ('TERMINATOR', 79.4, 45.0, 'L'), ('ON', 83.2, 48.87, 'L'), ('OFF', 83.2, 51.41, 'L'),
            ('TERMPWR', 3.0, 46.4, 'L'), ('OUT', 10.2, 50.27, 'L'), ('IN', 10.2, 52.81, 'L'),
            ('DIRECT', 79.4, 55.4, 'L'), ('SWD', 89.4, 47.9, 'L'), ('UART', 89.4, 58.9, 'L'),
            ('QWIIC', 80.6, 73.0, 'C'), ('ACT LED', 13.27, 82.6, 'C'), ('+', 9.8, 80.0, 'C'), ('BOOTSEL', 91.0, 72.3, 'C')]
P.KEEPOUT = [
    (61.4, 14.55, 65.0, 17.2, 'F'),  # TERMPWR leaving J1
    (48.9, 55.1, 50.6, 63.5, 'F'), (49.0, 53.6, 50.3, 55.1, 'F'),  # the lines of the crystal, the SD card lines beside the processor
    (50.4, 63.7, 55.2, 64.7, 'F'),  # ways out of the lower pins
    (68.0, P.FRONT - 5, P.WIDTH, P.FRONT, 'FB'),  # antenna
    (0.3, P.LED_Y - 2.5, P.LED_X + 2 * P.LED_PITCH + 1.5, P.LED_Y - 0.8, 'F'), (14.0, 91.7, 19.0, 93.1, 'F'), (2.6, 45.7, 10.0, 47.1, 'F'), (9.8, 49.3, 13.0, 53.6, 'F'),
    (79.0, 44.0, 96.0, 66.5, 'F'), (78.0, 72.0, 96.0, 80.0, 'F'),
]

if __name__ == '__main__':
    P.main()
