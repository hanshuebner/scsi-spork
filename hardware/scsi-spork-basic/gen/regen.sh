#!/bin/sh
# Regenerate the schematic, normalize it to the installed KiCad's format, compare the
# connections with design.py, run ERC and write the parts list.
set -e
cd "$(dirname "$0")"
export PYTHONDONTWRITEBYTECODE=1
KICAD_CLI=${KICAD_CLI:-/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
python3 design.py
for f in ../*.kicad_sch; do "$KICAD_CLI" sch upgrade --force "$f" >/dev/null 2>&1; done
"$KICAD_CLI" sch export netlist -o "$tmp/net" ../scsi-spork-basic.kicad_sch >/dev/null 2>&1
python3 check.py "$tmp/net"
"$KICAD_CLI" sch erc --severity-error --exit-code-violations -o "$tmp/erc" ../scsi-spork-basic.kicad_sch 2>/dev/null ||
    { cat "$tmp/erc"; exit 1; }
python3 bom.py
