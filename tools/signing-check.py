#!/usr/bin/env python3
"""signing-check.py CHECKER CHIP ELF: release signing as a board checks it
(PLT-114b, PLT-119).

Signs the image of ELF with a throwaway key through tools/release-image.py,
as a release does with its key, and runs CHECKER (spork-image-check, the
board's own check) on the results:

- the signed .bin verifies with the throwaway key as release key 1;
- the web page's conversion of the signed .uf2 (tools/page-uf2-image.cjs)
  is the signed .bin byte for byte;
- the signed .bin with one byte of its image changed is refused, and so
  is the signed .bin checked against the firmware's own release keys;
- the unsigned .bin passes as unsigned.

Needs the `cryptography` package and node. Exit code 0: all hold.
"""
import os
import subprocess
import sys
import tempfile

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

TOOLS = os.path.dirname(os.path.abspath(__file__))


def run(*cmd):
    return subprocess.run(cmd, capture_output=True, text=True)


def main():
    if len(sys.argv) != 4:
        sys.exit(__doc__.split("\n\n")[0])
    checker, chip, elf = sys.argv[1:]
    failures = []

    def expect(what, ok, r):
        line = (r.stdout + r.stderr).strip()
        print(f"{'ok  ' if ok == (r.returncode == 0) else 'FAIL'} {what}: {line}")
        if ok != (r.returncode == 0):
            failures.append(what)

    with tempfile.TemporaryDirectory() as d:
        key = Ed25519PrivateKey.generate()
        pem = os.path.join(d, "key.pem")
        with open(pem, "wb") as f:
            f.write(key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
                                      serialization.NoEncryption()))
        pub = os.path.join(d, "key.pub")
        with open(pub, "wb") as f:
            f.write(key.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw))
        for name, extra in (("signed", ["--key", pem, "--key-number", "1"]), ("unsigned", [])):
            r = run(sys.executable, os.path.join(TOOLS, "release-image.py"), chip, elf,
                    os.path.join(d, name), *extra)
            if r.returncode != 0:
                sys.exit(f"release-image.py {name}: {r.stderr.strip()}")
        signed = os.path.join(d, "signed.bin")
        expect("signed image verifies", True, run(checker, "--key", f"1={pub}", chip, signed))
        page = os.path.join(d, "page.bin")
        expect("page's image of the signed .uf2 is the signed .bin", True,
               run("node", os.path.join(TOOLS, "page-uf2-image.cjs"), chip,
                   os.path.join(d, "signed.uf2"), page, signed))
        expect("page's image of the signed .uf2 verifies", True, run(checker, "--key", f"1={pub}", chip, page))
        expect("another key's signature is refused", False, run(checker, chip, signed))
        with open(signed, "rb") as f:
            data = bytearray(f.read())
        data[len(data) // 2] ^= 0x01
        changed = os.path.join(d, "changed.bin")
        with open(changed, "wb") as f:
            f.write(data)
        expect("changed image is refused", False, run(checker, "--key", f"1={pub}", chip, changed))
        expect("unsigned image passes as unsigned", True,
               run(checker, "--unsigned", chip, os.path.join(d, "unsigned.bin")))
    if failures:
        sys.exit(f"{len(failures)} check(s) failed")


if __name__ == "__main__":
    main()
