#!/bin/bash
# refbench.sh REF_UF2 ELF OUTDIR: this firmware against a reference
# firmware on the rig board HIL_BOARD (TST-15).
#
# Flashes ELF and measures the SD card image at ID 4 (HD4.hda in
# compatible mode) with hil/cardbench.py, then flashes REF_UF2 (another
# firmware for the same board that serves HD4.hda at ID 4, such as
# BlueSCSI's universal UF2; hil/flash.sh takes the blocks of the board's
# chip) and measures the same image the same way, then flashes ELF again.
# ELF runs with the rig's board configuration (hil/board.toml). Both run
# at the fastest transfer agreement the adapter offers (min_period 12:
# Fast-20 on the 2940UW, Fast-10 on the 2940). The image's contents are
# lost.
#
# Writes OUTDIR/spork.json, OUTDIR/reference.json (hil/cardbench.py's
# metrics), their text output and OUTDIR/summary.md with the table.
# The reference firmware may write its own files (its log) to the card.
#
# Exit code: 0 measured, 2 rig failure.
set -u
. "$(dirname "$0")/lib.sh"
ref=${1:?usage: refbench.sh REF_UF2 ELF OUTDIR}
elf=${2:?usage: refbench.sh REF_UF2 ELF OUTDIR}
out=${3:?usage: refbench.sh REF_UF2 ELF OUTDIR}
[ -r "$ref" ] || rig_fail "no reference firmware at $ref"
[ -r "$elf" ] || rig_fail "no firmware at $elf"
mkdir -p "$out"
out=$(cd "$out" && pwd)
work=$(mktemp -d)

hil_lock
probe_free
detect_chip
adapter_paths
# The rig's board configuration (hil/board.toml) with this firmware; the
# reference firmware keeps its own on the card.
board_image "$HIL_DIR/board.toml" "$work/board-config.bin" > /dev/null || rig_fail "spork-board failed"
finish() {
    "$HIL_DIR/flash.sh" "$elf" "$work/board-config.bin" > /dev/null 2>&1 || log "RIG FAILURE: flashing $elf back failed"
    rm -rf "$work"
}
trap finish EXIT

# attach: ID 4 attached again; sets dev.
attach() {
    local i j
    dev=
    # The firmware may take a while to answer after its start.
    for i in $(seq 1 12); do
        $PRIV --id 4 delete > /dev/null 2>&1
        sleep 1
        timeout 60 $PRIV --id 4 scan > /dev/null 2>&1
        for j in $(seq 1 20); do
            dev=$(ls "/sys/bus/scsi/devices/$HOST:0:4:0/block" 2>/dev/null)
            [ -n "$dev" ] && [ -w "/dev/$dev" ] && break 2
            dev=
            sleep 0.5
        done
    done
    [ -n "$dev" ] || return 1
    $PRIV --id 4 min-period 12 && $PRIV --id 4 revalidate && sleep 1
}

# measure NAME: ID 4 measured into OUTDIR/NAME.json. A failed request
# takes the device offline in Linux: the board restarts, ID 4 is attached
# again and the measurements still missing run again, up to four times; NAME.failures
# counts the attempts in which a request failed.
measure() {
    local name=$1 dev attempt missing rc failures=0
    : > "$out/$name.txt"
    echo '{}' > "$out/$name.json"
    for attempt in 1 2 3 4; do
        missing=$(python3 - "$out/$name.json" "$(python3 "$HIL_DIR/cardbench.py" --keys -w)" <<'PY'
import json, sys
got = json.load(open(sys.argv[1]))
print(','.join(k for k in sys.argv[2].split(',') if got.get(k) is None))
PY
)
        [ -n "$missing" ] || break
        if [ "$attempt" != 1 ]; then
            # The firmware may keep failing after a failed request: it
            # starts again.
            chip_restart || rig_fail "the chip did not take the watchdog restart"
            sleep 10
        fi
        attach || rig_fail "$name: ID 4 does not answer"
        [ "$attempt" = 1 ] && echo "$(cat "/sys/class/spi_transport/target$HOST:0:4/period" 2>/dev/null || echo ?)" > "$out/$name.period"
        log "$name: /dev/$dev, period $(cat "$out/$name.period") ns, attempt $attempt"
        bench_lock
        timeout 900 python3 "$HIL_DIR/cardbench.py" "/dev/$dev" -w --only "$missing" --json "$work/part.json" >> "$out/$name.txt"
        rc=$?
        bench_unlock
        $PRIV --id 4 delete > /dev/null 2>&1
        [ $rc -le 1 ] && [ -s "$work/part.json" ] || rig_fail "$name: measurement failed"
        # One failed request takes the device offline: the measurements
        # after it fail with it, so an attempt counts once.
        [ $rc = 0 ] || failures=$((failures + 1))
        python3 - "$out/$name.json" "$work/part.json" <<'PY'
import json, sys
got, part = json.load(open(sys.argv[1])), json.load(open(sys.argv[2]))
got.update({k: v for k, v in part.items() if v is not None or k not in got})
json.dump(got, open(sys.argv[1], 'w'), indent=2)
PY
    done
    echo "$failures" > "$out/$name.failures"
    [ "$failures" = 0 ] || log "$name: requests failed in $failures attempts; the missing measurements were repeated"
}

log "this firmware: $elf"
"$HIL_DIR/flash.sh" "$elf" "$work/board-config.bin" >&2 || rig_fail "flashing $elf failed"
sleep 10
measure spork
log "reference firmware: $ref"
"$HIL_DIR/flash.sh" "$ref" >&2 || rig_fail "flashing $ref failed"
sleep 10
measure reference

python3 - "$out" "$CHIP" "$(basename "$ref")" > "$out/summary.md" <<'PY'
import json, sys
out, chip, ref = sys.argv[1:]
s, r = (json.load(open(f'{out}/{n}.json')) for n in ('spork', 'reference'))
ps, pr = (open(f'{out}/{n}.period').read().strip() for n in ('spork', 'reference'))
fs, fr = (open(f'{out}/{n}.failures').read().strip() for n in ('spork', 'reference'))
print(f'## {chip}: scsi-spork against {ref}\n')
print(f'Transfer period: scsi-spork {ps} ns, reference {pr} ns. '
      f'Failed requests (each ends an attempt, which is repeated): scsi-spork {fs}, reference {fr}.\n')
print('| Measurement | scsi-spork | reference | ratio |')
print('|---|---|---|---|')
for k in s:
    unit = 'ms' if k.endswith('-ms') else 'MB/s'
    label = k.removeprefix('sd-').removesuffix('-ms')
    a, b = s[k], r.get(k)
    show = lambda v: 'failed' if v is None else f'{v:.2f} {unit}'
    ratio = '' if a is None or b is None else f'{(b / a) if unit == "ms" else (a / b):.2f}x'
    print(f'| {label} | {show(a)} | {show(b)} | {ratio} |')
print('\nratio > 1: scsi-spork is faster.')
PY
cat "$out/summary.md"
