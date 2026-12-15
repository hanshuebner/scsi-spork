"""Load symbols from the KiCad libraries and describe their pins."""
import copy
import os

from sexp import Q, child, children, parse

KICAD_SYMBOLS = '/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols'
_cache = {}


def _lib(name):
    if name not in _cache:
        tree = parse(open(os.path.join(KICAD_SYMBOLS, name + '.kicad_sym')).read())
        _cache[name] = {s[1]: s for s in children(tree, 'symbol')}
    return _cache[name]


def load(lib_id):
    """Return the flattened symbol node for 'Lib:Name' (extends resolved)."""
    lib, name = lib_id.split(':')
    syms = _lib(lib)
    sym = copy.deepcopy(syms[name])
    ext = child(sym, 'extends')
    if ext:
        parent = load(lib + ':' + ext[1])
        props = {p[1]: p for p in children(sym, 'property')}
        out = [parent[0], Q(name)]
        for c in parent[2:]:
            if isinstance(c, list) and c[0] == 'property' and c[1] in props:
                out.append(props.pop(c[1]))
            elif isinstance(c, list) and c[0] == 'symbol':
                c[1] = Q(name + c[1][len(ext[1]):])
                out.append(c)
            elif not (isinstance(c, list) and c[0] == 'extends'):
                out.append(c)
        out.extend(props.values())
        sym = out
    return sym


def pins(sym):
    """List of dicts: number, name, type, unit, x, y, angle."""
    base = sym[1]
    res = []
    for sub in children(sym, 'symbol'):
        unit = int(sub[1][len(base) + 1:].split('_')[0])
        for p in children(sub, 'pin'):
            at = child(p, 'at')
            res.append(dict(number=str(child(p, 'number')[1]), name=str(child(p, 'name')[1]),
                            type=p[1], unit=unit, x=float(at[1]), y=float(at[2]),
                            angle=int(float(at[3])) if len(at) > 3 else 0,
                            hidden='hide' in p or any(isinstance(c, list) and c[0] == 'hide' and c[1:] == ['yes'] for c in p)))
    return res
