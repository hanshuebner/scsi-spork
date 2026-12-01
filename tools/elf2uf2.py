#!/usr/bin/env python3
"""elf2uf2.py CHIP ELF UF2: converts a firmware ELF into a UF2 file for the
RP2040 or RP2350 boot ROM (drag and drop onto the board in BOOTSEL mode).

CHIP is rp2040 or rp2350. The loadable segments are taken at their load
(physical) addresses inside the flash window and written as 256-byte
blocks, ordered by address, gaps inside a block filled with zeros. For the
RP2350 the file starts with the block the boot ROM's erratum RP2350-E10
calls for: family "absolute", address 0x10FFFF00, filled with 0xEF and
carrying the absolute extension tag, so the download goes to absolute flash
addresses whatever partition table the flash holds.

Uses only the Python standard library.
"""

import struct
import sys

MAGIC_START0 = 0x0A324655
MAGIC_START1 = 0x9E5D5157
MAGIC_END = 0x0AB16F30
FLAG_FAMILY = 0x00002000
FLAG_EXTENSIONS = 0x00008000
FAMILY = {"rp2040": 0xE48BFF56, "rp2350": 0xE48BFF59}
FAMILY_ABSOLUTE = 0xE48BFF57
ABSOLUTE_TAG = bytes([0x04, 0xE3, 0x57, 0x99])
FLASH = (0x10000000, 0x12000000)
PAGE = 256


def segments(elf):
    """Loadable segments as (load address, bytes) inside the flash window."""
    if elf[:4] != b"\x7fELF" or elf[4] != 1 or elf[5] != 1:
        sys.exit("not a 32-bit little-endian ELF")
    phoff, = struct.unpack_from("<I", elf, 28)
    phentsize, phnum = struct.unpack_from("<HH", elf, 42)
    out = []
    for i in range(phnum):
        p_type, p_offset, _vaddr, p_paddr, p_filesz = struct.unpack_from(
            "<IIIII", elf, phoff + i * phentsize)
        if p_type == 1 and p_filesz and FLASH[0] <= p_paddr < FLASH[1]:
            out.append((p_paddr, elf[p_offset:p_offset + p_filesz]))
    return out


def pages(segs):
    """256-byte pages by address, zero-filled where no segment covers."""
    out = {}
    for addr, data in segs:
        for i, b in enumerate(data):
            a = addr + i
            page = out.setdefault(a - a % PAGE, bytearray(PAGE))
            page[a % PAGE] = b
    return sorted(out.items())


def block(flags, addr, payload, number, count, family, tail=b""):
    head = struct.pack("<8I", MAGIC_START0, MAGIC_START1, flags, addr,
                       len(payload), number, count, family)
    data = (payload + tail).ljust(476, b"\0")
    return head + data + struct.pack("<I", MAGIC_END)


def main():
    if len(sys.argv) != 4 or sys.argv[1] not in FAMILY:
        sys.exit(__doc__.split("\n\n")[0])
    chip, elf_path, uf2_path = sys.argv[1:]
    with open(elf_path, "rb") as f:
        elf = f.read()
    image = pages(segments(elf))
    if not image:
        sys.exit("no loadable segment in flash")
    out = bytearray()
    if chip == "rp2350":
        out += block(FLAG_FAMILY | FLAG_EXTENSIONS, 0x10FFFF00, b"\xef" * PAGE,
                     0, 2, FAMILY_ABSOLUTE, ABSOLUTE_TAG)
    for n, (addr, data) in enumerate(image):
        out += block(FLAG_FAMILY, addr, bytes(data), n, len(image), FAMILY[chip])
    with open(uf2_path, "wb") as f:
        f.write(out)
    print(f"{uf2_path}: {len(image)} blocks, "
          f"{image[0][0]:#010x}..{image[-1][0] + PAGE:#010x}")


if __name__ == "__main__":
    main()
