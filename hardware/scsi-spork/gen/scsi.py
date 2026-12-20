"""SCSI bus interface: parts and drawing of the data, control and termination sheets.

The drivers, receivers and the ID decoder run from +3V3, the backed rail (HW-55); the
terminator gates run from +2V85, which fails with the input. The 74LVTH parts have Ioff
and power-up 3-state, so an unpowered or starting board leaves the bus released. Every
pull-up that holds a gate off uses the rail of that gate, so it is valid as soon as the
gate is.
"""
from draw import Drawing
from parts import LED, TP, C, R, ref
from sch import Part, copy_symbol, unit_box_symbol

PI, IN, BI = 'power_in', 'input', 'bidirectional'

LVTH125 = copy_symbol('74xx:74LVC125', '74LVTH125',
                      Description='Quad bus buffer, 3-state, bus hold, 5 V tolerant')
LVC138 = copy_symbol('74xx:74HC138', '74LVC138A', Description='3-to-8 decoder, 5 V tolerant inputs')


def _half(n, bpins, apins, dirpin, oepin, spread):
    def side(ctrl, name, nums):
        col = [ctrl, None, None]
        for k, num in enumerate(nums):
            col.append((num, f'{n}{name}{k}', BI))
            if k < spread:
                col.append(None)
        while col[-1] is None:
            col.pop()
        return col
    return dict(left=side((dirpin, f'{n}DIR', IN), 'B', bpins), right=side((oepin, f'{n}~{{OE}}', IN), 'A', apins),
                width=15.24)


LVTH16245 = unit_box_symbol('74LVTH16245', [
    _half(1, ['2', '3', '5', '6', '8', '9', '11', '12'], ['47', '46', '44', '43', '41', '40', '38', '37'], '1', '48', 8),
    _half(2, ['13', '14', '16', '17', '19', '20', '22', '23'], ['36', '35', '33', '32', '30', '29', '27', '26'],
          '24', '25', 1),
    dict(top=[(p, 'VCC', PI) for p in ('7', '18', '31', '42')],
         bottom=[(p, 'GND', PI) for p in ('4', '10', '15', '21', '28', '34', '39', '45')], left=[None] * 4),
], description='16-bit bus transceiver, 3-state, bus hold, 5 V tolerant')

GATES = [('1', '2', '3'), ('4', '5', '6'), ('10', '9', '8'), ('13', '12', '11')]  # OE, A, Y


def lvth125(gates, note, rail='+3V3'):
    pins = {7: 'GND', 14: rail}
    for nums, nets in zip(GATES, list(gates) + [(rail, 'GND', None)] * (4 - len(gates))):
        pins.update(zip(nums, nets))
    return Part(ref('U'), LVTH125, '74LVTH125', pins, 'Package_SO:TSSOP-14_4.4x5mm_P0.65mm', 'C7042',
                'SN74LVTH125PWR', note=note)


def gate_pins(u, k):
    return [f'{u.ref}.{p}' for p in GATES[k]]


def unused(d, u, k, x, y):
    """A spare gate: output off, input at ground."""
    d.put(u, x, y, unit=k + 1, fields='gate')
    oe, a, _ = gate_pins(u, k)
    d.gnd(a)
    d.power(u.nets[GATES[k][0]], oe, 'D')


def supply(d, chips, x, y, rail='+3V3'):
    """Power units of the 74LVTH125s with one 100 nF capacitor each, between two rails."""
    d.wire((x, y), (x + 15 * (len(chips) - 1) + 10, y))
    d.wire((x, y + 10), (x + 15 * (len(chips) - 1) + 10, y + 10))
    for k, u in enumerate(chips):
        cx = x + 15 * k
        d.put(u, cx, y + 5, unit=5, fields=(2.4, -0.8))
        c = d.add(C('100n', rail))
        d.put(c, cx + 10, y + 5)
        d.wire((cx + 10, y), c.ref + '.1')
        d.wire(c.ref + '.2', (cx + 10, y + 10))
    d.power(rail, (x, y))
    d.gnd((x, y + 10))


def build(pr):
    data(pr)
    control(pr)
    termination(pr)


# ---------------------------------------------------------------------------
def data(pr, address='expander', esd=True):
    """esd=False: no ESD arrays on the bus lines (Basic, HWB-4)."""
    s = pr.sheet('scsi_data', 'SCSI connector and data bus', 'A3')
    d = Drawing(s)

    # HW-80: contacts per SCSI-2 table 2; RESERVED contacts grounded (5.4.4).
    d.block('SCSI connector (HW-80)', 7, 8, 84, 43)
    lines = {2 + 2 * k: n for k, n in enumerate(['DB0', 'DB1', 'DB2', 'DB3', 'DB4', 'DB5', 'DB6', 'DB7', 'DBP'])}
    lines.update({32: 'ATN', 36: 'BSY', 38: 'ACK', 40: 'RST', 42: 'MSG', 44: 'SEL', 46: 'CD', 48: 'REQ', 50: 'IO'})
    pins = {i: 'GND' for i in range(1, 51)}
    pins.update({p: 'SCSI_' + n for p, n in lines.items()})
    pins.update({26: 'TERMPWR', 25: 'SCSI_PIN25'})
    d.add(Part('J1', 'Connector_Generic:Conn_02x25_Odd_Even', 'SCSI 50-pin', pins,
               'Connector_IDC:IDC-Header_2x25_P2.54mm_Horizontal', 'C19193830', 'XDFH-0259-2*25P',
               note='SCSI-2 single-ended, A cable; right angle'))
    d.put('J1', 24, 27, fields=(-1.0, -13.9))
    for p in range(1, 50, 2):
        if p != 25:
            d.wire(f'J1.{p}', (20, None))
    d.wire((20, 15), (20, 40))
    d.gnd((20, 40))
    for group in ((20, 22, 24), (28, 30), (34,)):
        for p in group:
            d.wire(f'J1.{p}', (29, None))
        ys = [14 + p // 2 for p in group]
        d.wire((29, ys[0]), (29, ys[-1]))
        d.power('GND', (29, ys[len(ys) // 2]), 'R')
    for p, n in lines.items():
        d.wire(f'J1.{p}', (34, None))
        d.label('SCSI_' + n, (34, 14 + p // 2), local=n.startswith('DB'))
    d.wire('J1.26', (38, None))
    d.power('TERMPWR', (38, 27))
    # HW-43: pin 25 is open in SCSI cabling; the ACSI adapter grounds it.
    d.wire('J1.25', (18, None))
    d.label('SCSI_PIN25', (18, 27), 'L')
    pu, ser = d.add(R('10k', '+3V3', 'SCSI_PIN25'), R('1k', 'SCSI_PIN25', 'ACSI_ID_N'))
    d.put(pu, 66, 25.5)
    d.power('+3V3', (66, 24))
    d.put(ser, 70.5, 27, 90, fields='inline')
    d.wire((59, 27), ser.ref + '.1')
    d.label('SCSI_PIN25', (59, 27))
    d.label('ACSI_ID_N', ser.ref + '.2', 'R', 'output')
    d.text('Pin 25 is open in SCSI cabling.', 62, 31)
    d.text('The ACSI adapter grounds it (HW-43).', 62, 32.2)

    if esd:  # HW-19
        d.block('ESD protection, 1 pF per line (HW-19)', 86, 8, 158, 43)
        nets = ['SCSI_' + n for n in lines.values()] + ['SCSI_PIN25', None]
        for k in range(5):
            a, b, c, e = nets[4 * k:4 * k + 4]
            u = d.add(Part(ref('U'), 'Power_Protection:SRV05-4', 'SRV05-4A',
                           {'IO1': a, 'IO2': b, 'IO3': c, 'IO4': e, 'VN': 'GND', 'VP': None},
                           'Package_TO_SOT_SMD:SOT-23-6', 'C20615829', 'SRV05-4A'))
            d.put(u, 99 + 23 * (k % 3), 17 + 16 * (k // 3), fields=(0.7, -5.5))
            for pin, net in zip(('IO1', 'IO2', 'IO3', 'IO4'), (a, b, c, e)):
                if net:
                    d.label(net, f'{u.ref}.{pin}', 'L' if pin in ('IO1', 'IO2') else 'R', local=True)
            d.gnd(u.ref + '.VN')
        d.text('VP stays open: tied to a board rail it would', 136, 31)
        d.text('clamp the bus while the board is off.', 136, 32.2)

    # HW-14
    d.block('Data transceiver (HW-14)', 7, 45, 68, 111)
    pins = {'1DIR': 'DB_DIR', '2DIR': 'DB_DIR', '1~{OE}': 'GND', '2~{OE}': 'GND', 'VCC': '+3V3', 'GND': 'GND'}
    for k in range(8):
        pins[f'1A{k}'], pins[f'1B{k}'] = f'DB{k}_T', f'SCSI_DB{k}'
        pins[f'2A{k}'], pins[f'2B{k}'] = ('DBP_T', 'SCSI_DBP') if k == 0 else (None, None)
    u = d.add(Part(ref('U'), LVTH16245, '74LVTH16245', pins, 'Package_SO:TSSOP-48_6.1x12.5mm_P0.5mm', 'C549074',
                   '74LVTH16245BDGG,11', note='Data bus transceiver; seven channels unused (bus hold)'))
    d.put(u, 36, 59.5, fields=(-3, -10.9))
    d.put(u, 36, 78.5, unit=2, fields=(-3, -7.9))
    d.put(u, 22, 101, unit=3, fields=(5.6, -0.5))
    d.wire((16, 51), u.ref + '.1DIR')
    d.label('DB_DIR', (16, 51), 'L', 'input')
    d.wire((21, 51), (21, 73), u.ref + '.2DIR')
    pd, tp = d.add(R('4.7k', 'DB_DIR', 'GND'), TP('DB_DIR'))
    d.put(pd, 18, 52.5)
    d.gnd((18, 54))
    d.put(tp, 25, 51, fields='tp')
    for oe in ('1~{OE}', '2~{OE}'):
        d.wire(f'{u.ref}.{oe}', (42, None))
        d.gnd((42, d.pin(f'{u.ref}.{oe}')[1]))
    for k in range(9):
        n, a, b = (f'DB{k}', f'1A{k}', f'1B{k}') if k < 8 else ('DBP', '2A0', '2B0')
        r, tp = d.add(R('330', n, n + '_T'), TP(n + '_T'))
        x, y = d.pin(f'{u.ref}.{a}')
        d.put(r, 56, y, 270, fields='inline')
        d.put(tp, 44.5, y, fields='tp')
        d.wire((x, y), r.ref + '.2')
        d.label(n + '_T', (48.5, y))
        d.label(n, r.ref + '.1', 'R', 'bidirectional')
        d.label('SCSI_' + n, f'{u.ref}.{b}', 'L', 'bidirectional')
    d.text('DB_DIR high drives the bus; low receives (default).', 9, 88)
    d.text('330 R limits contention current to 10 mA while direction changes.', 9, 89.2)
    top = [d.pin(f'{u.ref}.{p}') for p in ('7', '42')]
    bot = [d.pin(f'{u.ref}.{p}') for p in ('4', '45')]
    d.wire(top[0], (top[0][0], 96), (61, 96))
    for p in ('18', '31', '42'):
        d.wire(f'{u.ref}.{p}', (None, 96))
    d.power('+3V3', (top[0][0], 96))
    d.wire(bot[0], bot[1])
    d.gnd(bot[0])
    for k in range(4):
        c = d.add(C('100n', '+3V3'))
        d.put(c, 46 + 5 * k, 97.5)
        d.gnd((46 + 5 * k, 99))

    # HW-15
    d.block('Arbitration ID drivers (HW-15)', 70, 45, 158, 97)
    dec = d.add(Part(ref('U'), LVC138, '74LVC138A',
                     {'A0': 'ARB_A0', 'A1': 'ARB_A1', 'A2': 'ARB_A2', '~{E0}': 'GND', '~{E1}': 'GND', 'E2': 'ARB_EN',
                      **{f'~{{Y{k}}}': f'ARB_ID{k}' for k in range(8)}, 'GND': 'GND', 'VCC': '+3V3'},
                     'Package_SO:TSSOP-16_4.4x5mm_P0.65mm', 'C485077', 'SN74LVC138APWR',
                     note='Arbitration ID decoder'))
    d.put(dec, 92, 58, fields=(3.2, 4.6))
    d.wire(dec.ref + '.VCC', (None, 50), (101, 50))
    d.power('+3V3', (92, 50))
    c = d.add(C('100n', '+3V3'))
    d.put(c, 101, 51.5)
    d.gnd((101, 53), dec.ref + '.GND')
    for k in range(3):
        d.label(f'ARB_A{k}', f'{dec.ref}.A{k}', 'L', 'input')
    for k in range(8):
        d.label(f'ARB_ID{k}', f'{dec.ref}.~{{Y{k}}}')
    d.wire(dec.ref + '.~{E0}', (86, None))
    d.wire(dec.ref + '.~{E1}', (86, None), (None, 59))
    d.power('GND', (86, 59), 'L')
    d.wire(dec.ref + '.E2', (80, None))
    d.label('ARB_EN', (80, 61), 'L', 'input')
    pd, tp = d.add(R('4.7k', 'ARB_EN', 'GND'), TP('ARB_EN'))
    d.put(pd, 83, 62.5)
    d.gnd((83, 64))
    d.put(tp, 81, 61, fields='tp')
    chips = []
    for col in range(2):
        ids = range(4 * col, 4 * col + 4)
        g = d.add(lvth125([(f'ARB_ID{k}', 'GND', f'SCSI_DB{k}') for k in ids], f'Arbitration ID {ids[0]}-{ids[-1]}'))
        chips.append(g)
        x = 117 + 26 * col
        for k in range(4):
            y = 53 + 6 * k
            d.put(g, x, y, unit=k + 1, fields='gate')
            oe, a, out = gate_pins(g, k)
            d.wire(a, (x - 6, None))
            d.label(f'ARB_ID{ids[k]}', oe, 'L')
            d.label(f'SCSI_DB{ids[k]}', out, 'R', 'output')
        d.wire((x - 6, 53), (x - 6, 73))
        d.gnd((x - 6, 73))
    supply(d, chips, 75, 80)
    d.text('Inputs at ground: an enabled gate pulls its line low,', 110, 84)
    d.text('a disabled gate releases it. ARB_A0-2 come from the', 110, 85.2)
    d.text(f'{address} and are set before ARB_EN.', 110, 86.4)


def open_drain(d, name, x, y, drv, dk, rcv, rk):
    """Wired-OR line: the enable asserts it, a separate GPIO reads the bus."""
    d.put(drv, x, y, unit=dk + 1, fields='gate')
    d.put(rcv, x, y + 6.5, mirror=True, unit=rk + 1, fields='gate')
    oe, a, out = gate_pins(drv, dk)
    roe, ra, rout = gate_pins(rcv, rk)
    d.wire(a, (x - 4, None))
    d.gnd((x - 4, y))
    d.wire(out, (x + 7, None))
    d.label('SCSI_' + name, (x + 7, y), 'R', 'bidirectional')
    d.wire((x + 6, y), (None, y + 6.5), ra)
    d.wire(oe, (x - 12, None))
    d.label(name + '_OUT', (x - 12, y + 2.5), 'L', 'input')
    pu, tp, tp2 = d.add(R('4.7k', '+3V3', name + '_OUT'), TP(name + '_OUT'), TP(name + '_IN'))
    d.put(pu, x - 11, y + 1)
    d.power('+3V3', (x - 11, y - 0.5))
    d.put(tp, x - 8, y + 2.5, fields='tp')
    d.gnd(roe)
    d.wire(rout, (x - 8, None))
    d.put(tp2, x - 6, y + 6.5, fields='tp')
    d.label(name + '_IN', (x - 8, y + 6.5), 'L', 'output')


def probe_ground(d, x, y):
    """Block with the ground loop for a probe's ground clip, its top left corner at (x, y)."""
    d.block('Probe ground', x, y, x + 35, y + 17)
    gl = d.add(Part('TP50', 'Connector:TestPoint', 'GND loop', {1: 'GND'}, 'TestPoint:TestPoint_Keystone_5000-5004_Miniature',
                    'C238122', '5001', note='Black test loop for the ground clip of a probe, among the test points'))
    d.put(gl, x + 17, y + 7, fields=(2.0, -1.0))
    d.gnd(gl.ref + '.1')
    d.text('Ground clip of a probe or logic analyzer.', x + 2, y + 14)


def control_transceiver(d, phase):
    """Basic (HWB-3): one 16-bit transceiver, a half per role, whose direction is the role enable."""
    d.block('Role transceiver: IO, CD, MSG, REQ; ACK, ATN (HWB-3)', 7, 8, 68, 74)
    role = {1: ('TGT_DIR', phase), 2: ('INI_DIR', ('ACK', 'ATN'))}
    pins = {'VCC': '+3V3', 'GND': 'GND', '1~{OE}': 'GND', '2~{OE}': 'GND'}
    for h, (dirnet, lines) in role.items():
        pins[f'{h}DIR'] = dirnet
        for k in range(8):
            pins[f'{h}A{k}'], pins[f'{h}B{k}'] = (lines[k] + '_T', 'SCSI_' + lines[k]) if k < len(lines) else (None, None)
    u = d.add(Part(ref('U'), LVTH16245, '74LVTH16245', pins, 'Package_SO:TSSOP-48_6.1x12.5mm_P0.5mm', 'C549074',
                   '74LVTH16245BDGG,11', note='Role transceiver; ten channels unused (bus hold)'))
    d.put(u, 36, 22.5, fields=(-3, -10.9))
    d.put(u, 36, 41.5, unit=2, fields=(-3, -7.9))
    d.put(u, 22, 64, unit=3, fields=(5.6, -0.5))
    for h, (dirnet, lines) in role.items():
        x, y = d.pin(f'{u.ref}.{h}DIR')
        d.wire((16, y), (x, y))
        d.label(dirnet, (16, y), 'L', 'input')
        pd, tp = d.add(R('4.7k', dirnet, 'GND'), TP(dirnet))
        d.put(pd, 18, y + 1.5)
        d.gnd((18, y + 3))
        d.put(tp, 25, y, fields='tp')
        oe = f'{u.ref}.{h}~{{OE}}'
        d.wire(oe, (42, None))
        d.gnd((42, d.pin(oe)[1]))
        for k, n in enumerate(lines):
            r, tp = d.add(R('330', n, n + '_T'), TP(n + '_T'))
            x, y = d.pin(f'{u.ref}.{h}A{k}')
            d.put(r, 56, y, 270, fields='inline')
            d.put(tp, 44.5, y, fields='tp')
            d.wire((x, y), r.ref + '.2')
            d.label(n + '_T', (48.5, y))
            d.label(n, r.ref + '.1', 'R', 'bidirectional')
            d.label('SCSI_' + n, f'{u.ref}.{h}B{k}', 'L', 'bidirectional')
    d.text('x_DIR high drives the bus; low receives (default).', 9, 51)
    d.text('A line the board does not drive is received.', 9, 52.2)
    top = [d.pin(f'{u.ref}.{p}') for p in ('7', '42')]
    bot = [d.pin(f'{u.ref}.{p}') for p in ('4', '45')]
    d.wire(top[0], (top[0][0], 59), (61, 59))
    for p in ('18', '31', '42'):
        d.wire(f'{u.ref}.{p}', (None, 59))
    d.power('+3V3', (top[0][0], 59))
    d.wire(bot[0], bot[1])
    d.gnd(bot[0])
    for k in range(4):
        c = d.add(C('100n', '+3V3'))
        d.put(c, 46 + 5 * k, 60.5)
        d.gnd((46 + 5 * k, 62))

    drv = d.add(lvth125([('BSY_OUT', 'GND', 'SCSI_BSY'), ('SEL_OUT', 'GND', 'SCSI_SEL'), ('RST_OUT', 'GND', 'SCSI_RST')],
                        'BSY, SEL, RST drivers'))
    rcv = d.add(lvth125([('GND', 'SCSI_BSY', 'BSY_IN'), ('GND', 'SCSI_SEL', 'SEL_IN'), ('GND', 'SCSI_RST', 'RST_IN')],
                        'BSY, SEL, RST receivers'))
    d.block('Wired-OR lines: BSY, SEL, RST (HW-12)', 70, 8, 158, 42)
    for k, (name, x, y) in enumerate((('BSY', 92, 14.5), ('SEL', 130, 14.5), ('RST', 92, 30.5))):
        open_drain(d, name, x, y, drv, k, rcv, k)
    d.text('SCSI_x and the GPIOs are active low.', 112, 30)
    d.text('x_OUT low asserts the line.', 112, 31.2)
    d.text('Receivers are enabled in every role.', 112, 32.4)
    d.block('Supply', 70, 44, 121, 61)
    supply(d, [drv, rcv], 75, 49)
    d.block('Unused gates', 123, 44, 158, 61)
    unused(d, drv, 3, 131, 51)
    unused(d, rcv, 3, 145, 51)
    probe_ground(d, 70, 63)


# ---------------------------------------------------------------------------
def control(pr, transceiver=False):
    s = pr.sheet('scsi_ctrl', 'SCSI control lines', 'A3')
    d = Drawing(s)
    phase = ('IO', 'CD', 'MSG', 'REQ')
    if transceiver:
        control_transceiver(d, phase)
        return
    tgt = d.add(lvth125([('TGT_EN', n, 'SCSI_' + n) for n in phase], 'Target-role drivers'))
    ini = d.add(lvth125([('INI_EN', 'ACK', 'SCSI_ACK'), ('INI_EN', 'ATN', 'SCSI_ATN'), ('BSY_OUT', 'GND', 'SCSI_BSY'),
                         ('SEL_OUT', 'GND', 'SCSI_SEL')], 'Initiator-role drivers; BSY, SEL drivers'))
    rst = d.add(lvth125([('RST_OUT', 'GND', 'SCSI_RST'), ('GND', 'SCSI_BSY', 'BSY_IN'), ('GND', 'SCSI_SEL', 'SEL_IN'),
                         ('GND', 'SCSI_RST', 'RST_IN')], 'RST driver; BSY, SEL, RST receivers'))
    rx = d.add(lvth125([('GND', 'SCSI_' + n, n + '_R') for n in phase], 'Phase-line receivers'))
    rx2 = d.add(lvth125([('GND', 'SCSI_ACK', 'ACK_R'), ('GND', 'SCSI_ATN', 'ATN_R')], 'ACK, ATN receivers'))

    def shared(name, x, y, drv, dk, rcv, rk, enable):
        """One GPIO per line: driver input and, through 330 ohm, the always-enabled receiver."""
        d.put(drv, x, y, unit=dk + 1, fields='gate')
        d.put(rcv, x, y + 5.5, mirror=True, unit=rk + 1, fields='gate')
        oe, a, out = gate_pins(drv, dk)
        roe, ra, rout = gate_pins(rcv, rk)
        d.wire((x - 15, y), a)
        d.label(name, (x - 15, y), 'L', 'bidirectional')
        d.wire(out, (x + 7, None))
        d.label('SCSI_' + name, (x + 7, y), 'R', 'bidirectional')
        d.wire((x + 6, y), (None, y + 5.5), ra)
        d.wire(oe, (x - 1.5, None))
        d.label(enable, (x - 1.5, y + 2.5), 'L', 'input')
        d.gnd(roe)
        r, tp = d.add(R('330', name + '_R', name), TP(name + '_R'))
        d.put(r, x - 10.5, y + 5.5, 270, fields='inline')
        d.wire(rout, r.ref + '.1')
        d.wire(r.ref + '.2', (x - 14, None), (None, y))
        d.put(tp, x - 5.5, y + 5.5, fields='tp')
        d.label(name + '_R', (x - 8.5, y + 5.5))

    cols = (28, 65, 102, 139)
    d.block('Target role: IO, CD, MSG, REQ (HW-11, HW-13)', 7, 8, 158, 26)
    for k, n in enumerate(phase):
        shared(n, cols[k], 14.5, tgt, k, rx, k, 'TGT_EN')
    d.block('Initiator role: ACK, ATN (HW-11, HW-13)', 7, 28, 82, 46)
    for k, n in enumerate(('ACK', 'ATN')):
        shared(n, cols[k], 34.5, ini, k, rx2, k, 'INI_EN')
    d.block('Role enables, off by default', 84, 28, 158, 46)
    for x, n in ((98, 'TGT_EN'), (118, 'INI_EN')):
        pu, tp = d.add(R('4.7k', '+3V3', n), TP(n))
        d.put(pu, x, 35.5)
        d.power('+3V3', (x, 34))
        d.wire((x - 1, 37), (x + 4, 37))
        d.wire((x, 37), pu.ref + '.2')
        d.label(n, (x - 1, 37), 'L', 'input')
        d.put(tp, x + 4, 37, fields='tp')
    d.text('Low enables. The role does not depend on BSY.', 88, 41)
    d.text('Pull-ups use the rail of the drivers, so no line is asserted while the supplies start.', 88, 42.2)
    d.block('Wired-OR lines: BSY, SEL, RST (HW-12)', 7, 48, 121, 67)
    open_drain(d, 'BSY', cols[0], 54.5, ini, 2, rst, 1)
    open_drain(d, 'SEL', cols[1], 54.5, ini, 3, rst, 2)
    open_drain(d, 'RST', cols[2], 54.5, rst, 0, rst, 3)
    d.block('Supply', 7, 69, 92, 86)
    supply(d, [tgt, ini, rst, rx, rx2], 12, 74)
    d.block('Unused gates', 94, 69, 121, 86)
    unused(d, rx2, 2, 102, 76)
    unused(d, rx2, 3, 114, 76)
    d.text('SCSI_x and the GPIOs are active low.', 125, 52)
    d.text('x_OUT low asserts the line.', 125, 53.2)
    d.text('Receivers are enabled in every role.', 125, 54.4)
    probe_ground(d, 123, 69)


# ---------------------------------------------------------------------------
def acsi_interlock(d, j, gate='SCSI_PIN25'):
    """HW-43: the ON position of J3 returns to ground through Q22, which SCSI pin 25 switches. The ACSI
    adapter grounds pin 25, so the terminators stay off on an ACSI bus whatever the jumper says.
    gate: the net from pin 25 that drives Q22."""
    q = d.add(Part('Q22', 'Transistor_FET:AO3400A', 'AO3400A', {'G': gate, 'S': 'GND', 'D': 'TERM_ON'},
                   'Package_TO_SOT_SMD:SOT-23', 'C20917', 'AO3400A',
                   note='Termination ON position; off while the ACSI adapter grounds SCSI pin 25'))
    d.put(q, 43, 56, fields=(2.0, -0.4))
    d.wire(j.ref + '.1', (44, None), q.ref + '.D')
    d.label('TERM_ON', (44, 54), 'R', local=True)
    d.gnd(q.ref + '.S')
    d.wire(q.ref + '.G', (36, None))
    d.label(gate, (36, 56), 'L')


def termination(pr, firmware=True):
    """firmware=False: only the jumper switches the terminators."""
    s = pr.sheet('scsi_term', 'SCSI termination', 'A3')
    d = Drawing(s)
    d.block('Switched terminators (HW-20)', 7, 8, 158, 41)
    groups = [('DB0', 'DB1', 'DB2', 'DB3'), ('DB4', 'DB5', 'DB6', 'DB7'), ('DBP', 'ATN', 'BSY', 'ACK'),
              ('RST', 'MSG', 'SEL', 'CD'), ('REQ', 'IO')]
    chips = []
    for col, lines in enumerate(groups):
        x = 16 + 29 * col
        u = d.add(lvth125([('TERM_OE', '+2V85', 'TERM_' + n) for n in lines], 'Terminator sources', '+2V85'))
        chips.append(u)
        for k, n in enumerate(lines):
            y = 14.5 + 6 * k
            d.put(u, x, y, unit=k + 1, fields='gate')
            oe, a, out = gate_pins(u, k)
            d.wire(a, (x - 4, None))
            d.power('+2V85', (x - 4, y))
            d.wire(oe, (x - 5.5, None))
            r = d.add(R('100', f'TERM_{n}', f'SCSI_{n}', size='0603'))
            d.put(r, x + 9.5, y, 90, fields='inline')
            d.wire(out, r.ref + '.1')
            d.label(f'TERM_{n}', (x + 3.5, y))
            d.label(f'SCSI_{n}', r.ref + '.2', 'R', 'passive')
        last = 17 + 6 * (len(lines) - 1)
        d.wire((x - 5.5, 17), (x - 5.5, last + 1.5))
        d.label('TERM_OE', (x - 5.5, last + 1.5), 'R')
    d.text('100 R plus about 20 R in the driver: 120 R typical,', 128, 29)
    d.text('inside the 100-132 R of SCSI-2 5.4.1 b).', 128, 30.2)
    d.text('Disabled or unpowered gates are high-impedance,', 128, 32.2)
    d.text('6.5 pF per line.', 128, 33.4)

    if firmware:
        d.block('Termination control (HW-20, HW-60)', 7, 43, 92, 63)
        ser, pu, tp = d.add(R('1k', 'TERM_CMD_N', 'TERM_OE'), R('10k', '+2V85', 'TERM_OE'), TP('TERM_OE'))
        d.label('TERM_CMD_N', (17, 52), 'L', 'input')
        d.put(ser, 20, 52, 90, fields='inline')
        d.wire((17, 52), ser.ref + '.1')
        d.put(pu, 25, 50.5)
        d.power('+2V85', (25, 49))
        d.put(tp, 30, 52, fields='tp')
        d.label('TERM_OE', (33, 52))
        j = d.add(Part('J3', 'Connector_Generic:Conn_01x03', 'TERM OFF/AUTO/ON', {1: 'TERM_ON', 2: 'TERM_OE', 3: '+2V85'},
                       'Connector_PinHeader_2.54mm:PinHeader_1x03_P2.54mm_Vertical', 'C2937625', 'PZ254V-11-03P',
                       note='Jumper 1-2: termination on; 2-3: off; open: firmware'))
        d.put(j, 47, 52, 180, mirror=True, fields=(1.2, -0.4))
        d.wire(ser.ref + '.2', (43, 52), j.ref + '.2')
        d.wire(j.ref + '.3', (44, None), (None, 50.5))
        d.power('+2V85', (44, 50.5))
        acsi_interlock(d, j, 'PIN25_TERM')  # behind JP3, with U52
        q = d.add(Part(ref('Q'), 'Transistor_FET:AO3401A', 'AO3401A', {'G': 'TERM_OE', 'S': '+2V85', 'D': 'LED_TERM_R'},
                       'Package_TO_SOT_SMD:SOT-23', 'C15127', 'AO3401A', note='Lights the LED while termination is on'))
        d.put(q, 70, 50, 180, mirror=True, fields=(2.0, -0.4))
        d.label('TERM_OE', (65, 50), 'L')
        d.wire((65, 50), q.ref + '.G')
        d.power('+2V85', q.ref + '.S')
        r, led = d.add(R('470', 'LED_TERM_R', 'LED_TERM_A'), LED('yellow', 'LED_TERM_A'))
        d.put(r, 71, 54.5)
        d.put(led, 71, 58.5, 90)
        d.wire(q.ref + '.D', r.ref + '.1')
        d.wire(r.ref + '.2', led.ref + '.A')
        d.gnd((71, 60))
        d.label('LED_TERM_A', (71, 56.5), 'L')
        d.label('LED_TERM_R', (71, 52.5), 'L')
        d.text('J3 1-2: on, except with the ACSI adapter. 2-3: off. Open: firmware, off at reset.', 14, 61)
    else:
        d.block('Termination jumper (HWB-10)', 7, 43, 92, 63)
        pu, tp = d.add(R('10k', '+2V85', 'TERM_OE'), TP('TERM_OE'))
        d.put(pu, 25, 50.5)
        d.power('+2V85', (25, 49))
        d.put(tp, 30, 52, fields='tp')
        d.label('TERM_OE', (33, 52))
        j = d.add(Part('J3', 'Connector_Generic:Conn_01x03', 'TERMINATOR ON/OFF', {1: 'TERM_ON', 2: 'TERM_OE', 3: None},
                       'Connector_PinHeader_2.54mm:PinHeader_1x03_P2.54mm_Vertical', 'C2937625', 'PZ254V-11-03P',
                       note='Jumper 1-2: termination on; 2-3 (parked) or open: off'))
        d.put(j, 47, 52, 180, mirror=True, fields=(1.2, -0.4))
        d.wire(pu.ref + '.2', j.ref + '.2')
        acsi_interlock(d, j)
        d.text('J3 1-2: on, except with the ACSI adapter. 2-3 or open: off.', 14, 61)
    d.block('Supply', 7, 65, 92, 82)
    supply(d, chips, 12, 70, '+2V85')
    d.block('Unused gates', 94, 65, 121, 82)
    unused(d, chips[-1], 2, 102, 72)
    unused(d, chips[-1], 3, 114, 72)
