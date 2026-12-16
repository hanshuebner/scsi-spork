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
        if p.in_bom and not p.dnp and not p.hand:
            rows.setdefault((p.lcsc, p.mpn, p.footprint), []).append(p)
with open(os.path.join(OUT, 'scsi-spork-basic.csv'), 'w', newline='') as f:
    w = csv.writer(f)
    w.writerow(['Comment', 'Designator', 'Footprint', 'LCSC Part #', 'MPN', 'Quantity'])
    for (lcsc, mpn, fp), ps in rows.items():
        w.writerow([' / '.join(dict.fromkeys(p.value for p in ps)), ','.join(p.ref for p in ps), fp.split(':')[-1], lcsc, mpn, len(ps)])
print(sum(map(len, rows.values())), 'parts,', len(rows), 'types')
