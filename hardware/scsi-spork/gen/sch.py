"""Write a hierarchical KiCad schematic from a netlist-style description.

Every symbol pin gets a net label, power symbol or no-connect flag at its
connection point, so connectivity is defined entirely by net names. Symbols are
packed onto each sheet in the order they are added; `Sheet.row()` starts a new
row.
"""
import copy
import math
import os
import uuid as uuidlib

import symlib
from sexp import Q, child, children, dump

PROJECT = 'scsi-spork'
PROJECT_LIB = 'scsi-spork'
GRID = 2.54
FONT = 1.27
CHAR_W = 1.1  # approximate width of a 1.27 mm label character

# Nets drawn with power symbols. Value is the symbol style: 'gnd' or 'up'.
POWER_NETS = {}

_ns = uuidlib.UUID('5c5150a0-0000-4000-8000-000000000000')


def uid(*parts):
    return Q(str(uuidlib.uuid5(_ns, '/'.join(str(p) for p in parts))))


def snap(v, g=GRID):
    return round(v / g) * g


def effects(justify=None, hide=False, size=FONT):
    e = ['effects', ['font', ['size', size, size]]]
    if justify:
        e.append(['justify'] + justify.split())
    if hide:
        e.append(['hide', 'yes'])
    return e


def prop(name, value, x, y, angle=0, hide=False, justify=None):
    return ['property', Q(name), Q(value), ['at', x, y, angle], effects(justify, hide)]


# ---------------------------------------------------------------------------
# Library symbols


class LibSymbol:
    def __init__(self, lib_id, node):
        self.lib_id = lib_id
        self.node = node
        self.pins = symlib.pins(node)
        self.units = sorted({p['unit'] for p in self.pins if p['unit'] > 0}) or [1]
        self.is_power = child(node, 'power') is not None
        xs, ys = [], []
        self._extent(node, xs, ys)
        self.bbox = (min(xs), min(ys), max(xs), max(ys)) if xs else (-2.54, -2.54, 2.54, 2.54)

    def _extent(self, node, xs, ys):
        for c in node[1:]:
            if not isinstance(c, list):
                continue
            if c[0] in ('property',):
                continue
            if c[0] in ('xy', 'start', 'end', 'center', 'mid') and len(c) >= 3:
                xs.append(float(c[1]))
                ys.append(float(c[2]))
            elif c[0] == 'pin':
                at = child(c, 'at')
                xs.append(float(at[1]))
                ys.append(float(at[2]))
            else:
                self._extent(c, xs, ys)

    def embedded(self):
        n = copy.deepcopy(self.node)
        n[1] = Q(self.lib_id)
        return n

    def unit_pins(self, unit):
        return [p for p in self.pins if p['unit'] in (unit, 0)]


_symbols = {}
custom_symbols = {}


def libsym(lib_id):
    if lib_id not in _symbols:
        lib, name = lib_id.split(':')
        if lib == PROJECT_LIB:
            node = custom_symbols[name]
        else:
            node = symlib.load(lib_id)
        _symbols[lib_id] = LibSymbol(lib_id, node)
    return _symbols[lib_id]


def copy_symbol(src_lib_id, new_name, **props):
    """Register a project-library copy of a KiCad symbol under a new name."""
    node = symlib.load(src_lib_id)
    old = node[1]
    node[1] = Q(new_name)
    for c in node:
        if isinstance(c, list) and c[0] == 'symbol':
            c[1] = Q(new_name + c[1][len(old):])
        if isinstance(c, list) and c[0] == 'property' and c[1] in props:
            c[2] = Q(props[c[1]])
    custom_symbols[new_name] = node
    return PROJECT_LIB + ':' + new_name


def box_symbol(name, ref='U', left=(), right=(), top=(), bottom=(), width=None, description=''):
    """Register a rectangular symbol. Pin lists hold (number, name, type) or None for a gap."""
    longest = max([len(p[1]) for side in (left, right) for p in side if p] + [4])
    w = width or snap(max(10.16, longest * 2 * 1.0 + 5.08), 5.08)
    rows = max(len(left), len(right), 1)
    h = snap(rows * GRID + GRID, GRID)
    top_w = max(len(top), len(bottom)) * GRID
    w = max(w, snap(top_w + 5.08, 5.08))
    x0, x1 = -w / 2, w / 2
    y0, y1 = h / 2, -h / 2
    plen = 2.54
    pins = []

    def add(p, x, y, ang):
        if p:
            num, pname, ptype = p
            pins.append(['pin', ptype, 'line', ['at', x, y, ang], ['length', plen],
                         ['name', Q(pname), effects()], ['number', Q(num), effects()]])

    for i, p in enumerate(left):
        add(p, x0 - plen, y0 - GRID - i * GRID, 0)
    for i, p in enumerate(right):
        add(p, x1 + plen, y0 - GRID - i * GRID, 180)
    for i, p in enumerate(top):
        add(p, x0 + GRID * (i + 1), y0 + plen, 270)
    for i, p in enumerate(bottom):
        add(p, x0 + GRID * (i + 1), y1 - plen, 90)
    node = ['symbol', Q(name), ['pin_names', ['offset', 1.016]], ['exclude_from_sim', 'no'],
            ['in_bom', 'yes'], ['on_board', 'yes'],
            prop('Reference', ref, x0, y0 + 1.27, justify='left bottom'),
            prop('Value', name, x0, y1 - 1.27, justify='left top'),
            prop('Footprint', '', 0, 0, hide=True),
            prop('Datasheet', '', 0, 0, hide=True),
            prop('Description', description, 0, 0, hide=True),
            ['symbol', Q(name + '_0_1'),
             ['rectangle', ['start', x0, y0], ['end', x1, y1],
              ['stroke', ['width', 0.254], ['type', 'default']], ['fill', ['type', 'background']]]],
            ['symbol', Q(name + '_1_1')] + pins]
    custom_symbols[name] = node
    return PROJECT_LIB + ':' + name


def unit_box_symbol(name, units, ref='U', description=''):
    """Register a symbol with one rectangle per unit. units: dicts of box_symbol arguments."""
    node = None
    for k, u in enumerate(units, 1):
        box_symbol(name, ref, description=description, **u)
        part = custom_symbols.pop(name)
        subs = [c for c in part if isinstance(c, list) and c[0] == 'symbol']
        body = ['symbol', Q(f'{name}_{k}_1')] + subs[0][2:] + subs[1][2:]
        if node is None:
            node = [c for c in part if not (isinstance(c, list) and c[0] == 'symbol')]
        node.append(body)
    custom_symbols[name] = node
    return PROJECT_LIB + ':' + name


def power_symbol(net, style):
    """Register a power symbol whose value names the global net."""
    name = 'PWR_' + ''.join(ch if ch.isalnum() else '_' for ch in net)
    if name in custom_symbols:
        return PROJECT_LIB + ':' + name
    if style == 'gnd':
        gfx = [['polyline', ['pts', ['xy', 0, 0], ['xy', 0, -1.27], ['xy', 1.27, -1.27], ['xy', 0, -2.54],
                                ['xy', -1.27, -1.27], ['xy', 0, -1.27]],
                ['stroke', ['width', 0], ['type', 'default']], ['fill', ['type', 'none']]]]
        vy = -3.81
    else:
        gfx = [['polyline', ['pts', ['xy', -0.762, 1.27], ['xy', 0, 2.54]],
                ['stroke', ['width', 0], ['type', 'default']], ['fill', ['type', 'none']]],
               ['polyline', ['pts', ['xy', 0, 0], ['xy', 0, 2.54]],
                ['stroke', ['width', 0], ['type', 'default']], ['fill', ['type', 'none']]],
               ['polyline', ['pts', ['xy', 0, 2.54], ['xy', 0.762, 1.27]],
                ['stroke', ['width', 0], ['type', 'default']], ['fill', ['type', 'none']]]]
        vy = 3.556
    node = ['symbol', Q(name), ['power'], ['pin_names', ['offset', 0]], ['exclude_from_sim', 'no'],
            ['in_bom', 'no'], ['on_board', 'yes'],
            prop('Reference', '#PWR', 0, -6.35, hide=True),
            prop('Value', net, 0, vy),
            prop('Footprint', '', 0, 0, hide=True),
            prop('Datasheet', '', 0, 0, hide=True),
            prop('Description', 'Power symbol for net ' + net, 0, 0, hide=True),
            ['symbol', Q(name + '_0_1')] + gfx,
            ['symbol', Q(name + '_1_1'),
             ['pin', 'power_in', 'line', ['at', 0, 0, 90 if style != 'gnd' else 270], ['length', 0],
              ['hide', 'yes'], ['name', Q(net), effects()], ['number', Q('1'), effects()]]]]
    custom_symbols[name] = node
    return PROJECT_LIB + ':' + name


# ---------------------------------------------------------------------------
# Placement geometry

def rot(px, py, angle):
    """Rotate a library point (y up) by the symbol angle (counter-clockwise)."""
    a = math.radians(angle)
    return (round(px * math.cos(a) - py * math.sin(a), 4), round(px * math.sin(a) + py * math.cos(a), 4))


def pin_dir(pin_angle, sym_angle):
    """Outward direction of a pin on the sheet: 'L', 'R', 'U' or 'D'."""
    a = (pin_angle + sym_angle) % 360
    # A pin at angle 0 points into the body to the right: it sits on the left.
    return {0: 'L', 180: 'R', 90: 'D', 270: 'U'}[a]


# ---------------------------------------------------------------------------
# Parts and sheets


class Part:
    def __init__(self, ref, lib_id, value, pins, footprint='', lcsc='', mpn='', dnp=False,
                 angle=0, datasheet='', note='', extra=None, in_bom=True):
        self.ref = ref
        self.lib_id = lib_id
        self.value = value
        self.conn = dict(pins)
        self.footprint = footprint
        self.lcsc = lcsc
        self.mpn = mpn
        self.dnp = dnp
        self.angle = angle
        self.datasheet = datasheet
        self.note = note
        self.extra = extra or {}
        self.in_bom = in_bom
        self.sym = libsym(lib_id)
        self.unit_sheet = {}  # unit -> sheet name, for units drawn on another sheet
        self._resolve()

    def _resolve(self):
        """Map connection keys (pin number or unique pin name) to pin numbers."""
        by_num = {p['number']: p for p in self.sym.pins}
        by_name = {}
        for p in self.sym.pins:
            by_name.setdefault(p['name'], []).append(p)
        resolved = {}
        for key, net in self.conn.items():
            key = str(key)
            if key in by_num:
                resolved[key] = net
            elif key in by_name:
                nums = {p['number'] for p in by_name[key]}
                for n in nums:
                    resolved[n] = net
            else:
                raise KeyError(f'{self.ref}: no pin {key} on {self.lib_id}')
        missing = [p for p in self.sym.pins if p['number'] not in resolved]
        if missing:
            raise KeyError(f'{self.ref}: unconnected pins ' +
                           ', '.join(f"{p['number']}:{p['name']}" for p in missing) +
                           ' (map them to a net or to None for no-connect)')
        self.nets = resolved


class Sheet:
    def __init__(self, name, title, paper='A3'):
        self.name = name
        self.title = title
        self.paper = paper
        self.parts = []
        self.texts = []
        self.rows = [[]]
        self.col_starts = {0}
        self.drawing = None

    def column(self):
        """Start a new column of rows to the right of everything placed so far."""
        self.row()
        self.col_starts.add(len(self.rows) - 1)

    def add(self, *parts):
        for p in parts:
            self.parts.append(p)
            self.rows[-1].append(p)
        return parts[0] if len(parts) == 1 else parts

    def row(self):
        if self.rows[-1]:
            self.rows.append([])

    def note(self, text):
        self.texts.append(text)


PAPER = {'A4': (297, 210), 'A3': (420, 297), 'A2': (594, 420), 'A1': (841, 594)}


class Project:
    def __init__(self, title, rev, date, company, comments=()):
        self.title = title
        self.rev = rev
        self.date = date
        self.company = company
        self.comments = comments
        self.sheets = []
        self.boxed = set()  # single-sheet nets drawn with global labels
        self.root_uuid = uid('root')

    def sheet(self, name, title, paper='A3'):
        s = Sheet(name, title, paper)
        self.sheets.append(s)
        return s

    # -- net bookkeeping -----------------------------------------------------
    def check(self):
        refs = {}
        net_sheets = {}
        for s in self.sheets:
            for p in s.parts:
                key = (p.ref, p.lib_id)
                if p.ref in refs and refs[p.ref] != p.lib_id:
                    raise ValueError(f'duplicate reference {p.ref}')
                refs[p.ref] = p.lib_id
                for pin in p.sym.pins:
                    n = p.nets[pin['number']]
                    if n:
                        net_sheets.setdefault(n, set()).add(p.unit_sheet.get(pin['unit'], s.name))
        single = {n for n, ss in net_sheets.items() if len(ss) == 1}
        counts = {}
        for s in self.sheets:
            for p in s.parts:
                for n in p.nets.values():
                    if n:
                        counts[n] = counts.get(n, 0) + 1
        lonely = sorted(n for n, c in counts.items() if c == 1 and n not in POWER_NETS)
        self.global_nets = {n for n, ss in net_sheets.items() if len(ss) > 1} | self.boxed
        return lonely

    # -- writing -------------------------------------------------------------
    def write(self, outdir):
        lonely = self.check()
        if lonely:
            raise ValueError('nets with a single connection: ' + ', '.join(lonely))
        os.makedirs(outdir, exist_ok=True)
        sheet_nodes = []
        for i, s in enumerate(self.sheets):
            suuid = uid('sheet', s.name)
            fname = s.name + '.kicad_sch'
            path = f'/{self.root_uuid}/{suuid}'
            node = self._sheet_file(s, path, page=i + 2)
            open(os.path.join(outdir, fname), 'w').write(dump(node) + '\n')
            x, y = 25.4 + (i % 4) * 63.5, 38.1 + (i // 4) * 38.1
            sheet_nodes.append(
                ['sheet', ['at', x, y], ['size', 50.8, 25.4], ['exclude_from_sim', 'no'], ['in_bom', 'yes'],
                 ['on_board', 'yes'], ['dnp', 'no'], ['fields_autoplaced', 'yes'],
                 ['stroke', ['width', 0.1524], ['type', 'solid']], ['fill', ['color', 0, 0, 0, 0.0]],
                 ['uuid', suuid],
                 ['property', Q('Sheetname'), Q(s.title), ['at', x, y - 0.7116, 0],
                  effects('left bottom')],
                 ['property', Q('Sheetfile'), Q(fname), ['at', x, y + 26.0, 0],
                  effects('left top')],
                 ['instances', ['project', Q(PROJECT), ['path', Q('/' + self.root_uuid), ['page', Q(str(i + 2))]]]]])
        texts = []
        below = 38.1 + (len(self.sheets) - 1) // 4 * 38.1 + 25.4 + 12.7  # under the last row of sheets
        for k, line in enumerate(self.comments):
            texts.append(['text', Q(line), ['exclude_from_sim', 'no'], ['at', 25.4, round(below + k * 5.08, 2), 0],
                          effects('left bottom', size=2.0), ['uuid', uid('roottext', k)]])
        root = ['kicad_sch', ['version', 20250114], ['generator', Q('eeschema')], ['generator_version', Q('9.0')],
                ['uuid', self.root_uuid], ['paper', Q('A4')], self._title_block('Overview', 1),
                ['lib_symbols']] + sheet_nodes + texts + [
                   ['sheet_instances', ['path', Q('/'), ['page', Q('1')]]],
                   ['embedded_fonts', 'no']]
        open(os.path.join(outdir, PROJECT + '.kicad_sch'), 'w').write(dump(root) + '\n')
        self._write_lib(outdir)

    def _title_block(self, sheet_title, page):
        tb = ['title_block', ['title', Q(self.title + ' — ' + sheet_title)], ['date', Q(self.date)],
              ['rev', Q(self.rev)], ['company', Q(self.company)]]
        for k, c in enumerate(self.comments[:1]):
            tb.append(['comment', k + 1, Q(c)])
        return tb

    def _write_lib(self, outdir):
        lib = ['kicad_symbol_lib', ['version', 20241209], ['generator', Q('scsi-spork-gen')],
               ['generator_version', Q('1.0')]]
        for name in sorted(custom_symbols):
            lib.append(copy.deepcopy(custom_symbols[name]))
        open(os.path.join(outdir, PROJECT_LIB + '.kicad_sym'), 'w').write(dump(lib) + '\n')

    def _sheet_file(self, s, path, page):
        items = []
        used = {}
        w, h = PAPER[s.paper]
        margin = 20.32
        x_left = margin + 10.16
        cx, cy = x_left, margin + 7.62
        col_right = x_left
        max_y = cy
        row_h = 0
        if s.drawing:
            items += s.drawing.items(self, path, used)
        for ri, row in enumerate([] if s.drawing else s.rows):
            if ri in s.col_starts and ri > 0:
                x_left = col_right + 12.7
                cx, cy = x_left, margin + 7.62
            for part in row:
                for unit in part.sym.units:
                    box = self._unit_box(part, unit)
                    bw, bh = box[2] - box[0], box[3] - box[1]
                    if cx + bw > w - margin and cx > x_left:
                        cx = x_left
                        cy += row_h + 5.08
                        row_h = 0
                    ox = snap(cx - box[0])
                    oy = snap(cy - box[1])
                    items += self._place(part, unit, ox, oy, path, used)
                    cx += bw + 7.62
                    col_right = max(col_right, cx)
                    row_h = max(row_h, bh)
            cx = x_left
            cy += row_h + 7.62
            max_y = max(max_y, cy)
            row_h = 0
        cy = max_y
        if cy > h - margin:
            raise ValueError(f'sheet {s.name} overflows {s.paper}: needs {cy:.0f} mm')
        for k, t in enumerate(s.texts):
            items.append(['text', Q(t), ['exclude_from_sim', 'no'], ['at', margin, h - margin - 25.4 + k * 3.81, 0],
                          effects('left bottom', size=1.524), ['uuid', uid(s.name, 'text', k)]])
        libs = [libsym(l).embedded() for l in sorted(used)]
        return ['kicad_sch', ['version', 20250114], ['generator', Q('eeschema')],
                ['generator_version', Q('9.0')], ['uuid', uid('file', s.name)], ['paper', Q(s.paper)],
                self._title_block(s.title, page), ['lib_symbols'] + libs] + items + [['embedded_fonts', 'no']]

    def _label_len(self, net):
        return (len(net) * CHAR_W + 3.0) if net else 1.5

    def _unit_box(self, part, unit):
        """Bounding box on the sheet (y down) relative to the symbol origin, including labels."""
        x0, y0, x1, y1 = part.sym.bbox
        pts = [rot(x0, y0, part.angle), rot(x1, y1, part.angle), rot(x0, y1, part.angle), rot(x1, y0, part.angle)]
        xs = [p[0] for p in pts]
        ys = [-p[1] for p in pts]
        bx0, bx1, by0, by1 = min(xs), max(xs), min(ys), max(ys)
        for p in part.sym.unit_pins(unit):
            if p['hidden']:
                continue
            px, py = rot(p['x'], p['y'], part.angle)
            sx, sy = px, -py
            net = part.nets.get(p['number'])
            d = pin_dir(p['angle'], part.angle)
            ext = 5.08 if net in POWER_NETS else self._label_len(net)
            if d == 'L':
                bx0 = min(bx0, sx - ext)
            elif d == 'R':
                bx1 = max(bx1, sx + ext)
            elif d == 'U':
                by0 = min(by0, sy - ext)
            else:
                by1 = max(by1, sy + ext)
        return (bx0 - 1.27, by0 - 3.81, bx1 + 1.27, by1 + 3.81)

    def _place(self, part, unit, ox, oy, path, used):
        used[part.lib_id] = True
        sym_uuid = uid(path, part.ref, unit)
        x0, y0, x1, y1 = part.sym.bbox
        top = oy - max(y1, -y0) - 1.27 if part.angle in (0, 180) else oy - max(x1, -x0) - 1.27
        bot = oy + max(y1, -y0) + 1.27 if part.angle in (0, 180) else oy + max(x1, -x0) + 1.27
        hide_val = part.sym.is_power
        has_top = any(pin_dir(p['angle'], part.angle) == 'U' and not p['hidden'] for p in part.sym.unit_pins(unit))
        if has_top:
            left = ox + min(rot(x0, 0, part.angle)[0], rot(x1, 0, part.angle)[0])
            ref_prop = prop('Reference', part.ref, round(left - 1.27, 3), top + 1.27, 0, justify='right')
        else:
            ref_prop = prop('Reference', part.ref, ox, top - 1.27, 0)
        props = [
            ref_prop,
            prop('Value', part.value, ox, bot + 1.27, 0, hide=hide_val),
            prop('Footprint', part.footprint, ox, oy, 0, hide=True),
            prop('Datasheet', part.datasheet, ox, oy, 0, hide=True),
            prop('Description', part.note, ox, oy, 0, hide=True),
        ]
        if part.lcsc:
            props.append(prop('LCSC', part.lcsc, ox, oy, 0, hide=True))
        if part.mpn:
            props.append(prop('MPN', part.mpn, ox, oy, 0, hide=True))
        for k, v in part.extra.items():
            props.append(prop(k, v, ox, oy, 0, hide=True))
        in_bom = 'yes' if part.in_bom else 'no'
        node = ['symbol', ['lib_id', Q(part.lib_id)], ['at', ox, oy, part.angle], ['unit', unit],
                ['exclude_from_sim', 'no'], ['in_bom', in_bom], ['on_board', 'yes'],
                ['dnp', 'yes' if part.dnp else 'no'], ['uuid', sym_uuid]] + props
        for p in part.sym.unit_pins(unit):
            node.append(['pin', Q(p['number']), ['uuid', uid(path, part.ref, unit, 'pin', p['number'])]])
        node.append(['instances', ['project', Q(PROJECT),
                                   ['path', Q(path), ['reference', Q(part.ref)], ['unit', unit]]]])
        items = [node]
        seen = set()
        for p in part.sym.unit_pins(unit):
            px, py = rot(p['x'], p['y'], part.angle)
            sx, sy = round(ox + px, 4), round(oy - py, 4)
            net = part.nets[p['number']]
            if (sx, sy) in seen:
                continue
            seen.add((sx, sy))
            if p['hidden'] and not any(q for q in part.sym.unit_pins(unit)
                                       if not q['hidden'] and rot(q['x'], q['y'], part.angle) == (px, py)):
                if net is None:
                    continue
                raise ValueError(f"{part.ref}: hidden pin {p['number']} is not stacked on a visible pin")
            d = pin_dir(p['angle'], part.angle)
            key = (path, part.ref, unit, p['number'])
            if net is None:
                items.append(['no_connect', ['at', sx, sy], ['uuid', uid(*key, 'nc')]])
            elif net in POWER_NETS:
                items += self._power(net, sx, sy, d, key, path, used)
            else:
                items.append(self._label(net, sx, sy, d, key))
        return items

    def _label(self, net, x, y, d, key, local=False):
        angle = {'L': 180, 'R': 0, 'U': 90, 'D': 270}[d]
        just = 'left' if d in ('R', 'U') else 'right'
        if net in self.global_nets and not local:
            return ['global_label', Q(net), ['shape', 'passive'], ['at', x, y, angle], ['fields_autoplaced', 'yes'],
                    effects(just), ['uuid', uid(*key, 'gl')],
                    ['property', Q('Intersheetrefs'), Q('${INTERSHEET_REFS}'), ['at', x, y, angle],
                     effects(just, hide=True)]]
        return ['label', Q(net), ['at', x, y, angle], ['fields_autoplaced', 'yes'],
                effects(just + ' bottom'), ['uuid', uid(*key, 'l')]]

    def _power(self, net, x, y, d, key, path, used):
        style = POWER_NETS[net]
        lib_id = power_symbol(net, style)
        used[lib_id] = True
        if style == 'gnd':
            angle = {'D': 0, 'U': 180, 'L': 270, 'R': 90}[d]
        else:
            angle = {'U': 0, 'D': 180, 'L': 90, 'R': 270}[d]
        self._pwr_count = getattr(self, '_pwr_count', 0) + 1
        ref = f'#PWR{self._pwr_count:04d}'
        u = uid(*key, 'pwr')
        # Value text stays horizontal, beyond the symbol tip, so dense pin rows stay legible.
        # Justification is relative to the symbol orientation, which differs by 180 degrees for L and R.
        side = 'right' if style == 'gnd' else 'left'
        tx, ty, just = {'L': (x - 3.3, y, side), 'R': (x + 3.3, y, side),
                        'U': (x, y - 3.81, None), 'D': (x, y + 4.32, None)}[d]
        return [['symbol', ['lib_id', Q(lib_id)], ['at', x, y, angle], ['unit', 1], ['exclude_from_sim', 'no'],
                 ['in_bom', 'no'], ['on_board', 'yes'], ['dnp', 'no'], ['uuid', u],
                 prop('Reference', ref, x, y, 0, hide=True),
                 prop('Value', net, round(tx, 3), round(ty, 3), angle % 180, justify=just),
                 prop('Footprint', '', x, y, 0, hide=True), prop('Datasheet', '', x, y, 0, hide=True),
                 prop('Description', '', x, y, 0, hide=True),
                 ['pin', Q('1'), ['uuid', uid(*key, 'pwrpin')]],
                 ['instances', ['project', Q(PROJECT), ['path', Q(path), ['reference', Q(ref)], ['unit', 1]]]]]]
