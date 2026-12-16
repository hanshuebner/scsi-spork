#!/usr/bin/env python3
"""scsi-spork Basic schematic, rev A: the low-cost board.

Run `./regen.sh` to regenerate the KiCad schematic in the parent directory.
Requirements: docs/hardware/basic-board-requirements.md (HWB-n), which refers to the HW-n of Luxus.
The MCU, SCSI and WiFi drawings are those of the Luxus board (../../scsi-spork/gen).
"""
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.append(os.path.join(HERE, '..', '..', 'scsi-spork', 'gen'))

import mcu  # noqa: E402
import parts  # noqa: E402
import sch  # noqa: E402
import scsi  # noqa: E402
from draw import Drawing  # noqa: E402
from parts import LED, C, R, ref  # noqa: E402
from peripherals import flag, hang, wifi  # noqa: E402
from sch import Part  # noqa: E402

NAME = 'scsi-spork-basic'
sch.PROJECT = NAME
parts._counters['U'] = 1  # U1 is the RP2350B
sch.POWER_NETS.update({'GND': 'gnd', '+3V3': 'up', '+1V1': 'up', 'VSYS': 'up', '+2V85': 'up', 'TERMPWR': 'up'})

# The bus, the SD card, I2C, the radio and the PSRAM are on the same GPIOs as on Luxus. 45 and 46 are ADC inputs.
GPIO = {**mcu.GPIO, 31: 'SD_CD_N', 33: 'SD_WP', 34: 'ARB_A0', 35: 'ARB_A1', 36: 'ARB_A2', 37: 'LED_STATUS_N', 43: 'WL_ON',
        44: 'LED_ACT_N', 45: 'TPWR_SENSE', 46: 'ACSI_ID_N'}

pr = sch.Project(NAME, 'A', '2026-12-16', 'scsi-spork project, CERN-OHL-S v2',
                 comments=['Bus interface after BlueSCSI v2 Desktop, Tech by Androda',
                           'MCU circuit after the Raspberry Pi Pico 2 W and the RP2350 minimal design (Raspberry Pi Ltd).',
                           'Requirements: docs/hardware/basic-board-requirements.md. Notes: hardware/scsi-spork-basic/README.md.'])


def header(name, n, value, pins, **kw):
    lcsc, mpn = {2: ('', 'PinHeader 1x2, 2.54 mm'), 3: ('C2937625', 'PZ254V-11-03P')}[n]
    return Part(name, f'Connector_Generic:Conn_01x{n:02}', value, pins,
                f'Connector_PinHeader_2.54mm:PinHeader_1x{n:02}_P2.54mm_Vertical', lcsc, mpn, **kw)


def fuse(a, b):
    return Part(ref('F'), 'Device:Polyfuse', '2A', {1: a, 2: b}, 'scsi-spork:Fuse_1812_4532Metric', 'C18198340', '1812L200/16GR')


def clamp(net):
    return Part(ref('D'), 'Diode:SMAJ5.0A', 'SMAJ5.0A', {1: net, 2: 'GND'}, 'Diode_SMD:D_SMA', 'C19077523', 'SMAJ5.0A')


def schottky(a, k):
    return Part(ref('D'), 'Device:D_Schottky', 'SS34', {'A': a, 'K': k}, 'Diode_SMD:D_SMA', 'C8678', 'SS34')


# ---------------------------------------------------------------------------
def power():
    d = Drawing(pr.sheet('power', 'Power', 'A3'))

    d.block('Drive power and USB (HWB-40)', 7, 8, 98, 42)
    d.add(Part('J10', 'Connector_Generic:Conn_01x04', 'Drive power', {1: 'DRV_5V_IN', 2: 'GND', 3: 'GND', 4: None},
               'scsi-spork:BergFloppy_RightAngle', 'C590635', '171826-4', note='3.5" floppy style, 2 A per contact; 12 V is unused'))
    d.put('J10', 11, 15, mirror=True, fields=(-1, -3.2))
    d.wire((13, 15), (15, 15), (15, 16), (13, 16))
    d.power('GND', (15, 16), 'R')
    for y, src, net in ((14, 'DRV_5V_IN', 'DRV_5V'), (29, 'USB_VBUS', 'USB_5V')):
        f, z = d.add(fuse(src, net), clamp(net))
        d.put(f, 22, y, 90)
        if src == 'USB_VBUS':
            d.wire((17, y), f.ref + '.1')
            d.label(src, (17, y), 'L', 'input')
        else:
            d.wire('J10.1', f.ref + '.1')
            d.label(src, (17, y), 'U')
        d.put(z, 27, y + 1.5, 270)
        d.gnd((27, y + 3))
        hang(d, C('10u/25V', net), 34, y)
        d.put(d.add(flag(net)), 37, y)
        d.label(net, (39, y), 'U')
        main, bus = d.add(schottky(net, 'VSYS'), schottky(net, 'TPWR_D'))
        d.put(main, 50, y, 180)
        d.wire(f.ref + '.2', main.ref + '.A')
        d.put(bus, 50, y + 6, 180)
        d.wire((44, y), (44, y + 6), bus.ref + '.A')
        d.label('TPWR_D', bus.ref + '.K')
        d.wire(main.ref + '.K', (66, y))
    d.wire((66, 14), (66, 29))
    d.wire((66, 14), (90, 14))
    hang(d, C('22u', 'VSYS'), 74, 14)
    hang(d, C('22u', 'VSYS'), 80, 14)
    d.power('VSYS', (90, 14))
    d.text('The higher input feeds VSYS; no input feeds another.', 69, 24)
    d.text('SS34: 0.4 V at 0.5 A. TERMPWR from its own diodes: only one drop.', 46, 39.5)

    d.block('TERMPWR: supply to the bus or supply of the board (HWB-11, HWB-40)', 7, 44, 98, 74)
    jp = d.add(header('JP1', 3, 'TERMPWR OUT/IN', {1: 'TPWR_D', 2: 'TPWR_J', 3: 'TPWR_IN'},
                      note='1-2: the board supplies TERMPWR (default). 2-3: TERMPWR supplies the board. Open: neither'))
    d.put(jp, 20, 52, mirror=True, fields=(-1.0, -3.4))
    d.wire('JP1.1', (25, None), (None, 48), (30, 48))
    d.label('TPWR_D', (30, 48))
    f = d.add(fuse('TPWR_J', 'TERMPWR'))
    d.put(f, 33, 52, 90)
    d.wire('JP1.2', f.ref + '.1')
    d.label('TPWR_J', (26, 52))
    d.wire(f.ref + '.2', (56, 52))
    hang(d, C('10u/25V', 'TERMPWR', note='SCSI-2 5.4.3: at least 2.2 uF'), 39, 52)
    d.put(d.add(flag('TERMPWR')), 44, 52)
    d.power('TERMPWR', (48, 52))
    rt, rb = d.add(R('20k', 'TERMPWR', 'TPWR_SENSE'), R('10k', 'TPWR_SENSE', 'GND'))
    d.put(rt, 56, 53.5)
    d.put(rb, 56, 56.5)
    d.gnd((56, 58))
    d.wire((56, 55), (66, 55))
    hang(d, C('100n', 'TPWR_SENSE'), 61, 55)
    d.label('TPWR_SENSE', (66, 55), 'R', 'output')
    d.text('TERMPWR / 3, to an ADC input of U1.', 70, 57.5)
    d.wire('JP1.3', (23, None), (None, 64), (53, 64))
    z = d.add(clamp('TPWR_IN'))
    d.put(z, 31, 65.5, 270)
    d.gnd((31, 67))
    hang(d, C('1u/25V', 'TPWR_IN'), 38, 64)
    d.put(d.add(flag('TPWR_IN')), 42, 64)
    d.label('TPWR_IN', (44, 64), 'U')
    u = d.add(Part(ref('U'), 'Power_Management:LM66100DCK', 'LM66100DCKR',
                   {'VIN': 'TPWR_IN', 'VOUT': 'VSYS', '~{CE}': 'VSYS', 'ST': None, 'GND': 'GND', 'NC': None},
                   'Package_TO_SOT_SMD:SOT-363_SC-70-6', 'C2869734', 'LM66100DCKR', note='Ideal diode, CE at VOUT'))
    d.put(u, 58, 65, fields='above')
    d.wire((53, 64), u.ref + '.VIN')
    d.power('VSYS', u.ref + '.~{CE}', 'L')
    d.gnd(u.ref + '.GND')
    d.wire(u.ref + '.VOUT', (68, None))
    d.power('VSYS', (68, 64))
    d.text('JP1 1-2: supply to the bus (default).', 72, 66)
    d.text('JP1 2-3: the bus supplies the board; more than', 72, 67.2)
    d.text('the 1 mA of SCSI-2 5.4.3, so only where the host allows it.', 72, 68.4)

    d.block('3.3 V, 2 A buck (HW-52)', 100, 8, 158, 27)
    u = d.add(Part(ref('U'), 'Regulator_Switching:TLV62569DBV', 'TLV62569DBVR',
                   {'VIN': 'VSYS', 'EN': 'VSYS', 'SW': 'BUCK_SW', 'FB': 'BUCK_FB', 'GND': 'GND'},
                   'Package_TO_SOT_SMD:SOT-23-5', 'C141836', 'TLV62569DBVR'))
    d.put(u, 113, 16, fields='above')
    d.wire((104, 15), u.ref + '.VIN')
    d.power('VSYS', (104, 15))
    hang(d, C('10u/25V', 'VSYS'), 104, 15)
    d.wire(u.ref + '.EN', (109, None), (None, 15))
    d.gnd(u.ref + '.GND')
    ind = d.add(Part(ref('L'), 'Device:L', '2.2u', {1: 'BUCK_SW', 2: '+3V3'}, 'Inductor_SMD:L_Changjiang_FNR4030S', 'C167869',
                     'FNR4030S2R2MT'))
    d.put(ind, 121.5, 15, 90)
    d.wire(u.ref + '.SW', ind.ref + '.1')
    d.label('BUCK_SW', (116, 15))
    d.wire(ind.ref + '.2', (152, 15))
    cf, rt, rb = d.add(C('22p', '+3V3', 'BUCK_FB'), R('100k', '+3V3', 'BUCK_FB'), R('22k', 'BUCK_FB', 'GND'))
    d.put(cf, 125, 16.5)
    d.put(rt, 130, 16.5)
    d.wire(u.ref + '.FB', (117.5, None), (None, 18), (130, None))
    d.label('BUCK_FB', (118, 18))
    d.put(rb, 130, 19.5)
    d.gnd((130, 21))
    hang(d, C('22u', '+3V3'), 135, 15)
    hang(d, C('22u', '+3V3'), 140, 15)
    d.put(d.add(flag('+3V3')), 144, 15)
    d.power('+3V3', (147, 15))
    r, led = d.add(R('1k', '+3V3', 'LED_PWR_A'), LED('yellow', 'LED_PWR_A'))
    d.put(r, 152, 16.5)
    d.put(led, 152, 20.5, 90)
    d.wire(r.ref + '.2', led.ref + '.A')
    d.gnd((152, 22))
    d.label('LED_PWR_A', (152, 18.5), 'L')
    d.text('0.6 V x (1 + 100k / 22k) = 3.33 V', 112, 25.5)

    d.block('2.85 V for the terminators (HWB-10)', 100, 29, 158, 44)
    u = d.add(Part(ref('U'), 'Regulator_Linear:AMS1117-2.85', 'AMS1117-2.85', {'VI': 'VSYS', 'VO': '+2V85', 'GND': 'GND'},
                   'Package_TO_SOT_SMD:SOT-223-3_TabPin2', 'C14791', 'AMS1117-2.85', note='Terminator supply'))
    d.put(u, 113, 35, fields='above')
    d.wire((104, 35), u.ref + '.VI')
    d.power('VSYS', (104, 35))
    hang(d, C('22u', 'VSYS'), 104, 35)
    d.gnd(u.ref + '.GND')
    d.wire(u.ref + '.VO', (135, 35))
    hang(d, C('22u', '+2V85'), 122, 35)
    hang(d, C('22u', '+2V85'), 128, 35)
    d.power('+2V85', (135, 35))
    d.text('18 lines x 21 mA = 0.38 A with every line asserted: about 0.7 W.', 102, 43.3)

    d.put(d.add(flag('GND')), 104, 50)
    d.gnd((104, 50))
    d.text('ERC flag: ground enters through connectors.', 106.5, 50.4)


# ---------------------------------------------------------------------------
def termination():
    d = Drawing(pr.sheet('scsi_term', 'SCSI termination', 'A3'))
    d.block('Plug-in terminators (HWB-10)', 7, 8, 98, 42)
    groups = (('DB0', 'DB1', 'DB2', 'DB3', 'DB4', 'DB5', 'DB6', 'DB7', 'DBP'),
              ('ATN', 'BSY', 'ACK', 'RST', 'MSG', 'SEL', 'CD', 'REQ', 'IO'))
    for k, lines in enumerate(groups):
        pins = {1: '+2V85', **{i + 2: 'SCSI_' + n for i, n in enumerate(lines)}}
        rn = d.add(Part(f'RN{k + 1}', 'Device:R_Network09', '9x110', pins,
                        'Connector_PinSocket_2.54mm:PinSocket_1x10_P2.54mm_Vertical', 'C53202182', '254PM-1x10P-V',
                        note='Socket 1x10 on the board; the network plugs in',
                        extra={'Plugged': 'Resistor network SIP-10, nine 110 ohm to the common pin 1'}))
        x = 27 + 40 * k
        d.put(rn, x, 20, fields=(5.6, -0.8))
        d.wire(rn.ref + '.1', (None, 15))
        d.wire((x - 9, 15), (x - 4, 15))
        d.power('+2V85', (x - 4, 15))
        hang(d, C('100n', '+2V85'), x - 9, 15)
        for i, n in enumerate(lines):
            d.label('SCSI_' + n, f'{rn.ref}.{i + 2}', 'D', 'passive')
    d.text('Both networks plugged in: the board terminates the bus. Both removed: no termination.', 11, 37)
    d.text('Pin 1 is the common pin, marked on the board. 110 ohm to 2.85 V: SCSI-2 5.4.1.', 11, 38.2)


# ---------------------------------------------------------------------------
def inout():
    d = Drawing(pr.sheet('io', 'SD card, radio, headers', 'A3'))
    pr.boxed.update({'WL_ON'})

    d.block('SD card, 3.3 V (HWB-20)', 7, 8, 98, 42)
    d.add(Part('J30', 'Connector:SD_Card_Receptacle', 'SD card',
               {'CD/DAT3': 'SD_D3', 'CMD': 'SD_CMD', 'VSS': 'GND', 'VDD': '+3V3', 'CLK': 'SD_CLK_R', 'DAT0': 'SD_D0',
                'DAT1': 'SD_D1', 'DAT2': 'SD_D2', 'CARD_DETECT': 'SD_CD_N', 'WRITE_PROTECT': 'SD_WP', 'SHELL': 'GND'},
               'scsi-spork:Hanbo_SD-111_SD_PushPush', 'C410353', 'SD-111',
               note='Push-push socket; 10067847-001RLF (LCSC C569097) fits too', extra={'Alternative': 'C569097'}))
    d.put('J30', 40, 27, fields=(2, 6.2))
    for pin, net in (('DAT0', 'SD_D0'), ('DAT1', 'SD_D1'), ('DAT2', 'SD_D2'), ('CD/DAT3', 'SD_D3'), ('CMD', 'SD_CMD')):
        d.label(net, 'J30.' + pin, 'L', 'bidirectional')
    r = d.add(R('33', 'SD_CLK', 'SD_CLK_R', note='Series termination of the clock, next to U1'))
    d.put(r, 21, 28, 90, fields='inline')
    d.wire(r.ref + '.2', 'J30.CLK')
    d.label('SD_CLK', r.ref + '.1', 'L', 'input')
    d.label('SD_CLK_R', (23, 28))
    d.wire('J30.VDD', (None, 16), (54, 16))
    d.power('+3V3', (40, 16))
    hang(d, C('4.7u', '+3V3'), 49, 16)
    hang(d, C('100n', '+3V3'), 54, 16)
    d.gnd('J30.VSS')
    d.wire('J30.SHELL', (32, None), (None, 33))
    d.gnd((32, 33))
    d.wire('J30.CARD_DETECT', (66, None))
    d.label('SD_CD_N', (66, 23), 'R', 'output')
    d.put(d.add(R('10k', '+3V3', 'SD_CD_N')), 61, 21.5)
    d.power('+3V3', (61, 20))
    d.wire('J30.WRITE_PROTECT', (48, None), (None, 31), (66, None))
    d.label('SD_WP', (66, 31), 'R', 'output')
    d.put(d.add(R('10k', '+3V3', 'SD_WP')), 61, 29.5)
    d.power('+3V3', (61, 28))
    d.wire((74, 14), (94, 14))
    d.power('+3V3', (74, 14))
    for k, net in enumerate(('SD_CMD', 'SD_D0', 'SD_D1', 'SD_D2', 'SD_D3')):
        r = d.add(R('47k', '+3V3', net))
        d.put(r, 74 + 5 * k, 15.5)
        d.label(net, r.ref + '.2', 'D', 'bidirectional')
    d.text('The switches close to ground: card detect with a card, write protect while writing is allowed.', 11, 40)

    wifi(d, 'Wi-Fi, footprint only (HWB-30)', 'Not fitted; the radio can be added by hand', dnp=True)
    r = d.add(R('100k', 'WL_ON', 'GND', note='Radio off while U1 is in reset'))
    d.put(r, 69, 66)
    d.label('WL_ON', r.ref + '.1', 'U', 'input')
    d.gnd(r.ref + '.2')

    d.block('Qwiic, footprint only (HWB-50)', 100, 8, 158, 30)
    d.add(Part('J42', 'Connector_Generic:Conn_01x04', 'Qwiic', {1: 'GND', 2: '+3V3', 3: 'I2C_SDA', 4: 'I2C_SCL'},
               'Connector_JST:JST_SH_BM04B-SRSS-TB_1x04-1MP_P1.00mm_Vertical', 'C51940129', 'XY-BM04B-SRSS-TB',
               note='Top entry', dnp=True))
    d.put('J42', 150, 20, fields=(-1, -3.4))
    for num, net in (('1', 'GND'), ('2', '+3V3')):
        d.wire('J42.' + num, (146, None))
        d.power(net, (146, d.pin('J42.' + num)[1]), 'L')
    for num, net, x, shape in (('3', 'I2C_SDA', 118, 'bidirectional'), ('4', 'I2C_SCL', 125, 'input')):
        y = d.pin('J42.' + num)[1]
        d.wire((114, y), 'J42.' + num)
        d.label(net, (114, y), 'L', shape)
        r = d.add(R('4.7k', '+3V3', net))
        d.put(r, x, 16.5)
        d.power('+3V3', (x, 15))
        d.wire(r.ref + '.2', (x, y))

    d.block('Direct mode jumper, footprint only (HWB-50)', 114, 45, 158, 70)
    d.add(header('JP2', 2, 'DIRECT', {1: 'GND', 2: 'DIRECT_R'}, dnp=True, note='Closed: the whole card is one disk'))
    d.put('JP2', 150, 56, fields=(-1, -3.2))
    d.wire('JP2.1', (146, None))
    d.power('GND', (146, d.pin('JP2.1')[1]), 'L')
    r = d.add(R('10k', 'ACSI_ID_N', 'DIRECT_R'))
    d.put(r, 138, 57, 90, fields='inline')
    d.wire(r.ref + '.2', 'JP2.2')
    d.label('ACSI_ID_N', r.ref + '.1', 'L', 'passive')
    d.label('DIRECT_R', (140, 57))
    d.text('ACSI_ID_N is read by an ADC input of U1:', 117, 63)
    d.text('3.3 V: SCSI; 1.6 V: jumper closed; 0 V: ACSI adapter (HW-43).', 117, 64.2)

    d.block('Mounting holes (HWB-60)', 7, 72, 60, 96)
    for k in range(4):
        h = d.add(Part(f'H{k + 1}', 'Mechanical:MountingHole_Pad', '6-32', {1: 'GND'}, 'scsi-spork:MountingHole_6-32_Pad',
                       in_bom=False, note='Bottom screw position of a 3.5 inch drive'))
        d.put(h, 15 + 10 * k, 83, fields=(-1, -2.6))
        d.gnd(f'H{k + 1}.1')


pr.boxed.update({'LED_STATUS_N', 'LED_ACT_N', 'UART_TX'})
power()
mcu.build(pr, GPIO, basic=True)
scsi.data(pr, 'MCU')
scsi.control(pr)
termination()
inout()
for _s in pr.sheets:
    for _p in _s.parts:
        if _p.in_bom:
            _p.extra = {**_p.extra, 'Builds': 'none' if _p.dnp else 'basic'}


def write_project(outdir):
    """Write the schematic, the symbol library, the library tables and the project file."""
    used = {p.lib_id.split(':')[1] for s in pr.sheets for p in s.parts if p.lib_id.startswith(sch.PROJECT_LIB + ':')}
    for name in list(sch.custom_symbols):
        if name not in used and not name.startswith('PWR_'):
            del sch.custom_symbols[name]
    pr.write(outdir)
    for kind, uri in (('sym', '${KIPRJMOD}/scsi-spork.kicad_sym'), ('fp', '${KIPRJMOD}/../scsi-spork/scsi-spork.pretty')):
        with open(os.path.join(outdir, kind + '-lib-table'), 'w') as f:
            f.write(f'({kind}_lib_table\n  (version 7)\n  (lib (name "scsi-spork")(type "KiCad")(uri "{uri}")'
                    '(options "")(descr ""))\n)\n')
    pro = os.path.join(outdir, NAME + '.kicad_pro')
    project = {'meta': {'filename': NAME + '.kicad_pro', 'version': 3}, 'sheets': [], 'text_variables': {}}
    if os.path.exists(pro):
        with open(pro) as f:
            project = json.load(f)
    project.setdefault('erc', {}).setdefault('rule_severities', {})['same_local_global_label'] = 'ignore'
    with open(pro, 'w') as f:
        json.dump(project, f, indent=2)
        f.write('\n')


if __name__ == '__main__':
    write_project(sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, '..'))
