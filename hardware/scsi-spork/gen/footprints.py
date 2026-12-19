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


def te350211_vertical():
    """TE 350211-1 upright, drawing 350211 rev U5. Its holes fit both ways round, so the silkscreen shows the body and
    inside it the opening with the bevelled corners (towards -Y)."""
    name = 'TE_350211-1_1x04_P5.08mm_Vertical'
    x, e, k, c = -7.62, 10.59, 3.3, 1.65
    opening = [(x - e, k), (x + e, k), (x + e, c - k), (x + e - c, -k), (x - e + c, -k), (x - e, c - k), (x - e, k)]
    body = [(x + s * 11.77, t * 4.28) for s, t in ((-1, -1), (1, -1), (1, 1), (-1, 1), (-1, -1))]
    marks = [['fp_line', ['start', *(round(v, 2) for v in a)], ['end', *(round(v, 2) for v in b)], ['stroke', ['width', 0.15], ['type', 'solid']],
              ['layer', Q('F.SilkS')], ['uuid', uid(name, 'silk', a, b)]] for line in (opening, body) for a, b in zip(line, line[1:])]
    return name, _fp(name, 'TE Commercial Mate-N-Lok header, 4 circuits, upright, drawing 350211',
                     [th(name, str(n + 1), -5.08 * n, 0, 2.9, 1.78) for n in range(4)] + marks,
                     (-19.24, -4.13, 4.0, 4.13), (-20.6, -4.4, 5.4, 5.8), through=True)


def te641737():
    """TE 641737-1, right angle, drawing 641737 rev G2. Origin: contact 1; the mating face is at y = -12.65.
    On the top side the bevelled corners of the plug point to the board; seen from outside contact 1 is on the left."""
    name = 'TE_641737-1_1x04_P5.08mm_Horizontal'
    pads = [th(name, str(k + 1), round(-5.08 * k, 2), 0, 2.8, 1.55) for k in range(4)]
    pads += [npth(name, x, -2.54, 2.54) for x in (2.54, -17.78)] + [npth(name, x, -10.16, 3.99) for x in (-2.54, -12.7)]
    return name, _fp(name, 'TE Commercial Mate-N-Lok header, 4 circuits, right angle, drawing 641737, LCSC C589534', pads,
                     (-20.32, -12.65, 5.08, 0.4), (-20.6, -12.9, 5.4, 1.7), through=True)


BERG_SHIFT = 1.46  # the Berg row is this much nearer the mating face than in BergFloppy_RightAngle


def power_berg_molex():
    """Drive power for a Berg (TE 171826-4) or a Molex (TE 641737-1) right-angle header, one of them fitted.
    Origin and orientation of BergFloppy_RightAngle: the mating faces point to +Y, the Molex face is at y = 16.637,
    the Berg face 1.46 mm beyond it. Pads carry the Berg numbers, 1 = 5 V and 4 = 12 V; the Molex contacts 4 to 1 are
    pads 1 to 4. The Molex pegs and latch holes lie outside the Berg contacts."""
    name = 'Power_Berg_Molex'
    my = 16.637 - 12.65
    by = 5.127 + BERG_SHIFT
    pads = [th(name, str(k + 1), round(7.62 - 5.08 * k, 2), my, 2.8, 1.55) for k in range(4)]
    pads += [th(name, str(k + 1), round(3.7446 - 2.5 * k, 4), by, 1.7, 1.0) for k in range(4)]
    pads += [npth(name, x, round(my + 2.54, 3), 2.54) for x in (-10.16, 10.16)]
    pads += [npth(name, x, round(my + 10.16, 3), 3.99) for x in (-5.08, 5.08)]
    c = [(-12.7, 16.4), (-12.7, my - 1.7), (12.7, my - 1.7), (12.7, 16.4)]  # the Molex body, behind its pads
    silk = [['fp_line', ['start', *a], ['end', *b], ['stroke', ['width', 0.15], ['type', 'solid']], ['layer', Q('F.SilkS')],
             ['uuid', uid(name, 'silk', a, b)]] for a, b in zip(c, c[1:])]
    return name, _fp(name, 'Drive power, Berg TE 171826-4 or Molex TE 641737-1, right angle, one fitted', pads + silk,
                     (-12.7, my - 0.4, 12.7, 16.637 + BERG_SHIFT), (-13.0, my - 1.7, 13.0, 16.887 + BERG_SHIFT), through=True)


def cd_audio_header():
    """CD audio output, Molex 70543-0003 (C-Grid SL, 4 circuits, upright), dimensions after the CJT A2547WV-4P drawing:
    body 12.70 x 5.09 mm with the pin row 2.55 mm from its back, polarizing ramp 1.55 mm deep in front of pins 1 to 4,
    holes 1.09 mm. Pin 1 at the origin, pins towards +X, ramp towards +Y. Pins 1 to 4: left, ground, ground, right, the
    order of the CD audio input of PC sound cards."""
    name = 'Molex_70543-0003_1x04_P2.54mm_Vertical'
    x0, x1, yb, yf, yr = -2.54, 10.16, -2.55, 2.54, 4.09
    pads = [th(name, str(k + 1), round(2.54 * k, 2), 0, 1.7, 1.1) for k in range(4)]
    g = 0.12
    c = [(x0 - g, yb - g), (x1 + g, yb - g), (x1 + g, yf + g), (7.62 + g, yf + g), (7.62 + g, yr + g), (-g, yr + g),
         (-g, yf + g), (x0 - g, yf + g), (x0 - g, yb - g)]
    c = [tuple(round(v, 2) for v in p) for p in c]
    silk = [['fp_line', ['start', *a], ['end', *b], ['stroke', ['width', 0.15], ['type', 'solid']], ['layer', Q('F.SilkS')],
             ['uuid', uid(name, 'silk', a, b)]] for a, b in zip(c, c[1:])]
    return name, _fp(name, 'Molex 70543-0003 C-Grid SL header, 4 circuits, upright, CD audio', pads + silk,
                     (x0, yb, x1, yr), (x0 - 0.3, yb - 0.3, x1 + 0.3, yr + 0.3), through=True)


def edlc_horizontal():
    name = 'EDLC_D10.0mm_L30.0mm_P5.00mm_Horizontal'
    pads = [th(name, '1', -2.5, 0, 1.8, 0.8), th(name, '2', 2.5, 0, 1.8, 0.8)]
    return name, _fp(name, 'Supercapacitor 10 x 30 mm, lying', pads, (-5, -33, 5, -3), (-5.3, -33.3, 5.3, 1.2), through=True)


def hole_6_32():
    """6-32 screw, 3.18 mm from the board edge as on a 3.5 inch drive."""
    name = 'MountingHole_6-32_Pad'
    return name, _fp(name, 'Hole for a 6-32 screw', [th(name, '1', 0, 0, 5.8, 3.7)], (-2.9, -2.9, 2.9, 2.9),
                     (-3.1, -3.1, 3.1, 3.1), through=True)


def solder_bridge():
    """Solder jumper closed by a copper strip across the 0.3 mm gap; the strip lies open in the solder mask for cutting."""
    name = 'SolderJumper-2_P1.1mm_Bridged_Pad0.8x1.0mm'
    pads = [['pad', Q(num), 'smd', 'rect', ['at', x, 0], ['size', 0.8, 1.0], ['layers', Q('F.Cu'), Q('F.Mask')],
             ['uuid', uid(name, num)]] for num, x in (('1', -0.55), ('2', 0.55))]
    pads.append(['fp_poly', ['pts', *[['xy', x, y] for x, y in ((-0.25, -0.2), (0.25, -0.2), (0.25, 0.2), (-0.25, 0.2))]],
                 ['stroke', ['width', 0], ['type', 'solid']], ['fill', 'yes'], ['layer', Q('F.Cu')], ['uuid', uid(name, 'strip')]])
    pads.append(['fp_poly', ['pts', *[['xy', x, y] for x, y in ((-0.15, -0.5), (0.15, -0.5), (0.15, 0.5), (-0.15, 0.5))]],
                 ['stroke', ['width', 0], ['type', 'solid']], ['fill', 'yes'], ['layer', Q('F.Mask')], ['uuid', uid(name, 'mask')]])
    node = _fp(name, 'Solder jumper, bridged by a copper strip, 0.8 x 1.0 mm pads, 0.3 mm gap', pads, (-0.95, -0.5, 0.95, 0.5),
               (-1.2, -0.75, 1.2, 0.75))
    attr = node.index(['attr', 'smd'])
    node[attr:attr + 1] = [['attr', 'smd', 'exclude_from_pos_files', 'exclude_from_bom', 'allow_soldermask_bridges'],
                           ['net_tie_pad_groups', Q('1, 2')]]
    return name, node


def keepout(name, x0, y0, x1, y1):
    """Area without copper on the top layer, part of a footprint."""
    allow = [[k, v] for k, v in (('tracks', 'not_allowed'), ('vias', 'not_allowed'), ('pads', 'allowed'), ('copperpour', 'not_allowed'), ('footprints', 'allowed'))]
    return ['zone', ['net', 0], ['net_name', Q('')], ['layer', Q('F.Cu')], ['uuid', uid(name, 'keepout', x0, y0)], ['name', Q('contacts')],
            ['hatch', 'edge', 0.5], ['connect_pads', ['clearance', 0]], ['min_thickness', 0.2], ['keepout', *allow],
            ['fill', ['thermal_gap', 0.2], ['thermal_bridge_width', 0.2]],
            ['polygon', ['pts', *[['xy', x, y] for x, y in ((x0, y0), (x1, y0), (x1, y1), (x0, y1))]]]]


def sd_push():
    """Hanbo SD-111 SD card socket, drawing rev A4; also takes Amphenol 10067847-001RLF, drawing 10067847 rev K.
    Contacts and pegs of both are the same, the two shield pads cover the pads of both drawings.
    Origin: middle between the pegs, the front of the housing is at y = 5.5."""
    name = 'Hanbo_SD-111_SD_PushPush'

    def smd(num, x, y, w, h):
        return ['pad', Q(num), 'smd', 'rect', ['at', round(x, 3), round(y, 3)], ['size', w, h],
                ['layers', Q('F.Cu'), Q('F.Paste'), Q('F.Mask')], ['uuid', uid(name, num, x, y)]]
    pads = [smd(num, x, -24.3, 1.0, 1.5) for num, x in (('11', -13.1), ('8', -9.75), ('7', -8.05), ('6', -5.625), ('5', -3.125), ('4', -0.625),
                                                      ('3', 1.075), ('10', 2.725), ('2', 4.375), ('1', 6.875), ('9', 9.375))]  # 10 card detect, 11 write protect
    pads += [smd('SH', -14.275, -2.1, 2.55, 2.2), smd('SH', 14.725, -3.3, 1.85, 2.2), npth(name, -12.1, 0, 1.5), npth(name, 12.1, 0, 1.5)]
    # the contacts bend down to the board when a card is in
    pads += [keepout(name, -10.4, -18.3, 10.1, -13.2), keepout(name, -15.1, -16.3, -13.4, -8.2)]
    return name, _fp(name, 'Hanbo SD-111 push-push SD card socket, LCSC C410353, or Amphenol 10067847-001RLF, LCSC C569097; card enters from +Y', pads,
                     (-14.1, -23.7, 14.4, 5.5), (-15.7, -25.2, 15.75, 11.5))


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
    'Fuse:Fuse_Littelfuse-NANO2-451_453': 'Fuse_Nano2',
    'Package_DFN_QFN:QFN-80-1EP_10x10mm_P0.4mm_EP3.4x3.4mm': 'QFN-80_10x10mm',
    'Package_DFN_QFN:Texas_RGV0016A_VQFN-16-1EP_4x4mm_P0.65mm_EP2.1x2.1mm': 'VQFN-16_4x4mm',
    'Package_DFN_QFN:Texas_VQFN-HR-12_2x2.5mm_P0.5mm': 'VQFN-HR-12_2x2.5mm',
    'Package_SON:WSON-12-1EP_3x2mm_P0.5mm_EP1x2.65': 'WSON-12_3x2mm',
    'RF_Module:RMC20452T': 'RM2',
    'Button_Switch_SMD:SW_Push_1P1T-MP_NO_Horizontal_Alps_SKRTLAE010': 'SKRTLAE010',
}
OWN_MODELS = {
    'Texas_RPW0010A_VQFN-HR-10_2x2mm': 'VQFN-HR-10_2x2mm', 'Hanbo_SD-111_SD_PushPush': 'SD-111',
    'TE_350211-1_1x04_P5.08mm_Vertical': 'TE_350211-1_Vertical', 'TE_641737-1_1x04_P5.08mm_Horizontal': 'TE_641737-1',
    'EDLC_D10.0mm_L30.0mm_P5.00mm_Horizontal': 'EDLC_D10_L30_Horizontal',
    'BergFloppy_RightAngle': 'TE_171826-4', 'Kinghelm_KH-CR1220-2_TopLoad': 'KH-CR1220-2',
    'Molex_70543-0003_1x04_P2.54mm_Vertical': 'Molex_70543-0003',
}


def with_model(node, model, offset=(0, 0, 0)):
    """offset: model position in mm, +Y up the footprint."""
    node = [c for c in node if not (isinstance(c, list) and c[0] == 'model')]
    xyz = [['xyz', *offset], ['xyz', 1, 1, 1], ['xyz', 0, 0, 0]]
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
    nodes = dict([rpw0010a(), sd_push(), te350211_vertical(), te641737(), power_berg_molex(), cd_audio_header(), edlc_horizontal(),
                  hole_6_32(), cr1220_top(), solder_bridge()])
    berg = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..', 'bluescsi-v2-desktop-50', 'Library.pretty',
                        'BergFloppy_RightAngle.kicad_mod')
    nodes['BergFloppy_RightAngle'] = parse(open(berg).read())
    for lib_id in MODELLED:
        lib, name = lib_id.split(':')
        nodes[name] = parse(open(os.path.join(KICAD, lib + '.pretty', name + '.kicad_mod')).read())
        nodes[name][1] = Q(name)
    shared_rj45(nodes['RJ45_Hanrun_HR911105A_Horizontal'])
    models = {**{k.split(':')[1]: v for k, v in MODELLED.items()}, **OWN_MODELS}
    for name in list(nodes):
        if name in models:
            nodes[name] = with_model(nodes[name], models[name])
    nodes['Power_Berg_Molex'] = with_model(nodes['Power_Berg_Molex'], 'TE_171826-4', (0, -BERG_SHIFT, 0))
    for name, node in nodes.items():
        with open(os.path.join(pretty, name + '.kicad_mod'), 'w') as f:
            f.write(dump(node) + '\n')
