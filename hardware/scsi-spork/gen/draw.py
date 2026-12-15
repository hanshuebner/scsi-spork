"""Hand-placed schematic sheets: explicit symbol positions and wires.

Coordinates are in grid units of 2.54 mm, y down. Connectivity comes from the
wires; check_netlist.py compares the result with the netlist in design.py.
"""
import sch
from sch import Q, effects, libsym, prop, rot, uid

G = 2.54


class Drawing:
    def __init__(self, sheet):
        self.sheet = sheet
        self.placed = {}  # (reference, unit) -> position
        self.segments = []
        self.labels = []
        self.powers = []
        self.graphics = []
        self.parts = {p.ref: p for p in sheet.parts}
        sheet.drawing = self

    def add(self, *parts):
        """Add parts to the sheet; place them with put()."""
        for p in parts:
            self.sheet.add(p)
            self.parts[p.ref] = p
        return parts[0] if len(parts) == 1 else parts

    # -- placement -----------------------------------------------------------
    def put(self, part, x, y, angle=0, mirror=False, fields=None, unit=1):
        """Place a part. fields: 'right', 'left', 'top', 'above' (both lines over an IC),
        'inline' (one line over a resistor), 'gate' or 'tp' (reference only)
        or an (x, y) offset of the first line."""
        ref = part if isinstance(part, str) else part.ref
        if not isinstance(part, str):
            self.parts[ref] = part
        if (ref, unit) in self.placed:
            raise ValueError(f'{ref} unit {unit} placed twice')
        self.placed[ref, unit] = (x, y, angle, mirror, fields)

    def _pin_xy(self, ref, p):
        x, y, angle, mirror, _ = self.placed[ref, p['unit'] or 1]
        px, py = rot(p['x'], p['y'], angle)
        if mirror:
            px = -px
        return (round(x + px / G, 4), round(y - py / G, 4))

    def pin(self, name):
        ref, pin = name.split('.', 1)
        hits = [p for p in self.parts[ref].sym.pins if pin in (p['number'], p['name'])]
        if not hits:
            raise KeyError(name)
        return self._pin_xy(ref, hits[0])

    def _pt(self, p, prev):
        if isinstance(p, str):
            return self.pin(p)
        x, y = p
        return (prev[0] if x is None else x, prev[1] if y is None else y)

    # -- connections ---------------------------------------------------------
    def wire(self, *points):
        """Orthogonal wire through points: 'REF.PIN' or (x, y); None keeps the previous coordinate."""
        prev = self._pt(points[0], None)
        for p in points[1:]:
            cur = self._pt(p, prev)
            if cur[0] != prev[0] and cur[1] != prev[1]:
                raise ValueError(f'{self.sheet.name}: diagonal wire {prev} - {cur} in {points}')
            if cur != prev:
                self.segments.append((prev, cur))
            prev = cur

    def label(self, net, at, d='R', shape='passive', local=False):
        """Net label; global when the net leaves the sheet, unless local is set."""
        self.labels.append((net, self._pt(at, None), d, shape, local))

    def power(self, net, at, d=None):
        self.powers.append((net, self._pt(at, None), d or ('D' if sch.POWER_NETS[net] == 'gnd' else 'U')))

    def gnd(self, *ats):
        for at in ats:
            self.power('GND', at)

    # -- annotation ----------------------------------------------------------
    def block(self, title, x0, y0, x1, y1):
        self.graphics.append(['rectangle', ['start', x0 * G, y0 * G], ['end', x1 * G, y1 * G],
                              ['stroke', ['width', 0.15], ['type', 'dash'], ['color', 110, 110, 110, 1]],
                              ['fill', ['type', 'none']], ['uuid', uid(self.sheet.name, 'block', title)]])
        self.text(title, x0 + 0.7, y0 + 1.9, size=2.0, bold=True)

    def text(self, t, x, y, size=1.27, bold=False):
        e = effects('left bottom', size=size)
        if bold:
            e[1].append(['bold', 'yes'])
        self.graphics.append(['text', Q(t), ['exclude_from_sim', 'no'], ['at', x * G, y * G, 0], e,
                              ['uuid', uid(self.sheet.name, 'text', t, x, y)]])

    # -- output --------------------------------------------------------------
    def items(self, project, path, used):
        missing = [(p.ref, u) for p in self.sheet.parts for u in p.sym.units
                   if p.unit_sheet.get(u, self.sheet.name) == self.sheet.name and (p.ref, u) not in self.placed]
        if missing:
            raise ValueError(f'{self.sheet.name}: not placed: {missing}')
        out = list(self.graphics)
        pins = []
        for ref, unit in self.placed:
            out += self._symbol(self.parts[ref], unit, path, used)
            for p in self.parts[ref].sym.unit_pins(unit):
                if p['hidden'] and self.parts[ref].nets[p['number']] is None:
                    continue
                at = self._pin_xy(ref, p)
                pins.append(at)
                if self.parts[ref].nets[p['number']] is None:
                    out.append(['no_connect', ['at', at[0] * G, at[1] * G], ['uuid', uid(path, ref, p['number'], 'nc')]])
        anchors = set(pins) | {a for _, a, *_ in self.labels} | {a for _, a, _ in self.powers}
        out += self._wires(set(pins), anchors, path)
        for k, (net, (x, y), d, shape, local) in enumerate(self.labels):
            node = project._label(net, x * G, y * G, d, (path, 'label', net, k), local)
            if node[0] == 'global_label':
                node[2] = ['shape', shape]
            out.append(node)
        for k, (net, (x, y), d) in enumerate(self.powers):
            out += project._power(net, round(x * G, 4), round(y * G, 4), d, (path, 'power', net, k), path, used)
        return out

    def _wires(self, pins, anchors, path):
        ends = [p for s in self.segments for p in s]
        points = set(ends) | anchors

        def inside(p, s):
            (x0, y0), (x1, y1) = s
            return p not in s and min(x0, x1) <= p[0] <= max(x0, x1) and min(y0, y1) <= p[1] <= max(y0, y1)

        pieces = set()
        for s in self.segments:
            cuts = sorted({p for p in points if inside(p, s)} | set(s))
            pieces |= set(zip(cuts, cuts[1:]))
        out = []
        count = {}
        for a, b in sorted(pieces):
            out.append(['wire', ['pts', ['xy', a[0] * G, a[1] * G], ['xy', b[0] * G, b[1] * G]],
                        ['stroke', ['width', 0], ['type', 'default']], ['uuid', uid(path, 'wire', a, b)]])
            for p in (a, b):
                count[p] = count.get(p, 0) + 1
        for p, n in sorted(count.items()):
            if n + (p in pins) >= 3:
                out.append(['junction', ['at', p[0] * G, p[1] * G], ['diameter', 0], ['color', 0, 0, 0, 0],
                            ['uuid', uid(path, 'junction', p)]])
        return out

    def _symbol(self, part, unit, path, used):
        used[part.lib_id] = True
        x, y, angle, mirror, where = self.placed[part.ref, unit]
        ox, oy = round(x * G, 4), round(y * G, 4)
        bx = part.sym.bbox
        corners = [rot(a, b, angle) for a in (bx[0], bx[2]) for b in (bx[1], bx[3])]
        xs = [(-c[0] if mirror else c[0]) for c in corners]
        ys = [-c[1] for c in corners]
        flag = part.ref.startswith('#')
        only_ref = where in ('gate', 'tp')
        vertical = max(ys) - min(ys) > max(xs) - min(xs)
        where = where or ('right' if vertical else 'top')
        fa = 90 if angle in (90, 270) else 0
        # KiCad mirrors the justification of fields on symbols turned by 90 or 180 degrees.
        flipped = (angle in (90, 180)) != mirror
        just = {'left': 'right', 'right': 'left'} if flipped else {'left': 'left', 'right': 'right'}
        if isinstance(where, tuple):
            r = (ox + where[0] * G, oy + where[1] * G, just['left'])
            v = (r[0], r[1] + 2.032, just['left'])
        elif where == 'inline':
            r = (ox - 0.4, oy - 1.9, just['right'])
            v = (ox + 0.4, oy - 1.9, just['left'])
        elif where == 'gate':
            r = v = (ox + 2.2, oy - (4.9 if mirror else 2.9), just['left'])
        elif where == 'tp':
            r = v = (ox + 1.0, oy - 2.2, just['left'])
        elif where == 'right':
            r = (ox + max(1.016 if len(part.sym.pins) == 2 else max(xs), 0) + 1.27, oy - 1.016, just['left'])
            v = (r[0], oy + 1.016, just['left'])
        elif where == 'left':
            r = (ox - 2.54, oy - 1.016, just['right'])
            v = (r[0], oy + 1.016, just['right'])
        elif where == 'above':
            body = [c for c in part.sym.pins if pin_side(c, angle) == 'L']
            left = ox + (min(xs) + (G if body else 0))
            topy = oy + min(ys)
            r = (left, topy - 3.302, just['left'])
            v = (left, topy - 1.27, just['left'])
        else:
            r = (ox, oy + min(ys) - 1.524, None)
            v = (ox, oy + max(ys) + 1.524, None)
        props = [prop('Reference', part.ref, round(r[0], 3), round(r[1], 3), fa, hide=flag, justify=r[2]),
                 prop('Value', part.value, round(v[0], 3), round(v[1], 3), fa, hide=flag or only_ref, justify=v[2]),
                 prop('Footprint', part.footprint, ox, oy, 0, hide=True),
                 prop('Datasheet', part.datasheet, ox, oy, 0, hide=True),
                 prop('Description', part.note, ox, oy, 0, hide=True)]
        for k, val in [('LCSC', part.lcsc), ('MPN', part.mpn)] + list(part.extra.items()):
            if val:
                props.append(prop(k, val, ox, oy, 0, hide=True))
        node = ['symbol', ['lib_id', Q(part.lib_id)], ['at', ox, oy, angle]]
        if mirror:
            node.append(['mirror', 'y'])
        node += [['unit', unit], ['exclude_from_sim', 'no'], ['in_bom', 'yes' if part.in_bom else 'no'],
                 ['on_board', 'yes'], ['dnp', 'yes' if part.dnp else 'no'], ['uuid', uid(path, part.ref, unit)]] + props
        for p in part.sym.unit_pins(unit):
            node.append(['pin', Q(p['number']), ['uuid', uid(path, part.ref, unit, 'pin', p['number'])]])
        node.append(['instances', ['project', Q(sch.PROJECT),
                                   ['path', Q(path), ['reference', Q(part.ref)], ['unit', unit]]]])
        return [node]


def pin_side(p, angle):
    return sch.pin_dir(p['angle'], angle)
