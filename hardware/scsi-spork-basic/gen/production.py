"""Steps of production.sh.

    production.py stamp board.kicad_pcb out.kicad_pcb TEXT
        Copy the board with TEXT in place of the revision label on the bottom silkscreen.
    production.py cpl positions.csv bom.csv cpl.csv
        Write the placement rows of the parts the BOM lists, so that JLCPCB places exactly those.

stamp runs in KiCad's Python, cpl in any Python 3.
"""
import csv
import sys


def stamp(src, dst, text):
    import pcbnew
    b = pcbnew.LoadBoard(src)
    name = b.GetFileName().rsplit('/', 1)[-1].removesuffix('.kicad_pcb')
    labels = [d for d in b.GetDrawings() if isinstance(d, pcbnew.PCB_TEXT) and d.GetLayer() == pcbnew.B_SilkS
              and d.GetText().startswith(name + ' rev ')]
    assert len(labels) == 1, f'expected one "{name} rev" label on B.SilkS, found {len(labels)}'
    labels[0].SetText(f'{name} {text}')
    pcbnew.SaveBoard(dst, b)
    print('label:', labels[0].GetText())


def cpl(positions, bom, out):
    refs = set()
    with open(bom, newline='') as f:
        for row in csv.DictReader(f):
            refs.update(r.strip() for r in row['Designator'].split(','))
    with open(positions, newline='', encoding='utf-8-sig') as f:
        rows = list(csv.reader(f))
    placed = [r for r in rows[1:] if r[0] in refs]
    missing = sorted(refs - {r[0] for r in placed})
    assert not missing, f'BOM parts without a placement: {missing}'
    with open(out, 'w', newline='') as f:
        w = csv.writer(f, lineterminator='\n')
        w.writerow(rows[0])
        w.writerows(placed)
    print(len(placed), 'placements for', len(refs), 'BOM parts')


if __name__ == '__main__':
    {'stamp': stamp, 'cpl': cpl}[sys.argv[1]](*sys.argv[2:])
