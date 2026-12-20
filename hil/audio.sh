#!/bin/bash
# audio.sh FWDIR OUTDIR: the CD audio suite (TST-10, PLT-140 to PLT-143)
# on the RP2350: flashes the loopback build (FWDIR/audio-loop/…/spork,
# built with SPORK_AUDIO_LOOPBACK), which plays CD audio over I2S on
# GPIO 16 and 17 and reads it back, runs hil/audio.py against it, then
# flashes the build FWDIR holds for the chip again. The RP2040 skips.
#
# Holds the board lock and writes the lab board configuration (lab_board
# in hil/lib.sh) after the loopback build; a board that does not join the
# lab network fails. Writes summary.md into OUTDIR.
#
# Exit code: 0 all checks pass or skipped, 1 a check failed, 2 rig failure.
set -u
. "$(dirname "$0")/lib.sh"
fw=${1:?usage: audio.sh FWDIR OUTDIR}
out=${2:?usage: audio.sh FWDIR OUTDIR}
mkdir -p "$out"
summary=$(cd "$out" && pwd)/summary.md
work=$(mktemp -d)
{
    echo "## CD audio suite"
    echo
    echo "| Check | Result | Detail |"
    echo "|---|---|---|"
} > "$summary"

skip() {
    echo "| CD audio suite | SKIPPED | $* |" >> "$summary"
    cat "$summary"
    exit 0
}

[ "$HIL_BOARD" = rp2350 ] || skip "the RP2040 has no audio output"
loop=$fw/audio-loop/thumbv8m.main-none-eabihf/release/spork
normal=$fw/thumbv8m.main-none-eabihf/release/spork
[ -r "$loop" ] || rig_fail "no loopback build at $loop"
[ -r "$normal" ] || rig_fail "no firmware at $normal"

hil_lock
ap_lock shared
probe_free
detect_chip

"$HIL_DIR/flash.sh" "$loop" || exit 2
finish() {
    "$HIL_DIR/flash.sh" "$normal" || log "RIG FAILURE: the build did not go back onto the board"
    rm -rf "$work"
}
trap finish EXIT

if ! lab_board; then
    echo "| CD audio suite | **FAIL** | the loopback build does not answer at $BOARD_IP within $LAB_JOIN_SECS s of the lab configuration |" >> "$summary"
    { echo; echo "**Result: FAIL**"; } >> "$summary"
    cat "$summary"
    exit 1
fi

python3 "$HIL_DIR/audio.py" | tee -a "$summary"
rc=${PIPESTATUS[0]}
# A board that stopped answering: where it hangs.
[ "$rc" = 1 ] && grep -q 'BOARD FAILURE' "$summary" && board_dump
case $rc in
    0) verdict=PASS ;;
    2) verdict="RIG FAILURE" ;;
    *) verdict=FAIL ;;
esac
{ echo; echo "**Result: $verdict**"; } >> "$summary"
exit "$rc"
