"""Project footprints drawn from manufacturer land patterns."""
import os

from sch import Q, uid
from sexp import dump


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


def te641737():
    """TE 641737-1 right-angle Mate-N-Lok header, recommended layout in drawing 641737 rev G2."""
    name = 'TE_641737-1_1x04_P5.08mm_Horizontal'
    pads = []
    for k in range(4):  # circuit 1 is on the right seen from the contact side
        pads.append(['pad', Q(str(k + 1)), 'thru_hole', 'rect' if k == 0 else 'circle', ['at', -5.08 * k, 0],
                     ['size', 2.8, 2.8], ['drill', 1.524], ['layers', Q('*.Cu'), Q('*.Mask')],
                     ['uuid', uid(name, k + 1)]])
    for x, y, dia in ((2.54, -2.54, 2.54), (-17.78, -2.54, 2.54), (-2.54, -10.16, 3.988), (-12.7, -10.16, 3.988)):
        pads.append(['pad', Q(''), 'np_thru_hole', 'circle', ['at', x, y], ['size', dia, dia], ['drill', dia],
                     ['layers', Q('*.Cu'), Q('*.Mask')], ['uuid', uid(name, 'np', x, y)]])
    return name, _fp(name, 'TE Commercial Mate-N-Lok right-angle PCB header, 4 circuits, drawing 641737', pads,
                     (-20.32, -12.6, 5.08, 0.3), (-20.82, -13.1, 5.58, 1.9), through=True)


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


def aota_b201610():
    """Abracon AOTA-B201610S3R3-101-T as in the RP2350 minimal design (Raspberry Pi, MIT). The dot marks pad 1."""
    name = 'Abracon_AOTA-B201610S3R3-101-T'
    pads = [['pad', Q(n), 'smd', 'rect', ['at', x, 0], ['size', 0.7, 1.7],
             ['layers', Q('F.Cu'), Q('F.Paste'), Q('F.Mask')], ['uuid', uid(name, n)]] for n, x in (('1', -0.7), ('2', 0.7))]
    pads.append(['fp_circle', ['center', -1.4, 0.7], ['end', -1.25, 0.7], ['stroke', ['width', 0.1], ['type', 'solid']],
                 ['fill', 'yes'], ['layer', Q('F.SilkS')], ['uuid', uid(name, 'dot')]])
    return name, _fp(name, 'Abracon AOTA-B201610S3R3-101-T 3.3 uH, 2016 metric, polarity dot at pad 1', pads,
                     (-1, -0.8, 1, 0.8), (-1.1, -0.9, 1.1, 0.9))


def write(pretty):
    for name, node in (rpw0010a(), te641737(), tf_push(), aota_b201610()):
        with open(os.path.join(pretty, name + '.kicad_mod'), 'w') as f:
            f.write(dump(node) + '\n')
