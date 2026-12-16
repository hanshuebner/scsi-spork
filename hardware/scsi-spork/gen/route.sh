#!/bin/sh
# Route the board: lays the copper of route.py, adds the stored tracks, pours ground and fills.
# Reads the placement from scsi-spork.kicad_pcb as board.sh writes it and replaces it with the routed board.
#
#   route.sh                  use the tracks stored in routing/
#   route.sh freerouting.jar  route anew with freerouting (2.6.0), close what it leaves open with gaps.cpp and store the result
set -e
cd "$(dirname "$0")"
export PYTHONDONTWRITEBYTECODE=1
KICAD_PYTHON=${KICAD_PYTHON:-/Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/Current/bin/python3}
board=../scsi-spork.kicad_pcb
jar=$1
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p routing

step() { "$KICAD_PYTHON" route.py "$@" 2>/dev/null; }
autoroute() { # name, passes, seed of the order of the nets
    java -Djava.awt.headless=true -jar "$jar" --gui.enabled=false -da -de "$tmp/$1.dsn" -do "$tmp/$1.ses" -mp "$2" -mt 1 \
        --router.optimizer.enabled=false --router.autorouter.fallback_strategies=none --router.autorouter.item_order_seed="${3:-1}" \
        --router.autorouter.via_in_pad=false --router.autorouter.via_touching_pad=false --router.copper_to_edge_clearance_um=250 > "$tmp/$1.log" 2>&1
    grep 'stage completed' "$tmp/$1.log" | tail -1
}

cp ../scsi-spork.kicad_pro "$tmp/laid.kicad_pro"
step prepare "$board" "$tmp/laid.kicad_pcb"
for n in fast all merged raw open closed routed; do cp "$tmp/laid.kicad_pro" "$tmp/$n.kicad_pro"; done
step dsn "$tmp/laid.kicad_pcb" "$tmp/fast" fast
if [ -n "$jar" ]; then
    autoroute fast 30
    cp "$tmp/fast.ses" routing/
fi
step merge "$tmp/laid.kicad_pcb" "$tmp/fast.kicad_pcb" routing/fast.ses "$tmp/merged.kicad_pcb"
if [ -n "$jar" ]; then
    step dsn "$tmp/merged.kicad_pcb" "$tmp/all"
    autoroute all 40 3
    step merge "$tmp/merged.kicad_pcb" "$tmp/all.kicad_pcb" "$tmp/all.ses" "$tmp/raw.kicad_pcb" , nolock
    c++ -O2 -std=c++17 -o "$tmp/gaps" gaps.cpp
    step gaps "$tmp/raw.kicad_pcb" "$tmp/open.kicad_pcb" "$tmp/gaps"
    step sense "$tmp/open.kicad_pcb" "$tmp/closed.kicad_pcb" "$tmp/gaps"
    step store "$tmp/closed.kicad_pcb" routing/tracks.txt
fi
step finish "$tmp/merged.kicad_pcb" routing/tracks.txt "$tmp/routed.kicad_pcb"
cp "$tmp/routed.kicad_pcb" "$board"
cp "$tmp/routed.kicad_pro" ../scsi-spork.kicad_pro
