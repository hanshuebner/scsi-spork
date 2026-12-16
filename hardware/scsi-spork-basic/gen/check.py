#!/usr/bin/env python3
"""Compare a netlist exported by KiCad with design.py; count the GPIOs in use."""
import sys

import design
from check_netlist import compare

u = next(p for s in design.pr.sheets for p in s.parts if p.ref == 'U1')
gpios = [p['number'] for p in u.sym.pins if p['name'].startswith('GPIO')]
print(sum(1 for n in gpios if u.nets[n]), 'of', len(gpios), 'GPIOs in use')
sys.exit(bool(compare(design.pr, sys.argv[1])))
