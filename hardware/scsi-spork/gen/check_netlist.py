#!/usr/bin/env python3
"""Compare a netlist exported by KiCad with the netlist in design.py, pin by pin."""
import sys

from sexp import child, children, parse


def compare(project, path):
    """Print the differences, return their number."""
    got = {}
    for net in children(child(parse(open(path).read()), 'nets'), 'net'):
        name = child(net, 'name')[1]
        for node in children(net, 'node'):
            got[child(node, 'ref')[1], child(node, 'pin')[1]] = name
    want = {(p.ref, num): net for s in project.sheets for p in s.parts if not p.ref.startswith('#')
            for num, net in p.nets.items()}
    errors = [f'{k}: missing in KiCad' for k in want if k not in got] + [f'{k}: not in design' for k in got if k not in want]
    for key, net in want.items():
        name = got.get(key, '')
        if net is None:
            if not name.startswith('unconnected-'):
                errors.append(f'{key}: should be unconnected, is on {name}')
        elif name.split('/')[-1] != net:
            errors.append(f'{key}: should be on {net}, is on {name}')
    names = {}
    for key, net in want.items():
        if net is not None:
            names.setdefault(net, set()).add(got.get(key, ''))
    errors += [f'{net}: split into {", ".join(sorted(n))}' for net, n in names.items() if len(n) > 1]
    for e in errors:
        print(e)
    print(f'{len(want)} pins compared, {len(errors)} differences')
    return len(errors)


if __name__ == '__main__':
    import design
    sys.exit(bool(compare(design.pr, sys.argv[1])))
