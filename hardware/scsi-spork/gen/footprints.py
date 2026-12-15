"""Project footprints drawn from manufacturer land patterns."""
import os

from sch import Q, uid
from sexp import Q, child, dump, parse


def _fp(name, descr, pads, body, court, through=False):
    def line(a, b, layer, w):
        return ['fp_line', ['start', *a], ['end', *b], ['stroke', ['width', w], ['type', 'solid']], ['layer', Q(layer)],
                ['uuid', uid(name, layer, a, b)]]

    def rect(r, layer, w):
        x0, y0, x1, y1 = r
        c = [(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)]
        return [line(a, b, layer, w) for a, b in zip(c, c[1:])]

    def text(kind, t, y, layer):
        return ['property', Q(kind), Q(t), ['at', (body[0] + body[2]) / 2, y, 0], ['layer', Q(layer)],
                ['uuid', uid(name, kind)], ['effects', ['font', ['size', 1, 1], ['thickness', 0.15]]]]

    return ['footprint', Q(name), ['version', 20241229], ['generator', Q('scsi-spork-gen')], ['layer', Q('F.Cu')],
            ['descr', Q(descr)], text('Reference', 'REF**', court[1] - 1, 'F.SilkS'),
            text('Value', name, court[3] + 1, 'F.Fab'), ['attr', 'through_hole' if through else 'smd'],
            *rect(body, 'F.Fab', 0.1), *rect(court, 'F.CrtYd', 0.05), *pads]


def rpw0010a():
    """TI RPW0010A land pattern, drawing 4225183/A (TPS25947 datasheet)."""
    name = 'Texas_RPW0010A_VQFN-HR-10_2x2mm'

    def pad(num, x, y, w, h, k=0):
        return ['pad', Q(num), 'smd', 'roundrect', ['at', x, y], ['size', w, h],
                ['layers', Q('F.Cu'), Q('F.Paste'), Q('F.Mask')], ['roundrect_rratio', round(0.05 / min(w, h), 4)],
                ['uuid', uid(name, num, k)]]
    pads = []
    for num, y in (('1', -0.7), ('2', -0.225), ('3', 0.225), ('4', 0.7)):
        pads.append(pad(num, -0.9, y, 0.6, 0.3 if abs(y) > 0.5 else 0.25))
    for num, y in (('10', -0.7), ('9', -0.225), ('8', 0.225), ('7', 0.7)):
        pads.append(pad(num, 0.9, y, 0.6, 0.3 if abs(y) > 0.5 else 0.25))
    for num, x, y in (('1', -0.725, -0.875), ('4', -0.725, 0.875), ('10', 0.725, -0.875), ('7', 0.725, 0.875)):
        pads.append(pad(num, x, y, 0.25, 0.65, 1))
    pads += [pad('5', -0.25, 0, 0.3, 2.4), pad('6', 0.25, 0, 0.3, 2.4)]
    pads.append(['fp_circle', ['center', -1.6, -0.9], ['end', -1.5, -0.9],
                 ['stroke', ['width', 0.2], ['type', 'solid']], ['fill', 'yes'], ['layer', Q('F.SilkS')],
                 ['uuid', uid(name, 'pin1')]])
    return name, _fp(name, 'TI RPW0010A VQFN-HR 10 pin 2x2 mm, drawing 4225183/A', pads, (-1, -1, 1, 1),
                     (-1.45, -1.45, 1.45, 1.45))


def npth(name, x, y, dia):
    return ['pad', Q(''), 'np_thru_hole', 'circle', ['at', x, y], ['size', dia, dia], ['drill', dia],
            ['layers', Q('*.Cu'), Q('*.Mask')], ['uuid', uid(name, 'np', x, y)]]


def th(name, num, x, y, size, drill):
    return ['pad', Q(num), 'thru_hole', 'rect' if num == '1' else 'circle', ['at', x, y], ['size', size, size],
            ['drill', drill], ['layers', Q('*.Cu'), Q('*.Mask')], ['uuid', uid(name, num, x, y)]]


def edge_pad(name, num, x, w, h, side):
    """Pad running in from the board edge, which is the line y = 0."""
    return ['pad', Q(num), 'smd', 'rect', ['at', round(x, 3), round(0.25 + h / 2, 3)], ['size', w, h],
            ['layers', Q(side + '.Cu'), Q(side + '.Mask')], ['uuid', uid(name, num, side)]]


def te350211_vertical():
    """TE 350211-1 upright, drawing 350211 rev U5."""
    name = 'TE_350211-1_1x04_P5.08mm_Vertical'
    return name, _fp(name, 'TE Commercial Mate-N-Lok header, 4 circuits, upright, drawing 350211',
                     [th(name, str(k + 1), -5.08 * k, 0, 2.9, 1.78) for k in range(4)],
                     (-19.24, -4.13, 4.0, 4.13), (-20.6, -4.4, 5.4, 5.8), through=True)


def te350211_edge():
    """TE 350211-1 lying at the board edge (y = 0), contacts in 1.9 x 4.6 mm slots, soldered on both sides.
    The copper keeps 0.25 mm from the slots, JLCPCB asks for 0.2 mm at routed edges.

    Seen from outside the board: pin 1 right, chamfers up, as on a 3.5 inch drive.
    """
    name = 'TE_350211-1_1x04_P5.08mm_Edge'
    pads = [['pad', Q(str(k + 1)), 'smd', 'rect', ['at', round(5.08 * k + x, 3), y], ['size', w, h], ['layers', Q(side + '.Cu'), Q(side + '.Mask')],
             ['uuid', uid(name, k, side, x)]]
            for k in range(4) for side in 'FB' for x, y, w, h in ((-1.625, 2.7, 0.85, 4.9), (1.625, 2.7, 0.85, 4.9), (0, 5.0, 2.6, 0.3))]
    return name, _fp(name, 'TE 350211-1 at the board edge; the board outline has a slot per contact', pads,
                     (-4.0, -9.53, 19.24, 0), (-5.4, -9.8, 20.6, 5.4))


def box_header_edge():
    """Straight 2x25 box header straddling the board edge (y = 0): odd contacts on top, even ones underneath."""
    name = 'IDC-Header_2x25_P2.54mm_Edge'
    pads = [edge_pad(name, str(2 * k + 1 + s), 2.54 * k, 1.5, 3.6, 'FB'[s]) for k in range(25) for s in (0, 1)]
    return name, _fp(name, 'Straight 2x25 box header soldered to both sides of the board edge', pads,
                     (-5.1, -8.9, 66.06, 0), (-5.4, -9.15, 66.4, 4.1))


def edlc_horizontal():
    name = 'EDLC_D10.0mm_L30.0mm_P5.00mm_Horizontal'
    pads = [th(name, '1', -2.5, 0, 1.8, 0.8), th(name, '2', 2.5, 0, 1.8, 0.8)]
    return name, _fp(name, 'Supercapacitor 10 x 30 mm, lying', pads, (-5, -33, 5, -3), (-5.3, -33.3, 5.3, 1.2), through=True)


def hole_6_32():
    """6-32 screw, 3.18 mm from the board edge as on a 3.5 inch drive."""
    name = 'MountingHole_6-32_Pad'
    return name, _fp(name, 'Hole for a 6-32 screw', [th(name, '1', 0, 0, 5.8, 3.7)], (-2.9, -2.9, 2.9, 2.9),
                     (-3.1, -3.1, 3.1, 3.1), through=True)


def tf_push():
    """SHOU HAN TF PUSH microSD socket, recommended layout in its drawing (2020/07/07). Origin: line of the pegs."""
    name = 'SHOUHAN_TF-PUSH_microSD_PushPush'

    def smd(num, x, y, w, h):
        return ['pad', Q(num), 'smd', 'rect', ['at', round(x, 3), round(y, 3)], ['size', w, h],
                ['layers', Q('F.Cu'), Q('F.Paste'), Q('F.Mask')], ['uuid', uid(name, num, x, y)]]
    pads = [smd(str(k), -6.55 + 1.1 * (9 - k), -11.0, 0.7, 1.6) for k in range(1, 10)]  # 9 is card detect
    pads += [smd('SH', -7.75, -10.0, 1.2, 1.5), smd('SH', 6.85, -10.0, 1.6, 1.5),
             smd('SH', -7.75, -0.4, 1.2, 2.2), smd('SH', 7.75, -0.4, 1.2, 2.2)]
    for x in (-4.95, 3.05):
        pads.append(['pad', Q(''), 'np_thru_hole', 'circle', ['at', x, 0], ['size', 1.0, 1.0], ['drill', 1.0],
                     ['layers', Q('*.Cu'), Q('*.Mask')], ['uuid', uid(name, 'peg', x)]])
    return name, _fp(name, 'SHOU HAN TF PUSH microSD push-push socket, LCSC C393941; card enters from +Y', pads,
                     (-7.4, -11.9, 7.4, 2.6), (-8.6, -12.3, 8.6, 8.2))


def cr1220_top():
    """Kinghelm KH-CR1220-2 coin cell holder. Origin: middle between the two pads; pad 1 (+) is the side contact."""
    name = 'Kinghelm_KH-CR1220-2_TopLoad'
    pads = [['pad', Q(num), 'smd', 'rect', ['at', 0, y], ['size', 2.5, 2.5], ['layers', Q('F.Cu'), Q('F.Paste'), Q('F.Mask')],
             ['uuid', uid(name, num)]] for num, y in (('1', 9), ('2', -9))]
    pads += [npth(name, 0, -4.0, 0.9), npth(name, 0, 3.5, 1.1)]
    return name, _fp(name, 'Kinghelm KH-CR1220-2 holder, CR1220 drops in from the top, LCSC C5365933', pads,
                     (-7.5, -8.1, 7.5, 7.3), (-7.8, -10.5, 7.8, 10.5))


KICAD = os.environ.get('KICAD_FOOTPRINTS', '/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints')
# KiCad footprints whose 3D model is missing from the KiCad library: footprint -> model in 3dmodels/.
MODELLED = {
    'Button_Switch_SMD:SW_Push_1P1T_XKB_TS-1187A': 'TS-1187A',
    'Connector_RJ:RJ45_Hanrun_HR911105A_Horizontal': 'HR911105A',
    'Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12': 'USB-C_16P',
    'Fuse:Fuse_1812_4532Metric': 'Fuse_1812',
    'Package_DFN_QFN:QFN-80-1EP_10x10mm_P0.4mm_EP3.4x3.4mm': 'QFN-80_10x10mm',
    'Package_DFN_QFN:Texas_RGV0016A_VQFN-16-1EP_4x4mm_P0.65mm_EP2.1x2.1mm': 'VQFN-16_4x4mm',
    'Package_DFN_QFN:Texas_VQFN-HR-12_2x2.5mm_P0.5mm': 'VQFN-HR-12_2x2.5mm',
    'Package_SON:WSON-12-1EP_3x2mm_P0.5mm_EP1x2.65': 'WSON-12_3x2mm',
    'RF_Module:RMC20452T': 'RM2',
    'Button_Switch_SMD:SW_Push_1P1T-MP_NO_Horizontal_Alps_SKRTLAE010': 'SKRTLAE010',
    'Connector_Audio:Jack_3.5mm_PJ320D_Horizontal': 'PJ-320D',
}
OWN_MODELS = {
    'Texas_RPW0010A_VQFN-HR-10_2x2mm': 'VQFN-HR-10_2x2mm', 'SHOUHAN_TF-PUSH_microSD_PushPush': 'TF-PUSH',
    'TE_350211-1_1x04_P5.08mm_Vertical': 'TE_350211-1_Vertical', 'TE_350211-1_1x04_P5.08mm_Edge': 'TE_350211-1_Edge',
    'IDC-Header_2x25_P2.54mm_Edge': 'BoxHeader_2x25_Edge', 'EDLC_D10.0mm_L30.0mm_P5.00mm_Horizontal': 'EDLC_D10_L30_Horizontal',
    'BergFloppy_RightAngle': 'TE_171826-4', 'Kinghelm_KH-CR1220-2_TopLoad': 'KH-CR1220-2',
}


def with_model(node, model):
    node = [c for c in node if not (isinstance(c, list) and c[0] == 'model')]
    xyz = [['xyz', v, v, v] for v in (0, 1, 0)]
    return node + [['model', Q('${KIPRJMOD}/3dmodels/' + model + '.step'), ['offset', xyz[0]], ['scale', xyz[1]],
                    ['rotate', xyz[2]]]]


def shared_rj45(node):
    """The RM2 footprint overlaps the jack. The pads next to its pads are smaller, those below the module have no
    opening in the top solder mask."""
    for p in node:
        if isinstance(p, list) and p[0] == 'pad':
            x = float(child(p, 'at')[1])
            size = {'7': 1.35, '11': 1.42, '12': 1.42, '9': 1.42, '10': 1.42}.get(p[1], 2.2 if p[1] == 'SH' else None)
            if size:
                child(p, 'size')[1:] = [size, size]
            if p[1] in ('7', '11', '12') or p[1] == 'SH' and x > 0:
                child(p, 'layers')[1:] = [Q('*.Cu'), Q('B.Mask')]
    return node


def write(pretty):
    for old in os.listdir(pretty):
        os.remove(os.path.join(pretty, old))
    nodes = dict([rpw0010a(), tf_push(), te350211_vertical(), te350211_edge(), box_header_edge(), edlc_horizontal(),
                  hole_6_32(), cr1220_top()])
    berg = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..', 'bluescsi-v2-desktop-50', 'Library.pretty',
                        'BergFloppy_RightAngle.kicad_mod')
    nodes['BergFloppy_RightAngle'] = parse(open(berg).read())
    for lib_id in MODELLED:
        lib, name = lib_id.split(':')
        nodes[name] = parse(open(os.path.join(KICAD, lib + '.pretty', name + '.kicad_mod')).read())
        nodes[name][1] = Q(name)
    shared_rj45(nodes['RJ45_Hanrun_HR911105A_Horizontal'])
    models = {**{k.split(':')[1]: v for k, v in MODELLED.items()}, **OWN_MODELS}
    for name, node in nodes.items():
        if name in models:
            node = with_model(node, models[name])
        with open(os.path.join(pretty, name + '.kicad_mod'), 'w') as f:
            f.write(dump(node) + '\n')
