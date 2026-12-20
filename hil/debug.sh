#!/bin/bash
# debug.sh OUTDIR: the debug pass (TST-11): the board with debug logging on,
# the CD-ROM suite, small commands at ID 4 and a log line for each
# (hil/debug.py).
#
# Holds the board lock, writes the lab board configuration (lab_board in
# hil/lib.sh) and runs hil/debug.py; a board that does not join the lab
# network fails. Writes summary.md into OUTDIR.
#
# Exit code: 0 all checks pass or skipped, 1 a check failed, 2 rig failure.
set -u
. "$(dirname "$0")/lib.sh"
out=${1:?usage: debug.sh OUTDIR}
mkdir -p "$out"
summary=$(cd "$out" && pwd)/summary.md
work=$(mktemp -d)
{
    echo "## Debug pass"
    echo
    echo "| Check | Result | Detail |"
    echo "|---|---|---|"
} > "$summary"

skip() {
    echo "| debug pass | SKIPPED | $* |" >> "$summary"
    cat "$summary"
    rm -rf "$work"
    exit 0
}

# The rig's boards are wireless and belong on the lab network: one that
# does not answer there is broken (a panic on core 1 takes WiFi and USB
# down), not a board without WiFi.
unreachable() {
    board_dump
    echo "| debug pass | **FAIL** | $* |" >> "$summary"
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

python3 "$HIL_DIR/debug.py" | tee -a "$summary"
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
