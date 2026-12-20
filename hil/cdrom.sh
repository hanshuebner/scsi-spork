#!/bin/bash
# cdrom.sh OUTDIR: the CD-ROM suite (TST-10) with the firmware the board
# runs: CD images on the card through the web interface, read by the Linux
# host at SCSI ID 5 (hil/cdrom.py).
#
# Holds the board lock, writes the lab board configuration (lab_board in
# hil/lib.sh) and runs hil/cdrom.py; a board that does not join the lab
# network fails. Writes summary.md into OUTDIR.
#
# Exit code: 0 all checks pass or skipped, 1 a check failed, 2 rig failure.
set -u
. "$(dirname "$0")/lib.sh"
out=${1:?usage: cdrom.sh OUTDIR}
mkdir -p "$out"
summary=$(cd "$out" && pwd)/summary.md
work=$(mktemp -d)
{
    echo "## CD-ROM suite"
    echo
    echo "| Check | Result | Detail |"
    echo "|---|---|---|"
} > "$summary"

skip() {
    echo "| CD-ROM suite | SKIPPED | $* |" >> "$summary"
    cat "$summary"
    rm -rf "$work"
    exit 0
}

# The rig's boards are wireless and belong on the lab network: one that
# does not answer there is broken (a panic on core 1 takes WiFi and USB
# down), not a board without WiFi.
unreachable() {
    board_dump
    echo "| CD-ROM suite | **FAIL** | $* |" >> "$summary"
    echo
    echo "**Result: FAIL**" >> "$summary"
    cat "$summary"
    rm -rf "$work"
    exit 1
}

hil_lock
ap_lock shared
probe_free
detect_chip
lab_board || unreachable "the board does not answer at $BOARD_IP within $LAB_JOIN_SECS s of the lab configuration"
trap 'rm -rf "$work"' EXIT

python3 "$HIL_DIR/cdrom.py" | tee -a "$summary"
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
