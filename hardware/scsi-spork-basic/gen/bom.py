#!/usr/bin/env python3
"""Write the JLCPCB parts list to ../bom/."""
import collections
import csv
import os

import design

OUT = os.path.join(design.HERE, '..', 'bom')
os.makedirs(OUT, exist_ok=True)
rows = collections.OrderedDict()
for s in design.pr.sheets:
    for p in s.parts:
        if p.in_bom and not p.dnp:
            rows.setdefault((p.lcsc, p.mpn, p.value, p.footprint), []).append(p.ref)
with open(os.path.join(OUT, 'scsi-spork-basic.csv'), 'w', newline='') as f:
    w = csv.writer(f)
    w.writerow(['Comment', 'Designator', 'Footprint', 'LCSC Part #', 'MPN', 'Quantity'])
    for (lcsc, mpn, value, fp), refs in rows.items():
        w.writerow([value, ','.join(refs), fp.split(':')[-1], lcsc, mpn, len(refs)])
print(sum(map(len, rows.values())), 'parts,', len(rows), 'types')
