#!/usr/bin/env python3
"""Write JLCPCB BOM files for the full and the lite build to ../bom/."""
import collections
import csv
import os

import design

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'bom')


def main():
    os.makedirs(OUT, exist_ok=True)
    for build in ('full', 'lite'):
        rows = collections.OrderedDict()
        for s in design.pr.sheets:
            for p in s.parts:
                if p.in_bom and build in p.extra.get('Builds', '').split(', '):
                    rows.setdefault((p.lcsc, p.mpn, p.value, p.footprint), []).append(p.ref)
        with open(os.path.join(OUT, f'scsi-spork-{build}.csv'), 'w', newline='') as f:
            w = csv.writer(f)
            w.writerow(['Comment', 'Designator', 'Footprint', 'LCSC Part #', 'MPN', 'Quantity'])
            for (lcsc, mpn, value, fp), refs in rows.items():
                w.writerow([value, ','.join(refs), fp.split(':')[-1], lcsc, mpn, len(refs)])
        print(build, sum(map(len, rows.values())), 'parts,', len(rows), 'types')


if __name__ == '__main__':
    main()
