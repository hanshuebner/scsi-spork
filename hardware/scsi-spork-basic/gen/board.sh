#!/bin/sh
# Write the unrouted placement to scsi-spork-basic.kicad_pcb; route.sh then routes it.
#
#   board.sh [--force]   --force replaces a routed board
set -e
cd "$(dirname "$0")"
export PYTHONDONTWRITEBYTECODE=1
KICAD_PYTHON=${KICAD_PYTHON:-/Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/Current/bin/python3}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
if [ "$1" != --force ] && grep -q '^	(segment' ../scsi-spork-basic.kicad_pcb 2>/dev/null; then
    echo "scsi-spork-basic.kicad_pcb is routed; --force replaces it with the placement" >&2
    exit 1
fi
TMPDIR=$tmp python3 place.py
"$KICAD_PYTHON" ../../scsi-spork/gen/build_pcb.py "$tmp/placement.json" 2>/dev/null
