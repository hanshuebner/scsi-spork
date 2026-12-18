"""SD card, I/O and DUT power sheets: parts and drawing."""
from draw import Drawing
from parts import C, R, ref
from sch import Part, box_symbol

PI, PO, IN, OUT, BI, OD, PAS = ('power_in', 'power_out', 'input', 'output', 'bidirectional', 'open_collector',
                                'passive')
_ = None

TLV758 = box_symbol('TLV75801PDBV', left=[('1', 'IN', PI), _, ('3', 'EN', IN)],
                    right=[('5', 'OUT', PO), _, ('4', 'FB', IN)], bottom=[_, _, ('2', 'GND', PI)], width=15.24,
                    description='500 mA adjustable LDO with output discharge')
TPS25947 = box_symbol('TPS259474LRPW',
                      left=[('5', 'IN', PI)] + [_] * 5 + [('1', 'EN/UVLO', IN)] + [_] * 4 + [('2', 'OVLO', IN)],
                      right=[('6', 'OUT', PO), _, _, ('4', 'PGTH', IN), _, _, _, _, ('3', 'PG', OD), _, _,
                             ('7', 'DVDT', PAS), _, ('9', 'ILM', PAS), _, ('10', 'ITIMER', PAS)],
                      bottom=[('8', 'GND', PI)], width=15.24,
                      description='2.7-23 V 5.5 A eFuse, latch-off circuit breaker')
RM2 = box_symbol('RM2', ref='M',
                 left=[('3', 'SCLK', IN), ('9', 'CS', IN), _, ('5', 'DATA_IN', BI), _, ('6', 'DATA_OUT', BI), _,
                       ('10', '~{IRQ}', OUT), _, ('12', 'WL_ON', IN), ('13', 'BT_ON', IN), _, _],
                 right=[('16', 'VIN', PI), ('14', 'VDDIO', PI), _, ('8', 'GPIO0', BI), ('18', 'GPIO1', BI),
                        ('17', 'GPIO2', BI), ('2', 'NC', 'no_connect'), ('19', 'NC', 'no_connect'),
                        ('20', 'NC', 'no_connect')],
                 bottom=[(p, 'GND', PI) for p in ('1', '4', '7', '11', '15', '21')], width=20.32,
                 description='Raspberry Pi Radio Module 2 (CYW43439, Wi-Fi 4 and Bluetooth 5.2)')


def flag(net):
    return Part(ref('#FLG'), 'power:PWR_FLAG', 'PWR_FLAG', {1: net}, in_bom=False)


def nmos(g, dr):
    return Part(ref('Q'), 'Transistor_FET:2N7002', '2N7002', {'G': g, 'S': 'GND', 'D': dr},
                'Package_TO_SOT_SMD:SOT-23', 'C8545', '2N7002')


def build(pr):
    microsd(pr)
    inout(pr)
    dut_power(pr)


def hang(d, part, x, y, **kw):
    """Two-pin part from a rail at (x, y) down to ground."""
    d.add(part)
    d.put(part, x, y + 1.5, **kw)
    d.gnd((x, y + 3))
    return part


# ---------------------------------------------------------------------------
def microsd(pr):
    s = pr.sheet('sd', 'SD card', 'A3')
    d = Drawing(s)

    d.block('Card power, off by default (HW-30)', 7, 8, 78, 34)
    qn = d.add(nmos('SD_PWR_EN', 'SD_PWR_D'))
    d.put(qn, 24, 22, fields=(1.8, -0.2))
    d.wire((17, 22), qn.ref + '.G')
    d.label('SD_PWR_EN', (17, 22), 'L', 'input')
    hang(d, R('100k', 'SD_PWR_EN', 'GND'), 19, 22)
    d.gnd(qn.ref + '.S')
    rs, pu, cg = d.add(R('10k', 'SD_PWR_D', 'SD_PWR_G'), R('100k', '+3V3', 'SD_PWR_G'), C('100n', '+3V3', 'SD_PWR_G'))
    d.put(rs, 29.5, 18, 90, fields='inline')
    d.wire(qn.ref + '.D', (25, 18), rs.ref + '.1')
    d.label('SD_PWR_D', (25, 19), 'L')
    d.put(pu, 33, 16.5)
    d.put(cg, 38, 16.5)
    qp = d.add(Part(ref('Q'), 'Transistor_FET:AO3401A', 'AO3401A', {'G': 'SD_PWR_G', 'S': '+3V3', 'D': 'SD_VDD'},
                    'Package_TO_SOT_SMD:SOT-23', 'C15127', 'AO3401A', note='Card power switch, 1 ms turn-on'))
    d.put(qp, 47, 18, 180, mirror=True, fields=(2.0, -0.4))
    d.wire(rs.ref + '.2', qp.ref + '.G')
    d.wire((33, 15), (48, 15), qp.ref + '.S')
    d.power('+3V3', (33, 15))
    d.wire(qp.ref + '.D', (48, 23), (69, 23))
    hang(d, C('4.7u', 'SD_VDD'), 51, 23)
    hang(d, C('100n', 'SD_VDD'), 56, 23)
    hang(d, R('1k', 'SD_VDD', 'GND', note='Discharges the card supply for a power cycle'), 61, 23)
    d.put(d.add(flag('SD_VDD')), 66, 23)
    d.label('SD_VDD', (69, 23))
    d.label('SD_PWR_G', (41, 18))
    d.text('Slow gate (1 ms) limits the inrush. 1k discharges the card for a power cycle.', 9, 31.5)

    d.block('Card I/O supply, 3.3 V or 1.8 V (HW-30)', 80, 8, 158, 34)
    u = d.add(Part(ref('U'), TLV758, 'TLV75801PDBVR', {'IN': 'VBK', 'EN': 'SD_PWR_EN', 'OUT': 'SD_VIO',
                                                         'FB': 'SD_VIO_FB', 'GND': 'GND'},
                   'Package_TO_SOT_SMD:SOT-23-5', 'C2877852', 'TLV75801PDBVR', note='Card-side I/O supply'))
    d.put(u, 100, 17, fields='above')
    hang(d, C('1u', 'VBK'), 84, 16)
    d.power('VBK', (84, 16))
    d.wire((84, 16), u.ref + '.IN')
    d.label('SD_PWR_EN', u.ref + '.EN', 'L', 'input')
    d.gnd(u.ref + '.GND')
    d.wire(u.ref + '.OUT', (143, 16))
    rt, rb, r3 = d.add(R('51k', 'SD_VIO', 'SD_VIO_FB'), R('22k', 'SD_VIO_FB', 'GND'),
                       R('20k', 'SD_VIO_FB', 'SD_VSEL_D'))
    d.put(rt, 110, 17.5)
    d.put(rb, 110, 20.5)
    d.gnd((110, 22))
    d.put(r3, 117, 20.5)
    d.wire(u.ref + '.FB', (105.5, None), (None, 19), (117, None))
    d.label('SD_VIO_FB', (111, 19))
    qs = d.add(nmos('SD_VSEL_3V3', 'SD_VSEL_D'))
    d.put(qs, 118, 25, mirror=True, fields=(0.6, 0.8))
    d.wire(r3.ref + '.2', qs.ref + '.D')
    d.gnd(qs.ref + '.S')
    d.label('SD_VSEL_D', (117, 22.5), 'L')
    pv = d.add(R('100k', '+3V3', 'SD_VSEL_3V3'))
    d.put(pv, 124, 23.5)
    d.power('+3V3', (124, 22))
    d.wire(qs.ref + '.G', (127, None))
    d.label('SD_VSEL_3V3', (127, 25), 'R', 'input')
    hang(d, C('1u', 'SD_VIO'), 131, 16)
    hang(d, R('1k', 'SD_VIO', 'GND', note='Pulls the supply down when it switches to 1.8 V'), 137, 16)
    d.label('SD_VIO', (143, 16))
    d.text('Select high (default): 0.55 V x (1 + 51k / (22k || 20k)) = 3.23 V', 82, 30.3)
    d.text('Select low: 0.55 V x (1 + 51k / 22k) = 1.83 V. 1k brings the rail down in 1 ms.', 82, 31.5)

    d.block('Level translation and card (HW-30, HW-31)', 7, 36, 158, 88)

    def supply_pins(t):
        d.wire(t.ref + '.VCCA', (46, None))
        d.power('+3V3', (46, d.pin(t.ref + '.VCCA')[1]))
        d.wire(t.ref + '.VCCB', (54, None))
        d.label('SD_VIO', (54, d.pin(t.ref + '.VCCB')[1]))
        d.gnd(t.ref + '.GND')
        for pin in ('1~{OE}', '2~{OE}'):
            d.wire(f'{t.ref}.{pin}', (43, None))
        y = d.pin(t.ref + '.1~{OE}')[1]
        d.wire((43, y), (43, y + 1))
        d.power('GND', (43, y), 'L')

    # CLK and CMD use one half each of the same part, so clock, command and data have matched delays.
    cc = d.add(Part(ref('U'), 'Logic_LevelTranslator:SN74AVC4T245PW', 'SN74AVC4T245',
                    {'VCCA': '+3V3', 'VCCB': 'SD_VIO', '1DIR': 'SD_CMD_DIR', '2DIR': '+3V3', '1~{OE}': 'GND',
                     '2~{OE}': 'GND', '1A1': 'SD_CMD', '1A2': 'SD_NC_A', '2A1': 'SD_CLK_R', '2A2': 'SD_NC_A',
                     '1B1': 'SD_CMD_C', '1B2': 'SD_NC_B', '2B1': 'SD_CLK_B', '2B2': None, 'GND': 'GND'},
                    'Package_SO:TSSOP-16_4.4x5mm_P0.65mm', 'C81461', 'SN74AVC4T245PWR',
                    note='CLK host to card; CMD, DIR high: host to card'))
    d.put(cc, 50, 50, fields=(4.4, -4.2))
    supply_pins(cc)
    d.wire(cc.ref + '.2DIR', (41, None))
    d.power('+3V3', (41, 49), 'L')
    d.wire(cc.ref + '.1DIR', (33, None))
    d.label('SD_CMD_DIR', (33, 48), 'L', 'input')
    hang(d, R('4.7k', 'SD_CMD_DIR', 'GND'), 34, 48)
    d.label('SD_CLK_R', cc.ref + '.2A1', 'L')
    rs = d.add(R('33', 'SD_CLK', 'SD_CLK_R', note='Series termination of the clock from the processor', name='R168'))
    d.put(rs, 22, 53, 90, fields='inline')
    d.wire(rs.ref + '.1', (18, None))
    d.label('SD_CLK', (18, 53), 'L', 'input')
    d.wire(rs.ref + '.2', (25, None))
    d.label('SD_CLK_R', (25, 53))
    d.wire(cc.ref + '.1A2', (37, None), (None, 54))
    d.label('SD_CMD', cc.ref + '.1A1', 'L', 'bidirectional')
    d.label('SD_CMD_C', cc.ref + '.1B1')
    rc = d.add(R('33', 'SD_CLK_B', 'SD_CLK_C', note='Series termination of the card clock'))
    d.put(rc, 68, 53, 90, fields='inline')
    d.wire(cc.ref + '.2B1', rc.ref + '.1')
    d.label('SD_CLK_B', (58, 53))
    d.wire(rc.ref + '.2', (71, None))
    d.label('SD_CLK_C', (71, 53))
    for net, pin, x in (('SD_NC_A', '2A2', 37), ('SD_NC_B', '1B2', 62)):
        y = d.pin(f'{cc.ref}.{pin}')[1]
        d.wire(f'{cc.ref}.{pin}', (x, None))
        hang(d, R('10k', net, 'GND', note='Holds the unused channel inputs'), x, 54)
        if x > 50:
            d.wire((x, y), (x, 54))
        d.label(net, (x, 52))
    dat = d.add(Part(ref('U'), 'Logic_LevelTranslator:SN74AVC4T245PW', 'SN74AVC4T245',
                     {'VCCA': '+3V3', 'VCCB': 'SD_VIO', '1DIR': 'SD_DAT_DIR', '2DIR': 'SD_DAT_DIR', '1~{OE}': 'GND',
                      '2~{OE}': 'GND', '1A1': 'SD_D3', '1A2': 'SD_D2', '2A1': 'SD_D1', '2A2': 'SD_D0',
                      '1B1': 'SD_D3_C', '1B2': 'SD_D2_C', '2B1': 'SD_D1_C', '2B2': 'SD_D0_C', 'GND': 'GND'},
                     'Package_SO:TSSOP-16_4.4x5mm_P0.65mm', 'C81461', 'SN74AVC4T245PWR',
                     note='DAT0-3, DIR high: host to card'))
    d.put(dat, 50, 78, fields=(4.4, -4.2))
    supply_pins(dat)
    for k, pin in enumerate(('2A2', '2A1', '1A2', '1A1')):
        d.label(f'SD_D{k}', f'{dat.ref}.{pin}', 'L', 'bidirectional')
        d.label(f'SD_D{k}_C', f'{dat.ref}.{pin.replace("A", "B")}')
    d.wire(dat.ref + '.1DIR', (42, None), (None, 77))
    d.wire(dat.ref + '.2DIR', (33, None))
    d.label('SD_DAT_DIR', (33, 77), 'L', 'input')
    hang(d, R('4.7k', 'SD_DAT_DIR', 'GND'), 35, 77)

    d.add(Part('J30', 'Connector:SD_Card_Receptacle', 'SD card',
               {'CD/DAT3': 'SD_D3_C', 'CMD': 'SD_CMD_C', 'VSS': 'GND', 'VDD': 'SD_VDD', 'CLK': 'SD_CLK_C', 'DAT0': 'SD_D0_C', 'DAT1': 'SD_D1_C',
                'DAT2': 'SD_D2_C', 'CARD_DETECT': 'SD_CD_N', 'WRITE_PROTECT': 'SD_WP', 'SHELL': 'GND'},
               'scsi-spork:Hanbo_SD-111_SD_PushPush', 'C410353', 'SD-111',
               note='Push-push socket; 10067847-001RLF (LCSC C569097) fits too', extra={'Alternative': 'C569097'}))
    d.put('J30', 104, 58, fields=(2, 6.2))
    for pin, net in (('DAT0', 'SD_D0_C'), ('DAT1', 'SD_D1_C'), ('DAT2', 'SD_D2_C'), ('CD/DAT3', 'SD_D3_C'), ('CLK', 'SD_CLK_C'), ('CMD', 'SD_CMD_C')):
        d.label(net, 'J30.' + pin, 'L')
    d.label('SD_VDD', 'J30.VDD', 'U')
    d.gnd('J30.VSS')
    d.wire('J30.SHELL', (96, None), (None, 64))
    d.gnd((96, 64))
    # the switches close to ground: card detect with a card, write protect with a card whose slider is at write
    d.wire('J30.CARD_DETECT', (118, None))
    d.label('SD_CD_N', (118, 54), 'R', 'output')
    d.put(d.add(R('10k', '+3V3', 'SD_CD_N')), 114, 52.5)
    d.power('+3V3', (114, 51))
    d.wire('J30.WRITE_PROTECT', (112, None), (None, 60), (118, None))
    d.label('SD_WP', (118, 60), 'R', 'output')
    d.put(d.add(R('10k', '+3V3', 'SD_WP', name='R133')), 115, 58.5)
    d.power('+3V3', (115, 57))
    xs = [130 + 5 * k for k in range(5)]
    d.wire((xs[0], 47), (xs[-1], 47))
    d.wire((xs[0], 47), (128, 47))
    d.label('SD_VIO', (128, 47), 'L')
    for x, net in zip(xs, ('SD_CMD_C', 'SD_D0_C', 'SD_D1_C', 'SD_D2_C', 'SD_D3_C')):
        r = d.add(R('47k', 'SD_VIO', net))
        d.put(r, x, 48.5)
        d.label(net, r.ref + '.2', 'D')
    for x0, net in ((92, '+3V3'), (112, 'SD_VIO')):
        d.wire((x0, 76), (x0 + 5, 76))
        for k in range(2):
            hang(d, C('100n', net), x0 + 5 * k, 76)
        if net == '+3V3':
            d.power(net, (x0, 76))
        else:
            d.label(net, (x0, 76), 'U')
    d.text('One pair per translator.', 92, 82.5)
    d.text('DIR high: host to card; low (default): card to host.', 92, 85)


# ---------------------------------------------------------------------------
def wifi(d, title='Wi-Fi, assembly option: RM2 or Ethernet (HW-41, HW-46)', populate='RM2 or the Ethernet parts (HW-46)', dnp=False):
    """HW-41"""
    d.block(title, 62, 45, 112, 70)
    m = d.add(Part('M1', RM2, 'RM2', {'SCLK': 'NET_SCK', 'DATA_IN': 'NET_MISO', 'DATA_OUT': 'WL_DO', 'CS': 'NET_CS',
                                      '~{IRQ}': 'WL_IRQ', 'WL_ON': 'WL_ON', 'BT_ON': 'WL_ON', 'VIN': '+3V3',
                                      'VDDIO': '+3V3', 'GPIO0': None, 'GPIO1': None, 'GPIO2': None, 'NC': None,
                                      'GND': 'GND'},
                   'scsi-spork:RMC20452T', '', 'RMC20452T',
                   dnp=dnp, extra={'Populate': populate, 'Source': 'Not stocked by LCSC; Raspberry Pi SC1169 (DigiKey, Pimoroni)'}))
    d.put(m, 91, 58, fields=(-4, -8.6))
    d.label('NET_SCK', 'M1.SCLK', 'L', 'input')
    d.label('NET_CS', 'M1.CS', 'L', 'input')
    d.wire('M1.DATA_IN', (74, None))
    d.label('NET_MISO', (74, 55), 'L', 'bidirectional')
    for pin, val, net in (('DATA_OUT', '470', 'WL_DO'), ('~{IRQ}', '10k', 'WL_IRQ')):
        yy = d.pin('M1.' + pin)[1]
        r = d.add(R(val, net, 'NET_MISO'))
        d.put(r, 79, yy, 270, fields='inline')
        d.wire('M1.' + pin, r.ref + '.1')
        d.wire(r.ref + '.2', (76, None), (None, 55))
        d.label(net, (81.5, yy))
    d.wire('M1.WL_ON', (83, None))
    d.wire('M1.BT_ON', (83, None), (None, 61))
    d.label('WL_ON', (83, 61), 'L', 'input')
    d.wire('M1.1', 'M1.21')
    d.gnd('M1.1')
    d.wire('M1.VIN', (108, None))
    d.wire('M1.VDDIO', (98, None), (None, 52))
    d.power('+3V3', (99.5, 52))
    hang(d, C('10u', '+3V3'), 102, 52)
    hang(d, C('100n', '+3V3'), 108, 52)


# ---------------------------------------------------------------------------
def inout(pr):
    s = pr.sheet('io', 'I/O, RTC, wireless', 'A3')
    pr.boxed |= {'WL_ON', 'DIRECT_N'}
    pr.boxed |= {f'{n}{k}' for n, c in (('SP', 4), ('REV', 3)) for k in range(c)}
    d = Drawing(s)
    optional = {'Populate': 'optional'}

    # HW-62
    d.block('I/O expanders (HW-62)', 7, 8, 98, 43)
    common = {'~{INT}': 'IRQ_N', 'A1': 'GND', '~{RESET}': 'EXP_RST_N', 'V_{SS}': 'GND', 'V_{DD}': '+3V3',
              'SCL': 'I2C_SCL', 'SDA': 'I2C_SDA'}
    ports = (
        (['TERM_EN_N', 'TPWR_EN', 'ARB_A0', 'ARB_A1', 'ARB_A2', 'SD_PWR_EN', 'SD_VSEL_3V3', 'LED_STATUS_N'],
         ['LED_ACT_N', 'WL_ON', 'ETH_RST_N', 'AMP_SD_N', 'ILIM_FULL', 'DUT12_EN', 'DUT5_EN', 'SP0']),
        (['SD_CD_N', 'SD_WP', 'DRV_PRESENT', 'USB_PRESENT', 'ACSI_ID_N', 'DUT_PG', 'DIRECT_N', None],
         [None, None, 'REV0', 'REV1', 'REV2', 'SP1', 'SP2', 'SP3']))
    outputs = set(ports[0][0] + ports[0][1])
    for k, (p0, p1) in enumerate(ports):
        pins = dict(common, A0='+3V3' if k else 'GND')
        pins.update({f'IO0_{i}': n for i, n in enumerate(p0)})
        pins.update({f'IO1_{i}': n for i, n in enumerate(p1)})
        u = d.add(Part(ref('U'), 'Interface_Expansion:PCA9539xPW', 'PCA9539PW', pins,
                       'Package_SO:TSSOP-24_4.4x7.8mm_P0.65mm', 'C129516', 'PCA9539PW',
                       note=f'I2C address 0x7{4 + k}'))
        x = 31 + 46 * k
        d.put(u, x, 29, fields=(1.0, 10.4))
        for port, names in enumerate((p0, p1)):
            for i, n in enumerate(names):
                if n is None:
                    continue
                d.label(n, f'{u.ref}.IO{port}_{i}', 'R',
                        'bidirectional' if n.startswith('SP') else 'output' if n in outputs else 'input')
        d.label('I2C_SCL', u.ref + '.SCL', 'L', 'input')
        d.label('I2C_SDA', u.ref + '.SDA', 'L', 'bidirectional')
        d.label('IRQ_N', u.ref + '.~{INT}', 'L', 'output')
        d.label('EXP_RST_N', u.ref + '.~{RESET}', 'L', 'input')
        for pin, net in (('A0', pins['A0']), ('A1', 'GND')):
            d.wire(f'{u.ref}.{pin}', (x - 6.5, None))
            d.power(net, (x - 6.5, d.pin(f'{u.ref}.{pin}')[1]), 'L')
        d.wire(u.ref + '.V_{DD}', (None, 17.5), (x - 17, None))
        d.power('+3V3', (x, 17.5))
        hang(d, C('100n', '+3V3'), x - 17, 17.5)
        d.gnd(u.ref + '.V_{SS}')
        d.text(f'0x7{4 + k}', x - 1, 29, size=2)

    d.block('I2C pull-ups and Qwiic', 100, 8, 158, 43)
    d.add(Part('J42', 'Connector_Generic:Conn_01x04', 'Qwiic', {1: 'GND', 2: '+3V3', 3: 'I2C_SDA', 4: 'I2C_SCL'},
               'Connector_JST:JST_SH_BM04B-SRSS-TB_1x04-1MP_P1.00mm_Vertical', 'C51940129', 'XY-BM04B-SRSS-TB',
               note='Top entry'))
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
    r = d.add(R('10k', '+3V3', 'IRQ_N'))
    d.put(r, 118, 31.5)
    d.power('+3V3', (118, 30))
    d.wire(r.ref + '.2', (121, None))
    d.label('IRQ_N', (121, 33), 'R', 'output')
    # Safe states while the expanders are in reset (HW-62).
    for k, net in enumerate(('WL_ON', 'AMP_SD_N', 'ILIM_FULL', 'TPWR_EN')):
        pd = d.add(R('100k', net, 'GND'))
        d.put(pd, 134 + 6 * k, 34.5)
        d.gnd((134 + 6 * k, 36))
        d.label(net, pd.ref + '.1', 'U', 'input')
    d.text('Other devices: RTC 0x51, power monitor 0x40, ADC 0x48.', 102, 39)
    d.text('The pull-downs hold their functions off while the expanders are in reset.', 102, 40.2)

    # HW-63
    d.block('RTC, assembly-optional (HW-63)', 7, 45, 60, 70)
    u = d.add(Part(ref('U'), 'Timer_RTC:PCF8563T', 'PCF8563T',
                   {'OSCI': 'RTC_OSCI', 'OSCO': 'RTC_OSCO', '~{INT}': None, 'VSS': 'GND', 'SDA': 'I2C_SDA',
                    'SCL': 'I2C_SCL', 'CLKO': None, 'VDD': 'RTC_VDD'},
                   'Package_SO:SOIC-8_3.9x4.9mm_P1.27mm', 'C7440', 'PCF8563T/5,518', extra=optional,
                   note='RTC, I2C address 0x51'))
    d.put(u, 32, 62, fields=(1.0, 4.4))
    y = d.add(Part(ref('Y'), 'Device:Crystal', '32.768kHz', {1: 'RTC_OSCI', 2: 'RTC_OSCO'},
                   'Crystal:Crystal_SMD_3215-2Pin_3.2x1.5mm', 'C97606', 'SC-32S32.768kHz20PPM12.5pF', extra=optional))
    d.put(y, 19, 62, 270, fields=(1.6, -0.4))
    d.wire(u.ref + '.OSCI', (12, None))
    d.wire((19, 60), y.ref + '.1')
    d.wire(u.ref + '.OSCO', (19, None), y.ref + '.2')
    ct = C('22p', 'RTC_OSCI', note='With the internal 25 pF at OSCO: 12.5 pF crystal load')
    ct.extra = optional
    hang(d, ct, 12, 60)
    d.label('RTC_OSCI', (21, 60))
    d.label('RTC_OSCO', (21, 64))
    d.gnd(u.ref + '.VSS')
    d.label('I2C_SCL', u.ref + '.SCL', 'R', 'input')
    d.label('I2C_SDA', u.ref + '.SDA', 'R', 'bidirectional')
    dd = d.add(Part(ref('D'), 'Diode:BAT54C', 'BAT54C', {1: '+3V3', 2: 'VBAT', 3: 'RTC_VDD'},
                    'Package_TO_SOT_SMD:SOT-23', 'C22466350', 'BAT54C', extra=optional))
    d.put(dd, 50, 53, 270, fields=(1.4, -0.4))
    d.power('+3V3', dd.ref + '.1')
    bt = d.add(Part(ref('BT'), 'Device:Battery_Cell', 'CR1220', {'+': 'VBAT', '-': 'GND'},
                    'scsi-spork:Kinghelm_KH-CR1220-2_TopLoad', 'C5365933', 'KH-CR1220-2', extra=optional))
    d.put(bt, 50, 60, fields=(1.4, -1.6))
    d.wire(dd.ref + '.2', bt.ref + '.1')
    d.label('VBAT', (50, 57))
    d.gnd(bt.ref + '.2')
    d.wire(u.ref + '.VDD', (None, 53), dd.ref + '.3')
    cv = C('100n', 'RTC_VDD')
    cv.extra = optional
    d.wire((32, 53), (25, 53))
    hang(d, cv, 25, 53)
    d.put(d.add(flag('RTC_VDD')), 37, 53)
    d.label('RTC_VDD', (40, 53))

    wifi(d)

    # HW-72
    d.block('Board revision (HW-72)', 114, 55, 158, 70)
    ref('R')  # R133 is unused
    for k in range(3):
        x = 122 + 11 * k
        pu = d.add(R('10k', '+3V3', f'REV{k}'))
        st = d.add(Part(ref('R'), 'Device:R', '0', {1: f'REV{k}', 2: 'GND'}, 'Resistor_SMD:R_0402_1005Metric',
                        'C17168', '0402WGF0000TCE', dnp=True, note='Revision strap, not fitted on rev A'))
        d.put(pu, x, 60.5)
        d.power('+3V3', (x, 59))
        d.wire((x, 62), (x, 63))
        d.put(st, x, 64.5)
        d.gnd((x, 66))
        d.label(f'REV{k}', (x, 62.5))
    d.text('Rev A: no strap fitted (111).', 144, 69)

    # HW-65
    d.block('Expansion header (HW-65)', 7, 72, 84, 96)
    exp = {1: '+3V3', 2: 'VSYS', 3: 'I2C_SDA', 4: 'I2C_SCL', 5: 'IRQ_N', 6: 'UART_TX', 7: 'SP0', 8: 'SP1', 9: 'SP2',
           10: 'SP3', 11: 'GND', 12: 'GND'}
    d.add(Part('J41', 'Connector_Generic:Conn_02x06_Odd_Even', 'Expansion', exp,
               'Connector_PinHeader_2.54mm:PinHeader_2x06_P2.54mm_Vertical', 'C492423', 'PZ254V-12-12P'))
    d.put('J41', 45, 83, fields=(-1, -4.4))
    for num, net in exp.items():
        side = 'L' if num % 2 else 'R'
        if net in ('GND', '+3V3', 'VSYS'):
            d.power(net, f'J41.{num}', side)
        else:
            d.label(net, f'J41.{num}', side, 'bidirectional')

    d.block('Mounting holes', 86, 72, 116, 96)
    for k in range(6):
        h = d.add(Part(f'H{k + 1}', 'Mechanical:MountingHole_Pad', '6-32', {1: 'GND'},
                       'scsi-spork:MountingHole_6-32_Pad', in_bom=False,
                       note='Bottom screw position of a 3.5 inch drive'))
        d.put(h, 90 + 4.8 * k, 83, fields=(-1, -2.6))
        d.gnd(f'H{k + 1}.1')


    d.block('Direct mode jumper (HW-68)', 118, 72, 158, 96)
    d.add(Part('JP2', 'Connector_Generic:Conn_01x03', 'DIRECT ON/OFF', {1: 'GND', 2: 'DIRECT_N', 3: None},
               'Connector_PinHeader_2.54mm:PinHeader_1x03_P2.54mm_Vertical', 'C2937625', 'PZ254V-11-03P'))
    d.put('JP2', 147, 84, fields=(-1, -3.2))
    r = d.add(R('10k', '+3V3', 'DIRECT_N'))
    d.put(r, 135, 80.5)
    d.power('+3V3', (135, 79))
    d.wire(r.ref + '.2', (None, 84), 'JP2.2')
    d.label('DIRECT_N', (126, 84), 'L', 'output')
    d.wire((126, 84), (135, 84))
    d.wire('JP2.1', (143, None))
    d.power('GND', (143, d.pin('JP2.1')[1]), 'L')
    d.text('1-2: direct mode, whole card as one disk. 2-3: parked.', 120, 92)


# ---------------------------------------------------------------------------
def dut_power(pr):
    s = pr.sheet('dut_power', 'DUT power', 'A3')
    d = Drawing(s)
    d.block('Switched drive power for the device under test (HW-81)', 7, 8, 104, 65)

    def connector(name, value, v12, v5, note):
        return d.add(Part(name, 'Connector_Generic:Conn_01x04', value, {1: v12, 2: 'GND', 3: 'GND', 4: v5},
                          'scsi-spork:TE_350211-1_1x04_P5.08mm_Vertical', 'C305826', '350211-1', note=note))

    connector('J51', 'Power out', 'DUT_12V', 'DUT_5V', 'To the drive under test')
    d.put('J51', 99, 17, fields=(-1, -3.2))
    for name, x, side in (('J51', 96, 'L'),):
        for num in ('2', '3'):
            d.wire(f'{name}.{num}', (x, None))
        d.wire((x, 17), (x, 18))
        d.power('GND', (x, 18), side)
    y5 = 42
    for y, net in ((16, 'DRV_12V_IN'), (y5, 'DRV_5V_IN')):
        d.label(net, (18, y), 'L', 'input')
    d.text('From the drive power', 9, 19)
    d.text('connector J10.', 9, 20.2)
    d.wire((91, y5), (91, 19), 'J51.4')

    def channel(y, x0, x1, volts, en, pg, tvs, rilm, pgth, limit):
        vin, vsw, vout = f'DRV_{volts}_IN', f'DUT_{volts}_SW', f'DUT_{volts}'
        u = d.add(Part(ref('U'), TPS25947, 'TPS259474LRPWR',
                       {'IN': vin, 'OUT': vsw, 'EN/UVLO': en, 'OVLO': 'GND', 'PG': 'DUT_PG', 'PGTH': pg + 'TH',
                        'DVDT': en + '_DVDT', 'ILM': en + '_ILM', 'ITIMER': en + '_ITMR', 'GND': 'GND'},
                       'scsi-spork:Texas_RPW0010A_VQFN-HR-10_2x2mm', 'C2864845', 'TPS259474LRPWR', note=limit))
        d.put(u, 49, y + 7.5, fields=(-3, -10.3))
        d.wire((x0, y), u.ref + '.IN')
        d.put(d.add(flag(vin)), 23, y)
        lcsc, mpn = tvs
        hang(d, Part(ref('D'), 'Diode:' + mpn.split('/')[0], mpn.split('/')[0], {1: vin, 2: 'GND'},
                     'Diode_SMD:D_SMA', lcsc, mpn, note='Clamps the input when the eFuse cuts off'), 32, y, angle=270)
        hang(d, C('10u/25V', vin), 39, y)
        d.wire(u.ref + '.EN/UVLO', (38, None))
        d.label(en, (38, y + 6), 'L', 'input')
        hang(d, R('100k', en, 'GND'), 41, y + 6)
        d.wire(u.ref + '.OVLO', (44, None))
        d.gnd((44, y + 11))
        d.gnd(u.ref + '.GND')
        r = d.add(R('0.02', vsw, vout, size='1206', note='INA3221 shunt'))
        d.put(r, 82, y, 90)
        d.wire(u.ref + '.OUT', r.ref + '.1')
        d.wire(r.ref + '.2', (x1, None))
        d.label(vsw, (74, y))
        d.label(vout, (84, y))
        rt, rb = d.add(R(pgth[0], vsw, pg + 'TH'), R(pgth[1], pg + 'TH', 'GND'))
        d.put(rt, 60, y + 1.5)
        d.put(rb, 60, y + 4.5)
        d.gnd((60, y + 6))
        d.wire(u.ref + '.PGTH', (60, None))
        d.label(pg + 'TH', (53.5, y + 3))
        hang(d, C('10u/25V', vsw), 65, y)
        hang(d, Part(ref('D'), 'Device:D_Schottky', 'SS34', {'K': vsw, 'A': 'GND'}, 'Diode_SMD:D_SMA', 'C8678',
                     'SS34', note='Clamps the output when the eFuse cuts off'), 70, y, angle=270)
        if volts == '12V':
            pu = d.add(R('10k', '+3V3', 'DUT_PG'))
            d.put(pu, 76, y + 6.5)
            d.power('+3V3', (76, y + 5))
        d.wire(u.ref + '.PG', (78, None))
        d.label('DUT_PG', (78, y + 8), 'R', 'output')
        for pin, net, part, x in (('DVDT', en + '_DVDT', C('3.3n', en + '_DVDT'), 78),
                                  ('ILM', en + '_ILM', R(rilm, en + '_ILM', 'GND'), 70),
                                  ('ITIMER', en + '_ITMR', C('10n', en + '_ITMR'), 63)):
            d.wire(f'{u.ref}.{pin}', (x, None))
            yy = d.pin(f'{u.ref}.{pin}')[1]
            hang(d, part, x, yy)
            d.label(net, (54, yy))

    channel(16, 18, 97, '12V', 'DUT12_EN', 'DUT12_PG', ('C19077535', 'SMAJ15A'), '1k', ('100k', '12k'), '12 V, 3.3 A')
    channel(y5, 18, 91, '5V', 'DUT5_EN', 'DUT5_PG', ('C19077523', 'SMAJ5.0A'), '1.5k', ('27k', '10k'), '5 V, 2.2 A')

    d.block('Power monitor', 106, 8, 158, 38)
    u = d.add(Part(ref('U'), 'Power_Management:INA3221', 'INA3221',
                   {'IN+1': 'DUT_12V_SW', 'IN-1': 'DUT_12V', 'IN+2': 'DUT_5V_SW', 'IN-2': 'DUT_5V', 'IN+3': 'VSYS_IN',
                    'IN-3': 'VSYS', 'GND': 'GND', 'VS': '+3V3', 'VPU': '+3V3', 'A0': 'GND', 'SCL': 'I2C_SCL',
                    'SDA': 'I2C_SDA', 'WARNING': None, 'CRITICAL': None, 'PV': None, 'TC': None, 'EP': 'GND'},
                   'scsi-spork:Texas_RGV0016A_VQFN-16-1EP_4x4mm_P0.65mm_EP2.1x2.1mm', 'C181255', 'INA3221AIRGVR',
                   note='DUT 12 V, DUT 5 V and board VSYS monitor, address 0x40'))
    d.put(u, 130, 24, fields=(2.6, 6.4))
    for pin in ('IN+1', 'IN-1', 'IN+2', 'IN-2', 'IN+3'):
        d.label(u.nets[next(p['number'] for p in u.sym.pins if p['name'] == pin)], f'{u.ref}.{pin}', 'L', 'input')
    d.power('VSYS', u.ref + '.IN-3', 'L')
    d.label('I2C_SDA', u.ref + '.SDA', 'R', 'bidirectional')
    d.label('I2C_SCL', u.ref + '.SCL', 'R', 'input')
    d.power('GND', u.ref + '.A0', 'R')
    d.wire(u.ref + '.VS', (None, 15), (143, 15))
    d.wire(u.ref + '.VPU', (None, 15))
    d.power('+3V3', (129, 15))
    hang(d, C('100n', '+3V3'), 143, 15)
    d.wire(u.ref + '.GND', u.ref + '.EP')
    d.gnd(u.ref + '.GND')
    d.text('Address 0x40. 20 mR shunts, 8 A full scale.', 108, 36.5)

    d.text('Outputs stay off until the firmware enables them.', 108, 43)
    d.text('Circuit breaker: 3.3 A at 12 V, 2.2 A at 5 V, after 8 ms over the limit; latches off.', 108, 44.2)
    d.text('Reset a latched fault with EN low.', 108, 45.4)
    d.text('Ramp-up: 12 V in 20 ms, 5 V in 8 ms (3.3 nF at DVDT).', 108, 46.6)
    d.text('DUT_PG is high when both outputs are good: above 11.2 V and 4.4 V.', 108, 47.8)
