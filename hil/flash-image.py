#!/usr/bin/env python3
"""flash-image.py OUT.hex IMAGE [FAMILY] [BOARD_BIN ADDR]: one Intel HEX
image of everything hil/flash.sh writes, for a single probe-rs download.

IMAGE is an ELF (its loadable segments at their load addresses) or a UF2
file (its blocks of FAMILY, such as 0xe48bff59). BOARD_BIN is the board
configuration region image, written at ADDR.
"""
import struct
import sys


def elf_segments(data):
    assert data[:4] == b'\x7fELF' and data[4] == 1, 'not a 32-bit ELF'
    phoff, = struct.unpack_from('<I', data, 28)
    phentsize, phnum = struct.unpack_from('<HH', data, 42)
    for i in range(phnum):
        p_type, p_offset, _vaddr, p_paddr, p_filesz = struct.unpack_from('<5I', data, phoff + i * phentsize)
        if p_type == 1 and p_filesz:
            yield p_paddr, data[p_offset:p_offset + p_filesz]


def uf2_segments(data, family):
    found = False
    for i in range(0, len(data), 512):
        magic0, magic1, flags, addr, size, _n, _total, fam = struct.unpack_from('<8I', data, i)
        if magic0 == 0x0A324655 and magic1 == 0x9E5D5157 and flags & 0x2000 and fam == family:
            found = True
            yield addr, data[i + 32:i + 32 + size]
    assert found, f'no blocks of family {family:#x}'


def hex_records(segments):
    out, upper = [], None

    def rec(kind, addr, payload):
        body = bytes([len(payload), addr >> 8 & 0xFF, addr & 0xFF, kind]) + payload
        out.append(':' + (body + bytes([-sum(body) & 0xFF])).hex().upper())

    for addr, blob in segments:
        for off in range(0, len(blob), 16):
            a = addr + off
            if a >> 16 != upper:
                upper = a >> 16
                rec(4, 0, struct.pack('>H', upper))
            rec(0, a & 0xFFFF, blob[off:off + 16])
    rec(1, 0, b'')
    return '\n'.join(out) + '\n'


def main(argv):
    out, image = argv[1], argv[2]
    rest = argv[3:]
    data = open(image, 'rb').read()
    if image.endswith('.uf2'):
        segments = list(uf2_segments(data, int(rest.pop(0), 16)))
    else:
        segments = list(elf_segments(data))
    if rest:
        board, addr = rest
        segments.append((int(addr, 16), open(board, 'rb').read()))
    open(out, 'w').write(hex_records(segments))


if __name__ == '__main__':
    main(sys.argv)
