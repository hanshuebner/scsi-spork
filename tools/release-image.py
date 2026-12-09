#!/usr/bin/env python3
"""release-image.py CHIP ELF OUT [--key PEM --key-number N]

Writes OUT.bin and OUT.uf2 for a firmware ELF (PLT-114, PLT-114b, PLT-119):

- OUT.bin is the main firmware region from its start (0x10000000) for
  the length the identification record names (PLT-114a), gaps filled with 0xFF,
  followed by the release signature block when a key is given.
- OUT.uf2 holds the same bytes for the boot ROM's USB drive (PLT-117), so
  both files install the same way.

The record's length must reach the ELF's last loaded byte in flash;
the tool fails otherwise, so a link script change cannot cut an image.
The key is an Ed25519 private key in PEM (PKCS#8); the block signs the
image's SHA-256. Prints the version, sizes and the .bin's SHA-256.

Needs the Python package `cryptography` only for signing.
"""

import argparse
import hashlib
import os
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import elf2uf2  # noqa: E402

START = 0x10000000
RECORD_MAGIC = b"SPORKFW1"
SIG_MAGIC = b"SPORKSIG"
REGION = {"rp2040": 1664 * 1024, "rp2350": 3 * 1024 * 1024}


def image(elf):
    segs = elf2uf2.segments(elf)
    end = max(a + len(d) for a, d in segs)
    out = bytearray(b"\xff" * (end - START))
    for a, d in segs:
        out[a - START:a - START + len(d)] = d
    return bytes(out)


def symbols(elf):
    """Symbol name -> value of the ELF's symbol table."""
    shoff, = struct.unpack_from("<I", elf, 32)
    shentsize, shnum = struct.unpack_from("<HH", elf, 46)
    secs = [struct.unpack_from("<IIIIIIIIII", elf, shoff + i * shentsize) for i in range(shnum)]
    out = {}
    for sh in secs:
        if sh[1] != 2:  # SHT_SYMTAB
            continue
        strtab = secs[sh[6]]
        for off in range(sh[4], sh[4] + sh[5], 16):
            name, value = struct.unpack_from("<II", elf, off)
            end = elf.index(b"\0", strtab[4] + name)
            out[elf[strtab[4] + name:end].decode()] = value
    return out


def check_installer(img, syms):
    """The RP2040 installer (src/update/installer.rs) runs from RAM with
    the flash off: its calls stay inside its section and its constants
    name no code or data in flash. Returns the problems found."""
    start, end = syms.get("__spork_installer_start"), syms.get("__spork_installer_end")
    if start is None:
        return []
    code = img[start - START:end - START]
    problems = []
    i = 0
    while i + 2 <= len(code):
        hw, = struct.unpack_from("<H", code, i)
        if hw >> 11 in (0b11101, 0b11110, 0b11111) and i + 4 <= len(code):
            lo, = struct.unpack_from("<H", code, i + 2)
            if hw >> 11 == 0b11110 and lo & 0xD000 == 0xD000:  # BL
                s = (hw >> 10) & 1
                j1, j2 = (lo >> 13) & 1, (lo >> 11) & 1
                i1, i2 = 1 - (j1 ^ s), 1 - (j2 ^ s)
                off = (s << 24) | (i1 << 23) | (i2 << 22) | ((hw & 0x3FF) << 12) | ((lo & 0x7FF) << 1)
                if s:
                    off -= 1 << 25
                target = start + i + 4 + off
                if not start <= target < end:
                    problems.append(f"call at 0x{start + i:08x} to 0x{target:08x}, outside the installer")
            i += 4
            continue
        i += 2
    # Words that point into the flash: code (odd) or read-only data. The
    # XIP aliases the installer reads to compare are 0x13000000 and up.
    rodata = [(syms.get(a), syms.get(b)) for a, b in (("__srodata", "__erodata"),)]
    for k in range(0, len(code) - 3, 4):
        w, = struct.unpack_from("<I", code, k)
        if START <= w < 0x11000000 and (w & 1 or any(a is not None and a <= w < b for a, b in rodata)):
            if not start <= w < end:
                problems.append(f"constant 0x{w:08x} at 0x{start + k:08x} points into the flash")
    return problems


def record(img):
    for at in range(0, 4096 - 72 + 1, 16):
        if img[at:at + 8] == RECORD_MAGIC:
            text = lambda b: b.split(b"\0")[0].decode()
            start, length = struct.unpack_from("<II", img, at + 64)
            return {"chip": text(img[at + 8:at + 16]), "family": text(img[at + 16:at + 32]),
                    "version": text(img[at + 32:at + 64]), "start": start, "len": length}
    sys.exit("no identification record in the first 4 KiB")


def sign(digest, pem, number):
    from cryptography.hazmat.primitives.serialization import load_pem_private_key
    with open(pem, "rb") as f:
        key = load_pem_private_key(f.read(), password=None)
    sig = key.sign(digest)
    return SIG_MAGIC + struct.pack("<II", number, 0) + sig


def uf2(chip, data):
    pages = []
    for off in range(0, len(data), elf2uf2.PAGE):
        chunk = data[off:off + elf2uf2.PAGE]
        pages.append((START + off, chunk.ljust(elf2uf2.PAGE, b"\xff")))
    out = bytearray()
    if chip == "rp2350":
        out += elf2uf2.block(elf2uf2.FLAG_FAMILY | elf2uf2.FLAG_EXTENSIONS, 0x10FFFF00,
                             b"\xef" * elf2uf2.PAGE, 0, 2, elf2uf2.FAMILY_ABSOLUTE,
                             elf2uf2.ABSOLUTE_TAG)
    for n, (addr, page) in enumerate(pages):
        out += elf2uf2.block(elf2uf2.FLAG_FAMILY, addr, page, n, len(pages),
                             elf2uf2.FAMILY[chip])
    return bytes(out)


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("chip", choices=sorted(REGION))
    p.add_argument("elf")
    p.add_argument("out")
    p.add_argument("--key")
    p.add_argument("--key-number", type=int, default=1)
    a = p.parse_args()
    with open(a.elf, "rb") as f:
        elf = f.read()
    img = image(elf)
    problems = check_installer(img, symbols(elf))
    if problems:
        sys.exit("the installer reaches into the flash:\n  " + "\n  ".join(problems))
    r = record(img)
    if r["chip"] != a.chip:
        sys.exit(f"the record names {r['chip']}, not {a.chip}")
    if r["start"] != START or r["len"] != len(img):
        sys.exit(f"the record's length {r['len']} is not the image's {len(img)}: "
                 f"check __spork_image_end in memory/{a.chip}.x")
    data = img + (sign(hashlib.sha256(img).digest(), a.key, a.key_number) if a.key else b"")
    if len(data) > REGION[a.chip]:
        sys.exit(f"{len(data)} bytes do not fit the {REGION[a.chip]}-byte region")
    with open(a.out + ".bin", "wb") as f:
        f.write(data)
    with open(a.out + ".uf2", "wb") as f:
        f.write(uf2(a.chip, data))
    print(f"{r['version']} {a.chip}: image {len(img)} bytes, "
          f"{'signed with key ' + str(a.key_number) if a.key else 'not signed'}, "
          f"{REGION[a.chip] - len(data)} bytes left in the region, "
          f"sha256 {hashlib.sha256(data).hexdigest()}")


if __name__ == "__main__":
    main()
