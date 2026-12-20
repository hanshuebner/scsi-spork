"""Build scsi-spork.kicad_pcb from placement.json. Run with KiCad's own Python."""
import json
import os
import sys

import pcbnew
from pcbnew import FromMM, VECTOR2I

HERE = os.path.dirname(os.path.abspath(__file__))
LUXUS = os.path.join(HERE, '..')
LIB = os.environ.get('KICAD_FOOTPRINTS', '/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints')
OX, OY = 50.0, 40.0  # board origin on the sheet
data = json.load(open(sys.argv[1]))
ROOT = os.path.join(HERE, '..', '..', data['name'])
out = os.path.join(ROOT, data['name'] + '.kicad_pcb')
if os.path.exists(out):
    os.remove(out)
board = pcbnew.NewBoard(out)
board.SetCopperLayerCount(data.get('layers', 4))


def at(x, y):
    return VECTOR2I(FromMM(OX + x), FromMM(OY + y))


def line(a, b, layer, w=0.1):
    s = pcbnew.PCB_SHAPE(board)
    s.SetShape(pcbnew.SHAPE_T_SEGMENT)
    s.SetStart(at(*a))
    s.SetEnd(at(*b))
    s.SetLayer(layer)
    s.SetWidth(FromMM(w))
    board.Add(s)


def text(t, x, y, layer, size=1.0, align=None):
    s = pcbnew.PCB_TEXT(board)
    s.SetText(t)
    s.SetPosition(at(x, y))
    s.SetLayer(layer)
    s.SetTextSize(VECTOR2I(FromMM(size), FromMM(size)))
    s.SetTextThickness(FromMM(size * 0.15))
    s.SetMirrored(layer == pcbnew.B_SilkS)
    if align:
        s.SetHorizJustify({'L': pcbnew.GR_TEXT_H_ALIGN_LEFT, 'C': pcbnew.GR_TEXT_H_ALIGN_CENTER,
                           'R': pcbnew.GR_TEXT_H_ALIGN_RIGHT}[align])
    board.Add(s)
    return s


# Outline
w, rear, front = data['width'], data['rear'], data['front']
pts = [(0, rear)]
depth, half = data['notch'][0], data['notch'][1] / 2
pts += [(w, rear)]
for y in data['side_holes']:
    pts += [(w, y - half), (w - depth, y - half), (w - depth, y + half), (w, y + half)]
pts += [(w, front), (0, front)]
for y in reversed(data['side_holes']):
    pts += [(0, y + half), (depth, y + half), (depth, y - half), (0, y - half)]
pts += [(0, rear)]
for a, b in zip(pts, pts[1:]):
    line(a, b, pcbnew.Edge_Cuts)

nets = {}
for p in data['parts'].values():
    for n in p['nets'].values():
        if n not in nets:
            nets[n] = pcbnew.NETINFO_ITEM(board, n)
            board.Add(nets[n])
for ref, p in data['parts'].items():
    lib, name = p['footprint'].split(':')
    fp = pcbnew.FootprintLoad(os.path.join(LUXUS, 'scsi-spork.pretty') if lib == 'scsi-spork'
                              else os.path.join(LIB, lib + '.pretty'), name)
    fp.SetFPID(pcbnew.LIB_ID(lib, name))
    fp.SetReference(ref)
    fp.SetValue(p['value'])
    fp.SetDNP(p['dnp'])
    if p.get('hand'):  # soldered by hand: in neither the assembly's parts list nor its placement file
        fp.SetAttributes(fp.GetAttributes() | pcbnew.FP_EXCLUDE_FROM_BOM | pcbnew.FP_EXCLUDE_FROM_POS_FILES)
    board.Add(fp)
    fp.SetPosition(at(p['x'], p['y']))
    if p['side'] == 'B':
        fp.Flip(fp.GetPosition(), pcbnew.FLIP_DIRECTION_LEFT_RIGHT)
    fp.SetOrientationDegrees(p['rot'])
    for pad in fp.Pads():
        n = p['nets'].get(pad.GetNumber())
        if n:
            pad.SetNet(nets[n])
    fp.Reference().SetVisible(False)  # the silkscreen has the labels for the user, the fabrication layer the designators
    fp.Value().SetVisible(False)
if data['frame']:
    frame = pcbnew.FOOTPRINT(board)
    frame.SetReference('FRAME')
    frame.Reference().SetVisible(False)
    frame.Value().SetVisible(False)
    frame.SetAttributes(pcbnew.FP_BOARD_ONLY | pcbnew.FP_EXCLUDE_FROM_BOM | pcbnew.FP_EXCLUDE_FROM_POS_FILES)
    m = pcbnew.FP_3DMODEL()
    m.m_Filename = '${KIPRJMOD}/3dmodels/Frame_sketch.step'
    frame.Models().push_back(m)
    board.Add(frame)
    frame.SetPosition(at(0, 0))
labels = [text(t, x, y, pcbnew.F_SilkS, 0.9, align) for t, x, y, align in data['labels']]
boxes = [(s.GetText(), s.GetBoundingBox()) for s in labels]
for k, (name, box) in enumerate(boxes):
    clash = [n for n, o in boxes[:k] if box.Intersects(o)]
    for fp in board.GetFootprints():
        if any(box.Intersects(p.GetBoundingBox()) for p in fp.Pads()):
            clash.append('pad of ' + fp.GetReference())
        if fp.Reference().IsVisible() and box.Intersects(fp.Reference().GetBoundingBox()):
            clash.append('designator ' + fp.GetReference())
    if box.GetLeft() < at(0.3, 0).x or box.GetRight() > at(w - 0.3, 0).x:
        clash.append('board edge')
    if clash:
        print('label', name, 'overlaps', clash)
    # body outlines
    x0, y0, x1, y1 = (pcbnew.ToMM(v) for v in (box.GetLeft(), box.GetTop(), box.GetRight(), box.GetBottom()))
    ox, oy = pcbnew.ToMM(at(0, 0).x), pcbnew.ToMM(at(0, 0).y)
    for ref, p in data['parts'].items():
        b = p['box']
        if x0 - ox < b[2] and x1 - ox > b[0] and y0 - oy < b[3] and y1 - oy > b[1]:
            print('label', name, 'reaches into the outline of', ref)


def tp_labels(by_ref):
    """Labels every test point with its signal name, or every one with its designator: the first spot right,
    left, above or below the pad that keeps clear of pads, part outlines, other labels and the board edge.
    Returns the test points without room, with their labels removed."""
    ox, oy = pcbnew.ToMM(at(0, 0).x), pcbnew.ToMM(at(0, 0).y)
    pads = []
    for fp in board.GetFootprints():
        for pd in fp.Pads():
            r = pd.GetBoundingBox()
            r.Inflate(FromMM(0.2))
            pads.append(r)
    taken = [box for _, box in boxes]
    made, unplaced = [], []
    for fp in sorted(board.GetFootprints(), key=lambda f: f.GetReference()):
        ref = fp.GetReference()
        if not (ref.startswith('TP') and ref[2:].isdigit()):
            continue
        pad = next(iter(fp.Pads()))
        name = ref if by_ref else pad.GetNetname()
        cx, cy = pcbnew.ToMM(pad.GetPosition().x) - ox, pcbnew.ToMM(pad.GetPosition().y) - oy
        r = pcbnew.ToMM(pad.GetBoundingBox().GetWidth()) / 2
        for x, y, align in ((cx + r + 0.3, cy, 'L'), (cx - r - 0.3, cy, 'R'), (cx, cy - r - 0.65, 'C'), (cx, cy + r + 0.65, 'C')):
            t = text(name, x, y, pcbnew.F_SilkS, TP_TEXT, align)
            box = t.GetBoundingBox()
            x0, y0, x1, y1 = (pcbnew.ToMM(v) - o for v, o in ((box.GetLeft(), ox), (box.GetTop(), oy), (box.GetRight(), ox), (box.GetBottom(), oy)))
            if (x0 < 0.3 or x1 > w - 0.3 or any(box.Intersects(o) for o in taken + pads)
                    or any(x0 < p['box'][2] and x1 > p['box'][0] and y0 < p['box'][3] and y1 > p['box'][1]
                           for q, p in data['parts'].items() if q != ref)):
                board.Remove(t)
                continue
            taken.append(box)
            made.append(t)
            break
        else:
            unplaced.append(ref)
    if unplaced:
        for t in made:
            board.Remove(t)
    return unplaced


TP_TEXT = 0.8
missing = tp_labels(False)
if missing:
    missing = tp_labels(True)
    print('test points labelled with their designators; no room for the signal names')
print('test point labels:', 'no room at ' + ' '.join(missing) if missing else 'all placed')
# The revision label; gen/production.sh adds the commit to it in the production files.
text(f"{data['name']} rev {data['rev']}", 50, 60, pcbnew.B_SilkS, 1.2)
pcbnew.SaveBoard(out, board)
print(len(data['parts']), 'footprints,', len(nets), 'nets')
