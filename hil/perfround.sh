#!/bin/bash
# perfround.sh [REF_UF2] [OUTDIR]: the full performance round of TST-15
# on both rig boards: this firmware against the reference firmware,
# throughput and access times, with the SD card of each board recorded.
#
# Builds both release firmwares from the working tree (or takes
# RP2040_ELF and RP2350_ELF), makes sure each card has HD4.hda at ID 4
# (hil/boardweb.py; needs the web password file), runs hil/refbench.sh
# on the Pico and then on the Pico 2, and writes OUTDIR/summary.md with
# both tables, the cards, the commit and the date. REF_UF2 defaults to
# the newest ~/BlueSCSI_V2_Universal_*.uf2, OUTDIR to
# ~/spork-perf/<date>-<commit>. Boards that fail are reported and the
# other still runs.
#
# Exit code: 0 both measured, 2 a rig failure on a board.
set -u
cd "$(dirname "$0")/.."
export PATH=$HOME/.cargo/bin:$PATH
ref=${1:-$(ls -t "$HOME"/BlueSCSI_V2_Universal_*.uf2 2>/dev/null | head -1)}
[ -r "$ref" ] || { echo "no reference firmware (REF_UF2)" >&2; exit 2; }
sha=$(git rev-parse --short=10 HEAD)
git diff --quiet HEAD || sha=$sha-dirty
out=${2:-$HOME/spork-perf/$(date -u +%Y-%m-%d)-$sha}
mkdir -p "$out"

if [ -z "${RP2040_ELF:-}" ] || [ -z "${RP2350_ELF:-}" ]; then
    cargo fw-rp2040 > "$out/build-rp2040.log" 2>&1 || { echo "RP2040 build failed ($out/build-rp2040.log)" >&2; exit 2; }
    cargo fw-rp2350 > "$out/build-rp2350.log" 2>&1 || { echo "RP2350 build failed ($out/build-rp2350.log)" >&2; exit 2; }
fi
RP2040_ELF=${RP2040_ELF:-target/thumbv6m-none-eabi/release/spork}
RP2350_ELF=${RP2350_ELF:-target/thumbv8m.main-none-eabihf/release/spork}

rc=0
for board in rp2040 rp2350; do
    case $board in
        rp2040) ip=10.99.0.2 elf=$RP2040_ELF name="Pico (RP2040), AHA-2940" ;;
        rp2350) ip=10.99.0.4 elf=$RP2350_ELF name="Pico 2 (RP2350), AHA-2940UW" ;;
    esac
    echo "== $name" >&2
    python3 hil/boardweb.py $ip card > "$out/$board-card.json" || echo '{}' > "$out/$board-card.json"
    if ! python3 hil/boardweb.py $ip ensure-image >&2; then
        echo "$board: no image at ID 4" > "$out/$board.failed"; rc=2; continue
    fi
    if ! HIL_BOARD=$board hil/refbench.sh "$ref" "$elf" "$out/$board" > /dev/null; then
        echo "$board: refbench failed, see its output" > "$out/$board.failed"; rc=2
    fi
done

python3 - "$out" "$sha" "$(basename "$ref")" > "$out/summary.md" <<'PY'
import json, os, sys, time
out, sha, ref = sys.argv[1:]
print(f'# Performance round {time.strftime("%Y-%m-%d")}, scsi-spork {sha} against {ref}\n')
for board, name in (('rp2040', 'Pico (RP2040), AHA-2940'), ('rp2350', 'Pico 2 (RP2350), AHA-2940UW')):
    print(f'## {name}\n')
    try:
        c = json.load(open(f'{out}/{board}-card.json'))
        if c.get('card'):
            print(f'SD card {c["card"]}, {c["card_bytes"] / 1e9:.1f} GB, {c["fs"]}, '
                  f'SD clock {c["sd_clock_khz"] / 1000:g} MHz (this firmware).\n')
    except (OSError, ValueError, KeyError, TypeError):
        pass
    if os.path.exists(f'{out}/{board}.failed'):
        print(open(f'{out}/{board}.failed').read())
    s = f'{out}/{board}/summary.md'
    if os.path.exists(s):
        print(''.join(open(s).readlines()[1:]).strip() + '\n')
    elif os.path.exists(f'{out}/{board}/spork.json'):
        # The reference failed: this firmware's values alone.
        print('| Measurement | scsi-spork |\n|---|---|')
        for k, v in json.load(open(f'{out}/{board}/spork.json')).items():
            unit = 'ms' if k.endswith('-ms') else 'MB/s'
            label = k.removeprefix('sd-').removesuffix('-ms')
            print(f'| {label} | {"failed" if v is None else f"{v:.2f} {unit}"} |')
        print()
PY
cat "$out/summary.md"
exit $rc
