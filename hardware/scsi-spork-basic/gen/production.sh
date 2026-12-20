#!/bin/sh
# Write the JLCPCB production files of the routed board into one zip: gerbers of the assembly panel
# (gerbers.zip), the parts list (bom.csv) and the placements (cpl.csv). The revision label on the
# bottom silkscreen names the revision (REV in design.py) and the commit the files come from, so the
# working tree of the board must be committed. After an order, tag the commit basic-rev-<REV> and raise
# REV; a revision tagged at another commit is refused.
#
#   production.sh [dir]   writes dir/scsi-spork-basic-rev<REV>-<commit>.zip, dir defaults to .
#
# Needs the JLCPCB Fabrication Toolkit plugin for KiCad (JLC_PLUGIN, default: KiCad's 3rdparty folder).
set -e
out=$(cd "${1:-.}" && pwd)
cd "$(dirname "$0")"
export PYTHONDONTWRITEBYTECODE=1
KICAD_PYTHON=${KICAD_PYTHON:-/Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/Current/bin/python3}
KICAD_CLI=${KICAD_CLI:-/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli}
JLC_PLUGIN=${JLC_PLUGIN:-$HOME/Documents/KiCad/10.0/3rdparty/plugins/com_github_bennymeg_JLC-Plugin-for-KiCad}
[ -d "$JLC_PLUGIN" ] || { echo "JLCPCB Fabrication Toolkit not found at $JLC_PLUGIN (set JLC_PLUGIN)" >&2; exit 1; }

if [ -n "$(git status --porcelain -- ..)" ]; then
    echo "hardware/scsi-spork-basic has uncommitted changes; commit them, the label names the commit" >&2
    exit 1
fi
rev=$(python3 -c 'import design; print(design.REV)')
head=$(git rev-parse HEAD)
commit=$(git rev-parse --short HEAD)
if built=$(git rev-parse -q --verify "refs/tags/basic-rev-$rev^{commit}"); then
    if [ "$built" != "$head" ]; then
        echo "rev $rev was built at tag basic-rev-$rev; raise REV in design.py" >&2
        exit 1
    fi
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/board" "$tmp/panel" "$tmp/mod" "$tmp/pkg"
for d in board panel; do cp ../scsi-spork-basic.kicad_pro ../fp-lib-table "$tmp/$d/"; done
"$KICAD_PYTHON" production.py stamp ../scsi-spork-basic.kicad_pcb "$tmp/board/scsi-spork-basic.kicad_pcb" "rev $rev $commit" 2>/dev/null
"$KICAD_CLI" pcb drc --severity-error --exit-code-violations -o "$tmp/drc.rpt" "$tmp/board/scsi-spork-basic.kicad_pcb" >/dev/null 2>&1 ||
    { cat "$tmp/drc.rpt"; exit 1; }
"$KICAD_PYTHON" panel.py "$tmp/board/scsi-spork-basic.kicad_pcb" "$tmp/panel/scsi-spork-basic.kicad_pcb" >/dev/null 2>&1
ln -s "$JLC_PLUGIN" "$tmp/mod/jlcplugin"
(cd "$tmp/mod" && "$KICAD_PYTHON" -m jlcplugin.cli -p "$tmp/panel/scsi-spork-basic.kicad_pcb" -t -e -nI -nB) >/dev/null 2>&1
cp "$tmp/panel/production/scsi-spork-basic.zip" "$tmp/pkg/gerbers.zip"
cp ../bom/scsi-spork-basic.csv "$tmp/pkg/bom.csv"
python3 production.py cpl "$tmp/panel/production/positions.csv" "$tmp/pkg/bom.csv" "$tmp/pkg/cpl.csv"
zip="$out/scsi-spork-basic-rev$rev-$commit.zip"
rm -f "$zip"
(cd "$tmp/pkg" && zip -q "$zip" bom.csv cpl.csv gerbers.zip)
echo "$zip"
