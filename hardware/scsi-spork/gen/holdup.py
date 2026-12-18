"""Hold-up sheet: input current limiter, supercapacitor converter, power-fail and reserve comparators."""
from draw import Drawing
from parts import C, R, ref
from sch import Part, box_symbol

PI, PO, IN, OD, PAS = 'power_in', 'power_out', 'input', 'open_collector', 'passive'
_ = None
TPS2553 = box_symbol('TPS2553DBV', left=[('1', 'IN', PI), _, _, ('3', 'EN', IN)],
                     right=[('6', 'OUT', PO), _, _, ('4', '~{FAULT}', OD), _, ('5', 'ILIM', PAS)],
                     bottom=[_, _, ('2', 'GND', PI)], width=15.24,
                     description='Adjustable current-limited power switch with reverse-voltage protection')
TPS61094 = box_symbol('TPS61094DSS',
                      left=[('4', 'VIN', PI), _, _, ('3', 'EN', IN), ('2', 'MODE', IN)] + [_] * 4 +
                           [('5', 'SW', PAS), _, _, ('6', 'SUP', PAS)],
                      right=[('9', 'VOUT', PAS), ('10', 'VOUT', PAS), _, _, ('1', 'OSEL', PAS), _, ('12', 'VCHG', PAS), _,
                             ('11', 'ICHG', PAS)],
                      bottom=[_, _, ('8', 'AGND', PI), ('7', 'PGND', PI), ('13', 'EP', PAS)], width=15.24,
                      description='Bidirectional buck-boost converter with bypass for supercapacitor backup')
TLV3011 = box_symbol('TLV3011DBV', left=[('3', 'IN+', IN), _, _, ('4', 'IN-', IN), _, ('5', 'REF', PAS)],
                     right=[_, ('1', 'OUT', OD)], top=[_, _, ('6', 'V+', PI)], bottom=[_, _, ('2', 'V-', PI)],
                     width=15.24, description='Open-drain comparator with 1.242 V reference')


def build(pr):
    s = pr.sheet('holdup', 'Hold-up and power-fail', 'A3')
    d = Drawing(s)

    def hang(part, x, y, **kw):
        d.add(part)
        d.put(part, x, y + 1.5, **kw)
        d.gnd((x, y + 3))
        return part

    d.block('Input limiter and hold-up converter (HW-53 to HW-53b, HW-55)', 7, 8, 158, 44)
    y0 = 17
    # --- limiter ---------------------------------------------------------------------------
    lim = d.add(Part(ref('U'), TPS2553, 'TPS2553DBVR', {'IN': 'VSYS', 'EN': 'VSYS', 'OUT': 'VLIM', '~{FAULT}': None,
                                                        'ILIM': 'LIM_SET', 'GND': 'GND'},
                     'Package_TO_SOT_SMD:SOT-23-6', 'C55266', 'TPS2553DBVR', note='Input current limit of the backed rail'))
    d.put(lim, 28, y0 + 2.5, fields='above')
    d.power('VSYS', (13, y0))
    hang(C('10u/25V', 'VSYS'), 13, y0)
    d.wire((13, y0), lim.ref + '.IN')
    d.wire(lim.ref + '.EN', (21, None), (None, y0))
    d.gnd(lim.ref + '.GND')
    r1 = hang(R('75k', 'LIM_SET', 'GND', note='TERMPWR limit: 314-397 mA'), 36, y0 + 5)
    r2 = d.add(R('27k', 'LIM_SET', 'LIM_SEL', note='In parallel with 75k: 1.2-1.4 A'))
    d.put(r2, 43, y0 + 6.5)
    d.wire(lim.ref + '.ILIM', (43, None))
    d.label('LIM_SET', (37, y0 + 5))
    q = d.add(Part(ref('Q'), 'Transistor_FET:2N7002', '2N7002', {'G': 'ILIM_FULL', 'S': 'GND', 'D': 'LIM_SEL'},
                   'Package_TO_SOT_SMD:SOT-23', 'C8545', '2N7002'))
    d.put(q, 44, y0 + 11, mirror=True, fields=(0.6, 0.8))
    d.wire(r2.ref + '.2', q.ref + '.D')
    d.label('LIM_SEL', (43, y0 + 8.5), 'L')
    d.gnd(q.ref + '.S')
    d.wire(q.ref + '.G', (48, None))
    d.label('ILIM_FULL', (48, y0 + 11), 'R', 'input')
    # --- converter -------------------------------------------------------------------------
    u = d.add(Part(ref('U'), TPS61094, 'TPS61094DSSR',
                   {'VIN': 'VLIM', 'EN': 'HOLD_EN', 'MODE': 'HOLD_EN', 'SW': 'HOLD_SW', 'SUP': 'VCAP', '9': 'VBK',
                    '10': 'VBK', 'OSEL': 'HOLD_OSEL', 'VCHG': 'HOLD_VCHG', 'ICHG': 'HOLD_ICHG', 'AGND': 'GND',
                    'PGND': 'GND', 'EP': 'GND'},
                   'scsi-spork:WSON-12-1EP_3x2mm_P0.5mm_EP1x2.65', 'C3034939', 'TPS61094DSSR',
                   note='Bypass, charger and boost converter of the supercapacitor'))
    d.put(u, 96, y0 + 6, fields='above')
    d.wire(lim.ref + '.OUT', u.ref + '.VIN')
    d.label('VLIM', (50, y0))
    hang(C('10u/25V', 'VLIM'), 58, y0)
    dio = d.add(Part(ref('D'), 'Diode:BAT54C', 'BAT54C', {1: 'VBK', 2: 'VLIM', 3: 'HOLD_EN'},
                     'Package_TO_SOT_SMD:SOT-23', 'C22466350', 'BAT54C', note='Keeps the converter on from its own output'))
    d.put(dio, 78, y0 + 3, 90, fields=(-4.6, -0.4))
    d.power('VBK', dio.ref + '.1', 'D')
    d.wire(dio.ref + '.3', u.ref + '.EN')
    d.wire(u.ref + '.MODE', (90, None), (None, y0 + 3))
    hang(R('1M', 'HOLD_EN', 'GND'), 84, y0 + 3)
    d.label('HOLD_EN', (80.5, y0 + 3))
    # Lite build: the link takes the place of the converter. Never fit both.
    link = d.add(Part(ref('R'), 'Device:R', '0', {1: 'VLIM', 2: 'VBK'}, 'Resistor_SMD:R_1206_3216Metric', 'C17888',
                      '1206W4F0000T5E', dnp=True, note='Bypass of the hold-up converter, lite build only'))
    d.put(link, 95, 11.8, 90)
    d.wire((87, y0), (87, 11.8), link.ref + '.1')
    d.wire(link.ref + '.2', (102, 11.8), (102, y0))
    d.text('Lite build: fit this link, leave out the converter.', 104, 12.2)
    ind = d.add(Part(ref('L'), 'Device:L', '2.2u', {1: 'VCAP', 2: 'HOLD_SW'}, 'Inductor_SMD:L_Changjiang_FNR4030S',
                     'C167869', 'FNR4030S2R2MT'))
    yb = y0 + 12
    d.put(ind, 82, yb - 3, 90)
    d.wire(ind.ref + '.2', u.ref + '.SW')
    d.label('HOLD_SW', (86, yb - 3))
    d.wire(ind.ref + '.1', (76, None), (None, yb))
    d.wire(u.ref + '.SUP', (62, None))
    d.label('VCAP', (64, yb))
    cell = Part(ref('C'), 'Device:C_Polarized', '10F 2.7V', {1: 'VCAP', 2: 'GND'},
                'scsi-spork:EDLC_D10.0mm_L30.0mm_P5.00mm_Horizontal', '', 'HV1030-2R7106-R',
                extra={'Populate': 'optional', 'Source': 'Not stocked by LCSC; Eaton, from DigiKey'},
                note='Hold-up cell: EDLC, at most 0.1 ohm ESR')
    hang(cell, 62, yb)
    hang(C('10u', 'VCAP'), 70, yb)
    d.wire(u.ref + '.9', (102, None), (None, y0 + 1), u.ref + '.10')
    d.wire((102, y0), (138, y0))
    for x in (118, 123, 128):
        hang(C('22u', 'VBK'), x, y0)
    f = d.add(Part(ref('#FLG'), 'power:PWR_FLAG', 'PWR_FLAG', {1: 'VBK'}, in_bom=False))
    d.put(f, 134, y0)
    d.power('VBK', (138, y0))
    for pin, net, val, x, note in (('OSEL', 'HOLD_OSEL', '22.1k', 113, 'Boost output 3.7 V'),
                                   ('VCHG', 'HOLD_VCHG', '4.75k', 108, 'Charge to 2.2 V, 81 % of the cell rating'),
                                   ('ICHG', 'HOLD_ICHG', '75k', 103, 'Charge with 250 mA')):
        yy = d.pin(f'{u.ref}.{pin}')[1]
        d.wire(f'{u.ref}.{pin}', (x, None))
        hang(R(val, net, 'GND', note=note), x, yy)
    d.label('HOLD_OSEL', (103.5, y0 + 4))
    d.label('HOLD_VCHG', (101, y0 + 6))
    d.label('HOLD_ICHG', u.ref + '.ICHG')
    d.wire(u.ref + '.AGND', u.ref + '.EP')
    d.gnd(u.ref + '.PGND')
    for k, t in enumerate(('Limit: 0.31-0.40 A (default, TERMPWR); 1.2-1.4 A with ILIM_FULL high.',
                           'Above the limit, input and bank feed the load together.',
                           'Without input the bank feeds VBK at 3.7 V.',
                           'Bank: 2.2 V full, 90 s to charge, 4 s at 2.5 W with',
                           '70 % capacitance. One cell, so no balancing.')):
        d.text(t, 115, 27 + 1.2 * k)

    # --- comparators ------------------------------------------------------------------------------
    def comparator(x, title, src, out, sense, rt, rb, rh, cap, notes):
        d.block(title, x, 46, x + 74, 70)
        y = 58
        c = d.add(Part(ref('U'), TLV3011, 'TLV3011AIDBVR', {'IN+': sense, 'IN-': out[:-2] + '_REF', 'REF': out[:-2] + '_REF',
                                                            'OUT': out, 'V+': '+3V3', 'V-': 'GND'},
                          'Package_TO_SOT_SMD:SOT-23-6', 'C2870632', 'TLV3011AIDBVR'))
        d.put(c, x + 39, y + 2.5, fields=(3.4, 4.0))
        d.power('+3V3', c.ref + '.V+')
        d.gnd(c.ref + '.V-')
        top, bot, hys = d.add(R(rt, src, sense), R(rb, sense, 'GND'), R(rh, sense, out))
        d.put(top, x + 20, y - 1.5)
        d.put(bot, x + 20, y + 1.5)
        d.gnd((x + 20, y + 3))
        d.wire((x + 14, y - 3), (x + 20, y - 3))
        d.label(src, (x + 14, y - 3), 'L', 'input')
        d.wire((x + 13, y), c.ref + '.IN+')
        hang(C(cap, sense), x + 13, y)
        d.label(sense, (x + 21, y))
        d.put(hys, x + 39, y - 5.5, 90, fields='inline')
        d.wire((x + 30, y), (None, y - 5.5), hys.ref + '.1')
        d.wire(hys.ref + '.2', (x + 48, None), (None, y + 1))
        d.wire(c.ref + '.OUT', (x + 52, None))
        d.label(out, (x + 52, y + 1), 'R', 'output')
        d.wire(c.ref + '.IN-', (x + 33, None), (None, y + 5), c.ref + '.REF')
        d.label(out[:-2] + '_REF', (x + 33, y + 3), 'L')
        hang(C('100n', '+3V3'), x + 62, y - 5)
        d.power('+3V3', (x + 62, y - 5))
        for k, t in enumerate(notes):
            d.text(t, x + 2, 67.4 + 1.2 * k)

    comparator(7, 'Power-fail (HW-54)', 'VSYS_IN', 'PFAIL_N', 'PFAIL_IN', '27k', '12k', '1M', '1n',
               ('Low below 3.98 V at the input, high again above 4.07 V (2 % tolerance).',
                'Below it the 2.85 V terminator supply drops out.'))
    comparator(83, 'Reserve (HW-54a)', 'VCAP', 'RESERVE_N', 'RESERVE_IN', '10k', '33k', '330k', '1n',
               ('Low below 1.56 V on the bank, high again above 1.66 V.',
                'Energy left for 1.3 s at 2.5 W with 70 % capacitance.'))

    d.block('Bank voltage to the ADC (HW-56)', 7, 72, 60, 84)
    r = d.add(R('1k', 'VCAP', 'ADC_HOLDUP'))
    d.label('VCAP', (18, 77), 'L')
    d.put(r, 24, 77, 90, fields='inline')
    d.wire((18, 77), r.ref + '.1')
    d.wire(r.ref + '.2', (36, None))
    hang(C('100n', 'ADC_HOLDUP'), 31, 77)
    d.label('ADC_HOLDUP', (36, 77), 'R', 'output')
