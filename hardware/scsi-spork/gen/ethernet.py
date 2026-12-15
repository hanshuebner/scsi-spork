"""Ethernet sheet: W5500 and RJ45 jack with magnetics, after WIZnet's reference schematic."""
from draw import Drawing
from parts import C, R, ref
from sch import Part, box_symbol

PAS, PI = 'passive', 'power_in'
_ = None
JACK = box_symbol('HR911105A', ref='J',
                  left=[('4', 'TCT', PAS)] + [_] * 4 + [('1', 'TD+', PAS)] + [_] * 5 + [('2', 'TD-', PAS)] + [_] * 4 +
                       [('3', 'RD+', PAS), _, _, ('5', 'RCT', PAS), _, _, ('6', 'RD-', PAS)],
                  right=[_] * 3 + [('9', 'GRN+', PAS), _, ('10', 'GRN-', PAS)] + [_] * 4 +
                        [('12', 'YEL+', PAS), _, ('11', 'YEL-', PAS)] + [_] * 5 + [('7', 'NC', 'no_connect')],
                  bottom=[_, _, ('8', 'CHS', PAS), ('SH', 'SHIELD', PAS)], width=20.32,
                  description='RJ45 jack with 10/100 magnetics and two LEDs')


def build(pr):
    s = pr.sheet('ethernet', 'Ethernet', 'A3')
    d = Drawing(s)
    pr.boxed |= {'ETH_LINK_N', 'ETH_ACT_N'}

    def add(*ps):
        for p in ps:
            p.extra = {**p.extra, 'Populate': 'Ethernet option'}
            p.dnp = True
        return d.add(*ps)

    def hang(part, x, y, **kw):
        add(part)
        d.put(part, x, y + 1.5, **kw)
        d.gnd((x, y + 3))

    # --- controller -------------------------------------------------------------------
    d.block('Ethernet controller, assembly option: Ethernet or RM2 (HW-44, HW-46)', 7, 8, 84, 58)
    pins = {n: None for n in ('PMODE0', 'PMODE1', 'PMODE2', '38', '39', '40', '41', '42', 'DNC', 'NC', 'SPDLED', 'DUPLED',
                              'VBG')}
    pins.update({'~{SCS}': 'NET_CS', 'SCLK': 'NET_SCK', 'MISO': 'NET_MISO', 'MOSI': 'NET_MOSI', '~{INT}': 'ETH_INT_N',
                 '~{RST}': 'ETH_RST_N', 'XI/CLKIN': 'ETH_XI', 'XO': 'ETH_XO', '23': 'GND', 'GND': 'GND', 'AGND': 'GND',
                 'TXN': 'ETH_TXN', 'TXP': 'ETH_TXP', 'RXN': 'ETH_RXN', 'RXP': 'ETH_RXP', 'LINKLED': 'ETH_LINK_N',
                 'ACTLED': 'ETH_ACT_N', 'EXRES1': 'ETH_EXRES', 'TOCAP': 'ETH_TOCAP', '1V2O': 'ETH_1V2', 'VDD': '+3V3',
                 'AVDD': '+3V3A'})
    u = add(Part(ref('U'), 'Interface_Ethernet:W5500', 'W5500', pins, 'Package_QFP:LQFP-48_7x7mm_P0.5mm', 'C32843',
                 'W5500', note='10/100 Ethernet controller, SPI up to 33.3 MHz guaranteed'))
    d.put(u, 58, 34, fields=(3.4, 13.4))
    for pin, shape in (('~{SCS}', 'input'), ('SCLK', 'input'), ('MISO', 'output'), ('MOSI', 'input')):
        d.label(u.nets[next(p['number'] for p in u.sym.pins if p['name'] == pin)], f'{u.ref}.{pin}', 'L', shape)
    dd = add(Part(ref('D'), 'Diode:BAT54C', 'BAT54C', {1: 'IRQ_N', 2: 'IRQ_N', 3: 'ETH_INT_N'},
                  'Package_TO_SOT_SMD:SOT-23', 'C22466350', 'BAT54C', note='Makes the push-pull INT output open-drain'))
    d.put(dd, 30, 28, 90, fields=(0.8, -2.6))
    d.wire(u.ref + '.~{INT}', dd.ref + '.3')
    d.label('ETH_INT_N', (33, 28))
    d.wire(dd.ref + '.1', (26, None), (None, d.pin(dd.ref + '.2')[1]), dd.ref + '.2')
    d.wire((26, 28), (24, 28))
    d.label('IRQ_N', (24, 28), 'L', 'output')
    d.wire(u.ref + '.~{RST}', (46, None))
    d.label('ETH_RST_N', (46, 29), 'L', 'input')
    hang(R('10k', 'ETH_RST_N', 'GND'), 48, 29)
    d.wire(u.ref + '.23', (50, None))
    d.gnd((50, 44))
    # 25 MHz crystal
    y = add(Part(ref('Y'), 'Device:Crystal_GND24', '25MHz', {'1': 'ETH_XI', '3': 'ETH_XO', '2': 'GND', '4': 'GND'},
                 'Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm', 'C9006', 'X322525MOB4SI', note='12 pF load, 10 ppm'))
    rf, c1, c2 = add(R('1M', 'ETH_XI', 'ETH_XO'), C('18p', 'ETH_XI'), C('18p', 'ETH_XO'))
    d.wire(u.ref + '.XI/CLKIN', (20, None))
    d.put(rf, 44, 37.5)
    d.wire((44, 35), rf.ref + '.1')
    d.wire(u.ref + '.XO', (49, None), (None, 40), (26, 40))
    d.wire(rf.ref + '.2', (44, 40))
    d.put(y, 34, 37.5, 270, fields=(1.9, -0.4))
    d.wire((34, 35), y.ref + '.1')
    d.wire(y.ref + '.3', (34, 40))
    d.power('GND', y.ref + '.2', 'L')
    d.put(c1, 20, 36.5)
    d.gnd((20, 38))
    d.put(c2, 26, 41.5)
    d.gnd((26, 43))
    d.label('ETH_XI', (37, 35))
    d.label('ETH_XO', (37, 40))
    # right side
    for pin in ('TXN', 'TXP', 'RXN', 'RXP'):
        d.label('ETH_' + pin, f'{u.ref}.{pin}')
    d.label('ETH_LINK_N', u.ref + '.LINKLED', 'R', 'output')
    d.label('ETH_ACT_N', u.ref + '.ACTLED', 'R', 'output')
    for pin, net, part, x in (('EXRES1', 'ETH_EXRES', R('12.4k', 'ETH_EXRES', 'GND', note='1 %, sets the PHY bias'), 80),
                              ('TOCAP', 'ETH_TOCAP', C('4.7u', 'ETH_TOCAP'), 75), ('1V2O', 'ETH_1V2', C('10n', 'ETH_1V2'), 70)):
        yy = d.pin(f'{u.ref}.{pin}')[1]
        d.wire(f'{u.ref}.{pin}', (x, None))
        hang(part, x, yy)
        d.label(net, (64.5, yy))
    d.wire(u.ref + '.VDD', (None, 20), (54, 20))
    d.power('+3V3', (54, 20))
    d.wire(u.ref + '.AVDD', (None, 20), (62, 20))
    d.power('+3V3A', (62, 20))
    d.gnd(u.ref + '.GND', u.ref + '.AGND')
    d.text('PMODE pins open: all speeds, auto-negotiation.', 9, 50)
    d.text('SPI1 of the RP2350 drives the four NET lines, shared with the RM2 footprint.', 9, 51.2)
    d.text('Default build: RM2 fitted, this sheet not fitted. Never fit both.', 9, 52.4)

    # --- jack ------------------------------------------------------------------------------
    d.block('RJ45 jack with magnetics (HW-45)', 86, 8, 158, 58)
    j = add(Part('J60', JACK, 'HR911105A', {'TCT': 'ETH_TCT', 'TD+': 'ETH_TXP', 'TD-': 'ETH_TXN', 'RD+': 'ETH_RDP',
                                            'RCT': 'ETH_RCT', 'RD-': 'ETH_RDN', 'GRN+': '+3V3', 'GRN-': 'ETH_LED_GK',
                                            'YEL+': '+3V3', 'YEL-': 'ETH_LED_YK', 'NC': None, 'CHS': 'GND',
                                            'SHIELD': 'GND'},
                 'Connector_RJ:RJ45_Hanrun_HR911105A_Horizontal', 'C12074', 'HR911105A'))
    top = 18
    d.put('J60', 133, top + 11, fields=(-4, -14.1))
    row = {n: d.pin('J60.' + n)[1] for n in ('TCT', 'TD+', 'TD-', 'RD+', 'RCT', 'RD-')}
    x0 = 92
    # transmit: centre tap to 3.3 V through 10 ohm, 49.9 ohm on each line
    rc = add(R('10', '+3V3A', 'ETH_TCT'))
    d.put(rc, 98, row['TCT'] - 1.5)
    d.power('+3V3A', (98, row['TCT'] - 3))
    hang(C('22n', 'ETH_TCT'), x0, row['TCT'])
    d.wire((x0, row['TCT']), 'J60.TCT')
    d.label('ETH_TCT', (104, row['TCT']))
    for n, net in (('TD+', 'ETH_TXP'), ('TD-', 'ETH_TXN')):
        r = add(R('49.9', '+3V3A', net))
        d.put(r, 110, row[n] - 1.5)
        d.power('+3V3A', (110, row[n] - 3))
        d.wire((102, row[n]), 'J60.' + n)
        d.label(net, (102, row[n]))
    # receive: 6.8 nF in series, 49.9 ohm to the centre tap
    for n, net, jn, up in (('RD+', 'ETH_RXP', 'ETH_RDP', False), ('RD-', 'ETH_RXN', 'ETH_RDN', True)):
        r, c = add(R('49.9', 'ETH_RCT' if up else net, net if up else 'ETH_RCT'), C('6.8n', net, jn))
        d.put(r, 110, row['RCT'] + (1.5 if up else -1.5))
        d.put(c, 118, row[n], 90)
        d.wire((102, row[n]), c.ref + '.1')
        d.wire(c.ref + '.2', 'J60.' + n)
        d.label(net, (102, row[n]))
        d.label(jn, (121.5, row[n]))
    d.wire((x0, row['RCT']), 'J60.RCT')
    hang(C('10n', 'ETH_RCT'), x0, row['RCT'])
    d.label('ETH_RCT', (97, row['RCT']))
    # LEDs, driven low by the controller
    for a, k, net, kn in (('GRN+', 'GRN-', 'ETH_LINK_N', 'ETH_LED_GK'), ('YEL+', 'YEL-', 'ETH_ACT_N', 'ETH_LED_YK')):
        d.wire('J60.' + a, (141, None))
        d.power('+3V3', (141, d.pin('J60.' + a)[1]))
        r = add(R('330', kn, net))
        yy = d.pin('J60.' + k)[1]
        d.put(r, 146, yy, 90, fields='inline')
        d.wire('J60.' + k, r.ref + '.1')
        d.label(kn, (139, yy))
        d.label(net, r.ref + '.2', 'R', 'input')
    d.wire('J60.CHS', 'J60.SHIELD')
    d.gnd('J60.CHS')

    # --- supply --------------------------------------------------------------------------------
    d.block('Supply', 7, 60, 84, 76)
    fb = add(Part(ref('FB'), 'Device:FerriteBead', '120R', {1: '+3V3', 2: '+3V3A'}, 'Inductor_SMD:L_0603_1608Metric',
                  'C14709', 'BLM18PG121SN1D'))
    hang(C('10u', '+3V3'), 12, 67)
    hang(C('100n', '+3V3'), 17, 67)
    d.power('+3V3', (12, 67))
    d.put(fb, 25, 67, 90)
    d.wire((12, 67), fb.ref + '.1')
    d.wire(fb.ref + '.2', (72, 67))
    hang(C('10u', '+3V3A'), 33, 67)
    for k in range(6):
        hang(C('100n', '+3V3A', note='One per AVDD pin'), 38 + 5 * k, 67)
    d.put(d.add(Part(ref('#FLG'), 'power:PWR_FLAG', 'PWR_FLAG', {1: '+3V3A'}, in_bom=False)), 69, 67)
    d.power('+3V3A', (72, 67))

    d.block('ESD protection (HW-45)', 86, 60, 124, 76)
    e = add(Part(ref('U'), 'Power_Protection:SRV05-4', 'SRV05-4A',
                 {'IO1': 'ETH_TXP', 'IO2': 'ETH_TXN', 'IO3': 'ETH_RXP', 'IO4': 'ETH_RXN', 'VN': 'GND', 'VP': None},
                 'Package_TO_SOT_SMD:SOT-23-6', 'C20615829', 'SRV05-4A', note='Between the jack and the controller'))
    d.put(e, 105, 68.5, fields=(3.6, 3.0))
    for pin, net in (('IO1', 'ETH_TXP'), ('IO2', 'ETH_TXN'), ('IO3', 'ETH_RXP'), ('IO4', 'ETH_RXN')):
        d.label(net, f'{e.ref}.{pin}', 'L' if pin in ('IO1', 'IO2') else 'R')
    d.gnd(e.ref + '.VN')
