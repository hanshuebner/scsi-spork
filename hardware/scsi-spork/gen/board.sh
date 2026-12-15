#!/bin/sh
# Write the unrouted placement to scsi-spork.kicad_pcb; route.sh then routes it.
#
#   board.sh [--models] [--force]   --models rebuilds the 3D models, --force replaces a routed board
set -e
cd "$(dirname "$0")"
export PYTHONDONTWRITEBYTECODE=1
KICAD_PYTHON=${KICAD_PYTHON:-/Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/Current/bin/python3}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
case " $* " in *" --force "*) ;; *)
    if grep -q '^	(segment' ../scsi-spork.kicad_pcb 2>/dev/null; then
        echo "scsi-spork.kicad_pcb is routed; --force replaces it with the placement" >&2
        exit 1
    fi ;;
esac
case " $* " in *" --models "*) uv run --no-project --python 3.12 --with build123d python models.py ;;
esac
TMPDIR=$tmp python3 placement.py
"$KICAD_PYTHON" build_pcb.py "$tmp/placement.json" 2>/dev/null
