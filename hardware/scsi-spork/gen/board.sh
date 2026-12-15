#!/bin/sh
# Rebuild the 3D models and the placement sketch scsi-spork.kicad_pcb. Overwrites the board file.
set -e
cd "$(dirname "$0")"
export PYTHONDONTWRITEBYTECODE=1
KICAD_PYTHON=${KICAD_PYTHON:-/Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/Current/bin/python3}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
[ "$1" = --models ] && uv run --no-project --python 3.12 --with build123d python models.py
TMPDIR=$tmp python3 placement.py
"$KICAD_PYTHON" build_pcb.py "$tmp/placement.json" 2>/dev/null
