"""Assembly panel for JLCPCB: the board with a break-off rail on its left and right edges.

    panel.py board.kicad_pcb panel.kicad_pcb

The rails carry the fiducials and tooling holes of standard assembly and hold the board through
tabs with mouse bites. The front and rear edges stay free, because the SD card, USB, SCSI and power
connectors reach beyond them. The board keeps its coordinates, so the placement file of the board
also serves the panel.
"""
import re
import sys

import pcbnew

OX, OY = 50.0, 40.0           # board origin in the drawing
W, H = 100.0, 100.0           # board
GAP, RAIL = 2.0, 5.0          # routed slot between board and rail, rail width
TABS = (20.0, 60.0, 76.0)     # tab centres from the rear edge, clear of the mounting holes and of capacitors
TAB = 5.0                     # tab width
BITE, PITCH = 0.5, 0.8        # mouse-bite holes along the board edge
FID_IN = 3.85                 # fiducial centre from the outer rail edge (JLCPCB process edge)
FIDS = (('L', 10.0), ('L', 90.0), ('R', 10.0))  # three, asymmetric, so the panel has one orientation
TOOL, TOOL_Y = 2.0, (3.5, H - 3.5)


def mm(v):
    return pcbnew.FromMM(v)


def pt(x, y):
    return pcbnew.VECTOR2I(mm(OX + x), mm(OY + y))


def footprint(board, ref):
    f = pcbnew.FOOTPRINT(board)
    f.SetReference(ref)
    f.SetAttributes(pcbnew.FP_EXCLUDE_FROM_POS_FILES | pcbnew.FP_EXCLUDE_FROM_BOM | pcbnew.FP_BOARD_ONLY)
    board.Add(f)
    return f


def hole(board, ref, x, y, d):
    f = footprint(board, ref)
    f.SetPosition(pt(x, y))
    p = pcbnew.PAD(f)
    p.SetAttribute(pcbnew.PAD_ATTRIB_NPTH)
    p.SetShape(pcbnew.PAD_SHAPE_CIRCLE)
    p.SetSize(pcbnew.VECTOR2I(mm(d), mm(d)))
    p.SetDrillSize(pcbnew.VECTOR2I(mm(d), mm(d)))
    p.SetLayerSet(pcbnew.PAD.UnplatedHoleMask())
    p.SetPosition(pt(x, y))
    f.Add(p)


def fiducial(board, ref, x, y):
    f = footprint(board, ref)
    f.SetPosition(pt(x, y))
    p = pcbnew.PAD(f)
    p.SetAttribute(pcbnew.PAD_ATTRIB_SMD)
    p.SetShape(pcbnew.PAD_SHAPE_CIRCLE)
    p.SetSize(pcbnew.VECTOR2I(mm(1.0), mm(1.0)))
    ls = pcbnew.LSET()
    ls.AddLayer(pcbnew.F_Cu)
    ls.AddLayer(pcbnew.F_Mask)
    p.SetLayerSet(ls)
    p.SetLocalSolderMaskMargin(mm(0.5))  # 2 mm opening
    p.SetProperty(pcbnew.PAD_PROP_FIDUCIAL_GLBL)
    p.SetPosition(pt(x, y))
    f.Add(p)


def main(src, dst):
    board = pcbnew.LoadBoard(src)
    for d in [d for d in board.GetDrawings() if d.GetLayer() == pcbnew.Edge_Cuts]:
        board.Remove(d)

    # Outer contour: rails and board, joined by the first and last tab; the slots between tabs are cutouts.
    left, right = -GAP - RAIL, W + GAP + RAIL  # outer rail edges
    ta, tb = TABS[0] - TAB / 2, TABS[-1] + TAB / 2
    contour = [(left, 0), (-GAP, 0), (-GAP, ta), (0, ta), (0, 0), (W, 0), (W, ta), (W + GAP, ta), (W + GAP, 0),
               (right, 0), (right, H), (W + GAP, H), (W + GAP, tb), (W, tb), (W, H), (0, H), (0, tb), (-GAP, tb),
               (-GAP, H), (left, H)]
    loops = [contour]
    for y0, y1 in zip(TABS, TABS[1:]):
        s0, s1 = y0 + TAB / 2, y1 - TAB / 2
        loops += [[(-GAP, s0), (0, s0), (0, s1), (-GAP, s1)], [(W, s0), (W + GAP, s0), (W + GAP, s1), (W, s1)]]
    for loop in loops:
        for (x0, y0), (x1, y1) in zip(loop, loop[1:] + loop[:1]):
            s = pcbnew.PCB_SHAPE(board, pcbnew.SHAPE_T_SEGMENT)
            s.SetStart(pt(x0, y0))
            s.SetEnd(pt(x1, y1))
            s.SetLayer(pcbnew.Edge_Cuts)
            s.SetWidth(mm(0.05))
            board.Add(s)

    # The holes touch the board edge from outside, so the break stays outside the board's copper clearance.
    n = 0
    count = int((TAB - BITE) // PITCH) + 1
    for y in TABS:
        for k in range(count):
            yy = y - (count - 1) * PITCH / 2 + k * PITCH
            for x in (-BITE / 2, W + BITE / 2):
                n += 1
                hole(board, f'MB{n}', x, yy, BITE)
    for i, (side, y) in enumerate(FIDS):
        fiducial(board, f'FID{i + 1}', left + FID_IN if side == 'L' else right - FID_IN, y)
    for i, (x, y) in enumerate((x, y) for x in (left + RAIL / 2, right - RAIL / 2) for y in TOOL_Y):
        hole(board, f'TH{i + 1}', x, y, TOOL)

    board.Save(dst)
    fab_fields(dst)


def fab_fields(path):
    """Move the reference and value of the panel's own footprints to the fabrication layer."""
    with open(path) as f:
        parts = f.read().split('\n\t(footprint ')
    for i, part in enumerate(parts[1:], 1):
        if re.search(r'\(property "Reference" "(MB|FID|TH)\d+"', part):
            parts[i] = part.replace('(layer "F.SilkS")', '(layer "F.Fab")')
    with open(path, 'w') as f:
        f.write('\n\t(footprint '.join(parts))


if __name__ == '__main__':
    main(*sys.argv[1:3])
