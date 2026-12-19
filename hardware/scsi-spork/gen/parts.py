"""Part constructors with footprints and LCSC numbers.

Every orderable part carries its LCSC number. Parts that LCSC does not stock
carry the manufacturer part number and a note.
"""
import sch
from sch import Part

FP_R0402 = 'Resistor_SMD:R_0402_1005Metric'
FP_R0603 = 'Resistor_SMD:R_0603_1608Metric'
FP_R1206 = 'Resistor_SMD:R_1206_3216Metric'
FP_C0402 = 'Capacitor_SMD:C_0402_1005Metric'
FP_C0603 = 'Capacitor_SMD:C_0603_1608Metric'
FP_C0805 = 'Capacitor_SMD:C_0805_2012Metric'

# Resistors: value -> (LCSC, MPN). UNI-ROYAL 0402 1 % thick film unless noted. Values are
# JLCPCB basic or preferred parts where one fits.
R0402 = {
    '0': ('C17168', '0402WGF0000TCE'),
    '10': ('C25077', '0402WGF100JTCE'),
    '49.9': ('C25120', '0402WGF499JTCE'),
    '33': ('C25105', '0402WGF330JTCE'),
    '330': ('C25104', '0402WGF3300TCE'),
    '470': ('C25117', '0402WGF4700TCE'),
    '1k': ('C11702', '0402WGF1001TCE'),
    '1.5k': ('C25867', '0402WGF1501TCE'),
    '2.2k': ('C25879', '0402WGF2201TCE'),
    '4.75k': ('C25901', '0402WGF4751TCE'),
    '22.1k': ('C43473', '0402WGF2212TCE'),
    '4.7k': ('C25900', '0402WGF4701TCE'),
    '5.1k': ('C25905', '0402WGF5101TCE'),
    '10k': ('C25744', '0402WGF1002TCE'),
    '12k': ('C25752', '0402WGF1202TCE'),
    '12.4k': ('C11692', '0402WGF1242TCE'),
    '1M': ('C26083', '0402WGF1004TCE'),
    '82k': ('C4142', '0402WGF8202TCE'),
    '75k': ('C25798', '0402WGF7502TCE'),
    '150k': ('C25755', '0402WGF1503TCE'),
    '330k': ('C25778', '0402WGF3303TCE'),
    '20k': ('C25765', '0402WGF2002TCE'),
    '22k': ('C25768', '0402WGF2202TCE'),
    '27k': ('C25771', '0402WGF2702TCE'),
    '33k': ('C25779', '0402WGF3302TCE'),
    '51k': ('C25794', '0402WGF5102TCE'),
    '47k': ('C25792', '0402WGF4702TCE'),
    '100k': ('C25741', '0402WGF1003TCE'),
}

# Capacitors: value -> (LCSC, MPN, footprint)
CAPS = {
    '15p': ('C1548', '0402CG150J500NT', FP_C0402),
    '18p': ('C1549', '0402CG180J500NT', FP_C0402),
    '22p': ('C1555', '0402CG220J500NT', FP_C0402),
    '33p': ('C1562', '0402CG330J500NT', FP_C0402),
    '1n': ('C1523', '0402B102K500NT', FP_C0402),
    '2.2n': ('C1531', '0402B222K500NT', FP_C0402),
    '3.3n': ('C26404', 'CL05B332KB5NNNC', FP_C0402),
    '6.8n': ('C1542', '0402B682K500NT', FP_C0402),
    '22n': ('C1532', '0402B223K500NT', FP_C0402),
    '10n': ('C15195', 'CL05B103KB5NNNC', FP_C0402),
    '47n': ('C307434', 'CL05B473KO5NNNC', FP_C0402),
    '100n': ('C1525', 'CL05B104KO5NNNC', FP_C0402),
    '1u': ('C52923', 'CL05A105KA5NQNC', FP_C0402),
    '1u/25V': ('C15849', 'CL10A105KB8NNNC', FP_C0603),
    '2.2u': ('C12530', 'CL05A225MQ5NSNC', FP_C0402),
    '4.7u': ('C23733', 'CL05A475MP5NRNC', FP_C0402),
    '10u': ('C19702', 'CL10A106KP8NNNC', FP_C0603),
    '10u/25V': ('C15850', 'CL21A106KAYNNNE', FP_C0805),
    '22u': ('C45783', 'CL21A226MAQNNNE', FP_C0805),
}

_counters = {}


def _next(prefix):
    _counters[prefix] = _counters.get(prefix, 0) + 1
    return f'{prefix}{_counters[prefix]}'


def ref(prefix):
    return _next(prefix)


def R(value, a, b, size='0402', note='', name=None):
    if size == '0603':
        lcsc, mpn = {'100': ('C22775', '0603WAF1000T5E'), '27': ('C25190', '0603WAF270JT5E')}[value]
        fp = FP_R0603
    elif size == '1206':
        lcsc, mpn = {'0.02': ('C7420010', 'FRM121WFR020TM')}[value]
        fp = FP_R1206
    else:
        lcsc, mpn = R0402[value]
        fp = FP_R0402
    return Part(name or _next('R'), 'Device:R', value if size != '1206' else '20m', {1: a, 2: b}, fp, lcsc, mpn,
                angle=90, note=note)


def C(value, a, b='GND', note=''):
    lcsc, mpn, fp = CAPS[value]
    return Part(_next('C'), 'Device:C', value.split('/')[0], {1: a, 2: b}, fp, lcsc, mpn, angle=0, note=note)


def LED(color, anode, cathode='GND'):
    # Both have a forward voltage near 2 V, so they light from 2.85 V and 3.3 V.
    lcsc, mpn = {'yellow': ('C89811', 'NCD0603Y2'), 'red': ('C2286', 'KT-0603R')}[color]
    return Part(_next('D'), 'Device:LED', color, {'A': anode, 'K': cathode}, 'LED_SMD:LED_0603_1608Metric',
                lcsc, mpn, angle=180)


def TP(net):
    return Part(_next('TP'), 'Connector:TestPoint', net, {1: net}, 'TestPoint:TestPoint_Pad_D1.0mm',
                in_bom=False)


def TERMPWR_FUSE(a, b):
    """Littelfuse Nano2 452, 1 A slow-blow: it carries the 900 mA a TERMPWR source supplies (SCSI-2 5.4.3) and opens on a
    fault before the single 0.08 mm2 TERMPWR conductor of the cable heats up."""
    return Part(_next('F'), 'Device:Fuse', '1A T', {1: a, 2: b}, 'Fuse:Fuse_Littelfuse-NANO2-451_453', 'C44669', '0452001.MRL')
