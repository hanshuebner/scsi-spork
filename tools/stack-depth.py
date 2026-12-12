#!/usr/bin/env python3
"""Deepest stack paths of a firmware ELF over its direct calls (PLT-154).

Each function's frame comes from its prologue in the disassembly: the
registers pushed and the stack pointer lowered by an immediate or by a
literal from the code. A build with `-Zemit-stack-sizes` (nightly) has a
`.stack_sizes` section; `--compare` checks the prologue sizes against it.
Calls through function pointers and `dyn` (the executor's task polls,
`stack::on_stack`'s trampoline) end a path, so each such callee is a
root of its own.

    tools/stack-depth.py [--exclude REGEX] ELF ROOT_REGEX...
                                               the deepest path of each root,
                                               without the functions matching
                                               REGEX
    tools/stack-depth.py --check rp2040 ELF   the budgets below; exit 1 on
                                               a root over its budget
    tools/stack-depth.py --compare ELF         prologue against .stack_sizes

The tools come from the Rust toolchain's `llvm-tools` component
(`rustup component add llvm-tools`).
"""

import os
import re
import struct
import subprocess
import sys

# The roots each build is checked for, with the stack they run on:
# "main" is core 0's main stack, from the end of the static data
# (`__euninit`) to `_stack_start`; a number is a borrowed stack of that
# many bytes. The deepest path plus 25 % has to fit (PLT-154).
MAIN_ROOTS = [
    r"^<embassy_executor::raw::TaskStorage<spork::____embassy_main_task::.*>>::poll$",
    r"^<spork::OutOfLine<spork::startup::\{closure#0\}> as core::future::future::Future>::poll$",
    r"^<spork::OutOfLine<spork::serve_bus::\{closure#0\}> as core::future::future::Future>::poll$",
    r"^<spork::OutOfLine<<spork::boot::Card>::poll::\{closure#0\}> as core::future::future::Future>::poll$",
    r"^<spork::OutOfLine<spork::romdrive::step::\{closure#0\}> as core::future::future::Future>::poll$",
    r"^spork::cdroms::open$",
    r"^spork::cdroms::mount$",
    r"^spork::cdroms::after_command$",
    r"^spork::media::disk_events$",
    r"^spork::media::eject_button$",
]
# Settings and discovery at a load (RP2350): the idle region after the
# configuration texts and their work area, 64 KiB - CONFIG_BYTES -
# INI_BYTES - PLAN_WORK_BYTES (`boot::run_load`).
LOAD_ROOT = r"^spork::stack::on_stack::<\(\), spork::boot::start::\{closure#0\}::\{closure#0\}>::\{closure#0\}$"
# A root given as (pattern, callee) is a function matching the pattern
# that calls, directly or one level down, a function matching the
# callee: closures are told apart by what they run, not by their numbers.
PLAN_ROOT = (
    r"^spork::stack::on_stack::<\(\), spork::boot::run_load::\{closure#0\}::\{closure#\d+\}>::\{closure#0\}$",
    r"^spork::boot::plan$",
)
CHECKS = {
    # The RP2040's card load runs on the 64 KiB RAM region of BCF-48 as its
    # stack, before the region goes to its use (PLT-057b, `boot::start`).
    "rp2040": [("main", r) for r in MAIN_ROOTS]
    + [(64 * 1024, LOAD_ROOT)],
    "rp2350": [("main", r) for r in MAIN_ROOTS]
    + [
        (34816, PLAN_ROOT),
        # The other work `boot::on_idle_stack` and the conversions run on
        # the 32 KiB of chunk buffers, through `stack::on_stack`'s
        # trampoline.
        (32 * 1024, (r"^spork::stack::on_stack::<.*>::\{closure#0\}$", None, PLAN_ROOT)),
    ],
}

# Bytes the deepest path is scaled by against its stack (PLT-154: 25 %).
MARGIN = 1.25

# Roots that fit their stack without the 25 %, open in OQ-PLT-17: they
# are checked against the whole stack.
OPEN = [
    # Opening a tape (`tapes::load`) on the RP2350's chunk buffers.
    (r"^spork::stack::on_stack::<bool, spork::boot::run_load::.*>::\{closure#0\}$", r"^spork::tapes::(load|open)$"),
    r"^spork::stack::on_stack::<\(\), spork::tapes::after_command::\{closure#1\}>::\{closure#0\}$",
    # A conversion's plan in the start-up (SCF-81) and the card listing
    # of the web page.
    r"^spork::stack::on_stack::<.*spork::convert::plan<",
    r"^spork::stack::on_stack::<spork::web::Done, spork::web::service::serve_job::\{closure#5\}>::\{closure#0\}$",
]


def llvm_tool(name):
    """A tool of the toolchain's llvm-tools component."""
    sysroot = subprocess.run(
        ["rustc", "--print", "sysroot"], capture_output=True, text=True, check=True
    ).stdout.strip()
    host = re.search(
        r"^host: (\S+)$",
        subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout,
        re.M,
    ).group(1)
    path = os.path.join(sysroot, "lib", "rustlib", host, "bin", name)
    if not os.path.exists(path):
        sys.exit(f"{path} is missing: rustup component add llvm-tools")
    return path


def run(tool, *args):
    return subprocess.run(
        [llvm_tool(tool), *args], capture_output=True, text=True, check=True
    ).stdout


class Elf:
    """The functions of an ELF: names, frames from their prologues, the
    direct calls between them."""

    def __init__(self, path):
        self.path = path
        self.names = {}  # address -> demangled name
        self.frames = {}  # address -> bytes
        self.calls = {}  # address -> set of addresses
        self.symbols = {}
        for line in run("llvm-nm", path).splitlines():
            p = line.split(" ", 2)
            if len(p) == 3:
                self.symbols[p[2]] = int(p[0], 16)
        self._disassemble()

    def _disassemble(self):
        dis = run("llvm-objdump", "-d", "--no-show-raw-insn", "--demangle", self.path)
        head = re.compile(r"^([0-9a-f]+) <(.*)>:$")
        insn = re.compile(r"^\s*([0-9a-f]+):\s+(\S+)\s*(.*?)\s*$")
        word = re.compile(r"^\s*([0-9a-f]+):[0-9a-f ]*\t\.word\t0x([0-9a-f]+)")
        words = {}
        funcs = []
        cur = None
        for line in dis.splitlines():
            m = head.match(line)
            if m:
                cur = [int(m.group(1), 16), m.group(2), []]
                funcs.append(cur)
                continue
            m = word.match(line)
            if m:
                words[int(m.group(1), 16)] = int(m.group(2), 16)
                continue
            m = insn.match(line)
            if not m or cur is None:
                continue
            addr = int(m.group(1), 16)
            op, args = m.group(2), m.group(3)
            cur[2].append((addr, op, args))
        starts = {f[0] for f in funcs}
        thunks = {}
        for name, addr in self.symbols.items():
            m = re.match(r"__\w+LongThunk_(.*)$", name)
            if m and m.group(1) in self.symbols:
                thunks[addr & ~1] = self.symbols[m.group(1)] & ~1
        for addr, name, body in funcs:
            self.names[addr] = name
            self.frames[addr] = prologue(body, words)
            calls = set()
            for _, op, args in body:
                t = re.match(r"(?:0x)?([0-9a-f]+) <", args)
                if not t:
                    continue
                target = int(t.group(1), 16) & ~1
                if op.startswith("bl"):
                    calls.add(thunks.get(target, target))
                elif re.match(r"b(?:eq|ne|cs|cc|mi|pl|vs|vc|hi|ls|ge|lt|gt|le|hs|lo)?(?:\.[wn])?$", op):
                    # A branch to another function's start: a tail call.
                    if target in starts and target != addr:
                        calls.add(thunks.get(target, target))
            self.calls[addr] = calls

    def stack_sizes(self):
        """The `.stack_sizes` section of a `-Zemit-stack-sizes` build."""
        out = os.path.join(os.path.dirname(os.path.abspath(self.path)), ".stack_sizes.bin")
        subprocess.run(
            [llvm_tool("llvm-objcopy"), "--dump-section", f".stack_sizes={out}", self.path, os.devnull],
            check=True,
        )
        raw = open(out, "rb").read()
        os.unlink(out)
        sizes = {}
        i = 0
        while i + 4 <= len(raw):
            addr = struct.unpack_from("<I", raw, i)[0] & ~1
            i += 4
            v = sh = 0
            while True:
                b = raw[i]
                i += 1
                v |= (b & 0x7F) << sh
                sh += 7
                if not b & 0x80:
                    break
            sizes[addr] = v
        return sizes

    def deepest(self, root, exclude=None):
        """The deepest path from `root`: its bytes and its functions.
        Functions whose names match `exclude` count as not called."""
        skip = re.compile(exclude) if exclude else None
        memo = {}
        onstack = set()
        sys.setrecursionlimit(100000)

        def depth(f):
            if f in memo:
                return memo[f]
            if f in onstack:
                return (0, [])
            onstack.add(f)
            best = (0, [])
            for c in self.calls.get(f, ()):
                if skip and skip.search(self.names.get(c, "")):
                    continue
                d = depth(c)
                if d[0] > best[0]:
                    best = d
            onstack.discard(f)
            own = self.frames.get(f, 0)
            r = (own + best[0], [f] + best[1])
            memo[f] = r
            return r

        return depth(root)

    def find(self, pattern):
        r = re.compile(pattern)
        return [a for a, n in self.names.items() if r.search(n)]

    def stack_room(self):
        return (self.symbols["_stack_start"] & ~3) - self.symbols["__euninit"]


REG_RANGE = re.compile(r"([rsd])(\d+)\s*-\s*[rsd](\d+)")


def registers(args):
    """Bytes a push or vpush of the register list `args` stores."""
    inner = args[args.index("{") + 1 : args.index("}")]
    n = 0
    for part in inner.split(","):
        part = part.strip()
        m = REG_RANGE.match(part)
        kind = part[0]
        count = int(m.group(3)) - int(m.group(2)) + 1 if m else 1
        n += count * (8 if kind == "d" else 4)
    return n


def immediate(text):
    text = text.strip().lstrip("#")
    return int(text, 0)


def prologue(body, words):
    """Bytes a function's prologue lowers the stack pointer by. The
    prologue may follow early returns (shrink-wrapping); it ends at the
    first call or the first instruction that raises the stack pointer."""
    size = scan(body[:64], words)
    if size == 0:
        # A prologue further in, behind the fast paths.
        for i, (_, op, args) in enumerate(body):
            if op.startswith(("push", "vpush")) or re.search(r"\[sp, #-(\d+)\]!", args):
                return scan(body[i : i + 64], words)
    return size


def scan(body, words):
    size = 0
    regs = {}
    for addr, op, args in body:
        a = [x.strip() for x in args.split("@")[0].split(",")]
        base = re.sub(r"(eq|ne|cs|cc|mi|pl|vs|vc|hi|ls|ge|lt|gt|le|hs|lo)?(\.[wn])?$", "", op)
        if op in ("push", "push.w", "vpush", "stmdb", "stmdb.w") and "{" in args:
            if op.startswith("stmdb") and not a[0].startswith("sp!"):
                continue
            size += registers(args)
        elif op in ("str", "str.w", "strd", "vstr") and re.search(r"\[sp, #-(\d+)\]!", args):
            size += int(re.search(r"\[sp, #-(\d+)\]!", args).group(1))
        elif base in ("bl", "blx"):
            break
        elif op.startswith("pop") or (op.startswith("ldr") and "[sp], #" in args):
            if size:
                break
        elif op in ("sub", "sub.w", "subw", "subs") and a[0] == "sp":
            src = a[-1]
            if src.startswith("#"):
                size += immediate(src)
            elif src in regs:
                size += regs[src]
        elif op in ("add", "add.w") and a[0] == "sp" and len(a) >= 2 and a[-1] in regs:
            size += -regs[a[-1]]
        elif op in ("ldr", "ldr.w") and "[pc" in args:
            lit = re.search(r"@ 0x([0-9a-f]+)", args)
            if lit and int(lit.group(1), 16) in words:
                v = words[int(lit.group(1), 16)]
                regs[a[0]] = v - (1 << 32) if v & 0x80000000 else v
        elif op in ("movw", "mov.w", "movs", "mov") and a[-1].startswith("#") and a[0] != "sp":
            regs[a[0]] = immediate(a[-1])
        elif op == "movt" and a[0] in regs:
            regs[a[0]] = (regs[a[0]] & 0xFFFF) | (immediate(a[-1]) << 16)
        elif op in ("add", "add.w", "adds", "addw") and a[0] == "sp" and a[-1].startswith("#"):
            if size:
                break
    return size


def show(elf, root, total, path, limit=8):
    print(f"{total:7d}  {elf.names[root]}")
    for f in path[1 : 1 + limit]:
        print(f"         {elf.frames.get(f, 0):6d}  {elf.names.get(f, hex(f))[:110]}")


def matches(elf, root, spec):
    """Whether `root` is a root of `spec`: a pattern, (pattern, callee)
    or (pattern, None, excluded spec)."""
    if isinstance(spec, str):
        return re.search(spec, elf.names[root]) is not None
    if len(spec) == 3:
        return matches(elf, root, spec[0]) and not matches(elf, root, spec[2])
    pattern, callee = spec
    if not re.search(pattern, elf.names[root]):
        return False
    near = set(elf.calls.get(root, ()))
    for c in list(near):
        near |= set(elf.calls.get(c, ()))
    return any(re.search(callee, elf.names.get(c, "")) for c in near)


def select(elf, spec):
    """The roots of `spec` (see `matches`)."""
    first = spec if isinstance(spec, str) else spec[0]
    return [r for r in elf.find(first) if matches(elf, r, spec)]


def check(chip, path):
    elf = Elf(path)
    room = elf.stack_room()
    print(f"{chip}: main stack {room} bytes")
    failed = False
    for stack, pattern in CHECKS[chip]:
        roots = select(elf, pattern)
        if not roots:
            print(f"no function matches {pattern}")
            failed = True
            continue
        size = room if stack == "main" else stack
        for root in roots:
            name = elf.names[root]
            margin = 1.0 if any(matches(elf, root, o) for o in OPEN) else MARGIN
            budget = int(size / margin)
            total, p = elf.deepest(root)
            ok = total <= budget
            failed |= not ok
            where = "main stack" if stack == "main" else f"{stack}-byte stack"
            note = "" if margin == MARGIN else ", open: no 25 %"
            print(f"{'ok  ' if ok else 'OVER'} {total:7d} of {budget:6d} ({where}{note})  {name[:100]}")
            if not ok:
                show(elf, root, total, p, limit=12)
    return 1 if failed else 0


def compare(path):
    elf = Elf(path)
    sizes = elf.stack_sizes()
    same = differ = 0
    for addr, v in sorted(sizes.items(), key=lambda kv: -kv[1]):
        if addr not in elf.frames:
            continue
        if elf.frames[addr] == v:
            same += 1
        else:
            differ += 1
            if differ <= 25:
                print(f"{v:7d} .stack_sizes {elf.frames[addr]:7d} prologue  {elf.names[addr][:100]}")
    print(f"{same} functions agree, {differ} differ")
    return 0 if differ == 0 else 1


def main(argv):
    if len(argv) >= 3 and argv[0] == "--check":
        return check(argv[1], argv[2])
    if len(argv) == 2 and argv[0] == "--compare":
        return compare(argv[1])
    exclude = None
    if len(argv) >= 2 and argv[0] == "--exclude":
        exclude = argv[1]
        argv = argv[2:]
    if len(argv) < 2:
        sys.exit(__doc__)
    elf = Elf(argv[0])
    for pattern in argv[1:]:
        for root in elf.find(pattern)[:5]:
            total, p = elf.deepest(root, exclude)
            show(elf, root, total, p, limit=20)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
