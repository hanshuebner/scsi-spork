"""Audio sheet: I2S DAC with a CD audio output, and speaker amplifier (HW-42, HW-42a)."""
from draw import Drawing
from parts import C, R, ref
from sch import Part


def bead(a, b):
    return Part(ref('FB'), 'Device:FerriteBead', '120R', {1: a, 2: b}, 'Inductor_SMD:L_0603_1608Metric', 'C14709',
                'BLM18PG121SN1D')


def build(pr):
    s = pr.sheet('audio', 'Audio', 'A3')
    d = Drawing(s)

    def hang(part, x, y, **kw):
        d.add(part)
        d.put(part, x, y + 1.5, **kw)
        d.gnd((x, y + 3))

    d.block('Stereo DAC with CD audio output (HW-42)', 7, 8, 118, 44)
    u = d.add(Part(ref('U'), 'Audio:PCM5102A', 'PCM5102A',
                   {'CPVDD': 'AUD_3V3', 'AVDD': 'AUD_3V3', 'DVDD': 'AUD_3V3', 'CPGND': 'GND', 'AGND': 'GND', 'DGND': 'GND',
                    'CAPP': 'AUD_CAPP', 'CAPM': 'AUD_CAPM', 'VNEG': 'AUD_VNEG', 'LDOO': 'AUD_LDO', 'OUTL': 'AUD_L',
                    'OUTR': 'AUD_R', 'SCK': 'GND', 'FLT': 'GND', 'DEMP': 'GND', 'FMT': 'GND', 'XSMT': 'AUD_XSMT',
                    'BCK': 'I2S_BCLK', 'DIN': 'I2S_DATA', 'LRCK': 'I2S_LRCLK'},
                   'Package_SO:TSSOP-20_4.4x6.5mm_P0.65mm', 'C107671', 'PCM5102APWR', note='Makes its clock from BCLK'))
    d.put(u, 50, 28, fields=(2.4, 7.4))
    for pin, net in (('LRCK', 'I2S_LRCLK'), ('DIN', 'I2S_DATA'), ('BCK', 'I2S_BCLK')):
        d.label(net, f'{u.ref}.{pin}', 'L', 'input')
    for pin in ('SCK', 'FLT', 'DEMP'):
        d.wire(f'{u.ref}.{pin}', (43, None))
    d.wire((43, 27), (43, 30))
    d.power('GND', (43, 28), 'L')
    d.wire(u.ref + '.FMT', (43, None))
    d.gnd((43, 32))
    rx = d.add(R('10k', 'AUD_3V3', 'AUD_XSMT'))
    d.put(rx, 32, 29.5)
    d.power('AUD_3V3', (32, 28))
    d.wire(u.ref + '.XSMT', (32, None))
    d.label('AUD_XSMT', (34, 31))
    for pin in ('CPVDD', 'DVDD', 'AVDD'):
        d.wire(f'{u.ref}.{pin}', (None, 20))
    d.wire((49, 20), (51, 20))
    d.power('AUD_3V3', (50, 20))
    d.wire(u.ref + '.CPGND', u.ref + '.AGND')
    d.gnd(u.ref + '.DGND')
    fly = d.add(C('2.2u', 'AUD_CAPP', 'AUD_CAPM'))
    d.put(fly, 60, 28.5)
    d.wire(u.ref + '.CAPP', fly.ref + '.1')
    d.wire(u.ref + '.CAPM', fly.ref + '.2')
    d.label('AUD_CAPP', (55.5, 27))
    d.label('AUD_CAPM', (55.5, 30))
    d.wire(u.ref + '.LDOO', (66, None))
    hang(C('1u', 'AUD_LDO'), 66, 32)
    d.label('AUD_LDO', (61, 32))
    d.wire(u.ref + '.VNEG', (60, None))
    hang(C('2.2u', 'AUD_VNEG'), 60, 33)
    d.label('AUD_VNEG', (55.5, 33))
    # line output filter and the CD audio connector of PC sound cards
    j = d.add(Part('J40', 'Connector_Generic:Conn_01x04', 'CD audio', {1: 'AUD_LINE_L', 2: 'GND', 3: 'GND', 4: 'AUD_LINE_R'},
                   'scsi-spork:Molex_70543-0003_1x04_P2.54mm_Vertical', 'C293663', '70543-0003',
                   note='MPC CD audio header: L, G, G, R'))
    d.put(j, 108, 21, fields=(1.2, -0.4))
    d.wire(u.ref + '.OUTL', (70, None), (None, 17))
    d.wire(u.ref + '.OUTR', (72, None))
    for net, line, x, y in (('AUD_L', 'AUD_LINE_L', 70, 17), ('AUD_R', 'AUD_LINE_R', 72, 25)):
        r = d.add(R('470', net, line))
        d.put(r, 80, y, 90, fields='inline')
        d.wire((x, y), r.ref + '.1')
        d.wire(r.ref + '.2', (102, None))
        hang(C('2.2n', line), 90, y)
        d.label(line, (92, y))
        d.label(net, (73, y))
    d.wire((102, 17), (102, d.pin('J40.1')[1]), 'J40.1')
    d.wire((102, 25), (102, d.pin('J40.4')[1]), 'J40.4')
    d.wire('J40.2', (100, None), (None, d.pin('J40.3')[1]), 'J40.3')
    d.gnd((100, d.pin('J40.3')[1]))
    d.text('2.1 V rms full scale, line level for the CD input of a sound card.', 76, 40)

    d.block('3.3 V for the DAC (HW-55: not backed)', 120, 8, 158, 44)
    reg = d.add(Part(ref('U'), 'Regulator_Linear:XC6206PxxxMR', 'XC6206P332MR', {'VI': 'VSYS', 'VO': 'AUD_3V3', 'GND': 'GND'},
                     'Package_TO_SOT_SMD:SOT-23', 'C5446', 'XC6206P332MR-G', note='Low-noise supply from the unbacked rail'))
    d.put(reg, 136, 17, fields='above')
    d.power('VSYS', (127, 17))
    d.wire((127, 17), reg.ref + '.VI')
    hang(C('1u/25V', 'VSYS'), 127, 17)
    d.gnd(reg.ref + '.GND')
    d.wire(reg.ref + '.VO', (148, None))
    d.power('AUD_3V3', (148, 17))
    hang(C('10u', 'AUD_3V3'), 146, 17)
    d.wire((127, 30), (142, 30))
    d.power('AUD_3V3', (127, 30))
    for k in range(4):
        hang(C('10u' if k == 3 else '100n', 'AUD_3V3', note='Next to the DAC supply pins'), 127 + 5 * k, 30)
    d.text('At CPVDD, AVDD and DVDD.', 123, 37.5)

    d.block('Speaker amplifier (HW-42a)', 7, 46, 118, 72)
    a = d.add(Part(ref('U'), 'Amplifier_Audio:PAM8302AAS', 'PAM8302A',
                   {'~{SD}': 'AMP_SD_N', 'NC': None, 'IN+': 'AMP_INP', 'IN-': 'AMP_INN', 'OUT+': 'SPK_P', 'VDD': 'VSYS',
                    'GND': 'GND', 'OUT-': 'SPK_N'},
                   'Package_SO:MSOP-8_3x3mm_P0.65mm', 'C113367', 'PAM8302AASCR', note='2.5 W mono class D'))
    d.put(a, 72, 60, fields=(1.0, 4.4))
    r1, r2, r3 = d.add(R('150k', 'AUD_L', 'AMP_MIX'), R('150k', 'AUD_R', 'AMP_MIX'), R('75k', 'AMP_BIAS', 'AMP_INN'))
    c1, c2 = d.add(C('100n', 'AMP_MIX', 'AMP_INP'), C('100n', 'GND', 'AMP_BIAS'))
    for r, net, y in ((r1, 'AUD_L', 55), (r2, 'AUD_R', 58)):
        d.put(r, 28, y, 90, fields='inline')
        d.label(net, (22, y))
        d.wire((22, y), r.ref + '.1')
    d.wire(r1.ref + '.2', (34, None), (None, 58))
    d.put(c1, 46, 58, 90, fields='inline')
    d.wire(r2.ref + '.2', c1.ref + '.1')
    d.label('AMP_MIX', (36, 58))
    d.wire(c1.ref + '.2', a.ref + '.IN+')
    d.label('AMP_INP', (58, 58))
    d.put(c2, 46, 60, 90, fields=(-2.0, 1.2))
    d.put(r3, 54, 60, 90, fields=(-1.4, 1.2))
    d.power('GND', c2.ref + '.1', 'L')
    d.wire(c2.ref + '.2', r3.ref + '.1')
    d.label('AMP_BIAS', (48, 60))
    d.wire(r3.ref + '.2', a.ref + '.IN-')
    d.label('AMP_INN', (60, 60))
    d.label('AMP_SD_N', a.ref + '.~{SD}', 'L', 'input')
    d.wire(a.ref + '.VDD', (None, 50), (87, 50))
    d.power('VSYS', (72, 50))
    hang(C('10u/25V', 'VSYS'), 82, 50)
    hang(C('100n', 'VSYS'), 87, 50)
    d.gnd(a.ref + '.GND')
    spk = d.add(Part('J43', 'Connector_Generic:Conn_01x02', 'Speaker', {1: 'SPK_OUT_P', 2: 'SPK_OUT_N'},
                     'Connector_JST:JST_PH_B2B-PH-K_1x02_P2.00mm_Vertical', 'C131337',
                     'B2B-PH-K-S(LF)(SN)'))
    d.put(spk, 112, 60, fields=(1.2, -0.4))
    for pin, net, out, y, jp in (('OUT+', 'SPK_P', 'SPK_OUT_P', 57, '1'), ('OUT-', 'SPK_N', 'SPK_OUT_N', 64, '2')):
        fb = d.add(bead(net, out))
        d.put(fb, 88, y, 90)
        d.wire(f'{a.ref}.{pin}', (80, None), (None, y), fb.ref + '.1')
        d.wire(fb.ref + '.2', (107, None), (None, d.pin('J43.' + jp)[1]), 'J43.' + jp)
        hang(C('1n', out), 94, y)
        d.label(net, (82, y))
        d.label(out, (97, y))
    d.text('Both channels mixed, gain 1.8: full scale just reaches the supply. Speaker 4 or 8 ohm.', 9, 69)
    d.text('Off while AMP_SD_N is low (default).', 9, 70.2)
